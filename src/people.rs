//! Who can use this computer. A PIN or password is optional and can be any
//! length. Only a slow, salted hash of it is kept, never the thing itself.
use argon2::{Algorithm, Argon2, Params, Version};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The first person. They can add and remove the others.
pub const OWNER: &str = "p1";

#[derive(Clone, Serialize, Deserialize)]
struct Secret { salt: Vec<u8>, hash: Vec<u8> }
#[derive(Clone, Serialize, Deserialize)]
pub struct Person { pub id: String, pub name: String, pub idle: u32, secret: Option<Secret> }
impl Person { pub fn locked(&self) -> bool { self.secret.is_some() } }

pub struct Ticket { pub who: String, pub path: String, pub view: bool, made: Instant }
#[derive(Default)]
struct Inner { open: HashMap<String, (String, Instant)>, fails: HashMap<String, (u32, Option<Instant>)>, tickets: HashMap<String, Ticket>,
    /// Open apps: who opened it, and which one. They last until that person locks.
    apps: HashMap<String, (String, String)> }
pub struct People { path: PathBuf, inner: Mutex<Inner> }

fn random(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0; n];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| e.to_string())?;
    Ok(b)
}
fn key() -> Result<String, String> { Ok(random(32)?.iter().map(|b| format!("{b:02x}")).collect()) }
fn hash(secret: &str, salt: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = vec![0; 32];
    let p = Params::new(19 * 1024, 2, 1, Some(32)).map_err(|e| e.to_string())?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, p).hash_password_into(secret.as_bytes(), salt, &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}
fn wait(fails: u32) -> Option<Duration> { (fails >= 5).then(|| Duration::from_secs((30u64 << (fails - 5).min(5)).min(900))) }
/// Nothing typed means no password.
fn secret(text: &str) -> Result<Option<Secret>, String> {
    if text.is_empty() { return Ok(None); }
    if text.chars().count() > 200 || text.chars().any(char::is_control) { return Err("I can't use that password.".into()); }
    let salt = random(16)?;
    Ok(Some(Secret { hash: hash(text, &salt)?, salt }))
}

impl People {
    pub fn new(path: PathBuf) -> People { People { path, inner: Mutex::default() } }
    fn guard(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }
    /// True until the first person is made. A damaged file doesn't count.
    pub fn fresh(&self) -> bool { self.path.symlink_metadata().is_err() }
    pub fn all(&self) -> Result<Vec<Person>, String> {
        if self.fresh() { return Ok(vec![]); }
        fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or("The list of people is damaged. Reset it from the Pi's own login.".into())
    }
    pub fn get(&self, id: &str) -> Result<Person, String> { self.all()?.into_iter().find(|p| p.id == id).ok_or("I can't find that person.".into()) }
    /// What the sign-in screen may show.
    pub fn list(&self) -> Value { self.all().unwrap_or_default().iter().map(|p| json!({"id": p.id, "name": p.name, "locked": p.locked(), "owner": p.id == OWNER})).collect() }
    fn write(&self, all: &[Person]) -> Result<(), String> {
        let tmp = self.path.with_extension("tmp");
        let _ = fs::remove_file(&tmp);
        let go = || -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
            f.write_all(&serde_json::to_vec(all)?)?;
            f.sync_all()?;
            fs::rename(&tmp, &self.path)
        };
        go().map_err(|e| format!("I couldn't save that: {e}"))
    }
    fn change(&self, id: &str, f: impl FnOnce(&mut Person)) -> Result<(), String> {
        let mut all = self.all()?;
        f(all.iter_mut().find(|p| p.id == id).ok_or("I can't find that person.")?);
        self.write(&all)
    }

    /// One guess at a time, with longer and longer waits after five wrong ones.
    fn verify(&self, g: &mut Inner, id: &str, text: &str) -> Result<(), String> {
        let Some(s) = self.get(id)?.secret else { return Ok(()) };
        let f = g.fails.entry(id.into()).or_default();
        if let Some(left) = f.1.and_then(|u| u.checked_duration_since(Instant::now())) {
            let s = left.as_secs() + 1;
            return Err(if s > 90 { format!("Too many tries. Wait {} minutes.", s.div_ceil(60)) } else { format!("Too many tries. Wait {s} seconds.") });
        }
        let h = hash(&text.chars().take(200).collect::<String>(), &s.salt)?;
        if h.len() == s.hash.len() && h.iter().zip(&s.hash).fold(0, |a, (x, y)| a | (x ^ y)) == 0 { g.fails.remove(id); return Ok(()); }
        f.0 += 1;
        f.1 = wait(f.0).map(|w| Instant::now() + w);
        Err("That's not right. Try again.".into())
    }
    fn open(g: &mut Inner, id: &str) -> Result<String, String> {
        let k = key()?;
        g.open.insert(k.clone(), (id.into(), Instant::now()));
        Ok(k)
    }
    fn shut(g: &mut Inner, id: &str) { g.open.retain(|_, o| o.0 != id); g.tickets.retain(|_, t| t.who != id); g.apps.retain(|_, a| a.0 != id); }

    pub fn unlock(&self, id: &str, text: &str) -> Result<String, String> {
        let mut g = self.guard();
        self.verify(&mut g, id, text)?;
        Self::open(&mut g, id)
    }
    /// Who this key belongs to. `active` means they touched something, not that the page refreshed.
    pub fn check(&self, k: &str, active: bool) -> Option<Person> {
        let all = self.all().ok()?;
        let mut g = self.guard();
        let o = g.open.get_mut(k)?;
        let p = all.into_iter().find(|p| p.id == o.0)?;
        if p.idle > 0 && o.1.elapsed() > Duration::from_secs(p.idle as u64 * 60) {
            g.open.remove(k);
            if !g.open.values().any(|o| o.0 == p.id) { Self::shut(&mut g, &p.id); }
            return None;
        }
        if active { o.1 = Instant::now(); }
        Some(p)
    }

    /// Adds a person. `taken` says if an id still has files from before.
    pub fn add(&self, name: &str, text: &str, taken: impl Fn(&str) -> bool) -> Result<String, String> {
        let _g = self.guard();
        self.add_to(self.all()?, name, text, taken)
    }
    fn add_to(&self, mut all: Vec<Person>, name: &str, text: &str, taken: impl Fn(&str) -> bool) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() { return Err("Type a name.".into()); }
        if name.chars().count() > 30 || name.chars().any(char::is_control) { return Err("Use a shorter, simpler name.".into()); }
        if all.iter().any(|p| p.name.to_lowercase() == name.to_lowercase()) { return Err(format!("There's already someone called {name}.")); }
        if all.len() >= 20 { return Err("That's as many people as I can keep.".into()); }
        let id = if all.is_empty() { OWNER.into() } else { (2..).map(|n| format!("p{n}")).find(|i| !all.iter().any(|p| &p.id == i) && !taken(i)).unwrap_or_default() };
        all.push(Person { id: id.clone(), name: name.into(), idle: 15, secret: secret(text)? });
        self.write(&all)?;
        Ok(id)
    }
    /// Only works on a new computer.
    pub fn setup(&self, name: &str, text: &str) -> Result<String, String> {
        let mut g = self.guard();
        if !self.fresh() { return Err("This computer is already set up.".into()); }
        let id = self.add_to(vec![], name, text, |_| false)?;
        Self::open(&mut g, &id)
    }
    pub fn remove(&self, id: &str) -> Result<(), String> {
        if id == OWNER { return Err("The owner can't be removed.".into()); }
        let mut g = self.guard();
        let mut all = self.all()?;
        all.retain(|p| p.id != id);
        self.write(&all)?;
        g.fails.remove(id);
        Self::shut(&mut g, id);
        Ok(())
    }

    /// Sets, changes or takes away (when `new` is empty) a password. That person's other screens get locked.
    pub fn set(&self, id: &str, now: &str, new: &str) -> Result<String, String> {
        let mut g = self.guard();
        self.verify(&mut g, id, now)?;
        let s = secret(new)?;
        self.change(id, |p| p.secret = s)?;
        Self::shut(&mut g, id);
        Self::open(&mut g, id)
    }
    pub fn set_idle(&self, id: &str, minutes: u32) -> Result<(), String> {
        if ![0, 5, 15, 60].contains(&minutes) { return Err("Choose 5, 15 or 60 minutes, or never.".into()); }
        let _g = self.guard();
        self.change(id, |p| p.idle = minutes)
    }
    pub fn lock(&self, id: &str) { Self::shut(&mut self.guard(), id); }

    /// A link to one file that works for a minute, for pictures and downloads.
    pub fn ticket(&self, who: &str, path: String, view: bool) -> Result<String, String> {
        let k = key()?;
        let mut g = self.guard();
        g.tickets.retain(|_, t| t.made.elapsed() < Duration::from_secs(60));
        g.tickets.insert(k.clone(), Ticket { who: who.into(), path, view, made: Instant::now() });
        Ok(k)
    }
    pub fn redeem(&self, k: &str) -> Option<(String, String, bool)> {
        self.guard().tickets.get(k).filter(|t| t.made.elapsed() < Duration::from_secs(60)).map(|t| (t.who.clone(), t.path.clone(), t.view))
    }

    /// An address for one app's files. The app never learns the person's own key.
    pub fn app_ticket(&self, who: &str, app: &str) -> Result<String, String> {
        let k = key()?;
        let mut g = self.guard();
        if g.apps.len() > 200 { g.apps.clear(); }
        g.apps.insert(k.clone(), (who.into(), app.into()));
        Ok(k)
    }
    pub fn app_of(&self, k: &str) -> Option<(String, String)> { self.guard().apps.get(k).cloned() }

    /// For someone who forgot their password. No name means the owner.
    pub fn reset(&self, name: Option<&str>) -> Result<String, String> {
        if self.fresh() { return Ok("Nobody is set up yet, so there's nothing to reset.".into()); }
        let Ok(all) = self.all() else {
            fs::rename(&self.path, self.path.with_extension("damaged")).map_err(|e| e.to_string())?;
            return Ok("The list of people was damaged, so I put it aside. The Welcome screen will come back. Everyone's files are still there.".into());
        };
        let p = all.iter().find(|p| name.map_or(p.id == OWNER, |n| p.name.to_lowercase() == n.trim().to_lowercase())).ok_or("I can't find that person.")?;
        self.change(&p.id, |p| p.secret = None)?;
        Ok(format!("{} has no password now. Sign in and set a new one.", p.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn new(n: &str) -> People { let p = std::env::temp_dir().join(format!("agentos-people-{n}-{}", std::process::id())); let _ = fs::remove_file(&p); People::new(p) }
    #[test]
    fn any_password_or_none() {
        let l = new("a");
        assert!(l.fresh() && l.setup("  ", "x").is_err() && l.setup("Sam", "a\nb").is_err() && l.fresh());
        let k = l.setup("Sam", "").unwrap();
        assert!(!l.fresh() && l.setup("Eve", "x").is_err() && l.check(&k, true).unwrap().name == "Sam");
        assert!(l.check("", true).is_none() && l.check("nope", true).is_none());
        // One character is fine.
        let k2 = l.set(OWNER, "", "7").unwrap();
        assert!(l.check(&k, true).is_none() && l.check(&k2, true).is_some());
        assert!(l.unlock(OWNER, "").is_err() && l.unlock(OWNER, "8").is_err() && l.unlock(OWNER, "7").is_ok());
        assert!(l.set(OWNER, "8", "").is_err());
        l.set(OWNER, "7", "blue-42x").unwrap();
        assert!(!fs::read_to_string(&l.path).unwrap().contains("blue-42x"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&l.path).unwrap().permissions().mode() & 0o777, 0o600);
        l.set(OWNER, "blue-42x", "").unwrap();
        assert!(l.unlock(OWNER, "").is_ok());
        let _ = fs::remove_file(&l.path);
    }
    #[test]
    fn people_are_separate() {
        let l = new("b");
        let a = l.setup("Sam", "one").unwrap();
        // p2 still has old files, so a new person doesn't get them.
        let id = l.add("Alex", "two", |i| i == "p2").unwrap();
        assert!(id == "p3" && l.add("ALEX", "", |_| false).is_err());
        assert!(l.unlock(&id, "one").is_err() && l.unlock("p9", "").is_err());
        let b = l.unlock(&id, "two").unwrap();
        assert!(l.check(&a, true).unwrap().id == OWNER && l.check(&b, true).unwrap().id == id);
        for _ in 0..6 { let _ = l.unlock(&id, "guess"); }
        // Guessing at one person doesn't hold up the other.
        assert!(l.unlock(&id, "two").unwrap_err().contains("Too many") && l.unlock(OWNER, "one").is_ok());
        let t = l.ticket(&id, "x".into(), true).unwrap();
        assert_eq!(l.redeem(&t).unwrap().0, id);
        let app = l.app_ticket(&id, "timer").unwrap();
        assert_eq!(l.app_of(&app), Some((id.clone(), "timer".into())));
        l.lock(&id);
        assert!(l.app_of(&app).is_none());
        assert!(l.check(&b, true).is_none() && l.redeem(&t).is_none() && l.check(&a, true).is_some());
        l.reset(Some("alex")).unwrap();
        assert!(l.remove(OWNER).is_err());
        l.remove(&id).unwrap();
        assert!(l.unlock(&id, "").is_err());
        assert_eq!((wait(4), wait(5), wait(6), wait(60)), (None, Some(Duration::from_secs(30)), Some(Duration::from_secs(60)), Some(Duration::from_secs(900))));
        let _ = fs::remove_file(&l.path);
    }
    #[test]
    fn idle_and_damage() {
        let l = new("c");
        let k = l.setup("Sam", "x").unwrap();
        l.set_idle(OWNER, 5).unwrap();
        assert!(l.set_idle(OWNER, 7).is_err());
        if let Some(ago) = Instant::now().checked_sub(Duration::from_secs(301)) {
            l.guard().open.insert(k.clone(), (OWNER.into(), ago));
            assert!(l.check(&k, true).is_none());
        }
        let k = l.unlock(OWNER, "x").unwrap();
        fs::write(&l.path, "oops").unwrap();
        assert!(!l.fresh() && l.check(&k, true).is_none() && l.unlock(OWNER, "x").is_err() && l.setup("Eve", "").is_err());
        l.reset(None).unwrap();
        assert!(l.fresh());
        let _ = fs::remove_file(l.path.with_extension("damaged"));
    }
}

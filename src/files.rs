//! Looking through the user's projects. Everything goes through a handle to the
//! projects folder that can't open anything outside it, even through a link an
//! agent made. Deleted things go to a trash folder, and can be put back.
use cap_std::{ambient_authority, fs::Dir};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const TEXT: u64 = 256 * 1024;
pub const UPLOAD: u64 = 100 * 1024 * 1024;

#[derive(Serialize, Debug, PartialEq)]
pub struct Item { pub name: String, pub dir: bool, pub size: u64 }
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Gone { pub id: String, pub from: String }
#[derive(Debug, PartialEq)]
pub enum Seen { Text(String), Picture, Other }

pub struct Files { root: Dir, bin: PathBuf, saves: PathBuf }

/// Only plain names, joined by "/". No "..", and nothing from the top of the disk.
fn plain(path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path.trim_matches('/'));
    let ok = path.len() < 2000 && !path.chars().any(char::is_control) && p.components().count() <= 40 && p.components().all(|c| matches!(c, Component::Normal(_)));
    if !ok { return Err("I can't open that.".into()); }
    Ok(if p.as_os_str().is_empty() { ".".into() } else { p.into() })
}
fn named(path: &str) -> Result<PathBuf, String> { let p = plain(path)?; if p == Path::new(".") { Err("Choose something first.".into()) } else { Ok(p) } }
fn gone(_: impl std::fmt::Display) -> String { "I can't open that. It may have moved, or lead outside your projects.".into() }

pub fn picture(name: &str) -> Option<&'static str> {
    // Not SVG: it can hold programs.
    Some(match name.rsplit_once('.')?.1.to_lowercase().as_str() { "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp", _ => return None })
}

impl Files {
    pub fn new(projects: &Path, data: &Path) -> Result<Files, String> {
        let bin = data.join("trash");
        fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        Ok(Files { root: Dir::open_ambient_dir(projects, ambient_authority()).map_err(|e| e.to_string())?, bin, saves: data.join("saves") })
    }

    pub fn list(&self, path: &str) -> Result<(Vec<Item>, usize), String> {
        let (mut items, mut hidden) = (vec![], 0);
        for e in self.root.read_dir(plain(path)?).map_err(gone)?.flatten().take(5000) {
            let Ok(name) = e.file_name().into_string() else { hidden += 1; continue };
            let Ok(m) = e.metadata() else { hidden += 1; continue };
            if name.starts_with('.') || !(m.is_dir() || m.is_file()) { hidden += 1; continue; }
            items.push(Item { name, dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() } });
        }
        items.sort_by_key(|i| (!i.dir, i.name.to_lowercase()));
        hidden += items.len().saturating_sub(500);
        items.truncate(500);
        Ok((items, hidden))
    }

    /// Opens a real file only. A pipe could keep us waiting for ever.
    pub fn open(&self, path: &str) -> Result<(cap_std::fs::File, u64), String> {
        let p = named(path)?;
        if !self.root.metadata(&p).map_err(gone)?.is_file() { return Err("That isn't a file.".into()); }
        let f = self.root.open(&p).map_err(gone)?;
        let m = f.metadata().map_err(gone)?;
        if m.is_file() { Ok((f, m.len())) } else { Err("That isn't a file.".into()) }
    }

    pub fn read(&self, path: &str) -> Result<Seen, String> {
        let (f, size) = self.open(path)?;
        if picture(path).is_some() { return Ok(Seen::Picture); }
        if size > TEXT { return Ok(Seen::Other); }
        let mut b = vec![];
        f.take(TEXT).read_to_end(&mut b).map_err(gone)?;
        Ok(match String::from_utf8(b) { Ok(t) if !t.contains('\0') => Seen::Text(t), _ => Seen::Other })
    }

    /// Never replaces a file: a second "notes.txt" becomes "notes 2.txt".
    pub fn add(&self, path: &str, from: &mut dyn Read) -> Result<String, String> {
        let p = named(path)?;
        let (Some(folder), Some(name)) = (p.parent().filter(|f| !f.as_os_str().is_empty()), p.file_name().and_then(|n| n.to_str())) else { return Err("Open a project first, then add files to it.".into()) };
        if name.starts_with('.') || name.len() > 200 { return Err("I can't use that file name.".into()); }
        let (stem, ext) = name.rsplit_once('.').map(|(a, b)| (a, format!(".{b}"))).unwrap_or((name, String::new()));
        for n in 1..100 {
            let name = if n == 1 { name.to_string() } else { format!("{stem} {n}{ext}") };
            let to = folder.join(&name);
            let mut f = match self.root.open_with(&to, cap_std::fs::OpenOptions::new().write(true).create_new(true)) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(gone(e)),
            };
            let done = std::io::copy(&mut from.take(UPLOAD + 1), &mut f).and_then(|n| f.flush().map(|_| n));
            return match done {
                Ok(n) if n <= UPLOAD => Ok(name),
                r => { let _ = self.root.remove_file(&to); Err(if r.is_ok() { "Files can be up to 100 MB.".into() } else { "The file didn't arrive in one piece. Try again.".into() }) }
            };
        }
        Err("There are too many files with that name.".into())
    }

    /// Where an app's saved data is, if `p` is a whole project.
    fn saved(&self, p: &Path) -> Option<PathBuf> { (p.components().count() == 1).then(|| self.saves.join(format!("{}.json", p.to_string_lossy()))) }

    fn slot(&self, id: &str) -> Result<PathBuf, String> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return Err("That isn't in the trash.".into()); }
        Ok(self.bin.join(id))
    }

    pub fn trash(&self, path: &str) -> Result<(), String> {
        let p = named(path)?;
        self.root.symlink_metadata(&p).map_err(gone)?;
        let id = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0).to_string();
        let slot = self.slot(&id)?;
        let fail = |e: std::io::Error| format!("I couldn't move that to the trash: {e}");
        fs::create_dir(&slot).map_err(fail)?;
        let from = p.to_string_lossy().into_owned();
        let to = Dir::open_ambient_dir(&slot, ambient_authority()).map_err(fail)?;
        fs::write(slot.join("record.json"), serde_json::to_vec(&Gone { id, from }).unwrap_or_default()).map_err(fail)?;
        self.root.rename(&p, &to, "item").map_err(|e| { let _ = fs::remove_file(slot.join("record.json")); let _ = fs::remove_dir(&slot); fail(e) })?;
        // An app's data goes with it, so a new app with the same name starts empty.
        if let Some(d) = self.saved(&p) { let _ = fs::rename(d, slot.join("saved.json")); }
        Ok(())
    }

    /// Files and folders whose path has every word of `name` in it.
    pub fn find(&self, name: &str) -> Vec<String> {
        let words: Vec<String> = name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
        let (mut found, mut left, mut todo) = (vec![], 20_000, vec![(PathBuf::new(), 0)]);
        while let Some((dir, deep)) = todo.pop() {
            let Ok(items) = self.root.read_dir(if deep == 0 { Path::new(".") } else { &dir }) else { continue };
            for e in items.flatten() {
                left -= 1;
                if left == 0 || found.len() >= 40 { return found; }
                let (Ok(n), Ok(m)) = (e.file_name().into_string(), e.metadata()) else { continue };
                if n.starts_with('.') || n == "node_modules" || !(m.is_dir() || m.is_file()) { continue; }
                let p = dir.join(&n);
                let t = p.to_string_lossy().into_owned();
                let low = t.to_lowercase();
                if !words.is_empty() && words.iter().all(|w| low.contains(w)) { found.push(t); }
                if m.is_dir() && deep < 8 { todo.push((p, deep + 1)); }
            }
        }
        found
    }

    pub fn trashed(&self) -> Vec<Gone> {
        let mut all: Vec<Gone> = fs::read_dir(&self.bin).into_iter().flatten().flatten().filter_map(|e| serde_json::from_slice(&fs::read(e.path().join("record.json")).ok()?).ok()).collect();
        all.sort_by(|a, b| b.id.cmp(&a.id));
        all.truncate(100);
        all
    }

    pub fn restore(&self, id: &str) -> Result<String, String> {
        let slot = self.slot(id)?;
        let g: Gone = fs::read(slot.join("record.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or("That isn't in the trash.")?;
        let to = named(&g.from)?;
        if self.root.symlink_metadata(&to).is_ok() { return Err(format!("There's already something at {}. Move it first.", g.from)); }
        if let Some(up) = to.parent().filter(|u| !u.as_os_str().is_empty()) { self.root.create_dir_all(up).map_err(gone)?; }
        Dir::open_ambient_dir(&slot, ambient_authority()).and_then(|d| d.rename("item", &self.root, &to)).map_err(|e| format!("I couldn't put that back: {e}"))?;
        if let Some(d) = self.saved(&to) { let _ = fs::create_dir_all(&self.saves).and_then(|_| fs::rename(slot.join("saved.json"), d)); }
        let _ = fs::remove_file(slot.join("record.json"));
        let _ = fs::remove_dir(&slot);
        Ok(g.from)
    }
}

/// Turns "a%20b" from a web address back into "a b".
pub fn unescape(s: &str) -> Option<String> {
    let (mut out, b, mut i) = (vec![], s.as_bytes(), 0);
    while i < b.len() {
        if b[i] == b'%' { out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?); i += 3; } else { out.push(b[i]); i += 1; }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup(name: &str) -> (PathBuf, Files) {
        let d = std::env::temp_dir().join(format!("agentos-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("projects/game/art")).unwrap();
        fs::write(d.join("secret.txt"), "secret").unwrap();
        fs::write(d.join("projects/game/a.txt"), "hello").unwrap();
        let f = Files::new(&d.join("projects"), &d.join("data")).unwrap();
        (d, f)
    }
    #[test]
    fn nothing_outside_projects() {
        let (d, f) = setup("out");
        let g = d.join("projects/game");
        std::os::unix::fs::symlink(d.join("secret.txt"), g.join("abs.txt")).unwrap();
        std::os::unix::fs::symlink("../../secret.txt", g.join("rel.txt")).unwrap();
        std::os::unix::fs::symlink(&d, g.join("up")).unwrap();
        for p in ["../secret.txt", "game/../../secret.txt", "/etc/passwd", "game/abs.txt", "game/rel.txt", "game/up/secret.txt", "game/up", "", "game\0", "game"] { assert!(f.read(p).is_err(), "{p}"); }
        assert!(f.list("game/up").is_err() && f.list("..").is_err() && f.add("game/up/x.txt", &mut &b"x"[..]).is_err());
        assert!(!d.join("x.txt").exists());
        assert_eq!(f.find("A game txt"), ["game/a.txt"]);
        assert!(f.find("secret").is_empty() && f.find("").is_empty());
        // Trashing a link moves the link, never what it leads to.
        f.trash("game/up").unwrap();
        assert!(d.join("secret.txt").exists() && f.read("game/a.txt") == Ok(Seen::Text("hello".into())));
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn trash_and_back() {
        let (d, f) = setup("bin");
        f.trash("game").unwrap();
        assert!(f.list("").unwrap().0.is_empty() && f.trash("").is_err());
        let id = f.trashed()[0].id.clone();
        fs::create_dir(d.join("projects/game")).unwrap();
        assert!(f.restore(&id).is_err());
        fs::remove_dir(d.join("projects/game")).unwrap();
        assert_eq!(f.restore(&id).unwrap(), "game");
        assert!(f.trashed().is_empty() && f.restore("../x").is_err() && d.join("projects/game/a.txt").exists());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn adding_never_replaces() {
        let (d, f) = setup("add");
        assert_eq!(f.add("game/a.txt", &mut &b"new"[..]).unwrap(), "a 2.txt");
        assert_eq!(f.read("game/a.txt"), Ok(Seen::Text("hello".into())));
        assert!(f.add("loose.txt", &mut &b"x"[..]).is_err() && f.add("game/.git", &mut &b"x"[..]).is_err());
        assert_eq!(f.list("game").unwrap().0.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["art", "a 2.txt", "a.txt"]);
        assert_eq!(unescape("a%20b%C3%A9").as_deref(), Some("a bé"));
        assert!(unescape("%zz").is_none() && unescape("%f").is_none() && picture("x.svg").is_none());
        fs::remove_dir_all(d).unwrap();
    }
}

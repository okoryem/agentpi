//! Apps people make by asking. An app is a project with an index.html. It runs
//! in a frame the browser keeps apart from the screen: it can't read or press
//! anything outside itself, and it's offline except for sites you allowed.
use crate::files::Files;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const SHIM: &str = include_str!("shim.js");
const PAGE: u64 = 5 * 1024 * 1024;
/// A little more than an app may save, for the quotes around it.
pub const SAVED: u64 = 4 * 1024 * 1024;

#[derive(Serialize)]
pub struct Found { pub id: String, pub name: String, pub net: Vec<String>, pub commands: Vec<Command> }
/// Something an app can do for the AI in one step, from its app.json.
#[derive(Serialize, Debug, PartialEq)]
pub struct Command { pub name: String, pub about: String, pub takes: BTreeMap<String, String> }

/// `names` holds each project and what its agent called it.
pub fn list(files: &Files, names: &HashMap<String, String>, allow: &HashMap<String, Vec<String>>) -> Vec<Found> {
    let Ok((items, _)) = files.list("") else { return vec![] };
    items.into_iter().filter(|i| i.dir && files.open(&format!("{}/index.html", i.name)).is_ok()).map(|i| Found {
        name: names.get(&i.name).cloned().unwrap_or_else(|| pretty(&i.name)), net: allow.get(&i.name).cloned().unwrap_or_default(), commands: commands(files, &i.name), id: i.name }).collect()
}

fn word(s: &str) -> bool { !s.is_empty() && s.len() <= 30 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') }

/// Anything odd in app.json is left out, because an agent wrote it.
fn commands(files: &Files, id: &str) -> Vec<Command> {
    let Some((f, _)) = files.open(&format!("{id}/app.json")).ok().filter(|f| f.1 <= 20_000) else { return vec![] };
    let mut b = vec![];
    let v: Value = f.take(20_000).read_to_end(&mut b).ok().and_then(|_| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let plain = |v: &Value| v.as_str().unwrap_or("").chars().map(|c| if c.is_control() { ' ' } else { c }).take(120).collect::<String>();
    v["commands"].as_array().into_iter().flatten().filter_map(|c| {
        let name = c["name"].as_str().filter(|n| word(n))?.to_string();
        let takes = c["takes"].as_object().into_iter().flatten().filter(|(k, _)| word(k)).take(8).map(|(k, v)| (k.clone(), plain(v))).collect();
        Some(Command { name, about: plain(&c["about"]), takes })
    }).take(20).collect()
}
fn pretty(slug: &str) -> String {
    let s = slug.replace(['-', '_'], " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A site an app may ask for: a normal name on the internet, never this
/// computer, an address made of numbers, or something on the home network.
pub fn site(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    let last = parts[parts.len() - 1];
    host.len() < 200 && parts.len() > 1 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        && last.len() > 1 && last.bytes().any(|b| b.is_ascii_lowercase()) && !["local", "localhost", "lan", "home", "internal", "arpa", "test"].contains(&last)
}

fn kind(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, e)| e.to_lowercase()).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8", Some("js" | "mjs") => "text/javascript; charset=utf-8", Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json", Some("svg") => "image/svg+xml", Some("png") => "image/png", Some("jpg" | "jpeg") => "image/jpeg", Some("gif") => "image/gif",
        Some("webp") => "image/webp", Some("ico") => "image/x-icon", Some("mp3") => "audio/mpeg", Some("wav") => "audio/wav", Some("ogg") => "audio/ogg",
        Some("mp4") => "video/mp4", Some("webm") => "video/webm", Some("woff2") => "font/woff2", Some("woff") => "font/woff", Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm", Some("txt" | "md" | "csv") => "text/plain; charset=utf-8", _ => "application/octet-stream",
    }
}

/// The rules the browser holds an app to. `screen` is this program's own address.
pub fn rules(screen: &str, ticket: &str, net: &[String]) -> String {
    let own = format!("{screen}/app/{ticket}/");
    let sites: String = net.iter().filter(|h| site(h)).map(|h| format!(" https://{h}")).collect();
    format!("sandbox allow-scripts allow-forms allow-pointer-lock; default-src 'none'; script-src {own} 'unsafe-inline' 'unsafe-eval' blob:; worker-src {own} blob:; \
style-src {own} 'unsafe-inline'; font-src {own} data:; img-src {own} data: blob:{sites}; media-src {own} data: blob:{sites}; connect-src {own} data: blob:{sites}; \
frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors {screen}; webrtc 'block'")
}

fn store(data: &Path, id: &str) -> PathBuf { data.join("saves").join(format!("{id}.json")) }

/// Keeps what an app saved. Only text, by name, the way localStorage works.
pub fn save(files: &Files, data: &Path, id: &str, body: &[u8]) -> Result<(), String> {
    if id.is_empty() || id.contains('/') || files.open(&format!("{id}/index.html")).is_err() { return Err("I can't find that app.".into()); }
    if body.len() as u64 > SAVED { return Err("This app has saved as much as it can.".into()); }
    let all: HashMap<String, String> = serde_json::from_slice(body).map_err(|_| "This app tried to save something odd.")?;
    let to = store(data, id);
    let tmp = to.with_extension("tmp");
    let bytes = serde_json::to_vec(&all).map_err(|e| e.to_string())?;
    fs::create_dir_all(data.join("saves")).and_then(|_| fs::write(&tmp, bytes)).and_then(|_| fs::rename(&tmp, &to)).map_err(|e| format!("I couldn't save that app's data: {e}"))
}

/// Puts our small script first in the page, with what the app saved last time.
fn dress(page: &str, saved: &str) -> String {
    // "<" can't appear, so saved text can't end the script early.
    let script = format!("<script>{}</script>", SHIM.replace("/*SAVED*/{}", &saved.replace('<', "\\u003c")));
    let low = page.to_ascii_lowercase();
    let after = |tag: &str| low.match_indices(tag).find(|(i, _)| low[i + tag.len()..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace())).and_then(|(i, _)| low[i..].find('>').map(|e| i + e + 1));
    let at = after("<head").or_else(|| after("<html")).or_else(|| after("<!doctype")).unwrap_or(0);
    format!("{}{script}{}", &page[..at], &page[at..])
}

pub enum Body { Page(String), File(cap_std::fs::File, u64) }

/// One file of an app, and what kind it is.
pub fn fetch(files: &Files, data: &Path, id: &str, path: &str) -> Result<(&'static str, Body), String> {
    let path = if path.is_empty() || path.ends_with('/') { format!("{path}index.html") } else { path.to_string() };
    if path.split('/').any(|p| p.starts_with('.')) { return Err("Not found.".into()); }
    let (f, size) = files.open(&format!("{id}/{path}"))?;
    let kind = kind(&path);
    if !kind.starts_with("text/html") { return Ok((kind, Body::File(f, size))); }
    if size > PAGE { return Err("That page is too big.".into()); }
    let mut b = vec![];
    f.take(PAGE).read_to_end(&mut b).map_err(|e| e.to_string())?;
    let saved = fs::read_to_string(store(data, id)).ok().filter(|s| serde_json::from_str::<HashMap<String, String>>(s).is_ok()).unwrap_or_else(|| "{}".into());
    Ok((kind, Body::Page(dress(&String::from_utf8_lossy(&b), &saved))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sites() {
        for ok in ["api.open-meteo.com", "example.org", "xn--caf-dma.fr"] { assert!(site(ok), "{ok}"); }
        for no in ["localhost", "127.0.0.1", "10.0.0.5", "agentpi.local", "router.lan", "", "a..com", "x.com; script-src *", "x.com/a", "*.com", "[::1]", "A.com", "com"] { assert!(!site(no), "{no}"); }
        let r = rules("http://127.0.0.1:7777", "t", &["a.com".into(), "evil.com; script-src *".into()]);
        assert!(r.contains("connect-src http://127.0.0.1:7777/app/t/ data: blob: https://a.com;") && !r.contains("evil") && !r.contains("allow-same-origin"));
    }
    #[test]
    fn saved_text_stays_text() {
        let p = dress("<!DOCTYPE html><html><HEAD lang=x><title>a</title>", r#"{"a":"</script><script>bad()"}"#);
        assert!(p.starts_with("<!DOCTYPE html><html><HEAD lang=x><script>") && !p.contains("</script><script>bad"));
        assert!(dress("<!doctype html><header>é</header>", "{}").starts_with("<!doctype html><script>"));
        assert!(dress("hi", "{}").ends_with("</script>hi"));
    }
    #[test]
    fn apps_and_their_data() {
        let d = std::env::temp_dir().join(format!("agentos-apps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (projects, data) = (d.join("projects"), d.join("data"));
        fs::create_dir_all(projects.join("timer/.git")).unwrap();
        fs::create_dir_all(projects.join("notes-only")).unwrap();
        fs::write(projects.join("timer/index.html"), "<p>hi").unwrap();
        fs::write(projects.join("timer/.git/config"), "x").unwrap();
        fs::write(d.join("secret.html"), "secret").unwrap();
        std::os::unix::fs::symlink(d.join("secret.html"), projects.join("timer/s.html")).unwrap();
        let f = Files::new(&projects, &data).unwrap();
        let l = list(&f, &HashMap::new(), &HashMap::new());
        assert_eq!(l.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Timer"]);
        fs::write(projects.join("timer/app.json"), r#"{"commands":[{"name":"start","about":"Start\nit","takes":{"seconds":"a number","bad key":"x"}},{"name":"x y"},3]}"#).unwrap();
        let c = commands(&f, "timer");
        assert_eq!(c, [Command { name: "start".into(), about: "Start it".into(), takes: [("seconds".into(), "a number".into())].into() }]);
        assert!(commands(&f, "notes-only").is_empty());
        for p in ["../notes-only", "s.html", ".git/config", "../../secret.html", "nope.js"] { assert!(fetch(&f, &data, "timer", p).is_err(), "{p}"); }
        assert!(save(&f, &data, "timer", br#"{"best":"9"}"#).is_ok());
        for (id, b) in [("notes-only", "{}"), ("../timer", "{}"), ("", "{}"), ("timer", "[1]"), ("timer", r#"{"a":1}"#)] { assert!(save(&f, &data, id, b.as_bytes()).is_err(), "{id} {b}"); }
        let page = |f: &Files| match fetch(f, &data, "timer", "").unwrap().1 { Body::Page(p) => p, _ => panic!() };
        assert!(page(&f).contains(r#"{"best":"9"}"#));
        // Its data goes to the trash with it. A new app of that name starts empty.
        f.trash("timer").unwrap();
        fs::create_dir(projects.join("timer")).unwrap();
        fs::write(projects.join("timer/index.html"), "<p>new").unwrap();
        assert!(!page(&f).contains("best"));
        fs::remove_dir_all(projects.join("timer")).unwrap();
        f.restore(&f.trashed()[0].id).unwrap();
        assert!(page(&f).contains(r#"{"best":"9"}"#) && f.trashed().is_empty());
        fs::remove_dir_all(d).unwrap();
    }
}

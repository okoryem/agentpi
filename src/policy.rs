//! Decides what an agent may do. The screen cannot change these rules.
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

use crate::Perms;

#[derive(Debug, PartialEq)]
pub enum Decision {
    Allow,
    Deny(String),
    /// title, details, and the permission this question belongs to
    Ask(String, String, &'static str),
}

/// True only if `path` really is inside `project`, after following links.
pub fn inside(project: &Path, path: &str) -> bool {
    let Ok(root) = project.canonicalize() else { return false };
    let mut clean = PathBuf::new();
    for part in root.join(path).components() {
        match part {
            Component::ParentDir => { clean.pop(); }
            Component::CurDir => {}
            other => clean.push(other),
        }
    }
    // Walk up to the closest thing that exists, and check where that really is.
    let mut probe = clean.as_path();
    loop {
        if probe.symlink_metadata().is_ok() {
            // A link to nowhere fails here, and is refused.
            return probe.canonicalize().map(|real| real.starts_with(&root)).unwrap_or(false);
        }
        match probe.parent() { Some(up) => probe = up, None => return false }
    }
}

/// Refuses this machine and others on the home network.
fn public(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or("");
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("").to_lowercase();
    let name = host.split(':').next().unwrap_or("").trim_end_matches('.');
    let last = name.rsplit('.').next().unwrap_or("");
    !host.contains('@') && name.contains('.') && last.len() > 1 && last.chars().all(|c| c.is_ascii_alphabetic())
        && !["local", "localhost", "internal", "lan", "home", "arpa"].contains(&last)
}

fn by_level(level: &str, no: &str, ask: Decision) -> Decision {
    match level { "yes" => Decision::Allow, "ask" => ask, _ => Decision::Deny(no.into()) }
}

pub fn decide(project: &Path, perms: &Perms, tool: &str, input: &Value) -> Decision {
    let text = |k: &str| input[k].as_str().unwrap_or("").to_string();
    match tool {
        "Write" | "Edit" | "NotebookEdit" => {
            let path = if tool == "NotebookEdit" { text("notebook_path") } else { text("file_path") };
            if path.is_empty() || !inside(project, &path) {
                return Decision::Deny("You may only change files inside this project.".into());
            }
            let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            by_level(&perms.write, "The user doesn't allow changing files.", Decision::Ask(
                "Can I change files?".into(),
                format!("I'll start with {name}. Your yes covers files inside this project until I finish."), "write"))
        }
        "Read" | "Glob" | "Grep" => {
            let path = if tool == "Read" { text("file_path") } else { text("path") };
            if inside(project, if path.is_empty() { "." } else { &path }) { Decision::Allow }
            else { Decision::Deny("You may only read files inside this project.".into()) }
        }
        "Bash" => {
            let command = text("command");
            let (online, line) = crate::wall::split(&command);
            if online && !["yes", "ask"].contains(&perms.net.as_str()) { return Decision::Deny("The user doesn't allow internet access.".into()); }
            let level = if online && perms.run == "yes" { &perms.net } else { &perms.run };
            by_level(level, "The user doesn't allow running commands.", Decision::Ask(
                if online { "Can I run this command with internet access?" } else { "Can I run this command?" }.into(), line.into(), "run"))
        }
        "WebFetch" if !public(&text("url")) => Decision::Deny("You may only open public web pages.".into()),
        "WebFetch" => by_level(&perms.net, "The user doesn't allow internet access.",
            Decision::Ask("Can I open this web page?".into(), text("url"), "net")),
        "WebSearch" => by_level(&perms.net, "The user doesn't allow internet access.",
            Decision::Ask("Can I search the web?".into(), text("query"), "net")),
        _ => Decision::Deny("That tool isn't available here.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn project(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("agentos-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("proj/sub")).unwrap();
        fs::create_dir_all(p.join("proj-other")).unwrap();
        fs::write(p.join("secret"), "x").unwrap();
        p
    }

    #[test]
    fn paths_stay_inside() {
        let base = project("paths");
        let p = base.join("proj");
        for ok in ["a.txt", "sub/new/deep.txt", "./sub/../a.txt", p.join("a.txt").to_str().unwrap()] {
            assert!(inside(&p, ok), "{ok} should be inside");
        }
        for bad in ["../secret", "sub/../../secret", "/etc/passwd", "../proj-other/a", base.join("proj-other/a").to_str().unwrap()] {
            assert!(!inside(&p, bad), "{bad} should be outside");
        }
        std::os::unix::fs::symlink(base.join("secret"), p.join("link")).unwrap();
        std::os::unix::fs::symlink(&base, p.join("dir")).unwrap();
        std::os::unix::fs::symlink(base.join("nothing"), p.join("dangling")).unwrap();
        for bad in ["link", "dir/secret", "dir/new.txt", "dangling"] {
            assert!(!inside(&p, bad), "{bad} follows a link out");
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn only_public_pages() {
        for ok in ["https://example.com/a", "http://docs.python.org:80/3/"] { assert!(public(ok), "{ok}"); }
        for bad in ["http://127.0.0.1:7777/", "http://localhost/", "http://agentpi.local/", "http://[::1]/", "http://2130706433/", "http://0x7f.1/",
            "http://a.com@127.0.0.1/", "file:///etc/passwd", "http://192.168.1.1/", ""] { assert!(!public(bad), "{bad}"); }
    }

    #[test]
    fn levels_are_respected() {
        let base = project("levels");
        let p = base.join("proj");
        let mut perms = Perms::default();
        let w = json!({"file_path": "a.txt"});
        assert!(matches!(decide(&p, &perms, "Write", &w), Decision::Ask(..)));
        assert!(matches!(decide(&p, &perms, "Bash", &json!({"command": "ls"})), Decision::Ask(..)));
        perms.write = "yes".into();
        assert_eq!(decide(&p, &perms, "Write", &w), Decision::Allow);
        // Even "yes" never reaches outside the project.
        assert!(matches!(decide(&p, &perms, "Write", &json!({"file_path": "/etc/hosts"})), Decision::Deny(_)));
        assert!(matches!(decide(&p, &perms, "Edit", &json!({})), Decision::Deny(_)));
        perms.run = "no".into();
        assert!(matches!(decide(&p, &perms, "Bash", &json!({"command": "ls"})), Decision::Deny(_)));
        perms.run = "yes".into();
        assert_eq!(decide(&p, &perms, "Bash", &json!({"command": "ls"})), Decision::Allow);
        assert!(matches!(decide(&p, &perms, "Bash", &json!({"command": "online ls"})), Decision::Ask(..)));
        perms.net = "nonsense".into();
        assert!(matches!(decide(&p, &perms, "Bash", &json!({"command": "online ls"})), Decision::Deny(_)));
        assert!(matches!(decide(&p, &perms, "WebFetch", &json!({"url": "x"})), Decision::Deny(_)));
        assert!(matches!(decide(&p, &perms, "SomethingNew", &json!({})), Decision::Deny(_)));
        fs::remove_dir_all(base).unwrap();
    }
}

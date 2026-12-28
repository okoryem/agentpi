//! The web browser on the Pi's own monitor: Firefox, in a window over the screen.
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

static OPEN: AtomicUsize = AtomicUsize::new(0);
pub fn running() -> bool { OPEN.load(Ordering::Relaxed) > 0 }

/// Only ordinary web addresses. Never files, settings pages or this computer.
fn address(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    let name = host.split(':').next().unwrap_or("");
    url.len() < 2000 && !url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') && !host.contains('@') && name.contains('.') && !name.starts_with("127.") && name != "0.0.0.0" && !name.ends_with(".localhost")
}

/// `data` and `projects` belong to one person, so sign-ins aren't shared.
pub fn open(url: &str, data: &Path, projects: &Path) -> Result<(), String> {
    if !url.is_empty() && !address(url) { return Err("That isn't a web address I can open.".into()); }
    let run = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "I can't find the Pi's monitor.")?;
    let show = fs::read_to_string(Path::new(&run).join("agentos-display")).map_err(|_| "The browser opens on the Pi's own monitor, and there isn't one right now.")?;
    let show = show.trim();
    if show.contains('/') || !Path::new(&run).join(show).exists() { return Err("The browser opens on the Pi's own monitor, and there isn't one right now.".into()); }
    let me = data.join("firefox");
    fs::create_dir_all(&me).map_err(|e| e.to_string())?;
    // Downloads land where Files can show them.
    let down = projects.join("downloads").to_string_lossy().replace(['\\', '"', '\n'], "");
    let prefs = format!("user_pref(\"browser.download.folderList\", 2);\nuser_pref(\"browser.download.dir\", \"{down}\");\nuser_pref(\"browser.startup.homepage\", \"https://duckduckgo.com/\");\nuser_pref(\"browser.tabs.inTitlebar\", 1);\n");
    fs::write(me.join("user.js"), prefs).map_err(|e| e.to_string())?;
    let mut c = Command::new("firefox-esr");
    c.arg("--profile").arg(&me).env("WAYLAND_DISPLAY", show).env("MOZ_ENABLE_WAYLAND", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if !url.is_empty() { c.arg(url); }
    let mut child = c.spawn().map_err(|_| "The web browser isn't installed yet. Run install-screen.sh to add it.")?;
    OPEN.fetch_add(1, Ordering::Relaxed);
    thread::spawn(move || { let _ = child.wait(); thread::sleep(Duration::from_millis(200)); OPEN.fetch_sub(1, Ordering::Relaxed); });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses() {
        for ok in ["https://example.com", "https://a.b/c?d=e#f", "http://example.com:8080/"] { assert!(super::address(ok), "{ok}"); }
        for no in ["file:///etc/passwd", "about:config", "https://localhost:7777", "http://127.0.0.1:7777/", "--headless", "https://a b.com", "https://a@b.com", "javascript:1", "https://", "HTTPS://x.com\n"] { assert!(!super::address(no), "{no}"); }
    }
}

//! Choosing a Wi-Fi network, through the Pi's NetworkManager.
//! Passwords go to it over a pipe, and are never logged or sent to an AI.
use serde::Serialize;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};

#[derive(Default, Clone, Serialize)]
pub struct Status { pub name: String, pub signal: u8, pub busy: bool, pub message: String }

#[derive(Serialize)]
pub struct Network { pub name: String, pub signal: u8, pub lock: bool, pub saved: bool, pub now: bool, pub ok: bool }

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
fn guard() -> MutexGuard<'static, Option<Status>> { STATUS.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn status() -> Status { guard().clone().unwrap_or_default() }

fn nmcli(args: &[&str], input: Option<&str>) -> Result<String, String> {
    let mut c = Command::new("nmcli").args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|_| "Wi-Fi isn't available on this computer.".to_string())?;
    let mut stdin = c.stdin.take().expect("piped");
    if let Some(text) = input { let _ = writeln!(stdin, "{text}"); }
    drop(stdin);
    let out = c.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// nmcli separates fields with ":" and writes a real one as "\:".
fn fields(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut chars) = (vec![], String::new(), line.chars());
    while let Some(c) = chars.next() {
        match c { '\\' => cur.extend(chars.next()), ':' => out.push(std::mem::take(&mut cur)), c => cur.push(c) }
    }
    out.push(cur);
    out
}

fn parse(text: &str, saved: &[String]) -> Vec<Network> {
    let mut all: Vec<Network> = vec![];
    for line in text.lines() {
        let f = fields(line);
        let [used, name, signal, security] = &f[..] else { continue };
        if name.is_empty() { continue; }
        let n = Network { name: name.clone(), signal: signal.parse().unwrap_or(0), lock: !security.is_empty() && security != "--", saved: saved.contains(name),
            now: used == "*", ok: !security.contains("802.1X") && !security.contains("WEP") };
        match all.iter_mut().find(|x| x.name == n.name) {
            Some(x) => { x.now |= n.now; if n.signal > x.signal { x.signal = n.signal; } }
            None => all.push(n),
        }
    }
    all.sort_by_key(|n| (!n.now, std::cmp::Reverse(n.signal)));
    all.truncate(30);
    all
}

/// Every remembered Wi-Fi network: its id and its name.
fn remembered() -> Vec<(String, String)> {
    let list = nmcli(&["-t", "-f", "UUID,TYPE", "connection", "show"], None).unwrap_or_default();
    list.lines().filter_map(|l| l.strip_suffix(":802-11-wireless")).filter_map(|id| {
        let name = nmcli(&["-e", "no", "-g", "802-11-wireless.ssid", "connection", "show", id], None).ok()?;
        Some((id.to_string(), name.trim_end_matches('\n').to_string()))
    }).collect()
}

const LIST: [&str; 7] = ["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan"];

pub fn list() -> Result<Vec<Network>, String> {
    let saved: Vec<String> = remembered().into_iter().map(|r| r.1).collect();
    let scan = |how| { let mut a = LIST.to_vec(); a.push(how); nmcli(&a, None) };
    let out = scan("yes").or_else(|_| scan("no"))?;
    Ok(parse(&out, &saved))
}

pub fn refresh() {
    let mut args = LIST.to_vec();
    args.push("no");
    let now = nmcli(&args, None).ok().and_then(|t| parse(&t, &[]).into_iter().find(|n| n.now));
    let mut g = guard();
    let s = g.get_or_insert_with(Status::default);
    s.now(now.map(|n| (n.name, n.signal)).unwrap_or_default());
}

impl Status {
    /// Once the network changes by itself, the last message is out of date.
    fn now(&mut self, (name, signal): (String, u8)) {
        if !self.busy && self.name != name { self.message.clear(); }
        (self.name, self.signal) = (name, signal);
    }
}

pub fn watch() { loop { refresh(); std::thread::sleep(std::time::Duration::from_secs(10)); } }

pub fn check(name: &str, password: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 32 || name.chars().any(char::is_control) { return Err("That network name isn't right.".into()); }
    if password.chars().any(char::is_control) { return Err("That password has a character I can't use.".into()); }
    if !password.is_empty() && !(8..=64).contains(&password.len()) { return Err("Wi-Fi passwords have at least 8 characters.".into()); }
    Ok(())
}

/// Starts joining in the background, because this may cut off whoever asked.
pub fn join(name: String, password: String) -> Result<(), String> {
    check(&name, &password)?;
    {
        let mut g = guard();
        let s = g.get_or_insert_with(Status::default);
        if s.busy { return Err("I'm already connecting to a network.".into()); }
        s.busy = true;
        s.message = format!("Connecting to {name}…");
    }
    std::thread::spawn(move || {
        let message = connect(&name, &password);
        refresh();
        let mut g = guard();
        let s = g.get_or_insert_with(Status::default);
        s.busy = false;
        s.message = message;
    });
    Ok(())
}

fn connect(name: &str, password: &str) -> String {
    let known = remembered();
    let active = nmcli(&["-t", "-f", "UUID,TYPE", "connection", "show", "--active"], None).unwrap_or_default();
    let before = active.lines().find_map(|l| l.strip_suffix(":802-11-wireless")).map(String::from);
    let old = |id: &str| known.iter().find(|k| k.0 == id).map(|k| k.1.clone()).unwrap_or_default();
    let result = match known.iter().find(|k| k.1 == name) {
        Some((id, _)) if password.is_empty() => nmcli(&["--wait", "40", "connection", "up", id], None),
        _ => {
            // A new entry of its own, so a wrong password can't spoil a saved one.
            let label = format!("agentos new {name}");
            let r = nmcli(&["--ask", "--wait", "40", "device", "wifi", "connect", name, "name", &label], Some(password));
            let ids = |n: &str| nmcli(&["-t", "-f", "UUID,NAME", "connection", "show"], None).unwrap_or_default().lines().map(fields).filter(|f| f.len() == 2 && f[1] == n).map(|f| f[0].clone()).collect::<Vec<_>>();
            for id in ids(&label) {
                let _ = if r.is_ok() { nmcli(&["connection", "modify", &id, "connection.id", &format!("agentos {name}")], None) } else { nmcli(&["connection", "delete", &id], None) };
            }
            r
        }
    };
    match result {
        Ok(_) => match nmcli(&["networking", "connectivity", "check"], None).unwrap_or_default().trim() {
            "full" => format!("Connected to {name}."),
            "portal" => format!("Connected to {name}, but it wants you to sign in on a web page, which I can't open yet."),
            _ => format!("Connected to {name}, but it has no internet."),
        },
        Err(why) => {
            eprintln!("wifi: could not join: {}", why.lines().next().unwrap_or(""));
            let hint = if why.contains("No network with SSID") { "It's out of range." } else { "Check the password and try again." };
            let back = before.filter(|id| (0..3).any(|_| nmcli(&["--wait", "30", "connection", "up", id], None).is_ok()));
            match back { Some(id) => format!("Couldn't connect to {name}. {hint} You're back on {}.", old(&id)), None => format!("Couldn't connect to {name}. {hint}") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_network_lists() {
        let n = parse("*:Home:63:WPA2 WPA3\n :Home:80:WPA2\n :Caf\\:e \\\\ 1:40:\n ::90:WPA2\n :Work:70:WPA2 802.1X\n", &["Work".into()]);
        assert_eq!(n.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Home", "Work", "Caf:e \\ 1"]);
        assert!(n[0].now && n[0].signal == 80 && n[0].lock && n[0].ok);
        assert!(n[1].saved && !n[1].ok);
        assert!(!n[2].lock);
    }
    #[test]
    fn old_messages_go_away() {
        let mut s = Status { name: "Cafe".into(), signal: 50, busy: false, message: "Connected to Cafe.".into() };
        s.now(("Cafe".into(), 60));
        assert_eq!(s.message, "Connected to Cafe.");
        s.now(("Home".into(), 80));
        assert!(s.message.is_empty() && s.name == "Home");
        s = Status { busy: true, message: "Connecting to Cafe…".into(), ..s };
        s.now(("".into(), 0));
        assert_eq!(s.message, "Connecting to Cafe…");
    }
    #[test]
    fn refuses_bad_input() {
        assert!(check("Home", "").is_ok() && check("Home", "longenough").is_ok());
        for (n, p) in [("", ""), ("Home", "short"), ("Home", "two\nlines!"), ("a\nb", ""), (&"x".repeat(33)[..], "")] { assert!(check(n, p).is_err()); }
    }
}

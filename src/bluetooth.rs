//! Finding and connecting Bluetooth speakers, headphones, keyboards and mice.
//! bluetoothctl's exit codes can't be trusted, so every step is checked after.
use crate::sound;
use serde::Serialize;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default, Clone, Serialize)]
pub struct Status { pub busy: bool, pub message: String }
#[derive(Serialize, PartialEq, Debug, Clone)]
pub struct Device { pub id: String, pub name: String, pub kind: &'static str, pub paired: bool, pub connected: bool }

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
fn guard() -> MutexGuard<'static, Option<Status>> { STATUS.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn status() -> Status { guard().clone().unwrap_or_default() }

fn ctl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("bluetoothctl").args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).output().map_err(|_| "Bluetooth isn't available on this computer.".to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
fn search(seconds: &str) -> Option<Child> {
    Command::new("bluetoothctl").args(["--timeout", seconds, "scan", "on"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

fn is_id(id: &str) -> bool {
    id.len() == 17 && id.split(':').count() == 6 && id.split(':').all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn parse(id: &str, info: &str) -> Option<Device> {
    let get = |k: &str| info.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix(": ")).unwrap_or("").trim();
    let icon = get("Icon");
    let kind = match icon {
        "input-keyboard" => "Keyboard",
        "input-mouse" | "input-tablet" => "Mouse",
        "input-gaming" => "Game controller",
        "audio-headset" | "audio-headphones" => "Headphones",
        i if i.starts_with("audio-") => "Speaker",
        _ => return None,
    };
    let name: String = get("Alias").chars().filter(|c| !c.is_control()).take(60).collect();
    // Devices without a real name use their address, like AA-BB-CC-DD-EE-FF.
    if name.is_empty() || is_id(&name.replace('-', ":")) { return None; }
    Some(Device { id: id.into(), name, kind, paired: get("Paired") == "yes", connected: get("Connected") == "yes" })
}

fn device(id: &str) -> Option<Device> { parse(id, &ctl(&["info", id]).ok()?) }

pub fn list(look: bool) -> Result<Vec<Device>, String> {
    if !ctl(&["show"])?.contains("Powered: yes") { return Err("Bluetooth is off. Run install-sound.sh to turn it on.".into()); }
    if look { if let Some(mut c) = search("8") { let _ = c.wait(); } }
    let mut all: Vec<Device> = ctl(&["devices"])?.lines().filter_map(|l| l.strip_prefix("Device ")?.split(' ').next().map(String::from)).filter(|i| is_id(i)).filter_map(|i| device(&i)).collect();
    all.sort_by(|a, b| (!a.connected, !a.paired, &a.name).cmp(&(!b.connected, !b.paired, &b.name)));
    all.truncate(30);
    Ok(all)
}

/// `what` is "connect", "disconnect" or "forget". Runs in the background.
pub fn act(what: &'static str, id: String) -> Result<String, String> {
    if !is_id(&id) { return Err("That isn't a Bluetooth device.".into()); }
    let d = device(&id).ok_or("That device isn't nearby any more. Search again.")?;
    let doing = format!("{} {}…", match what { "connect" => "Connecting to", "disconnect" => "Disconnecting", _ => "Forgetting" }, d.name);
    {
        let mut g = guard();
        let s = g.get_or_insert_with(Status::default);
        if s.busy { return Err("I'm still working on the last device.".into()); }
        *s = Status { busy: true, message: doing.clone() };
    }
    std::thread::spawn(move || {
        let message = match what {
            "connect" => connect(&d),
            "disconnect" => { let _ = ctl(&["--timeout", "10", "disconnect", &d.id]); if device(&d.id).is_some_and(|x| x.connected) { format!("Couldn't disconnect {}.", d.name) } else { format!("Disconnected {}.", d.name) } }
            _ => { let _ = ctl(&["--timeout", "10", "remove", &d.id]); if device(&d.id).is_some_and(|x| x.paired) { format!("Couldn't forget {}.", d.name) } else { format!("Forgot {}.", d.name) } }
        };
        *guard() = Some(Status { busy: false, message });
    });
    Ok(doing)
}

fn connect(d: &Device) -> String {
    let now = || device(&d.id);
    if !d.paired {
        // It has to stay in view while pairing, so keep searching.
        let looking = search("40");
        let start = Instant::now();
        while now().is_none() && start.elapsed() < Duration::from_secs(12) { std::thread::sleep(Duration::from_millis(500)); }
        // Without this the Pi pairs, then forgets the device straight away.
        let _ = ctl(&["pairable", "on"]);
        let said = ctl(&["--agent", "NoInputNoOutput", "--timeout", "25", "pair", &d.id]).unwrap_or_default();
        let _ = ctl(&["pairable", "off"]);
        if let Some(mut c) = looking { let _ = c.kill(); let _ = c.wait(); }
        if !now().is_some_and(|x| x.paired) {
            eprintln!("bluetooth: could not pair: {}", said.lines().rev().find(|l| l.contains("Failed")).unwrap_or("no reason given").trim());
            let _ = ctl(&["--timeout", "5", "remove", &d.id]);
            return format!("Couldn't pair with {}. Put it in pairing mode, keep it close, and try again.", d.name);
        }
        // Lets it reconnect by itself next time.
        let _ = ctl(&["--timeout", "5", "trust", &d.id]);
    }
    for _ in 0..2 {
        if now().is_some_and(|x| x.connected) { break; }
        let _ = ctl(&["--timeout", "15", "connect", &d.id]);
    }
    if !now().is_some_and(|x| x.connected) { return format!("Couldn't connect to {}. Check that it's on and nearby.", d.name); }
    if !matches!(d.kind, "Headphones" | "Speaker") { return format!("Connected to {}.", d.name); }
    let tag = d.id.replace(':', "_");
    for _ in 0..16 {
        if let Some(o) = sound::status().ok().and_then(|s| s.outputs.into_iter().find(|o| o.id.starts_with("bluez_") && o.id.contains(&tag))) {
            if sound::output(&o.id).is_ok() { return format!("Connected. Sound now plays on {}.", d.name); }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    format!("Connected to {}, but I can't play sound on it.", d.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_useful_devices() {
        let id = "AA:BB:CC:DD:EE:FF";
        let i = |icon: &str, alias: &str| format!("Device {id} (public)\n\tName: x\n\tAlias: {alias}\n\tIcon: {icon}\n\tPaired: yes\n\tConnected: no\n");
        assert_eq!(parse(id, &i("audio-headset", "My: Buds")), Some(Device { id: id.into(), name: "My: Buds".into(), kind: "Headphones", paired: true, connected: false }));
        assert_eq!(parse(id, &i("input-keyboard", "Keys")).unwrap().kind, "Keyboard");
        assert_eq!(parse(id, &i("audio-card", "Box")).unwrap().kind, "Speaker");
        assert!(parse(id, &i("phone", "Somebody")).is_none() && parse(id, &i("audio-card", "AA-BB-CC-DD-EE-FF")).is_none());
    }
    #[test]
    fn ids_are_strict() {
        assert!(is_id("AA:BB:cc:00:11:22"));
        for x in ["", "--help", "AA:BB:CC:DD:EE", "AA:BB:CC:DD:EE:GG", "AA:BB:CC:DD:EE:F; ls"] { assert!(!is_id(x), "{x}"); }
    }
}

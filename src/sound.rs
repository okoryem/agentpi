//! The Pi's own volume, mute and choice of speaker, through PipeWire.
use serde::Serialize;
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

const OFF: &str = "Sound isn't set up yet. Run install-sound.sh first.";

#[derive(Serialize, PartialEq, Debug)]
pub struct Output { pub id: String, pub name: String, pub now: bool }
#[derive(Serialize, PartialEq, Debug)]
pub struct Sound { pub volume: u8, pub muted: bool, pub outputs: Vec<Output> }

fn pactl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("pactl").args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).output().map_err(|_| OFF.to_string())?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(OFF.into()) }
}

fn friendly(id: &str, about: &str) -> String {
    let l = format!("{id} {about}").to_lowercase();
    if l.contains("bluez") { about.into() } else if l.contains("hdmi") { "Monitor".into() }
    else if l.contains("headphone") || l.contains("bcm2835") || l.contains("mailbox") { "Headphone jack".into() } else { about.into() }
}

fn parse(sinks: &str, current: &str) -> Result<Sound, String> {
    let all: Value = serde_json::from_str(sinks).map_err(|_| OFF.to_string())?;
    let mut s = Sound { volume: 0, muted: false, outputs: vec![] };
    for x in all.as_array().into_iter().flatten() {
        let id = x["name"].as_str().unwrap_or("");
        if id.is_empty() || id == "auto_null" { continue; }
        let now = id == current;
        // A monitor's sound is listed even with no monitor plugged in.
        let ports = x["ports"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if !now && !ports.is_empty() && ports.iter().all(|p| p["availability"] == "not available") { continue; }
        if now {
            s.muted = x["mute"] == true;
            s.volume = x["volume"].as_object().and_then(|v| v.values().filter_map(|c| c["value_percent"].as_str()?.trim().trim_end_matches('%').parse::<u32>().ok()).max()).unwrap_or(0).min(100) as u8;
        }
        s.outputs.push(Output { id: id.into(), name: friendly(id, x["description"].as_str().unwrap_or(id)), now });
    }
    if s.outputs.is_empty() { return Err("I can't find anywhere to play sound.".into()); }
    Ok(s)
}

pub fn status() -> Result<Sound, String> {
    parse(&pactl(&["-f", "json", "list", "sinks"])?, pactl(&["get-default-sink"])?.trim())
}

/// `change` is "up", "down", "mute", "unmute", or a number from 0 to 100.
pub fn set(change: &str) -> Result<Sound, String> {
    let now = status()?;
    let level = match change {
        "mute" | "unmute" => None,
        "up" => Some((now.volume + 10).min(100)),
        "down" => Some(now.volume.saturating_sub(10)),
        n => Some(n.parse::<u8>().ok().filter(|n| *n <= 100).ok_or("Volume goes from 0 to 100.")?),
    };
    if let Some(v) = level { pactl(&["set-sink-volume", "@DEFAULT_SINK@", &format!("{v}%")])?; }
    // Turning the sound down shouldn't unmute it.
    if change != "down" { pactl(&["set-sink-mute", "@DEFAULT_SINK@", if change == "mute" { "1" } else { "0" }])?; }
    status()
}

pub fn output(id: &str) -> Result<Sound, String> {
    if !status()?.outputs.iter().any(|o| o.id == id) { return Err("That speaker isn't there any more.".into()); }
    pactl(&["set-default-sink", id])?;
    status()
}

/// Two soft notes, made here so there's no sound file to carry around.
fn chime() -> Vec<u8> {
    let rate = 48_000u32;
    let mut pcm = Vec::new();
    for (hz, len) in [(523.25f32, 0.35f32), (783.99, 0.7)] {
        for i in 0..(rate as f32 * len) as u32 {
            let t = i as f32 / rate as f32;
            let fade = (t / 0.01).min(1.0) * (1.0 - t / len).powi(2);
            let v = ((t * hz * std::f32::consts::TAU).sin() * fade * 9000.0) as i16;
            for _ in 0..2 { pcm.extend(v.to_le_bytes()); }
        }
    }
    pcm
}

pub fn test() -> Result<Sound, String> {
    let s = status()?;
    std::thread::spawn(|| {
        let c = Command::new("timeout").args(["10", "aplay", "-q", "-t", "raw", "-f", "S16_LE", "-r", "48000", "-c", "2", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
        if let Ok(mut c) = c { if let Some(mut i) = c.stdin.take() { let _ = i.write_all(&chime()); } let _ = c.wait(); }
    });
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_speakers() {
        let j = r#"[{"name":"alsa_output.platform-fe00b840.mailbox.stereo-fallback","description":"Built-in Audio Stereo","mute":true,"volume":{"front-left":{"value_percent":"40%"},"front-right":{"value_percent":"42%"}},"ports":[]},
          {"name":"alsa_output.platform-fef00700.hdmi.hdmi-stereo","description":"Built-in Audio Digital Stereo (HDMI)","mute":false,"volume":{},"ports":[{"availability":"not available"}]},
          {"name":"bluez_output.AA","description":"Kitchen Speaker","mute":false,"volume":{},"ports":[{"availability":"available"}]}]"#;
        let s = parse(j, "alsa_output.platform-fe00b840.mailbox.stereo-fallback").unwrap();
        assert_eq!((s.volume, s.muted), (42, true));
        assert_eq!(s.outputs.iter().map(|o| (o.name.as_str(), o.now)).collect::<Vec<_>>(), [("Headphone jack", true), ("Kitchen Speaker", false)]);
        assert!(parse(r#"[{"name":"auto_null"}]"#, "auto_null").is_err() && parse("oops", "").is_err());
    }
}

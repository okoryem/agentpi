//! Speech to text, by the Whisper model running on this computer.
//! The sound is never saved, and goes nowhere else.
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const PORT: u16 = 7779;
/// 30 seconds of 16,000 Hz, 16-bit, one-channel sound, plus the 44-byte header.
pub const MAX: usize = 44 + 30 * 32_000;

fn check(wav: &[u8]) -> Result<f32, String> {
    let n = |at: usize| u32::from_le_bytes([wav[at], wav[at + 1], wav[at + 2], wav[at + 3]]);
    if wav.len() < 44 || &wav[..4] != b"RIFF" || &wav[8..16] != b"WAVEfmt " || n(20) != 0x0001_0001 || n(24) != 16_000 || wav[34] != 16 { return Err("I can't read that recording.".into()); }
    if wav.len() > MAX { return Err("That was too long. Keep it under 30 seconds.".into()); }
    Ok((wav.len() - 44) as f32 / 32_000.0)
}

/// Whisper writes sounds as "[MUSIC]" or "(coughs)". Those aren't words.
fn tidy(text: &str) -> String {
    let (mut out, mut depth) = (String::new(), 0usize);
    for c in text.chars() {
        match c { '[' | '(' => depth += 1, ']' | ')' => depth = depth.saturating_sub(1), c if depth == 0 => out.push(if c.is_control() { ' ' } else { c }), _ => {} }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_string()
}

/// `names` helps it spell the user's own agents correctly.
pub fn hear(wav: &[u8], names: &[String]) -> Result<String, String> {
    let seconds = check(wav)?;
    // Whisper normally works through 30 seconds every time. Short requests need less.
    let window = ((seconds * 50.0) as u32 + 128).clamp(512, 1500);
    let hint = format!("Agentpi, connect to Wi-Fi. Undo that. Claude. {}", names.iter().take(8).map(|n| format!("{n}. ")).collect::<String>());
    let cut = "agentos-voice-7f3a91c2d4";
    let mut body = Vec::with_capacity(wav.len() + 1024);
    for (k, v) in [("audio_ctx", window.to_string()), ("prompt", hint), ("temperature", "0.0".into()), ("response_format", "json".into())] {
        let _ = write!(body, "--{cut}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n");
    }
    let _ = write!(body, "--{cut}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"v.wav\"\r\nContent-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(wav);
    let _ = write!(body, "\r\n--{cut}--\r\n");
    let go = || -> std::io::Result<String> {
        let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(60)))?;
        write!(s, "POST /inference HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Type: multipart/form-data; boundary={cut}\r\nContent-Length: {}\r\n\r\n", body.len())?;
        s.write_all(&body)?;
        let mut out = String::new();
        s.take(1 << 16).read_to_string(&mut out)?;
        Ok(out)
    };
    let out = go().map_err(|_| "Voice isn't ready. Run install-voice.sh to set it up.".to_string())?;
    let v: Value = out.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
    v["text"].as_str().map(tidy).ok_or("I couldn't turn that into words.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_words_are_kept() {
        assert_eq!(tidy(" [BLANK_AUDIO]\n"), "");
        assert_eq!(tidy(" Put up a clock.\n (coughs) Please."), "Put up a clock. Please");
        assert_eq!(tidy(" What's running?"), "What's running?");
    }
    #[test]
    fn only_the_right_recordings() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        w.extend(16_000u32.to_le_bytes()); w.extend(32_000u32.to_le_bytes()); w.extend([2, 0, 16, 0]); w.extend(b"data\0\0\0\0");
        w.resize(44 + 32_000, 0);
        assert_eq!(check(&w), Ok(1.0));
        w.resize(MAX + 1, 0);
        assert!(check(&w).is_err() && check(b"hello").is_err() && check(&[0; 60]).is_err());
    }
}

//! What the computer is busy with right now.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::process::Command;

fn number(file: &str, name: &str) -> Option<f64> { file.lines().find(|l| l.starts_with(name))?.split_whitespace().nth(1)?.parse().ok() }

/// Memory in MB for each group of programs, found by the systemd unit they run in.
fn memory(units: &[(String, String)]) -> HashMap<String, f64> {
    let mut all = HashMap::new();
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let p = e.path();
        if !e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) { continue; }
        let Ok(group) = fs::read_to_string(p.join("cgroup")) else { continue };
        let Some((name, _)) = units.iter().find(|(_, u)| group.trim_end().split('/').any(|g| g == u)) else { continue };
        // Pss shares out memory that several programs use together.
        let kb = fs::read_to_string(p.join("smaps_rollup")).ok().and_then(|s| number(&s, "Pss:")).or_else(|| number(&fs::read_to_string(p.join("status")).ok()?, "VmRSS:"));
        *all.entry(name.clone()).or_insert(0.0) += kb.unwrap_or(0.0) / 1024.0;
    }
    all
}

/// `agents` holds each working agent's name and unit.
pub fn now(agents: Vec<(String, String)>, browser: bool) -> Value {
    let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let gb = |n: &str| number(&mem, n).map(|k| (k / 104857.6).round() / 10.0);
    let load = fs::read_to_string("/proc/loadavg").ok().and_then(|l| l.split(' ').next()?.parse::<f64>().ok());
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    let up = fs::read_to_string("/proc/uptime").ok().and_then(|u| u.split('.').next()?.parse::<u64>().ok());
    let disk = Command::new("df").args(["-B1", "--output=avail,size", "/"]).output().ok().and_then(|o| {
        let t = String::from_utf8_lossy(&o.stdout).lines().nth(1)?.split_whitespace().filter_map(|n| n.parse::<f64>().ok()).map(|b| (b / 1e9).round()).collect::<Vec<_>>();
        (t.len() == 2).then_some(t) });
    let mut units: Vec<(String, String)> = agents;
    let named = units.len();
    for (n, u) in [("Built-in AI", "agentos-ai.service"), ("Speech recognition", "agentos-voice.service"), (if browser { "This screen and the browser" } else { "This screen" }, "agentos.service"), ("The monitor", "agentos-screen.service")] { units.push((n.into(), u.into())); }
    let used = memory(&units);
    let rows: Vec<Value> = units.iter().enumerate().filter(|(i, u)| *i < named || used.contains_key(&u.0)).map(|(_, u)| json!({"name": u.0, "mb": used.get(&u.0).map(|m| m.round())})).collect();
    json!({"busy": load.map(|l| (l / cores * 100.0).round().min(100.0)), "free": gb("MemAvailable"), "total": gb("MemTotal"), "disk": disk, "up": up, "rows": rows})
}

//! The small built-in AI. It turns a request into one command from a fixed
//! list. It never runs anything: the screen shows its pick and asks you.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const PORT: u16 = 7778;

const PROMPT: &str = r#"You control a small computer. Turn the user's request into exactly one command, written as JSON.

Commands:
agent.start - have an AI agent build, write, fix or research something
agent.list - say which agents are working or need the user
agent.stop agent - stop an agent that is working
changes.show agent - show what an agent changed
changes.undo agent - take back an agent's changes to files
changes.restore agent - bring back changes that were undone
project.list - list the user's projects
permission.set agent area level - area: files, commands, internet. level: yes, ask, no
system.status - temperature and free memory
screen.set setting value - change how the screen looks. setting: background, buttons, glass, bar, panel, clock, text
screen.undo - take back the last change to the screen
model.install name - install or connect a stronger AI: claude, openai, google, grok
wifi.connect - join a wireless network
answer - the user is chatting or asking a general question, so no command is needed
unclear - the request is too vague, or this computer has no command for it

Examples:
"put the clock on" -> {"cmd":"screen.set","setting":"clock","value":"on"}
"write me a haiku generator" -> {"cmd":"agent.start"}
"let the quiz game run commands without asking" -> {"cmd":"permission.set","agent":"Quiz game","area":"commands","level":"yes"}
"do the thing" -> {"cmd":"unclear"}

Agents now: "#;

/// The only shapes the AI is able to produce. Agent commands need a real agent.
fn schema(agents: &[String]) -> Value {
    let one = |v: &[&str]| json!({"type": "string", "enum": v});
    let cmd = |name: &str, extra: &[(&str, Value)]| {
        let mut props = json!({"cmd": {"const": name}});
        let mut need = vec!["cmd"];
        for (k, v) in extra { props[*k] = v.clone(); need.push(k); }
        json!({"type": "object", "properties": props, "required": need, "additionalProperties": false})
    };
    let mut all: Vec<Value> = ["agent.start", "agent.list", "project.list", "system.status", "screen.undo", "wifi.connect", "answer", "unclear"].iter().map(|c| cmd(c, &[])).collect();
    all.push(cmd("screen.set", &[("setting", one(&["background", "buttons", "glass", "bar", "panel", "clock", "text"])), ("value", json!({"type": "string", "maxLength": 16}))]));
    all.push(cmd("model.install", &[("name", one(&["claude", "openai", "google", "grok"]))]));
    if !agents.is_empty() {
        let agent = || ("agent", json!({"type": "string", "enum": agents}));
        for c in ["agent.stop", "changes.show", "changes.undo", "changes.restore"] { all.push(cmd(c, &[agent()])); }
        all.push(cmd("permission.set", &[agent(), ("area", one(&["files", "commands", "internet"])), ("level", one(&["yes", "ask", "no"]))]));
    }
    json!({"oneOf": all})
}

fn chat(messages: Value, limit: u32, schema: Option<Value>, wait: u64) -> Result<String, String> {
    let mut body = json!({"messages": messages, "temperature": 0, "max_tokens": limit, "cache_prompt": true, "chat_template_kwargs": {"enable_thinking": false}});
    if let Some(s) = schema { body["response_format"] = json!({"type": "json_schema", "json_schema": {"name": "command", "schema": s}}); }
    let body = body.to_string();
    let go = || -> std::io::Result<String> {
        let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORT)), Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(wait)))?;
        write!(s, "POST /v1/chat/completions HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())?;
        let mut out = String::new();
        s.take(1 << 20).read_to_string(&mut out)?;
        Ok(out)
    };
    let out = go().map_err(|_| "The built-in AI isn't ready.".to_string())?;
    let v: Value = out.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
    v["choices"][0]["message"]["content"].as_str().map(|s| s.trim().to_string()).ok_or("The built-in AI isn't ready.".into())
}

/// `agents` holds each agent's name and what it's doing.
pub fn understand(text: &str, agents: &[(String, String)], wait: u64) -> Result<Value, String> {
    let names: Vec<String> = agents.iter().map(|a| a.0.clone()).collect();
    let now = if agents.is_empty() { "none".into() } else { agents.iter().map(|(n, s)| format!("{n} ({s})")).collect::<Vec<_>>().join(", ") };
    let mut messages = json!([{"role": "system", "content": format!("{PROMPT}{now}.")}, {"role": "user", "content": text}]);
    let raw = chat(messages.clone(), 60, Some(schema(&names)), wait)?;
    let mut pick: Value = serde_json::from_str(&raw).unwrap_or(json!({"cmd": "unclear"}));
    if pick["cmd"] == "answer" {
        let m = messages.as_array_mut().expect("a list");
        m.push(json!({"role": "assistant", "content": raw}));
        m.push(json!({"role": "user", "content": "Now reply to me in one short, friendly sentence. If you don't know, say so."}));
        pick["text"] = json!(chat(messages, 50, None, wait)?);
    }
    Ok(pick)
}

/// Reading the instructions takes a while the first time, so do it at startup.
pub fn warm_up() {
    for _ in 0..60 {
        if understand("hello", &[], 120).is_ok() { println!("built-in AI is ready"); return; }
        std::thread::sleep(Duration::from_secs(3));
    }
    println!("built-in AI is off");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_comes_first_and_agents_must_exist() {
        let s = schema(&[]).to_string();
        assert!(!s.contains("agent.stop") && !s.contains("permission.set"));
        let s = schema(&["Quiz game".into()]);
        let p = s["oneOf"].as_array().unwrap().iter().find(|c| c["properties"]["cmd"]["const"] == "permission.set").unwrap();
        // The AI writes fields in this order, so the command has to lead.
        assert_eq!(p["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["cmd", "agent", "area", "level"]);
    }
}

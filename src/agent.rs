//! Runs Claude Code and passes its questions to you.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;

use crate::policy::{decide, Decision};
use crate::wall::wrap;
use crate::{Agent, App, Live, Question};

const RULES: &str = "You are an agent inside a small operating system on a Raspberry Pi. Work only inside the current folder. \
Use the file tools to change files, and shell commands only when needed, because each one asks the user. \
Commands start in the project folder each time, see only that folder and system programs, and have no internet. \
If a command truly needs the internet, start it with the word online, like: online pip download x. \
Anything installed must go inside the project, for example in a Python venv, because the home folder is wiped after each command. \
When asked for an app, a game or a tool to use, make it a web app: put index.html at the top of the project, with any scripts, styles and pictures as files beside it. \
The person then opens it by name on their screen, in a frame about 1200 by 700 but sometimes as small as a phone. \
It must work with no internet, so no CDNs, web fonts or outside libraries. localStorage works there, up to 1 MB, so use it to remember things. \
alert, confirm, prompt, pop-up windows, downloads, the camera and the microphone don't work there, so ask and answer inside the page. \
Only if the app needs live information, use fetch with an https address that allows any website and needs no key. The person is asked to allow each site when the app first uses it, so show a clear message until it works. \
The person mostly talks to a main AI, which works the app for them, so build every app for it too. List everything the app can do in app.json beside index.html, like \
{\"commands\":[{\"name\":\"start\",\"about\":\"Start a countdown\",\"takes\":{\"seconds\":\"whole number, 1 or more\"}},{\"name\":\"left\",\"about\":\"Say how much time is left\"}]}. \
In the page's script, when it loads, connect each one with agentos.on('start', ({seconds}) => { ...; return 'Timer set for 30 seconds.' }). \
A command does the whole job in one step, takes plain values, checks them, updates the page the same way the buttons do, and returns a short sentence that is read aloud, or throws an Error with a clear message. \
Cover both doing things and asking about them, and use at most 20. agentos only exists there, so test for it with window.agentos. When you change an app, keep its commands up to date, and add them if it has none. \
Use real buttons and inputs with clear labels too. \
Make it look good on its own, with large, readable controls that work by mouse, touch and keyboard. Don't tell them to open a file or start a server: they just say open and its name. \
Finish with one or two short plain sentences saying what you made and how to use it.";

/// Without this, Claude Code runs commands it thinks are harmless without asking.
const ASK_EVERYTHING: &str = r#"{"permissions":{"ask":["Bash","Read","Write","Edit","NotebookEdit","Glob","Grep","WebFetch","WebSearch"]}}"#;

/// Each agent gets its own systemd scope, which holds everything it starts.
pub fn scope(app: &App, id: &str) -> String { format!("agentos-agent-{}-{id}.scope", app.who) }

pub fn kill_scope(name: &str) {
    let _ = Command::new("systemctl").args(["--user", "kill", "--signal=KILL", name]).stderr(Stdio::null()).status();
}

fn send(app: &App, id: &str, msg: &Value) {
    let mut live = app.live.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(input) = live.get_mut(id).and_then(|l| l.stdin.as_mut()) {
        if writeln!(input, "{msg}").and_then(|_| input.flush()).is_err() { eprintln!("{id}: Claude stopped listening"); }
    }
}

pub fn reply(app: &App, id: &str, request: &str, answer: Result<Value, String>) {
    let r = match answer {
        Ok(input) => json!({"behavior": "allow", "updatedInput": input}),
        Err(why) => json!({"behavior": "deny", "message": why}),
    };
    send(app, id, &json!({"type": "control_response", "response": {"subtype": "success", "request_id": request, "response": r}}));
}

/// Stops the agent and anything it started.
pub fn kill(app: &App, id: &str) {
    let live = app.live.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = live.get(id) {
        // Covers the moment before the scope exists.
        let _ = Command::new("kill").args(["-KILL", &l.pid.to_string()]).stderr(Stdio::null()).status();
        kill_scope(&scope(app, id));
    }
}

/// Saves what the agent changed, so it can be shown and undone.
pub fn record(app: &App, a: &mut Agent) {
    let u = app.undo(&a.project);
    match u.snapshot("after").and_then(|after| u.files(&a.before, &after).map(|f| (after, f))) {
        Ok((after, files)) => { a.after = after; a.files = files; }
        Err(e) => { eprintln!("{}: no snapshot: {e}", a.id); a.result += " (I couldn't save an undo point.)"; }
    }
}

fn describe(tool: &str, input: &Value) -> String {
    let file = |k: &str| Path::new(input[k].as_str().unwrap_or("")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let short = |k: &str| input[k].as_str().unwrap_or("").chars().take(80).collect::<String>();
    match tool {
        "Write" => format!("Write {}", file("file_path")),
        "Edit" => format!("Edit {}", file("file_path")),
        "Read" => format!("Read {}", file("file_path")),
        "Bash" => { let d = short("description"); if d.is_empty() { format!("Run {}", short("command")) } else { d } }
        "WebSearch" => format!("Search the web for {}", short("query")),
        "WebFetch" => format!("Open {}", short("url")),
        "Glob" | "Grep" => "Look through the files".into(),
        t => t.into(),
    }
}

pub fn start(app: Arc<App>, a: Agent) { thread::spawn(move || run(app, a)); }

fn finish(app: &App, id: &str, state: &str, result: String) {
    let mut s = app.lock();
    if let Some(a) = s.get(id) {
        if a.active() { a.state = state.into(); a.result = result; }
        a.q = None; a.write_ok = false; a.run_ok = false;
        record(app, a);
    }
    app.save(&s);
}

fn run(app: Arc<App>, a: Agent) {
    let id = a.id.as_str();
    let project = app.projects.join(&a.project);
    let child = Command::new("systemd-run")
        .args(["--user", "--scope", "--quiet", "--collect", "-p", "TasksMax=300", "--unit", &scope(&app, id), "--"]).arg(&app.claude)
        .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
            "--permission-prompt-tool", "stdio", "--permission-mode", "default",
            // Ignore settings files, so a project can't give itself permissions.
            "--setting-sources", "", "--strict-mcp-config", "--settings", ASK_EVERYTHING,
            "--tools", "Read,Write,Edit,Glob,Grep,Bash,WebFetch,WebSearch", "--append-system-prompt", RULES])
        .current_dir(&project)
        // Claude itself must not run git on a project, or leave commands going in the background.
        .env("GIT_DIR", "/dev/null").env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child { Ok(c) => c, Err(e) => return finish(&app, id, "fail", format!("Claude Code didn't start: {e}")) };
    let (out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    app.live.lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), Live { stdin: child.stdin.take(), pid: child.id() });
    // Stop may have been pressed before the process was listed.
    if !app.lock().get(id).is_some_and(|a| a.active()) { kill(&app, id); }
    let errors = thread::spawn(move || { let mut b = Vec::new(); let _ = err.read_to_end(&mut b); String::from_utf8_lossy(&b).chars().take(300).collect::<String>() });
    send(&app, id, &json!({"type": "user", "message": {"role": "user", "content": a.task}}));

    let mut end: Option<(bool, String)> = None;
    for line in BufReader::new(out).split(b'\n') {
        let Ok(line) = line else { break };
        let Ok(m) = serde_json::from_slice::<Value>(&line) else { continue };
        match m["type"].as_str().unwrap_or("") {
            "assistant" => for b in m["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use") {
                let mut s = app.lock();
                if let Some(a) = s.get(id) { a.steps.push(describe(b["name"].as_str().unwrap_or(""), &b["input"])); }
                app.save(&s);
            },
            "control_request" => {
                let (rid, r) = (m["request_id"].as_str().unwrap_or("").to_string(), &m["request"]);
                if r["subtype"] != "can_use_tool" { reply(&app, id, &rid, Err("Not supported.".into())); continue; }
                let mut s = app.lock();
                let Some(a) = s.get(id).filter(|a| a.active()) else { continue };
                let mut perms = a.perm.clone();
                if a.write_ok && perms.write == "ask" { perms.write = "yes".into(); }
                // Internet access is still asked about, even inside a job you said yes to.
                if a.run_ok && perms.run == "ask" { perms.run = "yes".into(); }
                let mut d = decide(&project, &perms, r["tool_name"].as_str().unwrap_or(""), &r["input"]);
                if a.q.is_some() && matches!(d, Decision::Ask(..)) { d = Decision::Deny("Ask one thing at a time. Try this again.".into()); }
                match d {
                    Decision::Allow => { drop(s); reply(&app, id, &rid, Ok(wrap(&app.program, &project, r["tool_name"].as_str().unwrap_or(""), &r["input"]))) }
                    Decision::Deny(why) => { a.steps.push(format!("Blocked: {why}")); drop(s); reply(&app, id, &rid, Err(why)) }
                    Decision::Ask(title, why, kind) => {
                        a.q = Some(Question { title, why, kind: kind.into(), request: rid, input: wrap(&app.program, &project, r["tool_name"].as_str().unwrap_or(""), &r["input"]) });
                        a.state = "need".into();
                        app.save(&s);
                    }
                }
            }
            "control_cancel_request" => {
                let mut s = app.lock();
                if let Some(a) = s.get(id).filter(|a| a.q.as_ref().is_some_and(|q| m["request_id"] == q.request.as_str())) { a.q = None; a.state = "run".into(); }
            }
            "result" => {
                end = Some((m["is_error"] == json!(true), m["result"].as_str().unwrap_or("").chars().take(1500).collect()));
                if let Some(l) = app.live.lock().unwrap_or_else(|e| e.into_inner()).get_mut(id) { l.stdin = None; }
            }
            _ => {}
        }
    }
    // Clean up anything it left running, before taking the undo snapshot.
    kill(&app, id);
    let _ = child.wait();
    app.live.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    let errors = errors.join().unwrap_or_default();
    match end {
        Some((false, text)) => finish(&app, id, "done", text),
        Some((true, text)) => finish(&app, id, "fail", if text.is_empty() { "It ended with an error.".into() } else { text }),
        None => finish(&app, id, "fail", format!("It ended early. {errors}")),
    }
}

//! agentos: one list of commands that the screen, and later your voice, both use.
mod activity;
mod agent;
mod apps;
mod bluetooth;
mod files;
mod local;
mod people;
mod policy;
mod sound;
mod talk;
mod undo;
mod voice;
mod wall;
mod web;
mod wifi;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::ChildStdin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::{env, fs, thread};
use tiny_http::{Header, Method, Request, Response, Server};
use undo::Undo;

const SCREEN: &str = include_str!("screen.html");
const PORT: u16 = 7777;
const MAX_WORKING: usize = 2;

#[derive(Clone, Serialize, Deserialize)]
pub struct Perms { pub write: String, pub run: String, pub net: String }
impl Default for Perms {
    fn default() -> Self { Perms { write: "ask".into(), run: "ask".into(), net: "ask".into() } }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Question { pub title: String, pub why: String, pub kind: String, #[serde(skip)] pub request: String, #[serde(skip)] pub input: Value }

#[derive(Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: String, pub name: String, pub project: String, pub task: String,
    /// run, need, done, stop or fail
    pub state: String,
    pub steps: Vec<String>, pub result: String,
    pub q: Option<Question>, pub perm: Perms,
    /// "yes" to changing files lasts until this run ends
    pub write_ok: bool,
    /// the same for commands that stay inside the wall and offline
    #[serde(default)] pub run_ok: bool,
    pub before: String, pub after: String, pub undone: bool,
    pub files: Vec<(String, u32, u32)>,
    /// The named helper doing this, if one was chosen.
    #[serde(default)] pub by: String,
}

/// A name someone gave an AI, like "Bob".
#[derive(Clone, Serialize, Deserialize)]
pub struct Helper { pub id: String, pub name: String, pub ai: String }
/// The AIs a helper can use, and whether each one works yet.
const AIS: [(&str, &str, bool); 4] = [("claude", "Claude", true), ("openai", "OpenAI", false), ("google", "Google", false), ("grok", "Grok", false)];

impl Agent { pub fn active(&self) -> bool { self.state == "run" || self.state == "need" } }

#[derive(Default, Serialize, Deserialize)]
pub struct State { pub next: u32, pub agents: Vec<Agent>, pub log: Vec<String>, #[serde(default)] pub team: Vec<Helper>,
    /// Who you talk to: "claude", or empty for the built-in AI.
    #[serde(default)] pub main: String,
    /// The websites each app may use.
    #[serde(default)] pub allow: HashMap<String, Vec<String>> }
impl State {
    pub fn get(&mut self, id: &str) -> Option<&mut Agent> { self.agents.iter_mut().find(|a| a.id == id) }
}

pub struct Live { pub stdin: Option<ChildStdin>, pub pid: u32 }

/// Everything that belongs to one person: their projects, agents, history and look.
pub struct App {
    pub state: Mutex<State>, pub live: Mutex<HashMap<String, Live>>,
    pub projects: PathBuf, pub data: PathBuf, pub conf: PathBuf, pub claude: PathBuf, pub program: PathBuf,
    /// The person's id, so two people's agents never get mixed up.
    pub who: String,
    pub talk: Mutex<Option<talk::Talk>>,
}

impl App {
    pub fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn save(&self, s: &State) {
        let tmp = self.data.join("state.tmp");
        if let Err(e) = serde_json::to_vec(s).map_err(|e| e.to_string())
            .and_then(|b| fs::write(&tmp, b).and_then(|_| fs::rename(&tmp, self.data.join("state.json"))).map_err(|e| e.to_string())) {
            eprintln!("could not save: {e}");
        }
    }
    pub fn files(&self) -> Result<files::Files, String> { files::Files::new(&self.projects, &self.data) }
    /// Their apps, under the names their agents gave them.
    pub fn apps(&self) -> Vec<apps::Found> {
        let (names, allow) = { let s = self.lock(); (s.agents.iter().rev().map(|a| (a.project.clone(), a.name.clone())).collect(), s.allow.clone()) };
        self.files().map(|f| apps::list(&f, &names, &allow)).unwrap_or_default()
    }
    pub fn undo(&self, project: &str) -> Undo { Undo::new(&self.data.join("undo"), &self.projects.join(project)) }
}

/// The whole computer, with everyone who uses it.
struct House { home: PathBuf, people: people::People, apps: Mutex<HashMap<String, Arc<App>>>, starting: Mutex<()> }

impl House {
    fn folder(&self, id: &str) -> PathBuf { self.home.join("people").join(id) }
    fn apps(&self) -> MutexGuard<'_, HashMap<String, Arc<App>>> { self.apps.lock().unwrap_or_else(|e| e.into_inner()) }
    fn app(&self, id: &str) -> Result<Arc<App>, String> { self.apps().get(id).cloned().ok_or("I couldn't open this person's files.".into()) }
    /// Agents working for anyone, because they all share the same memory.
    fn busy(&self) -> usize {
        let all: Vec<_> = self.apps().values().cloned().collect();
        all.iter().map(|a| a.lock().agents.iter().filter(|a| a.active()).count()).sum()
    }
    fn open(&self, id: &str) -> Result<(), String> {
        let h = &self.home;
        let (projects, data, conf) = if id == people::OWNER { (h.join("projects"), h.join(".local/share/agentos"), h.join(".config/agentos")) }
            else { let f = self.folder(id); (f.join("projects"), f.join("data"), f.join("settings")) };
        for d in [&projects, &data.join("undo"), &conf] { fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let mut state: State = match fs::read(data.join("state.json")) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| format!("{} is damaged; move it away to start fresh", data.join("state.json").display()))?,
            Err(_) => State::default(),
        };
        let app = App { state: Mutex::default(), live: Mutex::default(), projects, data, conf: conf.join("screen.conf"), claude: h.join(".local/bin/claude"),
            program: env::current_exe().map_err(|e| e.to_string())?, who: id.into(), talk: Mutex::default() };
        // Anything still running from before a crash.
        for a in state.agents.iter_mut().filter(|a| a.active()) {
            a.state = "stop".into(); a.q = None; a.result = "Stopped when the system restarted.".into();
            agent::record(&app, a);
        }
        *app.lock() = state;
        self.apps().insert(id.into(), Arc::new(app));
        Ok(())
    }
}

fn title(task: &str) -> String {
    let skip = ["build", "make", "create", "write", "me", "a", "an", "the", "please"];
    let mut words = task.split_whitespace().peekable();
    while words.peek().is_some_and(|w| skip.contains(&w.to_lowercase().as_str())) { words.next(); }
    let mut words: Vec<&str> = words.take(3).collect();
    if let Some(end) = words.iter().position(|w| w.ends_with(['.', ',', ':', ';', '!', '?'])) { words.truncate(end + 1); }
    // "weather app where I type a city" is a "weather app".
    if let Some(i) = words.iter().skip(1).position(|w| ["where", "that", "which", "so", "when", "i", "it"].contains(&w.to_lowercase().as_str())) { words.truncate(i + 1); }
    let loose = ["in", "about", "with", "for", "that", "to", "of", "on", "and", "a", "an", "the", "using", "from"];
    while words.len() > 1 && loose.contains(&words[words.len() - 1].to_lowercase().as_str()) { words.pop(); }
    let name: String = words.join(" ").chars()
        .filter(|c| c.is_alphanumeric() || " -'".contains(*c)).take(28).collect();
    let name = name.trim();
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_else(|| "New project".into())
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "project".into() } else { s }
}

fn system() -> Value {
    let temp = fs::read_to_string("/sys/class/thermal/thermal_zone0/temp").ok()
        .and_then(|t| t.trim().parse::<f64>().ok()).map(|t| (t / 1000.0).round());
    let free = fs::read_to_string("/proc/meminfo").ok().and_then(|m| m.lines()
        .find(|l| l.starts_with("MemAvailable"))?.split_whitespace().nth(1)?.parse::<f64>().ok())
        .map(|k| (k / 104857.6).round() / 10.0);
    json!({"temp": temp, "free_gb": free})
}

type Answer = Result<Value, String>;
fn say(text: impl Into<String>) -> Answer { Ok(json!({"text": text.into()})) }
fn plural(n: usize) -> String { format!("{n} file{}", if n == 1 { "" } else { "s" }) }

/// Every action goes through here.
fn command(house: &House, me: &people::Person, app: &Arc<App>, cmd: &str, args: &Value) -> Answer {
    // Names can start or end with a space, so paths are used as given.
    let path = args["path"].as_str().unwrap_or("").to_string();
    let arg = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
    let sure = args["confirmed"] == json!(true);
    let id = arg("agent");
    let find = |s: &mut State| s.get(&id).map(|a| a.clone()).ok_or("I can't find that agent.".to_string());
    let note = |s: &mut State, line: String| { s.log.insert(0, line); s.log.truncate(30); app.save(s); };
    match cmd {
        "agent.start" => {
            let task = arg("task");
            if task.is_empty() { return Err("Tell me what you want done.".into()); }
            let _one = house.starting.lock().unwrap_or_else(|e| e.into_inner());
            let busy = house.busy();
            let mut s = app.lock();
            let by = match arg("helper") {
                h if h.is_empty() => String::new(),
                h => {
                    let t = s.team.iter().find(|t| t.id == h).ok_or("I can't find that agent.")?;
                    let ai = AIS.iter().find(|a| a.0 == t.ai).ok_or("I don't know that AI.")?;
                    if !ai.2 { return Err(format!("{} uses {}, which isn't connected yet. Only Claude works today.", t.name, ai.1)); }
                    t.name.clone()
                }
            };
            if busy >= MAX_WORKING {
                return Err(format!("{MAX_WORKING} agents are already working on this computer. Stop one, or wait for one to finish."));
            }
            let (name, project) = match s.agents.iter().find(|a| !id.is_empty() && a.id == id) {
                Some(a) => (a.name.clone(), a.project.clone()),
                None => {
                    let (base, mut n) = (title(&task), 1);
                    loop {
                        let name = if n == 1 { base.clone() } else { format!("{base} {n}") };
                        let project = slug(&name);
                        if !app.projects.join(&project).exists() { break (name, project); }
                        n += 1;
                    }
                }
            };
            if s.agents.iter().any(|a| a.project == project && a.active()) { return Err(format!("An agent is already working on {name}.")); }
            fs::create_dir_all(app.projects.join(&project)).map_err(|e| e.to_string())?;
            let before = app.undo(&project).snapshot("before")?;
            s.next += 1;
            let a = Agent { id: format!("a{}", s.next), name: name.clone(), project, task, state: "run".into(), steps: vec!["Read your request".into()],
                result: String::new(), q: None, perm: Perms::default(), write_ok: false, run_ok: false, before, after: String::new(), undone: false, files: vec![], by: by.clone() };
            let new = a.id.clone();
            s.agents.insert(0, a.clone());
            note(&mut s, format!("agent.start project=\"{name}\""));
            drop(s);
            agent::start(app.clone(), a);
            Ok(json!({"text": if by.is_empty() { format!("Started {name}. It will pop up when it needs you.") } else { format!("{by} is working on {name}, and will ask if anything comes up.") }, "agent": new}))
        }
        "team.add" => {
            let (name, ai) = (arg("name").split_whitespace().collect::<Vec<_>>().join(" "), arg("ai"));
            if name.is_empty() || name.chars().count() > 20 || !name.chars().all(|c| c.is_alphanumeric() || " -'".contains(c)) || !name.chars().any(|c| c.is_alphanumeric()) {
                return Err("Use a name of up to 20 letters and numbers.".into());
            }
            let ai = AIS.iter().find(|a| a.0 == ai).ok_or("Choose which AI it should use.")?;
            let mut s = app.lock();
            if s.team.len() >= 12 { return Err("That's the most agents you can name. Remove one first.".into()); }
            if s.team.iter().any(|t| t.name.to_lowercase() == name.to_lowercase()) { return Err(format!("You already have an agent called {name}.")); }
            s.next += 1;
            let id = format!("h{}", s.next);
            s.team.push(Helper { id, name: name.clone(), ai: ai.0.into() });
            note(&mut s, format!("team.add name=\"{name}\" ai={}", ai.0));
            say(if ai.2 { format!("{name} is ready.") } else { format!("Added {name}. {} isn't connected yet, so {name} can't work until it is.", ai.1) })
        }
        "team.remove" => {
            let mut s = app.lock();
            let i = s.team.iter().position(|t| t.id == id).ok_or("I can't find that agent.")?;
            let name = s.team[i].name.clone();
            if s.agents.iter().any(|a| a.active() && a.by == name) { return Err(format!("{name} is working. Stop it first.")); }
            s.team.remove(i);
            note(&mut s, format!("team.remove name=\"{name}\""));
            say(format!("Removed {name}. Its projects are still here."))
        }
        "agent.answer" => {
            let (yes, job) = match arg("reply").as_str() { "yes" => (true, false), "job" => (true, true), "no" => (false, false), _ => return Err("Answer yes, job or no.".into()) };
            let mut s = app.lock();
            let a = s.get(&id).ok_or("I can't find that agent.")?;
            let Some(q) = a.q.clone() else { return Err(format!("{} isn't asking anything.", a.name)) };
            // The pop-up says which question it showed, so a late click can't approve a newer one.
            if arg("title") != q.title || arg("why") != q.why { return Err("That question has changed. Please look again.".into()); }
            if job && q.kind == "net" { return Err("Internet access is asked about each time.".into()); }
            if yes && q.kind == "write" { a.write_ok = true; }
            if job { a.write_ok = true; a.run_ok = true; }
            a.q = None; a.state = "run".into();
            let name = a.name.clone();
            note(&mut s, format!("agent.answer agent=\"{name}\" reply=\"{}\"", if job { "allow for this job" } else if yes { "allow once" } else { "no" }));
            drop(s);
            agent::reply(app, &id, &q.request, if yes { Ok(q.input) } else { Err("The user said no. Find another way, or finish without it.".into()) });
            say(if yes { format!("{name} is carrying on.") } else { format!("{name} won't do that.") })
        }
        "agent.stop" => {
            let mut s = app.lock();
            let a = find(&mut s)?;
            if !a.active() { return Err(format!("{} isn't working right now.", a.name)); }
            if !sure { return Ok(json!({"text": format!("Stop {}? Its work so far is kept.", a.name), "confirm": "stop it"})); }
            if let Some(x) = s.get(&id) { x.state = "stop".into(); x.q = None; }
            note(&mut s, format!("agent.stop agent=\"{}\"", a.name));
            drop(s);
            agent::kill(app, &id);
            say(format!("{} has stopped.", a.name))
        }
        "changes.show" => {
            let a = find(&mut app.lock())?;
            if a.after.is_empty() { return Err("There's nothing to show yet.".into()); }
            Ok(json!({"text": format!("{} changed {}.", a.name, plural(a.files.len())), "diff": app.undo(&a.project).diff(&a.before, &a.after)?}))
        }
        "changes.undo" | "changes.restore" => {
            let undo = cmd == "changes.undo";
            let mut s = app.lock();
            let a = find(&mut s)?;
            if a.after.is_empty() || a.files.is_empty() || a.undone == undo { return Err("There's nothing to change back there.".into()); }
            if s.agents.iter().any(|x| x.project == a.project && x.active()) { return Err("An agent is working on this project. Stop it first.".into()); }
            if undo && !sure { return Ok(json!({"text": format!("Undo {}? {} will go back to how they were.", a.name, plural(a.files.len())), "confirm": "undo"})); }
            let (from, to) = if undo { (&a.after, &a.before) } else { (&a.before, &a.after) };
            app.undo(&a.project).swap(from, to)?;
            if let Some(x) = s.get(&id) { x.undone = undo; }
            note(&mut s, format!("{cmd} agent=\"{}\"", a.name));
            say(if undo { format!("Done. {} is back to how it was.", a.name) } else { "The changes are back.".into() })
        }
        "permission.set" => {
            let (area, level) = (arg("area"), arg("level"));
            if !["yes", "ask", "no"].contains(&level.as_str()) { return Err("The level can be yes, ask or no.".into()); }
            let mut s = app.lock();
            let a = s.get(&id).ok_or("I can't find that agent.")?;
            match area.as_str() { "write" => { a.perm.write = level.clone(); a.write_ok = false }, "run" => a.perm.run = level.clone(), "net" => a.perm.net = level.clone(),
                _ => return Err("I can set write, run or net.".into()) }
            let name = a.name.clone();
            note(&mut s, format!("permission.set agent=\"{name}\" {area}={level}"));
            say(format!("Saved for {name}."))
        }
        "request.understand" => {
            let text: String = arg("text").chars().take(500).collect();
            let mut agents: Vec<(String, String)> = vec![];
            for a in &app.lock().agents {
                if agents.len() == 8 { break; }
                if agents.iter().any(|x| x.0 == a.name) { continue; }
                agents.push((a.name.clone(), match a.state.as_str() {
                    "run" => "working".into(), "need" => "waiting for an answer".into(), _ if a.undone => "changes undone".into(),
                    "stop" => "stopped".into(), "fail" => "failed".into(), _ => format!("finished, {} changed", plural(a.files.len())) }));
            }
            Ok(json!({"pick": local::understand(&text, &agents, 45)?}))
        }
        "model.main" => {
            let name = arg("name");
            let main = match name.as_str() {
                "local" => "",
                "claude" if app.claude.exists() => "claude",
                "claude" => return Err("Claude isn't installed on this computer yet.".into()),
                n => return Err(AIS.iter().find(|a| a.0 == n).map(|a| format!("{} isn't connected yet. You can use Claude or the built-in AI.", a.1)).unwrap_or("I don't know that AI.".into())),
            };
            { let mut s = app.lock(); s.main = main.into(); note(&mut s, format!("model.main name={name}")); }
            // Whoever you talked to before forgets the conversation.
            *app.talk.lock().unwrap_or_else(|e| e.into_inner()) = None;
            say(if main.is_empty() { "You're talking to the built-in AI again. What you say stays on this computer, unless you start an agent." } else { "You're talking to Claude now. What do you want to do?" })
        }
        "talk.fresh" => {
            *app.talk.lock().unwrap_or_else(|e| e.into_inner()) = None;
            say("Okay, starting fresh. I've forgotten what we talked about.")
        }
        "request.talk" => {
            let short = |t: &str, n: usize| t.chars().map(|c| if c.is_control() { ' ' } else { c }).take(n).collect::<String>();
            let text = short(&arg("text"), 1500);
            if text.is_empty() { return Err("I didn't catch that.".into()); }
            let apps: Vec<Value> = app.apps().into_iter().take(40).map(|a| {
                let c: serde_json::Map<String, Value> = a.commands.into_iter().map(|c| (c.name, if c.takes.is_empty() { json!(c.about) } else { json!([c.about, c.takes]) })).collect();
                if c.is_empty() { json!({"name": a.name}) } else { json!({"name": a.name, "commands": c}) } }).collect();
            let notes = {
                let s = app.lock();
                if s.main != "claude" { return Err("Claude isn't your main AI right now.".into()); }
                let team: Vec<_> = s.team.iter().map(|t| json!({"name": t.name, "ai": t.ai, "ready": AIS.iter().any(|a| a.0 == t.ai && a.2)})).collect();
                let work: Vec<_> = s.agents.iter().take(8).map(|a| json!({"name": a.name, "by": a.by, "state": match a.state.as_str() { "run" => "working", "need" => "waiting for the person to answer", "stop" => "stopped", "fail" => "failed", _ => "finished" },
                    "task": short(&a.task, 160), "result": short(&a.result, 300), "files_changed": a.files.len(), "undone": a.undone})).collect();
                let look: Vec<String> = fs::read_to_string(&app.conf).unwrap_or_default().lines().filter(|l| !l.trim_start().starts_with('#') && l.contains('=')).take(12).map(|l| short(l.split("  #").next().unwrap_or("").trim(), 40)).collect();
                json!({"person": me.name, "time": short(&arg("now"), 40), "named_agents": team, "work_newest_first": work, "apps": apps, "app_open_now": short(&arg("app"), 40), "app_shows": serde_json::from_str::<Value>(&short(&arg("view"), 14000)).unwrap_or(Value::Null), "found": serde_json::from_str::<Value>(&short(&arg("found"), 60000)).unwrap_or(Value::Null), "screen": look, "since_last_time": short(&arg("since"), 400)}).to_string()
            };
            let mut talk = app.talk.lock().unwrap_or_else(|e| e.into_inner());
            talk::ask(&mut talk, &app.claude, &app.data, &notes, &text, args["more"] == json!(true), (args["saw_file"] == json!(true), args["saw_web"] == json!(true)))
        }
        "project.list" => {
            let mut names: Vec<String> = fs::read_dir(&app.projects).map_err(|e| e.to_string())?.flatten()
                .filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            say(if names.is_empty() { "No projects yet.".into() } else { format!("Your projects: {}.", names.join(", ")) })
        }
        "app.list" => {
            let names: Vec<String> = app.apps().into_iter().map(|a| a.name).collect();
            say(if names.is_empty() { "You have no apps yet. Ask for one, like: build me a timer app.".into() } else { format!("Your apps: {}.", names.join(", ")) })
        }
        "app.open" | "app.allow" | "app.block" | "app.remove" => {
            let a = app.apps().into_iter().find(|a| a.id == arg("app")).ok_or("I can't find that app.")?;
            match cmd {
                "app.open" => {
                    let ticket = house.people.app_ticket(&me.id, &a.id)?;
                    if args["again"] != json!(true) { let mut s = app.lock(); note(&mut s, format!("app.open \"{}\"", a.name)); }
                    Ok(json!({"text": format!("Opened {}.", a.name), "app": a, "ticket": ticket}))
                }
                "app.allow" => {
                    let host = arg("site");
                    if !apps::site(&host) { return Err("That site can't be allowed.".into()); }
                    let mut s = app.lock();
                    let l = s.allow.entry(a.id.clone()).or_default();
                    if l.len() >= 20 { return Err("This app already uses as many sites as it can.".into()); }
                    if !l.contains(&host) { l.push(host.clone()); }
                    note(&mut s, format!("app.allow \"{}\" site={host}", a.name));
                    say(format!("{} can now use {host}.", a.name))
                }
                "app.block" => {
                    let mut s = app.lock();
                    s.allow.remove(&a.id);
                    note(&mut s, format!("app.block \"{}\"", a.name));
                    say(format!("{} is offline again.", a.name))
                }
                _ => {
                    if app.lock().agents.iter().any(|x| x.active() && x.project == a.id) { return Err(format!("An agent is working on {}. Stop it first.", a.name)); }
                    if !sure { return Ok(json!({"text": format!("Remove {}? It goes to the trash with everything it saved, so you can put it back.", a.name), "confirm": "remove it"})); }
                    app.files()?.trash(&a.id)?;
                    let mut s = app.lock();
                    s.allow.remove(&a.id);
                    note(&mut s, format!("app.remove \"{}\"", a.name));
                    say(format!("Removed {}. It's in the trash.", a.name))
                }
            }
        }
        "web.open" => {
            web::open(&arg("url"), &app.data, &app.projects)?;
            let mut s = app.lock();
            note(&mut s, "web.open".into());
            say("Opening the browser. Close its window to come back here.")
        }
        "system.activity" => {
            let agents = app.lock().agents.iter().filter(|a| a.active()).map(|a| (a.name.clone(), agent::scope(app, &a.id))).collect();
            Ok(json!({"activity": activity::now(agents, web::running())}))
        }
        "system.status" => {
            let v = system();
            say(match (v["temp"].as_f64(), v["free_gb"].as_f64()) { (Some(t), Some(m)) => format!("{t}°C, {m} GB of memory free."), _ => "I can't read the sensors here.".into() })
        }
        "system.restart" | "system.off" => {
            let off = cmd == "system.off";
            let busy = house.busy();
            if !sure {
                let agents = if busy > 0 { format!(" {busy} working agent{} will be stopped.", if busy == 1 { "" } else { "s" }) } else { String::new() };
                return Ok(json!({"text": format!("{} this computer?{agents}", if off { "Shut down" } else { "Restart" }), "confirm": if off { "shut down" } else { "restart" }}));
            }
            let mut s = app.lock();
            note(&mut s, cmd.into());
            drop(s);
            let out = std::process::Command::new("systemctl").args(["--no-ask-password", if off { "poweroff" } else { "reboot" }]).output().map_err(|e| e.to_string())?;
            if !out.status.success() { return Err("I'm not allowed to do that yet. Run install-screen.sh first.".into()); }
            say(if off { "Shutting down. Wait for the green light to stop before you unplug it." } else { "Restarting. This takes about a minute." })
        }
        "sound.status" => Ok(json!({"sound": sound::status()?})),
        "sound.set" | "sound.output" | "sound.test" => {
            let s = match cmd { "sound.set" => sound::set(&arg("change"))?, "sound.output" => sound::output(&arg("id"))?, _ => sound::test()? };
            let to = s.outputs.iter().find(|o| o.now).map(|o| o.name.clone()).unwrap_or_default();
            if cmd != "sound.test" { let mut st = app.lock(); note(&mut st, if cmd == "sound.set" { format!("sound.set {}", arg("change")) } else { format!("sound.output \"{to}\"") }); }
            let text = if cmd == "sound.test" { format!("Playing a test sound on: {to}.") } else if cmd == "sound.output" { format!("Sound now plays on: {to}.") } else if s.muted { "Sound is muted.".into() } else { format!("Volume is {}.", s.volume) };
            Ok(json!({"text": text, "sound": s}))
        }
        "bluetooth.list" => Ok(json!({"devices": bluetooth::list(args["look"] == true)?})),
        "bluetooth.connect" | "bluetooth.disconnect" | "bluetooth.forget" => {
            let text = bluetooth::act(match cmd { "bluetooth.connect" => "connect", "bluetooth.disconnect" => "disconnect", _ => "forget" }, arg("id"))?;
            let mut s = app.lock();
            note(&mut s, cmd.into());
            say(text)
        }
        "files.list" => {
            let (items, hidden) = app.files()?.list(&path)?;
            Ok(json!({"items": items, "hidden": hidden}))
        }
        "files.find" => Ok(json!({"found": app.files()?.find(&arg("name"))})),
        "files.read" => Ok(match app.files()?.read(&path)? {
            files::Seen::Text(t) => json!({"kind": "text", "content": t}),
            files::Seen::Picture => json!({"kind": "picture"}),
            files::Seen::Other => json!({"kind": "other"}),
        }),
        "files.ticket" => {
            app.files()?.open(&path)?;
            Ok(json!({"ticket": house.people.ticket(&me.id, path, args["view"] == true)?}))
        }
        // Nothing about a password is ever written in the log.
        "lock.set" | "lock.off" => {
            let new = if cmd == "lock.set" { args["new"].as_str().unwrap_or("") } else { "" };
            if cmd == "lock.set" && new.is_empty() { return Err("Type a password first.".into()); }
            let key = house.people.set(&me.id, args["now"].as_str().unwrap_or(""), new)?;
            let mut s = app.lock();
            note(&mut s, cmd.into());
            Ok(json!({"key": key, "text": if new.is_empty() { "You have no password now." } else if me.locked() { "Changed. Your other screens are locked now." } else { "Your password is set." }}))
        }
        "lock.idle" => {
            house.people.set_idle(&me.id, args["minutes"].as_u64().unwrap_or(99) as u32)?;
            say("Saved.")
        }
        "lock.now" => {
            if !me.locked() && house.people.all()?.len() < 2 { return Err("You have no password, so there's nothing to lock. You can set one here.".into()); }
            house.people.lock(&me.id);
            say("Locked.")
        }
        "user.add" | "user.remove" if me.id != people::OWNER => Err("Only the owner of this computer can do that.".into()),
        "user.add" => {
            let name = arg("name");
            let id = house.people.add(&name, args["password"].as_str().unwrap_or(""), |i| house.folder(i).exists())?;
            if let Err(e) = house.open(&id) { let _ = house.people.remove(&id); return Err(e); }
            let mut s = app.lock();
            note(&mut s, format!("user.add name=\"{name}\""));
            say(format!("Added {name}."))
        }
        "user.remove" => {
            let p = house.people.get(&arg("id"))?;
            if p.id == people::OWNER { return Err("The owner can't be removed.".into()); }
            let _one = house.starting.lock().unwrap_or_else(|e| e.into_inner());
            if house.app(&p.id).is_ok_and(|a| a.lock().agents.iter().any(|a| a.active())) { return Err(format!("An agent is still working for {}. Stop it first.", p.name)); }
            if !sure { return Ok(json!({"text": format!("Remove {}? They won't be able to sign in. Their files are put aside, not deleted.", p.name), "confirm": "remove"})); }
            house.people.remove(&p.id)?;
            house.apps().remove(&p.id);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            fs::rename(house.folder(&p.id), house.folder(&format!("removed-{}-{now}", p.id))).map_err(|e| format!("{} is removed, but I couldn't put their files aside: {e}", p.name))?;
            let mut s = app.lock();
            note(&mut s, format!("user.remove name=\"{}\"", p.name));
            say(format!("Removed {}.", p.name))
        }
        "files.trashed" => Ok(json!({"trash": app.files()?.trashed()})),
        "files.trash" => {
            let project = path.trim_matches('/').split('/').next().unwrap_or("").to_string();
            if app.lock().agents.iter().any(|a| a.active() && a.project == project) { return Err("An agent is working in that project. Stop it first.".into()); }
            app.files()?.trash(&path)?;
            let mut s = app.lock();
            if path.trim_matches('/') == project { s.allow.remove(&project); }
            note(&mut s, format!("files.trash \"{path}\""));
            say("Moved to the trash.")
        }
        "files.restore" => {
            let to = app.files()?.restore(&arg("id"))?;
            let mut s = app.lock();
            note(&mut s, format!("files.restore \"{to}\""));
            say(format!("Put back {to}."))
        }
        "wifi.list" => Ok(json!({"networks": wifi::list()?})),
        "wifi.join" => {
            // The password is passed on as typed, and never written down here.
            let name = args["name"].as_str().unwrap_or("").to_string();
            wifi::join(name.clone(), args["password"].as_str().unwrap_or("").to_string())?;
            let mut s = app.lock();
            note(&mut s, format!("wifi.join name=\"{name}\""));
            say(format!("Connecting to {name}…"))
        }
        "screen.set" => {
            let text = args["text"].as_str().unwrap_or("");
            if text.is_empty() || text.len() > 8000 { return Err("That screen file isn't right.".into()); }
            fs::write(&app.conf, text).map_err(|e| e.to_string())?;
            let mut s = app.lock();
            note(&mut s, format!("screen.set {}", arg("what")).trim().chars().take(200).collect());
            say("Saved.")
        }
        _ => Err("I don't know that command.".into()),
    }
}

fn header(k: &str, v: &str) -> Header { Header::from_bytes(k, v).expect("valid header") }

/// Only pages served by this program may give commands. Other websites can't.
fn trusted(r: &Request) -> bool {
    let get = |k: &'static str| r.headers().iter().find(|h| h.field.equiv(k)).map(|h| h.value.as_str().to_string());
    let local = |h: &str| { let name = h.rsplit_once(':').map(|(n, _)| n).unwrap_or(h); name == "localhost" || name == "127.0.0.1" };
    if !get("Host").is_some_and(|h| local(&h)) { return false; }
    r.method() == &Method::Get || (get("X-Agentos").as_deref() == Some("1")
        && get("Origin").map_or(true, |o| Some(o.trim_start_matches("http://")) == get("Host").as_deref()))
}

/// Sends one file: a picture to look at, or anything as a download. Nothing an
/// agent wrote is ever opened as a web page here.
fn send_file(house: &House, r: Request, query: &str) {
    let Some((who, path, view)) = house.people.redeem(query) else { let _ = r.respond(Response::from_string("That link has run out.").with_status_code(403)); return };
    let kind = if view { files::picture(&path) } else { Some("application/octet-stream") };
    let found = house.app(&who).and_then(|a| a.files()).and_then(|f| f.open(&path));
    let (Some(kind), Ok((f, size))) = (kind, found) else { let _ = r.respond(Response::from_string("Not found.").with_status_code(404)); return };
    let name: String = path.rsplit('/').next().unwrap_or("").bytes().map(|b| if b.is_ascii_alphanumeric() || b"._-".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let _ = r.respond(Response::new(200.into(), vec![header("Content-Type", kind), header("X-Content-Type-Options", "nosniff"), header("Cache-Control", "no-store"),
        header("Content-Security-Policy", "default-src 'none'; sandbox"), header("Cross-Origin-Resource-Policy", "same-origin"),
        header("Content-Disposition", &format!("{}; filename*=UTF-8''{name}", if view { "inline" } else { "attachment" }))], f, Some(size as usize), None));
}

/// Sends one file of an open app, under rules that keep the app in its frame.
fn send_app(house: &House, r: Request, rest: &str) {
    let host = r.headers().iter().find(|h| h.field.equiv("Host")).map(|h| h.value.as_str().to_string()).unwrap_or_default();
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (ticket, path) = rest.split_once('/').unwrap_or((rest, ""));
    let found = house.people.app_of(ticket).and_then(|(who, id)| {
        let app = house.app(&who).ok()?;
        let net = app.lock().allow.get(&id).cloned().unwrap_or_default();
        let (kind, body) = apps::fetch(&app.files().ok()?, &app.data, &id, &files::unescape(path)?).ok()?;
        Some((kind, body, apps::rules(&format!("http://{host}"), ticket, &net)))
    });
    let Some((kind, body, rules)) = found else { let _ = r.respond(Response::from_string("Not found.").with_status_code(404)); return };
    // The app has no address of its own, so its own files need this to load.
    let h = vec![header("Content-Type", kind), header("X-Content-Type-Options", "nosniff"), header("Cache-Control", "no-store"),
        header("Content-Security-Policy", &rules), header("Referrer-Policy", "no-referrer"), header("X-DNS-Prefetch-Control", "off"), header("Access-Control-Allow-Origin", "*")];
    let _ = match body {
        apps::Body::Page(p) => { let n = p.len(); r.respond(Response::new(200.into(), h, std::io::Cursor::new(p.into_bytes()), Some(n), None)) }
        apps::Body::File(f, size) => r.respond(Response::new(200.into(), h, f, Some(size as usize), None)),
    };
}

fn serve(house: &House, mut r: Request) {
    if trusted(&r) && r.method() == &Method::Get {
        if let Some(q) = r.url().strip_prefix("/api/file?t=").map(String::from) { return send_file(house, r, &q); }
        if let Some(p) = r.url().strip_prefix("/app/").map(String::from) { return send_app(house, r, &p); }
    }
    let reply = |code: u16, kind: &str, body: String| Response::from_string(body).with_status_code(code)
        .with_header(header("Content-Type", kind)).with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Frame-Options", "DENY")).with_header(header("X-Content-Type-Options", "nosniff"));
    let js = "application/json";
    let get = |k: &'static str| r.headers().iter().find(|h| h.field.equiv(k)).map(|h| h.value.as_str().to_string()).unwrap_or_default();
    let out = if !trusted(&r) { reply(403, js, json!({"error": "Not allowed."}).to_string()) } else {
        match (r.method().clone(), r.url()) {
            // The page itself holds nothing private. Everything below needs someone signed in.
            (Method::Get, "/") => reply(200, "text/html; charset=utf-8", SCREEN.into())
                // An app can't take its frame to another website, which would let it send things out.
                .with_header(header("Content-Security-Policy", "frame-src 'self'; object-src 'none'; base-uri 'none'")),
            (Method::Post, "/api/unlock" | "/api/setup") => {
                let mut body = String::new();
                let _ = r.as_reader().take(4096).read_to_string(&mut body);
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let text = |k: &str| v[k].as_str().unwrap_or("");
                let done = if r.url() == "/api/unlock" { house.people.unlock(text("id"), text("secret")) } else { house.people.setup(text("name"), text("secret")) };
                reply(200, js, match done { Ok(k) => json!({"key": k}), Err(e) => json!({"error": e}) }.to_string())
            }
            _ => match house.people.check(&get("X-Key"), get("X-Active") == "1") {
                None => reply(401, js, json!({"error": "This computer is locked.", "locked": true, "setup": house.people.fresh(), "people": house.people.list()}).to_string()),
                Some(me) => match house.app(&me.id) {
                    Err(e) => reply(500, js, json!({"error": e}).to_string()),
                    Ok(app) => { let (code, body) = signed_in(house, &me, &app, &mut r); reply(code, js, body) }
                }
            }
        }
    };
    let _ = r.respond(out);
}

/// Requests from someone who has signed in. They only ever reach their own `app`.
fn signed_in(house: &House, me: &people::Person, app: &Arc<App>, r: &mut Request) -> (u16, String) {
    match (r.method().clone(), r.url()) {
            (Method::Get, "/api/state") => {
                let conf = fs::read_to_string(&app.conf).unwrap_or_default();
                let mine = app.apps();
                let s = app.lock();
                (200, json!({"apps": mine, "web": web::running(), "agents": s.agents.iter().take(30).collect::<Vec<_>>(), "log": s.log, "team": s.team, "main": s.main, "ais": AIS.iter().map(|a| json!({"id": a.0, "name": a.1, "ready": a.2})).collect::<Vec<_>>(), "conf": conf, "system": system(), "wifi": wifi::status(), "bluetooth": bluetooth::status(), "lock": {"on": me.locked(), "idle": me.idle, "me": me.id, "name": me.name, "owner": me.id == people::OWNER, "people": house.people.list()}}).to_string())
            }
            (Method::Post, "/api/command") => {
                let mut body = String::new();
                let v: Value = match r.as_reader().take(64 * 1024).read_to_string(&mut body) { Ok(_) => serde_json::from_str(&body).unwrap_or(Value::Null), Err(_) => Value::Null };
                match command(house, me, app, v["cmd"].as_str().unwrap_or(""), &v["args"]) {
                    Ok(x) => (200, x.to_string()),
                    Err(e) => (200, json!({"error": e}).to_string()),
                }
            }
            (Method::Post, u) if u.starts_with("/api/upload?path=") => {
                let path = files::unescape(&u["/api/upload?path=".len()..]).unwrap_or_default();
                let done = app.files().and_then(|f| f.add(&path, r.as_reader()));
                (200, match done { Ok(n) => { let mut s = app.lock(); s.log.insert(0, format!("files.add \"{n}\"")); s.log.truncate(30); app.save(&s); json!({"name": n}) } Err(e) => json!({"error": e}) }.to_string())
            }
            (Method::Post, u) if u.starts_with("/api/app-save?app=") => {
                let id = files::unescape(&u["/api/app-save?app=".len()..]).unwrap_or_default();
                let mut body = vec![];
                let done = r.as_reader().take(apps::SAVED + 1).read_to_end(&mut body).map_err(|e| e.to_string())
                    .and_then(|_| apps::save(&app.files()?, &app.data, &id, &body));
                (200, match done { Ok(()) => json!({}), Err(e) => json!({"error": e}) }.to_string())
            }
            (Method::Post, "/api/voice") => {
                let mut wav = vec![];
                let read = r.as_reader().take(voice::MAX as u64 + 1).read_to_end(&mut wav);
                let names: Vec<String> = { let s = app.lock(); s.team.iter().map(|t| t.name.clone()).chain(s.agents.iter().map(|a| a.name.clone())).collect() };
                let heard = read.map_err(|e| e.to_string()).and_then(|_| voice::hear(&wav, &names));
                (200, match heard { Ok(t) => json!({"text": t}), Err(e) => json!({"error": e}) }.to_string())
            }
            _ => (404, json!({"error": "Not found."}).to_string()),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "wall") { std::process::exit(wall::enter(&args[1..])); }
    let home = PathBuf::from(env::var("HOME").expect("HOME is not set"));
    let port = env::var("AGENTOS_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let data = home.join(".local/share/agentos");
    let people = people::People::new(data.join("people.json"));
    // For someone who forgot their password. It needs the Pi's own login.
    if args.first().is_some_and(|a| a == "reset-lock") {
        match people.reset(args.get(1).map(String::as_str)) { Ok(t) => println!("{t}"), Err(e) => { eprintln!("{e}"); std::process::exit(1) } }
        return;
    }
    agent::kill_scope("agentos-agent-*.scope");
    let house = Arc::new(House { home, people, apps: Mutex::default(), starting: Mutex::default() });
    // The owner's files open even before anyone is set up.
    let ids = house.people.all().unwrap_or_default().into_iter().map(|p| p.id).filter(|i| i != people::OWNER);
    for id in std::iter::once(people::OWNER.to_string()).chain(ids) { if let Err(e) = house.open(&id) { eprintln!("{id}: {e}"); } }
    thread::spawn(local::warm_up);
    thread::spawn(wifi::watch);
    // Only reachable from this machine. Your Mac gets in through SSH.
    let server = Arc::new(Server::http(("127.0.0.1", port)).expect("can't open the port"));
    println!("agentos is ready on http://127.0.0.1:{port}");
    let workers: Vec<_> = (0..4).map(|_| { let (house, server) = (house.clone(), server.clone());
        thread::spawn(move || while let Ok(r) = server.recv() { serve(&house, r) }) }).collect();
    for w in workers { let _ = w.join(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(title("build me a quiz game about space"), "Quiz game");
        assert_eq!(title("build me a weather app where I type a city"), "Weather app");
        assert_eq!(title("Build me an app that counts"), "App");
        assert_eq!(title("../../etc"), "Etc");
        assert_eq!(slug("../Quiz  Game!"), "quiz-game");
        assert_eq!(title("Build a counter. First run it"), "Counter");
        assert_eq!(title("???"), "New project");
        assert_eq!(slug("日本"), "project");
    }
}

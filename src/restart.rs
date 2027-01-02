use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::agent::Agent;
use crate::config;
use crate::herdr;
use crate::lead;
use crate::messages::{self, Lock, USER_LABEL};
use crate::questions;
use crate::sh::{self, Result};
use crate::tasks;
use crate::typing::Draft;

pub const QUESTION_KIND: &str = "restart";
const FROM: &str = "kebbie";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Routine { min_idle: u64 },
    Update,
    Manual { all: bool },
    Restore,
}

impl Mode {
    fn follows_auto(self) -> bool {
        !matches!(self, Mode::Manual { .. } | Mode::Restore)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Yes,
    No,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Fresh,
    Restart,
    Busy,
    Focused,
    Quiet,
    Ask,
    Asked,
    Keep,
    Manual,
    Drafted,
    Discussing,
    Skip(String),
}

impl Verdict {
    pub fn stale(&self) -> bool {
        !matches!(self, Verdict::Fresh | Verdict::Skip(_))
    }

    pub fn words(&self, auto: bool) -> String {
        match self {
            Verdict::Fresh => "up to date".to_string(),
            Verdict::Restart => "restarted".to_string(),
            Verdict::Busy | Verdict::Quiet if auto => "restarts when idle".to_string(),
            Verdict::Busy | Verdict::Quiet => "busy: run kebbie restart when it waits".to_string(),
            Verdict::Focused if auto => "you are in it: restarts when you leave it".to_string(),
            Verdict::Focused => "you are in it: run kebbie restart from another pane".to_string(),
            Verdict::Ask | Verdict::Asked => "waiting for your answer: background work running".to_string(),
            Verdict::Keep => "kept until its background work is done, then restarts when idle".to_string(),
            Verdict::Manual => "stale: run kebbie restart when you want it".to_string(),
            Verdict::Drafted if auto => "its input box holds text or cannot be read: restarts once it is empty".to_string(),
            Verdict::Drafted => "its input box holds text or cannot be read: run kebbie restart once it is empty".to_string(),
            Verdict::Discussing => "in a discussion with you: restarts once you close it".to_string(),
            Verdict::Skip(reason) => format!("skipped: {reason}"),
        }
    }
}

pub struct Facts {
    pub stale: bool,
    pub waiting: bool,
    pub focused: bool,
    pub idle_for: u64,
    pub asked: bool,
    pub answer: Option<Answer>,
    pub overdue: bool,
}

// Nothing mid-turn is ever restarted, nor the focused pane unless its routine restart is overdue; background work is only cut off on the user's yes.
pub fn decide(mode: Mode, auto: bool, facts: &Facts, background: impl FnOnce() -> bool) -> Verdict {
    if !facts.stale && mode != (Mode::Manual { all: true }) {
        return Verdict::Fresh;
    }
    if mode.follows_auto() && !auto {
        return Verdict::Manual;
    }
    if !facts.waiting {
        return Verdict::Busy;
    }
    let overdue = facts.overdue && matches!(mode, Mode::Routine { .. });
    if facts.focused && mode != Mode::Restore && !overdue {
        return Verdict::Focused;
    }
    if let Mode::Routine { min_idle } = mode
        && !overdue
        && facts.idle_for < min_idle
    {
        return Verdict::Quiet;
    }
    if !background() {
        return Verdict::Restart;
    }
    match (facts.answer, facts.asked) {
        (Some(Answer::Yes), _) => Verdict::Restart,
        (Some(Answer::No), _) => Verdict::Keep,
        (None, true) => Verdict::Asked,
        (None, false) => Verdict::Ask,
    }
}

// kebbie's own restarts, for an update or stale settings, wait for the user's discussion with the task to close; a restart the user asks for goes ahead.
pub fn in_discussion(mode: Mode, verdict: Verdict, discussing: impl FnOnce() -> bool) -> Verdict {
    if mode.follows_auto() && matches!(verdict, Verdict::Restart | Verdict::Ask | Verdict::Asked | Verdict::Keep) && discussing() { Verdict::Discussing } else { verdict }
}

// The settings file a session's command line names with --settings.
pub fn settings_file(argv: &[String]) -> Option<PathBuf> {
    argv.windows(2).find(|pair| pair[0] == "--settings").map(|pair| PathBuf::from(&pair[1])).or_else(|| argv.iter().find_map(|arg| arg.strip_prefix("--settings=")).map(PathBuf::from))
}

fn program(command: &str) -> String {
    let command = command.trim_start();
    match command.strip_prefix('\'') {
        Some(rest) => rest.split('\'').next().unwrap_or_default().to_string(),
        None => command.split_whitespace().next().unwrap_or_default().to_string(),
    }
}

// The kebbie a settings file's hooks run that is no file on this machine, so evidence and gate hooks fail without a word.
pub fn gone_hooks(settings: &Value) -> Vec<String> {
    let commands = settings["hooks"].as_object().into_iter().flatten().flat_map(|(_, entries)| entries.as_array().into_iter().flatten())
        .flat_map(|entry| entry["hooks"].as_array().into_iter().flatten()).filter_map(|hook| hook["command"].as_str());
    let mut gone: Vec<String> = commands.map(program).filter(|program| {
        base(program) == "kebbie" && !Path::new(program).is_file()
    }).collect();
    gone.sort();
    gone.dedup();
    gone
}

pub fn hooks_gone_in(argv: &[String]) -> bool {
    settings_file(argv).and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str::<Value>(&text).ok()).is_some_and(|settings| !gone_hooks(&settings).is_empty())
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub const HELD: &str = "stale, held: ";
pub const NO_ROLE: &str = "it runs without its task role";
pub const LEAD_NO_ROLE: &str = "it runs without the lead's role and settings";
pub const HOOKS_GONE: &str = "its hooks run a kebbie that is gone";
pub const OUTSIDE_LEAD_DIR: &str = "it runs outside the lead's folder";
pub const SETTINGS_BEHIND: &str = "its settings lack hooks kebbie writes now";

// Claude Code reads a session's hooks only when it starts, so a lead with hooks kebbie added since gets them from a restart alone, in its focused pane too once this has passed.
pub const SETTINGS_OVERDUE: u64 = 30 * 60;

// Each hook kebbie writes into the lead's settings now that the settings file the running lead started on lacks.
pub fn lacks_hooks(running: &Value, wanted: &Value) -> bool {
    let commands = |settings: &Value, event: &str| -> HashSet<String> {
        settings["hooks"][event].as_array().into_iter().flatten().flat_map(|entry| entry["hooks"].as_array().into_iter().flatten()).filter_map(|hook| hook["command"].as_str().map(str::to_string)).collect()
    };
    wanted["hooks"].as_object().into_iter().flatten().any(|(event, _)| !commands(wanted, event).is_subset(&commands(running, event)))
}

fn settings_behind_in(argv: &[String], kebbie: &str) -> bool {
    let running = settings_file(argv).and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let wanted = serde_json::from_str::<Value>(&lead::settings_for(kebbie, crate::dev::on())).ok();
    running.zip(wanted).is_some_and(|(running, wanted)| lacks_hooks(&running, &wanted))
}

// A lead started in another folder than the lead's own works on state kebbie no longer reads.
pub fn outside_lead_dir(cwd: Option<&Path>, own: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    cwd.is_some_and(|cwd| !real(cwd).starts_with(real(own)))
}

// ps prints the elapsed time as [[dd-]hh:]mm:ss.
pub fn parse_etime(text: &str) -> Option<u64> {
    let text = text.trim();
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, text),
    };
    let parts: Vec<u64> = clock.split(':').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [minutes, seconds] => minutes * 60 + seconds,
        [hours, minutes, seconds] => hours * 3600 + minutes * 60 + seconds,
        _ => return None,
    };
    Some(days * 86_400 + seconds)
}

pub fn iso_seconds(text: &str) -> Option<u64> {
    let day = crate::backlog::epoch_day(text)?;
    let clock = text.get(11..19)?;
    let mut parts = clock.split(':').map(|part| part.parse::<i64>().ok());
    let (hours, minutes, seconds) = (parts.next()??, parts.next()??, parts.next()??);
    u64::try_from(day * 86_400 + hours * 3600 + minutes * 60 + seconds).ok()
}

fn mtime(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|elapsed| elapsed.as_secs())
}

#[cfg(target_os = "macos")]
pub(crate) fn exe_of(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0u8; 4096];
    let length = unsafe { libc::proc_pidpath(pid as libc::c_int, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (length > 0).then(|| PathBuf::from(String::from_utf8_lossy(&buffer[..length as usize]).to_string()))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn exe_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[derive(Clone, Debug, Default)]
pub struct Plugin {
    pub id: String,
    pub updated: u64,
    pub project: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct Changes {
    pub claude: Option<PathBuf>,
    pub claude_changed: Option<u64>,
    pub codex: Option<PathBuf>,
    pub codex_changed: Option<u64>,
    pub plugins: Vec<Plugin>,
    pub mcp: HashMap<String, u64>,
    pub updated: Option<u64>,
}

pub fn plugins(installed: &Value) -> Vec<Plugin> {
    installed["plugins"].as_object().into_iter().flatten().flat_map(|(id, entries)| {
        entries.as_array().into_iter().flatten().filter_map(move |entry| Some(Plugin {
            id: id.clone(),
            updated: entry["lastUpdated"].as_str().or(entry["installedAt"].as_str()).and_then(iso_seconds)?,
            project: entry["projectPath"].as_str().map(PathBuf::from),
        }))
    }).collect()
}

fn on_path(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        return Some(PathBuf::from(program));
    }
    std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|dir| dir.join(program)).find(|file| file.is_file()))
}

pub(crate) fn restart_dir(state: &Path) -> Result<PathBuf> {
    let dir = state.join("restart");
    crate::state::private_dir(&dir)?;
    Ok(dir)
}

pub fn mark_updated(state: &Path, now: u64) -> Result<()> {
    crate::state::write(&restart_dir(state)?.join("updated"), now.to_string())
}

fn claude_json() -> Option<PathBuf> {
    std::env::var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|_| std::env::var("HOME").map(PathBuf::from)).ok().map(|dir| dir.join(".claude.json"))
}

fn fingerprint(value: &Value) -> String {
    sha1_smol::Sha1::from(value.to_string()).digest().to_string()
}

// ~/.claude.json is rewritten all the time, so its MCP servers are fingerprinted and kebbie keeps when each fingerprint last changed; a key first seen in a file already watched counts as changed now.
pub fn observe_mcp(record: &Path, claude: &Value, now: u64) -> HashMap<String, u64> {
    let watched = record.exists();
    let mut seen: Map<String, Value> = std::fs::read_to_string(record).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|value| value.as_object().cloned()).unwrap_or_default();
    let mut current: Vec<(String, String)> = Vec::new();
    if claude.get("mcpServers").is_some() {
        current.push(("user".to_string(), fingerprint(&claude["mcpServers"])));
    }
    for (path, project) in claude["projects"].as_object().into_iter().flatten() {
        if project["mcpServers"].as_object().is_some_and(|servers| !servers.is_empty()) {
            current.push((format!("project:{path}"), fingerprint(&project["mcpServers"])));
        }
    }
    let mut changed = false;
    for (key, hash) in &current {
        let before = seen.get(key).and_then(|entry| entry["hash"].as_str()).map(str::to_string);
        if before.as_deref() != Some(hash) {
            let at = if watched || before.is_some() { now } else { 0 };
            seen.insert(key.clone(), json!({ "hash": hash, "changed": at }));
            changed = true;
        }
    }
    for (key, entry) in seen.iter_mut() {
        if !current.iter().any(|(name, _)| name == key) && entry["hash"] != "" {
            *entry = json!({ "hash": "", "changed": now });
            changed = true;
        }
    }
    if changed || !watched {
        let _ = crate::state::write(record, Value::Object(seen.clone()).to_string());
    }
    seen.into_iter().filter_map(|(key, entry)| Some((key, entry["changed"].as_u64()?))).collect()
}

impl Changes {
    pub fn gather(state: &Path, now: u64) -> Changes {
        let claude = on_path(&crate::setup::claude_bin()).and_then(|path| path.canonicalize().ok());
        let codex = on_path("codex").and_then(|path| path.canonicalize().ok());
        let home = crate::agent::claude::home();
        let read = |path: Option<PathBuf>| path.and_then(|path| std::fs::read_to_string(path).ok()).and_then(|text| serde_json::from_str::<Value>(&text).ok()).unwrap_or_default();
        let installed = read(home.map(|home| home.join("plugins/installed_plugins.json")));
        let dir = restart_dir(state).ok();
        let mcp = dir.as_ref().map(|dir| observe_mcp(&dir.join("mcp.json"), &read(claude_json()), now)).unwrap_or_default();
        Changes {
            claude_changed: claude.as_deref().and_then(mtime),
            claude,
            codex_changed: codex.as_deref().and_then(mtime),
            codex,
            plugins: plugins(&installed),
            mcp,
            updated: dir.and_then(|dir| std::fs::read_to_string(dir.join("updated")).ok()).and_then(|text| text.trim().parse().ok()),
        }
    }

    pub fn reasons(&self, exe: Option<&Path>, started: u64, cwd: Option<&Path>) -> Vec<String> {
        let mut reasons: Vec<String> = newer_binary(CLAUDE_CODE, exe, self.claude.as_deref(), self.claude_changed, started).into_iter().collect();
        let applies = |project: &Option<PathBuf>| project.as_ref().is_none_or(|project| cwd.is_some_and(|cwd| cwd.starts_with(project)));
        let mut names: Vec<&str> = self.plugins.iter().filter(|plugin| plugin.updated > started && applies(&plugin.project)).map(|plugin| plugin.id.split('@').next().unwrap_or(&plugin.id)).collect();
        names.dedup();
        if !names.is_empty() {
            reasons.push(format!("plugin {} updated", names.join(", ")));
        }
        let project_keys: Vec<String> = cwd.into_iter().flat_map(Path::ancestors).map(|folder| format!("project:{}", folder.display())).collect();
        if self.mcp.iter().any(|(key, at)| *at > started && (key == "user" || project_keys.contains(key))) {
            reasons.push("MCP servers changed".to_string());
        }
        if self.updated.is_some_and(|at| at > started) {
            reasons.push(KEBBIE_UPDATE.to_string());
        }
        reasons
    }

    // Codex loads no plugin, hook or MCP change into a running session that kebbie could date, so its own binary and kebbie's update are what make it stale.
    pub fn codex_reasons(&self, exe: Option<&Path>, started: u64) -> Vec<String> {
        let mut reasons: Vec<String> = newer_binary(CODEX, exe, self.codex.as_deref(), self.codex_changed, started).into_iter().collect();
        if self.updated.is_some_and(|at| at > started) {
            reasons.push(KEBBIE_UPDATE.to_string());
        }
        reasons
    }
}

const CLAUDE_CODE: &str = "Claude Code";
const CODEX: &str = "Codex";

// The agent on PATH is another file of the same install than the process runs, or was replaced since it started; an interpreter's exe is no install, so only the change time counts for it.
fn newer_binary(agent: &str, exe: Option<&Path>, now: Option<&Path>, changed: Option<u64>, started: u64) -> Option<String> {
    let same_install = |exe: &Path, now: &Path| exe.parent() == now.parent() || exe.file_name() == now.file_name();
    // The keeper's PATH is the one it started with, so an agent on it older than the session's own is the keeper's stale view, not the session's.
    let older = |now: &Path, exe: &Path| mtime(now).zip(mtime(exe)).is_some_and(|(now, exe)| now < exe);
    match (exe.map(|exe| exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf())), now) {
        (Some(exe), Some(now)) if same_install(&exe, now) && exe != now && !older(now, &exe) => {
            let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
            Some(if exe.parent() == now.parent() { format!("{agent} {} → {}", name(&exe), name(now)) } else { format!("a newer {agent}") })
        }
        _ if changed.is_some_and(|at| at > started) => Some(format!("a newer {agent}")),
        _ => None,
    }
}

fn binary_reason(reason: &str) -> bool {
    [CLAUDE_CODE, CODEX].iter().any(|agent| reason.starts_with(&format!("{agent} ")) || reason == format!("a newer {agent}"))
}

pub(crate) fn blocks<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    text.match_indices(&open).filter_map(|(at, _)| {
        let rest = &text[at + open.len()..];
        rest.find(&close).map(|end| &rest[..end])
    }).collect()
}

pub(crate) fn notices(record: &Value) -> Vec<String> {
    let mut texts: Vec<String> = [&record["content"], &record["attachment"]["prompt"]].into_iter().filter_map(|value| value.as_str().map(str::to_string)).collect();
    if record["type"] == "user" {
        match &record["message"]["content"] {
            Value::String(text) => texts.push(text.clone()),
            Value::Array(parts) => texts.extend(parts.iter().filter(|part| part["type"] == "text").filter_map(|part| part["text"].as_str().map(str::to_string))),
            _ => {}
        }
    }
    texts
}

// Background work a session launched since `since` and that has not finished: a backgrounded Bash (backgroundTaskId), an async agent (status async_launched), a Monitor (taskId, until its timeout); each ends with a <task-notification> carrying a <status>, or a TaskStop result naming it.
pub fn background_running(lines: impl Iterator<Item = String>, since: u64, now: u64) -> Vec<String> {
    let mut running: HashMap<String, Option<u64>> = HashMap::new();
    let mut agents: HashSet<String> = HashSet::new();
    for line in lines {
        if !(line.contains("toolUseResult") || line.contains("<task-notification>") || line.contains("\"SendMessage\"")) || line.contains("\"type\":\"api-request") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(&line) else { continue };
        let at = record["timestamp"].as_str().and_then(iso_seconds).unwrap_or(0);
        for text in notices(&record) {
            for block in blocks(&text, "task-notification") {
                if block.contains("<status>") {
                    for id in blocks(block, "task-id") {
                        running.remove(id.trim());
                    }
                }
            }
        }
        let result = &record["toolUseResult"];
        if let Some(id) = result["task_id"].as_str().filter(|_| result["message"].as_str().is_some_and(|message| message.starts_with("Successfully stopped"))) {
            running.remove(id);
        }
        if at < since {
            continue;
        }
        if let Some(id) = result["backgroundTaskId"].as_str() {
            running.insert(id.to_string(), None);
        }
        if result["status"] == "async_launched" && let Some(id) = result["agentId"].as_str() {
            running.insert(id.to_string(), None);
            agents.insert(id.to_string());
        }
        if let Some(id) = result["taskId"].as_str() {
            let until = (result["persistent"] != true).then(|| at + result["timeoutMs"].as_u64().unwrap_or(0) / 1000);
            running.insert(id.to_string(), until);
        }
        if record["type"] == "assistant" {
            for part in record["message"]["content"].as_array().into_iter().flatten() {
                if part["type"] == "tool_use" && part["name"] == "SendMessage" && let Some(to) = part["input"]["to"].as_str().filter(|to| agents.contains(*to)) {
                    running.insert(to.to_string(), None);
                }
            }
        }
    }
    let mut ids: Vec<String> = running.into_iter().filter(|(_, until)| until.is_none_or(|until| until > now)).map(|(id, _)| id).collect();
    ids.sort();
    ids
}

pub fn transcript(home: &Path, cwd: Option<&Path>, session: &str) -> Option<PathBuf> {
    let file = format!("{session}.jsonl");
    let held = |path: &PathBuf| crate::agent::claude::has_conversation(path);
    cwd.map(|cwd| crate::agent::claude::transcripts_dir(home, cwd).join(&file)).filter(held)
        .or_else(|| std::fs::read_dir(home.join("projects")).ok()?.flatten().map(|dir| dir.path().join(&file)).find(held))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub pane: String,
    pub name: Option<String>,
    pub label: String,
    pub session: Option<String>,
    pub waiting: bool,
    pub focused: bool,
    pub cwd: Option<PathBuf>,
    pub workspace: Option<String>,
    pub agent: Agent,
    pub title: String,
}

impl Pane {
    pub fn from_agent(agent: &Value) -> Option<Pane> {
        let kind = Agent::of(agent)?;
        let pane = agent["pane_id"].as_str()?.to_string();
        let name = agent["name"].as_str().filter(|name| !name.is_empty()).map(str::to_string);
        let label = name.clone().or_else(|| agent["display_agent"].as_str().filter(|title| !title.is_empty()).map(|title| format!("{title} ({pane})"))).unwrap_or_else(|| pane.clone());
        Some(Pane {
            label,
            name,
            session: agent["agent_session"]["value"].as_str().filter(|id| !id.is_empty()).map(str::to_string),
            waiting: ["idle", "done"].contains(&agent["agent_status"].as_str().unwrap_or_default()) && herdr::ready(agent),
            focused: agent["focused"] == true,
            cwd: agent["cwd"].as_str().map(PathBuf::from),
            workspace: agent["workspace_id"].as_str().map(str::to_string),
            agent: kind,
            title: crate::agent::codex::terminal_title(agent).to_string(),
            pane,
        })
    }
}

pub struct Process {
    pub pid: u32,
    pub argv: Option<Vec<String>>,
    pub cwd: Option<PathBuf>,
}

// The pane's agent leads its process group; its MCP servers and tools share the group.
pub fn claude_process(info: &Value) -> Option<Process> {
    agent_process(info, Agent::Claude)
}

pub fn agent_process(info: &Value, agent: Agent) -> Option<Process> {
    let processes = info["foreground_processes"].as_array()?;
    let leader = info["foreground_process_group_id"].as_u64();
    let claude = processes.iter().find(|process| process["pid"].as_u64().is_some() && process["pid"].as_u64() == leader && base(process["argv0"].as_str().unwrap_or_default()) != "sh")
        .or_else(|| processes.iter().find(|process| base(process["argv0"].as_str().unwrap_or_default()) == agent.kind()))?;
    Some(Process {
        pid: u32::try_from(claude["pid"].as_u64()?).ok()?,
        argv: claude["argv"].as_array().map(|argv| argv.iter().filter_map(|arg| arg.as_str().map(str::to_string)).collect()).filter(|argv: &Vec<String>| !argv.is_empty()),
        cwd: claude["cwd"].as_str().map(PathBuf::from),
    })
}

// The clock is read after ps answers, so the start is never earlier than the process's own start second.
pub(crate) fn started(pid: u32) -> Option<u64> {
    let elapsed = sh::run("ps", &["-o", "etime=", "-p", &pid.to_string()], None).ok()?;
    parse_etime(&elapsed).map(|elapsed| now().saturating_sub(elapsed))
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_secs()).unwrap_or(0)
}

fn asked_file(state: &Path) -> Result<PathBuf> {
    Ok(restart_dir(state)?.join("asked.json"))
}

fn load_asked(state: &Path) -> Map<String, Value> {
    asked_file(state).ok().map_or_else(Map::new, |file| asked_in(&file))
}

fn asked_in(file: &Path) -> Map<String, Value> {
    std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|value| value.as_object().cloned()).unwrap_or_default()
}

// A restart question waits on the board only while an entry here names it, so a question whose entry was dropped or never saved cannot outlive its session.
pub fn waiting_questions() -> HashSet<String> {
    let Ok(state) = lead::state_location() else { return HashSet::new() };
    asked_in(&state.join("restart").join("asked.json")).values().filter_map(|entry| entry["question"].as_str().map(str::to_string)).collect()
}

// Each change reads the file afresh under the message lock, so no run writes back a map that drops what another run asked or the board answered meanwhile.
fn change_asked(state: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<()> {
    let _lock = Lock::take(true)?;
    let mut asked = load_asked(state);
    change(&mut asked);
    save_asked(state, &asked)
}

pub(crate) fn record_asked(state: &Path, session: &str, pid: u32, question: &str) -> Result<()> {
    change_asked(state, |asked| {
        asked.insert(session.to_string(), json!({ "pid": pid, "question": question, "answer": null }));
    })
}

// A run drops only the questions it saw for sessions now gone, keeping one another run asked meanwhile, and marks each answered so the log carries no open question.
pub(crate) fn forget(state: &Path, gone: &[(String, String)]) -> Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    let open: HashSet<String> = questions::open_now(&messages::load()).into_iter().map(|question| question.id.clone()).collect();
    change_asked(state, |asked| asked.retain(|session, entry| !gone.iter().any(|(gone, id)| gone == session && entry["question"].as_str() == Some(id))))?;
    let _lock = Lock::take(true)?;
    for (_, id) in gone.iter().filter(|(_, id)| open.contains(id)) {
        messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" }))?;
    }
    Ok(())
}

const COOLDOWN: u64 = 30 * 60;
// ps gives a start to the second, read against a clock that moves on before kebbie reads it.
const START_SLACK: u64 = 5;

fn restarted_file(state: &Path) -> Result<PathBuf> {
    Ok(restart_dir(state)?.join("restarted.json"))
}

fn load_restarted(state: &Path) -> Map<String, Value> {
    restarted_file(state).ok().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|value| value.as_object().cloned()).unwrap_or_default()
}

pub const KEBBIE_UPDATE: &str = "kebbie update";

// The reasons a second restart cannot satisfy when the first left them standing: the pane's PATH starts the same agent binary, or the restart did not give a task its role or working hooks.
fn sticky(entry: &Value) -> Vec<&str> {
    entry["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|reason| binary_reason(reason) || *reason == NO_ROLE || *reason == LEAD_NO_ROLE || *reason == HOOKS_GONE).collect()
}

// A session kebbie recorded starting on the installed kebbie, or on a newer one, has no update to take, whatever the update's time says.
pub fn on_installed(reasons: &mut Vec<String>, started: Option<&str>, installed: &str) {
    if started.is_some_and(|started| started == installed || crate::known::older(installed, started)) {
        reasons.retain(|reason| reason != KEBBIE_UPDATE);
    }
}

// A missing role or broken hooks belong to one process: a reboot or herdr's restore starts another, which a restart can mend again.
fn same_process(last: &Value, now: &Value) -> bool {
    let start = |entry: &Value| entry["start"].as_u64();
    last["pid"].as_u64().is_some() && last["pid"] == now["pid"] && start(last).zip(start(now)).is_some_and(|(last, now)| last.abs_diff(now) <= START_SLACK)
}

// Why a stale session must not be restarted again: kebbie restarted it lately, or a restart left it where it was, on the same Claude Code, in the same process without its role or hooks, or on the kebbie it was restarted to leave; `now` is the entry this restart would record.
pub fn held_back(last: Option<&Value>, now: &Value, manual: bool) -> Option<String> {
    let last = last?;
    let when = last["at"].as_u64()?;
    let at = now["at"].as_u64().unwrap_or(when);
    let reasons: Vec<&str> = now["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let same_claude = !sticky(now).is_empty() && last["exe"] == now["exe"] && sticky(last) == sticky(now);
    let same_kebbie = !manual && reasons.contains(&KEBBIE_UPDATE) && !now["kebbie"].is_null() && last["kebbie"] == now["kebbie"] && last["started"] == now["started"];
    let same_process = same_process(last, now);
    let held = |reason: &&str| (same_claude && sticky(now).contains(reason) && (binary_reason(reason) || same_process)) || (same_kebbie && *reason == KEBBIE_UPDATE);
    if !reasons.is_empty() && reasons.iter().all(held) {
        let left = sticky(now);
        return Some(if same_claude && left.iter().any(|reason| binary_reason(reason)) {
            let agent = if left.iter().any(|reason| reason.contains(CODEX)) { CODEX } else { CLAUDE_CODE };
            format!("a restart brought back the same {agent} ({}), so the pane starts that one; restarting again cannot update it", now["exe"].as_str().unwrap_or("?"))
        } else if same_claude {
            format!("{} after a restart already; restarting again would not mend it", left.join(" and "))
        } else {
            format!("a restart onto {} left it on {}; restarting again would not move it", now["kebbie"].as_str().unwrap_or("?"), now["started"].as_str().unwrap_or("an older kebbie"))
        });
    }
    (!manual && at.saturating_sub(when) < COOLDOWN).then(|| format!("restarted {} min ago; the next restart waits {} min", at.saturating_sub(when) / 60, COOLDOWN / 60))
}

fn save_asked(state: &Path, asked: &Map<String, Value>) -> Result<()> {
    crate::state::write(&asked_file(state)?, Value::Object(asked.clone()).to_string())
}

// One question per session and per process: a restart starts a new process, and a staleness after it is asked anew.
pub fn asked_for<'a>(asked: &'a Map<String, Value>, session: &str, pid: u32) -> Option<&'a Value> {
    asked.get(session).filter(|entry| entry["pid"].as_u64() == Some(u64::from(pid)))
}

fn answer_of(entry: Option<&Value>) -> Option<Answer> {
    match entry?["answer"].as_str()? {
        "yes" => Some(Answer::Yes),
        "no" => Some(Answer::No),
        _ => None,
    }
}

pub fn answer(session: &str, yes: bool) -> Result<String> {
    let state = lead::state_dir()?;
    let mut waiting = false;
    change_asked(&state, |asked| {
        if let Some(entry) = asked.get_mut(session) {
            entry["answer"] = json!(if yes { "yes" } else { "no" });
            waiting = true;
        }
    })?;
    if !waiting {
        return Err("That restart is no longer waiting".to_string());
    }
    if !yes {
        return crate::notice::Notice::new(crate::notice::Tone::Done, "Kept running").next("It restarts once its background work is done and it is idle.").ok();
    }
    let lines = run(Mode::Manual { all: false }, &mut Memory::default(), Some(session))?;
    Ok(lines.first().map_or(crate::notice::Notice::new(crate::notice::Tone::Done, "Restarted").to_string(), |line| crate::notice::Notice::new(crate::notice::Tone::Done, "Restarted").detail(&line.label, &line.said).to_string()))
}

fn ask(state: &Path, label: &str, session: &str, pid: u32, cwd: &Path) -> Result<String> {
    let text = format!("{label}: restart anyway? background work is running and would be cut off");
    let asked = questions::Asked {
        text: text.clone(),
        options: vec![("Yes".to_string(), "restart it now, resuming its conversation".to_string()), ("No".to_string(), "keep it until its background work is done, then restart it when idle".to_string())],
        recommend: 2,
        comment: Vec::new(),
    };
    let id = messages::new_id("restart");
    let mut record = questions::record(&id, messages::now(), FROM, &asked, None, None);
    record["kind"] = json!(QUESTION_KIND);
    record["about"] = json!(session);
    {
        let _lock = Lock::take(true)?;
        messages::append(&record)?;
    }
    record_asked(state, session, pid, &id)?;
    crate::notify::send(cwd, &crate::notify::Notice::from(crate::notify::Event::Question, FROM, text));
    Ok(id)
}

pub fn tell_board(text: &str) {
    let _ = messages::append(&json!({ "id": messages::new_id("restart"), "at": messages::now(), "from": FROM, "to": USER_LABEL, "text": text, "state": "logged" }));
}

pub(crate) struct SessionLock(PathBuf);

impl SessionLock {
    pub(crate) fn take(state: &Path, session: &str) -> Result<SessionLock> {
        let path = restart_dir(state)?.join(format!("{session}.lock"));
        if mtime(&path).is_some_and(|at| now().saturating_sub(at) > 300) {
            let _ = std::fs::remove_file(&path);
        }
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|_| "another kebbie is restarting it".to_string())?;
        Ok(SessionLock(path))
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn same_folder(one: &Path, other: &Path) -> bool {
    one == other || one.canonicalize().ok().is_some_and(|one| other.canonicalize().ok() == Some(one))
}

fn wait_for_agent(pane: &str, agent: Agent) -> Result<()> {
    let ready = || Ok(herdr::agents()?.iter().any(|running| running["pane_id"] == pane && Agent::of(running).is_some() && herdr::ready(running)));
    let answered = || Ok((agent.screens().answers)(&herdr::read_pane(pane)?));
    back_with(ready, answered, |key| herdr::send_keys(pane, &[key]), || std::thread::sleep(std::time::Duration::from_millis(500)), 120)?
        .then_some(())
        .ok_or_else(|| format!("{} did not come back in pane {pane}; see what the pane shows", agent.name()))
}

// herdr never calls a Claude on its resume menu ready, so the menu kebbie answers on a start is answered here too.
fn back_with(mut ready: impl FnMut() -> Result<bool>, mut answered: impl FnMut() -> Result<Option<&'static str>>, mut press: impl FnMut(&str) -> Result<()>, mut pause: impl FnMut(), tries: usize) -> Result<bool> {
    for _ in 0..tries {
        if ready()? {
            return Ok(true);
        }
        if let Some(key) = answered()? {
            press(key)?;
        }
        pause();
    }
    Ok(false)
}

// The bool is whether the agent resumed its conversation, as the lead starts a new one when it has none to resume.
fn perform(pane: &Pane, own: Option<&Path>, session: &str, lead: Option<&str>) -> Result<(tasks::Started, bool)> {
    if let Some(why) = lead {
        return match sh::attempt(&crate::peers::kebbie_command()?, &["lead", "--restart", "--anyway", "--why", why], None)? {
            Ok(said) => Ok((tasks::Started::Ready, said.contains(crate::lead::RESUMING))),
            Err(stderr) if stderr.is_empty() => Err("kebbie lead --restart failed".to_string()),
            Err(stderr) => Err(stderr),
        };
    }
    if pane.agent == Agent::Codex {
        crate::agent::codex::ready_to_start(crate::agent::codex::home().as_deref(), &crate::peers::kebbie_command()?)?;
    }
    let args = own.or(pane.cwd.as_deref()).map(|cwd| tasks::task_resume_args(cwd, session, pane.agent)).transpose()?.flatten().ok_or("its task is not found")?;
    pane.agent.end(&pane.pane)?;
    // A Claude started in a worktree from a pane in the main checkout resumes only from the worktree, where its conversation is kept.
    if let Some(own) = own.filter(|own| pane.cwd.as_deref().is_none_or(|shell| !same_folder(own, shell))) {
        tasks::wait_for_prompt(&pane.pane)?;
        herdr::run_in_pane(&pane.pane, &format!("cd {}", sh::quote(&own.to_string_lossy())))?;
    }
    if pane.agent == Agent::Claude && let Some(worktree) = own.or(pane.cwd.as_deref()).filter(|cwd| task_address(Some(cwd)).is_some()) {
        tasks::wait_for_prompt(&pane.pane)?;
        herdr::run_in_pane(&pane.pane, &tasks::tmp_export(worktree)?)?;
    }
    if pane.agent == Agent::Codex && let Some(address) = task_address(own.or(pane.cwd.as_deref())) {
        tasks::mark_awaits_prompt(&address)?;
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let started = match &pane.name {
        Some(name) => pane.agent.start(name, &pane.pane, &refs, pane.cwd.as_deref().is_some_and(|cwd| pane.agent.trusted_by_user(cwd))),
        None => {
            tasks::wait_for_prompt(&pane.pane)?;
            let line = std::iter::once(pane.agent.kind().to_string()).chain(args.iter().map(|arg| sh::quote(arg))).collect::<Vec<_>>().join(" ");
            herdr::run_in_pane(&pane.pane, &line)?;
            wait_for_agent(&pane.pane, pane.agent).map(|()| tasks::Started::Ready)
        }
    };
    started.map(|started| (started, true))
}

// What the lead's pane says kebbie restarted it for, in every mode a round runs in.
pub fn lead_why(mode: Mode, reasons: &[String]) -> String {
    let reasons = if reasons.is_empty() { String::new() } else { format!(" ({})", reasons.join(", ")) };
    match mode {
        Mode::Update => format!("kebbie update put it on what it installed{reasons}"),
        Mode::Routine { .. } => format!("it ran older code{reasons} and was idle"),
        Mode::Manual { .. } => format!("kebbie restart was run{reasons}"),
        Mode::Restore => format!("herdr's restore had left off kebbie's role and settings{reasons}"),
    }
}

fn resume_command(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "claude --resume",
        Agent::Codex => "codex resume",
    }
}

fn restarted_said(label: &str, agent: Agent, reasons: &[String], started: &tasks::Started, resumed: bool) -> String {
    match started.asks() {
        None if !resumed => format!("Restarted {label} with a new conversation, as it ran older code ({}) and had none to resume.", reasons.join(", ")),
        None => format!("Restarted {label} with {}, as it ran older code ({}).", resume_command(agent), reasons.join(", ")),
        Some(asks) => format!("Restarted {label}, as it ran older code ({}); {} there asks {asks}. Answer it there, and it resumes its conversation.", reasons.join(", "), agent.name()),
    }
}

#[derive(Default)]
pub struct Memory {
    active: HashMap<String, u64>,
    background: HashMap<PathBuf, (u64, u64, u64, Vec<String>)>,
    waiting: HashMap<String, u64>,
    behind: HashMap<String, u64>,
}

impl Memory {
    // How long a session has waited between turns, focused or not.
    fn waited_for(&mut self, session: &str, waiting: bool, now: u64) -> u64 {
        if !waiting {
            self.waiting.remove(session);
            return 0;
        }
        now.saturating_sub(*self.waiting.entry(session.to_string()).or_insert(now))
    }

    fn behind_for(&mut self, session: &str, behind: bool, now: u64) -> u64 {
        if !behind {
            self.behind.remove(session);
            return 0;
        }
        now.saturating_sub(*self.behind.entry(session.to_string()).or_insert(now))
    }

    fn idle_for(&mut self, session: &str, quiet: bool, transcript: Option<&Path>, now: u64) -> u64 {
        if !quiet {
            self.active.insert(session.to_string(), now);
            return 0;
        }
        let since = *self.active.entry(session.to_string()).or_insert_with(|| transcript.and_then(mtime).unwrap_or(now).min(now));
        now.saturating_sub(since)
    }

    fn background(&mut self, path: &Path, since: u64, now: u64) -> Vec<String> {
        let key = (std::fs::metadata(path).map(|metadata| metadata.len()).unwrap_or(0), mtime(path).unwrap_or(0), since);
        if let Some((length, modified, from, ids)) = self.background.get(path)
            && (*length, *modified, *from) == key
        {
            return ids.clone();
        }
        let ids = std::fs::File::open(path).map(|file| background_running(std::io::BufReader::new(file).lines().map_while(std::result::Result::ok), since, now)).unwrap_or_default();
        self.background.insert(path.to_path_buf(), (key.0, key.1, key.2, ids.clone()));
        ids
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Line {
    pub label: String,
    pub said: String,
    pub stale: bool,
    #[serde(default)]
    pub reasons: Vec<String>,
}

// The lead is the session the user talks to, so once they are out of its pane it waits a minute, not the idle minutes.
pub const LEAD_IDLE: u64 = 60;

// A lead started fresh has no conversation file until its first reply, and kebbie lead --restart starts that same conversation again, so only a task's restart needs the file.
pub fn with_conversation(verdict: Verdict, lead: bool, transcript: bool) -> Verdict {
    match verdict {
        Verdict::Restart if !transcript && !lead => Verdict::Skip("its conversation file is not found".to_string()),
        other => other,
    }
}

// A lead behind on kebbie's hooks long enough restarts in the pane the user is in, once it has waited between turns as long as an unfocused one would.
pub fn overdue(behind_for: u64, waited_for: u64, mode: Mode) -> bool {
    let Mode::Routine { min_idle } = mode else { return false };
    behind_for >= SETTINGS_OVERDUE && waited_for >= min_idle
}

pub fn mode_for(mode: Mode, lead: bool) -> Mode {
    match mode {
        Mode::Routine { min_idle } if lead => Mode::Routine { min_idle: min_idle.min(LEAD_IDLE) },
        other => other,
    }
}

// herdr calls a Codex idle on a view that waits on the user and on a start-up question, so it is not ended under either; otherwise its composer is read as any draft.
pub fn with_screen(mode: Mode, verdict: Verdict, agent: Agent, title: &str, unprompted: impl FnOnce() -> bool, screen: impl FnOnce() -> Option<String>) -> Verdict {
    if verdict != Verdict::Restart {
        return verdict;
    }
    let screen = screen();
    let plain = || screen.as_deref().map(|screen| screen.lines().map(|line| crate::typing::styled(line).text).collect::<Vec<_>>().join("\n"));
    if agent == Agent::Codex && crate::agent::codex::waits_on(title, unprompted, plain).is_some() {
        return Verdict::Busy;
    }
    with_draft(mode, verdict, || screen.map_or(Draft::Unreadable, |screen| agent.draft(&screen)))
}

// A task's agent resumes with its task's arguments as a start gives them now, so only the lead's command line has to be one kebbie can resume.
fn resumable(agent: Agent, argv: Option<&[String]>, session: &str, in_task: bool) -> std::result::Result<(), String> {
    if in_task {
        return Ok(());
    }
    argv.ok_or("its command line cannot be read".to_string()).and_then(|argv| agent.resume_args(argv, session)).map(|_| ())
}

fn task_address(cwd: Option<&Path>) -> Option<String> {
    let (repo, slot) = tasks::task_at(cwd?)?;
    Some(crate::peers::address(slot.task.as_deref()?, &crate::repo::name_of(&repo)))
}

// A restart on its own waits on a box kebbie cannot read, as it may hold a draft; one asked for goes ahead.
pub fn with_draft(mode: Mode, verdict: Verdict, draft: impl FnOnce() -> Draft) -> Verdict {
    if verdict != Verdict::Restart {
        return verdict;
    }
    match draft() {
        Draft::Typed(_) => Verdict::Drafted,
        Draft::Unreadable if mode.follows_auto() || mode == Mode::Restore => Verdict::Drafted,
        Draft::Empty | Draft::Unreadable => Verdict::Restart,
    }
}

pub fn background_in(pane: &str, session: &str) -> Vec<String> {
    let Some(process) = herdr::process_info(pane).ok().as_ref().and_then(claude_process) else { return Vec::new() };
    let at = now();
    let Some(start) = started(process.pid) else { return Vec::new() };
    let found = crate::agent::claude::home().and_then(|home| transcript(&home, process.cwd.as_deref(), session));
    found.map(|path| Memory::default().background(&path, start, at)).unwrap_or_default()
}

fn refusal(error: &str) -> Option<&str> {
    error.strip_prefix(lead::REFUSED)
}

// A refusal leaves no record, so it holds nothing back and the next round tries again; whatever ended or started a Claude is recorded.
pub fn note_attempt<T>(restarted: &mut Map<String, Value>, session: &str, entry: Value, done: &Result<T>) -> bool {
    if done.as_ref().err().is_some_and(|error| refusal(error).is_some()) {
        return false;
    }
    restarted.insert(session.to_string(), entry);
    true
}

// The record names the process the restart started, so it holds back only that one; with none read, it holds back nothing that a process carries.
pub fn after_restart(mut record: Value, started: Option<(u32, u64)>) -> Value {
    record["pid"] = started.map_or(Value::Null, |(pid, _)| json!(pid));
    record["start"] = started.map_or(Value::Null, |(_, start)| json!(start));
    record
}

fn spawned(pane: &Pane) -> Option<(u32, u64)> {
    let process = agent_process(&herdr::process_info(&pane.pane).ok()?, pane.agent)?;
    Some((process.pid, started(process.pid)?))
}

pub fn told_failure(label: &str, error: &str) -> Option<String> {
    refusal(error).is_none().then(|| format!("Restarting {label} failed: {error}"))
}

pub fn failed_said(error: &str) -> String {
    match refusal(error) {
        Some(why) => format!("not restarted yet: {}", why.trim_end_matches('.')),
        None => format!("restart failed: {error}"),
    }
}

struct Round {
    mode: Mode,
    auto: bool,
    at: u64,
    start: u64,
    used: f64,
}

// The handover round's effects on the lead's pane, the board and its restart, apart so a test can stand in for them.
pub(crate) trait HandoverEffects {
    fn screen(&mut self) -> Option<String>;
    fn ask(&mut self, used: f64) -> Result<()>;
    fn restart(&mut self) -> Result<String>;
    fn tell(&mut self, text: &str);
}

struct LiveHandover<'a> {
    state: &'a Path,
    pane: &'a Pane,
    session: &'a str,
}

impl HandoverEffects for LiveHandover<'_> {
    fn screen(&mut self) -> Option<String> {
        crate::typing::screen(&self.pane.pane).ok()
    }

    fn ask(&mut self, used: f64) -> Result<()> {
        let text = crate::lead_restart::handover_request(&crate::peers::kebbie_command().map_err(|error| error.to_string())?, used);
        crate::inbox::prompt(&self.pane.pane, &messages::delivered(FROM, &text), crate::status::LEAD_LABEL).map(|_| ()).map_err(|refused| refused.reason())
    }

    fn restart(&mut self) -> Result<String> {
        SessionLock::take(self.state, self.session).and_then(|_lock| crate::lead_restart::restart_with_handover())
    }

    fn tell(&mut self, text: &str) {
        tell_board(text);
    }
}

// A lead past restart.lead_context is asked for its handover, then started fresh on it, under the same holds as any routine restart and without a line on the board until it is done.
fn handover_round(state: &Path, round: Round, memory: &mut Memory, pane: &Pane, session: &str, cwd: Option<&Path>, effects: &mut impl HandoverEffects) -> Line {
    let Round { mode, auto, at, start, used } = round;
    let said = |said: String| Line { label: pane.label.clone(), said, stale: false, reasons: Vec::new() };
    if !auto {
        return said(format!("context {used:.0}% full: restart.auto is off, so L starts it fresh"));
    }
    let transcript = pane.agent.home().and_then(|home| pane.agent.session_transcript(&home, cwd, session));
    let mode = mode_for(mode, true);
    let facts = Facts { stale: true, waiting: pane.waiting, focused: pane.focused, idle_for: memory.idle_for(session, pane.waiting && !pane.focused, transcript.as_deref(), at), asked: false, answer: None, overdue: false };
    let verdict = match decide(mode, auto, &facts, || transcript.as_deref().is_some_and(|path| !memory.background(path, start, at).is_empty())) {
        Verdict::Ask | Verdict::Asked => Verdict::Keep,
        other => with_screen(mode, other, pane.agent, &pane.title, || false, || effects.screen()),
    };
    if verdict != Verdict::Restart {
        return said(format!("context {used:.0}% full: {}", verdict.words(auto)));
    }
    let request = crate::lead_restart::load_request(state);
    match crate::lead_restart::handover_step(request.as_ref(), session, crate::lead_restart::handover_written(state), at) {
        crate::lead_restart::Handover::Wait => said(format!("context {used:.0}% full: writing its handover")),
        crate::lead_restart::Handover::Ask => match crate::lead_restart::save_request(state, session, at).and_then(|()| effects.ask(used).inspect_err(|_| crate::lead_restart::forget_request(state))) {
            Ok(()) => said(format!("context {used:.0}% full: asked for its handover")),
            Err(why) => said(format!("context {used:.0}% full: not asked for its handover yet: {why}")),
        },
        crate::lead_restart::Handover::Restart => match effects.restart() {
            Ok(_) => {
                crate::lead_restart::forget_request(state);
                effects.tell(&crate::lead_restart::handover_said(used));
                said("restarted with its handover".to_string())
            }
            Err(error) => {
                if let Some(text) = told_failure(&pane.label, &error) {
                    effects.tell(&text);
                    let _ = crate::lead_restart::save_request(state, session, at);
                }
                said(failed_said(&error))
            }
        },
    }
}

pub fn run(mode: Mode, memory: &mut Memory, only: Option<&str>) -> Result<Vec<Line>> {
    run_counted(mode, memory, only, &mut |_, _| {})
}

fn ours(pane: &Pane, process: Option<&Process>, lead_space: Option<&str>) -> bool {
    (lead_space.is_some() && pane.workspace.as_deref() == lead_space) || process.and_then(|process| process.cwd.as_deref()).or(pane.cwd.as_deref()).and_then(tasks::task_at).is_some()
}

// Only the Claude in the lead Space's chat pane is the lead; the board's pane can list one too, as while the board runs a side fork.
fn in_chat(pane: &Pane, chat: Option<&str>) -> bool {
    chat == Some(pane.pane.as_str())
}

pub fn run_counted(mode: Mode, memory: &mut Memory, only: Option<&str>, counted: &mut dyn FnMut(usize, usize)) -> Result<Vec<Line>> {
    let (auto, idle_minutes) = config::restart_settings()?;
    let mode = match mode {
        Mode::Routine { .. } => Mode::Routine { min_idle: idle_minutes * 60 },
        other => other,
    };
    let state = lead::state_dir()?;
    let at = now();
    let full = match mode {
        Mode::Routine { .. } => config::lead_context_limit().map(|limit| crate::usage::lead_context_in(&state).filter(|used| *used >= limit as f64))?,
        _ => None,
    };
    let changes = Changes::gather(&state, at);
    let lead_space = lead::lead_workspace(&herdr::workspaces()?);
    let lead_chat = lead_space.as_deref().and_then(lead::chat_pane);
    let mut asked = load_asked(&state);
    let mut restarted = load_restarted(&state);
    let mut live: HashMap<String, u32> = HashMap::new();
    let mut installed: Option<String> = None;
    let mut lines = Vec::new();
    let panes: Vec<(Pane, Option<Process>)> = herdr::agents()?.iter().filter_map(Pane::from_agent).filter(|pane| only.is_none_or(|only| pane.session.as_deref() == Some(only)))
        .map(|pane| {
            let process = herdr::process_info(&pane.pane).ok().as_ref().and_then(|info| agent_process(info, pane.agent));
            (pane, process)
        })
        .filter(|(pane, process)| ours(pane, process.as_ref(), lead_space.as_deref()))
        .collect();
    let total = panes.len();
    for (index, (pane, process)) in panes.into_iter().enumerate() {
        counted(index, total);
        let line = |verdict: &Verdict| Line { label: pane.label.clone(), said: verdict.words(auto), stale: verdict.stale(), reasons: Vec::new() };
        let lead = lead_space.is_some() && pane.workspace == lead_space;
        if lead && !in_chat(&pane, lead_chat.as_deref()) {
            lines.push(line(&Verdict::Skip(format!("it runs in the lead Space outside the lead's chat pane{}", lead_chat.as_deref().map(|chat| format!(" {chat}")).unwrap_or_default()))));
            continue;
        }
        let task = process.as_ref().and_then(|process| process.cwd.as_deref()).or(pane.cwd.as_deref()).and_then(tasks::task_at);
        if pane.agent == Agent::Codex && (lead || task.is_none()) {
            lines.push(line(&Verdict::Skip("kebbie restarts a Codex only in a task".to_string())));
            continue;
        }
        if pane.agent == Agent::Codex && let Some(why) = task.as_ref().and_then(|(repo, slot)| tasks::codex_restart_refusal(slot.task.as_deref()?, repo)) {
            lines.push(line(&Verdict::Skip(why)));
            continue;
        }
        let Some(session) = pane.session.clone().or_else(|| task.as_ref().filter(|_| pane.agent == Agent::Codex).and_then(|(repo, slot)| tasks::recorded_session_id(slot.task.as_deref()?, repo))) else {
            lines.push(line(&Verdict::Skip("its session id is unknown".to_string())));
            continue;
        };
        if !lead && let Some(why) = task.as_ref().and_then(|(repo, slot)| tasks::not_the_tasks_session(slot.task.as_deref()?, repo, &session)) {
            lines.push(line(&Verdict::Skip(why)));
            continue;
        }
        let Some(process) = process else {
            lines.push(line(&Verdict::Skip(format!("its {} process cannot be read", pane.agent.name()))));
            continue;
        };
        live.insert(session.clone(), process.pid);
        let Some(start) = started(process.pid) else {
            lines.push(line(&Verdict::Skip("its start time cannot be read".to_string())));
            continue;
        };
        let cwd = process.cwd.clone().or_else(|| pane.cwd.clone());
        let exe = exe_of(process.pid);
        let mut reasons = match pane.agent {
            Agent::Claude => changes.reasons(exe.as_deref(), start, cwd.as_deref()),
            Agent::Codex => changes.codex_reasons(exe.as_deref(), start),
        };
        reasons.extend(process.argv.as_deref().and_then(|argv| role_reason(pane.agent, argv, lead, cwd.as_deref().and_then(tasks::task_at).is_some())).map(str::to_string));
        if process.argv.as_deref().is_some_and(hooks_gone_in) {
            reasons.push(HOOKS_GONE.to_string());
        }
        if lead && lead::lead_dir().is_ok_and(|own| outside_lead_dir(cwd.as_deref(), &own)) {
            reasons.push(OUTSIDE_LEAD_DIR.to_string());
        }
        if lead && process.argv.as_deref().is_some_and(|argv| crate::peers::kebbie_command().is_ok_and(|kebbie| settings_behind_in(argv, &kebbie))) {
            reasons.push(SETTINGS_BEHIND.to_string());
        }
        if mode == Mode::Restore {
            reasons.retain(|reason| restores(reason));
        }
        if lead && pane.focused {
            crate::lead_restart::forget_request(&state);
        }
        if lead && reasons.is_empty() && let Some(used) = full {
            lines.push(handover_round(&state, Round { mode, auto, at, start, used }, memory, &pane, &session, cwd.as_deref(), &mut LiveHandover { state: &state, pane: &pane, session: &session }));
            continue;
        }
        let (kebbie, started_on) = if reasons.iter().any(|reason| reason == KEBBIE_UPDATE) {
            let address = if lead { Some(crate::status::LEAD_LABEL.to_string()) } else { task_address(cwd.as_deref()) };
            let started_on = address.and_then(|address| crate::known::load_in(&crate::lead::roles_dir().ok()?, &address)).and_then(|record| record.started);
            let kebbie = installed.get_or_insert_with(crate::known::installed).clone();
            on_installed(&mut reasons, started_on.as_deref(), &kebbie);
            (Some(kebbie), started_on)
        } else {
            (None, None)
        };
        let record = json!({ "at": at, "exe": exe.as_deref().map(|exe| exe.to_string_lossy().to_string()), "reasons": reasons, "kebbie": kebbie, "started": started_on, "pid": process.pid, "start": start });
        if !reasons.is_empty() && let Some(why) = held_back(restarted.get(&session), &record, matches!(mode, Mode::Manual { .. } | Mode::Restore)) {
            lines.push(Line { label: pane.label.clone(), said: format!("{HELD}{why}"), stale: lead, reasons: reasons.clone() });
            continue;
        }
        let args = resumable(pane.agent, process.argv.as_deref(), &session, task.is_some());
        let transcript = pane.agent.home().and_then(|home| pane.agent.session_transcript(&home, cwd.as_deref(), &session));
        let mode = mode_for(mode, lead);
        let entry = asked_for(&asked, &session, process.pid);
        let facts = Facts {
            stale: !reasons.is_empty(),
            waiting: pane.waiting,
            focused: pane.focused,
            idle_for: memory.idle_for(&session, pane.waiting && !pane.focused, transcript.as_deref(), at),
            asked: entry.is_some(),
            answer: answer_of(entry),
            overdue: overdue(memory.behind_for(&session, reasons.iter().any(|reason| reason == SETTINGS_BEHIND), at), memory.waited_for(&session, pane.waiting, at), mode),
        };
        let verdict = match &args {
            Err(reason) if facts.stale || mode == (Mode::Manual { all: true }) => Verdict::Skip(reason.clone()),
            _ => match with_conversation(decide(mode, auto, &facts, || pane.agent == Agent::Claude && transcript.as_deref().is_some_and(|path| !memory.background(path, start, at).is_empty())), lead, transcript.is_some()) {
                skip @ Verdict::Skip(_) => skip,
                other => with_screen(mode, other, pane.agent, &pane.title, || task_address(cwd.as_deref()).is_some_and(|address| tasks::awaits_first_prompt(&address)), || crate::typing::screen(&pane.pane).ok()),
            },
        };
        let verdict = in_discussion(mode, verdict, || !lead && task_address(cwd.as_deref()).is_some_and(|address| crate::discussion::load_in(&state, &address).is_some()));
        let verdict = match verdict {
            Verdict::Ask => match ask(&state, &pane.label, &session, process.pid, cwd.as_deref().unwrap_or(Path::new("/"))) {
                Ok(id) => {
                    asked.insert(session.clone(), json!({ "pid": process.pid, "question": id, "answer": null }));
                    Verdict::Asked
                }
                Err(error) => Verdict::Skip(format!("asking you failed: {error}")),
            },
            other => other,
        };
        if verdict != Verdict::Restart {
            lines.push(Line { reasons: if verdict.stale() { reasons.clone() } else { Vec::new() }, ..line(&verdict) });
            continue;
        }
        let done = SessionLock::take(&state, &session).and_then(|_lock| perform(&pane, process.cwd.as_deref(), &session, lead.then(|| lead_why(mode, &reasons)).as_deref()));
        let record = after_restart(record, done.is_ok().then(|| spawned(&pane)).flatten());
        if note_attempt(&mut restarted, &session, record, &done) {
            crate::state::write(&restarted_file(&state)?, Value::Object(restarted.clone()).to_string())?;
        }
        match done {
            Ok((started, resumed)) => {
                memory.active.insert(session.clone(), at);
                live.remove(&session);
                if matches!(mode, Mode::Routine { .. }) || started.asks().is_some() {
                    tell_board(&restarted_said(&pane.label, pane.agent, &reasons, &started, resumed));
                } else if mode == Mode::Restore {
                    tell_board(&format!("Restarted {label} with kebbie's role and settings, which herdr's own restore had left off; it resumes its conversation.", label = pane.label));
                }
                lines.push(match started.asks() {
                    None => Line { reasons: reasons.clone(), ..line(&Verdict::Restart) },
                    Some(asks) => Line { label: pane.label.clone(), said: format!("restarted; {} there asks {asks}, answer it there", pane.agent.name()), stale: true, reasons: reasons.clone() },
                });
            }
            Err(error) => {
                if let Some(text) = told_failure(&pane.label, &error) {
                    tell_board(&text);
                }
                lines.push(Line { label: pane.label.clone(), said: failed_said(&error), stale: true, reasons: reasons.clone() });
            }
        }
    }
    counted(total, total);
    let gone: Vec<(String, String)> = asked.iter()
        .filter(|(session, entry)| match only {
            None => live.get(*session).map(|pid| u64::from(*pid)) != entry["pid"].as_u64(),
            Some(only) => *session == only && !live.contains_key(only),
        })
        .map(|(session, entry)| (session.clone(), entry["question"].as_str().unwrap_or_default().to_string()))
        .collect();
    forget(&state, &gone)?;
    Ok(lines)
}

// kebbie restart says what each restart was for; an update's report leaves it out, as the update is the reason; a held line names its own.
pub fn with_reasons(lines: Vec<Line>) -> Vec<Line> {
    lines.into_iter().map(|line| match line.reasons.is_empty() || line.said.starts_with(HELD) {
        true => line,
        false => Line { said: format!("{}, as {}", line.said, line.reasons.join(", ")), ..line },
    }).collect()
}

pub fn report(lines: &[Line]) -> Vec<String> {
    let mut out = vec!["Claude and Codex sessions:".to_string()];
    if lines.is_empty() {
        out.push("  no Claude or Codex sessions running".to_string());
    }
    out.extend(lines.iter().map(|line| format!("  {}: {}", line.label, line.said)));
    out
}

// A lead or task agent started without the role and settings kebbie gives it, as herdr's own restore resumes it, runs none of kebbie's hooks and is refused its commands.
pub fn role_reason(agent: Agent, argv: &[String], lead: bool, task: bool) -> Option<&'static str> {
    if !agent.lacks_role(argv) {
        return None;
    }
    if lead { Some(LEAD_NO_ROLE) } else { task.then_some(NO_ROLE) }
}

// herdr resumes each agent of a restored pane as a plain claude --resume or codex resume, so only the reasons that restore leaves count.
fn restores(reason: &str) -> bool {
    reason == NO_ROLE || reason == LEAD_NO_ROLE
}

// After herdr's restore, each session it resumed without kebbie's role is restarted with it at once, focused or not, while it waits with an empty input box.
pub fn restore() -> Result<Vec<String>> {
    let lines = run(Mode::Restore, &mut Memory::default(), None)?;
    Ok(lines.iter().filter(|line| line.said == "restarted" || line.said.starts_with("restart failed") || line.said.starts_with("restarted;")).map(|line| format!("restore: {}: {}", line.label, line.said)).collect())
}

pub fn now_cli(all: bool) -> Result<String> {
    Ok(report(&with_reasons(run(Mode::Manual { all }, &mut Memory::default(), None)?)).join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_in_an_unnamed_pane_answers_the_resume_menu_until_herdr_calls_it_ready() {
        let menu = "  ❯ 1. Resume from summary (instant, recommended)\n    2. Resume full session as-is\n    3. Don't ask again\n\n  enter to confirm · esc to cancel";
        let full = menu.replace("  ❯ 1.", "    1.").replace("    2. Resume", "  ❯ 2. Resume");
        let mut screens = vec![menu.to_string(), full].into_iter();
        let mut looks = 0;
        let mut keys = Vec::new();
        let back = back_with(|| { looks += 1; Ok(looks > 2) }, || Ok((Agent::Claude.screens().answers)(&screens.next().unwrap_or_default())), |key| { keys.push(key.to_string()); Ok(()) }, || {}, 10).unwrap();
        assert!(back);
        assert_eq!(keys, vec!["down".to_string(), "enter".to_string()], "the same keys a named pane's start sends");
    }

    #[test]
    fn only_the_claude_in_the_leads_chat_pane_restarts_as_the_lead() {
        let pane = |id: &str| Pane::from_agent(&json!({ "agent": "claude", "pane_id": id, "workspace_id": "w_lead", "agent_session": { "value": "s1" } })).unwrap();
        assert!(in_chat(&pane("p_chat"), Some("p_chat")));
        assert!(!in_chat(&pane("p_board"), Some("p_chat")), "the board's pane is never restarted as the lead");
        assert!(!in_chat(&pane("p_chat"), None), "no chat pane, no lead to restart");
        let source = include_str!("restart.rs");
        let start = source.find("\npub fn run_counted(").unwrap();
        let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
        assert!(body.contains("if lead && !in_chat(&pane, lead_chat.as_deref())"), "{body}");
    }

    #[test]
    fn only_the_lead_and_task_sessions_are_kebbies_to_restart() {
        let pane = |workspace: &str, cwd: &str| Pane::from_agent(&json!({ "agent": "claude", "pane_id": "p1", "workspace_id": workspace, "cwd": cwd, "agent_session": { "value": "s1" } }));
        let own = pane("w-lead", "/tmp/elsewhere").expect("a claude pane");
        assert!(ours(&own, None, Some("w-lead")), "the lead Space's Claude is kebbie's");
        let other = pane("w-other", "/tmp/elsewhere").expect("a claude pane");
        assert!(!ours(&other, None, Some("w-lead")), "a Claude of the user's own outside a task is left alone");
        assert!(!ours(&other, None, None), "with no lead Space nothing outside a task is kebbie's");
    }
    use crate::agent::claude::lacks_role;

    fn entry(at: u64, exe: &str, reasons: &[&str], kebbie: Option<&str>, started: Option<&str>) -> Value {
        json!({ "at": at, "exe": exe, "reasons": reasons, "kebbie": kebbie, "started": started })
    }

    #[test]
    fn a_session_whose_hooks_run_a_kebbie_that_is_gone_is_stale_until_a_restart_writes_its_settings_again() {
        let dir = crate::sh::test_dir("restart-hooks-gone");
        let kebbie = dir.join("kebbie");
        crate::executable::write(&kebbie, "#!/bin/sh\n").unwrap();
        let written = |program: &str| serde_json::from_str::<Value>(&crate::agent::claude::settings(program, "billing@app", None, None)).unwrap();
        assert!(gone_hooks(&written(&kebbie.to_string_lossy())).is_empty());
        let missing = dir.join("gone/kebbie");
        assert_eq!(gone_hooks(&written(&missing.to_string_lossy())), [missing.to_string_lossy().to_string()], "a kebbie binary that is gone fails its evidence and gate hooks silently");
        let file = dir.join("billing@app.settings.json");
        std::fs::write(&file, written(&missing.to_string_lossy()).to_string()).unwrap();
        let argv = |words: &[&str]| words.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        assert!(hooks_gone_in(&argv(&["claude", "--settings", &file.to_string_lossy(), "--resume", "x"])));
        assert!(hooks_gone_in(&argv(&["claude", &format!("--settings={}", file.display())])));
        assert!(!hooks_gone_in(&argv(&["claude", "--resume", "x"])));
        let source = include_str!("restart.rs");
        let run = &source[source.find("\npub fn run_counted(").unwrap()..];
        assert!(run.find("hooks_gone_in").unwrap() < run.find("held_back(").unwrap(), "the reason counts like any other, so a busy session restarts once idle");
        assert!(sticky(&json!({ "reasons": [HOOKS_GONE] })) == [HOOKS_GONE], "a restart that left the hooks broken is not repeated");
        let exe = "/v/2.1.310";
        let held = held_back(Some(&in_process(entry(1000, exe, &[HOOKS_GONE], None, None))), &in_process(entry(99_999, exe, &[HOOKS_GONE], None, None)), true).unwrap();
        assert_eq!(held, "its hooks run a kebbie that is gone after a restart already; restarting again would not mend it", "the held line names its own reason, not Claude Code's version");
        let held = held_back(Some(&in_process(entry(1000, exe, &[NO_ROLE], None, None))), &in_process(entry(99_999, exe, &[NO_ROLE], None, None)), true).unwrap();
        assert_eq!(held, "it runs without its task role after a restart already; restarting again would not mend it");
        let restarted = Line { label: "billing@app".to_string(), said: "restarted".to_string(), stale: false, reasons: vec![HOOKS_GONE.to_string()] };
        assert_eq!(report(&with_reasons(vec![restarted.clone()]))[1], "  billing@app: restarted, as its hooks run a kebbie that is gone", "kebbie restart says why it restarted a session");
        assert_eq!(report(&[restarted])[1], "  billing@app: restarted");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_lead_or_task_that_herdr_resumed_without_kebbies_role_is_restarted_with_it_at_once() {
        let dir = scratch("restart-role");
        let (role, settings) = (dir.join("lead.md"), dir.join("lead.settings.json"));
        std::fs::write(&role, "").unwrap();
        std::fs::write(&settings, "{}").unwrap();
        let argv = |words: &[&str]| words.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        let restored = argv(&["claude", "--resume", "1b2c"]);
        assert_eq!(role_reason(Agent::Claude, &restored, true, false), Some(LEAD_NO_ROLE), "herdr's restore resumes the lead as a plain claude --resume");
        assert_eq!(role_reason(Agent::Claude, &restored, false, true), Some(NO_ROLE));
        assert_eq!(role_reason(Agent::Claude, &restored, false, false), None, "a Claude of the user's own is none of kebbie's");
        let kebbies = argv(&["claude", "--append-system-prompt-file", &role.to_string_lossy(), "--settings", &settings.to_string_lossy(), "--resume", "1b2c"]);
        assert_eq!(role_reason(Agent::Claude, &kebbies, true, false), None);
        assert!(restores(LEAD_NO_ROLE) && restores(NO_ROLE) && !restores(KEBBIE_UPDATE) && !restores(HOOKS_GONE), "after a restore only what herdr left off counts");
        let restore = |focused: bool| decide(Mode::Restore, false, &facts(true, true, focused, 0), || false);
        assert_eq!((restore(false), restore(true)), (Verdict::Restart, Verdict::Restart), "with restart.auto off and the user in its pane, the restored lead gets its role back");
        assert_eq!(decide(Mode::Restore, true, &facts(true, false, false, 0), || false), Verdict::Busy, "a turn is never cut off");
        assert_eq!(with_draft(Mode::Restore, Verdict::Restart, || Draft::Unreadable), Verdict::Drafted, "a box kebbie cannot read may hold what the user typed since");
        let entry = |at: u64| json!({ "at": at, "exe": "/bin/claude", "reasons": [LEAD_NO_ROLE], "pid": 4242, "start": 7 });
        assert!(held_back(Some(&entry(0)), &entry(10), true).is_some_and(|why| why.contains("restarting again would not mend it")), "a restart that left it without its role is not repeated");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn in_process(mut entry: Value) -> Value {
        (entry["pid"], entry["start"]) = (json!(4242), json!(5000));
        entry
    }

    #[test]
    fn a_restart_that_left_a_session_without_its_role_holds_back_only_the_process_it_started() {
        let exe = "/v/2.1.310";
        let restarted = after_restart(entry(1000, exe, &[NO_ROLE], None, None), Some((4242, 1003)));
        let now = |pid: u64, start: u64| json!({ "at": 99_999, "exe": exe, "reasons": [NO_ROLE], "pid": pid, "start": start });
        assert!(held_back(Some(&restarted), &now(4242, 1003 + START_SLACK), true).is_some(), "the Claude the restart started without its role is not restarted again");
        assert_eq!(held_back(Some(&restarted), &now(777, 90_000), true), None, "a reboot or herdr's restore started another Claude without its role, which a restart mends again");
        assert_eq!(held_back(Some(&restarted), &now(4242, 90_000), true), None, "a process id used again after a reboot is another process");
        assert_eq!(held_back(Some(&entry(1000, exe, &[NO_ROLE], None, None)), &now(4242, 1003), true), None, "a record that names no process, written before kebbie kept one, holds nothing back");
        assert_eq!(held_back(Some(&after_restart(entry(1000, exe, &[LEAD_NO_ROLE], None, None), None)), &json!({ "at": 99_999, "exe": exe, "reasons": [LEAD_NO_ROLE], "pid": 4242, "start": 1003 }), true), None, "a restart whose new process could not be read holds nothing back");
        let newer = ["a newer Claude Code"];
        assert!(held_back(Some(&after_restart(entry(1000, exe, &newer, None, None), Some((4242, 1003)))), &json!({ "at": 99_999, "exe": exe, "reasons": newer, "pid": 777, "start": 90_000 }), true).is_some(), "the shell starts the same older Claude Code in any process");
        let source = include_str!("restart.rs");
        let run = &source[source.find("\npub fn run_counted(").unwrap()..];
        assert!(run.find("after_restart(record").unwrap() < run.find("note_attempt(").unwrap(), "the record kept names the process the restart started");
    }

    #[test]
    fn a_session_restarted_lately_or_into_the_same_claude_is_held_back() {
        let reasons = ["a newer Claude Code"];
        let (old, newer) = ("/opt/devbox/claude-2.1.296/bin/claude", "/opt/devbox/claude-2.1.304/bin/claude");
        let last = entry(1000, old, &reasons, None, None);
        assert!(held_back(Some(&last), &entry(99_999, old, &reasons, None, None), true).unwrap().contains("same Claude Code"), "a restart that brought back the same Claude is never repeated, not even by hand");
        assert!(held_back(Some(&last), &entry(1000 + 60, newer, &reasons, None, None), false).unwrap().contains("restarted 1 min ago"), "the routine waits out the cooldown");
        assert_eq!(held_back(Some(&last), &entry(1000 + COOLDOWN, newer, &reasons, None, None), false), None);
        assert_eq!(held_back(Some(&last), &entry(1000 + 60, newer, &reasons, None, None), true), None, "kebbie restart by hand skips the cooldown");
        assert_eq!(held_back(None, &entry(1000, old, &reasons, None, None), false), None);
    }

    #[test]
    fn each_kebbie_update_restarts_a_session_again_on_the_same_claude_code() {
        let exe = "/Users/u/.local/share/claude/versions/2.1.310";
        let last = entry(1000, exe, &[KEBBIE_UPDATE, "plugin kebbie updated"], Some("kebbie 0.30.0"), Some("kebbie 0.29.0"));
        let next = entry(1000 + COOLDOWN, exe, &[KEBBIE_UPDATE, "plugin kebbie updated"], Some("kebbie 0.31.0"), Some("kebbie 0.30.0"));
        assert_eq!(held_back(Some(&last), &next, false), None, "the next kebbie update restarts it again");
        let before = json!({ "at": 1000, "exe": exe, "reasons": [KEBBIE_UPDATE, "plugin kebbie updated"] });
        assert_eq!(held_back(Some(&before), &entry(1000 + COOLDOWN, exe, &[KEBBIE_UPDATE, "plugin kebbie updated"], Some("kebbie 0.31.0"), Some("kebbie 0.30.0")), false), None, "a record from before kebbie kept versions holds nothing back");
        assert_eq!(held_back(Some(&entry(1000, exe, &["plugin vault updated"], None, None)), &entry(1000 + COOLDOWN, exe, &["plugin vault updated"], None, None), false), None, "a later plugin update restarts it again");
        let claude_too = entry(1000 + COOLDOWN, exe, &["a newer Claude Code", KEBBIE_UPDATE], Some("kebbie 0.31.0"), Some("kebbie 0.30.0"));
        assert_eq!(held_back(Some(&entry(1000, exe, &["a newer Claude Code"], None, None)), &claude_too, false), None, "a held Claude Code does not hold back the new kebbie");
    }

    #[test]
    fn a_restart_that_left_the_session_on_its_kebbie_is_not_repeated_by_the_routine() {
        let exe = "/v/2.1.310";
        let last = entry(1000, exe, &[KEBBIE_UPDATE], Some("kebbie 0.31.0"), Some("kebbie 0.30.0"));
        let again = entry(1000 + 10 * COOLDOWN, exe, &[KEBBIE_UPDATE], Some("kebbie 0.31.0"), Some("kebbie 0.30.0"));
        assert_eq!(held_back(Some(&last), &again, false).unwrap(), "a restart onto kebbie 0.31.0 left it on kebbie 0.30.0; restarting again would not move it");
        assert_eq!(held_back(Some(&last), &again, true), None, "kebbie restart by hand tries again");
        let mut reasons = vec![KEBBIE_UPDATE.to_string(), "plugin kebbie updated".to_string()];
        on_installed(&mut reasons, Some("kebbie 0.30.0"), "kebbie 0.31.0");
        assert_eq!(reasons, [KEBBIE_UPDATE, "plugin kebbie updated"], "a session on an older kebbie is stale for the update");
        on_installed(&mut reasons, Some("kebbie 0.31.0"), "kebbie 0.31.0");
        assert_eq!(reasons, ["plugin kebbie updated"], "a session that started on the installed kebbie is not");
        on_installed(&mut reasons, None, "kebbie 0.31.0");
        assert_eq!(reasons, ["plugin kebbie updated"]);
    }

    #[test]
    fn a_session_on_a_newer_kebbie_than_the_installed_one_is_not_restarted_onto_it() {
        let stale = || vec![KEBBIE_UPDATE.to_string()];
        let mut reasons = stale();
        on_installed(&mut reasons, Some("kebbie 0.41.3 (b223228 2026-11-24)"), "kebbie 0.41.3 (e05660a 2026-11-19)");
        assert!(reasons.is_empty(), "restarting would move it back to an older build");
        let mut reasons = stale();
        on_installed(&mut reasons, Some("kebbie 0.41.3 (e05660a 2026-11-19)"), "kebbie 0.41.3 (b223228 2026-11-24)");
        assert_eq!(reasons, [KEBBIE_UPDATE], "an older session takes the update");
        let mut reasons = stale();
        on_installed(&mut reasons, Some("kebbie 0.41.3 (aaaaaaa 2026-11-24)"), "kebbie 0.41.3 (b223228 2026-11-24)");
        assert_eq!(reasons, [KEBBIE_UPDATE], "two builds of one day cannot be ordered, so the installed one is taken as before");
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kebbie-restart-{name}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_task_in_a_discussion_with_the_user_is_never_restarted_by_kebbie_but_the_users_own_restart_goes_ahead() {
        for mode in [ROUTINE, Mode::Update] {
            assert_eq!(in_discussion(mode, Verdict::Restart, || true), Verdict::Discussing, "{mode:?}");
            assert_eq!(in_discussion(mode, Verdict::Ask, || true), Verdict::Discussing, "{mode:?}: no question about background work while they talk");
            assert_eq!(in_discussion(mode, Verdict::Restart, || false), Verdict::Restart, "{mode:?}");
        }
        assert_eq!(in_discussion(Mode::Manual { all: false }, Verdict::Restart, || true), Verdict::Restart, "the user's own restart");
        assert_eq!(in_discussion(ROUTINE, Verdict::Fresh, || true), Verdict::Fresh);
        assert_eq!(Verdict::Discussing.words(true), "in a discussion with you: restarts once you close it");
        let source = include_str!("restart.rs");
        let round = &source[source.find("let verdict = in_discussion(").unwrap()..];
        assert!(round.find("let verdict = in_discussion(").unwrap() < round.find("perform(&pane").unwrap(), "the discussion is read before any restart");
    }

    fn facts(stale: bool, waiting: bool, focused: bool, idle_for: u64) -> Facts {
        Facts { stale, waiting, focused, idle_for, asked: false, answer: None, overdue: false }
    }

    const ROUTINE: Mode = Mode::Routine { min_idle: 600 };

    #[test]
    fn a_stale_session_restarts_only_when_idle_unfocused_and_quiet_long_enough() {
        let none = || false;
        assert_eq!(decide(ROUTINE, true, &facts(true, true, false, 600), none), Verdict::Restart);
        assert_eq!(decide(ROUTINE, true, &facts(true, true, false, 599), none), Verdict::Quiet);
        assert_eq!(decide(ROUTINE, true, &facts(false, true, false, 9999), none), Verdict::Fresh);
        assert_eq!(decide(Mode::Update, true, &facts(true, true, false, 0), none), Verdict::Restart, "kebbie update does not wait the idle minutes");
        assert_eq!(decide(Mode::Manual { all: false }, true, &facts(false, true, false, 0), none), Verdict::Fresh);
        assert_eq!(decide(Mode::Manual { all: true }, true, &facts(false, true, false, 0), none), Verdict::Restart, "--all restarts a free session that is current");
    }

    #[test]
    fn a_lead_behind_on_kebbies_hooks_restarts_in_the_pane_the_user_stays_in_once_overdue_and_never_mid_turn() {
        let mode = mode_for(ROUTINE, true);
        let mut memory = Memory::default();
        let at = 1_000_000;
        let round = |memory: &mut Memory, now: u64, waiting: bool| {
            let overdue = overdue(memory.behind_for("lead-1", true, now), memory.waited_for("lead-1", waiting, now), mode);
            let facts = Facts { overdue, idle_for: memory.idle_for("lead-1", false, None, now), ..facts(true, waiting, true, 0) };
            decide(mode, true, &facts, || false)
        };
        assert_eq!(round(&mut memory, at, true), Verdict::Focused, "the user is in its pane: it waits for them to leave");
        assert_eq!(round(&mut memory, at + SETTINGS_OVERDUE - 1, true), Verdict::Focused);
        assert_eq!(round(&mut memory, at + SETTINGS_OVERDUE, false), Verdict::Busy, "a turn is never cut off");
        assert_eq!(round(&mut memory, at + SETTINGS_OVERDUE + LEAD_IDLE - 1, true), Verdict::Focused, "a turn just ended: the user may be reading or about to type");
        assert_eq!(round(&mut memory, at + SETTINGS_OVERDUE + 2 * LEAD_IDLE, true), Verdict::Restart, "overdue: the user who never leaves its pane still gets the hooks");
        assert_eq!(with_screen(mode, Verdict::Restart, Agent::Claude, "", || false, || None), Verdict::Drafted, "and only with an input box kebbie reads empty");
        let overdue_facts = Facts { overdue: true, ..facts(true, true, true, 0) };
        for other in [Mode::Update, Mode::Manual { all: false }] {
            assert_eq!(decide(other, true, &overdue_facts, || false), Verdict::Focused, "{other:?}: only the routine restarts a focused pane");
        }
        assert_eq!(decide(mode, true, &overdue_facts, || true), Verdict::Ask, "background work still waits for the user's yes");
        assert_eq!(decide(mode, false, &overdue_facts, || false), Verdict::Manual, "restart.auto off still restarts nothing");
        assert!(!overdue(SETTINGS_OVERDUE, LEAD_IDLE, Mode::Update));
        assert!(!overdue(SETTINGS_OVERDUE * 10, LEAD_IDLE - 1, mode));
        memory.behind_for("lead-1", false, at + SETTINGS_OVERDUE * 3);
        assert_eq!(memory.behind_for("lead-1", true, at + SETTINGS_OVERDUE * 3), 0, "a lead that caught up starts its clock again the next time it falls behind");
    }

    #[test]
    fn a_lead_on_settings_without_a_hook_kebbie_writes_now_is_behind_and_one_on_todays_settings_is_not() {
        let kebbie = "/opt/kebbie/kebbie";
        let today: Value = serde_json::from_str(&lead::settings_for(kebbie, false)).unwrap();
        assert!(!lacks_hooks(&today, &today));
        let mut advised = today.clone();
        advised["advisorModel"] = json!("opus");
        advised["permissions"]["allow"] = json!([]);
        assert!(!lacks_hooks(&advised, &today), "only the hooks count: the advisor and the allow list differ by machine");
        let mut old = today.clone();
        old["hooks"]["UserPromptSubmit"][0]["hooks"].as_array_mut().unwrap().retain(|hook| !hook["command"].as_str().unwrap().ends_with(crate::word::WORD_HOOK));
        old["hooks"].as_object_mut().unwrap().remove("Stop");
        assert!(lacks_hooks(&old, &today), "the lead from before the word hook, as it ran for weeks");
        assert!(lacks_hooks(&json!({}), &today));
        let moved: Value = serde_json::from_str(&lead::settings_for("/elsewhere/kebbie", false)).unwrap();
        assert!(lacks_hooks(&moved, &today), "hooks that run another kebbie are not today's");
        let dir = scratch("settings-behind");
        let file = dir.join("lead.settings.json");
        std::fs::write(&file, old.to_string()).unwrap();
        let argv = ["claude".to_string(), "--settings".to_string(), file.to_string_lossy().to_string()];
        assert!(settings_behind_in(&argv, kebbie));
        std::fs::write(&file, today.to_string()).unwrap();
        assert!(!settings_behind_in(&argv, kebbie));
        assert!(!settings_behind_in(&["claude".to_string()], kebbie), "no settings file is the missing role's reason, not this one");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stale_lead_started_fresh_restarts_before_its_first_reply_while_a_task_without_a_conversation_is_skipped() {
        assert_eq!(with_conversation(Verdict::Restart, true, false), Verdict::Restart, "kebbie lead --restart starts the recorded conversation that has no file yet");
        assert_eq!(with_conversation(Verdict::Restart, false, false), Verdict::Skip("its conversation file is not found".to_string()));
        assert_eq!(with_conversation(Verdict::Restart, false, true), Verdict::Restart);
        assert_eq!(with_conversation(Verdict::Focused, true, false), Verdict::Focused);
    }

    #[test]
    fn a_focused_busy_or_background_working_session_is_never_restarted_without_a_yes() {
        let modes = [ROUTINE, Mode::Update, Mode::Manual { all: false }, Mode::Manual { all: true }];
        for mode in modes {
            assert_eq!(decide(mode, true, &facts(true, true, true, 99_999), || false), Verdict::Focused, "{mode:?}");
            assert_eq!(decide(mode, true, &facts(true, false, false, 99_999), || false), Verdict::Busy, "{mode:?}");
            assert_eq!(decide(mode, true, &facts(true, false, true, 99_999), || false), Verdict::Busy, "{mode:?}");
            assert_eq!(decide(mode, true, &facts(true, true, false, 99_999), || true), Verdict::Ask, "{mode:?}");
            let asked = Facts { asked: true, ..facts(true, true, false, 99_999) };
            assert_eq!(decide(mode, true, &asked, || true), Verdict::Asked, "{mode:?}: asked once, not every tick");
            let no = Facts { asked: true, answer: Some(Answer::No), ..facts(true, true, false, 99_999) };
            assert_eq!(decide(mode, true, &no, || true), Verdict::Keep, "{mode:?}");
            assert_eq!(decide(mode, true, &no, || false), Verdict::Restart, "{mode:?}: no keeps it only until its background work is done");
            let yes = Facts { asked: true, answer: Some(Answer::Yes), ..facts(true, true, false, 99_999) };
            assert_eq!(decide(mode, true, &yes, || true), Verdict::Restart, "{mode:?}");
            let yes_but_focused = Facts { focused: true, ..yes };
            assert_eq!(decide(mode, true, &yes_but_focused, || true), Verdict::Focused, "{mode:?}: a yes never reaches the pane you are in");
        }
    }

    #[test]
    fn with_auto_off_the_routine_and_update_leave_every_session_and_only_kebbie_restart_acts() {
        let mut looked = false;
        assert_eq!(decide(ROUTINE, false, &facts(true, true, false, 99_999), || { looked = true; true }), Verdict::Manual);
        assert!(!looked, "the routine never looks for background work, so it never asks");
        assert_eq!(decide(Mode::Update, false, &facts(true, true, false, 0), || false), Verdict::Manual);
        assert_eq!(Verdict::Manual.words(false), "stale: run kebbie restart when you want it");
        assert!(Verdict::Manual.stale(), "the board still marks it");
        assert_eq!(decide(Mode::Manual { all: false }, false, &facts(true, true, false, 0), || false), Verdict::Restart);
        assert_eq!(decide(Mode::Manual { all: false }, false, &facts(true, true, true, 0), || false), Verdict::Focused);
    }

    #[test]
    fn each_verdict_says_what_happens_to_the_session() {
        assert_eq!(Verdict::Restart.words(true), "restarted");
        assert_eq!(Verdict::Busy.words(true), "restarts when idle");
        assert_eq!(Verdict::Focused.words(true), "you are in it: restarts when you leave it");
        assert_eq!(Verdict::Asked.words(true), "waiting for your answer: background work running");
        assert_eq!(Verdict::Skip("its session id is unknown".to_string()).words(true), "skipped: its session id is unknown");
        assert!(!Verdict::Skip(String::new()).stale() && !Verdict::Fresh.stale() && Verdict::Busy.stale());
        assert_eq!(Verdict::Drafted.words(true), "its input box holds text or cannot be read: restarts once it is empty");
        assert!(Verdict::Drafted.stale());
    }

    #[test]
    fn a_refused_lead_restart_holds_nothing_back_and_a_real_failure_is_recorded_and_told() {
        let mut restarted = Map::new();
        let attempt = entry(1000, "/v/2.1.304", &[KEBBIE_UPDATE], Some("kebbie 0.31.0"), None);
        let next = entry(1060, "/v/2.1.304", &[KEBBIE_UPDATE], Some("kebbie 0.31.0"), None);
        let refused: Result<tasks::Started> = Err("Not restarted: the lead is working.".to_string());
        assert!(!note_attempt(&mut restarted, "s1", attempt.clone(), &refused));
        assert!(held_back(restarted.get("s1"), &next, false).is_none(), "the next round tries again");
        assert_eq!(told_failure("lead", "Not restarted: the lead is working."), None, "a refusal is not a failure to tell");
        assert_eq!(failed_said("Not restarted: the lead is working."), "not restarted yet: the lead is working");
        let failed: Result<tasks::Started> = Err("Claude did not come back in pane p_9".to_string());
        assert!(note_attempt(&mut restarted, "s1", attempt, &failed));
        assert!(held_back(restarted.get("s1"), &next, false).is_some(), "a failure that ended a Claude waits out the cooldown");
        assert_eq!(told_failure("lead", "Claude did not come back in pane p_9").as_deref(), Some("Restarting lead failed: Claude did not come back in pane p_9"));
        assert_eq!(failed_said("Claude did not come back in pane p_9"), "restart failed: Claude did not come back in pane p_9");
    }

    #[test]
    fn a_restart_never_ends_a_claude_over_unsent_text_and_on_its_own_waits_on_a_box_it_cannot_read() {
        let typed = || Draft::Typed("half a thought".to_string());
        for mode in [ROUTINE, Mode::Update, Mode::Manual { all: false }] {
            assert_eq!(with_draft(mode, Verdict::Restart, typed), Verdict::Drafted, "{mode:?}");
            assert_eq!(with_draft(mode, Verdict::Restart, || Draft::Empty), Verdict::Restart, "{mode:?}");
        }
        assert_eq!(with_draft(ROUTINE, Verdict::Restart, || Draft::Unreadable), Verdict::Drafted);
        assert_eq!(with_draft(Mode::Update, Verdict::Restart, || Draft::Unreadable), Verdict::Drafted);
        assert_eq!(with_draft(Mode::Manual { all: false }, Verdict::Restart, || Draft::Unreadable), Verdict::Restart, "kebbie restart by hand goes ahead");
        assert_eq!(with_draft(ROUTINE, Verdict::Busy, || panic!("a busy session's box is not read")), Verdict::Busy);
    }

    #[test]
    fn the_lead_restarts_on_its_own_a_minute_after_the_user_left_its_pane_but_never_while_they_are_in_it_or_it_has_background_work() {
        let lead = mode_for(ROUTINE, true);
        assert_eq!(lead, Mode::Routine { min_idle: LEAD_IDLE });
        assert_eq!(mode_for(ROUTINE, false), ROUTINE, "a task waits the idle minutes");
        assert_eq!(mode_for(Mode::Routine { min_idle: 30 }, true), Mode::Routine { min_idle: 30 });
        assert_eq!(decide(lead, true, &facts(true, true, false, LEAD_IDLE), || false), Verdict::Restart);
        assert_eq!(decide(lead, true, &facts(true, true, false, LEAD_IDLE - 1), || false), Verdict::Quiet);
        assert_eq!(decide(lead, true, &facts(true, true, true, 99_999), || false), Verdict::Focused, "the user's keys would land in a pane being ended");
        assert_eq!(decide(lead, true, &facts(true, true, false, 99_999), || true), Verdict::Ask, "background work is asked about");
        assert_eq!(decide(lead, false, &facts(true, true, false, 99_999), || false), Verdict::Manual, "restart.auto = false restarts nothing on its own");
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn the_restart_keeps_the_flags_and_drops_the_old_conversation_and_prompt() {
        let lead = argv(&["claude", "--append-system-prompt-file", "/s/roles/lead.md", "--settings", "/s/roles/lead.settings.json", "--resume", "99137e9d"]);
        assert_eq!(Agent::Claude.resume_args(&lead, "new-id").unwrap(), argv(&["--append-system-prompt-file", "/s/roles/lead.md", "--settings", "/s/roles/lead.settings.json", "--resume", "new-id"]));
        let task = argv(&["/opt/homebrew/bin/claude", "--permission-mode", "acceptEdits", "--settings", "/s/x.json", "--session-id", "0b5e", "--dangerously-skip-permissions", "--add-dir", "/a", "/b", "--model=opus", "-c", "fix the bug"]);
        assert_eq!(Agent::Claude.resume_args(&task, "id").unwrap(), argv(&["--permission-mode", "acceptEdits", "--settings", "/s/x.json", "--dangerously-skip-permissions", "--add-dir", "/a", "/b", "--model=opus", "--resume", "id"]));
        assert_eq!(Agent::Claude.resume_args(&argv(&["claude", "--plugin-dir", "/p", "-r", "--", "--model", "x"]), "id").unwrap(), argv(&["--plugin-dir", "/p", "--resume", "id"]));
        assert_eq!(Agent::Claude.resume_args(&argv(&["claude", "explain this", "--resume=abc", "--fork-session"]), "id").unwrap(), argv(&["--resume", "id"]));
        assert_eq!(Agent::Claude.resume_args(&argv(&["node", "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js", "--model", "sonnet", "hello"]), "id").unwrap(), argv(&["--model", "sonnet", "--resume", "id"]));
        assert_eq!(Agent::Claude.resume_args(&argv(&["claude", "--debug", "hooks"]), "id").unwrap(), argv(&["--debug", "hooks", "--resume", "id"]));
    }

    #[test]
    fn a_restart_that_waits_at_the_trust_prompt_tells_the_board_to_answer_it_rather_than_that_it_runs() {
        let reasons = ["kebbie was rebuilt".to_string()];
        assert_eq!(restarted_said("billing@app", Agent::Claude, &reasons, &tasks::Started::Ready, true), "Restarted billing@app with claude --resume, as it ran older code (kebbie was rebuilt).");
        let waits = restarted_said("billing@app", Agent::Claude, &reasons, &tasks::Started::AwaitsTrust, true);
        assert!(waits.contains("asks whether you trust its folder") && waits.contains("Answer it there, and it resumes its conversation") && !waits.contains("with claude --resume"), "{waits}");
        let source = include_str!("restart.rs").split("#[cfg(test)]").next().unwrap();
        assert!(source.contains("Ok((started, resumed)) => {") && source.contains("tell_board(&restarted_said(&pane.label, pane.agent, &reasons, &started, resumed))"), "the board hears how the restart came out");
    }

    #[test]
    fn a_session_nothing_was_said_in_has_no_conversation_to_resume_and_the_lead_starts_a_new_one() {
        let home = scratch("unspoken");
        let dir = crate::agent::claude::transcripts_dir(&home, Path::new("/lead"));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(transcript(&home, Some(Path::new("/lead")), "f9ae"), None, "Claude Code writes no file until something is said");
        std::fs::write(dir.join("f9ae.jsonl"), "{\"type\":\"cost-state\",\"sessionId\":\"f9ae\"}\n{\"type\":\"permission-mode\",\"permissionMode\":\"auto\",\"sessionId\":\"f9ae\"}\n").unwrap();
        assert_eq!(transcript(&home, Some(Path::new("/lead")), "f9ae"), None, "claude --resume finds no conversation in bookkeeping lines alone");
        assert_eq!(with_conversation(Verdict::Restart, false, false), Verdict::Skip("its conversation file is not found".to_string()), "a task without one is not resumed");
        std::fs::write(dir.join("f9ae.jsonl"), "{\"type\":\"permission-mode\",\"sessionId\":\"f9ae\"}\n{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"},\"sessionId\":\"f9ae\"}\n").unwrap();
        assert_eq!(transcript(&home, Some(Path::new("/lead")), "f9ae"), Some(dir.join("f9ae.jsonl")));
        let reasons = ["Claude Code 2.1.325 → 2.1.326".to_string()];
        assert_eq!(restarted_said("lead", Agent::Claude, &reasons, &tasks::Started::Ready, false), "Restarted lead with a new conversation, as it ran older code (Claude Code 2.1.325 → 2.1.326) and had none to resume.");
        let lead = include_str!("lead.rs").split("\n#[cfg(test)]").next().unwrap();
        assert!(lead.contains("Err(error) if error.starts_with(crate::agent::claude::RESUME_FAILED) => {\n                let fresh = tasks::new_session_id()?;\n                start_chat(&pane, Session::New(fresh.clone()), with_promises(None, true).as_deref(), Some(why))?;"), "a lead whose resume falls back to its shell starts a new conversation in the same pane");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_task_claude_without_its_settings_or_role_file_is_told_apart() {
        let dir = scratch("role");
        let (settings, role) = (dir.join("t@r.settings.json"), dir.join("t@r.md"));
        std::fs::write(&settings, "{}").unwrap();
        std::fs::write(&role, "role").unwrap();
        let (settings, role) = (settings.to_string_lossy().to_string(), role.to_string_lossy().to_string());
        assert!(!lacks_role(&argv(&["claude", "--settings", &settings, "--append-system-prompt-file", &role, "--resume", "id"])));
        assert!(!lacks_role(&argv(&["claude", &format!("--settings={settings}"), &format!("--append-system-prompt-file={role}")])));
        assert!(lacks_role(&argv(&["claude", "--permission-mode", "acceptEdits", "--resume", "id"])), "started before kebbie gave tasks a role");
        assert!(lacks_role(&argv(&["claude", "--settings", &settings, "--resume", "id"])));
        assert!(lacks_role(&argv(&["claude", "--settings", &settings, "--append-system-prompt-file", &format!("{role}.gone")])), "its role file was lost");
        let source = include_str!("restart.rs").split("#[cfg(test)]").next().unwrap();
        assert!(source.contains("role_reason(pane.agent, argv, lead, cwd.as_deref().and_then(tasks::task_at).is_some())"), "a lead or task Claude without its role counts as stale, so it is restarted with it");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_command_line_kebbie_cannot_place_is_refused_rather_than_restarted_blind() {
        assert!(Agent::Claude.resume_args(&argv(&["claude", "--brand-new-flag", "maybe a prompt"]), "id").unwrap_err().contains("--brand-new-flag, an option kebbie does not know"));
        assert!(Agent::Claude.resume_args(&argv(&["claude", "-p", "hi"]), "id").unwrap_err().contains("-p"));
        assert!(Agent::Claude.resume_args(&argv(&["vim", "x"]), "id").unwrap_err().contains("not claude"));
        assert!(Agent::Claude.resume_args(&argv(&["claude", "--model"]), "id").unwrap_err().contains("--model has no value"));
        assert!(Agent::Claude.resume_args(&[], "id").is_err());
    }

    #[test]
    fn ps_elapsed_times_and_claude_timestamps_read_as_seconds() {
        assert_eq!(parse_etime("01-23:23:25"), Some(86_400 + 23 * 3600 + 23 * 60 + 25));
        assert_eq!(parse_etime("  23:25\n"), Some(23 * 60 + 25));
        assert_eq!(parse_etime("1:02:03"), Some(3723));
        assert_eq!(parse_etime("x"), None);
        assert_eq!(iso_seconds("1970-01-02T00:00:01.396Z"), Some(86_401));
        assert_eq!(iso_seconds("2026-10-20T13:06:06.770Z"), Some(1_792_501_566));
    }

    fn changes() -> Changes {
        Changes { claude: Some(PathBuf::from("/v/2.1.304")), ..Changes::default() }
    }

    #[test]
    fn a_claude_on_the_keepers_path_older_than_the_sessions_own_never_makes_it_stale() {
        let dir = crate::sh::test_dir("restart-older-path");
        let (old, new) = (dir.join("claude-2.1.296/bin/claude"), dir.join("claude-2.1.304/bin/claude"));
        for (file, at) in [(&old, 1_000), (&new, 2_000)] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
            std::fs::File::options().write(true).open(file).unwrap().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(at)).unwrap();
        }
        let path_has = |claude: &Path| Changes { claude: Some(claude.canonicalize().unwrap()), ..Changes::default() };
        assert!(path_has(&old).reasons(Some(&new), 3_000, None).is_empty(), "a keeper started before the devbox moved Claude keeps the old PATH, and the lead it restarted runs the newer one");
        assert_eq!(path_has(&new).reasons(Some(&old), 3_000, None), ["a newer Claude Code"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_stale_line_carries_its_reasons_to_the_board_and_a_held_line_names_its_own_once() {
        let source = include_str!("restart.rs");
        let run = &source[source.find("\npub fn run_counted(").unwrap()..];
        let run = &run[run.find("held_back(").unwrap()..run.find("\n    counted(total, total)").unwrap()];
        assert!(!run.contains("reasons: Vec::new()"), "a line written once the reasons are known drops none of them");
        let held = Line { label: "lead".to_string(), said: format!("{HELD}a restart brought back the same Claude Code (/c), so the pane starts that one; restarting again cannot update it"), stale: true, reasons: vec!["a newer Claude Code".to_string()] };
        let manual = Line { label: "lead".to_string(), said: Verdict::Manual.words(false), stale: true, reasons: vec![OUTSIDE_LEAD_DIR.to_string()] };
        assert_eq!(crate::keeper::stale_lines(&[held.clone(), manual.clone()]), [format!("lead: {}{}a newer Claude Code", held.said, crate::keeper::REASONS), format!("lead: stale: run kebbie restart when you want it{}{OUTSIDE_LEAD_DIR}", crate::keeper::REASONS)]);
        assert_eq!(report(&with_reasons(vec![held.clone(), manual]))[1..], [format!("  lead: {}", held.said), format!("  lead: stale: run kebbie restart when you want it, as {OUTSIDE_LEAD_DIR}")]);
        let update = [Line { label: "lead".to_string(), said: "stale: run kebbie restart when you want it".to_string(), stale: true, reasons: Vec::new() }];
        assert_eq!(crate::update::live_sessions(&update, Some(&crate::keeper::stale_lines(std::slice::from_ref(&held))))[0].said, held.said, "the update window reads the said without the reasons");
    }

    #[test]
    fn a_lead_restart_says_what_started_it_in_every_mode() {
        let reasons = ["Claude Code 2.1.347 → 2.1.348".to_string(), KEBBIE_UPDATE.to_string()];
        for (mode, opens) in [(Mode::Update, "kebbie update"), (Mode::Routine { min_idle: 60 }, "it ran older code"), (Mode::Manual { all: false }, "kebbie restart was run"), (Mode::Restore, "herdr's restore")] {
            let why = lead_why(mode, &reasons);
            assert!(why.starts_with(opens) && why.contains("(Claude Code 2.1.347 → 2.1.348, kebbie update)"), "{mode:?}: {why}");
        }
        assert_eq!(lead_why(Mode::Manual { all: true }, &[]), "kebbie restart was run");
        let source = include_str!("restart.rs");
        assert!(source.contains("perform(&pane, process.cwd.as_deref(), &session, lead.then(|| lead_why(mode, &reasons)).as_deref())"), "the round hands the lead's restart its reason");
    }

    #[test]
    fn a_lead_restart_starts_its_claude_in_the_leads_own_folder() {
        let source = include_str!("lead.rs");
        let start = &source[source.find("\nfn launch_chat(").unwrap()..];
        let start = &start[..start.find("\n}\n").unwrap()];
        let cd = start.find("cd_line(&dir)").expect("the pane's shell goes to the lead's folder");
        assert!(cd < start.find("Agent::Claude.start(").unwrap(), "herdr starts Claude where the shell is, so a lead started from a renamed or other folder would stay outside its own");
        assert!(source[source.find("\nfn restart_locked(").unwrap()..].split("\n}\n").next().unwrap().contains("prepare: || prepare_chat(session, first.as_deref(), Some(why)),"), "L goes through prepare_chat and launch_chat");
    }

    #[test]
    fn a_session_is_stale_when_it_runs_another_claude_binary_or_started_before_a_change_it_loads() {
        let current = changes();
        assert!(current.reasons(Some(Path::new("/v/2.1.304")), 100, None).is_empty());
        assert_eq!(current.reasons(Some(Path::new("/v/2.1.302")), 100, None), ["Claude Code 2.1.302 → 2.1.304"]);
        assert!(current.reasons(Some(Path::new("/usr/bin/node")), 100, None).is_empty(), "an interpreter is not the install, so only the change time counts");
        let replaced = Changes { claude_changed: Some(200), ..changes() };
        assert_eq!(replaced.reasons(Some(Path::new("/usr/bin/node")), 100, None), ["a newer Claude Code"]);
        assert!(replaced.reasons(Some(Path::new("/v/2.1.304")), 300, None).is_empty());
        let plugin = |id: &str, updated: u64, project: Option<&str>| Plugin { id: id.to_string(), updated, project: project.map(PathBuf::from) };
        let plugins = Changes { plugins: vec![plugin("vault@gronare", 500, None), plugin("kebbie@kebbie", 50, None), plugin("local@x", 900, Some("/repo"))], ..changes() };
        assert_eq!(plugins.reasons(Some(Path::new("/v/2.1.304")), 100, Some(Path::new("/elsewhere"))), ["plugin vault updated"]);
        assert_eq!(plugins.reasons(Some(Path::new("/v/2.1.304")), 100, Some(Path::new("/repo/sub"))), ["plugin vault, local updated"]);
        assert!(plugins.reasons(Some(Path::new("/v/2.1.304")), 1000, None).is_empty());
        let mcp = Changes { mcp: HashMap::from([("project:/repo".to_string(), 500), ("user".to_string(), 10)]), updated: Some(700), ..changes() };
        assert_eq!(mcp.reasons(Some(Path::new("/v/2.1.304")), 100, Some(Path::new("/repo/a"))), ["MCP servers changed", "kebbie update"]);
        assert_eq!(mcp.reasons(Some(Path::new("/v/2.1.304")), 100, Some(Path::new("/other"))), ["kebbie update"]);
    }

    #[test]
    fn installed_plugins_read_their_last_update() {
        let installed = json!({ "plugins": { "vault@gronare": [{ "lastUpdated": "1970-01-01T00:01:40.000Z" }], "x@y": [{ "installedAt": "1970-01-01T00:00:10Z", "projectPath": "/repo" }], "bad@z": [{}] } });
        let mut found = plugins(&installed);
        found.sort_by(|one, other| one.id.cmp(&other.id));
        assert_eq!(found.iter().map(|plugin| (plugin.id.as_str(), plugin.updated)).collect::<Vec<_>>(), [("vault@gronare", 100), ("x@y", 10)]);
        assert_eq!(found[1].project, Some(PathBuf::from("/repo")));
    }

    #[test]
    fn an_mcp_change_is_dated_by_kebbie_from_the_first_look_on() {
        let dir = scratch("mcp");
        let record = dir.join("mcp.json");
        let first = json!({ "mcpServers": { "a": { "command": "x" } }, "projects": { "/repo": { "mcpServers": {} } } });
        assert_eq!(observe_mcp(&record, &first, 100), HashMap::from([("user".to_string(), 0)]), "what was there before kebbie looked has no change time");
        assert_eq!(observe_mcp(&record, &first, 200), HashMap::from([("user".to_string(), 0)]));
        let added = json!({ "mcpServers": { "a": { "command": "x" } }, "projects": { "/repo": { "mcpServers": { "b": {} } } } });
        assert_eq!(observe_mcp(&record, &added, 300)["project:/repo"], 300);
        let changed = json!({ "mcpServers": { "a": { "command": "y" } }, "projects": {} });
        let seen = observe_mcp(&record, &changed, 400);
        assert_eq!((seen["user"], seen["project:/repo"]), (400, 400), "a server removed is a change too");
    }

    fn lines(records: &[Value]) -> impl Iterator<Item = String> {
        records.iter().map(Value::to_string).collect::<Vec<_>>().into_iter()
    }

    fn launched(at: &str, result: Value) -> Value {
        json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t" }] }, "toolUseResult": result })
    }

    fn notification(id: &str, status: Option<&str>) -> String {
        let status = status.map(|status| format!("<status>{status}</status>\n")).unwrap_or_default();
        format!("<task-notification>\n<task-id>{id}</task-id>\n{status}<summary>x</summary>\n</task-notification>")
    }

    #[test]
    fn background_work_runs_from_its_launch_until_its_notification_with_a_status() {
        let at = "1970-01-01T00:01:40.000Z";
        let records = [
            launched(at, json!({ "stdout": "", "backgroundTaskId": "bash1" })),
            launched(at, json!({ "isAsync": true, "status": "async_launched", "agentId": "agent1" })),
            launched(at, json!({ "taskId": "mon1", "timeoutMs": 1_800_000, "persistent": false })),
            launched(at, json!({ "stdout": "", "backgroundTaskId": "bash2" })),
            json!({ "type": "queue-operation", "operation": "enqueue", "timestamp": at, "content": notification("bash1", Some("completed")) }),
            json!({ "type": "attachment", "timestamp": at, "attachment": { "type": "queued_command", "prompt": notification("agent1", Some("failed")) } }),
            json!({ "type": "user", "timestamp": at, "message": { "role": "user", "content": notification("mon1", None) } }),
        ];
        assert_eq!(background_running(lines(&records), 50, 200), ["bash2", "mon1"], "a monitor's event without a status leaves it running");
        assert_eq!(background_running(lines(&records), 50, 100 + 1800), ["bash2"], "a monitor ends at its timeout");
        assert!(background_running(lines(&records), 150, 200).is_empty(), "work launched before this process started died with the old one");
        let stopped = [launched(at, json!({ "backgroundTaskId": "bash3" })), launched(at, json!({ "message": "Successfully stopped task: bash3 (sleep 9)", "task_id": "bash3", "task_type": "local_bash" }))];
        assert!(background_running(lines(&stopped), 50, 200).is_empty());
        let resumed = [
            launched(at, json!({ "status": "async_launched", "agentId": "agent2" })),
            json!({ "type": "queue-operation", "timestamp": at, "content": notification("agent2", Some("completed")) }),
            json!({ "type": "assistant", "timestamp": at, "message": { "content": [{ "type": "tool_use", "name": "SendMessage", "input": { "to": "agent2", "message": "more" } }] } }),
        ];
        assert_eq!(background_running(lines(&resumed), 50, 200), ["agent2"], "a message to a finished agent sets it working again");
        let quoted = [launched(at, json!({ "backgroundTaskId": "bash4" })), json!({ "type": "api-request", "timestamp": at, "content": notification("bash4", Some("completed")) })];
        assert_eq!(background_running(lines(&quoted), 50, 200), ["bash4"], "a request body quoting history is not a notification");
    }

    #[test]
    fn a_lead_running_in_another_folder_counts_as_behind_and_one_in_its_own_folder_does_not() {
        let own = Path::new("/h/.local/state/kebbie/lead");
        assert!(outside_lead_dir(Some(Path::new("/h/.local/state/other/lead")), own), "another folder");
        assert!(!outside_lead_dir(Some(own), own));
        assert!(!outside_lead_dir(None, own), "an unreadable cwd is no reason to restart");
    }

    #[test]
    fn the_claude_in_a_pane_is_its_process_group_leader_not_an_mcp_server() {
        let info = json!({ "foreground_process_group_id": 4099, "shell_pid": 1927, "foreground_processes": [
            { "argv": ["python", "notes-vault-mcp"], "argv0": "python", "cwd": "/lead", "pid": 4171 },
            { "argv0": "mcp-server", "pid": 4172 },
            { "argv": ["claude", "--resume", "99137e9d"], "argv0": "claude", "cwd": "/lead", "name": "2.1.304", "pid": 4099 },
        ] });
        let process = claude_process(&info).unwrap();
        assert_eq!((process.pid, process.cwd.as_deref()), (4099, Some(Path::new("/lead"))));
        assert_eq!(process.argv.unwrap(), argv(&["claude", "--resume", "99137e9d"]));
        let unreadable = json!({ "foreground_process_group_id": 7, "foreground_processes": [{ "argv0": "claude", "pid": 7 }] });
        assert!(claude_process(&unreadable).unwrap().argv.is_none(), "an argv herdr could not read stays unknown");
        assert!(claude_process(&json!({ "foreground_processes": [] })).is_none());
    }

    #[test]
    fn a_pane_is_named_by_its_agent_name_or_its_title_and_waits_only_when_idle_and_ready() {
        let agent = json!({ "agent": "claude", "agent_session": { "value": "726d" }, "agent_status": "idle", "interactive_ready": true, "display_agent": "Remote dev", "focused": true, "cwd": "/g", "pane_id": "w1:p1", "workspace_id": "w1" });
        let pane = Pane::from_agent(&agent).unwrap();
        assert_eq!((pane.label.as_str(), pane.session.as_deref(), pane.waiting, pane.focused, pane.name), ("Remote dev (w1:p1)", Some("726d"), true, true, None));
        let mut named = agent.clone();
        named["name"] = json!("lead");
        named["agent_status"] = json!("blocked");
        let lead = Pane::from_agent(&named).unwrap();
        assert_eq!((lead.label.as_str(), lead.waiting), ("lead", false));
        let mut unready = agent.clone();
        unready["interactive_ready"] = json!(false);
        assert!(!Pane::from_agent(&unready).unwrap().waiting);
        for status in ["idle", "done"] {
            let mut current = agent.clone();
            current.as_object_mut().unwrap().remove("interactive_ready");
            current["agent_status"] = json!(status);
            assert!(Pane::from_agent(&current).unwrap().waiting, "herdr 0.9.5 sends no interactive_ready: a {status} pane still waits, or no stale session is ever restarted");
            current["interactive_ready"] = Value::Null;
            assert!(Pane::from_agent(&current).unwrap().waiting);
            current["agent_status"] = json!("working");
            assert!(!Pane::from_agent(&current).unwrap().waiting);
        }
        let mut anonymous = agent.clone();
        anonymous["agent_session"] = Value::Null;
        assert_eq!(Pane::from_agent(&anonymous).unwrap().session, None);
        assert_eq!(Pane::from_agent(&json!({ "agent": "codex", "pane_id": "p" })).map(|pane| pane.agent), Some(Agent::Codex), "a Codex pane is kebbie's");
        assert!(Pane::from_agent(&json!({ "agent": "gemini", "pane_id": "p" })).is_none());
    }

    #[test]
    fn a_codex_task_is_stale_on_a_newer_codex_or_a_kebbie_update_and_on_nothing_claude_loads() {
        let dir = crate::sh::test_dir("restart-codex-binary");
        let releases = dir.join("packages/standalone/releases");
        let (old, new) = (releases.join("0.163.0-aarch64-apple-darwin/bin/codex"), releases.join("0.164.0-aarch64-apple-darwin/bin/codex"));
        for (file, at) in [(&old, 1_000), (&new, 2_000)] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
            std::fs::File::options().write(true).open(file).unwrap().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(at)).unwrap();
        }
        let path_has = |codex: &Path| Changes { codex: Some(codex.canonicalize().unwrap()), ..Changes::default() };
        assert_eq!(path_has(&new).codex_reasons(Some(&old), 3_000), ["a newer Codex"], "Codex's standalone installer keeps the old release, so the running process's exe is still there beside the new one");
        assert!(path_has(&new).codex_reasons(Some(&new), 3_000).is_empty());
        assert!(path_has(&old).codex_reasons(Some(&new), 3_000).is_empty(), "a keeper whose PATH still finds the older release does not call the session stale");
        assert_eq!(Changes { codex_changed: Some(200), ..Changes::default() }.codex_reasons(Some(Path::new("/usr/bin/node")), 100), ["a newer Codex"], "an npm install runs under node, so the change time counts");
        let loaded = Changes { plugins: vec![Plugin { id: "vault@gronare".to_string(), updated: 500, project: None }], mcp: HashMap::from([("user".to_string(), 500)]), updated: Some(700), ..path_has(&new) };
        assert_eq!(loaded.codex_reasons(Some(&new), 100), [KEBBIE_UPDATE], "Claude's plugins and MCP servers are nothing a Codex loads");
        let held = held_back(Some(&entry(1000, "/r/0.163/bin/codex", &["a newer Codex"], None, None)), &entry(99_999, "/r/0.163/bin/codex", &["a newer Codex"], None, None), true).unwrap();
        assert_eq!(held, "a restart brought back the same Codex (/r/0.163/bin/codex), so the pane starts that one; restarting again cannot update it");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_task_resumes_from_its_task_and_the_lead_needs_a_command_line_kebbie_can_resume() {
        let old = argv(&["/Users/u/.local/bin/codex", "resume", "--model", "gpt-6.1-sol", "-c", "check_for_update_on_startup=false", "019b3136"]);
        assert_eq!(resumable(Agent::Codex, Some(&old), "019b3136", true), Ok(()), "a task's Codex needs nothing of its command line");
        assert_eq!(resumable(Agent::Codex, None, "019b3136", true), Ok(()), "a task's Codex needs no readable command line");
        assert_eq!(resumable(Agent::Claude, Some(&argv(&["claude", "--resume", "id", "--frobnicate"])), "id", true), Ok(()), "a task's Claude restored with whatever flags restarts with its task's arguments");
        assert_eq!(resumable(Agent::Claude, None, "id", true), Ok(()), "a task's Claude needs no readable command line");
        assert_eq!(resumable(Agent::Claude, Some(&argv(&["claude", "--model", "opus"])), "id", false), Ok(()), "the lead's command line is one kebbie can resume");
        assert!(resumable(Agent::Claude, None, "id", false).unwrap_err().contains("cannot be read"));
        let source = include_str!("restart.rs");
        let perform = &source[source.find("\nfn perform(").unwrap()..];
        let perform = &perform[..perform.find("\n}\n").unwrap()];
        assert!(perform.find("tasks::task_resume_args(cwd, session, pane.agent)").unwrap() < perform.find(".end(&pane.pane)").unwrap() && !perform.contains("with_role("), "a task's arguments, a Claude's as a Codex's, are built from its task before the old one ends, never patched onto the process's own");
    }

    #[test]
    fn the_codex_in_a_pane_is_its_process_group_leader() {
        let info = json!({ "foreground_process_group_id": 5120, "shell_pid": 1927, "foreground_processes": [
            { "argv": ["/Users/u/.local/bin/codex", "resume", "--sandbox", "workspace-write", "019b3136"], "argv0": "codex", "cwd": "/src/wt1.app", "pid": 5120 },
            { "argv0": "codex-code-mode-host", "pid": 5121 },
        ] });
        let process = agent_process(&info, Agent::Codex).unwrap();
        assert_eq!((process.pid, process.cwd.as_deref()), (5120, Some(Path::new("/src/wt1.app"))));
        assert_eq!(Agent::Codex.resume_args(&process.argv.unwrap(), "019b3136").unwrap(), argv(&["resume", "--sandbox", "workspace-write", "019b3136"]));
        let led_by_sh = json!({ "foreground_process_group_id": 7, "foreground_processes": [{ "argv0": "sh", "pid": 7 }, { "argv0": "codex", "pid": 8, "argv": ["codex"] }] });
        assert_eq!(agent_process(&led_by_sh, Agent::Codex).unwrap().pid, 8);
    }

    #[test]
    fn a_codex_on_a_start_up_question_or_with_a_draft_is_never_ended_and_an_empty_composer_is() {
        let update = "  Update available · 0.163.0 → 0.164.0\n\n› 1. Update now (runs `npm install -g @openai/codex`)\n  2. Skip\n  3. Skip until next version";
        assert_eq!(with_screen(Mode::Manual { all: false }, Verdict::Restart, Agent::Codex, "", || true, || Some(update.to_string())), Verdict::Busy, "its question is the user's to answer, even on kebbie restart by hand");
        assert_eq!(with_screen(ROUTINE, Verdict::Restart, Agent::Codex, "", || false, || Some(format!("• Edited src/agent/codex.rs\n{update}\n\n› Ask Codex to do anything"))), Verdict::Restart, "past its first prompt the same words on screen, in a diff, are no question of Codex's");
        assert_eq!(with_screen(ROUTINE, Verdict::Restart, Agent::Codex, "", || true, || Some("› Ask Codex to do anything\n\n  100% context left".to_string())), Verdict::Restart);
        assert_eq!(with_screen(ROUTINE, Verdict::Restart, Agent::Codex, "", || true, || Some("› fix the flaky test\n\n  100% context left".to_string())), Verdict::Drafted);
        assert_eq!(with_screen(ROUTINE, Verdict::Restart, Agent::Codex, "", || true, || None), Verdict::Drafted, "a screen that cannot be read may hold a draft");
        assert_eq!(with_screen(ROUTINE, Verdict::Busy, Agent::Codex, "", || true, || panic!("a busy session's screen is not read")), Verdict::Busy);
        let approval = "  Would you like to run the following command?\n\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)";
        assert_eq!(with_screen(ROUTINE, Verdict::Restart, Agent::Codex, "[ ! ] Action Required | Fix the flaky checkout test | wt1.app", || false, || Some(approval.to_string())), Verdict::Busy, "herdr calls a Codex on an approval idle, and a restart would end it under the question");
        assert_eq!(with_screen(Mode::Manual { all: false }, Verdict::Restart, Agent::Codex, "[ . ] Action Required | wt1.app", || false, || None), Verdict::Busy, "even on kebbie restart by hand");
        assert_eq!(restarted_said("flaky@app", Agent::Codex, &[KEBBIE_UPDATE.to_string()], &tasks::Started::Ready, true), "Restarted flaky@app with codex resume, as it ran older code (kebbie update).");
        assert!(restarted_said("flaky@app", Agent::Codex, &[KEBBIE_UPDATE.to_string()], &tasks::Started::AwaitsHooks, true).contains("; Codex there asks whether to trust the hooks"));
    }

    #[test]
    fn a_codex_task_is_restarted_like_a_claude_one_but_never_a_codex_outside_a_task_and_never_cut_from_claudes_background_work() {
        let source = include_str!("restart.rs");
        let run = &source[source.find("\npub fn run_counted(").unwrap()..];
        let run = &run[..run.find("\n}\n").unwrap()];
        assert!(run.contains("if pane.agent == Agent::Codex && (lead || task.is_none())"), "the lead and the user's own Codex sessions are left as they run");
        assert!(run.contains("tasks::codex_restart_refusal(") && run.find("tasks::codex_restart_refusal(").unwrap() < run.find("perform(").unwrap(), "a Codex task whose profile no longer loads is skipped before anything ends it");
        assert!(run.contains("Agent::Codex => changes.codex_reasons(") && run.contains("pane.agent.session_transcript("), "a Codex is judged by its own binary and its rollout");
        assert!(run.contains("|| pane.agent == Agent::Claude && transcript"), "Claude's background-work check reads a Claude transcript only");
        assert!(run.find("role_reason(pane.agent, argv").unwrap() < run.find("held_back(").unwrap(), "a Codex task started on kebbie@kebbie or without its hooks is stale like a Claude without its role");
        let perform = &source[source.find("\nfn perform(").unwrap()..];
        assert!(perform.find("codex::ready_to_start(").unwrap() < perform.find(".end(&pane.pane)").unwrap(), "a Codex is ended only when kebbie's plugin is the one it writes, so the resumed session reports");
    }

    fn ask_on_the_log(session: &str) -> String {
        let id = messages::new_id("restart");
        let asked = questions::Asked { text: format!("{session}: restart anyway?"), options: vec![("Yes".to_string(), "now".to_string()), ("No".to_string(), "later".to_string())], recommend: 2, comment: Vec::new() };
        let mut record = questions::record(&id, messages::now(), FROM, &asked, None, None);
        record["kind"] = json!(QUESTION_KIND);
        record["about"] = json!(session);
        messages::append(&record).unwrap();
        id
    }

    fn waits(id: &str) -> bool {
        questions::open_now(&messages::load()).iter().any(|question| question.id == id)
    }

    #[test]
    fn a_restart_question_no_asked_entry_names_never_waits_on_the_board() {
        let orphan = ask_on_the_log(&format!("gone-{}", std::process::id()));
        assert!(!waits(&orphan), "a restart question whose entry a run dropped, or never saved, has nothing left to restart and never heads kebbie next");
    }

    #[test]
    fn a_restart_question_waits_while_its_entry_does_and_closes_with_it() {
        let state = lead::state_dir().unwrap();
        let session = format!("asked-{}", std::process::id());
        let id = ask_on_the_log(&session);
        record_asked(&state, &session, 7, &id).unwrap();
        assert!(waits(&id), "a session kebbie asked about and still tracks waits on the board");
        forget(&state, &[(session.clone(), id.clone())]).unwrap();
        assert!(!waits(&id) && !load_asked(&state).contains_key(&session));
        assert!(messages::load().iter().any(|message| message.id == id && message.question.as_ref().is_some_and(|question| question.answered)), "the log marks the dropped question answered");
    }

    #[test]
    fn a_run_drops_only_the_entries_it_saw_and_keeps_what_others_wrote_meanwhile() {
        let state = lead::state_dir().unwrap();
        let [gone, asked_again, answered] = ["gone", "again", "answered"].map(|name| format!("{name}-{}", std::process::id()));
        record_asked(&state, &gone, 1, "q-gone").unwrap();
        record_asked(&state, &asked_again, 2, "q-new").unwrap();
        record_asked(&state, &answered, 3, "q-answered").unwrap();
        change_asked(&state, |asked| asked[&answered]["answer"] = json!("no")).unwrap();
        forget(&state, &[(gone.clone(), "q-gone".to_string()), (asked_again.clone(), "q-old".to_string())]).unwrap();
        let asked = load_asked(&state);
        assert!(!asked.contains_key(&gone));
        assert_eq!(asked[&asked_again]["question"], "q-new", "a question another run asked for the session keeps its entry");
        assert_eq!(asked[&answered]["answer"], "no", "an answer the board saved survives a run's write");
    }

    #[test]
    fn a_session_is_asked_once_per_process() {
        let asked: Map<String, Value> = json!({ "726d": { "pid": 76033, "question": "q1", "answer": null }, "9913": { "pid": 4099, "question": "q2", "answer": "no" } }).as_object().unwrap().clone();
        assert!(asked_for(&asked, "726d", 76033).is_some());
        assert!(asked_for(&asked, "726d", 80000).is_none(), "a new process is a new staleness");
        assert_eq!(answer_of(asked_for(&asked, "726d", 76033)), None);
        assert_eq!(answer_of(asked_for(&asked, "9913", 4099)), Some(Answer::No));
        assert!(asked_for(&asked, "other", 1).is_none());
    }

    #[test]
    fn the_idle_clock_restarts_whenever_the_session_works_or_is_focused() {
        let mut memory = Memory::default();
        assert_eq!(memory.idle_for("s", true, None, 1000), 0, "first seen idle with no conversation file counts from now");
        assert_eq!(memory.idle_for("s", true, None, 1600), 600);
        assert_eq!(memory.idle_for("s", false, None, 1700), 0);
        assert_eq!(memory.idle_for("s", true, None, 1800), 100, "leaving the pane starts the wait again");
    }

    struct FakeHandover {
        refuse_ask: Option<String>,
        asked: Vec<f64>,
        restarts: Vec<Result<String>>,
        told: Vec<String>,
    }

    impl HandoverEffects for FakeHandover {
        fn screen(&mut self) -> Option<String> {
            let rule = "─".repeat(60);
            Some(format!("⏺ Done.\n\n{rule}\n❯ \n{rule}\n  ⏵⏵ accept edits on (shift+tab to cycle)"))
        }

        fn ask(&mut self, used: f64) -> Result<()> {
            if let Some(why) = &self.refuse_ask {
                return Err(why.clone());
            }
            self.asked.push(used);
            Ok(())
        }

        fn restart(&mut self) -> Result<String> {
            self.restarts.remove(0)
        }

        fn tell(&mut self, text: &str) {
            self.told.push(text.to_string());
        }
    }

    fn lead_pane(session: &str, waiting: bool, focused: bool) -> Pane {
        Pane { pane: "w1:p1".to_string(), name: None, label: "lead".to_string(), session: Some(session.to_string()), waiting, focused, cwd: None, workspace: None, agent: Agent::Claude, title: String::new() }
    }

    fn handover_at(state: &Path, pane: &Pane, memory: &mut Memory, at: u64, fake: &mut FakeHandover) -> String {
        let session = pane.session.clone().unwrap();
        let round = Round { mode: Mode::Routine { min_idle: 600 }, auto: true, at, start: at.saturating_sub(1_000), used: 80.0 };
        handover_round(state, round, memory, pane, &session, None, fake).said
    }

    #[test]
    fn a_full_lead_that_is_busy_or_has_the_user_in_its_pane_is_not_asked_for_its_handover() {
        let state = scratch("handover-held");
        let at = now();
        let mut fake = FakeHandover { refuse_ask: None, asked: Vec::new(), restarts: Vec::new(), told: Vec::new() };
        let session = format!("handover-held-{}", std::process::id());
        let mut memory = Memory::default();
        memory.idle_for(&session, false, None, at - 600);
        assert_eq!(handover_at(&state, &lead_pane(&session, false, false), &mut memory, at, &mut fake), "context 80% full: restarts when idle");
        let mut memory = Memory::default();
        memory.idle_for(&session, false, None, at - 600);
        assert_eq!(handover_at(&state, &lead_pane(&session, true, true), &mut memory, at, &mut fake), "context 80% full: you are in it: restarts when you leave it");
        assert!(fake.asked.is_empty() && fake.told.is_empty(), "no request goes to a busy lead or one the user is in");
        assert_eq!(crate::lead_restart::load_request(&state), None);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn an_idle_full_lead_is_asked_once_and_a_refused_restart_on_its_handover_is_tried_again() {
        let state = scratch("handover-refused");
        let at = now();
        let session = format!("handover-refused-{}", std::process::id());
        let pane = lead_pane(&session, true, false);
        let mut memory = Memory::default();
        memory.idle_for(&session, false, None, at - 1_000);
        let mut fake = FakeHandover { refuse_ask: None, asked: Vec::new(), restarts: vec![Err(format!("{}the lead is mid-turn", lead::REFUSED)), Ok("restarted".to_string())], told: Vec::new() };
        assert_eq!(handover_at(&state, &pane, &mut memory, at - 100, &mut fake), "context 80% full: asked for its handover");
        assert_eq!(handover_at(&state, &pane, &mut memory, at - 90, &mut fake), "context 80% full: writing its handover");
        assert_eq!(fake.asked, [80.0], "asked once");
        std::fs::write(crate::lead::handover_file(&state), "billing: ready to push").unwrap();
        assert_eq!(handover_at(&state, &pane, &mut memory, at, &mut fake), "not restarted yet: the lead is mid-turn");
        assert!(fake.told.is_empty(), "a refusal tells the board nothing");
        assert_eq!(crate::lead_restart::load_request(&state).unwrap()["at"], at - 100, "a refusal keeps the request");
        assert_eq!(handover_at(&state, &pane, &mut memory, at, &mut fake), "restarted with its handover");
        assert_eq!(fake.told, [crate::lead_restart::handover_said(80.0)]);
        assert_eq!(crate::lead_restart::load_request(&state), None);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_failed_restart_on_the_handover_tells_the_board_and_asks_again_only_after_the_wait() {
        let state = scratch("handover-failed");
        let session = format!("handover-failed-{}", std::process::id());
        let pane = lead_pane(&session, true, false);
        crate::lead_restart::save_request(&state, &session, now() - 100).unwrap();
        std::fs::write(crate::lead::handover_file(&state), "billing: ready to push").unwrap();
        let at = now();
        let mut memory = Memory::default();
        memory.idle_for(&session, false, None, at - 1_000);
        let mut fake = FakeHandover { refuse_ask: None, asked: Vec::new(), restarts: vec![Err("herdr: no such pane".to_string())], told: Vec::new() };
        assert_eq!(handover_at(&state, &pane, &mut memory, at, &mut fake), "restart failed: herdr: no such pane");
        assert_eq!(fake.told, ["Restarting lead failed: herdr: no such pane"]);
        assert_eq!(crate::lead_restart::load_request(&state).unwrap()["at"], at, "the failure makes the request again from now");
        assert_eq!(handover_at(&state, &pane, &mut memory, at + 60, &mut fake), "context 80% full: writing its handover", "the old handover does not restart it again at once");
        assert_eq!(handover_at(&state, &pane, &mut memory, at + crate::lead_restart::HANDOVER_WAIT, &mut fake), "context 80% full: asked for its handover");
        assert_eq!(fake.asked, [80.0]);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_request_is_saved_before_the_lead_is_asked_and_dropped_when_the_ask_does_not_reach_it() {
        let state = scratch("handover-unsaved");
        let at = now();
        let session = format!("handover-unsaved-{}", std::process::id());
        let pane = lead_pane(&session, true, false);
        let mut memory = Memory::default();
        memory.idle_for(&session, false, None, at - 1_000);
        std::fs::write(state.join("restart"), "not a folder").unwrap();
        let mut fake = FakeHandover { refuse_ask: None, asked: Vec::new(), restarts: Vec::new(), told: Vec::new() };
        assert!(handover_at(&state, &pane, &mut memory, at, &mut fake).starts_with("context 80% full: not asked for its handover yet: "));
        assert!(fake.asked.is_empty(), "a request kebbie cannot keep is never asked, so the next round does not ask twice");
        std::fs::remove_file(state.join("restart")).unwrap();
        fake.refuse_ask = Some("its pane is gone".to_string());
        assert_eq!(handover_at(&state, &pane, &mut memory, at, &mut fake), "context 80% full: not asked for its handover yet: its pane is gone");
        assert_eq!(crate::lead_restart::load_request(&state), None, "a request that did not reach the lead is asked again next round");
        std::fs::remove_dir_all(state).unwrap();
    }
}

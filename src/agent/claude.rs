use std::time::Duration;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::Started;
use crate::herdr;
use crate::profiles::Profile;
use crate::sandbox::{Policy, Protected, TaskDirs};
use crate::sh::Result;
use crate::tasks::Session;

enum Refusal {
    NotYet,
    Starting,
    Final,
}

// A new pane's shell takes a moment to reach its prompt; until then herdr calls the pane busy, or on macOS measures the line against a shorter limit and asks for a retry; a Claude that just exited holds its agent name a moment longer.
fn refusal(error: &str) -> Refusal {
    if error.contains("agent_pane_busy") || error.contains("wait for the shell prompt and retry") || error.contains("agent_name_taken") {
        Refusal::NotYet
    } else if error.contains("agent_not_ready") || error.contains("timeout") {
        Refusal::Starting
    } else {
        Refusal::Final
    }
}

#[derive(Debug, PartialEq)]
enum Launched {
    Up(Started),
    ShellBack(String),
}

// A trust question on the screen: the key toward yes in a folder the user trusts, or an answer that is the user's alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Trust {
    Press(&'static str),
    Users,
}

// What kebbie reads on an agent's screen, and how herdr knows it: focus marks a menu's focused option, said opens the agent's own transcript lines, opens is a line a menu's question starts at, keyed is whether an option's "(y)" is a key the menu takes, and field is the rows of the box the user types into, never a menu.
pub(crate) struct Screens {
    pub kind: &'static str,
    pub name: &'static str,
    pub trust: fn(&str) -> Option<Trust>,
    pub held: fn(&str) -> Option<Started>,
    pub answers: fn(&str) -> Option<&'static str>,
    pub running: fn(&str) -> Started,
    pub input_shown: fn(&str) -> bool,
    pub focus: char,
    pub said: char,
    pub opens: fn(&str) -> bool,
    pub keyed: bool,
    pub field: fn(&[&str]) -> Option<std::ops::Range<usize>>,
}

pub(crate) const CLAUDE: Screens = Screens { kind: "claude", name: "Claude", trust: trust_question, held: |screen| asks_for_bypass(screen).then_some(Started::AwaitsBypass), answers: answers_resume, running, input_shown: |screen| !last_line(screen).is_empty(), focus: '❯', said: '⏺', opens: |_| false, keyed: false, field: input_box };

// Claude's input box opens with its focus mark right under its top rule and runs to its bottom rule.
fn input_box(lines: &[&str]) -> Option<std::ops::Range<usize>> {
    let start = (1..lines.len()).rev().find(|&at| crate::typing::is_border(lines[at - 1]) && lines[at].trim_start().trim_start_matches('│').trim_start().starts_with('❯'))?;
    let end = (start..lines.len()).find(|&at| crate::typing::is_border(lines[at])).unwrap_or(lines.len());
    Some(start..end)
}

// herdr types the agent's command into the pane's shell, so it is typed only once that shell is idle at its prompt.
pub fn start_claude(name: &str, pane: &str, args: &[&str], trusted: bool) -> Result<Started> {
    start_with(&CLAUDE, name, pane, args, trusted)
}

pub(crate) fn start_with(screens: &Screens, name: &str, pane: &str, args: &[&str], trusted: bool) -> Result<Started> {
    if screens.kind == CLAUDE.kind {
        free_from_background(args, background_sessions, stop_background, || std::thread::sleep(Duration::from_millis(500)))?;
    }
    let started = start_twice(screens, pane, || {
        wait_for_prompt(pane)?;
        type_agent(screens, name, pane, args, trusted)
    })?;
    if resumes(args) {
        match stays_up(|| Ok((herdr::foreground(pane)?.is_none(), herdr::read_pane(pane)?)), || std::thread::sleep(Duration::from_millis(500)), RESUME_LOOKS) {
            Ok(stayed) => stayed.map_err(|shown| resume_failed(pane, &shown))?,
            Err(error) => drop(may_run(error, || at_shell(pane))?),
        }
    }
    Ok(started)
}

fn at_shell(pane: &str) -> Result<bool> {
    Ok(herdr::foreground(pane)?.is_none())
}

// An error after herdr typed the agent's line says nothing of the agent: only a pane back at its shell, or gone, shows that none runs there, so start answers Err for those alone and its caller drops the session it recorded.
fn may_run(error: String, at_shell: impl FnOnce() -> Result<bool>) -> Result<Started> {
    match at_shell() {
        Ok(true) => Err(error),
        Err(gone) if gone.contains("pane_not_found") => Err(error),
        Ok(false) | Err(_) => Ok(Started::Unsettled(error)),
    }
}

pub const RESUME_FAILED: &str = "The resumed conversation did not start";
const STOP_LOOKS: usize = 10;
const HELD_IN_BACKGROUND: &str = "running in the background";

// A conversation Claude Code still runs in the background is kept, so its refusal is no failed resume that a new conversation may replace.
fn resume_failed(pane: &str, shown: &str) -> String {
    if shown.contains(HELD_IN_BACKGROUND) {
        format!("Claude Code runs this conversation in the background and would not resume it in pane {pane}: \"{shown}\"")
    } else {
        format!("{RESUME_FAILED} in pane {pane}: its shell is back at the prompt, showing \"{shown}\"")
    }
}

fn resumed_session<'a>(args: &[&'a str]) -> Option<&'a str> {
    args.iter().position(|arg| *arg == "--resume").and_then(|at| args.get(at + 1).copied()).or_else(|| args.iter().find_map(|arg| arg.strip_prefix("--resume=")))
}

#[derive(Debug, PartialEq)]
struct Held {
    id: String,
    busy: bool,
}

// The short id claude stop takes for the background session that holds this conversation, from claude agents --json, which lists only the sessions still running.
fn background_holding(listed: &Value, session: &str) -> Option<Held> {
    let entry = listed.as_array()?.iter().find(|entry| entry["kind"] == "background" && entry["sessionId"] == session && entry["state"] != "stopped")?;
    let id = entry["id"].as_str().or(entry["sessionId"].as_str())?.to_string();
    Some(Held { id, busy: entry["status"] == "busy" })
}

// A Claude Code without background sessions has no agents --json, so it holds none.
fn background_sessions() -> Value {
    let mut command = std::process::Command::new(crate::setup::claude_bin());
    command.args(["agents", "--json"]);
    let done = crate::sh::output_with_timeout(command, Duration::from_secs(10)).ok().flatten().filter(|done| done.code == Some(0));
    done.and_then(|done| serde_json::from_str(&done.stdout).ok()).unwrap_or(Value::Null)
}

fn stop_background(id: &str) -> Result<()> {
    crate::sh::run(&crate::setup::claude_bin(), &["stop", id], None).map(|_| ())
}

// Claude Code refuses or attaches a --resume of a conversation its background service still runs, so that session is stopped first; its conversation is kept.
fn free_from_background(args: &[&str], mut listed: impl FnMut() -> Value, stop: impl FnOnce(&str) -> Result<()>, mut pause: impl FnMut()) -> Result<()> {
    let Some(session) = resumed_session(args) else { return Ok(()) };
    let Some(Held { id, busy }) = background_holding(&listed(), session) else { return Ok(()) };
    if busy {
        return Err(format!("Claude Code is working on conversation {session} in the background; try again once its turn ends, or stop it with claude stop {id}"));
    }
    stop(&id)?;
    for _ in 0..STOP_LOOKS {
        if background_holding(&listed(), session).is_none() {
            return Ok(());
        }
        pause();
    }
    Err(format!("Claude Code still runs conversation {session} in the background after claude stop {id}; stop it with claude stop {id} and try again"))
}
const RESUME_LOOKS: usize = 8;

fn resumes(args: &[&str]) -> bool {
    args.first() == Some(&"resume") || args.contains(&"--resume")
}

// A start is called ready as soon as the agent's process runs, and a resume that finds no conversation exits a second later, back to the shell.
fn stays_up(mut look: impl FnMut() -> Result<(bool, String)>, mut pause: impl FnMut(), tries: usize) -> Result<std::result::Result<(), String>> {
    let mut at_shell = 0;
    for _ in 0..tries {
        pause();
        let (shell, screen) = look()?;
        at_shell = if shell { at_shell + 1 } else { 0 };
        if at_shell >= 2 {
            let shown = screen.lines().map(str::trim).rfind(|line| line.contains("No conversation found") || line.contains(HELD_IN_BACKGROUND)).unwrap_or_else(|| last_line(&screen));
            return Ok(Err(shown.to_string()));
        }
    }
    Ok(Ok(()))
}

// A line read away by the shell's own startup, as oh-my-zsh's update question takes its first key, leaves the shell at its prompt: one more try then lands.
fn start_twice(screens: &Screens, pane: &str, mut attempt: impl FnMut() -> Result<Launched>) -> Result<Started> {
    let mut shown = String::new();
    for _ in 0..2 {
        match attempt()? {
            Launched::Up(started) => return Ok(started),
            Launched::ShellBack(line) => shown = line,
        }
    }
    Err(format!("{} did not start in pane {pane}: its shell is back at the prompt, showing \"{shown}\"; see what the shell printed there", screens.name))
}

fn type_agent(screens: &Screens, name: &str, pane: &str, args: &[&str], trusted: bool) -> Result<Launched> {
    let mut last = String::new();
    for _ in 0..30 {
        match herdr::start_agent(name, screens.kind, pane, args) {
            Ok(()) => return settle(screens, || Ok((herdr::foreground(pane)?.is_none(), herdr::read_pane(pane)?)), |key| herdr::send_keys(pane, &[key]), || std::thread::sleep(Duration::from_millis(500)), trusted).or_else(|error| may_run(error, || at_shell(pane)).map(Launched::Up)),
            Err(error) => match refusal(&error) {
                Refusal::NotYet => last = error,
                Refusal::Starting => return wait_until_ready(screens, name, pane, trusted).or_else(|error| may_run(error, || at_shell(pane)).map(Launched::Up)),
                Refusal::Final => return Err(format!("herdr would not start {} in pane {pane}: {error}", screens.name)),
            },
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(format!("The shell in pane {pane} never became ready for {}; herdr said: {last}", screens.name))
}

fn last_line(screen: &str) -> &str {
    screen.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or_default()
}

fn asks(line: &str) -> bool {
    let line = line.to_lowercase();
    ["[y/n]", "(y/n)", "[yes/no]", "(yes/no)"].iter().any(|question| line.contains(question))
}

#[derive(Debug, PartialEq)]
enum Prompt {
    Waiting,
    Asking(String),
    Ready,
}

#[derive(Default)]
struct Settle {
    previous: Option<String>,
    quiet: usize,
}

const QUIET_LOOKS: usize = 4;

impl Settle {
    fn look(&mut self, at_shell: bool, screen: &str) -> Prompt {
        let line = last_line(screen);
        let unchanged = self.previous.as_deref() == Some(screen);
        self.previous = Some(screen.to_string());
        if !at_shell || line.is_empty() {
            self.quiet = 0;
            return Prompt::Waiting;
        }
        if asks(line) {
            self.quiet = 0;
            return Prompt::Asking(line.to_string());
        }
        self.quiet = if unchanged { self.quiet + 1 } else { 0 };
        if self.quiet >= QUIET_LOOKS { Prompt::Ready } else { Prompt::Waiting }
    }
}

pub(crate) fn wait_for_prompt(pane: &str) -> Result<()> {
    let look = || Ok((herdr::foreground(pane)?.is_none(), herdr::read_pane(pane)?));
    prompt_with(look, || std::thread::sleep(Duration::from_millis(250)), 120)?
        .map_err(|question| format!("The shell in pane {pane} asks \"{question}\" as it starts; answer it there, then start again"))
}

// A prompt that keeps redrawing never settles, so the wait ends without an error and the check after the start decides.
fn prompt_with(mut look: impl FnMut() -> Result<(bool, String)>, mut pause: impl FnMut(), tries: usize) -> Result<std::result::Result<(), String>> {
    let mut settle = Settle::default();
    let mut asking = None;
    for _ in 0..tries {
        let (at_shell, screen) = look()?;
        match settle.look(at_shell, &screen) {
            Prompt::Ready => return Ok(Ok(())),
            Prompt::Asking(question) => asking = Some(question),
            Prompt::Waiting => asking = None,
        }
        pause();
    }
    Ok(asking.map_or(Ok(()), Err))
}

// Escape clears what is typed or interrupts; Claude Code and Codex exit on their second ctrl-c, and a ctrl-c more would reach the shell.
pub fn end_claude(pane: &str) -> Result<()> {
    end_agent("Claude", pane)
}

// Escape and ctrl-c quit a board as readily as an agent, so a pane whose foreground is kebbie is never sent them.
pub(crate) fn end_agent(name: &str, pane: &str) -> Result<()> {
    if herdr::foreground(pane)?.is_some_and(|argv| runs_kebbie(&argv)) {
        return Err(format!("{name} is not what runs in {pane}: kebbie does, and kebbie sends it no escape or ctrl-c"));
    }
    end_with(|key| herdr::send_keys(pane, &[key]), || Ok(herdr::foreground(pane)?.is_none()), || std::thread::sleep(Duration::from_millis(500)), 10, EXIT_WATCH)
        .map_err(|_| format!("{name} in {pane} did not exit within a minute of escape and ctrl-c; see what holds it there"))
}

fn runs_kebbie(argv: &[String]) -> bool {
    argv.first().is_some_and(|program| program.ends_with("kebbie"))
}

// A Claude that took the ctrl-c can take many seconds to save and run its exit hooks, and the resume must follow it rather than give up on a pane it leaves as a bare shell.
const EXIT_WATCH: usize = 120;

fn end_with(mut send: impl FnMut(&str) -> Result<()>, mut at_shell: impl FnMut() -> Result<bool>, mut pause: impl FnMut(), tries: usize, watch: usize) -> Result<()> {
    send("esc")?;
    pause();
    for _ in 0..tries {
        if at_shell()? {
            return Ok(());
        }
        send("ctrl+c")?;
        pause();
    }
    for _ in 0..watch {
        if at_shell()? {
            return Ok(());
        }
        pause();
    }
    if at_shell()? { Ok(()) } else { Err("still running".to_string()) }
}

fn wait_until_ready(screens: &Screens, name: &str, pane: &str, trusted: bool) -> Result<Launched> {
    let look = || Ok((herdr::foreground(pane)?.is_none(), herdr::read_pane(pane)?));
    let press = |key: &str| herdr::send_keys(pane, &[key]);
    ready_with(screens, look, || herdr::agent_started(name).unwrap_or(false), press, || std::thread::sleep(Duration::from_millis(500)), trusted, 120)?
        .ok_or_else(|| format!("{} in pane {pane} never became ready", screens.name))
}

const SETTLE_LOOKS: usize = 10;

// herdr can call an agent ready before its first screen is drawn, as a Codex whose trust question follows, so the screen decides; a screen that never settles keeps herdr's word.
fn settle(screens: &Screens, mut look: impl FnMut() -> Result<(bool, String)>, press: impl FnMut(&str) -> Result<()>, pause: impl FnMut(), trusted: bool) -> Result<Launched> {
    let mut last = String::new();
    let looked = ready_with(screens, || look().inspect(|(_, screen)| last.clone_from(screen)), || true, press, pause, trusted, SETTLE_LOOKS)?;
    Ok(looked.unwrap_or_else(|| Launched::Up((screens.running)(&last))))
}

// Claude wraps a dialog's lines to the pane's width and draws them inside a box.
fn flat(screen: &str) -> String {
    screen.split_whitespace().filter(|word| *word != "│").collect::<Vec<_>>().join(" ")
}

fn asks_for_bypass(screen: &str) -> bool {
    let flat = flat(screen);
    flat.contains("Bypass Permissions mode") && flat.contains("Yes, I accept")
}

// Managed settings with permissions.disableBypassPermissionsMode start Claude in another mode and say so on its screen.
fn running(screen: &str) -> Started {
    if flat(screen).contains("Bypass permissions mode was disabled") { Started::BypassDisabled } else { Started::Ready }
}

const FROM_SUMMARY: &str = "Resume from summary";
const FULL_SESSION: &str = "Resume full session as-is";
const NEVER_ASK: &str = "Don't ask again";

// A restart keeps the conversation, so kebbie takes Claude Code's resume menu for a long session to the full session; Don't ask again is the user's own setting and is never confirmed.
pub(crate) fn answers_resume(screen: &str) -> Option<&'static str> {
    let lines: Vec<&str> = screen.lines().map(|line| line.trim().trim_matches('│').trim()).filter(|line| !line.is_empty()).collect();
    let end = lines.iter().rposition(|line| !line.starts_with("enter to confirm")).map_or(0, |at| at + 1);
    let menu = lines.get(end.checked_sub(3)?..end)?;
    let labels = [FROM_SUMMARY, FULL_SESSION, NEVER_ASK];
    let option = |line: &str, at: usize| line.trim_start_matches('❯').trim_start().strip_prefix(&format!("{}. ", at + 1)).is_some_and(|label| label.starts_with(labels[at]));
    if !menu.iter().enumerate().all(|(at, line)| option(line, at)) {
        return None;
    }
    Some(match menu.iter().position(|line| line.starts_with('❯')) {
        Some(1) => "enter",
        Some(2) => "up",
        _ => "down",
    })
}

// An answer that trusts the repo alone; Claude Code says folder in a main checkout and repository in a worktree, and its wider answers name more after these words.
const TRUSTS_REPO: [&str; 2] = ["Yes, I trust this folder", "Yes, I trust this repository"];
const TRUST_FOOTERS: [&str; 2] = ["enter to confirm · esc to cancel", "Enter to confirm · Esc to cancel"];
const TRUST_WORDS: usize = 20;

// Claude's trust question is the last thing on its screen, so one quoted above the input box is none; an answer wider than the repo is the user's.
fn trust_question(screen: &str) -> Option<Trust> {
    let decoration = |word: &str| word.chars().all(|character| ('\u{2500}'..='\u{257f}').contains(&character)) || matches!(word, "1." | "2." | "3.");
    let words: Vec<&str> = screen.split_whitespace().filter(|word| !decoration(word)).collect();
    let text = words.join(" ");
    let asked = TRUST_FOOTERS.iter().find_map(|footer| text.strip_suffix(footer)).map(str::trim_end);
    let menu = asked.unwrap_or(&text);
    for yes in TRUSTS_REPO {
        for (shown, key) in [(format!("❯ No, exit {yes}"), "down"), (format!("No, exit ❯ {yes}"), "enter"), (format!("❯ {yes} No, exit"), "enter"), (format!("{yes} ❯ No, exit"), "up")] {
            if menu.ends_with(&shown) {
                return Some(Trust::Press(key));
            }
        }
    }
    asked?;
    let words: Vec<&str> = menu.split(' ').collect();
    let options = words[words.len().saturating_sub(TRUST_WORDS)..].join(" ");
    (options.contains('❯') && options.contains("No, ") && options.contains("Yes, ") && options.contains("trust")).then_some(Trust::Users)
}

// Claude asks about a folder it has not seen, and about bypass permissions mode until the user accepts it once, with "No, exit" selected; a prompt sent before it is ready is lost.
fn ready_with(screens: &Screens, mut look: impl FnMut() -> Result<(bool, String)>, mut ready: impl FnMut() -> bool, mut press: impl FnMut(&str) -> Result<()>, mut pause: impl FnMut(), trusted: bool, tries: usize) -> Result<Option<Launched>> {
    let mut at_shell = 0;
    for _ in 0..tries {
        let (shell, screen) = look()?;
        at_shell = if shell { at_shell + 1 } else { 0 };
        if at_shell >= QUIET_LOOKS {
            return Ok(Some(Launched::ShellBack(last_line(&screen).to_string())));
        }
        if let Some(held) = (screens.held)(&screen) {
            return Ok(Some(Launched::Up(held)));
        }
        if let Some(key) = (screens.answers)(&screen) {
            press(key)?;
        } else if let Some(asked) = (screens.trust)(&screen) {
            match asked {
                Trust::Press(key) if trusted => press(key)?,
                _ => return Ok(Some(Launched::Up(Started::AwaitsTrust))),
            }
        } else if ready() && (screens.input_shown)(&screen) {
            return Ok(Some(Launched::Up((screens.running)(&screen))));
        }
        pause();
    }
    Ok(None)
}

// Claude Code's own record of the folders the user trusted, counting a folder under a trusted one.
pub fn trusted_by_user(dir: &Path) -> bool {
    let config = std::env::var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|_| std::env::var("HOME").map(PathBuf::from)).map(|dir| dir.join(".claude.json"));
    let claude = config.ok().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str::<Value>(&text).ok());
    claude.is_some_and(|claude| trusted_in(&claude, dir))
}

fn trusted_in(claude: &Value, dir: &Path) -> bool {
    dir.ancestors().any(|folder| folder.to_str().is_some_and(|folder| claude["projects"][folder]["hasTrustDialogAccepted"] == true))
}

// The deny rules and env rewrite name the rule, the push block holds when they are slipped, and the sandbox keeps the shell from passing as the user.
pub(crate) fn settings(kebbie: &str, address: &str, dirs: Option<&TaskDirs>, sandbox: Option<&Policy>) -> String {
    let hook = json!([{ "hooks": [{ "type": "command", "command": format!("{} hook", crate::sh::quote(kebbie)) }] }]);
    let allow = ["peers", "tell", "report", "server", "ask", "subtasks", "steps", "stages", "order", "accepted", "routine ok"].map(|command| format!("Bash({kebbie} {command}:*)"));
    let evidence = json!([{ "matcher": "Bash", "hooks": [{ "type": "command", "command": format!("{} hook evidence {}", crate::sh::quote(kebbie), crate::sh::quote(address)) }] }]);
    let push_guard = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": format!("{} hook push-guard", crate::sh::quote(kebbie)) }] });
    let mut hooks = json!({ "UserPromptSubmit": hook, "Stop": hook, "PreToolUse": [push_guard], "PostToolUse": evidence, "PostToolUseFailure": evidence });
    if let Some(dirs) = dirs.filter(|_| sandbox.is_some()) {
        let task = address.rsplit_once('@').map_or(address, |(task, _)| task);
        let files = json!({ "matcher": "Edit|Write|MultiEdit|NotebookEdit|Bash", "hooks": [{ "type": "command", "command": format!("{} hook files {} {} {}", crate::sh::quote(kebbie), crate::sh::quote(task), crate::sh::quote(&dirs.worktree.to_string_lossy()), crate::sh::quote(&dirs.tmp.to_string_lossy())) }] });
        match hooks["PreToolUse"].as_array_mut() {
            Some(entries) => entries.push(files),
            None => hooks["PreToolUse"] = json!([files]),
        }
    }
    // The vault plugin's Stop hook skips its commit check because kebbie writes a task's log lines; hooks inherit the session's env.
    let mut env = json!({ "VAULT_STOP_HOOK_COMMITS": "off" });
    for (name, value) in crate::push_block::env_vars(false) {
        env[name] = json!(value);
    }
    if let Some(dirs) = dirs {
        for (name, value) in tmp_env(&dirs.tmp) {
            env[name] = json!(value);
        }
    }
    let mut deny = vec!["Bash(git push:*)".to_string()];
    deny.extend(crate::permit::USER_ONLY.iter().map(|command| format!("Bash({kebbie} {command}:*)")));
    deny.extend(crate::push_guard::PANE_TYPING.map(|command| format!("Bash(herdr {command}:*)")));
    if sandbox.is_some() {
        deny.extend(Protected::here().deny_rules(kebbie, dirs));
    }
    if let Some(dirs) = dirs {
        deny.extend(crate::secrets::deny_rules(&dirs.tmp));
    }
    let mut written = json!({
        "env": env,
        "permissions": { "deny": deny, "allow": allow },
        "hooks": hooks,
    });
    if let Some(policy) = sandbox {
        written["sandbox"] = crate::sandbox::block(kebbie, policy, dirs, cfg!(target_os = "macos"));
    }
    written.to_string()
}

// Appended after the inbox hook, which stays first in SessionStart.
pub(crate) fn with_build_guard(settings: &str, kebbie: &str) -> String {
    let mut written: Value = serde_json::from_str(settings).expect("kebbie writes its own task settings as JSON");
    let entry = json!({ "hooks": [{ "type": "command", "command": format!("{} hook builds", crate::sh::quote(kebbie)) }] });
    match written["hooks"]["SessionStart"].as_array_mut() {
        Some(entries) => entries.push(entry),
        None => written["hooks"]["SessionStart"] = json!([entry]),
    }
    written.to_string()
}

// After the inbox hook, like the build guard: the keys the user fills in reach every command the session runs.
pub(crate) fn with_secrets(settings: &str, kebbie: &str, dirs: Option<&TaskDirs>) -> String {
    let Some(dirs) = dirs else { return settings.to_string() };
    let mut written: Value = serde_json::from_str(settings).expect("kebbie writes its own task settings as JSON");
    let file = crate::secrets::file_in(&dirs.tmp);
    let entry = json!({ "hooks": [{ "type": "command", "command": format!("{} hook secrets {}", crate::sh::quote(kebbie), crate::sh::quote(&file.to_string_lossy())) }] });
    match written["hooks"]["SessionStart"].as_array_mut() {
        Some(entries) => entries.push(entry),
        None => written["hooks"]["SessionStart"] = json!([entry]),
    }
    written.to_string()
}

pub(crate) const TMP_VARS: [&str; 4] = ["TMPDIR", "TMP", "TEMP", "CLAUDE_CODE_TMPDIR"];

// The task's temp folder as Claude Code reads it, set both in its launch environment and in its settings' env.
pub(crate) fn tmp_env(tmp: &Path) -> Vec<(String, String)> {
    TMP_VARS.iter().map(|name| (name.to_string(), tmp.to_string_lossy().to_string())).collect()
}

// A profile's rules go after kebbie's own, so kebbie's deny rules, hooks and env stay whatever the profile says; a profile that runs ssh keeps the user's ssh agent, and one with a kubeconfig points kubectl and helm at it while Claude's file tools stay out of it.
pub(crate) fn with_profile(settings: &str, profile: &Profile) -> String {
    let mut written: Value = serde_json::from_str(settings).expect("kebbie writes its own task settings as JSON");
    for (key, rules) in [("deny", &profile.deny), ("allow", &profile.allow)] {
        if let Some(list) = written["permissions"][key].as_array_mut() {
            list.extend(rules.iter().map(|rule| json!(rule)));
        }
    }
    if profile.sandbox.runs_ssh() && let Some(env) = written["env"].as_object_mut() {
        env.remove(crate::push_block::SSH_AGENT);
    }
    if let Some(flag) = crate::kube_guard::Cluster::of(&profile.sandbox, written.get("sandbox").is_some()).flag() {
        for guard in written["hooks"]["PreToolUse"].as_array_mut().into_iter().flatten().flat_map(|entry| entry["hooks"].as_array_mut().into_iter().flatten()) {
            if let Some(command) = guard["command"].as_str().filter(|command| command.ends_with(" hook push-guard")) {
                guard["command"] = json!(format!("{command} {flag}"));
            }
        }
    }
    if let Some(kubeconfig) = profile.sandbox.kubeconfig_file() {
        written["env"][crate::sandbox::KUBECONFIG] = json!(kubeconfig.to_string_lossy());
        if let Some(deny) = written["permissions"]["deny"].as_array_mut() {
            deny.extend(["Read", "Edit"].map(|tool| json!(format!("{tool}(/{})", kubeconfig.display()))));
        }
    }
    if !profile.plugins.is_empty() {
        written["enabledPlugins"] = profile.plugins.iter().map(|plugin| (plugin.clone(), json!(true))).collect::<serde_json::Map<_, _>>().into();
    }
    written.to_string()
}

pub(crate) fn session_args(session: &Session) -> [String; 2] {
    match session {
        Session::New(id) => ["--session-id".to_string(), id.clone()],
        Session::Resume(id) => ["--resume".to_string(), id.clone()],
    }
}

pub(crate) fn start_args(mode: Option<&str>, profile: &Profile, settings: &Path, role: &Path, session: &Session) -> Vec<String> {
    let mut args: Vec<String> = mode.map(|mode| vec!["--permission-mode".to_string(), mode.to_string()]).unwrap_or_default();
    for (flag, value) in [("--model", &profile.model), ("--effort", &profile.effort)] {
        if let Some(value) = value {
            args.extend([flag.to_string(), value.clone()]);
        }
    }
    args.extend(["--settings".to_string(), settings.to_string_lossy().to_string(), "--append-system-prompt-file".to_string(), role.to_string_lossy().to_string()]);
    args.extend(session_args(session));
    args
}

// Claude Code keeps a folder's conversations as <session id>.jsonl under its projects dir, the folder's path with every other character than a letter or digit as '-'.
pub(crate) fn transcripts_dir(claude_home: &Path, folder: &Path) -> PathBuf {
    let name: String = folder.to_string_lossy().chars().map(|character| if character.is_ascii_alphanumeric() { character } else { '-' }).collect();
    claude_home.join("projects").join(name)
}

// Claude Code writes a session's file only once something is said, and claude --resume finds no conversation in one of its bookkeeping lines alone.
pub fn has_conversation(path: &Path) -> bool {
    use std::io::BufRead;
    std::fs::File::open(path).is_ok_and(|file| std::io::BufReader::new(file).lines().map_while(std::result::Result::ok)
        .any(|line| serde_json::from_str::<Value>(&line).is_ok_and(|entry| entry["type"] == "user" || entry["type"] == "assistant")))
}

// The model Claude Code runs when kebbie passes no --model: its settings.json's own, read, never written.
pub fn configured_model(home: &Path) -> Option<String> {
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(home.join("settings.json")).ok()?).ok()?;
    settings["model"].as_str().map(str::trim).filter(|model| !model.is_empty()).map(str::to_string)
}

pub fn home() -> Option<PathBuf> {
    std::env::var("CLAUDE_CONFIG_DIR").map(PathBuf::from).ok().or_else(|| std::env::var("HOME").ok().map(|home| Path::new(&home).join(".claude")))
}

// What the user typed into the task's conversation, oldest first: its prompt and every later word, without tool results or kebbie's own wrappers.
pub fn user_messages(transcript: &str) -> Vec<String> {
    user_messages_at(transcript).into_iter().map(|(_, text)| text).collect()
}

pub fn user_messages_at(transcript: &str) -> Vec<(Option<u64>, String)> {
    transcript.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["type"] == "user" && entry["isMeta"] != true && entry["isSidechain"] != true)
        .filter_map(|entry| {
            let text = match &entry["message"]["content"] {
                Value::String(text) => text.clone(),
                Value::Array(blocks) if blocks.iter().all(|block| block["type"] == "text") => blocks.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n"),
                _ => return None,
            };
            Some((entry["timestamp"].as_str().and_then(crate::typing::iso_millis), text.trim().to_string()))
        })
        .filter(|(_, text)| !text.is_empty() && !text.starts_with('<') && !text.starts_with("[Request interrupted"))
        .collect()
}

const SWITCHES: [&str; 20] = ["--allow-dangerously-skip-permissions", "--ax-screen-reader", "--bare", "--brief", "--chrome", "--no-chrome", "--dangerously-skip-permissions", "--disable-slash-commands", "--exclude-dynamic-system-prompt-sections", "--forward-subagent-text", "--ide", "--include-hook-events", "--include-partial-messages", "--no-session-persistence", "--replay-user-messages", "--restricted", "--safe-mode", "--strict-mcp-config", "--verbose", "--mcp-debug"];
const VALUES: [&str; 27] = ["--agent", "--agents", "--append-system-prompt", "--append-system-prompt-file", "--autocompact", "--debug-file", "--effort", "--environment", "--fallback-model", "--input-format", "--json-schema", "--max-budget-usd", "--max-turns", "--model", "-n", "--name", "--output-format", "--permission-mode", "--permission-prompts", "--permission-prompt-tool", "--plugin-dir", "--plugin-url", "--remote-control-session-name-prefix", "--setting-sources", "--settings", "--system-prompt", "--system-prompt-file"];
const OPTIONALS: [&str; 4] = ["-d", "--debug", "--prompt-suggestions", "--remote-control"];
const MANY: [&str; 9] = ["--add-dir", "--allowedTools", "--allowed-tools", "--betas", "--disallowedTools", "--disallowed-tools", "--file", "--mcp-config", "--tools"];
const DROPPED_SWITCHES: [&str; 4] = ["-c", "--continue", "--fork-session", "--tmux"];
const DROPPED_OPTIONALS: [&str; 7] = ["-r", "--resume", "--from-pr", "--teleport", "--cloud", "-w", "--worktree"];
const REFUSED: [&str; 9] = ["-p", "--print", "--bg", "--background", "--desktop", "-h", "--help", "-v", "--version"];

pub(crate) const ARGS: super::ArgSpec = super::ArgSpec {
    program: "claude",
    runtimes: &["node", "bun"],
    script: |script| script.contains("claude") || script.ends_with("cli.js"),
    switches: &SWITCHES,
    values: &VALUES,
    optionals: &OPTIONALS,
    many: &MANY,
    dropped_switches: &DROPPED_SWITCHES,
    dropped_values: &["--session-id"],
    dropped_optionals: &DROPPED_OPTIONALS,
    refused: &REFUSED,
    before: &[],
    after: &["--resume"],
};

const ROLE_FLAGS: [&str; 2] = ["--settings", "--append-system-prompt-file"];

fn value_of<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let inline = format!("{flag}=");
    args.iter().enumerate().find_map(|(index, word)| if word == flag { args.get(index + 1).map(String::as_str) } else { word.strip_prefix(&inline) })
}

// A task's Claude without the settings and role kebbie writes, or whose role file is gone, has none of kebbie's hooks and never reports.
pub fn lacks_role(argv: &[String]) -> bool {
    ROLE_FLAGS.iter().any(|flag| value_of(argv, flag).is_none_or(|file| !Path::new(file).is_file()))
}

const REVIEW_TOOLS: &str = "Read,Grep,Glob,Bash";
const REVIEW_ALLOWED: [&str; 6] = ["Read", "Grep", "Glob", "Bash(git log:*)", "Bash(git diff:*)", "Bash(git show:*)"];

// Only these tools exist, only the allowed ones run, the guard hook stops any other shell command, and no user setting, hook or plugin joins in.
pub(crate) fn reviewer_args(reviewer: &super::Reviewer) -> Vec<String> {
    let super::Reviewer { model, effort, settings, prompt, rules, docs, .. } = *reviewer;
    let mut args: Vec<String> = ["-p", "--setting-sources", "", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config", "--permission-mode", "dontAsk", "--tools", REVIEW_TOOLS, "--allowedTools"]
        .map(str::to_string).to_vec();
    args.extend(REVIEW_ALLOWED.map(str::to_string));
    args.extend(["--settings".to_string(), settings.to_string_lossy().to_string(), "--append-system-prompt-file".to_string(), prompt.to_string_lossy().to_string()]);
    for dir in [rules, docs].into_iter().flatten() {
        args.extend(["--add-dir".to_string(), dir.to_string_lossy().to_string()]);
    }
    if let Some(model) = model {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    if let Some(effort) = effort {
        args.extend(["--effort".to_string(), effort.to_string()]);
    }
    args
}

const ARTIFACT_READ: &str = "mcp__claude-artifacts__read_comments";
const ARTIFACT_WRITES: [&str; 12] = ["reply_comment", "reply_shared_comment", "resolve_comment", "publish_version", "publish_files", "edit_version", "delete_artifact", "delete_asset", "upload_asset", "db_write", "db_str_replace", "copy_file"];

// The artifact server leaves with --strict-mcp-config or an empty --tools, so the mock reader keeps neither: no user setting joins, one turn ends it before a model reads the comments, and the artifact writes are denied by name.
pub(crate) fn artifact_reader_args() -> Vec<String> {
    let mut args: Vec<String> = ["-p", "--setting-sources", "", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--permission-mode", "dontAsk", "--tools", "Artifact", "--model", "haiku", "--max-turns", "1", "--allowedTools", ARTIFACT_READ, "--disallowedTools"]
        .map(str::to_string).to_vec();
    args.extend(ARTIFACT_WRITES.map(|tool| format!("mcp__claude-artifacts__{tool}")));
    args.push("--".to_string());
    args
}

const INVESTIGATOR_ALLOWED: [&str; 10] = ["Read", "Grep", "Glob", "WebSearch", "WebFetch", "mcp__plugin_vault_vault", "Bash(git log:*)", "Bash(git diff:*)", "Bash(git show:*)", "Bash(git grep:*)"];
const INVESTIGATOR_KEBBIE: [&str; 10] = ["status", "messages", "obstacles", "subtasks", "steps", "backlog", "found", "peers", "docs", "areas"];

const WRITER_ALLOWED: [&str; 16] = [
    "Read", "Grep", "Glob", "WebSearch", "WebFetch",
    "mcp__plugin_vault_vault__search", "mcp__plugin_vault_vault__read_file", "mcp__plugin_vault_vault__context", "mcp__plugin_vault_vault__template", "mcp__plugin_vault_vault__backlog", "mcp__plugin_vault_vault__list_files", "mcp__plugin_vault_vault__rules",
    "Bash(git log:*)", "Bash(git diff:*)", "Bash(git show:*)", "Bash(git grep:*)",
];
const WRITER_KEBBIE: [&str; 3] = ["backlog", "backlog template", "areas"];
const VAULT_WRITES: [&str; 9] = ["write_file", "append_file", "delete_file", "move_file", "close", "set_status", "backlog_add", "log_append", "init"];
const KEBBIE_BACKLOG_WRITES: [&str; 4] = ["add", "filed", "write", "save"];

// The writer's deny list holds even where the user's own settings allow these tools.
fn writer_denied(kebbie: &str) -> Vec<String> {
    let mut denied: Vec<String> = ["Edit", "Write", "NotebookEdit"].map(str::to_string).to_vec();
    denied.extend(["mcp__plugin_vault_vault", "mcp__claude_ai_Vault"].iter().flat_map(|server| VAULT_WRITES.map(|tool| format!("{server}__{tool}"))));
    denied.extend(KEBBIE_BACKLOG_WRITES.map(|command| format!("Bash({kebbie} backlog {command}:*)")));
    denied
}

// A helper runs with the user's own settings, plugins and MCP servers, as every agent here does: the investigator gets the code, the vault and the web and kebbie's reading commands, the writer only what reads.
pub(crate) fn investigator_args(reviewer: &super::Reviewer, kebbie: &str, helper: super::Helper) -> Vec<String> {
    let super::Reviewer { model, effort, prompt, .. } = *reviewer;
    let mut args: Vec<String> = ["-p", "--output-format", "json", "--no-session-persistence", "--permission-mode", "dontAsk", "--allowedTools"].map(str::to_string).to_vec();
    match helper {
        super::Helper::Investigator => {
            args.extend(INVESTIGATOR_ALLOWED.map(str::to_string));
            args.extend(INVESTIGATOR_KEBBIE.map(|command| format!("Bash({kebbie} {command}:*)")));
        }
        super::Helper::Writer => {
            args.extend(WRITER_ALLOWED.map(str::to_string));
            args.extend(WRITER_KEBBIE.map(|command| format!("Bash({kebbie} {command})")));
            args.push("--disallowedTools".to_string());
            args.extend(writer_denied(kebbie));
        }
    }
    args.extend(["--append-system-prompt-file".to_string(), prompt.to_string_lossy().to_string()]);
    if let Some(model) = model {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    if let Some(effort) = effort {
        args.extend(["--effort".to_string(), effort.to_string()]);
    }
    args
}

pub(crate) fn reviewer_settings(kebbie: &str, sandbox: bool) -> String {
    let mut written = json!({ "hooks": { "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": format!("{} hook --review", crate::sh::quote(kebbie)) }] }] } });
    written["env"] = crate::review::READER_ENV.iter().map(|(name, value)| (name.to_string(), json!(value))).collect::<serde_json::Map<String, Value>>().into();
    if sandbox {
        written["sandbox"] = crate::sandbox::reader_block();
    }
    written.to_string()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn ending_an_agent_never_sends_keys_to_a_pane_that_runs_kebbie() {
        let argv = |words: &[&str]| words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>();
        assert!(runs_kebbie(&argv(&["/home/u/.local/bin/kebbie", "board"])) && !runs_kebbie(&argv(&["claude", "--resume", "s1"])));
        let source = include_str!("claude.rs");
        let start = source.find("fn end_agent(").unwrap();
        let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
        assert!(body.find("runs_kebbie(").unwrap() < body.find("end_with(").unwrap(), "{body}");
    }

    #[test]
    fn the_mock_reader_keeps_the_artifact_server_and_may_only_read_comments() {
        let args = super::artifact_reader_args();
        assert!(!args.iter().any(|arg| arg == "--strict-mcp-config"), "strict MCP config turns the artifact server off");
        let after = |flag: &str| args.iter().position(|arg| arg == flag).map(|at| args[at + 1].as_str());
        assert_eq!((after("--tools"), after("--allowedTools"), after("--setting-sources"), after("--output-format")), (Some("Artifact"), Some("mcp__claude-artifacts__read_comments"), Some(""), Some("stream-json")));
        assert!(args.iter().any(|arg| arg == "mcp__claude-artifacts__reply_comment") && args.iter().any(|arg| arg == "mcp__claude-artifacts__delete_artifact"));
        assert_eq!(after("--max-turns"), Some("1"), "the run ends with the tool's result, before any model reads a comment");
        assert_eq!(args.last().map(String::as_str), Some("--"), "the prompt after it is no option");
    }

    use serde_json::json;

    use super::*;

    #[test]
    fn claudes_own_model_comes_from_its_settings_json() {
        let home = crate::sh::test_dir("claude-configured-model");
        assert_eq!(configured_model(&home), None);
        std::fs::write(home.join("settings.json"), "{\"model\": \"opus\", \"theme\": \"dark\"}").unwrap();
        assert_eq!(configured_model(&home).as_deref(), Some("opus"));
        std::fs::write(home.join("settings.json"), "{\"model\": \" \"}").unwrap();
        assert_eq!(configured_model(&home), None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn ending_a_claude_sends_escape_then_ctrl_c_only_until_the_shell_is_back() {
        let run = |exits_after: usize, tries: usize| {
            let keys = std::cell::RefCell::new(Vec::new());
            let result = end_with(|key| { keys.borrow_mut().push(key.to_string()); Ok(()) }, || Ok(keys.borrow().iter().filter(|key| *key == "ctrl+c").count() >= exits_after), || {}, tries, 0);
            (result, keys.into_inner())
        };
        assert_eq!(run(2, 10), (Ok(()), vec!["esc".to_string(), "ctrl+c".to_string(), "ctrl+c".to_string()]));
        assert_eq!(run(0, 10), (Ok(()), vec!["esc".to_string()]));
        let (result, keys) = run(usize::MAX, 3);
        assert!(result.is_err());
        assert_eq!(keys.len(), 4, "{keys:?}");
    }

    #[test]
    fn a_claude_that_exits_after_the_last_ctrl_c_is_watched_until_the_shell_is_back_without_more_keys() {
        let keys = std::cell::RefCell::new(Vec::new());
        let pauses = std::cell::Cell::new(0);
        let exits_at = 30;
        let result = end_with(|key| { keys.borrow_mut().push(key.to_string()); Ok(()) }, || Ok(pauses.get() >= exits_at), || pauses.set(pauses.get() + 1), 3, EXIT_WATCH);
        assert_eq!(result, Ok(()), "the restart goes on to the resume once the late exit comes");
        assert_eq!(keys.into_inner(), vec!["esc", "ctrl+c", "ctrl+c", "ctrl+c"], "no ctrl-c reaches the shell the Claude leaves");
        assert_eq!(pauses.get(), exits_at);
        let never = end_with(|_| Ok(()), || Ok(false), || {}, 3, EXIT_WATCH);
        assert!(never.is_err(), "a Claude that never exits still fails the restart");
    }

    #[test]
    fn start_retries_while_herdr_asks_for_the_prompt_and_stops_on_any_other_refusal() {
        assert!(matches!(refusal("herdr agent start refused: agent pane p_1 is busy (agent_pane_busy)"), Refusal::NotYet));
        assert!(matches!(refusal("herdr agent start refused: agent name lead is already used; candidates: … (agent_name_taken)"), Refusal::NotYet), "a Claude that just exited still holds its name");
        assert!(matches!(refusal("herdr agent start refused: input contains a 1100-byte line but the terminal is in canonical mode with a 1024-byte limit; wait for the shell prompt and retry (agent_start_input_failed)"), Refusal::NotYet));
        assert!(matches!(refusal("herdr agent start refused: not ready (agent_not_ready)"), Refusal::Starting));
        assert!(matches!(refusal("herdr agent start refused: agent target pane p_1 not found (agent_pane_not_found)"), Refusal::Final));
    }

    fn waited(looks: &[(bool, &str)], tries: usize) -> (std::result::Result<(), String>, usize) {
        let mut seen = looks.iter().map(|(at_shell, screen)| (*at_shell, screen.to_string()));
        let mut taken = 0;
        let result = prompt_with(|| { taken += 1; Ok(seen.next().unwrap_or((true, String::new()))) }, || {}, tries).unwrap();
        (result, taken)
    }

    #[test]
    fn claude_is_typed_only_once_the_shell_has_shown_the_same_prompt_for_a_while() {
        let prompt = "~/app/.worktrees/1 main\n❯";
        let settled = [(true, prompt); QUIET_LOOKS + 1];
        assert_eq!(waited(&settled, 20), (Ok(()), QUIET_LOOKS + 1));
        let busy_then_prompt = [(false, ""), (true, ""), (false, "Updating"), (true, prompt), (true, prompt), (true, prompt), (true, prompt), (true, prompt)];
        assert_eq!(waited(&busy_then_prompt, 20), (Ok(()), busy_then_prompt.len()), "startup work and an empty screen keep the wait going");
        let redrawn = [(true, "❯"), (true, "❯ 1"), (true, "❯"), (true, "❯ 1")];
        assert_eq!(waited(&redrawn, 4), (Ok(()), 4), "a prompt that never settles ends the wait without an error");
    }

    #[test]
    fn a_shell_asking_a_question_as_it_starts_gets_no_keys_and_the_question_is_named() {
        let omz = "[oh-my-zsh] Would you like to update? [Y/n]";
        let (result, taken) = waited(&[(true, omz); 12], 12);
        assert_eq!((result, taken), (Err(omz.to_string()), 12), "a question that holds still is not a settled prompt");
        let answered = [(true, omz), (true, omz), (false, "git pull"), (true, "❯"), (true, "❯"), (true, "❯"), (true, "❯"), (true, "❯")];
        assert_eq!(waited(&answered, 20), (Ok(()), answered.len()), "once answered in the pane the wait goes on to the prompt");
        assert!(asks("Proceed? (y/N)") && asks("Continue [yes/no]") && !asks("~/app ❯") && !asks("% "));
    }

    #[test]
    fn a_resume_that_finds_no_conversation_and_drops_back_to_the_shell_is_a_failed_start() {
        let up = |looks: Vec<(bool, &str)>| {
            let mut looks = looks.into_iter().map(|(shell, screen)| (shell, screen.to_string()));
            stays_up(|| Ok(looks.next().unwrap_or((false, String::new()))), || {}, RESUME_LOOKS).unwrap()
        };
        let failed = "% claude --resume f9ae\nNo conversation found with session ID: f9ae\n%";
        assert_eq!(up(vec![(false, ""), (true, failed), (true, failed)]), Err("No conversation found with session ID: f9ae".to_string()));
        assert_eq!(up(vec![(true, "% claude --resume f9ae"), (false, "Claude Code"), (false, "❯")]), Ok(()), "a shell seen once while Claude starts is no failure");
        let held = "% claude --resume e1a7\nThat session is running in the background (e1a70871). Run `claude attach\ne1a70871` to open it, or `claude stop e1a70871` first to resume it here.\n%";
        let shown = up(vec![(true, held), (true, held)]).unwrap_err();
        assert!(shown.contains("running in the background"), "{shown}");
        assert!(!resume_failed("w1-2", &shown).starts_with(RESUME_FAILED), "a conversation held in the background is never replaced by a new one");
        assert!(resume_failed("w1-2", "No conversation found with session ID: f9ae").starts_with(RESUME_FAILED));
        assert!(resumes(&["--settings", "/s", "--resume", "id"]) && resumes(&["resume", "--model", "x", "019b"]) && !resumes(&["--session-id", "id"]));
    }

    #[test]
    fn a_resume_of_a_conversation_claude_code_runs_in_the_background_stops_that_session_first() {
        let running = json!([
            { "kind": "interactive", "sessionId": "1b2c-lead", "status": "idle" },
            { "id": "67e31870", "kind": "background", "sessionId": "67e31870-7aed", "state": "blocked", "status": "idle" },
        ]);
        let gone = json!([{ "kind": "interactive", "sessionId": "1b2c-lead" }]);
        let resume = ["--settings", "/s/roles/lead.settings.json", "--resume", "67e31870-7aed"];
        let run = |lists: Vec<Value>, args: &[&str]| {
            let mut lists = lists.into_iter();
            let mut stopped = Vec::new();
            let result = free_from_background(args, || lists.next().unwrap_or(Value::Null), |id| { stopped.push(id.to_string()); Ok(()) }, || {});
            (result, stopped)
        };
        assert_eq!(run(vec![running.clone(), gone.clone()], &resume), (Ok(()), vec!["67e31870".to_string()]));
        assert_eq!(run(vec![running.clone(), running.clone(), gone.clone()], &["--resume=67e31870-7aed"]), (Ok(()), vec!["67e31870".to_string()]), "the resume waits until the stop has taken");
        assert_eq!(run(vec![gone.clone()], &resume), (Ok(()), vec![]), "a conversation no background session holds resumes as it is");
        assert_eq!(run(vec![running.clone()], &["--session-id", "67e31870-7aed"]), (Ok(()), vec![]), "a new conversation stops nothing");
        assert_eq!(run(vec![Value::Null], &resume), (Ok(()), vec![]), "a Claude Code without agents --json holds no background session");
        let busy = json!([{ "id": "67e31870", "kind": "background", "sessionId": "67e31870-7aed", "state": "working", "status": "busy" }]);
        let (refused, stopped) = run(vec![busy], &resume);
        assert!(refused.unwrap_err().contains("working on conversation 67e31870-7aed") && stopped.is_empty(), "a session mid-turn is never stopped");
        let stopped = json!([{ "id": "67e31870", "kind": "background", "sessionId": "67e31870-7aed", "state": "stopped" }]);
        assert_eq!(run(vec![stopped], &resume), (Ok(()), vec![]), "a stopped session no longer holds its conversation");
        let (stuck, _) = run(vec![running; STOP_LOOKS + 2], &resume);
        assert!(stuck.unwrap_err().contains("claude stop 67e31870"), "a session that will not stop is named with the command that stops it");
    }

    #[test]
    fn a_start_whose_line_the_shell_read_away_is_tried_once_more_and_then_named_by_its_pane() {
        let run = |outcomes: Vec<Launched>| {
            let mut outcomes = outcomes.into_iter();
            let mut tries = 0;
            let result = start_twice(&CLAUDE, "w1-2", || { tries += 1; Ok(outcomes.next().unwrap()) });
            (result, tries)
        };
        assert_eq!(run(vec![Launched::Up(Started::Ready)]), (Ok(Started::Ready), 1));
        assert_eq!(run(vec![Launched::ShellBack("zsh: command not found: laude".to_string()), Launched::Up(Started::Ready)]), (Ok(Started::Ready), 2));
        assert_eq!(run(vec![Launched::Up(Started::AwaitsTrust)]), (Ok(Started::AwaitsTrust), 1), "a trust prompt waiting for the user is a start, not a failure");
        let (result, tries) = run(vec![Launched::ShellBack("❯".to_string()), Launched::ShellBack("❯".to_string())]);
        assert_eq!(tries, 2);
        assert!(result.unwrap_err().starts_with("Claude did not start in pane w1-2: its shell is back at the prompt, showing \"❯\""));
    }

    const TRUST: &str = "│ Do you trust this folder?\n│ ❯ No, exit\n│   Yes, I trust this folder";
    const TRUST_YES: &str = "│ Do you trust this folder?\n│   No, exit\n│ ❯ Yes, I trust this folder";

    fn readied(screens: &[&str], ready_after: usize, trusted: bool) -> (Option<Launched>, Vec<String>) {
        let mut screens = screens.iter().map(|screen| screen.to_string());
        let keys = std::cell::RefCell::new(Vec::new());
        let mut asked = 0;
        let result = ready_with(&CLAUDE, || Ok((false, screens.next().unwrap_or_default())), || { asked += 1; asked > ready_after }, |key| { keys.borrow_mut().push(key.to_string()); Ok(()) }, || {}, trusted, 20).unwrap();
        (result, keys.into_inner())
    }

    #[test]
    fn an_untrusted_folder_leaves_the_trust_prompt_to_the_user_and_a_trusted_one_is_answered() {
        assert_eq!(readied(&[TRUST, TRUST, TRUST], 0, false), (Some(Launched::Up(Started::AwaitsTrust)), Vec::new()), "no key reaches a trust prompt the user has not answered for this repo");
        assert_eq!(readied(&[TRUST, TRUST_YES, "❯ "], 0, true), (Some(Launched::Up(Started::Ready)), vec!["down".to_string(), "enter".to_string()]), "Claude Code 2.1.306 focuses No, exit first, inside a box");
        assert_eq!(readied(&["Do you trust this folder?\n❯ 1. Yes, I trust this folder\n  2. No, exit", "❯ "], 0, true), (Some(Launched::Up(Started::Ready)), vec!["enter".to_string()]), "Claude numbers its choices");
        assert_eq!(readied(&["", "", "❯ "], 2, false), (Some(Launched::Up(Started::Ready)), Vec::new()), "a folder Claude does not ask about is ready as before");
    }

    // Captured from Claude Code 2.1.358 in a task's worktree under a trusted folder, in a 100 and a 24 column pane.
    const TRUST_REPOSITORY: &str = "────────────────────\n Trust this repository?\n\n /home/ada/code/shop\n Opened from /home/ada/code/wt1.shop\n\n Files here can run code without asking. Learn more\n\n ❯ No, exit\n   Yes, I trust this repository\n\n enter to confirm · esc to cancel\n";
    const TRUST_NARROW: &str = "────────────────────────\n Trust this repository?\n │ /home/ada/code/shop\n │ Opened from /home/ada\n │ /code/wt1.shop\n Files here can run\n code without asking.\n Learn more\n ❯ No, exit\n   Yes, I trust this\n   repository\n enter to confirm · esc\n to cancel\n";

    #[test]
    fn claudes_trust_question_is_answered_in_each_wording_and_width_whether_or_not_herdr_calls_it_ready() {
        for (asked, subject) in [(TRUST_REPOSITORY, "repository"), (TRUST_NARROW, "narrow"), (&TRUST_REPOSITORY.replace("this repository", "this folder"), "folder")] {
            let on_yes = asked.replace("❯", " ").replace("   Yes,", " ❯ Yes,");
            for (ready_after, looks) in [(0, vec![asked, on_yes.as_str(), "❯ "]), (1, vec![asked, on_yes.as_str(), "❯ ", "❯ "])] {
                assert_eq!(readied(&looks, ready_after, true), (Some(Launched::Up(Started::Ready)), vec!["down".to_string(), "enter".to_string()]), "{subject}");
            }
            for ready_after in [0, usize::MAX] {
                assert_eq!(readied(&[asked; 20], ready_after, false), (Some(Launched::Up(Started::AwaitsTrust)), Vec::new()), "{subject}: the start waits for the user, never fails as never ready");
            }
        }
    }

    #[test]
    fn a_trust_question_that_covers_more_than_the_repo_is_the_users_even_in_a_trusted_folder() {
        // Built from the strings in Claude Code 2.1.358's binary, not captured.
        let home = TRUST_REPOSITORY.replace("Trust this repository?", "Trust this repository and your home folder?").replace("Yes, I trust this repository", "Yes, I trust this repository and my home folder");
        let worktrees = TRUST_REPOSITORY.replace("Yes, I trust this repository", "Yes, trust every listed worktree");
        for wider in [home.clone(), home.replace("❯", " ").replace("   Yes,", " ❯ Yes,"), TRUST_NARROW.replace("   repository", "   repository and my home\n   folder"), worktrees] {
            assert_eq!(readied(&[wider.as_str(); 20], usize::MAX, true), (Some(Launched::Up(Started::AwaitsTrust)), Vec::new()), "{wider}");
        }
    }

    #[test]
    fn a_resumed_conversation_that_quotes_the_trust_question_gets_no_key() {
        let quoted = format!("⏺ Claude asked:\n{TRUST_REPOSITORY}\n{rule}\n❯ \n{rule}\n  ⏵⏵ auto mode on", rule = "─".repeat(40));
        for (trusted, subject) in [(false, "repository"), (true, "repository"), (false, "folder"), (true, "folder")] {
            assert_eq!(readied(&[&quoted.replace("repository", subject)], 0, trusted), (Some(Launched::Up(Started::Ready)), Vec::new()), "{subject}");
        }
    }

    const RESUME: &str = "  This session is 23h 40m old and 363.3k tokens.\n\n  Resuming the full session uses a lot of your usage limits. Resuming from a summary uses less.\n\n  ❯ 1. Resume from summary (instant, recommended)\n    2. Resume full session as-is\n    3. Don't ask again\n\n  enter to confirm · esc to cancel";
    const RESUME_FULL: &str = "  This session is 23h 40m old and 363.3k tokens.\n\n    1. Resume from summary (instant, recommended)\n  ❯ 2. Resume full session as-is\n    3. Don't ask again";
    const RESUME_NEVER: &str = "    1. Resume from summary (instant, recommended)\n    2. Resume full session as-is\n  ❯ 3. Don't ask again";

    #[test]
    fn a_resume_of_a_long_session_takes_the_whole_conversation_without_asking_the_user() {
        assert_eq!(readied(&[RESUME, RESUME_FULL, "❯ ", "❯ "], 1, false), (Some(Launched::Up(Started::Ready)), vec!["down".to_string(), "enter".to_string()]), "a restart keeps the conversation as it was, in a folder the user has not trusted too");
        assert_eq!(readied(&[RESUME, RESUME_FULL, "❯ "], 0, true), (Some(Launched::Up(Started::Ready)), vec!["down".to_string(), "enter".to_string()]), "herdr's ready alone never passes the menu, as settle sees it");
        assert_eq!(readied(&[RESUME_NEVER, RESUME_FULL, "❯ ", "❯ "], 1, false), (Some(Launched::Up(Started::Ready)), vec!["up".to_string(), "enter".to_string()]), "Don't ask again changes the user's own setting, so kebbie never confirms it");
        assert_eq!(readied(&["", RESUME, RESUME_FULL, "❯ "], 0, true).1, vec!["down".to_string(), "enter".to_string()], "a menu drawn after herdr's ready is still answered");
        let quoted = format!("⏺ The menu offered:\n{RESUME}\n\n────\n❯ \n────\n  ⏵⏵ bypass permissions on");
        assert_eq!(answers_resume(&quoted), None, "a transcript that quotes the menu above the input box gets no key");
        assert_eq!(answers_resume(&format!("❯ resume it\n⏺ Done.\n{RESUME}")), Some("down"), "the focus is read from the menu's own options, not an earlier prompt");
        assert_eq!(answers_resume("❯ 2. Resume full session as-is\n  Do you trust this folder?"), None, "only the menu's own question is answered");
    }

    #[test]
    fn an_error_once_the_agent_was_typed_is_no_failed_start_unless_the_pane_is_back_at_its_shell_or_gone() {
        let why = || "Claude in pane w1-2 never became ready".to_string();
        assert_eq!(may_run(why(), || Ok(false)), Ok(Started::Unsettled(why())), "something still runs there");
        assert_eq!(may_run(why(), || Err("herdr pane process-info failed".to_string())), Ok(Started::Unsettled(why())), "a herdr that does not answer never proves that the agent is gone");
        assert_eq!(may_run(why(), || Ok(true)), Err(why()));
        assert_eq!(may_run(why(), || Err("herdr pane process-info refused: pane not found (pane_not_found)".to_string())), Err(why()));
        assert!(Started::Unsettled(why()).asks().is_some(), "a start that never settled waits for the user");
        assert!(Started::Unsettled(why()).settled().unwrap_err().starts_with(&why()), "the lead's start still fails with the reason");
        let source = include_str!("claude.rs");
        let typed = &source[source.find("fn type_agent(").unwrap()..];
        assert_eq!(typed[..typed.find("\n}\n").unwrap()].matches(".or_else(|error| may_run(error, ").count(), 2, "both ways out of a typed start go through it");
    }

    const CODEX_TRUST: &str ="  Folder access\n\n  You are in /Users/me/src/app\n\n  Trust this folder? Codex can read and edit files here.\n\n› 1. Trust and continue\n  2. Quit\n\n  enter continue · esc quit";

    #[test]
    fn a_start_herdr_calls_ready_waits_for_the_first_screen_and_reports_codexs_trust_question_drawn_after_it() {
        let settled = |screens: &[&str], trusted: bool| {
            let mut screens = screens.iter().map(|screen| screen.to_string());
            let keys = std::cell::RefCell::new(Vec::new());
            let launched = settle(&super::super::codex::SCREENS, || Ok((false, screens.next().unwrap_or_default())), |key| { keys.borrow_mut().push(key.to_string()); Ok(()) }, || {}, trusted).unwrap();
            (launched, keys.into_inner())
        };
        assert_eq!(settled(&["", "", CODEX_TRUST], false), (Launched::Up(Started::AwaitsTrust), Vec::new()), "the screen seen live after herdr said ready");
        assert_eq!(settled(&["", CODEX_TRUST, "› Ask Codex to do anything"], true), (Launched::Up(Started::Ready), vec!["enter".to_string()]), "a folder the user trusts is answered as on the slow path");
        assert_eq!(settled(&["› Ask Codex to do anything"], false), (Launched::Up(Started::Ready), Vec::new()));
        assert_eq!(settled(&[], false), (Launched::Up(Started::Ready), Vec::new()), "a screen that never settles keeps herdr's ready");
        let source = include_str!("claude.rs");
        let typed = &source[source.find("fn type_agent(").unwrap()..];
        assert!(typed[..typed.find("\n}\n").unwrap()].contains("Ok(()) => return settle("), "herdr's ready alone never declares the start");
        let waited = &source[source.find("fn wait_until_ready(").unwrap()..];
        assert!(waited[..waited.find("\n}\n").unwrap()].contains("herdr::agent_started(name)"), "a Claude working on its first prompt has started, though herdr never calls it idle");
    }

    #[test]
    fn a_codex_herdr_calls_ready_is_ready_only_once_its_composer_shows_and_never_on_its_welcome_screen() {
        let codex = |screens: &[&str]| {
            let mut screens = screens.iter().map(|screen| screen.to_string());
            ready_with(&super::super::codex::SCREENS, || Ok((false, screens.next().unwrap_or_default())), || true, |_| Ok(()), || {}, true, 20).unwrap()
        };
        let welcome = "  Welcome to Codex, OpenAI's command-line coding agent\n\n  Choose how you want to use Codex.\n\n› 1. Sign in with ChatGPT\n\n  Press enter to continue";
        assert_eq!(codex(&["", welcome]), Some(Launched::Up(Started::AwaitsSignIn)), "the prompt typed into the welcome screen was lost");
        assert_eq!(codex(&["", "  loading", "› Ask Codex to do anything\n\n  100% context left"]), Some(Launched::Up(Started::Ready)), "a screen still drawing is not a composer");
    }

    const BYPASS: &str = "╭──────────────────────────────────────────────────────────────╮\n│ WARNING: Claude Code running in Bypass Permissions mode      │\n│                                                              │\n│ In Bypass Permissions mode, Claude Code will not ask for     │\n│ your approval before running potentially dangerous commands. │\n│ This mode should only be used in a sandboxed container/VM    │\n│ that has restricted internet access and can easily be        │\n│ restored if damaged.                                         │\n│                                                              │\n│ By proceeding, you accept all responsibility for actions     │\n│ taken while running in Bypass Permissions mode.              │\n│                                                              │\n│ https://code.claude.com/docs/en/security                     │\n│                                                              │\n│ ❯ No, exit                                                   │\n│   Yes, I accept                                              │\n╰──────────────────────────────────────────────────────────────╯";

    #[test]
    fn the_bypass_permissions_warning_is_left_to_the_user_even_in_a_trusted_folder_and_a_policy_refusal_is_named() {
        for trusted in [false, true] {
            assert_eq!(readied(&[BYPASS, BYPASS], 0, trusted), (Some(Launched::Up(Started::AwaitsBypass)), Vec::new()), "accepting bypass permissions mode is the user's, so no key reaches it");
        }
        assert_eq!(readied(&[TRUST_YES, BYPASS], 0, true), (Some(Launched::Up(Started::AwaitsBypass)), vec!["enter".to_string()]), "Claude Code 2.1.306 shows the warning after the trust prompt");
        assert_eq!(Started::AwaitsBypass.asks(), Some("you to accept bypass permissions mode"));
        assert_eq!((Started::Ready.asks(), Started::BypassDisabled.asks()), (None, None));
        let disabled = "╭───╮\n│ > │\n╰───╯\n  ⏵⏵ accept edits on · Bypass permissions mode was disabled by settings";
        assert_eq!(readied(&[disabled], 0, false), (Some(Launched::Up(Started::BypassDisabled)), Vec::new()), "Claude Code 2.1.306 runs in another mode when managed settings disable bypass");
        assert_eq!(running("❯ "), Started::Ready);
        assert_eq!(crate::typing::draft(BYPASS), crate::typing::Draft::Unreadable, "a held prompt waits until the warning is answered");
    }

    #[test]
    fn a_folder_counts_as_trusted_when_it_or_a_folder_above_it_is() {
        let claude = json!({ "projects": { "/home/ada/code": { "hasTrustDialogAccepted": true }, "/home/ada/other": { "hasTrustDialogAccepted": false } } });
        assert!(trusted_in(&claude, Path::new("/home/ada/code")));
        assert!(trusted_in(&claude, Path::new("/home/ada/code/shop")));
        assert!(!trusted_in(&claude, Path::new("/home/ada/other/shop")));
        assert!(!trusted_in(&claude, Path::new("/home/ada")));
        assert!(!trusted_in(&json!({}), Path::new("/home/ada/code")));
    }

    #[test]
    fn the_settle_counts_quiet_looks_only_at_a_shell_prompt_that_asks_nothing() {
        let mut settle = Settle::default();
        assert_eq!(settle.look(false, "❯"), Prompt::Waiting);
        assert_eq!(settle.look(true, ""), Prompt::Waiting, "an empty screen is not a prompt");
        assert_eq!(settle.look(true, "Proceed? [y/N]"), Prompt::Asking("Proceed? [y/N]".to_string()));
        for _ in 0..QUIET_LOOKS {
            assert_eq!(settle.look(true, "❯"), Prompt::Waiting, "the first look at a new screen starts the count, the quiet ones add to it");
        }
        assert_eq!(settle.look(true, "❯"), Prompt::Ready);
        assert_eq!(settle.look(true, "❯ x"), Prompt::Waiting, "a change starts the count again");
        assert_eq!(last_line("a\n\n  b  \n\n"), "b");
        assert_eq!(last_line(""), "");
    }

    fn task_settings(sandbox: Option<&Policy>) -> Value {
        serde_json::from_str(&settings("/opt/kebbie/kebbie", "billing@app", Some(&dirs()), sandbox)).unwrap()
    }

    fn dirs() -> TaskDirs {
        TaskDirs::new(Path::new("/src/wt1.app"), Path::new("/src/app/.git/worktrees/1"), Path::new("/tmp/kebbie-501/wt1.app-a1b2c3"))
    }

    #[test]
    fn a_task_sources_its_keys_before_every_command_while_claudes_read_tool_stays_out_of_them() {
        let dirs = dirs();
        let written: Value = serde_json::from_str(&with_secrets(&crate::inbox::with_inbox(&settings("/bin/kebbie", "billing@app", Some(&dirs), None), "/bin/kebbie", "billing@app"), "/bin/kebbie", Some(&dirs))).unwrap();
        assert_eq!(written["hooks"]["SessionStart"][1]["hooks"][0]["command"], "'/bin/kebbie' hook secrets '/tmp/kebbie-501/wt1.app-a1b2c3/secrets.env'", "after the inbox hook, which stays first");
        let deny = strings(&written["permissions"]["deny"]);
        for rule in ["Read(//tmp/kebbie-501/wt1.app-a1b2c3/secrets.env)", "Read(//tmp/kebbie-501/wt1.app-a1b2c3/secrets/**)"] {
            assert!(deny.contains(&rule.to_string()), "{rule} in {deny:?}");
        }
        assert_eq!(with_secrets("{}", "/bin/kebbie", None), "{}", "a session with no temp folder of its own has no key file");
    }

    fn strings(value: &Value) -> Vec<String> {
        value.as_array().unwrap().iter().map(|item| item.as_str().unwrap().to_string()).collect()
    }

    // Claude Code's excludedCommands syntax: "x *" matches x with or without arguments, anything else matches exactly.
    fn excluded_matches(pattern: &str, command: &str) -> bool {
        match pattern.strip_suffix(" *") {
            Some(prefix) => command == prefix || command.starts_with(&format!("{prefix} ")),
            None => command == pattern,
        }
    }

    #[test]
    fn a_sandboxed_task_runs_its_shell_in_the_strict_sandbox_with_kebbies_own_commands_outside_it() {
        let written = task_settings(Some(&crate::profiles::built_in(crate::profiles::TASK).unwrap().sandbox));
        let sandbox = &written["sandbox"];
        assert_eq!((&sandbox["enabled"], &sandbox["allowUnsandboxedCommands"], &sandbox["failIfUnavailable"]), (&json!(true), &json!(false), &json!(true)), "no retry outside the sandbox, and no start without one");
        assert_eq!(strings(&sandbox["excludedCommands"]), crate::sandbox::TASK_COMMANDS.map(|command| format!("/opt/kebbie/kebbie {command} *")).to_vec(), "matched on the absolute path the role names");
        assert_eq!(strings(&sandbox["network"]["allowedDomains"]), crate::sandbox::DOMAINS.map(str::to_string).to_vec());
        assert_eq!(strings(&sandbox["filesystem"]["allowWrite"]), ["~/.cargo/registry", "~/.cargo/git", "~/.npm", "~/.cache", "/tmp/kebbie-501/wt1.app-a1b2c3", "/src/app/.git/worktrees/1/kebbie-plan"]);
        let denied = strings(&sandbox["filesystem"]["denyWrite"]);
        for path in ["/src/app/.git/worktrees/1/config.worktree", "/src/app/.git/worktrees/1/kebbie-hooks"] {
            assert!(denied.contains(&path.to_string()), "the push block stays out of the shell's reach: {path}");
        }
        for path in ["/src/wt1.app/.git", "/src/app/.git/worktrees/1/commondir", "/src/app/.git/worktrees/1/gitdir"] {
            assert!(denied.contains(&path.to_string()), "the shell cannot point git at a config of its own: {path}");
        }
        let uid = unsafe { libc::getuid() };
        assert!(denied.contains(&format!("/private/tmp/claude-{uid}")) && denied.contains(&format!("/tmp/claude-{uid}")), "other Claude sessions' temp folders stay out of reach");
        for name in TMP_VARS {
            assert_eq!(written["env"][name], json!("/tmp/kebbie-501/wt1.app-a1b2c3"), "the deny on Claude Code's default temp folder holds only with the session moved off it: {name}");
        }
        let unmoved: Vec<String> = strings(&crate::sandbox::block("/k", &Policy::default(), None, false)["filesystem"]["denyWrite"]);
        assert!(!unmoved.iter().any(|path| path.contains("/claude-")), "a session whose temp folder is not moved keeps its default one writable: {unmoved:?}");
        let rules = crate::sandbox::Protected::here().deny_rules("/k", None);
        assert!(!rules.iter().any(|rule| rule.contains(&format!("/claude-{uid}"))), "{rules:?}");
        for secret in ["~/.ssh", "~/.config/gh", "~/.git-credentials", "~/.netrc"] {
            assert!(strings(&sandbox["filesystem"]["denyRead"]).contains(&secret.to_string()), "{secret}");
        }
        assert_eq!(sandbox["network"]["allowLocalBinding"].as_bool(), cfg!(target_os = "macos").then_some(true));
        assert_eq!(crate::sandbox::block("/k", &Policy::default(), None, true)["network"]["allowLocalBinding"], json!(true), "dev servers listen on macOS");
        assert_eq!(crate::sandbox::block("/k", &Policy::default(), None, false)["network"].get("allowLocalBinding"), None);
    }

    #[test]
    fn an_ops_task_keeps_the_users_ssh_agent_while_a_plain_task_and_every_other_login_stay_dropped() {
        let ops = crate::profiles::built_in(crate::profiles::OPS).unwrap();
        let task = crate::profiles::built_in(crate::profiles::TASK).unwrap();
        let mut deploy = task.clone();
        deploy.sandbox.excluded = vec!["/usr/bin/rsync *".to_string()];
        let mut compose = task.clone();
        compose.sandbox.excluded = vec!["docker compose *".to_string()];
        for sandbox in [true, false] {
            let written = |profile: &Profile| serde_json::from_str::<Value>(&super::super::Agent::Claude.task_settings("/k", "billing@app", Some(&dirs()), profile, sandbox)).unwrap()["env"].clone();
            for (profile, agent) in [(&ops, true), (&deploy, true), (&task, false), (&compose, false)] {
                let env = written(profile);
                assert_eq!(env.get("SSH_AUTH_SOCK").is_none(), agent, "sandbox {sandbox}, outside it {:?}: {env}", profile.sandbox.excluded);
                for (name, value) in crate::push_block::NO_LOGINS.iter().filter(|(name, _)| *name != "SSH_AUTH_SOCK") {
                    assert_eq!(env[*name], *value, "{name} stays dropped in every profile");
                }
                assert_eq!((env["GIT_CONFIG_KEY_6"].as_str(), env["GIT_CONFIG_KEY_7"].as_str(), env["GIT_CONFIG_KEY_0"].as_str()), (Some("credential.helper"), Some("http.extraHeader"), Some("url.kebbie-blocks-push://.pushInsteadOf")), "git's https logins and the push rewrite stay in every profile");
            }
            let hooks = serde_json::from_str::<Value>(&super::super::Agent::Claude.task_settings("/k", "billing@app", Some(&dirs()), &ops, sandbox)).unwrap();
            assert!(strings(&hooks["permissions"]["deny"]).contains(&"Bash(git push:*)".to_string()), "an ops task's git push is still refused");
        }
    }

    #[test]
    fn the_ops_profile_takes_ssh_scp_and_rsync_out_of_the_sandbox_on_top_of_kebbies_own() {
        let ops = crate::profiles::built_in(crate::profiles::OPS).unwrap();
        let excluded = strings(&task_settings(Some(&ops.sandbox))["sandbox"]["excludedCommands"]);
        assert_eq!(excluded[..crate::sandbox::TASK_COMMANDS.len()], crate::sandbox::TASK_COMMANDS.map(|command| format!("/opt/kebbie/kebbie {command} *")));
        assert_eq!(excluded[crate::sandbox::TASK_COMMANDS.len()..], ["ssh *", "scp *", "rsync *"]);
    }

    #[test]
    fn a_profile_with_a_kubeconfig_runs_kubectl_and_helm_outside_the_sandbox_on_that_file_while_the_shell_and_file_tools_stay_out_of_it() {
        let task = crate::profiles::built_in(crate::profiles::TASK).unwrap();
        let mut kube = crate::profiles::built_in(crate::profiles::OPS).unwrap();
        kube.sandbox.kubeconfig = Some("/home/ada/.kube/kebbie-ops.yaml".to_string());
        let written = |profile: &Profile, sandbox: bool| serde_json::from_str::<Value>(&super::super::Agent::Claude.task_settings("/k", "billing@app", Some(&dirs()), profile, sandbox)).unwrap();
        for sandbox in [true, false] {
            let plain = written(&task, sandbox);
            assert!(plain["env"].get("KUBECONFIG").is_none() && !strings(&plain["permissions"]["deny"]).iter().any(|rule| rule.contains(".kube")), "a task without one has no cluster: {}", plain["env"]);
            let ops = written(&kube, sandbox);
            assert_eq!(ops["env"]["KUBECONFIG"], "/home/ada/.kube/kebbie-ops.yaml", "kubectl and helm read the profile's file alone");
            let deny = strings(&ops["permissions"]["deny"]);
            assert!(deny.contains(&"Read(//home/ada/.kube/kebbie-ops.yaml)".to_string()) && deny.contains(&"Edit(//home/ada/.kube/kebbie-ops.yaml)".to_string()), "Claude's file tools neither read the login nor rewrite it: {deny:?}");
        }
        let sandboxed = &written(&kube, true)["sandbox"];
        let excluded = strings(&sandboxed["excludedCommands"]);
        assert!(excluded.ends_with(&["ssh *".to_string(), "scp *".to_string(), "rsync *".to_string(), "kubectl *".to_string(), "helm *".to_string()]), "{excluded:?}");
        assert!(excluded_matches("kubectl *", "kubectl get pods -n web") && excluded_matches("helm *", "helm list"));
        let unread = strings(&sandboxed["filesystem"]["denyRead"]);
        assert!(unread.contains(&"~/.kube".to_string()) && unread.contains(&"/home/ada/.kube/kebbie-ops.yaml".to_string()), "the rest of ~/.kube and the login itself stay out of the sandboxed shell, wherever the file is: {unread:?}");
        assert!(strings(&sandboxed["filesystem"]["denyWrite"]).contains(&"/home/ada/.kube/kebbie-ops.yaml".to_string()), "the shell cannot rewrite the login");
        let plain = strings(&written(&task, true)["sandbox"]["excludedCommands"]);
        assert!(!plain.iter().any(|entry| entry.starts_with("kubectl") || entry.starts_with("helm")), "{plain:?}");
    }

    #[test]
    fn a_task_reads_which_commits_are_accepted_and_never_accepts_one() {
        let written = task_settings(Some(&Policy::default()));
        let (deny, allow) = (strings(&written["permissions"]["deny"]), strings(&written["permissions"]["allow"]));
        let matches = |rule: &str, command: &str| rule.strip_prefix("Bash(").and_then(|rest| rest.strip_suffix(":*)")).is_some_and(|prefix| command == prefix || command.starts_with(&format!("{prefix} ")));
        for write in ["/opt/kebbie/kebbie accept billing abc1234", "/opt/kebbie/kebbie accept billing abc1234 --withdraw", "/opt/kebbie/kebbie accept billing --json"] {
            assert!(deny.iter().any(|rule| matches(rule, write)), "{write} is denied: {deny:?}");
        }
        for read in ["/opt/kebbie/kebbie accepted billing --json", "/opt/kebbie/kebbie accepted"] {
            assert!(!deny.iter().any(|rule| matches(rule, read)), "{read} is no write: {deny:?}");
            assert!(allow.iter().any(|rule| matches(rule, read)), "{read} runs without a prompt: {allow:?}");
        }
    }

    #[test]
    fn no_profile_takes_a_user_only_command_out_of_the_sandbox() {
        let ops = crate::profiles::built_in(crate::profiles::OPS).unwrap();
        for policy in [Policy::default(), ops.sandbox] {
            for pattern in strings(&task_settings(Some(&policy))["sandbox"]["excludedCommands"]) {
                for command in crate::permit::USER_ONLY {
                    for spelled in [format!("/opt/kebbie/kebbie {command}"), format!("/opt/kebbie/kebbie {command} billing"), format!("kebbie {command}")] {
                        assert!(!excluded_matches(&pattern, &spelled), "{pattern} would run {spelled} outside the sandbox");
                    }
                }
            }
        }
        assert!(excluded_matches("/k report *", "/k report --state ready x") && excluded_matches("/k report *", "/k report") && !excluded_matches("/k report *", "/k reports"));
    }

    // Each skill's markdown, read from disk so a skill added later is read too.
    fn skill_texts(dir: &Path) -> Vec<(String, String)> {
        let mut texts = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                texts.extend(skill_texts(&path));
            } else if path.extension().is_some_and(|extension| extension == "md") {
                texts.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
            }
        }
        texts
    }

    // The kebbie command a line names after its prefix: `-C <repo>` skipped, two words for the commands whose second word picks a subcommand.
    fn told_command(rest: &str) -> String {
        let rest = rest.strip_prefix("-C ").and_then(|after| after.split_once(' ')).map_or(rest, |(_, command)| command);
        let spelled = &rest[..rest.find(|character: char| !character.is_ascii_lowercase() && character != '-' && character != ' ').unwrap_or(rest.len())];
        let words: Vec<&str> = spelled.split_whitespace().take(2).collect();
        match words.as_slice() {
            [first, second] if ["routine", "backlog", "ci", "issue", "job", "obstacles", "review", "comment"].contains(first) => format!("{first} {second}"),
            [first, ..] => first.to_string(),
            [] => String::new(),
        }
    }

    // Commands the skills address to the lead, the user or the reviewer, those that run inside the sandbox (done, docs, help), and run and job run, whose place in a sandboxed task is undecided (Projects/kebbie-run-on-i-sandladad-task.md in the vault).
    const NOT_A_TASKS_SHELL: [&str; 19] = ["done", "docs", "backlog", "start", "move", "status", "obstacles", "obstacles decide", "recipe", "park", "messages", "issues", "update", "doctor", "routes", "help", "job suggest", "job run", "run"];

    // A machine with task.sandbox off runs every kebbie command fine, so a command missing from TASK_COMMANDS shows only here or on another install.
    #[test]
    fn every_kebbie_command_a_task_is_told_to_run_leaves_the_sandbox_or_is_the_users() {
        let mut told: Vec<(String, String)> = [("roles/task.md", include_str!("../../roles/task.md")), ("src/peers.rs", include_str!("../peers.rs")), ("src/report.rs", include_str!("../report.rs")), ("src/routines.rs", include_str!("../routines.rs"))]
            .iter().flat_map(|(file, text)| text.match_indices("{kebbie} ").map(|(at, prefix)| (file.to_string(), told_command(&text[at + prefix.len()..])))).collect();
        let skills = skill_texts(&Path::new(env!("CARGO_MANIFEST_DIR")).join("skills"));
        assert!(skills.iter().any(|(file, _)| file.ends_with("write-backlog-item/SKILL.md")), "the skills are read: {:?}", skills.iter().map(|(file, _)| file).collect::<Vec<_>>());
        // The lead's own pages name the lead's commands, as its role does, which no task runs.
        told.extend(skills.iter().filter(|(file, _)| !file.contains("/skills/lead/")).flat_map(|(file, text)| text.match_indices("`kebbie ").map(|(at, prefix)| (file.clone(), told_command(&text[at + prefix.len()..])))));
        let kebbie = "/opt/kebbie/kebbie";
        let excluded = crate::sandbox::excluded(kebbie, &Policy::default());
        // A skill writes the bare name, which matches no pattern until the sandboxed task's hook spells it with the path.
        let leaves = |command: &str| crate::sandbox::by_path(&format!("kebbie {command}"), kebbie).is_some_and(|spelled| excluded.iter().any(|pattern| excluded_matches(pattern, &spelled)));
        let user_only = |command: &str| crate::permit::USER_ONLY.iter().any(|guarded| command == *guarded || command.starts_with(&format!("{guarded} ")));
        for (file, command) in &told {
            assert!(leaves(command) || user_only(command) || NOT_A_TASKS_SHELL.contains(&command.as_str()), "{file} tells an agent to run kebbie {command}: add it to TASK_COMMANDS if a task runs it, since inside the sandbox it cannot read kebbie's config or state, or to NOT_A_TASKS_SHELL if only the lead, the user or the reviewer does");
        }
        for command in ["report", "server", "ask", "obstacle", "found", "tell", "peers", "evidence", "routine ok", "link", "backlog add", "backlog --search", "backlog template", "backlog filed", "areas"] {
            assert!(told.iter().any(|(_, seen)| seen == command), "{command} is no longer in the task's instructions; drop it from TASK_COMMANDS");
        }
        for command in NOT_A_TASKS_SHELL {
            assert!(told.iter().any(|(_, seen)| seen == command), "no instruction names kebbie {command} any more; drop it from NOT_A_TASKS_SHELL");
        }
    }

    #[test]
    fn a_sandboxed_tasks_file_tools_never_write_what_runs_as_the_user() {
        let written = task_settings(Some(&Policy::default()));
        let deny = strings(&written["permissions"]["deny"]);
        let state = crate::lead::state_location().unwrap();
        let paths = [
            format!("/{}/**", state.display()), "~/.config/kebbie/**".to_string(), "~/.config/herdr/**".to_string(), "~/.claude/settings*.json".to_string(), "~/.zshrc".to_string(), "~/.bashrc".to_string(),
            "//opt/kebbie/kebbie".to_string(), "~/.claude.json".to_string(), "~/.claude/hooks/**".to_string(), "~/.claude/skills/**".to_string(), "~/.claude/agents/**".to_string(), "~/.claude/commands/**".to_string(),
            "~/.gitconfig".to_string(), "~/.config/git/**".to_string(), "~/.codex/**".to_string(), "~/.ssh/**".to_string(), "~/Library/LaunchAgents/**".to_string(), "~/.local/bin/**".to_string(),
            "//src/wt1.app/.claude/settings.json".to_string(), "//src/wt1.app/.claude/settings.local.json".to_string(), "//src/wt1.app/.claude/hooks/**".to_string(), "//src/wt1.app/.mcp.json".to_string(), "//src/wt1.app/.git".to_string(),
            "//src/app/.claude/**".to_string(), "//src/app/.mcp.json".to_string(), "//src/app/.git/config".to_string(), "//src/app/.git/hooks/**".to_string(), "//src/app/.git/worktrees/*/commondir".to_string(), "//src/app/.git/worktrees/1/config.worktree".to_string(),
        ];
        for path in paths {
            assert!(deny.contains(&format!("Edit({path})")), "Edit({path}) in {deny:?}");
        }
        assert!(!deny.iter().any(|rule| (rule.starts_with("Write(") || rule.starts_with("MultiEdit(")) && rule.contains('/')), "Claude Code never consults a Write or MultiEdit path rule: {deny:?}");
        assert!(!deny.iter().any(|rule| rule.starts_with("Edit(/") && !rule.starts_with("Edit(//")), "a single leading slash anchors at the settings file, not at /: {deny:?}");
        assert!(!deny.contains(&"Edit(//src/wt1.app/**)".to_string()) && !deny.iter().any(|rule| rule.starts_with("Edit(//tmp/kebbie-501/wt1.app-a1b2c3")), "the worktree and the temp folder stay the task's to write");
    }

    #[test]
    fn with_the_sandbox_off_a_task_keeps_its_unsandboxed_settings_with_no_file_guard() {
        let off = task_settings(None);
        assert_eq!(off.get("sandbox"), None, "kebbie writes no sandbox key, so the user's own settings decide");
        assert!(!strings(&off["permissions"]["deny"]).iter().any(|rule| rule.starts_with("Edit(") || rule.starts_with("Write(") || rule.starts_with("MultiEdit(")), "{:?}", off["permissions"]["deny"]);
        let guards: Vec<&str> = off["hooks"]["PreToolUse"].as_array().unwrap().iter().filter_map(|entry| entry["hooks"][0]["command"].as_str()).collect();
        assert_eq!(guards, ["'/opt/kebbie/kebbie' hook push-guard"], "no file hook, and the push guard in every mode");
    }

    #[test]
    fn a_sandboxed_task_runs_the_file_hook_on_its_own_worktree_and_temp_folder() {
        let written = task_settings(Some(&Policy::default()));
        let entries = written["hooks"]["PreToolUse"].as_array().unwrap();
        let files = entries.iter().find(|entry| entry["matcher"] == "Edit|Write|MultiEdit|NotebookEdit|Bash").unwrap();
        assert_eq!(files["hooks"][0]["command"], "'/opt/kebbie/kebbie' hook files 'billing' '/src/wt1.app' '/tmp/kebbie-501/wt1.app-a1b2c3'", "the task's name finds its halves in other repos");
        let matchers: Vec<&str> = entries.iter().filter_map(|entry| entry["matcher"].as_str()).collect();
        assert_eq!(matchers, ["Bash", "Edit|Write|MultiEdit|NotebookEdit|Bash"], "the push guard and the write guard run");
        let off: Value = serde_json::from_str(&settings("/opt/kebbie/kebbie", "billing@app", Some(&dirs()), None)).unwrap();
        assert_eq!(off["hooks"]["PreToolUse"].as_array().unwrap().len(), 1, "the push guard alone without the sandbox");
    }

    #[test]
    fn a_task_across_repos_takes_every_halfs_worktree_as_its_own_in_the_deny_rules() {
        let mut dirs = dirs();
        dirs.halves.push(TaskDirs::new(Path::new("/src/wt2.api"), Path::new("/src/api/.git/worktrees/2"), Path::new("/tmp/kebbie-501/wt2.api-d4e5f6")));
        let deny = Protected { path: vec![PathBuf::from("/src")], install: Some(PathBuf::from("/src/wt2.api")), ..Protected::here() }.deny_rules("/opt/kebbie/kebbie", Some(&dirs));
        for rule in ["Edit(//src/wt2.api/.claude/settings.json)", "Edit(//src/wt2.api/.mcp.json)", "Edit(//src/api/.git/config)", "Edit(//src/api/.claude/**)"] {
            assert!(deny.contains(&rule.to_string()), "{rule} in {deny:?}");
        }
        assert!(!deny.iter().any(|rule| rule == "Edit(//src/**)" || rule == "Edit(//src/wt2.api/**)"), "no folder that holds a half's worktree is denied: {deny:?}");
    }

    #[test]
    fn the_reviewer_reads_in_a_sandbox_with_nothing_outside_it() {
        let on: Value = serde_json::from_str(&reviewer_settings("/opt/kebbie/kebbie", true)).unwrap();
        assert_eq!((&on["sandbox"]["enabled"], &on["sandbox"]["allowUnsandboxedCommands"], &on["sandbox"]["failIfUnavailable"]), (&json!(true), &json!(false), &json!(true)));
        assert_eq!((&on["sandbox"]["excludedCommands"], &on["sandbox"]["network"]["allowedDomains"], &on["sandbox"]["filesystem"]["allowWrite"]), (&json!([]), &json!([]), &json!([])));
        assert_eq!(on["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "'/opt/kebbie/kebbie' hook --review");
        let off: Value = serde_json::from_str(&reviewer_settings("/opt/kebbie/kebbie", false)).unwrap();
        assert_eq!(off.get("sandbox"), None);
        for settings in [&on, &off] {
            assert_eq!((&settings["env"]["GIT_CONFIG_COUNT"], &settings["env"]["GIT_CONFIG_KEY_0"], &settings["env"]["GIT_CONFIG_VALUE_0"]), (&json!("1"), &json!("core.fsmonitor"), &json!("false")), "a repo's fsmonitor command never runs as the reviewer");
            assert_eq!(settings["env"]["GIT_NO_REPLACE_OBJECTS"], json!("1"), "the reviewer reads objects as they are stored");
        }
    }
}

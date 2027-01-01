use std::fs;
use std::path::{Path, PathBuf};

use crate::lead::state_dir;
use crate::messages::{self, Message};
use crate::sh::Result;

// The user's word that kebbie and the lead may push: one task, or every ready task in a repo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Permit {
    Task,
    Repo,
}

fn dir(state: &Path) -> PathBuf {
    state.join("push-permits")
}

fn task_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(address)
}

// The user's word in the lead's chat, as a permission for the one push it asked for; the push's end takes it away.
fn word_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join("word").join(address)
}

// Addresses carry an @, so a repo's file never shares a name with a task's.
fn repo_file(state: &Path, repo: &str) -> PathBuf {
    dir(state).join("repos").join(repo)
}

fn switch(file: &Path, on: bool) -> Result<()> {
    if !on {
        return match fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        };
    }
    crate::state::write(file, messages::now().to_string())
}

pub fn in_state(state: &Path, address: &str, repo: &str) -> Option<Permit> {
    if task_file(state, address).exists() || word_file(state, address).exists() {
        Some(Permit::Task)
    } else if repo_file(state, repo).exists() {
        Some(Permit::Repo)
    } else {
        None
    }
}

pub fn of(address: &str, repo: &str) -> Option<Permit> {
    in_state(&crate::lead::state_location().ok()?, address, repo)
}

pub fn repo_permitted(repo: &str) -> bool {
    crate::lead::state_location().is_ok_and(|state| repo_file(&state, repo).exists())
}

pub fn set_task_in(state: &Path, address: &str, on: bool) -> Result<()> {
    switch(&task_file(state, address), on)
}

pub fn set_repo_in(state: &Path, repo: &str, on: bool) -> Result<()> {
    switch(&repo_file(state, repo), on)
}

pub fn set_word_in(state: &Path, address: &str, on: bool) -> Result<()> {
    switch(&word_file(state, address), on)
}

pub fn forget(address: &str) {
    if let Ok(state) = state_dir() {
        let _ = set_task_in(&state, address, false);
        let _ = set_word_in(&state, address, false);
    }
}

// The board's key: the user gives or takes back the push permission kebbie pushes one task under, and the lead hears of it.
pub fn toggle_task(address: &str) -> Result<String> {
    let state = state_dir()?;
    let on = !task_file(&state, address).exists();
    set_task_in(&state, address, on)?;
    let (told, shown) = if on {
        (format!("The user gave push permission for {address}: kebbie pushes it itself once it reports ready and its rules check passed, the reviewer's or your own kebbie approve, and it is through any review it is in; you hear what went out."), crate::notice::Notice::new(crate::notice::Tone::Done, "kebbie pushes it once it is ready").next("Done, drop and reset take the permission back.").detail("task", address).to_string())
    } else {
        (format!("The user took back push permission for {address}: it waits for them again."), crate::notice::Notice::new(crate::notice::Tone::Done, "Only you push it now").detail("task", address).to_string())
    };
    tell_lead(messages::ToLead::Permission, &told);
    Ok(shown)
}

// The Areas page's key: kebbie and the lead may push any ready task in the repo.
pub fn toggle_repo(repo: &str) -> Result<String> {
    let state = state_dir()?;
    let on = !repo_file(&state, repo).exists();
    set_repo_in(&state, repo, on)?;
    let (told, shown) = if on {
        (format!("The user gave you push permission for the repo {repo}: you may push any ready task in it once a rules approval matches its commits and it is through any review it is in; a review is not required."), format!("kebbie pushes ready tasks in {repo} now."))
    } else {
        (format!("The user took back push permission for the repo {repo}; tasks with their own permission keep it."), format!("Only you push {repo}'s tasks now, but those you gave their own permission."))
    };
    tell_lead(messages::ToLead::Permission, &told);
    Ok(shown)
}

fn tell_lead(what: messages::ToLead, text: &str) {
    if let Err(error) = messages::to_lead(what, text) {
        eprintln!("Could not tell the lead: {error}");
    }
}

// Either permission covers the task outright; review is optional, and a review it is in still holds the push through the review gate.
pub fn lead_may_push(permit: Option<Permit>) -> std::result::Result<(), String> {
    match permit {
        Some(Permit::Task | Permit::Repo) => Ok(()),
        None => Err("the user has given no push permission for it or its repo, nor asked for this push in the lead's chat this turn: it waits for the user under Ready to push".to_string()),
    }
}

// The one rule for who pushes a ready task: the board's Going out and the phone's ready-to-push notice both ask it, so they never disagree.
pub fn kebbie_pushes(permit: Option<Permit>, to_accept: bool, review_held: bool) -> bool {
    permit.is_some() && !to_accept && !review_held
}

// Unlike lead_may_push, a repo's permission needs no review here, since the user made review optional; a review asked for still holds the push at the review gate.
pub fn keeper_may_push(permit: Option<Permit>) -> std::result::Result<(), String> {
    permit.map(|_| ()).ok_or_else(|| "the user has given no push permission for it or its repo".to_string())
}

fn away_file(state: &Path) -> PathBuf {
    state.join("away")
}

pub fn away_since_in(state: &Path) -> Option<u64> {
    fs::read_to_string(away_file(state)).ok().and_then(|since| since.trim().parse().ok())
}

pub fn away_since() -> Option<u64> {
    away_since_in(&crate::lead::state_location().ok()?)
}

// Returns when the user went away, for the summary on the way back; None when nothing changed.
pub fn set_away_in(state: &Path, on: bool, now: u64) -> Result<Option<u64>> {
    let since = away_since_in(state);
    match (on, since) {
        (true, None) => crate::state::write(&away_file(state), now.to_string()).map(|_| Some(now)),
        (false, Some(since)) => fs::remove_file(away_file(state)).map(|_| Some(since)).map_err(|error| error.to_string()),
        (false, None) => {
            let _ = fs::remove_file(away_file(state));
            Ok(None)
        }
        _ => Ok(None),
    }
}

pub const AWAY_ON: &str = "The user is away from now on.";
pub const AWAY_OFF: &str = "The user is back.";

// `kebbie away on|off` and the board's key: the user's word only, and the lead is told either way.
pub fn away(word: Option<&str>) -> Result<String> {
    let on = match word {
        Some("on") => true,
        Some("off") => false,
        None => return Ok(if away_since().is_some() { crate::notice::Notice::new(crate::notice::Tone::Done, "Away mode is on").next("kebbie away off when you are back.").to_string() } else { crate::notice::Notice::new(crate::notice::Tone::Done, "Away mode is off").to_string() }),
        Some(other) => return Err(format!("kebbie away takes on or off, not \"{other}\"")),
    };
    user_only("switching away mode")?;
    let now = messages::now();
    switch_away(&state_dir()?, on, now, now, None)
}

// Away mode switched at the computer or from a device (its command's id and device, `by` when it was asked for): set, written into the lead's thread, and the lead told so it answers.
pub fn switch_away(state: &Path, on: bool, now: u64, by: u64, from: Option<(&str, &str)>) -> Result<String> {
    let Some(since) = set_away_in(state, on, now)? else {
        return crate::notice::Notice::new(crate::notice::Tone::Done, format!("Away mode is already {}", if on { "on" } else { "off" })).ok();
    };
    crate::lead_thread::switched(state, on, now, by, from.map(|(id, _)| id), from.map(|(_, device)| device))?;
    if on {
        let log = messages::load();
        let open: Vec<String> = crate::questions::open_now(&log).into_iter().filter(|question| question.question.as_ref().is_some_and(|question| !question.waits))
            .map(|question| format!("\n- {}", crate::questions::question_copy(question, true))).collect();
        let open = if open.is_empty() { String::new() } else { format!("\nQuestions waiting on the board now:{}", open.concat()) };
        tell_lead(messages::ToLead::Away, &format!("{AWAY_ON} Work by the away rules in your role: answer how-questions yourself with kebbie decide, keep what-questions for the user with kebbie defer, push only what their permissions allow, and keep what you decide for the summary they get back.{open}"));
        return crate::notice::Notice::new(crate::notice::Tone::Done, "Away mode is on").next("The lead decides how-questions itself, keeps what-questions for you, and pushes only what you permitted.").ok();
    }
    let log = messages::load();
    let waiting = crate::questions::open_now(&log).into_iter().filter(|question| question.question.as_ref().is_some_and(|question| question.waits)).cloned().collect::<Vec<_>>();
    tell_lead(messages::ToLead::Away, &return_brief(&log, since, &waiting));
    crate::notice::Notice::new(crate::notice::Tone::Done, "Away mode is off").next("The lead writes you what landed, what it decided and what waits for you.").ok()
}

// What the lead writes the user's summary from: the pushes, its own calls and the questions it kept, since the user left.
pub fn return_brief(log: &[Message], since: u64, waiting: &[Message]) -> String {
    let since_left = |kind: &str| -> Vec<String> {
        log.iter().filter(|message| message.at >= since && message.kind.as_deref() == Some(kind))
            .map(|message| if kind == "decision" { format!("- to {}: {}", message.to, message.text) } else { format!("- {}", message.text) }).collect()
    };
    let section = |title: &str, lines: Vec<String>| if lines.is_empty() { format!("{title}: none.") } else { format!("{title}:\n{}", lines.join("\n")) };
    let kept: Vec<String> = waiting.iter().map(|question| format!("- {} asks: {}", question.from, crate::plan_brief::title(&question.text))).collect();
    format!(
        "{AWAY_OFF} Tell them now in 1 to 3 lines what landed and which calls you made for them; the kept questions wait for them on the board.\n{}\n{}\n{}",
        section("Pushed while they were away", since_left("push")), section("Your calls", since_left("decision")), section("Questions kept for them", kept),
    )
}

// Who runs this kebbie, read from its ancestors: a Claude that kebbie started carries its role in its --settings file. Hub is the user acting through the hub with a command their account signed, which the bridge passes explicitly, and Keeper is the keeper pushing under the user's permission; caller() never returns either.
#[derive(Clone, Debug, PartialEq)]
pub enum Caller {
    User,
    Lead,
    ProjectLead(String),
    Task(String),
    Agent,
    Sandboxed,
    LeadSandboxed,
    Hub { account: String, name: String },
    Keeper,
}

#[cfg(test)]
pub const HUB_ACCOUNT: &str = "your kebbie hub account";

impl Caller {
    #[cfg(test)]
    pub fn hub(account: &str) -> Caller {
        Caller::Hub { account: account.to_string(), name: HUB_ACCOUNT.to_string() }
    }
}

// The subcommands kebbie refuses to a task by who calls it: a task's settings deny each, and never take one out of the sandbox.
pub const USER_ONLY: [&str; 38] = ["approve", "accept", "push", "try", "stage", "unstage", "setup", "choose", "after", "wait", "ci dismiss", "ci outside", "away", "decide", "defer", "answered", "notify", "follow", "release", "review --withdraw", "issue add", "issue hold","issue close", "issue retry", "issue reopen", "issue link", "issue send", "issue report", "issue recheck", "comment dismiss", "comment sent", "comment read", "review --run", "review --assess", "review --weigh-verify", "review --second-opinion", "project start", "project close"];

pub fn is_agent(args: &str) -> bool {
    role_of(args).is_some()
}

fn role_of(args: &str) -> Option<Caller> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let program = words.first().map(|word| Path::new(word).file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default())?;
    if program == "codex" || program.starts_with("codex-") || args.contains("@openai/codex") {
        return Some(codex_role(args));
    }
    if program != "claude" && !args.contains("@anthropic-ai/claude-code") {
        return None;
    }
    if is_claude_code_host(&words) {
        return None;
    }
    let at = words.iter().position(|word| *word == "--settings");
    let settings = at.and_then(|index| words.get(index + 1));
    if settings.is_some_and(|word| word.starts_with('{')) {
        return Some(inline_role(&words));
    }
    let name = settings.and_then(|file| Path::new(file).file_name()).map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    Some(match name.strip_suffix(".settings.json") {
        Some(crate::status::LEAD_LABEL) => Caller::Lead,
        Some(address) if crate::peers::is_lead_label(address) => Caller::ProjectLead(address.trim_end_matches(crate::projects::LEAD_SUFFIX).to_string()),
        Some(address) if address.contains('@') && !address.ends_with(".review") => Caller::Task(address.to_string()),
        _ => Caller::Agent,
    })
}

// Claude Code's background service hosts a session in these processes of its own; the session's Claude below them carries its role, so they are neither agent nor role.
pub const CLAUDE_CODE_HOSTS: [&str; 2] = ["bg-pty-host", "daemon"];

fn is_claude_code_host(words: &[&str]) -> bool {
    let program = words.iter().position(|word| word.contains("@anthropic-ai/claude-code")).unwrap_or(0);
    words.get(program + 1).is_some_and(|subcommand| CLAUDE_CODE_HOSTS.contains(subcommand))
}

// A Codex kebbie started names its task in the environment it sets for the commands Codex runs; any other Codex is an agent.
fn codex_role(args: &str) -> Caller {
    let marker = format!("{}=\"", crate::agent::codex::TASK_VAR);
    let address = args.find("shell_environment_policy.set=").and_then(|at| args[at..].find(&marker).map(|found| at + found + marker.len())).and_then(|start| args[start..].split_once('"').map(|(address, _)| address.to_string()));
    match address.filter(|address| address.contains('@') && args.contains(&crate::agent::codex::enable_override())) {
        Some(address) => Caller::Task(address),
        None => Caller::Agent,
    }
}

// A Claude kebbie started before it wrote settings files carries the JSON inline: the lead's has the messages --unread prompt hook, a task's the kebbie hook command, and a task's role file names it.
fn inline_role(words: &[&str]) -> Caller {
    let args = words.join(" ");
    if args.contains("' hook\"") {
        let role = words.iter().position(|word| *word == "--append-system-prompt-file").and_then(|index| words.get(index + 1));
        let address = role.and_then(|file| Path::new(file).file_stem()).map(|stem| stem.to_string_lossy().to_string()).filter(|stem| stem.contains('@'));
        return Caller::Task(address.unwrap_or_else(|| "started before kebbie wrote settings files".to_string()));
    }
    if args.contains("' messages --unread\"") { Caller::Lead } else { Caller::Agent }
}

// The strictest Claude in the chain decides, so a Claude a task starts with the lead's settings is still the task; a chain kebbie cannot read, or one cut loose from any terminal while a kebbie-started Claude is alive, is an agent.
pub fn caller_in(processes: &[(u32, u32, String)], pid: u32) -> Caller {
    let mut roles = Vec::new();
    let mut hosted = false;
    let mut current = pid;
    let mut rooted = false;
    for _ in 0..64 {
        let Some((_, parent, args)) = processes.iter().find(|(id, _, _)| *id == current) else { break };
        if current != pid {
            roles.extend(role_of(args));
            hosted |= is_session_host(args);
        }
        if *parent <= 1 {
            rooted = true;
            break;
        }
        if *parent == current {
            break;
        }
        current = *parent;
    }
    if let Some(task) = roles.iter().find(|role| matches!(role, Caller::Task(_))) {
        return task.clone();
    }
    if roles.contains(&Caller::Agent) || !rooted {
        return Caller::Agent;
    }
    if let Some(project_lead) = roles.iter().find(|role| matches!(role, Caller::ProjectLead(_))) {
        return project_lead.clone();
    }
    if roles.contains(&Caller::Lead) {
        return Caller::Lead;
    }
    if !hosted && processes.iter().any(|(_, _, args)| matches!(role_of(args), Some(Caller::Lead | Caller::ProjectLead(_) | Caller::Task(_)))) {
        return Caller::Agent;
    }
    Caller::User
}

// The nearest agent above the caller, Claude or Codex, kebbie's or not; none when a shell runs it.
pub fn agent_above_in(processes: &[(u32, u32, String)], pid: u32) -> Option<crate::agent::Agent> {
    let mut current = pid;
    for _ in 0..64 {
        let (_, parent, args) = processes.iter().find(|(id, _, _)| *id == current)?;
        if current != pid && role_of(args).is_some() {
            let program = args.split_whitespace().next().and_then(|word| Path::new(word).file_name()).map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
            let codex = program == "codex" || program.starts_with("codex-") || args.contains("@openai/codex");
            return Some(if codex { crate::agent::Agent::Codex } else { crate::agent::Agent::Claude });
        }
        if *parent <= 1 || *parent == current {
            return None;
        }
        current = *parent;
    }
    None
}

pub fn agent_above() -> Option<crate::agent::Agent> {
    process_table().ok().and_then(|table| agent_above_in(&processes(&table), std::process::id()))
}

// A terminal session: an interactive shell (no -c), a login, or a terminal multiplexer, herdr among them since the board runs straight under it; a shell running a script line is not one.
fn is_session_host(args: &str) -> bool {
    let words: Vec<&str> = args.split_whitespace().collect();
    let Some(first) = words.first() else { return false };
    let login = first.starts_with('-');
    let program = Path::new(first.trim_start_matches('-')).file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    let shell = ["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "elvish", "xonsh"].contains(&program.as_str());
    if shell {
        return login || !words.iter().skip(1).any(|word| *word == "-c" || (word.starts_with('-') && !word.starts_with("--") && word.contains('c')));
    }
    ["herdr", "login", "sshd", "tmux", "screen", "zellij", "mosh-server"].iter().any(|host| program == *host || program.starts_with(&format!("{host}:")))
}

pub fn processes(table: &str) -> Vec<(u32, u32, String)> {
    table.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let pid = words.next()?.parse().ok()?;
        let parent = words.next()?.parse().ok()?;
        Some((pid, parent, words.collect::<Vec<_>>().join(" ")))
    }).collect()
}

// A ps that fails or answers nothing reads as an agent: no proof of the user is no permission.
// By its path in a release, so a ps first on a task's PATH cannot pass its Claude off as the user; test builds read the sealed ps on PATH.
pub const PS: &str = if cfg!(debug_assertions) { "ps" } else { "/bin/ps" };

// -ww: a hook runs with COLUMNS set, and ps cuts every line at it, which drops the lead's --settings and reads the lead as an agent.
pub const TABLE: [&str; 4] = ["-ww", "-A", "-o", "pid=,ppid=,args="];

pub fn process_table() -> Result<String> {
    crate::sh::run(PS, &TABLE, None)
}

pub fn caller() -> Caller {
    let found = match process_table() {
        Ok(table) => caller_in(&processes(&table), std::process::id()),
        Err(_) => Caller::Agent,
    };
    confined_as(found, crate::sandbox::confined)
}

// The caller of a command that writes a task's plan: in a probe's state, one that did not start the task, a task stands in for a probe task its own state does not run; everywhere else it is caller().
pub fn caller_for(state: &Path, address: &str) -> Caller {
    stand_in(caller(), home_roles(task_roles(), |name| std::env::var(name).ok()).as_deref(), state, address)
}

// A Codex's arguments name no roles folder, so its home is the state kebbie keeps without KEBBIE_STATE_DIR; stand_in still asks the task's own role there.
pub fn home_roles(chain: Option<PathBuf>, var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    chain.or_else(|| crate::lead::state_path(|name| if name == crate::lead::STATE_DIR_VAR { None } else { var(name) }).ok().map(|state| state.join("roles")))
}

pub fn stand_in(found: Caller, home: Option<&Path>, state: &Path, address: &str) -> Caller {
    match found {
        Caller::Task(own) if own != address && home.is_some_and(|home| probes(home, &own, state, address)) => Caller::Task(address.to_string()),
        other => other,
    }
}

// home is the roles folder that started the task, proven by the task's own role in it; a target with a role there is a real task, never a probe.
fn probes(home: &Path, own: &str, state: &Path, address: &str) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let has_role = |name: &str| ["md", "settings.json"].iter().any(|kind| home.join(format!("{name}.{kind}")).is_file());
    has_role(own) && !has_role(address) && real(home) != real(&state.join("roles"))
}

// The roles folder of the nearest task's Claude above the caller, read from the file its settings or role came in; none for a Codex or a chain with no task.
pub fn task_roles_in(processes: &[(u32, u32, String)], pid: u32) -> Option<PathBuf> {
    let mut current = pid;
    for _ in 0..64 {
        let (_, parent, args) = processes.iter().find(|(id, _, _)| *id == current)?;
        if current != pid && matches!(role_of(args), Some(Caller::Task(_))) {
            let words: Vec<&str> = args.split_whitespace().collect();
            let file = ["--settings", "--append-system-prompt-file"].iter().find_map(|flag| words.iter().position(|word| word == flag).and_then(|index| words.get(index + 1)).filter(|word| !word.starts_with('{')))?;
            return Path::new(file).parent().map(Path::to_path_buf);
        }
        if *parent <= 1 || *parent == current {
            return None;
        }
        current = *parent;
    }
    None
}

fn task_roles() -> Option<PathBuf> {
    process_table().ok().and_then(|table| task_roles_in(&processes(&table), std::process::id()))
}

// A sandboxed task can start a chain that reads as the user or the lead, never one that writes kebbie's state.
pub fn confined_as(found: Caller, sandboxed: impl FnOnce() -> bool) -> Caller {
    match found {
        Caller::User => if sandboxed() { Caller::Sandboxed } else { found },
        Caller::Lead => if sandboxed() { Caller::LeadSandboxed } else { found },
        other => other,
    }
}

// What a refusal adds when the lead's Claude runs without kebbie's lead settings, as herdr's own restore resumes it, so it reads as an agent.
pub const LEAD_WITHOUT_ROLE: &str = "kebbie takes this for an agent because the lead's Claude runs without kebbie's lead settings, as after herdr resumed it on its own: ask the user to press L on the board and choose Resume this conversation, which restarts you as the lead in this same conversation";

// Every Claude above the caller started without --settings, as herdr's restore starts it; one with kebbie's settings, or a Codex, is something else.
pub fn plain_claude_in(processes: &[(u32, u32, String)], pid: u32) -> bool {
    let mut current = pid;
    let mut plain = false;
    for _ in 0..64 {
        let Some((_, parent, args)) = processes.iter().find(|(id, _, _)| *id == current) else { return false };
        if current != pid && let Some(role) = role_of(args) {
            let words: Vec<&str> = args.split_whitespace().collect();
            let claude = words.first().is_some_and(|program| Path::new(program).file_name().is_some_and(|name| name == "claude")) || args.contains("@anthropic-ai/claude-code");
            if role != Caller::Agent || !claude || words.iter().any(|word| *word == "--settings" || word.starts_with("--settings=")) {
                return false;
            }
            plain = true;
        }
        if *parent <= 1 || *parent == current {
            return plain;
        }
        current = *parent;
    }
    false
}

pub const TASK_WITHOUT_ROLE: &str = "kebbie takes this for an agent because this task's Claude runs without kebbie's task role and settings, as after herdr resumed it on its own, so it is refused the task's own commands such as kebbie subtasks: tell the user so, and that kebbie restart, run outside this pane, restarts you with your role in this same conversation or says why it cannot; with restart.auto on, kebbie also does it once you are idle and out of focus. Retry the command after the restart";

fn under_plain_claude() -> bool {
    process_table().is_ok_and(|table| plain_claude_in(&processes(&table), std::process::id()))
}

pub fn lead_without_role() -> bool {
    crate::peers::in_lead_space() && under_plain_claude()
}

pub fn task_without_role() -> bool {
    std::env::current_dir().is_ok_and(|cwd| crate::tasks::task_at(&cwd).is_some()) && under_plain_claude()
}

// An agent's refusal under a plain Claude, in the lead Space or in a task's worktree, says how that session gets its role back.
pub fn with_role_hint(error: String, lead_without_role: impl FnOnce() -> bool, task_without_role: impl FnOnce() -> bool) -> String {
    if !error.contains(&describe(&Caller::Agent)) {
        return error;
    }
    if lead_without_role() {
        return format!("{error}\n{LEAD_WITHOUT_ROLE}");
    }
    if task_without_role() {
        return format!("{error}\n{TASK_WITHOUT_ROLE}");
    }
    error
}

// The Claude or Codex without kebbie's role that runs above a Claude kebbie started, named by its program and first argument: the process an agent's refusal is read from when the session's own Claude carries its role.
pub fn agent_above_role_in(processes: &[(u32, u32, String)], pid: u32) -> Option<String> {
    let mut current = pid;
    let mut started = false;
    for _ in 0..64 {
        let (_, parent, args) = processes.iter().find(|(id, _, _)| *id == current)?;
        match role_of(args).filter(|_| current != pid) {
            Some(Caller::Agent) if started => return Some(args.split_whitespace().take(2).map(|word| Path::new(word).file_name().map_or(word.to_string(), |name| name.to_string_lossy().to_string())).collect::<Vec<_>>().join(" ")),
            Some(Caller::Lead | Caller::ProjectLead(_) | Caller::Task(_)) => started = true,
            _ => {}
        }
        if *parent <= 1 || *parent == current {
            return None;
        }
        current = *parent;
    }
    None
}

pub fn agent_above_role() -> Option<String> {
    process_table().ok().and_then(|table| agent_above_role_in(&processes(&table), std::process::id()))
}

// An agent's refusal whose session carries kebbie's role names the process above it that kebbie read as an agent.
pub fn with_agent_above_hint(error: String, agent_above: impl FnOnce() -> Option<String>) -> String {
    if !error.contains(&describe(&Caller::Agent)) {
        return error;
    }
    match agent_above() {
        Some(process) => format!("{error}\nkebbie takes this for an agent because \"{process}\", a process without kebbie's role, runs above this session's own Claude, and kebbie cannot tell it from an agent session that started this one; when it is a process of Claude Code's own, report it as a kebbie issue with this line"),
        None => error,
    }
}

// A project's lead acts as the lead on its own project's tasks, and on no other task.
pub fn for_tasks(state: &Path, caller: &Caller, addresses: &[String]) -> Caller {
    match caller {
        Caller::ProjectLead(project) if !addresses.is_empty() && addresses.iter().all(|address| crate::projects::member_of(state, address).as_deref() == Some(project.as_str())) => Caller::Lead,
        other => other.clone(),
    }
}

pub fn user_only(what: &str) -> Result<()> {
    user_only_as(&caller(), what)
}

pub fn user_only_as(caller: &Caller, what: &str) -> Result<()> {
    match caller {
        Caller::User => Ok(()),
        other => Err(format!("{what} is the user's call, from the board or their own terminal; {} cannot", describe(other))),
    }
}

pub fn describe(caller: &Caller) -> String {
    match caller {
        Caller::User => "the user".to_string(),
        Caller::Hub { name, .. } => format!("the user, from {name}"),
        Caller::Lead => "the lead".to_string(),
        Caller::ProjectLead(project) => format!("the project lead of {project}"),
        Caller::Keeper => "kebbie, under the user's push permission,".to_string(),
        Caller::Task(address) => format!("the task {address}"),
        Caller::Agent => "an agent session (Claude or Codex)".to_string(),
        Caller::Sandboxed => "a sandboxed process".to_string(),
        Caller::LeadSandboxed => format!("the lead, whose shell runs in a Claude Code sandbox your own settings turn on (add \"{} *\" to sandbox.excludedCommands in ~/.claude/settings.json, or run it from your own terminal),", crate::peers::kebbie_command().unwrap_or_else(|_| "kebbie".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_process_table_keeps_a_lead_s_settings_under_the_columns_a_hook_runs_with() {
        let whole = std::env::args().collect::<Vec<_>>().join(" ");
        assert!(whole.len() > 20, "{whole}");
        let out = std::process::Command::new("/bin/ps").args(TABLE).env("COLUMNS", "20").output().unwrap();
        let table = String::from_utf8_lossy(&out.stdout);
        let own = processes(&table).into_iter().find(|(pid, _, _)| *pid == std::process::id()).map(|(_, _, args)| args);
        assert_eq!(own.as_deref(), Some(whole.split_whitespace().collect::<Vec<_>>().join(" ").as_str()), "{table}");
    }

    #[test]
    fn a_project_lead_is_the_lead_only_for_its_own_projects_tasks() {
        let state = crate::sh::test_dir("permit-project-lead");
        crate::projects::join(&state, "cart@api", "shop").unwrap();
        crate::projects::join(&state, "cart@web", "shop").unwrap();
        crate::projects::join(&state, "invoice@api", "billing").unwrap();
        let shop = Caller::ProjectLead("shop".to_string());
        let of = |addresses: &[&str]| for_tasks(&state, &shop, &addresses.iter().map(|address| address.to_string()).collect::<Vec<_>>());
        assert_eq!(of(&["cart@api", "cart@web"]), Caller::Lead);
        assert_eq!(of(&["invoice@api"]), shop, "another project's task");
        assert_eq!(of(&["search@api"]), shop, "a task in no project");
        assert_eq!(of(&["cart@api", "search@web"]), shop, "every half must be its project's");
        assert_eq!(of(&[]), shop);
        assert_eq!(for_tasks(&state, &Caller::Task("cart@api".to_string()), &["cart@api".to_string()]), Caller::Task("cart@api".to_string()), "only a project's lead is lifted");
    }

    #[test]
    fn a_task_stands_in_for_a_probe_task_only_in_a_probes_state_and_never_for_a_real_task() {
        let root = std::env::temp_dir().join(format!("kebbie-probe-roles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (home, probe) = (root.join("state"), root.join("probe/kebbie"));
        fs::create_dir_all(home.join("roles")).unwrap();
        fs::create_dir_all(&probe).unwrap();
        for file in ["billing@app.settings.json", "billing@app.md", "search@app.md"] {
            fs::write(home.join("roles").join(file), "").unwrap();
        }
        let table = processes(&format!("  1 0 launchd\n 50 1 claude --settings {}/roles/billing@app.settings.json --append-system-prompt-file x\n 60 50 bash -c kebbie\n 70 60 kebbie subtasks probe A B\n", home.display()));
        let roles = task_roles_in(&table, 70);
        assert_eq!(roles.as_deref(), Some(home.join("roles").as_path()), "the roles folder comes from the task's settings file");
        let task = || Caller::Task("billing@app".to_string());
        assert_eq!(stand_in(task(), roles.as_deref(), &probe, "probe@repo"), Caller::Task("probe@repo".to_string()), "in a probe's state the task drives the probe task");
        assert_eq!(stand_in(task(), roles.as_deref(), &home, "probe@repo"), task(), "in the state that started it the task stays itself, so writes_to still refuses another task's plan");
        assert_eq!(stand_in(task(), roles.as_deref(), &probe, "search@app"), task(), "a task its own state runs is never a probe, whatever state is named");
        assert_eq!(stand_in(task(), Some(&root), &probe, "probe@repo"), task(), "a roles folder without the task's own role proves nothing");
        assert_eq!(stand_in(task(), None, &probe, "probe@repo"), task(), "nor does a chain kebbie cannot read");
        assert_eq!(stand_in(Caller::Agent, roles.as_deref(), &probe, "probe@repo"), Caller::Agent, "only a task stands in");
        assert_eq!(task_roles_in(&processes(" 1 0 launchd\n 50 1 codex\n 70 50 kebbie subtasks\n"), 70), None, "a Codex names no roles folder");
        let var = |name: &str| match name { "XDG_STATE_HOME" => Some(root.display().to_string()), "KEBBIE_STATE_DIR" => Some(probe.display().to_string()), _ => None };
        assert_eq!(home_roles(None, var), Some(root.join("kebbie/roles")), "so its home is the state kebbie keeps without KEBBIE_STATE_DIR");
        assert_eq!(home_roles(roles.clone(), var), roles, "a Claude's settings file wins");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn every_command_that_writes_a_tasks_plan_reads_its_caller_for_that_state_and_task() {
        for (name, source) in [("plan.rs", include_str!("tasks/plan.rs")), ("order.rs", include_str!("tasks/order.rs")), ("rollout.rs", include_str!("tasks/rollout.rs"))] {
            assert!(source.contains("crate::permit::caller_for(&state, &address)") && !source.contains("crate::permit::caller()"), "{name} lets a task drive a probe task in a probe's state");
        }
    }

    #[test]
    fn a_task_permission_wins_over_the_repo_and_both_go_when_switched_off() {
        let state = std::env::temp_dir().join(format!("kebbie-permits-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        assert_eq!(in_state(&state, "billing@app", "app"), None);
        set_repo_in(&state, "app", true).unwrap();
        assert_eq!(in_state(&state, "billing@app", "app"), Some(Permit::Repo));
        assert_eq!(in_state(&state, "billing@web", "web"), None, "a repo's permission is that repo's");
        set_task_in(&state, "billing@app", true).unwrap();
        assert_eq!(in_state(&state, "billing@app", "app"), Some(Permit::Task));
        set_task_in(&state, "billing@app", false).unwrap();
        set_task_in(&state, "billing@app", false).unwrap();
        assert_eq!(in_state(&state, "billing@app", "app"), Some(Permit::Repo));
        set_repo_in(&state, "app", false).unwrap();
        assert_eq!(in_state(&state, "billing@app", "app"), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn kebbie_pushes_a_permitted_task_only_when_nothing_is_left_to_accept_and_no_review_holds_it() {
        for permit in [Permit::Task, Permit::Repo] {
            assert!(kebbie_pushes(Some(permit), false, false), "{permit:?}: Going out, so no ready-to-push notice");
            assert!(!kebbie_pushes(Some(permit), true, false), "{permit:?}: the user accepts it first");
            assert!(!kebbie_pushes(Some(permit), false, true), "{permit:?}: a held review not passed yet refuses its push");
        }
        assert!(!kebbie_pushes(None, false, false), "no permission: it waits for the user under Ready to push");
    }

    #[test]
    fn the_lead_pushes_a_task_under_its_own_or_its_repos_permission_reviewed_or_not() {
        assert_eq!(lead_may_push(Some(Permit::Task)), Ok(()));
        assert_eq!(lead_may_push(Some(Permit::Repo)), Ok(()), "the repo's permission needs no review");
        assert!(lead_may_push(None).unwrap_err().contains("no push permission"));
    }

    #[test]
    fn away_mode_records_when_the_user_left_and_reports_it_on_the_way_back() {
        let state = std::env::temp_dir().join(format!("kebbie-away-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        fs::create_dir_all(&state).unwrap();
        assert_eq!(away_since_in(&state), None);
        assert_eq!(set_away_in(&state, true, 100).unwrap(), Some(100));
        assert_eq!(set_away_in(&state, true, 200).unwrap(), None, "away twice keeps when the user left");
        assert_eq!(away_since_in(&state), Some(100));
        assert_eq!(set_away_in(&state, false, 300).unwrap(), Some(100));
        assert_eq!(away_since_in(&state), None);
        assert_eq!(set_away_in(&state, false, 400).unwrap(), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_return_brief_lists_the_pushes_the_leads_calls_and_the_kept_questions_since_the_user_left() {
        let line = |at: u64, from: &str, to: &str, text: &str, kind: Option<&str>| json!({ "id": format!("{at}"), "at": at, "from": from, "to": to, "text": text, "state": "delivered", "kind": kind });
        let log = messages::fold(&[
            line(50, "kebbie", "lead", "the user pushed search@app: 1 commit", Some("push")),
            line(150, "kebbie", "lead", "the lead pushed billing@app: 2 commits to main (a1b2c3d Add refunds)", Some("push")),
            line(160, "lead", "billing@app", "Use the existing retry queue.", Some("decision")),
            line(170, "lead", "billing@app", "Carry on.", None),
        ].iter().map(|value| value.to_string()).collect::<Vec<_>>().join("\n"));
        let kept = messages::fold(&json!({ "id": "q", "at": 165, "from": "search@app", "to": "lead", "text": "Drop the old endpoint?", "state": "asked", "question": { "options": [], "recommend": 1 } }).to_string());
        let brief = return_brief(&log, 100, &kept);
        assert!(brief.contains("Pushed while they were away:\n- the lead pushed billing@app"), "{brief}");
        assert!(!brief.contains("search@app: 1 commit"), "a push before the user left is not news");
        assert!(brief.contains("Your calls:\n- to billing@app: Use the existing retry queue."), "{brief}");
        assert!(!brief.contains("Carry on"), "only the lead's recorded calls");
        assert!(brief.contains("Questions kept for them:\n- search@app asks: Drop the old endpoint?"), "{brief}");
        assert!(return_brief(&[], 0, &[]).contains("Your calls: none."));
    }

    #[test]
    fn a_test_is_the_user_whichever_claude_or_pane_runs_the_suite() {
        assert_eq!(caller(), Caller::User);
    }

    #[test]
    fn the_caller_is_read_from_the_claude_kebbie_started_above_it() {
        let lead = "/Users/ada/.local/bin/claude --append-system-prompt-file /state/roles/lead.md --settings /state/roles/lead.settings.json";
        let task = "claude --permission-mode acceptEdits --settings /state/roles/billing@app.settings.json --append-system-prompt-file /state/roles/billing@app.md --session-id 1";
        let reviewer = "claude -p --settings /state/roles/billing@app.review.settings.json";
        let table = |claude: &str| processes(&format!("  1     0 /sbin/launchd\n 40     1 /usr/bin/herdr server\n 50    40 {claude}\n 60    50 /bin/zsh -c kebbie push billing\n 70    60 /bin/kebbie push billing\n"));
        assert_eq!(caller_in(&table(lead), 70), Caller::Lead);
        assert_eq!(caller_in(&table(task), 70), Caller::Task("billing@app".to_string()));
        assert_eq!(caller_in(&table(reviewer), 70), Caller::Agent);
        assert_eq!(caller_in(&table("node /opt/node_modules/@anthropic-ai/claude-code/cli.js"), 70), Caller::Agent, "a Claude kebbie did not start is an agent");
        assert_eq!(caller_in(&table("/bin/zsh -l"), 70), Caller::User, "the user's own shell, also when herdr was started from a Claude and its panes inherit CLAUDECODE");
        let disguised = processes(&format!("  1 0 launchd\n 50 1 {task}\n 55 50 claude -p --settings /state/roles/lead.settings.json\n 70 55 kebbie push billing\n"));
        assert_eq!(caller_in(&disguised, 70), Caller::Task("billing@app".to_string()), "a task cannot pass as the lead by starting a Claude with the lead's settings");
        assert_eq!(caller_in(&processes(" 70 70 /bin/kebbie board\n"), 70), Caller::Agent, "a loop in the table ends the walk unread");
        assert_eq!(caller_in(&processes("garbage\n"), 70), Caller::Agent, "a table without kebbie in it proves no user");
        assert_eq!(caller_in(&[], 70), Caller::Agent, "an empty ps answer proves no user");
    }

    #[test]
    fn the_agent_above_a_command_names_its_sender_and_a_plain_shell_has_none() {
        let table = |above: &str| processes(&format!("  1     0 /sbin/launchd\n 40     1 /bin/zsh -l\n 50    40 {above}\n 60    50 /bin/zsh -c kebbie tell lead hi\n 70    60 /bin/kebbie tell lead hi\n"));
        assert_eq!(agent_above_in(&table("node /opt/node_modules/@anthropic-ai/claude-code/cli.js"), 70), Some(crate::agent::Agent::Claude));
        assert_eq!(agent_above_in(&table("/opt/homebrew/bin/codex"), 70), Some(crate::agent::Agent::Codex));
        assert_eq!(agent_above_in(&table("/usr/bin/tmux"), 70), None, "a shell in a terminal is no agent");
        assert_eq!(agent_above_in(&processes(" 70 70 /bin/kebbie tell lead hi\n"), 70), None, "a loop in the table ends the walk");
    }

    #[test]
    fn a_claude_started_with_inline_settings_json_reads_as_the_lead_or_its_task() {
        let kebbie = "/Users/ada/.local/share/kebbie/current/kebbie";
        let lead_json = serde_json::json!({ "hooks": { "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": format!("'{kebbie}' messages --unread") }] }] }, "permissions": { "allow": [format!("Bash({kebbie} push:*)")] } });
        let hook = serde_json::json!([{ "hooks": [{ "type": "command", "command": format!("'{kebbie}' hook") }] }]);
        let task_json = serde_json::json!({ "permissions": { "deny": ["Bash(git push:*)"] }, "hooks": { "UserPromptSubmit": hook, "Stop": hook } });
        let table = |claude: String| processes(&format!("  1     0 /sbin/launchd\n 50     1 {claude}\n 60    50 /bin/zsh -c kebbie push billing\n 70    60 /bin/kebbie push billing\n"));
        let lead = format!("claude --append-system-prompt-file /state/roles/lead.md --settings {lead_json}");
        let task = format!("claude --permission-mode acceptEdits --settings {task_json} --append-system-prompt-file /state/roles/billing@app.md");
        assert_eq!(caller_in(&table(lead), 70), Caller::Lead, "the user's lead from before settings files still pushes, decides and defers");
        assert_eq!(caller_in(&table(task), 70), Caller::Task("billing@app".to_string()));
        assert_eq!(caller_in(&table(format!("claude --settings {}", serde_json::json!({ "model": "opus" }))), 70), Caller::Agent, "other inline settings are no role");
    }

    #[test]
    fn a_claude_run_through_node_or_with_half_an_argument_list_still_reads_as_its_role() {
        let task = "/state/roles/billing@app.settings.json";
        assert_eq!(role_of(&format!("node /opt/node_modules/@anthropic-ai/claude-code/cli.js --settings {task}")), Some(Caller::Task("billing@app".to_string())), "the npm install runs as node");
        assert_eq!(role_of("claude --settings"), Some(Caller::Agent), "a dangling --settings names no file");
        assert_eq!(role_of("claude --settings /state/roles/other.settings.json"), Some(Caller::Agent), "a settings file without @ is no task");
        assert_eq!(role_of("claude --settings /state/roles/billing@app.review.settings.json"), Some(Caller::Agent), "the reviewer is an agent, never the task it reads");
        assert_eq!(role_of("vim --settings /state/roles/lead.settings.json"), None, "only an agent carries a role");
        assert_eq!(role_of(""), None);
        assert_eq!(role_of("claude --settings /state/roles/shop.lead.settings.json"), Some(Caller::ProjectLead("shop".to_string())), "a project's lead is its own caller, never the lead");
        let chain = processes("  1 0 launchd\n 50 1 claude --settings /state/roles/shop.lead.settings.json\n 70 50 kebbie project close shop\n");
        assert_eq!(caller_in(&chain, 70), Caller::ProjectLead("shop".to_string()), "a project lead's command is never the user's");
        assert_eq!(role_of("   "), None);
    }

    #[test]
    fn a_codex_kebbie_started_is_its_task_and_any_other_codex_an_agent_so_neither_passes_as_the_user() {
        let profile = crate::profiles::Profile { agent: crate::agent::Agent::Codex, ..crate::profiles::built_in(crate::profiles::TASK).unwrap() };
        let files = crate::agent::TaskFiles { address: "billing@app", settings: Path::new("/unused"), role: Path::new("/unused"), sandboxed: true, git_dir: Some(Path::new("/src/app/.git/worktrees/1")), tmp: Some(Path::new("/tmp/kebbie-501/wt1.app-a1b2c3")), hidden: &[], codex_roots: &[], trusted: None };
        let args = crate::agent::codex::start_args(None, &profile, &files, &crate::tasks::Session::New("x".to_string()));
        let codex = format!("/Users/ada/.local/bin/codex {}", args.join(" "));
        let table = |agent: &str| processes(&format!("  1     0 /sbin/launchd\n 40     1 /usr/bin/herdr server\n 50    40 {agent}\n 60    50 /bin/zsh -c kebbie push billing\n 70    60 /bin/kebbie push billing\n"));
        assert_eq!(caller_in(&table(&codex), 70), Caller::Task("billing@app".to_string()));
        assert_eq!(caller_in(&table("codex"), 70), Caller::Agent, "the user's own Codex runs no user-only command either");
        assert_eq!(caller_in(&table("node /opt/node_modules/@openai/codex/bin/codex.js --model gpt-5.5"), 70), Caller::Agent, "the npm install runs as node");
        assert_eq!(role_of("codex -c 'shell_environment_policy.set={KEBBIE_ADDRESS=\"billing@app\"}'"), Some(Caller::Agent), "the address alone, without kebbie's plugin, is no task");
    }

    #[test]
    fn the_process_table_keeps_arguments_with_spaces_and_skips_lines_it_cannot_read() {
        let table = processes("  1     0 /sbin/launchd\n 50     1 claude --settings /state/roles/a@b.settings.json --append-system-prompt-file x\nbad line here\n 60 50\n");
        assert_eq!(table.len(), 3, "{table:?}");
        assert_eq!(table[1], (50, 1, "claude --settings /state/roles/a@b.settings.json --append-system-prompt-file x".to_string()));
        assert_eq!(table[2], (60, 50, String::new()), "a process whose command is gone still links the chain");
    }

    #[test]
    fn the_strictest_role_in_the_chain_wins_however_the_claudes_nest() {
        let lead = "claude --settings /state/roles/lead.settings.json";
        let agent = "claude --settings /state/roles/x.settings.json";
        let task = "claude --settings /state/roles/billing@app.settings.json";
        let chain = |middle: &str, top: &str| processes(&format!("  1 0 launchd\n 10 1 {top}\n 20 10 {middle}\n 30 20 kebbie push billing\n"));
        assert_eq!(caller_in(&chain(lead, agent), 30), Caller::Agent, "a lead started by an agent is an agent");
        assert_eq!(caller_in(&chain(agent, lead), 30), Caller::Agent, "an agent started by the lead is an agent");
        assert_eq!(caller_in(&chain(lead, task), 30), Caller::Task("billing@app".to_string()));
        assert_eq!(caller_in(&chain(agent, task), 30), Caller::Task("billing@app".to_string()));
        assert_eq!(caller_in(&chain("/bin/zsh", lead), 30), Caller::Lead);
        assert_eq!(caller_in(&chain(task, lead), 30), Caller::Task("billing@app".to_string()), "a task under the lead's shell is still the task");
        assert_eq!(caller_in(&processes(" 30 29 kebbie push\n"), 30), Caller::Agent, "a parent missing from the table is ancestry kebbie cannot read");
        assert_eq!(caller_in(&processes(" 30 30 kebbie push\n"), 30), Caller::Agent);
    }

    #[test]
    fn a_kebbie_detached_from_the_claude_that_started_it_is_not_the_user() {
        let task = "claude --settings /state/roles/billing@app.settings.json";
        let orphaned = processes(&format!("  1 0 /sbin/launchd\n 50 1 {task}\n 70 1 /bin/kebbie approve billing\n"));
        assert_ne!(caller_in(&orphaned, 70), Caller::User, "with a task's Claude alive on the machine, a parentless kebbie must not pass as the user");
        let through_sh = processes(&format!("  1 0 /sbin/launchd\n 50 1 {task}\n 60 1 /bin/zsh -c kebbie approve billing\n 70 60 /bin/kebbie approve billing\n"));
        assert_eq!(caller_in(&through_sh, 70), Caller::Agent, "a detached shell running a command line is no terminal");
        let bundled = processes(&format!("  1 0 /sbin/launchd\n 50 1 {task}\n 60 1 /bin/zsh -lc kebbie\n 70 60 /bin/kebbie approve billing\n"));
        assert_eq!(caller_in(&bundled, 70), Caller::Agent, "-lc is still a command line");
        let lead = "claude --settings /state/roles/lead.settings.json";
        let alone = processes(&format!("  1 0 /sbin/launchd\n 50 1 {lead}\n 70 1 /bin/kebbie away on\n"));
        assert_eq!(caller_in(&alone, 70), Caller::Agent, "the lead alive is enough");
        assert_eq!(caller_in(&processes("  1 0 /sbin/launchd\n 70 1 /bin/kebbie away on\n"), 70), Caller::User, "with no kebbie Claude alive there is no agent to suspect");
        for host in ["-zsh", "/bin/zsh -l", "/bin/bash", "login -pf ada", "tmux: server", "/usr/sbin/sshd: ada@ttys001"] {
            let terminal = processes(&format!("  1 0 /sbin/launchd\n 50 1 {task}\n 40 1 /Applications/Ghostty.app/Contents/MacOS/ghostty\n 60 40 {host}\n 70 60 /bin/kebbie approve billing\n"));
            assert_eq!(caller_in(&terminal, 70), Caller::User, "the user's terminal under {host} stays the user while tasks run");
        }
        let board = processes(&format!("  1 0 /sbin/launchd\n 40 1 /usr/local/bin/herdr server\n 50 40 {task}\n 70 40 /plugin/target/release/kebbie board --overlay\n"));
        assert_eq!(caller_in(&board, 70), Caller::User, "the board herdr opens as a plugin pane is the user's");
    }

    #[test]
    fn the_leads_claude_that_herdr_resumed_without_its_settings_is_refused_with_the_way_back() {
        let table = |claude: &str| processes(&format!("  1     0 /sbin/launchd\n 40     1 /usr/bin/herdr server\n 50    40 {claude}\n 60    50 /bin/zsh -c kebbie approve billing\n 70    60 /bin/kebbie approve billing\n"));
        let restored = table("/Users/ada/.local/bin/claude --resume 1b2c3d4e");
        assert_eq!(caller_in(&restored, 70), Caller::Agent, "a Claude without the lead's settings never gets the lead's rights");
        assert!(plain_claude_in(&restored, 70), "herdr's restore starts the lead as a plain claude --resume");
        assert!(!plain_claude_in(&table("claude --settings /state/roles/lead.settings.json --resume 1b2c3d4e"), 70), "the lead kebbie started is the lead");
        assert!(!plain_claude_in(&table("claude -p --settings /state/roles/billing@app.review.settings.json"), 70), "a reviewer is no lead that lost its settings");
        assert!(!plain_claude_in(&table("codex resume 1b2c"), 70));
        let nested = processes("  1 0 launchd\n 50 1 claude --settings /state/roles/lead.settings.json\n 55 50 claude -p\n 70 55 kebbie approve billing\n");
        assert!(!plain_claude_in(&nested, 70), "an agent the lead started is not the lead");
        assert!(!plain_claude_in(&table("/bin/zsh -l"), 70), "no Claude above, nothing to restore");
        let refused = user_only_as(&caller_in(&restored, 70), "issue add").unwrap_err();
        let told = with_role_hint(refused.clone(), || true, || panic!("the lead's hint comes first"));
        assert!(told.starts_with(&refused) && told.contains("press L on the board and choose Resume this conversation"), "{told}");
        assert_eq!(with_role_hint(refused.clone(), || false, || false), refused, "outside the lead Space and any task's worktree an agent's refusal stays as it was");
        assert_eq!(with_role_hint("approve is the lead's check; the task billing@app cannot".to_string(), || panic!("only an agent's refusal looks"), || panic!("only an agent's refusal looks")), "approve is the lead's check; the task billing@app cannot");
    }

    #[test]
    fn claude_codes_background_service_above_a_session_leaves_its_role_to_the_sessions_own_claude() {
        let hosted = |session: &str, command: &str| processes(&format!("  1     0 /sbin/init\n 30     1 /home/ada/.local/bin/claude daemon run --socket /run/claude.sock\n 40    30 /home/ada/.local/bin/claude bg-pty-host --session 1b2c\n 50    40 {session}\n 60    50 /bin/bash -c {command}\n 70    60 /bin/kebbie {command}\n"));
        assert_eq!(caller_in(&hosted("claude --settings /state/roles/lead.settings.json --session-id 1b2c", "issue add"), 70), Caller::Lead);
        assert_eq!(caller_in(&hosted("claude --settings /state/roles/billing@app.settings.json", "report"), 70), Caller::Task("billing@app".to_string()));
        assert_eq!(caller_in(&hosted("claude --resume 1b2c", "issue add"), 70), Caller::Agent, "a hosted Claude without kebbie's settings is still an agent");
        assert!(plain_claude_in(&hosted("claude --resume 1b2c", "issue add"), 70), "a hosted lead that lost its settings still gets the way back");
        let npm = processes("  1 0 init\n 30 1 node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js daemon run\n 50 30 claude --settings /state/roles/lead.settings.json\n 70 50 kebbie issue add\n");
        assert_eq!(caller_in(&npm, 70), Caller::Lead, "the npm-installed service is the same host");
        assert_eq!(agent_above_in(&hosted("claude --settings /state/roles/lead.settings.json", "tell"), 70), Some(crate::agent::Agent::Claude));
        let started = processes("  1 0 init\n 30 1 claude -p do it\n 50 30 claude --settings /state/roles/lead.settings.json\n 70 50 kebbie issue add\n");
        assert_eq!(caller_in(&started, 70), Caller::Agent, "an agent that starts a Claude with the lead's settings is still an agent");
    }

    #[test]
    fn an_agents_refusal_names_the_process_above_the_sessions_own_claude_it_was_read_from() {
        let started = processes("  1 0 init\n 30 1 /opt/bin/claude bg-shell --session 1b2c\n 50 30 claude --settings /state/roles/lead.settings.json\n 60 50 /bin/bash -c kebbie issue add\n 70 60 kebbie issue add\n");
        assert_eq!(caller_in(&started, 70), Caller::Agent);
        assert_eq!(agent_above_role_in(&started, 70).as_deref(), Some("claude bg-shell"));
        assert_eq!(agent_above_role_in(&processes("  1 0 init\n 50 1 claude -p\n 70 50 kebbie issue add\n"), 70), None, "a plain agent has no role below the agent");
        assert_eq!(agent_above_role_in(&processes("  1 0 init\n 30 1 claude daemon run\n 50 30 claude --settings /state/roles/lead.settings.json\n 70 50 kebbie issue add\n"), 70), None, "Claude Code's own host is no agent");
        let refused = user_only_as(&Caller::Agent, "issue add").unwrap_err();
        let told = with_agent_above_hint(refused.clone(), || agent_above_role_in(&started, 70));
        assert!(told.starts_with(&refused) && told.contains("\"claude bg-shell\", a process without kebbie's role, runs above this session's own Claude"), "{told}");
        assert_eq!(with_agent_above_hint("approve is the lead's check; the task billing@app cannot".to_string(), || panic!("only an agent's refusal looks")), "approve is the lead's check; the task billing@app cannot");
        assert!(include_str!("main.rs").contains("permit::with_agent_above_hint(error, permit::agent_above_role)"), "every refusal kebbie prints gets the hint");
    }

    #[test]
    fn the_user_alone_passes_a_user_only_gate_and_the_refusal_names_who_tried() {
        assert_eq!(user_only_as(&Caller::User, "switching away mode"), Ok(()));
        let lead = user_only_as(&Caller::Lead, "switching away mode").unwrap_err();
        assert_eq!(lead, "switching away mode is the user's call, from the board or their own terminal; the lead cannot");
        assert!(user_only_as(&Caller::Task("billing@app".to_string()), "x").unwrap_err().contains("the task billing@app cannot"));
        assert!(user_only_as(&Caller::Agent, "x").unwrap_err().contains("an agent session (Claude or Codex) cannot"));
        assert_eq!(describe(&Caller::User), "the user");
    }

    #[test]
    fn the_permit_files_never_leave_their_folder_for_an_address_kebbie_made() {
        let state = std::env::temp_dir().join(format!("kebbie-permit-paths-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        set_task_in(&state, "billing@app", true).unwrap();
        set_repo_in(&state, "app", true).unwrap();
        assert!(state.join("push-permits/billing@app").is_file());
        assert!(state.join("push-permits/repos/app").is_file());
        assert_eq!(in_state(&state, "app", "repos"), None, "a task named like the repos folder is not the repo file");
        assert_eq!(in_state(&state, "search@app", "app"), Some(Permit::Repo));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn an_away_file_that_holds_no_time_is_not_away_mode() {
        let state = std::env::temp_dir().join(format!("kebbie-away-garbage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        fs::create_dir_all(&state).unwrap();
        fs::write(away_file(&state), "garbage").unwrap();
        assert_eq!(away_since_in(&state), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_sandboxed_process_never_passes_as_the_user_or_the_lead_whatever_its_chain_reads() {
        for chain in [Caller::User, Caller::Lead] {
            assert_eq!(confined_as(chain.clone(), || false), chain, "an unconfined process keeps what its chain reads");
        }
        assert_eq!(confined_as(Caller::User, || true), Caller::Sandboxed);
        assert_eq!(confined_as(Caller::Lead, || true), Caller::LeadSandboxed);
        let lead = user_only_as(&Caller::LeadSandboxed, "pushing").unwrap_err();
        assert!(lead.contains("the lead, whose shell runs in a Claude Code sandbox your own settings turn on") && lead.contains("sandbox.excludedCommands"), "the lead is told the cause and the fix: {lead}");
        let task = Caller::Task("billing@app".to_string());
        assert_eq!(confined_as(task.clone(), || panic!("a task needs no probe")), task, "a task stays the task, so its own commands still name it");
        assert_eq!(confined_as(Caller::Agent, || panic!("an agent needs no probe")), Caller::Agent);
        let refused = user_only_as(&confined_as(Caller::User, || true), "switching away mode").unwrap_err();
        assert_eq!(refused, "switching away mode is the user's call, from the board or their own terminal; a sandboxed process cannot");
        let tmux = processes("  1 0 /sbin/launchd\n 40 1 tmux new -d kebbie push billing\n 60 40 /bin/zsh\n 70 60 /bin/kebbie push billing\n");
        assert_eq!(caller_in(&tmux, 70), Caller::User, "a tmux server a task started reads as a terminal");
        assert_eq!(confined_as(caller_in(&tmux, 70), || true), Caller::Sandboxed, "so the capability decides");
        let source = include_str!("permit.rs");
        let body = &source[source.find("\npub fn caller() -> Caller {").unwrap()..];
        assert!(body[..body.find("\n}\n").unwrap()].contains("confined_as(found, crate::sandbox::confined)"), "every caller kebbie reads passes the capability probe");
    }
}

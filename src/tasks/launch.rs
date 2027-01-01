use std::time::Duration;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agent::{Agent, Started, TaskFiles};
use crate::config;
use crate::herdr;
use crate::lead::state_dir;
use crate::messages;
use crate::notice::{Notice, Tone};
use crate::peers;
use crate::profiles::{self, Profile};
use crate::repo::{branch_exists, default_branch, git, git_writing, main_checkout, name_of};
use crate::sh::Result;
use crate::typing::Unsent;
use super::{fetch, slug};
use super::pool::{Slot, claim_slot, slots};
use super::started::{read_start, start_entry, started_file};

// Tools put Unix sockets under TMPDIR, Chromium's SingletonSocket among them, and a socket path ends at 104 bytes on macOS, so a task's temp folder sits in a short per-user folder in /tmp, named for its worktree.
pub(crate) fn task_tmp(worktree: &Path) -> Result<PathBuf> {
    let git_dir = PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"])?);
    Ok(tmp_in(&slash_tmp(), uid(), &git_dir))
}

fn slash_tmp() -> PathBuf {
    Path::new("/tmp").canonicalize().unwrap_or_else(|_| PathBuf::from("/tmp"))
}

fn uid() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

// The private per-user folder that holds every task's temp folder.
pub(crate) fn task_tmp_root() -> PathBuf {
    slash_tmp().join(format!("kebbie-{}", uid()))
}

// A folder of kebbie's own for scratch work, in the same private per-user folder as the tasks' temp folders, emptied of anything left there before.
pub(crate) fn scratch_dir(name: &str) -> Result<PathBuf> {
    let dir = task_tmp_root().join(name);
    make_tmp(&dir)?;
    std::fs::remove_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    Ok(dir)
}

fn tmp_in(tmp: &Path, uid: u32, git_dir: &Path) -> PathBuf {
    let named = if git_dir.file_name().is_some_and(|name| name == ".git") { git_dir.parent().unwrap_or(git_dir) } else { git_dir };
    let name: String = named.file_name().map(|name| name.to_string_lossy().chars().filter(|char| char.is_ascii_alphanumeric() || ['.', '-', '_'].contains(char)).take(12).collect()).unwrap_or_default();
    let hash = &sha1_smol::Sha1::from(git_dir.to_string_lossy().as_bytes()).digest().to_string()[..6];
    tmp.join(format!("kebbie-{uid}")).join(format!("{name}-{hash}"))
}

// The per-user folder is made private, and one that is a link or another user's is refused, since every user can write in /tmp.
pub(crate) fn make_tmp(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let fail = |error: std::io::Error| format!("{}: {error}", dir.display());
    let root = dir.parent().ok_or_else(|| format!("{} has no parent", dir.display()))?;
    let _ = std::fs::DirBuilder::new().mode(0o700).create(root);
    let meta = std::fs::symlink_metadata(root).map_err(fail)?;
    // SAFETY: getuid cannot fail.
    if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } {
        return Err(format!("{} is not a folder of yours, so kebbie keeps a task's temp files out of it: remove it and start the task again", root.display()));
    }
    if meta.mode() & 0o077 != 0 {
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    }
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(fail)
}

// A sandboxed task's plan outlives a reboot and /tmp's cleaning in its worktree's own git dir, which its file tools and shell may write.
pub(crate) fn plan_dir(worktree: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"])?).join("kebbie-plan"))
}

pub(super) fn clear_tmp(worktree: &Path) {
    for dir in [task_tmp(worktree), plan_dir(worktree)].into_iter().flatten() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

pub(crate) enum Session {
    New(String),
    Resume(String),
}

pub(crate) fn new_session_id() -> Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut random| random.read_exact(&mut bytes)).map_err(|error| error.to_string())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

fn session_file(task: &str, repo: &Path) -> Result<PathBuf> {
    Ok(session_file_in(&crate::lead::state_location()?, &peers::address(task, &name_of(repo))))
}

// A task kebbie started and has not released; when kebbie cannot read its state, it takes the task as live.
pub(super) fn has_session(task: &str, repo: &Path) -> bool {
    session_file(task, repo).map_or(true, |file| file.exists())
}

fn session_file_in(state: &Path, address: &str) -> PathBuf {
    state.join("sessions").join(address)
}

pub(crate) const BYPASS: &str = "bypassPermissions";

pub fn bypasses(address: &str) -> bool {
    crate::lead::state_location().is_ok_and(|state| bypasses_in(&state, address))
}

fn bypasses_in(state: &Path, address: &str) -> bool {
    std::fs::read_to_string(session_file_in(state, address)).is_ok_and(|text| parse_record(&text).mode.as_deref() == Some(BYPASS))
}

// A task's record is removed when it closes, so every record left is an open task.
pub(crate) fn on_profile(sessions: &Path, profile: &str) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(sessions).into_iter().flatten().flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().ends_with(".prompt"))
        .filter(|entry| std::fs::read_to_string(entry.path()).is_ok_and(|text| parse_record(&text).profile.as_deref() == Some(profile)))
        .map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
    found.sort();
    found
}

pub fn profile_of(address: &str) -> Option<String> {
    let state = crate::lead::state_location().ok()?;
    std::fs::read_to_string(session_file_in(&state, address)).ok().and_then(|text| parse_record(&text).profile)
}

fn chosen_mode<'a>(given: Option<&'a str>, recorded: Option<&'a str>, configured: Option<&'a str>) -> Option<&'a str> {
    given.or(recorded).or(configured)
}

fn configured_mode(repo: &Path) -> Result<Option<String>> {
    Ok(config::resolve(Some(repo))?.settings.permission_mode.value)
}

// A task kebbie starts by itself has no one to pass --mode, so without a profile or config mode it takes the mode of the task started last in its repo, bypassPermissions never.
pub fn own_start_mode(repo: &Path) -> Result<Option<String>> {
    let (profile, _) = task_profile(repo, None, None)?;
    if profile.permission_mode.is_some() || configured_mode(repo)?.is_some() {
        return Ok(None);
    }
    Ok(latest_mode_in(&crate::lead::state_location()?, &name_of(repo)))
}

fn latest_mode_in(state: &Path, repo: &str) -> Option<String> {
    let suffix = format!("@{repo}");
    let records = std::fs::read_dir(state.join("sessions")).ok()?.flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(&suffix))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())));
    let (_, newest) = records.max_by_key(|(modified, _)| *modified)?;
    parse_record(&std::fs::read_to_string(newest).ok()?).mode.filter(|mode| mode != BYPASS)
}

// Claude Code's sandbox needs its helpers on the machine; Codex brings its own.
fn sandboxed(configured: bool, profile: &Profile, missing: impl FnOnce() -> Vec<String>) -> Result<bool> {
    let on = profile.sandbox.on(configured);
    if on && profile.agent == Agent::Claude {
        crate::sandbox::refusal(&missing())?;
    }
    Ok(on)
}

fn sandbox_said(on: bool, profile: &Profile) -> Option<String> {
    if !on {
        let kube = profile.sandbox.kubeconfig.as_deref().map_or("kubectl and helm run with your own cluster logins".to_string(), |kubeconfig| format!("kubectl and helm run with {kubeconfig}"));
        return Some(format!("{}; {kube}", crate::sandbox::OFF));
    }
    let outside = &profile.sandbox.excluded;
    let ssh = (!outside.is_empty()).then(|| format!("{} run outside the sandbox in this task: they reach other machines, and this one as you", outside.join(", ")));
    let kube = profile.sandbox.kubeconfig.as_deref().map(|kubeconfig| format!("kubectl and helm run outside the sandbox in this task with {kubeconfig} alone: what it may do in the cluster is what that login's RBAC allows"));
    match (ssh, kube) {
        (Some(ssh), Some(kube)) => Some(format!("{ssh}; {kube}")),
        (ssh, kube) => ssh.or(kube),
    }
}

// What the task at cwd's kubectl and helm may reach, for Codex's hook, whose command line carries no flag of the task's.
pub(crate) fn cluster_at(cwd: &Path) -> crate::kube_guard::Cluster {
    let none = crate::kube_guard::Cluster::None;
    let Some((repo, slot)) = task_at(cwd) else { return none };
    let task = slot.task.unwrap_or_default();
    let Ok(configured) = config::resolve(Some(&repo)).map(|loaded| loaded.settings.sandbox.value) else { return none };
    match task_profile(&repo, None, recorded_session(&task, &repo).profile.as_deref()) {
        Ok((profile, None)) => crate::kube_guard::Cluster::of(&profile.sandbox, profile.sandbox.on(configured)),
        _ => none,
    }
}

fn task_profile(repo: &Path, given: Option<&str>, recorded: Option<&str>) -> Result<(Profile, Option<String>)> {
    let configured = config::resolve(Some(repo))?.settings.profile.value;
    profiles::for_running_task(&profiles::dir(), given, recorded, configured.as_deref()).map_err(|error| if given.is_some() { format!("--profile: {error}") } else { error })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Record {
    pub session: Option<String>,
    pub mode: Option<String>,
    pub profile: Option<String>,
    pub agent: Option<String>,
    pub awaits_prompt: bool,
    pub rollout: Option<String>,
}

impl Record {
    fn agent(&self) -> Agent {
        self.agent.as_deref().and_then(|name| Agent::named(name).ok()).unwrap_or(Agent::Claude)
    }
}

// The task's session id, permission mode, profile and agent, so a restart resumes that conversation the same way; a file of two lines, id then mode, predates profiles and is a task on Claude, and no record leaves the profile to task.profile.
pub(crate) fn parse_record(text: &str) -> Record {
    if text.trim().is_empty() {
        return Record::default();
    }
    if let Ok(value) = serde_json::from_str::<Value>(text) && value.is_object() {
        let field = |key: &str| value[key].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
        return Record { session: field("session"), mode: field("mode"), profile: field("profile"), agent: field("agent"), awaits_prompt: value["awaits_prompt"] == true, rollout: field("rollout") };
    }
    let mut lines = text.lines().map(str::trim).map(|line| (!line.is_empty()).then(|| line.to_string()));
    Record { session: lines.next().flatten(), mode: lines.next().flatten(), profile: Some(profiles::TASK.to_string()), agent: Some(Agent::Claude.key().to_string()), awaits_prompt: false, rollout: None }
}

pub(crate) fn record_text(record: &Record) -> String {
    json!({ "session": record.session, "mode": record.mode, "profile": record.profile, "agent": record.agent, "awaits_prompt": record.awaits_prompt, "rollout": record.rollout }).to_string()
}

pub(crate) fn codex_restart_refusal(task: &str, repo: &Path) -> Option<String> {
    let configured = config::resolve(Some(repo)).ok().and_then(|config| config.settings.profile.value);
    profiles::codex_restart_refusal(&profiles::dir(), recorded_session(task, repo).profile.as_deref(), configured.as_deref())
}

pub(crate) fn recorded_session_id(task: &str, repo: &Path) -> Option<String> {
    recorded_session(task, repo).session
}

fn recorded_session(task: &str, repo: &Path) -> Record {
    parse_record(&session_file(task, repo).ok().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default())
}

pub(super) fn forget_session(task: &str, repo: &Path) {
    if let Ok(file) = session_file(task, repo) {
        forget_in(&file);
    }
}

fn forget_in(session: &Path) {
    let _ = std::fs::remove_file(prompt_file(session));
    let _ = std::fs::remove_file(typed_file(session));
    let _ = std::fs::remove_file(session);
}

fn prompt_file(session: &Path) -> PathBuf {
    let mut name = session.file_name().unwrap_or_default().to_os_string();
    name.push(".prompt");
    session.with_file_name(name)
}

fn store_prompt(file: &Path, prompt: Option<&str>) -> Result<()> {
    match prompt {
        Some(prompt) => crate::state::write(file, prompt),
        None => std::fs::remove_file(file).or_else(|error| if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error.to_string()) }),
    }
}

fn typed_file(session: &Path) -> PathBuf {
    let mut name = session.file_name().unwrap_or_default().to_os_string();
    name.push(".typed");
    session.with_file_name(name)
}

const TYPED_KEPT: usize = 10;

fn typed_in(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn remember_typed(session: &Path, prompt: &str) -> Result<()> {
    let file = typed_file(session);
    let mut typed = typed_in(&file);
    typed.retain(|earlier| earlier != prompt);
    typed.push(prompt.to_string());
    let drop = typed.len().saturating_sub(TYPED_KEPT);
    typed.drain(..drop);
    crate::state::write(&file, serde_json::to_string(&typed).map_err(|error| error.to_string())?)
}

pub(crate) fn kebbie_prompts(task: &str, repo: &Path) -> Vec<String> {
    session_file(task, repo).map(|session| kebbie_prompts_in(&session)).unwrap_or_default()
}

pub(crate) fn start_prompt(task: &str, repo: &Path) -> Option<String> {
    session_file(task, repo).ok().and_then(|session| stored_prompt(&prompt_file(&session)))
}

fn kebbie_prompts_in(session: &Path) -> Vec<String> {
    stored_prompt(&prompt_file(session)).into_iter().chain(typed_in(&typed_file(session))).collect()
}

fn stored_prompt(file: &Path) -> Option<String> {
    std::fs::read_to_string(file).ok().filter(|prompt| !prompt.trim().is_empty())
}

// A prompt given with the start always goes in; the stored first prompt goes to a new conversation, and to a resumed one that never heard a user turn, as when the first start's shell asked a question before Claude ran.
fn prompt_for(session: &Session, given: Option<&str>, stored: Option<String>, unheard: bool) -> Option<String> {
    if let Some(given) = given {
        return Some(given.to_string());
    }
    match session {
        Session::New(_) => stored,
        Session::Resume(_) if unheard => stored,
        Session::Resume(_) => None,
    }
}

// A slot is reused across tasks, so only a conversation written since this task's branch was created can be this task's.
pub(crate) fn latest_transcript(dir: &Path, since: std::time::SystemTime) -> Option<String> {
    std::fs::read_dir(dir).ok()?.flatten()
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "jsonl"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .filter(|(modified, path)| *modified >= since && crate::agent::claude::has_conversation(path))
        .max_by_key(|(modified, _)| *modified)
        .and_then(|(_, path)| path.file_stem().map(|stem| stem.to_string_lossy().to_string()))
}

fn branch_created(repo: &Path, task: &str) -> Option<std::time::SystemTime> {
    let times = git(repo, &["reflog", "show", "--format=%ct", &format!("refs/heads/{task}")]).ok()?;
    let seconds: u64 = times.lines().last()?.trim().parse().ok()?;
    Some(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
}

fn previous_session(agent: Agent, repo: &Path, slot: &Slot, task: &str, home: &Path, recorded: Option<String>) -> Option<String> {
    recorded.filter(|id| agent.session_transcript(home, Some(&slot.path), id).is_some())
        .or_else(|| agent.latest_session(home, &slot.path, branch_created(repo, task)?).filter(|id| !recorded_by_another(&peers::address(task, &name_of(repo)), id)))
}

// A conversation another task's record names is that task's, even one resumed in this worktree after this task's branch was made.
fn recorded_by_another(address: &str, id: &str) -> bool {
    crate::lead::state_location().is_ok_and(|state| recorded_by_another_in(&state, address, id))
}

fn recorded_by_another_in(state: &Path, address: &str, id: &str) -> bool {
    let records = std::fs::read_dir(state.join("sessions")).into_iter().flatten().flatten();
    records.filter(|entry| entry.file_name().to_str().is_some_and(|name| name != address && !name.ends_with(".prompt") && !name.ends_with(".typed")))
        .any(|entry| parse_record(&std::fs::read_to_string(entry.path()).unwrap_or_default()).session.as_deref() == Some(id))
}

// The task's own conversation, where the user's prompt and later word to it are. Finding a Codex rollout walks all of Codex's sessions, so the one of the recorded session is kept in the record.
pub fn transcript(repo: &Path, slot: &Slot) -> Option<(Agent, PathBuf)> {
    let task = slot.task.as_deref()?;
    let file = session_file(task, repo).ok()?;
    transcript_in(&file, repo, slot, task)
}

fn transcript_in(file: &Path, repo: &Path, slot: &Slot, task: &str) -> Option<(Agent, PathBuf)> {
    let record = parse_record(&std::fs::read_to_string(file).unwrap_or_default());
    let agent = record.agent();
    if let Some(kept) = record.rollout.as_deref().map(PathBuf::from).filter(|path| path.is_file()) {
        return Some((agent, kept));
    }
    let home = agent.home()?;
    if let Some(found) = record.session.as_deref().and_then(|id| agent.session_transcript(&home, Some(&slot.path), id)) {
        if agent == Agent::Codex {
            let _ = keep_rollout(file, record.session.as_deref().unwrap_or_default(), &found);
        }
        return Some((agent, found));
    }
    let id = agent.latest_session(&home, &slot.path, branch_created(repo, task)?).filter(|id| !recorded_by_another(&peers::address(task, &name_of(repo)), id))?;
    Some((agent, agent.session_transcript(&home, Some(&slot.path), &id)?))
}

fn keep_rollout(file: &Path, session: &str, rollout: &Path) -> Result<()> {
    let record = parse_record(&std::fs::read_to_string(file).map_err(|error| error.to_string())?);
    if record.session.as_deref() != Some(session) {
        return Ok(());
    }
    crate::state::write(file, record_text(&Record { rollout: Some(rollout.to_string_lossy().to_string()), ..record }))
}

// Codex picks its own session id, so its SessionStart hook writes it into the task's record; a task on Claude keeps the id kebbie gave it.
pub(crate) fn record_session(address: &str, session: &str) -> Result<()> {
    record_session_in(&crate::lead::state_location()?, address, session)
}

fn record_session_in(state: &Path, address: &str, session: &str) -> Result<()> {
    let file = session_file_in(state, address);
    let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
    let record = parse_record(&text);
    if record.agent() != Agent::Codex || (record.session.as_deref() == Some(session) && !record.awaits_prompt) {
        return Ok(());
    }
    let rollout = record.rollout.clone().filter(|_| record.session.as_deref() == Some(session));
    crate::state::write(&file, record_text(&Record { session: Some(session.to_string()), awaits_prompt: false, rollout, ..record }))
}

// A known session speaks for the task only when it is the one kebbie recorded for it; a closed task's session resumed in a reused worktree is not.
pub(crate) fn speaks_for_in(state: &Path, address: &str, session: Option<&str>) -> bool {
    session.is_none_or(|session| parse_record(&std::fs::read_to_string(session_file_in(state, address)).unwrap_or_default()).session.as_deref() == Some(session))
}

pub(crate) fn speaks_for(address: &str, session: Option<&str>) -> bool {
    crate::lead::state_location().is_ok_and(|state| speaks_for_in(&state, address, session))
}

// A /clear gives the task's Claude a new session id; only a session started with the task's own settings runs the hook that calls this.
pub(crate) fn follow_clear_in(state: &Path, address: &str, session: &str) -> Result<()> {
    let file = session_file_in(state, address);
    let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
    let record = parse_record(&text);
    if record.agent() != Agent::Claude || record.session.as_deref() == Some(session) {
        return Ok(());
    }
    crate::state::write(&file, record_text(&Record { session: Some(session.to_string()), ..record }))
}

// A Codex task kebbie starts again in place shows its start-up screens before its first turn, as a new one does.
pub(crate) fn mark_awaits_prompt(address: &str) -> Result<()> {
    mark_awaits_prompt_in(&crate::lead::state_location()?, address)
}

fn mark_awaits_prompt_in(state: &Path, address: &str) -> Result<()> {
    let file = session_file_in(state, address);
    let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
    let record = parse_record(&text);
    if record.agent() != Agent::Codex || record.awaits_prompt {
        return Ok(());
    }
    crate::state::write(&file, record_text(&Record { awaits_prompt: true, ..record }))
}

// Codex 0.163 runs its SessionStart hooks, kebbie's among them, only as the first turn of a start or a resume begins (core/src/session/turn.rs), so a Codex task whose record names no session yet, or that kebbie started again since the hook last ran, has taken no prompt since it started.
pub(crate) fn awaits_first_prompt(address: &str) -> bool {
    crate::lead::state_location().is_ok_and(|state| awaits_first_prompt_in(&state, address))
}

fn awaits_first_prompt_in(state: &Path, address: &str) -> bool {
    std::fs::read_to_string(session_file_in(state, address)).is_ok_and(|text| {
        let record = parse_record(&text);
        record.agent() == Agent::Codex && (record.session.is_none() || record.awaits_prompt)
    })
}

pub(crate) fn recorded_agent(state: &Path, address: &str) -> Agent {
    parse_record(&std::fs::read_to_string(session_file_in(state, address)).unwrap_or_default()).agent()
}

pub(super) fn open_space(repo: &Path, slot: &Slot, task: &str, focus: bool) -> Result<herdr::Space> {
    let space = herdr::open_worktree(repo, &slot.path, task, focus)?;
    herdr::rename_workspace(&space.workspace_id, task)?;
    Ok(space)
}

pub struct Start<'a> {
    pub prompt: Option<&'a str>,
    pub focus: bool,
    pub from: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub profile: Option<&'a str>,
    pub backlog: Option<&'a str>,
    pub note: bool,
    pub anyway: bool,
}

pub struct Begun {
    pub said: String,
    pub started: Started,
}

pub fn start(cwd: &Path, name: &str, options: &Start) -> Result<String> {
    let begun = begin(cwd, name, options).map(|begun| begun.said);
    if let (Err(error), Some(item)) = (&begun, options.backlog) {
        crate::hub::notices::item_start_failed(item, error);
    }
    begun
}

pub fn begin(cwd: &Path, name: &str, options: &Start) -> Result<Begun> {
    let Start { prompt, focus, from, mode, profile: given, note: with_note, backlog, anyway } = *options;
    mode.map(config::permission_mode).transpose().map_err(|error| format!("--mode: {error}"))?;
    let repo = main_checkout(cwd)?;
    let task = slug(name)?;
    super::after::queued_refusal(&state_dir()?, &peers::address(&task, &name_of(&repo)))?;
    let (setup_skill, setup_command, rules_skill) = skills(&repo)?;
    let vault = if with_note { crate::vault_cli::detect() } else { None };
    let running = slots(&repo)?.into_iter().find(|slot| slot.task.as_deref() == Some(task.as_str()));
    let recorded = running.as_ref().and_then(|_| recorded_session(&task, &repo).profile);
    let (profile, fell_back) = task_profile(&repo, given, recorded.as_deref())?;
    sandboxed(config::resolve(Some(&repo))?.settings.sandbox.value, &profile, crate::sandbox::missing_here)?;
    if profile.agent == Agent::Codex {
        crate::agent::codex::ready_to_start(crate::agent::codex::home().as_deref(), &peers::kebbie_command()?)?;
        if let Some(file) = crate::agent::codex::shadowed_in(&repo) {
            return Err(format!("{} offers a plugin under kebbie's own id, {}, so Codex would replace kebbie's plugin with it; start this task on Claude", file.display(), crate::agent::codex::PLUGIN_ID));
        }
    }
    let place = |slot: &Slot| Launch { repo: &repo, task: &task, mode, profile: &profile, setup_skill: &setup_skill, setup_command: setup_command.as_deref(), rules_skill: &rules_skill, worktree: slot.path.clone(), vault: vault.is_some(), note: None };
    let restarting = running.is_some();
    claimed_while(vault.as_ref(), backlog, &task, &name_of(&repo), anyway, restarting, || {
        if let Some(existing) = &running {
            return restart(&place(existing), existing, focus, prompt).map(|begun| match &fell_back {
                Some(why) => Begun { said: Notice::read(&begun.said, false).detail("careful", why).to_string(), ..begun },
                None => begun,
            });
        }
        fetch(&repo)?;
        let upstream = default_branch(&repo)?;
        let tracked = crate::repo::tracking(&upstream);
        let base = from.unwrap_or(&tracked);
        let slot = claim_slot(&repo, &upstream, &task, |slot| {
            clear_left_space(|| herdr::workspace_for(&slot.path).unwrap_or(None), herdr::close_workspace, || std::thread::sleep(LEFT_SPACE_PAUSE), LEFT_SPACE_LOOKS)?;
            let switch: &[&str] = if branch_exists(&repo, &task) { &["switch", "--quiet", &task] } else { &["switch", "--quiet", "-c", &task, base] };
            git_writing(&slot.path, switch).map(|_| ())
        })?;
        let address = peers::address(&task, &name_of(&repo));
        let state = state_dir()?;
        super::after::forget_unwaited_watch(&state, &address);
        crate::phase::record(&state, &address, "start", &crate::phase::Event::Started { prompted: prompt.is_some() });
        let begun = launch_new(&repo, &task, &slot, &address, place(&slot), vault.as_ref(), options);
        if begun.is_err() {
            crate::phase::record(&state, &address, "start", &crate::phase::Event::Started { prompted: false });
        }
        begun
    })
}

// A restart claims the note as a new start does, since a queued start that lost its pane gave its note back before kebbie started it again; only a new start that fails gives it back.
fn claimed_while(vault: Option<&crate::vault_cli::Cli>, backlog: Option<&str>, task: &str, repo: &str, anyway: bool, restarting: bool, go: impl FnOnce() -> Result<Begun>) -> Result<Begun> {
    let claimed = claim_backlog(vault, backlog, task, repo, anyway)?;
    let begun = go();
    if begun.is_err() && !restarting {
        give_back(vault, claimed.as_deref(), task);
    }
    begun
}

const LEFT_SPACE_PAUSE: Duration = Duration::from_millis(500);
const LEFT_SPACE_LOOKS: usize = 20;

// A free worktree can still carry the Space of the task that just let it go, whose done closes it last; a new task waits for it, then closes it, so it never takes that Space's panes or title.
pub(super) fn clear_left_space(mut find: impl FnMut() -> Option<String>, mut close: impl FnMut(&str) -> Result<()>, mut pause: impl FnMut(), looks: usize) -> Result<()> {
    for _ in 0..looks {
        let Some(_) = find() else { return Ok(()) };
        pause();
    }
    let Some(left) = find() else { return Ok(()) };
    close(&left).map_err(|error| format!("the Space a previous task left on this worktree did not close: {error}"))?;
    for _ in 0..looks {
        let Some(_) = find() else { return Ok(()) };
        pause();
    }
    Err(format!("the Space {left} a previous task left on this worktree is still open"))
}

// Any failure after the claim, from the fetch to the Claude launch, gives the note back to whoever starts it next.
fn give_back(vault: Option<&crate::vault_cli::Cli>, claimed: Option<&str>, task: &str) {
    if let (Some(cli), Some(note), Ok(state)) = (vault, claimed, state_dir()) {
        crate::task_note::release(cli, &state, note, task);
    }
}

// A vault note another machine works on refuses the start unless --anyway; Ok(Some(note)) is the note this start claimed, and a vault that does not answer lets it start unclaimed.
fn claim_backlog(vault: Option<&crate::vault_cli::Cli>, backlog: Option<&str>, task: &str, repo: &str, anyway: bool) -> Result<Option<String>> {
    let (Some(cli), Some(note)) = (vault.filter(|cli| cli.claims), backlog.filter(|item| crate::vault_cli::is_note(item))) else { return Ok(None) };
    match crate::task_note::claim(cli, note, task, repo, anyway) {
        Ok(None) => Ok(Some(note.to_string())),
        Ok(Some(held)) => Err(crate::task_note::refusal(note, &held, crate::backlog::today())),
        Err(error) => {
            if let Ok(state) = state_dir() {
                crate::vault_cli::warn_log(&state, &format!("{note}: not claimed ({error})"));
            }
            Ok(None)
        }
    }
}

// The new task's Space, Claude and prompt; when any of them fails, its prompt never reached Claude.
fn launch_new(repo: &Path, task: &str, slot: &Slot, address: &str, place: Launch, vault: Option<&crate::vault_cli::Cli>, options: &Start) -> Result<Begun> {
    let shell = sandboxed(config::resolve(Some(repo))?.settings.sandbox.value, place.profile, crate::sandbox::missing_here)?;
    let Start { prompt, focus, mode, backlog, .. } = *options;
    let profile = place.profile;
    let shared = vault.map(|_| state_dir().map(|state| crate::task_note::shared(&state, task, address))).transpose()?.flatten();
    let (note, vault_said) = match (vault, shared) {
        (_, Some(note)) => (Some(note.clone()), format!("{note}, shared with its other halves")),
        (Some(cli), None) => match crate::task_note::open(cli, task, &slot.path, backlog) {
            Ok(note) => {
                claim_opened(cli, &note, backlog, task, repo);
                seed_goal(cli, &note, prompt);
                (Some(note.clone()), note)
            }
            Err(error) => (None, format!("not opened ({error}); the task runs without one")),
        },
        (None, None) => (None, String::new()),
    };
    if note.is_some() {
        let entry = start_entry(note.as_deref(), backlog).unwrap_or_default();
        started_file(task, repo).and_then(|file| crate::state::write(&file, entry))?;
    }
    store_prompt(&prompt_file(&session_file(task, repo)?), prompt)?;
    let space = open_space(repo, slot, task, false)?;
    let agent_pane = agent_pane(&space, &slot.path, task, space.root_pane_id.clone(), &pane_env(profile.agent, &slot.path)?)?;
    name_agent_tab(&agent_pane, task);
    let configured = configured_mode(repo)?;
    let configured = profile.permission_mode.clone().or(configured);
    let (agent_name, started, _) = launch(&Launch { note: note.as_deref(), mode: chosen_mode(mode, None, configured.as_deref()), ..place }, &agent_pane, Session::New(new_session_id()?))?;
    let prompted = match &started {
        Ok(started) => send_prompt(profile.agent.name(), started, prompt, |text| crate::typing::prompt_into_empty(&agent_name, text, address), |text| messages::hold_prompt(address, text))
            .map_err(|error| unprompted(profile.agent.name(), "Started", task, &slot.path, &error)),
        Err(_) => Ok(Asks::default()),
    };
    if focus {
        herdr::focus_workspace(&space.workspace_id)?;
    }
    let started = started?;
    let trust_said = prompted?;
    if let Some(item) = backlog.filter(|_| note.is_none()) {
        started_file(task, repo).and_then(|file| crate::state::write(&file, item))?;
    }
    if let Some(item) = backlog {
        crate::hub::notices::item_started(address, item);
    }
    if let Err(error) = messages::announce(task, &name_of(repo)) {
        eprintln!("Could not tell {task}'s other halves it started: {error}");
    }
    let mut said = trust_said.on(Notice::new(Tone::Done, "Started")).detail("task", task).detail("folder", slot.path.display().to_string()).detail("note", vault_said);
    if let Some(sandbox) = sandbox_said(shell, profile) {
        said = said.detail("sandbox", sandbox);
    }
    Ok(Begun { said: said.to_string(), started })
}

// A note kebbie opened for the task is claimed as a backlog note is, so the other machine sees it worked on too.
fn claim_opened(cli: &crate::vault_cli::Cli, note: &str, backlog: Option<&str>, task: &str, repo: &Path) {
    if !cli.claims || backlog == Some(note) {
        return;
    }
    if let Err(error) = crate::task_note::claim(cli, note, task, &name_of(repo), false)
        && let Ok(state) = state_dir()
    {
        crate::vault_cli::warn_log(&state, &format!("{note}: not claimed ({error})"));
    }
}

// A vault that does not take the goal leaves the note as opened and the start goes on.
fn seed_goal(cli: &crate::vault_cli::Cli, note: &str, prompt: Option<&str>) {
    if !cli.can(crate::vault_cli::WRITE) {
        return;
    }
    if let Err(error) = crate::task_note::seed(cli, note, prompt, &crate::item_template::for_vault())
        && let Ok(state) = state_dir()
    {
        crate::vault_cli::warn_log(&state, &format!("{note}: its goal was not written from the start prompt ({error})"));
    }
}

struct Launch<'a> {
    repo: &'a Path,
    task: &'a str,
    mode: Option<&'a str>,
    profile: &'a Profile,
    setup_skill: &'a str,
    setup_command: Option<&'a str>,
    rules_skill: &'a str,
    worktree: PathBuf,
    vault: bool,
    note: Option<&'a str>,
}

fn skills(repo: &Path) -> Result<(String, Option<String>, String)> {
    let config::Settings { setup_skill, setup_command, rules_skill, .. } = config::resolve(Some(repo))?.settings;
    Ok((setup_skill.value, config::setup_command_in(setup_command.value, repo), rules_skill.value))
}

pub(crate) struct Prepared {
    pub settings: PathBuf,
    pub role: PathBuf,
    pub sandboxed: bool,
    pub git_dir: PathBuf,
    pub tmp: PathBuf,
    pub notice: Option<String>,
}

// Every agent kebbie starts or resumes for a task runs with these two files, written afresh: a session without them never reports.
// A resumed task's notice comes back in Prepared, for the start to hold once its prompt is in.
fn prepare(place: &Launch, resumed: bool) -> Result<Prepared> {
    let Launch { repo, task, profile, setup_skill, setup_command, rules_skill, ref worktree, vault, note, .. } = *place;
    crate::push_block::warn_if_off(crate::push_block::install(worktree, &state_dir()?)?);
    let address = peers::address(task, &name_of(repo));
    let note = note.filter(|_| vault);
    let tmp = task_tmp(worktree)?;
    make_tmp(&tmp)?;
    let shell = sandboxed(config::resolve(Some(repo))?.settings.sandbox.value, profile, crate::sandbox::missing_here)?;
    if shell {
        crate::state::private_dir(&plan_dir(worktree)?)?;
    }
    let git_dir = PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"])?);
    let mut dirs = crate::sandbox::TaskDirs::new(worktree, &git_dir, &tmp);
    crate::sandbox::mark(&state_dir()?, worktree, shell)?;
    if shell {
        let state = state_dir()?;
        crate::sandbox::record_half(&state, task, &dirs)?;
        dirs.halves = crate::sandbox::halves(&state, task, worktree);
    }
    let written = profile.agent.task_settings(&peers::kebbie_command()?, &address, Some(&dirs), profile, shell);
    let written = advised(written, profile);
    let settings = crate::lead::write_settings(&crate::lead::roles_dir()?, &address, &written)?;
    let added = profiles::role_section(profile)?;
    let (role, text) = peers::role_file(task, &peers::Place { agent: profile.agent, repo, worktree, setup_skill, setup_command, rules_skill, note, profile: &added, sandboxed: shell })?;
    let notice = crate::known::began_untold(&address, &text, resumed);
    Ok(Prepared { settings, role, sandboxed: shell, git_dir, tmp, notice })
}

fn advised(written: String, profile: &Profile) -> String {
    if profile.agent != Agent::Claude {
        return written;
    }
    crate::advisor::with_advisor(&written, crate::advisor::chosen(&profile.advisor).as_deref())
}

pub(crate) fn task_at(cwd: &Path) -> Option<(PathBuf, Slot)> {
    let repo = main_checkout(cwd).ok()?;
    let slot = slots(&repo).ok()?.into_iter().find(|slot| slot.task.is_some() && cwd.starts_with(&slot.path))?;
    Some((repo, slot))
}

// A running task's place as a start of it would have now: its recorded profile and mode, its skills and its note.
fn running_task<T>(cwd: &Path, session: &str, then: impl FnOnce(&Launch) -> Result<T>) -> Result<Option<T>> {
    let Some((repo, slot)) = task_at(cwd) else { return Ok(None) };
    let task = slot.task.clone().unwrap_or_default();
    if let Some(why) = not_the_tasks_session(&task, &repo, session) {
        return Err(why);
    }
    let (setup_skill, setup_command, rules_skill) = skills(&repo)?;
    let note = read_start(&task, &repo).and_then(|text| crate::task_note::note_in(&text));
    let vault = note.is_some() && crate::vault_cli::detect().is_some();
    let record = recorded_session(&task, &repo);
    let (profile, fell_back) = task_profile(&repo, None, record.profile.as_deref())?;
    if let Some(why) = fell_back {
        let address = peers::address(&task, &name_of(&repo));
        let said = format!("{address} restarts as the built-in task: {why}.");
        eprintln!("{said}");
        if let Err(error) = messages::to_lead_about(&address, messages::ToLead::TaskRestarted, &said) {
            eprintln!("Could not tell the lead: {error}");
        }
    }
    let configured = profile.permission_mode.clone().or(configured_mode(&repo)?);
    let mode = chosen_mode(None, record.mode.as_deref(), configured.as_deref());
    let place = Launch { repo: &repo, task: &task, mode, profile: &profile, setup_skill: &setup_skill, setup_command: setup_command.as_deref(), rules_skill: &rules_skill, worktree: slot.path.clone(), vault, note: note.as_deref() };
    then(&place).map(Some)
}

// A session resumed with a task's role takes the task's hooks and address, so only the session kebbie recorded for the task gets it.
pub(crate) fn not_the_tasks_session(task: &str, repo: &Path, session: &str) -> Option<String> {
    let recorded = recorded_session_id(task, repo);
    (recorded.as_deref() != Some(session)).then(|| format!("its conversation is not {}'s, whose worktree it runs in: {}", peers::address(task, &name_of(repo)), recorded.map_or_else(|| "that task has no conversation of its own".to_string(), |id| format!("that task's is {id}"))))
}

// A task's agent resumes with the arguments a start of the task has now, so its profile's model and effort, sandbox and plugin are kebbie's of today, never the flags its process happened to run with.
pub(crate) fn task_resume_args(cwd: &Path, session: &str, running: Agent) -> Result<Option<Vec<String>>> {
    running_task(cwd, session, |place| {
        let profile = profile_to_start(place.profile, place.task)?;
        runs_as(running, &profile)?;
        let prepared = prepared_told(place)?;
        let place = Launch { profile: &profile, worktree: place.worktree.clone(), ..*place };
        Ok(task_args(&place, &prepared, &codex_session(profile.agent), &codex_roots(profile.agent), &Session::Resume(session.to_string())))
    })
}

// A session resumes only as the agent it is, so a profile changed to the other agent since the start waits for kebbie start.
fn runs_as(running: Agent, profile: &Profile) -> Result<()> {
    if profile.agent == running {
        return Ok(());
    }
    Err(format!("its profile \"{}\" runs {} now, and a {} conversation does not resume in it; start the task again with kebbie start", profile.name, profile.agent.name(), running.name()))
}

fn prepared_told(place: &Launch) -> Result<Prepared> {
    let prepared = prepare(place, true)?;
    if let Some(notice) = &prepared.notice {
        crate::known::tell_resumed(&peers::address(place.task, &name_of(place.repo)), notice);
    }
    Ok(prepared)
}

fn profile_to_start(profile: &Profile, task: &str) -> Result<Profile> {
    let models = (profile.agent == Agent::Codex).then(crate::agent::codex::home).flatten().and_then(|home| crate::agent::codex::cached_models(&home));
    let (moved, gone) = start_profile(profile, models.as_deref());
    if let Some(said) = &gone {
        let _ = messages::log_for_user_in(&state_dir()?, said, crate::agent_check::KIND);
        let _ = messages::to_lead(messages::ToLead::Notice, &format!("{task}: {said}"));
    }
    Ok(moved)
}

fn codex_roots(agent: Agent) -> Vec<String> {
    if agent == Agent::Codex { crate::agent::codex::writable_roots_in(&crate::agent::codex_setup::read_config(crate::agent::codex::home().as_deref())) } else { Vec::new() }
}

fn task_args(place: &Launch, prepared: &Prepared, codex: &crate::agent::codex_setup::Session, codex_roots: &[String], session: &Session) -> Vec<String> {
    let address = peers::address(place.task, &name_of(place.repo));
    let trusted = (place.profile.agent == Agent::Codex).then(|| crate::agent::codex::trusted_repo(&crate::agent::codex_setup::read_config(crate::agent::codex::home().as_deref()), place.repo, crate::repo::is_own_checkout(place.repo))).flatten();
    let files = TaskFiles { address: &address, settings: &prepared.settings, role: &prepared.role, sandboxed: prepared.sandboxed, git_dir: Some(&prepared.git_dir), tmp: Some(&prepared.tmp), hidden: &codex.hidden, codex_roots, trusted: trusted.as_deref() };
    place.profile.agent.start_args(place.mode, place.profile, &files, session)
}

// The task's role as kebbie gives it now, written to its role file alone: the file, and the role without its peer list.
pub(crate) fn task_role_now(cwd: &Path) -> Result<Option<(PathBuf, String)>> {
    let Some((repo, slot)) = task_at(cwd) else { return Ok(None) };
    let task = slot.task.clone().unwrap_or_default();
    let (setup_skill, setup_command, rules_skill) = skills(&repo)?;
    let note = read_start(&task, &repo).and_then(|text| crate::task_note::note_in(&text)).filter(|_| crate::vault_cli::detect().is_some());
    let (profile, _) = task_profile(&repo, None, recorded_session(&task, &repo).profile.as_deref())?;
    let added = profiles::role_section(&profile)?;
    let sandboxed = profile.sandbox.on(config::resolve(Some(&repo))?.settings.sandbox.value);
    peers::role_file(&task, &peers::Place { agent: profile.agent, repo: &repo, worktree: &slot.path, setup_skill: &setup_skill, setup_command: setup_command.as_deref(), rules_skill: &rules_skill, note: note.as_deref(), profile: &added, sandboxed }).map(Some)
}

// Starts the task's agent in the pane with its role and settings; the outer error is setup, the inner one is the agent not starting.
fn launch(place: &Launch, pane: &str, session: Session) -> Result<(String, Result<Started>, Option<String>)> {
    let Launch { repo, task, mode, profile, .. } = *place;
    let moved = profile_to_start(profile, task)?;
    let profile = &moved;
    if profile.agent == Agent::Codex {
        crate::agent::codex::ready_to_start(crate::agent::codex::home().as_deref(), &peers::kebbie_command()?)?;
    }
    let prepared = prepare(place, matches!(session, Session::Resume(_)))?;
    if let Err(error) = messages::drop_held_prompts(&peers::address(task, &name_of(repo))) {
        eprintln!("Could not drop a prompt still held for {task} from an earlier start: {error}");
    }
    // herdr's agent names are global, so a task's half in another repo is named with its repo.
    let taken = herdr::agents()?.iter().any(|agent| agent["name"] == herdr::agent_name(task).as_str());
    let agent_name = herdr::agent_name(&if taken { format!("{task}_{}", slug(&name_of(repo))?) } else { task.to_string() });
    let agent = profile.agent;
    let agent_args = task_args(&Launch { profile, worktree: place.worktree.clone(), ..*place }, &prepared, &codex_session(agent), &codex_roots(agent), &session);
    let record = Record { session: started_session(agent, &session), mode: mode.map(str::to_string), profile: Some(profile.name.clone()), agent: Some(agent.key().to_string()), awaits_prompt: agent == Agent::Codex, rollout: None };
    let started = start_recorded(&session_file(task, repo)?, record, || agent.start(&agent_name, pane, &agent_args.iter().map(String::as_str).collect::<Vec<_>>(), agent.trusted_by_user(repo)))?;
    Ok((agent_name, started, prepared.notice))
}

// The record goes in before the agent runs, so a start cut off half way or never seen ready still leaves the task its own session; only a start that left no agent running puts back what was there.
fn start_recorded(file: &Path, record: Record, start: impl FnOnce() -> Result<Started>) -> Result<Result<Started>> {
    let earlier = std::fs::read_to_string(file).ok();
    crate::state::write(file, record_text(&record))?;
    let started = start();
    match (&started, earlier) {
        (Ok(Started::BypassDisabled), _) => crate::state::write(file, record_text(&Record { mode: None, ..record }))?,
        (Ok(_), _) => {}
        (Err(_), Some(earlier)) => crate::state::write(file, earlier)?,
        (Err(_), None) => std::fs::remove_file(file).map_err(|error| format!("{}: {error}", file.display()))?,
    }
    Ok(started)
}

fn codex_session(agent: Agent) -> crate::agent::codex_setup::Session {
    if agent != Agent::Codex {
        return crate::agent::codex_setup::Session::default();
    }
    let config = crate::agent::codex_setup::read_config(crate::agent::codex::home().as_deref());
    crate::agent::codex_setup::session(&crate::agent::claude::home().unwrap_or_default(), &config)
}

// A Claude resumed in a shell kebbie started earlier keeps that shell's environment, so the shell is told the task's temp folder first.
pub(crate) fn tmp_export(worktree: &Path) -> Result<String> {
    let tmp = task_tmp(worktree)?;
    make_tmp(&tmp)?;
    let set: Vec<String> = crate::agent::claude::tmp_env(&tmp).iter().map(|(name, value)| format!("{name}={}", crate::sh::quote(value))).collect();
    Ok(format!("export {}", set.join(" ")))
}

struct PaneEnv {
    secret: Vec<(String, String)>,
    plain: Vec<(String, String)>,
}

// A Claude Code that took its temp folder only from the settings' env can keep /tmp/claude-<uid>, which the sandbox denies, failing every shell call; its launch environment names the task's own.
fn pane_env(agent: Agent, worktree: &Path) -> Result<PaneEnv> {
    let mut plain = Vec::new();
    if agent == Agent::Claude {
        let tmp = task_tmp(worktree)?;
        make_tmp(&tmp)?;
        plain = crate::agent::claude::tmp_env(&tmp);
    }
    Ok(PaneEnv { secret: codex_session(agent).env, plain })
}

// Codex's vault keys go to its tab over herdr's socket, never on a command line; Claude's temp folder, no secret, on herdr's command line.
fn agent_pane(space: &herdr::Space, cwd: &Path, task: &str, root: Option<String>, env: &PaneEnv) -> Result<String> {
    let pane = match (&env.secret[..], &env.plain[..]) {
        ([], []) => {
            return match root {
                Some(pane) => Ok(pane),
                None => herdr::create_tab(&space.workspace_id, cwd, task),
            };
        }
        ([], plain) => herdr::create_tab_with_plain_env(&space.workspace_id, cwd, task, plain)?,
        (secret, plain) => herdr::create_tab_with_env(&space.workspace_id, cwd, task, &[secret, plain].concat())?,
    };
    if let Some(root) = root {
        let _ = herdr::close_pane(&root);
    }
    Ok(pane)
}

// A model the user's profile pins that Codex no longer lists starts on the model Codex's list names for it, else on Codex's default; the profile file stays as it is.
pub(crate) fn start_profile(profile: &Profile, models: Option<&[crate::agent::codex::CachedModel]>) -> (Profile, Option<String>) {
    use crate::agent::codex_setup::{Fate, fate};
    let pinned = profile.model.as_deref().filter(|_| profile.agent == Agent::Codex && profile.file.is_some());
    let (Some(model), Some(models)) = (pinned, models.filter(|models| !models.is_empty())) else { return (profile.clone(), None) };
    let Fate::Gone(to) = fate(models, model) else { return (profile.clone(), None) };
    let said = format!("{}: {model} is gone; started on {}; pick one with m on the Settings page", profile.name, to.as_deref().unwrap_or("Codex's default"));
    (Profile { model: to, ..profile.clone() }, Some(said))
}

// The session a started agent's record names: the one it resumed, whether its record or a scan of its conversations found it, and for a new Codex none until its SessionStart hook records the one Codex picked.
fn started_session(agent: Agent, session: &Session) -> Option<String> {
    match session {
        Session::New(_) if agent == Agent::Codex => None,
        Session::New(id) | Session::Resume(id) => Some(id.clone()),
    }
}

fn agent_in(workspace: &str) -> Result<Option<String>> {
    Ok(herdr::agents()?.iter().find(|agent| Agent::of(agent).is_some() && agent["workspace_id"].as_str() == Some(workspace)).map(|agent| agent["pane_id"].as_str().unwrap_or_default().to_string()))
}

// The task's tab carries the task's name; an earlier kebbie named it after the agent.
pub(super) fn name_agent_tab(pane: &str, task: &str) {
    herdr::name_tab_of(pane, task, &Agent::ALL.map(Agent::key));
}

// A task whose Space or Claude is gone gets them back: its last conversation resumed, or a new one given the task's first prompt again.
fn restart(place: &Launch, slot: &Slot, focus: bool, given: Option<&str>) -> Result<Begun> {
    let task = place.task;
    let open = herdr::workspace_for(&slot.path)?;
    if let Some(workspace) = &open
        && let Some(pane) = agent_in(workspace)?
    {
        name_agent_tab(&pane, task);
        if focus {
            herdr::focus_workspace(workspace)?;
        }
        return Ok(Begun { said: Notice::new(Tone::NotNow, "It is already running").detail("task", task).detail("folder", slot.path.display().to_string()).to_string(), started: Started::Ready });
    }
    let space = open_space(place.repo, slot, task, false)?;
    let root = space.root_pane_id.clone().filter(|_| open.is_none());
    let pane = agent_pane(&space, &slot.path, task, root, &pane_env(place.profile.agent, &slot.path)?)?;
    name_agent_tab(&pane, task);
    let Record { session: recorded, mode, .. } = recorded_session(task, place.repo);
    let agent = place.profile.agent;
    let previous = agent.home().and_then(|home| previous_session(agent, place.repo, slot, task, &home, recorded));
    let note = read_start(task, place.repo).and_then(|text| crate::task_note::note_in(&text));
    let configured = configured_mode(place.repo)?;
    let configured = place.profile.permission_mode.clone().or(configured);
    let place = Launch { mode: chosen_mode(place.mode, mode.as_deref(), configured.as_deref()), worktree: place.worktree.clone(), note: note.as_deref(), ..*place };
    let session = match previous {
        Some(id) => Session::Resume(id),
        None => Session::New(new_session_id()?),
    };
    let resumed = matches!(session, Session::Resume(_));
    let prompt_path = session_file(task, place.repo).ok().map(|file| prompt_file(&file));
    let stored = prompt_path.as_deref().and_then(stored_prompt);
    if let (Some(given), None, Some(path)) = (given, &stored, &prompt_path) {
        store_prompt(path, Some(given))?;
    }
    let unheard = match &session {
        Session::Resume(id) => agent.home().and_then(|home| agent.session_transcript(&home, Some(&slot.path), id)).is_none_or(|file| unheard_in(agent, &file)),
        Session::New(_) => true,
    };
    let prompt = prompt_for(&session, given, stored, unheard);
    if let (Some(prompt), Ok(file)) = (&prompt, session_file(task, place.repo)) {
        remember_typed(&file, prompt)?;
    }
    let (agent_name, started, notice) = launch(&place, &pane, session)?;
    let address = peers::address(task, &name_of(place.repo));
    let prompted = match &started {
        Ok(started) => send_prompt(agent.name(), started, prompt.as_deref(), |text| crate::typing::prompt_into_empty(&agent_name, text, &address), |text| messages::hold_prompt(&address, text))
            .map_err(|error| unprompted(agent.name(), "Restarted", task, &slot.path, &error)),
        Err(_) => Ok(Asks::default()),
    };
    if let Some(notice) = &notice {
        crate::known::tell_resumed(&address, notice);
    }
    if focus {
        herdr::focus_workspace(&space.workspace_id)?;
    }
    let started = started?;
    let trust_said = prompted?;
    if prompt.is_some() {
        crate::phase::record(&state_dir()?, &address, "restart", &crate::phase::Event::Started { prompted: true });
    }
    let held = started.asks().is_some();
    let how = match (resumed, prompt.is_some()) {
        (true, true) if !held => "It resumes its last conversation and has the prompt again.",
        (true, _) => "It resumes its last conversation.",
        (false, true) if !held => "No conversation of its own was found, so it starts a new one with the task's prompt.",
        (false, true) => "No conversation of its own was found, so it starts a new one.",
        (false, false) => "No conversation of its own was found, so it starts a new one; there was no prompt to send again.",
    };
    let said = trust_said.on(Notice::new(Tone::Done, format!("Restarted its {}", agent.name())).next(how)).detail("task", task).detail("folder", slot.path.display().to_string());
    Ok(Begun { said: said.to_string(), started })
}

// A conversation kebbie cannot read, as a rollout Codex compressed, may have heard its prompt, so it is not sent again.
fn unheard_in(agent: Agent, file: &Path) -> bool {
    !crate::agent::codex::compressed(file) && std::fs::read_to_string(file).ok().is_none_or(|text| agent.user_messages(&text).is_empty())
}

fn unprompted(name: &str, how: &str, task: &str, folder: &Path, error: &str) -> String {
    Notice::new(Tone::You, format!("{how}, but its prompt did not reach {name}")).you(format!("Paste the task's prompt into its {name}.")).detail("task", task).detail("folder", folder.display().to_string()).detail("error", error).to_string()
}

// What a start still asks of the user once Claude runs: an answer only they can give, and what kebbie does after it.
#[derive(Debug, Default, PartialEq)]
struct Asks {
    you: Option<String>,
    next: Option<String>,
    detail: Option<String>,
}

impl Asks {
    fn on(self, notice: Notice) -> Notice {
        let mut notice = match self.you {
            Some(you) => Notice { tone: Tone::You, ..notice }.you(you),
            None => notice,
        };
        if let Some(next) = self.next {
            notice = notice.next(next);
        }
        match self.detail {
            Some(detail) => notice.detail("mode", detail),
            None => notice,
        }
    }
}

// The prompt goes in as a paste: as an argument, herdr would have to quote it for the shell; type_now says why it typed nothing when the input box is not empty or a start-up question stands in front of it.
fn send_prompt(name: &str, started: &Started, prompt: Option<&str>, type_now: impl FnOnce(&str) -> Result<Option<Unsent>>, hold: impl FnOnce(&str) -> Result<()>) -> Result<Asks> {
    let found;
    let started = match started {
        Started::Ready | Started::BypassDisabled => match prompt.map(type_now).transpose()?.flatten() {
            Some(Unsent::Asks(asked)) => {
                found = asked;
                &found
            }
            Some(Unsent::Unsubmitted) => return Ok(Asks { you: Some(format!("Send the task's prompt: kebbie typed it into {name}'s input box, but {name} did not take it after Enter was pressed four times. ⏎ on its row on the board sends it, or press Enter in its Space.")), ..Asks::default() }),
            Some(Unsent::Busy(busy)) => {
                let prompt = prompt.unwrap_or_default();
                return Ok(match hold(prompt) {
                    Ok(()) => Asks { next: Some(format!("{name}'s input box {busy}, so kebbie holds the task's prompt and types it in once the box is empty, while the keeper or an open board runs.")), ..Asks::default() },
                    Err(error) => Asks { you: Some(format!("Paste the task's prompt into its {name}: its input box {busy}, and kebbie could not keep the prompt ({error}).")), ..Asks::default() },
                });
            }
            None => {
                let disabled = "Claude's managed settings disable bypass permissions mode (permissions.disableBypassPermissionsMode), so it runs with permission prompts";
                return Ok(Asks { detail: (*started == Started::BypassDisabled).then(|| disabled.to_string()), ..Asks::default() });
            }
        },
        asked => asked,
    };
    let Some(asks) = question(name, started) else { return Ok(Asks::default()) };
    Ok(match prompt {
        None => Asks { you: Some(asks), ..Asks::default() },
        Some(prompt) => match hold(prompt) {
            Ok(()) => Asks { you: Some(asks), next: Some("Once you answer, kebbie types the task's prompt in while the keeper or an open board runs.".to_string()), detail: None },
            Err(error) => Asks { you: Some(format!("{asks} Then paste the task's prompt there yourself: kebbie could not keep it ({error}).")), ..Asks::default() },
        },
    })
}

fn question(name: &str, started: &Started) -> Option<String> {
    let asks = match started {
        Started::AwaitsTrust => "whether you trust the repo's folder.",
        Started::AwaitsBypass => "whether to accept bypass permissions mode.",
        Started::AwaitsHooks => "whether to trust the hooks it found new or changed.",
        Started::AwaitsSignIn => "how you sign in, on its welcome screen.",
        Started::AwaitsModel => "which model to use, after its notice of a new one.",
        Started::AwaitsUpdate => "whether to update it first, on its update screen.",
        Started::Unsettled(why) => return Some(format!("Look at {name} in its Space and answer what it waits for: kebbie does not recognise its screen ({why}).")),
        Started::Ready | Started::BypassDisabled => return None,
    };
    Some(format!("Answer {name}'s question in its Space: {asks}"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use std::path::{Path, PathBuf};

    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_new_task_waits_for_the_space_a_previous_task_left_on_its_worktree_and_closes_one_that_stays() {
        let run = |open_for: usize, closes: bool| {
            let (looked, closed) = (std::cell::Cell::new(0), std::cell::RefCell::new(Vec::new()));
            let find = || {
                looked.set(looked.get() + 1);
                (looked.get() <= open_for && closed.borrow().is_empty()).then(|| "w9".to_string())
            };
            let result = clear_left_space(find, |id| { if closes { closed.borrow_mut().push(id.to_string()); } Ok(()) }, || {}, 5);
            (result, closed.into_inner())
        };
        assert_eq!(run(0, true), (Ok(()), Vec::new()), "a worktree without a Space is taken at once");
        assert_eq!(run(3, true), (Ok(()), Vec::new()), "a Space that its done closes is waited for, never closed twice");
        assert_eq!(run(usize::MAX, true), (Ok(()), vec!["w9".to_string()]), "a Space that outlives the wait is closed");
        let (refused, _) = run(usize::MAX, false);
        assert!(refused.unwrap_err().contains("still open"), "a Space that will not close refuses the start");
    }

    #[test]
    fn a_tasks_temp_folder_leaves_chromiums_singleton_socket_under_100_characters_on_macos_and_linux() {
        let deep = Path::new("/Users/ada-lovelace-of-the-analytical-engine/projects/client-work/billing-platform/.git/worktrees/wt12.billing-platform-refunds");
        for tmp in ["/private/tmp", "/tmp"] {
            let dir = tmp_in(Path::new(tmp), u32::MAX, deep);
            let socket = dir.join("org.chromium.Chromium.XXXXXX/SingletonSocket");
            assert!(socket.as_os_str().len() < 100, "{} is {} characters", socket.display(), socket.as_os_str().len());
            assert!(dir.starts_with(format!("{tmp}/kebbie-{}", u32::MAX)), "{}", dir.display());
        }
        let main = tmp_in(Path::new("/tmp"), 501, Path::new("/src/app/.git"));
        assert!(main.file_name().unwrap().to_string_lossy().starts_with("app-"), "a main checkout is named for its folder: {}", main.display());
        assert_ne!(tmp_in(Path::new("/tmp"), 501, Path::new("/a/app/.git/worktrees/wt1.app")), tmp_in(Path::new("/tmp"), 501, Path::new("/b/app/.git/worktrees/wt1.app")), "two repos' slots of one name get their own");
    }

    #[test]
    fn a_tasks_temp_folder_is_private_and_never_in_a_folder_someone_else_made() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::sh::test_dir("task-tmp");
        let dir = base.join("kebbie-501").join("wt1.app-abcdef");
        make_tmp(&dir).unwrap();
        for made in [&dir, &base.join("kebbie-501")] {
            assert_eq!(std::fs::metadata(made).unwrap().permissions().mode() & 0o777, 0o700, "{}", made.display());
        }
        std::fs::set_permissions(base.join("kebbie-501"), std::fs::Permissions::from_mode(0o777)).unwrap();
        make_tmp(&dir).unwrap();
        assert_eq!(std::fs::metadata(base.join("kebbie-501")).unwrap().permissions().mode() & 0o777, 0o700, "opened up, it is closed again");
        std::os::unix::fs::symlink(base.join("kebbie-501"), base.join("linked")).unwrap();
        assert!(make_tmp(&base.join("linked/x")).unwrap_err().contains("is not a folder of yours"), "a link someone planted is refused");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_start_from_a_vault_note_claims_it_for_this_machine_and_refuses_another_machines_without_anyway() {
        let fake = crate::vault_cli::fake::Fake::new("start-claim");
        let cli = fake.claiming();
        fake.answer("task-claim", r#"{"path":"Projects/web-search.md","claimed":true,"claim":{"machine":"mac","task":"search","repo":"web","since":"2026-10-23T09:00:00Z"},"replaced":null}"#);
        assert_eq!(claim_backlog(Some(&cli), Some("Projects/web-search.md"), "search", "web", false), Ok(Some("Projects/web-search.md".to_string())));
        fake.answer("task-claim", r#"{"path":"Projects/web-search.md","claimed":false,"claim":{"machine":"devbox","task":"filters","repo":"web","since":"2026-10-20T08:00:00Z"}}"#);
        let refused = claim_backlog(Some(&cli), Some("Projects/web-search.md"), "search", "web", false).unwrap_err();
        assert!(refused.contains("Not started: devbox works on it") && refused.contains("working on devbox · filters") && refused.contains("--anyway"), "{refused}");
        fake.answer("task-claim", r#"{"path":"Projects/web-search.md","claimed":true,"claim":{"machine":"mac","task":"search","repo":"web","since":"2026-10-23T09:00:00Z"},"replaced":{"machine":"devbox","task":"filters","since":"2026-10-20T08:00:00Z"}}"#);
        assert_eq!(claim_backlog(Some(&cli), Some("Projects/web-search.md"), "search", "web", true), Ok(Some("Projects/web-search.md".to_string())), "--anyway takes it over");
        assert_eq!(fake.calls(), [
            "task claim Projects/web-search.md --machine mac --task search --repo web",
            "task claim Projects/web-search.md --machine mac --task search --repo web",
            "task claim Projects/web-search.md --machine mac --task search --repo web --force",
        ]);
        fake.fail("task-claim", "S3 unreachable");
        assert_eq!(claim_backlog(Some(&cli), Some("Projects/web-search.md"), "search", "web", false), Ok(None), "a vault that does not answer never stops a start");
        let asked = fake.calls().len();
        assert_eq!(claim_backlog(Some(&cli), Some("local:Fix login"), "search", "web", false), Ok(None));
        assert_eq!(claim_backlog(Some(&fake.cli), Some("Projects/web-search.md"), "search", "web", false), Ok(None), "an older vault plugin claims nothing");
        assert_eq!(claim_backlog(None, Some("Projects/web-search.md"), "search", "web", false), Ok(None));
        assert_eq!(fake.calls().len(), asked, "a local item, a vault without claims and no vault ask nothing");
    }

    #[test]
    fn a_note_kebbie_opens_for_a_task_is_claimed_too_but_a_claimed_backlog_note_only_once() {
        let fake = crate::vault_cli::fake::Fake::new("open-claim");
        fake.answer("task-claim", r#"{"path":"Projects/web-search.md","claimed":true,"claim":{"machine":"m","task":"search","since":"2026-10-23T09:00:00Z"}}"#);
        claim_opened(&fake.claiming(), "Projects/web-search.md", None, "search", Path::new("/src/web"));
        claim_opened(&fake.claiming(), "Projects/web-search.md", Some("Projects/web-search.md"), "search", Path::new("/src/web"));
        claim_opened(&fake.cli, "Projects/web-search.md", None, "search", Path::new("/src/web"));
        assert_eq!(fake.calls(), ["task claim Projects/web-search.md --machine mac --task search --repo web"]);
        let source = include_str!("launch.rs");
        let begin = &source[source.find("\npub fn begin(").unwrap()..];
        let begin = &begin[..begin.find("\n}\n").unwrap()];
        assert!(begin.find("claimed_while(").unwrap() < begin.find("claim_slot(").unwrap(), "a refused start claims no worktree");
        let inner = &begin[begin.find("claimed_while(").unwrap()..];
        assert!(["restart(", "fetch(", "default_branch(", "claim_slot(", "git_writing(", "launch_new("].iter().all(|step| inner.contains(step)), "a restart and every step that can fail after the claim run inside claimed_while");
    }

    #[test]
    fn a_start_that_fails_gives_its_note_back_and_the_restart_after_it_claims_the_note_again() {
        let fake = crate::vault_cli::fake::Fake::new("give-back");
        let note = Some("Projects/web-search.md");
        fake.answer("task-claim", r#"{"path":"Projects/web-search.md","claimed":true,"claim":{"machine":"mac","task":"search","repo":"web","since":"2026-10-23T09:00:00Z"}}"#);
        fake.answer("task-release", r#"{"path":"Projects/web-search.md","released":true,"claim":null}"#);
        let lost = claimed_while(Some(&fake.claiming()), note, "search", "web", false, false, || Err("herdr pane process-info refused: pane not found (pane_not_found)".to_string()));
        assert!(lost.is_err());
        let again = claimed_while(Some(&fake.claiming()), note, "search", "web", false, true, || Ok(Begun { said: String::new(), started: Started::Ready }));
        assert!(again.is_ok());
        let failed_restart = claimed_while(Some(&fake.claiming()), note, "search", "web", false, true, || Err("no Space".to_string()));
        assert!(failed_restart.is_err());
        assert_eq!(fake.calls(), [
            "task claim Projects/web-search.md --machine mac --task search --repo web",
            "task release Projects/web-search.md --machine mac",
            "task claim Projects/web-search.md --machine mac --task search --repo web",
            "task claim Projects/web-search.md --machine mac --task search --repo web",
        ], "the new start that failed gives the note back, the restart claims it again, and a failed restart keeps it with the task that holds the worktree");
        give_back(Some(&fake.claiming()), None, "search");
        assert_eq!(fake.calls().len(), 4, "nothing claimed, nothing given back");
    }
    use crate::agent::claude::{settings, start_args, transcripts_dir};
    use crate::tasks::test_support::*;
    use crate::peers;

    fn claude_args(mode: Option<&str>, settings: &Path, role: &Path, session: &Session) -> Vec<String> {
        start_args(mode, &profiles::built_in(profiles::TASK).unwrap(), settings, role, session)
    }

    #[test]
    fn a_codex_profile_whose_model_is_gone_starts_on_the_one_codex_names_and_its_file_stays() {
        let home = crate::sh::test_dir("launch-vanished-model");
        std::fs::write(home.join("models_cache.json"), crate::agent::codex::CACHE_FIXTURE).unwrap();
        let file = home.join("coder.toml");
        std::fs::write(&file, "agent = \"codex\"\nmodel = \"gpt-5.1-codex-max\"\n").unwrap();
        let models = crate::agent::codex::cached_models(&home).unwrap();
        let coder = Profile { name: "coder".to_string(), agent: Agent::Codex, model: Some("gpt-5.1-codex-max".to_string()), file: Some(file.clone()), ..profiles::built_in(profiles::TASK).unwrap() };
        let (started, said) = start_profile(&coder, Some(&models));
        assert_eq!(started.model.as_deref(), Some("gpt-6-astra"), "the hidden model's upgrade");
        assert_eq!(said.as_deref(), Some("coder: gpt-5.1-codex-max is gone; started on gpt-6-astra; pick one with m on the Settings page"));
        let args = crate::agent::codex::start_args(None, &started, &TaskFiles { address: "billing@app", settings: Path::new("/unused"), role: Path::new("/unused"), sandboxed: true, git_dir: None, tmp: None, hidden: &[], codex_roots: &[], trusted: None }, &Session::New("x".to_string()));
        assert!(args.windows(2).any(|pair| pair == ["--model", "gpt-6-astra"]), "{args:?}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "agent = \"codex\"\nmodel = \"gpt-5.1-codex-max\"\n", "the profile is never rewritten");
        let unknown = Profile { model: Some("gpt-4.1".to_string()), ..coder.clone() };
        assert_eq!(start_profile(&unknown, Some(&models)).0.model.as_deref(), Some("gpt-6.1-sol"), "no upgrade named: Codex's default");
        let listed = Profile { model: Some("gpt-6-astra".to_string()), ..coder.clone() };
        assert_eq!(start_profile(&listed, Some(&models)), (listed.clone(), None));
        let own = Profile { file: None, ..coder.clone() };
        assert_eq!(start_profile(&own, Some(&models)).1, None, "kebbie's own profiles follow the agent's default");
        assert_eq!(start_profile(&coder, None).1, None, "no list, no verdict");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_restarted_task_resumes_with_the_args_a_start_of_it_has_now() {
        let coder = Profile { name: "coder".to_string(), agent: Agent::Codex, model: Some("gpt-6.1-sol".to_string()), effort: Some("high".to_string()), ..profiles::built_in(profiles::TASK).unwrap() };
        let place = |profile| Launch { repo: Path::new("/src/app"), task: "hub-leave-message", mode: None, profile, setup_skill: "", setup_command: None, rules_skill: "", worktree: PathBuf::from("/src/wt1.app"), vault: false, note: None };
        let prepared = Prepared { settings: PathBuf::from("/s/roles/hub-leave-message@app.settings.json"), role: PathBuf::from("/s/roles/hub-leave-message@app.md"), sandboxed: true, git_dir: PathBuf::from("/src/app/.git/worktrees/wt1.app"), tmp: PathBuf::from("/tmp/kebbie-501/wt1.app-a1b2c3"), notice: None };
        let codex = crate::agent::codex_setup::Session::default();
        let fresh = task_args(&place(&coder), &prepared, &codex, &[], &Session::New("x".to_string()));
        let resumed = task_args(&place(&coder), &prepared, &codex, &[], &Session::Resume("019b3136".to_string()));
        assert_eq!(resumed, [&["resume".to_string()][..], &fresh, &["019b3136".to_string()]].concat(), "a restart runs the start's arguments, with resume and the session id");
        assert!(resumed.windows(2).any(|pair| pair == ["--ask-for-approval", "on-request"]) && resumed.iter().any(|arg| arg == "default_permissions=\"kebbie-task\"") && resumed.iter().any(|arg| arg.starts_with("permissions.kebbie-task=")), "{resumed:?}");
        let changed = Profile { model: Some("gpt-6.2".to_string()), ..coder.clone() };
        let resumed = task_args(&place(&changed), &prepared, &codex, &[], &Session::Resume("019b3136".to_string()));
        assert!(resumed.windows(2).any(|pair| pair == ["--model", "gpt-6.2"]) && !resumed.iter().any(|arg| arg == "gpt-6.1-sol"), "a profile changed since the start is the one the restart runs: {resumed:?}");
        let designer = Profile { name: "designer".to_string(), model: Some("opus".to_string()), effort: Some("max".to_string()), ..profiles::built_in(profiles::TASK).unwrap() };
        let fresh = task_args(&place(&designer), &prepared, &codex, &[], &Session::New("x".to_string()));
        let resumed = task_args(&place(&designer), &prepared, &codex, &[], &Session::Resume("1b2c".to_string()));
        assert_eq!(resumed, [&fresh[..fresh.len() - 2], &["--resume".to_string(), "1b2c".to_string()]].concat(), "a restarted Claude task runs the start's arguments, resuming its session");
        assert!(resumed.windows(2).any(|pair| pair == ["--model", "opus"]) && resumed.windows(2).any(|pair| pair == ["--effort", "max"]) && resumed.windows(2).any(|pair| pair == ["--append-system-prompt-file", "/s/roles/hub-leave-message@app.md"]), "its profile's model and effort come back with its role: {resumed:?}");
        let source = include_str!("launch.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub(crate) fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("launch").contains("task_args(") && body("task_resume_args").contains("task_args(") && body("task_resume_args").contains("prepared_told(place)") && body("task_resume_args").contains("profile_to_start("), "a restart and a start build a task's arguments the same way");
        assert!(body("task_resume_args").find("runs_as(running, &profile)?").unwrap() < body("task_resume_args").find("prepared_told(place)").unwrap(), "the agent is checked before anything is written");
        assert_eq!(runs_as(Agent::Claude, &designer), Ok(()));
        assert!(runs_as(Agent::Claude, &coder).unwrap_err().contains("runs Codex now, and a Claude conversation does not resume in it"), "a Claude session is never started with a Codex profile's arguments");
    }

    #[test]
    fn a_tasks_edits_wait_for_no_note_and_every_task_records_its_test_runs() {
        let written: Value = serde_json::from_str(&settings("/bin/kebbie", "billing@app", None, None)).unwrap();
        assert_eq!(written["hooks"]["PreToolUse"].as_array().map(Vec::len), Some(1), "only the push guard runs before a tool, with the vault or without");
        assert!(!written.to_string().contains("hook gate"));
        for event in ["PostToolUse", "PostToolUseFailure"] {
            assert_eq!(written["hooks"][event][0]["matcher"], "Bash");
            assert_eq!(written["hooks"][event][0]["hooks"][0]["command"], "'/bin/kebbie' hook evidence 'billing@app'", "every task records its test runs, passed and failed");
        }
    }

    #[test]
    fn a_prompt_is_typed_at_once_into_a_ready_claude_and_held_while_the_user_owes_the_trust_answer() {
        let sent = |started: Started, prompt: Option<&str>, keeps: bool| {
            let (typed, held) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
            let said = send_prompt("Claude", &started, prompt, |text| { typed.borrow_mut().push(text.to_string()); Ok(None) }, |text| { held.borrow_mut().push(text.to_string()); if keeps { Ok(()) } else { Err("Another kebbie is holding the message log; try again".to_string()) } });
            (said, typed.into_inner(), held.into_inner())
        };
        assert_eq!(sent(Started::Ready, Some("Fix the flaky test"), true), (Ok(Asks::default()), vec!["Fix the flaky test".to_string()], Vec::new()));
        let (said, typed, held) = sent(Started::AwaitsTrust, Some("Fix the flaky test"), true);
        assert_eq!((typed, held), (Vec::new(), vec!["Fix the flaky test".to_string()]));
        assert!(said.unwrap().next.unwrap().contains("kebbie types the task's prompt in while the keeper or an open board runs"));
        let (said, _, _) = sent(Started::AwaitsTrust, Some("Fix the flaky test"), false);
        assert!(said.unwrap().you.unwrap().contains("paste the task's prompt there yourself"), "a prompt kebbie could not keep is the user's to paste, and the start still stands");
        assert_eq!(sent(Started::AwaitsTrust, None, true).0.unwrap().you.as_deref(), Some("Answer Claude's question in its Space: whether you trust the repo's folder."));
        let held = std::cell::RefCell::new(Vec::new());
        let busy = send_prompt("Codex", &Started::Ready, Some("Fix the flaky test"), |_| Ok(Some(Unsent::Busy("already holds \"check the deploy\"".to_string()))), |text| { held.borrow_mut().push(text.to_string()); Ok(()) }).unwrap();
        assert_eq!(held.into_inner(), ["Fix the flaky test"], "a composer that holds text gets the prompt once it is empty, never glued onto it");
        assert_eq!(busy.next.as_deref(), Some("Codex's input box already holds \"check the deploy\", so kebbie holds the task's prompt and types it in once the box is empty, while the keeper or an open board runs."));
        let unsent = send_prompt("Claude", &Started::Ready, Some("Fix the flaky test"), |_| Ok(Some(Unsent::Unsubmitted)), |_| panic!("a prompt typed into the box is not held as well")).unwrap();
        assert!(unsent.you.as_deref().is_some_and(|you| you.starts_with("Send the task's prompt: kebbie typed it into Claude's input box") && you.contains("⏎ on its row")), "a start whose Enter never landed asks the user, never reads as begun: {unsent:?}");
        let held = std::cell::RefCell::new(Vec::new());
        let trust = send_prompt("Codex", &Started::Ready, Some("Fix the flaky test"), |_| Ok(Some(Unsent::Asks(Started::AwaitsTrust))), |text| { held.borrow_mut().push(text.to_string()); Ok(()) }).unwrap();
        assert_eq!(held.into_inner(), ["Fix the flaky test"]);
        assert_eq!(trust.you.as_deref(), Some("Answer Codex's question in its Space: whether you trust the repo's folder."), "a trust screen drawn after herdr called Codex ready is the user's question, never composer text");
        assert_eq!(trust.next.as_deref(), Some("Once you answer, kebbie types the task's prompt in while the keeper or an open board runs."));
        let held = std::cell::RefCell::new(Vec::new());
        let unsettled = send_prompt("Claude", &Started::Unsettled("Claude in pane w1-2 never became ready".to_string()), Some("Fix the flaky test"), |_| panic!("nothing is typed into a screen kebbie does not know"), |text| { held.borrow_mut().push(text.to_string()); Ok(()) }).unwrap();
        assert_eq!(held.into_inner(), ["Fix the flaky test"]);
        assert!(unsettled.you.is_some_and(|you| you.contains("never became ready")) && unsettled.next.is_some_and(|next| next.contains("kebbie types the task's prompt in")));
        let source = include_str!("launch.rs");
        let launch = &source[source.find("\nfn launch(").unwrap()..];
        let launch = &launch[..launch.find("\n}\n").unwrap()];
        assert!(launch.find("drop_held_prompts(").unwrap() < launch.find("agent.start(").unwrap(), "a prompt held for an earlier start is dropped before a new one decides its own");
        assert!(launch.contains("if let Err(error) = messages::drop_held_prompts("), "a busy message log never stops a start");
    }

    #[test]
    fn a_restart_holds_its_resume_notice_only_after_its_prompt_is_in_or_held_and_a_busy_box_holds_the_prompt() {
        let source = include_str!("launch.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("prepare").contains("began_untold(") && !body("prepare").contains("known::began("), "a notice held at the start reaches the resumed Claude first and makes it busy as the prompt is pasted");
        let restart = body("restart");
        assert!(restart.find("send_prompt(").unwrap() < restart.find("tell_resumed(").unwrap(), "the 8f8dea4 release smoke lost its restart prompt to the resume notice");
        let held = std::cell::RefCell::new(Vec::new());
        let busy = send_prompt("Claude", &Started::Ready, Some("Report ready again"), |_| Ok(Some(Unsent::Busy("did not show the prompt kebbie pasted within 5 s".to_string()))), |text| { held.borrow_mut().push(text.to_string()); Ok(()) }).unwrap();
        assert_eq!(held.into_inner(), ["Report ready again"], "a prompt the box never showed is held, never dropped");
        assert_eq!(busy.next.as_deref(), Some("Claude's input box did not show the prompt kebbie pasted within 5 s, so kebbie holds the task's prompt and types it in once the box is empty, while the keeper or an open board runs."));
    }

    #[test]
    fn every_task_worktree_gets_the_push_block_before_its_claude_or_its_work_arrives() {
        let source = [include_str!("launch.rs"), include_str!("pool.rs")].concat();
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub fn {name}("))).or_else(|| source.find(&format!("\npub(super) fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("prepare").contains("push_block::install(") && body("launch").find("prepare(").unwrap() < body("launch").find("agent.start(").unwrap(), "a start and a restart both block pushes before Claude runs");
        assert!(body("move_work").find("push_block::install(").unwrap() < body("move_work").find("stash\", \"pop").unwrap(), "moved work lands in a blocked worktree");
    }

    #[test]
    fn a_tasks_start_line_carries_its_settings_as_a_short_path_to_the_same_json() {
        let dir = std::env::temp_dir().join(format!("kebbie-task-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let kebbie = format!("/Users/someone-with-a-long-name/projects/{}/target/release/kebbie", "nested/".repeat(20));
        let file = crate::lead::write_settings(&dir, &peers::address("billing", "app"), &settings(&kebbie, "billing@app", None, None)).unwrap();
        assert_eq!(file, dir.join("billing@app.settings.json"));
        let args = claude_args(Some("acceptEdits"), &file, &dir.join("billing@app.md"), &Session::New("0b6a".to_string()));
        let line = args.join(" ");
        assert!(!line.contains('{') && line.len() < 512, "{line}");
        assert_eq!(args[..2], ["--permission-mode", "acceptEdits"]);
        assert_eq!(args[args.iter().position(|arg| arg == "--settings").unwrap() + 1], file.to_string_lossy());
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(written, serde_json::from_str::<Value>(&settings(&kebbie, "billing@app", None, None)).unwrap());
        let deny: Vec<&str> = written["permissions"]["deny"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for rule in ["Bash(git push:*)".to_string(), format!("Bash({kebbie} approve:*)"), format!("Bash({kebbie} push:*)"), format!("Bash({kebbie} choose:*)"), format!("Bash({kebbie} after:*)"), format!("Bash({kebbie} ci dismiss:*)"), "Bash(herdr pane send-keys:*)".to_string(), "Bash(herdr pane send-text:*)".to_string(), "Bash(herdr pane run:*)".to_string(), "Bash(herdr agent send-keys:*)".to_string(), "Bash(herdr agent prompt:*)".to_string()] {
            assert!(deny.contains(&rule.as_str()), "a task never pushes, approves its own commits, answers a Claude's prompt nor types into a pane: {rule}");
        }
        assert_eq!(written["hooks"]["Stop"][0]["hooks"][0]["command"], format!("'{kebbie}' hook"));
        assert!(written["permissions"]["allow"].as_array().unwrap().contains(&json!(format!("Bash({kebbie} ask:*)"))), "a task asks the user without a permission prompt");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_restart_sends_the_stored_prompt_to_a_new_or_unheard_conversation_and_a_given_prompt_always() {
        let dir = crate::sh::test_dir("task-prompt");
        let file = prompt_file(&dir.join("sessions").join("billing@my.app"));
        assert_eq!(file, dir.join("sessions").join("billing@my.app.prompt"));
        assert_eq!(stored_prompt(&file), None);
        store_prompt(&file, Some("Fix the invoice rounding")).unwrap();
        assert_eq!(stored_prompt(&file).as_deref(), Some("Fix the invoice rounding"));
        let (new, resume) = (Session::New("1f0c".to_string()), Session::Resume("1f0c".to_string()));
        assert_eq!(prompt_for(&new, None, stored_prompt(&file), true).as_deref(), Some("Fix the invoice rounding"));
        assert_eq!(prompt_for(&resume, None, stored_prompt(&file), false), None, "a resumed conversation that heard its prompt already has it");
        assert_eq!(prompt_for(&resume, None, stored_prompt(&file), true).as_deref(), Some("Fix the invoice rounding"), "a first start whose shell asked a question left a conversation with no user turn");
        assert_eq!(prompt_for(&resume, Some("Use the new card"), stored_prompt(&file), false).as_deref(), Some("Use the new card"), "a prompt given on a resume is never dropped");
        store_prompt(&file, None).unwrap();
        assert_eq!(prompt_for(&new, None, stored_prompt(&file), true), None);
        std::fs::remove_dir_all(dir).unwrap();
        let source = include_str!("launch.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub fn {name}("))).or_else(|| source.find(&format!("\npub(super) fn {name}("))).or_else(|| source.find(&format!("\npub(crate) fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("launch_new").find("store_prompt(").unwrap() < body("launch_new").find("launch(").unwrap(), "the prompt is kept even when the first start fails");
        assert!(body("begin").contains("restart(&place(existing), existing, focus, prompt)"), "start's prompt reaches the resume path");
        assert!(body("restart").contains("prompt_for(&session, given, stored, unheard)") && body("restart").contains("send_prompt(agent.name(), started, prompt.as_deref(),"));
        assert!(body("restart").find("remember_typed(&file, prompt)").unwrap() < body("restart").find("send_prompt(").unwrap(), "the fault watcher knows each prompt kebbie types into a restarted task as kebbie's, never the user's");
        assert!(body("restart").contains("Ok(file)) = (&prompt, session_file(task, place.repo))") && body("kebbie_prompts").contains("session_file(task, repo).map(|session| kebbie_prompts_in(&session))"), "restart remembers under the session file the fault watcher reads");
        assert!(body("forget_session").contains("forget_in(&file)"));
        assert!(body("restart").contains("unheard_in(agent, &file)"));
    }

    #[test]
    fn the_fault_watcher_knows_each_prompt_kebbie_typed_into_a_task_until_its_session_is_forgotten() {
        let dir = crate::sh::test_dir("task-typed");
        let session = dir.join("sessions").join("billing@my.app");
        crate::state::write(&session, "1f0c").unwrap();
        store_prompt(&prompt_file(&session), Some("Fix the invoice rounding")).unwrap();
        for typed in ["Use the new card", "Report ready again", "Use the new card"] {
            remember_typed(&session, typed).unwrap();
        }
        assert_eq!(kebbie_prompts_in(&session), ["Fix the invoice rounding", "Report ready again", "Use the new card"], "the start prompt and every prompt typed on a restart, each once");
        forget_in(&session);
        assert!(kebbie_prompts_in(&session).is_empty() && !typed_file(&session).exists() && !prompt_file(&session).exists(), "a later task of the same name inherits none of them");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_task_names_its_session_and_a_restart_resumes_it_with_the_same_role_and_settings() {
        let (settings, role) = (Path::new("/state/roles/billing@app.settings.json"), Path::new("/state/roles/billing@app.md"));
        let new = claude_args(Some("acceptEdits"), settings, role, &Session::New("1f0c".to_string()));
        let resumed = claude_args(Some("acceptEdits"), settings, role, &Session::Resume("1f0c".to_string()));
        assert_eq!(new[new.len() - 2..], ["--session-id", "1f0c"]);
        assert_eq!(resumed[resumed.len() - 2..], ["--resume", "1f0c"]);
        assert_eq!(new[..new.len() - 2], resumed[..resumed.len() - 2]);
        assert!(resumed.contains(&"--append-system-prompt-file".to_string()) && resumed.contains(&"--settings".to_string()));
        assert!(!resumed.iter().any(|arg| arg == "--continue" || arg == "-p"));
        let id = new_session_id().unwrap();
        assert_eq!((id.len(), id.matches('-').count(), &id[14..15]), (36, 4, "4"));
        assert_ne!(id, new_session_id().unwrap());
    }

    #[test]
    fn a_restart_resumes_the_conversation_recorded_for_the_task_or_else_the_newest_one_since_its_branch_began() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let home = dir.with_extension("claude");
        let transcripts = transcripts_dir(&home, &slot.path);
        assert_eq!(transcripts.parent().unwrap(), home.join("projects"));
        assert!(!transcripts.file_name().unwrap().to_string_lossy().contains(['/', '.']));
        std::fs::create_dir_all(&transcripts).unwrap();
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, "billing", &home, None), None);
        let created = branch_created(&dir, "billing").unwrap();
        let write_lines = |id: &str, at: std::time::SystemTime, lines: &str| {
            std::fs::write(transcripts.join(format!("{id}.jsonl")), lines).unwrap();
            std::fs::File::options().write(true).open(transcripts.join(format!("{id}.jsonl"))).unwrap().set_modified(at).unwrap();
        };
        let write = |id: &str, at: std::time::SystemTime| write_lines(id, at, "{\"type\":\"user\"}\n");
        write("previous-task", created - Duration::from_secs(60));
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, "billing", &home, None), None);
        write("first", created + Duration::from_secs(10));
        write("latest", created + Duration::from_secs(20));
        write_lines("unspoken", created + Duration::from_secs(30), "{\"type\":\"cost-state\"}\n");
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, "billing", &home, None).as_deref(), Some("latest"), "a session nothing was said in has no conversation to resume");
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, "billing", &home, Some("unspoken".to_string())).as_deref(), Some("latest"));
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, "billing", &home, Some("first".to_string())).as_deref(), Some("first"));
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, "billing", &home, Some("gone".to_string())).as_deref(), Some("latest"));
        std::fs::remove_dir_all(home).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_codex_task_resumes_the_session_its_hook_recorded_or_the_newest_rollout_begun_in_its_worktree() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let home = dir.with_extension("codex");
        let day = home.join("sessions/2026/10/22");
        std::fs::create_dir_all(&day).unwrap();
        let created = branch_created(&dir, "billing").unwrap();
        let write = |id: &str, cwd: &Path, at: std::time::SystemTime| {
            let file = day.join(format!("rollout-2026-10-22T09-00-00-{id}.jsonl"));
            std::fs::write(&file, format!("{}\n", json!({ "timestamp": "2026-10-22T09:00:00.000Z", "type": "session_meta", "payload": { "id": id, "cwd": cwd } }))).unwrap();
            std::fs::File::options().append(true).open(&file).unwrap().set_modified(at).unwrap();
        };
        write("0000-other-folder", Path::new("/elsewhere"), created + Duration::from_secs(30));
        assert_eq!(previous_session(Agent::Codex, &dir, &slot, "billing", &home, None), None, "a conversation in another folder is not the task's");
        write("0001-first", &slot.path, created + Duration::from_secs(10));
        write("0002-latest", &slot.path, created + Duration::from_secs(20));
        assert_eq!(previous_session(Agent::Codex, &dir, &slot, "billing", &home, None).as_deref(), Some("0002-latest"));
        assert_eq!(previous_session(Agent::Codex, &dir, &slot, "billing", &home, Some("0001-first".to_string())).as_deref(), Some("0001-first"));
        assert_eq!(previous_session(Agent::Codex, &dir, &slot, "billing", &home, Some("gone".to_string())).as_deref(), Some("0002-latest"));
        std::fs::remove_dir_all(home).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_resumed_conversation_hears_its_prompt_again_only_when_kebbie_can_read_it_had_none() {
        let dir = crate::sh::test_dir("unheard");
        let empty = dir.join("rollout-x-1.jsonl");
        std::fs::write(&empty, "").unwrap();
        let heard = dir.join("rollout-x-2.jsonl");
        std::fs::write(&heard, json!({ "timestamp": "2026-10-22T09:00:00.000Z", "type": "event_msg", "payload": { "type": "user_message", "message": "fix it" } }).to_string()).unwrap();
        let packed = dir.join("rollout-x-3.jsonl.zst");
        std::fs::write(&packed, [0x28, 0xb5, 0x2f, 0xfd]).unwrap();
        assert!(unheard_in(Agent::Codex, &empty));
        assert!(!unheard_in(Agent::Codex, &heard));
        assert!(!unheard_in(Agent::Codex, &packed), "a compressed rollout is resumed without sending the prompt twice");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_tasks_session_is_on_record_before_its_agent_runs_and_leaves_only_with_a_start_that_ran_none() {
        let state = crate::sh::test_dir("start-recorded");
        let file = session_file_in(&state, "billing@app");
        let record = |session: &str| Record { session: Some(session.to_string()), mode: Some(BYPASS.to_string()), agent: Some("claude".to_string()), ..Record::default() };
        let failed = start_recorded(&file, record("gone"), || Err("its shell is back at the prompt".to_string())).unwrap();
        assert!(failed.is_err() && !file.exists(), "no agent ran, so no session is the task's");
        let started = start_recorded(&file, record("own"), || {
            assert!(speaks_for_in(&state, "billing@app", Some("own")), "a start cut off while it waits has its session on record");
            Ok(Started::Unsettled("Claude in pane w1-2 never became ready".to_string()))
        }).unwrap();
        assert!(started.is_ok() && speaks_for_in(&state, "billing@app", Some("own")), "a Claude that may run is the task's");
        assert!(!speaks_for_in(&state, "billing@app", Some("other")) && !speaks_for_in(&state, "search@app", Some("own")), "another session, or this one for another task, still is not");
        start_recorded(&file, record("later"), || Err("its shell is back at the prompt".to_string())).unwrap().unwrap_err();
        assert!(speaks_for_in(&state, "billing@app", Some("own")), "a failed restart keeps the conversation the task had");
        assert!(bypasses_in(&state, "billing@app"));
        start_recorded(&file, record("own"), || Ok(Started::BypassDisabled)).unwrap().unwrap();
        assert!(!bypasses_in(&state, "billing@app"), "a Claude that policy keeps out of bypass is not recorded as bypassing");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_session_speaks_for_a_task_only_when_it_is_the_one_recorded_for_it() {
        let state = crate::sh::test_dir("speaks-for");
        crate::state::write(&session_file_in(&state, "closed@app"), record_text(&Record { session: Some("old".to_string()), agent: Some("claude".to_string()), ..Record::default() })).unwrap();
        assert!(!speaks_for_in(&state, "taken@app", Some("old")), "a closed task's session resumed in a worktree another task now holds, one with no conversation of its own, speaks for neither");
        assert!(!speaks_for_in(&state, "closed@app", Some("other")));
        assert!(speaks_for_in(&state, "closed@app", Some("old")));
        assert!(speaks_for_in(&state, "taken@app", None), "a command whose session is unknown, the user's own terminal, goes by its folder");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_restart_hands_a_tasks_role_only_to_the_session_kebbie_recorded_for_the_task() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("taken");
        let task = slot.task.clone().unwrap();
        let file = session_file(&task, &dir).unwrap();
        let refused = task_resume_args(&slot.path, "old", Agent::Claude).unwrap_err();
        assert!(refused.contains("is not taken@") && refused.contains("no conversation of its own"), "a closed task's session in the worktree another task now holds is not resumed with that task's role: {refused}");
        crate::state::write(&file, record_text(&Record { session: Some("own".to_string()), agent: Some("claude".to_string()), ..Record::default() })).unwrap();
        assert!(not_the_tasks_session(&task, &dir, "old").is_some_and(|why| why.contains("that task's is own")));
        assert_eq!(not_the_tasks_session(&task, &dir, "own"), None, "the task's own session is restarted as before");
        let _ = std::fs::remove_file(file);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_start_without_a_record_never_takes_up_a_conversation_another_tasks_record_names() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("holder");
        let task = slot.task.clone().unwrap();
        let home = crate::sh::test_dir("previous-home");
        let transcripts = transcripts_dir(&home, &slot.path);
        std::fs::create_dir_all(&transcripts).unwrap();
        std::fs::write(transcripts.join("old.jsonl"), "{\"type\":\"user\"}\n").unwrap();
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, &task, &home, None).as_deref(), Some("old"), "a conversation begun after the task's branch is taken up when nothing else names it");
        let closed = crate::lead::state_location().unwrap().join("sessions").join(peers::address("closed", &name_of(&dir)));
        crate::state::write(&closed, record_text(&Record { session: Some("old".to_string()), agent: Some("claude".to_string()), ..Record::default() })).unwrap();
        assert_eq!(previous_session(Agent::Claude, &dir, &slot, &task, &home, None), None, "a closed task's conversation resumed in the reused worktree stays that task's");
        let _ = std::fs::remove_file(closed);
        std::fs::remove_dir_all(home).unwrap();
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_codex_tasks_rollout_is_found_once_and_read_from_its_record_after() {
        let state = crate::sh::test_dir("codex-rollout-kept");
        let rollout = state.join("rollout-2026-10-22T11-15-02-019b3136-fdf0.jsonl");
        std::fs::write(&rollout, "").unwrap();
        let file = session_file_in(&state, "billing@app");
        let record = Record { session: Some("019b3136-fdf0".to_string()), agent: Some("codex".to_string()), ..Record::default() };
        crate::state::write(&file, record_text(&record)).unwrap();
        keep_rollout(&file, "019b3136-fdf0", &rollout).unwrap();
        let slot = Slot { number: 1, path: state.join("wt1.app"), task: Some("billing".to_string()), free: false, head: None };
        assert_eq!(transcript_in(&file, &state, &slot, "billing"), Some((Agent::Codex, rollout.clone())), "the kept path, without a walk of Codex's sessions");
        keep_rollout(&file, "another", &state.join("other.jsonl")).unwrap();
        assert_eq!(parse_record(&std::fs::read_to_string(&file).unwrap()).rollout.as_deref(), rollout.to_str(), "a rollout found for a session the record no longer names is not kept");
        record_session_in(&state, "billing@app", "019b3136-fdf0").unwrap();
        assert!(parse_record(&std::fs::read_to_string(&file).unwrap()).rollout.is_some(), "the same session keeps its rollout");
        record_session_in(&state, "billing@app", "019b4000-0000").unwrap();
        assert_eq!(parse_record(&std::fs::read_to_string(&file).unwrap()).rollout, None, "a new session is looked up again");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_resumed_task_records_the_session_it_resumed_even_one_found_by_a_scan() {
        assert_eq!(started_session(Agent::Codex, &Session::Resume("019b3136-fdf0".to_string())).as_deref(), Some("019b3136-fdf0"), "a record that named no session, its id found among Codex's rollouts, keeps it from then on");
        assert_eq!(started_session(Agent::Claude, &Session::Resume("1f0c".to_string())).as_deref(), Some("1f0c"));
        assert_eq!(started_session(Agent::Claude, &Session::New("2a1d".to_string())).as_deref(), Some("2a1d"), "kebbie gives a new Claude its id");
        assert_eq!(started_session(Agent::Codex, &Session::New("ignored".to_string())), None, "Codex picks a new session's id itself");
    }

    #[test]
    fn the_session_codex_picked_is_written_into_a_codex_tasks_record_and_never_a_claude_tasks() {
        let state = crate::sh::test_dir("codex-record");
        let codex = Record { session: None, mode: Some("acceptEdits".to_string()), profile: Some("coder".to_string()), agent: Some("codex".to_string()), awaits_prompt: true, rollout: None };
        crate::state::write(&session_file_in(&state, "billing@app"), record_text(&codex)).unwrap();
        assert!(awaits_first_prompt_in(&state, "billing@app"), "a new Codex start records no session, so its screen is read for start-up questions");
        record_session_in(&state, "billing@app", "019b3136-fdf0").unwrap();
        assert!(!awaits_first_prompt_in(&state, "billing@app"), "its SessionStart hook ran with its first turn, so its screen is no longer read for them");
        assert_eq!(parse_record(&std::fs::read_to_string(session_file_in(&state, "billing@app")).unwrap()), Record { session: Some("019b3136-fdf0".to_string()), awaits_prompt: false, ..codex.clone() }, "the mode and profile stay");
        let resumed = Record { session: Some("019b3136-fdf0".to_string()), awaits_prompt: true, ..codex };
        crate::state::write(&session_file_in(&state, "billing@app"), record_text(&resumed)).unwrap();
        assert!(awaits_first_prompt_in(&state, "billing@app"), "a resumed or restarted Codex can land on a start-up question too, so its screen is read until its first turn");
        record_session_in(&state, "billing@app", "019b3136-fdf0").unwrap();
        assert!(!awaits_first_prompt_in(&state, "billing@app"), "the SessionStart hook of its first turn clears the mark, its session the same");
        mark_awaits_prompt_in(&state, "billing@app").unwrap();
        assert!(awaits_first_prompt_in(&state, "billing@app"), "a restart in place marks it again");
        record_session_in(&state, "billing@app", "019b3136-fdf0").unwrap();
        let claude = Record { session: Some("kebbies-own-id".to_string()), agent: Some("claude".to_string()), ..Record::default() };
        crate::state::write(&session_file_in(&state, "search@app"), record_text(&claude)).unwrap();
        record_session_in(&state, "search@app", "other").unwrap();
        assert_eq!(parse_record(&std::fs::read_to_string(session_file_in(&state, "search@app")).unwrap()).session.as_deref(), Some("kebbies-own-id"));
        record_session_in(&state, "nobody@app", "x").unwrap();
        assert!(!session_file_in(&state, "nobody@app").exists(), "a session outside kebbie's tasks writes no record");
        mark_awaits_prompt_in(&state, "search@app").unwrap();
        mark_awaits_prompt_in(&state, "nobody@app").unwrap();
        assert!(!awaits_first_prompt_in(&state, "search@app") && !awaits_first_prompt_in(&state, "nobody@app"), "a Claude task and a session outside kebbie's tasks are never read for Codex's questions");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_transcripts_folder_is_the_worktree_path_with_every_other_character_as_a_dash() {
        assert_eq!(transcripts_dir(Path::new("/home/ada/.claude"), Path::new("/src/wt1.app")), PathBuf::from("/home/ada/.claude/projects/-src-wt1-app"));
        assert_eq!(transcripts_dir(Path::new("/c"), Path::new("/Users/Ada Ö/x_y")).file_name().unwrap(), "-Users-Ada---x-y");
        assert!(!transcripts_dir(Path::new("/c"), Path::new("/a/../b")).file_name().unwrap().to_string_lossy().contains('.'));
    }

    #[test]
    fn a_tasks_settings_deny_push_and_approve_in_every_spelling_claude_code_matches() {
        let on: Value = serde_json::from_str(&settings("/bin/kebbie", "billing@app", None, None)).unwrap();
        let deny: Vec<&str> = on["permissions"]["deny"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let user_only: Vec<String> = crate::permit::USER_ONLY.iter().map(|command| format!("Bash(/bin/kebbie {command}:*)")).collect();
        assert_eq!(deny[0], "Bash(git push:*)");
        assert_eq!(deny[1..=user_only.len()], user_only.iter().map(String::as_str).collect::<Vec<_>>()[..], "every user-only command, in kebbie's own spelling");
        assert_eq!(deny[user_only.len() + 1..user_only.len() + 6], ["Bash(herdr pane send-keys:*)", "Bash(herdr pane send-text:*)", "Bash(herdr pane run:*)", "Bash(herdr agent send-keys:*)", "Bash(herdr agent prompt:*)"]);
        for command in ["approve", "push", "choose", "after", "ci dismiss", "issue report"] {
            assert!(deny.contains(&format!("Bash(/bin/kebbie {command}:*)").as_str()), "{command}");
        }
        let allow: Vec<&str> = on["permissions"]["allow"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(!allow.iter().any(|rule| rule.contains("push") || rule.contains("approve") || rule.contains("decide") || rule.contains("away")), "{allow:?}");
        assert_eq!(on["env"]["GIT_CONFIG_KEY_0"], "url.kebbie-blocks-push://.pushInsteadOf");
        assert_eq!((on["env"]["GIT_CONFIG_KEY_1"].as_str(), on["env"]["GIT_CONFIG_VALUE_1"].as_str()), (Some("protocol.kebbie-blocks-push.allow"), Some("never")), "git refuses the rewritten URL before it starts ssh or a helper");
        assert_eq!(on["env"]["GIT_CONFIG_VALUE_0"], "");
        assert_eq!((on["env"]["GIT_CONFIG_COUNT"].as_str(), on["env"]["GIT_CONFIG_KEY_2"].as_str(), on["env"]["GIT_CONFIG_VALUE_2"].as_str()), (Some("8"), Some("url./.pushInsteadOf"), Some("/")), "a push to a local path, as a test's temp repo, goes through");
        assert_eq!(on["env"]["VAULT_STOP_HOOK_COMMITS"], "off", "the vault plugin's Stop hook never asks a task for the repo log kebbie writes");
        assert!(on["env"].get("VAULT_STOP_HOOK").is_none(), "a task is still asked to save what it was told");
    }

    #[test]
    fn a_task_kebbie_starts_by_itself_takes_the_mode_of_the_task_started_last_in_its_repo_but_never_bypass() {
        let state = std::env::temp_dir().join(format!("kebbie-own-mode-{}", std::process::id()));
        let sessions = state.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        assert_eq!(latest_mode_in(&state, "web"), None, "no task yet: Claude's own default");
        let record = |mode: Option<&str>| record_text(&Record { session: Some("s".to_string()), mode: mode.map(str::to_string), ..Record::default() });
        let noon = std::time::UNIX_EPOCH + Duration::from_secs(1_792_670_400);
        let write = |name: &str, text: &str, at: std::time::SystemTime| {
            std::fs::write(sessions.join(name), text).unwrap();
            std::fs::File::options().append(true).open(sessions.join(name)).unwrap().set_modified(at).unwrap();
        };
        write("old@web", &record(Some("plan")), noon);
        write("billing@web", &record(Some("auto")), noon + Duration::from_secs(60));
        write("billing@web.prompt", "Bill the refunds", noon + Duration::from_secs(120));
        write("deploy@ops", &record(Some(BYPASS)), noon + Duration::from_secs(180));
        assert_eq!(latest_mode_in(&state, "web").as_deref(), Some("auto"), "the newest record of its own repo, never its prompt file nor another repo's");
        assert_eq!(latest_mode_in(&state, "ops"), None, "bypassPermissions is never taken over unasked");
        assert_eq!(latest_mode_in(&state, "api"), None, "a repo with no task of its own gets Claude's default");
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn a_task_takes_its_mode_from_start_then_its_recorded_session_then_the_config() {
        assert_eq!(chosen_mode(None, None, None), None, "without any, Claude's own default applies");
        assert_eq!(chosen_mode(None, None, Some(BYPASS)), Some(BYPASS));
        assert_eq!(chosen_mode(Some("acceptEdits"), None, Some(BYPASS)), Some("acceptEdits"), "--mode wins over task.permission_mode");
        assert_eq!(chosen_mode(None, Some("plan"), Some(BYPASS)), Some("plan"), "a restart keeps the mode its conversation started in");
        assert_eq!(chosen_mode(Some(BYPASS), Some("plan"), None), Some(BYPASS));
        let source = include_str!("launch.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("launch_new").contains("mode: chosen_mode(mode, None, configured.as_deref())") && body("launch_new").contains("configured_mode(repo)?"));
        assert!(body("restart").contains("chosen_mode(place.mode, mode.as_deref(), configured.as_deref())"));
        assert!(body("begin").find("config::permission_mode").unwrap() < body("begin").find("fetch(").unwrap(), "a mistyped --mode is refused before a worktree is claimed");
        assert!(body("launch").contains("start_recorded(&session_file(task, repo)?, record, || agent.start("), "no agent starts before its record is in");
    }

    #[test]
    fn a_task_started_in_bypass_permissions_still_never_pushes_nor_approves() {
        let dir = crate::sh::test_dir("task-bypass");
        let file = crate::lead::write_settings(&dir, "billing@app", &settings("/bin/kebbie", "billing@app", None, None)).unwrap();
        let args = claude_args(Some(BYPASS), &file, &dir.join("billing@app.md"), &Session::New("0b6a".to_string()));
        assert_eq!(args[..2], ["--permission-mode", "bypassPermissions"]);
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&args[args.iter().position(|arg| arg == "--settings").unwrap() + 1]).unwrap()).unwrap();
        let deny: Vec<&str> = written["permissions"]["deny"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for rule in ["Bash(git push:*)", "Bash(/bin/kebbie approve:*)", "Bash(/bin/kebbie push:*)"] {
            assert!(deny.contains(&rule), "deny rules hold in every mode, bypassPermissions too: {deny:?}");
        }
        assert_eq!(written["env"]["GIT_CONFIG_KEY_0"], "url.kebbie-blocks-push://.pushInsteadOf");
        let source = include_str!("launch.rs");
        let prepare = &source[source.find("\nfn prepare(").unwrap()..];
        assert!(!prepare[..prepare.find("\n}\n").unwrap()].contains("mode"), "a task's settings are the same whatever its mode");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_board_reads_a_bypassing_task_from_the_mode_its_session_recorded() {
        let state = crate::sh::test_dir("task-bypass-mark");
        assert!(!bypasses_in(&state, "billing@app"), "no recorded session, no mark");
        std::fs::create_dir_all(state.join("sessions")).unwrap();
        for (record, marked) in [("1f0c\nbypassPermissions\n", true), ("1f0c\n\n", false), ("1f0c\nacceptEdits\n", false), ("1f0c\n", false)] {
            std::fs::write(session_file_in(&state, "billing@app"), record).unwrap();
            assert_eq!(bypasses_in(&state, "billing@app"), marked, "{record:?}");
        }
        assert!(!bypasses_in(&state, "search@app"));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_policy_that_disables_bypass_is_said_and_the_prompt_still_goes_in() {
        let typed = std::cell::RefCell::new(Vec::new());
        let said = send_prompt("Claude", &Started::BypassDisabled, Some("Fix the flaky test"), |text| { typed.borrow_mut().push(text.to_string()); Ok(None) }, |_| panic!("nothing is held for a running Claude")).unwrap();
        assert_eq!(typed.into_inner(), ["Fix the flaky test"]);
        let detail = said.detail.unwrap();
        assert!(detail.contains("disable bypass permissions mode") && detail.contains("permissions.disableBypassPermissionsMode"), "{detail}");
        let held = std::cell::RefCell::new(Vec::new());
        let said = send_prompt("Claude", &Started::AwaitsBypass, Some("Fix the flaky test"), |_| panic!("no key reaches the bypass warning"), |text| { held.borrow_mut().push(text.to_string()); Ok(()) }).unwrap();
        assert_eq!(held.into_inner(), ["Fix the flaky test"]);
        assert_eq!(said.you.as_deref(), Some("Answer Claude's question in its Space: whether to accept bypass permissions mode."));
        assert!(said.next.unwrap().starts_with("Once you answer, kebbie types"));
    }

    #[test]
    fn the_hook_commands_run_from_a_path_with_an_apostrophe() {
        let dir = std::env::temp_dir().join(format!("kebbie-hook-quote-{}", std::process::id())).join("o'brien");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        let kebbie = dir.join("kebbie");
        crate::executable::write(&kebbie, "#!/bin/sh\necho ran \"$@\"\n").unwrap();
        let written: Value = serde_json::from_str(&settings(&kebbie.to_string_lossy(), "billing@it's", None, None)).unwrap();
        for command in [&written["hooks"]["Stop"][0]["hooks"][0]["command"], &written["hooks"]["PreToolUse"][0]["hooks"][0]["command"], &written["hooks"]["PostToolUse"][0]["hooks"][0]["command"]] {
            let output = std::process::Command::new("sh").args(["-c", command.as_str().unwrap()]).output().unwrap();
            assert!(output.status.success(), "{command}: {}", String::from_utf8_lossy(&output.stderr));
            assert!(String::from_utf8_lossy(&output.stdout).starts_with("ran hook"), "{command}");
        }
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_tasks_session_record_keeps_its_profile_an_old_two_line_record_reads_as_task_on_claude_and_none_leaves_it_to_the_config() {
        let designer = Record { session: Some("1f0c".to_string()), mode: Some(BYPASS.to_string()), profile: Some("designer".to_string()), agent: Some("claude".to_string()), awaits_prompt: false, rollout: None };
        assert_eq!(parse_record(&record_text(&designer)), designer);
        let old = |session: &str, mode: Option<&str>| Record { session: Some(session.to_string()), mode: mode.map(str::to_string), profile: Some("task".to_string()), agent: Some("claude".to_string()), awaits_prompt: false, rollout: None };
        assert_eq!(parse_record("1f0c\nacceptEdits\n"), old("1f0c", Some("acceptEdits")));
        assert_eq!(parse_record("1f0c\n\n"), old("1f0c", None));
        assert_eq!(parse_record("1f0c\n"), old("1f0c", None));
        assert_eq!(parse_record("").profile, None, "a task with no record starts with task.profile");
        assert_eq!(profiles::chosen(None, parse_record(" \n").profile.as_deref(), Some("kube")), "kube");
        assert_eq!(parse_record(&record_text(&Record { mode: None, ..designer.clone() })).mode, None);
        assert_eq!(Record::default().agent(), Agent::Claude);
        let state = crate::sh::test_dir("task-record");
        std::fs::create_dir_all(state.join("sessions")).unwrap();
        std::fs::write(session_file_in(&state, "billing@app"), record_text(&designer)).unwrap();
        assert!(bypasses_in(&state, "billing@app"), "the board reads bypass from the new record too");
        std::fs::remove_dir_all(state).unwrap();
        let source = include_str!("launch.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub fn {name}("))).or_else(|| source.find(&format!("\npub(crate) fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("launch").contains("profile: Some(profile.name.clone())") && body("launch").contains("start_recorded(&session_file(task, repo)?, record, ") && body("start_recorded").contains("crate::state::write(file, record_text(&record))?"), "every start records the profile it ran with");
        assert!(body("begin").contains("recorded_session(&task, &repo).profile") && body("begin").find("task_profile(").unwrap() < body("begin").find("fetch(").unwrap(), "a running task keeps its profile, and a missing one is refused before a worktree is claimed");
        assert!(body("running_task<T>").contains("let record = recorded_session(&task, &repo);") && body("running_task<T>").contains("task_profile(&repo, None, record.profile.as_deref())") && body("task_resume_args").contains("running_task(cwd,"), "kebbie restart writes the role and settings of the profile the task started with");
        assert!(body("begin").contains("detail(\"careful\", why)") && body("running_task<T>").contains("messages::to_lead_about(&address, messages::ToLead::TaskRestarted, &said)"), "a recorded profile that no longer loads is said where the restart reports, and the restart goes on");
    }

    #[test]
    fn a_task_started_with_a_profile_runs_its_model_effort_mode_and_rules_on_top_of_kebbies_own() {
        let task = profiles::built_in(profiles::TASK).unwrap();
        let designer = Profile {
            name: "designer".to_string(), model: Some("opus".to_string()), effort: Some("high".to_string()), permission_mode: Some("acceptEdits".to_string()),
            deny: vec!["Bash(rm -rf:*)".to_string()], allow: vec!["Bash(npx playwright:*)".to_string()], plugins: vec!["design@claude-plugins".to_string()], ..task.clone()
        };
        let mut plain: Value = serde_json::from_str(&crate::agent::claude::with_build_guard(&crate::inbox::with_inbox(&settings("/bin/kebbie", "billing@app", None, None), "/bin/kebbie", "billing@app"), "/bin/kebbie")).unwrap();
        let ours: Value = serde_json::from_str(&Agent::Claude.task_settings("/bin/kebbie", "billing@app", None, &task, false)).unwrap();
        assert_eq!(ours["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "'/bin/kebbie' hook push-guard --own-cluster", "an unsandboxed task's kubectl is the user's own");
        plain["hooks"]["PreToolUse"][0]["hooks"][0]["command"] = json!("'/bin/kebbie' hook push-guard --own-cluster");
        assert_eq!(ours, plain, "the built-in task's settings are kebbie's own, nothing else added");
        assert_eq!((&ours["crossSessionInbound"], &ours["hooks"]["SessionStart"][0]["hooks"][0]["command"]), (&json!("accept"), &json!("'/bin/kebbie' hook inbox 'billing@app'")), "a task takes kebbie's messages in its inbox, whatever its permission mode");
        assert_eq!(ours["hooks"]["SessionStart"][1]["hooks"][0]["command"], "'/bin/kebbie' hook builds", "a task's builds go through the build guard");
        let written: Value = serde_json::from_str(&Agent::Claude.task_settings("/bin/kebbie", "billing@app", None, &designer, false)).unwrap();
        let deny = written["permissions"]["deny"].as_array().unwrap();
        let kebbies = plain["permissions"]["deny"].as_array().unwrap();
        assert_eq!(deny[..kebbies.len()], kebbies[..], "kebbie's deny rules stay, first and whole");
        assert_eq!(deny[kebbies.len()..], [json!("Bash(rm -rf:*)")]);
        assert!(written["permissions"]["allow"].as_array().unwrap().contains(&json!("Bash(npx playwright:*)")) && written["permissions"]["allow"].as_array().unwrap().contains(&json!("Bash(/bin/kebbie ask:*)")));
        assert_eq!((&written["hooks"], &written["env"]), (&plain["hooks"], &plain["env"]), "the hooks and the push block's env are kebbie's whatever the profile");
        assert_eq!(written["enabledPlugins"], json!({ "design@claude-plugins": true }));
        let configured = designer.permission_mode.clone().or(Some("plan".to_string()));
        assert_eq!(chosen_mode(None, None, configured.as_deref()), Some("acceptEdits"), "the profile's mode goes ahead of task.permission_mode");
        assert_eq!(chosen_mode(Some(BYPASS), None, configured.as_deref()), Some(BYPASS), "--mode goes ahead of the profile's");
        let (file, role) = (Path::new("/state/roles/billing@app.settings.json"), Path::new("/state/roles/billing@app.md"));
        let files = TaskFiles { address: "billing@app", settings: file, role, sandboxed: true, git_dir: None, tmp: None, hidden: &[], codex_roots: &[], trusted: None };
        let args = Agent::Claude.start_args(chosen_mode(None, None, configured.as_deref()), &designer, &files, &Session::New("1f0c".to_string()));
        assert_eq!(args, ["--permission-mode", "acceptEdits", "--model", "opus", "--effort", "high", "--settings", "/state/roles/billing@app.settings.json", "--append-system-prompt-file", "/state/roles/billing@app.md", "--session-id", "1f0c"]);
        assert_eq!(Agent::Claude.start_args(None, &task, &files, &Session::Resume("1f0c".to_string())), claude_args(None, file, role, &Session::Resume("1f0c".to_string())));
        assert!(!claude_args(None, file, role, &Session::Resume("1f0c".to_string())).iter().any(|arg| arg == "--model" || arg == "--effort"), "the built-in task leaves the model to Claude");
        let source = include_str!("launch.rs");
        let prepare = &source[source.find("\nfn prepare(").unwrap()..];
        let prepare = &prepare[..prepare.find("\n}\n").unwrap()];
        assert!(prepare.contains("profile.agent.task_settings(") && prepare.contains("profiles::role_section(profile)?") && prepare.contains("profile: &added"), "the profile's rules reach the settings and its role and skills the role file");
        assert!(include_str!("../peers.rs").contains("write_role(&file, &template, &pairs, place.profile)"), "the profile's section goes after kebbie's own role");
    }

    #[test]
    fn a_task_runs_sandboxed_unless_its_profile_or_the_config_turns_it_off_and_never_on_a_machine_that_cannot() {
        let task = profiles::built_in(profiles::TASK).unwrap();
        let none = || Vec::new();
        assert_eq!(sandboxed(true, &task, none), Ok(true));
        assert_eq!(sandboxed(false, &task, || panic!("an unsandboxed task needs no check")), Ok(false));
        let off = Profile { sandbox: crate::sandbox::Policy { enabled: Some(false), ..Default::default() }, ..task.clone() };
        assert_eq!(sandboxed(true, &off, || panic!("a profile that turns it off needs no check")), Ok(false), "the profile wins over task.sandbox");
        let on = Profile { sandbox: crate::sandbox::Policy { enabled: Some(true), ..Default::default() }, ..task.clone() };
        assert_eq!(sandboxed(false, &on, none), Ok(true));
        let refused = sandboxed(true, &task, || vec!["bwrap".to_string(), "the seccomp filter".to_string()]).unwrap_err();
        assert!(refused.contains("cannot sandbox a task's shell commands fully") && refused.contains("bubblewrap") && refused.contains("@anthropic-ai/sandbox-runtime") && refused.contains("task.sandbox = false"), "{refused}");
        let source = include_str!("launch.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("begin").find("sandboxed(").unwrap() < body("begin").find("claim_slot(").unwrap(), "a machine that cannot sandbox claims no worktree");
        assert!(body("prepare").find("sandboxed(").unwrap() < body("prepare").find("task_settings(").unwrap(), "a restart is checked and written as a start is");
    }

    #[test]
    fn the_start_says_when_the_sandbox_is_off_and_what_a_profile_runs_outside_it() {
        let task = profiles::built_in(profiles::TASK).unwrap();
        assert_eq!(sandbox_said(true, &task), None);
        assert!(sandbox_said(false, &task).unwrap().starts_with("off (task.sandbox = false)") && sandbox_said(false, &task).unwrap().ends_with("; kubectl and helm run with your own cluster logins"), "{:?}", sandbox_said(false, &task));
        let ops = sandbox_said(true, &profiles::built_in(profiles::OPS).unwrap()).unwrap();
        assert_eq!(ops, "ssh *, scp *, rsync * run outside the sandbox in this task: they reach other machines, and this one as you");
        let mut kube = task.clone();
        kube.sandbox.kubeconfig = Some("~/.kube/kebbie-ops.yaml".to_string());
        assert_eq!(sandbox_said(true, &kube).unwrap(), "kubectl and helm run outside the sandbox in this task with ~/.kube/kebbie-ops.yaml alone: what it may do in the cluster is what that login's RBAC allows");
    }

    #[test]
    fn a_claude_task_starts_with_its_own_temp_folder_in_its_launch_environment_and_not_only_in_its_settings() {
        let dir = repo();
        let tmp = task_tmp(&dir).unwrap();
        let env = pane_env(Agent::Claude, &dir).unwrap().plain;
        for name in crate::agent::claude::TMP_VARS {
            assert!(env.contains(&(name.to_string(), tmp.to_string_lossy().to_string())), "{name} in {env:?}: a Claude Code that keeps its default /tmp/claude-<uid> fails every shell call under the sandbox's deny");
        }
        assert!(tmp.is_dir(), "the shell starts in a temp folder that exists");
        let export = tmp_export(&dir).unwrap();
        for name in crate::agent::claude::TMP_VARS {
            assert!(export.contains(&format!(" {name}={}", crate::sh::quote(&tmp.to_string_lossy()))), "{name} in {export}: a resumed Claude takes its temp folder from the shell it is typed into");
        }
        assert!(pane_env(Agent::Codex, &dir).unwrap().plain.iter().all(|(name, _)| !crate::agent::claude::TMP_VARS.contains(&name.as_str())), "Codex takes its temp folder from its own env override");
        let source = include_str!("launch.rs");
        let source = &source[..source.find("#[cfg(test)]").unwrap()];
        assert_eq!(source.matches("agent_pane(&space, &slot.path, task, ").count(), 2);
        assert_eq!(source.matches("&pane_env(").count(), 2, "a start and a restart both launch with the temp folder");
        let _ = std::fs::remove_dir_all(tmp);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

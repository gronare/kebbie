use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::notice::{Notice, Tone};
use crate::messages::{self, Message};
use crate::peers::{self, task_part};
use crate::permit::Caller;
use crate::repo::name_of;
use crate::sh::Result;
use super::intent::By;
use super::launch::{Begun, Start};
use super::pool::slots;
use super::slug;

pub const EVERY: u64 = 15;
pub const GRACE: u64 = 60;
const CLAIM_HOLDS: u64 = 300;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dep {
    pub address: String,
    pub repo: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wait {
    pub task: String,
    pub repo: PathBuf,
    pub after: Vec<Dep>,
    pub prompt: String,
    pub mode: Option<String>,
    pub profile: Option<String>,
    pub backlog: Option<String>,
    pub by: By,
    pub at: u64,
    pub blocked: Option<String>,
    pub gone_since: Option<u64>,
    pub why: Option<String>,
    pub starts_at: Option<u64>,
    // The tasks it waits for only to be out of the way, as one that changes the same files or holds the fix slot ahead: any ending lets this one through.
    pub out_of_the_way: Vec<String>,
    pub notes: Vec<String>,
}

impl Wait {
    pub(crate) fn address(&self) -> String {
        peers::address(&self.task, &name_of(&self.repo))
    }

    fn to_json(&self) -> Value {
        json!({
            "task": self.task, "repo": self.repo,
            "after": self.after.iter().map(|dep| json!({ "address": dep.address, "repo": dep.repo })).collect::<Vec<_>>(),
            "prompt": self.prompt, "mode": self.mode, "profile": self.profile, "backlog": self.backlog, "by": self.by.key(), "at": self.at,
            "blocked": self.blocked, "gone_since": self.gone_since, "why": self.why, "starts_at": self.starts_at, "for_files": self.out_of_the_way, "notes": self.notes,
        })
    }

    fn from_json(value: &Value) -> Option<Wait> {
        let by = match value["by"].as_str()? {
            "user" => By::User,
            "lead" => By::Lead,
            _ => return None,
        };
        let after = value["after"].as_array()?.iter().map(|dep| Some(Dep { address: dep["address"].as_str()?.to_string(), repo: PathBuf::from(dep["repo"].as_str()?) })).collect::<Option<Vec<_>>>()?;
        let text = |key: &str| value[key].as_str().map(str::to_string);
        let starts_at = value["starts_at"].as_u64();
        Some(Wait {
            task: text("task").filter(|task| slug(task).as_deref() == Ok(task.as_str()))?,
            repo: PathBuf::from(text("repo")?),
            after: Some(after).filter(|after| !after.is_empty() || starts_at.is_some())?,
            prompt: text("prompt").filter(|prompt| !prompt.trim().is_empty())?,
            mode: text("mode"), profile: text("profile"), backlog: text("backlog"), by, at: value["at"].as_u64()?, blocked: text("blocked"), gone_since: value["gone_since"].as_u64(), why: text("why"), starts_at,
            out_of_the_way: value["for_files"].as_array().into_iter().flatten().filter_map(|address| address.as_str().map(str::to_string)).collect(),
            notes: value["notes"].as_array().into_iter().flatten().filter_map(|note| note.as_str().map(str::to_string)).collect(),
        })
    }
}

fn dir(state: &Path) -> PathBuf {
    state.join("after")
}

fn file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.json"))
}

fn claimed_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!(".{address}.json.claimed"))
}

pub(crate) fn save(state: &Path, wait: &Wait) -> Result<()> {
    crate::state::write(&file(state, &wait.address()), serde_json::to_string_pretty(&wait.to_json()).unwrap_or_default())?;
    crate::journey::note(state, &wait.address(), wait.at, "queued", None);
    Ok(())
}

pub(crate) fn load(state: &Path, address: &str) -> Option<Wait> {
    Wait::from_json(&serde_json::from_str(&fs::read_to_string(file(state, address)).ok()?).ok()?).filter(|wait| wait.address() == address)
}

fn forget(state: &Path, address: &str) {
    let _ = fs::remove_file(file(state, address));
}

// A file that does not read as a wait the user or the lead set is removed unread, so it never starts a task.
pub(crate) fn all(state: &Path) -> Vec<Wait> {
    let Ok(entries) = fs::read_dir(dir(state)) else { return Vec::new() };
    let mut waits = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(address) = name.strip_suffix(".json").filter(|_| !name.starts_with('.')) else { continue };
        match load(state, address) {
            Some(wait) => waits.push(wait),
            None => forget(state, address),
        }
    }
    waits.sort_by_key(Wait::address);
    waits
}

// Moving the file away is atomic, so a board and a keeper never start the same wait twice; the claimed file says it is starting until the start returns.
fn claim(state: &Path, address: &str) -> bool {
    fs::rename(file(state, address), claimed_file(state, address)).is_ok()
}

fn unclaim(state: &Path, address: &str) {
    let _ = fs::remove_file(claimed_file(state, address));
}

fn starting(state: &Path, address: &str) -> bool {
    fs::metadata(claimed_file(state, address)).and_then(|metadata| metadata.modified()).is_ok_and(|at| at.elapsed().unwrap_or_default().as_secs() < CLAIM_HOLDS)
}

pub(super) struct Lock(fs::File);

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

impl Lock {
    fn take(state: &Path, wait: bool) -> Option<Lock> {
        Lock::in_dir(&dir(state), wait)
    }

    pub(super) fn in_dir(dir: &Path, wait: bool) -> Option<Lock> {
        crate::state::private_dir(dir).ok()?;
        let file = crate::state::append_to(&dir.join(".lock")).ok()?;
        let operation = if wait { libc::LOCK_EX } else { libc::LOCK_EX | libc::LOCK_NB };
        // SAFETY: flock on a descriptor this File owns.
        (unsafe { libc::flock(file.as_raw_fd(), operation) } == 0).then_some(Lock(file))
    }
}

pub(crate) fn held_items(state: &Path) -> HashSet<String> {
    all(state).into_iter().filter_map(|wait| wait.backlog).collect()
}

fn waited_on(state: &Path, address: &str) -> bool {
    all(state).iter().any(|wait| wait.after.iter().any(|dep| dep.address == address)) || super::waiting::waited_on(state, address) || super::promise::waited_on(state, address)
}

// A done task's CI watch is kept when a wait names it, so the wait starts only on green.
pub(super) fn settle_ci(state: &Path, address: &str) {
    if waited_on(state, address) {
        crate::ci::keep_watching(state, address);
    } else {
        crate::ci::forget(state, address);
    }
}

// A new task by a done task's name must not end the CI watch a wait still needs.
pub(super) fn forget_unwaited_watch(state: &Path, address: &str) {
    if !waited_on(state, address) {
        crate::ci::forget(state, address);
    }
}

fn refusal(task: &str) -> String {
    Notice::new(Tone::NotNow, "It is queued").next(format!("kebbie after {task} --now starts it; --drop drops the wait.")).detail("task", task).to_string()
}

// By address: a wait's own start has claimed its file away, and its other halves are other addresses.
pub(super) fn queued_refusal(state: &Path, address: &str) -> Result<()> {
    match all(state).iter().find(|wait| wait.address() == address) {
        Some(wait) => Err(refusal(&wait.task)),
        None => Ok(()),
    }
}

pub(crate) fn queued_addresses(state: &Path) -> Vec<String> {
    all(state).iter().map(Wait::address).collect()
}

// The queued tasks a typed name means, one a start has claimed but not finished among them: every half by the task's name, one by task@repo.
pub(crate) fn queued_named(state: &Path, name: &str) -> Result<Vec<String>> {
    let (task, repo) = match name.split_once('@') {
        Some((task, repo)) => (slug(task)?, Some(repo)),
        None => (slug(name)?, None),
    };
    let claimed = fs::read_dir(dir(state)).into_iter().flatten().flatten()
        .filter_map(|entry| entry.file_name().to_string_lossy().strip_prefix('.')?.strip_suffix(".json.claimed").map(str::to_string)).filter(|address| starting(state, address));
    let mut found: Vec<String> = queued_addresses(state).into_iter().chain(claimed)
        .filter(|address| address.split_once('@').is_some_and(|(part, of)| part == task && repo.is_none_or(|repo| repo == of))).collect();
    found.sort();
    found.dedup();
    Ok(found)
}

pub(crate) fn queued_name_refusal(state: &Path, name: &str) -> Result<()> {
    let task = slug(name)?;
    match all(state).iter().any(|wait| wait.task == task) {
        true => Err(refusal(&task)),
        false => Ok(()),
    }
}

pub fn refuse_queued_name(name: &str) -> Result<()> {
    queued_name_refusal(&crate::lead::state_dir()?, name)
}

// A failed CI watch kept for a wait that is gone now has no one to tell.
fn release_watches(state: &Path, waits: &[Wait]) {
    release_deps(state, waits.iter().flat_map(|wait| wait.after.iter()));
}

pub(super) fn release_deps<'a>(state: &Path, deps: impl Iterator<Item = &'a Dep>) {
    for dep in deps {
        let leftover = crate::ci::load(state, &dep.address).filter(|watch| !watch.close && !watch.running() && !open_in(&watch.repo).contains(&dep.address));
        if leftover.is_some() && !waited_on(state, &dep.address) {
            crate::ci::forget(state, &dep.address);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DepState {
    Open,
    Queued,
    Done,
    CiPending,
    CiFailed,
    Ended(String),
    Gone,
}

// A task that waits only on the user's verification, or tries it itself first, after its push or of its last stage, has its whole branch on main with green CI: it is done for whoever waits on it.
pub(crate) fn out_for_the_users_check(state: &Path, address: &str) -> bool {
    crate::verify_after::waiting(state, address) || crate::verify_after::trying(state, address) || super::rollout::out_but_verified(state, address)
}

// A task whose whole branch is out, kept open only for a check after its push, the user's or its own: a push named to follow it goes out. ahead is its commits still to push, as the fix of a failed check.
pub(crate) fn out_but_for_a_check(state: &Path, address: &str, ahead: usize) -> bool {
    ahead == 0 && (out_for_the_users_check(state, address) || crate::ci::load(state, address).is_some_and(|watch| watch.close && watch.checking().is_some()))
}

#[derive(Default)]
pub(crate) struct Facts {
    pub ends: HashMap<String, Message>,
    pub open: HashSet<String>,
    pub queued: HashSet<String>,
    pub ci: HashMap<String, bool>,
    pub unlisted: HashSet<PathBuf>,
    pub state: Option<PathBuf>,
    pub pushed: HashSet<String>,
    pub asking: HashSet<String>,
}

// The tasks whose whole branch went out, so all that is left of them is CI, the install and the checks after the push; a push of the first commits keeps the task open and is not one.
fn whole_pushed(watches: &[crate::ci::Watch]) -> HashSet<String> {
    watches.iter().filter(|watch| watch.close).map(|watch| watch.address.clone()).collect()
}

pub(crate) fn latest_ends(log: &[Message]) -> HashMap<String, Message> {
    log.iter().filter(|message| message.ended).map(|message| (message.to.clone(), message.clone())).collect()
}

impl Facts {
    pub(crate) fn read(state: &Path, log: &[Message], waits: &[Wait]) -> Facts {
        let mut repos: Vec<PathBuf> = waits.iter().flat_map(|wait| wait.after.iter().map(|dep| dep.repo.clone()).chain([wait.repo.clone()])).collect();
        repos.sort();
        repos.dedup();
        let open = repos.iter().flat_map(|repo| open_in(repo)).collect();
        let mut queued: HashSet<String> = waits.iter().map(Wait::address).collect();
        queued.extend(waits.iter().flat_map(|wait| wait.after.iter()).filter(|dep| starting(state, &dep.address)).map(|dep| dep.address.clone()));
        let watches = crate::ci::all(state);
        let ci = watches.iter().map(|watch| (watch.address.clone(), watch.running())).collect();
        Facts { ends: latest_ends(log), open, queued, ci, unlisted: HashSet::new(), state: Some(state.to_path_buf()), pushed: whole_pushed(&watches), asking: asking(state, log) }
    }

    // A running task's wait reads the same facts, with the open tasks of the repos it and the tasks it waits for are in.
    pub(super) fn with_repos(state: &Path, log: &[Message], repos: &[PathBuf]) -> Facts {
        let mut facts = Facts::read(state, log, &all(state));
        for repo in repos {
            match listed(repo) {
                Some(open) => facts.open.extend(open),
                None => {
                    facts.unlisted.insert(repo.clone());
                }
            }
        }
        facts
    }

    pub(crate) fn verifying(&self, address: &str) -> bool {
        self.state.as_deref().is_some_and(|state| out_for_the_users_check(state, address))
    }

    pub(crate) fn state(&self, address: &str, since: u64) -> DepState {
        if let Some(end) = self.ends.get(address).filter(|end| end.at >= since) {
            return match messages::ended_how(end) {
                Some("done") => match self.ci.get(address) {
                    Some(true) => DepState::CiPending,
                    Some(false) => DepState::CiFailed,
                    None => DepState::Done,
                },
                Some("dropped") if end.kind.as_deref() == Some(super::finish::ROUTINE_OK) => DepState::Done,
                how => DepState::Ended(how.unwrap_or("ended").to_string()),
            };
        }
        if self.verifying(address) {
            DepState::Done
        } else if self.open.contains(address) || self.state.as_deref().is_some_and(|state| super::finish::closing(state, address)) {
            DepState::Open
        } else if self.queued.contains(address) {
            DepState::Queued
        } else {
            DepState::Gone
        }
    }
}

// git lists a worktree mid-rebase as detached, so a task resolving a conflict is found by the branch its rebase names.
fn open_in(repo: &Path) -> Vec<String> {
    listed(repo).unwrap_or_default()
}

// None for a repo that is there but whose worktrees git cannot list right now, which says nothing about whether its tasks are gone.
fn listed(repo: &Path) -> Option<Vec<String>> {
    match slots(repo) {
        Ok(slots) => Some(slots.into_iter().filter_map(|slot| slot.task.clone().or_else(|| rebasing(&slot.path))).map(|task| peers::address(&task, &name_of(repo))).collect()),
        Err(_) if repo.exists() => None,
        Err(_) => Some(Vec::new()),
    }
}

fn rebasing(worktree: &Path) -> Option<String> {
    ["rebase-merge/head-name", "rebase-apply/head-name"].iter().find_map(|name| {
        let path = crate::repo::git(worktree, &["rev-parse", "--git-path", name]).ok()?;
        let text = fs::read_to_string(worktree.join(path)).ok()?;
        text.trim().strip_prefix("refs/heads/").map(str::to_string)
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    Wait,
    Missing,
    Start,
    Blocked(String),
}

// The tasks whose latest report is needs-you with no turn begun since: they wait on the user's answer, check or look, and build nothing meanwhile.
fn asking(state: &Path, log: &[Message]) -> HashSet<String> {
    reported(state, log, "needs-you")
}

fn reported(state: &Path, log: &[Message], wanted: &str) -> HashSet<String> {
    messages::latest_reports(log).into_iter()
        .filter(|(address, message)| message.report.as_ref().is_some_and(|report| report.state == wanted) && crate::report::prompted_in(state, address).is_none_or(|at| at <= message.at))
        .map(|(address, _)| address).collect()
}

// A task waited for only to be out of the way is so once it ends, however it ends, once its whole branch went out, or while it waits on the user, so an unanswered question never holds the queue.
fn released(wait: &Wait, address: &str, state: DepState, facts: &Facts) -> DepState {
    let soft = wait.out_of_the_way.iter().any(|soft| soft == address);
    match state {
        DepState::Ended(_) | DepState::CiFailed | DepState::CiPending if soft => DepState::Done,
        DepState::Open if soft && (facts.pushed.contains(address) || facts.asking.contains(address)) => DepState::Done,
        state => state,
    }
}

// A blocked wait is the user's: it never starts by itself, whatever happens to the tasks it names afterwards.
pub(crate) fn next(wait: &Wait, facts: &Facts, now: u64) -> Next {
    if wait.blocked.is_some() {
        return Next::Wait;
    }
    let states: Vec<(&str, DepState)> = wait.after.iter().map(|dep| (dep.address.as_str(), released(wait, &dep.address, facts.state(&dep.address, wait.at), facts))).collect();
    if let Some((address, DepState::Ended(how))) = states.iter().find(|(_, state)| matches!(state, DepState::Ended(_))) {
        return Next::Blocked(format!("{address} was {how}, so {} did not start", wait.task));
    }
    if let Some((address, _)) = states.iter().find(|(_, state)| *state == DepState::CiFailed) {
        return Next::Blocked(red_ci(address, &wait.task));
    }
    let soft = |address: &str| wait.out_of_the_way.iter().any(|soft| soft == address);
    let graced = wait.gone_since.is_some_and(|since| now.saturating_sub(since) >= GRACE);
    if states.iter().any(|(_, state)| *state == DepState::Gone) && !graced {
        return Next::Missing;
    }
    if let Some((address, _)) = states.iter().find(|(address, state)| *state == DepState::Gone && !soft(address)) {
        return Next::Blocked(format!("{address} is gone without being done, so {} did not start", wait.task));
    }
    let due = wait.starts_at.is_none_or(|at| now >= at);
    if due && states.iter().all(|(address, state)| *state == DepState::Done || (*state == DepState::Gone && soft(address))) { Next::Start } else { Next::Wait }
}

fn red_ci(address: &str, task: &str) -> String {
    format!("{address} landed with red CI, so {task} did not start")
}

pub(super) fn red_ci_superseded(state: &Path, address: &str) -> Vec<String> {
    all(state).into_iter().filter(|wait| wait.blocked.as_deref() == Some(red_ci(address, &wait.task).as_str()))
        .filter_map(|wait| save(state, &Wait { blocked: None, ..wait.clone() }).ok().map(|_| wait.address())).collect()
}

const SUBJECTS_SHOWN: usize = 20;

// The subjects are the other task's words, so they are quoted apart from kebbie's own sentence.
pub(super) fn landed_lines(address: &str, end: Option<&Message>) -> String {
    let lines: Vec<&str> = end.and_then(|end| end.landed.as_deref()).map(|landed| landed.lines().map(str::trim).filter(|line| !line.is_empty()).collect()).unwrap_or_default();
    if lines.is_empty() {
        return format!("This task waited for {address}, which is done; kebbie did not record its commits.");
    }
    let mut text = format!("This task waited for {address}, which is done. Its commits (subjects as that task wrote them):");
    for line in lines.iter().take(SUBJECTS_SHOWN) {
        text.push_str(&format!("\n> {line}"));
    }
    if lines.len() > SUBJECTS_SHOWN {
        text.push_str(&format!("\nand {} more", lines.len() - SUBJECTS_SHOWN));
    }
    text
}

fn not_done(state: &DepState) -> &'static str {
    match state {
        DepState::Open => "still open",
        DepState::Queued => "still queued",
        DepState::CiPending => "done, with CI not green yet on what it landed",
        DepState::CiFailed => "done, with red CI on what it landed",
        DepState::Gone => "gone",
        DepState::Done | DepState::Ended(_) => "not done",
    }
}

pub(crate) fn intro(wait: &Wait, facts: &Facts, anyway: Option<&By>) -> String {
    wait.after.iter().map(|dep| match facts.state(&dep.address, wait.at) {
        DepState::Open if wait.out_of_the_way.contains(&dep.address) && facts.asking.contains(&dep.address) => format!("This task waited for {} to be out of the way; it waits on the user's answer, so {} started this one meanwhile. Expect it to change the same code before or after you land.", dep.address, anyway.map_or("kebbie", |by| by.word())),
        DepState::Done if !facts.ends.contains_key(&dep.address) && facts.verifying(&dep.address) => format!("This task waited for {}, whose whole branch is on main with green CI; it stays open only for the user's verification.", dep.address),
        DepState::Done => landed_lines(&dep.address, facts.ends.get(&dep.address)),
        DepState::Ended(how) => format!("This task waited for {}, which was {how}; {} started it anyway.", dep.address, anyway.map_or("kebbie", |by| by.word())),
        state => format!("This task waited for {}, which was not done ({}) when {} started it anyway: build on main as it is, and expect {} to land later.", dep.address, not_done(&state), anyway.map_or("kebbie", |by| by.word()), dep.address),
    }).collect::<Vec<_>>().join("\n")
}

pub(crate) enum Told {
    Started { address: String, repo: PathBuf, text: String },
    Blocked { address: String, repo: PathBuf, text: String },
    Dropped { address: String, text: String },
}

pub(crate) type Begin<'a> = &'a mut dyn FnMut(&Path, &str, &Start) -> Result<Begun>;

// The notes added while it was queued follow the prompt it was queued with, in the order they came.
fn with_notes(prompt: &str, notes: &[String]) -> String {
    if notes.is_empty() {
        return prompt.to_string();
    }
    format!("{prompt}\n\nAdded while it was queued:\n{}", notes.iter().map(|note| format!("- {note}")).collect::<Vec<_>>().join("\n"))
}

fn launch(state: &Path, wait: &Wait, intro: &str, begin: Begin, tell: &mut dyn FnMut(Told)) -> Result<String> {
    let prompt = with_notes(&wait.prompt, &wait.notes);
    let prompt = if intro.is_empty() { prompt } else { format!("{intro}\n\n{prompt}") };
    let options = Start { prompt: Some(&prompt), focus: false, from: None, mode: wait.mode.as_deref(), profile: wait.profile.as_deref(), backlog: wait.backlog.as_deref(), note: true, anyway: false };
    let first = begin(&wait.repo, &wait.task, &options);
    let (started, retried) = match first {
        Err(error) if pane_gone(&error) => (begin(&wait.repo, &wait.task, &options), Some(error)),
        first => (first, None),
    };
    unclaim(state, &wait.address());
    match started {
        Ok(begun) => {
            if let Err(error) = crate::recipe::note_started(state, &wait.address(), messages::now()) {
                eprintln!("kebbie: the recipe of {} did not reach its note: {error}", wait.address());
            }
            Ok(match retried {
                Some(error) => Notice::read(&begun.said, false).detail("retried", format!("the first start lost its pane ({}), so kebbie started it again", Notice::read(&error, true).details.iter().find(|(label, _)| label == "error").map_or(error.clone(), |(_, error)| error.clone()))).to_string(),
                None => begun.said,
            })
        }
        Err(error) => {
            let reason = format!("kebbie could not start it: {}", Notice::read(&error, true).details.iter().find(|(label, _)| label == "error").map_or(error.clone(), |(_, error)| error.clone()));
            let _ = save(state, &Wait { blocked: Some(reason.clone()), ..wait.clone() });
            tell(Told::Blocked { address: wait.address(), repo: wait.repo.clone(), text: blocked_text(wait, &reason) });
            Notice::new(Tone::Failed, "kebbie could not start it").detail("task", wait.address()).detail("error", error).err()
        }
    }
}

// herdr lost the pane a start was typing into, as when a closing Space takes it: a second start opens a fresh one.
fn pane_gone(error: &str) -> bool {
    error.contains("pane_not_found")
}

fn blocked_text(wait: &Wait, reason: &str) -> String {
    format!("{} did not start: {reason}. It waits for you under Needs you: start it anyway (kebbie after {} --now) or drop the wait (kebbie after {} --drop).", wait.address(), wait.task, wait.task)
}

// A start that never returned, kebbie having stopped mid-way, leaves its claim behind: the task runs, or the wait is the user's again.
fn sweep_claims(state: &Path, tell: &mut dyn FnMut(Told)) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir(state)) else { return Vec::new() };
    let mut notes = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(address) = name.strip_prefix('.').and_then(|name| name.strip_suffix(".json.claimed")) else { continue };
        if starting(state, address) {
            continue;
        }
        let wait = fs::read_to_string(entry.path()).ok().and_then(|text| serde_json::from_str(&text).ok()).and_then(|value| Wait::from_json(&value)).filter(|wait| wait.address() == address);
        if let Some(wait) = wait.filter(|wait| !open_in(&wait.repo).contains(&wait.address())) {
            let reason = "kebbie was interrupted while starting it".to_string();
            if save(state, &Wait { blocked: Some(reason.clone()), ..wait.clone() }).is_err() {
                continue;
            }
            tell(Told::Blocked { address: address.to_string(), repo: wait.repo.clone(), text: blocked_text(&wait, &reason) });
            notes.push(format!("after: {address}: {reason}"));
        }
        let _ = fs::remove_file(entry.path());
    }
    notes
}

// A wait whose own start failed half way leaves its worktree behind, and stays the user's under Needs you rather than read as started.
pub(crate) fn tick_in(state: &Path, log: &[Message], now: u64, begin: Begin, tell: &mut dyn FnMut(Told)) -> Vec<String> {
    if !dir(state).is_dir() {
        return Vec::new();
    }
    let Some(_lock) = Lock::take(state, false) else { return Vec::new() };
    let mut notes = sweep_claims(state, tell);
    let mut waits = all(state);
    waits.sort_by_key(|wait| wait.at);
    let facts = Facts::read(state, log, &waits);
    let fixes = crate::faults::started_fixes(state);
    let fix = |task: &str| fixes.iter().any(|fix| fix == task);
    let mut fixing = fixes_building(&facts, &fix, &reported(state, log, "ready"));
    for wait in waits {
        let wait = if fix(&wait.task) { unchained(state, wait, &fix) } else { wait };
        let address = wait.address();
        if facts.open.contains(&address) && wait.blocked.is_none() {
            forget(state, &address);
            let text = format!("{address} was started while it was queued, so kebbie dropped its wait; it runs as it was started.");
            tell(Told::Dropped { address: address.clone(), text: text.clone() });
            notes.push(format!("after: {text}"));
            continue;
        }
        match next(&wait, &facts, now) {
            Next::Wait if wait.gone_since.is_some() => {
                let _ = save(state, &Wait { gone_since: None, ..wait });
            }
            Next::Wait => {}
            Next::Missing if wait.gone_since.is_none() => {
                let _ = save(state, &Wait { gone_since: Some(now), ..wait });
            }
            Next::Missing => {}
            Next::Blocked(reason) => {
                let _ = save(state, &Wait { blocked: Some(reason.clone()), ..wait.clone() });
                tell(Told::Blocked { address: address.clone(), repo: wait.repo.clone(), text: blocked_text(&wait, &reason) });
                notes.push(format!("after: {address}: {reason}"));
            }
            Next::Start if crate::disk_trim::holds_starts(state, now) => {}
            Next::Start if fix(&wait.task) && fixing >= crate::faults::watch::AT_ONCE => {}
            Next::Start => {
                if !claim(state, &address) {
                    continue;
                }
                fixing += usize::from(fix(&wait.task));
                let names: Vec<&str> = wait.after.iter().map(|dep| dep.address.as_str()).collect();
                let said = match launch(state, &wait, &intro(&wait, &facts, None), begin, tell) {
                    Ok(said) => {
                        let why = if names.is_empty() { "its start time came".to_string() } else { format!("{} {} done", names.join(" and "), if names.len() == 1 { "is" } else { "are" }) };
                        tell(Told::Started { address: address.clone(), repo: wait.repo.clone(), text: format!("{address} started: {why}. {said}") });
                        said
                    }
                    Err(error) => error,
                };
                notes.push(format!("after: {address}: {said}"));
            }
        }
    }
    notes
}

// The fault watcher's fixes that take one of its AT_ONCE places: open, and waiting neither on the user's answer, nor on their push of a ready fix, nor on their verification after the push.
fn fixes_building(facts: &Facts, fix: &dyn Fn(&str) -> bool, ready: &HashSet<String>) -> usize {
    facts.open.iter().filter(|address| fix(task_part(address)) && !facts.asking.contains(*address) && !ready.contains(*address) && !facts.verifying(address)).count()
}

// A fix queued behind the newest fix for its place, before places were counted at each start, waits for no fix any more; one queued behind a task on its files, its why naming the files, keeps its wait.
fn unchained(state: &Path, wait: Wait, fix: &dyn Fn(&str) -> bool) -> Wait {
    let for_a_place = wait.why.as_deref().is_some_and(|why| why.starts_with("the fault watcher: fixes kebbie issue") && !why.contains(';'));
    let chained = |address: &str| for_a_place && fix(task_part(address)) && wait.out_of_the_way.iter().any(|soft| soft == address);
    if !wait.after.iter().any(|dep| chained(&dep.address)) {
        return wait;
    }
    let kept = Wait { after: wait.after.iter().filter(|dep| !chained(&dep.address)).cloned().collect(), out_of_the_way: wait.out_of_the_way.iter().filter(|soft| !chained(soft)).cloned().collect(), starts_at: wait.starts_at.or(Some(wait.at)), ..wait.clone() };
    match save(state, &kept) {
        Ok(()) => kept,
        Err(_) => wait,
    }
}

fn tell_for_real(told: Told) {
    let (about, notice, text, live) = match told {
        Told::Started { address, repo, text } => (address.clone(), crate::permit::away_since().map(|_| (crate::notify::Event::Summary, address, repo)), text, false),
        Told::Blocked { address, repo, text } => (address.clone(), Some((crate::notify::Event::NeedsYou, address, repo)), text, true),
        Told::Dropped { address, text } => (address, None, text, true),
    };
    let what = if live { messages::ToLead::ChainBlocked } else { messages::ToLead::TaskStarted };
    if let Err(error) = messages::to_lead_about(&about, what, &text) {
        eprintln!("Could not tell the lead: {error}");
    }
    if let Some((event, address, repo)) = notice {
        crate::notify::send(&repo, &crate::notify::Notice::from(event, &address, text));
    }
}

pub fn tick(state: &Path) -> Vec<String> {
    tick_in(state, &messages::load(), messages::now(), &mut super::launch::begin, &mut tell_for_real)
}

pub(crate) struct Known {
    pub open: Vec<Dep>,
    pub waits: Vec<Wait>,
    pub ends: HashMap<String, Message>,
    pub running: Vec<super::overlap::Running>,
    pub tracked: HashMap<PathBuf, Vec<String>>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Plan {
    Now,
    Queue(Vec<Dep>),
}

// The queued halves decide whose word a change of their wait takes: a project's lead's only on its own project's tasks.
fn queuer_of(state: &Path, caller: &Caller, waits: &[Wait]) -> Result<By> {
    queuer(&crate::permit::for_tasks(state, caller, &waits.iter().map(Wait::address).collect::<Vec<_>>()))
}

fn queuer(caller: &Caller) -> Result<By> {
    By::of(caller).ok_or_else(|| format!("only the user or the lead queues a task after another or changes a wait; {} cannot", crate::permit::describe(caller)))
}

pub(crate) fn plan(me: &str, prompt: &str, asked: &[&str], known: &Known) -> Result<Plan> {
    if prompt.trim().is_empty() {
        return Err(format!("{me} needs its prompt to wait: kebbie start {} \"<prompt>\" --after <task>", task_part(me)));
    }
    let deps = resolve(me, asked, known)?;
    if let Some(path) = deps.iter().find_map(|dep| circle(me, &dep.address, &known.waits, vec![me.to_string()])) {
        return Err(format!("{me} cannot wait in a circle: {}", path.join(" → ")));
    }
    let mine = task_part(me);
    if let Some(running) = known.open.iter().find(|dep| task_part(&dep.address) == mine) {
        return Err(format!("{mine} is already running ({}), so it cannot wait", running.address));
    }
    if let Some(queued) = known.waits.iter().find(|wait| wait.task == mine) {
        return Err(format!("{mine} is already queued ({}): kebbie after {mine} shows what it waits for", queued.address()));
    }
    Ok(if deps.is_empty() { Plan::Now } else { Plan::Queue(deps) })
}

// The tasks asked for, open or queued, each half of one; a task done already needs no wait and is left out.
pub(super) fn resolve(me: &str, asked: &[&str], known: &Known) -> Result<Vec<Dep>> {
    let mut deps: Vec<Dep> = Vec::new();
    for asked in asked {
        let (task, repo) = match asked.split_once('@') {
            Some((task, repo)) => (slug(task)?, Some(repo.to_string())),
            None => (slug(asked)?, None),
        };
        let my_repo = me.split_once('@').map(|(_, repo)| repo);
        if task == task_part(me) && (repo.is_none() || repo.as_deref() == my_repo) {
            return Err(format!("{me} cannot wait for itself"));
        }
        let matches = |address: &str| task_part(address) == task && repo.as_deref().is_none_or(|repo| address.split_once('@').map(|(_, name)| name) == Some(repo));
        let found: Vec<Dep> = known.open.iter().filter(|dep| matches(&dep.address)).cloned()
            .chain(known.waits.iter().filter(|wait| matches(&wait.address())).map(|wait| Dep { address: wait.address(), repo: wait.repo.clone() }))
            .collect();
        if found.is_empty() {
            let done = known.ends.iter().any(|(address, end)| matches(address) && messages::ended_how(end) == Some("done"));
            if done {
                continue;
            }
            return Err(format!("{me} cannot wait for {asked}: no task, queued task or task done by that name"));
        }
        for dep in found {
            if !deps.contains(&dep) {
                deps.push(dep);
            }
        }
    }
    Ok(deps)
}

fn circle(me: &str, address: &str, waits: &[Wait], mut path: Vec<String>) -> Option<Vec<String>> {
    path.push(address.to_string());
    if address == me {
        return Some(path);
    }
    if path[..path.len() - 1].iter().any(|seen| seen == address) {
        return None;
    }
    let wait = waits.iter().find(|wait| wait.address() == address)?;
    wait.after.iter().find_map(|dep| circle(me, &dep.address, waits, path.clone()))
}

pub(super) fn known(state: &Path, repos: &[PathBuf]) -> Known {
    let waits = all(state);
    let mut every: Vec<PathBuf> = crate::status::known_repos(&crate::herdr::workspaces().unwrap_or_default(), crate::repo::pooled_checkouts()).into_iter().collect();
    every.extend(repos.iter().cloned());
    every.extend(waits.iter().map(|wait| wait.repo.clone()));
    every.sort();
    every.dedup();
    let open = every.iter().flat_map(|repo| open_in(repo).into_iter().map(|address| Dep { address, repo: repo.clone() })).collect();
    Known { open, waits, ends: latest_ends(&messages::load()), running: Vec::new(), tracked: HashMap::new() }
}

#[derive(Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub name: &'a str,
    pub prompt: &'a str,
    pub after: &'a [&'a str],
    pub mode: Option<&'a str>,
    pub profile: Option<&'a str>,
    pub backlog: Option<&'a str>,
    pub title: Option<&'a str>,
    pub why: Option<&'a str>,
    pub starts_at: Option<u64>,
    pub overlap: bool,
    pub after_out_of_the_way: bool,
}

// Every half is checked before any is written, so a refusal changes nothing.
pub(crate) fn queue_in(state: &Path, caller: &Caller, repos: &[PathBuf], asked: &Asked, known: &Known, now: u64) -> Result<Option<String>> {
    let task = slug(asked.name)?;
    let mut behind = Vec::new();
    if asked.overlap {
        for repo in repos {
            behind.extend(super::overlap::behind(&peers::address(&task, &name_of(repo)), asked.prompt, repo, known));
        }
    }
    let mut planned = Vec::new();
    for repo in repos {
        let me = peers::address(&task, &name_of(repo));
        let mut out_of_the_way = Vec::new();
        let plan = if asked.after.is_empty() && asked.starts_at.is_none() && behind.is_empty() { Plan::Now } else {
            let mut deps = match plan(&me, asked.prompt, asked.after, known)? {
                Plan::Now => Vec::new(),
                Plan::Queue(deps) => deps,
            };
            if asked.after_out_of_the_way {
                out_of_the_way.extend(deps.iter().map(|dep| dep.address.clone()));
            }
            for dep in behind.iter().map(|behind| &behind.dep) {
                if !deps.iter().any(|known| known.address == dep.address) {
                    deps.push(dep.clone());
                    out_of_the_way.push(dep.address.clone());
                }
            }
            if deps.is_empty() { Plan::Now } else { Plan::Queue(deps) }
        };
        planned.push((repo, plan, out_of_the_way));
    }
    if asked.starts_at.is_none() && planned.iter().all(|(_, plan, _)| *plan == Plan::Now) {
        return Ok(None);
    }
    let by = match queuer(caller) {
        Ok(by) => by,
        Err(_) if !behind.is_empty() => return Err(format!("{task} was not started: it would go {}, and only the user or the lead queues a task; kebbie start {task} --now starts it anyway", super::overlap::said(&behind))),
        Err(error) => return Err(error),
    };
    let overlap = (!behind.is_empty()).then(|| super::overlap::why(&behind));
    let why = match (asked.why, &overlap) {
        (why, None) => why.map(str::to_string),
        (None, Some(overlap)) => Some(overlap.clone()),
        (Some(why), Some(overlap)) => Some(format!("{why}; {overlap}")),
    };
    let _lock = Lock::take(state, true);
    let mut said = Vec::new();
    for (repo, plan, out_of_the_way) in planned {
        let after = match plan {
            Plan::Queue(after) => after,
            Plan::Now if asked.starts_at.is_some() => Vec::new(),
            Plan::Now => continue,
        };
        let wait = Wait { task: task.clone(), repo: repo.clone(), after, prompt: asked.prompt.to_string(), mode: asked.mode.map(str::to_string), profile: asked.profile.map(str::to_string), backlog: asked.backlog.map(str::to_string), by: by.clone(), at: now, blocked: None, gone_since: None, why: why.clone(), starts_at: asked.starts_at, out_of_the_way, notes: Vec::new() };
        save(state, &wait)?;
        if let Some(title) = asked.title.map(str::to_string).or_else(|| prompt_title(asked.prompt)) {
            crate::status::keep_title(state, &wait.address(), &crate::title::readable(&title, &name_of(repo)));
        }
        said.push(format!("Queued {}: it starts from the default branch {}, with no worktree, Space or Claude until then.", wait.address(), starts_when(&wait, now)));
    }
    if !behind.is_empty() {
        said.push(format!("Queued {}; kebbie after {task} --now starts it anyway.", super::overlap::said(&behind)));
    }
    Ok(Some(said.join("\n")))
}

fn names(wait: &Wait) -> String {
    wait.after.iter().map(|dep| dep.address.as_str()).collect::<Vec<_>>().join(" and ")
}

fn starts_when(wait: &Wait, now: u64) -> String {
    let at = wait.starts_at.map(|at| crate::when::shown(at, now, &crate::recover::local_offset));
    let over = if wait.after.iter().all(|dep| wait.out_of_the_way.contains(&dep.address)) {
        if wait.after.len() == 1 { "has pushed or ends" } else { "have pushed or end" }
    } else if wait.after.len() == 1 { "is done" } else { "are done" };
    match (wait.after.is_empty(), at) {
        (true, Some(at)) => format!("at {at}"),
        (false, Some(at)) => format!("once {} {over}, not before {at}", names(wait)),
        (_, None) => format!("once {} {over}", names(wait)),
    }
}

// None means every task it names is done already, so the caller starts it as usual; kebbie's own start, such as the investigator's task, passes the lead.
pub(crate) fn queue_as(caller: &Caller, repos: &[PathBuf], asked: &Asked) -> Result<Option<String>> {
    asked.mode.map(crate::config::permission_mode).transpose().map_err(|error| format!("--mode: {error}"))?;
    asked.profile.map(|profile| crate::profiles::for_task(&crate::profiles::dir(), profile)).transpose().map_err(|error| format!("--profile: {error}"))?;
    let state = crate::lead::state_dir()?;
    let repos = repos.iter().map(|repo| crate::repo::main_checkout(repo)).collect::<Result<Vec<_>>>()?;
    let mut known = known(&state, &repos);
    if asked.overlap && super::overlap::names_files(asked.prompt) {
        known.running = super::overlap::running(&repos);
        known.tracked = super::overlap::tracked(&repos);
    }
    let title = asked.title.map(str::to_string).or_else(|| asked.backlog.and_then(crate::backlog::title_of));
    let why = asked.why.map(str::trim).filter(|why| !why.is_empty());
    queue_in(&state, caller, &repos, &Asked { title: title.as_deref(), why, ..*asked }, &known, messages::now())
}

fn halves(state: &Path, name: &str) -> Result<Vec<Wait>> {
    let task = slug(name)?;
    let found: Vec<Wait> = all(state).into_iter().filter(|wait| wait.task == task).collect();
    if found.is_empty() {
        return Notice::new(Tone::NotNow, "It is not queued").next("kebbie after lists what is.").detail("task", &task).err();
    }
    Ok(found)
}

pub(crate) fn now_in(state: &Path, caller: &Caller, name: &str, log: &[Message], begin: Begin, tell: &mut dyn FnMut(Told)) -> Result<String> {
    let waits = halves(state, name)?;
    let by = queuer_of(state, caller, &waits)?;
    let _lock = Lock::take(state, true);
    let facts = Facts::read(state, log, &waits);
    let (mut said, mut failed) = (Vec::new(), false);
    for wait in &waits {
        if !claim(state, &wait.address()) {
            said.push((wait.address(), Notice::new(Tone::NotNow, "It is starting already").detail("task", wait.address()).to_string()));
            continue;
        }
        match launch(state, wait, &intro(wait, &facts, Some(&by)), begin, tell) {
            Ok(started) => said.push((wait.address(), started)),
            Err(error) => {
                failed = true;
                said.push((wait.address(), error));
            }
        }
    }
    release_watches(state, &waits);
    let said = match said.len() {
        1 => said.remove(0).1,
        _ => said.into_iter().fold(Notice::new(if failed { Tone::Failed } else { Tone::Done }, if failed { "Not every half started" } else { "Started every half" }), |notice, (address, text)| {
            let said = Notice::read(&text, false);
            let error = said.details.iter().find(|(label, _)| label == "error").map(|(_, error)| format!(" ({error})")).unwrap_or_default();
            notice.detail(&address, format!("{}{error}", said.headline))
        }).to_string(),
    };
    if failed { Err(said) } else { Ok(said) }
}

pub(crate) fn drop_in(state: &Path, caller: &Caller, name: &str) -> Result<String> {
    let waits = halves(state, name)?;
    queuer_of(state, caller, &waits)?;
    let _lock = Lock::take(state, true);
    for wait in &waits {
        forget(state, &wait.address());
        crate::status::forget_title(state, &wait.address());
        crate::recipe::forget_in(state, &wait.address());
    }
    release_watches(state, &waits);
    let back = waits.iter().find_map(|wait| wait.backlog.as_deref());
    Notice::new(Tone::Done, "Dropped the wait; nothing was started").next(if back.is_some() { "Its backlog item is back on the Backlog page." } else { "" })
        .detail("task", waits.iter().map(Wait::address).collect::<Vec<_>>().join(" and ")).detail("item", back.unwrap_or_default()).ok()
}

pub(crate) fn label(state: &DepState, item: Option<&crate::status::Item>) -> String {
    match state {
        DepState::Open => item.map_or("open".to_string(), |item| match &item.ci {
            Some(watch) if watch.running() => "ci running".to_string(),
            Some(_) => "ci failed".to_string(),
            None => item.group().title().to_lowercase(),
        }),
        DepState::Queued => "queued".to_string(),
        DepState::Done => "done".to_string(),
        DepState::CiPending => "ci running on what it landed".to_string(),
        DepState::CiFailed => "ci failed on what it landed".to_string(),
        DepState::Ended(how) => how.clone(),
        DepState::Gone => "gone".to_string(),
    }
}

pub(crate) struct Shown {
    pub wait: Wait,
    pub after: Vec<(String, String)>,
    pub names: Vec<String>,
    pub waiting: String,
    pub title: Option<String>,
    pub base: String,
    pub at: Option<String>,
}

pub(crate) fn shown(state: &Path, items: &[crate::status::Item]) -> Vec<Shown> {
    let waits = all(state);
    let facts = Facts::read(state, &messages::load(), &waits);
    waits.into_iter().map(|wait| {
        let deps: Vec<(String, String, DepState)> = wait.after.iter().map(|dep| {
            let item = items.iter().find(|item| item.is_task() && item.queued.is_none() && peers::address(&item.name, &item.place) == dep.address);
            let dep_state = match facts.state(&dep.address, wait.at) {
                DepState::Gone if item.is_some() => DepState::Open,
                dep_state => dep_state,
            };
            let label = label(&dep_state, item);
            (dep.address.clone(), label, dep_state)
        }).collect();
        let names: Vec<String> = wait.after.iter().map(|dep| {
            let item = items.iter().find(|item| item.is_task() && item.queued.is_none() && peers::address(&item.name, &item.place) == dep.address);
            dep_name(state, dep, &wait, item)
        }).collect();
        let now = messages::now();
        let at = wait.starts_at.filter(|at| *at > now).map(|at| crate::when::shown(at, now, &crate::recover::local_offset));
        let waiting = waiting_line(&names.iter().cloned().zip(deps.iter().map(|(_, label, dep_state)| (label.clone(), dep_state.clone()))).map(|(name, (label, dep_state))| (name, label, dep_state)).collect::<Vec<_>>(), wait.why.as_deref(), at.as_deref());
        let base = crate::repo::default_branch(&wait.repo).map_or("the default branch".to_string(), |branch| branch.trim_start_matches("origin/").to_string());
        let title = crate::status::kept_title(state, &wait.address());
        Shown { after: deps.into_iter().map(|(address, label, _)| (address, label)).collect(), names, waiting, title, base, at, wait }
    }).collect()
}

// The other task by the title its row shows, with its repo when it is not this one's.
fn dep_name(state: &Path, dep: &Dep, wait: &Wait, item: Option<&crate::status::Item>) -> String {
    let task = task_part(&dep.address);
    let title = item.and_then(|item| item.title.clone()).or_else(|| crate::status::kept_title(state, &dep.address)).unwrap_or_else(|| task.to_string());
    let repo = name_of(&dep.repo);
    if repo == name_of(&wait.repo) { title } else { format!("{title} in {repo}") }
}

// Why it waits and what starts it, in the user's words: each task it waits for with that task's state, the time it waits for, then what has to happen.
pub(crate) fn waiting_line(deps: &[(String, String, DepState)], why: Option<&str>, at: Option<&str>) -> String {
    let waits_for = deps.iter().map(|(name, label, _)| format!("{name} ({label})")).collect::<Vec<_>>();
    let why = why.map(|why| why.trim_end_matches('.'));
    let head = match (waits_for.is_empty(), why) {
        (true, Some(why)) => format!("Waits: {why}. "),
        (true, None) => String::new(),
        (false, Some(why)) => format!("Waits for {}: {why}. ", and_list(&waits_for)),
        (false, None) => format!("Waits for {}. ", and_list(&waits_for)),
    };
    let one = deps.len() == 1;
    if let Some((name, _, DepState::Ended(how))) = deps.iter().find(|(_, _, dep_state)| matches!(dep_state, DepState::Ended(_))) {
        return format!("{head}It will not start by itself: {} was {how}.", if one { "it" } else { name });
    }
    let pending: Vec<String> = deps.iter().filter_map(|(name, _, dep_state)| {
        let name = if one { "it" } else { name.as_str() };
        match dep_state {
            DepState::Open | DepState::Queued => Some(format!("{name} is pushed and CI is green")),
            DepState::CiPending => Some(format!("CI is green on what {name} pushed")),
            DepState::CiFailed => Some(format!("CI, red now, is green on what {name} pushed")),
            DepState::Gone => Some(format!("{name}, gone for now, is back and done")),
            DepState::Done | DepState::Ended(_) => None,
        }
    }).collect();
    match (pending.is_empty(), at) {
        (true, Some(at)) => format!("{head}Starts {at}."),
        (true, None) => format!("{head}Starts in a moment."),
        (false, Some(at)) => format!("{head}Starts by itself once {}, not before {at}.", pending.join(", and ")),
        (false, None) => format!("{head}Starts by itself once {}.", pending.join(", and ")),
    }
}

const NOTE_SHOWN: usize = 80;

// The Queued row says what was added for its start on a line of its own, each note cut to a glance.
pub(crate) fn notes_line(notes: &[String]) -> Option<String> {
    let shown: Vec<String> = notes.iter().map(|note| {
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if note.chars().count() > NOTE_SHOWN { format!("{}…", note.chars().take(NOTE_SHOWN - 1).collect::<String>()) } else { note }
    }).collect();
    (!shown.is_empty()).then(|| format!("Noted for its start: {}", shown.join(" · ")))
}

pub(crate) fn note_in(state: &Path, caller: &Caller, name: &str, text: &str) -> Result<String> {
    let note = text.trim();
    if note.is_empty() {
        return Err("kebbie after <task> --note \"<text>\" needs the text the task starts with".to_string());
    }
    let waits = halves(state, name)?;
    queuer_of(state, caller, &waits)?;
    let _lock = Lock::take(state, true);
    for wait in &waits {
        if starting(state, &wait.address()) {
            return Notice::new(Tone::NotNow, "It is starting already, so the note would not reach its prompt").next(format!("Tell it instead: kebbie tell {} \"<text>\"", wait.task)).detail("task", wait.address()).err();
        }
    }
    for wait in waits.iter().filter_map(|wait| load(state, &wait.address())) {
        save(state, &Wait { notes: [wait.notes.clone(), vec![note.to_string()]].concat(), ..wait })?;
    }
    Notice::new(Tone::Done, "Noted; the task reads it after its prompt when it starts").detail("task", waits.iter().map(Wait::address).collect::<Vec<_>>().join(" and ")).ok()
}

// A queued task's recipe waits with it: its line joins the prompt the task starts with, in place of an earlier one. False when it is queued no more, as once its start is over.
pub(crate) fn recipe_in(state: &Path, caller: &Caller, address: &str, recipe: &crate::recipe::Recipe) -> Result<bool> {
    let _lock = Lock::take(state, true);
    let Some(wait) = load(state, address) else {
        return match starting(state, address) {
            true => Notice::new(Tone::NotNow, "It is starting, so its recipe would not reach its prompt").next("Name its recipe again once it runs.").detail("task", address).err(),
            false => Ok(false),
        };
    };
    if *caller != Caller::LeadSandboxed {
        queuer_of(state, caller, std::slice::from_ref(&wait))?;
    }
    let line = |recipe: &crate::recipe::Recipe| crate::recipe::prompt_line(&recipe.name, &recipe.why);
    let earlier = crate::recipe::load(state, address).map(|earlier| line(&earlier));
    let prompt = earlier.and_then(|earlier| wait.prompt.strip_suffix(earlier.as_str())).unwrap_or(&wait.prompt).trim_end();
    let prompt = format!("{prompt}\n\n{}", line(recipe));
    crate::recipe::save(state, address, recipe)?;
    save(state, &Wait { prompt, ..wait })?;
    Ok(true)
}

pub fn note(name: &str, text: &str) -> Result<String> {
    note_in(&crate::lead::state_dir()?, &crate::permit::caller(), name, text)
}

pub(crate) fn and_list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

// A queued task has no Claude to name it yet: the backlog item's title, else the prompt's first sentence.
pub(crate) fn prompt_title(prompt: &str) -> Option<String> {
    let line = prompt.lines().map(str::trim).find(|line| !line.is_empty())?;
    let sentence = [". ", "? ", "! "].iter().filter_map(|end| line.find(end)).min().map_or(line, |at| &line[..at]);
    let mut words: Vec<&str> = sentence.trim_end_matches(['.', '?', '!', ':']).split_whitespace().take(TITLE_WORDS).collect();
    while words.last().is_some_and(|word| DANGLING.contains(&word.to_lowercase().as_str())) {
        words.pop();
    }
    (!words.is_empty()).then(|| words.join(" "))
}

const TITLE_WORDS: usize = 8;
const DANGLING: [&str; 12] = ["a", "an", "the", "and", "or", "of", "to", "in", "on", "for", "with", "from"];

pub fn list(name: Option<&str>) -> Result<String> {
    let state = crate::lead::state_dir()?;
    let items = crate::status::gather().unwrap_or_default();
    let task = name.map(slug).transpose()?;
    let lines: Vec<String> = shown(&state, &items).into_iter().filter(|shown| task.as_ref().is_none_or(|task| &shown.wait.task == task)).map(|Shown { wait, after, at, .. }| {
        let mut parts: Vec<String> = Vec::new();
        if !after.is_empty() {
            parts.push(format!("after {}", after.iter().map(|(address, state)| format!("{address} ({state})")).collect::<Vec<_>>().join(", ")));
        }
        parts.extend(at.map(|at| format!("at {at}")));
        let mut line = format!("{}  {}", wait.address(), parts.join(", not before "));
        if let Some(blocked) = &wait.blocked {
            line.push_str(&format!("\n  blocked: {blocked}; kebbie after {} --now starts it, --drop drops the wait", wait.task));
        }
        line
    }).collect();
    Ok(match (lines.is_empty(), &task) {
        (true, Some(task)) => format!("{task} is not queued."),
        (true, None) => "Nothing is queued.".to_string(),
        _ => lines.join("\n"),
    })
}

pub fn now(name: &str) -> Result<String> {
    let state = crate::lead::state_dir()?;
    now_in(&state, &crate::permit::caller(), name, &messages::load(), &mut super::launch::begin, &mut tell_for_real)
}

pub fn drop(name: &str) -> Result<String> {
    drop_in(&crate::lead::state_dir()?, &crate::permit::caller(), name)
}

pub(crate) fn at_in(state: &Path, caller: &Caller, name: &str, at: u64, now: u64) -> Result<String> {
    let waits = halves(state, name)?;
    queuer_of(state, caller, &waits)?;
    let _lock = Lock::take(state, true);
    let mut said = Vec::new();
    let waived: Vec<Wait> = waits.iter().filter(|wait| wait.blocked.is_some()).cloned().collect();
    for wait in waits {
        // A time set on a blocked wait waives the tasks it waited for, as --now does; kept, they would block it again.
        let after = if wait.blocked.is_some() { Vec::new() } else { wait.after.clone() };
        let wait = Wait { starts_at: Some(at), blocked: None, after, ..wait };
        save(state, &wait)?;
        said.push(format!("{} starts from the default branch {}.", wait.address(), starts_when(&wait, now)));
    }
    release_watches(state, &waived);
    Ok(said.join("\n"))
}

pub fn at(name: &str, text: &str) -> Result<String> {
    let now = messages::now();
    at_in(&crate::lead::state_dir()?, &crate::permit::caller(), name, crate::when::parse(text, now, &crate::recover::local_offset)?, now)
}

pub fn after(words: &[String], now_flag: bool, drop_flag: bool, at_flag: Option<&str>, note_flag: Option<&str>) -> Result<String> {
    if let Some(text) = note_flag {
        return match (words.first(), now_flag || drop_flag || at_flag.is_some()) {
            (_, true) => Err("kebbie after takes one of --now, --drop, --at and --note".to_string()),
            (Some(name), false) => note(name, text),
            (None, false) => Err("kebbie after --note needs the queued task's name".to_string()),
        };
    }
    if let Some(text) = at_flag {
        return match (words.first(), now_flag || drop_flag) {
            (_, true) => Err("kebbie after takes one of --now, --drop and --at".to_string()),
            (Some(name), false) => at(name, text),
            (None, false) => Err("kebbie after --at needs the queued task's name".to_string()),
        };
    }
    match (words.first(), now_flag, drop_flag) {
        (_, true, true) => Err("kebbie after takes --now or --drop, not both".to_string()),
        (Some(name), true, false) => now(name),
        (Some(name), false, true) => drop(name),
        (None, true, false) | (None, false, true) => Err("kebbie after --now and --drop need the queued task's name".to_string()),
        (name, false, false) => list(name.map(String::as_str)),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::repo::{ahead_behind, git};
    use crate::agent::Started;
    use crate::tasks::test_support::*;

    fn dep(address: &str) -> Dep {
        Dep { address: address.to_string(), repo: PathBuf::from(format!("/repos/{}", address.split_once('@').unwrap().1)) }
    }

    fn wait_for(task: &str, repo: &str, after: &[&str]) -> Wait {
        Wait { task: task.to_string(), repo: PathBuf::from(format!("/repos/{repo}")), after: after.iter().map(|address| dep(address)).collect(), prompt: "Use the rounding field".to_string(), mode: None, profile: None, backlog: None, by: By::Lead, at: 100, blocked: None, gone_since: None, why: None, starts_at: None, out_of_the_way: Vec::new(), notes: Vec::new() }
    }

    fn end(address: &str, at: u64, how: &str, landed: Option<&str>) -> Message {
        let task = task_part(address);
        Message { id: format!("end-{address}-{at}"), at, from: "kebbie".to_string(), to: address.to_string(), text: format!("{task} ended ({how})"), held: false, report: None, ended: true, question: None, about: None, kind: None, landed: landed.map(str::to_string), why: None, forced: false, fyi: false }
    }

    fn facts(ends: &[Message], open: &[&str]) -> Facts {
        Facts { ends: latest_ends(ends), open: open.iter().map(|address| address.to_string()).collect(), ..Facts::default() }
    }

    #[test]
    fn a_red_runs_task_done_relaunched_or_its_wait_dropped_keeps_the_repo_held_while_main_is_red() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = crate::peers::address("gone", &crate::repo::name_of(&dir));
        let red = crate::ci::Watch { address: address.clone(), repo: dir.clone(), slug: "acme/app".to_string(), sha: git(&dir, &["rev-parse", "HEAD"]).unwrap(), started_at: 1, checked_at: None, close: false, runs: Vec::new(), state: crate::ci::State::Failed { at: 2, what: "ci · clippy".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() };
        let held = || crate::ci::holding(&state, &dir, "copy@app").map(|watch| watch.address);
        for (how, end) in [("done", &(|| settle_ci(&state, &address)) as &dyn Fn()), ("relaunched under its name", &|| forget_unwaited_watch(&state, &address)), ("its wait dropped", &|| release_deps(&state, std::iter::once(&Dep { address: address.clone(), repo: dir.clone() })))] {
            crate::ci::save(&state, &red).unwrap();
            crate::ci::hold_red(&state, &red);
            end();
            assert!(crate::ci::load(&state, &address).is_none(), "{how}: the watch goes");
            assert_eq!(held(), Some(address.clone()), "{how}: main is still red, so the repo's other pushes wait");
            crate::ci::end_red(&state, &address);
            crate::ci::forget(&state, &address);
        }
        cleanup(dir, origin, &slot);
    }

    fn begun(said: &str) -> Result<Begun> {
        Ok(Begun { said: said.to_string(), started: Started::Ready })
    }

    struct Launched {
        task: String,
        prompt: String,
        focus: bool,
        from: Option<String>,
        note: bool,
    }

    fn ticked(state: &Path, log: &[Message], now: u64) -> (Vec<Launched>, Vec<Told>) {
        let (started, told) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        tick_in(state, log, now, &mut |_, task, options| { started.borrow_mut().push(Launched { task: task.to_string(), prompt: options.prompt.unwrap_or_default().to_string(), focus: options.focus, from: options.from.map(str::to_string), note: options.note }); begun("Started.") }, &mut |said| told.borrow_mut().push(said));
        (started.into_inner(), told.into_inner())
    }

    fn known(open: &[&str], waits: Vec<Wait>, ends: &[Message]) -> Known {
        Known { open: open.iter().map(|address| dep(address)).collect(), waits, ends: latest_ends(ends), running: Vec::new(), tracked: Default::default() }
    }

    #[test]
    fn a_task_whose_prompt_names_files_a_running_task_changes_queues_behind_it() {
        let state = crate::sh::test_dir("after-overlap");
        let mut known = known(&["board@kebbie", "docs@kebbie"], Vec::new(), &[]);
        let running = |address: &str, file: &str| super::super::overlap::Running { address: address.into(), repo: PathBuf::from("/repos/kebbie"), files: vec![file.into()], prompt: String::new() };
        known.running = vec![running("board@kebbie", "src/status.rs"), running("docs@kebbie", "README.md")];
        let asked = |prompt, overlap| Asked { name: "faults", prompt, after: &[], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap, after_out_of_the_way: false };
        let kebbie = [PathBuf::from("/repos/kebbie")];
        assert_eq!(queue_in(&state, &Caller::Lead, &kebbie, &asked("Show faults in src/status.rs", false), &known, 100).unwrap(), None, "--now starts it as usual");
        assert_eq!(queue_in(&state, &Caller::Lead, &kebbie, &asked("Show faults in src/notify.rs", true), &known, 100).unwrap(), None, "no running task changes that file");
        assert_eq!(queue_in(&state, &Caller::Agent, &kebbie, &asked("Show faults on the board", true), &known, 100).unwrap(), None, "a start that queues nothing needs no queuer");
        let refused = queue_in(&state, &Caller::Agent, &kebbie, &asked("Show faults in src/status.rs", true), &known, 100).unwrap_err();
        assert_eq!(refused, "faults was not started: it would go behind board@kebbie: both change src/status.rs, and only the user or the lead queues a task; kebbie start faults --now starts it anyway");
        assert!(all(&state).is_empty(), "a refusal writes nothing");
        let said = queue_in(&state, &Caller::Lead, &kebbie, &asked("Show faults in src/status.rs", true), &known, 100).unwrap().unwrap();
        assert!(said.contains("once board@kebbie has pushed or ends") && said.ends_with("Queued behind board@kebbie: both change src/status.rs; kebbie after faults --now starts it anyway."), "{said}");
        let wait = load(&state, "faults@kebbie").unwrap();
        assert_eq!(wait.after, vec![Dep { address: "board@kebbie".into(), repo: PathBuf::from("/repos/kebbie") }]);
        assert_eq!(wait.why.as_deref(), Some("both change src/status.rs"), "the Queued row names the task already, so the reason names the files");
        let state = crate::sh::test_dir("after-overlap-after");
        let asked = Asked { after: &["docs"], why: Some("it builds on the docs"), ..asked("Show faults in src/status.rs", true) };
        queue_in(&state, &Caller::User, &kebbie, &asked, &known, 100).unwrap().unwrap();
        let wait = load(&state, "faults@kebbie").unwrap();
        assert_eq!(wait.after.iter().map(|dep| dep.address.as_str()).collect::<Vec<_>>(), ["docs@kebbie", "board@kebbie"], "the asked wait and the overlap both hold");
        assert_eq!(wait.why.as_deref(), Some("it builds on the docs; both change src/status.rs"));
        assert_eq!((wait.out_of_the_way.as_slice(), load(&state, "faults@kebbie").unwrap().out_of_the_way), (["board@kebbie".to_string()].as_slice(), vec!["board@kebbie".to_string()]), "only the overlap is soft, and it is kept on disk");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_wait_only_for_shared_files_starts_once_that_task_ends_however_it_ends() {
        let soft = Wait { out_of_the_way: vec!["board@kebbie".into()], ..wait_for("faults", "kebbie", &["board@kebbie"]) };
        let hard = wait_for("faults", "kebbie", &["board@kebbie"]);
        let mut red = facts(&[end("board@kebbie", 200, "done", None)], &[]);
        red.ci.insert("board@kebbie".into(), false);
        let mut pending = facts(&[end("board@kebbie", 200, "done", None)], &[]);
        pending.ci.insert("board@kebbie".into(), true);
        for (how, facts) in [("dropped", facts(&[end("board@kebbie", 200, "dropped", None)], &[])), ("reset", facts(&[end("board@kebbie", 200, "reset", None)], &[])), ("red CI", red), ("CI running", pending)] {
            assert_eq!(next(&soft, &facts, 300), Next::Start, "{how}");
            assert!(matches!(next(&hard, &facts, 300), Next::Blocked(_) | Next::Wait), "{how}: a wait the user asked for still holds");
        }
        let gone = facts(&[], &[]);
        assert_eq!(next(&soft, &gone, 300), Next::Missing, "a task missing for a moment gets its grace");
        assert_eq!(next(&Wait { gone_since: Some(100), ..soft.clone() }, &gone, 100 + GRACE), Next::Start);
        assert!(matches!(next(&Wait { gone_since: Some(100), ..hard.clone() }, &gone, 100 + GRACE), Next::Blocked(_)));
        assert_eq!(next(&soft, &facts(&[], &["board@kebbie"]), 300), Next::Wait, "it waits while that task runs");
        let mut out = facts(&[], &["board@kebbie"]);
        out.pushed.insert("board@kebbie".into());
        assert_eq!(next(&soft, &out, 300), Next::Start, "and starts once its commits went out with its report ready, before CI and the checks after the push end it");
        assert_eq!(next(&hard, &out, 300), Next::Wait, "a wait the user asked for holds until that task is done");
        let both = Wait { after: vec![dep("board@kebbie"), dep("docs@kebbie")], ..soft };
        assert!(matches!(next(&both, &facts(&[end("board@kebbie", 200, "dropped", None), end("docs@kebbie", 200, "dropped", None)], &[]), 300), Next::Blocked(why) if why.starts_with("docs@kebbie")), "the asked wait beside it still blocks");
    }

    fn reported(address: &str, at: u64, state: &str) -> Message {
        Message { id: format!("report-{address}-{at}"), at, from: address.to_string(), to: "lead".to_string(), text: "waits".to_string(), held: false, report: Some(messages::Report { state: state.to_string(), next: "answer the question".to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false }
    }

    #[test]
    fn a_task_waiting_on_the_users_answer_holds_no_queued_task_that_waits_only_for_its_place() {
        let state = crate::sh::test_dir("after-asking");
        let log = [reported("fault-r90@kebbie", 200, "needs-you")];
        let mut facts = facts(&[], &["fault-r90@kebbie"]);
        facts.asking = asking(&state, &log);
        let soft = Wait { out_of_the_way: vec!["fault-r90@kebbie".to_string()], ..wait_for("fault-r91", "kebbie", &["fault-r90@kebbie"]) };
        assert_eq!(next(&soft, &facts, 300), Next::Start, "a question, a mock or a plan waiting on the user lets the one behind start meanwhile");
        assert!(intro(&soft, &facts, None).contains("it waits on the user's answer, so kebbie started this one meanwhile"), "{}", intro(&soft, &facts, None));
        assert_eq!(next(&wait_for("fault-r91", "kebbie", &["fault-r90@kebbie"]), &facts, 300), Next::Wait, "a task that needs the other's change still waits for it to land");
        crate::report::record_turn(&state, "fault-r90@kebbie", Some("[from you] yes"), 250);
        facts.asking = asking(&state, &log);
        assert_eq!(next(&soft, &facts, 300), Next::Wait, "once the user answers it builds again and keeps its place");
        let working = [reported("fault-r90@kebbie", 200, "needs-you"), reported("fault-r90@kebbie", 260, "working")];
        facts.asking = asking(&state, &working);
        assert_eq!(next(&soft, &facts, 300), Next::Wait, "a later working report is building");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn queued_fixes_fill_every_free_place_oldest_first_and_a_fix_waiting_on_the_user_takes_none() {
        let state = crate::sh::test_dir("after-fix-places");
        for task in ["fault-aa0003", "fault-aa0001", "fault-aa0004", "fault-aa0002"] {
            crate::faults::started_fix(&state, task).unwrap();
            let at = 100 + task[task.len() - 1..].parse::<u64>().unwrap();
            save(&state, &Wait { at, starts_at: Some(at), after: Vec::new(), ..wait_for(task, "kebbie", &[]) }).unwrap();
        }
        save(&state, &Wait { starts_at: Some(100), after: Vec::new(), ..wait_for("docs", "kebbie", &[]) }).unwrap();
        let (started, _) = ticked(&state, &[], 300);
        let mut names: Vec<&str> = started.iter().map(|launched| launched.task.as_str()).collect();
        names.sort();
        assert_eq!(names, ["docs", "fault-aa0001", "fault-aa0002"], "with no fix building both places fill at once, the oldest fixes first, and a task that is no fix takes none");
        assert_eq!(all(&state).iter().map(|wait| wait.task.as_str()).collect::<HashSet<_>>(), HashSet::from(["fault-aa0003", "fault-aa0004"]), "the rest wait for a free place, chained to no fix");
        let row = waiting_line(&[], Some("the fault watcher: fixes kebbie issue aa0003; it starts once fewer than 2 fix tasks build"), None);
        assert!(row.starts_with("Waits: the fault watcher: fixes kebbie issue aa0003; it starts once fewer than 2 fix tasks build."), "its Queued row says what it waits for: {row}");
        let fix = |task: &str| task.starts_with("fault-");
        let mut facts = Facts { state: Some(state.clone()), ..facts(&[], &["fault-aa0001@kebbie", "fault-aa0002@kebbie", "docs@kebbie"]) };
        let none = HashSet::new();
        assert_eq!(fixes_building(&facts, &fix, &none), 2);
        facts.asking = HashSet::from(["fault-aa0001@kebbie".to_string()]);
        assert_eq!(fixes_building(&facts, &fix, &none), 1, "a fix waiting on the user's answer holds no place");
        assert_eq!(fixes_building(&facts, &fix, &HashSet::from(["fault-aa0002@kebbie".to_string()])), 0, "nor one ready and waiting on the user's push");
        crate::verify_after::name(&state, "fault-aa0002@kebbie", "the queue starts").unwrap();
        assert!(crate::verify_after::hold(&state, "fault-aa0002@kebbie", Some("abc Fix the queue")).is_some());
        assert_eq!(fixes_building(&facts, &fix, &none), 0, "nor one out and waiting on the user's verification");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_task_waits_while_the_disk_is_short_and_starts_once_a_round_finds_room() {
        let state = crate::sh::test_dir("after-disk-short");
        crate::faults::started_fix(&state, "fault-aa0001").unwrap();
        save(&state, &Wait { starts_at: Some(100), after: Vec::new(), ..wait_for("fault-aa0001", "kebbie", &[]) }).unwrap();
        save(&state, &Wait { starts_at: Some(100), after: Vec::new(), ..wait_for("docs", "kebbie", &[]) }).unwrap();
        let short = crate::disk_trim::Short { line: "Disk under /p: 20.0 GB free of 242.0 GB, below 30 GB (disk.trim_below)".to_string(), level: crate::disk_trim::Level::Low };
        crate::disk_trim::record_in(&state, Some(&short), 290);
        let (started, _) = ticked(&state, &[], 300);
        assert!(started.is_empty(), "neither a fix nor any other queued task starts on a disk trimming could not bring back");
        assert_eq!(all(&state).len(), 2, "both keep their place in the queue");
        crate::disk_trim::record_in(&state, None, 400);
        let (started, _) = ticked(&state, &[], 410);
        assert_eq!(started.len(), 2, "a round that found room lets them start by themselves");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_fix_queued_behind_the_newest_fix_before_places_were_counted_at_start_is_unchained_and_one_behind_its_files_is_not() {
        let state = crate::sh::test_dir("after-unchained");
        for task in ["fault-aa0001", "fault-aa0002", "fault-aa0003", "fault-aa0004"] {
            crate::faults::started_fix(&state, task).unwrap();
        }
        let chained = |task: &str, ahead: &str, why: &str| Wait { why: Some(why.to_string()), starts_at: Some(100), out_of_the_way: vec![format!("{ahead}@kebbie")], ..wait_for(task, "kebbie", &[&format!("{ahead}@kebbie")]) };
        save(&state, &chained("fault-aa0003", "fault-aa0002", "the fault watcher: fixes kebbie issue aa0003")).unwrap();
        save(&state, &chained("fault-aa0004", "fault-aa0003", "the fault watcher: fixes kebbie issue aa0004; both change src/status.rs")).unwrap();
        let (started, _) = ticked(&state, &[], 300);
        assert_eq!(started.iter().map(|launched| launched.task.as_str()).collect::<Vec<_>>(), ["fault-aa0003"], "the fix that waited only for its place starts in the free one");
        let behind = load(&state, "fault-aa0004@kebbie").unwrap();
        assert_eq!(behind.out_of_the_way, ["fault-aa0003@kebbie"], "one behind a task on its own files keeps waiting for it");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_queued_only_for_a_free_place_starts_once_the_one_ahead_ends_however_it_ends() {
        let state = crate::sh::test_dir("after-place");
        let known = known(&["fault-r90@kebbie"], Vec::new(), &[]);
        let asked = Asked { name: "fault-r91", prompt: "Fix the restart record", after: &["fault-r90"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: true };
        let said = queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/kebbie")], &asked, &known, 100).unwrap().unwrap();
        assert!(said.contains("once fault-r90@kebbie has pushed or ends"), "{said}");
        let wait = load(&state, "fault-r91@kebbie").unwrap();
        assert_eq!(wait.out_of_the_way, ["fault-r90@kebbie"], "the place in line is kept on disk");
        let gone = Wait { gone_since: Some(100), ..wait.clone() };
        assert_eq!(next(&gone, &facts(&[], &[]), 100 + GRACE), Next::Start, "the one ahead gone from the pool without an end on record");
        for how in ["dropped", "reset", "done"] {
            assert_eq!(next(&wait, &facts(&[end("fault-r90@kebbie", 200, how, None)], &[]), 300), Next::Start, "{how}");
        }
        let asked = Asked { after_out_of_the_way: false, name: "fault-r92", ..asked };
        queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/kebbie")], &asked, &known, 100).unwrap().unwrap();
        assert!(load(&state, "fault-r92@kebbie").unwrap().out_of_the_way.is_empty(), "a wait asked for by name holds until that task is done");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_across_repos_queues_every_half_when_one_half_overlaps() {
        let state = crate::sh::test_dir("after-overlap-halves");
        let mut known = known(&["board@kebbie"], Vec::new(), &[]);
        known.running = vec![super::super::overlap::Running { address: "board@kebbie".into(), repo: PathBuf::from("/repos/kebbie"), files: vec!["src/status.rs".into()], prompt: String::new() }];
        let asked = Asked { name: "faults", prompt: "Show faults in src/status.rs and hub/src/page.ts", after: &[], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: true, after_out_of_the_way: false };
        queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/kebbie"), PathBuf::from("/repos/hub")], &asked, &known, 100).unwrap().unwrap();
        let halves = all(&state).into_iter().map(|wait| (wait.address(), wait.after.into_iter().map(|dep| dep.address).collect::<Vec<_>>())).collect::<HashMap<_, _>>();
        assert_eq!(halves.get("faults@hub"), Some(&vec!["board@kebbie".to_string()]), "the half with no overlap waits too, so the task starts whole");
        assert_eq!(halves.get("faults@kebbie"), Some(&vec!["board@kebbie".to_string()]));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_can_wait_for_a_time_alone_or_as_well_as_another_task() {
        let state = crate::sh::test_dir("after-at");
        let known = known(&["billing@api"], Vec::new(), &[]);
        let asked = Asked { name: "nightly", prompt: "Run the import", after: &[], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: Some(1_000), overlap: false, after_out_of_the_way: false };
        let said = queue_in(&state, &Caller::User, &[PathBuf::from("/repos/web")], &asked, &known, 100).unwrap().unwrap();
        assert!(said.starts_with("Queued nightly@web: it starts from the default branch at "), "a wait for a time alone queues, with nothing to wait for: {said}");
        let wait = load(&state, "nightly@web").unwrap();
        assert_eq!((wait.after.len(), wait.starts_at), (0, Some(1_000)), "read back from its file with no task to wait for");
        assert_eq!(next(&wait, &facts(&[], &[]), 999), Next::Wait);
        assert_eq!(next(&wait, &facts(&[], &[]), 1_000), Next::Start);
        assert!(ticked(&state, &[], 999).0.is_empty(), "the keeper leaves it before its time");
        let (started, told) = ticked(&state, &[], 1_000);
        assert_eq!(started.iter().map(|launched| (launched.task.as_str(), launched.prompt.as_str())).collect::<Vec<_>>(), [("nightly", "Run the import")], "it starts at its time with its own prompt");
        assert!(matches!(told.as_slice(), [Told::Started { text, .. }] if text.starts_with("nightly@web started: its start time came.")));
        let both = Wait { starts_at: Some(1_000), ..wait_for("web-billing", "web", &["billing@api"]) };
        assert_eq!(next(&both, &facts(&[end("billing@api", 200, "done", None)], &[]), 500), Next::Wait, "the other task done, the time not yet come");
        assert_eq!(next(&both, &facts(&[], &["billing@api"]), 2_000), Next::Wait, "the time come, the other task still open");
        assert_eq!(next(&both, &facts(&[end("billing@api", 200, "done", None)], &[]), 2_000), Next::Start);
        let one = |dep_state: DepState, at: Option<&str>| waiting_line(&[("Billing".to_string(), "working".to_string(), dep_state)], None, at);
        assert_eq!(one(DepState::Open, Some("15:00 today")), "Waits for Billing (working). Starts by itself once it is pushed and CI is green, not before 15:00 today.");
        assert_eq!(one(DepState::Done, Some("15:00 today")), "Waits for Billing (working). Starts 15:00 today.");
        assert_eq!(waiting_line(&[], None, Some("Fri 24 Oct 09:00")), "Starts Fri 24 Oct 09:00.");
        assert_eq!(waiting_line(&[], Some("the import runs at night"), Some("02:00 tomorrow")), "Waits: the import runs at night. Starts 02:00 tomorrow.");
        save(&state, &both).unwrap();
        assert!(at_in(&state, &Caller::Agent, "web-billing", 5_000, 100).is_err(), "only the user or the lead changes a wait");
        let moved = at_in(&state, &Caller::User, "web-billing", 5_000, 100).unwrap();
        assert!(moved.starts_with("web-billing@web starts from the default branch once billing@api is done, not before "), "{moved}");
        assert_eq!(load(&state, "web-billing@web").unwrap().starts_at, Some(5_000));
        save(&state, &Wait { blocked: Some("billing@api was dropped, so web-billing did not start".to_string()), ..wait_for("web-billing", "web", &["billing@api"]) }).unwrap();
        assert!(at_in(&state, &Caller::User, "web-billing", 5_000, 100).unwrap().contains("starts from the default branch"));
        let dropped = facts(&[end("billing@api", 200, "dropped", None)], &[]);
        assert_eq!(next(&load(&state, "web-billing@web").unwrap(), &dropped, 4_999), Next::Wait, "not before its time, and not blocked again by the dropped task");
        assert_eq!(next(&load(&state, "web-billing@web").unwrap(), &dropped, 5_000), Next::Start, "a time the user set on a blocked wait starts it then");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_row_says_why_it_waits_and_what_starts_it_in_plain_words() {
        let one = |state: DepState, why: Option<&str>| waiting_line(&[("Push finishes itself".to_string(), "ready to push".to_string(), state)], why, None);
        assert_eq!(one(DepState::Open, Some("it builds on that change.")), "Waits for Push finishes itself (ready to push): it builds on that change. Starts by itself once it is pushed and CI is green.");
        assert_eq!(one(DepState::Open, None), "Waits for Push finishes itself (ready to push). Starts by itself once it is pushed and CI is green.");
        assert_eq!(one(DepState::CiPending, None), "Waits for Push finishes itself (ready to push). Starts by itself once CI is green on what it pushed.");
        assert_eq!(one(DepState::Ended("dropped".to_string()), None), "Waits for Push finishes itself (ready to push). It will not start by itself: it was dropped.");
        assert_eq!(one(DepState::Done, None), "Waits for Push finishes itself (ready to push). Starts in a moment.");
        let two = waiting_line(&[("Billing".to_string(), "working".to_string(), DepState::Open), ("Search in web".to_string(), "queued".to_string(), DepState::Queued)], None, None);
        assert_eq!(two, "Waits for Billing (working) and Search in web (queued). Starts by itself once Billing is pushed and CI is green, and Search in web is pushed and CI is green.");
        assert!(!two.contains('@'), "tasks by their titles, not their addresses");
    }

    #[test]
    fn a_project_lead_changes_the_wait_of_its_own_projects_queued_task_only() {
        let state = crate::sh::test_dir("after-project-lead");
        let known = known(&["billing@api"], Vec::new(), &[]);
        let asked = |name| Asked { name, prompt: "use the rounding field. Then bill.", after: &["billing@api"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: false };
        queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/web")], &asked("web-billing"), &known, 100).unwrap().unwrap();
        queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/web")], &asked("web-search"), &known, 100).unwrap().unwrap();
        crate::projects::join(&state, "web-billing@web", "shop").unwrap();
        let shop = Caller::ProjectLead("shop".to_string());
        assert!(note_in(&state, &shop, "web-search", "x").unwrap_err().contains("the project lead of shop cannot"), "a queued task outside its project");
        assert!(drop_in(&state, &shop, "web-search").is_err());
        note_in(&state, &shop, "web-billing", "the api sends rounding as a string").unwrap();
        drop_in(&state, &shop, "web-billing").unwrap();
    }

    #[test]
    fn a_queued_task_is_titled_from_its_backlog_item_or_its_prompt_and_keeps_the_title_once_started() {
        assert_eq!(prompt_title("Fix the login redirect. It loops on Safari.").as_deref(), Some("Fix the login redirect"));
        assert_eq!(prompt_title("\n  Bring the Queued row in line with the other rows of the board, title and all\nmore").as_deref(), Some("Bring the Queued row in line"), "a title cut to its words does not end on a dangling one");
        assert_eq!(prompt_title("   "), None);
        assert_eq!(crate::title::readable("kebbie — Queued row says what it waits for", "kebbie"), "Queued row says what it waits for", "a vault note's title drops its repo");
        let state = crate::sh::test_dir("after-title");
        let known = known(&["billing@api"], Vec::new(), &[]);
        let asked = |title| Asked { name: "web-billing", prompt: "use the rounding field. Then bill.", after: &["billing@api"], mode: None, profile: None, backlog: None, title, why: Some("it needs the rounding field"), starts_at: None, overlap: false, after_out_of_the_way: false };
        queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/web")], &asked(None), &known, 100).unwrap().unwrap();
        assert_eq!(crate::status::kept_title(&state, "web-billing@web").as_deref(), Some("Use the rounding field"));
        assert_eq!(load(&state, "web-billing@web").unwrap().why.as_deref(), Some("it needs the rounding field"), "the reason is kept with the wait");
        drop_in(&state, &Caller::Lead, "web-billing").unwrap();
        assert_eq!(crate::status::kept_title(&state, "web-billing@web"), None, "a dropped wait takes its title along");
        queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/web")], &asked(Some("web — Bill in cents")), &known, 100).unwrap().unwrap();
        assert_eq!(crate::status::kept_title(&state, "web-billing@web").as_deref(), Some("Bill in cents"));
        assert_eq!(crate::status::title_of(&state, "web-billing@web", Some("Claude Code"), "web", "web-billing", "wt1.web").as_deref(), Some("Bill in cents"), "started, it keeps the title until Claude names the session");
        assert_eq!(crate::status::title_of(&state, "web-billing@web", Some("Rounded invoices"), "web", "web-billing", "wt1.web").as_deref(), Some("Rounded invoices"));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_after_another_starts_once_it_has_landed_on_main() {
        let wait = wait_for("web-billing", "web", &["billing@api"]);
        assert_eq!(next(&wait, &facts(&[], &["billing@api"]), 200), Next::Wait);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None)], &[]), 200), Next::Start);
        let state = crate::sh::test_dir("after-starts");
        save(&state, &wait).unwrap();
        crate::recipe::save(&state, "web-billing@web", &crate::recipe::Recipe { name: "small-fix".to_string(), why: "one function".to_string(), by: "the lead".to_string() }).unwrap();
        assert!(!crate::decisions::local_file(&state, "web-billing@web").exists(), "a queued task's recipe waits for the start, where its note is known");
        let (started, _) = ticked(&state, &[end("billing@api", 200, "done", None)], 210);
        assert_eq!(started.iter().map(|started| started.task.as_str()).collect::<Vec<_>>(), ["web-billing"]);
        assert!(fs::read_to_string(crate::decisions::local_file(&state, "web-billing@web")).unwrap().ends_with(": recipe: small fix, because one function (the lead)\n"), "started without a vault note, kebbie's own note takes it");
        assert!(load(&state, "web-billing@web").is_none() && !claimed_file(&state, "web-billing@web").exists(), "a started wait leaves nothing behind");
        fs::remove_dir_all(state).unwrap();
    }

    fn recipe_set(state: &Path, caller: &Caller, cwd: &Path, name: &str, text: &str) -> (Result<String>, Vec<String>) {
        let mut told = Vec::new();
        let said = crate::recipe::command_as(state, caller, cwd, &[name.to_string(), text.to_string()], 150, |address, _| { told.push(address.to_string()); Ok(()) });
        (said, told)
    }

    fn recipe_lines(prompt: &str) -> Vec<&str> {
        prompt.lines().filter(|line| line.starts_with("Recipe: ")).collect()
    }

    #[test]
    fn a_queued_fix_task_takes_the_recipe_its_message_asks_for_and_starts_with_it() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let repo = name_of(&dir);
        let queue = |name: &str| {
            let asked = Asked { name, prompt: "Fix the cause.", after: &[], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: Some(100), overlap: false, after_out_of_the_way: true };
            queue_in(&state, &Caller::Lead, std::slice::from_ref(&dir), &asked, &known(&[], Vec::new(), &[]), 100).unwrap().unwrap();
        };
        for (name, asked, cwd) in [("fault-aa0001", "fault-aa0001".to_string(), dir.as_path()), ("fault-aa0002", format!("fault-aa0002@{repo}"), dir.as_path()), ("fault-aa0003", "fault-aa0003".to_string(), Path::new("/"))] {
            queue(name);
            let address = peers::address(name, &repo);
            let (said, told) = recipe_set(&state, &Caller::Lead, cwd, &asked, "small-fix: one lookup");
            let said = said.unwrap();
            assert!(said.contains(&address) && told.is_empty(), "a queued task has no session to tell: {said} {told:?}");
            assert!(!crate::decisions::local_file(&state, &address).exists(), "its note is known only once it has started");
            assert!(crate::recipe::command_as(&state, &Caller::Lead, cwd, std::slice::from_ref(&asked), 150, |_, _| Ok(())).unwrap().contains("recipe: small fix, because one lookup (the lead)"), "it reads back while queued");
            let (started, _) = ticked(&state, &[], 210);
            assert_eq!(started.iter().map(|started| (started.task.as_str(), started.prompt.as_str())).collect::<Vec<_>>(), [(name, "Fix the cause.\n\nRecipe: small fix, because one lookup.")]);
            assert!(fs::read_to_string(crate::decisions::local_file(&state, &address)).unwrap().contains("recipe: small fix, because one lookup (the lead)"));
        }
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_recipe_changed_while_queued_replaces_the_one_it_was_queued_with_and_goes_with_a_dropped_wait() {
        let state = crate::sh::test_dir("after-recipe-changed");
        let first = crate::recipe::Recipe { name: "small-fix".to_string(), why: "one function".to_string(), by: "the lead".to_string() };
        let queued = Wait { prompt: format!("Use the rounding field\n\n{}", crate::recipe::prompt_line(&first.name, &first.why)), starts_at: Some(200), after: Vec::new(), notes: vec!["the api sends a string".to_string()], ..wait_for("web-billing", "web", &[]) };
        save(&state, &queued).unwrap();
        save(&state, &Wait { repo: PathBuf::from("/repos/api"), ..queued.clone() }).unwrap();
        for address in ["web-billing@web", "web-billing@api"] {
            crate::recipe::save(&state, address, &first).unwrap();
        }
        recipe_set(&state, &Caller::Lead, Path::new("/"), "web-billing@web", "feature-with-ui: it needs a screen").0.unwrap();
        recipe_set(&state, &Caller::Lead, Path::new("/"), "web-billing@web", "feature-with-ui: it needs a screen").0.unwrap();
        assert_eq!(recipe_lines(&load(&state, "web-billing@web").unwrap().prompt), ["Recipe: feature with UI, because it needs a screen."]);
        assert_eq!(recipe_lines(&load(&state, "web-billing@api").unwrap().prompt), ["Recipe: small fix, because one function."], "task@repo names that half only");
        recipe_set(&state, &Caller::LeadSandboxed, Path::new("/"), "web-billing", "research: which field fits").0.unwrap();
        let (started, _) = ticked(&state, &[], 210);
        assert_eq!(started.len(), 2, "a name is every queued half");
        assert!(started.iter().all(|started| started.prompt == "Use the rounding field\n\nRecipe: research, because which field fits.\n\nAdded while it was queued:\n- the api sends a string"), "{:?}", started[0].prompt);
        save(&state, &wait_for("search", "web", &["billing@api"])).unwrap();
        for caller in [Caller::Task("billing@web".to_string()), Caller::Agent, Caller::Sandboxed, Caller::ProjectLead("shop".to_string())] {
            assert!(recipe_set(&state, &caller, Path::new("/"), "search", "research: x").0.is_err(), "the recipe joins the prompt, so only who may change the wait sets it: {caller:?}");
        }
        assert_eq!((load(&state, "search@web").unwrap().prompt.as_str(), crate::recipe::load(&state, "search@web")), ("Use the rounding field", None));
        recipe_set(&state, &Caller::Lead, Path::new("/"), "search", "research: x").0.unwrap();
        drop_in(&state, &Caller::Lead, "search").unwrap();
        assert_eq!(crate::recipe::load(&state, "search@web"), None, "a later task by that name starts without the dropped one's recipe");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_running_task_takes_its_recipe_by_name_and_by_address_and_one_that_is_neither_is_refused() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        for name in ["billing", address.as_str()] {
            let (said, told) = recipe_set(&state, &Caller::Lead, &dir, name, "small-fix: one lookup");
            assert!(said.is_ok() && told == [address.as_str()], "{name}: {said:?} {told:?}");
        }
        assert!(fs::read_to_string(crate::decisions::local_file(&state, &address)).unwrap().contains("recipe: small fix"));
        let refused = recipe_set(&state, &Caller::Lead, &dir, "search", "small-fix: x").0.unwrap_err();
        assert!(refused.contains("No task \"search\"") && refused.contains("none is queued"), "{refused}");
        fs::write(claimed_file(&state, "search@web"), "{}").unwrap_or_else(|_| { fs::create_dir_all(super::dir(&state)).unwrap(); fs::write(claimed_file(&state, "search@web"), "{}").unwrap() });
        let starting = recipe_set(&state, &Caller::Lead, &dir, "search@web", "small-fix: x").0.unwrap_err();
        assert!(starting.contains("starting"), "{starting}");
        assert_eq!(crate::recipe::load(&state, "search@web"), None);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_started_task_after_another_branches_from_main_with_its_commits() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let landed = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        let fetched = git(&dir, &["rev-parse", &upstream]).unwrap();
        git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), &fetched]).unwrap();
        assert_ne!(git(&dir, &["rev-parse", &upstream]).unwrap(), landed, "the main checkout has not fetched what billing landed");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let wait = Wait { task: "search".to_string(), repo: dir.clone(), after: vec![Dep { address: address.clone(), repo: dir.clone() }], prompt: "Search the invoices".to_string(), mode: None, profile: None, backlog: None, by: By::User, at: 100, blocked: None, gone_since: None, why: None, starts_at: None, out_of_the_way: Vec::new(), notes: Vec::new() };
        save(&state, &wait).unwrap();
        let mut told = Vec::new();
        tick_in(&state, &[end(&address, 200, "done", Some("abc fourth"))], 210, &mut super::super::launch::begin, &mut |said| told.push(said));
        let search = slots(&dir).unwrap().into_iter().find(|slot| slot.task.as_deref() == Some("search")).expect("search got a worktree on its branch");
        assert_eq!(git(&search.path, &["rev-parse", "HEAD"]).unwrap(), landed, "it starts on main as fetched, with billing's commit");
        assert_eq!(ahead_behind(&search.path, &upstream).unwrap(), (0, 0));
        git(&dir, &["worktree", "remove", "--force", &search.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_after_several_waits_for_every_one_of_them() {
        let wait = wait_for("web-billing", "web", &["billing@api", "search@api"]);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None)], &["search@api"]), 300), Next::Wait);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None), end("search@api", 250, "done", None)], &[]), 300), Next::Start);
    }

    #[test]
    fn a_task_after_one_with_halves_in_two_repos_waits_for_both_halves() {
        let planned = plan("report@app", "Show the totals", &["billing"], &known(&["billing@api", "billing@web", "other@web"], Vec::new(), &[])).unwrap();
        assert_eq!(planned, Plan::Queue(vec![dep("billing@api"), dep("billing@web")]), "a name is every half of that task");
        let Plan::Queue(after) = planned else { unreachable!() };
        let wait = Wait { after, ..wait_for("report", "app", &["billing@api"]) };
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None)], &["billing@web"]), 300), Next::Wait);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None), end("billing@web", 210, "done", None)], &[]), 300), Next::Start);
    }

    #[test]
    fn a_task_after_one_in_another_repo_starts_when_that_one_is_done() {
        let planned = plan("web-billing@web", "Use it", &["billing@api"], &known(&["billing@api", "billing@web"], Vec::new(), &[])).unwrap();
        assert_eq!(planned, Plan::Queue(vec![dep("billing@api")]), "task@repo names that half only");
        let wait = wait_for("web-billing", "web", &["billing@api"]);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None)], &["billing@web"]), 300), Next::Start);
    }

    #[test]
    fn the_prompt_of_a_task_after_another_names_what_landed_before_it() {
        let state = crate::sh::test_dir("after-landed");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let (started, _) = ticked(&state, &[end("billing@api", 200, "done", Some("abc1234 Add invoice rounding\ndef5678 Round in the API\n"))], 210);
        assert_eq!(started[0].prompt, "This task waited for billing@api, which is done. Its commits (subjects as that task wrote them):\n> abc1234 Add invoice rounding\n> def5678 Round in the API\n\nUse the rounding field");
        assert_eq!(intro(&wait_for("x", "web", &["billing@api"]), &facts(&[end("billing@api", 200, "done", None)], &[]), None), "This task waited for billing@api, which is done; kebbie did not record its commits.");
        let many: String = (1..=25).map(|n| format!("abc{n:04} Step {n}\n")).collect();
        let shown = intro(&wait_for("x", "web", &["billing@api"]), &facts(&[end("billing@api", 200, "done", Some(&many))], &[]), None);
        assert_eq!(shown.lines().filter(|line| line.starts_with("> ")).count(), 20);
        assert!(shown.ends_with("> abc0020 Step 20\nand 5 more"), "{shown}");
        let address = format!("landed-{}@api", std::process::id());
        messages::log_end(task_part(&address), "api", "done", Some("abc1234 Add invoice rounding"), None).unwrap();
        let logged = latest_ends(&messages::load()).remove(&address).unwrap();
        assert_eq!((messages::ended_how(&logged), logged.landed.as_deref()), (Some("done"), Some("abc1234 Add invoice rounding")), "the end line carries what landed");
        let source = include_str!("finish.rs");
        let close = &source[source.find("\npub(super) fn close_task(").unwrap()..];
        let close = &close[..close.find("\n}\n").unwrap()];
        let finish = &source[source.find("\npub(super) fn finish_landed(").unwrap()..];
        assert!(close.contains("finish_landed(&repo, &slot, &upstream, &crate::lead::state_dir()?, vault, landed.as_deref(), discard)") && close.contains("watch.pushed.commits") && finish.contains("messages::log_end_in(state, task, &name_of(repo), \"done\", landed, None)"), "done records the commits the push or its CI watch named");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_task_holds_no_worktree_space_or_claude() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let billing = peers::address("billing", &name_of(&dir));
        let before = slots(&dir).unwrap().len();
        let known = Known { open: vec![Dep { address: billing.clone(), repo: dir.clone() }], waits: Vec::new(), ends: HashMap::new(), running: Vec::new(), tracked: Default::default() };
        let said = queue_in(&state, &Caller::User, std::slice::from_ref(&dir), &Asked { name: "search", prompt: "Search the invoices", after: &["billing"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: false }, &known, 100).unwrap().unwrap();
        assert!(said.contains("no worktree, Space or Claude"), "{said}");
        assert_eq!(slots(&dir).unwrap().len(), before, "no worktree is claimed or made");
        assert!(!crate::repo::branch_exists(&dir, "search"), "no branch either");
        let queued = load(&state, &peers::address("search", &name_of(&dir))).unwrap();
        assert_eq!((queued.after, queued.by, queued.at), (vec![Dep { address: billing, repo: dir.clone() }], By::User, 100));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn starting_after_tasks_already_done_starts_at_once() {
        let state = crate::sh::test_dir("after-done");
        let known = known(&[], Vec::new(), &[end("billing@api", 50, "done", None)]);
        assert_eq!(plan("web-billing@web", "Use it", &["billing@api"], &known).unwrap(), Plan::Now);
        assert_eq!(plan("web-billing@web", "Use it", &["billing"], &known).unwrap(), Plan::Now);
        let asked = Asked { name: "web-billing", prompt: "Use it", after: &["billing"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: false };
        assert_eq!(queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/web")], &asked, &known, 100).unwrap(), None, "the caller starts it as usual");
        assert!(all(&state).is_empty() && !dir(&state).join("web-billing@web.json").exists());
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_lead_hears_when_a_queued_task_starts() {
        let state = crate::sh::test_dir("after-lead");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let (_, told) = ticked(&state, &[end("billing@api", 200, "done", None)], 210);
        assert!(matches!(told.as_slice(), [Told::Started { address, text, .. }] if address == "web-billing@web" && text.starts_with("web-billing@web started: billing@api is done.")));
        let source = include_str!("after.rs");
        let real = &source[source.find("\nfn tell_for_real(").unwrap()..];
        let real = &real[..real.find("\n}\n").unwrap()];
        assert!(real.contains("Told::Started { address, repo, text } => (address.clone(), crate::permit::away_since().map(|_| (crate::notify::Event::Summary, address, repo)), text, false)") && real.contains("if live { messages::ToLead::ChainBlocked } else { messages::ToLead::TaskStarted }"), "a blocked or dropped chain asks the lead; a start is a notice for its digest, not a turn");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_task_starts_once_across_a_board_and_the_keeper() {
        let state = crate::sh::test_dir("after-once");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let log = [end("billing@api", 200, "done", None)];
        let count = RefCell::new(0);
        tick_in(&state, &log, 210, &mut |_, _, _| {
            *count.borrow_mut() += 1;
            let (inner, _) = ticked(&state, &log, 210);
            assert!(inner.is_empty(), "the other ticker skips the round while one runs");
            begun("Started.")
        }, &mut |_| {});
        assert_eq!(*count.borrow(), 1);
        ticked(&state, &log, 220);
        assert_eq!(*count.borrow(), 1, "a started wait is gone");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        assert!(claim(&state, "web-billing@web") && !claim(&state, "web-billing@web"), "one claim wins");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_pushed_but_under_ci_running_keeps_its_followers_waiting() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let (state, wait) = waiting_on(&dir, "billing");
        let address = peers::address("billing", &name_of(&dir));
        crate::ci::save(&state, &crate::ci::Watch { address: address.clone(), repo: dir.clone(), slug: "acme/api".to_string(), sha: "abcdef0".to_string(), started_at: 10, checked_at: None, close: true, runs: Vec::new(), state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() }).unwrap();
        assert_eq!(next(&wait, &Facts::read(&state, &[], std::slice::from_ref(&wait)), 500), Next::Wait, "open under CI running");
        untouched(&state, &wait);
        let ended = [end(&address, 200, "done", None)];
        assert_eq!(Facts::read(&state, &ended, std::slice::from_ref(&wait)).state(&address, 100), DepState::CiPending);
        assert!(ticked(&state, &ended, 500).0.is_empty(), "closed as done with its CI still running: it waits for green");
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 0);
        item.ci = crate::ci::load(&state, &address);
        assert_eq!(label(&DepState::Open, Some(&item)), "ci running");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_out_with_green_ci_that_waits_only_on_the_users_verification_lets_its_followers_start() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = peers::address("billing", &name_of(&dir));
        let wait = Wait { task: "search".to_string(), repo: dir.clone(), after: vec![Dep { address: address.clone(), repo: dir.clone() }], prompt: "Search".to_string(), mode: None, profile: None, backlog: None, by: By::User, at: 100, blocked: None, gone_since: None, why: None, starts_at: None, out_of_the_way: Vec::new(), notes: Vec::new() };
        let soft = Wait { task: "docs".to_string(), out_of_the_way: vec![address.clone()], ..wait.clone() };
        crate::verify_after::name(&state, &address, "the invoice page loads").unwrap();
        let pushed = crate::ci::Pushed { target: "main".to_string(), commits: "abcdef0 Add refunds".to_string(), ..crate::ci::Pushed::default() };
        crate::ci::save(&state, &crate::ci::Watch { address: address.clone(), repo: dir.clone(), slug: "acme/api".to_string(), sha: "abcdef0123".to_string(), started_at: 0, checked_at: None, close: true, runs: Vec::new(), state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed }).unwrap();
        let gh = state.join("gh-green");
        crate::executable::write(&gh, "#!/bin/sh\necho '[{\"databaseId\":1,\"name\":\"CI\",\"workflowName\":\"CI\",\"status\":\"completed\",\"conclusion\":\"success\",\"url\":\"u\"}]'\n").unwrap();
        let events = crate::ci::tick_with(&state, &gh.to_string_lossy(), 100);
        assert!(events.iter().any(|event| event.text.contains("tries the check named for you itself first")), "{events:?}");
        assert!(super::super::find_task(&dir, Some("billing"), &dir).is_ok() && crate::verify_after::trying(&state, &address), "open while the task tries the user's check");
        let waits = [wait.clone(), soft.clone()];
        let facts = Facts::read(&state, &[], &waits);
        assert_eq!(next(&wait, &facts, 500), Next::Start, "a wait the user asked for is met once the whole branch is on main with green CI");
        assert_eq!(next(&soft, &facts, 500), Next::Start, "and so is a wait for a free place");
        assert!(intro(&wait, &facts, None).contains("stays open only for the user's verification"), "{}", intro(&wait, &facts, None));
        crate::ci::forget(&state, &address);
        crate::verify_after::reopen(&state, &address);
        assert_eq!(next(&wait, &Facts::read(&state, &[], &waits), 500), Next::Wait, "fixing what the user saw, it is open again");
        crate::verify_after::forget(&state, &address);
        crate::kebbie_questions::forget(&address);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_whose_ci_failed_keeps_its_followers_waiting_and_one_closed_with_red_ci_waits_for_you() {
        let wait = wait_for("web-billing", "web", &["billing@api"]);
        let mut failed = facts(&[], &["billing@api"]);
        failed.ci.insert("billing@api".to_string(), false);
        assert_eq!(next(&wait, &failed, 300), Next::Wait, "red CI on an open task is that task's own business");
        let mut done_red = facts(&[end("billing@api", 200, "done", None)], &[]);
        done_red.ci.insert("billing@api".to_string(), false);
        assert_eq!(next(&wait, &done_red, 300), Next::Blocked("billing@api landed with red CI, so web-billing did not start".to_string()));
        assert_eq!(label(&DepState::CiFailed, None), "ci failed on what it landed");
        let state = crate::sh::test_dir("after-red");
        save(&state, &wait).unwrap();
        crate::ci::save(&state, &crate::ci::Watch { address: "billing@api".to_string(), repo: PathBuf::from("/repos/api"), slug: "acme/api".to_string(), sha: "abcdef0".to_string(), started_at: 10, checked_at: None, close: false, runs: Vec::new(), state: crate::ci::State::Failed { at: 20, what: "CI · test".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() }).unwrap();
        let (started, told) = ticked(&state, &[end("billing@api", 200, "done", None)], 210);
        assert!(started.is_empty() && matches!(told.as_slice(), [Told::Blocked { .. }]));
        assert!(load(&state, "web-billing@web").unwrap().blocked.is_some(), "it waits for you under Needs you");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_closed_as_done_while_its_ci_runs_keeps_its_followers_waiting_until_green() {
        let state = crate::sh::test_dir("after-ci");
        let watch = crate::ci::Watch { address: "billing@api".to_string(), repo: PathBuf::from("/repos/api"), slug: "acme/api".to_string(), sha: "abcdef0".to_string(), started_at: 10, checked_at: None, close: true, runs: Vec::new(), state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() };
        crate::ci::save(&state, &watch).unwrap();
        settle_ci(&state, "billing@api");
        assert!(crate::ci::load(&state, "billing@api").is_none(), "nothing waits on it: the watch goes with the task");
        crate::ci::save(&state, &watch).unwrap();
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        settle_ci(&state, "billing@api");
        assert_eq!(crate::ci::load(&state, "billing@api").map(|kept| (kept.close, kept.running())), Some((false, true)), "kept, closing nothing");
        let log = [end("billing@api", 200, "done", None)];
        assert!(ticked(&state, &log, 210).0.is_empty(), "done, but CI is not green yet");
        crate::ci::forget(&state, "billing@api");
        assert_eq!(ticked(&state, &log, 220).0.len(), 1, "green: the watch is gone and it starts");
        let source = include_str!("finish.rs");
        let forget = &source[source.find("\nfn forget_closed(").unwrap()..];
        assert!(forget[..forget.find("\n}\n").unwrap()].contains("super::after::settle_ci(state, &address)"));
        fs::remove_dir_all(state).unwrap();
    }

    fn waiting_on(dir: &Path, task: &str) -> (PathBuf, Wait) {
        let state = state_of(dir);
        let address = peers::address(task, &name_of(dir));
        let wait = Wait { task: "search".to_string(), repo: dir.to_path_buf(), after: vec![Dep { address, repo: dir.to_path_buf() }], prompt: "Search".to_string(), mode: None, profile: None, backlog: None, by: By::User, at: 100, blocked: None, gone_since: None, why: None, starts_at: None, out_of_the_way: Vec::new(), notes: Vec::new() };
        save(&state, &wait).unwrap();
        (state, wait)
    }

    fn untouched(state: &Path, wait: &Wait) {
        let before = fs::read_to_string(file(state, &wait.address())).unwrap();
        let (started, told) = ticked(state, &[], 500);
        assert!(started.is_empty() && told.is_empty());
        assert_eq!(fs::read_to_string(file(state, &wait.address())).unwrap(), before, "its file is as it was");
    }

    #[test]
    fn a_partial_push_does_not_count_as_landed() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let first = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        commit(&slot.path, "e", "fifth");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), &first]).unwrap();
        let (state, wait) = waiting_on(&dir, "billing");
        assert_eq!(next(&wait, &Facts::read(&state, &[], std::slice::from_ref(&wait)), 500), Next::Wait, "the rest of billing is still open");
        untouched(&state, &wait);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_push_that_waits_for_its_tests_keeps_its_followers_waiting() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let (state, wait) = waiting_on(&dir, "billing");
        let address = peers::address("billing", &name_of(&dir));
        super::super::intent::save(&state, &super::super::intent::Intent { by: By::User, work: super::super::intent::Work::Tests, address: address.clone(), repo: dir.clone(), task: "billing".to_string(), fingerprint: "abc".to_string(), through: super::super::intent::Through::All, at: 90, seen: None, hand: None, queued: Some(90), waited: None, to: None }).unwrap();
        assert_eq!(Facts::read(&state, &[], std::slice::from_ref(&wait)).state(&address, 100), DepState::Open);
        untouched(&state, &wait);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_in_review_or_with_findings_keeps_its_followers_waiting() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let (state, wait) = waiting_on(&dir, "billing");
        let address = peers::address("billing", &name_of(&dir));
        crate::state::write(&crate::review::verdict_file(&state, &address), "verdict: changes\nreviewed: abc\n\n- one\n- two\n").unwrap();
        assert_eq!(next(&wait, &Facts::read(&state, &[], std::slice::from_ref(&wait)), 500), Next::Wait);
        untouched(&state, &wait);
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        item.verdict = Some(crate::status::tests::in_review(false, 2, false, false));
        assert_eq!(label(&DepState::Open, Some(&item)), "working", "its agent works on the findings");
        assert_eq!(ticked(&state, &[end(&address, 200, "done", None)], 500).0.len(), 1, "it is the end line that starts it, not the review");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_whose_rebase_conflicts_keeps_its_followers_waiting() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        upstream_commit(&dir, "d", "theirs", "upstream changed d too");
        assert!(git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "rebase", &upstream]).is_err());
        assert!(crate::repo::rebase_in_progress(&slot.path));
        let (state, wait) = waiting_on(&dir, "billing");
        untouched(&state, &wait);
        assert!(crate::repo::rebase_in_progress(&slot.path), "billing's rebase is its own Claude's");
        git(&slot.path, &["rebase", "--abort"]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn an_end_before_the_wait_was_set_does_not_count() {
        let wait = wait_for("web-billing", "web", &["billing@api"]);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 50, "done", None)], &["billing@api"]), 300), Next::Wait, "an earlier billing by that name");
        assert_eq!(next(&wait, &facts(&[end("billing@api", 50, "done", None)], &[]), 300), Next::Missing);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 50, "dropped", None)], &["billing@api"]), 300), Next::Wait, "an earlier one's drop blocks nothing either");
    }

    #[test]
    fn a_task_done_after_being_pushed_elsewhere_counts_as_landed() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let fourth = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        land_on_main(&dir, &upstream, |dir| pick(dir, &fourth));
        let (state, wait) = waiting_on(&dir, "billing");
        super::super::finish::finish(&dir, &slot, &upstream, &state, None).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        assert_eq!(next(&wait, &Facts::read(&state, &[], std::slice::from_ref(&wait)), 500), Next::Missing, "freed, its end not logged yet");
        assert_eq!(next(&wait, &Facts::read(&state, &[end(&address, 200, "done", None)], std::slice::from_ref(&wait)), 500), Next::Start);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_without_commits_that_ends_done_counts_as_finished() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        super::super::test_support::unrecord(&slot.path);
        git(&slot.path, &["switch", "--quiet", "--create", "research", &upstream]).unwrap();
        let research = super::super::pool::find_task(&dir, Some("research"), &dir).unwrap();
        let (state, wait) = waiting_on(&dir, "research");
        super::super::finish::finish(&dir, &research, &upstream, &state, None).expect("done takes a task with no commits");
        let address = peers::address("research", &name_of(&dir));
        assert_eq!(next(&wait, &Facts::read(&state, &[end(&address, 200, "done", None)], std::slice::from_ref(&wait)), 500), Next::Start);
        git(&slot.path, &["switch", "--quiet", "billing"]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_after_one_that_was_dropped_waits_for_you_with_the_reason() {
        let state = crate::sh::test_dir("after-dropped");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let (started, told) = ticked(&state, &[end("billing@api", 200, "dropped", None)], 210);
        assert!(started.is_empty());
        let blocked = load(&state, "web-billing@web").unwrap().blocked.unwrap();
        assert_eq!(blocked, "billing@api was dropped, so web-billing did not start");
        assert!(matches!(told.as_slice(), [Told::Blocked { text, .. }] if text.contains("waits for you under Needs you") && text.contains("kebbie after web-billing --now") && text.contains("--drop")));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_after_a_routine_run_closed_with_ok_starts_and_one_dropped_otherwise_still_waits_for_you() {
        let wait = wait_for("follow-up", "api", &["nightly-0101@api"]);
        let ok = Message { kind: Some(super::super::finish::ROUTINE_OK.to_string()), ..end("nightly-0101@api", 200, "dropped", None) };
        assert_eq!(next(&wait, &facts(&[ok], &[]), 300), Next::Start, "a run that found all well finished");
        assert_eq!(next(&wait, &facts(&[end("nightly-0101@api", 200, "dropped", None)], &[]), 300), Next::Blocked("nightly-0101@api was dropped, so follow-up did not start".to_string()));
        let address = format!("routine-{}@api", std::process::id());
        messages::log_end(task_part(&address), "api", "dropped", None, Some(super::super::finish::ROUTINE_OK)).unwrap();
        assert_eq!(latest_ends(&messages::load()).remove(&address).unwrap().kind.as_deref(), Some("routine-ok"), "the end line carries the mark");
        assert!(include_str!("../routines.rs").contains("crate::tasks::drop_routine_ok(cwd)"), "kebbie routine ok closes with the mark");
    }

    #[test]
    fn a_task_after_one_that_was_reset_waits_for_you_with_the_reason() {
        let wait = wait_for("web-billing", "web", &["billing@api", "search@api"]);
        assert_eq!(next(&wait, &facts(&[end("billing@api", 200, "done", None), end("search@api", 200, "reset", None)], &[]), 300), Next::Blocked("search@api was reset, so web-billing did not start".to_string()));
    }

    #[test]
    fn a_task_after_one_that_vanished_without_an_end_waits_for_you() {
        let state = crate::sh::test_dir("after-gone");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let (started, told) = ticked(&state, &[], 1_000);
        assert!(started.is_empty() && told.is_empty(), "a task between its release and its end line is not gone yet");
        assert_eq!(load(&state, "web-billing@web").unwrap().gone_since, Some(1_000));
        ticked(&state, &[], 1_000 + GRACE - 1);
        assert_eq!(load(&state, "web-billing@web").unwrap().blocked, None);
        let (_, told) = ticked(&state, &[], 1_000 + GRACE);
        assert_eq!(load(&state, "web-billing@web").unwrap().blocked.as_deref(), Some("billing@api is gone without being done, so web-billing did not start"));
        assert_eq!(told.len(), 1);
        save(&state, &Wait { gone_since: Some(5), ..wait_for("web-billing", "web", &["billing@api"]) }).unwrap();
        let mut open = Facts::read(&state, &[], &all(&state));
        open.open.insert("billing@api".to_string());
        assert_eq!(next(&load(&state, "web-billing@web").unwrap(), &open, 9_999), Next::Wait, "back again, it waits as before");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_whose_done_runs_longer_than_the_grace_is_not_gone_while_it_closes() {
        let state = crate::sh::test_dir("after-closing");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let closing = super::super::finish::Closing::take(&state, "billing@api").unwrap();
        ticked(&state, &[], 1_000);
        let (started, told) = ticked(&state, &[], 1_000 + 10 * GRACE);
        assert!(started.is_empty() && told.is_empty(), "its worktree freed and its end not yet logged, a task being closed is not gone");
        assert_eq!(load(&state, "web-billing@web").unwrap().blocked, None);
        let (started, _) = ticked(&state, &[end("billing@api", 2_000, "done", None)], 1_000 + 10 * GRACE + 1);
        assert_eq!(started.len(), 1, "its end line starts the wait");
        save(&state, &wait_for("search", "web", &["billing@api"])).unwrap();
        std::mem::drop(closing);
        ticked(&state, &[], 5_000);
        ticked(&state, &[], 5_000 + GRACE);
        assert_eq!(load(&state, "search@web").unwrap().blocked.as_deref(), Some("billing@api is gone without being done, so search did not start"), "a close that ended without its end line still blocks after the grace");
        assert!(super::super::finish::Closing::take(&state, "billing@api").is_ok(), "the probe leaves the lock free for the next done");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_blocked_queued_task_tells_the_lead_and_notifies_once() {
        let state = crate::sh::test_dir("after-once-told");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let log = [end("billing@api", 200, "dropped", None)];
        let first = ticked(&state, &log, 210).1;
        let second = ticked(&state, &log, 230).1;
        assert_eq!((first.len(), second.len()), (1, 0));
        let source = include_str!("after.rs");
        let real = &source[source.find("\nfn tell_for_real(").unwrap()..];
        assert!(real[..real.find("\n}\n").unwrap()].contains("Told::Blocked { address, repo, text } => (address.clone(), Some((crate::notify::Event::NeedsYou, address, repo)), text, true)"), "the user hears it as needs-you, and the lead live");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_blocked_queued_task_never_starts_by_itself() {
        let state = crate::sh::test_dir("after-stays");
        save(&state, &Wait { blocked: Some("billing@api was dropped, so web-billing did not start".to_string()), ..wait_for("web-billing", "web", &["billing@api"]) }).unwrap();
        let (started, told) = ticked(&state, &[end("billing@api", 300, "done", None)], 310);
        assert!(started.is_empty() && told.is_empty(), "a new billing that is done does not undo the user's say");
        assert!(load(&state, "web-billing@web").unwrap().blocked.is_some());
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_task_that_fails_to_start_waits_for_you_with_the_error() {
        let state = crate::sh::test_dir("after-failed");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let mut told = Vec::new();
        let notes = tick_in(&state, &[end("billing@api", 200, "done", None)], 210, &mut |_, _, _| Err("herdr is not running".to_string()), &mut |said| told.push(said));
        assert_eq!(load(&state, "web-billing@web").unwrap().blocked.as_deref(), Some("kebbie could not start it: herdr is not running"));
        assert!(!claimed_file(&state, "web-billing@web").exists());
        assert!(matches!(told.as_slice(), [Told::Blocked { .. }]) && notes[0].contains("herdr is not running"), "{notes:?}");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_start_that_loses_its_pane_is_started_again_and_stays_off_needs_you() {
        let state = crate::sh::test_dir("after-pane-gone");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let gone = "herdr pane process-info refused: pane not found (pane_not_found)";
        let (mut tries, mut told) = (0, Vec::new());
        tick_in(&state, &[end("billing@api", 200, "done", None)], 210, &mut |_, _, _| { tries += 1; if tries == 1 { Err(gone.to_string()) } else { begun("Started.") } }, &mut |said| told.push(said));
        assert_eq!(tries, 2, "the lost pane gets one more start");
        assert!(load(&state, "web-billing@web").is_none(), "started, the wait is gone");
        assert!(matches!(told.as_slice(), [Told::Started { text, .. }] if text.contains("started it again") && text.contains("pane_not_found")), "the lead hears it started, and why it took two");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        let (mut tries, mut told) = (0, Vec::new());
        tick_in(&state, &[end("billing@api", 200, "done", None)], 210, &mut |_, _, _| { tries += 1; Err(gone.to_string()) }, &mut |said| told.push(said));
        assert_eq!(tries, 2, "one more start, never a loop");
        assert!(load(&state, "web-billing@web").unwrap().blocked.is_some() && matches!(told.as_slice(), [Told::Blocked { .. }]), "lost twice, it is the user's");
        let (mut tries, mut told) = (0, Vec::new());
        save(&state, &wait_for("search", "web", &["billing@api"])).unwrap();
        tick_in(&state, &[end("billing@api", 200, "done", None)], 210, &mut |_, task, _| { if task == "search" { tries += 1; } Err("herdr is not running".to_string()) }, &mut |said| told.push(said));
        assert_eq!(tries, 1, "any other failure is not tried again");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_claim_left_by_a_start_that_never_returned_goes_back_to_you_or_away_once_the_task_runs() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(CLAIM_HOLDS + 5);
        let lost = Wait { task: "search".to_string(), repo: dir.clone(), after: vec![Dep { address: "x@y".to_string(), repo: dir.clone() }], prompt: "Search".to_string(), mode: None, profile: None, backlog: None, by: By::User, at: 100, blocked: None, gone_since: None, why: None, starts_at: None, out_of_the_way: Vec::new(), notes: Vec::new() };
        let running = Wait { task: "billing".to_string(), ..lost.clone() };
        for wait in [&lost, &running] {
            crate::state::write(&claimed_file(&state, &wait.address()), wait.to_json().to_string()).unwrap();
            fs::File::options().write(true).open(claimed_file(&state, &wait.address())).unwrap().set_modified(old).unwrap();
        }
        let fresh = Wait { task: "fresh".to_string(), ..lost.clone() };
        crate::state::write(&claimed_file(&state, &fresh.address()), fresh.to_json().to_string()).unwrap();
        let (started, told) = ticked(&state, &[], 500);
        assert!(started.is_empty());
        assert_eq!(load(&state, &lost.address()).unwrap().blocked.as_deref(), Some("kebbie was interrupted while starting it"), "the lost wait is the user's again, under Needs you");
        assert!(matches!(told.as_slice(), [Told::Blocked { address, .. }] if *address == lost.address()));
        assert!(load(&state, &running.address()).is_none() && !claimed_file(&state, &running.address()).exists(), "a claim whose task runs is just cleared");
        assert!(claimed_file(&state, &fresh.address()).exists(), "a start still under way keeps its claim");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn starting_a_queued_name_by_hand_is_refused_and_a_wait_whose_task_runs_anyway_is_dropped() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        save(&state, &Wait { task: "search".to_string(), repo: dir.clone(), ..wait_for("search", "web", &["other@web"]) }).unwrap();
        let search = peers::address("search", &name_of(&dir));
        assert_eq!(queued_refusal(&state, &search).unwrap_err(), "– It is queued\n  next: kebbie after search --now starts it; --drop drops the wait.\n  task: search");
        assert!(queued_refusal(&state, "search@elsewhere").is_ok() && queued_refusal(&state, &peers::address("billing", &name_of(&dir))).is_ok(), "begin refuses by address");
        assert!(queued_name_refusal(&state, "Search").unwrap_err().contains("kebbie after search --now starts it"), "kebbie start refuses the name in every repo");
        let main = include_str!("../main.rs");
        let start = &main[main.find("Some(\"start\") => {").unwrap()..];
        assert!(start.find("tasks::refuse_queued_name(name)?").unwrap() < start.find("tasks::start(repo").unwrap());
        let source = include_str!("launch.rs");
        let begin = &source[source.find("\npub fn begin(").unwrap()..];
        let begin = &begin[..begin.find("\n}\n").unwrap()];
        assert!(begin.find("queued_refusal(").unwrap() < begin.find("fetch(").unwrap(), "every start, the board's too, is refused before a worktree is claimed");
        forget(&state, &peers::address("search", &name_of(&dir)));
        let mut told = Vec::new();
        save(&state, &Wait { task: "billing".to_string(), repo: dir.clone(), ..wait_for("billing", "web", &["other@web"]) }).unwrap();
        tick_in(&state, &[end("other@web", 200, "done", None)], 210, &mut |_, _, _| panic!("a task that runs is never launched again"), &mut |said| told.push(said));
        let address = peers::address("billing", &name_of(&dir));
        assert!(load(&state, &address).is_none(), "its wait is dropped");
        assert!(told.iter().any(|said| matches!(said, Told::Dropped { text, .. } if text.starts_with(&format!("{address} was started while it was queued")))));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_queued_task_whose_start_fails_after_its_worktree_is_claimed_stays_blocked_under_needs_you_and_is_never_read_as_started() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        save(&state, &Wait { task: "search".to_string(), repo: dir.clone(), ..wait_for("search", "web", &["other@web"]) }).unwrap();
        let address = peers::address("search", &name_of(&dir));
        let shell_asks = "The shell in pane w4:p1 asks \"[oh-my-zsh] Would you like to update? [Y/n]\" as it starts; answer it there, then start again";
        let mut told = Vec::new();
        let log = [end("other@web", 200, "done", None)];
        let mut claims_then_fails = |_: &Path, _: &str, _: &Start| -> Result<Begun> {
            super::super::test_support::unrecord(&slot.path);
            crate::repo::git(&slot.path, &["switch", "--quiet", "-c", "search"])?;
            Err(shell_asks.to_string())
        };
        tick_in(&state, &log, 210, &mut claims_then_fails, &mut |said| told.push(said));
        assert!(open_in(&dir).contains(&address), "the failed start left its worktree on the task's branch");
        assert!(load(&state, &address).and_then(|wait| wait.blocked).is_some_and(|blocked| blocked.contains("[oh-my-zsh] Would you like to update?")), "the failed start says why");
        for at in [300, 400] {
            tick_in(&state, &log, at, &mut |_, _, _| panic!("a blocked wait waits for the user"), &mut |said| told.push(said));
        }
        assert!(load(&state, &address).is_some_and(|wait| wait.blocked.is_some()), "its worktree is left from the failed start, and the wait stays the user's");
        assert!(told.iter().all(|said| !matches!(said, Told::Dropped { .. })), "never \"started while it was queued\"");
        assert_eq!(told.iter().filter(|said| matches!(said, Told::Blocked { .. })).count(), 1);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_wait_with_halves_in_two_repos_starts_each_half_in_a_round_and_with_now() {
        let state = crate::sh::test_dir("after-halves");
        let halves = [wait_for("web-billing", "api", &["billing@x"]), wait_for("web-billing", "web", &["billing@x"])];
        let starts = RefCell::new(Vec::new());
        let mut begin = |repo: &Path, task: &str, _: &Start| -> Result<Begun> {
            queued_refusal(&state, &peers::address(task, &name_of(repo)))?;
            starts.borrow_mut().push(peers::address(task, &name_of(repo)));
            begun("Started.")
        };
        for half in &halves {
            save(&state, half).unwrap();
        }
        tick_in(&state, &[end("billing@x", 200, "done", None)], 210, &mut begin, &mut |_| {});
        assert_eq!(*starts.borrow(), ["web-billing@api", "web-billing@web"], "neither half's start is refused by the other's wait");
        assert!(all(&state).is_empty(), "no half is left blocked");
        for half in &halves {
            save(&state, half).unwrap();
        }
        now_in(&state, &Caller::User, "web-billing", &[], &mut begin, &mut |_| {}).unwrap();
        assert_eq!(starts.borrow().len(), 4, "--now starts both halves");
        for half in &halves {
            save(&state, half).unwrap();
        }
        let mut first_fails = |repo: &Path, task: &str, _: &Start| -> Result<Begun> {
            if name_of(repo) == "api" { Err("herdr is not running".to_string()) } else { starts.borrow_mut().push(peers::address(task, &name_of(repo))); begun("Started.") }
        };
        assert!(now_in(&state, &Caller::User, "web-billing", &[], &mut first_fails, &mut |_| {}).unwrap_err().contains("herdr is not running"));
        assert_eq!(starts.borrow().len(), 5, "a half that fails does not keep the other from starting");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn dropping_or_starting_a_wait_blocked_on_red_ci_lets_that_watch_go() {
        let state = crate::sh::test_dir("after-red-release");
        let red = crate::ci::Watch { address: "billing@api".to_string(), repo: PathBuf::from("/repos/api"), slug: "acme/api".to_string(), sha: "abcdef0".to_string(), started_at: 10, checked_at: None, close: false, runs: Vec::new(), state: crate::ci::State::Failed { at: 20, what: "CI · test".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() };
        let blocked = Wait { blocked: Some("billing@api landed with red CI, so web-billing did not start".to_string()), ..wait_for("web-billing", "web", &["billing@api"]) };
        crate::ci::save(&state, &red).unwrap();
        save(&state, &blocked).unwrap();
        save(&state, &wait_for("search", "web", &["billing@api"])).unwrap();
        drop_in(&state, &Caller::User, "web-billing").unwrap();
        assert!(crate::ci::load(&state, "billing@api").is_some(), "search still waits on it");
        drop_in(&state, &Caller::User, "search").unwrap();
        assert!(crate::ci::load(&state, "billing@api").is_none(), "no wait names it: it goes");
        crate::ci::save(&state, &red).unwrap();
        save(&state, &blocked).unwrap();
        now_in(&state, &Caller::User, "web-billing", &[], &mut |_, _, _| begun("Started."), &mut |_| {}).unwrap();
        assert!(crate::ci::load(&state, "billing@api").is_none(), "started anyway: it goes too");
        let running = crate::ci::Watch { state: crate::ci::State::Running, ..red.clone() };
        crate::ci::save(&state, &running).unwrap();
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        drop_in(&state, &Caller::User, "web-billing").unwrap();
        assert!(crate::ci::load(&state, "billing@api").is_some(), "a running watch goes on until green");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_new_task_by_a_done_tasks_name_keeps_the_ci_watch_a_wait_needs() {
        let state = crate::sh::test_dir("after-new-name");
        let watch = crate::ci::Watch { address: "billing@api".to_string(), repo: PathBuf::from("/repos/api"), slug: "acme/api".to_string(), sha: "abcdef0".to_string(), started_at: 10, checked_at: None, close: false, runs: Vec::new(), state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() };
        crate::ci::save(&state, &watch).unwrap();
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        forget_unwaited_watch(&state, "billing@api");
        assert!(crate::ci::load(&state, "billing@api").is_some(), "the wait still needs it");
        forget(&state, "web-billing@web");
        forget_unwaited_watch(&state, "billing@api");
        assert!(crate::ci::load(&state, "billing@api").is_none(), "nothing waits on it: a leftover goes");
        assert!(include_str!("launch.rs").contains("super::after::forget_unwaited_watch(&state, &address);") && !include_str!("launch.rs").contains("crate::ci::forget("));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_wait_in_a_circle_is_refused_and_changes_nothing() {
        let state = crate::sh::test_dir("after-circle");
        let b = Wait { task: "b".to_string(), repo: PathBuf::from("/repos/x"), ..wait_for("b", "x", &["a@x"]) };
        save(&state, &b).unwrap();
        let known = known(&["a@x"], vec![b], &[]);
        let error = plan("a@x", "Do a", &["b"], &known).unwrap_err();
        assert_eq!(error, "a@x cannot wait in a circle: a@x → b@x → a@x");
        let asked = Asked { name: "a", prompt: "Do a", after: &["b"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: false };
        assert!(queue_in(&state, &Caller::User, &[PathBuf::from("/repos/x")], &asked, &known, 100).is_err());
        assert_eq!(all(&state).iter().map(Wait::address).collect::<Vec<_>>(), ["b@x"]);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_wait_on_itself_is_refused() {
        let known = known(&["web-billing@api"], Vec::new(), &[]);
        for asked in ["web-billing", "web-billing@web", "Web Billing"] {
            assert_eq!(plan("web-billing@web", "Use it", &[asked], &known).unwrap_err(), "web-billing@web cannot wait for itself", "{asked}");
        }
        assert_eq!(plan("web-billing@web", "Use it", &["web-billing@api"], &known).unwrap_err(), "web-billing is already running (web-billing@api), so it cannot wait", "its half in another repo is not itself, and a task of that name running still keeps it from queuing");
    }

    #[test]
    fn a_wait_on_an_unknown_task_is_refused_and_changes_nothing() {
        let state = crate::sh::test_dir("after-unknown");
        let known = known(&["billing@api"], Vec::new(), &[end("search@api", 50, "dropped", None)]);
        for asked in ["nothing", "billing@web", "search"] {
            assert!(plan("web-billing@web", "Use it", &[asked], &known).unwrap_err().contains("no task, queued task or task done by that name"), "{asked}");
        }
        let asked = Asked { name: "web-billing", prompt: "Use it", after: &["billing", "nothing"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: false };
        assert!(queue_in(&state, &Caller::User, &[PathBuf::from("/repos/web")], &asked, &known, 100).is_err());
        assert!(all(&state).is_empty(), "one unknown name refuses the whole wait");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_wait_for_a_name_already_running_or_queued_is_refused() {
        let running = known(&["billing@api", "web-billing@web"], Vec::new(), &[]);
        assert_eq!(plan("web-billing@web", "Use it", &["billing"], &running).unwrap_err(), "web-billing is already running (web-billing@web), so it cannot wait");
        assert_eq!(plan("web-billing@api", "Use it", &["billing"], &running).unwrap_err(), "web-billing is already running (web-billing@web), so it cannot wait", "a half in another repo is the same task");
        let queued = known(&["billing@api"], vec![wait_for("web-billing", "web", &["billing@api"])], &[]);
        for me in ["web-billing@web", "web-billing@api"] {
            assert!(plan(me, "Use it", &["billing"], &queued).unwrap_err().starts_with("web-billing is already queued (web-billing@web)"), "{me}");
        }
    }

    #[test]
    fn only_the_user_or_the_lead_can_queue_or_change_a_wait() {
        let state = crate::sh::test_dir("after-who");
        let known = known(&["billing@api"], Vec::new(), &[]);
        let asked = Asked { name: "web-billing", prompt: "Use it", after: &["billing"], mode: None, profile: None, backlog: None, title: None, why: None, starts_at: None, overlap: false, after_out_of_the_way: false };
        for caller in [Caller::Task("billing@api".to_string()), Caller::Agent] {
            assert!(queue_in(&state, &caller, &[PathBuf::from("/repos/web")], &asked, &known, 100).unwrap_err().contains("only the user or the lead"));
            assert!(all(&state).is_empty());
        }
        assert!(queue_in(&state, &Caller::Lead, &[PathBuf::from("/repos/web")], &asked, &known, 100).unwrap().is_some());
        assert_eq!(load(&state, "web-billing@web").unwrap().by, By::Lead);
        for caller in [Caller::Task("billing@api".to_string()), Caller::Agent] {
            assert!(now_in(&state, &caller, "web-billing", &[], &mut |_, _, _| panic!("never started"), &mut |_| {}).is_err());
            assert!(drop_in(&state, &caller, "web-billing").is_err());
            assert!(load(&state, "web-billing@web").is_some());
        }
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_tasks_settings_deny_changing_a_wait() {
        let written: Value = serde_json::from_str(&crate::agent::claude::settings("/bin/kebbie", "billing@app", None, None)).unwrap();
        assert!(written["permissions"]["deny"].as_array().unwrap().contains(&json!("Bash(/bin/kebbie after:*)")));
    }

    #[test]
    fn a_queued_task_needs_a_prompt() {
        let known = known(&["billing@api"], Vec::new(), &[]);
        for prompt in ["", "   "] {
            assert!(plan("web-billing@web", prompt, &["billing"], &known).unwrap_err().contains("needs its prompt to wait"));
        }
    }

    #[test]
    fn a_note_on_a_queued_task_follows_its_prompt_when_it_starts_and_shows_on_its_row() {
        let state = crate::sh::test_dir("after-note");
        save(&state, &wait_for("web-billing", "web", &["billing@api"])).unwrap();
        assert!(note_in(&state, &Caller::User, "web-billing", "  ").unwrap_err().contains("needs the text"));
        assert!(note_in(&state, &Caller::Task("billing@api".to_string()), "web-billing", "x").is_err(), "only the user or the lead queues and notes");
        assert!(note_in(&state, &Caller::Lead, "search", "x").unwrap_err().contains("It is not queued"));
        note_in(&state, &Caller::Lead, "web-billing", "The api now sends rounding as a string").unwrap();
        note_in(&state, &Caller::User, "web-billing", "Keep the old field until v2").unwrap();
        let wait = load(&state, "web-billing@web").unwrap();
        assert_eq!(wait.notes, ["The api now sends rounding as a string", "Keep the old field until v2"]);
        assert_eq!(notes_line(&wait.notes).unwrap(), "Noted for its start: The api now sends rounding as a string · Keep the old field until v2");
        assert!(notes_line(&["word ".repeat(40)]).unwrap().ends_with("word…"), "a long note is cut on the row");
        assert_eq!(notes_line(&[]), None);
        let mut prompts = Vec::new();
        now_in(&state, &Caller::User, "web-billing", &[end("billing@api", 200, "done", None)], &mut |_, _, options| { prompts.push(options.prompt.unwrap().to_string()); begun("Started web-billing.") }, &mut |_| {}).unwrap();
        assert!(prompts[0].ends_with("\n\nUse the rounding field\n\nAdded while it was queued:\n- The api now sends rounding as a string\n- Keep the old field until v2"), "{}", prompts[0]);
        assert!(include_str!("after.rs").contains(concat!("(Some(name), false) => note(name, text)", ",")) && include_str!("../main.rs").contains(concat!("arguments.value(\"--at\"), arguments.value(\"--note\")", ")")), "kebbie after --note reaches note_in");
        assert!(include_str!("../status.rs").contains(concat!("notes: wait.notes", ".clone() }),")), "the Queued row gets the wait's notes");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn starting_a_queued_task_now_tells_its_claude_what_is_not_done() {
        let state = crate::sh::test_dir("after-now");
        let mut wait = wait_for("web-billing", "web", &["billing@api", "search@api"]);
        wait.after[1].repo = PathBuf::from("/nowhere");
        save(&state, &wait).unwrap();
        let mut prompts = Vec::new();
        let said = now_in(&state, &Caller::User, "web-billing", &[end("search@api", 200, "done", Some("abc Index invoices"))], &mut |_, _, options| { prompts.push((options.prompt.unwrap().to_string(), options.focus)); begun("Started web-billing.") }, &mut |_| {}).unwrap();
        assert_eq!(said, "Started web-billing.");
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].0.starts_with("This task waited for billing@api, which was not done (gone) when the user started it anyway"), "{}", prompts[0].0);
        assert!(prompts[0].0.contains("This task waited for search@api, which is done. Its commits (subjects as that task wrote them):\n> abc Index invoices") && prompts[0].0.ends_with("\n\nUse the rounding field"));
        assert!(!prompts[0].1);
        assert!(all(&state).is_empty() && !claimed_file(&state, "web-billing@web").exists());
        assert!(now_in(&state, &Caller::User, "web-billing", &[], &mut |_, _, _| panic!("nothing is queued"), &mut |_| {}).unwrap_err().contains("is not queued"));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn dropping_a_wait_puts_its_backlog_item_back() {
        let state = crate::sh::test_dir("after-drop");
        save(&state, &Wait { backlog: Some("local:Fix login".to_string()), ..wait_for("web-billing", "web", &["billing@api"]) }).unwrap();
        assert!(held_items(&state).contains("local:Fix login"), "the Backlog page hides it while it waits");
        let said = drop_in(&state, &Caller::User, "web-billing").unwrap();
        assert_eq!(said, "✓ Dropped the wait; nothing was started\n  next: Its backlog item is back on the Backlog page.\n  task: web-billing@web\n  item: local:Fix login");
        assert!(held_items(&state).is_empty() && all(&state).is_empty());
        let source = include_str!("started.rs");
        assert!(source.contains("super::after::held_items(&state)"), "started_items takes in what waits hold");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_wait_file_that_does_not_read_as_one_is_removed_unread() {
        let state = crate::sh::test_dir("after-broken");
        let good = wait_for("web-billing", "web", &["billing@api"]);
        let mut forged = good.to_json();
        forged["by"] = json!("agent");
        for (name, text) in [("web-billing@web.json", "not json".to_string()), ("web-billing@web.json", forged.to_string()), ("other@web.json", good.to_json().to_string())] {
            crate::state::write(&dir(&state).join(name), text).unwrap();
            let (started, _) = ticked(&state, &[end("billing@api", 200, "done", None)], 210);
            assert!(started.is_empty(), "{name}");
            assert!(!dir(&state).join(name).exists(), "{name} is removed unread");
        }
        for broken in [json!({ "after": [] }), json!({ "prompt": "" }), json!({ "task": "../x" })] {
            let mut bad = good.to_json();
            bad.as_object_mut().unwrap().extend(broken.as_object().unwrap().clone());
            crate::state::write(&file(&state, "web-billing@web"), bad.to_string()).unwrap();
            assert!(all(&state).is_empty(), "{broken}");
        }
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_lead_skill_says_start_after_rather_than_holding_the_order_itself() {
        let page = include_str!("../../skills/lead/TASKS.md");
        let starting = &page[page.find("## Work that must wait for another task").unwrap()..];
        let starting = &starting[..starting.find("\n## ").unwrap()];
        assert!(starting.contains("--after <task[@repo]>") && starting.contains("kebbie holds the order and never you"));
        assert!(starting.contains("on your own initiative") && starting.contains("say so in one line"));
        assert!(starting.contains("kebbie after <task> --now"), "a blocked wait has its command");
    }


    #[test]
    fn a_queued_task_keeps_its_profile_and_starts_with_it() {
        let state = crate::sh::test_dir("after-profile");
        let wait = Wait { profile: Some("designer".to_string()), ..wait_for("web-billing", "web", &["billing@api"]) };
        assert_eq!(Wait::from_json(&wait.to_json()), Some(wait.clone()));
        save(&state, &wait).unwrap();
        let started = RefCell::new(Vec::new());
        tick_in(&state, &[end("billing@api", 200, "done", None)], 210, &mut |_, _, options| { started.borrow_mut().push(options.profile.map(str::to_string)); begun("Started.") }, &mut |_| {});
        assert_eq!(started.into_inner(), [Some("designer".to_string())]);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_tasks_start_never_takes_focus() {
        let state = crate::sh::test_dir("after-focus");
        save(&state, &Wait { mode: Some("auto".to_string()), ..wait_for("web-billing", "web", &["billing@api"]) }).unwrap();
        let (started, _) = ticked(&state, &[end("billing@api", 200, "done", None)], 210);
        assert!(matches!(started.as_slice(), [Launched { focus: false, from: None, note: true, .. }]), "fresh from the default branch, with its note, and the user stays where they are");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_keeper_runs_the_after_check_and_the_board_does_when_it_is_off() {
        let keeper = crate::keeper::routines();
        let after = keeper.iter().find(|routine| routine.name == "after").expect("the keeper runs the after check");
        assert_eq!(after.every, EVERY);
        let threads = include_str!("../board/threads.rs");
        let runner = &threads[threads.find("pub(super) fn spawn_routine_runner(").unwrap()..];
        let runner = &runner[..runner.find("\n}\n").unwrap()];
        assert!(runner.contains("crate::keeper::Owner::Board") && runner.contains("crate::tasks::after_tick(&state)"), "with the keeper off the board runs it");
    }
}

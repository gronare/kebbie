use std::collections::BTreeMap;
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value, json};

use crate::messages::{self, Message};
use crate::notice::Notice;
use crate::peers;
use crate::repo::{default_branch, git, is_clean, name_of, rebase_in_progress};
use crate::sh::Result;
use super::finish::{close_task, missing_from};
use super::intent::{self, Work};
use super::pool::{Slot, find_task, slots, task_of};

pub(crate) const EVERY: u64 = 60;
pub(crate) const QUIET: u64 = 30 * 60;
const PASSED: [&str; 3] = ["success", "skipped", "neutral"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsure {
    Turn,
    Prompt,
    Question,
    Uncommitted,
    Talking,
}

impl Unsure {
    fn key(self) -> &'static str {
        match self {
            Unsure::Turn => "turn",
            Unsure::Prompt => "prompt",
            Unsure::Question => "question",
            Unsure::Uncommitted => "uncommitted",
            Unsure::Talking => "talking",
        }
    }

    fn of_key(key: &str) -> Option<Unsure> {
        [Unsure::Turn, Unsure::Prompt, Unsure::Question, Unsure::Uncommitted, Unsure::Talking].into_iter().find(|unsure| unsure.key() == key)
    }

    pub(crate) fn said(self, main: &str, done: char) -> String {
        match self {
            Unsure::Turn => format!("landed on {main} · kebbie closes it after this turn"),
            Unsure::Talking => format!("landed on {main} · open while you talk with it, kebbie closes it once you have left it {} min", QUIET / 60),
            Unsure::Uncommitted => format!("landed on {main}, but its worktree has uncommitted changes or a stash: commit them, or drop it to discard them"),
            Unsure::Prompt | Unsure::Question => format!("landed on {main} · {done} closes it"),
        }
    }

    pub(crate) fn waits_for_you(self) -> bool {
        !matches!(self, Unsure::Turn | Unsure::Talking)
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    Open,
    Later,
    Unsure(Unsure),
    Close,
}

pub(super) struct Seen {
    pub status: Option<String>,
    pub question: bool,
    pub talking: bool,
    pub done: Option<u64>,
}

// The user is in the task's pane, in a discussion with it, or began a turn in its session that ended less than QUIET ago: kebbie closes no session the user is talking with.
pub(crate) fn talking(state: &Path, address: &str, focused: bool, log: &[Message], now: u64) -> bool {
    focused || crate::discussion::load_in(state, address).is_some() || crate::report::user_turn_in(state, address).is_some_and(|turn| {
        let answered = messages::latest_reports(log).get(address).map(|report| report.at).filter(|at| *at >= turn);
        now < answered.unwrap_or(turn) + QUIET
    })
}

// What herdr says now, for a close outside the round: a focus herdr cannot read counts as away, the user's last turn still holds.
pub(crate) fn talking_now(state: &Path, address: &str, path: &Path) -> bool {
    let focused = match (crate::herdr::workspaces(), crate::herdr::agents()) {
        (Ok(workspaces), Ok(agents)) => focused_of(path, &workspaces, &agents),
        _ => false,
    };
    talking(state, address, focused, &messages::load(), messages::now())
}

fn pushed_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.pushed"))
}

// A push whose close waits for the user to leave the task keeps its commits for the end record the later close writes.
pub(crate) fn keep_pushed(state: &Path, address: &str, commits: &str) {
    if !commits.trim().is_empty() {
        let _ = crate::state::write(&pushed_file(state, address), commits);
    }
}

pub(super) fn pushed_kept(state: &Path, address: &str) -> Option<String> {
    fs::read_to_string(pushed_file(state, address)).ok().filter(|commits| !commits.trim().is_empty())
}

fn reflog(path: &Path, reference: &str) -> Vec<(String, u64, String)> {
    git(path, &["reflog", "show", "--date=unix", "--format=%H%x09%gd%x09%gs", reference]).unwrap_or_default().lines().filter_map(|line| {
        let mut fields = line.splitn(3, '\t');
        let sha = fields.next()?.to_string();
        let at = fields.next()?.rsplit_once('{')?.1.trim_end_matches('}').parse().ok()?;
        Some((sha, at, fields.next()?.to_string()))
    }).collect()
}

// A cherry-pick may bring in someone else's commit, so it is no work of the task's own.
fn made_here(subject: &str) -> bool {
    subject.starts_with("commit") || (subject.starts_with("rebase (") && !["(start)", "(finish)", "(abort)"].iter().any(|step| subject.contains(step)))
}

fn ancestor(path: &Path, sha: &str, of: &str) -> bool {
    crate::sh::succeeds("git", &["merge-base", "--is-ancestor", sha, of], Some(path))
}

fn in_upstream(path: &Path, sha: &str, upstream: &str) -> bool {
    let upstream = &crate::repo::tracking(upstream);
    ancestor(path, sha, upstream) || git(path, &["cherry", upstream, sha, &format!("{sha}^")]).is_ok_and(|line| line.starts_with('-'))
}

// A rebase onto a main that moved on brings other tasks' commits and none of this one's, so only a commit the task made after the user saw it fail counts as the fix.
fn fix_on_main(path: &Path, upstream: &str, (since, failed): (u64, Vec<String>)) -> Option<String> {
    let (sha, _, _) = reflog(path, "HEAD").into_iter().find(|(sha, at, subject)| *at >= since && made_here(subject) && !failed.iter().any(|short| sha.starts_with(short.as_str())) && in_upstream(path, sha, upstream))?;
    git(path, &["log", "-1", "--format=%h %s", &sha]).ok().filter(|line| !line.is_empty())
}

struct Made {
    start: String,
    commits: Vec<String>,
}

// HEAD's reflog belongs to the worktree, which earlier tasks used too, so only its entries since the branch was made count.
fn made(path: &Path, upstream: &str) -> Option<Made> {
    let branch = git(path, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?;
    let own = reflog(path, &format!("refs/heads/{branch}"));
    let Some((start, made, _)) = own.last().cloned() else {
        let start = crate::status::fork_point(path, upstream).ok()?;
        let commits = git(path, &["rev-list", &format!("{start}..HEAD")]).ok()?.lines().map(str::to_string).collect();
        return Some(Made { start, commits });
    };
    let mut commits: Vec<String> = own.into_iter().chain(reflog(path, "HEAD").into_iter().filter(|(_, at, _)| *at >= made))
        .filter(|(sha, _, subject)| made_here(subject) && !ancestor(path, sha, &start)).map(|(sha, _, _)| sha).collect();
    commits.dedup();
    Some(Made { start, commits })
}

// The branch made no commit, so a push of it never happened: following main and cherry-picks are no work of its own.
pub(crate) fn made_nothing(path: &Path, upstream: &str) -> bool {
    made(path, &crate::repo::tracking(upstream)).is_some_and(|made| made.commits.is_empty())
}

// A branch rebased or reset onto main after its work landed keeps none of its commits, so those it made are looked for on main instead.
pub(super) fn landed(path: &Path, upstream: &str) -> Result<bool> {
    let upstream = &crate::repo::tracking(upstream);
    let Some(made) = made(path, upstream) else { return Ok(false) };
    if !made.commits.iter().any(|sha| ancestor(path, sha, "HEAD")) {
        return Ok(ancestor(path, "HEAD", upstream) && made.commits.iter().any(|sha| in_upstream(path, sha, upstream)));
    }
    let unmatched = git(path, &["cherry", upstream, "HEAD"])?.lines().any(|line| line.starts_with('+'));
    if !unmatched {
        return Ok(true);
    }
    if !missing_from(path, upstream)?.is_empty() {
        return Ok(false);
    }
    let base = crate::status::fork_point(path, upstream)?;
    Ok(!git(path, &["diff", "--name-only", &base, "HEAD"])?.is_empty())
}

// The first commit on main since the task began that touches a file its commits touch: never later than the landing, so a report it cannot place counts as made after it.
fn landed_at(path: &Path, upstream: &str) -> Option<u64> {
    let upstream = &crate::repo::tracking(upstream);
    let made = made(path, upstream)?;
    let mut files: Vec<String> = made.commits.iter().filter_map(|sha| git(path, &["show", "--name-only", "--format=", sha]).ok()).flat_map(|names| names.lines().map(str::to_string).collect::<Vec<_>>()).collect();
    files.sort();
    files.dedup();
    if files.is_empty() {
        return None;
    }
    let mut args = vec!["log".to_string(), "--reverse".to_string(), "--format=%ct".to_string(), format!("{}..{upstream}", made.start), "--".to_string()];
    args.extend(files);
    git(path, &args.iter().map(String::as_str).collect::<Vec<_>>()).ok()?.lines().next()?.parse().ok()
}

// A ready report on the task's head that asks nothing of the user is its word that it is done, built or not; a routine's findings wait for the user to read them.
fn done_reported(address: &str, latest: Option<&Message>, head: Option<&str>) -> Option<u64> {
    let message = latest?;
    let report = message.report.as_ref()?;
    (crate::routines::routine_of(address).is_none() && report.state == "ready" && report.asks_nothing() && head.is_some() && report.head.as_deref() == head).then_some(message.at)
}

// The task the user saw fail reported done since, with nothing to push and no check named anew: it says no fix is coming.
fn no_fix_coming(state: &Path, address: &str, since: u64, seen: &Seen) -> bool {
    seen.done.is_some_and(|at| at >= since) && !crate::verify_after::waiting(state, address) && !crate::verify_after::trying(state, address)
}

fn asks_user(report_at: u64, turn_started: Option<u64>, landed_at: Option<u64>) -> bool {
    report_at >= turn_started.unwrap_or(0) && landed_at.is_none_or(|landed| report_at >= landed)
}

pub(super) fn verdict(state: &Path, slot: &Slot, address: &str, upstream: &str, seen: &Seen, superseded: &mut dyn FnMut(&crate::ci::Watch) -> bool) -> Result<Verdict> {
    if kept_open(state, address) || rebase_in_progress(&slot.path) || !(landed(&slot.path, upstream)? || (seen.done.is_some() && missing_from(&slot.path, upstream)?.is_empty())) {
        return Ok(Verdict::Open);
    }
    if super::waiting::recorded(state, address) || super::lead_wait::recorded(state, address) {
        return Ok(Verdict::Open);
    }
    if crate::ci::pushing(state, address, messages::now()) {
        return Ok(Verdict::Later);
    }
    if crate::verify_after::holds_open(state, address) {
        match crate::verify_after::fixing(state, address) {
            Some(since) if fix_on_main(&slot.path, upstream, since.clone()).is_some() => {}
            Some((since, _)) if no_fix_coming(state, address, since, seen) => {}
            _ => return Ok(Verdict::Open),
        }
    }
    let red_settled = match crate::ci::load(state, address) {
        Some(watch) if watch.running() || !superseded(&watch) => return Ok(Verdict::Later),
        Some(_) => true,
        None => false,
    };
    if intent::pending(state, address).is_some_and(|pending| !(red_settled && pending.work == Work::Ci)) || crate::review::running_in(state, address) {
        return Ok(Verdict::Later);
    }
    let unsure = match seen.status.as_deref() {
        Some("idle" | "done") => None,
        Some("blocked") => Some(Unsure::Prompt),
        Some("working") => Some(Unsure::Turn),
        _ => return Ok(Verdict::Later),
    };
    if !is_clean(&slot.path)? || super::finish::stashed(&slot.path, task_of(slot)) {
        return Ok(Verdict::Unsure(Unsure::Uncommitted));
    }
    Ok(match unsure {
        Some(unsure) => Verdict::Unsure(unsure),
        None if seen.question => Verdict::Unsure(Unsure::Question),
        None if seen.talking => Verdict::Unsure(Unsure::Talking),
        None => Verdict::Close,
    })
}

fn dir(state: &Path) -> PathBuf {
    state.join("landed")
}

fn mark_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.json"))
}

fn head(path: &Path) -> Option<String> {
    git(path, &["rev-parse", "HEAD"]).ok()
}

fn read_mark(state: &Path, address: &str) -> Option<(Unsure, String, u64)> {
    let value: Value = serde_json::from_str(&fs::read_to_string(mark_file(state, address)).ok()?).ok()?;
    Some((Unsure::of_key(value["why"].as_str()?)?, value["head"].as_str()?.to_string(), value["at"].as_u64().unwrap_or_default()))
}

fn save_mark(state: &Path, address: &str, why: Unsure, head: &str) {
    let at = read_mark(state, address).filter(|(was, seen, _)| *was == why && seen == head).map_or(messages::now(), |(_, _, at)| at);
    let _ = crate::state::write(&mark_file(state, address), json!({ "why": why.key(), "head": head, "at": at }).to_string());
}

fn kept_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.kept"))
}

pub(super) fn keep_open(state: &Path, address: &str, kept: bool) {
    if kept {
        let _ = crate::state::write(&kept_file(state, address), "");
    } else {
        let _ = fs::remove_file(kept_file(state, address));
    }
}

pub(super) fn kept_open(state: &Path, address: &str) -> bool {
    kept_file(state, address).exists()
}

fn told_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.told"))
}

// Once per head, whatever the task does between rounds: the lead's settling of the question is itself a turn.
fn tell_once(state: &Path, address: &str, head: &str) -> bool {
    let fresh = fs::read_to_string(told_file(state, address)).ok().is_none_or(|told| told.trim() != head);
    fresh && crate::state::write(&told_file(state, address), head).is_ok()
}

fn drop_mark(state: &Path, address: &str) {
    let _ = fs::remove_file(mark_file(state, address));
    let _ = fs::remove_file(told_file(state, address));
}

fn failed_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.failed"))
}

// The lead hears of a close that failed past its end record at its first failed try, never again at each retry.
fn failed_close(state: &Path, address: &str) -> u32 {
    let tries = fs::read_to_string(failed_file(state, address)).ok().and_then(|text| text.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
    let _ = crate::state::write(&failed_file(state, address), tries.to_string());
    tries
}

pub(crate) fn forget(state: &Path, address: &str) {
    drop_mark(state, address);
    let _ = fs::remove_file(failed_file(state, address));
    let _ = fs::remove_file(pushed_file(state, address));
    crate::report::forget_user_turn(state, address);
    super::red_ci::forget(state, address);
    keep_open(state, address, false);
}

pub(crate) fn mark(state: &Path, address: &str, path: &Path) -> Option<Unsure> {
    let (why, seen, _) = read_mark(state, address)?;
    (head(path).as_deref() == Some(seen.as_str())).then_some(why)
}

struct Lock(fs::File);

impl Lock {
    fn take(state: &Path) -> Option<Lock> {
        let file = crate::state::append_to(&dir(state).join(".lock")).ok()?;
        // SAFETY: flock on a descriptor this File owns.
        (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(Lock(file))
    }
}

impl Drop for Lock {
    // A child forked by another thread holds a copy of the descriptor until it execs; unlocking releases the lock for every copy at once.
    fn drop(&mut self) {
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

fn failed_workflows(watch: &crate::ci::Watch) -> Vec<String> {
    let mut failed: Vec<String> = watch.runs.iter().filter(|run| run.status == "completed" && !PASSED.contains(&run.conclusion.as_str())).map(|run| run.title().to_string()).collect();
    if failed.is_empty() && let crate::ci::State::Failed { what, .. } = &watch.state {
        failed.extend(what.split(" · ").next().filter(|workflow| !workflow.is_empty()).map(str::to_string));
    }
    failed.sort();
    failed.dedup();
    failed
}

pub(super) fn superseded(watch: &crate::ci::Watch, gh: &str) -> bool {
    passed_later(watch, &failed_workflows(watch), gh)
}

// A later push on the branch whose every named workflow passed, on a commit that holds the watched one.
pub(crate) fn passed_later(watch: &crate::ci::Watch, failed: &[String], gh: &str) -> bool {
    passing_later(watch, failed, gh).iter().any(|sha| ancestor(&watch.repo, &watch.sha, sha))
}

// What became of a cancelled watch's workflows on the branch: a later push that holds the commit passed them, still runs them, which a concurrency cancel hands the watch to, or ran them without passing; or gh could not read the branch.
#[derive(Debug, PartialEq)]
pub(crate) enum AfterCancel {
    Passed,
    Following(String),
    Superseded,
    Nothing,
    Unread(String),
}

// The later commit must be known here for the ancestry check, so a clone that lacks one fetches first.
pub(crate) fn after_cancel(watch: &crate::ci::Watch, cancelled: &[String], gh: &str) -> AfterCancel {
    let later = match later_runs(watch, cancelled, gh) {
        Ok(later) => later,
        Err(error) => return AfterCancel::Unread(error),
    };
    if later.iter().any(|run| !crate::sh::succeeds("git", &["cat-file", "-e", &format!("{}^{{commit}}", run.sha)], Some(&watch.repo))) {
        let _ = super::fetch(&watch.repo);
    }
    let holding: Vec<&LaterRun> = later.iter().filter(|run| ancestor(&watch.repo, &watch.sha, &run.sha)).collect();
    let mut passed: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for run in holding.iter().filter(|run| run.status == "completed" && run.conclusion == "success") {
        passed.entry(run.sha.as_str()).or_default().push(run.workflow.as_str());
    }
    if passed.values().any(|workflows| cancelled.iter().all(|workflow| workflows.contains(&workflow.as_str()))) {
        return AfterCancel::Passed;
    }
    match holding.iter().find(|run| run.status != "completed") {
        Some(run) => AfterCancel::Following(run.sha.clone()),
        None if holding.is_empty() => AfterCancel::Nothing,
        None => AfterCancel::Superseded,
    }
}

struct LaterRun {
    sha: String,
    workflow: String,
    status: String,
    conclusion: String,
}

// The runs of the named workflows on later pushes to the branch, newest first as gh lists them.
fn later_runs(watch: &crate::ci::Watch, workflows: &[String], gh: &str) -> Result<Vec<LaterRun>> {
    if workflows.is_empty() {
        return Ok(Vec::new());
    }
    Ok(branch_runs(watch, gh)?.into_iter().filter(|(sha, run)| *sha != watch.sha && workflows.iter().any(|workflow| workflow == run.title()))
        .map(|(sha, run)| LaterRun { sha, workflow: run.title().to_string(), status: run.status, conclusion: run.conclusion }).collect())
}

// Every push run on the watch's branch with the commit it ran on, newest first as gh lists them.
pub(crate) fn branch_runs(watch: &crate::ci::Watch, gh: &str) -> Result<Vec<(String, crate::ci::Run)>> {
    let target = if watch.pushed.target.is_empty() { default_branch(&watch.repo).map(|upstream| upstream.trim_start_matches("origin/").to_string()).unwrap_or_default() } else { watch.pushed.target.clone() };
    let listed = crate::sh::run(gh, &["run", "list", "-R", &watch.slug, "--branch", &target, "--event", "push", "--limit", "100", "--json", "databaseId,name,status,conclusion,workflowName,url,headSha,event"], Some(&watch.repo))?;
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(&listed) else { return Err(format!("gh run list --branch {target} gave no list")) };
    Ok(entries.iter().filter(|entry| entry["event"] == "push").filter_map(|entry| {
        let sha = entry["headSha"].as_str()?;
        let run = crate::ci::parse_runs(&Value::Array(vec![entry.clone()]).to_string()).unwrap_or_default().pop()?;
        Some((sha.to_string(), run))
    }).collect())
}

// The shas of later pushes on the branch on which every named workflow passed.
fn passing_later(watch: &crate::ci::Watch, failed: &[String], gh: &str) -> Vec<String> {
    let mut passed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for run in later_runs(watch, failed, gh).unwrap_or_default().into_iter().filter(|run| run.status == "completed" && run.conclusion == "success") {
        passed.entry(run.sha).or_default().push(run.workflow);
    }
    passed.into_iter().filter(|(_, workflows)| failed.iter().all(|workflow| workflows.contains(workflow))).map(|(sha, _)| sha).collect()
}

fn stale(repo: &Path) -> bool {
    crate::fetch::fetched_at(repo).is_none_or(|at| SystemTime::now().duration_since(at).unwrap_or_default() >= crate::fetch::EVERY)
}

fn agent_of<'a>(path: &Path, workspaces: &[Value], agents: &'a [Value]) -> Option<&'a Value> {
    let workspace = workspaces.iter().find(|workspace| workspace["worktree"]["checkout_path"].as_str() == path.to_str())?["workspace_id"].as_str()?;
    agents.iter().find(|agent| agent["workspace_id"].as_str() == Some(workspace))
}

fn status_of(path: &Path, workspaces: &[Value], agents: &[Value]) -> Option<String> {
    agent_of(path, workspaces, agents)?["agent_status"].as_str().map(str::to_string)
}

// herdr marks one pane focused across every Space: the one the user is in.
fn focused_of(path: &Path, workspaces: &[Value], agents: &[Value]) -> bool {
    agent_of(path, workspaces, agents).is_some_and(|agent| agent["focused"] == true)
}

pub(super) type Close<'a> = &'a mut dyn FnMut(&Path, &str) -> Result<Notice>;

pub(super) type Fresh = dyn Fn(&Path) -> Option<String>;

pub(super) struct World<'a> {
    pub repos: &'a [PathBuf],
    pub workspaces: &'a [Value],
    pub agents: &'a [Value],
    pub log: &'a [Message],
    pub gh: &'a str,
    pub began: u64,
    pub fresh: Option<&'a Fresh>,
}

pub(super) fn pass(state: &Path, world: &World, close: Close, tell: &mut dyn FnMut(&str, messages::ToLead, &str)) -> Vec<String> {
    let questions = crate::questions::open_now(world.log);
    let reports = messages::latest_reports(world.log);
    let asks = |address: &str, path: &Path, upstream: &str| reports.get(address).is_some_and(|report| {
        report.report.as_ref().is_some_and(|said| said.state == "needs-you") && asks_user(report.at, crate::report::turn_started(address), landed_at(path, upstream))
    });
    let mut notes = Vec::new();
    for repo in world.repos {
        let Ok(pool) = slots(repo) else { continue };
        crate::kebbie_questions::forget_gone(state, &name_of(repo), &pool.iter().filter_map(|slot| slot.task.clone()).collect::<Vec<_>>());
        if !pool.iter().any(|slot| slot.task.is_some()) || (stale(repo) && super::fetch(repo).is_err()) {
            continue;
        }
        let Ok(upstream) = default_branch(repo) else { continue };
        let main = upstream.trim_start_matches("origin/").to_string();
        for slot in pool.iter().filter(|slot| slot.task.is_some()) {
            let task = task_of(slot);
            let address = peers::address(task, &name_of(repo));
            let on_branch = on_branch(state, &address);
            let status = |status: Option<String>| status.or_else(|| on_branch.is_some().then(|| "idle".to_string()));
            let talking = talking(state, &address, focused_of(&slot.path, world.workspaces, world.agents), world.log, world.began);
            let claimed = super::pool::task_record(&slot.path).and_then(|record| record.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()).map(|at| at.as_secs());
            let done = done_reported(&address, reports.get(&address), head(&slot.path).as_deref()).filter(|at| claimed.is_none_or(|claimed| *at >= claimed));
            let seen = Seen { status: status(status_of(&slot.path, world.workspaces, world.agents)), question: questions.iter().any(|question| question.from == address) || asks(&address, &slot.path, &upstream), talking, done };
            let verdict = verdict(state, slot, &address, &upstream, &seen, &mut |watch| superseded(watch, world.gh));
            match verdict {
                Ok(Verdict::Unsure(why)) => {
                    if let Some(head) = head(&slot.path) {
                        if matches!(why, Unsure::Prompt | Unsure::Question) && crate::verify_after::load(state, &address).is_none() && tell_once(state, &address, &head) {
                            let waits = if why == Unsure::Prompt { "a prompt" } else { "a question" };
                            tell(&address, messages::ToLead::LandedAsking, &format!("{address} landed on {main}, but it still waits on {waits} of its own, so kebbie left it open. Settle that with the task, then close it with kebbie done {task} in {}, or leave it open if work remains.", name_of(repo)));
                        }
                        save_mark(state, &address, why, &head);
                    }
                }
                Ok(Verdict::Close) => {
                    drop_mark(state, &address);
                    let now = status(world.fresh.map_or_else(|| status_of(&slot.path, world.workspaces, world.agents), |fresh| fresh(&slot.path)));
                    if !matches!(now.as_deref(), Some("idle" | "done")) || crate::report::turn_started(&address).is_some_and(|at| at >= world.began) {
                        continue;
                    }
                    if crate::verify_after::fixing(state, &address).is_some_and(|since| fix_on_main(&slot.path, &upstream, since.clone()).is_none() && no_fix_coming(state, &address, since.0, &seen)) {
                        crate::verify_after::no_fix_coming(state, &address);
                    }
                    if crate::verify_after::hold(state, &address, crate::verify_after::fixing(state, &address).and_then(|since| fix_on_main(&slot.path, &upstream, since)).or_else(|| crate::verify_after::head_line(&slot.path)).as_deref()).is_some() {
                        continue;
                    }
                    let built_nothing = !landed(&slot.path, &upstream).unwrap_or(true);
                    let kebbie_pushed = crate::phase::load(state, &address).is_some_and(|record| record.phase == crate::phase::Phase::Closing);
                    let settled = crate::ci::load(state, &address).filter(|watch| !watch.running());
                    let red = crate::ci::held_red(state, &address).filter(|red| settled.is_some() || superseded(red, world.gh));
                    // Trap: the hold ends before the close, whose forgetting of the watch would otherwise tell the lead main is still red.
                    if let Some(red) = &red {
                        if crate::ci::last_red(state, red) {
                            super::unblocked::tell(repo, std::slice::from_ref(&address), &super::unblocked::cleared(red));
                        }
                        crate::ci::end_red(state, &address);
                    }
                    match close(repo, task) {
                        Ok(_) => {
                            drop_mark(state, &address);
                            let _ = fs::remove_file(failed_file(state, &address));
                            if let Some(red) = settled.or(red) {
                                super::red_ci::over(state, &red);
                            }
                            if intent::pending(state, &address).is_some_and(|pending| pending.work == Work::Ci) {
                                intent::forget(state, &address);
                            }
                            let text = match (&on_branch, kebbie_pushed) {
                                _ if built_nothing => format!("kebbie closed {address} as done: it reported ready with nothing to push and nothing for the user to do."),
                                (Some(branch), _) => format!("kebbie closed {address} as done: its commits on {branch} reached {main}."),
                                (None, true) => format!("kebbie closed {address} as done, after its push to {main}."),
                                (None, false) => format!("{address} landed on {main} outside kebbie's push, so kebbie closed it as done."),
                            };
                            tell(&address, messages::ToLead::Landed, &text);
                            notes.push(format!("landed: {text}"));
                        }
                        Err(error) => {
                            drop_mark(state, &address);
                            if let Ok(open) = find_task(repo, Some(task), repo) {
                                let past_its_end = super::finish::ended_since_claimed(state, &open, &address).is_some() && !crate::lead::state_dir().is_ok_and(|dir| super::finish::closing(&dir, &address));
                                let tries = if past_its_end { failed_close(state, &address) } else { 0 };
                                if tries == 1 {
                                    tell(&address, messages::ToLead::LandedAsking, &format!("{address} landed on {main}, but kebbie could not close it: {error}. kebbie tries again each minute; settle the cause, or close it with kebbie done {task} in {}.", name_of(repo)));
                                }
                                notes.push(if past_its_end { format!("landed: {address} could not be closed, try {tries}: {error}") } else { format!("landed: {address} could not be closed: {error}") });
                            }
                        }
                    }
                }
                Ok(Verdict::Open) => {
                    drop_mark(state, &address);
                    if on_branch.is_none() && resting(&seen) && !kept_open(state, &address) && !rebase_in_progress(&slot.path) && is_clean(&slot.path).unwrap_or(false) && !super::finish::stashed(&slot.path, task) && let Some((sha, branch)) = found_on_branch(&slot.path, &upstream) {
                        crate::phase::record(state, &address, "landed", &crate::phase::Event::FoundOnBranch { sha: &sha, branch: &branch });
                    }
                }
                Ok(Verdict::Later) | Err(_) => drop_mark(state, &address),
            }
        }
    }
    let mut fetched: Vec<PathBuf> = Vec::new();
    for watch in crate::ci::all(state).into_iter().filter(|watch| !watch.running() && find_task(&watch.repo, Some(watch.task()), &watch.repo).is_err()) {
        if !fetched.contains(&watch.repo) {
            fetched.push(watch.repo.clone());
            if stale(&watch.repo) {
                let _ = super::fetch(&watch.repo);
            }
        }
        if superseded(&watch, world.gh) {
            notes.push(red_over_on_main(state, &watch, tell));
        }
    }
    for red in crate::ci::holds(state).into_iter().filter(|red| crate::ci::load(state, &red.address).is_none() && !crate::ci::task_open(red, world.log)) {
        if !fetched.contains(&red.repo) {
            fetched.push(red.repo.clone());
            if stale(&red.repo) {
                let _ = super::fetch(&red.repo);
            }
        }
        if superseded(&red, world.gh) {
            notes.push(red_over_on_main(state, &red, tell));
        }
    }
    notes
}

// A later run over the red commit passed: the blocked tasks hear it before the hold ends, so a round that dies between them tells again rather than never, and the lead, once asked for a fix task, hears none is needed.
fn red_over_on_main(state: &Path, red: &crate::ci::Watch, tell: &mut dyn FnMut(&str, messages::ToLead, &str)) -> String {
    if crate::ci::held(state, &red.address) {
        if crate::ci::last_red(state, red) {
            super::unblocked::tell(&red.repo, std::slice::from_ref(&red.address), &super::unblocked::cleared(red));
        }
        tell(&red.address, messages::ToLead::Landed, &format!("CI is green again over the red run of {} ({}) on a later commit, so its hold on {}'s pushes ended; it needs no fix task.", red.address, red.short(), name_of(&red.repo)));
    }
    let waiting = super::red_ci::over(state, red);
    format!("landed: CI is green after {} on a later commit; {} waiting again", red.address, if waiting.is_empty() { "nothing".to_string() } else { waiting.join(", ") })
}

// A task its Claude has no turn in and asks nothing of; a Space gone with it counts too.
fn resting(seen: &Seen) -> bool {
    !seen.question && matches!(seen.status.as_deref(), None | Some("idle" | "done"))
}

// HEAD holds a commit of the task's own that main lacks, on a branch of origin other than main: pushed there by hand, it waits only for that branch to reach main.
fn found_on_branch(path: &Path, upstream: &str) -> Option<(String, String)> {
    let tracking = crate::repo::tracking(upstream);
    let head = head(path)?;
    let made = made(path, &tracking)?;
    if !made.commits.iter().any(|sha| ancestor(path, sha, "HEAD") && !in_upstream(path, sha, upstream)) {
        return None;
    }
    let listed = git(path, &["for-each-ref", "--contains", &head, "--format=%(refname)", "refs/remotes/origin/"]).ok()?;
    let branch = listed.lines().filter(|name| *name != tracking).filter_map(|name| name.strip_prefix("refs/remotes/origin/")).find(|name| *name != "HEAD")?;
    Some((head, branch.to_string()))
}

// A task pushed to its own branch may wait weeks for a release, its Space long closed, so no agent there counts as idle.
fn on_branch(state: &Path, address: &str) -> Option<String> {
    match crate::phase::load(state, address)?.phase {
        crate::phase::Phase::OnBranch { branch, .. } => Some(branch),
        _ => None,
    }
}

fn close_for_real(repo: &Path, task: &str) -> Result<Notice> {
    let state = crate::lead::state_dir()?;
    let address = peers::address(task, &name_of(repo));
    let vault = crate::task_note::linked(&state, &address).and_then(|_| crate::vault_cli::detect());
    close_task(repo, Some(task), vault.as_ref(), None, None, super::finish::Closer::Kebbie)
}

pub fn tick(state: &Path) -> Vec<String> {
    let Some(_lock) = Lock::take(state) else { return Vec::new() };
    let (Ok(workspaces), Ok(agents)) = (crate::herdr::workspaces(), crate::herdr::agents()) else { return Vec::new() };
    let repos: Vec<PathBuf> = crate::status::known_repos(&workspaces, crate::repo::pooled_checkouts()).into_iter().collect();
    let log = messages::load();
    let fresh = |path: &Path| match (crate::herdr::workspaces(), crate::herdr::agents()) {
        (Ok(workspaces), Ok(agents)) => status_of(path, &workspaces, &agents),
        _ => None,
    };
    let world = World { repos: &repos, workspaces: &workspaces, agents: &agents, log: &log, gh: &crate::ci::gh(), began: messages::now(), fresh: Some(&fresh) };
    pass(state, &world, &mut close_for_real, &mut |address, what, text| {
        if let Err(error) = messages::to_lead_about(address, what, text) {
            eprintln!("Could not tell the lead: {error}");
        }
    })
}

pub fn tick_cli() -> Result<String> {
    let notes = tick(&crate::lead::state_dir()?);
    Ok(if notes.is_empty() { "No open task has landed.".to_string() } else { notes.join("\n") })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::tasks::finish::finish;
    use crate::tasks::pool::{create_slot, find_task};
    use crate::tasks::test_support::*;
    use crate::repo::branch_exists;

    fn idle() -> Seen {
        Seen { status: Some("idle".to_string()), question: false, talking: false, done: None }
    }

    fn never(_: &crate::ci::Watch) -> bool {
        panic!("no CI watch is asked about here")
    }

    fn on_main(dir: &Path, slot: &Slot, upstream: &str) {
        git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        git(dir, &["fetch", "--quiet", "origin"]).unwrap();
    }

    // Main has its own d, so the task's commit comes onto it only through a conflict, resolved to the task's d: its patch differs, its tree is the task's.
    fn picked_with_a_resolution(dir: &Path, slot: &Slot) {
        upstream_commit(dir, "d", "main's own d", "main adds d too");
        let fourth = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        assert!(git(dir, &["-c", "user.name=Bo", "-c", "user.email=bo@example.com", "cherry-pick", &fourth]).is_err(), "the pick conflicts");
        std::fs::write(dir.join("d"), "d").unwrap();
        git(dir, &["add", "d"]).unwrap();
        git(dir, &["-c", "user.name=Bo", "-c", "user.email=bo@example.com", "-c", "core.editor=true", "cherry-pick", "--continue"]).unwrap();
        git(dir, &["push", "--quiet", "origin", "HEAD"]).unwrap();
        git(dir, &["fetch", "--quiet", "origin"]).unwrap();
    }

    struct Seen2 {
        workspaces: Vec<Value>,
        agents: Vec<Value>,
    }

    fn herdr(slot: &Slot, status: &str) -> Seen2 {
        Seen2 { workspaces: vec![json!({ "workspace_id": "w1", "worktree": { "checkout_path": slot.path.to_string_lossy() } })], agents: vec![json!({ "workspace_id": "w1", "agent_status": status })] }
    }

    fn world<'a>(repos: &'a [PathBuf], seen: &'a Seen2, log: &'a [Message], gh: &'a str) -> World<'a> {
        World { repos, workspaces: &seen.workspaces, agents: &seen.agents, log, gh, began: messages::now(), fresh: None }
    }

    fn closing_by_finish(state: &Path, upstream: &str) -> impl FnMut(&Path, &str) -> Result<Notice> {
        let (state, upstream) = (state.to_path_buf(), upstream.to_string());
        move |repo: &Path, task: &str| {
            let slot = find_task(repo, Some(task), repo)?;
            finish(repo, &slot, &upstream, &state, None)
        }
    }

    #[test]
    fn a_task_whose_commit_was_cherry_picked_onto_main_with_a_conflict_resolution_closes_in_a_round() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        picked_with_a_resolution(&dir, &slot);
        assert!(git(&slot.path, &["cherry", &upstream, "HEAD"]).unwrap().starts_with('+'), "git cherry does not match the resolved pick");
        let told = RefCell::new(Vec::new());
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let notes = pass(&state, &world(&repos, &seen, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert!(!branch_exists(&dir, "billing"), "closed as done: {notes:?}");
        let address = peers::address("billing", &name_of(&dir));
        assert_eq!(told.borrow().as_slice(), [format!("{address} landed on {} outside kebbie's push, so kebbie closed it as done.", upstream.trim_start_matches("origin/"))], "the lead hears one line");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_whose_close_keeps_failing_hears_it_ended_once_and_the_lead_hears_once() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let git_dir = crate::tasks::pool::task_record(&slot.path).unwrap().parent().unwrap().to_path_buf();
        let writable = std::fs::metadata(&git_dir).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&git_dir, locked).unwrap();
        let repos = [dir.clone()];
        let told = RefCell::new(Vec::new());
        let mut notes = Vec::new();
        for _ in 0..3 {
            notes = pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, what, text| told.borrow_mut().push((what, text.to_string())));
        }
        std::fs::set_permissions(&git_dir, writable).unwrap();
        let ends = messages::load_in(&state).into_iter().filter(|message| message.ended && message.to == address).count();
        assert_eq!(ends, 1, "three rounds whose close failed in its release log the task's end once");
        assert_eq!(told.borrow().len(), 1, "the lead hears of the failing close once: {:?}", told.borrow());
        assert!(told.borrow()[0].0 == messages::ToLead::LandedAsking && told.borrow()[0].1.contains("could not close it"), "{:?}", told.borrow());
        assert!(notes.iter().any(|note| note.contains("try 3")), "the keeper's note counts the tries: {notes:?}");
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, what, text| told.borrow_mut().push((what, text.to_string())));
        assert!(!branch_exists(&dir, "billing"), "the cause gone, the next round closes it");
        assert!(!failed_file(&state, &address).exists(), "a close that went through forgets its failed tries");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_on_its_own_branch_closes_once_its_commits_reach_main_even_with_its_space_gone() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let head = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        git(&slot.path, &["push", "--quiet", "origin", "HEAD:refs/heads/feature/billing"]).unwrap();
        git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        crate::phase::record(&state, &address, "push", &crate::phase::Event::BranchOut { sha: &head, branch: "feature/billing" });
        let told = RefCell::new(Vec::new());
        let repos = [dir.clone()];
        let gone = Seen2 { workspaces: Vec::new(), agents: Vec::new() };
        pass(&state, &world(&repos, &gone, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert!(branch_exists(&dir, "billing") && told.borrow().is_empty(), "on its branch only, it stays open");
        on_main(&dir, &slot, &upstream);
        let notes = pass(&state, &world(&repos, &gone, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert!(!branch_exists(&dir, "billing"), "closed as done with no agent left to ask: {notes:?}");
        assert_eq!(told.borrow().as_slice(), [format!("kebbie closed {address} as done: its commits on feature/billing reached {}.", upstream.trim_start_matches("origin/"))]);
        cleanup(dir, origin, &slot);
    }

    fn by_hand_to(dir: &Path, slot: &Slot, branch: &str) {
        git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:refs/heads/{branch}")]).unwrap();
        git(dir, &["fetch", "--quiet", "origin"]).unwrap();
    }

    fn phase_of(state: &Path, address: &str) -> Option<crate::phase::Phase> {
        crate::phase::load(state, address).map(|record| record.phase)
    }

    #[test]
    fn a_finished_task_pushed_by_hand_to_another_branch_waits_on_branch_and_closes_once_it_reaches_main() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let head = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        crate::phase::record(&state, &address, "report", &crate::phase::Event::Started { prompted: false });
        by_hand_to(&dir, &slot, "release/3.5");
        let told = RefCell::new(Vec::new());
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        pass(&state, &world(&repos, &seen, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert_eq!(phase_of(&state, &address), Some(crate::phase::Phase::OnBranch { sha: head, branch: "release/3.5".to_string() }), "never under Waiting for work");
        assert!(branch_exists(&dir, "billing") && told.borrow().is_empty(), "on another branch only, it stays open");
        on_main(&dir, &slot, &upstream);
        let gone = Seen2 { workspaces: Vec::new(), agents: Vec::new() };
        pass(&state, &world(&repos, &gone, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert!(!branch_exists(&dir, "billing"), "closed once its commits reached main");
        assert_eq!(told.borrow().as_slice(), [format!("kebbie closed {address} as done: its commits on release/3.5 reached {}.", upstream.trim_start_matches("origin/"))]);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_stays_where_it_is_while_it_works_holds_changes_or_has_nothing_of_its_own_on_the_other_branch() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let repos = [dir.clone()];
        let round = |seen: &Seen2, log: &[Message]| { pass(&state, &world(&repos, seen, log, "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {}); };
        by_hand_to(&dir, &slot, "release/3.5");
        crate::phase::record(&state, &address, "report", &crate::phase::Event::Started { prompted: true });
        round(&herdr(&slot, "working"), &[]);
        assert_eq!(phase_of(&state, &address), Some(crate::phase::Phase::Starting), "a task at work keeps its phase");
        crate::phase::forget(&state, &address);
        std::fs::write(slot.path.join("e"), "e").unwrap();
        round(&herdr(&slot, "idle"), &[]);
        assert_eq!(phase_of(&state, &address), None, "uncommitted work is no finished work");
        std::fs::remove_file(slot.path.join("e")).unwrap();
        let fresh = fresh_slot(&dir, &upstream);
        git(&fresh.path, &["switch", "--quiet", "--create", "fresh"]).unwrap();
        by_hand_to(&dir, &fresh, "release/4.0");
        round(&Seen2 { workspaces: Vec::new(), agents: Vec::new() }, &[]);
        assert_eq!(phase_of(&state, &peers::address("fresh", &name_of(&dir))), None, "main's commits on a release branch are not a fresh task's own");
        assert_eq!(phase_of(&state, &address), Some(crate::phase::Phase::OnBranch { sha: git(&slot.path, &["rev-parse", "HEAD"]).unwrap(), branch: "release/3.5".to_string() }), "with its Space gone and its tree clean, it waits on its branch");
        git(&dir, &["worktree", "remove", "--force", &fresh.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_kebbie_pushed_that_waited_for_its_note_closes_with_one_done_line_and_no_word_of_a_push_outside_kebbie() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        crate::phase::record(&state, &address, "push", &crate::phase::Event::Dismissed { kept_open: false });
        let told = RefCell::new(Vec::new());
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let notes = pass(&state, &world(&repos, &seen, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert!(!branch_exists(&dir, "billing"), "closed as done: {notes:?}");
        assert_eq!(told.borrow().as_slice(), [format!("kebbie closed {address} as done, after its push to {}.", upstream.trim_start_matches("origin/"))]);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_rebased_onto_main_and_then_pushed_with_git_counts_as_landed() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "rebase", "--quiet", &upstream]).unwrap();
        on_main(&dir, &slot, &upstream);
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Close);
        cleanup(dir, origin, &slot);
    }

    fn git_at(path: &Path, at: u64, args: &[&str]) {
        let status = std::process::Command::new("git").args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"]).args(args)
            .env("GIT_COMMITTER_DATE", format!("@{at} +0000")).env("GIT_AUTHOR_DATE", format!("@{at} +0000")).current_dir(path).output().unwrap();
        assert!(status.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&status.stderr));
    }

    fn fresh_slot(dir: &Path, upstream: &str) -> Slot {
        create_slot(dir, upstream).unwrap()
    }

    #[test]
    fn a_task_that_only_cherry_picked_a_commit_from_main_has_landed_nothing_of_its_own() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let fresh = fresh_slot(&dir, &upstream);
        git(&fresh.path, &["switch", "--quiet", "--create", "fresh"]).unwrap();
        upstream_commit(&dir, "toolchain", "pinned", "pin the toolchain");
        let fix = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        git(&fresh.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "cherry-pick", &fix]).unwrap();
        let fresh = find_task(&dir, Some("fresh"), &dir).unwrap();
        assert_eq!(verdict(&state, &fresh, "fresh@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Open);
        git(&dir, &["worktree", "remove", "--force", &fresh.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_commit_the_worktree_made_before_the_task_began_is_not_the_tasks() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let branch = upstream.trim_start_matches("origin/");
        let same = fresh_slot(&dir, &upstream);
        std::fs::write(same.path.join("x"), "x").unwrap();
        git(&same.path, &["add", "x"]).unwrap();
        git_at(&same.path, 1_900_000_000, &["commit", "--quiet", "-m", "made just before the branch"]);
        git(&same.path, &["push", "--quiet", "origin", &format!("HEAD:{branch}")]).unwrap();
        git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        git_at(&same.path, 1_900_000_000, &["switch", "--quiet", "--create", "same"]);
        let same = find_task(&dir, Some("same"), &dir).unwrap();
        assert_eq!(verdict(&state, &same, "same@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Open, "its start point is no work of its own, even made in the same second");
        let earlier = fresh_slot(&dir, &upstream);
        let before = git(&earlier.path, &["rev-parse", "HEAD"]).unwrap();
        std::fs::write(earlier.path.join("y"), "y").unwrap();
        git(&earlier.path, &["add", "y"]).unwrap();
        git_at(&earlier.path, 1_000_000_000, &["commit", "--quiet", "-m", "an earlier task's work"]);
        git(&earlier.path, &["push", "--quiet", "origin", &format!("HEAD:{branch}")]).unwrap();
        git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        git_at(&earlier.path, 2_000_000_000, &["switch", "--quiet", "--create", "later", &before]);
        let later = find_task(&dir, Some("later"), &dir).unwrap();
        assert_eq!(verdict(&state, &later, "later@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Open, "what the worktree made for an earlier task is not this one's");
        for path in [&same.path, &later.path] {
            git(&dir, &["worktree", "remove", "--force", &path.to_string_lossy()]).unwrap();
        }
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_rebased_onto_main_afterwards_still_closes() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        land_and_push(&dir, &slot);
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        assert_eq!(git(&slot.path, &["rev-parse", "HEAD"]).unwrap(), git(&dir, &["rev-parse", &upstream]).unwrap(), "the rebase dropped its landed commit");
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Close);
        cleanup(dir, origin, &slot);
    }

    fn land_and_push(dir: &Path, slot: &Slot) {
        upstream_commit(dir, "elsewhere", "x", "someone else's work");
        let fourth = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        git(dir, &["-c", "user.name=Bo", "-c", "user.email=bo@example.com", "cherry-pick", &fourth]).unwrap();
        git(dir, &["push", "--quiet", "origin", "HEAD"]).unwrap();
        git(dir, &["fetch", "--quiet", "origin"]).unwrap();
    }

    #[test]
    fn a_needs_you_report_counts_only_after_both_the_last_turn_and_the_landing() {
        assert!(asks_user(200, Some(150), Some(50)));
        assert!(!asks_user(100, Some(150), Some(50)), "a turn began since: the report is old");
        assert!(!asks_user(40, None, Some(50)), "written before the work landed");
        assert!(asks_user(40, None, None), "the landing unknown, the report is kept");
    }

    #[test]
    fn a_turn_that_starts_after_the_round_looked_keeps_the_task() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let working = |_: &Path| Some("working".to_string());
        let rechecked = World { fresh: Some(&working), ..world(&repos, &seen, &[], "false") };
        pass(&state, &rechecked, &mut |_, _| panic!("its Claude started a turn before the close"), &mut |_, _, _| {});
        let address = peers::address("billing", &name_of(&dir));
        let turns = crate::lead::state_dir().unwrap().join("turns");
        std::fs::create_dir_all(&turns).unwrap();
        std::fs::write(turns.join(&address), messages::now().to_string()).unwrap();
        let turned = World { began: messages::now() - 5, ..world(&repos, &seen, &[], "false") };
        pass(&state, &turned, &mut |_, _| panic!("a turn began while the round ran"), &mut |_, _, _| {});
        let _ = std::fs::remove_file(turns.join(&address));
        assert!(branch_exists(&dir, "billing"));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_with_no_commit_of_its_own_never_closes_even_when_it_only_followed_main_or_started_over() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let fresh = create_slot(&dir, &upstream).unwrap();
        git(&fresh.path, &["switch", "--quiet", "--create", "fresh"]).unwrap();
        let fresh = find_task(&dir, Some("fresh"), &dir).unwrap();
        assert_eq!(verdict(&state, &fresh, "fresh@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Open, "a fresh task is not landed");
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        git(&fresh.path, &["rebase", "--quiet", &upstream]).unwrap();
        assert_eq!(verdict(&state, &fresh, "fresh@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Open, "following main makes no commit of its own");
        git(&slot.path, &["reset", "--quiet", "--hard", &upstream]).unwrap();
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Open, "a task that threw its commit away and started over from main has landed nothing");
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let told = RefCell::new(0);
        pass(&state, &world(&repos, &seen, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| *told.borrow_mut() += 1);
        assert!(branch_exists(&dir, "fresh") && branch_exists(&dir, "billing") && *told.borrow() == 0);
        git(&dir, &["worktree", "remove", "--force", &fresh.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_whose_claude_herdr_cannot_place_is_left_alone_without_a_line() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        for status in [None, Some("unknown".to_string()), Some("starting".to_string())] {
            assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &Seen { status, question: false, talking: false, done: None }, &mut never).unwrap(), Verdict::Later);
        }
        let repos = [dir.clone()];
        let away = Seen2 { workspaces: Vec::new(), agents: Vec::new() };
        pass(&state, &world(&repos, &away, &[], "false"), &mut |_, _| panic!("never closed while herdr cannot say what its Claude does"), &mut |_, _, _| {});
        assert_eq!(mark(&state, &peers::address("billing", &name_of(&dir)), &slot.path), None, "no row text either");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_mid_turn_asking_or_with_uncommitted_changes_is_marked_not_closed_and_closes_once_that_passes() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let working = Seen { status: Some("working".to_string()), question: false, talking: false, done: None };
        assert_eq!(verdict(&state, &slot, &address, &upstream, &working, &mut never).unwrap(), Verdict::Unsure(Unsure::Turn));
        assert_eq!(verdict(&state, &slot, &address, &upstream, &Seen { status: Some("blocked".to_string()), question: false, talking: false, done: None }, &mut never).unwrap(), Verdict::Unsure(Unsure::Prompt));
        assert_eq!(verdict(&state, &slot, &address, &upstream, &Seen { status: Some("done".to_string()), question: true, talking: false, done: None }, &mut never).unwrap(), Verdict::Unsure(Unsure::Question));
        std::fs::write(slot.path.join("d"), "edited").unwrap();
        assert_eq!(verdict(&state, &slot, &address, &upstream, &idle(), &mut never).unwrap(), Verdict::Unsure(Unsure::Uncommitted));
        let repos = [dir.clone()];
        let told = RefCell::new(0);
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| *told.borrow_mut() += 1);
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Uncommitted), "the row says the work landed and the worktree has changes");
        assert_eq!(std::fs::read_to_string(slot.path.join("d")).unwrap(), "edited", "nothing is discarded");
        git(&slot.path, &["checkout", "--", "d"]).unwrap();
        pass(&state, &world(&repos, &herdr(&slot, "working"), &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| *told.borrow_mut() += 1);
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Turn));
        assert!(branch_exists(&dir, "billing") && *told.borrow() == 0, "never closed mid-turn");
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| *told.borrow_mut() += 1);
        assert!(!branch_exists(&dir, "billing") && *told.borrow() == 1, "the turn over, it closes");
        assert_eq!(mark(&state, &address, &slot.path), None);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_with_a_check_for_the_user_is_asked_once_and_stays_open_until_verified() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        crate::verify_after::name(&state, &address, "the refunds page loads").unwrap();
        let repos = [dir.clone()];
        let asked = || crate::kebbie_questions::load(&state).into_iter().filter(|asked| asked.address == address).map(|asked| asked.kind).collect::<Vec<_>>();
        let mut never_closed = |_: &Path, _: &str| -> Result<Notice> { panic!("only the user's Verified closes it") };
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut never_closed, &mut |_, _, _| ());
        assert_eq!(asked(), [crate::kebbie_questions::Kind::Solved], "landed on main, kebbie asks the user instead of closing");
        let question = Seen { status: Some("done".to_string()), question: true, talking: false, done: None };
        assert_eq!(verdict(&state, &slot, &address, &upstream, &question, &mut never).unwrap(), Verdict::Open, "nor asks whether to close it beside the task's own question");
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut never_closed, &mut |_, _, _| ());
        assert_eq!(asked().len(), 1, "asked once");
        let waiting = crate::kebbie_questions::load(&state).into_iter().find(|asked| asked.address == address).unwrap();
        crate::kebbie_questions::answer_in(&state, &crate::permit::Caller::User, &waiting.id, Some(2), "the totals are off", &|_| panic!("Something is wrong never closes")).unwrap();
        assert!(asked().is_empty());
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut never_closed, &mut |_, _, _| ());
        assert_eq!(verdict(&state, &slot, &address, &upstream, &question, &mut never).unwrap(), Verdict::Open);
        assert!(asked().is_empty(), "after Something is wrong nothing is asked again before the fix is pushed");
        git(&dir, &["merge", "--quiet", "--ff-only", &upstream]).unwrap();
        upstream_commit(&dir, "other", "another task's work", "Another task lands");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut never_closed, &mut |_, _, _| ());
        assert!(asked().is_empty(), "rebased onto a main that moved on, the head is another task's commit and no fix");
        commit(&slot.path, "d", "Fix the totals");
        on_main(&dir, &slot, &upstream);
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &[], "false"), &mut never_closed, &mut |_, _, _| ());
        assert_eq!(asked(), [crate::kebbie_questions::Kind::Solved], "the fix on main, however it got there, asks again");
        assert!(crate::verify_after::load(&state, &address).and_then(|held| held.landed).is_some_and(|landed| landed.ends_with("Fix the totals")));
        crate::verify_after::forget(&state, &address);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_stash_made_on_the_task_keeps_it_open_and_done_refuses_it_too() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        commit(&slot.path, "e", "fifth");
        git(&slot.path, &["reset", "--quiet", "--soft", "HEAD~1"]).unwrap();
        git(&slot.path, &["stash", "--quiet"]).unwrap();
        on_main(&dir, &slot, &upstream);
        assert!(is_clean(&slot.path).unwrap(), "git status shows nothing");
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Unsure(Unsure::Uncommitted));
        assert!(finish(&dir, &slot, &upstream, &state, None).unwrap_err().contains("it has a stash"));
        assert!(branch_exists(&dir, "billing"));
        git(&slot.path, &["stash", "drop", "--quiet"]).unwrap();
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Close);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_the_user_talks_with_stays_open_as_landed_and_closes_once_they_have_left_it() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let repos = [dir.clone()];
        let now = messages::now();
        let idle = herdr(&slot, "idle");
        crate::report::record_turn(&state, &address, Some("hur ska openspec-förslaget delas upp?"), now - 60);
        pass(&state, &world(&repos, &idle, &[], "false"), &mut |_, _| panic!("closed between two turns of the user's discussion"), &mut |_, _, _| panic!("the lead hears nothing"));
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Talking), "the row says it landed");
        let mut item = crate::status::tests::task(Some("idle"), None, 1);
        item.landed = Some(Unsure::Talking);
        assert_ne!(item.group(), crate::status::Group::NeedsYou, "no Needs-you card for a talk");
        crate::report::record_turn(&state, &address, Some("och testerna?"), now - QUIET - 120);
        let answered = Message {
            id: "r1".to_string(), at: now - 60, from: address.clone(), to: crate::status::LEAD_LABEL.to_string(), text: "svar".to_string(), held: false,
            report: Some(crate::messages::Report { state: "working".to_string(), next: "nothing".to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        };
        pass(&state, &world(&repos, &idle, std::slice::from_ref(&answered), "false"), &mut |_, _| panic!("a long reply ended a minute ago, the user reads it"), &mut |_, _, _| {});
        crate::report::record_turn(&state, &address, Some(&messages::delivered("kebbie", "kebbie was updated")), now);
        crate::report::record_turn(&state, &address, Some(&messages::delivered(crate::status::LEAD_LABEL, "the push is out")), now);
        let mut focused = herdr(&slot, "idle");
        focused.agents[0]["focused"] = json!(true);
        pass(&state, &world(&repos, &focused, &[], "false"), &mut |_, _| panic!("the user is in its pane"), &mut |_, _, _| {});
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Talking));
        assert!(!talking(&state, &address, false, &[], now), "kebbie's and the lead's messages are no talk of the user's");
        let told = RefCell::new(0);
        pass(&state, &world(&repos, &idle, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| *told.borrow_mut() += 1);
        assert!(!branch_exists(&dir, "billing") && *told.borrow() == 1, "away for {} min and out of its pane, it closes", QUIET / 60);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_in_a_discussion_with_the_user_stays_open_however_long_they_are_away_until_it_closes() {
        let (dir, origin, slot, upstream) = task_with_a_commit("specs");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("specs", &name_of(&dir));
        let repos = [dir.clone()];
        let now = messages::now();
        let idle = herdr(&slot, "idle");
        crate::report::record_turn(&state, &address, Some("hur delar vi upp openspec-förslaget?"), now - 3 * QUIET);
        let mut quiet = |_: &str, _: messages::ToLead, _: &str| {};
        crate::discussion::open_in(&state, crate::discussion::Who { caller: &crate::permit::Caller::Task(address.clone()), me: Some(&address), task: None }, "The OpenSpec proposal", now - 3 * QUIET, &|named| Ok(named.to_string()), crate::discussion::Effects { tell_lead: &mut |_, _| {}, tell_task: &mut |_, _| {} }).unwrap();
        assert!(talking(&state, &address, false, &[], now), "an open discussion is talk, however long ago the user's last turn");
        pass(&state, &world(&repos, &idle, &[], "false"), &mut |_, _| panic!("closed in the middle of the user's discussion"), &mut quiet);
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Talking));
        crate::discussion::forget(&state, &address);
        assert!(!talking(&state, &address, false, &[], now), "once it closes, the quiet rule alone holds");
        pass(&state, &world(&repos, &idle, &[], "false"), &mut closing_by_finish(&state, &upstream), &mut quiet);
        assert!(!branch_exists(&dir, "specs"), "it closes once the discussion has");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn kebbie_never_closes_on_its_own_a_task_the_user_talks_with_while_done_does() {
        let source = include_str!("finish.rs");
        let body = &source[source.find("pub(super) fn close_task(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.find("Closer::Kebbie && super::landed::talking_now(").unwrap() < body.find("finish_landed(").unwrap(), "the refusal comes before anything closes");
        let push = include_str!("push.rs");
        assert_eq!(push.matches("Closer::Kebbie)").count(), push.matches("close_task(").count(), "every close of a push is kebbie's own");
        for at in ["return Ok(match close_pushed(state, \"push\"", "close_pushed(&state, \"ci\""] {
            let before = &push[..push.find(at).unwrap()];
            assert!(before[before.rfind("\n}\n").unwrap()..].contains("kept_for_talk("), "{at} looks for the user's talk first");
        }
        assert!(source.contains("close_task(cwd, name, vault.as_ref(), landed, discard, Closer::User)"), "the user's own done closes at once");
    }

    fn ready(address: &str, next: &str, head: Option<String>, at: u64) -> Message {
        Message {
            id: "r1".to_string(), at, from: address.to_string(), to: crate::status::LEAD_LABEL.to_string(), text: "done".to_string(), held: false,
            report: Some(crate::messages::Report { state: "ready".to_string(), next: next.to_string(), head, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        }
    }

    #[test]
    fn a_task_that_built_nothing_and_reports_ready_asking_nothing_closes_once_idle() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let fresh = create_slot(&dir, &upstream).unwrap();
        git(&fresh.path, &["switch", "--quiet", "--create", "research"]).unwrap();
        let fresh = find_task(&dir, Some("research"), &dir).unwrap();
        let address = peers::address("research", &name_of(&dir));
        let head = git(&fresh.path, &["rev-parse", "HEAD"]).ok();
        let repos = [dir.clone()];
        let seen = herdr(&fresh, "idle");
        let asks = [ready(&address, "läs fynden i noten", head.clone(), messages::now())];
        pass(&state, &world(&repos, &seen, &asks, "false"), &mut |_, task| if task == "research" { panic!("a task that leaves the user something to read waits for them") } else { Err("not this one".to_string()) }, &mut |_, _, _| {});
        assert!(branch_exists(&dir, "research"));
        let stale = [ready(&address, "nothing", Some("0000000".to_string()), messages::now())];
        pass(&state, &world(&repos, &seen, &stale, "false"), &mut |_, task| if task == "research" { panic!("a report on another head is not its word on this one") } else { Err("not this one".to_string()) }, &mut |_, _, _| {});
        let told = RefCell::new(Vec::new());
        let done = [ready(&address, "nothing", head, messages::now())];
        pass(&state, &world(&repos, &seen, &done, "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| told.borrow_mut().push(text.to_string()));
        assert!(!branch_exists(&dir, "research"), "done with nothing to push and nothing for the user, kebbie closes it");
        assert!(told.borrow().iter().any(|text| text.contains("nothing to push and nothing for the user")), "{:?}", told.borrow());
        assert!(crate::kebbie_questions::load(&state).iter().all(|asked| asked.address != address), "and asks nothing");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_the_user_saw_fail_that_reports_no_fix_needed_closes_without_asking_again() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        crate::verify_after::name(&state, &address, "the To check group shows on the phone").unwrap();
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        pass(&state, &world(&repos, &seen, &[], "false"), &mut |_, _| panic!("only the user's Verified closes it"), &mut |_, _, _| ());
        let asked = crate::kebbie_questions::load(&state).into_iter().find(|asked| asked.address == address).unwrap();
        crate::kebbie_questions::answer_in(&state, &crate::permit::Caller::User, &asked.id, Some(2), "dont understand the question", &|_| panic!("Something is wrong never closes")).unwrap();
        let head = git(&slot.path, &["rev-parse", "HEAD"]).ok();
        let before = crate::verify_after::fixing(&state, &address).unwrap().0;
        pass(&state, &world(&repos, &seen, &[ready(&address, "nothing", head.clone(), before - 1)], "false"), &mut |_, _| panic!("a report from before the user saw it fail says nothing of the fix"), &mut |_, _, _| {});
        assert!(branch_exists(&dir, "billing"));
        pass(&state, &world(&repos, &seen, &[ready(&address, "nothing", head, before)], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(!branch_exists(&dir, "billing"), "the task's ready report with nothing to push and no check named is its word that no fix is coming");
        assert!(crate::kebbie_questions::load(&state).iter().all(|asked| asked.address != address), "and the user is not asked to close it");
        assert!(crate::verify_after::load(&state, &address).is_none());
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_that_threw_its_commits_away_and_reports_ready_asking_nothing_closes_too() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        git(&slot.path, &["reset", "--quiet", "--hard", &upstream]).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        let repos = [dir.clone()];
        let done = [ready(&address, "nothing", git(&slot.path, &["rev-parse", "HEAD"]).ok(), messages::now())];
        pass(&state, &world(&repos, &herdr(&slot, "idle"), &done, "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(!branch_exists(&dir, "billing"), "the board hides a done row with nothing to push, so kebbie closes it rather than leave it idle for good");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_whose_earlier_needs_you_mark_is_over_loses_it_even_when_its_check_keeps_it_open() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let report = |state: &str| Message {
            id: "r1".to_string(), at: messages::now(), from: address.clone(), to: crate::status::LEAD_LABEL.to_string(), text: "the hub runs the old build".to_string(), held: false,
            report: Some(crate::messages::Report { state: state.to_string(), next: "roll the hub out".to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        };
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let mut never_closed = |_: &Path, _: &str| -> Result<Notice> { panic!("its check keeps it open") };
        pass(&state, &world(&repos, &seen, &[report("needs-you")], "false"), &mut never_closed, &mut |_, _, _| {});
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Question));
        crate::verify_after::name_in(&state, &address, "the phone shows the new picker", Some(&dir)).unwrap();
        pass(&state, &world(&repos, &seen, &[report("blocked")], "false"), &mut never_closed, &mut |_, _, _| {});
        assert_eq!(mark(&state, &address, &slot.path), None, "the row no longer says it asks the user");
        crate::verify_after::forget(&state, &address);
        crate::ci::forget(&state, &address);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_whose_check_waits_on_a_recorded_rollout_waits_and_never_asks_the_user() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        crate::verify_after::name_in(&state, &address, "the phone shows the new machine picker", Some(&dir)).unwrap();
        let report = |state: &str, next: &str| Message {
            id: "r1".to_string(), at: messages::now(), from: address.clone(), to: crate::status::LEAD_LABEL.to_string(), text: "the hub still runs the old build".to_string(), held: false,
            report: Some(crate::messages::Report { state: state.to_string(), next: next.to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        };
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let mut never_closed = |_: &Path, _: &str| -> Result<Notice> { panic!("a task whose check waits on a rollout is not closed") };
        pass(&state, &world(&repos, &seen, &[report("needs-you", "roll the hub out")], "false"), &mut never_closed, &mut |_, _, _| {});
        crate::tasks::waiting::save_for_test(&state, &address, "pin-hub@ops");
        pass(&state, &world(&repos, &seen, &[report("blocked", "nothing")], "false"), &mut never_closed, &mut |_, _, _| {});
        assert_eq!(mark(&state, &address, &slot.path), None, "a task that waits on a recorded task is no landed task asking the user");
        assert!(crate::kebbie_questions::load(&state).iter().all(|asked| asked.address != address), "nor is the user asked to check it before the rollout is out: {:?}", crate::kebbie_questions::load(&state));
        crate::verify_after::forget(&state, &address);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_needs_you_report_since_its_last_turn_keeps_a_landed_task_for_the_user() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let report = |state: &str| Message {
            id: "r1".to_string(), at: messages::now(), from: address.clone(), to: crate::status::LEAD_LABEL.to_string(), text: "pick one".to_string(), held: false,
            report: Some(crate::messages::Report { state: state.to_string(), next: "choose the wording".to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        };
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let asks = [report("needs-you")];
        pass(&state, &world(&repos, &seen, &asks, "false"), &mut |_, _| panic!("a task that asks the user is not closed"), &mut |_, _, _| {});
        assert_eq!(mark(&state, &address, &slot.path), Some(Unsure::Question), "the row keeps the ask and offers done");
        let mut answered = report("needs-you");
        answered.at = git(&slot.path, &["log", "-1", "--format=%ct", "HEAD"]).unwrap().parse::<u64>().unwrap() - 60;
        pass(&state, &world(&repos, &seen, &[answered], "false"), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(!branch_exists(&dir, "billing"), "a needs-you from before the work landed asked for the push the landing was: it closes");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_landed_task_with_its_own_question_open_goes_to_the_lead_and_puts_no_close_card_to_the_user() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let asked = Message {
            id: "r1".to_string(), at: messages::now(), from: address.clone(), to: crate::status::LEAD_LABEL.to_string(), text: "pick one".to_string(), held: false,
            report: Some(crate::messages::Report { state: "needs-you".to_string(), next: "choose the wording".to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        };
        let repos = [dir.clone()];
        let told = RefCell::new(Vec::new());
        for status in ["idle", "working", "idle", "blocked", "idle"] {
            pass(&state, &world(&repos, &herdr(&slot, status), std::slice::from_ref(&asked), "false"), &mut |_, _| panic!("a task that asks the user is not closed"), &mut |to, _, text| told.borrow_mut().push((to.to_string(), text.to_string())));
        }
        assert!(crate::kebbie_questions::load(&state).iter().all(|card| card.address != address), "the user gets no card about closing it: {:?}", crate::kebbie_questions::load(&state));
        let told = told.into_inner();
        assert_eq!(told.len(), 1, "the lead hears it once for the same head, though the task turns and prompts between rounds: {told:?}");
        assert!(told[0].0 == address && told[0].1.contains("still waits on a question of its own") && told[0].1.contains("kebbie done billing"), "{told:?}");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn kebbies_cards_about_a_task_gone_from_its_repos_worktrees_leave_the_inbox_by_themselves() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let repo = name_of(&dir);
        let (open, gone, elsewhere) = (peers::address("billing", &repo), peers::address("refunds", &repo), peers::address("refunds", "another-repo"));
        for address in [&open, &gone, &elsewhere] {
            crate::kebbie_questions::ask_close(&state, address, &format!("{address} says it is done. Close it?")).unwrap();
        }
        let repos = [dir.clone()];
        let seen = herdr(&slot, "working");
        pass(&state, &world(&repos, &seen, &[], "false"), &mut |_, _| panic!("nothing landed"), &mut |_, _, _| {});
        let left: Vec<String> = crate::kebbie_questions::load(&state).into_iter().map(|asked| asked.address).collect();
        assert_eq!(left, [open.clone(), elsewhere], "the gone task's card goes; the open task's and another repo's stay");
        on_main(&dir, &slot, &upstream);
        finish(&dir, &slot, &upstream, &state, None).unwrap();
        assert!(crate::kebbie_questions::load(&state).iter().all(|asked| asked.address != open), "closing the task takes its cards with it");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_needs_you_report_counts_from_the_first_main_commit_that_carries_the_tasks_change() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        let fourth = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        git(&dir, &["-c", "user.name=Bo", "-c", "user.email=bo@example.com", "cherry-pick", &fourth]).unwrap();
        std::process::Command::new("git").args(["-c", "user.name=Bo", "-c", "user.email=bo@example.com", "commit", "--quiet", "--amend", "--no-edit"]).env("GIT_COMMITTER_DATE", "@2000000000 +0000").current_dir(&dir).status().unwrap();
        git(&dir, &["push", "--quiet", "origin", "HEAD"]).unwrap();
        git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        assert_eq!(landed_at(&slot.path, &upstream), Some(2000000000), "the picked commit, not someone else's before it");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        assert_eq!(landed_at(&slot.path, &upstream), Some(2000000000), "rebased away, the branch's head on main is its landing");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_rows_say_landed_in_place_under_needs_you_or_beside_the_turn() {
        let mut item = crate::status::tests::task(Some("idle"), Some("needs-you"), 1);
        item.landed = Some(Unsure::Uncommitted);
        assert_eq!(item.group(), crate::status::Group::NeedsYou);
        assert_eq!(item.wanted("g").as_deref(), Some("landed on main, but its worktree has uncommitted changes or a stash: commit them, or drop it to discard them"));
        item.landed = Some(Unsure::Question);
        assert_eq!(item.wanted("g"), Some(format!("landed on main · {} closes it", crate::keys::key(crate::keys::Act::Done))));
        let mut turning = crate::status::tests::task(Some("working"), None, 1);
        turning.landed = Some(Unsure::Turn);
        assert_eq!(turning.group(), crate::status::Group::Working);
        assert!(turning.summary().contains("landed on main · kebbie closes it after this turn"), "{}", turning.summary());
        let mut ready = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        assert_eq!(ready.group(), crate::status::Group::ReadyToPush);
        ready.landed = Some(Unsure::Prompt);
        assert_eq!(ready.group(), crate::status::Group::NeedsYou);
        let mut red = crate::status::tests::task(Some("idle"), None, 1);
        red.ci = Some(crate::ci::Watch {
            address: "billing@web".to_string(), repo: PathBuf::new(), slug: "acme/web".to_string(), sha: "abc".to_string(), started_at: 1, checked_at: None, close: true, runs: Vec::new(),
            state: crate::ci::State::Failed { at: 2, what: "deploy · release · Deploy".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        });
        red.ci_outside = Some("pushed outside the deploy window".to_string());
        crate::status::tests::rederive(&mut red);
        assert_eq!(red.group(), crate::status::Group::NeedsYou);
        assert!(red.summary().starts_with("CI failed: deploy · release · Deploy · its Claude says outside the code: pushed outside the deploy window"), "{}", red.summary());
    }

    #[test]
    fn a_close_under_way_wins_and_the_round_neither_closes_again_nor_tells_the_lead() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let address = peers::address("billing", &name_of(&dir));
        let held = super::super::finish::Closing::take(&crate::lead::state_dir().unwrap(), &address).unwrap();
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        let told = RefCell::new(0);
        let notes = pass(&state, &world(&repos, &seen, &[], "false"), &mut close_for_real, &mut |_, _, _| *told.borrow_mut() += 1);
        assert!(notes.iter().any(|note| note.contains("being closed already")), "{notes:?}");
        assert!(branch_exists(&dir, "billing") && *told.borrow() == 0, "the user's done owns the close");
        finish(&dir, &slot, &upstream, &state, None).unwrap();
        drop(held);
        let notes = pass(&state, &world(&repos, &seen, &[], "false"), &mut close_for_real, &mut |_, _, _| *told.borrow_mut() += 1);
        assert!(notes.is_empty() && *told.borrow() == 0, "closed once: {notes:?}");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_push_of_kebbies_own_under_way_holds_the_round_off_even_with_ci_watch_off() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let begun = crate::ci::begin(&state, &dir, "billing@app", "abc", true, crate::ci::Pushed::default());
        assert!(!matches!(begun, crate::ci::Begin::Watching), "origin is not on GitHub, so nothing is watched");
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Later, "between the push and its own close the round keeps off");
        crate::ci::forget(&state, "billing@app");
        assert_eq!(verdict(&state, &slot, "billing@app", &upstream, &idle(), &mut never).unwrap(), Verdict::Close);
        cleanup(dir, origin, &slot);
    }

    fn fake_gh(dir: &Path, runs: &str) -> String {
        let gh = dir.with_extension("gh");
        crate::executable::write(&gh, format!("#!/bin/sh\ncat <<'JSON'\n{runs}\nJSON\n")).unwrap();
        gh.to_string_lossy().to_string()
    }

    fn red_watch(dir: &Path, address: &str, sha: &str, close: bool) -> crate::ci::Watch {
        let failed = crate::ci::Run { id: 1, name: "deploy".to_string(), workflow: "deploy".to_string(), status: "completed".to_string(), conclusion: "failure".to_string(), url: "u".to_string() };
        let passed = crate::ci::Run { id: 2, name: "lint".to_string(), workflow: "lint".to_string(), status: "completed".to_string(), conclusion: "success".to_string(), url: "u".to_string() };
        crate::ci::Watch {
            address: address.to_string(), repo: dir.to_path_buf(), slug: "acme/app".to_string(), sha: sha.to_string(), started_at: 1, checked_at: None, close, runs: vec![failed, passed],
            state: crate::ci::State::Failed { at: 2, what: "deploy · release · Deploy".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        }
    }

    fn run(sha: &str, workflow: &str, conclusion: &str, event: &str) -> String {
        format!(r#"{{"databaseId":1,"name":"{workflow}","workflowName":"{workflow}","status":"completed","conclusion":"{conclusion}","url":"u","headSha":"{sha}","event":"{event}"}}"#)
    }

    #[test]
    fn a_pass_after_a_cancel_on_a_commit_the_clone_lacks_is_fetched_even_right_after_a_fetch() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let watched = git(&dir, &["rev-parse", &upstream]).unwrap();
        let other = dir.with_extension("other");
        let _ = std::fs::remove_dir_all(&other);
        git(&dir, &["clone", "--quiet", &origin.to_string_lossy(), &other.to_string_lossy()]).unwrap();
        commit(&other, "later", "later");
        git(&other, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        let later = git(&other, &["rev-parse", "HEAD"]).unwrap();
        assert!(!crate::sh::succeeds("git", &["cat-file", "-e", &format!("{later}^{{commit}}")], Some(&dir)), "the clone does not hold the later commit");
        std::fs::write(dir.join(".git/FETCH_HEAD"), "").unwrap();
        assert!(!stale(&dir), "and was fetched just now");
        let watch = crate::ci::Watch { sha: watched.clone(), state: crate::ci::State::Running, ..red_watch(&dir, "billing@app", &watched, true) };
        let gh = fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")));
        assert_eq!(after_cancel(&watch, &["deploy".to_string()], &gh), AfterCancel::Passed, "the passing commit is fetched before its ancestry is read");
        std::fs::remove_dir_all(other).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn red_ci_on_the_landing_commit_gives_way_only_when_the_same_workflow_passes_on_a_later_push_that_carries_it() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        git(&dir, &["merge", "--quiet", "--ff-only", &upstream]).unwrap();
        let landing = git(&dir, &["rev-parse", &upstream]).unwrap();
        let before = git(&dir, &["rev-parse", &format!("{upstream}~1")]).unwrap();
        upstream_commit(&dir, "fix", "toolchain", "outside the deploy window no more");
        let later = git(&dir, &["rev-parse", &upstream]).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        let watch = red_watch(&dir, &address, &landing, true);
        let asks = |runs: &[String]| superseded(&watch, &fake_gh(&dir, &format!("[{}]", runs.join(","))));
        assert!(asks(&[run(&later, "deploy", "success", "push"), run(&landing, "deploy", "failure", "push")]));
        assert!(!asks(&[run(&later, "lint", "success", "push")]), "a fast lint passing says nothing about the deploy");
        let mut two = watch.clone();
        two.runs.push(crate::ci::Run { id: 3, name: "test".to_string(), workflow: "test".to_string(), status: "completed".to_string(), conclusion: "failure".to_string(), url: "u".to_string() });
        assert!(!superseded(&two, &fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")))), "every workflow that failed must pass, not one of them");
        assert!(superseded(&two, &fake_gh(&dir, &format!("[{},{}]", run(&later, "deploy", "success", "push"), run(&later, "test", "success", "push")))));
        assert!(!asks(&[run(&later, "deploy", "success", "workflow_dispatch")]), "a run started by hand is not the push's");
        assert!(!asks(&[run(&later, "deploy", "failure", "push")]), "still red later");
        assert!(!asks(&[run(&before, "deploy", "success", "push")]), "green before the landing commit says nothing about it");
        assert!(!asks(&[run(&landing, "deploy", "success", "push")]), "the watched commit is the watch's own business");

        crate::ci::save(&state, &watch).unwrap();
        crate::ci::hold_red(&state, &watch);
        intent::after_red_ci(&state, &dir, &address, intent::By::User).unwrap();
        assert_eq!(verdict(&state, &slot, &address, &upstream, &idle(), &mut |_| false).unwrap(), Verdict::Later, "red and not superseded: it stays under CI failed");
        let green = fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")));
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        pass(&state, &world(&repos, &seen, &[], &green), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(!branch_exists(&dir, "billing"), "landed and its deploy green later: it closes");
        assert!(crate::ci::load(&state, &address).is_none() && intent::pending(&state, &address).is_none(), "the red watch and the push waiting for its fix go");
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_none(), "a red task closed as done holds no other push");
        cleanup(dir, origin, &slot);
    }

    // As close_task does: finish, then settle the CI watch, which forgets it when no wait names the task.
    fn closing_as_done(state: &Path, upstream: &str) -> impl FnMut(&Path, &str) -> Result<Notice> {
        let (state, upstream) = (state.to_path_buf(), upstream.to_string());
        move |repo: &Path, task: &str| {
            let slot = find_task(repo, Some(task), repo)?;
            let closed = finish(repo, &slot, &upstream, &state, None);
            super::super::after::settle_ci(&state, &peers::address(task, &name_of(repo)));
            closed
        }
    }

    #[test]
    fn a_red_task_closed_as_done_once_main_is_green_over_it_holds_no_push_and_asks_the_lead_for_no_fixer() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        git(&dir, &["merge", "--quiet", "--ff-only", &upstream]).unwrap();
        let landing = git(&dir, &["rev-parse", &upstream]).unwrap();
        upstream_commit(&dir, "fix", "toolchain", "fixed outside kebbie");
        let later = git(&dir, &["rev-parse", &upstream]).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        let watch = red_watch(&dir, &address, &landing, true);
        crate::ci::save(&state, &watch).unwrap();
        crate::ci::hold_red(&state, &watch);
        let green = fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")));
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        pass(&state, &world(&repos, &seen, &[], &green), &mut closing_as_done(&state, &upstream), &mut |_, _, _| {});
        assert!(!branch_exists(&dir, "billing"), "landed and green later: it closes");
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_none(), "main is green over the red run, so no other push waits on it");
        let fixer = messages::load().into_iter().filter(|message| message.to == crate::status::LEAD_LABEL && message.text.contains(&format!("kebbie ci fixer {address}"))).count();
        assert_eq!(fixer, 0, "the lead is not told main is still red");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_cancelled_ci_closes_its_task_once_a_later_run_on_main_that_carries_it_passes() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        git(&dir, &["merge", "--quiet", "--ff-only", &upstream]).unwrap();
        let landing = git(&dir, &["rev-parse", &upstream]).unwrap();
        upstream_commit(&dir, "fix", "toolchain", "the hang fixed");
        let later = git(&dir, &["rev-parse", &upstream]).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        let mut watch = red_watch(&dir, &address, &landing, true);
        watch.runs[0].conclusion = "cancelled".to_string();
        watch.state = crate::ci::State::Cancelled { at: 2, what: "deploy · test (3.11)".to_string(), url: String::new() };
        crate::ci::save(&state, &watch).unwrap();
        assert_eq!(verdict(&state, &slot, &address, &upstream, &idle(), &mut |_| false).unwrap(), Verdict::Later, "cancelled and nothing passed since: it stays");
        let green = fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")));
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        pass(&state, &world(&repos, &seen, &[], &green), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(!branch_exists(&dir, "billing"), "a later run of the cancelled workflow passed: it closes without the user");
        assert!(crate::ci::load(&state, &address).is_none());
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_red_watch_stays_when_the_close_fails() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        git(&dir, &["merge", "--quiet", "--ff-only", &upstream]).unwrap();
        let landing = git(&dir, &["rev-parse", &upstream]).unwrap();
        upstream_commit(&dir, "fix", "toolchain", "later");
        let later = git(&dir, &["rev-parse", &upstream]).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        crate::ci::save(&state, &red_watch(&dir, &address, &landing, true)).unwrap();
        let green = fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")));
        let repos = [dir.clone()];
        let seen = herdr(&slot, "idle");
        pass(&state, &world(&repos, &seen, &[], &green), &mut |_, _| Err("no".to_string()), &mut |_, _, _| {});
        assert!(crate::ci::load(&state, &address).is_some(), "the red stays on the row until the task really closes");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_hold_of_a_dropped_red_task_ends_once_a_later_run_over_it_passes() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let landing = git(&dir, &["rev-parse", &upstream]).unwrap();
        finish(&dir, &slot, &upstream, &state, None).unwrap();
        upstream_commit(&dir, "fix", "toolchain", "fixed outside kebbie");
        let later = git(&dir, &["rev-parse", &upstream]).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        crate::ci::hold_red(&state, &red_watch(&dir, &address, &landing, false));
        let blocked = messages::Report { state: "blocked".to_string(), next: "nothing".to_string(), head: None, after: Vec::new() };
        messages::log_report(&peers::address("copy", &name_of(&dir)), &blocked, "waiting for main").unwrap();
        let repos = [dir.clone()];
        let seen = Seen2 { workspaces: Vec::new(), agents: Vec::new() };
        pass(&state, &world(&repos, &seen, &[], &fake_gh(&dir, &format!("[{}]", run(&landing, "deploy", "failure", "push")))), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_some(), "still red: the hold stays without its watch");
        let lead = RefCell::new(Vec::new());
        pass(&state, &world(&repos, &seen, &[], &fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")))), &mut closing_by_finish(&state, &upstream), &mut |_, _, text| lead.borrow_mut().push(text.to_string()));
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_none(), "green over the red commit ends the hold its dropped task left");
        assert!(lead.borrow().len() == 1 && lead.borrow()[0].contains("needs no fix task"), "the lead, asked for a fix task, hears none is needed: {:?}", lead.borrow());
        let told: Vec<String> = messages::load().into_iter().filter(|message| message.to == peers::address("copy", &name_of(&dir))).map(|message| message.text).collect();
        assert!(told.len() == 1 && told[0].starts_with("main is green again"), "the blocked task hears it once: {told:?}");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_wait_blocked_by_red_ci_waits_again_once_a_later_commit_is_green() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        on_main(&dir, &slot, &upstream);
        let landing = git(&dir, &["rev-parse", &upstream]).unwrap();
        finish(&dir, &slot, &upstream, &state, None).unwrap();
        let elsewhere = dir.with_extension("elsewhere");
        let _ = std::fs::remove_dir_all(&elsewhere);
        git(&dir, &["clone", "--quiet", &origin.to_string_lossy(), &elsewhere.to_string_lossy()]).unwrap();
        let later = commit(&elsewhere, "fix", "fix the toolchain");
        git(&elsewhere, &["push", "--quiet", "origin", "HEAD"]).unwrap();
        std::fs::remove_dir_all(&elsewhere).unwrap();
        assert!(git(&dir, &["cat-file", "-e", &later]).is_err(), "the later commit is on origin only");
        let old = std::fs::File::options().write(true).open(dir.join(".git/FETCH_HEAD")).unwrap();
        old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        let address = peers::address("billing", &name_of(&dir));
        crate::ci::save(&state, &red_watch(&dir, &address, &landing, false)).unwrap();
        crate::ci::hold_red(&state, &red_watch(&dir, &address, &landing, false));
        let wait = super::super::after::Wait {
            task: "invoices".to_string(), repo: dir.clone(), after: vec![super::super::after::Dep { address: address.clone(), repo: dir.clone() }], prompt: "go".to_string(), mode: None, profile: None, backlog: None,
            by: intent::By::User, at: 1, blocked: Some(format!("{address} landed with red CI, so invoices did not start")), gone_since: None, why: None, starts_at: None, out_of_the_way: Vec::new(), notes: Vec::new(),
        };
        super::super::after::save(&state, &wait).unwrap();
        let repos = [dir.clone()];
        let green = fake_gh(&dir, &format!("[{}]", run(&later, "deploy", "success", "push")));
        let seen = Seen2 { workspaces: Vec::new(), agents: Vec::new() };
        pass(&state, &world(&repos, &seen, &[], &green), &mut closing_by_finish(&state, &upstream), &mut |_, _, _| {});
        assert!(crate::ci::load(&state, &address).is_none(), "the red watch goes, so the wait reads the task as done");
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_none(), "a later commit green over the red run holds no other push");
        assert_eq!(super::super::after::load(&state, &wait.address()).unwrap().blocked, None, "and the wait blocked only by that red waits again");
        cleanup(dir, origin, &slot);
    }
}

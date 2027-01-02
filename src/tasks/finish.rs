use std::path::Path;

use crate::herdr;
use crate::lead::state_dir;
use crate::messages;
use crate::notice::{Notice, Tone};
use crate::peers;
use crate::project_landed::Leaving;
use crate::repo::{ahead_behind, changed_count, default_branch, git, git_writing, is_clean, main_checkout, name_of};
use crate::board::widgets::plural;
use crate::sh::Result;
use super::approval::forget_approval;
use super::launch::forget_session;
use super::{fast_forward_main, fetch};
use super::pool::{Slot, find_task, release, task_of};
use super::started::{NoteBack, forget_start, forget_start_in, note_to_backlog};

// Stops a task for good: its work is discarded, its worktree and Space go, and the backlog item it came from returns.
pub fn reset(cwd: &Path, name: Option<&str>) -> Result<String> {
    let repo = main_checkout(cwd)?;
    let slot = find_task(&repo, name, cwd)?;
    let task = task_of(&slot).to_string();
    let upstream = default_branch(&repo)?;
    let discarded = git(&slot.path, &["log", "--format=%h %s", &format!("{}..HEAD", crate::repo::tracking(&upstream))]).unwrap_or_default();
    let items = forget_start(&task, &repo).map(|text| crate::task_note::items(&text)).unwrap_or_default();
    let state = state_dir()?;
    let address = peers::address(&task, &name_of(&repo));
    let vault = items.iter().any(|item| crate::vault_cli::is_note(item)).then(crate::vault_cli::detect).flatten();
    let dropped = discard(&repo, Some(&task), true, "reset", None)?;
    let mut shown = Notice::new(Tone::Done, "Reset: its work is discarded").next(if items.is_empty() { "Its worktree is free for the next task.".to_string() } else { "Its backlog item is back on the Backlog page.".to_string() });
    shown.details = dropped.details;
    let mut notice = format!("The user reset {task}: it is gone, and its work was discarded and will never be pushed.");
    if !discarded.is_empty() {
        notice.push_str(&format!(" Discarded: {}.", discarded.lines().collect::<Vec<_>>().join("; ")));
    }
    for item in &items {
        match vault.as_ref().filter(|_| crate::vault_cli::is_note(item)).map(|cli| note_to_backlog(cli, &state, &task, &address, item)) {
            Some(NoteBack::Shared) => shown = shown.detail("note", format!("{item} stays open for the task's other halves")),
            Some(NoteBack::Elsewhere(claim)) => shown = shown.detail("note", crate::task_note::held_text(item, &claim, crate::backlog::today())),
            Some(NoteBack::Gone) => shown = shown.detail("note", crate::task_note::gone_text(item)),
            Some(NoteBack::Back(path)) => notice.push_str(&format!(" kebbie put its note {path} back in the backlog.")),
            Some(NoteBack::Failed(error)) => {
                shown = shown.detail("note", format!("{item} could not go back to the backlog ({error}); set its status to backlog in the vault"));
                notice.push_str(&crate::backlog::reset_notice(item));
            }
            None => notice.push_str(&crate::backlog::reset_notice(item)),
        }
    }
    if let Some(line) = crate::vault_card::end(vault.as_ref(), &state, &address) {
        shown = shown.detail("card", line);
    }
    notice.push_str(" Drop any review or recommendation about it.");
    if let Err(error) = messages::to_lead_about(&address, messages::ToLead::TaskEnded, &notice) {
        eprintln!("Could not tell the lead: {error}");
    }
    shown.ok()
}

// Last step of done and drop: closing the Space ends the task's Claude, which may be the one running this.
fn close_space(workspace: Option<String>) -> Option<String> {
    match workspace.map(|workspace| herdr::close_workspace(&workspace)) {
        Some(Err(error)) => Some(format!("could not be closed: {error}")),
        _ => None,
    }
}

pub fn done(cwd: &Path, name: Option<&str>) -> Result<String> {
    done_landed(cwd, name, None)
}

// The board's Done on a task that built nothing: the uncommitted changes the user was shown, and only those, are discarded before it closes.
pub fn done_discarding(cwd: &Path, name: Option<&str>, seen: &[String]) -> Result<String> {
    close_with(cwd, name, None, Some(seen))
}

// landed: the commits a push already out named, which the branch no longer holds.
pub fn done_landed(cwd: &Path, name: Option<&str>, landed: Option<&str>) -> Result<String> {
    close_with(cwd, name, landed, None)
}

fn close_with(cwd: &Path, name: Option<&str>, landed: Option<&str>, discard: Option<&[String]>) -> Result<String> {
    let repo = main_checkout(cwd)?;
    let state = state_dir()?;
    let slot = match to_close(&repo, name, cwd, &state)? {
        ToClose::Open(slot) => slot,
        ToClose::Closed(closed) => return Ok(closed.to_string()),
    };
    let address = peers::address(task_of(&slot), &name_of(&repo));
    let vault = crate::task_note::linked(&state, &address).and_then(|_| crate::vault_cli::detect());
    close_task(cwd, name, vault.as_ref(), landed, discard, Closer::User).map(|closed| closed.to_string())
}

// Who closes: the user's own done closes at once, kebbie on its own never while the user talks with the task.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Closer {
    User,
    Kebbie,
}

enum ToClose {
    Open(Slot),
    Closed(Notice),
}

// Every close looks its task up here, so one closed before answers Closed already rather than No task.
fn to_close(repo: &Path, name: Option<&str>, cwd: &Path, state: &Path) -> Result<ToClose> {
    match find_task(repo, name, cwd) {
        Ok(slot) => Ok(ToClose::Open(slot)),
        Err(error) => closed_before(repo, name, state).map(ToClose::Closed).ok_or(error),
    }
}

pub(super) fn close_task(cwd: &Path, name: Option<&str>, vault: Option<&crate::vault_cli::Cli>, landed: Option<&str>, discard: Option<&[String]>, by: Closer) -> Result<Notice> {
    let repo = main_checkout(cwd)?;
    let found = match to_close(&repo, name, cwd, &state_dir()?)? {
        ToClose::Open(found) => found,
        ToClose::Closed(closed) => return Ok(closed),
    };
    let _closing = Closing::take(&state_dir()?, &peers::address(task_of(&found), &name_of(&repo)))?;
    let slot = find_task(&repo, name, cwd)?;
    fetch(&repo)?;
    let upstream = default_branch(&repo)?;
    let workspace = herdr::workspace_for(&slot.path)?;
    let address = peers::address(task_of(&slot), &name_of(&repo));
    let state = crate::lead::state_dir()?;
    if by == Closer::Kebbie && super::landed::talking_now(&state, &address, &slot.path) {
        let later = match crate::discussion::load_in(&state, &address) {
            Some(discussion) => format!("kebbie closes it once the user closes their discussion on \"{}\".", discussion.topic),
            None => format!("kebbie closes it once they have left it {} min.", super::landed::QUIET / 60),
        };
        return Notice::new(Tone::NotNow, "Not closed: the user is talking with the task").next(later).detail("task", task_of(&slot)).err();
    }
    let landed = landed.map(str::to_string).or_else(|| crate::ci::load(&state, &address).map(|watch| watch.pushed.commits).filter(|commits| !commits.is_empty()))
        .or_else(|| super::landed::pushed_kept(&state, &address))
        .or_else(|| git(&slot.path, &["log", "--reverse", "--format=%h %s", &format!("{}..HEAD", crate::repo::tracking(&upstream))]).ok().filter(|commits| !commits.is_empty()));
    let main = upstream.trim_start_matches("origin/").to_string();
    let leaving = if super::landed::made_nothing(&slot.path, &upstream) { Leaving::Dropped } else { Leaving::Landed { onto: &main } };
    let finished = finish_landed(&repo, &slot, &upstream, &crate::lead::state_dir()?, vault, landed.as_deref(), discard)?;
    forget_closed(task_of(&slot), &repo, &state, leaving);
    let finished = name_open_halves(finished, task_of(&slot), &repo, &state, "done");
    Ok(match close_space(workspace) {
        Some(error) => finished.detail("space", error),
        None => finished,
    })
}

// What a closed task leaves behind goes, so a later task by the same name starts clean.
fn forget_closed(task: &str, repo: &Path, state: &Path, leaving: Leaving) {
    let address = peers::address(task, &name_of(repo));
    forget_session(task, repo);
    forget_approval(task, repo);
    super::plan::forget(task, repo);
    crate::kebbie_questions::forget(&address);
    crate::commit_tests::forget(task, repo);
    super::accept::forget(task, repo);
    crate::permit::forget(&address);
    super::follow::forget(&address);
    super::park::forget(&address);
    crate::review::forget(task, repo);
    crate::assessment::forget(task, repo);
    crate::obstacle::forget(task, repo);
    crate::rules_check::forget(task, repo);
    crate::report::forget_card(task, repo, leaving);
    crate::evidence::forget(task, repo);
    super::after::settle_ci(state, &address);
    crate::recover::forget(state, &address);
    forget_held_prompt(&address);
    crate::discussion::forget(state, &address);
}

// A close cut off once the task's end was on record finished its work already: closing it again finishes the rest, the Space it left among it, and says so.
fn closed_before(repo: &Path, name: Option<&str>, state: &Path) -> Option<Notice> {
    let task = name?;
    let address = peers::address(task, &name_of(repo));
    let end = messages::load_in(state).into_iter().rfind(|message| message.ended && message.to == address)?;
    (messages::ended_how(&end) == Some("done")).then_some(())?;
    super::after::load(state, &address).is_none().then_some(())?;
    let main = default_branch(repo).map(|upstream| upstream.trim_start_matches("origin/").to_string()).unwrap_or_default();
    forget_closed(task, repo, state, Leaving::Landed { onto: &main });
    let closed = Notice::new(Tone::Done, "Closed already: its work is on the default branch").detail("task", task);
    Some(super::left_spaces::close_in(state, repo).lines.into_iter().fold(closed, |closed, line| closed.detail("space", line)))
}

// A close retried after its release failed finds its end on record since the slot was claimed, and the task hears it ended once; Some(true) when the task spoke since that end.
pub(super) fn ended_since_claimed(state: &Path, slot: &Slot, address: &str) -> Option<bool> {
    let claimed = super::pool::task_record(&slot.path).and_then(|record| record.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok())?;
    let log = messages::load_in(state);
    let end = log.iter().rposition(|message| message.to == address && message.at >= claimed.as_secs() && messages::ended_how(message) == Some("done"))?;
    Some(log[end + 1..].iter().any(|message| message.from == address))
}

#[cfg(test)]
pub(super) fn finish(repo: &Path, slot: &Slot, upstream: &str, state: &Path, vault: Option<&crate::vault_cli::Cli>) -> Result<Notice> {
    finish_landed(repo, slot, upstream, state, vault, None, None)
}

pub(super) fn finish_landed(repo: &Path, slot: &Slot, upstream: &str, state: &Path, vault: Option<&crate::vault_cli::Cli>, landed: Option<&str>, discard: Option<&[String]>) -> Result<Notice> {
    let task = task_of(slot);
    let built = !super::landed::made_nothing(&slot.path, upstream);
    let outcome = if built { "its commits are on the default branch" } else { "it built nothing" };
    let discarded = discard_unbuilt(slot, upstream, built, discard)?;
    if stashed(&slot.path, task) {
        return Notice::new(Tone::You, "Not closed: it has a stash").you("Apply and commit it in its Space, or drop it there with git stash drop.").detail("task", task).err();
    }
    let missing = missing_from(&slot.path, upstream)?;
    if !missing.is_empty() {
        let main = upstream.trim_start_matches("origin/");
        return Notice::new(Tone::You, format!("Not closed: some of its commits are not on {main}")).you("Push them first, or drop the task.").detail("task", task).detail("commits", missing.join("\n")).err();
    }
    // The end goes on record before the worktree is freed, so a close cut off past here never leaves a task that is neither open nor done.
    let ended = ended_since_claimed(state, slot, &peers::address(task, &name_of(repo)));
    if ended.is_none() {
        messages::log_end_in(state, task, &name_of(repo), "done", landed, None).map_err(|error| format!("Not closed: kebbie could not record that {task} is done, so its worktree stays as it is: {error}"))?;
    }
    let freed = release(repo, slot, upstream)?;
    // What the task reported after its end would show as the latest report of a later task by the name: the end that closes it goes on record after it.
    if ended == Some(true) && let Err(error) = messages::log_end_in(state, task, &name_of(repo), "done", landed, None) {
        eprintln!("Could not record that {task} is done: {error}");
    }
    let address = peers::address(task, &name_of(repo));
    forget_address(state, &address);
    let mut said = Vec::new();
    for item in forget_start_in(state, task, repo).map(|text| crate::task_note::items(&text)).unwrap_or_default() {
        let told = match vault.filter(|_| crate::vault_cli::is_note(&item)) {
            Some(_) if crate::task_note::held_elsewhere(state, task, &address, &item) => {
                said.push(format!("{item} stays open for the task's other halves"));
                continue;
            }
            Some(cli) => match crate::task_note::release_at_done(cli, state, &item, task, &name_of(repo)) {
                crate::vault_cli::Released::Held(claim) => {
                    said.push(crate::task_note::held_text(&item, &claim, crate::backlog::today()));
                    messages::to_lead_about(&address, messages::ToLead::NoteUnsettled, &format!("{task} is done and {outcome}, but {} on {} has taken over its note {item}, so kebbie left the note open: settle it with the user.", claim.task, claim.machine))
                }
                crate::vault_cli::Released::Gone => {
                    said.push(crate::task_note::gone_text(&item));
                    messages::to_lead_about(&address, messages::ToLead::TaskEnded, &format!("{task} is done and {outcome}; its note {item} is gone from the vault, so there was nothing to close."))
                }
                crate::vault_cli::Released::Done => close_note(cli, task, &address, outcome, &item, &mut said),
            },
            None => messages::to_lead_about(&address, messages::ToLead::NoteUnsettled, &crate::backlog::done_notice(task, &item)),
        };
        if let Err(error) = told {
            eprintln!("Could not tell the lead: {error}");
        }
    }
    said.extend(crate::vault_card::end(vault, state, &address));
    let main = upstream.trim_start_matches("origin/");
    let headline = if built { format!("Closed: its work is on {main}") } else { "Closed: nothing was built".to_string() };
    let mut closed = Notice::new(Tone::Done, headline).next(format!("{} is free for the next task.", name_of(&slot.path)));
    for note in said {
        closed = closed.detail("note", note);
    }
    if !discarded.is_empty() {
        closed = closed.detail("discarded", discarded.join(", "));
    }
    if let Some(freed) = freed {
        closed = closed.detail("freed", freed);
    }
    Ok(closed.detail("checkout", fast_forward_main(repo, upstream)?))
}

// Uncommitted changes refuse a close, except on a task that never made a commit whose changes are exactly the ones the user saw and chose to discard.
fn discard_unbuilt(slot: &Slot, upstream: &str, built: bool, seen: Option<&[String]>) -> Result<Vec<String>> {
    let task = task_of(slot);
    if is_clean(&slot.path)? {
        return Ok(Vec::new());
    }
    let changes = crate::repo::changed_files(&slot.path)?;
    if built || ahead_behind(&slot.path, upstream)?.0 > 0 {
        return Notice::new(Tone::You, "Not closed: it has uncommitted changes").you("Commit them in its Space, or drop the task.").detail("task", task).err();
    }
    match seen {
        None => Notice::new(Tone::You, "Not closed: nothing was built, but it has uncommitted changes").you("Close it with Done on the board, which names them and discards them, or commit them in its Space.").detail("task", task).detail("changes", changes.join(", ")).err(),
        Some(seen) if seen != changes.as_slice() => Notice::new(Tone::NotNow, "Not closed: its uncommitted changes are not the ones you were shown").you("Choose Done again to see them as they are now.").detail("task", task).detail("changes", changes.join(", ")).err(),
        Some(_) => {
            git_writing(&slot.path, &["reset", "--quiet", "--hard"])?;
            git_writing(&slot.path, &["clean", "-fdq"])?;
            Ok(changes)
        }
    }
}

fn close_note(cli: &crate::vault_cli::Cli, task: &str, address: &str, outcome: &str, item: &str, said: &mut Vec<String>) -> Result<()> {
    match crate::task_note::close(cli, item) {
        Ok(path) => {
            said.push(format!("closed ({path})"));
            messages::to_lead_about(address, messages::ToLead::TaskEnded, &format!("{task} is done and {outcome}; kebbie closed its note {item}."))
        }
        Err(error) => {
            said.push(format!("{item} could not be closed ({error})"));
            messages::to_lead_about(address, messages::ToLead::NoteUnsettled, &format!("{task} is done and {outcome}, but kebbie could not close its note {item} ({error}): close it with the vault tools."))
        }
    }
}

// Stashes are shared by every worktree of the repo; git names the branch each was made on.
pub(super) fn stashed(path: &Path, branch: &str) -> bool {
    git(path, &["stash", "list", "--format=%gs"]).unwrap_or_default().lines().any(|line| line.starts_with(&format!("WIP on {branch}:")) || line.starts_with(&format!("On {branch}:")))
}

// The task is looked up again once this is held: a close that won the race has freed it already.
pub(super) struct Closing(std::fs::File);

fn closing_file(state: &Path, address: &str) -> std::path::PathBuf {
    state.join("closing").join(format!("{address}.lock"))
}

const CLOSING_TRIES: u32 = 40;

impl Closing {
    // A probe holds the lock shared for an instant, so a busy lock is tried again for a moment before it counts as another close.
    pub(super) fn take(state: &Path, address: &str) -> Result<Closing> {
        let file = crate::state::append_to(&closing_file(state, address)).map_err(|error| error.to_string())?;
        for _ in 0..CLOSING_TRIES {
            if try_flock(&file, libc::LOCK_EX)? {
                return Ok(Closing(file));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Notice::new(Tone::NotNow, "It is being closed already").detail("task", address).err()
    }
}

// Ok(false) only when another descriptor holds the lock; an interrupted call is made again.
fn try_flock(file: &std::fs::File, operation: libc::c_int) -> Result<bool> {
    loop {
        // SAFETY: flock on a descriptor this File owns.
        if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(file), operation | libc::LOCK_NB) } == 0 {
            return Ok(true);
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EWOULDBLOCK) => return Ok(false),
            _ => return Err(format!("could not lock the close lock: {error}")),
        }
    }
}

// Whether a done, drop or reset of the task holds its lock now; the probe creates no file and unlocks at once, and a take waits out that instant.
pub(super) fn closing(state: &Path, address: &str) -> bool {
    let Ok(file) = std::fs::File::open(closing_file(state, address)) else { return false };
    match try_flock(&file, libc::LOCK_SH) {
        Ok(true) => {
            // SAFETY: unlocks the descriptor this File owns, for every forked copy of it.
            unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&file), libc::LOCK_UN) };
            false
        }
        Ok(false) => true,
        Err(_) => false,
    }
}

impl Drop for Closing {
    // A child forked by another thread holds a copy of the descriptor until it execs; unlocking releases the lock for every copy at once.
    fn drop(&mut self) {
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&self.0), libc::LOCK_UN) };
    }
}

// The branch's commits whose change upstream lacks, as "sha subject"; empty when every change landed, however it was cherry-picked or squashed.
pub(super) fn missing_from(path: &Path, upstream: &str) -> Result<Vec<String>> {
    unlanded(path, upstream, "HEAD")
}

pub(super) fn unlanded(path: &Path, upstream: &str, rev: &str) -> Result<Vec<String>> {
    let upstream = &crate::repo::tracking(upstream);
    let unmatched: Vec<String> = git(path, &["cherry", "-v", "--abbrev", upstream, rev])?.lines()
        .filter_map(|line| line.strip_prefix("+ ")).map(str::to_string).collect();
    if unmatched.is_empty() {
        return Ok(unmatched);
    }
    let merged = git(path, &["merge-tree", "--write-tree", upstream, rev]);
    if merged.is_ok_and(|tree| tree.lines().next() == git(path, &["rev-parse", &format!("{upstream}^{{tree}}")]).ok().as_deref()) {
        return Ok(Vec::new());
    }
    Ok(unmatched)
}

pub fn drop(cwd: &Path, name: Option<&str>, force: bool) -> Result<String> {
    discard(cwd, name, force, "dropped", None).map(|dropped| dropped.to_string())
}

// The refusal of a drop that would discard work names the flag that discards it, so the board can ask again with it.
pub const FORCE: &str = "--force";

pub const ROUTINE_OK: &str = "routine-ok";

// A routine's ok closes its task as a drop does, and its end line says ok so a task waiting on it starts.
pub fn drop_routine_ok(cwd: &Path) -> Result<String> {
    discard(cwd, None, false, "dropped", Some(ROUTINE_OK)).map(|dropped| dropped.to_string())
}

fn discard(cwd: &Path, name: Option<&str>, force: bool, how: &str, kind: Option<&str>) -> Result<Notice> {
    let repo = main_checkout(cwd)?;
    let _closing = Closing::take(&state_dir()?, &peers::address(task_of(&find_task(&repo, name, cwd)?), &name_of(&repo)))?;
    let slot = find_task(&repo, name, cwd)?;
    let task = task_of(&slot);
    let upstream = default_branch(&repo)?;
    let changed = changed_count(&slot.path)?;
    let (ahead, _) = ahead_behind(&slot.path, &upstream)?;
    if !force && (changed > 0 || ahead > 0) {
        let main = upstream.trim_start_matches("origin/");
        return Notice::new(Tone::You, format!("Not dropped: it has {} and {} not on {main}", plural(changed, "uncommitted change"), plural(ahead, "commit")))
            .you(format!("Drop it with {FORCE} to discard them.")).detail("task", task).err();
    }
    let taken_off = super::stage::take_off_before_discard(&state_dir()?, &crate::permit::caller(), &repo, &slot)?;
    let workspace = herdr::workspace_for(&slot.path)?;
    if force {
        git_writing(&slot.path, &["reset", "--quiet", "--hard"])?;
        git_writing(&slot.path, &["clean", "-fdq"])?;
    }
    let freed = release(&repo, &slot, &upstream)?;
    let notes: Vec<String> = forget_start(task, &repo).map(|text| crate::task_note::items(&text)).unwrap_or_default().into_iter().filter(|item| crate::vault_cli::is_note(item)).collect();
    let mut said = Vec::new();
    if let Ok(state) = state_dir() {
        let address = peers::address(task, &name_of(&repo));
        forget_address(&state, &address);
        let vault = if notes.is_empty() { None } else { crate::vault_cli::detect() };
        said = dropped_notes(vault.as_ref(), &state, task, &address, &notes);
        said.extend(crate::vault_card::end(vault.as_ref(), &state, &address));
    }
    forget_session(task, &repo);
    forget_approval(task, &repo);
    super::plan::forget(task, &repo);
    crate::kebbie_questions::forget(&peers::address(task, &name_of(&repo)));
    crate::commit_tests::forget(task, &repo);
    super::accept::forget(task, &repo);
    crate::permit::forget(&peers::address(task, &name_of(&repo)));
    super::follow::forget(&peers::address(task, &name_of(&repo)));
    super::park::forget(&peers::address(task, &name_of(&repo)));
    crate::review::forget(task, &repo);
    crate::assessment::forget(task, &repo);
    crate::obstacle::forget(task, &repo);
    crate::rules_check::forget(task, &repo);
    crate::report::forget_card(task, &repo, Leaving::Dropped);
    crate::evidence::forget(task, &repo);
    if let Ok(state) = state_dir() {
        crate::ci::forget(&state, &peers::address(task, &name_of(&repo)));
        crate::ci::forget_failed_check(&state, &peers::address(task, &name_of(&repo)));
        crate::recover::forget(&state, &peers::address(task, &name_of(&repo)));
    }
    forget_held_prompt(&peers::address(task, &name_of(&repo)));
    end_life(task, &repo, how, None, kind);
    let mut dropped = Notice::new(Tone::Done, "Dropped").next(format!("{} is free for the next task.", name_of(&slot.path)));
    if let Ok(state) = state_dir() {
        dropped = name_open_halves(dropped, task, &repo, &state, how);
    }
    if taken_off.is_some() {
        dropped = dropped.detail("main", "its commits were taken off local main first");
    }
    for note in said {
        dropped = dropped.detail("note", note);
    }
    if let Some(freed) = freed {
        dropped = dropped.detail("freed", freed);
    }
    if let Some(error) = close_space(workspace) {
        dropped = dropped.detail("space", error);
    }
    Ok(dropped)
}

// A dropped task's note goes back to the backlog as a reset's does, so no active note is left without a task; without the vault nothing is asked.
fn dropped_notes(vault: Option<&crate::vault_cli::Cli>, state: &Path, task: &str, address: &str, notes: &[String]) -> Vec<String> {
    let Some(cli) = vault else { return Vec::new() };
    notes.iter().map(|note| match note_to_backlog(cli, state, task, address, note) {
        NoteBack::Shared => format!("{note} stays open for the task's other halves"),
        NoteBack::Elsewhere(claim) => crate::task_note::held_text(note, &claim, crate::backlog::today()),
        NoteBack::Gone => crate::task_note::gone_text(note),
        NoteBack::Back(path) => format!("back in the backlog ({path})"),
        NoteBack::Failed(error) => format!("{note} could not go back to the backlog ({error}); set its status to backlog in the vault"),
    }).collect()
}

pub(super) fn forget_address(state: &Path, address: &str) {
    let queued = super::intent::load(state, address);
    super::intent::forget(state, address);
    if let Some(queued) = queued {
        super::line::restamp(state, &queued.repo);
    }
    super::intent::forget_left(state, address);
    super::intent::forget_left_count(state, address);
    super::permitted::forget(state, address);
    super::stopped::forget(state, address);
    super::lead_wait::forget(state, address);
    crate::phase::forget(state, address);
    crate::discussion::forget(state, address);
    crate::typing::forget_unsent(state, address);
    crate::recipe::forget_in(state, address);
    crate::projects::leave(state, address);
    crate::decisions::archive(state, address, messages::now());
    super::landed::forget(state, address);
    super::stage::forget(state, address);
    crate::report::forget_check_in(state, address);
    crate::verify_after::forget(state, address);
    crate::kebbie_questions::forget_in(state, address);
    crate::test_url::forget(state, address);
    crate::status::forget_title(state, address);
    crate::builds::forget(address);
}

fn forget_held_prompt(address: &str) {
    if let Err(error) = messages::drop_held_for_ended(address) {
        eprintln!("Could not drop what kebbie still held for {address}: {error}");
    }
}

// The task's halves in other repos that are still open, from the repos kebbie knows and the halves a sandboxed task recorded; none of them closes with this one.
fn open_halves(task: &str, repo: &Path, state: &Path, repos: &[std::path::PathBuf]) -> Vec<String> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let own = real(repo);
    let recorded = crate::sandbox::halves(state, task, Path::new("")).into_iter().filter_map(|half| main_checkout(&half.worktree).ok());
    let mut found: Vec<String> = Vec::new();
    for other in repos.iter().cloned().chain(recorded) {
        let address = peers::address(task, &name_of(&other));
        if real(&other) != own && !found.contains(&address) && find_task(&other, Some(task), &other).is_ok() {
            found.push(address);
        }
    }
    found.sort();
    found
}

fn name_open_halves(notice: Notice, task: &str, repo: &Path, state: &Path, how: &str) -> Notice {
    let open = open_halves(task, repo, state, &crate::repo::pooled_checkouts());
    if open.is_empty() {
        return notice;
    }
    let halves = open.join(", ");
    let address = peers::address(task, &name_of(repo));
    if let Err(error) = messages::to_lead_about(&address, messages::ToLead::TaskEnded, &format!("{address} ended ({how}); its other halves stay open: {halves}. Close each with done or drop when its own work is in.")) {
        eprintln!("Could not tell the lead about {task}'s other halves: {error}");
    }
    notice.detail("halves", format!("still open: {halves}"))
}

fn end_life(task: &str, repo: &Path, how: &str, landed: Option<&str>, kind: Option<&str>) {
    if let Err(error) = messages::log_end(task, &name_of(repo), how, landed, kind) {
        eprintln!("Could not log the end of {task}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::tasks::test_support::*;
    use crate::repo::{ahead_behind, branch_exists, git, is_clean};
    use crate::agent::claude::{TMP_VARS, settings};
    use crate::tasks::launch::task_tmp;
    use crate::tasks::pool::{find_task, release, slots};
    use crate::tasks::started::{record_start, started_file_in};


    #[test]
    fn a_dropped_or_reset_task_leaves_no_discussion_behind_for_the_next_one_under_its_name() {
        let state = crate::sh::test_dir("discussion-forgotten");
        let (mut lead, mut task) = (|_: &str, _: &str| {}, |_: &str, _: &str| {});
        let who = crate::discussion::Who { caller: &crate::permit::Caller::Task("specs@app".to_string()), me: Some("specs@app"), task: None };
        crate::discussion::open_in(&state, who, "The OpenSpec proposal", 1, &|named| Ok(named.to_string()), crate::discussion::Effects { tell_lead: &mut lead, tell_task: &mut task }).unwrap();
        forget_address(&state, "specs@app");
        assert!(crate::discussion::load_in(&state, "specs@app").is_none(), "a reset task starts with its cards and ready open");
    }
    #[test]
    fn a_close_waits_out_a_probe_of_its_lock_but_not_another_close() {
        let state = crate::sh::test_dir("closing-probe");
        let first = Closing::take(&state, "billing@web").unwrap();
        assert!(closing(&state, "billing@web"));
        assert!(Closing::take(&state, "billing@web").is_err(), "a second close of the same task is refused");
        std::mem::drop(first);
        assert!(!closing(&state, "billing@web") && !closing(&state, "never@web"), "a free lock and one never taken are not closing");
        let probe = std::fs::File::open(closing_file(&state, "billing@web")).unwrap();
        assert_eq!(try_flock(&probe, libc::LOCK_SH), Ok(true));
        let held = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(30)); std::mem::drop(probe); });
        assert!(Closing::take(&state, "billing@web").is_ok(), "a probe holding the lock for an instant never fails a done");
        held.join().unwrap();
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn done_and_drop_name_the_tasks_other_open_halves_and_close_none_of_them() {
        let (dir, origin, slot, _) = task_with_a_commit("payload");
        let (api, api_origin, api_slot, _) = task_in_another_repo("payload");
        let state = state_of(&dir);
        let api_address = peers::address("payload", &name_of(&api));
        assert_eq!(open_halves("payload", &dir, &state, &[dir.clone(), api.clone()]), std::slice::from_ref(&api_address), "its own repo is no half");
        let dirs = crate::sandbox::TaskDirs::new(&api_slot.path, &crate::sandbox::git_dir_of(&api_slot.path), Path::new("/tmp/none"));
        crate::sandbox::record_half(&state, "payload", &dirs).unwrap();
        assert_eq!(open_halves("payload", &dir, &state, &[]), std::slice::from_ref(&api_address), "a half a sandboxed task recorded counts without knowing its repo");
        assert!(find_task(&api, Some("payload"), &api).is_ok(), "nothing is closed");
        super::super::test_support::unrecord(&api_slot.path);
        git(&api_slot.path, &["switch", "--quiet", "--detach"]).unwrap();
        assert!(open_halves("payload", &dir, &state, std::slice::from_ref(&api)).is_empty(), "a half that ended is not named");
        git(&api_slot.path, &["switch", "--quiet", "payload"]).unwrap();
        let source = include_str!("finish.rs");
        let body = |name: &str| { let start = source.find(&format!("\npub(super) fn {name}(")).or_else(|| source.find(&format!("\nfn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("close_task").contains("name_open_halves(") && body("discard").contains("name_open_halves("), "done and drop both name them");
        cleanup(api, api_origin, &api_slot);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn done_drop_and_reset_forget_the_approval() {
        let source = include_str!("finish.rs");
        let body = |name: &str| { let start = source.find(&format!("\nfn {name}(")).or_else(|| source.find(&format!("\npub fn {name}("))).or_else(|| source.find(&format!("\npub(super) fn {name}("))).unwrap(); &source[start..start + source[start..].find("\n}\n").unwrap()] };
        assert!(body("done").contains("done_landed(") && body("done_landed").contains("close_with(") && body("done_discarding").contains("close_with(") && body("close_with").contains("close_task(") && body("close_task").contains("forget_closed(") && body("forget_closed").contains("forget_approval("));
        assert!(body("discard").contains("forget_approval("));
        assert!(body("reset").contains("discard("));
        assert!(body("forget_closed").contains("review::forget(") && body("discard").contains("review::forget("), "a later task by the same name must not show this one's review");
        assert!(body("forget_closed").contains("report::forget_card(") && body("discard").contains("report::forget_card("), "a later task by the same name must not show this one's card");
        assert!(body("forget_closed").contains("evidence::forget(") && body("discard").contains("evidence::forget("), "a later task by the same name must not show this one's test runs");
        assert!(body("forget_closed").contains("permit::forget(") && body("discard").contains("permit::forget("), "done, drop and reset take the push permission back");
        assert!(body("forget_closed").contains("follow::forget(") && body("discard").contains("follow::forget("), "a later task by the same name must not follow main unasked");
        assert!(body("forget_closed").contains("park::forget(") && body("discard").contains("park::forget("), "a later task by the same name must not start out parked");
        assert!(body("finish_landed").contains("forget_address(") && body("discard").contains("forget_address("), "a later task by the same name must not inherit this one's Problem pass or title");
        assert!(body("forget_closed").contains("forget_held_prompt(") && body("discard").contains("forget_held_prompt("), "a prompt still held for the task is never typed into a later task by the same name");
        assert!(source.contains("\npub fn drop(cwd: &Path, name: Option<&str>, force: bool) -> Result<String> {\n    discard(cwd, name, force, \"dropped\", None)"));
        assert!(source.contains("discard(cwd, None, false, \"dropped\", Some(ROUTINE_OK))"), "a routine's ok closes like a drop, marked ok");
    }

    #[test]
    fn drop_puts_the_note_back_in_the_backlog_unless_another_half_holds_it() {
        let fake = crate::vault_cli::fake::Fake::new("drop");
        let state = fake.state();
        fake.answer("task-backlog", r#"{"path":"Projects/billing.md"}"#);
        let notes = ["Projects/billing.md".to_string()];
        assert!(dropped_notes(None, &state, "billing", "billing@app", &notes).is_empty(), "without the vault a drop asks nothing");
        assert!(fake.calls().is_empty());
        assert_eq!(dropped_notes(Some(&fake.cli), &state, "billing", "billing@app", &notes), ["back in the backlog (Projects/billing.md)"]);
        std::fs::create_dir_all(state.join("started")).unwrap();
        std::fs::write(state.join("started").join("billing@api"), "Projects/billing.md").unwrap();
        assert!(dropped_notes(Some(&fake.cli), &state, "billing", "billing@app", &notes)[0].contains("stays open for the task's other halves"));
        assert_eq!(fake.calls(), ["task backlog Projects/billing.md"]);
        let source = include_str!("finish.rs");
        let discard = &source[source.find("\nfn discard(").unwrap()..];
        assert!(discard[..discard.find("\n}\n").unwrap()].contains("dropped_notes("), "drop settles the note");
    }

    #[test]
    fn done_closes_the_tasks_vault_note_and_without_the_vault_asks_nothing() {
        let fake = crate::vault_cli::fake::Fake::new("finish");
        fake.answer("task-close", r#"{"path":"Archive/billing.md"}"#);
        for vault in [None, Some(&fake.cli)] {
            let (dir, origin, slot, upstream) = task_with_a_commit("billing");
            git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
            let state = state_of(&dir);
            record_start(&started_file_in(&state, "billing", &dir).unwrap(), "Projects/billing.md").unwrap();
            let said = finish(&dir, &slot, &upstream, &state, vault).unwrap().to_string();
            assert_eq!(said.contains("note: closed (Archive/billing.md)"), vault.is_some(), "{said}");
            cleanup(dir, origin, &slot);
        }
        assert_eq!(fake.calls(), ["task close Projects/billing.md"], "the vault is asked only when it is on");
    }

    #[test]
    fn a_task_that_built_nothing_closes_by_discarding_only_the_changes_the_user_was_shown() {
        let fake = crate::vault_cli::fake::Fake::new("finish-nothing");
        fake.answer("task-close", r#"{"path":"Archive/billing.md"}"#);
        let (dir, origin, built_slot, upstream) = task_with_a_commit("built");
        let fresh = crate::tasks::pool::create_slot(&dir, "HEAD").unwrap();
        git(&fresh.path, &["switch", "--quiet", "--create", "billing"]).unwrap();
        let slot = find_task(&dir, Some("billing"), &dir).unwrap();
        std::fs::write(slot.path.join("a"), "generated by setup").unwrap();
        std::fs::write(slot.path.join("e"), "generated by setup").unwrap();
        let state = state_of(&dir);
        record_start(&started_file_in(&state, "billing", &dir).unwrap(), "Projects/billing.md").unwrap();
        let refused = finish(&dir, &slot, &upstream, &state, Some(&fake.cli)).unwrap_err();
        assert!(refused.contains("nothing was built") && refused.contains("a, e") && refused.contains("Done on the board"), "kebbie done alone discards nothing: {refused}");
        let stale = finish_landed(&dir, &slot, &upstream, &state, Some(&fake.cli), None, Some(&["a".to_string()])).unwrap_err();
        assert!(stale.contains("not the ones you were shown"), "a change the user was not shown is never discarded: {stale}");
        assert_eq!(std::fs::read_to_string(slot.path.join("a")).unwrap(), "generated by setup");
        let said = finish_landed(&dir, &slot, &upstream, &state, Some(&fake.cli), None, Some(&["a".to_string(), "e".to_string()])).unwrap().to_string();
        assert!(said.contains("discarded: a, e") && said.contains("note: closed (Archive/billing.md)"), "{said}");
        assert_eq!(fake.calls(), ["task close Projects/billing.md"], "its note is closed, never put back in the backlog beside the item the task filed");
        assert!(said.contains("Closed: nothing was built"), "{said}");
        assert!(find_task(&dir, Some("billing"), &dir).is_err(), "the worktree is freed");
        std::fs::write(built_slot.path.join("a"), "work in progress").unwrap();
        let unpushed = finish_landed(&dir, &built_slot, &upstream, &state, None, None, Some(&["a".to_string()])).unwrap_err();
        assert!(unpushed.contains("Not closed: it has uncommitted changes"), "a task with commits of its own never has its changes discarded: {unpushed}");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "built"]).unwrap();
        let pushed = finish_landed(&dir, &built_slot, &upstream, &state, None, None, Some(&["a".to_string()])).unwrap_err();
        assert!(pushed.contains("Not closed: it has uncommitted changes"), "nor once its commits are pushed and it works on: {pushed}");
        assert_eq!(std::fs::read_to_string(built_slot.path.join("a")).unwrap(), "work in progress");
        git(&dir, &["worktree", "remove", "--force", &fresh.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &built_slot);
    }

    #[test]
    fn done_clears_this_machines_claim_before_it_closes_and_leaves_a_note_another_machine_took_over() {
        let fake = crate::vault_cli::fake::Fake::new("finish-claim");
        fake.answer("task-release", r#"{"path":"Projects/billing.md","released":true,"claim":null}"#);
        fake.answer("task-close", r#"{"path":"Archive/billing.md"}"#);
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        record_start(&started_file_in(&state, "billing", &dir).unwrap(), "Projects/billing.md").unwrap();
        let said = finish(&dir, &slot, &upstream, &state, Some(&fake.claiming())).unwrap().to_string();
        assert!(said.contains("note: closed (Archive/billing.md)"), "{said}");
        assert_eq!(fake.calls(), ["task release Projects/billing.md --machine mac", "task close Projects/billing.md"]);
        cleanup(dir, origin, &slot);
        let fake = crate::vault_cli::fake::Fake::new("finish-taken");
        fake.answer("task-release", r#"{"path":"Projects/billing.md","released":false,"claim":{"machine":"devbox","task":"billing-v2","since":"2026-10-22T08:00:00Z"}}"#);
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        record_start(&started_file_in(&state, "billing", &dir).unwrap(), "Projects/billing.md").unwrap();
        let said = finish(&dir, &slot, &upstream, &state, Some(&fake.claiming())).unwrap().to_string();
        assert!(said.contains("note: Projects/billing.md is left as it is: working on devbox · billing-v2"), "{said}");
        assert_eq!(fake.calls(), ["task release Projects/billing.md --machine mac"], "a note another machine took over is not closed under it");
        cleanup(dir, origin, &slot);
        for same_repo in [true, false] {
            let fake = crate::vault_cli::fake::Fake::new(if same_repo { "finish-renamed" } else { "finish-other-repo" });
            let (dir, origin, slot, upstream) = task_with_a_commit("billing");
            git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
            let state = state_of(&dir);
            record_start(&started_file_in(&state, "billing", &dir).unwrap(), "Projects/billing.md").unwrap();
            let repo = if same_repo { name_of(&dir) } else { "api".to_string() };
            std::fs::write(fake.dir.join("vault"), format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{0}/argv.log'\nif [ \"$2\" = close ]; then echo '{{\"path\":\"Archive/billing.md\"}}'; elif [ \"$4\" = --machine ]; then echo '{{\"released\":false,\"claim\":{{\"machine\":\"MeanMachine\",\"task\":\"billing\",\"repo\":\"{1}\",\"since\":\"2026-10-23T15:13:55Z\"}}}}'; else echo '{{\"released\":true,\"claim\":null}}'; fi\n", fake.dir.display(), repo)).unwrap();
            let said = finish(&dir, &slot, &upstream, &state, Some(&fake.claiming())).unwrap().to_string();
            if same_repo {
                assert!(said.contains("note: closed (Archive/billing.md)"), "the same task's claim under this machine's former name is this machine's own: {said}");
                assert_eq!(fake.calls(), ["task release Projects/billing.md --machine mac", "task release Projects/billing.md", "task close Projects/billing.md"]);
            } else {
                assert!(said.contains("note: Projects/billing.md is left as it is: working on MeanMachine · billing"), "a task by the same name in another repo keeps its claim: {said}");
                assert_eq!(fake.calls(), ["task release Projects/billing.md --machine mac"]);
            }
            cleanup(dir, origin, &slot);
        }
        let landed = include_str!("landed.rs");
        assert!(landed.contains("close_task(repo, Some(task), vault.as_ref(), None, None, super::finish::Closer::Kebbie)"), "a landed task closes through close_task and so clears its claim as done does");
    }

    #[test]
    fn drop_and_reset_clear_this_machines_claim_before_the_note_goes_back_to_the_backlog() {
        let fake = crate::vault_cli::fake::Fake::new("drop-claim");
        let state = fake.state();
        let notes = ["Projects/billing.md".to_string()];
        fake.answer("task-release", r#"{"path":"Projects/billing.md","released":true,"claim":null}"#);
        fake.answer("task-backlog", r#"{"path":"Projects/billing.md"}"#);
        assert_eq!(dropped_notes(Some(&fake.claiming()), &state, "billing", "billing@app", &notes), ["back in the backlog (Projects/billing.md)"]);
        assert!(matches!(note_to_backlog(&fake.claiming(), &state, "billing", "billing@app", &notes[0]), NoteBack::Back(_)), "a reset settles the note the same way");
        assert_eq!(fake.calls(), ["task release Projects/billing.md --machine mac", "task backlog Projects/billing.md", "task release Projects/billing.md --machine mac", "task backlog Projects/billing.md"]);
        let since = crate::keeper::stamp(crate::messages::now()).replace(' ', "T");
        fake.answer("task-release", &format!(r#"{{"path":"Projects/billing.md","released":false,"claim":{{"machine":"devbox","task":"billing-v2","since":"{since}"}}}}"#));
        let asked = fake.calls().len();
        assert_eq!(dropped_notes(Some(&fake.claiming()), &state, "billing", "billing@app", &notes), ["Projects/billing.md is left as it is: working on devbox · billing-v2"]);
        assert_eq!(fake.calls().len(), asked + 1, "the note another machine works on stays active: {:?}", fake.calls());
        let source = include_str!("finish.rs");
        let reset = &source[source.find("\npub fn reset(").unwrap()..];
        assert!(reset[..reset.find("\n}\n").unwrap()].contains("note_to_backlog("), "a reset settles the note through note_to_backlog");
    }

    #[test]
    fn done_on_one_half_leaves_the_shared_note_to_the_other_and_settles_the_backlog_item() {
        let fake = crate::vault_cli::fake::Fake::new("finish-halves");
        fake.answer("task-close", r#"{"path":"Archive/billing.md"}"#);
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        record_start(&started_file_in(&state, "billing", &dir).unwrap(), "Projects/billing.md\nlocal:Fix login").unwrap();
        std::fs::write(state.join("started").join("billing@elsewhere"), "Projects/billing.md").unwrap();
        let said = finish(&dir, &slot, &upstream, &state, Some(&fake.cli)).unwrap().to_string();
        assert!(said.contains("note: Projects/billing.md stays open for the task's other halves"), "{said}");
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
        assert!(!started_file_in(&state, "billing", &dir).unwrap().exists());
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_later_task_by_the_same_name_shows_its_own_name_not_the_title_of_the_one_that_ended() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let title = |seen: Option<&str>| crate::status::title_of(&state, &address, seen, &name_of(&dir), "billing", "wt1");
        assert_eq!(title(Some("Refund mails")).as_deref(), Some("Refund mails"));
        assert_eq!(title(None).as_deref(), Some("Refund mails"), "kept while the task runs");
        finish(&dir, &slot, &upstream, &state, None).unwrap();
        assert_eq!(title(None), None, "the next billing task shows its name until its Claude names it");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn done_frees_a_pushed_task_whose_branch_has_no_upstream_while_the_local_branch_is_behind() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        assert_eq!(ahead_behind(&dir, &upstream).unwrap(), (0, 1));
        finish(&dir, &slot, &upstream, &state_of(&dir), None).unwrap();
        assert!(!branch_exists(&dir, "billing"));
        assert!(slots(&dir).unwrap().iter().any(|free| free.path == slot.path && free.free));
        assert_eq!(ahead_behind(&dir, &upstream).unwrap(), (0, 0));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_tasks_temp_dir_is_its_own_outside_the_worktree_and_goes_when_the_task_is_done() {
        let (dir, origin, slot, upstream) = task_with_a_commit("scratch");
        let tmp = task_tmp(&slot.path).unwrap();
        assert!(!tmp.starts_with(&dir) && !tmp.starts_with(&slot.path), "{}", tmp.display());
        std::fs::create_dir_all(tmp.join("deep")).unwrap();
        std::fs::write(tmp.join("deep/file"), "x").unwrap();
        let plan = crate::tasks::launch::plan_dir(&slot.path).unwrap();
        std::fs::create_dir_all(&plan).unwrap();
        std::fs::write(plan.join("plan.md"), "1. bill").unwrap();
        assert!(is_clean(&slot.path).unwrap(), "temp files and the plan never show as changes in the worktree");
        let dirs = crate::sandbox::TaskDirs::new(&slot.path, &crate::sandbox::git_dir_of(&slot.path), &tmp);
        let written: Value = serde_json::from_str(&settings("/bin/kebbie", "billing@app", Some(&dirs), None)).unwrap();
        for name in TMP_VARS {
            assert_eq!(written["env"][name], json!(tmp.to_string_lossy()), "{name}");
        }
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "scratch"]).unwrap();
        finish(&dir, &slot, &upstream, &state_of(&dir), None).unwrap();
        assert!(!tmp.exists(), "done takes the temp dir and what is in it");
        assert!(!plan.exists(), "and the plan, so the slot's next task never reads it");
        std::fs::create_dir_all(&tmp).unwrap();
        git(&slot.path, &["switch", "--quiet", "--create", "again"]).unwrap();
        let again = find_task(&dir, Some("again"), &dir).unwrap();
        release(&dir, &again, &upstream).unwrap();
        assert!(!tmp.exists(), "drop and reset free the worktree through the same release");
        let source = include_str!("finish.rs");
        let discard = &source[source.find("\nfn discard(").unwrap()..];
        assert!(discard[..discard.find("\n}\n").unwrap()].contains("release(&repo, &slot, &upstream)"));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn done_refuses_a_task_with_commits_not_on_upstream_and_leaves_it_as_it_was() {
        let (dir, origin, slot, upstream) = task_with_a_commit("search");
        assert!(finish(&dir, &slot, &upstream, &state_of(&dir), None).is_err());
        assert!(branch_exists(&dir, "search"));
        assert_eq!(git(&slot.path, &["branch", "--show-current"]).unwrap(), "search");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn done_frees_a_task_whose_commits_were_cherry_picked_onto_upstream() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let fifth = commit(&slot.path, "e", "fifth");
        let fourth = git(&slot.path, &["rev-parse", "HEAD~1"]).unwrap();
        land_on_main(&dir, &upstream, |dir| { pick(dir, &fourth); pick(dir, &fifth); });
        assert!(ahead_behind(&slot.path, &upstream).unwrap().0 > 0);
        finish(&dir, &slot, &upstream, &state_of(&dir), None).unwrap();
        assert!(!branch_exists(&dir, "billing"));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn done_frees_a_task_whose_commits_were_squashed_into_one_on_upstream() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        commit(&slot.path, "d", "fifth, rewriting the fourth");
        land_on_main(&dir, &upstream, |dir| {
            git(dir, &["merge", "--squash", "--quiet", "billing"]).unwrap();
            git(dir, &["-c", "user.name=Bo", "-c", "user.email=bo@example.com", "commit", "--quiet", "-m", "billing, squashed"]).unwrap();
        });
        assert!(git(&slot.path, &["cherry", &upstream, "HEAD"]).unwrap().contains('+'));
        finish(&dir, &slot, &upstream, &state_of(&dir), None).unwrap();
        assert!(!branch_exists(&dir, "billing"));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn done_refuses_a_task_with_one_change_missing_from_upstream_and_names_that_commit() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let fifth = commit(&slot.path, "e", "fifth");
        let fourth = git(&slot.path, &["rev-parse", "HEAD~1"]).unwrap();
        land_on_main(&dir, &upstream, |dir| pick(dir, &fourth));
        let error = finish(&dir, &slot, &upstream, &state_of(&dir), None).err().unwrap();
        assert!(error.contains(&fifth[..7]) && error.contains("fifth"), "{error}");
        assert!(!error.contains("fourth") && !error.contains(&fourth[..7]), "{error}");
        assert!(branch_exists(&dir, "billing"));
        assert_eq!(git(&slot.path, &["branch", "--show-current"]).unwrap(), "billing");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn missing_from_names_only_the_commits_whose_change_upstream_lacks() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let fourth = git(&slot.path, &["rev-parse", "--short", "HEAD"]).unwrap();
        let missing = missing_from(&slot.path, &upstream).unwrap();
        assert_eq!(missing.len(), 1);
        assert!(missing[0].starts_with(&fourth) && missing[0].ends_with("fourth"), "{missing:?}");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        assert!(missing_from(&slot.path, &upstream).unwrap().is_empty());
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_close_records_the_task_done_before_it_frees_the_worktree() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        let record = crate::tasks::pool::task_record(&slot.path).unwrap();
        let git_dir = record.parent().unwrap().to_path_buf();
        let writable = std::fs::metadata(&git_dir).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&git_dir, locked).unwrap();
        let cut_off = finish_landed(&dir, &slot, &upstream, &state, None, Some("abc1234 Bill in cents"), None);
        std::fs::set_permissions(&git_dir, writable).unwrap();
        assert!(cut_off.is_err(), "the release stopped partway");
        let end = messages::load_in(&state).into_iter().rfind(|message| message.ended && message.to == peers::address("billing", &name_of(&dir)));
        assert_eq!(end.as_ref().and_then(messages::ended_how), Some("done"), "a close cut off while it frees the worktree has the task done on record, so a task waiting for it never reads it as gone");
        assert_eq!(end.and_then(|end| end.landed).as_deref(), Some("abc1234 Bill in cents"));
        cleanup(dir, origin, &slot);
    }

    fn locked_record(slot: &Slot) -> (std::path::PathBuf, std::fs::Permissions) {
        let git_dir = crate::tasks::pool::task_record(&slot.path).unwrap().parent().unwrap().to_path_buf();
        let writable = std::fs::metadata(&git_dir).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&git_dir, locked).unwrap();
        (git_dir, writable)
    }

    fn ends(state: &Path, address: &str) -> usize {
        messages::load_in(state).into_iter().filter(|message| message.ended && message.to == address).count()
    }

    #[test]
    fn a_close_retried_after_its_release_failed_records_the_task_done_once() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let (git_dir, writable) = locked_record(&slot);
        for _ in 0..3 {
            assert!(finish_landed(&dir, &slot, &upstream, &state, None, Some("abc1234 Bill in cents"), None).is_err(), "the release stops partway");
        }
        assert_eq!(ends(&state, &address), 1, "the keeper retries a close whose release failed every minute, and the task hears it ended once");
        std::fs::set_permissions(&git_dir, writable).unwrap();
        messages::append_in(&state, &json!({ "id": "r1", "at": messages::now(), "from": address, "to": "lead", "text": "ended", "report": { "state": "idle", "next": "nothing" } }), u64::MAX).unwrap();
        finish_landed(&dir, &slot, &upstream, &state, None, Some("abc1234 Bill in cents"), None).unwrap();
        assert_eq!(ends(&state, &address), 2, "a task that reported after its end gets the end that closes it after the report");
        assert!(!messages::latest_reports(&messages::load_in(&state)).contains_key(&address), "its report never shows for a later task by the name");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_claimed_again_since_its_end_ends_again() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let (git_dir, writable) = locked_record(&slot);
        assert!(finish_landed(&dir, &slot, &upstream, &state, None, None, None).is_err());
        std::fs::set_permissions(&git_dir, writable).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(crate::tasks::pool::task_record(&slot.path).unwrap()).unwrap().set_modified(later).unwrap();
        finish_landed(&dir, &slot, &upstream, &state, None, None, None).unwrap();
        assert_eq!(ends(&state, &address), 2, "the end before the slot was claimed belongs to the task's earlier life");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn closing_a_task_again_once_its_end_is_on_record_says_it_is_closed() {
        let dir = crate::sh::test_dir("closed-before");
        let repo = dir.join("web");
        assert!(closed_before(&repo, Some("billing"), &dir).is_none(), "a task never ended is not closed");
        messages::log_end_in(&dir, "billing", "web", "dropped", None, None).unwrap();
        assert!(closed_before(&repo, Some("billing"), &dir).is_none(), "a dropped task was not closed as done");
        messages::log_end_in(&dir, "billing", "web", "done", Some("abc1234 Bill"), None).unwrap();
        let said = closed_before(&repo, Some("billing"), &dir).map(|closed| closed.to_string()).unwrap_or_default();
        assert!(said.contains("Closed already"), "the second close of a close cut off past its end finishes it: {said}");
        assert!(closed_before(&repo, None, &dir).is_none(), "without a name there is no task to look up");
        assert!(closed_before(&repo, Some("search"), &dir).is_none());
        queued(&dir, "billing", &repo, "Fix billing again");
        assert!(closed_before(&repo, Some("billing"), &dir).is_none(), "a task queued again under the name is not closed, and keeps what it holds");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kebbie_done_on_a_task_closed_already_says_so() {
        let repo = repo();
        let task = format!("closed-{}", std::process::id());
        let state = crate::lead::state_dir().unwrap();
        let never = done(&repo, Some(&task)).unwrap_err();
        assert!(never.contains("No task"), "a task never closed is not there: {never}");
        messages::log_end_in(&state, &task, &name_of(&repo), "done", Some("abc1234 Bill"), None).unwrap();
        let again = done(&repo, Some(&task)).unwrap_or_else(|error| error);
        assert!(again.contains("Closed already"), "done on a task whose worktree is freed reads its end on record: {again}");
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn a_branch_git_cannot_delete_never_fails_a_release() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let lock = dir.join(".git/refs/heads/billing.lock");
        std::fs::write(&lock, "").unwrap();
        let freed = release(&dir, &slot, &upstream);
        std::fs::remove_file(&lock).unwrap();
        let freed = freed.unwrap().unwrap_or_default();
        assert!(freed.contains("kept branch billing, as git could not delete it"), "{freed}");
        assert!(find_task(&dir, Some("billing"), &dir).is_err(), "the slot is free all the same");
        cleanup(dir, origin, &slot);
    }
}

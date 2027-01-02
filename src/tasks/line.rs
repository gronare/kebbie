use std::os::fd::AsRawFd;
use std::path::Path;

use crate::messages::{self, Message};
use crate::notice::{Notice, Tone};
use crate::phase::{self, Event, Phase, Why};
use crate::repo::{default_branch, name_of};
use crate::sh::Result;
use super::approval::{approval_holds, covers, fingerprint};
use super::intent::{self, Intent, Next, Work};
use super::pool::{Slot, find_task, slots};
use super::push::{Sent, pushed_fingerprint, rejected};

// How long the head of a line holds a push waiting behind it before it gives way, or holds the line once its Claude stopped without a ready report.
pub(crate) const CEILING: u64 = 30 * 60;

pub(super) type Read<'a> = &'a dyn Fn(&Intent, &Slot) -> Option<String>;
pub(super) type Working<'a> = &'a dyn Fn(&Intent) -> bool;
pub(super) type Push<'a> = &'a mut dyn FnMut(&Intent, &Slot) -> Result<Sent>;

// Held while one driver works a repo's line, so the keeper, a board and kebbie push never send two pushes of one repo at once.
pub(super) struct Turnstile(std::fs::File, std::path::PathBuf);

thread_local! {
    static HELD: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Turnstile {
    fn lock_of(state: &Path, repo: &Path) -> std::path::PathBuf {
        state.join("push-line").join(format!("{}.lock", name_of(repo)))
    }

    pub(super) fn try_take(state: &Path, repo: &Path) -> Option<Turnstile> {
        let lock = Self::lock_of(state, repo);
        let file = crate::state::append_to(&lock).ok()?;
        // SAFETY: flock on a descriptor this File owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return None;
        }
        HELD.with(|held| held.borrow_mut().push(lock.clone()));
        Some(Turnstile(file, lock))
    }

    // Whether this thread already holds the repo's turnstile, as a push turn does while it closes its task.
    pub(super) fn held_here(state: &Path, repo: &Path) -> bool {
        let lock = Self::lock_of(state, repo);
        HELD.with(|held| held.borrow().contains(&lock))
    }
}

impl Drop for Turnstile {
    // A child forked by another thread holds a copy of the descriptor until it execs; unlocking releases the lock for every copy at once.
    fn drop(&mut self) {
        HELD.with(|held| held.borrow_mut().retain(|lock| *lock != self.1));
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

#[derive(Debug, Default)]
pub(super) struct Driven {
    pub notes: Vec<String>,
    pub mine: Option<Result<String>>,
}

#[derive(Debug, PartialEq)]
enum Turn {
    Waits,
    Handed(String),
    Retry(String),
    Pushed(String),
    GaveWay(String),
    Out(String),
}

pub fn complete(state: &Path) -> Vec<String> {
    let (read, working) = live_claude();
    let mut push = super::push::live_push(state);
    complete_in(state, &messages::load(), messages::now(), &read, &working, &mut push)
}

// What herdr says of each task's Claude this round: its transcript, and whether it is working; no herdr counts as not working.
pub(super) fn live_claude() -> (impl Fn(&Intent, &Slot) -> Option<String>, impl Fn(&Intent) -> bool) {
    let sessions = std::rc::Rc::new(crate::peers::sessions().unwrap_or_default());
    let seen = sessions.clone();
    let read = move |intent: &Intent, slot: &Slot| {
        let pane = sessions.iter().find(|session| session.address == intent.address).and_then(|session| session.pane.clone());
        let file = pane.and_then(|pane| crate::typing::transcript_of(&pane)).or_else(|| super::launch::transcript(&intent.repo, slot).map(|(_, file)| file))?;
        std::fs::read_to_string(file).ok()
    };
    let working = move |intent: &Intent| seen.iter().any(|session| session.address == intent.address && session.pane.is_some() && session.status.as_deref() == Some("working"));
    (read, working)
}

pub(super) fn complete_in(state: &Path, log: &[Message], now: u64, read: Read, working: Working, push: Push) -> Vec<String> {
    let mut notes = fixes(state, log, now, read);
    for repo in intent::repos(state) {
        notes.extend(drive(state, &repo, None, log, now, read, working, push).notes);
    }
    notes
}

// A red CI's push waits outside the line for its fix; a fix the lead approved joins the line, where it goes first.
fn fixes(state: &Path, log: &[Message], now: u64, read: Read) -> Vec<String> {
    let reports = messages::latest_reports(log);
    let mut notes = Vec::new();
    for waiting in intent::all(state).into_iter().filter(|waiting| waiting.queued.is_none() && !unlisted(&waiting.repo)) {
        let slot = find_task(&waiting.repo, Some(&waiting.task), &waiting.repo).ok();
        let current = slot.as_ref().and_then(|slot| default_branch(&waiting.repo).and_then(|upstream| fingerprint(&slot.path, &upstream)).ok());
        let approved = current.as_deref().is_some_and(|current| approval_holds(state, &waiting.address, current)) || slot.as_ref().is_some_and(|slot| default_branch(&waiting.repo).is_ok_and(|upstream| super::push::checked_in_code(&slot.path, &upstream, &waiting.address)));
        let report = reports.get(&waiting.address).filter(|report| slot.as_ref().is_none_or(|slot| intent::answers_hand_over(&waiting, report, log, read(&waiting, slot).as_deref())));
        match intent::next(&waiting, report, log, slot.as_ref(), current.as_deref(), approved) {
            Next::Wait => {}
            Next::Drop(why) => {
                intent::forget(state, &waiting.address);
                phase::forget(state, &waiting.address);
                tell_lead(&waiting.address, &format!("{why}."));
                notes.push(format!("push: {why}"));
            }
            Next::Push => {
                if let Some(report) = report {
                    super::permitted::used_up(state, &waiting.address, &report.id);
                }
                let joined = Intent { work: Work::Turn, fingerprint: current.unwrap_or_default(), at: now, queued: Some(now), ..waiting.clone() };
                if intent::save(state, &joined).is_ok() {
                    notes.push(format!("push: {}: its fix joined the push line", waiting.address));
                }
            }
        }
    }
    notes
}

// Why a queued push steps aside in its line: CI is red on main, or a task its ready report names goes out first.
pub(super) enum Hold {
    Red(Box<crate::ci::Watch>),
    First(Vec<String>),
}

// The one answer to whether a push is held, for the line that passes it by and the board that says so; the user's own push goes before a task it names.
pub(super) fn hold(state: &Path, queued: &Intent, log: &[Message]) -> Option<Hold> {
    if let Some(red) = crate::ci::holding(state, &queued.repo, &queued.address) {
        return Some(Hold::Red(Box::new(red)));
    }
    let first = if queued.by.is_user() { Vec::new() } else { open_before(state, queued, log) };
    (!first.is_empty()).then_some(Hold::First(first))
}

// The push each repo's line works now, the one a free build slot should go to: past a held push, as drive passes it.
pub(crate) fn heads(state: &Path, log: &[Message]) -> Vec<String> {
    intent::repos(state).iter().filter_map(|repo| intent::line(state, repo).into_iter().find(|queued| hold(state, queued, log).is_none())).map(|head| head.address).collect()
}

// Works the head of a repo's line until one waits; with `mine`, only while that push is the head, and the outcome of its turn comes back.
#[allow(clippy::too_many_arguments)]
pub(super) fn drive(state: &Path, repo: &Path, mine: Option<&str>, log: &[Message], now: u64, read: Read, working: Working, push: Push) -> Driven {
    let mut driven = Driven::default();
    let Some(_turnstile) = Turnstile::try_take(state, repo) else { return driven };
    driven.notes.extend(held_for_long(state, repo, log, now));
    let mut seen = Vec::new();
    let mut held: Vec<String> = Vec::new();
    loop {
        let mut next = None;
        let line: Vec<Intent> = intent::line(state, repo).into_iter().filter(|queued| !held.contains(&queued.address)).collect();
        for queued in line {
            let Some(why) = hold(state, &queued, log) else {
                next = Some(queued);
                break;
            };
            let (said, notice) = match &why {
                Hold::Red(red) => (
                    format!("held in the push line while CI is red on main ({}, {}), until main is green again", red.address, red.short()),
                    Notice::new(Tone::Moving, "In the push line, held while CI is red on main").next(format!("It goes out once {} fixes it and main is green again; only that fix goes out meanwhile.", red.task())),
                ),
                Hold::First(first) => (
                    format!("held in the push line until {} lands, which its ready report says goes out first", first.join(", ")),
                    Notice::new(Tone::Moving, "In the push line, held").next(format!("It waits until {} lands, as its ready report asked; the pushes behind it go on meanwhile.", first.join(", "))),
                ),
            };
            driven.notes.push(format!("push: {}: {said}", queued.address));
            if mine == Some(queued.address.as_str()) {
                driven.mine = Some(Ok(notice.detail("task", &queued.task).to_string()));
            }
            held.push(queued.address);
        }
        let Some(head) = next else {
            clock_waits(state, repo, None, now);
            break;
        };
        clock_waits(state, repo, Some(&head.address), now);
        let ours = mine == Some(head.address.as_str());
        if (mine.is_some() && !ours) || seen.contains(&head.address) {
            break;
        }
        seen.push(head.address.clone());
        let line_now = intent::line(state, repo);
        let behind = line_now.len() > 1;
        let fixing = intent::fixes_red_main(state, &head);
        let turn = turn(state, &head, log, now, read, working(&head), behind, push);
        if fixing && matches!(turn, Turn::Pushed(_)) {
            driven.notes.extend(fix_landed(state, &head, &line_now, now));
        }
        let goes_on = matches!(turn, Turn::Pushed(_) | Turn::GaveWay(_) | Turn::Out(_));
        let (note, said) = match turn {
            Turn::Waits => break,
            Turn::Handed(said) | Turn::Retry(said) | Turn::Pushed(said) | Turn::GaveWay(said) => (said.clone(), Ok(said)),
            Turn::Out(why) => (why.clone(), Err(why)),
        };
        driven.notes.push(format!("push: {}: {note}", head.address));
        if ours {
            driven.mine = Some(said);
            break;
        }
        if !goes_on {
            break;
        }
    }
    restamp(state, repo);
    driven
}

// The lead hears once of each push that has waited long for a task that goes first, as only they or the user can change that order.
fn held_for_long(state: &Path, repo: &Path, log: &[Message], now: u64) -> Vec<String> {
    intent::line(state, repo).iter().filter_map(|queued| {
        let Some(Hold::First(first)) = hold(state, queued, log) else {
            super::held::forget(state, &queued.address);
            return None;
        };
        let waited = crate::keeper::span(super::held::overdue(state, &queued.address, queued.queued.unwrap_or(queued.at), now)?);
        let first = first.join(", ");
        tell_lead(&queued.address, &crate::status::with_titles_in(state, &format!("The push of {} has waited {waited} in the push line for {first}, which its ready report says goes out first. It stands under Waiting on. Find what keeps {first} from going out and clear it; when the order no longer matters, ask {} to report ready again without --after. The user's own push of it goes out at once.", queued.address, queued.address)));
        Some(format!("push: {}: told the lead it has waited {waited} for {first}", queued.address))
    }).collect()
}

// A push its Claude works on counts its ceiling only as the head; stamped before the head's turn, so the one that takes over in the same round starts fresh.
fn clock_waits(state: &Path, repo: &Path, head: Option<&str>, now: u64) {
    for queued in intent::line(state, repo).iter().filter(|queued| head != Some(queued.address.as_str()) && matches!(queued.work, Work::Tests | Work::Conflict)) {
        let _ = intent::stamp_waited(state, &queued.address, now);
    }
}

// The pushes a fix of the red default branch went ahead of: a head whose Claude checks its commits against the red branch hears to rebase onto the fix, and its ceiling counts from now.
fn fix_landed(state: &Path, fix: &Intent, line: &[Intent], now: u64) -> Vec<String> {
    let upstream = default_branch(&fix.repo).unwrap_or_else(|_| "origin/main".to_string());
    let main = upstream.strip_prefix("origin/").unwrap_or(&upstream);
    let mut notes = Vec::new();
    for passed in line.iter().filter(|queued| queued.address != fix.address && matches!(queued.work, Work::Tests | Work::Conflict)) {
        let text = format!(
            "The fix of the red CI on {main}, from {}, went out ahead of your push, which keeps its place in the push line. Rebase onto it (git fetch origin, then git rebase {upstream}), run the lint and the tests again, and report ready.",
            crate::status::with_titles(&fix.address)
        );
        if let Err(error) = messages::hand_to(&passed.address, &text) {
            eprintln!("Could not tell {} that the fix of the red CI went out: {error}", passed.address);
        }
        let _ = intent::note_hand_over(state, &passed.address);
        if intent::stamp_waited(state, &passed.address, now).is_some() {
            notes.push(format!("push: {}: the fix of the red CI on {main} went out ahead of it; it rebases onto the fix and keeps its place", passed.address));
        }
    }
    notes
}

// A repo whose worktrees git cannot list right now says nothing about whether the task is gone.
fn unlisted(repo: &Path) -> bool {
    repo.exists() && slots(repo).is_err()
}

// The ceiling counts from the hand-over or the push's last wait, for a build slot or behind another head, whichever is later; past it the head makes room for a push behind it, and alone it keeps the line while its Claude goes on.
fn outlasted(head: &Intent, now: u64, behind: bool, goes_on: bool) -> bool {
    now.saturating_sub(head.at.max(head.waited.unwrap_or(0))) >= CEILING && (behind || !goes_on)
}

// A head whose Claude is on it goes to the end of the line with its push kept; the fix of a red default branch stays first, as the pushes behind it wait for it anyway.
fn give_way(state: &Path, head: &Intent, now: u64) -> Turn {
    if intent::fixes_red_main(state, head) {
        return Turn::Waits;
    }
    let last = intent::line(state, &head.repo).iter().filter(|queued| queued.address != head.address).filter_map(|queued| queued.queued).max();
    let Some(fresh) = intent::load(state, &head.address) else { return Turn::Waits };
    let moved = Intent { queued: Some(last.map_or(now, |last| now.max(last + 1))), waited: Some(now), ..fresh };
    if intent::save(state, &moved).is_err() {
        return Turn::Waits;
    }
    Turn::GaveWay(format!("its Claude is still on it after {} minutes, so it went behind the pushes that waited; it stays in the line and needs no new push", CEILING / 60))
}

#[allow(clippy::too_many_arguments)]
fn turn(state: &Path, head: &Intent, log: &[Message], now: u64, read: Read, working: bool, behind: bool, push: Push) -> Turn {
    if unlisted(&head.repo) {
        return Turn::Waits;
    }
    let Ok(slot) = find_task(&head.repo, Some(&head.task), &head.repo) else {
        let why = format!("{} is gone, so kebbie dropped the push {} asked for", head.address, head.by.word());
        intent::forget(state, &head.address);
        phase::forget(state, &head.address);
        tell_lead(&head.address, &format!("{why}."));
        return Turn::Out(why);
    };
    let stamped;
    let head = if crate::builds::waits_for_slot(&head.address) || crate::builds::holds_slot(&head.address, now) {
        let Some(fresh) = intent::stamp_waited(state, &head.address, now) else { return Turn::Waits };
        stamped = fresh;
        &stamped
    } else {
        head
    };
    let reports = messages::latest_reports(log);
    let report = reports.get(&head.address).filter(|report| head.work != Work::Turn && intent::answers_hand_over(head, report, log, read(head, &slot).as_deref()));
    let since = |state: &str| report.is_some_and(|report| intent::reported_since(head, report, log) && head.seen.as_deref() != Some(report.id.as_str()) && report.report.as_ref().is_some_and(|report| report.state == state));
    let waits_elsewhere = (since("working") || since("blocked")) && report.is_some_and(|report| now.saturating_sub(report.at) < crate::builds::HELD_AS_WORK);
    let on_it = working || waits_elsewhere;
    if crate::repo::rebase_in_progress(&slot.path) {
        if outlasted(head, now, behind, on_it) {
            if on_it {
                return give_way(state, head, now);
            }
            let whose = if head.work == Work::Turn { "a rebase in its worktree" } else { "its Claude's rebase" };
            return leave(state, head, now, &format!("{whose} did not finish within {} minutes, so the pushes behind it went on", CEILING / 60));
        }
        return Turn::Waits;
    }
    let upstream = default_branch(&head.repo);
    let approved = upstream.as_ref().ok().is_some_and(|upstream| fingerprint(&slot.path, upstream).is_ok_and(|whole| approval_holds(state, &head.address, &whole)) || super::push::checked_in_code(&slot.path, upstream, &head.address));
    let current = upstream.as_ref().ok().and_then(|upstream| pushed_fingerprint(&slot.path, upstream, head.through).ok());
    if head.work == Work::Turn {
        if !approved && !current.as_deref().is_some_and(|current| covers(&head.fingerprint, current)) {
            return leave(state, head, now, &format!("its commits changed after {} chose push; push it again once they are checked", head.by.word()));
        }
    } else {
        if since("needs-you") {
            return leave(state, head, now, "its Claude reported needs-you instead of ready");
        }
        if let Some(report) = report.filter(|_| since("ready")) {
            super::permitted::used_up(state, &head.address, &report.id);
        }
        match intent::next(head, report, log, Some(&slot), current.as_deref(), approved) {
            Next::Push => {}
            Next::Wait if outlasted(head, now, behind, on_it || since("ready")) => {
                if on_it && !since("ready") {
                    return give_way(state, head, now);
                }
                let why = if since("ready") { "the lead did not approve its new commits" } else { "its Claude did not report ready" };
                return leave(state, head, now, &format!("{why} within {} minutes, so the pushes behind it went on", CEILING / 60));
            }
            Next::Wait => return Turn::Waits,
            Next::Drop(why) => return Turn::Out(why),
        }
    }
    let skipped = if head.by.is_user() { open_before(state, head, log) } else { Vec::new() };
    match push(head, &slot) {
        Ok(Sent::Pushed(said)) => {
            intent::forget(state, &head.address);
            super::stopped::forget(state, &head.address);
            if skipped.is_empty() {
                return Turn::Pushed(said);
            }
            Turn::Pushed(Notice::read(&said, false).detail("careful", format!("pushed before {}, which its ready report says goes out first", skipped.join(", "))).to_string())
        }
        Ok(Sent::Handed(said)) => Turn::Handed(said),
        Err(error) if rejected(&error) => {
            let checked = default_branch(&head.repo).and_then(|upstream| pushed_fingerprint(&slot.path, &upstream, head.through)).unwrap_or_else(|_| head.fingerprint.clone());
            let _ = intent::save(state, &Intent { work: Work::Turn, fingerprint: checked, at: now, ..head.clone() });
            Turn::Retry(format!("the push {} asked for was rejected while the default branch kept moving; it stays at the head of the line and kebbie tries again next round", head.by.word()))
        }
        Err(error) => {
            intent::forget(state, &head.address);
            phase::record(state, &head.address, "push", &Event::PushFailed);
            let text = format!("kebbie could not finish the push of {} that {} asked for: {error}", head.address, head.by.word());
            let again = lead_pushes_again(state, head);
            let pushed = default_branch(&head.repo).and_then(|upstream| pushed_fingerprint(&slot.path, &upstream, head.through)).unwrap_or_else(|_| head.fingerprint.clone());
            if !again || super::stopped::failed(state, head, &pushed, &error, now) {
                tell_lead(&head.address, &failed_text(&text, again));
            }
            Turn::Out(text)
        }
    }
}

// The tasks a ready report names to go out first that are not out yet; one whose repo kebbie cannot find counts as landed.
fn open_before(state: &Path, head: &Intent, log: &[Message]) -> Vec<String> {
    let reports = messages::latest_reports(log);
    let Some(after) = reports.get(&head.address).and_then(|message| message.report.as_ref()).filter(|report| report.state == "ready").map(|report| report.after.clone()) else { return Vec::new() };
    after.into_iter().filter(|address| {
        let Some((task, place)) = address.split_once('@') else { return false };
        let beside = if place == name_of(&head.repo) { head.repo.clone() } else { head.repo.with_file_name(place) };
        let repo = if beside.join(".git").exists() { Some(beside) } else { crate::repo::pooled_checkouts().into_iter().find(|repo| name_of(repo) == place) };
        repo.and_then(|repo| find_task(&repo, Some(task), &repo).ok().map(|slot| (repo, slot))).is_some_and(|(repo, slot)| {
            let ahead = default_branch(&repo).and_then(|upstream| crate::repo::ahead_behind(&slot.path, &upstream));
            !ahead.is_ok_and(|(ahead, _)| super::after::out_but_for_a_check(state, address, ahead))
        })
    }).collect()
}

const FAILED_AGAIN: &str = "The user's push permission covers it, so kebbie pushes it again itself every few minutes while its commits stand as they were checked, and asks its Claude for a fresh ready report when they do not. It stays under Going out meanwhile; after 30 minutes it goes to Needs you with the reason, and you hear it.";
const LEFT_AGAIN: &str = "The user's push permission covers it, so kebbie asks its Claude for a fresh ready report and puts it in the line again, at its end, once that comes. It stays under Going out meanwhile; after 30 minutes it goes to Needs you with the reason, and you hear it.";

// A task under the user's push permission is kebbie's to push again once its push stops, and out of the line up to REPUSHES times.
fn lead_pushes_again(state: &Path, head: &Intent) -> bool {
    crate::permit::in_state(state, &head.address, &name_of(&head.repo)).is_some() && intent::lead_may_repush(state, &head.address)
}

fn failed_text(text: &str, lead: bool) -> String {
    if lead { format!("{text}. {FAILED_AGAIN}") } else { text.to_string() }
}

fn left_text(address: &str, why: &str, lead: bool) -> String {
    let waits = if lead { LEFT_AGAIN } else { "It waits for the user under Needs you; a push from there puts it at the end of the line." };
    format!("kebbie took {address} out of the push line, unpushed: {why}. {waits}")
}

// The push leaves its line for good; a task already under Needs you keeps its own reason there.
fn leave(state: &Path, head: &Intent, now: u64, why: &str) -> Turn {
    intent::forget(state, &head.address);
    intent::record_left(state, &head.address, why);
    crate::faults::incidents::Incident::left_line(&head.address, why).note();
    phase::update(state, &head.address, "push", |current| (!matches!(current, Some(Phase::NeedsYou(_)))).then_some(Phase::NeedsYou(Why::LeftLine)));
    let spent = crate::permit::in_state(state, &head.address, &name_of(&head.repo)).is_some() && !intent::lead_may_repush(state, &head.address);
    let again = lead_pushes_again(state, head) && phase::load(state, &head.address).is_some_and(|record| record.phase == Phase::NeedsYou(Why::LeftLine));
    if again {
        super::stopped::left(state, head, why, now);
    } else {
        super::stopped::forget(state, &head.address);
    }
    let text = left_text(&head.address, why, again);
    tell_lead(&head.address, &if spent { format!("{text} It left the line more than {} times, so your push permission no longer covers it until the user pushes it.", intent::REPUSHES) } else { text });
    Turn::Out(format!("out of the push line: {why}"))
}

pub(super) fn restamp(state: &Path, repo: &Path) {
    for (ahead, queued) in intent::line(state, repo).iter().enumerate() {
        phase::update(state, &queued.address, "push", |current| matches!(current, Some(Phase::Pushing { .. })).then_some(Phase::Pushing { ahead }));
    }
}

fn tell_lead(address: &str, text: &str) {
    if let Err(error) = messages::to_lead_about(address, messages::ToLead::PushFailed, text) {
        eprintln!("Could not tell the lead: {error}");
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::permit::Caller;
    use crate::repo::git;
    use crate::tasks::intent::{By, Through, forget, load, save};
    use crate::tasks::intent::tests::{intent, report};
    use crate::tasks::test_support::*;

    #[test]
    fn the_lead_hears_a_task_under_its_permission_that_left_the_line_is_its_to_push_again() {
        let state = crate::sh::test_dir("line-left-permit");
        let head = intent(By::Lead, std::path::Path::new("/src/web"), "abc");
        assert!(!lead_pushes_again(&state, &head));
        let users = left_text(&head.address, "it reported needs-you", false);
        assert!(users.contains("waits for the user under Needs you"), "{users}");
        crate::permit::set_repo_in(&state, "web", true).unwrap();
        assert!(lead_pushes_again(&state, &head), "the repo's permission covers it");
        let leads = left_text(&head.address, "it reported needs-you", true);
        assert!(leads.contains("stays under Going out") && !leads.contains("waits for the user"), "{leads}");
        let failed = "kebbie could not finish the push of billing@web that the lead asked for: remote hung up";
        assert_eq!(failed_text(failed, false), failed, "without the permission the push is the user's again");
        assert_eq!(failed_text(failed, true), format!("{failed}. {FAILED_AGAIN}"), "under the permission the lead hears kebbie pushes it again");
        std::fs::remove_dir_all(state).unwrap();
    }

    fn pushed(_: &Intent, _: &Slot) -> Result<Sent> {
        Ok(Sent::Pushed(String::new()))
    }

    #[test]
    fn a_waiting_push_completes_only_on_a_ready_report_written_after_its_claude_read_the_hand_over() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let current = fingerprint(&slot.path, &upstream).unwrap();
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        let hand = |held: bool| { let mut message = report("h1", 150, "ready"); (message.from, message.to, message.text, message.report, message.held, message.kind) = ("kebbie".to_string(), address.clone(), "run the tests".to_string(), None, held, Some(messages::HAND_KIND.to_string())); message };
        let ready = |at: u64| { let mut message = report("r1", at, "ready"); message.from = address.clone(); message };
        let read_at = |seconds: u64| json!({ "type": "user", "timestamp": format!("1970-01-01T00:{:02}:{:02}.000Z", seconds / 60, seconds % 60), "message": { "content": "[from kebbie] run the tests" } }).to_string();
        let pushes = |log: Vec<Message>, transcript: Option<String>| {
            save(&state, &Intent { hand: Some("h1".to_string()), ..intent(By::User, &dir, &current) }).unwrap();
            let mut pushed = false;
            complete_in(&state, &log, 300, &|_, _| transcript.clone(), &|_| false, &mut |_, _| { pushed = true; Ok(Sent::Pushed(String::new())) });
            forget(&state, &address);
            pushed
        };
        assert!(!pushes(vec![hand(true), ready(200)], None), "the hand-over is still held behind a draft: the report is from an earlier turn");
        assert!(!pushes(vec![hand(false), ready(200)], Some(String::new())), "typed, but its Claude has not read it yet, as when the forced report after a notice comes first");
        assert!(!pushes(vec![hand(false), ready(200)], Some(read_at(201))), "read after that report");
        assert!(pushes(vec![hand(false), ready(200)], Some(read_at(160))), "read, then the tests, then ready");
        assert!(pushes(vec![hand(false), ready(200)], None), "no transcript to tell: a report after the hand-over went out answers it");
        assert!(!pushes(vec![hand(false), ready(140)], None), "and one before it does not");
        assert!(pushes(vec![ready(200)], None), "a hand-over the log no longer has holds nothing up");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_ready_report_in_the_same_second_as_the_hand_over_answers_it_only_when_the_log_has_it_after() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let current = fingerprint(&slot.path, &upstream).unwrap();
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        let mut hand = report("h1", 150, "ready");
        (hand.from, hand.to, hand.text, hand.report, hand.kind) = ("kebbie".to_string(), address.clone(), "run the tests".to_string(), None, Some(messages::HAND_KIND.to_string()));
        let mut ready = report("r1", 150, "ready");
        ready.from = address.clone();
        let pushes = |log: Vec<Message>| {
            save(&state, &Intent { at: 150, hand: Some("h1".to_string()), ..intent(By::User, &dir, &current) }).unwrap();
            let mut pushed = false;
            complete_in(&state, &log, 300, &|_, _| None, &|_| false, &mut |_, _| { pushed = true; Ok(Sent::Pushed(String::new())) });
            forget(&state, &address);
            pushed
        };
        assert!(pushes(vec![hand.clone(), ready.clone()]), "the task's Claude answered within the second kebbie handed the push over");
        assert!(!pushes(vec![ready, hand]), "written before the hand-over in that second, it answers an earlier turn");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn kebbie_pushes_for_the_recorded_pusher_once_and_changed_commits_once_the_lead_approves_them() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let current = fingerprint(&slot.path, &upstream).unwrap();
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        let ready = |id: &str| { let mut message = report(id, 200, "ready"); message.from = address.clone(); vec![message] };
        save(&state, &intent(By::Lead, &dir, &current)).unwrap();
        let mut pushed = Vec::new();
        complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.by.clone()); Ok(Sent::Pushed(String::new())) });
        assert!(pushed.is_empty() && load(&state, &address).is_some(), "no report yet: it waits");
        complete_in(&state, &ready("r1"), 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.by.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, [By::Lead], "pushed as the lead that asked, under its own checks");
        assert!(load(&state, &address).is_none());
        complete_in(&state, &ready("r1"), 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.by.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed.len(), 1, "an intent pushes once");
        save(&state, &intent(By::User, &dir, &current)).unwrap();
        commit(&slot.path, "e", "a fix while testing");
        complete_in(&state, &ready("r2"), 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.by.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed.len(), 1, "changed commits are never pushed on the old commits' word");
        assert!(load(&state, &address).is_some(), "the push stays under way while the fix is checked");
        crate::tasks::approval::record_approval(&state, &address, &fingerprint(&slot.path, &upstream).unwrap(), crate::tasks::ApprovedBy::Reviewer).unwrap();
        complete_in(&state, &ready("r2"), 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.by.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, [By::Lead, By::User], "the lead's approval of the fix lets the user's push go out");
        assert!(load(&state, &address).is_none());
        let current = fingerprint(&slot.path, &upstream).unwrap();
        save(&state, &intent(By::User, &dir, &current)).unwrap();
        let rejected = "Pushing billing failed: ! [rejected]        4333c9f -> main (non-fast-forward)";
        let notes = complete_in(&state, &ready("r3"), 300, &|_, _| None, &|_| false, &mut |_, _| Err(rejected.to_string()));
        assert!(load(&state, &address).is_some_and(|waiting| waiting.work == Work::Turn) && notes[0].contains("tries again"), "a push main kept outrunning keeps the head for the next round, never dropped: {notes:?}");
        complete_in(&state, &ready("r3"), 300, &|_, _| None, &|_| false, &mut |_, _| Err("the reviewer has not passed it".to_string()));
        assert!(load(&state, &address).is_none(), "any other failure goes to the lead");
        assert_eq!(phase::load(&state, &address).map(|record| record.phase), Some(Phase::NeedsYou(Why::Failed)));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_queued_push_waits_while_git_cannot_list_the_repos_worktrees_and_is_dropped_only_once_its_task_is_gone() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        save(&state, &intent(By::User, &dir, &fingerprint(&slot.path, &upstream).unwrap())).unwrap();
        std::fs::rename(dir.join(".git"), dir.join(".git-away")).unwrap();
        let notes = complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut pushed);
        assert!(notes.is_empty() && load(&state, &address).is_some(), "a list git cannot give is no sign the task is gone: {notes:?}");
        std::fs::rename(dir.join(".git-away"), dir.join(".git")).unwrap();
        super::super::test_support::unrecord(&slot.path);
        git(&slot.path, &["switch", "--quiet", "--detach"]).unwrap();
        let notes = complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut pushed);
        assert!(notes.iter().any(|note| note.contains("is gone")) && load(&state, &address).is_none(), "{notes:?}");
        git(&slot.path, &["switch", "--quiet", "billing"]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_leads_push_of_a_task_reported_to_go_after_another_waits_until_that_one_lands_and_the_users_goes_out_with_a_warning() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let (api, api_origin, api_slot, _) = task_in_another_repo("payload");
        let state = state_of(&dir);
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        let first = format!("payload@{}", crate::repo::name_of(&api));
        let copy = another_task(&dir, "copy", "x");
        let ready = { let mut message = report("r1", 200, "ready"); message.from = address.clone(); message.report.as_mut().unwrap().after = vec![first.clone()]; vec![message] };
        let queue = |by: By| {
            save(&state, &Intent { work: Work::Turn, queued: Some(100), ..intent(by, &dir, &fingerprint(&slot.path, &upstream).unwrap()) }).unwrap();
            save(&state, &Intent { work: Work::Turn, address: format!("copy@{}", crate::repo::name_of(&dir)), task: "copy".to_string(), queued: Some(150), ..intent(By::Lead, &dir, &fingerprint(&copy.path, &upstream).unwrap()) }).unwrap();
        };
        let done = Notice::new(Tone::Done, "Pushed 1 commit to main").to_string();
        queue(By::Lead);
        assert_eq!(heads(&state, &[]), std::slice::from_ref(&address), "without a ready report naming a task to go first, the first queued push heads its line");
        assert_eq!(heads(&state, &ready), [format!("copy@{}", crate::repo::name_of(&dir))], "the held push steps aside, so the build slot goes to the push behind it");
        let mut pushed = Vec::new();
        let notes = complete_in(&state, &ready, 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.task.clone()); Ok(Sent::Pushed(done.clone())) });
        assert_eq!(pushed, ["copy"], "the held push steps aside and the one behind it goes out: {notes:?}");
        assert!(load(&state, &address).is_some() && notes.iter().any(|note| note.contains(&format!("held in the push line until {first} lands"))), "{notes:?}");
        forget(&state, &address);
        queue(By::Keeper);
        assert_eq!(heads(&state, &ready), [format!("copy@{}", crate::repo::name_of(&dir))], "kebbie's own push under the user's permission keeps the order of the halves too");
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        let copy_address = format!("copy@{}", crate::repo::name_of(&dir));
        for (by, who) in [(By::Keeper, "under your permission"), (By::Lead, "for the lead")] {
            queue(by);
            item.push_waits = intent::pending_in(&state, &address, &ready);
            assert_eq!(item.push_note().unwrap(), format!("pushing {who} · held until {first} lands"), "the board says what the line holds it for");
            item.push_waits = intent::pending_in(&state, &copy_address, &ready);
            assert_eq!(item.push_note().unwrap(), "pushing for the lead · kebbie pushes it now", "the held push steps aside, so the one behind it is no 2nd in line");
        }
        forget(&state, &address);
        queue(By::User);
        assert_eq!(intent::pending_in(&state, &address, &ready).unwrap().held, None, "nothing holds the user's own push");
        let mut said = Vec::new();
        complete_in(&state, &ready, 300, &|_, _| None, &|_| false, &mut |intent, _| { said.push((intent.task.clone(), intent.by.clone())); Ok(Sent::Pushed(done.clone())) });
        assert_eq!(said[0], ("billing".to_string(), By::User), "the user's own push goes out");
        let mut out = Vec::new();
        save(&state, &Intent { work: Work::Turn, ..intent(By::User, &dir, &fingerprint(&slot.path, &upstream).unwrap()) }).unwrap();
        let driven = drive(&state, &dir, Some(&address), &ready, 300, &|_, _| None, &|_| false, &mut |_, _| { out.push(()); Ok(Sent::Pushed(done.clone())) });
        assert!(driven.mine.unwrap().unwrap().contains(&format!("pushed before {first}, which its ready report says goes out first")), "the user hears which task it should have followed");
        super::super::test_support::unrecord(&api_slot.path);
        git(&api_slot.path, &["switch", "--quiet", "--detach"]).unwrap();
        save(&state, &Intent { work: Work::Turn, ..intent(By::Lead, &dir, &fingerprint(&slot.path, &upstream).unwrap()) }).unwrap();
        assert_eq!(intent::pending_in(&state, &address, &ready).unwrap().held, None, "the hold ends on the board as the task lands");
        let mut landed = Vec::new();
        complete_in(&state, &ready, 300, &|_, _| None, &|_| false, &mut |intent, _| { landed.push(intent.task.clone()); Ok(Sent::Pushed(done.clone())) });
        assert_eq!(landed, ["billing"], "once the task it follows has landed, the lead's push goes out");
        git(&api_slot.path, &["switch", "--quiet", "payload"]).unwrap();
        cleanup(api, api_origin, &api_slot);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_push_named_to_follow_a_task_that_is_out_and_only_waits_for_a_check_goes_out_while_that_task_is_still_open() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let (api, api_origin, api_slot, api_upstream) = task_in_another_repo("payload");
        let state = state_of(&dir);
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        let first = format!("payload@{}", crate::repo::name_of(&api));
        let ready = { let mut message = report("r1", 200, "ready"); message.from = address.clone(); message.report.as_mut().unwrap().after = vec![first.clone()]; vec![message] };
        save(&state, &Intent { work: Work::Turn, queued: Some(100), ..intent(By::Keeper, &dir, &fingerprint(&slot.path, &upstream).unwrap()) }).unwrap();
        let held = || intent::pending_in(&state, &address, &ready).unwrap().held.is_some();
        let waits_for_the_user = || {
            crate::verify_after::name(&state, &first, "the machine picker opens").unwrap();
            crate::verify_after::needs_user(&state, &first, None, "only your phone shows it");
            assert!(crate::verify_after::hold(&state, &first, Some("abc Pick a machine")).is_some() && crate::verify_after::waiting(&state, &first));
        };
        waits_for_the_user();
        assert!(held(), "its own commit is not out, so the push still waits for it");
        let land = || git(&api, &["update-ref", &format!("refs/remotes/{api_upstream}"), &git(&api_slot.path, &["rev-parse", "HEAD"]).unwrap()]).unwrap();
        land();
        assert!(find_task(&api, Some("payload"), &api).is_ok() && !held(), "its whole branch is out and only the user's check is left");
        assert_eq!(heads(&state, &ready), std::slice::from_ref(&address));
        crate::verify_after::reopen(&state, &first);
        assert!(held(), "the user saw it fail, so its fix is still to go out first");
        waits_for_the_user();
        commit(&api_slot.path, "fix", "a fix on the way");
        assert!(held(), "a commit still to push holds it");
        land();
        assert!(!held(), "the fix is out too");
        crate::verify_after::forget(&state, &first);
        assert!(held(), "open with no check left to wait for, as one started on more work");
        let watch = |close: bool, asked: Option<u64>| {
            let check = crate::ci::Check { asked, ..crate::ci::Check::new("the endpoint answers 200") };
            let pushed = crate::ci::Pushed { target: "main".to_string(), check: Some(check), ..crate::ci::Pushed::default() };
            crate::ci::save(&state, &crate::ci::Watch { address: first.clone(), repo: api.clone(), slug: "acme/api".to_string(), sha: "abc".to_string(), started_at: 0, checked_at: None, close, runs: Vec::new(), state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed }).unwrap();
        };
        watch(true, None);
        assert!(held(), "its CI still runs");
        watch(false, Some(250));
        assert!(held(), "only its first commits went out");
        watch(true, Some(250));
        assert!(!held(), "its CI is green and it runs its own check");
        crate::ci::forget(&state, &first);
        assert!(held(), "a check reported as failed ends its watch, so its fix goes first");
        watch(true, Some(260));
        let mut pushed = Vec::new();
        let notes = complete_in(&state, &ready, 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.task.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, ["billing"], "{notes:?}");
        cleanup(api, api_origin, &api_slot);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_lead_hears_once_of_a_push_held_for_long_behind_a_task_that_is_not_out() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let first = another_task(&dir, "payload", "x");
        let state = state_of(&dir);
        let place = crate::repo::name_of(&dir);
        let address = format!("billing@{place}");
        let ready = { let mut message = report("r1", 200, "ready"); message.from = address.clone(); message.report.as_mut().unwrap().after = vec![format!("payload@{place}")]; vec![message] };
        let queue = |at: u64| save(&state, &Intent { work: Work::Turn, queued: Some(at), ..intent(By::Keeper, &dir, &fingerprint(&slot.path, &upstream).unwrap()) }).unwrap();
        let told = |now: u64| complete_in(&state, &ready, now, &|_, _| None, &|_| false, &mut pushed).iter().filter(|note| note.contains("told the lead it has waited")).count();
        let long = crate::tasks::stopped::STALLS_AFTER;
        queue(100);
        assert_eq!([300, 299 + long, 300 + long, 315 + long, 300 + 9 * long].map(told), [0, 0, 1, 0, 0], "once, when it has waited that long");
        forget(&state, &address);
        queue(300 + 10 * long);
        assert_eq!([301 + 10 * long, 301 + 11 * long].map(told), [0, 1], "a later push counts its own wait");
        complete_in(&state, &[], 302 + 11 * long, &|_, _| None, &|_| false, &mut |_, _| Ok(Sent::Handed(String::new())));
        assert!(load(&state, &address).is_some() && !state.join("push-held").join(&address).exists(), "nothing holds it any longer, so its wait is forgotten");
        cleanup_slot(&dir, &first);
        cleanup(dir, origin, &slot);
    }

    fn cleanup_slot(dir: &Path, slot: &Slot) {
        git(dir, &["worktree", "remove", "--force", &slot.path.to_string_lossy()]).unwrap();
    }

    #[test]
    fn a_push_waiting_on_a_task_that_is_rebasing_stays_and_goes_out_once_the_task_is_ready() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = format!("billing@{}", crate::repo::name_of(&dir));
        save(&state, &intent(By::User, &dir, &fingerprint(&slot.path, &upstream).unwrap())).unwrap();
        assert!(git(&slot.path, &["rebase", "--exec", "false", &upstream]).is_err(), "the rebase stops part-way");
        assert!(crate::repo::rebase_in_progress(&slot.path));
        assert_eq!(find_task(&dir, Some("billing"), &dir).map(|found| found.path).ok(), Some(slot.path.clone()), "the rebasing worktree is still the task's");
        let mut pushed = 0;
        let notes = complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut |_, _| { pushed += 1; Ok(Sent::Pushed(String::new())) });
        assert!(notes.is_empty() && load(&state, &address).is_some(), "the push waits through the rebase: {notes:?}");
        git(&slot.path, &["rebase", "--continue"]).unwrap();
        let mut ready = report("r1", 200, "ready");
        ready.from = address.clone();
        complete_in(&state, &[ready], 300, &|_, _| None, &|_| false, &mut |_, _| { pushed += 1; Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, 1, "the task's ready report sends the push");
        assert!(load(&state, &address).is_none());
        cleanup(dir, origin, &slot);
    }

    struct Line {
        state: std::path::PathBuf,
        addresses: Vec<String>,
    }

    impl Drop for Line {
        fn drop(&mut self) {
            for address in &self.addresses {
                forget(&self.state, address);
                let _ = std::fs::remove_file(crate::evidence::file(&self.state, address));
                intent::forget_left(&self.state, address);
                phase::forget(&self.state, address);
            }
        }
    }

    type Typed = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

    // The push a turn really makes, onto the temp origin, with what kebbie hands the task's Claude written down instead of typed.
    fn real_push(state: &Path) -> (Typed, impl FnMut(&Intent, &Slot) -> Result<Sent> + '_) {
        let typed: Typed = Default::default();
        let kept = typed.clone();
        (typed, move |intent: &Intent, slot: &Slot| {
            let hand = |_: &Slot, text: &str| { kept.borrow_mut().push(text.to_string()); Ok(()) };
            let upstream = default_branch(&intent.repo)?;
            super::super::push::push_task_with(state, &intent.by.caller(), &intent.repo, slot, (intent.through, intent.queued, intent.to.as_deref()), &hand, &mut |_, out| {
                super::super::push::push_prefix(&slot.path, &upstream, &out.sha, state).map(|count| format!("pushed {count}"))
            })
        })
    }

    fn head(slot: &Slot) -> String {
        git(&slot.path, &["rev-parse", "HEAD"]).unwrap()
    }

    fn landed(origin: &Path, upstream: &str) -> String {
        git(origin, &["log", "--format=%s", upstream.trim_start_matches("origin/")]).unwrap()
    }

    fn phase_of(state: &Path, address: &str) -> Option<Phase> {
        phase::load(state, address).map(|record| record.phase)
    }

    fn drop_worktree(dir: &Path, slot: &Slot) {
        git(dir, &["worktree", "remove", "--force", &slot.path.to_string_lossy()]).unwrap();
    }

    #[test]
    fn a_repos_pushes_go_out_one_at_a_time_in_the_order_asked_and_the_next_is_rebased_only_when_its_turn_comes() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        assert_eq!(intent::line(&state, &dir).iter().map(|queued| queued.task.as_str()).collect::<Vec<_>>(), ["alpha", "beta"]);
        let waiting = intent::pending(&state, &second).unwrap();
        assert_eq!((waiting.ahead, waiting.after.as_deref()), (1, Some("alpha")), "the board says 2nd in line after alpha");
        assert_eq!(phase_of(&state, &second), Some(Phase::Pushing { ahead: 1 }));
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        let before = head(&beta);
        let (typed, mut push) = real_push(&state);
        let driven = drive(&state, &dir, Some(&second), &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert!(driven.mine.is_none() && !landed(&origin, &upstream).contains("fourth"), "kebbie push of beta leaves alpha's turn to the keeper and says where beta stands: {driven:?}");
        let driven = drive(&state, &dir, Some(&first), &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert!(matches!(&driven.mine, Some(Ok(said)) if said == "pushed 1"), "kebbie push pushes its own task at the head of the line: {driven:?}");
        assert!(landed(&origin, &upstream).starts_with("fourth\nsomeone else's work\n"));
        assert_eq!(head(&beta), before, "beta is never rebased before its turn");
        assert_eq!(phase_of(&state, &second), Some(Phase::Pushing { ahead: 0 }), "beta moved up");
        let driven = drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert_eq!(driven.notes, [format!("push: {second}: pushed 1")]);
        assert!(landed(&origin, &upstream).starts_with("beta\nfourth\nsomeone else's work\n"), "beta went out on top of alpha: {}", landed(&origin, &upstream));
        assert!(intent::line(&state, &dir).is_empty() && typed.borrow().is_empty());
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_conflict_hands_the_head_to_its_claude_and_the_line_waits_behind_it() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let before = head(&beta);
        let (typed, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert_eq!(typed.borrow().len(), 1, "alpha's Claude resolves the conflict");
        let waiting = load(&state, &first).unwrap();
        assert_eq!((waiting.work, intent::line(&state, &dir)[0].address.as_str()), (Work::Conflict, first.as_str()), "alpha keeps the head while its Claude works");
        let driven = drive(&state, &dir, None, &[], 1000 + CEILING - 1, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && head(&beta) == before && typed.borrow().len() == 1, "beta waits, untouched: {driven:?}");
        assert!(!landed(&origin, &upstream).contains("beta"));
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_its_claude_leaves_waiting_past_the_ceiling_goes_to_needs_you_and_the_next_push_goes_out() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        let handed = load(&state, &first).unwrap().at;
        let driven = drive(&state, &dir, None, &[], handed + CEILING, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("its Claude did not report ready within 30 minutes"), "{driven:?}");
        assert!(load(&state, &first).is_none() && phase_of(&state, &first) == Some(Phase::NeedsYou(Why::LeftLine)), "alpha is under Needs you, out of the line");
        assert!(intent::left(&state, &first).is_some_and(|why| why.contains("did not report ready")), "the row says why");
        assert!(landed(&origin, &upstream).starts_with("beta\nd on main\n"), "beta went out without waiting for alpha: {}", landed(&origin, &upstream));
        let mut needs = report("r1", handed + 1, "needs-you");
        needs.from = first.clone();
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        assert!(intent::left(&state, &first).is_none(), "pushed again, it is back in the line and the old reason goes");
        drive(&state, &dir, None, &[], 2000, &|_, _| None, &|_| false, &mut push);
        let handed = load(&state, &first).unwrap();
        needs.at = handed.at + 1;
        let driven = drive(&state, &dir, None, &[needs], handed.at + 2, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("reported needs-you") && load(&state, &first).is_none(), "a red test leaves the line at once: {driven:?}");
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_waiting_for_a_build_slot_keeps_its_place_and_its_ceiling_counts_from_when_the_wait_ended() {
        let (dir, origin, alpha, _) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        let handed = load(&state, &first).unwrap().at;
        crate::builds::line_up(&first);
        let slot_free = handed + 2 * CEILING;
        let driven = drive(&state, &dir, None, &[], slot_free, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some_and(|head| head.waited == Some(slot_free)), "its build waits in kebbie's build queue, so it keeps the head though a push waits behind it: {driven:?}");
        crate::builds::forget(&first);
        let driven = drive(&state, &dir, None, &[], slot_free + CEILING - 1, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some(), "the ceiling counts from when it last waited for a slot: {driven:?}");
        let driven = drive(&state, &dir, None, &[], slot_free + CEILING, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("its Claude did not report ready within 30 minutes"), "{driven:?}");
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_whose_build_holds_a_build_slot_keeps_its_place_while_it_runs_and_for_the_ceiling_after() {
        let (dir, origin, alpha, _) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        let handed = load(&state, &first).unwrap().at;
        let testing = handed + CEILING / 2;
        crate::builds::hold_slot(&first, testing);
        let still = handed + 2 * CEILING;
        let driven = drive(&state, &dir, None, &[], still, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some_and(|head| head.waited == Some(still)), "its tests hold a build slot in the background, though its Claude's turn ended and a push waits behind it: {driven:?}");
        let stale = testing + crate::builds::HELD_AS_WORK;
        let driven = drive(&state, &dir, None, &[], stale + CEILING, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("its Claude did not report ready within 30 minutes"), "a slot held past HELD_AS_WORK counts as work no more: {driven:?}");
        crate::builds::forget_holder(&first);
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_whose_build_waits_on_its_own_low_disk_gives_way_at_the_ceiling() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        let handed = load(&state, &first).unwrap().at;
        crate::builds::line_up(&first);
        crate::builds::low_on_disk(&first);
        let driven = drive(&state, &dir, None, &[], handed + CEILING - 1, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some_and(|head| head.waited.is_none()), "a build that gets no turn on a low disk is not waiting for a slot: {driven:?}");
        let driven = drive(&state, &dir, None, &[], handed + CEILING, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("its Claude did not report ready within 30 minutes"), "{driven:?}");
        assert!(landed(&origin, &upstream).starts_with("beta\nd on main\n"), "beta went out without waiting for alpha: {}", landed(&origin, &upstream));
        crate::builds::forget(&first);
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_alone_keeps_its_place_past_the_ceiling_while_its_claude_works_and_gives_way_once_a_push_waits_behind_it() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        let (typed, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert_eq!(typed.borrow().len(), 1, "alpha's Claude resolves the conflict");
        let handed = load(&state, &first).unwrap().at;
        let late = handed + 3 * CEILING;
        let driven = drive(&state, &dir, None, &[], late, &|_, _| None, &|queued| queued.address == first, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some(), "its Claude still runs the tests and nobody waits: alpha keeps the head: {driven:?}");
        let mut ready = report("r1", handed + 1, "ready");
        ready.from = first.clone();
        let driven = drive(&state, &dir, None, std::slice::from_ref(&ready), late, &|_, _| None, &|_| false, &mut push);
        assert!(load(&state, &first).is_some(), "it reported ready and waits for the check of its rebased commits, with nobody behind it: {driven:?}");
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let given = load(&state, &first).unwrap().at;
        let driven = drive(&state, &dir, None, &[], late, &|_, _| None, &|queued| queued.address == first, &mut push);
        assert!(driven.notes[0].contains("went behind the pushes that waited"), "a push waits behind it, so the ceiling holds though its Claude works: {driven:?}");
        assert!(landed(&origin, &upstream).starts_with("beta\nd on main\n"), "beta went out: {}", landed(&origin, &upstream));
        let kept = load(&state, &first).unwrap();
        assert_eq!((kept.at, kept.waited, intent::left(&state, &first)), (given, Some(late), None), "alpha's push is still in the line, its 30 minutes started again");
        assert_ne!(phase_of(&state, &first), Some(Phase::NeedsYou(Why::LeftLine)), "and nothing asks the user to push it again");
        drop_worktree(&dir, &beta);
        let handed = late;
        let driven = drive(&state, &dir, None, &[], handed + CEILING - 1, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some(), "within the ceiling an idle Claude keeps the head: {driven:?}");
        let driven = drive(&state, &dir, None, &[], handed + CEILING, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("its Claude did not report ready within 30 minutes") && load(&state, &first).is_none(), "alone, but its Claude stopped without a ready report: it leaves as before: {driven:?}");
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn heads_that_wait_for_the_machine_take_turns_and_a_push_behind_them_counts_no_time_until_it_is_the_head() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let gamma = another_task(&dir, "gamma", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let addresses = ["alpha", "beta", "gamma"].map(|task| crate::peers::address(task, &name_of(&dir)));
        let [first, second, third] = addresses.clone();
        let _line = Line { state: state.clone(), addresses: addresses.to_vec() };
        upstream_commit(&dir, "d", "theirs", "d on main");
        upstream_commit(&dir, "e", "theirs", "e on main");
        for slot in [&alpha, &beta] {
            super::super::push::join(&state, &Caller::User, &dir, slot, Through::All).unwrap();
        }
        let (typed, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        let handed = load(&state, &first).unwrap().at;
        super::super::push::join(&state, &Caller::User, &dir, &gamma, Through::All).unwrap();
        let said = |id: &str, from: &str, at: u64, word: &str| { let mut message = report(id, at, word); message.from = from.to_string(); message };
        let log = vec![said("a1", &first, handed + CEILING - 5, "blocked")];
        let gave = handed + CEILING;
        drive(&state, &dir, None, &log, gave, &|_, _| None, &|_| false, &mut push);
        assert_eq!(intent::line(&state, &dir).iter().map(|queued| queued.task.as_str()).collect::<Vec<_>>(), ["beta", "gamma", "alpha"], "a blocked head gives way to the back of the line");
        assert_eq!((typed.borrow().len(), load(&state, &second).unwrap().work), (2, Work::Conflict), "and beta's Claude got its conflict");
        let turn = load(&state, &second).unwrap().at;
        drive(&state, &dir, None, &log, turn + CEILING - 1, &|_, _| None, &|_| true, &mut push);
        assert_eq!(load(&state, &first).unwrap().waited, Some(turn + CEILING - 1), "alpha's clock stands still behind the head");
        drive(&state, &dir, None, &log, turn + CEILING, &|_, _| None, &|queued| queued.address == second, &mut push);
        assert!(landed(&origin, &upstream).starts_with("gamma\ne on main\n"), "gamma went out: {}", landed(&origin, &upstream));
        let line: Vec<String> = intent::line(&state, &dir).into_iter().map(|queued| queued.task).collect();
        assert_eq!(line, ["alpha", "beta"], "alpha is the head again, at once, with no new push");
        let back = turn + CEILING;
        let driven = drive(&state, &dir, None, &log, back + CEILING - 1, &|_, _| None, &|_| false, &mut push);
        assert!(load(&state, &first).is_some() && driven.notes.is_empty(), "with its own 30 minutes from there: {driven:?}");
        let stale = log[0].at + crate::builds::HELD_AS_WORK + CEILING;
        let driven = drive(&state, &dir, None, &log, stale, &|_, _| None, &|_| false, &mut push);
        assert!(load(&state, &first).is_none() && driven.notes[0].contains("its Claude did not report ready"), "a blocked report counts for 2 hours, so a Claude that stopped for good reaches the user: {driven:?}");
        assert!(load(&state, &third).is_none());
        drop_worktree(&dir, &beta);
        drop_worktree(&dir, &gamma);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_push_leaves_its_line_when_taken_back_dropped_or_its_commits_change_and_the_next_moves_up() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let gamma = another_task(&dir, "gamma", "f");
        let state = crate::lead::state_dir().unwrap();
        let address = |task: &str| crate::peers::address(task, &name_of(&dir));
        let _line = Line { state: state.clone(), addresses: vec![address("alpha"), address("beta"), address("gamma")] };
        for slot in [&alpha, &beta, &gamma] {
            super::super::push::join(&state, &Caller::User, &dir, slot, Through::All).unwrap();
        }
        let said = super::super::push::cancel(&alpha.path, None).unwrap();
        assert!(said.contains("Taken out of the push line"), "{said}");
        assert_eq!(phase_of(&state, &address("alpha")), Some(Phase::Ready { head: Some(head(&alpha)) }), "back under Ready to push, unpushed");
        assert_eq!(phase_of(&state, &address("beta")), Some(Phase::Pushing { ahead: 0 }), "beta moved up");
        super::super::finish::forget_address(&state, &address("beta"));
        assert_eq!(intent::line(&state, &dir).iter().map(|queued| queued.task.as_str()).collect::<Vec<_>>(), ["gamma"], "a dropped, reset or done task leaves the line");
        assert_eq!(phase_of(&state, &address("gamma")), Some(Phase::Pushing { ahead: 0 }), "gamma moved up when beta ended");
        commit(&gamma.path, "g", "after push was chosen");
        let (_, mut push) = real_push(&state);
        let driven = drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("its commits changed after the user chose push"), "{driven:?}");
        assert_eq!(phase_of(&state, &address("gamma")), Some(Phase::NeedsYou(Why::LeftLine)));
        assert!(!landed(&origin, &upstream).contains("gamma"), "never pushed unseen commits");
        drop_worktree(&dir, &beta);
        drop_worktree(&dir, &gamma);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_that_is_rejected_or_handed_over_keeps_its_place_before_one_asked_for_later() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let rejected = "! [rejected] main (non-fast-forward)";
        let later = messages::now() + 100;
        drive(&state, &dir, None, &[], later, &|_, _| None, &|_| false, &mut |_, _| Err(rejected.to_string()));
        assert!(load(&state, &first).unwrap().at == later, "the retry is recorded as new");
        assert_eq!((intent::line(&state, &dir)[0].address.as_str(), intent::pending(&state, &second).unwrap().ahead), (first.as_str(), 1), "rejected, alpha still goes first");
        upstream_commit(&dir, "d", "theirs", "d on main");
        let (typed, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], later, &|_, _| None, &|_| false, &mut push);
        assert_eq!(typed.borrow().len(), 1);
        assert_eq!((intent::line(&state, &dir)[0].address.as_str(), intent::pending(&state, &second).unwrap().ahead), (first.as_str(), 1), "handed over, alpha still goes first");
        let said = super::super::push::queued_notice(&state, &second, "beta").unwrap();
        assert!(said.contains("2nd in line after alpha, which waits for its Claude to resolve a conflict"), "{said}");
        assert!(!landed(&origin, &upstream).contains("beta"));
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_found_mid_rebase_waits_untouched_up_to_the_ceiling_and_a_task_mid_rebase_cannot_join() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        assert!(git(&alpha.path, &["rebase", "--exec", "false", &upstream]).is_err());
        let (typed, mut push) = real_push(&state);
        let at = load(&state, &first).unwrap().at;
        let driven = drive(&state, &dir, None, &[], at + CEILING - 1, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && typed.borrow().is_empty() && crate::repo::rebase_in_progress(&alpha.path), "the rebase under way is left alone, never aborted for a made-up conflict: {driven:?}");
        assert!(load(&state, &first).is_some() && !landed(&origin, &upstream).contains("beta"));
        let driven = drive(&state, &dir, None, &[], at + CEILING, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("a rebase in its worktree did not finish within 30 minutes"), "{driven:?}");
        assert_eq!(phase_of(&state, &first), Some(Phase::NeedsYou(Why::LeftLine)));
        assert!(landed(&origin, &upstream).starts_with("beta\n"), "an abandoned rebase never holds the line: {}", landed(&origin, &upstream));
        drop_worktree(&dir, &beta);
        let refused = super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap_err();
        assert!(refused.contains("a rebase is under way"), "{refused}");
        git(&alpha.path, &["rebase", "--abort"]).unwrap();
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_head_mid_rebase_whose_claude_works_gives_way_at_the_ceiling_and_keeps_its_push_and_its_rebase() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        assert!(git(&alpha.path, &["rebase", "--exec", "false", &upstream]).is_err());
        let (_, mut push) = real_push(&state);
        let late = load(&state, &first).unwrap().at + CEILING;
        let driven = drive(&state, &dir, None, &[], late, &|_, _| None, &|queued| queued.address == first, &mut push);
        assert!(driven.notes[0].contains("went behind the pushes that waited"), "{driven:?}");
        assert!(landed(&origin, &upstream).starts_with("beta\n"), "the push behind it went out: {}", landed(&origin, &upstream));
        assert_eq!(load(&state, &first).and_then(|kept| kept.waited), Some(late), "its push is still in the line, its 30 minutes started again");
        assert!(intent::left(&state, &first).is_none() && phase_of(&state, &first) != Some(Phase::NeedsYou(Why::LeftLine)), "nothing asks the user to push it again");
        assert!(crate::repo::rebase_in_progress(&alpha.path), "its rebase is left alone");
        drop_worktree(&dir, &beta);
        git(&alpha.path, &["rebase", "--abort"]).unwrap();
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_push_is_taken_back_only_by_who_may_and_never_mid_turn_or_once_its_commits_landed() {
        let (dir, origin, alpha, _) = task_with_a_commit("alpha");
        let state = crate::lead::state_dir().unwrap();
        let first = crate::peers::address("alpha", &name_of(&dir));
        let _line = Line { state: state.clone(), addresses: vec![first.clone()] };
        let cancel = |caller: Caller| super::super::push::cancel_as(&state, &caller, &dir, &alpha);
        intent::after_red_ci(&state, &dir, &first, By::User).unwrap();
        phase::record(&state, &first, "ci", &Event::CiRed { sha: "abc", pushing: true });
        assert!(cancel(Caller::User).unwrap_err().contains("its commits are on main"), "a red CI's fix is no push to take back");
        assert!(load(&state, &first).is_some() && phase_of(&state, &first) == Some(Phase::Pushing { ahead: 0 }), "its fix flow goes on");
        forget(&state, &first);
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        assert!(cancel(Caller::Lead).unwrap_err().contains("the user asked for this push"));
        let held = Turnstile::try_take(&state, &dir).unwrap();
        assert!(cancel(Caller::User).unwrap_err().contains("kebbie is pushing it now"));
        drop(held);
        assert!(load(&state, &first).is_some(), "refused, it keeps its place");
        assert!(cancel(Caller::User).unwrap().contains("Taken out of the push line") && load(&state, &first).is_none());
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn each_repo_has_its_own_line() {
        let (dir, origin, alpha, _) = task_with_a_commit("alpha");
        let (other, other_origin, delta, other_upstream) = task_in_another_repo("delta");
        let state = crate::sh::test_dir("line-repos");
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &other, &delta, Through::All).unwrap();
        let (typed, mut push) = real_push(&state);
        complete_in(&state, &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert_eq!(typed.borrow().len(), 1, "alpha waits for its Claude");
        assert!(landed(&other_origin, &other_upstream).starts_with("fourth\n"), "delta's repo did not wait for alpha's");
        drop(push);
        std::fs::remove_dir_all(state).unwrap();
        cleanup(other, other_origin, &delta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_red_cis_fix_waits_outside_the_line_until_the_lead_approved_it() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = crate::peers::address("billing", &name_of(&dir));
        intent::after_red_ci(&state, &dir, &address, By::User).unwrap();
        assert!(intent::line(&state, &dir).is_empty() && intent::repos(&state).is_empty(), "a push waiting for a fix holds no repo's line");
        let mut ready = report("r1", load(&state, &address).unwrap().at + 1, "ready");
        ready.from = address.clone();
        let mut pushed = 0;
        complete_in(&state, std::slice::from_ref(&ready), 1000, &|_, _| None, &|_| false, &mut |_, _| { pushed += 1; Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, 0, "the fix waits for the lead's check");
        crate::tasks::approval::record_approval(&state, &address, &fingerprint(&slot.path, &upstream).unwrap(), crate::tasks::ApprovedBy::Reviewer).unwrap();
        complete_in(&state, &[ready], 1000, &|_, _| None, &|_| false, &mut |intent, _| { assert_eq!((intent.work, intent.queued), (Work::Turn, Some(1000))); pushed += 1; Ok(Sent::Pushed(String::new())) });
        assert!(pushed == 1 && load(&state, &address).is_none());
        cleanup(dir, origin, &slot);
    }

    fn red_on(dir: &Path, address: &str, target: &str, inherited: bool) -> crate::ci::Watch {
        let inherited = inherited.then(|| crate::ci::Inherited { from: "abc".to_string(), since: "abc".to_string(), what: "ci · clippy".to_string(), url: String::new(), culprit: None });
        crate::ci::Watch {
            address: address.to_string(), repo: dir.to_path_buf(), slug: "acme/app".to_string(), sha: "abcdef0123".to_string(), started_at: 1, checked_at: None, close: true, runs: Vec::new(),
            state: crate::ci::State::Failed { at: 2, what: "ci · clippy".to_string(), url: "https://ci/1".to_string() }, error: None, erring_since: None, following: None,
            pushed: crate::ci::Pushed { target: target.to_string(), inherited, ..crate::ci::Pushed::default() },
        }
    }

    #[test]
    fn the_fix_of_a_red_main_goes_first_in_its_line_and_the_head_it_passed_keeps_its_place_with_a_fresh_ceiling() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let (typed, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        assert_eq!((typed.borrow().len(), load(&state, &first).unwrap().work), (1, Work::Conflict), "alpha's Claude resolves its conflict at the head");
        let order = || intent::line(&state, &dir).iter().map(|queued| queued.task.clone()).collect::<Vec<_>>();
        let main = upstream.trim_start_matches("origin/");
        for (watch, why) in [(red_on(&dir, &second, "staging", false), "a red on another branch"), (red_on(&dir, &second, main, true), "a red beta inherited from another push")] {
            crate::ci::save(&state, &watch).unwrap();
            assert_eq!(order(), ["alpha", "beta"], "{why} is no fix of main");
        }
        crate::ci::save(&state, &red_on(&dir, &second, main, false)).unwrap();
        assert_eq!(order(), ["beta", "alpha"], "beta's own push turned main red, so its fix goes first");
        assert_eq!(intent::pending(&state, &first).map(|waiting| (waiting.ahead, waiting.after)), Some((1, Some("beta".to_string()))), "the board says alpha is 2nd, after the fix");
        crate::ci::forget(&state, &second);
        assert_eq!(order(), ["alpha", "beta"], "a dismissed red puts the line back in the order asked");
        crate::ci::save(&state, &red_on(&dir, &second, main, false)).unwrap();
        let handed = load(&state, &first).unwrap().at;
        let driven = drive(&state, &dir, None, &[], handed + CEILING + 5, &|_, _| None, &|_| false, &mut push);
        assert!(landed(&origin, &upstream).starts_with("beta\n"), "the fix went out though alpha's Claude still works: {driven:?}");
        assert!(driven.notes.iter().any(|note| note.contains(&first) && note.contains("went out ahead of it")), "{driven:?}");
        let waiting = load(&state, &first).unwrap();
        assert_eq!((waiting.work, waiting.waited), (Work::Conflict, Some(handed + CEILING + 5)), "alpha keeps its place, past its old ceiling, its clock started again");
        let told = messages::load().into_iter().rev().find(|message| message.to == first && message.kind.as_deref() == Some(messages::HAND_KIND)).unwrap();
        assert!(told.text.contains("went out ahead of your push") && told.text.contains(&format!("git rebase {upstream}")), "{}", told.text);
        assert_eq!(waiting.hand.as_deref(), Some(told.id.as_str()), "only a ready report after this message counts");
        let driven = drive(&state, &dir, None, &[], handed + CEILING + 6, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some(), "alpha waits for its Claude: {driven:?}");
        crate::ci::forget(&state, &second);
        drop(push);
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn the_fix_of_a_red_main_keeps_the_head_past_the_ceiling_while_its_claude_is_on_it() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "CHANGES.md");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        crate::ci::save(&state, &red_on(&dir, &first, upstream.trim_start_matches("origin/"), false)).unwrap();
        let handed = load(&state, &first).unwrap();
        let driven = drive(&state, &dir, None, &[], handed.at + 2 * CEILING, &|_, _| None, &|queued| queued.address == first, &mut push);
        let kept = load(&state, &first);
        assert_eq!(kept.as_ref().map(|kept| (kept.work, kept.queued)), Some((Work::Conflict, handed.queued)), "its push and its place are kept: {driven:?}");
        assert_eq!(intent::line(&state, &dir).iter().map(|queued| queued.task.as_str()).collect::<Vec<_>>(), ["alpha", "beta"]);
        assert!(driven.notes.is_empty() && !landed(&origin, &upstream).contains("beta"), "beta waits for the fix: {driven:?}");
        crate::ci::forget(&state, &first);
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn an_idle_head_that_reported_working_gives_way_behind_a_push_queued_in_the_same_second() {
        let (dir, origin, alpha, _) = task_with_a_commit("alpha");
        let beta = another_task(&dir, "beta", "e");
        let state = crate::lead::state_dir().unwrap();
        let (first, second) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("beta", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone(), second.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        upstream_commit(&dir, "e", "theirs", "e on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        super::super::push::join(&state, &Caller::User, &dir, &beta, Through::All).unwrap();
        let late = load(&state, &first).unwrap().at + CEILING;
        save(&state, &Intent { queued: Some(late), ..load(&state, &second).unwrap() }).unwrap();
        let mut working = report("w1", late - 60, "working");
        working.from = first.clone();
        let driven = drive(&state, &dir, None, &[working], late, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("went behind the pushes that waited"), "its Claude waits for a run of its own in the background: {driven:?}");
        assert_eq!(intent::line(&state, &dir).iter().map(|queued| queued.task.as_str()).collect::<Vec<_>>(), ["beta", "alpha"]);
        assert_eq!(load(&state, &first).and_then(|kept| kept.queued), Some(late + 1), "behind the last in line, whatever its name");
        drop_worktree(&dir, &beta);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn a_push_its_claude_has_counts_no_time_while_a_red_main_holds_it() {
        let (dir, origin, alpha, upstream) = task_with_a_commit("alpha");
        let state = crate::lead::state_dir().unwrap();
        let (first, red) = (crate::peers::address("alpha", &name_of(&dir)), crate::peers::address("red", &name_of(&dir)));
        let _line = Line { state: state.clone(), addresses: vec![first.clone()] };
        upstream_commit(&dir, "d", "theirs", "d on main");
        super::super::push::join(&state, &Caller::User, &dir, &alpha, Through::All).unwrap();
        let (_, mut push) = real_push(&state);
        drive(&state, &dir, None, &[], 1000, &|_, _| None, &|_| false, &mut push);
        let watch = red_on(&dir, &red, upstream.trim_start_matches("origin/"), false);
        crate::ci::save(&state, &watch).unwrap();
        crate::ci::hold_red(&state, &watch);
        let late = load(&state, &first).unwrap().at + 2 * CEILING;
        let driven = drive(&state, &dir, None, &[], late, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes[0].contains("held in the push line while CI is red on main"), "{driven:?}");
        crate::ci::end_red(&state, &red);
        crate::ci::forget(&state, &red);
        let driven = drive(&state, &dir, None, &[], late + 1, &|_, _| None, &|_| false, &mut push);
        assert!(driven.notes.is_empty() && load(&state, &first).is_some(), "the hold over, it has its 30 minutes: {driven:?}");
        drop(push);
        cleanup(dir, origin, &alpha);
    }

    #[test]
    fn while_ci_is_red_on_main_the_line_holds_every_push_but_the_fix() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let copy = another_task(&dir, "copy", "x");
        let state = state_of(&dir);
        let at = |task: &str| crate::peers::address(task, &name_of(&dir));
        let main = crate::repo::git(&dir, &["rev-parse", "HEAD"]).unwrap();
        let red = crate::ci::Watch { address: at("billing"), repo: dir.clone(), slug: "acme/app".to_string(), sha: main, started_at: 1, checked_at: None, close: true, runs: Vec::new(), state: crate::ci::State::Failed { at: 2, what: "ci · clippy".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() };
        crate::ci::save(&state, &red).unwrap();
        crate::ci::hold_red(&state, &red);
        save(&state, &Intent { work: Work::Turn, address: at("copy"), task: "copy".to_string(), queued: Some(100), ..intent(By::User, &dir, &fingerprint(&copy.path, &upstream).unwrap()) }).unwrap();
        let mut pushed = Vec::new();
        let notes = complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.task.clone()); Ok(Sent::Pushed(String::new())) });
        assert!(pushed.is_empty() && load(&state, &at("copy")).is_some() && notes.iter().any(|note| note.contains("held in the push line while CI is red on main")), "{notes:?}");
        assert!(heads(&state, &[]).is_empty(), "a held push gets no build slot");
        assert_eq!(intent::pending(&state, &at("copy")).and_then(|pending| pending.held), Some(intent::Held::Red("billing".to_string())), "the board names the red run that holds it");
        save(&state, &Intent { work: Work::Turn, queued: Some(150), ..intent(By::User, &dir, &fingerprint(&slot.path, &upstream).unwrap()) }).unwrap();
        complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.task.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, ["billing"], "the task that got the failure pushes its fix past the held push");
        let fix = crate::ci::Watch { sha: crate::repo::git(&slot.path, &["rev-parse", "HEAD"]).unwrap(), started_at: 310, state: crate::ci::State::Running, ..red.clone() };
        crate::ci::save(&state, &fix).unwrap();
        complete_in(&state, &[], 320, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.task.clone()); Ok(Sent::Pushed(String::new())) });
        assert!(pushed == ["billing"] && load(&state, &at("copy")).is_some(), "the fix's CI still runs, as ci::begin wrote it over the red watch, so the rest still wait: {pushed:?}");
        crate::ci::release_red(&state, &fix);
        crate::ci::forget(&state, &at("billing"));
        complete_in(&state, &[], 300, &|_, _| None, &|_| false, &mut |intent, _| { pushed.push(intent.task.clone()); Ok(Sent::Pushed(String::new())) });
        assert_eq!(pushed, ["billing", "copy"], "green main lets the rest go");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_driver_that_finds_the_line_held_leaves_it_to_the_one_holding_it() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        save(&state, &intent(By::User, &dir, &fingerprint(&slot.path, &upstream).unwrap())).unwrap();
        let held = Turnstile::try_take(&state, &dir).unwrap();
        assert!(Turnstile::try_take(&state, &dir).is_none());
        let mut ready = report("r1", 200, "ready");
        ready.from = crate::peers::address("billing", &name_of(&dir));
        assert!(drive(&state, &dir, None, std::slice::from_ref(&ready), 300, &|_, _| None, &|_| false, &mut pushed).notes.is_empty(), "two drivers never push one repo at once");
        drop(held);
        assert_eq!(drive(&state, &dir, None, &[ready], 300, &|_, _| None, &|_| false, &mut pushed).notes.len(), 1);
        cleanup(dir, origin, &slot);
    }
}

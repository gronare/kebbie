use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::messages::{self, Message};
use crate::notice::{Notice, Tone};
use crate::peers;
use crate::permit::Caller;
use crate::phase::{self, Phase, Why};
use crate::repo::{ahead_behind, default_branch, name_of};
use crate::sh::Result;
use super::approval::{approval_holds, fingerprint};
use super::intent::{self, Through};
use super::pool::{Slot, slots};
use super::stopped::{self, Stopped};

type Join<'a> = &'a mut dyn FnMut(&Path, &Slot, &str, Through, Option<&str>) -> Result<()>;

// What a round may do about a task's push, each a seam its tests replace.
struct Hands<'a> {
    join: Join<'a>,
    ask: &'a mut dyn FnMut(&str, &str) -> Result<()>,
    tell: &'a mut dyn FnMut(&str, &str),
    working: &'a dyn Fn(&str) -> bool,
}

// Each round, a ready task under the user's push permission joins its repo's push line as kebbie's own push, once per ready report; one that stopped before it went out is kebbie's to get going again, and the user's to hear of once that takes too long. The line's own checks decide whether its commits may go.
pub(crate) fn tick(state: &Path) -> Vec<String> {
    let reports = messages::latest_reports(&messages::load());
    let sessions = std::cell::OnceCell::new();
    let working = |address: &str| sessions.get_or_init(|| peers::sessions().unwrap_or_default()).iter().any(|session| session.address == address && session.pane.is_some() && session.status.as_deref() == Some("working"));
    let mut hands = Hands {
        join: &mut |repo, slot, seen, through, to| super::push::join_on(state, &Caller::Keeper, repo, slot, through, Some(seen.to_string()), to),
        ask: &mut |address, text| messages::hand_to(address, text),
        tell: &mut |address, text| {
            if let Err(error) = messages::to_lead_about(address, messages::ToLead::PushFailed, text) {
                eprintln!("Could not tell the lead: {error}");
            }
        },
        working: &working,
    };
    let now = messages::now();
    let mut notes = Vec::new();
    for repo in crate::repo::pooled_checkouts() {
        let Ok(found) = slots(&repo) else { continue };
        notes.extend(found.iter().filter_map(|slot| consider(state, &repo, slot, &reports, now, &mut hands)));
    }
    notes
}

fn consider(state: &Path, repo: &Path, slot: &Slot, reports: &HashMap<String, Message>, now: u64, hands: &mut Hands) -> Option<String> {
    let task = slot.task.as_deref()?;
    let address = peers::address(task, &name_of(repo));
    crate::permit::in_state(state, &address, &name_of(repo))?;
    if intent::load(state, &address).is_some() || super::waiting::load(state, &address).is_some() || !intent::lead_may_repush(state, &address) {
        return None;
    }
    let report = reports.get(&address);
    let ready = report.filter(|report| report.report.as_ref().is_some_and(|report| report.state == "ready"));
    let Some(fresh) = ready.filter(|report| !spent(state, &address, &report.id)) else { return restart(state, repo, slot, &address, ready, now, hands) };
    match (hands.join)(repo, slot, &fresh.id, Through::All, None) {
        Ok(()) => Some(format!("push: {address}: joined the push line under the user's push permission")),
        Err(_) if !going_out(state, slot, repo, &address) => {
            stopped::forget(state, &address);
            None
        }
        Err(error) => {
            let reason = Reason::read(&error);
            let mut stop = stopped::refused(state, &address, &fresh.id, &reason.why, now);
            say_refusal(state, &address, &reason, hands).or_else(|| stalls(state, &address, &mut stop, now, hands))
        }
    }
}

// Each reason the line refuses a ready task for is logged and told once until the task joins the line, so one it cannot settle never sends it round again; mid-turn the task may be settling it, so kebbie says nothing until the turn ends.
fn say_refusal(state: &Path, address: &str, reason: &Reason, hands: &mut Hands) -> Option<String> {
    let mut said = said(state, address);
    if said.contains(&reason.why) || (hands.working)(address) {
        return None;
    }
    said.push(reason.why.clone());
    let note = format!("push: {address}: not in the push line, though the user's push permission covers it: {}", reason.why);
    // Unsaved, the reason would be told again every round.
    if let Err(unsaved) = crate::state::write(&said_file(state, address), serde_json::json!(said).to_string()) {
        return Some(format!("{note} (kebbie could not save this, so it told no one: {unsaved})"));
    }
    if !reason.stuck {
        return Some(note);
    }
    let (why, step) = (&reason.why, &reason.step);
    (hands.tell)(address, &format!("{address} is ready under the user's push permission, but kebbie cannot push it: {why}.{step} kebbie told the task too, and puts it in the push line itself once this is settled."));
    match (hands.ask)(address, &format!("Your ready work is covered by the user's push permission, but kebbie cannot push it: {why}.{step} Settle what of this is yours, then report ready again: kebbie puts your work in the push line itself once it is settled.")) {
        Ok(()) => Some(note),
        Err(error) => Some(format!("{note} (could not tell its Claude: {error})")),
    }
}

fn said_file(state: &Path, address: &str) -> PathBuf {
    state.join("push-refused").join(address)
}

fn said(state: &Path, address: &str) -> Vec<String> {
    std::fs::read_to_string(said_file(state, address)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub(super) fn forget_said(state: &Path, address: &str) {
    let _ = std::fs::remove_file(said_file(state, address));
}

// Why the line refused a push, as the row says it, and whether it is stuck on it: a refusal that only waits (a rebase under way, a stage held until the one before it is met) ends by itself; an error that is no notice of kebbie's is stuck.
struct Reason {
    why: String,
    step: String,
    stuck: bool,
}

impl Reason {
    fn read(error: &str) -> Reason {
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_string();
        let Some(notice) = Notice::parse(error) else { return Reason { why: one_line(error), step: String::new(), stuck: true } };
        let detail = notice.details.iter().find(|(label, _)| label == "why").map(|(_, why)| why.as_str());
        let why = one_line(detail.unwrap_or_else(|| notice.headline.strip_prefix("Not pushed: ").unwrap_or(&notice.headline)));
        let step = notice.you.or(notice.next).map(|step| format!(" {step}")).unwrap_or_default();
        Reason { why, step, stuck: matches!(notice.tone, Tone::You | Tone::Failed) }
    }
}

// Whether the board shows it Going out: ready, with commits to push, and no review, assessor, open question or subtask to accept holding it, as each of those has a row of its own there.
fn going_out(state: &Path, slot: &Slot, repo: &Path, address: &str) -> bool {
    if !phase::load(state, address).is_some_and(|record| matches!(record.phase, Phase::Ready { .. })) || !default_branch(repo).and_then(|upstream| ahead_behind(&slot.path, &upstream)).is_ok_and(|(ahead, _)| ahead > 0) {
        return false;
    }
    let review = default_branch(repo).ok().and_then(|upstream| crate::review::shown(address, &slot.path, &upstream));
    crate::report::kebbie_pushes_it(&slot.path, state, address, review.as_ref()) && crate::assessment::holds_push(state, address).is_none() && crate::questions::push_waits_on(&messages::load(), address).is_none()
}

// A push that failed goes in the line again while its commits stand as they were checked; any other stop needs its Claude's fresh ready report, asked for once.
fn restart(state: &Path, repo: &Path, slot: &Slot, address: &str, ready: Option<&Message>, now: u64, hands: &mut Hands) -> Option<String> {
    let phase = phase::load(state, address)?.phase;
    let why = match phase {
        Phase::NeedsYou(why @ (Why::Failed | Why::LeftLine)) => why,
        Phase::Pushing { .. } => return cut_short(state, repo, address),
        _ => return None,
    };
    let upstream = default_branch(repo).ok()?;
    if ahead_behind(&slot.path, &upstream).ok()?.0 == 0 {
        return None;
    }
    let mut stop = stopped::load(state, address).filter(|stop| stop.refused.is_none()).unwrap_or_else(|| {
        let found = Stopped::found(now);
        stopped::save(state, address, &found);
        found
    });
    if let Some(note) = stalls(state, address, &mut stop, now, hands) {
        return Some(note);
    }
    let checked = || {
        (stop.through != Through::All || super::push::committed(&slot.path, address).is_ok())
            && super::push::pushed_fingerprint(&slot.path, &upstream, stop.through).is_ok_and(|current| stop.same_commits(&current))
            && (fingerprint(&slot.path, &upstream).is_ok_and(|whole| approval_holds(state, address, &whole)) || super::push::checked_in_code(&slot.path, &upstream, address))
    };
    match ready.filter(|_| why == Why::Failed) {
        Some(report) if stop.retry_due(now) && checked() => {
            stop.tried = now;
            match (hands.join)(repo, slot, &report.id, stop.through, stop.to.as_deref()) {
                Ok(()) => {
                    stopped::save(state, address, &stop);
                    Some(format!("push: {address}: in the push line again, as its push failed and its commits stand as they were checked"))
                }
                Err(why) => {
                    stopped::save(state, address, &Stopped { why: stopped::one_line(&why), ..stop });
                    Some(format!("push: {address}: not in the push line again yet: {why}"))
                }
            }
        }
        Some(_) if !stop.retry_due(now) => None,
        _ if stop.asked => None,
        _ => {
            let text = format!("kebbie has not pushed this task yet: {}. Its push needs a fresh ready report from you: see that your commits stand as you mean them, run the tests and the lint on HEAD, and report ready. kebbie then puts it in the push line again. If something stops you, report what it is instead.", stop.why);
            if let Err(error) = (hands.ask)(address, &text) {
                return Some(format!("push: {address}: could not ask its Claude for a fresh ready report: {error}"));
            }
            stopped::save(state, address, &Stopped { asked: true, ..stop });
            Some(format!("push: {address}: asked its Claude for a fresh ready report, as its push stopped: {}", stop_why(state, address)))
        }
    }
}

fn stop_why(state: &Path, address: &str) -> String {
    stopped::load(state, address).map(|stop| stop.why).unwrap_or_default()
}

// Its Claude at work on it, as on the tests kebbie asked for, holds the user's notice back for a while longer.
fn stalls(state: &Path, address: &str, stop: &mut Stopped, now: u64, hands: &mut Hands) -> Option<String> {
    let waited = now.saturating_sub(stop.since);
    if stop.stalled || waited < stopped::STALLS_AFTER || (waited < crate::builds::HELD_AS_WORK && (hands.working)(address)) {
        return None;
    }
    stop.stalled = true;
    stopped::save(state, address, stop);
    (hands.tell)(address, &format!("kebbie has not got the push of {address} out under the user's push permission for {}: {}. It stands under Needs you now with that reason. Find what stops it and clear it; kebbie keeps trying meanwhile.", crate::keeper::span(waited), stop.why));
    Some(format!("push: {address}: under Needs you, as its push has not gone out for {}: {}", crate::keeper::span(waited), stop.why))
}

// A push whose process ended between taking it from the line and sending it: nobody holds the line, and nothing is in it.
fn cut_short(state: &Path, repo: &Path, address: &str) -> Option<String> {
    let _turnstile = super::line::Turnstile::try_take(state, repo)?;
    if intent::load(state, address).is_some() {
        return None;
    }
    let moved = phase::update(state, address, "push", |current| matches!(current, Some(Phase::Pushing { .. })).then_some(Phase::NeedsYou(Why::Failed)));
    moved.map(|_| format!("push: {address}: its push was cut short before it went out"))
}

// Whether a push was asked on this ready report already, so kebbie takes it as no new word to push.
pub(crate) fn spent(state: &Path, address: &str, report: &str) -> bool {
    last_joined(state, address).as_deref() == Some(report)
}

// The report the task's last push was asked on, by anyone: only a task's next ready report is a new word to push.
pub(super) fn used_up(state: &Path, address: &str, report: &str) {
    let _ = crate::state::write(&file(state, address), report);
}

pub(super) fn forget(state: &Path, address: &str) {
    let _ = std::fs::remove_file(file(state, address));
    forget_said(state, address);
}

fn file(state: &Path, address: &str) -> std::path::PathBuf {
    state.join("push-permitted").join(address)
}

fn last_joined(state: &Path, address: &str) -> Option<String> {
    std::fs::read_to_string(file(state, address)).ok().map(|id| id.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::pool::task_of;
    use crate::tasks::intent::tests::{intent, report};
    use crate::tasks::intent::{By, save};
    use crate::tasks::test_support::*;

    fn ready_of(address: &str, id: &str, state: &str) -> HashMap<String, Message> {
        let mut message = report(id, 200, state);
        message.from = address.to_string();
        HashMap::from([(address.to_string(), message)])
    }

    fn round(state: &Path, dir: &Path, slot: &Slot, reports: &HashMap<String, Message>, now: u64, join: Join) -> Option<String> {
        consider(state, dir, slot, reports, now, &mut Hands { join, ask: &mut |_, _| Ok(()), tell: &mut |_, _| {}, working: &|_| false })
    }

    #[test]
    fn a_ready_task_under_a_permission_joins_the_line_once_per_ready_report_and_nothing_else_does() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let mut joined = Vec::new();
        let run = |reports: &HashMap<String, Message>, joined: &mut Vec<String>| round(&state, &dir, &slot, reports, 300, &mut |_, slot, seen, _, _| { joined.push(task_of(slot).to_string()); used_up(&state, &address, seen); Ok(()) });
        assert_eq!(run(&ready_of(&address, "r1", "ready"), &mut joined), None, "no permission: it waits for the user under Ready to push");
        crate::permit::set_task_in(&state, &address, true).unwrap();
        assert_eq!(run(&ready_of(&address, "r1", "needs-you"), &mut joined), None, "a task that asks something after its approval stays");
        assert!(run(&ready_of(&address, "r1", "ready"), &mut joined).is_some_and(|note| note.contains("joined the push line")), "a task ready before the permission goes once the permission is set");
        assert_eq!(run(&ready_of(&address, "r1", "ready"), &mut joined), None, "a push that left the line, failed or was taken out is not sent again for the same report");
        save(&state, &intent(By::Lead, &dir, "abc")).unwrap();
        assert_eq!(run(&ready_of(&address, "r2", "ready"), &mut joined), None, "a push already in the line keeps its place");
        intent::forget(&state, &address);
        assert!(run(&ready_of(&address, "r2", "ready"), &mut joined).is_some(), "its next ready report puts it in the line again");
        crate::permit::set_task_in(&state, &address, false).unwrap();
        crate::permit::set_repo_in(&state, &name_of(&dir), true).unwrap();
        assert!(run(&ready_of(&address, "r3", "ready"), &mut joined).is_some(), "the repo's permission covers it as the task's does");
        assert_eq!(joined, ["billing", "billing", "billing"]);
        let refused = round(&state, &dir, &slot, &ready_of(&address, "r4", "ready"), 300, &mut |_, _, _, _, _| Err("no rules approval".to_string()));
        assert!(refused.is_none() && last_joined(&state, &address).as_deref() == Some("r3"), "a push the line's checks refuse is tried again next round");
        for time in 0..=intent::REPUSHES {
            intent::record_left(&state, &address, &format!("left {time}"));
        }
        assert_eq!(run(&ready_of(&address, "r6", "ready"), &mut joined), None, "a push that left the line more than REPUSHES times is the user's again");
        intent::forget_left_count(&state, &address);
        let wait = crate::tasks::waiting::Waiting { address: address.clone(), repo: dir.clone(), on: vec![crate::tasks::after::Dep { address: "payload@api".to_string(), repo: dir.clone() }], then: None, by: "user".to_string(), at: 1, gone_since: None, unlisted_since: None, unlisted_told: false };
        crate::tasks::waiting::save(&state, &wait).unwrap();
        assert_eq!(run(&ready_of(&address, "r5", "ready"), &mut joined), None, "a task told to wait for another with kebbie wait stays");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_push_the_user_or_the_lead_asked_for_uses_up_its_report_so_kebbie_never_queues_it_again_after_it_left_the_line() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        crate::tasks::push::join_on(&state, &Caller::User, &dir, &slot, Through::All, Some("u1".to_string()), None).unwrap();
        crate::tasks::push::cancel_as(&state, &Caller::User, &dir, &slot).unwrap();
        let mut joined = 0;
        assert_eq!(round(&state, &dir, &slot, &ready_of(&address, "u1", "ready"), 300, &mut |_, _, _, _, _| { joined += 1; Ok(()) }), None, "the user took it out of the line on this same report");
        assert_eq!(joined, 0);
        assert!(round(&state, &dir, &slot, &ready_of(&address, "u2", "ready"), 300, &mut |_, _, _, _, _| { joined += 1; Ok(()) }).is_some(), "its next ready report puts it in the line");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_ready_report_a_handed_over_push_went_out_on_is_used_up_even_when_the_push_then_fails() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        let current = crate::tasks::approval::fingerprint(&slot.path, &upstream).unwrap();
        save(&state, &intent::Intent { address: address.clone(), seen: Some("r1".to_string()), ..intent(By::Keeper, &dir, &current) }).unwrap();
        let answered = { let mut message = report("r2", 200, "ready"); message.from = address.clone(); message };
        let notes = crate::tasks::line::complete_in(&state, std::slice::from_ref(&answered), 300, &|_, _| None, &|_| false, &mut |_, _| Err("remote hung up".to_string()));
        assert!(intent::load(&state, &address).is_none() && notes.iter().any(|note| note.contains("could not finish the push")), "{notes:?}");
        assert_eq!(round(&state, &dir, &slot, &ready_of(&address, "r2", "ready"), 300, &mut |_, _, _, _, _| Ok(())), None, "the tests' ready report was used up by the push that failed, so kebbie waits for the next one");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_ready_answer_that_waited_for_its_rules_approval_and_then_left_the_line_is_used_up() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        save(&state, &intent::Intent { address: address.clone(), seen: Some("r1".to_string()), ..intent(By::Keeper, &dir, "changed since") }).unwrap();
        save(&state, &intent::Intent { address: format!("copy@{}", name_of(&dir)), task: "copy".to_string(), queued: Some(150), ..intent(By::User, &dir, "other") }).unwrap();
        let answered = { let mut message = report("r2", 200, "ready"); message.from = address.clone(); message };
        let later = 100 + crate::tasks::line::CEILING + 1;
        let notes = crate::tasks::line::complete_in(&state, std::slice::from_ref(&answered), later, &|_, _| None, &|_| false, &mut |_, _| panic!("no rules approval, so nothing goes out"));
        assert!(intent::load(&state, &address).is_none() && notes.iter().any(|note| note.contains("out of the push line")), "{notes:?}");
        let mut joined = 0;
        let note = round(&state, &dir, &slot, &ready_of(&address, "r2", "ready"), later + 15, &mut |_, _, _, _, _| { joined += 1; Ok(()) });
        assert!(joined == 0 && note.is_some_and(|note| note.contains("asked its Claude for a fresh ready report")), "the approval that comes later does not send it again on the report it left the line with");
cleanup(dir, origin, &slot);
    }

    // One round of kebbie's own push at `now`, with what it asked the task and told the lead written down.
    struct Rounds {
        joined: Vec<(String, Through, Option<String>)>,
        asked: Vec<String>,
        told: Vec<String>,
        working: bool,
        refuse: Option<String>,
    }

    impl Rounds {
        fn new() -> Rounds {
            Rounds { joined: Vec::new(), asked: Vec::new(), told: Vec::new(), working: false, refuse: None }
        }

        fn at(&mut self, state: &Path, dir: &Path, slot: &Slot, reports: &HashMap<String, Message>, now: u64) -> Option<String> {
            let Rounds { joined, asked, told, working, refuse } = self;
            let refuse = refuse.clone();
            consider(state, dir, slot, reports, now, &mut Hands {
                join: &mut |_, _, seen, through, to| match &refuse {
                    Some(why) => Err(why.clone()),
                    None => { joined.push((seen.to_string(), through, to.map(str::to_string))); Ok(()) }
                },
                ask: &mut |_, text| { asked.push(text.to_string()); Ok(()) },
                tell: &mut |_, text| told.push(text.to_string()),
                working: &|_| *working,
            })
        }
    }

    // The push of `report` in the line as kebbie's own, its commits checked, ended by what `push` answers at `now`.
    fn fails(state: &Path, dir: &Path, slot: &Slot, report: &str, through: Through, now: u64) {
        let upstream = default_branch(dir).unwrap();
        let current = crate::tasks::push::pushed_fingerprint(&slot.path, &upstream, through).unwrap();
        let address = peers::address("billing", &name_of(dir));
        save(state, &intent::Intent { work: intent::Work::Turn, seen: Some(report.to_string()), through, ..intent(By::Keeper, dir, &current) }).unwrap();
        used_up(state, &address, report);
        crate::tasks::line::complete_in(state, &[], now, &|_, _| None, &|_| false, &mut |_, _| Err("✗ Not pushed: git refused the push\n  error: fatal: transport 'kebbie-blocks-push' not allowed".to_string()));
        assert_eq!(phase::load(state, &address).map(|record| record.phase), Some(Phase::NeedsYou(Why::Failed)));
    }

    fn approve(state: &Path, dir: &Path, slot: &Slot) {
        let address = peers::address("billing", &name_of(dir));
        let whole = fingerprint(&slot.path, &default_branch(dir).unwrap()).unwrap();
        crate::tasks::approval::record_approval(state, &address, &whole, crate::tasks::ApprovedBy::Reviewer).unwrap();
    }

    const MINUTE: u64 = 60;

    #[test]
    fn a_failed_push_under_the_permission_goes_out_again_on_the_same_ready_report_until_the_user_hears_of_it() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        approve(&state, &dir, &slot);
        let ready = ready_of(&address, "r1", "ready");
        let mut rounds = Rounds::new();
        let start = 1000;
        for failure in 0..6 {
            let now = start + failure * 5 * MINUTE;
            fails(&state, &dir, &slot, "r1", Through::First { count: 1, of: 1 }, now);
            assert_eq!(rounds.at(&state, &dir, &slot, &ready, now + 15), None, "not at once, in every round");
            assert_eq!(rounds.joined.len() as u64, failure);
            assert!(rounds.at(&state, &dir, &slot, &ready, now + 5 * MINUTE).is_some());
            if failure < 5 {
                assert!(rounds.told.is_empty() && !stopped::load(&state, &address).unwrap().stalled);
            }
        }
        assert_eq!(rounds.joined[0], ("r1".to_string(), Through::First { count: 1, of: 1 }, None), "the same commits as the push that failed");
        assert!(rounds.asked.is_empty(), "nothing new to check");
        let stop = stopped::load(&state, &address).unwrap();
        assert!(stop.stalled && stop.since == start && stop.why == "Not pushed: git refused the push: fatal: transport 'kebbie-blocks-push' not allowed", "{stop:?}");
        assert!(rounds.told.len() == 1 && rounds.told[0].contains("not allowed") && rounds.told[0].contains("Needs you"), "{:?}", rounds.told);
        assert!(rounds.at(&state, &dir, &slot, &ready, start + 70 * MINUTE).is_some(), "it keeps trying");
        assert_eq!((rounds.joined.len(), rounds.told.len()), (6, 1), "and says it once");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_failed_push_whose_commits_changed_since_asks_its_claude_once_for_a_fresh_ready_report() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        fails(&state, &dir, &slot, "r1", Through::All, 1000);
        commit(&slot.path, "e", "one more");
        approve(&state, &dir, &slot);
        let mut rounds = Rounds::new();
        for minutes in [5, 6, 12] {
            rounds.at(&state, &dir, &slot, &ready_of(&address, "r1", "ready"), 1000 + minutes * MINUTE);
        }
        assert!(rounds.joined.is_empty() && rounds.asked.len() == 1 && rounds.asked[0].contains("not allowed") && rounds.asked[0].contains("report ready"), "{:?}", rounds.asked);
        assert!(rounds.at(&state, &dir, &slot, &ready_of(&address, "r2", "ready"), 1000 + 13 * MINUTE).is_some());
        assert_eq!(rounds.joined.len(), 1, "its answer puts the push in the line");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_push_that_left_the_line_asks_its_claude_and_reaches_the_user_when_no_answer_comes() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        save(&state, &intent::Intent { seen: Some("r1".to_string()), ..intent(By::Keeper, &dir, "changed since") }).unwrap();
        used_up(&state, &address, "r1");
        let left = 100 + crate::tasks::line::CEILING;
        crate::tasks::line::complete_in(&state, &[], left, &|_, _| None, &|_| false, &mut |_, _| panic!("nothing goes out"));
        assert_eq!(phase::load(&state, &address).map(|record| record.phase), Some(Phase::NeedsYou(Why::LeftLine)));
        let working = ready_of(&address, "w1", "working");
        let mut rounds = Rounds::new();
        assert!(rounds.at(&state, &dir, &slot, &working, left + 15).is_some_and(|note| note.contains("asked its Claude")), "whatever it reported last");
        assert_eq!(rounds.at(&state, &dir, &slot, &working, left + 30), None);
        rounds.working = true;
        assert_eq!(rounds.at(&state, &dir, &slot, &working, left + 31 * MINUTE), None, "its Claude is on it");
        rounds.working = false;
        assert!(rounds.at(&state, &dir, &slot, &working, left + 32 * MINUTE).is_some_and(|note| note.contains("under Needs you")));
        assert_eq!((rounds.asked.len(), rounds.told.len(), rounds.joined.len()), (1, 1, 0));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_failed_or_cut_short_push_nobody_kept_a_reason_for_is_taken_up_too() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        approve(&state, &dir, &slot);
        used_up(&state, &address, "r1");
        phase::record(&state, &address, "push", &phase::Event::PushQueued { ahead: 0 });
        let ready = ready_of(&address, "r1", "ready");
        let mut rounds = Rounds::new();
        assert!(rounds.at(&state, &dir, &slot, &ready, 1000).is_some_and(|note| note.contains("cut short")));
        assert!(rounds.at(&state, &dir, &slot, &ready, 1015).is_some() && rounds.joined.len() == 1, "as a push that failed before the update that brought this");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_ready_report_the_checks_refuse_for_too_long_reaches_the_user_and_a_new_one_starts_its_own_time() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        let mut rounds = Rounds { refuse: Some("– Not pushed: a rebase is under way in its worktree".to_string()), ..Rounds::new() };
        for phase in [Phase::CiRunning { sha: "abc".to_string() }, Phase::NeedsYou(Why::Verify), Phase::Staged { head: None }] {
            phase::update(&state, &address, "test", |_| Some(phase.clone()));
            for minutes in [0, 31] {
                rounds.at(&state, &dir, &slot, &ready_of(&address, "r0", "ready"), 1000 + minutes * MINUTE);
            }
            assert!(rounds.told.is_empty() && stopped::load(&state, &address).is_none(), "{phase:?}: it is not going out, so nothing stalls: {:?}", rounds.told);
        }
        phase::update(&state, &address, "test", |_| Some(Phase::Ready { head: None }));
        for minutes in [0, 29, 30, 31] {
            rounds.at(&state, &dir, &slot, &ready_of(&address, "r1", "ready"), 1000 + minutes * MINUTE);
        }
        assert_eq!(rounds.told.len(), 1, "{:?}", rounds.told);
        assert!(stopped::load(&state, &address).is_some_and(|stop| stop.stalled && stop.refused.as_deref() == Some("r1")));
        rounds.at(&state, &dir, &slot, &ready_of(&address, "r2", "ready"), 1000 + 32 * MINUTE);
        assert!(stopped::load(&state, &address).is_some_and(|stop| !stop.stalled));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_permitted_push_the_line_refuses_is_logged_shown_and_told_once_and_joins_once_the_owed_run_is_green() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = peers::address("billing", &name_of(&dir));
        crate::repo::git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "Add refunds\n\nThe page needs them to show refunds."]).unwrap();
        let config = crate::config::repo_file(&dir);
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "[tests]\nlint_command = \"ruff check\"\n").unwrap();
        crate::permit::set_task_in(&state, &address, true).unwrap();
        phase::update(&state, &address, "test", |_| Some(Phase::Ready { head: None }));
        let (asked, told) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
        let round = |report: &str, in_turn: bool| consider(&state, &dir, &slot, &ready_of(&address, report, "ready"), 1000, &mut Hands {
            join: &mut |repo, slot, seen, through, to| crate::tasks::push::join_on(&state, &Caller::Keeper, repo, slot, through, Some(seen.to_string()), to),
            ask: &mut |_, text| { asked.borrow_mut().push(text.to_string()); Ok(()) },
            tell: &mut |_, text| told.borrow_mut().push(text.to_string()),
            working: &|_| in_turn,
        });
        let shown = |report: &str| stopped::load(&state, &address).filter(|stop| stop.refused.as_deref() == Some(report)).map(|stop| stop.why);
        let why = "its commits are not checked: a green run of its lint is owed on HEAD, `ruff check`";
        assert_eq!(round("r1", true), None, "mid-turn its Claude may be running it now");
        assert!(told.borrow().is_empty() && shown("r1").as_deref() == Some(why), "its row has the reason all the same");
        assert!(round("r1", false).is_some_and(|note| note.contains(&address) && note.contains(why)), "the keeper's log says why");
        assert!(told.borrow()[0].contains(why) && told.borrow()[0].contains(&address) && asked.borrow()[0].contains(why) && asked.borrow()[0].contains("then report ready again"), "the lead and the task hear it");
        assert_eq!((round("r1", false), round("r2", false)), (None, None), "said once, also over its next ready report, so a reason it cannot settle never sends it round");
        assert_eq!((told.borrow().len(), asked.borrow().len(), shown("r2").as_deref()), (1, 1, Some(why)));
        let head = crate::repo::git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        crate::evidence::save(&state, &address, &crate::evidence::Run { command: "ruff check".to_string(), runner: "ruff check".to_string(), result: crate::evidence::Outcome::Passed, sha: head.clone(), code: head, lint: true, ..Default::default() }).unwrap();
        assert!(round("r2", false).is_some_and(|note| note.contains("joined the push line")), "it joins by itself, with no new report");
        assert!(said(&state, &address).is_empty(), "a later refusal is news again");
        crate::permit::set_task_in(&state, &address, false).unwrap();
        crate::tasks::finish::forget_address(&state, &address);
        let _ = std::fs::remove_file(config);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_refusal_that_only_waits_is_logged_and_shown_but_told_to_no_one() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::permit::set_task_in(&state, &address, true).unwrap();
        phase::update(&state, &address, "test", |_| Some(Phase::Ready { head: None }));
        let mut rounds = Rounds::new();
        for (tone, times) in [(Tone::NotNow, 0), (Tone::You, 1), (Tone::Failed, 2)] {
            rounds.refuse = Some(Notice::new(tone, format!("Not pushed: reason {times}")).next("Do this.").detail("task", "billing").to_string());
            assert!(rounds.at(&state, &dir, &slot, &ready_of(&address, "r1", "ready"), 1000).is_some_and(|note| note.ends_with(&format!(": reason {times}"))), "{tone:?}");
            assert_eq!((rounds.told.len(), rounds.asked.len()), (times, times), "{tone:?}");
            assert!(rounds.told.iter().chain(&rounds.asked).all(|text| text.contains(". Do this.")), "{:?}", rounds.told);
        }
        cleanup(dir, origin, &slot);
    }
}

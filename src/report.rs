use std::fs;
use std::path::{Path, PathBuf};

use crate::herdr;
use crate::hooks::{Answer, Payload};
use crate::lead::state_dir;
use crate::messages::{self, Report, USER_LABEL};
use crate::peers;
use crate::repo::{default_branch, git, main_checkout, name_of};
use crate::sh::Result;
use crate::status::LEAD_LABEL;
use crate::tasks;

pub const STATES: [&str; 4] = ["needs-you", "ready", "working", "blocked"];

const USAGE: &str = "kebbie report --state needs-you|ready|working|blocked --next \"<what the user should do next, or nothing>\" [--card <file>, with ready] [--after <task[@repo]>, with ready or blocked] [--after-push \"<what you verify once the push lands>\", with ready] [--verify-after-push \"<what the user checks once the change is out, and where>\", with ready] [--red-cause \"<the line that fails and why>\", with ready] [--test-url <the page to test, http://… or /path on the dev server>] \"<where the task stands>\"";
const CHECK_LIMIT: usize = 300;

pub fn parse(state: Option<&str>, next: Option<&str>, card: bool, summary: &str) -> Result<(Report, String)> {
    let state = state.ok_or(format!("kebbie report needs --state: {USAGE}"))?;
    if !STATES.contains(&state) {
        return Err(format!("--state is one of {}, not \"{state}\"", STATES.join(", ")));
    }
    if card && !["ready", "needs-you"].contains(&state) {
        return Err(format!("--card goes with --state ready: the user reads the card when they push. {USAGE}"));
    }
    let next = next.map(str::trim).filter(|next| !next.is_empty()).ok_or(format!("kebbie report needs --next (\"nothing\" when there is nothing for the user): {USAGE}"))?;
    let summary = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if summary.is_empty() {
        return Err(format!("kebbie report needs a one-line summary: {USAGE}"));
    }
    Ok((Report { state: state.to_string(), next: next.split_whitespace().collect::<Vec<_>>().join(" "), head: None, after: Vec::new() }, summary))
}

const ASKING: [&str; 42] = [
    "answer:", "answer yes", "answer no", "answer whether", "say whether", "say which", "say yes", "say no", "say if", "tell me", "let me know", "reply yes", "reply no", "reply with", "decide", "choose", "confirm whether", "confirm that", "confirm if",
    "svara:", "svara ja", "svara nej", "svara om", "säg om", "säg vilken", "säg vilket", "säg ja", "säg nej", "säg till", "säg åt mig", "låt mig veta", "ge besked", "bekräfta att", "bekräfta om", "bestäm om", "bestäm vilken", "bestäm vilket", "välj mellan", "välj vilken", "välj vilket", "avgör om", "avgör vilken",
];

// A next that points at a question the user has nowhere to answer, whole words only, so "efterfrågan" is no question.
fn names_the_question(next: &str) -> bool {
    let words: Vec<&str> = next.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    words.contains(&"frågan") || words.windows(2).any(|pair| matches!(pair, ["the" | "my", "question"]))
}

// A question in a needs-you report's next leaves the user no card to answer on, so it goes through kebbie ask; the ask's own needs-you report is let through.
fn question_goes_through_ask(report: &Report, asked: impl FnOnce() -> bool) -> Result<()> {
    let next = report.next.trim().to_lowercase();
    let asks = next.ends_with('?') || ASKING.iter().any(|start| next.strip_prefix(start).is_some_and(|rest| rest.chars().next().is_none_or(|after| !after.is_alphanumeric()))) || names_the_question(&next);
    if report.state != "needs-you" || !asks || asked() {
        return Ok(());
    }
    Err(format!("Not reported: \"{}\" asks the user something, and a needs-you report gives them nowhere to answer. Ask it with kebbie ask, which puts it on the board with the answers to pick: kebbie ask --option \"<label>: <what the user gets>\" --option \"<label>: <what the user gets>\" --recommend <n> \"<context> <question>?\". Keep needs-you for an act only the user can take, such as \"review the split, then push\".", report.next))
}

// The user's push met a conflict and asks the task to resolve it and report ready.
fn resolves_conflict(me: &str) -> bool {
    state_dir().is_ok_and(|state| crate::tasks::pending_push(&state, me).is_some_and(|pending| pending.work == crate::tasks::PushWork::Conflict))
}

// A ready report would close the task's question on the board unanswered, and under a push permission send its work out without the user's word; one that already left the board unanswered would hold the push where nothing shows it.
fn ready_waits_on_question(report: &Report, waiting: impl FnOnce() -> Option<crate::questions::Waiting>) -> Result<()> {
    use crate::questions::Waiting;
    if report.state != "ready" {
        return Ok(());
    }
    match waiting() {
        Some(Waiting::OnBoard(title)) => Err(format!("Not reported ready: your question \"{title}\" still waits for the user's answer, and a ready report would take it off the board unanswered. Stop your turn and wait for the answer, which arrives as [from {USER_LABEL}]; report ready once it is settled.")),
        Some(Waiting::OffBoard { title, ask }) => Err(format!("Not reported ready: your question \"{title}\" left the board before the user answered it, as a later report or a turn in your pane closed it, yet it still holds your push, and nothing on the board or in kebbie next shows it. Ask it again with {ask}, so it waits on the board, and report ready once the user has answered.")),
        None => Ok(()),
    }
}

const ASKS_TO_ACCEPT: [&str; 7] = ["review", "accept", "granska", "godkänn", "acceptera", "gå igenom", "titta igenom"];

// Without task.require_accept the push takes every commit of a ready task, so its next never sends the user to review or accept its subtasks first.
fn next_waits_on_no_accept(report: &Report, in_subtasks: impl FnOnce() -> bool, accept_required: impl FnOnce() -> bool) -> Result<()> {
    let next = report.next.to_lowercase();
    if report.state != "ready" || !ASKS_TO_ACCEPT.iter().any(|word| next.contains(word)) || !in_subtasks() || accept_required() {
        return Ok(());
    }
    Err(format!("Not reported: --next \"{}\" sends the user to review or accept the subtasks before the push, but task.require_accept is off here: the push takes every commit, accepted or not, and the board offers each subtask's review as an option, never a wait. Write --next \"push\", and a check of yours or the user's after the push as --after-push or --verify-after-push.", report.next))
}

#[allow(clippy::too_many_arguments)]
pub fn report(cwd: &Path, state: Option<&str>, next: Option<&str>, card: Option<&str>, after: &[&str], after_push: Option<&str>, verify_after_push: Option<&str>, red_cause: Option<&str>, test_url: Option<&str>, summary: &str) -> Result<String> {
    let (mut report, summary) = parse(state, next, card.is_some(), summary)?;
    let check = check_goes_with(&report.state, after_push)?;
    let verify = crate::verify_after::goes_with(&report.state, verify_after_push, USAGE, CHECK_LIMIT)?;
    if let Some(verify) = &verify && let Some(me) = peers::me(cwd) && let Some(reason) = crate::verify_weigh::refused(&state_dir()?, &me, verify) {
        return Err(format!("Not reported: {}", crate::verify_weigh::refusal(verify, &reason)));
    }
    if red_cause.is_some() && report.state != "ready" {
        return Err(format!("--red-cause goes with --state ready: it names the cause of a red test you leave red. {USAGE}"));
    }
    report.head = crate::repo::git(cwd, &["rev-parse", "HEAD"]).ok();
    let me = peers::me(cwd).filter(|me| me != LEAD_LABEL).ok_or_else(|| peers::not_its_session(cwd).unwrap_or_else(|| "kebbie report runs in a task's worktree".to_string()))?;
    if report.state == "ready" {
        crate::discussion::holds(&me)?;
    }
    report.after = push_after(&report.state, &me, after)?;
    let worktree = git(cwd, &["rev-parse", "--show-toplevel"]).map(PathBuf::from).unwrap_or_else(|_| cwd.to_path_buf());
    let test_url = test_url.map(|given| crate::test_url::resolve(given, main_checkout(cwd).ok().and_then(|repo| crate::status::running_url(&repo, &worktree)).as_deref())).transpose()?;
    crate::test_url::named_when_ready(report.state == "ready", test_url.is_some(), crate::test_url::load(&state_dir()?, &me).is_some(), report.state == "ready" && crate::test_url::server_running(&worktree))?;
    if let Some(url) = &test_url {
        crate::test_url::save(&state_dir()?, &me, url)?;
    }
    if crate::routines::routine_of(&me).is_none() {
        question_goes_through_ask(&report, || crate::questions::open_now(&messages::load()).iter().any(|question| question.from == me || crate::questions::kebbies_about(question, &me)))?;
        ready_waits_on_question(&report, || crate::questions::waiting_on(&messages::load(), &me).filter(|_| !resolves_conflict(&me)))?;
    }
    card_goes_with(&report.state, card.is_some(), crate::routines::routine_of(&me).is_some())?;
    next_waits_on_no_accept(&report, || state_dir().and_then(|state| crate::tasks::subtasks_in(&state, cwd, false)).is_ok_and(|subtasks| subtasks.listed()), || main_checkout(cwd).is_ok_and(|repo| crate::tasks::accept_required(&repo)))?;
    let dropped = (report.state == "needs-you" && crate::routines::routine_of(&me).is_none()).then(|| {
        let messages = messages::load();
        let open = crate::questions::open_now(&messages);
        crate::questions::dropped(&messages, &me, &open).map(crate::questions::dropped_said)
    }).flatten().unwrap_or_default();
    if let Some(watch) = crate::ci::load(&state_dir()?, &me).filter(|watch| (watch.close || !watch.pushed.stages.is_empty()) && watch.checking().is_some()) {
        let ahead = ahead_of(cwd).map_err(|error| format!("kebbie cannot tell whether the check held, since git cannot count the commits left to push: {error}"))?;
        if let Some(said) = check_reported(cwd, &state_dir()?, &me, &watch, &report, &summary, ahead, verify.as_deref())? {
            return Ok(said);
        }
    }
    let (red, from_main) = if report.state == "ready" {
        crate::rules_check::refuse_unformed(cwd)?;
        let runs = crate::evidence::settled_runs_in(&state_dir()?, &me, cwd);
        let red = red_gate(&runs, red_cause)?;
        let excused = red.as_ref().and_then(|_| crate::evidence::latest(&runs)).map(|run| run.code.clone());
        let resolves_conflict = resolves_conflict(&me);
        let owing = if to_push(cwd) && !resolves_conflict { crate::required_runs::owed(cwd, &me, excused.as_deref()).map_err(|error| format!("Not reported ready: {error}."))? } else { crate::required_runs::Owing::default() };
        if let Some(gap) = &owing.gap {
            return Err(crate::required_runs::report_refusal(gap));
        }
        (red, owing.from_main)
    } else {
        (None, None)
    };
    let card = card.map(|file| cwd.join(file));
    let text = card.as_deref().map(read_card).transpose()?;
    let sign_off = report.state == "ready" && crate::routines::routine_of(&me).is_none();
    if let Some(text) = text.as_deref().filter(|_| sign_off) {
        crate::card::parse(text)?;
    }
    let log = messages::load();
    let (earlier, lead_knows) = (messages::latest_reports(&log).remove(&me).and_then(|message| message.report), tasks::lead_knows(&log, &me));
    let waits = match main_checkout(cwd) {
        Ok(repo) => tasks::own_wait(&state_dir()?, &me, &repo, &report, !to_push(cwd) && crate::repo::is_clean(cwd).unwrap_or(false))?,
        Err(_) => String::new(),
    };
    messages::log_report(&me, &report, &summary)?;
    tell_project_lead(&me, &report, &summary);
    let state = state_dir()?;
    tasks::subtasks_seen_in(&state, cwd);
    let pushing = tasks::pending_push(&state, &me).is_some();
    crate::phase::record(&state, &me, "report", &crate::phase::Event::Reported { state: &report.state, head: report.head.as_deref(), committed: crate::status::committed_at(cwd), pushing });
    let mut kept = match (&card, &text) {
        (Some(file), Some(text)) => take_card(cwd, file, &state, &me, text, sign_off, red.as_deref())?,
        _ => String::new(),
    };
    if let Some(cause) = &red {
        let line = format!("the latest test run stays red: {cause} (task)");
        crate::decisions::write(&state, &me, &line, messages::now())?;
    }
    if let Some(from_main) = &from_main {
        kept.push_str(&from_main.taken());
    }
    if let Some(url) = &test_url {
        kept.push_str(&format!(" The board and the phone link the page to test: {url}."));
    }
    if let Some(check) = &check {
        save_check(&state, &me, check)?;
        kept.push_str(" kebbie asks you to run your check once the push lands, and closes the task when it holds.");
    }
    if let Some(verify) = &verify {
        crate::verify_after::name_in(&state, &me, verify, main_checkout(cwd).ok().as_deref())?;
        crate::verify_weigh::weigh(&state, &me, &crate::verify_weigh::worktree_of(cwd)?, verify, crate::verify_weigh::Entry::AfterPush)?;
        kept.push_str(" kebbie's reader weighs whether only the user can make that check, and tells you when it is yours; once the push is out and CI is green, kebbie hands it to you to try yourself first, closes the task when it holds, and asks the user only when you report that it needs their eyes or hands, with your reason.");
    }
    kept.push_str(&settle_open_check(cwd, &state, &me, &report.state));
    kept.push_str(&waits);
    kept.push_str(&blocked_on_nothing_named(&state, &me, &report, earlier.as_ref(), lead_knows, &summary, &crate::builds::current(), &mut |text| messages::to_lead_about(&me, messages::ToLead::ChainBlocked, text)));
    show_in_sidebar(&report);
    if report.state == "ready" && crate::task_note::linked(&state, &me).is_some() && let Some(cli) = crate::vault_cli::detect() {
        crate::task_note::heartbeat(&cli, &state, &me);
    }
    if crate::notify::Event::of_state(&report.state).is_some() && crate::routines::found(&me, &summary) {
        crate::notify::send(cwd, &crate::notify::Notice::from(crate::notify::Event::RoutineFindings, &me, format!("{me} found: {summary}")));
    } else if let Some(event) = crate::notify::Event::of_state(&report.state) {
        let text = if event == crate::notify::Event::Ready { format!("{me} is ready: {summary}") } else { format!("{me} needs you: {}", report.next) };
        crate::notify::send(cwd, &crate::notify::Notice::from(event, &me, text));
    }
    if report.state == "ready" {
        crate::commit_tests::on_ready(cwd);
    }
    ask_to_close(cwd, &state, &me, &report, &summary);
    let check = if report.state == "ready" { review_again(cwd) + &crate::assessment::on_ready(cwd) } else { String::new() };
    if report.state == "ready" && !crate::routines::found(&me, &summary) {
        notice_ready(cwd, &state, &me, &summary);
    }
    Ok(format!("Reported to the lead and the board as {me}.{kept}{check}{dropped}"))
}

fn to_push(cwd: &Path) -> bool {
    ahead_of(cwd).is_ok_and(|ahead| ahead > 0)
}

fn ahead_of(cwd: &Path) -> Result<usize> {
    main_checkout(cwd).and_then(|repo| default_branch(&repo)).and_then(|upstream| crate::repo::ahead_behind(cwd, &upstream)).map(|(ahead, _)| ahead)
}

// While its check after the push runs, a task's report is the check's outcome: ready with nothing left to push is that it held, needs-you that it did not; ready naming a check for the user, on the check named for them, is that only they can make it, for the reason its summary gives.
#[allow(clippy::too_many_arguments)]
fn check_reported(cwd: &Path, state: &Path, me: &str, watch: &crate::ci::Watch, report: &Report, summary: &str, ahead: usize, verify: Option<&str>) -> Result<Option<String>> {
    let check = watch.checking().map(|check| check.what.clone()).unwrap_or_default();
    let staged = !watch.pushed.stages.is_empty();
    if let Some(verify) = verify.filter(|_| report.state == "ready" && watch.trying().is_some()) {
        crate::verify_after::plain("reason", summary)?;
        if summary.chars().count() > crate::verify_after::WHY_LIMIT {
            return Err(format!("Not asked: the reason the user reads is over {} characters. Say in one or two plain sentences why only their eyes or hands can make the check; what you ran stays in your report to the lead.", crate::verify_after::WHY_LIMIT));
        }
        crate::verify_after::needs_user(state, me, Some(verify), summary);
        crate::ci::forget(state, me);
        messages::log_report(me, report, summary)?;
        show_in_sidebar(report);
        let waits = crate::verify_after::hold(state, me, Some(&watch.pushed.commits)).unwrap_or_default();
        return Ok(Some(format!("Reported that only the user can make the check; kebbie asks them, with your reason. {waits}")));
    }
    match report.state.as_str() {
        "ready" if ahead == 0 || staged => {
            if !crate::evidence::ran_since(&crate::evidence::seen_in(state, me), watch.checking().and_then(|check| check.asked)) {
                crate::evidence::hold_for_check(state, me, None);
                return Err(unrun_check(&check));
            }
            let passed = crate::ci::Check { passed: true, ..watch.pushed.check.clone().unwrap_or_default() };
            crate::ci::save(state, &crate::ci::Watch { pushed: crate::ci::Pushed { check: Some(passed), ..watch.pushed.clone() }, ..watch.clone() })?;
            messages::log_report(me, report, summary)?;
            show_in_sidebar(report);
            let then = if staged { "kebbie marks its stage met on its next round" } else { "kebbie closes the task as done" };
            Ok(Some(format!("Reported that the check after the push held; {then}.")))
        }
        "ready" => {
            crate::ci::forget(state, me);
            let head = report.head.clone();
            crate::phase::update(state, me, "report", |_| Some(crate::phase::Phase::Ready { head }));
            Ok(None)
        }
        "needs-you" => {
            crate::ci::forget(state, me);
            if !staged {
                crate::ci::keep_failed_check(state, watch);
            }
            if staged {
                crate::tasks::rollout::check_open(state, me, &watch.pushed.stages, &format!("the check did not hold: {}", report.next));
                crate::evidence::hold_for_check(state, me, Some(messages::now()));
            }
            if let Err(error) = messages::to_lead_about(me, messages::ToLead::CiHanded, &format!("The check {me} ran after its push did not hold ({check}): {}. It waits for the user under Needs you.", report.next)) {
                eprintln!("Could not tell the lead: {error}");
            }
            Ok(None)
        }
        _ => {
            let waits = match main_checkout(cwd) {
                Ok(repo) => tasks::own_wait(state, me, &repo, report, false)?,
                Err(_) => String::new(),
            };
            messages::log_report(me, report, summary)?;
            show_in_sidebar(report);
            Ok(Some(format!("Reported; kebbie waits for the check's outcome: report ready when it held, needs-you when it did not.{waits}")))
        }
    }
}

fn unrun_check(what: &str) -> String {
    format!("Not reported: kebbie saw you run no command since it asked you to run your check after the push ({what}), so it does not take it as holding. Run the check now, in the shell, in a command of its own, then report ready again with the command you ran and what it showed as the summary; when it does not hold, report needs-you with what failed.")
}

// With no watch over the push left, a ready report settles a stage whose check stayed open, as it does while the watch runs.
fn settle_open_check(cwd: &Path, state: &Path, me: &str, reported: &str) -> String {
    settle_open_check_with(state, me, reported, || crate::tasks::rollout::unpushed_subtasks(state, me, cwd))
}

fn settle_open_check_with(state: &Path, me: &str, reported: &str, unpushed: impl FnOnce() -> Option<Vec<String>>) -> String {
    if reported != "ready" || crate::ci::load(state, me).is_some() {
        return String::new();
    }
    let Some(unpushed) = unpushed() else { return String::new() };
    if crate::tasks::rollout::open_checks_met_by(state, me, &unpushed).is_empty() {
        return String::new();
    }
    let seen = crate::evidence::seen_in(state, me);
    if !crate::evidence::ran_since(&seen, seen.check_since) {
        crate::evidence::hold_for_check(state, me, None);
        return " The stage's check stays open: kebbie saw you run no command since it did not hold. Run it again now, in the shell, in a command of its own, then report ready again with the command you ran and what it showed.".to_string();
    }
    crate::tasks::rollout::check_reported_later(state, me, &unpushed, messages::now());
    String::new()
}

// A task done with nothing to push that asks nothing of the user closes once its turn is over, in the landed pass; kebbie asks to close only one that leaves the user something to do, which the question names, and a routine's findings.
fn ask_to_close(cwd: &Path, state: &Path, me: &str, report: &Report, summary: &str) {
    let routine = crate::routines::routine_of(me).is_some();
    if !(report.state == "ready" || (routine && report.state == "needs-you")) || crate::ci::load(state, me).is_some() || tasks::pending_push(state, me).is_some() {
        return;
    }
    let nothing = main_checkout(cwd).and_then(|repo| default_branch(&repo)).and_then(|upstream| crate::repo::ahead_behind(cwd, &upstream)).is_ok_and(|(ahead, _)| ahead == 0) && crate::repo::is_clean(cwd).unwrap_or(false);
    let staged = crate::tasks::rollout::all_met(state, me);
    if !nothing || !staged {
        return;
    }
    if crate::verify_after::hold(state, me, None).is_some() {
        return;
    }
    let Some(text) = close_question(me, routine, report, summary) else { return };
    if let Err(error) = crate::kebbie_questions::ask_close(state, me, &text) {
        eprintln!("kebbie could not ask you to close {me}: {error}");
    }
}

// What kebbie asks to close a done task with nothing to push: nothing when the report asks nothing of the user, as the landed pass closes it; else what it leaves them.
fn close_question(me: &str, routine: bool, report: &Report, summary: &str) -> Option<String> {
    let task = me.split_once('@').map_or(me, |(task, _)| task);
    match (routine, report.asks_nothing()) {
        (true, _) => Some(format!("{task} says it is done: {summary}. Close it?")),
        (false, true) => None,
        (false, false) => Some(format!("{task} is done with nothing to push and leaves you this: {}. Close it once you have?", report.next.trim())),
    }
}

// A ready report over a red test run names the cause found, the line that fails and why; one that names a cause for a run that passed is refused too.
pub fn red_gate(runs: &[crate::evidence::Run], cause: Option<&str>) -> Result<Option<String>> {
    let cause = cause.map(|cause| cause.split_whitespace().collect::<Vec<_>>().join(" "));
    let red = crate::evidence::latest(runs).filter(|run| run.result == crate::evidence::Outcome::Failed);
    match (red, cause) {
        (Some(run), None) => Err(format!(
            "Your latest test run is red: `{}` failed at {}. Find its cause, the line that fails and why, before you report ready: fix it when your change caused it; raise it with kebbie obstacle when it did not and it blocks your work; or, once the cause is found and it stays red, report ready again with --red-cause \"<the line that fails and why>\", which the card shows as your decision.",
            run.command, run.short()
        )),
        (_, Some(cause)) if cause.is_empty() => Err(format!("--red-cause needs the cause found: the line that fails and why. {USAGE}")),
        (None, Some(_)) => Err("--red-cause names why the latest test run is red, and it is not red: report ready without it.".to_string()),
        (Some(_), Some(cause)) => Ok(Some(cause)),
        (None, None) => Ok(None),
    }
}

// A check after the push is the task's to run, so it goes with a ready report; it comes back to the task whole, and the board cuts it to one line under CI running.
pub fn check_goes_with(state: &str, after_push: Option<&str>) -> Result<Option<String>> {
    let Some(check) = after_push else { return Ok(None) };
    if state != "ready" {
        return Err(format!("--after-push goes with --state ready: it names what you verify once the push lands. {USAGE}"));
    }
    let check = check.split_whitespace().collect::<Vec<_>>().join(" ");
    if check.is_empty() {
        return Err(format!("--after-push needs what you verify once the push lands: {USAGE}"));
    }
    Ok(Some(check))
}

fn check_file(state: &Path, address: &str) -> PathBuf {
    state.join("checks").join(address)
}

pub fn save_check(state: &Path, address: &str, check: &str) -> Result<()> {
    crate::state::write(&check_file(state, address), check)
}

pub fn check_in(state: &Path, address: &str) -> Option<String> {
    fs::read_to_string(check_file(state, address)).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

pub fn forget_check_in(state: &Path, address: &str) {
    let _ = fs::remove_file(check_file(state, address));
}

// The phone hears a task is ready once per head, and only once nothing holds its push (no assessment, no review waiting or running, no open obstacle) and the user, not kebbie, pushes it.
pub fn notice_ready(cwd: &Path, state: &Path, me: &str, summary: &str) {
    let Ok(head) = git(cwd, &["rev-parse", "HEAD"]) else { return };
    let review = main_checkout(cwd).and_then(|repo| default_branch(&repo)).ok().and_then(|upstream| crate::review::shown(me, cwd, &upstream));
    if !pushable(crate::assessment::holds_push(state, me), review.as_ref(), crate::obstacle::shown_in(state, me).is_some()) {
        return;
    }
    let Some(notice) = ready_notice(cwd, state, me, summary, review.as_ref()) else { return };
    if first_for_head(state, me, &head) {
        crate::hub::notices::send(&notice, None);
    }
}

// The board's own rule, asked of this worktree: under the user's push permission kebbie pushes the task, so the board shows it Going out.
pub(crate) fn kebbie_pushes_it(cwd: &Path, state: &Path, me: &str, review: Option<&crate::review::Shown>) -> bool {
    let Ok(repo) = main_checkout(cwd) else { return false };
    let permit = crate::permit::in_state(state, me, &name_of(&repo));
    let to_accept = permit.is_some() && tasks::accept_required(&repo) && unaccepted(cwd, state, me, &repo).is_some();
    crate::permit::kebbie_pushes(permit, to_accept, review.is_some_and(|shown| shown.held && shown.pending()))
}

fn unaccepted(cwd: &Path, state: &Path, me: &str, repo: &Path) -> Option<tasks::Unaccepted> {
    let upstream = default_branch(repo).ok()?;
    let tips = git(cwd, &["rev-parse", &crate::repo::tracking(&upstream), "HEAD"]).ok()?;
    let (upstream, head) = tips.split_once('\n')?;
    tasks::unaccepted_at(state, me, cwd, &tasks::SubtaskTips { upstream: upstream.to_string(), head: head.to_string() })
}

// A review that passed, or an assessment that ended, lets the task's last ready report reach the phone, when that report is of the code as it stands.
pub fn notice_ready_once_free(cwd: &Path, state: &Path, me: &str) {
    let Some(report) = messages::latest_reports(&messages::load()).remove(me) else { return };
    let Some(said) = report.report.as_ref().filter(|said| said.state == "ready") else { return };
    if said.head.is_some() && said.head.as_deref() != git(cwd, &["rev-parse", "HEAD"]).ok().as_deref() {
        return;
    }
    notice_ready(cwd, state, me, &report.text);
}

pub fn pushable(assessing: bool, review: Option<&crate::review::Shown>, obstacle_open: bool) -> bool {
    crate::review::hold(assessing, review, |_| review.is_some_and(|shown| !shown.stale)).is_none() && !obstacle_open
}

fn ready_notice_file(state: &Path, me: &str) -> PathBuf {
    state.join("ready-notices").join(me)
}

// The head a ready notice went out for is kept, so the same code is announced once.
pub fn first_for_head(state: &Path, me: &str, head: &str) -> bool {
    let file = ready_notice_file(state, me);
    if fs::read_to_string(&file).is_ok_and(|sent| sent.trim() == head) {
        return false;
    }
    crate::state::write(&file, head).is_ok()
}

// None for a task kebbie pushes itself: "ready to push" is only ever said of a task waiting on the user.
fn ready_notice(cwd: &Path, state: &Path, me: &str, summary: &str, verdict: Option<&crate::review::Shown>) -> Option<crate::hub::notices::About> {
    if kebbie_pushes_it(cwd, state, me, verdict) {
        return None;
    }
    let commits = main_checkout(cwd).and_then(|repo| default_branch(&repo)).and_then(|upstream| crate::repo::ahead_behind(cwd, &upstream)).map_or(0, |(ahead, _)| ahead);
    let review = match crate::assessment::word_in(state, me) {
        Some(crate::assessment::Word::Assessing | crate::assessment::Word::NotAssessed) | None => None,
        Some(word) => Some(word.text()),
    };
    Some(crate::hub::notices::About::Ready { address: me.to_string(), does: summary.to_string(), commits, review, to_accept: subtasks_to_accept(cwd, state) })
}

// Only task.require_accept makes a ready subtask wait on the user; without it the push takes every commit, so nothing is counted as waiting.
fn subtasks_to_accept(cwd: &Path, state: &Path) -> Option<usize> {
    let repo = main_checkout(cwd).ok()?;
    if !crate::tasks::accept_required(&repo) {
        return None;
    }
    let subtasks = crate::tasks::subtasks_in(state, cwd, false).ok()?;
    subtasks.listed().then(|| subtasks.items.iter().filter(|subtask| subtask.state == crate::tasks::SubtaskState::Ready).count())
}

// A blocked report that names no task, on no wait kebbie ends itself, waits on something kebbie cannot tell it of, so the lead hears once per blocked stretch, and not when it and the task just spoke of it.
#[allow(clippy::too_many_arguments)]
fn blocked_on_nothing_named(state: &Path, me: &str, report: &Report, earlier: Option<&Report>, lead_knows: bool, summary: &str, builds: &crate::builds::Queue, tell_lead: &mut dyn FnMut(&str) -> Result<()>) -> String {
    let unnamed = |report: &Report| report.state == "blocked" && report.after.is_empty();
    if !unnamed(report) || tasks::kebbie_ends_wait(state, me, messages::now(), builds) {
        return String::new();
    }
    if !lead_knows && !earlier.is_some_and(unnamed) {
        let task = peers::task_part(me);
        if let Err(error) = tell_lead(&format!("{me} reported blocked naming no task it waits for: {summary}. When it waits on a task, in any repo, `kebbie wait {task} --on <task[@repo]>` records it, so kebbie rebases it and tells it and you once that is done; when it waits on your go or a turn you hand out, answer it, or `kebbie wait {task} --on-lead \"<what>\"` records it; when it waits on the user, answer it.")) {
            eprintln!("Could not tell the lead: {error}");
        }
    }
    " Your report names no task you wait for: when you wait on another task, or on another repo's half of this one, report blocked again with --after <task[@repo]>, so kebbie tells you once it is done; the lead knows that you are blocked.".to_string()
}

// The tasks a ready task must be pushed after, or a blocked one waits for and hears of once they land, each as task@repo; a bare name is a task in its own repo.
pub fn push_after(state: &str, me: &str, after: &[&str]) -> Result<Vec<String>> {
    if !after.is_empty() && state != "ready" && state != "blocked" {
        return Err(format!("--after goes with --state ready, where it names a task to push before this one, or --state blocked, where it names a task you wait for. {USAGE}"));
    }
    let repo = me.split_once('@').map_or("", |(_, repo)| repo);
    after.iter().map(|named| {
        let named = named.trim();
        let address = if named.contains('@') { named.to_string() } else { peers::address(named, repo) };
        let (task, place) = address.split_once('@').unwrap_or((&address, ""));
        if task.is_empty() || place.is_empty() || address.chars().any(char::is_whitespace) {
            return Err(format!("--after takes a task as <task> or <task@repo>, not \"{named}\""));
        }
        if address == me {
            return Err("--after names another task, not this one".to_string());
        }
        Ok(address)
    }).collect()
}

// A routine's task lists its findings on a card while it waits on the user; any other task writes one only when it is ready.
pub fn card_goes_with(state: &str, card: bool, routine: bool) -> Result<()> {
    if card && state != "ready" && !(routine && state == "needs-you") {
        return Err(format!("--card goes with --state ready (or needs-you in a routine's task): the user reads the card when they push. {USAGE}"));
    }
    Ok(())
}

fn review_again(cwd: &Path) -> String {
    match crate::review::again_if_stale(cwd) {
        Ok(Some(why)) => format!(" {why}, so the reviewer reads the branch again; the lead hears its verdict."),
        Ok(None) => String::new(),
        Err(error) => format!(" The reviewer could not be started again: {error}."),
    }
}

pub struct Card {
    pub sha: String,
    pub text: String,
    pub file: PathBuf,
    pub data: Option<crate::card::Data>,
}

const CARD_LIMIT: usize = 4_000;

fn card_file(state: &Path, address: &str) -> PathBuf {
    state.join("cards").join(format!("{address}.md"))
}

pub fn read_card(file: &Path) -> Result<String> {
    let text = fs::read_to_string(file).map_err(|error| format!("--card {}: {error}", file.display()))?;
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("--card {} is empty: write the change in the user's words, where to look, and what to confirm", file.display()));
    }
    if text.chars().count() > CARD_LIMIT {
        return Err(format!("--card {} is over {CARD_LIMIT} characters; the user reads it in the push dialog, so keep it to a dozen lines", file.display()));
    }
    Ok(text.to_string())
}

pub fn save_card(state: &Path, address: &str, sha: &str, text: &str) -> Result<()> {
    let file = card_file(state, address);
    crate::state::write(&file, format!("card: {sha}\n\n{text}\n"))
}

// The user's answers to questions and the decisions on obstacles a card leaves out that the task was not told of at its last report; plan approvals and the lead's calls on method stay off the card.
fn unnamed_answers(left_out: &[crate::card::Decision], before: Option<&crate::card::Data>) -> Vec<String> {
    let told = |decision: &crate::card::Decision| before.is_some_and(|before| before.recorded.iter().any(|seen| seen.text == decision.text && seen.at == decision.at));
    left_out.iter().filter(|decision| !told(decision)).filter_map(|decision| match (decision.source, &decision.obstacle) {
        (Some(crate::card::Source::Question), _) => Some(decision.text.clone()),
        (Some(crate::card::Source::Obstacle), Some(id)) => Some(format!("obstacle {id}, decided by the {}: {}", decision.by.word(), decision.text)),
        _ => None,
    }).collect()
}

// An untracked card left in the worktree would count as an uncommitted change and stop the push, so kebbie keeps the card and removes the file; its Also noticed lines are filed as it is taken, and a sign-off card is kept as data with who took each decision from kebbie's own records.
fn take_card(cwd: &Path, file: &Path, state: &Path, address: &str, text: &str, sign_off: bool, red: Option<&str>) -> Result<String> {
    let now = messages::now();
    let top = git(cwd, &["rev-parse", "--show-toplevel"])?;
    let images = crate::card_images::keep(state, address, Path::new(&top), text);
    let filed = crate::found::file_card(state, address, &images.text, now)?;
    let text = filed.text;
    save_card(state, address, &git(cwd, &["rev-parse", "HEAD"])?, &text)?;
    let mut said = String::new();
    if !images.missing.is_empty() {
        said.push_str(&format!(" kebbie found no file at {}, so the card shows only the path; save the image there, or fix the line, and report ready again.", images.missing.join(", ")));
    }
    if sign_off {
        let parsed = crate::card::parse(&text)?;
        let crate::card::Taken { decisions, unbacked, left_out } = crate::card::decisions(&parsed.decisions, &crate::card::records(state, address), red);
        let before = crate::card::load(state, address);
        let missing = unnamed_answers(&left_out, before.as_ref());
        let data = crate::card::next_version(&parsed, decisions, left_out, before, now);
        crate::card::save(state, address, &data)?;
        if data.changed_at == Some(now) {
            said.push_str(&format!(" It replaces your card's version {}; the user sees what changed.", data.version - 1));
        }
        if !unbacked.is_empty() {
            said.push_str(&format!(" kebbie has no record of anyone but you taking these, so it keeps them as yours (task): {}. A choice that is the user's is asked with kebbie ask; a question of method goes to the lead.", unbacked.join("; ")));
        }
        if !missing.is_empty() {
            said.push_str(&format!(" Your card leaves out what these settled: {}. Each the user would weigh is one line under Decisions:, the decision in your own words by the skill kebbie:write-decision-line, never the question and its answer, ending with who took it; report ready again with it.", missing.join("; ")));
        }
    } else {
        crate::card::forget(state, address);
    }
    for item in &filed.recurring {
        match crate::obstacle::raise_recurring(state, address, cwd, item) {
            Ok(told) => said.push_str(&told),
            Err(error) => said.push_str(&format!(" found:{} was found by a second task, and raising it failed: {error}; tell the lead.", item.id)),
        }
    }
    let untracked = !crate::sh::succeeds("git", &["ls-files", "--error-unmatch", &file.to_string_lossy()], Some(cwd));
    let inside = file.canonicalize().is_ok_and(|file| Path::new(&top).canonicalize().is_ok_and(|top| file.starts_with(top)));
    if untracked && inside {
        fs::remove_file(file).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    let filed = if text.contains("(found:") { format!(" Its Also noticed lines are filed under {} on the board's backlog, each line ending with its item.", crate::found::SECTION) } else { String::new() };
    Ok(format!(" The card is kept for the push dialog.{filed}{said}"))
}

pub fn card_in(state: &Path, address: &str) -> Option<Card> {
    let file = card_file(state, address);
    let text = fs::read_to_string(&file).ok()?;
    let (first, body) = text.split_once('\n')?;
    let sha = first.strip_prefix("card: ")?.trim().to_string();
    let data = crate::card::load(state, address);
    let text = data.as_ref().map_or_else(|| body.trim().to_string(), crate::card::render);
    Some(Card { sha, text, file, data })
}

// The card of the task whose worktree this is, and whether HEAD still makes the change it was written for.
pub fn card_for(path: &Path) -> Option<(Card, bool)> {
    let repo = main_checkout(path).ok()?;
    let slot = tasks::find_task(&repo, None, path).ok()?;
    let upstream = default_branch(&repo).ok()?;
    let mut card = card_in(&state_dir().ok()?, &peers::address(tasks::task_of(&slot), &name_of(&repo)))?;
    if let Some(data) = &card.data {
        card.text = crate::card::render_current(data);
    }
    let head = git(&slot.path, &["rev-parse", "HEAD"]).ok()?;
    let current = tasks::same_code(&slot.path, &upstream, &card.sha, &head);
    Some((card, current))
}

pub fn forget_card(task: &str, repo: &Path, leaving: crate::project_landed::Leaving) {
    if let Ok(state) = state_dir() {
        forget_card_in(&state, &peers::address(task, &name_of(repo)), leaving);
    }
}

pub fn forget_card_in(state: &Path, address: &str, leaving: crate::project_landed::Leaving) {
    if let crate::project_landed::Leaving::Landed { onto } = leaving {
        crate::project_landed::keep(state, address, onto, messages::now());
    }
    let _ = fs::remove_file(card_file(state, address));
    let _ = fs::remove_file(ready_notice_file(state, address));
    crate::card::forget(state, address);
    crate::card_images::forget(state, address);
}

// herdr's sidebar shows the same as the board: the next step as $next, and the state in place of idle or done.
pub fn show_in_sidebar(report: &Report) {
    if let Ok(pane) = std::env::var("HERDR_PANE_ID") {
        let agent = herdr::agents().ok().and_then(|agents| agents.iter().find(|agent| agent["pane_id"] == pane.as_str()).and_then(crate::agent::Agent::of)).unwrap_or(crate::agent::Agent::Claude);
        let args = metadata_args(report, agent);
        let _ = herdr::report_metadata(&pane, &args.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

fn label(state: &str) -> Option<&'static str> {
    match state {
        "needs-you" => Some("needs you"),
        "ready" => Some("ready"),
        "blocked" => Some("blocked"),
        _ => None,
    }
}

// herdr replaces a source's labels with each new set, and refuses to set and clear the same field at once.
pub fn metadata_args(report: &Report, agent: crate::agent::Agent) -> Vec<String> {
    let mut args: Vec<String> = ["--source", "kebbie", "--agent", agent.kind()].map(str::to_string).to_vec();
    let next = report.next.trim();
    if next.is_empty() || next.eq_ignore_ascii_case("nothing") {
        args.extend(["--clear-token".to_string(), "next".to_string()]);
    } else {
        args.extend(["--token".to_string(), format!("next={next}")]);
    }
    match label(&report.state) {
        Some(label) => args.extend(["idle", "done"].iter().flat_map(|status| ["--state-label".to_string(), format!("{status}={label}")])),
        None => args.push("--clear-state-labels".to_string()),
    }
    args
}

fn turn_file(me: &str) -> Result<PathBuf> {
    let dir = state_dir()?.join("turns");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir.join(me))
}

// When the task's latest turn began: a prompt typed into it, by the user or as a message, or a notice of the harness's own.
pub fn turn_started(me: &str) -> Option<u64> {
    fs::read_to_string(turn_file(me).ok()?).ok()?.trim().parse().ok()
}

// When the task's latest prompt began a turn, leaving out turns of only notices, which answer no question of the task's.
pub fn prompted(me: &str) -> Option<u64> {
    prompted_in(&state_dir().ok()?, me)
}

// prompts/ is the menu relay's, which clears every file of a task not blocked on its own prompt.
const PROMPTED: &str = "prompted";

pub fn prompted_in(state: &Path, me: &str) -> Option<u64> {
    fs::read_to_string(state.join(PROMPTED).join(me)).ok()?.trim().parse().ok()
}

const USER_TURNS: &str = "user-turns";

// When the user last began a turn in the task's session, typed in its pane or sent as their answer; kebbie's, the lead's and other tasks' messages leave it be.
pub fn user_turn_in(state: &Path, me: &str) -> Option<u64> {
    fs::read_to_string(state.join(USER_TURNS).join(me)).ok()?.trim().parse().ok()
}

pub fn forget_user_turn(state: &Path, me: &str) {
    let _ = fs::remove_file(state.join(USER_TURNS).join(me));
}

// Every prompt starts a turn the stop hook asks a report of; one of only notices, a background command's end or kebbie's own, leaves the task's question open.
pub fn record_turn(state: &Path, me: &str, prompt: Option<&str>, at: u64) {
    if let Some(words) = prompt.filter(|prompt| crate::phase::typed_by_user(prompt) && crate::projects::of_lead(me).is_none() && crate::word::source_of(state, prompt, crate::typing::now_ms()).is_some()) {
        let _ = crate::questions::answered_in_pane(state, me, words, &|| peers::sessions().unwrap_or_default());
    }
    let _ = crate::state::write(&state.join("turns").join(me), at.to_string());
    if !prompt.is_some_and(crate::phase::notices_only) {
        let _ = crate::state::write(&state.join(PROMPTED).join(me), at.to_string());
    }
    let by_user = prompt.is_none_or(crate::phase::by_user);
    if by_user {
        let _ = crate::state::write(&state.join(USER_TURNS).join(me), at.to_string());
    }
    crate::phase::record(state, me, "turn", &crate::phase::Event::TurnBegan { by_user });
    if prompt.is_some_and(crate::phase::from_lead) {
        crate::phase::record(state, me, "lead", &crate::phase::Event::Resumed);
    }
}

// Claude Code sets stop_hook_active on the stop that follows a block, so a session is asked once per turn.
pub fn should_block(stop_hook_active: bool, turn_started: Option<u64>, last_report: Option<u64>) -> bool {
    !stop_hook_active && unreported(turn_started, last_report)
}

// The stop after the one sent back, with still no report from this turn.
fn unreported(turn_started: Option<u64>, last_report: Option<u64>) -> bool {
    last_report.is_none_or(|at| at < turn_started.unwrap_or(0))
}

fn block_reason(kebbie: &str) -> String {
    format!("Before you stop, report where this task stands, so the board shows the user what to act on: {kebbie} report --state needs-you|ready|working|blocked --next \"<what the user should do next, or nothing>\" \"<one-line summary>\". Then stop; there is no need to repeat your answer.")
}

// Both hooks kebbie gives a task's Claude: a prompt marks the start of a turn, and a stop without a report since then is sent back once.
pub fn hook(input: &str) -> String {
    answer(&Payload::parse(input)).render()
}

pub fn answer(input: &Payload) -> Answer {
    let cwd = input.cwd().map(PathBuf::from).or_else(|| std::env::current_dir().ok()).map(|cwd| peers::worktree_at(&cwd));
    let Some(me) = cwd.and_then(|cwd| peers::me_as(&cwd, input.session_id().filter(|id| !id.is_empty()))).filter(|me| me != LEAD_LABEL) else { return Answer::Silent };
    let Ok(turn) = turn_file(&me) else { return Answer::Silent };
    match input.event() {
        Some("UserPromptSubmit") => {
            if let Ok(state) = state_dir() {
                record_turn(&state, &me, input.prompt(), messages::now());
            }
            crate::known::stale_for(&me).map_or(Answer::Silent, Answer::Text)
        }
        Some("Stop") => {
            let turn_started = fs::read_to_string(turn).ok().and_then(|at| at.trim().parse().ok());
            let last_report = messages::latest_reports(&messages::load()).get(&me).map(|message| message.at);
            if !should_block(input.stop_hook_active(), turn_started, last_report) {
                if unreported(turn_started, last_report) && let Ok(state) = state_dir() {
                    crate::phase::record(&state, &me, "stop", &crate::phase::Event::TurnEndedUnreported);
                }
                return Answer::Silent;
            }
            let kebbie = peers::kebbie_command().unwrap_or_else(|_| "kebbie".to_string());
            Answer::Block(block_reason(&kebbie))
        }
        _ => Answer::Silent,
    }
}

// The main lead sees a report on the board; a project's lead hears its tasks' reports typed into its chat, or once it runs.
fn tell_project_lead(me: &str, report: &Report, summary: &str) {
    let Some((lead, text)) = state_dir().ok().and_then(|state| to_project_lead(&state, me, report, summary)) else { return };
    if let Err(error) = messages::to_project_lead(&lead, &text) {
        eprintln!("kebbie: {lead} did not get the report: {error}");
    }
}

fn to_project_lead(state: &Path, me: &str, report: &Report, summary: &str) -> Option<(String, String)> {
    let project = crate::projects::member_of(state, me)?;
    let next = if report.next == "nothing" { String::new() } else { format!(" Next for the user: {}.", report.next) };
    Some((crate::projects::lead_address(&project), format!("{me} reported {}: {summary}.{next}", report.state)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_done_task_with_nothing_to_push_is_asked_to_close_only_for_what_it_leaves_the_user() {
        let report = |next: &str| Report { state: "ready".to_string(), next: next.to_string(), head: None, after: Vec::new() };
        assert_eq!(super::close_question("quiet-checks@kebbie", false, &report("nothing"), "the To check group"), None, "nothing asked: the landed pass closes it, and the user gets no question");
        assert_eq!(super::close_question("quiet-checks@kebbie", false, &report("Inget."), "x"), None);
        assert_eq!(super::close_question("research@kebbie", false, &report("läs fynden i noten"), "stay on the TUI").as_deref(), Some("research is done with nothing to push and leaves you this: läs fynden i noten. Close it once you have?"), "the question names what is left for the user, not what was built");
        assert_eq!(super::close_question("weekly@kebbie", true, &report("nothing"), "two stale branches").as_deref(), Some("weekly says it is done: two stale branches. Close it?"), "a routine's findings are for the user to read");
    }


    use super::*;

    #[test]
    fn a_projects_task_reports_to_its_project_lead_and_no_other_task_does() {
        let state = crate::sh::test_dir("report-project-lead");
        crate::projects::join(&state, "cart@api", "shop").unwrap();
        let ready = Report { state: "ready".to_string(), next: "push".to_string(), head: None, after: Vec::new() };
        assert_eq!(to_project_lead(&state, "cart@api", &ready, "checkout built"), Some(("shop.lead".to_string(), "cart@api reported ready: checkout built. Next for the user: push.".to_string())));
        let working = Report { next: "nothing".to_string(), state: "working".to_string(), ..ready.clone() };
        assert_eq!(to_project_lead(&state, "cart@api", &working, "building").map(|(_, text)| text).as_deref(), Some("cart@api reported working: building."));
        assert_eq!(to_project_lead(&state, "pay@api", &ready, "done"), None, "a task outside a project tells only the main lead");
    }

    #[test]
    fn the_phone_hears_a_task_is_ready_only_once_nothing_holds_its_push_and_once_per_head() {
        let shown = |ok: bool, stale: bool, running: bool, held: bool, looped: bool| crate::review::Shown { verdict: Some(crate::review::Verdict { ok, sha: "abc".to_string(), findings: usize::from(!ok), ..Default::default() }), stale, running, held, file: PathBuf::new(), looped: looped.then(crate::review::Looped::default), at: 0 };
        assert!(pushable(false, None, false), "never sent to review");
        assert!(pushable(false, Some(&shown(true, false, false, true, false)), false), "passed");
        assert!(!pushable(false, Some(&shown(true, false, true, true, false)), false), "the reviewer reads it again");
        assert!(!pushable(false, Some(&shown(false, true, false, true, false)), false), "its verdict read older code, so a review waits");
        assert!(!pushable(false, Some(&shown(false, false, false, true, false)), false), "the review asks for changes");
        assert!(pushable(false, Some(&shown(false, false, false, false, false)), false), "an advised review holds no push");
        assert!(pushable(false, Some(&shown(false, true, false, true, true)), false), "kebbie stopped sending it back; the user may push");
        assert!(!pushable(true, None, false), "its need for a review is still being assessed");
        assert!(!pushable(false, None, true), "an open obstacle holds it");
        let state = crate::sh::test_dir("report-ready-notice");
        assert!(first_for_head(&state, "billing@app", "abc") && !first_for_head(&state, "billing@app", "abc"), "the same head is announced once");
        assert!(first_for_head(&state, "billing@app", "def") && first_for_head(&state, "search@app", "def"), "a new head or another task is new");
        forget_card_in(&state, "billing@app", crate::project_landed::Leaving::Dropped);
        assert!(first_for_head(&state, "billing@app", "def"), "a task that ends forgets what it announced");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_phone_hears_ready_to_push_once_the_assessment_that_held_the_push_ends_without_a_review() {
        use crate::assessment::{Assessment, ask, forget_in, settle};
        use crate::config::ReviewAuto;
        use crate::tasks::test_support::{cleanup, task_with_a_commit};
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = peers::address("billing", &name_of(&dir));
        let head = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        messages::log_report(&address, &Report { state: "ready".to_string(), next: "push".to_string(), head: Some(head), after: Vec::new() }, "VAT is rounded per line").unwrap();
        let heard = || crate::hub::notices::SENT.with(|sent| sent.borrow_mut().drain(..).filter(|(about, _)| matches!(about, crate::hub::notices::About::Ready { .. })).count());
        let verdict = |needed: bool| Assessment { needed, reason: "touches money".to_string() };
        heard();
        for (assessment, notices) in [(Some(verdict(true)), 0), (Some(verdict(false)), 1), (None, 1)] {
            forget_in(&state, &address);
            crate::review::forget_in(&state, &address);
            let _ = fs::remove_file(ready_notice_file(&state, &address));
            assert!(ask(&state, &address, &slot.path, ReviewAuto::Require).unwrap());
            notice_ready(&slot.path, &state, &address, "VAT is rounded per line");
            assert_eq!(heard(), 0, "the push waits for the assessment, so nothing is ready to push");
            crate::assessment::started_in(&state, &address);
            settle(&state, &address, &slot.path, ReviewAuto::Require, assessment.as_ref());
            assert_eq!(heard(), notices, "{assessment:?}");
        }
        forget_in(&state, &address);
        crate::review::forget_in(&state, &address);
        forget_card_in(&state, &address, crate::project_landed::Leaving::Dropped);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_phone_hears_ready_to_push_only_for_a_task_the_user_pushes_never_one_kebbie_pushes_under_permission() {
        use crate::tasks::test_support::{cleanup, state_of, task_with_a_commit};
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let told = |head: &str| {
            crate::hub::notices::SENT.with(|sent| sent.borrow_mut().clear());
            let _ = fs::remove_file(ready_notice_file(&state, &address));
            notice_ready(&slot.path, &state, &address, head);
            crate::hub::notices::SENT.with(|sent| sent.borrow().iter().filter(|(about, _)| matches!(about, crate::hub::notices::About::Ready { .. })).count())
        };
        assert_eq!(told("no permission"), 1, "with no permission the task waits under Ready to push, so the phone says so");
        crate::permit::set_task_in(&state, &address, true).unwrap();
        assert_eq!(told("task permission"), 0, "the board shows it under Going out, so the phone must not say ready to push");
        crate::permit::set_task_in(&state, &address, false).unwrap();
        crate::permit::set_repo_in(&state, &name_of(&dir), true).unwrap();
        assert_eq!(told("repo permission"), 0, "a repo's permission makes kebbie push it too");
        let config = crate::config::repo_file(&dir);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "[task]\nrequire_accept = true\n").unwrap();
        assert_eq!(told("commits to accept"), 1, "with task.require_accept on, the user accepts its commits first, so it waits on them");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_ready_report_in_subtasks_never_sends_the_user_to_review_or_accept_them_unless_accepting_holds_the_push() {
        let said = |state: &str, next: &str| Report { state: state.to_string(), next: next.to_string(), head: None, after: Vec::new() };
        for next in ["review the 3 parts, then push", "Accept the subtasks, then push", "granska de tre delarna och pusha", "godkänn delarna"] {
            let refused = next_waits_on_no_accept(&said("ready", next), || true, || false).unwrap_err();
            assert!(refused.contains("task.require_accept is off") && refused.contains("--next \"push\""), "{next}: {refused}");
        }
        assert!(next_waits_on_no_accept(&said("ready", "push"), || true, || false).is_ok());
        assert!(next_waits_on_no_accept(&said("ready", "accept the 3 subtasks, then push"), || true, || true).is_ok(), "with task.require_accept the push does wait on the accept");
        assert!(next_waits_on_no_accept(&said("ready", "review the change, then push"), || false, || false).is_ok(), "a task without subtasks is not judged here");
        assert!(next_waits_on_no_accept(&said("needs-you", "review the split, then push"), || true, || false).is_ok(), "only a ready report goes under Ready to push");
        let source = include_str!("report.rs");
        let wired = &source[source.find("\npub fn report(").unwrap()..];
        assert!(wired[..wired.find("\n}\n").unwrap()].contains(concat!("next_waits_on_no_accept(&report,", " ")), "every report goes through the check");
    }

    #[test]
    fn a_ready_notice_counts_subtasks_to_accept_only_while_accepting_holds_the_push() {
        use crate::tasks::test_support::{cleanup, state_of, task_with_a_commit};
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::tasks::subtasks_list_at(&state, &slot.path, &upstream, &address, &["Charge it", "Document it"]).unwrap();
        crate::tasks::subtasks_done_at(&state, &slot.path, &upstream, &address).unwrap();
        let counted = || match ready_notice(&slot.path, &state, &address, "Charges it", None) {
            Some(crate::hub::notices::About::Ready { to_accept, .. }) => to_accept,
            other => panic!("{other:?}"),
        };
        assert_eq!(counted(), None, "without task.require_accept the push takes every committed subtask, so the phone counts commits, never subtasks waiting on the user");
        let config = crate::config::repo_file(&dir);
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "[task]\nrequire_accept = true\n").unwrap();
        assert_eq!(counted(), Some(1), "with task.require_accept the ready subtask waits on the user's accept");
        fs::remove_file(config).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn commits_left_to_push_that_git_cannot_count_are_an_error_never_none_left() {
        let dir = crate::sh::test_dir("report-ahead");
        assert!(ahead_of(&dir).is_err(), "a check after the push would read as held and the task close with commits unpushed");
        assert!(include_str!("report.rs").contains(concat!("let ahead = ahead_of(cwd)", ".map_err(")), "the check's outcome reads the count, or refuses");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_report_needs_a_known_state_a_next_step_and_a_summary() {
        let (report, summary) = parse(Some("needs-you"), Some(" answer:  which queue? "), false, "plan  written,\nwaiting").unwrap();
        assert_eq!(report, Report { state: "needs-you".to_string(), next: "answer: which queue?".to_string(), head: None, after: Vec::new() });
        assert_eq!(summary, "plan written, waiting");
        assert!(parse(None, Some("nothing"), false, "x").is_err());
        assert!(parse(Some("done"), Some("nothing"), false, "x").is_err());
        assert!(parse(Some("ready"), None, false, "x").is_err());
        assert!(parse(Some("ready"), Some("  "), false, "x").is_err());
        assert!(parse(Some("ready"), Some("push and close"), false, " ").is_err());
    }

    #[test]
    fn a_question_in_a_needs_you_report_is_refused_unless_kebbie_ask_put_it_on_the_board() {
        let report = |state: &str, next: &str| Report { state: state.to_string(), next: next.to_string(), head: None, after: Vec::new() };
        for next in ["say whether to continue on the old API-based screens or leave this worktree as it is", "Which queue should refunds use?", "answer: which queue?", "decide between the two layouts", "Säg till att jag ska flytta taggen", "Svara Ja på frågan om att flytta taggen", "Svara Ja så verifierar jag imagen", "Bekräfta att diskgränsen ska sättas", "Välj mellan layout A och B", "confirm that the tag moves", "answer yes to move the tag", "reply with the queue name", "answer the question about the tag"] {
            let error = question_goes_through_ask(&report("needs-you", next), || false).unwrap_err();
            assert!(error.contains("kebbie ask --option"), "{next}: {error}");
        }
        assert_eq!(question_goes_through_ask(&report("needs-you", "answer: which queue?"), || true), Ok(()), "the ask's own question is open on the board");
        for act in ["review the split, then push and close", "answer Claude's prompt in its Space", "pick up the phone and approve the login", "decided: nothing left, close it", "chooser", "svara på Claudes prompt i dess Space", "godkänn inloggningen i telefonen", "granska uppdelningen och tryck Push", "confirmed: push it", "confirm the login on your phone", "bekräfta inloggningen i BankID", "reply to the email from the bank", "välj Approve i appen", "the efterfrågan report is ready to read"] {
            assert_eq!(question_goes_through_ask(&report("needs-you", act), || false), Ok(()), "an act of the user's is what needs-you is for: {act}");
        }
        let source = include_str!("report.rs");
        assert!(source.contains(concat!("question_goes_through_ask(&report, || crate::questions::open_now(&messages::load()).iter().any(|question| question.from == me || crate::questions::kebbies_about(question, &me)))", "?;")), "kebbie report refuses through it, and a question kebbie asked about the task counts as open");
        assert!(source.contains(concat!("if crate::routines::routine_of(&me).is_none() {\n", "        question_goes_through_ask(")), "a routine's findings wait on the user with their card");
        assert_eq!(question_goes_through_ask(&report("ready", "push and close"), || false), Ok(()));
        assert_eq!(question_goes_through_ask(&report("blocked", "nothing"), || panic!("only a question looks for an ask")), Ok(()));
    }

    #[test]
    fn a_ready_report_waits_while_the_tasks_own_question_is_open_on_the_board_or_holds_its_push_off_it() {
        use crate::questions::Waiting;
        let report = |state: &str| Report { state: state.to_string(), next: "push".to_string(), head: None, after: Vec::new() };
        let refused = ready_waits_on_question(&report("ready"), || Some(Waiting::OnBoard("Approve the plan".to_string()))).unwrap_err();
        assert!(refused.contains("\"Approve the plan\" still waits for the user's answer") && refused.contains("wait for the answer"), "{refused}");
        let off = ready_waits_on_question(&report("ready"), || Some(Waiting::OffBoard { title: "Is this the sheet?".to_string(), ask: "kebbie ask --mock https://claude.ai/artifact/abc".to_string() })).unwrap_err();
        assert!(off.contains("\"Is this the sheet?\" left the board before the user answered it") && off.contains("still holds your push") && off.contains("Ask it again with kebbie ask --mock https://claude.ai/artifact/abc"), "{off}");
        assert_eq!(ready_waits_on_question(&report("ready"), || None), Ok(()));
        assert_eq!(ready_waits_on_question(&report("blocked"), || panic!("only a ready report looks")), Ok(()));
        let source = include_str!("report.rs");
        assert!(source.contains(concat!("ready_waits_on_question(&report, || crate::questions::waiting_on(&messages::load(), &me).filter(|_| !resolves_conflict(&me))", ")?;")), "kebbie report refuses through it; the user's own push asking the task to resolve its conflict lets it through");
    }

    #[test]
    fn a_blocked_report_that_names_no_task_tells_the_lead_once_per_blocked_stretch() {
        let state = crate::sh::test_dir("report-blocked-unnamed");
        let me = "billing@web";
        let report = |state: &str, after: &[&str]| Report { state: state.to_string(), next: "nothing".to_string(), head: None, after: after.iter().map(|after| after.to_string()).collect() };
        let mut heard = Vec::new();
        let said = blocked_on_nothing_named(&state, me, &report("blocked", &[]), Some(&report("working", &[])), false, "waits on the hub deploy", &crate::builds::Queue::default(), &mut |text| { heard.push(text.to_string()); Ok(()) });
        assert!(said.contains("report blocked again with --after <task[@repo]>"), "{said}");
        assert!(heard.len() == 1 && heard[0].contains("billing@web reported blocked naming no task it waits for: waits on the hub deploy") && heard[0].contains("kebbie wait billing --on <task[@repo]>"), "{heard:?}");
        blocked_on_nothing_named(&state, me, &report("blocked", &[]), Some(&report("blocked", &[])), false, "still waits", &crate::builds::Queue::default(), &mut |text| { heard.push(text.to_string()); Ok(()) });
        assert_eq!(heard.len(), 1, "the lead hears once per blocked stretch");
        assert!(blocked_on_nothing_named(&state, me, &report("blocked", &["deploy@gitops"]), None, false, "waits on the deploy", &crate::builds::Queue::default(), &mut |text| { heard.push(text.to_string()); Ok(()) }).is_empty() && heard.len() == 1, "a report that names its task records a wait instead");
        blocked_on_nothing_named(&state, me, &report("blocked", &[]), Some(&report("working", &[])), true, "waits for the build machine", &crate::builds::Queue::default(), &mut |text| { heard.push(text.to_string()); Ok(()) });
        assert_eq!(heard.len(), 1, "the lead it just spoke with knows already");
        crate::tasks::waiting_save_for_test(&state, me, "deploy@gitops");
        let in_line = crate::builds::Queue { line: vec!["queued@web".to_string()], ..crate::builds::Queue::default() };
        assert!(blocked_on_nothing_named(&state, "queued@web", &report("blocked", &[]), None, false, "waits for a build slot", &in_line, &mut |text| { heard.push(text.to_string()); Ok(()) }).is_empty() && heard.len() == 1, "kebbie hands out the build slot it waits for");
        assert!(blocked_on_nothing_named(&state, me, &report("blocked", &[]), None, false, "waits", &crate::builds::Queue::default(), &mut |text| { heard.push(text.to_string()); Ok(()) }).is_empty() && heard.len() == 1, "a wait recorded already says what it waits on");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_ready_report_names_the_tasks_to_push_before_it_and_keeps_them_in_the_log() {
        assert_eq!(push_after("ready", "payload-v2@web", &["payload-v2@api", "rounding"]), Ok(vec!["payload-v2@api".to_string(), "rounding@web".to_string()]), "a bare name is a task in its own repo");
        assert_eq!(push_after("blocked", "payload-v2@web", &["payload-v2@api"]), Ok(vec!["payload-v2@api".to_string()]), "a blocked report names what it waits for, so only that landing tells it to go on");
        assert!(push_after("working", "payload-v2@web", &["payload-v2@api"]).unwrap_err().contains("--after goes with --state ready"));
        assert!(push_after("ready", "payload-v2@web", &["payload-v2"]).unwrap_err().contains("not this one"));
        assert!(push_after("ready", "payload-v2@web", &["a b@api"]).unwrap_err().contains("--after takes a task"));
        assert_eq!(push_after("ready", "payload-v2@web", &[]), Ok(Vec::new()));
        let logged = r#"{"id":"r1","at":10,"from":"payload-v2@web","to":"lead","text":"done","state":"logged","report":{"state":"ready","next":"push","head":null,"after":["payload-v2@api"]}}"#;
        assert_eq!(messages::fold(logged)[0].report.as_ref().map(|report| report.after.clone()), Some(vec!["payload-v2@api".to_string()]));
    }

    #[test]
    fn a_card_goes_with_a_ready_report_and_a_routines_findings_only() {
        assert!(parse(Some("ready"), Some("push and close"), true, "refunds done").is_ok());
        let error = parse(Some("working"), Some("nothing"), true, "x").err().unwrap();
        assert!(error.contains("--card goes with --state ready"), "{error}");
        assert_eq!(card_goes_with("ready", true, false), Ok(()));
        assert!(card_goes_with("needs-you", true, false).unwrap_err().contains("--card goes with --state ready (or needs-you in a routine's task)"));
        assert_eq!(card_goes_with("needs-you", true, true), Ok(()), "a routine's findings wait on the user with their card");
        assert!(card_goes_with("blocked", true, true).is_err());
        assert_eq!(card_goes_with("needs-you", false, false), Ok(()));
    }

    #[test]
    fn a_card_is_kept_with_the_sha_it_was_written_at_and_gone_once_forgotten() {
        let dir = std::env::temp_dir().join(format!("kebbie-cards-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let worktree = dir.join("wt1.app");
        fs::create_dir_all(&worktree).unwrap();
        git(&worktree, &["init", "--quiet"]).unwrap();
        git(&worktree, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--allow-empty", "-m", "first"]).unwrap();
        let head = git(&worktree, &["rev-parse", "HEAD"]).unwrap();
        let state = dir.join("state");
        let source = worktree.join("card.md");
        fs::write(&source, "  ").unwrap();
        assert!(read_card(&source).unwrap_err().contains("is empty"));
        fs::write(&source, "x".repeat(CARD_LIMIT + 1)).unwrap();
        assert!(read_card(&source).unwrap_err().contains("over 4000"));
        fs::write(&source, "\nRefunds show on the billing page.\n\nLook: /billing\n![the refund row](/tmp/refund.png)\n").unwrap();
        let text = read_card(&source).unwrap();
        assert!(card_in(&state, "billing@app").is_none());
        take_card(&worktree, &source, &state, "billing@app", &text, false, None).unwrap();
        assert!(!source.exists(), "a card left in the worktree is an uncommitted file that stops the push");
        fs::create_dir_all(worktree.join("src")).unwrap();
        fs::write(&source, &text).unwrap();
        take_card(&worktree.join("src"), &source, &state, "billing@app", &text, false, None).unwrap();
        assert!(!source.exists(), "taken from anywhere in the worktree, whatever folder the report ran in");
        let outside = dir.join("card.md");
        fs::write(&outside, &text).unwrap();
        take_card(&worktree, &outside, &state, "billing@app", &text, false, None).unwrap();
        assert!(outside.exists(), "a file outside the worktree is the task's own business");
        assert_eq!(git(&worktree, &["status", "--porcelain"]).unwrap(), "");
        let card = card_in(&state, "billing@app").unwrap();
        assert_eq!(card.sha, head);
        assert_eq!(card.text, "Refunds show on the billing page.\n\nLook: /billing\n![the refund row](/tmp/refund.png)");
        assert!(card_in(&state, "billing@web").is_none());
        forget_card_in(&state, "billing@app", crate::project_landed::Leaving::Dropped);
        assert!(card_in(&state, "billing@app").is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_card_taken_in_keeps_a_copy_of_each_image_it_names_until_the_card_is_dropped() {
        let dir = crate::sh::test_dir("card-taken-images");
        let (worktree, scratch, state) = (dir.join("wt1.app"), dir.join("kebbie-1000/scratchpad"), dir.join("state"));
        fs::create_dir_all(&worktree).unwrap();
        fs::create_dir_all(&scratch).unwrap();
        git(&worktree, &["init", "--quiet"]).unwrap();
        git(&worktree, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--allow-empty", "-m", "first"]).unwrap();
        fs::write(scratch.join("booted.png"), "png").unwrap();
        let source = worktree.join("card.md");
        fs::write(&source, format!("The simulator boots on the worker.\n![booted]({})\n![lost](/nowhere/lost.png)", scratch.join("booted.png").display())).unwrap();
        let said = take_card(&worktree, &source, &state, "ios-sim@app", &read_card(&source).unwrap(), false, None).unwrap();
        assert!(said.contains("kebbie found no file at /nowhere/lost.png, so the card shows only the path"), "{said}");
        fs::remove_dir_all(&scratch).unwrap();
        let copy = state.canonicalize().unwrap().join("cards/ios-sim@app/booted.png");
        assert_eq!(card_in(&state, "ios-sim@app").unwrap().text, format!("The simulator boots on the worker.\n![booted]({})\n![lost](/nowhere/lost.png)", copy.display()));
        assert_eq!(fs::read_to_string(&copy).unwrap(), "png", "the image outlives the scratchpad it was made in");
        forget_card_in(&state, "ios-sim@app", crate::project_landed::Leaving::Dropped);
        assert!(!copy.exists(), "dropping the card drops its copies");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_check_after_the_push_goes_with_a_ready_report_and_is_kept_until_the_task_ends() {
        assert_eq!(check_goes_with("ready", Some("  the old key\n gets 401 ")), Ok(Some("the old key gets 401".to_string())));
        assert_eq!(check_goes_with("needs-you", None), Ok(None));
        assert!(check_goes_with("needs-you", Some("the old key gets 401")).unwrap_err().contains("--after-push goes with --state ready"));
        assert!(check_goes_with("ready", Some(" ")).unwrap_err().contains("needs what you verify"));
        assert_eq!(check_goes_with("ready", Some(&"step ".repeat(CHECK_LIMIT))), Ok(Some("step ".repeat(CHECK_LIMIT).trim_end().to_string())), "a long check is kept whole for the task that runs it");
        let state = crate::sh::test_dir("report-check");
        assert_eq!(check_in(&state, "billing@app"), None);
        save_check(&state, "billing@app", "the old key gets 401").unwrap();
        assert_eq!(check_in(&state, "billing@app").as_deref(), Some("the old key gets 401"));
        assert_eq!(check_in(&state, "billing@web"), None);
        forget_check_in(&state, "billing@app");
        assert_eq!(check_in(&state, "billing@app"), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_check_reported_held_before_any_command_ran_since_it_was_asked_is_refused() {
        use crate::ci::{Check, Pushed, State, Watch};
        let state = crate::sh::test_dir("report-unrun-check");
        let me = format!("unrun-{}@app", std::process::id());
        let check = Check { what: "the old key gets 401".to_string(), asked: Some(10), passed: false, build: None, user: false };
        let watch = Watch { address: me.clone(), repo: PathBuf::from("/src/app"), slug: String::new(), sha: "abcdef0".to_string(), started_at: 0, checked_at: None, close: true, runs: Vec::new(), state: State::Running, error: None, erring_since: None, following: None, pushed: Pushed { check: Some(check), ..Pushed::default() } };
        let ready = Report { state: "ready".to_string(), next: "nothing".to_string(), head: None, after: Vec::new() };
        let passed = || crate::ci::load(&state, &me).and_then(|watch| watch.pushed.check).map(|check| check.passed);
        crate::ci::save(&state, &watch).unwrap();
        crate::evidence::note_seen(&state, &me, "cargo build", None, 5);
        let refused = check_reported(&state, &state, &me, &watch, &ready, "the old key gets 401", 0, None).unwrap_err();
        assert!(refused.contains("no command since it asked you to run your check") && refused.contains("the old key gets 401"), "{refused}");
        assert_eq!(passed(), Some(false), "the task stays open");
        for (at, command) in [(11, "kebbie report --state ready --next nothing \"held; 401\""), (12, "'/opt/kebbie/kebbie' tell lead \"checked\" && echo done"), (13, "cd /src/wt1.app")] {
            crate::evidence::note_seen(&state, &me, command, None, at);
            assert!(check_reported(&state, &state, &me, &watch, &ready, "held", 0, None).is_err(), "{command} checks nothing");
        }
        crate::evidence::note_seen(&state, &me, "cd /src/wt1.app; K=/opt/kebbie/kebbie; $K report --state ready --next nothing \"held\"", None, 14);
        assert!(check_reported(&state, &state, &me, &watch, &ready, "held", 0, None).is_err(), "the refused report's own hook firing is not the check, however the report is spelled");
        crate::evidence::note_seen(&state, &me, "cd /src/wt1.app; K=/opt/kebbie/kebbie; $K report --state ready --next nothing \"held\"", None, 15);
        crate::evidence::note_seen(&state, &me, "curl -s -o /dev/null -w '%{http_code}' https://api.example/old-key | tail -1", None, 16);
        assert!(check_reported(&state, &state, &me, &watch, &ready, "curl gave 401", 0, None).unwrap().unwrap().contains("held"));
        assert_eq!(passed(), Some(true));
        let hookless = crate::evidence::Seen::default();
        assert!(crate::evidence::ran_since(&hookless, Some(10)), "a task whose hook never ran, a Codex one, is taken at its word");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn while_the_check_runs_a_report_is_its_outcome() {
        use crate::ci::{Check, Pushed, State, Watch};
        use crate::phase::Phase;
        let state = crate::sh::test_dir("report-checked");
        let me = format!("checked-{}@app", std::process::id());
        let check = Check { what: "the old key gets 401".to_string(), asked: Some(10), passed: false, build: None, user: false };
        let watch = Watch { address: me.clone(), repo: PathBuf::from("/src/app"), slug: String::new(), sha: "abcdef0".to_string(), started_at: 0, checked_at: None, close: true, runs: Vec::new(), state: State::Running, error: None, erring_since: None, following: None, pushed: Pushed { check: Some(check.clone()), ..Pushed::default() } };
        let report = |state: &str, next: &str| Report { state: state.to_string(), next: next.to_string(), head: Some("abc".to_string()), after: Vec::new() };
        let begin = || {
            crate::ci::save(&state, &watch).unwrap();
            crate::phase::record(&state, &me, "ci", &crate::phase::Event::PushOut { sha: "abcdef0" });
        };
        let phase = || crate::phase::load(&state, &me).map(|record| record.phase);
        begin();
        assert!(check_reported(&state, &state, &me, &watch, &report("working", "nothing"), "calling the API", 0, None).unwrap().is_some());
        assert_eq!(crate::ci::load(&state, &me).and_then(|watch| watch.checking().cloned()), Some(check.clone()), "a turn under way keeps it checking");
        assert_eq!(check_reported(&state, &state, &me, &watch, &report("blocked", "nothing"), "waits for the deploy", 0, None).unwrap().map(|said| said.contains("waits for the check's outcome")), Some(true));
        assert_eq!(phase(), Some(Phase::CiRunning { sha: "abcdef0".to_string() }), "and under CI running");
        assert!(check_reported(&state, &state, &me, &watch, &report("ready", "nothing"), "401 for the old key", 0, None).unwrap().unwrap().contains("held"));
        assert_eq!(crate::ci::load(&state, &me).and_then(|watch| watch.pushed.check).map(|check| check.passed), Some(true), "the keeper closes it on its next round");
        begin();
        assert_eq!(check_reported(&state, &state, &me, &watch, &report("needs-you", "the old key still gets 200"), "200 for the old key", 0, None).unwrap(), None);
        assert!(crate::ci::load(&state, &me).is_none(), "a check that failed is no longer CI running");
        let told = messages::load().into_iter().filter(|message| message.to == crate::status::LEAD_LABEL && message.text.contains(&format!("The check {me} ran after its push did not hold"))).count();
        assert_eq!(told, 1);
        begin();
        assert_eq!(check_reported(&state, &state, &me, &watch, &report("ready", "nothing"), "fixed the key rotation", 1, None).unwrap(), None, "a fix to push is a ready report as any other");
        assert!(crate::ci::load(&state, &me).is_none());
        assert_eq!(phase(), Some(Phase::Ready { head: Some("abc".to_string()) }));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_leads_word_to_a_task_that_reported_blocked_puts_it_back_to_work() {
        let state = crate::sh::test_dir("report-lead-resumes");
        let blocked = || crate::phase::record(&state, "billing@app", "report", &crate::phase::Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        let phase = || crate::phase::load(&state, "billing@app").map(|record| record.phase);
        blocked();
        record_turn(&state, "billing@app", Some(&crate::messages::delivered("kebbie", "kebbie was updated")), 10);
        record_turn(&state, "billing@app", Some(&crate::messages::delivered("billing@api", "the field is in")), 11);
        assert_eq!(phase(), Some(crate::phase::Phase::Idle), "kebbie's notice or another task's word leaves it waiting");
        record_turn(&state, "billing@app", Some(&crate::messages::delivered(crate::status::LEAD_LABEL, "split it per repo")), 12);
        assert_eq!(phase(), Some(crate::phase::Phase::Working));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_staged_check_that_did_not_hold_leaves_the_stage_out_with_its_check_open() {
        use crate::ci::{Check, Pushed, State, Watch};
        use kebbie_hub_protocol::StageState;
        let state = crate::sh::test_dir("report-check-open");
        let me = format!("staged-{}@app", std::process::id());
        crate::tasks::rollout::checking_after_push(&state, &me).unwrap();
        let check = Check { what: "no query reads users.mail".to_string(), asked: Some(10), passed: false, build: None, user: false };
        let watch = Watch { address: me.clone(), repo: PathBuf::from("/src/app"), slug: String::new(), sha: "abcdef0".to_string(), started_at: 0, checked_at: None, close: true, runs: Vec::new(), state: State::Running, error: None, erring_since: None, following: None, pushed: Pushed { check: Some(check), stages: vec!["migrate".to_string()], ..Pushed::default() } };
        crate::ci::save(&state, &watch).unwrap();
        let report = Report { state: "needs-you".to_string(), next: "a report still reads users.mail".to_string(), head: None, after: Vec::new() };
        assert_eq!(check_reported(&state, &state, &me, &watch, &report, "users.mail still read", 0, None).unwrap(), None);
        let stages = crate::tasks::rollout::stages_in(&state, &me);
        assert_eq!((stages[0].state, stages[0].note.as_deref(), stages[1].state), (StageState::Waiting, Some("the check did not hold: a report still reads users.mail"), StageState::Locked), "pushed, green and deployed: only the check is open, and the next stage waits for it");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn only_a_ready_report_settles_an_open_check_and_the_others_keep_what_failed() {
        use kebbie_hub_protocol::StageState;
        let state = crate::sh::test_dir("report-keep-open");
        let me = format!("keep-{}@app", std::process::id());
        crate::tasks::rollout::checking_after_push(&state, &me).unwrap();
        let what = "the check did not hold: a report still reads users.mail";
        crate::tasks::rollout::check_open(&state, &me, &["migrate".to_string()], what);
        for reported in ["working", "blocked", "needs-you"] {
            settle_open_check(&state, &state, &me, reported);
            let stages = crate::tasks::rollout::stages_in(&state, &me);
            assert_eq!((stages[0].state, stages[0].note.as_deref(), stages[1].state), (StageState::Waiting, Some(what), StageState::Locked), "{reported} keeps what failed on the board");
        }
        crate::evidence::note_seen(&state, &me, "cargo build", None, 5);
        crate::evidence::hold_for_check(&state, &me, Some(10));
        crate::evidence::note_seen(&state, &me, "K=/opt/kebbie/kebbie; $K report --state needs-you --next \"x\" \"users.mail\"", None, 10);
        let said = settle_open_check_with(&state, &me, "ready", || Some(Vec::new()));
        assert!(said.contains("The stage's check stays open: kebbie saw you run no command since it did not hold"), "{said}");
        assert_eq!(crate::tasks::rollout::stages_in(&state, &me)[0].state, StageState::Waiting, "a ready report with no command run since the check did not hold meets nothing");
        crate::evidence::note_seen(&state, &me, "K=/opt/kebbie/kebbie; $K report --state ready \"held\"", None, 11);
        assert!(!settle_open_check_with(&state, &me, "ready", || Some(Vec::new())).is_empty(), "the refused report's own hook firing is not the check");
        crate::evidence::note_seen(&state, &me, "K=/opt/kebbie/kebbie; $K report --state ready \"held\"", None, 12);
        crate::evidence::note_seen(&state, &me, "psql -c 'select count(*) from reports where mail is not null'", None, 13);
        assert_eq!(settle_open_check_with(&state, &me, "ready", || Some(Vec::new())), "");
        assert_eq!(crate::tasks::rollout::stages_in(&state, &me)[0].state, StageState::Met, "run since, the check held");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_stop_is_sent_back_once_when_the_turn_has_no_report() {
        assert!(should_block(false, Some(100), None));
        assert!(should_block(false, Some(100), Some(90)));
        assert!(should_block(false, None, None));
        assert!(!should_block(false, Some(100), Some(100)));
        assert!(!should_block(false, Some(100), Some(120)));
        assert!(!should_block(false, None, Some(5)));
        assert!(!should_block(true, Some(100), None));
    }

    #[test]
    fn herdr_shows_the_next_step_and_the_state() {
        let report = |state: &str, next: &str| Report { state: state.to_string(), next: next.to_string(), head: None, after: Vec::new() };
        assert_eq!(metadata_args(&report("needs-you", "answer: which queue?"), crate::agent::Agent::Codex)[..4], ["--source", "kebbie", "--agent", "codex"], "herdr shows it on the pane of the agent that reported");
        assert_eq!(metadata_args(&report("needs-you", "answer: which queue?"), crate::agent::Agent::Claude)[4..], [
            "--token", "next=answer: which queue?", "--state-label", "idle=needs you", "--state-label", "done=needs you",
        ]);
        assert_eq!(metadata_args(&report("working", "nothing"), crate::agent::Agent::Claude)[4..], ["--clear-token", "next", "--clear-state-labels"]);
    }

    #[test]
    fn the_stop_hook_asks_only_the_tasks_own_session_for_a_report() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("reused");
        let address = peers::address("reused", &crate::repo::name_of(&dir));
        let record = crate::lead::state_location().unwrap().join("sessions").join(&address);
        let stop = |session: &str| hook(&serde_json::json!({ "hook_event_name": "Stop", "cwd": slot.path.to_string_lossy(), "session_id": session, "stop_hook_active": false }).to_string());
        assert_eq!(stop("closed-tasks"), "", "a closed task's session resumed in the reused worktree is not this task, which has no conversation of its own");
        crate::state::write(&record, r#"{"agent":"claude","session":"own","profile":"task"}"#).unwrap();
        assert_eq!(stop("closed-tasks"), "", "nor once the task has one");
        assert!(stop("own").contains("report"), "the task's own session is asked for its report");
        let _ = fs::remove_file(record);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_hook_is_quiet_outside_a_task() {
        assert_eq!(hook(r#"{"hook_event_name":"Stop","cwd":"/","stop_hook_active":false}"#), "");
        assert_eq!(hook("not json"), "");
    }

    #[test]
    fn a_ready_report_over_a_red_run_names_its_cause_and_one_over_a_green_run_names_none() {
        let run = |result: crate::evidence::Outcome| crate::evidence::Run { command: "cargo test".to_string(), runner: "cargo test".to_string(), result, why: String::new(), exit: None, duration_ms: None, summary: String::new(), sha: "abcdef0".to_string(), dirty: false, code: String::new(), at: 1, background: String::new(), transcript: String::new(), says: None, worktree: String::new(), read_to: 0, sandboxed: true, in_line: 1, line: 1, lint: false };
        let red = [run(crate::evidence::Outcome::Passed), run(crate::evidence::Outcome::Failed)];
        let refused = red_gate(&red, None).unwrap_err();
        assert!(refused.contains("`cargo test` failed at abcdef0") && refused.contains("kebbie obstacle") && refused.contains("--red-cause"), "{refused}");
        assert_eq!(red_gate(&red, Some("  tests/vat.rs:12 fails on main\n too ")), Ok(Some("tests/vat.rs:12 fails on main too".to_string())));
        assert!(red_gate(&red, Some(" ")).unwrap_err().contains("needs the cause found"));
        let green = [run(crate::evidence::Outcome::Failed), run(crate::evidence::Outcome::Passed)];
        assert_eq!(red_gate(&green, None), Ok(None), "only the latest run counts");
        assert!(red_gate(&green, Some("x")).unwrap_err().contains("it is not red"));
        assert_eq!(red_gate(&[], None), Ok(None));
        assert_eq!(red_gate(&[run(crate::evidence::Outcome::Unknown)], None), Ok(None), "a result kebbie could not read is not red");
        let line = [crate::evidence::Run { in_line: 2, ..run(crate::evidence::Outcome::Failed) }, crate::evidence::Run { in_line: 2, ..run(crate::evidence::Outcome::Passed) }];
        assert!(red_gate(&line, None).is_err(), "a green run later in the same line leaves the red one the latest");
    }

    #[test]
    fn a_ready_report_reads_a_background_test_that_just_ended_red() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = state_dir().unwrap();
        let address = peers::address("billing", &crate::repo::name_of(&dir));
        crate::repo::git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "Add refunds\n\nThe billing page lists refunds now."]).unwrap();
        let head = crate::repo::git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        let scratch = crate::sh::test_dir("report-background");
        let (output, transcript) = (scratch.join("bg1.output"), scratch.join("session.jsonl"));
        std::fs::write(&output, "test result: FAILED. 1 passed; 1 failed; 0 ignored\n").unwrap();
        let content = format!("<task-notification>\n<task-id>bg1</task-id>\n<output-file>{}</output-file>\n<status>failed</status>\n<summary>Background command \"cargo test\" failed (exit code 101)</summary>\n</task-notification>", output.display());
        std::fs::write(&transcript, format!("{}\n", serde_json::json!({ "type": "queue-operation", "operation": "enqueue", "content": content }))).unwrap();
        let run = crate::evidence::Run { command: "cargo test".to_string(), runner: "cargo test".to_string(), why: "still running in the background".to_string(), background: "bg1".to_string(), transcript: transcript.to_string_lossy().into_owned(), sha: head.clone(), code: head, ..crate::evidence::Run::default() };
        crate::evidence::save(&state, &address, &run).unwrap();
        let refused = report(&slot.path, Some("ready"), Some("push and close"), None, &[], None, None, None, None, "refunds done").unwrap_err();
        assert!(refused.contains("Your latest test run is red: `cargo test` failed"), "the run that ended red holds the report: {refused}");
        let _ = std::fs::remove_file(crate::evidence::file(&state, &address));
        let _ = std::fs::remove_dir_all(scratch);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_card_is_told_once_of_each_answer_and_obstacle_decision_it_leaves_out_and_never_of_a_plan_or_a_method_call() {
        use crate::card::{By, Decision, Source};
        let left = |text: &str, by: By, source: Source, at: u64| Decision { text: text.to_string(), by, source: Some(source), at: Some(at), replaced_by: None, obstacle: None };
        let left_out = [left("Which queue? → Solid Queue", By::You, Source::Question, 20), left("Build refunds? → Approve", By::You, Source::Plan, 30), left("Split the module? → one module", By::Lead, Source::Method, 40)];
        assert_eq!(unnamed_answers(&left_out, None), ["Which queue? → Solid Queue"]);
        let obstacle = Decision { obstacle: Some("o2".to_string()), ..left("the driver pins an old TLS: upgrade it, proven on staging", By::Lead, Source::Obstacle, 45) };
        assert_eq!(unnamed_answers(&[obstacle], None), ["obstacle o2, decided by the lead: the driver pins an old TLS: upgrade it, proven on staging"], "a card that leaves out the lead's call on an obstacle is told who took it and which obstacle");
        let parsed = crate::card::parse("**Refunds.**\n\nBuilt:\n- x\n").unwrap();
        let reported = crate::card::next_version(&parsed, Vec::new(), left_out.to_vec(), None, 50);
        assert!(unnamed_answers(&left_out, Some(&reported)).is_empty(), "named at the last report, not again");
    }
}

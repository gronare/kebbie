use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::messages;
use crate::sh::Result;

// What the user verifies once the task's change is out, named with its ready report; asked is kebbie's question once the task would close, landed the commits the push named for its done record, fixing when the user saw it fail while no push of the fix is out yet, why what an agent that tried it said only the user can see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    pub what: String,
    pub asked: Option<String>,
    pub landed: Option<String>,
    pub fixing: Option<u64>,
    pub why: Option<String>,
    pub repo: Option<PathBuf>,
    pub ran: Vec<Ran>,
    pub why_by_kebbie: bool,
}

// A command the task ran while it tried the check, and how it ended; exit is none for one left in the background.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ran {
    pub command: String,
    pub exit: Option<i64>,
}

pub const RAN_KEPT: usize = 5;
pub const RAN_CHARS: usize = 200;

pub const FLAG: &str = "--verify-after-push";

pub const WHY_LIMIT: usize = 300;

// The user reads the check and its reason cold on the board and the phone, so neither may carry the task's trail: the task rewrites it in their words.
pub fn plain(part: &str, text: &str) -> Result<()> {
    let found = crate::plan_brief::technical(text);
    if found.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Not asked: the {part} the user reads names {}. Write it in {} as one or two plain sentences on what they do, where, and what they should see, by the skill `kebbie:write-question`; the commits, files and commands you ran stay in your report to the lead.",
        found.join(", "),
        crate::item_template::content_language()
    ))
}

// A reason kept from before kebbie refused technical ones is left off what the user reads.
pub fn shown_why(held: &Held) -> Option<&str> {
    held.why.as_deref().filter(|why| !held.why_by_kebbie && plain("reason", why).is_ok())
}

fn file(state: &Path, address: &str) -> PathBuf {
    state.join("verify-after-push").join(format!("{address}.json"))
}

pub fn goes_with(state: &str, verify: Option<&str>, usage: &str, limit: usize) -> Result<Option<String>> {
    let Some(verify) = verify else { return Ok(None) };
    if state != "ready" {
        return Err(format!("{FLAG} goes with --state ready: it names what the user verifies once the push is out. {usage}"));
    }
    let verify = verify.split_whitespace().collect::<Vec<_>>().join(" ");
    if verify.is_empty() {
        return Err(format!("{FLAG} needs what the user verifies once the push is out, and where: {usage}"));
    }
    if verify.chars().count() > limit {
        return Err(format!("{FLAG} is over {limit} characters; the user reads it as one question, so name what to check and where, not its steps"));
    }
    crate::verify_weigh::refuse_task_page(&verify)?;
    plain("check", &verify)?;
    Ok(Some(verify))
}

pub fn load(state: &Path, address: &str) -> Option<Held> {
    let value: Value = serde_json::from_str(&fs::read_to_string(file(state, address)).ok()?).ok()?;
    let ran = value["ran"].as_array().into_iter().flatten().filter_map(|ran| Some(Ran { command: ran["command"].as_str()?.to_string(), exit: ran["exit"].as_i64() })).collect();
    Some(Held { what: value["what"].as_str()?.to_string(), asked: value["asked"].as_str().map(str::to_string), landed: value["landed"].as_str().map(str::to_string), fixing: value["fixing"].as_u64(), why: value["why"].as_str().map(str::to_string), repo: value["repo"].as_str().map(PathBuf::from), ran, why_by_kebbie: value["why_by_kebbie"].as_bool().unwrap_or_default() })
}

// Held across each read, change and write of the file, which the report, the push or CI watch and the user's answer each rewrite from their own process.
fn locked(state: &Path, address: &str) -> Result<crate::state::Locked> {
    crate::state::Locked::wait(&file(state, address).with_extension("lock"))
}

fn save(state: &Path, address: &str, held: &Held) -> Result<()> {
    let ran: Vec<Value> = held.ran.iter().map(|ran| json!({ "command": ran.command, "exit": ran.exit })).collect();
    crate::state::write(&file(state, address), json!({ "what": held.what, "asked": held.asked, "landed": held.landed, "fixing": held.fixing, "why": held.why, "repo": held.repo, "ran": ran, "why_by_kebbie": held.why_by_kebbie }).to_string())
}

// A later ready report names the check anew, withdrawing a question about the old one; the commits of a push already out and a fix still to push stay.
#[cfg(test)]
pub fn name(state: &Path, address: &str, what: &str) -> Result<()> {
    name_in(state, address, what, None)
}

// repo is the task's main checkout, where kebbie hands the check to the task when no watch of its push names it.
pub fn name_in(state: &Path, address: &str, what: &str, repo: Option<&Path>) -> Result<()> {
    let _held = locked(state, address)?;
    let held = load(state, address).unwrap_or_default();
    if let Some(id) = &held.asked {
        crate::kebbie_questions::withdraw(state, id);
    }
    let repo = repo.map(Path::to_path_buf).or(held.repo.clone());
    save(state, address, &Held { what: what.to_string(), asked: None, why: None, why_by_kebbie: false, repo, ran: Vec::new(), ..held })
}

// An agent tried the check and only the user can make it: what, when given, is the check as the agent words it for the user.
pub fn needs_user(state: &Path, address: &str, what: Option<&str>, why: &str) {
    keep_why(state, address, what, why, false);
}

// kebbie's own reason, in its words rather than the user's language, reaches the lead and stays off the user's card.
pub fn unreported(state: &Path, address: &str, why: &str) {
    keep_why(state, address, None, why, true);
}

fn keep_why(state: &Path, address: &str, what: Option<&str>, why: &str, by_kebbie: bool) {
    let _held = locked(state, address).map_err(|error| eprintln!("kebbie keeps why {address}'s check needs the user without its lock: {error}")).ok();
    let Some(held) = load(state, address).or_else(|| what.map(|what| Held { what: what.to_string(), ..Held::default() })) else { return };
    if let Some(id) = held.asked.as_ref().filter(|_| what.is_some_and(|what| what != held.what)) {
        crate::kebbie_questions::withdraw(state, id);
    }
    let what = what.map_or(held.what.clone(), str::to_string);
    if let Err(error) = save(state, address, &Held { what, why: Some(crate::verify_weigh::one_line(why)), why_by_kebbie: by_kebbie, ..held }) {
        eprintln!("kebbie could not keep why {address}'s check needs the user: {error}");
    }
}

// The task tries the user's check itself, and kebbie's watch closes it once that holds.
pub fn trying(state: &Path, address: &str) -> bool {
    crate::ci::load(state, address).is_some_and(|watch| watch.trying().is_some())
}

// A command the task ran while it tries the user's check, kept to show the user beside the check; the last few only.
pub fn note_ran(state: &Path, address: &str, command: &str, exit: Option<i64>) {
    if !trying(state, address) {
        return;
    }
    let _held = locked(state, address).map_err(|error| eprintln!("kebbie keeps what {address} ran for its check without its lock: {error}")).ok();
    let Some(mut held) = load(state, address) else { return };
    let line = command.split_whitespace().collect::<Vec<_>>().join(" ");
    let command = if line.chars().count() > RAN_CHARS { format!("{}…", line.chars().take(RAN_CHARS - 1).collect::<String>()) } else { line };
    held.ran.push(Ran { command, exit });
    let start = held.ran.len().saturating_sub(RAN_KEPT);
    held.ran.drain(..start);
    if let Err(error) = save(state, address, &held) {
        eprintln!("kebbie could not keep what {address} ran for its check: {error}");
    }
}

// kebbie's question waits for the user's answer.
pub fn waiting(state: &Path, address: &str) -> bool {
    load(state, address).is_some_and(|held| held.asked.is_some_and(|id| crate::kebbie_questions::load(state).iter().any(|asked| asked.id == id)))
}

// Nothing but the user's Verified closes the task: its question waits, or the fix of what the user saw is not pushed yet.
pub fn holds_open(state: &Path, address: &str) -> bool {
    waiting(state, address) || trying(state, address) || load(state, address).is_some_and(|held| held.fixing.is_some())
}

// Where kebbie would close the task: with a check named, the task tries it first, and the user is asked only once an agent said why it needs them; None closes as before. pushed is the commits of the push that got it there, None when no push of kebbie's did.
pub fn hold(state: &Path, address: &str, pushed: Option<&str>) -> Option<String> {
    let _held = locked(state, address).map_err(|error| eprintln!("kebbie asks {address}'s verification without its lock: {error}")).ok();
    let held = load(state, address)?;
    if waiting(state, address) {
        return Some(waits(&held.what));
    }
    if held.fixing.is_some() && pushed.is_none() {
        return Some(format!("It waits for the fix of what you saw to be pushed; kebbie asks you again then ({}).", held.what));
    }
    if let Some(reason) = crate::verify_weigh::refused(state, address, &held.what) {
        eprintln!("kebbie does not ask the user to verify {address}, whose check its reader sent back: {reason}");
        return None;
    }
    if crate::ci::load(state, address).and_then(|watch| watch.pushed.check).is_some_and(|check| check.user && check.passed) {
        return None;
    }
    if trying(state, address) {
        return Some(tries(&held.what));
    }
    let landed = pushed.map(str::to_string).filter(|commits| !commits.is_empty()).or(held.landed.clone());
    let unhanded = match &held.why {
        Some(_) => None,
        None => match crate::ci::hand_users_check(state, address, &held.what, landed.as_deref(), held.repo.as_deref(), messages::now()) {
            Ok(_) => {
                if let Err(error) = save(state, address, &Held { landed, fixing: None, ..held.clone() }) {
                    eprintln!("kebbie could not keep the commits of {address}'s push: {error}");
                }
                return Some(tries(&held.what));
            }
            Err(error) => Some(error),
        },
    };
    let asked = match crate::kebbie_questions::ask_solved(state, address, &held.what) {
        Ok(asked) => asked,
        Err(error) => {
            eprintln!("kebbie could not ask you to verify {address}, so it closes the task without it: {error}");
            return None;
        }
    };
    if let Err(error) = save(state, address, &Held { asked: Some(asked.id), landed, fixing: None, ..held.clone() }) {
        eprintln!("kebbie could not keep that {address} waits on your verification: {error}");
    }
    crate::phase::record(state, address, "verify", &crate::phase::Event::VerifyAsked);
    let because = match (&held.why, &unhanded) {
        (Some(why), _) => format!("asked because {why}"),
        (None, Some(error)) => format!("asked since kebbie could not hand it to the task ({error})"),
        (None, None) => String::new(),
    };
    if let Err(error) = messages::to_lead_about(address, messages::ToLead::Notice, &format!("{address} is out and waits on the user's verification under To check: {}, {because}. Verified closes it.", held.what)) {
        eprintln!("Could not tell the lead: {error}");
    }
    Some(waits(&held.what))
}

fn tries(what: &str) -> String {
    format!("The task tries the check named for you itself first ({what}); kebbie closes it when that holds, and asks you only what needs your eyes or hands.")
}

fn waits(what: &str) -> String {
    format!("It waits on your verification under To check ({what}); Verified closes it.")
}

// The user saw something wrong: the task fixes it, and only the push of the fix asks again.
pub fn reopen(state: &Path, address: &str) {
    let _held = locked(state, address).map_err(|error| eprintln!("kebbie reopens {address}'s verification without its lock: {error}")).ok();
    if let Some(held) = load(state, address) {
        let _ = save(state, address, &Held { asked: None, fixing: Some(messages::now()), why: None, why_by_kebbie: false, ran: Vec::new(), ..held });
    }
}

// The task the user told of a failed check reported done with nothing to push and no check named anew: no fix is coming, so nothing waits for one.
pub fn no_fix_coming(state: &Path, address: &str) {
    let _held = locked(state, address);
    if load(state, address).is_some_and(|held| held.fixing.is_some() && held.asked.is_none()) {
        let _ = fs::remove_file(file(state, address));
    }
}

// Since when the user waits for a fix, and the commits they saw fail, which a commit made in that same second may still be.
pub fn fixing(state: &Path, address: &str) -> Option<(u64, Vec<String>)> {
    let held = load(state, address)?;
    Some((held.fixing?, held.landed.unwrap_or_default().lines().filter_map(|line| line.split_whitespace().next()).map(str::to_string).collect()))
}

pub fn head_line(path: &Path) -> Option<String> {
    crate::repo::git(path, &["log", "-1", "--format=%h %s"]).ok().filter(|line| !line.is_empty())
}

pub fn forget(state: &Path, address: &str) {
    let _held = locked(state, address);
    let _ = fs::remove_file(file(state, address));
}

// The reader sent the check back: kebbie asks nothing after the push, unless a later ready report named another check.
pub fn forget_named(state: &Path, address: &str, what: &str) {
    let _held = locked(state, address);
    if load(state, address).is_some_and(|held| held.what == what && held.asked.is_none()) {
        let _ = fs::remove_file(file(state, address));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_for_the_user_goes_with_a_ready_report_on_one_line() {
        assert_eq!(goes_with("ready", Some(" the invoice\n page loads "), "usage", 300), Ok(Some("the invoice page loads".to_string())));
        assert_eq!(goes_with("working", None, "usage", 300), Ok(None));
        assert!(goes_with("needs-you", Some("it loads"), "usage", 300).unwrap_err().contains("goes with --state ready"));
        assert!(goes_with("ready", Some("  "), "usage", 300).unwrap_err().contains("needs what the user verifies"));
        assert!(goes_with("ready", Some(&"x".repeat(301)), "usage", 300).unwrap_err().contains("over 300 characters"));
    }

    #[test]
    fn a_ready_report_naming_a_mockup_or_a_check_the_reader_sent_back_is_refused() {
        let (_dir, _origin, slot, _) = crate::tasks::test_support::task_with_a_commit("mockpage");
        let state = crate::lead::state_dir().unwrap();
        let me = crate::peers::me(&slot.path).unwrap();
        let mock = crate::report::report(&slot.path, Some("ready"), Some("push"), None, &[], None, Some("leave three comments on https://claude.ai/artifact/RErucJT4jA8miCTtAw5iJn"), None, None, "done").unwrap_err();
        assert!(mock.contains("mockup") && mock.contains("probe"), "{mock}");
        let served = crate::report::report(&slot.path, Some("ready"), Some("push"), None, &[], None, Some("open http://localhost:3002/invoices on your phone"), None, None, "done").unwrap_err();
        assert!(served.contains("bare address"), "{served}");
        let check = "Öppna en planfråga med en mocklänk i telefonen: mockens länk står som första länkrad under frågan, ovanför svaren.";
        crate::verify_weigh::weigh(&state, &me, &slot.path, check, crate::verify_weigh::Entry::AfterPush).unwrap();
        let weighed = crate::verify_weigh::pending(&state, &me).remove(0);
        crate::verify_weigh::settle(&state, &me, &weighed, crate::verify_weigh::Verdict::Task { reason: "no plan question with a mock link waits for the user".to_string() });
        let again = crate::report::report(&slot.path, Some("ready"), Some("push"), None, &[], None, Some(check), None, None, "done").unwrap_err();
        assert!(again.contains("no plan question with a mock link waits for the user") && again.contains("probe"), "{again}");
    }

    #[test]
    fn naming_the_check_again_keeps_the_commits_already_out_and_asks_anew() {
        let state = crate::sh::test_dir("verify-after-name");
        assert_eq!(load(&state, "billing@app"), None);
        name(&state, "billing@app", "the invoice page loads").unwrap();
        save(&state, "billing@app", &Held { what: "the invoice page loads".to_string(), asked: Some("kq-1".to_string()), landed: Some("abc fix".to_string()), fixing: Some(5), why: Some("only the user's phone shows it".to_string()), repo: None, ran: Vec::new(), why_by_kebbie: false }).unwrap();
        name(&state, "billing@app", "the refund page loads").unwrap();
        assert_eq!(load(&state, "billing@app"), Some(Held { what: "the refund page loads".to_string(), asked: None, landed: Some("abc fix".to_string()), fixing: Some(5), why: None, repo: None, ran: Vec::new(), why_by_kebbie: false }), "a check named anew is tried anew");
        forget(&state, "billing@app");
        assert_eq!(load(&state, "billing@app"), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_check_named_for_the_user_goes_to_the_task_first_and_reaches_the_user_only_with_the_tasks_reason() {
        use crate::ci::{Pushed, State, Watch};
        use crate::kebbie_questions::{Kind, answer_in};
        use crate::permit::Caller;
        use crate::phase::{Phase, Why};
        let (dir, origin, slot, upstream) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        crate::repo::git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "Add refunds\n\nThe billing page lists refunds now."]).unwrap();
        assert!(crate::report::report(&slot.path, Some("working"), Some("nothing"), None, &[], None, Some("the refunds page loads"), None, None, "refunds").unwrap_err().contains("goes with --state ready"));
        let said = crate::report::report(&slot.path, Some("ready"), Some("push and close"), None, &[], None, Some("the refunds page loads"), None, None, "refunds done").unwrap();
        assert!(said.contains("to try yourself first") && said.contains("reader weighs"), "{said}");
        assert!(crate::kebbie_questions::load(&state).iter().all(|asked| asked.address != address), "nothing is asked before the push");
        let gh = state.join("gh-green");
        crate::executable::write(&gh, "#!/bin/sh\necho '[{\"databaseId\":1,\"name\":\"CI\",\"workflowName\":\"CI\",\"status\":\"completed\",\"conclusion\":\"success\",\"url\":\"u\"}]'\n").unwrap();
        let push = |sha: &str, commits: &str| {
            let pushed = Pushed { target: "main".to_string(), commits: commits.to_string(), ..Pushed::default() };
            crate::ci::save(&state, &Watch { address: address.clone(), repo: dir.clone(), slug: "acme/app".to_string(), sha: sha.to_string(), started_at: 0, checked_at: None, close: true, runs: Vec::new(), state: State::Running, error: None, erring_since: None, following: None, pushed }).unwrap();
            crate::phase::record(&state, &address, "push", &crate::phase::Event::PushOut { sha });
            crate::ci::tick_with(&state, &gh.to_string_lossy(), 100)
        };
        let solved = || crate::kebbie_questions::load(&state).into_iter().find(|asked| asked.address == address && asked.kind == Kind::Solved);
        let handed = || crate::messages::load().into_iter().filter(|message| message.to == address && message.text.contains("Before kebbie asks the user")).count();
        note_ran(&state, &address, "cargo test", Some(0));
        assert!(load(&state, &address).is_some_and(|held| held.ran.is_empty()), "nothing is kept before the task tries the check");
        let events = push("abcdef0123", "abcdef0 Add refunds");
        assert!(events.len() == 1 && events[0].text.contains("tries the check named for you itself first (the refunds page loads)"), "{events:?}");
        assert!(solved().is_none(), "green CI asks the user nothing before the task tried the check");
        assert_ne!(crate::phase::load(&state, &address).map(|record| record.phase), Some(Phase::NeedsYou(Why::Verify)), "the task is not under Needs you while it tries the check");
        assert_eq!(handed(), 1, "the task is handed the user's check");
        assert!(crate::tasks::find_task(&dir, Some("billing"), &dir).is_ok() && holds_open(&state, &address), "the task stays open while it tries");
        assert!(crate::ci::load(&state, &address).is_some_and(|watch| watch.trying().is_some()), "the watch waits for the task's word");
        assert!(hold(&state, &address, None).is_some_and(|said| said.contains("tries")) && handed() == 1 && solved().is_none(), "a second close hands nothing again and asks nothing");
        note_ran(&state, &address, &format!("curl -s https://app.example/{}", "x".repeat(300)), Some(0));
        for at in 0..RAN_KEPT as i64 {
            note_ran(&state, &address, &format!("curl -s\n https://app.example/refunds?try={at}"), Some(at));
        }
        let ran = load(&state, &address).map(|held| held.ran).unwrap_or_default();
        assert_eq!(ran.first(), Some(&Ran { command: "curl -s https://app.example/refunds?try=0".to_string(), exit: Some(0) }), "the last few, each on one line: {ran:?}");
        assert_eq!((ran.len(), ran.last().and_then(|ran| ran.exit)), (RAN_KEPT, Some(RAN_KEPT as i64 - 1)));
        note_ran(&state, &address, &format!("curl -s https://app.example/{}", "x".repeat(300)), Some(0));
        assert!(load(&state, &address).and_then(|held| held.ran.last().cloned()).is_some_and(|ran| ran.command.chars().count() == RAN_CHARS && ran.command.ends_with('…')), "a long command is cut");
        let asked = crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some("the refunds page shows totals on your phone"), None, None, "curl shows the page; only the user's iPhone renders the totals").unwrap();
        assert!(asked.contains("only the user can make the check"), "{asked}");
        let asked = solved().expect("the task's word asks the user");
        assert_eq!(asked.text, "the refunds page shows totals on your phone", "the question is the task's check in its own words, with no template around it");
        assert_eq!(load(&state, &address).and_then(|held| held.why).as_deref(), Some("curl shows the page; only the user's iPhone renders the totals"));
        assert_eq!(crate::phase::load(&state, &address).map(|record| record.phase), Some(Phase::NeedsYou(Why::Verify)));
        assert_eq!(load(&state, &address).and_then(|held| held.landed).as_deref(), Some("abcdef0 Add refunds"), "the done record keeps what the push named");
        assert_eq!(load(&state, &address).map(|held| held.ran.len()), Some(RAN_KEPT), "what the task ran stays beside the check the user is asked");
        let never = |_: &str| -> std::result::Result<String, String> { panic!("Something is wrong never closes the task") };
        assert!(answer_in(&state, &Caller::User, &asked.id, Some(1), "", &never).unwrap().contains("waits"), "Not yet keeps the question");
        let told = answer_in(&state, &Caller::User, &asked.id, Some(2), "the totals are off by one", &never).unwrap();
        assert!(told.contains("stays open to fix it"), "{told}");
        assert!(solved().is_none() && !waiting(&state, &address));
        assert_eq!(crate::phase::load(&state, &address).map(|record| record.phase), Some(Phase::Working), "out of Needs you while the task fixes it");
        let events = push("1234567abc", "1234567 Fix the totals");
        assert!(events[0].text.contains("tries the check named for you itself first") && solved().is_none() && handed() == 2, "the push of the fix goes to the task first again: {events:?}");
        crate::repo::git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        crate::repo::git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        let held = crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, None, None, None, "curl https://app.example/refunds shows the totals").unwrap();
        assert!(held.contains("check after the push held"), "{held}");
        let events = crate::ci::tick_with(&state, &gh.to_string_lossy(), 200);
        assert!(events.iter().any(|event| event.text.contains("The check after the push of 1234567 held: the refunds page shows totals on your phone")), "{events:?}");
        assert!(solved().is_none(), "a check the task saw hold asks the user nothing");
        forget(&state, &address);
        crate::kebbie_questions::forget(&address);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_check_or_reason_naming_commits_or_files_goes_back_to_the_task_and_the_card_shows_only_the_check_and_its_reason() {
        use crate::kebbie_questions::Kind;
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("quietcheck");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("quietcheck", &crate::repo::name_of(&dir));
        crate::repo::git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "Add the To check group\n\nThe phone lists checks apart now."]).unwrap();
        let check = "Öppna boardet i kebbie-appen på telefonen och dra för att uppdatera: gruppen Att kontrollera står överst.";
        let leaky = format!("{check} Rör inte screens.js.");
        assert!(crate::report::report(&slot.path, Some("ready"), Some("push"), None, &[], None, Some(&leaky), None, None, "done").unwrap_err().contains("file paths or names (screens.js)"), "a check naming a file goes back to the task");
        assert!(crate::kebbie_questions::ask_from_task(&slot.path, &leaky).unwrap_err().contains("screens.js"), "kebbie ask --verify sends it back too");
        crate::report::report(&slot.path, Some("ready"), Some("push"), None, &[], None, Some(check), None, None, "done").unwrap();
        assert!(hold(&state, &address, Some("abcdef0 Add the To check group")).is_some_and(|said| said.contains("tries")));
        assert!(trying(&state, &address));
        let handed = crate::messages::load().into_iter().rev().find(|message| message.to == address && message.text.contains("Before kebbie asks the user")).expect("handed to the task").text;
        assert!(handed.contains("plain sentences") && handed.contains("refuses either when it names commit ids, file paths or names"), "the task hears who reads the reason and what kebbie refuses: {handed}");
        note_ran(&state, &address, "curl -s https://hub.example/board.js", Some(0));
        let reason = "The hub serves kebbie-hub 42048e3's phone scripts (screens.js byte-identical, board.js has the TO CHECK group, pod image 706f123), but the board is end-to-end encrypted";
        let refused = crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some(check), None, None, reason).unwrap_err();
        assert!(refused.contains("commit ids (42048e3, 706f123)") && refused.contains("screens.js") && refused.contains("kebbie:write-question"), "{refused}");
        let solved = || crate::kebbie_questions::load(&state).into_iter().find(|asked| asked.address == address && asked.kind == Kind::Solved);
        assert!(solved().is_none() && trying(&state, &address), "a refused reason asks the user nothing and the task still tries the check");
        let long = "ord ".repeat(WHY_LIMIT / 4 + 1);
        assert!(crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some(check), None, None, &long).unwrap_err().contains("over 300 characters"));
        let why = "Boardet är krypterat hela vägen till telefonen, så bara din telefon kan visa det.";
        crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some(check), None, None, why).unwrap();
        let asked = solved().expect("a plain reason asks the user");
        assert_eq!(asked.text, check, "the question is the check alone, with no English around it");
        let held = load(&state, &address).unwrap();
        assert_eq!(shown_why(&held), Some(why));
        assert!(!held.ran.is_empty() && held.landed.is_some(), "the lead's record keeps what the task ran and what landed");
        let shown = crate::hub::board::check_shown(&held).unwrap();
        assert_eq!((shown.what.as_str(), shown.why.as_deref(), shown.ran.len(), shown.landed.as_deref()), (check, Some(why), 0, None), "the phone shows the check and its reason, never commands or commits");
        let old = Held { why: Some(reason.to_string()), ..held };
        assert_eq!(shown_why(&old), None, "a reason kept from before is left off the card");
        forget(&state, &address);
        crate::kebbie_questions::forget(&address);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn kebbies_own_reason_for_asking_reaches_the_lead_and_stays_off_the_users_card() {
        use crate::kebbie_questions::Kind;
        let state = crate::sh::test_dir("verify-after-unreported");
        name(&state, "billing@app", "Öppna sidan Återbetalningar: summan står överst.").unwrap();
        unreported(&state, "billing@app", "the task never reported its try in 60 min");
        assert!(hold(&state, "billing@app", Some("abc Add refunds")).is_some());
        let asked = crate::kebbie_questions::load(&state).into_iter().find(|asked| asked.kind == Kind::Solved).expect("asked");
        assert_eq!(asked.text, "Öppna sidan Återbetalningar: summan står överst.");
        let held = load(&state, "billing@app").unwrap();
        assert_eq!((held.why.as_deref(), shown_why(&held)), (Some("the task never reported its try in 60 min"), None), "kept for the lead, left off the card");
        name(&state, "billing@app", "Öppna sidan Återbetalningar igen.").unwrap();
        needs_user(&state, "billing@app", None, "Bara din telefon visar summan.");
        assert_eq!(shown_why(&load(&state, "billing@app").unwrap()), Some("Bara din telefon visar summan."), "a task's reason after it shows again");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_check_kebbie_cannot_hand_to_a_task_reaches_the_user_with_why() {
        use crate::kebbie_questions::Kind;
        let state = crate::sh::test_dir("verify-after-unhanded");
        name(&state, "gone@nowhere", "the refunds page loads").unwrap();
        assert!(hold(&state, "gone@nowhere", Some("abc Add refunds")).is_some());
        let asked = crate::kebbie_questions::load(&state).into_iter().find(|asked| asked.kind == Kind::Solved).expect("asked");
        assert_eq!(asked.text, "the refunds page loads", "kebbie's own error reaches the lead, never the user's card");
        assert_eq!(load(&state, "gone@nowhere").and_then(|held| held.why), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn naming_the_check_anew_withdraws_the_question_about_the_old_one_and_kebbie_asks_one_at_a_time() {
        use crate::kebbie_questions::Kind;
        let state = crate::sh::test_dir("verify-after-rename");
        let solved = || crate::kebbie_questions::load(&state).into_iter().filter(|asked| asked.kind == Kind::Solved).map(|asked| asked.text).collect::<Vec<_>>();
        name(&state, "billing@app", "the refunds page loads").unwrap();
        assert!(hold(&state, "billing@app", Some("abc Add refunds")).is_some());
        assert_eq!(solved().len(), 1);
        name(&state, "billing@app", "the refunds page shows totals").unwrap();
        assert!(solved().is_empty(), "the question about the old check goes");
        hold(&state, "billing@app", None);
        assert_eq!(solved().len(), 1);
        assert_eq!(solved(), ["the refunds page shows totals"]);
        crate::kebbie_questions::ask_solved(&state, "billing@app", "billing is out. Check: something else").unwrap();
        assert_eq!(solved(), ["billing is out. Check: something else"], "a second question about the task takes the place of the first");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn naming_the_check_waits_while_another_process_asks_and_withdraws_the_question_it_asked() {
        use crate::kebbie_questions::Kind;
        let state = crate::sh::test_dir("verify-after-locked");
        let solved = || crate::kebbie_questions::load(&state).into_iter().filter(|asked| asked.kind == Kind::Solved).count();
        name(&state, "billing@app", "the refunds page loads").unwrap();
        let asking = locked(&state, "billing@app").unwrap();
        let naming = {
            let state = state.clone();
            std::thread::spawn(move || name(&state, "billing@app", "the refunds page shows totals"))
        };
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!naming.is_finished(), "name waits for the lock the asking process holds");
        let asked = crate::kebbie_questions::ask_solved(&state, "billing@app", "billing is out. Check: the refunds page loads").unwrap();
        save(&state, "billing@app", &Held { asked: Some(asked.id), ..load(&state, "billing@app").unwrap() }).unwrap();
        drop(asking);
        naming.join().unwrap().unwrap();
        assert_eq!(solved(), 0, "name read the question the other process asked and withdrew it");
        assert_eq!(load(&state, "billing@app").map(|held| (held.what, held.asked)), Some(("the refunds page shows totals".to_string(), None)));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_ready_report_with_nothing_to_push_hands_the_users_check_to_the_task_and_asks_neither_it_nor_whether_to_close() {
        use crate::kebbie_questions::Kind;
        use crate::phase::{Phase, Why};
        let (dir, origin, slot, upstream) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        crate::repo::git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "Add refunds\n\nThe billing page lists refunds now."]).unwrap();
        crate::repo::git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        crate::repo::git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        let asked = || crate::kebbie_questions::load(&state).into_iter().filter(|asked| asked.address == address).map(|asked| asked.kind).collect::<Vec<_>>();
        crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some("the refunds page loads"), None, None, "refunds out").unwrap();
        assert!(asked().is_empty() && trying(&state, &address), "the task tries the check first: {:?}", asked());
        crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some("the refunds page loads on your phone"), None, None, "only the user's phone reaches it").unwrap();
        assert_eq!(asked(), [Kind::Solved]);
        let phase = || crate::phase::load(&state, &address).map(|record| record.phase);
        assert_eq!(phase(), Some(Phase::NeedsYou(Why::Verify)));
        crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, None, None, None, "still out").unwrap();
        assert_eq!(phase(), Some(Phase::NeedsYou(Why::Verify)), "a ready report while the user's verification waits keeps the row on it");
        assert_eq!(asked(), [Kind::Solved]);
        crate::kebbie_questions::forget(&address);
        reopen(&state, &address);
        crate::report::report(&slot.path, Some("ready"), Some("nothing"), None, &[], None, Some("the refunds page loads"), None, None, "nothing to fix").unwrap();
        assert!(asked().is_empty(), "after Something is wrong, only the push of a fix asks again, and nothing asks to close it meanwhile");
        forget(&state, &address);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }
}

use std::fs;
use std::path::{Path, PathBuf};

use kebbie_hub_protocol::{CLOSE_OPTIONS, KebbieQuestion, KebbieQuestionKind, MAX_KEBBIE_QUESTION_CHARS, MAX_KEBBIE_QUESTIONS, QuestionOption, RequirementKind, Stage, VERIFY_OPTIONS};
use serde_json::{Value, json};

use crate::lead::state_dir;
use crate::messages::{self, Message, Question, USER_LABEL};
use crate::permit::Caller;
use crate::sh::Result;

// kebbie's own questions: a stage's verification, a check only the user can make, whether a pushed task's change works once out, and whether to close a task kebbie would otherwise leave to be closed by hand. They sit beside the task's own question and never hold it or its messages.
pub const ID_PREFIX: &str = "kq-";
pub const VERIFY_KIND: &str = "kebbie-verify";
pub const CLOSE_KIND: &str = "kebbie-close";
pub const SERVER_KIND: &str = "kebbie-server";
pub const SERVER_OPTIONS: [&str; 2] = ["Start", "Not now"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Verify,
    Solved,
    Close,
    Server,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Verify => "verify",
            Kind::Solved => "solved",
            Kind::Close => "close",
            Kind::Server => "server",
        }
    }

    fn verifies(self) -> bool {
        matches!(self, Kind::Verify | Kind::Solved)
    }

    fn labels(self) -> &'static [&'static str] {
        match self {
            Kind::Verify | Kind::Solved => &VERIFY_OPTIONS,
            Kind::Close => &CLOSE_OPTIONS,
            Kind::Server => &SERVER_OPTIONS,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub id: String,
    pub address: String,
    pub kind: Kind,
    pub text: String,
    pub stage: Option<String>,
    pub at: u64,
}

fn file(state: &Path) -> PathBuf {
    state.join("kebbie-questions.json")
}

fn lock(state: &Path) -> PathBuf {
    state.join("kebbie-questions.lock")
}

fn of_json(value: &Value) -> Option<Asked> {
    let kind = match value["kind"].as_str()? {
        "verify" => Kind::Verify,
        "solved" => Kind::Solved,
        "close" => Kind::Close,
        "server" => Kind::Server,
        _ => return None,
    };
    Some(Asked { id: value["id"].as_str()?.to_string(), address: value["address"].as_str()?.to_string(), kind, text: value["text"].as_str()?.to_string(), stage: value["stage"].as_str().map(str::to_string), at: value["at"].as_u64().unwrap_or_default() })
}

fn to_json(asked: &Asked) -> Value {
    json!({ "id": asked.id, "address": asked.address, "kind": asked.kind.word(), "text": asked.text, "stage": asked.stage, "at": asked.at })
}

pub fn load(state: &Path) -> Vec<Asked> {
    let Ok(text) = fs::read_to_string(file(state)) else { return Vec::new() };
    serde_json::from_str::<Value>(&text).ok().and_then(|value| value.as_array().map(|list| list.iter().filter_map(of_json).collect())).unwrap_or_default()
}

fn save(state: &Path, all: &[Asked]) -> Result<()> {
    crate::state::write(&file(state), Value::from(all.iter().map(to_json).collect::<Vec<_>>()).to_string())
}

fn changed<T>(state: &Path, change: impl FnOnce(&mut Vec<Asked>) -> T) -> Result<T> {
    let _held = crate::state::Locked::wait(&lock(state))?;
    let mut all = load(state);
    let before = all.clone();
    let out = change(&mut all);
    if all != before {
        save(state, &all)?;
    }
    Ok(out)
}

pub fn is_ours(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
}

fn new_id(address: &str, kind: Kind, text: &str, at: u64) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{address}\n{}\n{text}\n{at}", kind.word()).as_bytes());
    format!("{ID_PREFIX}{}", digest.iter().take(6).map(|byte| format!("{byte:02x}")).collect::<String>())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_KEBBIE_QUESTION_CHARS).collect()
}

// A question of the same kind about the same stage takes the place of the earlier one, as a task's close or check after its push does; a task holds the protocol's four at most, the oldest giving way.
fn put(state: &Path, address: &str, kind: Kind, text: &str, stage: Option<&str>) -> Result<Asked> {
    let at = messages::now();
    let text = one_line(text);
    if text.is_empty() {
        return Err("kebbie's question needs its text".to_string());
    }
    let asked = Asked { id: new_id(address, kind, &text, at), address: address.to_string(), kind, text, stage: stage.map(str::to_string), at };
    changed(state, |all| {
        all.retain(|one| !(one.address == asked.address && one.kind == asked.kind && one.stage == asked.stage && (asked.stage.is_some() || matches!(one.kind, Kind::Close | Kind::Solved | Kind::Server) || one.text == asked.text)));
        while all.iter().filter(|one| one.address == asked.address).count() >= MAX_KEBBIE_QUESTIONS {
            let Some(at) = all.iter().position(|one| one.address == asked.address) else { break };
            all.remove(at);
        }
        all.push(asked.clone());
    })?;
    if !rings(kind) {
        return Ok(asked);
    }
    let repo = crate::repo::pooled_checkouts().into_iter().find(|repo| crate::repo::name_of(repo) == asked.address.split_once('@').map_or("", |(_, place)| place));
    if let Some(repo) = repo {
        crate::notify::send(&repo, &crate::notify::Notice::from(crate::notify::Event::Question, &asked.address, format!("{}: {}", asked.address, asked.text)));
    }
    if kind != Kind::Server {
        crate::hub::notices::send(&crate::hub::notices::About::Question { address: asked.address.clone(), text: asked.text.clone(), recommended: None }, None);
    }
    Ok(asked)
}

// A pushed task's check waits quietly under To check, so asking it sends no notice.
fn rings(kind: Kind) -> bool {
    kind != Kind::Solved
}

pub fn ask_verify(state: &Path, address: &str, text: &str, stage: Option<&str>) -> Result<Asked> {
    put(state, address, Kind::Verify, text, stage)
}

// The change of a pushed task is out: Verified closes the task, Something is wrong goes to it.
pub fn ask_solved(state: &Path, address: &str, text: &str) -> Result<Asked> {
    put(state, address, Kind::Solved, text, None)
}

pub fn ask_close(state: &Path, address: &str, text: &str) -> Result<Asked> {
    put(state, address, Kind::Close, text, None)
}

// A sandboxed task's dev server runs its worktree's own code outside the sandbox, so it starts only on the user's Start.
pub fn ask_serve(state: &Path, address: &str, text: &str) -> Result<Asked> {
    put(state, address, Kind::Server, text, None)
}

// kebbie ask --verify from a task: a check only the user can make, asked beside the task's own question so the task builds on.
pub fn ask_from_task(cwd: &Path, text: &str) -> Result<String> {
    let me = crate::peers::me(cwd).filter(|me| me != crate::status::LEAD_LABEL).ok_or_else(|| crate::peers::not_its_session(cwd).unwrap_or_else(|| "kebbie ask --verify runs in a task's worktree".to_string()))?;
    crate::discussion::holds(&me)?;
    let text = one_line(text);
    if text.is_empty() {
        return Err("kebbie ask --verify needs what the user checks and where: kebbie ask --verify \"<what to check, and where>\"".to_string());
    }
    crate::verify_weigh::refuse_task_page(&text)?;
    crate::verify_after::plain("check", &text)?;
    let state = state_dir()?;
    if let Some(reason) = crate::verify_weigh::refused(&state, &me, &text) {
        return Err(crate::verify_weigh::refusal(&text, &reason));
    }
    let answered = "They answer Verified, Not yet or Something is wrong; the answer reaches you as a message from kebbie. This question holds nothing: go on with the work it does not decide, or report blocked when everything left waits on it.";
    if matches!(crate::verify_weigh::verdict_of(&state, &me, &text), Some(crate::verify_weigh::Verdict::User { .. })) {
        put(&state, &me, Kind::Verify, &text, None)?;
        return Ok(format!("Asked the user to verify: {text}\n{answered}"));
    }
    crate::verify_weigh::weigh(&state, &me, &crate::verify_weigh::worktree_of(cwd)?, &text, crate::verify_weigh::Entry::Ask)?;
    Ok(format!(
        "kebbie's reader weighs your check first: {text}\nIt reaches the user only when only they can make it, in their own work; else it comes back to you as a message with the reason, and you test it yourself with a probe. Once asked, {answered}"
    ))
}

pub fn withdraw(state: &Path, id: &str) {
    let _ = changed(state, |all| all.retain(|one| one.id != id));
}

pub fn settle_stages(state: &Path, address: &str, stages: &[String]) {
    let _ = changed(state, |all| all.retain(|one| !(one.address == address && one.stage.as_ref().is_some_and(|stage| stages.contains(stage)))));
}

// Once its task is closed or dropped, nothing kebbie asked about it waits.
pub fn forget(address: &str) {
    if let Ok(state) = state_dir() {
        forget_in(&state, address);
    }
}

pub fn forget_in(state: &Path, address: &str) {
    crate::verify_weigh::forget(state, address);
    let _ = changed(state, |all| all.retain(|one| one.address != address));
}

// A task that left its repo's worktrees by any path takes kebbie's questions about it along; open is every task the repo's pool holds.
pub fn forget_gone(state: &Path, repo: &str, open: &[String]) {
    let gone = |address: &str| address.split_once('@').is_some_and(|(task, of)| of == repo && !open.iter().any(|open| open == task));
    let addresses: Vec<String> = load(state).into_iter().map(|one| one.address).filter(|address| gone(address)).collect();
    for address in addresses {
        forget_in(state, &address);
    }
}

fn meanings(asked: &Asked, stages: &[Stage]) -> Vec<String> {
    let stage = asked.stage.as_deref().and_then(|id| stages.iter().find(|stage| stage.id == id));
    let next = stage.and_then(|stage| stages.iter().skip_while(|one| one.id != stage.id).nth(1));
    match (asked.kind, stage) {
        (Kind::Close, _) => vec!["kebbie closes the task as done".to_string(), "The task stays open, and this question goes".to_string()],
        (Kind::Server, _) => vec!["kebbie starts the task's dev server in the server tab of its Space, as w does".to_string(), "No server starts, and the task hears it".to_string()],
        (Kind::Verify, Some(stage)) => vec![
            match next {
                Some(next) => format!("{} is met; {} can be pushed", stage.title, next.title),
                None => format!("{} is met", stage.title),
            },
            "Nothing changes; this question waits".to_string(),
            format!("Tell the task what you see; the stages after {} stay locked", stage.title),
        ],
        (Kind::Verify, None) => vec!["The task hears that it holds".to_string(), "Nothing changes; this question waits".to_string(), "Tell the task what you see".to_string()],
        (Kind::Solved, _) => vec!["kebbie closes the task as done".to_string(), "Nothing changes; this question waits".to_string(), "Tell the task what you see; it stays open to fix it".to_string()],
    }
}

// The question as the phone gets it; a stage it names goes along only when the stage waits on the user's verification, as the protocol takes. The protocol has no server question, so that one stays on the board.
pub fn wire(asked: &Asked, stages: &[Stage]) -> Option<KebbieQuestion> {
    let options = asked.kind.labels().iter().zip(meanings(asked, stages)).enumerate().map(|(at, (label, meaning))| QuestionOption { label: label.to_string(), meaning, comment: asked.kind.verifies() && at == 2 }).collect();
    let stage = asked.stage.clone().filter(|id| stages.iter().any(|stage| stage.id == *id && stage.requirement.kind == RequirementKind::Verified && stage.state == kebbie_hub_protocol::StageState::Waiting));
    let kind = match asked.kind {
        Kind::Verify | Kind::Solved => KebbieQuestionKind::Verify,
        Kind::Close => KebbieQuestionKind::Close,
        Kind::Server => return None,
    };
    Some(KebbieQuestion { id: asked.id.clone(), kind, text: asked.text.clone(), options, stage, at: asked.at, check: None })
}

// The questions as the board's inbox reads them, beside the tasks' own.
pub fn as_messages(state: &Path) -> Vec<Message> {
    load(state).into_iter().map(|asked| {
        let options = asked.kind.labels().iter().zip(meanings(&asked, &[])).map(|(label, meaning)| (label.to_string(), meaning)).collect();
        let comment = if asked.kind.verifies() { vec![2] } else { Vec::new() };
        Message {
            id: asked.id.clone(), at: asked.at, from: asked.address.clone(), to: USER_LABEL.to_string(), text: asked.text.clone(), held: false, report: None, ended: false,
            question: Some(Question { options, recommend: 0, plan: None, plan_at: None, comment, answered: false, waits: false, relayed: None, images: Vec::new(), mock: None, open_question: None, secret: None }),
            about: asked.stage.clone(), kind: Some(match asked.kind { Kind::Verify | Kind::Solved => VERIFY_KIND, Kind::Close => CLOSE_KIND, Kind::Server => SERVER_KIND }.to_string()), landed: None, why: None, forced: false, fyi: false,
        }
    }).collect()
}

#[cfg(test)]
pub fn of(state: &Path, address: &str) -> Vec<Asked> {
    load(state).into_iter().filter(|asked| asked.address == address).collect()
}

// The user's answer, at the board or from the phone: Verified meets a stage or tells the task it holds, Not yet changes nothing, anything else fails the stage or goes to the task in the user's words; Close closes the task, Not yet lets it be.
pub fn answer_as(caller: &Caller, id: &str, choice: Option<usize>, comment: &str) -> std::result::Result<String, String> {
    answer_in(&state_dir()?, caller, id, choice, comment, &close)
}

// What Close does to the task the question names: done, as d on the board.
pub type Closer<'a> = &'a dyn Fn(&str) -> std::result::Result<String, String>;

pub fn answer_in(state: &Path, caller: &Caller, id: &str, choice: Option<usize>, comment: &str, close: Closer) -> std::result::Result<String, String> {
    answer_with(state, caller, id, choice, comment, close, &crate::dev_server::serve)
}

// Start on a server question starts the task's dev server through `serve`.
pub fn answer_with(state: &Path, caller: &Caller, id: &str, choice: Option<usize>, comment: &str, close: Closer, serve: Closer) -> std::result::Result<String, String> {
    if !matches!(caller, Caller::User | Caller::Hub { .. }) {
        return Err(format!("answering kebbie's question is the user's call; {} cannot", crate::permit::describe(caller)));
    }
    let asked = load(state).into_iter().find(|asked| asked.id == id).ok_or("That question no longer waits for an answer")?;
    let comment = comment.split_whitespace().collect::<Vec<_>>().join(" ");
    if choice.is_some_and(|choice| choice >= asked.kind.labels().len()) {
        return Err(format!("{} takes {}", asked.text, asked.kind.labels().join(", ")));
    }
    if choice.is_none() && comment.is_empty() {
        return Err("Write your answer in the comment field first.".to_string());
    }
    let keeps = choice == Some(1) && asked.kind.verifies();
    // Taken off before its action so a second answer finds nothing, and put back when the action is refused so it can be answered again.
    if !keeps {
        changed(state, |all| all.retain(|one| one.id != id))?;
        crate::hub::notices::settle(crate::hub::notices::Subject::Question, &asked.address);
    }
    let acted = (|| -> std::result::Result<String, String> { Ok(match (asked.kind, choice) {
        (Kind::Verify | Kind::Solved, Some(1)) => format!("Nothing changes; the question waits for {}.", asked.address),
        (Kind::Verify, Some(0)) => match &asked.stage {
            Some(stage) => crate::tasks::rollout::verified(state, &asked.address, stage, messages::now())?,
            None => {
                tell(&asked.address, &format!("The user verified your check: {}. It holds.", asked.text));
                format!("Told {} that it holds.", asked.address)
            }
        },
        (Kind::Verify, _) => {
            let what = if comment.is_empty() { "something is wrong".to_string() } else { comment.clone() };
            match &asked.stage {
                Some(stage) => {
                    crate::tasks::rollout::failed(state, &asked.address, std::slice::from_ref(stage), &format!("you said: {what}"), true);
                    format!("Told {} what you saw; the stages after it stay locked.", asked.address)
                }
                None => {
                    tell(&asked.address, &format!("The user checked \"{}\" and it does not hold: {what}", asked.text));
                    format!("Told {} what you saw.", asked.address)
                }
            }
        }
        (Kind::Solved, Some(0)) => close(&asked.address)?,
        (Kind::Solved, _) => {
            let what = if comment.is_empty() { "something is wrong".to_string() } else { comment.clone() };
            crate::verify_after::reopen(state, &asked.address);
            crate::phase::record(state, &asked.address, "verify", &crate::phase::Event::Answered);
            tell(&asked.address, &format!(
                "The user checked your change once it was out ({}) and it does not hold: {what}\nRebase onto the default branch first (already fetched, no -i), which drops the commits already out; then find the cause, fix it with a new commit and report ready with {} again. kebbie asks the user once that fix is out.",
                asked.text, crate::verify_after::FLAG
            ));
            format!("Told {} what you saw; it stays open to fix it.", asked.address)
        }
        (Kind::Close, Some(0)) => close(&asked.address)?,
        (Kind::Close, Some(_)) => format!("{} stays open.", asked.address),
        (Kind::Server, Some(0)) => {
            let started = serve(&asked.address)?;
            tell(&asked.address, &format!("The user said Start to your dev server: {started}"));
            format!("Started the dev server of {}.", asked.address)
        }
        (Kind::Server, _) => {
            let said = if comment.is_empty() { String::new() } else { format!(": {comment}") };
            tell(&asked.address, &format!("The user said Not now to starting your dev server{said}. No server runs; go on without it, or ask the user with kebbie ask when a check needs it, saying which."));
            format!("No server starts for {}; told it.", asked.address)
        }
        (Kind::Close, None) => {
            tell(&asked.address, &format!("The user, asked whether to close this task: {comment}"));
            format!("{} stays open; told it what you said.", asked.address)
        }
    }) })();
    let said = match acted {
        Ok(said) => said,
        Err(error) => {
            if !keeps {
                changed(state, |all| if !all.iter().any(|one| one.id == asked.id) { all.push(asked.clone()) })?;
            }
            return Err(error);
        }
    };
    crate::faults::capture::board_answer(&asked.address, &asked.text, choice.and_then(|choice| asked.kind.labels().get(choice).copied()), &comment);
    if let Err(error) = messages::to_lead_about(&asked.address, messages::ToLead::QuestionCopy, &format!("The user answered kebbie's question on {} ({}): {}", asked.address, asked.text, said)) {
        eprintln!("Could not tell the lead: {error}");
    }
    Ok(said)
}

fn tell(address: &str, text: &str) {
    if let Err(error) = messages::hand_to(address, text) {
        eprintln!("Could not tell {address}: {error}");
    }
}

pub fn close(address: &str) -> std::result::Result<String, String> {
    let (task, place) = address.split_once('@').unwrap_or((address, ""));
    let repo = crate::repo::pooled_checkouts().into_iter().find(|repo| crate::repo::name_of(repo) == place).ok_or_else(|| format!("No repo {place} on this machine"))?;
    let landed = state_dir().ok().and_then(|state| crate::verify_after::load(&state, address)).and_then(|held| held.landed);
    crate::tasks::done_landed(&repo, Some(task), landed.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tasks_check_waits_for_the_reader_a_mockup_is_refused_and_words_sent_back_are_refused_at_once() {
        let (_dir, _origin, slot, _) = crate::tasks::test_support::task_with_a_commit("provsida");
        let state = state_dir().unwrap();
        let me = crate::peers::me(&slot.path).unwrap();
        let mock = ask_from_task(&slot.path, "Lämna tre kommentarer på provsidan. Svara Verified när de finns där. https://claude.ai/artifact/RErucJT4jA8miCTtAw5iJn").unwrap_err();
        assert!(mock.contains("mockup") && mock.contains("probe"), "{mock}");
        let served = ask_from_task(&slot.path, "Öppna http://192.168.10.185:8803/#/idea i Safari på telefonen och skriv några ord").unwrap_err();
        assert!(served.contains("bare address") && served.contains("probe"), "{served}");
        let check = "Öppna en planfråga med en mocklänk i telefonen: mockens länk står som första länkrad.";
        let said = ask_from_task(&slot.path, check).unwrap();
        assert!(said.contains("reader weighs"), "{said}");
        assert_eq!(crate::verify_weigh::pending(&state, &me).iter().map(|weighed| weighed.text.as_str()).collect::<Vec<_>>(), [check]);
        assert!(load(&state).iter().all(|asked| asked.address != me), "nothing reaches the user while it is weighed");
        let weighed = crate::verify_weigh::pending(&state, &me).remove(0);
        crate::verify_weigh::settle(&state, &me, &weighed, crate::verify_weigh::Verdict::Task { reason: "no plan question with a mock link waits for the user".to_string() });
        let again = ask_from_task(&slot.path, check).unwrap_err();
        assert!(again.contains("no plan question with a mock link waits for the user"), "{again}");
        assert!(load(&state).iter().all(|asked| asked.address != me));
    }

    fn state() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kebbie-kq-{}-{}", std::process::id(), messages::new_id("t")));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_a_check_after_the_push_asks_without_a_notice() {
        assert!(!rings(Kind::Solved));
        assert!([Kind::Verify, Kind::Close, Kind::Server].into_iter().all(rings));
    }

    #[test]
    fn a_question_of_the_same_kind_about_the_same_stage_replaces_the_earlier_and_a_task_holds_four_at_most() {
        let state = state();
        put(&state, "billing@app", Kind::Verify, "Has the backfill gone through?", Some("backfill")).unwrap();
        put(&state, "billing@app", Kind::Verify, "Has the backfill gone through, all of it?", Some("backfill")).unwrap();
        assert_eq!(load(&state).iter().map(|one| one.text.as_str()).collect::<Vec<_>>(), ["Has the backfill gone through, all of it?"]);
        for at in 0..5 {
            put(&state, "billing@app", Kind::Verify, &format!("check {at}"), None).unwrap();
        }
        assert_eq!(of(&state, "billing@app").len(), MAX_KEBBIE_QUESTIONS, "the oldest give way");
        assert!(load(&state).iter().all(|one| is_ours(&one.id) && one.id.len() <= kebbie_hub_protocol::MAX_KEBBIE_QUESTION_ID_CHARS));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_board_reads_kebbies_questions_with_their_fixed_answers_and_the_phone_gets_a_stage_only_while_it_waits_on_the_user() {
        let state = state();
        let asked = put(&state, "billing@app", Kind::Verify, "Backfill is out. Has it gone through?", Some("backfill")).unwrap();
        let shown = as_messages(&state);
        let question = shown[0].question.as_ref().unwrap();
        assert_eq!(question.options.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), VERIFY_OPTIONS);
        assert_eq!((question.comment.as_slice(), shown[0].kind.as_deref()), (&[2][..], Some(VERIFY_KIND)), "Something is wrong takes what the user saw");
        let stage = |state| Stage { id: "backfill".into(), title: "Backfill".into(), state, requirement: kebbie_hub_protocol::Requirement { kind: RequirementKind::Verified, detail: Some("gone through".into()) }, through: None, pushed_at: None, met_at: None, note: None };
        assert_eq!(wire(&asked, &[stage(kebbie_hub_protocol::StageState::Waiting)]).unwrap().stage.as_deref(), Some("backfill"));
        assert_eq!(wire(&asked, &[stage(kebbie_hub_protocol::StageState::Pushed)]).unwrap().stage, None);
        let closing = put(&state, "billing@app", Kind::Close, "billing says it is done. Close it?", None).unwrap();
        assert_eq!(wire(&closing, &[]).unwrap().options.iter().map(|option| (option.label.as_str(), option.comment)).collect::<Vec<_>>(), [("Close", false), ("Not yet", false)]);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_close_the_task_refuses_leaves_the_question_to_answer_again() {
        let state = state();
        let asked = put(&state, "billing@app", Kind::Close, "billing says it is done. Close it?", None).unwrap();
        let refused = answer_in(&state, &Caller::User, &asked.id, Some(0), "", &|_| Err("Not closed: its note lacks its Solution".to_string()));
        assert_eq!(refused.unwrap_err(), "Not closed: its note lacks its Solution");
        assert_eq!(load(&state).iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), [asked.id.as_str()], "nothing else asks again, so the question stays");
        crate::faults::capture::HEARD.with(|heard| heard.borrow_mut().clear());
        assert!(answer_in(&state, &Caller::User, &asked.id, Some(0), "", &|address| Ok(format!("Closed {address}"))).is_ok());
        assert!(load(&state).is_empty(), "answered once it closed");
        assert_eq!(crate::faults::capture::HEARD.with(|heard| heard.borrow().clone()), [("billing@app".to_string(), Some("Close".to_string()), String::new())], "the answer reaches the fault watcher once it is carried out, and only then");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_sandboxed_tasks_server_starts_only_on_the_users_start_and_stays_off_the_phone() {
        let state = state();
        let asked = ask_serve(&state, "billing@app", "billing@app asks to start its dev server with bin/dev. Start it?").unwrap();
        let shown = as_messages(&state);
        assert_eq!(shown[0].question.as_ref().unwrap().options.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), SERVER_OPTIONS);
        assert_eq!(shown[0].kind.as_deref(), Some(SERVER_KIND));
        assert!(wire(&asked, &[]).is_none(), "the protocol has no server question, so the board alone asks it");
        let not_now = answer_with(&state, &Caller::User, &asked.id, Some(1), "", &|_| unreachable!(), &|_| panic!("Not now starts nothing")).unwrap();
        assert!(not_now.contains("No server starts"), "{not_now}");
        assert!(load(&state).is_empty(), "Not now settles it");
        let asked = ask_serve(&state, "billing@app", "billing@app asks to start its dev server with bin/dev. Start it?").unwrap();
        let served = std::cell::RefCell::new(Vec::new());
        let started = answer_with(&state, &Caller::User, &asked.id, Some(0), "", &|_| unreachable!(), &|address| { served.borrow_mut().push(address.to_string()); Ok("Started the dev server".to_string()) }).unwrap();
        assert_eq!((started.as_str(), served.into_inner()), ("Started the dev server of billing@app.", vec!["billing@app".to_string()]));
        assert!(load(&state).is_empty());
        assert!(answer_as(&Caller::Task("billing@app".into()), &asked.id, Some(0), "").unwrap_err().contains("the user's call"), "the task cannot say Start for the user");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn only_the_user_answers_kebbies_question() {
        assert!(answer_as(&Caller::Lead, "kq-1", Some(0), "").unwrap_err().contains("the user's call"));
        assert!(answer_as(&Caller::Task("billing@app".into()), "kq-1", Some(0), "").unwrap_err().contains("the user's call"));
    }
}

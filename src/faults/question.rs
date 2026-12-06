use std::path::Path;

use serde_json::json;

use super::Case;
use crate::messages::{self, Lock};
use crate::permit::Caller;
use crate::sh::Result;

pub const QUESTION_KIND: &str = "fault";

// The watcher's question, checked as a task's kebbie ask is, so one the lead cannot put to the user as it stands goes back to the lead as unweighed.
pub fn asked(question: &str, options: &[String], recommend: Option<&str>) -> Result<crate::questions::Asked> {
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    crate::questions::parse(&options, recommend, false, question).map_err(|error| format!("its question cannot be put to the user: {error}"))
}

// What the lead gets: the question to put to the user in its chat, its options as they stand, and the command that brings their answer back to the case.
pub fn to_lead(case: &Case, asked: &crate::questions::Asked) -> String {
    let options: Vec<String> = asked.options.iter().enumerate().map(|(at, (label, meaning))| format!("{}. {label}: {meaning}", at + 1)).collect();
    let recommend = if asked.recommend > 0 { format!("\nThe watcher recommends {}.", asked.recommend) } else { String::new() };
    format!(
        "The fault watcher asks the user about case {} ({}, their words: \"{}\"): put this question to them in this chat, the options verbatim with their numbers and the recommendation, and pass their answer back in their words with kebbie fault answer {} \"<their answer>\". It is not on the board.\n\n{}\n{}{recommend}",
        case.id,
        case.said(),
        super::clipped(&case.words, 300),
        case.id,
        asked.text,
        options.join("\n")
    )
}

pub fn answer(case: &str, answer: &str) -> Result<String> {
    answer_as(&crate::lead::state_dir()?, &crate::permit::caller(), case, answer, messages::now())
}

// The user's answer, as the lead passes it on, goes back to the watcher as the same case with the question beside it, and is weighed at once.
pub fn answer_as(state: &Path, caller: &Caller, case: &str, answer: &str, now: u64) -> Result<String> {
    if !matches!(caller, Caller::User | Caller::Lead) {
        return Err(format!("kebbie fault answer is the lead's: it passes on the user's answer to the fault watcher's question; {} cannot", crate::permit::describe(caller)));
    }
    let answer = answer.trim();
    if answer.is_empty() {
        return Err(format!("kebbie fault answer needs the user's answer, in their words: kebbie fault answer {case} \"<their answer>\""));
    }
    let question = super::asked_question(state, case)?;
    let id = answered_in(state, case, &question, &format!("The user answered in the lead's chat: {answer}"), now)?;
    super::take_asked(state, case)?;
    crate::notice::Notice::new(crate::notice::Tone::Done, "Passed on").detail("case", &id).next("The fault watcher weighs it again with their answer, and its verdict comes to you.").ok()
}

pub fn answered_in(state: &Path, case: &str, question: &str, answer: &str, now: u64) -> Result<String> {
    super::add_answered(state, case, &format!("The fault watcher asked the user: {}\n{answer}", crate::plan_brief::title(question)), now)
}

// A question an earlier kebbie put on the board for the watcher is handed to the lead, as a new one is, and only then closed there; the lead is told even when its case is gone.
pub fn retire_board_questions(state: &Path, tell: impl Fn(&str)) -> Result<Vec<String>> {
    let waiting: Vec<messages::Message> = {
        let Some(_lock) = Lock::take(true)? else { return Ok(Vec::new()) };
        crate::questions::open_now(&messages::load()).into_iter().filter(|message| message.kind.as_deref() == Some(QUESTION_KIND)).cloned().collect()
    };
    let cases = super::cases(state);
    let mut retired = Vec::new();
    for message in &waiting {
        let id = message.about.as_deref().and_then(|about| about.strip_prefix(QUESTION_KIND)?.strip_prefix(':')).unwrap_or("?");
        let options = message.question.as_ref().map(|asked| (asked.options.clone(), asked.recommend)).unwrap_or_default();
        let asked = crate::questions::Asked { text: message.text.clone(), options: options.0, recommend: options.1, comment: Vec::new() };
        match cases.iter().find(|case| case.id == id) {
            Some(case) => {
                super::put_asked(state, &case.id, &asked.text)?;
                tell(&to_lead(case, &asked));
            }
            None => tell(&format!("The fault watcher had asked the user on the board, for case {id}, which it no longer keeps: \"{}\". It has left the board; when the user's answer to it points at a fault in kebbie, save it as a kebbie issue by the skill kebbie:propose-change.", asked.text)),
        }
        messages::append(&json!({ "id": message.id, "at": messages::now(), "state": "answered" }))?;
        retired.push(format!("faults: the fault watcher's question on case {id} moved from the board to the lead"));
    }
    if !retired.is_empty() {
        crate::hub::notices::settle(crate::hub::notices::Subject::Question, "kebbie");
    }
    Ok(retired)
}

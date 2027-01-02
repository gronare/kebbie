use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::lead::state_dir;
use crate::messages::{self, Lock, Message, Question, Report, USER_LABEL};
use crate::peers;
use crate::report;
use crate::sh::Result;
use crate::status::LEAD_LABEL;

const USAGE: &str = "kebbie ask --option \"<label>: <what it means>\" --option \"<label>: <what it means>\" [--option …] --recommend <n> \"<question>\", where an option ending in \" +comment\" takes the user's written comment, or kebbie ask --plan <vault:<note path> | file> \"<one line on what the user approves>\" (or - with it and a brief on stdin), where --image <path> shows a picture with the question and --image <n>:<path> one with option n, beside the options on the board, or kebbie ask --mock <url> \"<what the mock shows>\", or kebbie ask --secret <NAME> \"<what the key is for>\"";

pub const COMMENT_MARK: &str = "+comment";

pub const VAULT_PLAN: &str = "vault:";

pub const PLAN_OPTIONS: [(&str, &str); 4] = [
    ("Approve", "build it as planned"),
    ("Approve with a comment", "build it, taking the user's comment into account"),
    ("Ask for changes", "revise the plan as the user says and ask again"),
    ("Reject with a comment", "drop this approach, for the reason the user gives"),
];

#[derive(Debug, PartialEq)]
pub struct Asked {
    pub text: String,
    pub options: Vec<(String, String)>,
    pub recommend: usize,
    pub comment: Vec<usize>,
}

pub const PLAN_COMMENT: [usize; 3] = [1, 2, 3];

impl Asked {
    // A plan's text is its first line, a brief under it at times; a question's is one line.
    pub fn title(&self) -> &str {
        crate::plan_brief::title(&self.text)
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse(options: &[&str], recommend: Option<&str>, plan: bool, text: &str) -> Result<Asked> {
    if plan {
        if !options.is_empty() || recommend.is_some() {
            return Err("kebbie ask --plan takes the plan's own options (approve, approve with a comment, ask for changes, reject with a comment); leave out --option and --recommend".to_string());
        }
        let text = crate::plan_brief::tidy(text);
        crate::plan_brief::check(&text)?;
        return Ok(Asked { text, options: PLAN_OPTIONS.iter().map(|(label, meaning)| (label.to_string(), meaning.to_string())).collect(), recommend: 1, comment: PLAN_COMMENT.to_vec() });
    }
    let text = one_line(text);
    if text.is_empty() {
        return Err(format!("kebbie ask needs the question: {USAGE}"));
    }
    if !(2..=4).contains(&options.len()) {
        return Err(format!("kebbie ask takes two to four --option, not {}: {USAGE}", options.len()));
    }
    let marked: Vec<(&str, bool)> = options.iter().map(|option| match option.trim_end().strip_suffix(COMMENT_MARK) {
        Some(rest) if rest.ends_with(char::is_whitespace) => (rest, true),
        _ => (*option, false),
    }).collect();
    let comment = marked.iter().enumerate().filter(|(_, (_, takes))| *takes).map(|(index, _)| index).collect();
    let options = marked.iter().map(|(option, _)| match option.split_once(':') {
        Some((label, meaning)) if !one_line(label).is_empty() && !one_line(meaning).is_empty() => Ok((one_line(label), one_line(meaning))),
        _ => Err(format!("--option \"{option}\" needs a label and what it means, as \"<label>: <what it means>\", with \" {COMMENT_MARK}\" after it when the option takes the user's comment")),
    }).collect::<Result<Vec<_>>>()?;
    let recommend = recommend.ok_or(format!("kebbie ask needs --recommend <n>, the option you recommend: {USAGE}"))?;
    let recommend: usize = recommend.trim().parse().ok().filter(|n| (1..=options.len()).contains(n))
        .ok_or(format!("--recommend is the number of an option, 1 to {}, not \"{recommend}\"", options.len()))?;
    Ok(Asked { text, options, recommend, comment })
}

// A note's mtime in whole milliseconds: an f64 read back from JSON can differ in its last digit, which would show as a change.
pub fn millis(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}

// The question's own log line; the task's report beside it puts the task under Needs you.
pub fn record(id: &str, at: u64, from: &str, asked: &Asked, plan: Option<&str>, plan_at: Option<i64>) -> Value {
    let options: Vec<Value> = asked.options.iter().enumerate().map(|(index, (label, meaning))| json!({ "label": label, "meaning": meaning, "comment": asked.comment.contains(&index) })).collect();
    json!({
        "id": id, "at": at, "from": from, "to": USER_LABEL, "text": asked.text, "state": "asked",
        "question": { "options": options, "recommend": asked.recommend, "plan": plan, "plan_at_ms": plan_at },
    })
}

// The task may change or delete its plan file; the user reads the plan as it was asked. kebbie's own plans/ file is moved rather than copied, so it is stored once.
pub fn keep_plan(source: &Path, state: &Path, me: &str, id: &str) -> Result<PathBuf> {
    let dir = state.join("plans");
    crate::state::private_dir(&dir)?;
    let kept = dir.join(format!("{me}-{id}.md"));
    let own = source.parent().and_then(|parent| parent.canonicalize().ok()) == dir.canonicalize().ok();
    if own {
        fs::rename(source, &kept).map_err(|error| format!("{}: {error}", source.display()))?;
    } else {
        crate::state::write(&kept, fs::read(source).map_err(|error| format!("{}: {error}", source.display()))?)?;
    }
    Ok(kept)
}

// "vault:Projects/x" names the note Projects/x.md; anything else is a file, kept as a copy.
pub fn plan_reference(plan: &str, cwd: &Path, state: &Path, me: &str, id: &str) -> Result<String> {
    let plan = plan.trim();
    match plan.strip_prefix(VAULT_PLAN) {
        Some(key) => {
            let key = key.trim().trim_start_matches('/');
            if key.is_empty() {
                return Err("kebbie ask --plan vault:<path> needs the note's path in the vault, as vault:Projects/<note>.md".to_string());
            }
            Ok(format!("{VAULT_PLAN}{key}{}", if key.ends_with(".md") { "" } else { ".md" }))
        }
        None => keep_plan(&cwd.join(plan), state, me, id).map(|copy| copy.display().to_string()),
    }
}

// A vault plan is the living note, so the board says when it changed after it was asked; a file plan is kept as asked and never changes.
pub fn plan_changed(question: &Question) -> bool {
    let Ok(index) = crate::vault::Index::open() else { return false };
    plan_changed_in(question, |key| index.changed_at(key))
}

fn plan_changed_in(question: &Question, changed_at: impl Fn(&str) -> Option<f64>) -> bool {
    let Some(key) = question.plan.as_deref().and_then(|plan| plan.strip_prefix(VAULT_PLAN)) else { return false };
    matches!((question.plan_at, changed_at(key).map(millis)), (Some(asked), Some(now)) if now != asked)
}

// The plan's markdown: a vault note's body from the local vault index, else read through the vault command, or the copy of the file it was asked with.
pub fn plan_text(question: &Question) -> Option<String> {
    let plan = question.plan.as_deref()?;
    match plan.strip_prefix(VAULT_PLAN) {
        Some(key) => vault_text(key),
        None => fs::read_to_string(plan).ok(),
    }
}

// A vault note's markdown: the local index first, else the vault server.
pub fn vault_text(key: &str) -> Option<String> {
    crate::vault::Index::open().ok().and_then(|index| index.body(key)).or_else(|| read_plan(crate::vault_cli::cli().as_ref(), key, Instant::now()))
}

const READ_RETRY: Duration = Duration::from_secs(60);

// The board asks for the plan every few seconds until it has it, so a refused read waits READ_RETRY before the vault command runs again.
fn read_plan(cli: Option<&crate::vault_cli::Cli>, key: &str, now: Instant) -> Option<String> {
    static REFUSED: std::sync::Mutex<Vec<(String, Instant)>> = std::sync::Mutex::new(Vec::new());
    let mut refused = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refused.retain(|(_, at)| now.saturating_duration_since(*at) < READ_RETRY);
    if refused.iter().any(|(held, _)| held == key) {
        return None;
    }
    let body = cli?.read_body(key).ok();
    if body.is_none() {
        refused.push((key.to_string(), now));
    }
    body
}

// Questions waiting on the user, oldest first: a task's later question, its end, its answer, a report of it other than needs-you, or a turn a prompt began in it settles one, though a mock stays through the lead's and kebbie's turns while the user comments, and the user's own words in the pane answer it; a restart question waits only while kebbie still tracks its session.
pub fn open(messages: &[Message], prompted: impl Fn(&str) -> Option<u64>) -> Vec<&Message> {
    let mut open: Vec<&Message> = Vec::new();
    for message in messages {
        if message.ended {
            open.retain(|question| question.from != message.to);
        } else if let Some(question) = &message.question {
            open.retain(|earlier| earlier.from != message.from || earlier.about != message.about);
            if !question.answered {
                open.push(message);
            }
        }
    }
    open.retain(|question| match question.question.as_ref().and_then(|asked| asked.relayed) {
        Some(relayed) => relay_open(messages, question, relayed, &prompted),
        None => still_asking(messages, question) && (is_mock(question) || prompted(&question.from).is_none_or(|at| at <= question.at)),
    });
    let restarts = std::cell::OnceCell::new();
    open.retain(|question| question.kind.as_deref() != Some(crate::restart::QUESTION_KIND) || restarts.get_or_init(crate::restart::waiting_questions).contains(&question.id));
    open
}

fn is_mock(question: &Message) -> bool {
    question.question.as_ref().is_some_and(|asked| asked.mock.is_some())
}

// The user's words typed into the task's pane while its own question waits are their answer, kept as one, so no push waits on a question the board no longer shows; a key is filled in only on the board.
pub fn answered_in_pane(dir: &Path, me: &str, words: &str, sessions: &dyn Fn() -> Vec<peers::Session>) -> Result<bool> {
    let waiting = |messages: &[Message]| open(messages, |address| report::prompted_in(dir, address)).into_iter().find(|question| question.from == me && question.kind.is_none() && !relayed(question)).cloned();
    if waiting(&messages::load_in(dir)).is_none() {
        return Ok(false);
    }
    let _lock = Lock::take_in(dir, true)?;
    let Some(question) = waiting(&messages::load_in(dir)) else { return Ok(false) };
    let question = &question;
    let title = crate::plan_brief::title(&question.text);
    let text = format!("The user's answer to \"{title}\", typed into your pane in their own words: {}", words.trim());
    messages::append_in(dir, &json!({ "id": messages::new_id("answer"), "at": messages::now(), "from": USER_LABEL, "to": me, "text": text, "state": "delivered", "via": "pane", "about": question.id, "kind": "answer" }), messages::ROTATE_BYTES)?;
    messages::append_in(dir, &json!({ "id": question.id, "at": messages::now(), "state": "answered" }), messages::ROTATE_BYTES)?;
    messages::copy_to_lead_in(dir, me, &format!("{me} asked \"{title}\"; the user answered in its pane: {}", words.trim()), None, &sessions())?;
    crate::hub::notices::settle_at(dir, crate::hub::notices::Subject::Question, me);
    crate::phase::record(dir, me, "answer", &crate::phase::Event::Answered);
    Ok(true)
}

// The ask's own needs-you report comes before the question in the log, so any report after it is a later one.
fn still_asking(messages: &[Message], question: &Message) -> bool {
    messages.iter().skip_while(|message| message.id != question.id).skip(1)
        .filter(|message| message.from == question.from)
        .filter_map(|message| message.report.as_ref())
        .all(|report| report.state == "needs-you")
}

// A question the lead marked answered stays tappable through the turn its relay starts: a report other than needs-you, or a turn begun after that turn's report, closes it; a report in the mark's own second is the asking turn's, not the relay's.
fn relay_open(messages: &[Message], question: &Message, relayed: u64, prompted: &impl Fn(&str) -> Option<u64>) -> bool {
    let mut reports = messages.iter().filter(|message| message.from == question.from && message.at > relayed).filter_map(|message| Some((message.at, message.report.as_ref()?)));
    let Some((ended, first)) = reports.next() else { return true };
    first.state == "needs-you" && reports.all(|(_, report)| report.state == "needs-you") && prompted(&question.from).is_none_or(|at| at <= ended)
}

// The task's latest question, closed before the user answered while every report since kept it needs-you: that needs-you points the user at nothing to answer.
pub fn dropped<'a>(messages: &'a [Message], me: &str, open: &[&Message]) -> Option<&'a Message> {
    let last = messages.iter().rev().find(|message| message.from == me && message.question.is_some())?;
    let unanswered = last.question.as_ref().is_some_and(|question| !question.answered);
    (unanswered && !open.iter().any(|question| question.id == last.id) && still_asking(messages, last)).then_some(last)
}

pub fn dropped_said(question: &Message) -> String {
    let plan = if question.question.as_ref().is_some_and(|asked| asked.plan.is_some()) { " --plan" } else { "" };
    format!(" Your question \"{}\" no longer waits on the board: a turn that began in your pane closed it before the user answered, so this report leaves them nothing to answer. If it still waits on the user, ask it again with kebbie ask{plan}.", crate::plan_brief::title(&question.text))
}

// The open question that holds a task's messages; one the lead marked answered lets its relay through, and a mock holds nothing, so kebbie's threads from it reach the task while the user comments.
// A lead's own question never holds what is delivered to it: the board shows it open, and the lead keeps hearing its tasks.
pub fn holding<'a>(open: &[&'a Message], address: &str) -> Option<&'a str> {
    if peers::is_lead_label(address) {
        return None;
    }
    open.iter().find(|question| question.from == address).filter(|question| question.question.as_ref().is_none_or(|asked| asked.relayed.is_none() && asked.mock.is_none())).map(|question| question.id.as_str())
}

pub fn relayed(message: &Message) -> bool {
    message.question.as_ref().is_some_and(|question| question.relayed.is_some())
}

// The task's latest question and its latest plan question, whichever nobody answered, marked answered or decided, though a later report or turn closed it on the board: a push the user did not ask for waits on it.
pub fn unanswered_of<'a>(messages: &'a [Message], address: &str) -> Option<&'a Message> {
    let since = messages.iter().rposition(|message| message.ended && message.to == address).map_or(0, |at| at + 1);
    let asked: Vec<&Message> = messages[since..].iter().filter(|message| message.from == address && message.question.is_some()).collect();
    let plan = asked.iter().rev().find(|message| message.question.as_ref().is_some_and(|question| question.plan.is_some()));
    let settled = |question: &Message| messages.iter().any(|message| message.about.as_deref() == Some(question.id.as_str()) && message.to == address);
    [asked.last(), plan].into_iter().flatten().copied().find(|message| message.question.as_ref().is_some_and(|question| !question.answered && question.relayed.is_none()) && !settled(message))
}

#[derive(Debug, PartialEq)]
pub enum Waiting {
    OnBoard(String),
    OffBoard { title: String, ask: String },
}

// The task's own question a ready report must wait on: one the board shows, or one that left it unanswered and so holds the push unseen.
pub fn waiting_on(messages: &[Message], me: &str) -> Option<Waiting> {
    if let Some(question) = open_now(messages).into_iter().find(|question| question.from == me && !relayed(question)) {
        return Some(Waiting::OnBoard(crate::plan_brief::title(&question.text).to_string()));
    }
    let question = unanswered_of(messages, me)?;
    let asked = question.question.as_ref()?;
    let ask = match (&asked.plan, &asked.mock) {
        (Some(_), _) => "kebbie ask --plan".to_string(),
        (None, Some(url)) => format!("kebbie ask --mock {url}"),
        (None, None) => "kebbie ask".to_string(),
    };
    Some(Waiting::OffBoard { title: crate::plan_brief::title(&question.text).to_string(), ask })
}

// What a push by kebbie or the lead waits on: the task's own question nobody settled, or kebbie's open question about the task, on its review or an obstacle.
pub fn push_waits_on<'a>(messages: &'a [Message], address: &str) -> Option<&'a Message> {
    unanswered_of(messages, address).or_else(|| open_now(messages).into_iter().find(|question| kebbies_about(question, address)))
}

pub fn open_now(messages: &[Message]) -> Vec<&Message> {
    open(messages, report::prompted)
}

pub fn text(message: &Message) -> String {
    let Some(question) = &message.question else { return message.text.clone() };
    let mut lines = vec![message.text.clone()];
    for (index, (label, meaning)) in question.options.iter().enumerate() {
        let recommended = if index + 1 == question.recommend { " (recommended)" } else { "" };
        lines.push(format!("{}. {label}{recommended}: {meaning}{}", index + 1, takes(&question.comment, index)));
    }
    if let Some(plan) = &question.plan {
        lines.push(format!("plan: {plan}"));
    }
    lines.join("\n")
}

const TAKES_COMMENT: &str = " (with the user's comment)";

fn takes(comment: &[usize], index: usize) -> &'static str {
    if comment.contains(&index) { TAKES_COMMENT } else { "" }
}

fn options_line(question: &Question) -> String {
    question.options.iter().enumerate()
        .map(|(index, (label, meaning))| format!("{label}{}: {meaning}{}{}", if index + 1 == question.recommend { " (recommended)" } else { "" }, takes(&question.comment, index), if question.images.iter().any(|(option, _)| *option == Some(index)) { " (with a picture)" } else { "" }))
        .collect::<Vec<_>>().join("; ")
}

// The lead's copy of a new question: it settles a method question itself, and while the user is away keeps one of intent for them.
pub fn question_copy(message: &Message, away: bool) -> String {
    let Some(question) = &message.question else { return message.text.clone() };
    let plan = question.plan.as_ref().map(|plan| format!(" The plan: {plan}.")).unwrap_or_default();
    let then = if let Some(what) = users_alone(message) {
        let keep = if away && question.mock.is_none() { format!(" The user is away: keep it for them with kebbie defer {}.", message.from) } else { String::new() };
        format!(" It is {what}, the user's alone, never yours to decide: in a discussion about it, answer what they ask and leave it open; when their message decides it, pass their words on with kebbie answered {from} --asked \"<their words deciding it, verbatim>\" \"<your reading>\".{keep}", from = message.from)
    } else if away {
        format!(" The user is away: settle a question of method with kebbie decide {from} \"<answer>\", and keep one of intent for them with kebbie defer {from}.", from = message.from)
    } else {
        format!(" A question of method you settle with kebbie decide {from} \"<answer>\"; one of intent the user answers on the board.", from = message.from)
    };
    if question.mock.is_some() {
        return format!("{from} shows the user a mock to comment in: {} It waits as {} under the task until the user calls it done, on the board or in your chat; feedback they give you on it goes to the task with kebbie tell {from} and leaves it open.{then}", message.text, crate::mock::TITLE, from = message.from);
    }
    format!("{} asks the user: {} Options: {}.{plan}{then}", message.from, message.text, options_line(question))
}

pub fn answer_text(message: &Message, choice: Option<usize>, comment: &str) -> Result<String> {
    let question = message.question.as_ref().ok_or("That message is not a question")?;
    let comment = comment.trim();
    match choice {
        Some(index) => {
            let (label, meaning) = question.options.get(index).ok_or_else(|| format!("The question has {} options; there is no option {}", question.options.len(), index + 1))?;
            if comment.is_empty() && question.comment.contains(&index) {
                return Err(format!("{label} takes the user's comment; write it before sending"));
            }
            let comment = if comment.is_empty() { String::new() } else { format!(" Their comment: {comment}") };
            Ok(format!("The user's answer to \"{}\": {label} ({meaning}).{comment}", crate::plan_brief::title(&message.text)))
        }
        None if comment.is_empty() => Err("An answer needs an option or the user's own words".to_string()),
        None => Ok(format!("The user's answer to \"{}\", in their own words: {comment}", crate::plan_brief::title(&message.text))),
    }
}

fn answer_copy(message: &Message, choice: Option<usize>, comment: &str, caller: &crate::permit::Caller) -> String {
    let picked = choice.and_then(|index| message.question.as_ref()?.options.get(index)).map(|(label, _)| label.clone());
    let comment = comment.trim();
    let answered = match (picked, comment.is_empty()) {
        (Some(label), true) => label,
        (Some(label), false) => format!("{label}, with the comment: {comment}"),
        (None, _) => format!("in their own words: {comment}"),
    };
    let place = match caller {
        crate::permit::Caller::Hub { name, .. } => format!("from {name}"),
        _ => "on the board".to_string(),
    };
    format!("{} asked \"{}\"; the user answered {place}: {answered}", message.from, crate::plan_brief::title(&message.text))
}

#[derive(Debug, PartialEq)]
pub enum Unanswered {
    NotAllowed(String),
    Settled(String),
    Invalid(String),
    Failed(String),
}

impl From<String> for Unanswered {
    fn from(error: String) -> Unanswered {
        Unanswered::Failed(error)
    }
}

impl From<Unanswered> for String {
    fn from(unanswered: Unanswered) -> String {
        match unanswered {
            Unanswered::NotAllowed(text) | Unanswered::Settled(text) | Unanswered::Invalid(text) | Unanswered::Failed(text) => text,
        }
    }
}

// The board's answer to a question: the task gets it as a message from the user, the question closes, and the lead gets a one-line copy.
pub fn answer(id: &str, choice: Option<usize>, comment: &str) -> Result<String> {
    answer_as(&crate::permit::Caller::User, id, choice, comment).map_err(String::from)
}

// Only the user answers, at the board or through the hub; the hub answers a task's or a plan's question, never a restart's or a review's.
pub fn answer_as(caller: &crate::permit::Caller, id: &str, choice: Option<usize>, comment: &str) -> std::result::Result<String, Unanswered> {
    let (said, heard) = answer_heard(caller, id, choice, comment)?;
    if let Some(message) = heard {
        to_fault_watcher(&message, choice, comment);
    }
    Ok(said)
}

fn through(caller: &crate::permit::Caller) -> crate::secrets::Through {
    if matches!(caller, crate::permit::Caller::User) { crate::secrets::Through::Board } else { crate::secrets::Through::Answer }
}

// A key a phone sealed to this machine alone, for an open or just-closed question that asks for it; it never passes through answer_text, the transcript or the fault watcher.
pub fn fill_in_sealed(id: &str, value: &str) -> std::result::Result<String, Unanswered> {
    let sessions = peers::sessions().unwrap_or_default();
    let _lock = Lock::take(true)?;
    let messages = messages::load();
    let open = open_now(&messages);
    let (message, late) = match open.iter().copied().find(|question| question.id == id) {
        Some(message) => (message, false),
        None => {
            let message = closed_unanswered(&messages, id).ok_or_else(|| Unanswered::Settled("That question no longer waits for an answer".to_string()))?;
            if closed_by(&messages, message, report::prompted) == Closed::Ended {
                messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" }))?;
                return Err(Unanswered::Settled(crate::notice::Notice::new(crate::notice::Tone::NotNow, "Not set: its task ended before you filled it in").detail("task", &message.from).to_string()));
            }
            (message, true)
        }
    };
    if message.kind.as_deref() != Some(crate::secrets::KIND) {
        return Err(Unanswered::Invalid("That question asks for no key".to_string()));
    }
    let said = crate::secrets::answer(message, Some(crate::secrets::FILL_IN), value, &sessions, crate::secrets::Through::Sealed, late)?;
    crate::phase::record(&state_dir()?, &message.from, "answer", &crate::phase::Event::Answered);
    Ok(said)
}

// Each answer names the question the fault watcher hears it on, so no branch can leave the watcher out by returning early.
fn answer_heard(caller: &crate::permit::Caller, id: &str, choice: Option<usize>, comment: &str) -> std::result::Result<(String, Option<Message>), Unanswered> {
    use crate::permit::Caller;
    let hub = matches!(caller, Caller::Hub { .. });
    if !matches!(caller, Caller::User) && !hub {
        return Err(Unanswered::NotAllowed(format!("answering the user's question is the user's call; {} cannot", crate::permit::describe(caller))));
    }
    if crate::kebbie_questions::is_ours(id) {
        return crate::kebbie_questions::answer_as(caller, id, choice, comment).map(|said| (said, None)).map_err(Unanswered::Invalid);
    }
    let sessions = peers::sessions().unwrap_or_default();
    let _lock = Lock::take(true)?;
    let messages = messages::load();
    let open = open_now(&messages);
    let Some(message) = open.iter().copied().find(|question| question.id == id) else {
        return answer_late(&messages, id, choice, comment, &sessions, caller);
    };
    let local = [Some(crate::restart::QUESTION_KIND), Some(crate::review::QUESTION_KIND)].contains(&message.kind.as_deref());
    if hub && local {
        return Err(Unanswered::NotAllowed("A restart or review question waits for the user at the machine; answer it on the board".to_string()));
    }
    if message.kind.as_deref() == Some(crate::restart::QUESTION_KIND) {
        let session = message.about.clone().ok_or_else(|| Unanswered::Failed("That restart question names no session".to_string()))?;
        let yes = choice == Some(0);
        if choice.is_none() {
            return Err(Unanswered::Invalid("Answer the restart question with yes or no".to_string()));
        }
        messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" }))?;
        drop(_lock);
        return Ok((crate::restart::answer(&session, yes)?, None));
    }
    if message.kind.as_deref() == Some(crate::review::QUESTION_KIND) {
        let message = (*message).clone();
        drop(_lock);
        return Ok((crate::review::answer_question(&message, choice, comment)?, Some(message)));
    }
    if message.kind.as_deref() == Some(crate::obstacle::QUESTION_KIND) {
        let message = (*message).clone();
        drop(_lock);
        return Ok((crate::obstacle::answer_question(&message, choice, comment, caller).map_err(Unanswered::Invalid)?, Some(message)));
    }
    if message.kind.as_deref() == Some(crate::faults::question::QUESTION_KIND) {
        return Err(Unanswered::NotAllowed("The fault watcher's questions go to the lead, which asks them in its chat; this one moves there within minutes".to_string()));
    }
    if message.kind.as_deref() == Some(crate::secrets::KIND) {
        let said = crate::secrets::answer(message, choice, comment, &sessions, through(caller), false)?;
        crate::phase::record(&state_dir()?, &message.from, "answer", &crate::phase::Event::Answered);
        return Ok((said, None));
    }
    let text = answer_text(message, choice, comment).map_err(Unanswered::Invalid)?;
    let told = match sessions.iter().find(|session| session.address == message.from) {
        Some(task) => {
            let sent = messages::send_locked(USER_LABEL, &[task], &text, &sessions, Some(id), Some("answer"))?.join(" ");
            crate::phase::record(&state_dir()?, &message.from, "answer", &crate::phase::Event::Answered);
            sent
        }
        None => {
            messages::hold_for(USER_LABEL, &message.from, &text, Some(id), Some("answer"))?;
            messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" }))?;
            format!("{} has no session now; held, and delivered when it runs.", message.from)
        }
    };
    messages::copy_to_lead_locked(&message.from, &answer_copy(message, choice, comment, caller), None, &sessions)?;
    crate::hub::notices::settle(crate::hub::notices::Subject::Question, &message.from);
    Ok((crate::notice::Notice::new(crate::notice::Tone::Done, "Answered").next(told).detail("task", &message.from).to_string(), Some((*message).clone())))
}

// kebbie's own question about a task, on its review or one of its obstacles, which shows and is answered under that task.
pub fn kebbies_about(message: &Message, address: &str) -> bool {
    message.about.as_deref() == Some(&crate::review::question_about(address)) || crate::obstacle::is_question_of(message.about.as_deref(), address)
}

// The open questions no task's row carries; the board's Needs you counts them and kebbie next lists them from this one list, so a question is never counted where nothing shows it.
pub fn without_row<'a>(questions: &'a [Message], items: &[crate::status::Item]) -> Vec<&'a Message> {
    let addresses: Vec<String> = items.iter().map(|item| peers::address(&item.name, &item.place)).collect();
    questions.iter().filter(|question| !addresses.iter().any(|address| question.from == *address || kebbies_about(question, address))).collect()
}

// The task a question shows under on the board and the phone: its asker's, or for kebbie's own question on a task's review or obstacle that task's.
pub fn shown_under(id: &str) -> Option<String> {
    let message = messages::load().into_iter().find(|message| message.id == id && message.question.is_some())?;
    Some(task_of(&message))
}

fn task_of(message: &Message) -> String {
    let about = message.about.as_deref();
    let task = match message.kind.as_deref() {
        Some(crate::obstacle::QUESTION_KIND) => crate::obstacle::task_of(about),
        Some(crate::review::QUESTION_KIND) => about.and_then(|about| about.strip_prefix(crate::review::QUESTION_KIND)?.strip_prefix(':')),
        _ => None,
    };
    task.map_or_else(|| message.from.clone(), str::to_string)
}

fn to_fault_watcher(message: &Message, choice: Option<usize>, comment: &str) {
    let picked = choice.and_then(|index| message.question.as_ref()?.options.get(index)).map(|(label, _)| label.as_str());
    crate::faults::capture::board_answer(&task_of(message), &message.text, picked, comment);
}

#[derive(Debug, PartialEq)]
enum Closed {
    Ended,
    Newer { open: bool },
    Turn,
}

fn closed_by(messages: &[Message], question: &Message, prompted: impl Fn(&str) -> Option<u64>) -> Closed {
    let after = messages.iter().skip_while(|message| message.id != question.id).skip(1);
    for message in after {
        if message.ended && message.to == question.from {
            return Closed::Ended;
        }
        if message.question.is_some() && message.from == question.from && message.about == question.about {
            return Closed::Newer { open: open(messages, &prompted).iter().any(|open| open.id == message.id) };
        }
    }
    Closed::Turn
}

fn closed_before(closed: &Closed) -> &'static str {
    match closed {
        Closed::Newer { .. } => "(The question had already closed when the user answered it on the board, since you asked a newer one; act on it if it still applies.)",
        _ => "(The question had already closed when the user answered it on the board, since a new turn started in your pane; act on it if it still applies.)",
    }
}

// A task's question nobody has answered yet, though it no longer waits on the board; a restart, review, obstacle or fault watcher question's answer means nothing once it has closed.
fn closed_unanswered<'a>(messages: &'a [Message], id: &str) -> Option<&'a Message> {
    messages.iter().find(|message| message.id == id && message.question.as_ref().is_some_and(|question| !question.answered))
        .filter(|message| ![Some(crate::restart::QUESTION_KIND), Some(crate::review::QUESTION_KIND), Some(crate::obstacle::QUESTION_KIND), Some(crate::faults::question::QUESTION_KIND)].contains(&message.kind.as_deref()))
}

// The caller holds the lock. A turn that starts in the task's pane, or a newer question, closes a question, so an answer given on the board a moment later is delivered as the user's word rather than lost; a task that ended gets nothing.
fn answer_late(messages: &[Message], id: &str, choice: Option<usize>, comment: &str, sessions: &[peers::Session], caller: &crate::permit::Caller) -> std::result::Result<(String, Option<Message>), Unanswered> {
    let message = closed_unanswered(messages, id).ok_or_else(|| Unanswered::Settled("That question no longer waits for an answer".to_string()))?;
    let closed = closed_by(messages, message, report::prompted);
    if closed == Closed::Ended {
        messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" }))?;
        return Err(Unanswered::Settled(crate::notice::Notice::new(crate::notice::Tone::NotNow, "Not sent: its task ended before you answered").detail("task", &message.from).to_string()));
    }
    if message.kind.as_deref() == Some(crate::secrets::KIND) {
        return crate::secrets::answer(message, choice, comment, sessions, through(caller), true).map(|said| (said, None));
    }
    let text = format!("{} {}", answer_text(message, choice, comment).map_err(Unanswered::Invalid)?, closed_before(&closed));
    let told = match sessions.iter().find(|session| session.address == message.from) {
        Some(task) => messages::send_locked(USER_LABEL, &[task], &text, sessions, Some(id), Some("answer"))?.join(" "),
        None => {
            messages::hold_for(USER_LABEL, &message.from, &text, Some(id), Some("answer"))?;
            format!("{} has no session now; held, and delivered when it runs.", message.from)
        }
    };
    messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" }))?;
    messages::copy_to_lead_locked(&message.from, &answer_copy(message, choice, comment, caller), None, sessions)?;
    crate::hub::notices::settle(crate::hub::notices::Subject::Question, &message.from);
    let notice = match closed {
        Closed::Newer { open: true } => crate::notice::Notice::new(crate::notice::Tone::Moving, "Answer held: the task asked a newer question")
            .next(format!("It reaches {} once you answer its newer question.", message.from)),
        Closed::Newer { open: false } => crate::notice::Notice::new(crate::notice::Tone::Done, "Answered, as a message").next(format!("The question had closed when the task asked a newer one. {told}")),
        _ => crate::notice::Notice::new(crate::notice::Tone::Done, "Answered, as a message").next(format!("The question had closed when a turn started in its pane. {told}")),
    };
    Ok((notice.detail("task", &message.from).to_string(), Some(message.clone())))
}

pub fn ask(cwd: &Path, (options, recommend, open_question): (&[&str], Option<&str>, Option<&str>), plan: Option<&str>, mock: Option<&str>, (images, base): (&[&str], &Path), text: &str) -> Result<String> {
    if !images.is_empty() && (plan.is_some() || mock.is_some()) {
        return Err(format!("kebbie ask {} takes no {}: a plan shows its pictures in its note, a mock in itself", if plan.is_some() { "--plan" } else { "--mock" }, crate::question_images::FLAG));
    }
    let asked = match mock {
        Some(_) if !options.is_empty() || recommend.is_some() || plan.is_some() => return Err("kebbie ask --mock takes no --option, --recommend or --plan: its one answer is Done, and the user comments in the mock itself".to_string()),
        Some(url) => crate::mock::asked(url, text)?,
        None => parse(options, recommend, plan.is_some(), text)?,
    };
    let images = crate::question_images::parse(images, asked.options.len(), base)?;
    let me = peers::me(cwd).filter(|me| me != LEAD_LABEL).ok_or_else(|| peers::not_its_session(cwd).unwrap_or_else(|| "kebbie ask runs in a task's worktree".to_string()))?;
    crate::discussion::holds(&me)?;
    let sessions = peers::sessions().unwrap_or_default();
    let _lock = Lock::take(true)?;
    if open_now(&messages::load()).iter().any(|question| question.from == me && !relayed(question) && !(mock.is_some() && is_mock(question))) {
        return Err("Your earlier question still waits for the user; one question at a time, so stop your turn and wait for the answer.".to_string());
    }
    let project = crate::projects::of_lead(&me).and_then(|name| crate::projects::load(&state_dir().ok()?, name));
    let asking = crate::project_questions::Asking { me: &me, open_question, plan: plan.is_some(), mock: mock.is_some() };
    let history = if project.is_some() { messages::load_with_rotated_in(&state_dir()?) } else { Vec::new() };
    let settles = crate::project_questions::check(&asking, project.as_ref(), &history, &vault_text)?;
    let at = messages::now();
    let plan = plan.map(|plan| plan_reference(plan, cwd, &state_dir()?, &me, &messages::new_id("plan"))).transpose()?;
    let id = messages::new_id("question");
    let kept = if images.is_empty() { Vec::new() } else { crate::question_images::keep(&state_dir()?, &id, &images)? };
    let next = match (&plan, mock) {
        (Some(_), _) => format!("read and approve the plan: {}", asked.title()),
        (None, Some(_)) => format!("review the mock, comment in it, and call it done: {}", asked.text),
        (None, None) => format!("answer: {}", asked.text),
    };
    let report = Report { state: "needs-you".to_string(), next, head: None, after: Vec::new() };
    messages::log_report(&me, &report, &format!("asked the user: {}", asked.title()))?;
    crate::phase::record(&state_dir()?, &me, "ask", &crate::phase::Event::Asked);
    report::show_in_sidebar(&report);
    let plan_at = plan.as_deref().and_then(|plan| plan.strip_prefix(VAULT_PLAN)).and_then(|key| crate::vault::Index::open().ok()?.changed_at(key)).map(millis);
    let mut record = record(&id, at, &me, &asked, plan.as_deref(), plan_at);
    if let Some(url) = mock {
        record["question"]["mock"] = json!(url.trim());
    }
    if let Some(settles) = settles {
        record["question"]["open_question"] = json!(settles);
    }
    if !kept.is_empty() {
        record["question"]["images"] = json!(kept.iter().map(|(option, path)| json!({ "option": option, "path": path })).collect::<Vec<_>>());
    }
    messages::append(&record)?;
    let message = messages::fold(&record.to_string()).remove(0);
    messages::copy_to_lead_locked(&me, &question_copy(&message, crate::permit::away_since().is_some()), Some(&id), &sessions)?;
    let (event, said) = if crate::routines::found(&me, asked.title()) { (crate::notify::Event::RoutineFindings, "found and asks") } else { (crate::notify::Event::Question, "asks") };
    crate::notify::send(cwd, &crate::notify::Notice::from(event, &me, format!("{me} {said}: {}", asked.title())));
    crate::hub::notices::send(&question_notice(&me, &asked, plan.is_some()), None);
    if mock.is_some() {
        return Ok(format!("The mock waits for the user on the board as {}: they comment in it, and kebbie's keeper sends you each new or changed thread as a message from kebbie; read it with read_comments, revise and republish the mock, reply in the thread and resolve it. Their Done arrives as a message from the user, [from {USER_LABEL}]. Stop your turn now.", crate::mock::TITLE));
    }
    let pictures = match images.len() {
        0 => String::new(),
        1 => "\nIts picture shows beside the options on the board.".to_string(),
        count => format!("\nIts {count} pictures show beside the options on the board."),
    };
    Ok(format!(
        "Asked the user; the question waits for them on the board:\n{}\n{}{pictures}\nStop your turn now, with this question in one line as your last words; the answer arrives as a message from the user, [from {USER_LABEL}].",
        asked.text, options_text(&asked),
    ))
}

// A key the task needs: the user fills it in on the board, and the task hears only that it is set.
pub fn ask_secret(cwd: &Path, name: &str, why: &str) -> Result<String> {
    use crate::secrets;
    let name = secrets::check_name(name)?;
    let why = one_line(why);
    if why.is_empty() {
        return Err(format!("kebbie ask {} {name} needs one line on what the key is for: kebbie ask {} {name} \"<what it is for>\"", secrets::FLAG, secrets::FLAG));
    }
    let me = peers::me(cwd).filter(|me| me != LEAD_LABEL).ok_or_else(|| peers::not_its_session(cwd).unwrap_or_else(|| "kebbie ask runs in a task's worktree".to_string()))?;
    let sessions = peers::sessions().unwrap_or_default();
    if sessions.iter().any(|session| session.address == me && session.agent == Some(crate::agent::Agent::Codex)) {
        return Err(format!("kebbie ask {} reaches a Claude task's commands through Claude Code's env file, which Codex has none of; ask the user to set {name} another way", secrets::FLAG));
    }
    let file = secrets::file_in(&crate::tasks::task_tmp(cwd)?);
    let _lock = Lock::take(true)?;
    if open_now(&messages::load()).iter().any(|question| question.from == me && !relayed(question)) {
        return Err("Your earlier question still waits for the user; one question at a time, so stop your turn and wait for the answer.".to_string());
    }
    let asked = Asked { text: format!("Fill in {name}: {why}"), options: secrets::OPTIONS.iter().map(|(label, meaning)| (label.to_string(), meaning.to_string())).collect(), recommend: 1, comment: vec![secrets::FILL_IN] };
    let id = messages::new_id("question");
    let report = Report { state: "needs-you".to_string(), next: format!("fill in {name} on the board: {why}"), head: None, after: Vec::new() };
    messages::log_report(&me, &report, &format!("asked the user: {}", asked.text))?;
    crate::phase::record(&state_dir()?, &me, "ask", &crate::phase::Event::Asked);
    report::show_in_sidebar(&report);
    let mut record = record(&id, messages::now(), &me, &asked, None, None);
    record["kind"] = json!(secrets::KIND);
    record["question"]["secret"] = json!({ "name": name, "file": file.to_string_lossy() });
    messages::append(&record)?;
    let message = messages::fold(&record.to_string()).remove(0);
    messages::copy_to_lead_locked(&me, &format!("{me} asks the user to fill in {name} on the board ({why}). Only the user fills in a key; leave this question to them."), Some(&id), &sessions)?;
    crate::notify::send(cwd, &crate::notify::Notice::from(crate::notify::Event::Question, &me, format!("{me} asks: {}", message.text)));
    crate::hub::notices::send(&question_notice(&me, &asked, false), None);
    Ok(format!("Asked the user to fill in {name} on the board. Stop your turn now; the answer arrives as a message from the user, [from {USER_LABEL}], saying only whether {name} is set, never its value. Once set, read it as ${name} in your commands and never print it."))
}

pub fn question_notice(address: &str, asked: &Asked, plan: bool) -> crate::hub::notices::About {
    let recommended = asked.options.get(asked.recommend.wrapping_sub(1)).filter(|_| !plan).map(|(label, meaning)| format!("{label}: {meaning}"));
    crate::hub::notices::About::Question { address: address.to_string(), text: asked.title().to_string(), recommended }
}

fn options_text(asked: &Asked) -> String {
    asked.options.iter().enumerate()
        .map(|(index, (label, meaning))| format!("  {}. {label}{}: {meaning}{}", index + 1, if index + 1 == asked.recommend { " (recommended)" } else { "" }, takes(&asked.comment, index)))
        .collect::<Vec<_>>().join("\n")
}

fn of_task(question: &Message, to: &str) -> bool {
    question.from == to || question.from.split_once('@').is_some_and(|(task, _)| task == to)
}

// For a question the user settled elsewhere, in the task's Space or through the lead: it stays tappable until the task's turn on that answer is over.
pub fn answered(to: &str, answer: &str, asked: Option<&str>) -> Result<String> {
    let caller = crate::permit::caller();
    let word = if caller == crate::permit::Caller::Lead && !answer.trim().is_empty() { crate::word::live()? } else { None };
    let sessions = peers::sessions().unwrap_or_default();
    let dir = state_dir()?;
    let _lock = Lock::take_in(&dir, true)?;
    let said = answered_in(&dir, &caller, to, (answer, asked), word.as_ref(), &mut |question, text| tell_answer(question, text, &sessions))?;
    if word.is_some() {
        crate::word::lift(caller, "answered")?;
    }
    Ok(said)
}

fn tell_answer(question: &Message, text: &str, sessions: &[peers::Session]) -> Result<String> {
    let told = match sessions.iter().find(|session| session.address == question.from) {
        Some(task) => messages::send_locked(USER_LABEL, &[task], text, sessions, Some(&question.id), Some("answer"))?.join(" "),
        None => {
            messages::hold_for(USER_LABEL, &question.from, text, Some(&question.id), Some("answer"))?;
            messages::append(&json!({ "id": question.id, "at": messages::now(), "state": "answered" }))?;
            format!("{} has no session now; held, and delivered when it runs.", question.from)
        }
    };
    crate::phase::record(&state_dir()?, &question.from, "answer", &crate::phase::Event::Answered);
    crate::hub::notices::settle(crate::hub::notices::Subject::Question, &question.from);
    Ok(told)
}

// What the task reads when the lead passes on the user's chat answer: the user's own words beside the lead's reading of them.
fn chat_answer_text(question: &Message, word: &str, asked: Option<&str>, reading: &str) -> String {
    let deciding = asked.map(|quote| format!(" Their words deciding it: \"{}\".", quote.trim())).unwrap_or_default();
    format!("The user's answer to \"{}\", given in the lead's chat: \"{}\".{deciding} The lead reads it as: {reading}", crate::plan_brief::title(&question.text), word.trim())
}

// The user and the lead settle any question; a task only its own, so no session hides another's question from the user; a project lead its own, by writing down the answer the user gave it in its chat; the lead, while the user's word in its chat is live, passes that word on as the user's answer.
fn answered_in(dir: &Path, caller: &crate::permit::Caller, to: &str, (answer, asked): (&str, Option<&str>), word: Option<&crate::word::Word>, send: &mut dyn FnMut(&Message, &str) -> Result<String>) -> Result<String> {
    use crate::permit::Caller;
    let own = match caller {
        Caller::User | Caller::Lead => None,
        Caller::Task(address) => Some(address.clone()),
        Caller::ProjectLead(project) => Some(crate::projects::lead_address(project)),
        Caller::Agent | Caller::Sandboxed | Caller::LeadSandboxed | Caller::Hub { .. } | Caller::Keeper => return Err(format!("marking a question answered is the user's or the lead's; {} cannot", crate::permit::describe(caller))),
    };
    let messages = messages::load_in(dir);
    let settled: Vec<&Message> = open_now(&messages).into_iter().filter(|question| of_task(question, to)).collect();
    if let Some(own) = &own && settled.iter().any(|question| &question.from != own) {
        return Err(format!("{own} marks only its own question answered; the user or the lead settles the one from {to}"));
    }
    if settled.is_empty() {
        return Err(format!("No question from \"{to}\" waits for the user; kebbie status --json lists each task's question"));
    }
    if let Caller::ProjectLead(_) = caller {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(format!("Write down what the user answered: kebbie answered {to} \"<their answer, in their words>\""));
        }
        for question in &settled {
            messages::append_in(dir, &json!({ "id": messages::new_id("answer"), "at": messages::now(), "from": USER_LABEL, "to": question.from, "text": answer, "state": "delivered", "via": "chat", "about": question.id, "kind": "answer" }), messages::ROTATE_BYTES)?;
            messages::append_in(dir, &json!({ "id": question.id, "at": messages::now(), "state": "answered" }), messages::ROTATE_BYTES)?;
        }
        return Ok(format!("Closed your question with the user's answer: {answer}"));
    }
    let (heard, relayed): (Vec<&Message>, Vec<&Message>) = settled.into_iter().partition(|question| matches!(caller, Caller::Lead) && word.is_some() && !answer.trim().is_empty() && question.kind.is_none());
    if heard.len() > 1 {
        return Err(format!("{} each have a question open; name one as task@repo, so the user's answer reaches the question it answers", heard.iter().map(|question| question.from.as_str()).collect::<Vec<_>>().join(" and ")));
    }
    let said_now = word.map(|word| word.text.as_str()).unwrap_or_default();
    if let Some(question) = heard.iter().find(|question| users_alone(question).is_some() && !asked.is_some_and(|quote| crate::word::decides(said_now, quote))) {
        let what = users_alone(question).unwrap_or_default();
        return Err(format!("{from}'s question is {what}, which is the user's alone: kebbie passes your reading on as their answer only beside their own words in this turn's message that decide it. Add --asked \"<their words deciding it, verbatim: three words or more, or their whole message when it is shorter>\"; when they only asked about it or discuss it, answer them and leave the question open.", from = question.from));
    }
    let mut told = Vec::new();
    for question in &heard {
        let deciding = asked.filter(|_| users_alone(question).is_some());
        told.push(format!("{}: {}", question.from, send(question, &chat_answer_text(question, said_now, deciding, answer.trim()))?));
    }
    for question in &relayed {
        messages::append_in(dir, &json!({ "id": question.id, "at": messages::now(), "state": "relayed" }), messages::ROTATE_BYTES)?;
    }
    let mut said = Vec::new();
    if !heard.is_empty() {
        said.push(format!("Passed on the user's answer in your chat as theirs, with their words beside your reading, and closed the question on the board ({}).", told.join("; ")));
    }
    if !relayed.is_empty() {
        let from: Vec<&str> = relayed.iter().map(|question| question.from.as_str()).collect();
        let why = if matches!(caller, Caller::Lead) && word.is_none() && !answer.trim().is_empty() { " The user's word in your chat is not live, so their answer is not passed on as theirs; they answer on the board." } else { "" };
        said.push(format!("Marked the question from {} answered through the lead; your kebbie tell now reaches it. The question stays on the board, still the user's to answer, until the task's turn on your message is over or it reports anything but needs-you.{why}", from.join(", ")));
    }
    Ok(said.join(" "))
}

// The lead answers a question of method itself whether or not the user is here; keeping a question for the user's return needs them away.
fn lead_settles(caller: &crate::permit::Caller, away: bool, keep: bool) -> Result<()> {
    if !matches!(caller, crate::permit::Caller::Lead) {
        return Err(format!("only the lead settles a question of method or keeps one for the user; {} cannot", crate::permit::describe(caller)));
    }
    if keep && !away {
        return Err("The user is here: the question already waits for them on the board.".to_string());
    }
    Ok(())
}

// A project's lead settles a question of method only for its own project's task.
fn settles_for(state: &Path, caller: &crate::permit::Caller, from: &str, away: bool) -> Result<()> {
    lead_settles(&crate::permit::for_tasks(state, caller, &[from.to_string()]), away, false)
}

// A question kebbie knows is the user's to settle, whatever the lead reads into their words.
fn users_alone(question: &Message) -> Option<&'static str> {
    let asked = question.question.as_ref()?;
    if asked.plan.is_some() {
        Some("a plan to approve")
    } else if asked.mock.is_some() {
        Some("a mock to review")
    } else if asked.open_question.is_some() {
        Some("a question the project's plan leaves to the user")
    } else {
        None
    }
}

// A bare task name must not pick one half's question when both halves wait on one.
fn open_from(open: &[&Message], to: &str) -> Result<Message> {
    let found: Vec<&&Message> = open.iter().filter(|question| of_task(question, to)).collect();
    match found.as_slice() {
        [] => Err(format!("No question from \"{to}\" waits for the user; kebbie status --json lists each task's question")),
        [question] => Ok((**question).clone()),
        several => Err(format!("{} each have a question open; name one as task@repo", several.iter().map(|question| question.from.as_str()).collect::<Vec<_>>().join(" and "))),
    }
}

// A how-question the lead answers itself: the answer goes to the task as the lead's call, closes the question on the board, and is recorded, for the user's return when they are away.
pub fn decide(to: &str, answer: &str) -> Result<String> {
    if answer.trim().is_empty() {
        return Err("kebbie decide needs the answer: kebbie decide <task> \"<answer>\"".to_string());
    }
    let away = crate::permit::away_since().is_some();
    let caller = crate::permit::caller();
    if !matches!(caller, crate::permit::Caller::ProjectLead(_)) {
        lead_settles(&caller, away, false)?;
    }
    let sessions = peers::sessions()?;
    let dir = state_dir()?;
    let _lock = Lock::take_in(&dir, true)?;
    decide_in(&dir, &caller, away, to, answer, &mut |question, text| {
        let task = sessions.iter().find(|session| session.address == question.from).ok_or_else(|| format!("{} has no session to answer", question.from))?;
        Ok(messages::send_locked(LEAD_LABEL, &[task], text, &sessions, Some(&question.id), Some("decision"))?.join(" "))
    })
}

fn decide_in(dir: &Path, caller: &crate::permit::Caller, away: bool, to: &str, answer: &str, send: &mut dyn FnMut(&Message, &str) -> Result<String>) -> Result<String> {
    let messages = messages::load_in(dir);
    let question = open_from(&open_now(&messages), to)?;
    if question.kind.as_deref() == Some(crate::secrets::KIND) {
        return Err(format!("{} asks the user for a key, which only they fill in on the board; leave the question to them", question.from));
    }
    if let Some(what) = users_alone(&question) {
        let keep = if away { format!(" The user is away: keep it for them with kebbie defer {}.", question.from) } else { String::new() };
        return Err(format!("{from}'s question is {what}, which is the user's alone and never a question of method, so kebbie decide does not settle it. While they discuss it with you, answer what they asked and leave the question open. When their message in this turn decides it, pass their words on as theirs with kebbie answered {from} --asked \"<their words deciding it, verbatim>\" \"<your reading of them>\".{keep}", from = question.from));
    }
    settles_for(dir, caller, &question.from, away)?;
    let text = format!("Your question is about how to build it, so this is the lead's call, not the user's: {}", answer.trim());
    let report = send(&question, &text)?;
    crate::phase::record(dir, &question.from, "decide", &crate::phase::Event::Answered);
    let recorded = if away { "Recorded as your call for the user's return." } else { "Recorded as your call; it left the board." };
    Ok(format!("{report} {recorded}"))
}

// A what-question the lead keeps for the user while they are away; it stays on the board, and their return brief lists it first.
pub fn defer(to: &str) -> Result<String> {
    lead_settles(&crate::permit::caller(), crate::permit::away_since().is_some(), true)?;
    let _lock = Lock::take(true)?;
    let messages = messages::load();
    let question = open_from(&open_now(&messages), to)?;
    messages::append(&json!({ "id": question.id, "at": messages::now(), "state": "waits" }))?;
    Ok(format!("Kept {}'s question for the user; it waits for them on the board, and their summary lists it when they are back.", question.from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{fold, question_hold};

    fn asked() -> Asked {
        parse(&["Sidekiq: reuse the jobs we have", "Solid Queue: one less service"], Some("2"), false, "Which queue  should retries use?").unwrap()
    }

    fn log(lines: &[Value]) -> Vec<Message> {
        fold(&lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n"))
    }

    fn state(id: &str, state: &str) -> Value {
        json!({ "id": id, "at": 50, "state": state })
    }

    #[test]
    fn a_question_the_user_never_answered_stays_unanswered_though_a_later_report_took_it_off_the_board() {
        let task = "images@kebbie";
        let report = |id: &str, said: &str| json!({ "id": id, "at": 60, "from": task, "to": LEAD_LABEL, "text": "reported", "state": "logged", "report": { "state": said, "next": "push" } });
        let plan = record("p1", 40, task, &parse(&[], None, true, "Approve the image plan.").unwrap(), Some("vault:Projects/images.md"), None);
        let check = record("c1", 70, task, &parse(&["Check first: CI gets the tool", "Push now: two tests go red"], Some("1"), false, "Check CI for the tool first?").unwrap(), None, None);
        let closed = log(&[report("r1", "needs-you"), plan.clone(), report("r2", "ready")]);
        assert!(open(&closed, |_| None).is_empty(), "the ready report closed it on the board");
        assert_eq!(unanswered_of(&closed, task).map(|question| question.id.as_str()), Some("p1"), "the user never answered it");
        let both = log(&[plan.clone(), report("r2", "working"), check.clone(), state("c1", "answered"), report("r3", "ready")]);
        assert_eq!(unanswered_of(&both, task).map(|question| question.id.as_str()), Some("p1"), "a later question answered leaves the plan unapproved");
        assert_eq!(unanswered_of(&log(&[plan.clone(), check.clone(), state("p1", "answered")]), task).map(|question| question.id.as_str()), Some("c1"), "its latest question waits too");
        assert_eq!(unanswered_of(&log(&[plan.clone(), state("p1", "relayed")]), task), None, "the lead marked it answered");
        assert_eq!(unanswered_of(&log(&[plan.clone(), state("p1", "answered"), check.clone(), state("c1", "answered")]), task), None);
        assert_eq!(unanswered_of(&log(&[plan, json!({ "id": "e1", "at": 80, "from": "kebbie", "to": task, "text": "ended", "state": "ended" })]), task), None, "a task that ended starts over");
        assert_eq!(unanswered_of(&closed, "other@kebbie"), None);
        let decided = json!({ "id": "d1", "at": 90, "from": LEAD_LABEL, "to": task, "text": "the lead's call", "state": "delivered", "about": "c1", "kind": "decision" });
        assert_eq!(unanswered_of(&log(&[check, decided]), task), None, "kebbie decide settles it with the lead's call");
        let review = json!({ "id": "k1", "at": 95, "from": "kebbie", "to": "you", "text": "Review it?", "state": "asked", "about": crate::review::question_about(task), "question": { "options": [["Yes", "y"], ["No", "n"]], "recommend": 1 } });
        assert_eq!(push_waits_on(&log(&[review.clone(), report("r4", "ready")]), task).map(|question| question.id.as_str()), Some("k1"), "kebbie's own question about it holds its push, and the task's report never closes it");
        assert_eq!(push_waits_on(&log(&[review, state("k1", "answered")]), task), None);
    }

    fn mock_asked() -> Value {
        serde_json::from_str(r#"{"id":"qm","at":1,"from":"refunds@web","to":"you","text":"The refunds page https://claude.ai/artifact/abc","state":"asked","question":{"options":[{"label":"Done","meaning":"done"}],"recommend":0,"mock":"https://claude.ai/artifact/abc"}}"#).unwrap()
    }

    #[test]
    fn the_leads_copy_of_a_mock_names_how_the_users_approval_in_its_chat_closes_it() {
        let asked = log(&[mock_asked()]).remove(0);
        for away in [false, true] {
            let copy = question_copy(&asked, away);
            assert!(copy.contains("Mock to review") && copy.contains("the user's alone") && !copy.contains("kebbie decide") && !copy.contains("kebbie defer"), "{copy}");
            assert!(copy.contains("kebbie answered refunds@web --asked"), "the lead learns the command that closes it: {copy}");
            assert!(copy.contains("kebbie tell refunds@web"), "feedback reaches the task and leaves the mock open: {copy}");
        }
    }

    #[test]
    fn a_short_approval_in_the_leads_chat_closes_a_mock_or_a_plan_when_it_is_the_users_whole_message() {
        let dir = crate::sh::test_dir("answered-short-approval");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plan = record("p1", 10, "cards@kebbie", &parse(&[], None, true, "Approve the card plan.").unwrap(), Some("vault:Projects/cards.md"), None);
        for line in [mock_asked(), plan] {
            messages::append_in(&dir, &line, messages::ROTATE_BYTES).unwrap();
        }
        let lead = crate::permit::Caller::Lead;
        let said = |text: &str| crate::word::Word { text: text.to_string(), at: 1, source: crate::word::Source::Chat };
        for (word, quote) in [("approved, but where is the refund button", "approved"), ("why?", "why"), ("", ""), ("approved", "")] {
            assert!(answered_in(&dir, &lead, "refunds@web", ("Done", Some(quote)), Some(&said(word)), &mut no_send).is_err(), "{word:?} quoted as {quote:?} decides nothing");
        }
        for (to, id, word, quote) in [("refunds@web", "qm", "Godkänd!", "godkänd"), ("cards@kebbie", "p1", "kör på", "kör på")] {
            let mut sent = Vec::new();
            answered_in(&dir, &lead, to, ("Done", Some(quote)), Some(&said(word)), &mut |question, text| {
                sent.push((question.id.clone(), text.to_string()));
                Ok("delivered".to_string())
            }).unwrap();
            assert_eq!(sent.len(), 1);
            assert!(sent[0].0 == id && sent[0].1.contains(word) && sent[0].1.ends_with("The lead reads it as: Done"), "{sent:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_answer_given_on_the_board_after_a_new_turn_closed_the_question_still_reaches_the_task() {
        let log = [
            r#"{"id":"q1","at":10,"from":"billing@web","to":"you","text":"Probe?","state":"asked","question":{"options":[{"label":"Yes","meaning":"run it"},{"label":"No","meaning":"skip"}],"recommend":1}}"#,
            r#"{"id":"q2","at":11,"from":"shop@web","to":"you","text":"Which?","state":"asked","question":{"options":[["A","a"],["B","b"]],"recommend":1}}"#,
            r#"{"id":"q2","at":12,"state":"answered"}"#,
            r#"{"id":"q3","at":13,"from":"kebbie","to":"you","text":"Restart?","state":"asked","kind":"restart","question":{"options":[["Yes","y"],["No","n"]],"recommend":1}}"#,
        ].join("\n");
        let messages = fold(&log);
        assert!(open(&messages, |task| (task == "billing@web").then_some(20)).iter().all(|question| question.id != "q1"), "a new turn in the pane closed it");
        let late = closed_unanswered(&messages, "q1").unwrap();
        assert_eq!(closed_by(&messages, late, |task| (task == "billing@web").then_some(20)), Closed::Turn);
        assert_eq!(format!("{} {}", answer_text(late, Some(0), "").unwrap(), closed_before(&Closed::Turn)), "The user's answer to \"Probe?\": Yes (run it). (The question had already closed when the user answered it on the board, since a new turn started in your pane; act on it if it still applies.)");
        assert!(closed_unanswered(&messages, "q2").is_none(), "answered once on the board, a second answer is refused");
        assert!(closed_unanswered(&messages, "nope").is_none());
        assert!(closed_unanswered(&messages, "q3").is_none(), "a restart question's late yes would restart nothing it still means");
        let source = include_str!("questions.rs");
        let answer = &source[source.find("pub fn answer(").unwrap()..source.find("enum Closed").unwrap()];
        assert!(answer.contains("else {\n        return answer_late("), "a question no longer open goes to answer_late instead of an error that drops the answer");
        let late = &source[source.find("fn answer_late(").unwrap()..];
        assert_eq!(late[..late.find("\n}\n").unwrap()].matches("Some(id), Some(\"answer\")").count(), 2, "a late answer names its question, as a project lead's spec counts only answers tied to theirs");
    }

    #[test]
    fn a_late_answer_names_why_its_question_closed_and_waits_while_a_newer_one_is_open() {
        let asked = |id: &str, at: u64, from: &str| json!({ "id": id, "at": at, "from": from, "to": "you", "text": format!("{id}?"), "state": "asked", "question": { "options": [["A", "a"], ["B", "b"]], "recommend": 1 } });
        let ended = |at: u64, to: &str| json!({ "id": format!("end{at}"), "at": at, "from": "kebbie", "to": to, "text": "ended", "state": "ended" });
        let no_turn = |_: &str| None;
        let newer = log(&[asked("q1", 10, "billing@web"), asked("q2", 11, "billing@web")]);
        assert_eq!(closed_by(&newer, &newer[0], no_turn), Closed::Newer { open: true });
        assert!(closed_before(&Closed::Newer { open: true }).contains("since you asked a newer one"), "never a new turn it did not start");
        assert_eq!(question_hold(None, Some("q2")), Some("waits for the user's answer to its question"), "the late answer is held while the newer question waits");
        let settled = log(&[asked("q1", 10, "billing@web"), asked("q2", 11, "billing@web"), state("q2", "answered")]);
        assert_eq!(closed_by(&settled, &settled[0], no_turn), Closed::Newer { open: false });
        let gone = log(&[asked("q1", 10, "billing@web"), ended(12, "billing@web"), asked("q3", 13, "billing@web")]);
        assert_eq!(closed_by(&gone, &gone[0], no_turn), Closed::Ended, "a later task by the same name never gets an old task's answer");
        let other = log(&[asked("q1", 10, "billing@web"), asked("q2", 11, "shop@web"), ended(12, "shop@web")]);
        assert_eq!(closed_by(&other, &other[0], |task| (task == "billing@web").then_some(20)), Closed::Turn, "another task's question or end says nothing about this one");
    }

    #[test]
    fn a_question_takes_two_to_four_labelled_options_and_one_recommendation() {
        assert_eq!(asked(), Asked {
            text: "Which queue should retries use?".to_string(),
            options: vec![("Sidekiq".to_string(), "reuse the jobs we have".to_string()), ("Solid Queue".to_string(), "one less service".to_string())],
            recommend: 2,
            comment: Vec::new(),
        });
        let two = ["A: one", "B: two"];
        assert!(parse(&["A: one"], Some("1"), false, "Q?").is_err());
        assert!(parse(&["A: 1", "B: 2", "C: 3", "D: 4", "E: 5"], Some("1"), false, "Q?").is_err());
        assert!(parse(&["A one", "B: two"], Some("1"), false, "Q?").is_err());
        assert!(parse(&["A:", "B: two"], Some("1"), false, "Q?").is_err());
        assert!(parse(&two, None, false, "Q?").is_err());
        assert!(parse(&two, Some("3"), false, "Q?").is_err());
        assert!(parse(&two, Some("0"), false, "Q?").is_err());
        assert!(parse(&two, Some("1"), false, " ").is_err());
    }

    const BRIEF: &str = "Approve retries for declined cards.\n\n**What you get**\n- A declined card is tried once more after a minute.";

    #[test]
    fn a_plan_question_offers_the_four_plan_answers_with_approve_recommended() {
        let plan = parse(&[], None, true, BRIEF).unwrap();
        assert_eq!((plan.text.as_str(), plan.title()), (BRIEF, "Approve retries for declined cards."), "the brief keeps its lines");
        let labels: Vec<&str> = plan.options.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["Approve", "Approve with a comment", "Ask for changes", "Reject with a comment"]);
        assert_eq!(plan.recommend, 1);
        assert!(parse(&["A: one", "B: two"], Some("1"), true, BRIEF).is_err());
        assert!(parse(&[], Some("2"), true, BRIEF).is_err());
    }

    #[test]
    fn a_plan_question_is_a_clean_first_line_and_a_refusal_names_the_skill() {
        for text in ["", "Approve the plan: retries in src/pay.rs at f33621d, run `cargo test`.", "Approve retries built on f33621d.\n\n- You get retries."] {
            let refusal = parse(&[], None, true, text).expect_err(text);
            assert!(refusal.contains(crate::plan_brief::SKILL), "{refusal}");
        }
        assert_eq!(parse(&[], None, true, "Godkänn att kortbetalningar provas en gång till.").unwrap().text, "Godkänn att kortbetalningar provas en gång till.", "the note is the plan, so its first line is the whole question");
        let asked = parse(&[], None, true, BRIEF).unwrap();
        let messages = log(&[record("q1", 10, "pay@web", &asked, Some("vault:Projects/retries.md"), None)]);
        assert_eq!(answer_text(&messages[0], Some(0), "").unwrap(), "The user's answer to \"Approve retries for declined cards.\": Approve (build it as planned).", "the answer names the brief by its first line");
        assert_eq!(question_notice("pay@web", &asked, true), crate::hub::notices::About::Question { address: "pay@web".to_string(), text: "Approve retries for declined cards.".to_string(), recommended: None });
        assert_eq!(parse(&["A: one", "B: two"], Some("1"), false, "Which\nqueue?").unwrap().text, "Which queue?", "a question that is no plan stays one line");
    }

    #[test]
    fn the_task_reads_the_option_as_asked_and_the_users_comment_in_their_words() {
        let messages = log(&[record("q1", 10, "billing@web", &asked(), None, None)]);
        assert_eq!(answer_text(&messages[0], Some(0), "").unwrap(), "The user's answer to \"Which queue should retries use?\": Sidekiq (reuse the jobs we have).");
        assert_eq!(answer_text(&messages[0], Some(1), " keep it in one file ").unwrap(), "The user's answer to \"Which queue should retries use?\": Solid Queue (one less service). Their comment: keep it in one file");
        assert_eq!(answer_text(&messages[0], None, "neither, use cron").unwrap(), "The user's answer to \"Which queue should retries use?\", in their own words: neither, use cron");
        assert!(answer_text(&messages[0], Some(2), "").is_err());
        assert!(answer_text(&messages[0], None, "  ").is_err());
        let user = crate::permit::Caller::User;
        assert_eq!(answer_copy(&messages[0], Some(1), "fine", &user), "billing@web asked \"Which queue should retries use?\"; the user answered on the board: Solid Queue, with the comment: fine");
        assert_eq!(answer_copy(&messages[0], None, "use cron", &user), "billing@web asked \"Which queue should retries use?\"; the user answered on the board: in their own words: use cron");
        let phone = crate::permit::Caller::hub("acc_01");
        assert_eq!(answer_copy(&messages[0], Some(0), "", &phone), "billing@web asked \"Which queue should retries use?\"; the user answered from your kebbie hub account: Sidekiq");
    }

    #[test]
    fn a_device_answers_a_tasks_question_as_the_user_and_never_a_restart_or_a_review_question() {
        use crate::permit::Caller;
        let from = format!("hubanswer{}@web", std::process::id());
        let id = messages::new_id("question");
        messages::append(&record(&id, messages::now(), &from, &asked(), None, None)).unwrap();
        let phone = Caller::hub("acc_01");
        assert_eq!(shown_under(&id).as_deref(), Some(from.as_str()));
        assert!(matches!(answer_as(&Caller::Agent, &id, Some(0), ""), Err(Unanswered::NotAllowed(_))), "only the user answers");
        assert!(matches!(answer_as(&phone, &id, Some(9), ""), Err(Unanswered::Invalid(_))));
        let said = answer_as(&phone, &id, Some(1), "keep it short").unwrap();
        assert!(said.contains("Answered"), "{said}");
        let log = messages::load();
        assert!(log.iter().any(|message| message.to == from && message.from == USER_LABEL && message.text.contains("Solid Queue (one less service). Their comment: keep it short")), "the task hears the user's answer");
        assert!(log.iter().any(|message| message.to == LEAD_LABEL && message.text.contains(&format!("{from} asked")) && message.text.contains("the user answered from your kebbie hub account: Solid Queue, with the comment: keep it short")), "the lead hears which device answered");
        assert!(matches!(answer_as(&phone, &id, Some(0), ""), Err(Unanswered::Settled(_))), "an answered question takes no second answer");
        for kind in [crate::restart::QUESTION_KIND, crate::review::QUESTION_KIND] {
            let id = messages::new_id("question");
            let mut asking = record(&id, messages::now(), &format!("{kind}{}@web", std::process::id()), &asked(), None, None);
            asking["kind"] = json!(kind);
            asking["about"] = json!("session");
            messages::append(&asking).unwrap();
            if kind == crate::restart::QUESTION_KIND {
                crate::restart::record_asked(&state_dir().unwrap(), &format!("hub-{}", std::process::id()), 1, &id).unwrap();
            }
            let refused = answer_as(&phone, &id, Some(0), "").unwrap_err();
            assert!(matches!(&refused, Unanswered::NotAllowed(text) if text.contains("answer it on the board")), "{kind}: {refused:?}");
            messages::append(&json!({ "id": id, "at": messages::now(), "state": "answered" })).unwrap();
        }
    }

    #[test]
    fn the_leads_copy_of_a_question_says_it_settles_one_of_method_and_keeps_one_of_intent_only_while_the_user_is_away() {
        let messages = log(&[record("q1", 10, "billing@web", &asked(), Some("vault:Projects/billing.md"), Some(5000))]);
        let here = question_copy(&messages[0], false);
        assert!(here.starts_with("billing@web asks the user: Which queue should retries use? Options: Sidekiq: reuse the jobs we have; Solid Queue (recommended): one less service."), "{here}");
        assert!(here.contains("The plan: vault:Projects/billing.md.") && here.contains("a plan to approve, the user's alone") && here.contains("kebbie answered billing@web --asked") && !here.contains("kebbie decide"), "{here}");
        assert!(!here.contains("kebbie defer"), "{here}");
        let away = question_copy(&messages[0], true);
        assert!(away.contains("kebbie defer billing@web") && !away.contains("kebbie decide"), "{away}");
        let method = log(&[record("q2", 10, "billing@web", &asked(), None, None)]);
        assert!(question_copy(&method[0], false).contains("kebbie decide billing@web \"<answer>\""), "a question of method is still the lead's to decide");
        let away = question_copy(&method[0], true);
        assert!(away.contains("kebbie decide billing@web \"<answer>\"") && away.contains("kebbie defer billing@web"), "{away}");
    }

    #[test]
    fn the_leads_copies_of_a_question_and_its_answer_name_the_task_by_its_title() {
        let state = crate::sh::test_dir("questions-titled");
        crate::status::keep_title(&state, "billing@web", "Retry failed charges");
        let messages = log(&[record("q1", 10, "billing@web", &asked(), None, None)]);
        let asked = crate::status::with_titles_in(&state, &question_copy(&messages[0], true));
        assert!(asked.starts_with("Retry failed charges (billing@web) asks the user:"), "{asked}");
        assert!(asked.contains("kebbie decide billing@web \"<answer>\"") && asked.contains("kebbie defer billing@web"), "a command's argument stays as it runs: {asked}");
        let answered = crate::status::with_titles_in(&state, &answer_copy(&messages[0], Some(0), "", &crate::permit::Caller::User));
        assert!(answered.starts_with("Retry failed charges (billing@web) asked"), "{answered}");
        let source = include_str!("messages/lead.rs");
        let copy = &source[source.find("\npub(super) fn copy_to_lead_locked_in(").unwrap()..];
        assert!(copy[..copy.find("\n}\n").unwrap()].contains("with_titles_in(dir, text)"), "every copy to the lead goes through with_titles");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_lead_settles_a_question_of_method_while_the_user_is_here_and_keeps_one_only_while_they_are_away() {
        use crate::permit::Caller;
        assert!(lead_settles(&Caller::Lead, false, false).is_ok(), "the lead decides a how-question with the user present");
        assert!(lead_settles(&Caller::Lead, true, false).is_ok());
        assert!(lead_settles(&Caller::Lead, false, true).unwrap_err().contains("The user is here"));
        assert!(lead_settles(&Caller::Lead, true, true).is_ok());
        for caller in [Caller::User, Caller::Task("billing@web".to_string()), Caller::Agent] {
            assert!(lead_settles(&caller, true, false).unwrap_err().contains("only the lead settles"));
        }
    }

    #[test]
    fn a_project_lead_settles_its_own_projects_question_of_method_and_no_other() {
        use crate::permit::Caller;
        let state = crate::sh::test_dir("questions-project-lead");
        crate::projects::join(&state, "cart@api", "shop").unwrap();
        crate::projects::join(&state, "invoice@api", "billing").unwrap();
        let shop = Caller::ProjectLead("shop".to_string());
        assert!(settles_for(&state, &shop, "cart@api", false).is_ok());
        assert!(settles_for(&state, &shop, "invoice@api", false).unwrap_err().contains("the project lead of shop cannot"), "another project's task");
        assert!(settles_for(&state, &shop, "search@api", false).is_err(), "a task in no project");
        assert!(settles_for(&state, &Caller::Lead, "search@api", false).is_ok() && settles_for(&state, &Caller::User, "cart@api", false).is_err());
        let source = include_str!("questions.rs");
        let decide = &source[source.find("pub fn decide(").unwrap()..source.find("pub fn defer(").unwrap()];
        let (checked, sent) = (decide.find("settles_for(dir, caller, &question.from, away)?;").unwrap(), decide.find("send(&question, &text)").unwrap());
        assert!(checked < sent, "decide answers the task only once settles_for let the caller");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn every_open_question_waits_on_the_board_at_once_and_an_answer_or_a_deferral_settles_only_its_own() {
        let none = |_: &str| None;
        let questions = [record("q1", 10, "billing@web", &asked(), None, None), record("q2", 20, "search@api", &asked(), None, None)];
        assert_eq!(open(&log(&questions), none).len(), 2);
        let answered = log(&[questions[0].clone(), questions[1].clone(), state("q1", "answered")]);
        assert_eq!(open(&answered, none).iter().map(|question| question.id.as_str()).collect::<Vec<_>>(), ["q2"]);
        let kept = log(&[questions[0].clone(), questions[1].clone(), state("q1", "waits")]);
        let open_kept = open(&kept, none);
        assert_eq!(open_kept.len(), 2, "a kept question still waits on the user");
        assert!(open_kept[0].question.as_ref().unwrap().waits);
        assert_eq!(open_from(&open_kept, "search").unwrap().id, "q2");
        assert_eq!(open_from(&open_kept, "billing@web").unwrap().id, "q1");
        assert!(open_from(&open_kept, "payments").is_err());
    }

    #[test]
    fn the_lead_cannot_settle_a_plan_a_mock_or_a_projects_open_question_as_its_own_call_while_the_user_discusses_it() {
        let dir = crate::sh::test_dir("decide-users-alone");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plan = record("p1", 10, "cards@kebbie", &parse(&[], None, true, "Approve the card plan.").unwrap(), Some("vault:Projects/cards.md"), None);
        let mock: Value = serde_json::from_str(r#"{"id":"m1","at":11,"from":"refunds@web","to":"you","text":"The refunds page https://claude.ai/artifact/abc","state":"asked","question":{"options":[{"label":"Done","meaning":"done"}],"recommend":0,"mock":"https://claude.ai/artifact/abc"}}"#).unwrap();
        let mut spec = record("o1", 12, "shop.lead", &asked(), None, None);
        spec["question"]["open_question"] = json!("Card or invoice?");
        for line in [plan, mock, spec, record("q1", 13, "billing@web", &asked(), None, None)] {
            messages::append_in(&dir, &line, messages::ROTATE_BYTES).unwrap();
        }
        let lead = crate::permit::Caller::Lead;
        for (to, what) in [("cards@kebbie", "a plan to approve"), ("refunds@web", "a mock to review"), ("shop.lead", "a question the project's plan leaves to the user")] {
            for away in [false, true] {
                let refused = decide_in(&dir, &lead, away, to, "Reject the plan and end the task", &mut no_send).unwrap_err();
                assert!(refused.contains(what) && refused.contains("kebbie answered"), "{to}: {refused}");
            }
        }
        assert_eq!(open(&messages::load_in(&dir), |_| None).len(), 4, "every refused question still waits for the user");
        let mut sent = Vec::new();
        decide_in(&dir, &lead, false, "billing@web", "Solid Queue", &mut |question, text| {
            sent.push((question.id.clone(), text.to_string()));
            Ok("delivered".to_string())
        }).unwrap();
        assert_eq!(sent.len(), 1, "a question of method is still the lead's call");
        let challenge = crate::word::Word { text: "so why make a card that needs me in the first place then, if thats your answr".to_string(), at: 1, source: crate::word::Source::Chat };
        for asked in [None, Some("end the task"), Some("why")] {
            let refused = answered_in(&dir, &lead, "cards@kebbie", ("Rejected; end the task", asked), Some(&challenge), &mut no_send).unwrap_err();
            assert!(refused.contains("--asked"), "the lead's reading of a question never closes a plan as the user's answer: {asked:?}");
        }
        let decided = crate::word::Word { text: "Fine, reject the plan and close the task.".to_string(), at: 1, source: crate::word::Source::Chat };
        let mut sent = Vec::new();
        answered_in(&dir, &lead, "cards@kebbie", ("Rejected", Some("reject the plan")), Some(&decided), &mut |question, text| {
            sent.push((question.id.clone(), text.to_string()));
            Ok("delivered".to_string())
        }).unwrap();
        assert_eq!(sent[0].0, "p1");
        assert!(sent[0].1.contains("Their words deciding it: \"reject the plan\".") && sent[0].1.ends_with("The lead reads it as: Rejected"), "{}", sent[0].1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn no_send(_: &Message, _: &str) -> Result<String> {
        panic!("only the lead with the user's live word passes an answer on")
    }

    #[test]
    fn the_lead_passes_the_users_chat_answer_on_as_theirs_only_while_their_word_is_live() {
        let dir = crate::sh::test_dir("answered-lead-word");
        let mut key = record("q2", 11, "billing@web", &asked(), None, None);
        key["kind"] = json!(crate::secrets::KIND);
        for line in [record("q1", 10, "pin-hub@gitops", &asked(), None, None), key, record("q3", 12, "pin-hub@kebbie-hub", &asked(), None, None)] {
            messages::append_in(&dir, &line, messages::ROTATE_BYTES).unwrap();
        }
        let lead = crate::permit::Caller::Lead;
        let said = answered_in(&dir, &lead, "pin-hub@gitops", ("Move the tag", None), None, &mut no_send).unwrap();
        assert!(said.contains("not live"), "without the user's word the lead's reading is not theirs: {said}");
        let word = crate::word::Word { text: "yes, push it".to_string(), at: 1, source: crate::word::Source::Chat };
        let both = answered_in(&dir, &lead, "pin-hub", ("Move the tag", None), Some(&word), &mut no_send).unwrap_err();
        assert!(both.contains("name one as task@repo"), "one answer never goes to both halves' questions: {both}");
        let mut sent = Vec::new();
        let said = answered_in(&dir, &lead, "pin-hub@gitops", ("  Move the tag ", None), Some(&word), &mut |question, text| {
            sent.push((question.id.clone(), text.to_string()));
            Ok("delivered".to_string())
        }).unwrap();
        assert!(said.contains("as theirs"), "{said}");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "q1");
        assert!(sent[0].1.contains("\"yes, push it\"") && sent[0].1.ends_with("The lead reads it as: Move the tag"), "the task reads the user's own words beside the lead's reading: {}", sent[0].1);
        let mut none = Vec::new();
        let said = answered_in(&dir, &lead, "billing", ("set it", None), Some(&word), &mut |question, _| {
            none.push(question.id.clone());
            Ok(String::new())
        }).unwrap();
        assert!(none.is_empty() && said.contains("answered through the lead"), "a key is never answered from the chat: {said}");
        let mut none = Vec::new();
        let agent = answered_in(&dir, &crate::permit::Caller::Agent, "pin-hub@kebbie-hub", ("Move the tag", None), Some(&word), &mut |question, _| {
            none.push(question.id.clone());
            Ok(String::new())
        });
        assert!(agent.is_err() && none.is_empty(), "the word lifts the lead alone");
        let source = include_str!("questions.rs");
        assert!(source.contains(concat!("crate::word::live()", "?")), "kebbie answered reads the word the lead's hook recorded");
    }

    #[test]
    fn a_project_lead_closes_only_its_own_question_by_writing_down_the_users_answer() {
        let dir = crate::sh::test_dir("answered-project-lead");
        let mut own = record("q1", 10, "shop.lead", &asked(), None, None);
        own["question"]["open_question"] = json!("Card or invoice?");
        for line in [own, record("q2", 11, "cart@api", &asked(), None, None)] {
            messages::append_in(&dir, &line, messages::ROTATE_BYTES).unwrap();
        }
        let shop = crate::permit::Caller::ProjectLead("shop".to_string());
        assert!(answered_in(&dir, &shop, "shop.lead", ("  ", None), None, &mut no_send).unwrap_err().contains("Write down what the user answered"));
        assert!(answered_in(&dir, &shop, "cart@api", ("Card", None), None, &mut no_send).unwrap_err().contains("marks only its own question"));
        assert!(answered_in(&dir, &crate::permit::Caller::Agent, "shop.lead", ("Card", None), None, &mut no_send).is_err());
        assert_eq!(answered_in(&dir, &shop, "shop.lead", ("Card, and invoices later", None), None, &mut no_send).unwrap(), "Closed your question with the user's answer: Card, and invoices later");
        let messages = messages::load_in(&dir);
        assert_eq!(open_now(&messages).iter().map(|question| question.id.as_str()).collect::<Vec<_>>(), ["q2"], "its question is closed, the task's stays");
        let answer = messages.iter().find(|message| message.about.as_deref() == Some("q1")).unwrap();
        assert_eq!((answer.from.as_str(), answer.kind.as_deref(), answer.text.as_str()), (USER_LABEL, Some("answer"), "Card, and invoices later"), "the answer counts as the user's, so the spec gate sees it given");
        assert!(crate::project_questions::unasked(&["Card or invoice?".to_string()], &messages, "shop.lead").is_empty(), "the plan's question counts as answered, so the spec can go up");
    }

    #[test]
    fn a_bare_task_name_settles_nothing_while_both_its_halves_wait_on_a_question() {
        let both = log(&[record("q1", 10, "billing@web", &asked(), None, None), record("q2", 20, "billing@api", &asked(), None, None)]);
        let open = open(&both, |_: &str| None);
        let refused = open_from(&open, "billing").unwrap_err();
        assert!(refused.contains("billing@web and billing@api") && refused.contains("task@repo"), "{refused}");
        assert_eq!(open_from(&open, "billing@api").unwrap().id, "q2");
    }

    #[test]
    fn a_question_is_settled_by_its_tasks_end_a_later_question_or_a_new_turn() {
        let first = record("q1", 10, "billing@web", &asked(), None, None);
        let end = json!({ "id": "e", "at": 30, "from": "kebbie", "to": "billing@web", "text": "billing ended (done)", "state": "ended" });
        assert!(open(&log(&[first.clone(), end]), |_| None).is_empty());
        let later = log(&[first.clone(), record("q2", 20, "billing@web", &asked(), None, None)]);
        assert_eq!(open(&later, |_| None).iter().map(|question| question.id.as_str()).collect::<Vec<_>>(), ["q2"]);
        let one = log(&[first]);
        assert_eq!(open(&one, |_| Some(5)).len(), 1);
        assert_eq!(open(&one, |_| Some(10)).len(), 1);
        assert!(open(&one, |_| Some(11)).is_empty());
    }

    #[test]
    fn a_question_answered_through_the_lead_lets_the_relay_through_and_stays_tappable_until_the_task_moves_on() {
        let asked_q = record("q1", 10, "billing@web", &asked(), None, None);
        let report = |at: u64, state: &str| json!({ "id": format!("r{at}"), "at": at, "from": "billing@web", "to": LEAD_LABEL, "text": "turn", "state": "logged", "report": { "state": state, "next": "answer" } });
        let before = log(std::slice::from_ref(&asked_q));
        assert_eq!(holding(&open(&before, |_| None), "billing@web"), Some("q1"), "before the mark the lead's tell is held");
        let relayed = json!({ "id": "q1", "at": 20, "state": "relayed" });
        let marked = log(&[asked_q.clone(), relayed.clone()]);
        let waiting = open(&marked, |_| Some(21));
        assert_eq!(waiting.len(), 1, "the relay's own turn does not close it");
        assert_eq!(holding(&waiting, "billing@web"), None, "the relay gets through");
        let refused = log(&[asked_q.clone(), relayed.clone(), report(25, "needs-you")]);
        let tappable = open(&refused, |_| Some(21));
        assert_eq!(tappable.iter().map(|question| question.id.as_str()).collect::<Vec<_>>(), ["q1"], "a task that refuses the relayed approval leaves the question for the user's tap");
        assert!(relayed_mark_shown(tappable[0]));
        assert!(open(&refused, |_| Some(30)).is_empty(), "a later turn closes it");
        assert!(open(&log(&[asked_q.clone(), relayed.clone(), report(25, "ready")]), |_| Some(21)).is_empty(), "a report other than needs-you closes it");
        assert_eq!(open(&log(&[asked_q.clone(), report(20, "needs-you"), relayed.clone()]), |_| Some(21)).len(), 1, "the asking turn's own report in the second of the mark, and a turn begun just after, leave the question tappable");
        assert!(open(&log(&[asked_q, relayed, report(25, "needs-you"), json!({ "id": "q1", "at": 26, "state": "answered" })]), |_| Some(21)).is_empty(), "the user's answer on the board closes it");
    }

    #[test]
    fn a_turn_of_only_notices_leaves_the_question_open_while_a_prompt_or_a_later_report_closes_it() {
        let task = "kebbie-ios@kebbie-ios";
        let asked_at = 1_794_705_861;
        let report = |id: &str, at: u64, said: &str| json!({ "id": id, "at": at, "from": task, "to": LEAD_LABEL, "text": "mockup put to you", "state": "logged", "report": { "state": said, "next": "answer the mockup question on the board" } });
        let question = record("q1", asked_at, task, &asked(), None, None);
        let waiting = log(&[report("r1", asked_at, "needs-you"), question.clone(), report("r2", asked_at + 1811, "needs-you")]);
        let moved_on = log(&[report("r1", asked_at, "needs-you"), question, report("r2", asked_at + 1811, "working")]);
        let state = crate::sh::test_dir("question-turn");
        let prompted = |address: &str| report::prompted_in(&state, address);
        std::fs::create_dir_all(state.join("turns")).unwrap();
        std::fs::write(state.join("turns").join(task), (asked_at + 60).to_string()).unwrap();
        assert_eq!(open(&waiting, prompted).len(), 1, "a turn file alone, which notices start too, closes nothing");
        report::record_turn(&state, task, Some("go on"), asked_at - 60);
        report::record_turn(&state, task, Some("<task-notification>\n<task-id>b3t20c2o0</task-id>\n<status>failed</status>\n<summary>Background command \"Fix the board\" failed with exit code 144</summary>\n</task-notification>"), asked_at + 1805);
        assert_eq!(std::fs::read_to_string(state.join("turns").join(task)).unwrap(), (asked_at + 1805).to_string(), "the stop hook still asks the notified turn for a report");
        assert_eq!(open(&waiting, prompted).iter().map(|question| question.id.as_str()).collect::<Vec<_>>(), ["q1"], "the background command's end answered nothing, and the task still asks");
        assert!(open(&moved_on, prompted).is_empty(), "a report other than needs-you after the question closes it");
        report::record_turn(&state, task, Some(&messages::delivered("kebbie", "kebbie was updated\nrestart when you can")), asked_at + 1850);
        assert_eq!(open(&waiting, prompted).len(), 1, "kebbie's own notice answered nothing either");
        crate::menu::pass(&state, &[], |_| Ok(String::new()), |_| Ok(()));
        assert_eq!(open(&waiting, prompted).len(), 1, "the menu relay clearing its own told prompts leaves the task's last prompt where it was");
        report::record_turn(&state, task, Some(&messages::delivered(LEAD_LABEL, "the user approved it")), asked_at + 1860);
        assert!(open(&waiting, prompted).is_empty(), "the lead's prompt closes it");
        report::record_turn(&state, task, Some("go on"), asked_at - 60);
        report::record_turn(&state, task, Some(&messages::delivered(USER_LABEL, "build it")), asked_at + 1900);
        assert!(open(&waiting, prompted).is_empty(), "the user's prompt closes it");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_users_words_typed_into_the_pane_answer_the_mock_so_no_push_waits_on_it_unseen() {
        let task = "fault-415b74@kebbie-hub";
        let dir = crate::sh::test_dir("pane-answer");
        let line = |value: Value| messages::append_in(&dir, &value, messages::ROTATE_BYTES).unwrap();
        line(json!({ "id": "r1", "at": 100, "from": task, "to": LEAD_LABEL, "text": "asked", "state": "logged", "report": { "state": "needs-you", "next": "review the mock" } }));
        line(json!({ "id": "qm", "at": 100, "from": task, "to": "you", "text": "Is this the New sheet to build? https://claude.ai/artifact/abc", "state": "asked", "question": { "options": [{ "label": "Done", "meaning": "the mock is done" }], "recommend": 0, "mock": "https://claude.ai/artifact/abc" } }));
        report::record_turn(&dir, task, Some(&messages::delivered(LEAD_LABEL, "show it in four poses")), 150);
        report::record_turn(&dir, task, Some(&messages::delivered("kebbie", "The user commented in your mock")), 160);
        let prompted = |address: &str| report::prompted_in(&dir, address);
        assert_eq!(open(&messages::load_in(&dir), prompted).len(), 1, "the lead's and kebbie's turns leave the mock on the board while the user comments");
        crate::word::note_typed_in(&dir, "Go on with the plan you were given", crate::typing::now_ms());
        report::record_turn(&dir, task, Some("Go on with the plan you were given"), 170);
        assert!(unanswered_of(&messages::load_in(&dir), task).is_some(), "a text kebbie typed into the pane is no answer of the user's");
        report::record_turn(&dir, task, Some("kör på"), 200);
        line(json!({ "id": "r2", "at": 300, "from": task, "to": LEAD_LABEL, "text": "ready", "state": "logged", "report": { "state": "ready", "next": "push" } }));
        let after = messages::load_in(&dir);
        assert_eq!(unanswered_of(&after, task), None, "the user's words in the pane answered it, so no push waits on it");
        let answer = after.iter().find(|message| message.about.as_deref() == Some("qm") && message.to == task).expect("the answer is kept");
        assert_eq!((answer.from.as_str(), answer.kind.as_deref()), (USER_LABEL, Some("answer")));
        assert!(answer.text.contains("kör på"), "{}", answer.text);
        assert!(after.iter().any(|message| message.to == LEAD_LABEL && message.text.contains("the user answered in its pane: kör på")), "the lead hears the answer");
        let lead = "shop.lead";
        line(json!({ "id": "ql", "at": 400, "from": lead, "to": "you", "text": "Approve the spec.", "state": "asked", "question": { "options": [{ "label": "Approve", "meaning": "build it" }], "recommend": 1, "plan": "vault:Projects/shop.md" } }));
        report::record_turn(&dir, lead, Some("yes, card first"), 500);
        assert!(unanswered_of(&messages::load_in(&dir), lead).is_some(), "a project lead's chat is no answer: it writes the user's answer down with kebbie answered");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_question_that_left_the_board_unanswered_makes_a_ready_report_ask_it_again() {
        let task = "pay@web";
        let report = |id: &str, at: u64, said: &str| json!({ "id": id, "at": at, "from": task, "to": LEAD_LABEL, "text": "reported", "state": "logged", "report": { "state": said, "next": "push" } });
        let mock = json!({ "id": "qm", "at": 100, "from": task, "to": "you", "text": "The page https://claude.ai/artifact/abc", "state": "asked", "question": { "options": [{ "label": "Done", "meaning": "done" }], "recommend": 0, "mock": "https://claude.ai/artifact/abc" } });
        let plan = record("p1", 100, task, &parse(&[], None, true, "Approve the image plan.").unwrap(), Some("vault:Projects/images.md"), None);
        let waiting = log(&[report("r1", 100, "needs-you"), mock.clone()]);
        assert!(matches!(waiting_on(&waiting, task), Some(Waiting::OnBoard(_))));
        let closed = log(&[report("r1", 100, "needs-you"), mock.clone(), report("r2", 200, "working")]);
        assert!(open(&closed, |_| None).is_empty());
        assert_eq!(waiting_on(&closed, task), Some(Waiting::OffBoard { title: "The page https://claude.ai/artifact/abc".to_string(), ask: "kebbie ask --mock https://claude.ai/artifact/abc".to_string() }));
        let closed_plan = log(&[report("r1", 100, "needs-you"), plan, report("r2", 200, "working")]);
        assert!(matches!(waiting_on(&closed_plan, task), Some(Waiting::OffBoard { ask, .. }) if ask == "kebbie ask --plan"));
        assert_eq!(waiting_on(&log(&[mock, state("qm", "answered")]), task), None);
    }

    #[test]
    fn a_needs_you_report_on_a_question_a_turn_closed_unanswered_is_told_so() {
        let task = "verify@kebbie";
        let report = |id: &str, at: u64, said: &str| json!({ "id": id, "at": at, "from": task, "to": LEAD_LABEL, "text": "plan written", "state": "logged", "report": { "state": said, "next": "approve the plan" } });
        let asked = parse(&[], None, true, "Approve the test plan.").unwrap();
        let question = record("q1", 100, task, &asked, Some("vault:Projects/kebbie-verify.md"), None);
        let waiting = log(&[report("r1", 100, "needs-you"), question.clone(), report("r2", 150, "needs-you")]);
        let still = open(&waiting, |_| None);
        assert_eq!(dropped(&waiting, task, &still), None, "an open question is no dropped one");
        let closed = open(&waiting, |_| Some(200));
        let gone = dropped(&waiting, task, &closed).expect("a prompt after it closed the question unanswered");
        assert!(dropped_said(gone).contains("\"Approve the test plan.\" no longer waits on the board") && dropped_said(gone).contains("kebbie ask --plan"), "{}", dropped_said(gone));
        let answered = log(&[report("r1", 100, "needs-you"), question.clone(), json!({ "id": "q1", "at": 120, "state": "answered" })]);
        assert_eq!(dropped(&answered, task, &open(&answered, |_| Some(200))), None, "an answered question is settled");
        let moved_on = log(&[report("r1", 100, "needs-you"), question, report("r2", 150, "working")]);
        assert_eq!(dropped(&moved_on, task, &open(&moved_on, |_| None)), None, "a task that worked on since asked has moved past it");
    }

    fn relayed_mark_shown(message: &Message) -> bool {
        relayed(message) && message.question.as_ref().and_then(|question| question.relayed) == Some(20)
    }

    #[test]
    fn a_task_waiting_on_its_question_gets_only_the_answer_to_it() {
        assert_eq!(question_hold(None, Some("q1")), Some("waits for the user's answer to its question"), "a plain message, the lead's too, would start a turn and drop the question");
        assert_eq!(question_hold(Some("q0"), Some("q1")), Some("waits for the user's answer to its question"));
        assert_eq!(question_hold(Some("q1"), Some("q1")), None, "the user's answer or the lead's decide");
        assert_eq!(question_hold(None, None), None);
    }

    #[test]
    fn a_vault_plan_without_a_local_index_is_read_through_the_vault_command_and_a_refusal_waits() {
        let fake = crate::vault_cli::fake::Fake::new("plan-read");
        let now = Instant::now();
        fake.answer("read", "## Plan\n1. rename\n");
        assert_eq!(read_plan(Some(&fake.cli), "Projects/plan-read-a.md", now).as_deref(), Some("## Plan\n1. rename\n"));
        assert_eq!(fake.calls(), ["read Projects/plan-read-a.md --body"]);
        std::fs::create_dir_all(fake.dir.join("answers/read-Projects")).unwrap();
        fake.fail("read-Projects/plan-read-b.md", "notes-vault-mcp: no such note: Projects/plan-read-b.md");
        assert_eq!(read_plan(Some(&fake.cli), "Projects/plan-read-b.md", now), None);
        assert_eq!(read_plan(Some(&fake.cli), "Projects/plan-read-b.md", now + READ_RETRY / 2), None);
        assert_eq!(fake.calls().len(), 2, "a refused read is not asked again on the next draw");
        assert_eq!(read_plan(Some(&fake.cli), "Projects/plan-read-b.md", now + READ_RETRY), None);
        assert_eq!(fake.calls().len(), 3, "and is asked again after a minute");
        assert_eq!(read_plan(None, "Projects/plan-read-c.md", now), None, "without a vault command there is nothing to read");
    }

    #[test]
    fn a_plan_is_kept_under_the_state_dir_as_it_was_asked() {
        let base = std::env::temp_dir().join(format!("kebbie-plan-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let source = base.join("plan.md");
        fs::write(&source, "# Plan\n1. rename").unwrap();
        let copy = keep_plan(&source, &base.join("state"), "billing@web", "10").unwrap();
        fs::write(&source, "changed").unwrap();
        assert_eq!(copy, base.join("state/plans/billing@web-10.md"));
        assert_eq!(fs::read_to_string(&copy).unwrap(), "# Plan\n1. rename");
        assert!(keep_plan(&base.join("missing.md"), &base.join("state"), "billing@web", "11").is_err());
        let question = Question { options: Vec::new(), recommend: 1, plan: Some(copy.display().to_string()), plan_at: None, comment: Vec::new(), answered: false, waits: false, relayed: None, images: Vec::new(), mock: None, open_question: None, secret: None };
        assert_eq!(plan_text(&question).as_deref(), Some("# Plan\n1. rename"));
        let own = base.join("state/plans/billing@web.md");
        fs::write(&own, "# Own plan").unwrap();
        let kept = keep_plan(&own, &base.join("state"), "billing@web", "12").unwrap();
        assert!(!own.exists(), "kebbie's own plan file is moved, so the plan is stored once");
        assert_eq!(fs::read_to_string(kept).unwrap(), "# Own plan");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn two_plans_asked_in_the_same_second_are_kept_apart() {
        let base = std::env::temp_dir().join(format!("kebbie-plan-twice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let (first, second) = (base.join("first.md"), base.join("second.md"));
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        let kept: Vec<PathBuf> = [&first, &second].iter().map(|source| keep_plan(source, &base.join("state"), "billing@web", &messages::new_id("plan")).unwrap()).collect();
        assert_ne!(kept[0], kept[1]);
        assert_eq!((fs::read_to_string(&kept[0]).unwrap(), fs::read_to_string(&kept[1]).unwrap()), ("first".to_string(), "second".to_string()));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_vault_plan_reads_as_changed_once_its_note_changed_after_it_was_asked() {
        let question = |plan: &str, plan_at: Option<i64>| Question { options: Vec::new(), recommend: 1, plan: Some(plan.to_string()), plan_at, comment: Vec::new(), answered: false, waits: false, relayed: None, images: Vec::new(), mock: None, open_question: None, secret: None };
        let note = |at: f64| move |key: &str| (key == "Projects/billing.md").then_some(at);
        assert!(!plan_changed_in(&question("vault:Projects/billing.md", Some(5000)), note(5.0)));
        assert!(plan_changed_in(&question("vault:Projects/billing.md", Some(5000)), note(9.0)));
        assert!(!plan_changed_in(&question("vault:Projects/billing.md", None), note(9.0)), "unknown when asked is not a change");
        assert!(!plan_changed_in(&question("/state/plans/billing@web-10.md", Some(5000)), note(9.0)), "a kept file never changes");
        let asked = log(&[record("q1", 10, "billing@web", &asked(), Some("vault:Projects/billing.md"), Some(5000))]);
        assert_eq!(asked[0].question.as_ref().unwrap().plan_at, Some(5000));
    }

    #[test]
    fn a_plans_mtime_survives_the_log_round_trip_and_an_old_seconds_value_still_reads() {
        let mtime = 1_760_000_000.123_456_7_f64;
        let line = record("q1", 10, "billing@web", &asked(), Some("vault:Projects/billing.md"), Some(millis(mtime))).to_string();
        let back = log(&[serde_json::from_str(&line).unwrap()]).remove(0).question.unwrap();
        assert!(!plan_changed_in(&back, |_| Some(mtime)), "the same mtime read back is no change");
        let old = line.replace(&format!("\"plan_at_ms\":{}", millis(mtime)), &format!("\"plan_at\":{mtime}"));
        assert!(old.contains("\"plan_at\":"), "{old}");
        let back = log(&[serde_json::from_str(&old).unwrap()]).remove(0).question.unwrap();
        assert_eq!(back.plan_at, Some(millis(mtime)));
        assert!(!plan_changed_in(&back, |_| Some(mtime)));
    }

    #[test]
    fn a_vault_plan_names_the_note_and_copies_nothing() {
        let state = std::env::temp_dir().join(format!("kebbie-vault-plan-{}", std::process::id()));
        let reference = |plan: &str| plan_reference(plan, Path::new("/nowhere"), &state, "billing@web", "10");
        assert_eq!(reference("vault:Projects/payload-rename.md").unwrap(), "vault:Projects/payload-rename.md");
        assert_eq!(reference(" vault:/Projects/payload-rename ").unwrap(), "vault:Projects/payload-rename.md");
        assert!(reference("vault:").is_err());
        assert!(!state.exists(), "a vault plan writes nothing under the state dir");
        assert!(reference("plan.md").is_err(), "a file must exist to be kept");
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn the_question_text_lists_the_options_numbered_with_the_recommendation_and_the_plan() {
        let messages = log(&[record("q1", 10, "billing@web", &asked(), Some("vault:Projects/billing.md"), None)]);
        assert_eq!(text(&messages[0]), "Which queue should retries use?\n1. Sidekiq: reuse the jobs we have\n2. Solid Queue (recommended): one less service\nplan: vault:Projects/billing.md");
        let plain = log(&[json!({ "id": "m", "at": 1, "from": "a@x", "to": "lead", "text": "hello", "state": "delivered" })]);
        assert_eq!(text(&plain[0]), "hello");
        assert!(answer_text(&plain[0], Some(0), "").unwrap_err().contains("not a question"));
    }

    #[test]
    fn a_question_belongs_to_its_task_by_address_or_bare_name() {
        let messages = log(&[record("q1", 10, "billing@web", &asked(), None, None)]);
        assert!(of_task(&messages[0], "billing@web") && of_task(&messages[0], "billing"));
        assert!(!of_task(&messages[0], "billing@api") && !of_task(&messages[0], "bill") && !of_task(&messages[0], "web"));
    }

    #[test]
    fn the_options_are_one_line_each_and_odd_spacing_in_them_is_collapsed() {
        let asked = parse(&["  A  :  one\nline ", "B: two"], Some(" 1 "), false, "Q\n\n?").unwrap();
        assert_eq!(asked.options[0], ("A".to_string(), "one line".to_string()));
        assert_eq!(asked.text, "Q ?");
        let colon_in_meaning = parse(&["A: at 10:30", "B: two"], Some("1"), false, "Q?").unwrap();
        assert_eq!(colon_in_meaning.options[0], ("A".to_string(), "at 10:30".to_string()), "the first colon splits");
        assert!(parse(&["A: one", "B: two"], Some("1x"), false, "Q?").unwrap_err().contains("--recommend is the number"));
    }

    #[test]
    fn a_plan_file_is_kept_by_its_path_relative_to_where_ask_ran_and_a_vault_plan_is_only_named() {
        let base = std::env::temp_dir().join(format!("kebbie-plan-ref-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (cwd, state) = (base.join("wt1.app"), base.join("state"));
        fs::create_dir_all(cwd.join("docs")).unwrap();
        fs::write(cwd.join("docs/plan.md"), "# plan").unwrap();
        let kept = plan_reference("docs/plan.md", &cwd, &state, "billing@app", "7").unwrap();
        assert_eq!(kept, state.join("plans/billing@app-7.md").display().to_string());
        assert_eq!(fs::read_to_string(&kept).unwrap(), "# plan");
        assert!(cwd.join("docs/plan.md").exists(), "a file of the task's own is copied, not moved");
        let outside = base.join("elsewhere.md");
        fs::write(&outside, "outside").unwrap();
        assert!(plan_reference("../elsewhere.md", &cwd, &state, "billing@app", "8").is_ok(), "any file the task can read may be its plan; the board shows the user what it is");
        assert_eq!(plan_reference("vault:/Projects/x", &cwd, &state, "billing@app", "9").unwrap(), "vault:Projects/x.md");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn an_option_ending_in_the_comment_mark_takes_the_users_comment_and_the_answer_needs_it() {
        let asked = parse(&["Approve: build it", "Approve with changes: build it, taking your comment in +comment", "Tell me: write it   +comment  "], Some("1"), false, "Mock ok?").unwrap();
        assert_eq!(asked.options[1], ("Approve with changes".to_string(), "build it, taking your comment in".to_string()), "the mark is not part of the meaning");
        assert_eq!(asked.options[2].1, "write it");
        assert_eq!(asked.comment, [1, 2]);
        assert_eq!(parse(&["A: x+comment", "B: y"], Some("1"), false, "Q?").unwrap().comment, Vec::<usize>::new(), "only a mark after a space counts");
        let messages = log(&[record("q1", 10, "web@x", &asked, None, None)]);
        assert_eq!(messages[0].question.as_ref().unwrap().comment, [1, 2], "the mark survives the log");
        assert!(text(&messages[0]).contains("2. Approve with changes: build it, taking your comment in (with the user's comment)"), "{}", text(&messages[0]));
        assert!(question_copy(&messages[0], true).contains("Tell me: write it (with the user's comment)"), "the lead settling it while the user is away sees it too");
        assert!(answer_text(&messages[0], Some(1), " ").unwrap_err().contains("Approve with changes takes the user's comment"));
        assert!(answer_text(&messages[0], Some(1), "smaller").unwrap().ends_with("Their comment: smaller"));
        assert!(answer_text(&messages[0], Some(0), "").is_ok(), "an option without the mark needs no comment");
    }

    #[test]
    fn a_plan_takes_a_comment_on_its_three_commented_answers_also_from_a_record_written_before_the_mark() {
        let plan = parse(&[], None, true, BRIEF).unwrap();
        assert_eq!(plan.comment, PLAN_COMMENT);
        let old = log(&[json!({ "id": "q", "at": 1, "from": "a@x", "to": "you", "text": "Approve this plan?", "state": "asked", "question": { "options": PLAN_OPTIONS.iter().map(|(label, meaning)| json!({ "label": label, "meaning": meaning })).collect::<Vec<_>>(), "recommend": 1, "plan": "vault:Projects/a.md" } })]);
        assert_eq!(old[0].question.as_ref().unwrap().comment, PLAN_COMMENT);
        assert!(answer_text(&old[0], Some(2), "").is_err() && answer_text(&old[0], Some(0), "").is_ok());
    }

    #[test]
    fn every_answer_reaches_the_fault_watcher_under_the_task_it_shows_under() {
        use crate::permit::Caller;
        let from = format!("lateanswer{}@web", std::process::id());
        let (first, newer) = (messages::new_id("question"), messages::new_id("question"));
        messages::append(&record(&first, messages::now(), &from, &asked(), None, None)).unwrap();
        messages::append(&record(&newer, messages::now() + 1, &from, &asked(), None, None)).unwrap();
        crate::faults::capture::HEARD.with(|heard| heard.borrow_mut().clear());
        answer_as(&Caller::User, &first, None, "you asked this twice already").unwrap();
        answer_as(&Caller::User, &newer, Some(0), "").unwrap();
        let heard = crate::faults::capture::HEARD.with(|heard| heard.borrow().clone());
        assert_eq!(heard.iter().map(|(task, label, comment)| (task.as_str(), label.as_deref(), comment.as_str())).collect::<Vec<_>>(), [(from.as_str(), None, "you asked this twice already"), (from.as_str(), Some("Sidekiq"), "")], "a late answer reaches the watcher as an open one does");
        let reviewed = format!("heardreview{}@web", std::process::id());
        let review = messages::new_id("question");
        let confirm = parse(&["Confirm: the review passes", "Change it: the task reworks it"], Some("1"), false, "Your review asks: drop the old export?").unwrap();
        let mut asked_review = record(&review, messages::now() + 2, "kebbie", &confirm, None, None);
        asked_review["kind"] = json!(crate::review::QUESTION_KIND);
        asked_review["about"] = json!(crate::review::question_about(&reviewed));
        messages::append(&asked_review).unwrap();
        let state = state_dir().unwrap();
        let blocked = format!("heardobstacle{}@web", std::process::id());
        crate::obstacle::forget_in(&state, &blocked);
        let worktree = crate::sh::test_dir("heard-obstacle");
        crate::obstacle::raise_in(&state, &blocked, &worktree, crate::obstacle::Source::Task, "first", "Export", true, 1).unwrap();
        let second = crate::obstacle::raise_in(&state, &blocked, &worktree, crate::obstacle::Source::Task, "second", "export", true, 2).unwrap().0.unwrap();
        crate::obstacle::ask_replan(&state, &blocked, &second).unwrap();
        let obstacle = messages::load().into_iter().rev().find(|message| message.about.as_deref() == Some(crate::obstacle::question_about(&blocked, &second.id).as_str())).unwrap().id;
        crate::faults::capture::HEARD.with(|heard| heard.borrow_mut().clear());
        answer_as(&Caller::User, &review, Some(1), "keep the export").unwrap();
        answer_as(&Caller::User, &obstacle, Some(1), "").unwrap();
        let heard = crate::faults::capture::HEARD.with(|heard| heard.borrow().clone());
        assert_eq!(heard.iter().map(|(task, label, comment)| (task.as_str(), label.as_deref(), comment.as_str())).collect::<Vec<_>>(), [(reviewed.as_str(), Some("Change it"), "keep the export"), (blocked.as_str(), Some("Plan again"), "")], "a review's and an obstacle's answer reach the watcher under the task they show under");
        crate::obstacle::forget_in(&state, &blocked);
        let _ = std::fs::remove_dir_all(worktree);
    }
}

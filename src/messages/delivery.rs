use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::lead::state_dir;
use crate::inbox::Via;
use crate::peers::{self, Session};
use crate::questions;
use crate::sh::Result;
use crate::status::LEAD_LABEL;
use super::{HAND_KIND, Lock, Message, NOTICE_KIND, PROMPT_KIND, QUEUED_KIND, ROTATE_BYTES, RULES_KIND, USER_LABEL, append_in, by_task, holds, load, load_in, new_id, now};

pub const WAITING: &str = "is waiting for an answer";

// Nothing is ever typed into a question: a session waiting for an answer, or with no Claude, gets the message later.
pub fn hold_reason(session: &Session) -> Option<&'static str> {
    match (&session.pane, session.status.as_deref()) {
        (None, _) => Some("has no Claude running"),
        (Some(_), Some("blocked")) => Some(WAITING),
        _ => None,
    }
}

fn blocked(session: &Session) -> bool {
    session.pane.is_some() && session.status.as_deref() == Some("blocked")
}

// A session at a prompt of its Claude's own is reached through its live inbox, which Claude Code hands over once the prompt closes; without one it waits.
fn reach_hold(dir: &Path, session: &Session, session_of: SessionOf) -> Option<&'static str> {
    hold_reason(session).filter(|_| !(blocked(session) && live(dir, session, session_of)))
}

fn live(dir: &Path, session: &Session, session_of: SessionOf) -> bool {
    session.pane.as_deref().is_some_and(|pane| crate::inbox::live_in(dir, pane, &session.address, session_of))
}

// Every line after the header is indented, so no text a session sends can start a line with [from you].
pub fn delivered(from: &str, text: &str) -> String {
    format!("[from {from}] {}", indented(text))
}

// Text with every line break, whatever character spells it, turned into a newline and two spaces.
pub fn indented(text: &str) -> String {
    let text: String = text.chars().map(|character| if matches!(character, '\r' | '\u{0b}' | '\u{0c}' | '\u{85}' | '\u{2028}' | '\u{2029}') { '\n' } else { character }).collect();
    text.split('\n').collect::<Vec<_>>().join("\n  ")
}

pub(crate) fn typed_form(message: &Message) -> String {
    if message.kind.as_deref() == Some(PROMPT_KIND) { message.text.clone() } else { typed_text(&message.from, &message.to, &message.text) }
}

// What of a message is typed whether it goes alone or in a batch, so a check for it finds it in either.
pub(super) fn part(message: &Message) -> String {
    if message.kind.as_deref() == Some(PROMPT_KIND) { message.text.clone() } else { delivered(&message.from, &message.text) }
}

pub const LEAD_CUE: &str = "(kebbie: work silently; end in 1 to 3 lines, 🔴 on each that needs the user, else one line)";

// A message that starts a lead turn carries the cue for how that turn ends; the user's own word does not.
pub(super) fn typed_text(from: &str, to: &str, text: &str) -> String {
    let typed = delivered(from, text);
    if !cued(from, to) {
        return typed;
    }
    format!("{typed}\n  {LEAD_CUE}")
}

pub(super) fn cued(from: &str, to: &str) -> bool {
    to == LEAD_LABEL && from != USER_LABEL && from != LEAD_LABEL
}

pub const DRAFT_HOLD: &str = "has a draft in its input box";
pub const EARLIER_TYPING: &str = "is still taking the messages kebbie typed for it just now";
pub(super) const TYPED_FOR: u64 = 10;

pub(super) fn typed_file(dir: &Path, address: &str) -> PathBuf {
    dir.join("typed").join(address)
}

pub(super) fn note_typed(dir: &Path, address: &str) {
    let _ = crate::state::write(&typed_file(dir, address), now().to_string());
}

// The box seen as a draft right after kebbie typed into it, in this pass or a recent one, holds kebbie's own text.
pub(super) fn kebbies_own<'a>(dir: &Path, address: &str, why: &'a str) -> &'a str {
    let recent = fs::read_to_string(typed_file(dir, address)).ok().and_then(|at| at.trim().parse::<u64>().ok()).is_some_and(|at| now().saturating_sub(at) <= TYPED_FOR);
    if why == DRAFT_HOLD && recent { EARLIER_TYPING } else { why }
}

pub(super) type TypeInto<'a> = &'a mut dyn FnMut(&str, &str, &str) -> std::result::Result<Via, crate::typing::Refused>;

// A session's message that reaches the lead ends the user's word: one Claude's inbox brings in mid-turn fires no prompt hook to do it.
fn deliver(dir: &Path, session: &Session, text: &str, type_into: TypeInto, session_of: SessionOf) -> std::result::Result<Via, &'static str> {
    let via = reach(dir, session, text, type_into, session_of);
    if via.is_ok() && session.address == LEAD_LABEL && crate::word::from_sessions(text) {
        crate::word::clear(dir);
    }
    via
}

fn reach(dir: &Path, session: &Session, text: &str, type_into: TypeInto, session_of: SessionOf) -> std::result::Result<Via, &'static str> {
    if let Some(reason) = reach_hold(dir, session, session_of) {
        return Err(reason);
    }
    let pane = session.pane.as_deref().unwrap_or_default();
    if blocked(session) {
        return match crate::inbox::inbox_only_in(dir, pane, text, &session.address, session_of) {
            Some(Ok(())) => Ok(Via::Inbox),
            _ => Err(WAITING),
        };
    }
    match type_into(pane, text, &session.address) {
        Ok(via) => Ok(via),
        Err(crate::typing::Refused::Draft) => Err(DRAFT_HOLD),
        Err(crate::typing::Refused::Unreadable) => Err("shows no input box to type into"),
        Err(crate::typing::Refused::Failed(error)) if error.contains("agent_blocked") => Err(WAITING),
        Err(crate::typing::Refused::Failed(_)) => Err("could not be reached"),
    }
}

// A task with a question open waits for its answer: a message typed into it would start a turn and drop the question, so only the answer itself (about that question) reaches it.
pub const QUESTION_HOLD: &str = "waits for the user's answer to its question";
pub const READY_HOLD: &str = "is ready, and kebbie's notice asks nothing of it, so it goes with the next message that does";

// A task whose latest report is ready waits on the user, so kebbie's notice waits too rather than waking it for nothing.
fn ready(messages: &[Message], address: &str) -> bool {
    address != LEAD_LABEL && super::latest_reports(messages).get(address).and_then(|report| report.report.as_ref()).is_some_and(|report| report.state == "ready")
}

fn quiet_notice(message: &Message, messages: &[Message]) -> bool {
    message.held && message.kind.as_deref() == Some(NOTICE_KIND) && ready(messages, &message.to)
}

fn wakes(messages: &[Message], address: &str) -> bool {
    messages.iter().any(|message| message.held && message.to == address && !quiet_notice(message, messages))
}

fn queued(message: &Message) -> bool {
    message.kind.as_deref() == Some(QUEUED_KIND)
}

fn working(session: &Session) -> bool {
    session.status.as_deref() == Some("working")
}

// The user's queued word does not hold back what sessions send each other, which goes as it did before.
fn earlier_held(messages: &[Message], address: &str) -> bool {
    messages.iter().any(|message| message.held && message.to == address && !queued(message) && !quiet_notice(message, messages))
}

pub fn question_hold(about: Option<&str>, open_question: Option<&str>) -> Option<&'static str> {
    open_question.filter(|id| about != Some(*id)).map(|_| QUESTION_HOLD)
}

// A held message to the lead about a question is dropped once the question is settled.
pub(super) fn stale(message: &Message, open: &[&Message]) -> bool {
    message.to == LEAD_LABEL && message.about.as_ref().is_some_and(|id| !open.iter().any(|question| &question.id == id))
}

fn flush_held(sessions: &[Session]) -> Result<usize> {
    let dir = state_dir()?;
    let from_device = super::deliver_device_in(&dir, sessions, &mut |pane, text| crate::typing::prompt(pane, text, LEAD_LABEL))?;
    Ok(from_device + flush_held_in(&dir, sessions, &mut crate::inbox::prompt, &heard, &rules_check_wanted)?)
}

// A rules check is wanted while its task still waits for one, a hand-over always; either only while its Claude has not taken it since it was first typed.
fn rules_check_wanted(message: &Message, session: &Session) -> bool {
    let rules = message.kind.as_deref() == Some(RULES_KIND);
    (!rules || crate::tasks::rules_check_task(&message.text).is_some_and(crate::tasks::awaits_check))
        && !session.pane.as_deref().is_some_and(|pane| crate::typing::taken_by(pane, &part(message), message.at * 1000))
}

fn heard(address: &str, since: u64) -> bool {
    let Some((task, repo)) = address.split_once('@') else { return false };
    let Some(repo) = crate::repo::checkout_named(repo) else { return false };
    crate::tasks::task_slots(&repo).ok().and_then(|slots| slots.into_iter().find(|slot| slot.task.as_deref() == Some(task)))
        .and_then(|slot| crate::tasks::transcript(&repo, &slot)).and_then(|(agent, file)| Some((agent, fs::read_to_string(file).ok()?)))
        .is_some_and(|(agent, text)| typed_by_user_since(agent, &text, since))
}

pub(super) fn typed_by_user_since(agent: crate::agent::Agent, transcript: &str, since: u64) -> bool {
    agent.user_messages_at(transcript).iter().any(|(at, text)| at.is_some_and(|at| at >= since * 1000) && !text.starts_with("[from "))
}

type Wanted<'a> = &'a dyn Fn(&Message, &Session) -> bool;
type Live<'a> = &'a dyn Fn(&Session) -> bool;
type SessionOf<'a> = crate::inbox::SessionOf<'a>;

// A rules check or a hand-over waits out its Claude's turn, and goes when its Claude took it after all, or for a rules check when a newer one for the same task or an approval made it moot.
fn sent_again_waits(dir: &Path, message: &Message, messages: &[Message], session: &Session, wanted: Wanted, live: Live) -> Result<bool> {
    let task = crate::tasks::rules_check_task(&message.text);
    let after = messages.iter().position(|other| other.id == message.id).map_or(messages.len(), |at| at + 1);
    let rules = message.kind.as_deref() == Some(RULES_KIND);
    let newer = rules && messages[after..].iter().any(|other| other.to == message.to && other.kind.as_deref() == Some(RULES_KIND) && crate::tasks::rules_check_task(&other.text) == task);
    if newer || !wanted(message, session) {
        append_in(dir, &json!({ "id": message.id, "at": now(), "state": "dropped" }), ROTATE_BYTES)?;
        return Ok(true);
    }
    if session.status.as_deref() == Some("working") && !live(session) {
        note_why(dir, message, BUSY_HOLD)?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn flush_held_in(dir: &Path, sessions: &[Session], type_into: TypeInto, heard: &dyn Fn(&str, u64) -> bool, wanted: Wanted) -> Result<usize> {
    flush_typing_in(dir, sessions, type_into, heard, wanted, &crate::inbox::herdr_session).map(|(delivered, _)| delivered)
}

// What it delivered, and the sessions it typed into: their boxes hold kebbie's own text for a moment.
pub(super) fn flush_typing_in(dir: &Path, sessions: &[Session], type_into: TypeInto, heard: &dyn Fn(&str, u64) -> bool, wanted: Wanted, session_of: SessionOf) -> Result<(usize, HashSet<String>)> {
    let live = |session: &Session| live(dir, session, session_of);
    let messages = load_in(dir);
    let open = questions::open_now(&messages);
    let mut delivered = 0;
    let mut held: Vec<&Message> = messages.iter().filter(|message| message.held).collect();
    held.sort_by_key(|message| message.kind.as_deref() != Some(PROMPT_KIND));
    let mut typed_into = HashSet::new();
    let mut for_lead: Vec<&Message> = Vec::new();
    let mut gone_with: HashSet<&str> = HashSet::new();
    let all_queued: Vec<&Message> = held.iter().copied().filter(|message| queued(message)).collect();
    for message in held {
        if gone_with.contains(message.id.as_str()) {
            continue;
        }
        if message.kind.as_deref() == Some(super::DEVICE_KIND) {
            continue;
        }
        if stale(message, &open) {
            append_in(dir, &json!({ "id": message.id, "at": now(), "state": "dropped" }), ROTATE_BYTES)?;
            continue;
        }
        let Some(session) = sessions.iter().find(|session| session.address == message.to) else { continue };
        let open_question = questions::holding(&open, &session.address);
        if quiet_notice(message, &messages) && !wakes(&messages, &session.address) {
            note_why(dir, message, READY_HOLD)?;
            continue;
        }
        if queued(message) && working(session) {
            note_why(dir, message, TURN_HOLD)?;
            continue;
        }
        if queued(message) && session.address != LEAD_LABEL && reach_hold(dir, session, session_of).is_none() {
            let batch: Vec<&Message> = all_queued.iter().copied().filter(|other| other.to == message.to).collect();
            gone_with.extend(batch.iter().map(|other| other.id.as_str()));
            let text = batch.iter().map(|other| typed_form(other)).collect::<Vec<_>>().join("\n\n");
            match deliver(dir, session, &text, type_into, session_of) {
                Ok(via) => {
                    if via != Via::Inbox {
                        note_typed(dir, &session.address);
                        typed_into.insert(session.address.clone());
                    }
                    for other in &batch {
                        append_in(dir, &json!({ "id": other.id, "at": now(), "state": "delivered", "via": via.word() }), ROTATE_BYTES)?;
                    }
                    delivered += batch.len();
                }
                Err(why) if !typed_into.contains(&session.address) => {
                    for other in &batch {
                        note_why(dir, other, kebbies_own(dir, &session.address, why))?;
                    }
                }
                Err(_) => {}
            }
            continue;
        }
        let question = if queued(message) { None } else { question_hold(message.about.as_deref(), open_question) };
        if let Some(why) = question.or_else(|| reach_hold(dir, session, session_of)) {
            note_why(dir, message, why)?;
            continue;
        }
        if SENT_AGAIN.contains(&message.kind.as_deref().unwrap_or_default()) && sent_again_waits(dir, message, &messages, session, wanted, &live)? {
            continue;
        }
        if session.address == LEAD_LABEL {
            for_lead.push(message);
            continue;
        }
        let prompt = message.kind.as_deref() == Some(PROMPT_KIND);
        if prompt && heard(&message.to, message.at) {
            append_in(dir, &json!({ "id": message.id, "at": now(), "state": "dropped" }), ROTATE_BYTES)?;
            crate::routines::trust_answered_in(dir, &message.to);
            continue;
        }
        match deliver(dir, session, &typed_form(message), type_into, session_of) {
            Ok(via) => {
                if via != Via::Inbox {
                    note_typed(dir, &session.address);
                    typed_into.insert(session.address.clone());
                }
                append_in(dir, &json!({ "id": message.id, "at": now(), "state": "delivered", "via": via.word() }), ROTATE_BYTES)?;
                if prompt {
                    crate::routines::trust_answered_in(dir, &message.to);
                }
                delivered += 1;
            }
            Err(why) if !typed_into.contains(&session.address) => note_why(dir, message, kebbies_own(dir, &session.address, why))?,
            Err(_) => {}
        }
    }
    for_lead.sort_by_key(|message| message.kind.as_deref() != Some(crate::menu::KIND));
    if let Some(lead) = sessions.iter().find(|session| session.address == LEAD_LABEL).filter(|_| !for_lead.is_empty()) {
        let text = if let [one] = for_lead.as_slice() { typed_form(one) } else { batch_text(dir, &for_lead) };
        match deliver(dir, lead, &text, type_into, session_of) {
            Ok(via) => {
                if via != Via::Inbox {
                    note_typed(dir, LEAD_LABEL);
                    typed_into.insert(LEAD_LABEL.to_string());
                }
                for message in &for_lead {
                    append_in(dir, &json!({ "id": message.id, "at": now(), "state": "delivered", "via": via.word() }), ROTATE_BYTES)?;
                }
                delivered += for_lead.len();
            }
            Err(why) => {
                for message in &for_lead {
                    note_why(dir, message, kebbies_own(dir, LEAD_LABEL, why))?;
                }
            }
        }
    }
    Ok((delivered, typed_into))
}

// What was held for the lead goes as one message, grouped by task, a prompt that blocks a task first, with one cue at the end.
pub(super) fn batch_text(dir: &Path, messages: &[&Message]) -> String {
    let urgent = messages.first().is_some_and(|message| message.kind.as_deref() == Some(crate::menu::KIND));
    let lines = by_task(dir, messages, |message| format!("- {}", part(message)));
    let cue = if messages.iter().any(|message| cued(&message.from, &message.to)) { format!("\n{LEAD_CUE}") } else { String::new() };
    let first = if urgent { "; the first blocks a task" } else { "" };
    delivered("kebbie", &format!("{} messages for you, by task{first}:\n{}{cue}", messages.len(), lines.join("\n")))
}

// A held message keeps the latest reason it waits, written only when it changes, so the board can say why.
pub(super) fn note_why(dir: &Path, message: &Message, why: &str) -> Result<()> {
    if message.why.as_deref() == Some(why) {
        return Ok(());
    }
    append_in(dir, &json!({ "id": message.id, "at": now(), "state": "held", "why": why }), ROTATE_BYTES)
}

// kebbie's own requests that a Claude did not take are typed again; a tell between sessions is only reported.
const SENT_AGAIN: [&str; 2] = [RULES_KIND, HAND_KIND];
pub const BUSY_HOLD: &str = "did not take it mid-turn; it goes again when the turn ends";

// A rules check or hand-over Claude did not take is held again, so the next flush retypes it once the lead is free; other messages are only reported.
pub fn hold_again(to: &str, typed: &str) -> Result<bool> {
    let dir = state_dir()?;
    let _lock = Lock::take_in(&dir, true)?;
    hold_again_in(&dir, to, typed)
}

// A batch the lead did not take holds again each rules check it carried; one message sent alone holds only itself.
pub(super) fn hold_again_in(dir: &Path, to: &str, typed: &str) -> Result<bool> {
    let messages = load_in(dir);
    let mut parts = HashSet::new();
    let again: Vec<&Message> = messages.iter().rev()
        .filter(|message| message.to == to && !message.held && SENT_AGAIN.contains(&message.kind.as_deref().unwrap_or_default()) && crate::typing::holds_part(typed, &part(message)))
        .filter(|message| parts.insert(part(message))).collect();
    for message in &again {
        append_in(dir, &json!({ "id": message.id, "at": now(), "state": "held", "why": BUSY_HOLD }), ROTATE_BYTES)?;
    }
    Ok(!again.is_empty())
}

pub fn hold_prompt(to: &str, text: &str) -> Result<()> {
    hold_prompt_in(&state_dir()?, to, text)
}

pub(super) fn hold_prompt_in(dir: &Path, to: &str, text: &str) -> Result<()> {
    let _lock = if holds(dir) { None } else { Lock::take_in(dir, true)? };
    append_in(dir, &json!({ "id": new_id("prompt"), "at": now(), "from": "kebbie", "to": to, "text": text, "state": "held", "kind": PROMPT_KIND }), ROTATE_BYTES)
}

pub fn drop_held_prompts(to: &str) -> Result<()> {
    drop_held_prompts_in(&state_dir()?, to)
}

pub(super) fn drop_held_prompts_in(dir: &Path, to: &str) -> Result<()> {
    let _lock = if holds(dir) { None } else { Lock::take_in(dir, true)? };
    for message in load_in(dir).iter().filter(|message| message.held && message.to == to && message.kind.as_deref() == Some(PROMPT_KIND)) {
        append_in(dir, &json!({ "id": message.id, "at": now(), "state": "dropped" }), ROTATE_BYTES)?;
    }
    Ok(())
}

// A task's life ended: what kebbie still held for it, its prompt, hand-overs and the lead's rules check of it, would reach a later task by the same name.
pub fn drop_held_for_ended(address: &str) -> Result<()> {
    drop_held_for_ended_in(&state_dir()?, address)
}

pub(super) fn drop_held_for_ended_in(dir: &Path, address: &str) -> Result<()> {
    let _lock = if holds(dir) { None } else { Lock::take_in(dir, true)? };
    let kebbies = |message: &Message| match message.kind.as_deref() {
        Some(PROMPT_KIND | HAND_KIND | NOTICE_KIND | QUEUED_KIND) => message.to == address,
        Some(RULES_KIND) => crate::tasks::rules_check_task(&message.text) == Some(address),
        _ => false,
    };
    for message in load_in(dir).iter().filter(|message| message.held && kebbies(message)) {
        append_in(dir, &json!({ "id": message.id, "at": now(), "state": "dropped" }), ROTATE_BYTES)?;
    }
    Ok(())
}

// Held messages to sessions that are free again; the board runs this every few seconds, and so does `kebbie messages`.
pub fn flush() -> Result<usize> {
    if !load().iter().any(|message| message.held) {
        return Ok(0);
    }
    let Some(_lock) = Lock::take(false)? else { return Ok(0) };
    flush_held(&peers::sessions()?)
}

pub(super) fn send(from: &str, recipients: &[&Session], text: &str, sessions: &[Session]) -> Result<Vec<String>> {
    let _lock = Lock::take(true)?;
    send_locked(from, recipients, text, sessions, None, None)
}

// The caller holds the lock. A message about the recipient's open question is the answer to it: it goes ahead of what is held for the recipient, and closes the question.
pub fn send_locked(from: &str, recipients: &[&Session], text: &str, sessions: &[Session], about: Option<&str>, kind: Option<&str>) -> Result<Vec<String>> {
    send_locked_in(&state_dir()?, from, recipients, text, sessions, about, kind, &mut crate::inbox::prompt)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn send_locked_in(dir: &Path, from: &str, recipients: &[&Session], text: &str, sessions: &[Session], about: Option<&str>, kind: Option<&str>, type_into: TypeInto) -> Result<Vec<String>> {
    send_reaching_in(dir, from, recipients, text, sessions, about, kind, type_into, &crate::inbox::herdr_session)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn send_reaching_in(dir: &Path, from: &str, recipients: &[&Session], text: &str, sessions: &[Session], about: Option<&str>, kind: Option<&str>, type_into: TypeInto, session_of: SessionOf) -> Result<Vec<String>> {
    let (_, typed_into) = flush_typing_in(dir, sessions, type_into, &heard, &rules_check_wanted, session_of)?;
    let mut report = Vec::new();
    for (index, session) in recipients.iter().enumerate() {
        let messages = load_in(dir);
        let open = questions::open_now(&messages);
        let question = open.iter().find(|question| question.from == session.address);
        let earlier_held = earlier_held(&messages, &session.address);
        let answering = question.is_some_and(|question| about == Some(question.id.as_str()));
        let quiet: Vec<&Message> = messages.iter().filter(|message| message.to == session.address && quiet_notice(message, &messages)).collect();
        let typed = quiet.iter().map(|notice| typed_form(notice)).chain([typed_text(from, &session.address, text)]).collect::<Vec<_>>().join("\n\n");
        let outcome = match question_hold(about, questions::holding(&open, &session.address)) {
            Some(reason) => Err(reason),
            None if earlier_held && !answering => Err("still has earlier messages held"),
            None if kind == Some(NOTICE_KIND) && ready(&messages, &session.address) => Err(READY_HOLD),
            None => match deliver(dir, session, &typed, type_into, session_of) {
                Err(DRAFT_HOLD) if typed_into.contains(&session.address) => Err(EARLIER_TYPING),
                Ok(via) => {
                    if via != Via::Inbox {
                        note_typed(dir, &session.address);
                    }
                    Ok(via)
                }
                Err(why) => Err(kebbies_own(dir, &session.address, why)),
            },
        };
        let id = new_id(&index.to_string());
        let mut record = json!({ "id": id, "at": now(), "from": from, "to": session.address, "text": text, "state": if outcome.is_ok() { "delivered" } else { "held" } });
        match outcome {
            Ok(via) => record["via"] = json!(via.word()),
            Err(why) => record["why"] = json!(why),
        }
        if let Some(about) = about {
            record["about"] = json!(about);
        }
        if let Some(kind) = kind {
            record["kind"] = json!(kind);
        }
        append_in(dir, &record, ROTATE_BYTES)?;
        if let Ok(via) = outcome {
            for notice in &quiet {
                append_in(dir, &json!({ "id": notice.id, "at": now(), "state": "delivered", "via": via.word() }), ROTATE_BYTES)?;
            }
        }
        if let Some(question) = question.filter(|_| answering) {
            append_in(dir, &json!({ "id": question.id, "at": now(), "state": "answered" }), ROTATE_BYTES)?;
        }
        report.push(match outcome {
            Ok(_) => format!("Told {}.", session.address),
            Err(QUESTION_HOLD) => format!("{0} {QUESTION_HOLD}; held until the user answers it, or the user or the lead runs kebbie release {0}.", session.address),
            Err(READY_HOLD) => format!("{} {READY_HOLD}.", session.address),
            Err(reason) => format!("{} {reason}; held, and delivered when it is free.", session.address),
        });
    }
    Ok(report)
}

// A lone "-" after the recipient reads the message from stdin, as kebbie ask - does; any other words are the message.
pub fn tell_text(words: &[String], stdin: &mut dyn std::io::Read) -> Result<String> {
    if words != ["-"] {
        return Ok(words.join(" "));
    }
    let mut text = String::new();
    stdin.read_to_string(&mut text).map_err(|error| format!("kebbie tell: stdin: {error}"))?;
    Ok(text)
}

pub fn tell(cwd: &Path, to: &str, text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Err("kebbie tell needs a message: kebbie tell <task|task@repo|lead> \"<text>\"".to_string());
    }
    let from = peers::me(cwd).unwrap_or_else(|| outside_sender(cwd, crate::permit::agent_above()));
    let sessions = peers::sessions()?;
    let to = crate::lead::state_dir().ok().and_then(|state| crate::projects::lead_of(&state, &from, to, &sessions)).unwrap_or_else(|| to.to_string());
    let recipients = peers::resolve(&to, &from, &sessions)?;
    Ok(send(&from, &recipients, text.trim(), &sessions)?.join("\n"))
}

// A sender kebbie did not start is named by where it runs, never as the user or the lead, with no line break or bracket a header could hide in.
pub fn outside_sender(cwd: &Path, agent: Option<crate::agent::Agent>) -> String {
    let dir: String = cwd.display().to_string().chars().map(|character| if character.is_control() || matches!(character, '[' | ']') || character.is_whitespace() && character != ' ' { '?' } else { character }).collect();
    match agent {
        Some(agent) => format!("a {} session in {dir}", agent.name()),
        None => format!("a shell in {dir}"),
    }
}

pub const TURN_HOLD: &str = "waits for its turn to end";
const EARLIER_QUEUED: &str = "goes after your earlier queued messages";

// What the user writes to a session from the board: it goes in now while the session is at rest, and waits for the turn to end while it works, where the user can still change it or steer with it.
pub fn queue_from_user(address: &str, text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Err("an empty message is not sent".to_string());
    }
    let sessions = peers::sessions()?;
    let session = sessions.iter().find(|session| session.address == address).ok_or_else(|| format!("{address} has no session kebbie knows"))?;
    let dir = state_dir()?;
    let _lock = Lock::take_in(&dir, true)?;
    queue_in(&dir, session, text.trim(), &mut crate::inbox::prompt, &crate::inbox::herdr_session)
}

pub(super) fn queue_in(dir: &Path, session: &Session, text: &str, type_into: TypeInto, session_of: SessionOf) -> Result<String> {
    let address = &session.address;
    let earlier = load_in(dir).iter().any(|message| message.held && &message.to == address && queued(message));
    let outcome = if working(session) {
        Err(TURN_HOLD)
    } else if earlier {
        Err(EARLIER_QUEUED)
    } else {
        match deliver(dir, session, &delivered(USER_LABEL, text), type_into, session_of) {
            Ok(via) => {
                if via != Via::Inbox {
                    note_typed(dir, address);
                }
                Ok(via)
            }
            Err(why) => Err(kebbies_own(dir, address, why)),
        }
    };
    let mut record = json!({ "id": new_id("queued"), "at": now(), "from": USER_LABEL, "to": address, "text": text, "kind": QUEUED_KIND, "state": if outcome.is_ok() { "delivered" } else { "held" } });
    match outcome {
        Ok(via) => record["via"] = json!(via.word()),
        Err(why) => record["why"] = json!(why),
    }
    append_in(dir, &record, ROTATE_BYTES)?;
    Ok(match outcome {
        Ok(_) => "Sent".to_string(),
        Err(TURN_HOLD) => "Queued: it goes in when its turn ends".to_string(),
        Err(why) => format!("Queued: its Claude {why}; it goes in once that clears"),
    })
}

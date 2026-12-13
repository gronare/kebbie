use std::path::Path;

use crate::lead::state_dir;
use crate::peers::{self, Session};
use crate::sh::Result;
use serde_json::json;

use super::{Lock, QUEUED_KIND, ROTATE_BYTES, USER_LABEL, append_in, load_in, new_id, now};
use super::force::{Override, force_in};

pub type Interrupt<'a> = &'a mut dyn FnMut(&Session) -> Result<()>;
type TypeForced<'a> = &'a mut dyn FnMut(&str, &str, &str) -> std::result::Result<Option<String>, crate::typing::Refused>;

// The user's or the lead's word mid-turn: stops the session's turn, then delivers what is held for it and the new message as one prompt, as a forced delivery does.
pub fn tell_steered(to: &str, text: Option<&str>) -> Result<String> {
    steer_as(&crate::permit::caller(), to, text)
}

// The board steers as the user it runs for, whatever process tree it sits in.
pub fn steer_as(caller: &crate::permit::Caller, to: &str, text: Option<&str>) -> Result<String> {
    if text.is_some_and(|text| text.trim().is_empty()) {
        return Err("kebbie tell --steer needs a message: kebbie tell --steer <task|task@repo|lead> \"<text>\"".to_string());
    }
    let from = steerer(caller)?;
    let sessions = peers::sessions()?;
    let recipients = peers::resolve(to, from, &sessions)?;
    let dir = state_dir()?;
    let mut report = Vec::new();
    for session in recipients {
        report.push(steer_in(&dir, from, session, text.map(str::trim), &mut stop_turn, &mut crate::typing::prompt_forced)?);
    }
    Ok(report.join("\n"))
}

pub(super) fn steerer(caller: &crate::permit::Caller) -> Result<&'static str> {
    super::force::forcer(caller).map_err(|_| format!("steering is the user's or the lead's; {} cannot, since it stops another session's turn. Tell the lead what should change.", crate::permit::describe(caller)))
}

// Without a message of its own it delivers what is held, as the board does when you steer with what you queued.
pub(super) fn steer_in(dir: &Path, from: &str, session: &Session, text: Option<&str>, interrupt: Interrupt, type_forced: TypeForced) -> Result<String> {
    let address = &session.address;
    if text.is_none() && !load_in(dir).iter().any(|message| message.held && &message.to == address) {
        return Ok(format!("{address} has nothing held; nothing to steer with."));
    }
    if session.pane.is_none() {
        return Err(format!("{address} has no Claude running; nothing was sent"));
    }
    if session.status.as_deref() == Some("blocked") {
        return Err(format!("{address} shows a prompt of Claude's own (a question or a permission), where Esc would answer it; nothing was sent. Answer it in its Space first."));
    }
    // Taken before Esc, so no flush slips what is held into the turn the steer just stopped.
    let _lock = Lock::take_in(dir, true)?;
    let stopped = session.status.as_deref() == Some("working");
    if stopped && let Err(error) = interrupt(session) {
        let Some(text) = text else { return Ok(format!("{error}. What you queued stays queued.")) };
        append_in(dir, &json!({ "id": new_id("steered"), "at": now(), "from": from, "to": address, "text": text, "state": "held", "why": STILL_RUNNING }), ROTATE_BYTES)?;
        return Ok(format!("{error}. Your message is held, and goes to it as an ordinary message."));
    }
    let idle = Session { status: Some("idle".to_string()), ..session.clone() };
    let said = force_in(dir, from, &idle, text, type_forced, Override::Steer)?;
    Ok(if stopped { said.replacen("Steered ", "Steered (its turn stopped) ", 1) } else { said })
}

pub const STILL_RUNNING: &str = "its turn went on after Esc";

fn stop_turn(session: &Session) -> Result<()> {
    let pane = session.pane.as_deref().unwrap_or_default();
    let address = session.address.clone();
    let mut working = || peers::sessions().map(|sessions| sessions.iter().any(|now| now.address == address && now.status.as_deref() == Some("working"))).unwrap_or(true);
    let mut press = || crate::herdr::send_keys(pane, &["esc"]);
    crate::typing::interrupt(&mut working, &mut press, &mut |wait| std::thread::sleep(wait)).map_err(|error| format!("{}: {error}", session.address))
}


// Your queued message, changed before it goes in; only a message still held is changed.
pub fn edit_queued(id: &str, text: &str) -> Result<()> {
    let dir = state_dir()?;
    let _lock = Lock::take_in(&dir, true)?;
    edit_queued_in(&dir, id, Some(text))
}

pub fn drop_queued(id: &str) -> Result<()> {
    let dir = state_dir()?;
    let _lock = Lock::take_in(&dir, true)?;
    edit_queued_in(&dir, id, None)
}

pub(super) fn edit_queued_in(dir: &Path, id: &str, text: Option<&str>) -> Result<()> {
    let messages = load_in(dir);
    let Some(message) = messages.iter().find(|message| message.id == id && message.held && message.from == USER_LABEL && message.kind.as_deref() == Some(QUEUED_KIND)) else {
        return Err("that message has gone in already, or was dropped".to_string());
    };
    let record = match text.map(str::trim) {
        Some("") => return Err("an empty message is not kept; x drops it".to_string()),
        Some(text) => json!({ "id": message.id, "at": now(), "state": "held", "why": message.why, "edited": text }),
        None => json!({ "id": message.id, "at": now(), "state": "dropped" }),
    };
    append_in(dir, &record, ROTATE_BYTES)
}

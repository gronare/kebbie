use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::permit::Caller;
use crate::sh::Result;

pub const USAGE: &str = "kebbie discuss \"<topic>\" opens a discussion with the user in your Space, kebbie discuss --close \"<what you agreed>\" closes it in a turn the user began; the lead on the user's word, or the board, adds --task <task>";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Discussion {
    pub topic: String,
    pub at: u64,
    pub by: String,
}

fn file(state: &Path, address: &str) -> PathBuf {
    state.join("discussions").join(format!("{address}.json"))
}

pub fn load_in(state: &Path, address: &str) -> Option<Discussion> {
    serde_json::from_str(&fs::read_to_string(file(state, address)).ok()?).ok()
}

pub fn load(address: &str) -> Option<Discussion> {
    load_in(&crate::lead::state_dir().ok()?, address)
}

pub fn forget(state: &Path, address: &str) {
    let _ = fs::remove_file(file(state, address));
}

// What a card, a ready report or kebbie's own close meets while the user talks a topic through with the task.
pub fn refusal(discussion: &Discussion) -> String {
    format!("You are in a discussion with the user on \"{}\": talk it through in your Space, and once they say you are done, close it with kebbie discuss --close \"<what you agreed>\".", discussion.topic)
}

pub fn holds_in(state: &Path, address: &str) -> Result<()> {
    load_in(state, address).map_or(Ok(()), |discussion| Err(refusal(&discussion)))
}

pub fn holds(address: &str) -> Result<()> {
    crate::lead::state_dir().map_or(Ok(()), |state| holds_in(&state, address))
}

pub fn row(discussion: &Discussion) -> String {
    format!("discussing with you in its Space · {}", discussion.topic)
}

// The ways a discussion reaches the lead and the task, injected so a test sees each word said.
pub struct Effects<'a> {
    pub tell_lead: &'a mut dyn FnMut(&str, &str),
    pub tell_task: &'a mut dyn FnMut(&str, &str),
}

#[derive(Clone, Copy)]
pub struct Who<'a> {
    pub caller: &'a Caller,
    pub me: Option<&'a str>,
    pub task: Option<&'a str>,
}

// The task opens its own; the user, at the board or through the lead on their word, opens one for a task they name.
fn whose(Who { caller, me, task }: Who<'_>, resolve: &dyn Fn(&str) -> Result<String>) -> Result<(String, bool)> {
    match (caller, task) {
        (Caller::Task(own), None) => Ok((own.clone(), false)),
        (Caller::Task(own), Some(named)) if me == Some(own.as_str()) && resolve(named).ok().as_deref() == Some(own.as_str()) => Ok((own.clone(), false)),
        (Caller::Task(own), Some(_)) => Err(format!("{own} opens and closes only its own discussion")),
        (Caller::User, Some(named)) => resolve(named).map(|address| (address, true)),
        (Caller::User, None) => Err(format!("Name the task the discussion is with: {USAGE}")),
        (Caller::Lead, _) => Err("The lead opens or closes a task's discussion only on the user's word in this turn; ask them in your chat first".to_string()),
        (other, _) => Err(format!("A discussion with the user is the task's or the user's; {} cannot", crate::permit::describe(other))),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn open_in(state: &Path, who: Who<'_>, topic: &str, now: u64, resolve: &dyn Fn(&str) -> Result<String>, effects: Effects<'_>) -> Result<String> {
    let topic = one_line(topic);
    if topic.is_empty() {
        return Err(format!("A discussion needs its topic: {USAGE}"));
    }
    let (address, for_task) = whose(who, resolve)?;
    if let Some(open) = load_in(state, &address) {
        return Err(format!("{address} is already in a discussion with the user on \"{}\"; close it before opening another", open.topic));
    }
    let discussion = Discussion { topic: topic.clone(), at: now, by: if for_task { crate::messages::USER_LABEL.to_string() } else { address.clone() } };
    crate::state::private_dir(&state.join("discussions"))?;
    crate::state::write(&file(state, &address), serde_json::to_string(&discussion).map_err(|error| error.to_string())?)?;
    (effects.tell_lead)(&address, &format!("{address} is in a discussion with the user in its Space on \"{topic}\". kebbie neither closes nor restarts it, and it asks no card and reports no ready, until the user closes it; leave the topic to them."));
    if for_task {
        (effects.tell_task)(&address, &format!("The user opened a discussion with you on \"{topic}\": they talk it through with you in your Space. Once they say you are done, close it in their turn with kebbie discuss --close \"<what you agreed>\"."));
        return Ok(format!("{address} is in a discussion with you on \"{topic}\"; talk it through in its Space."));
    }
    Ok(format!("You are in a discussion with the user on \"{topic}\". kebbie neither closes nor restarts you until it closes. Talk it through in your Space; once they say you are done, close it in their turn with kebbie discuss --close \"<what you agreed>\", and kebbie writes that line in your decisions."))
}

// The task closes on the user's word, in a turn they began; the user closes from the board with or without a line.
pub fn close_in(state: &Path, who: Who<'_>, agreed: &str, now: u64, resolve: &dyn Fn(&str) -> Result<String>, effects: Effects<'_>) -> Result<String> {
    let agreed = one_line(agreed);
    let (address, by_user) = whose(who, resolve)?;
    let discussion = load_in(state, &address).ok_or_else(|| format!("{address} is in no discussion with the user"))?;
    if !by_user {
        if agreed.is_empty() {
            return Err("Close it with the line you and the user agreed on: kebbie discuss --close \"<what you agreed>\"".to_string());
        }
        if !user_began_this_turn(state, &address) {
            return Err("Only the user closes a discussion: close it in a turn they began in your Space, once they say you are done".to_string());
        }
    }
    let line = if agreed.is_empty() { None } else { Some(format!("{}: {agreed}", discussion.topic)) };
    if let Some(line) = &line {
        crate::decisions::write(state, &address, line, now)?;
    }
    forget(state, &address);
    let outcome = line.as_deref().map_or_else(|| "with no line agreed".to_string(), |line| format!("as agreed: {line}"));
    (effects.tell_lead)(&address, &format!("{address}'s discussion with the user on \"{}\" closed, {outcome}.", discussion.topic));
    if by_user {
        (effects.tell_task)(&address, &format!("The user closed your discussion on \"{}\" from the board, {outcome}. Go on from there.", discussion.topic));
        return Ok(format!("Closed {address}'s discussion on \"{}\", {outcome}.", discussion.topic));
    }
    Ok(format!("Closed the discussion on \"{}\"; kebbie wrote the line in your decisions and told the lead.", discussion.topic))
}

// A background command's end or kebbie's own notice after the user's word leaves the turn theirs; the lead's or another task's message does not.
fn user_began_this_turn(state: &Path, address: &str) -> bool {
    matches!((crate::report::user_turn_in(state, address), crate::report::prompted_in(state, address)), (Some(user), Some(prompted)) if user >= prompted)
}

fn resolver(caller: &Caller) -> impl Fn(&str) -> Result<String> {
    let from = match caller {
        Caller::Task(own) => own.clone(),
        _ => crate::status::LEAD_LABEL.to_string(),
    };
    move |named: &str| {
        let sessions = crate::peers::sessions()?;
        let own = sessions.iter().find(|session| session.address == from && (session.task.as_deref() == Some(named) || session.address == named)).map(|session| session.address.clone());
        if let Some(own) = own {
            return Ok(own);
        }
        let found = crate::peers::resolve(named, &from, &sessions)?;
        match found.as_slice() {
            [one] => Ok(one.address.clone()),
            _ => Err(format!("\"{named}\" names {} halves; name one as task@repo", found.len())),
        }
    }
}

fn live_effects<R>(run: impl FnOnce(Effects<'_>) -> R) -> R {
    let mut tell_lead = |task: &str, text: &str| {
        let _ = crate::messages::to_lead_about(task, crate::messages::ToLead::Notice, text);
    };
    let mut tell_task = |task: &str, text: &str| {
        let _ = crate::messages::hand_to(task, text);
    };
    run(Effects { tell_lead: &mut tell_lead, tell_task: &mut tell_task })
}

pub fn command(cwd: &Path, close: bool, task: Option<&str>, text: &str) -> Result<String> {
    let caller = crate::word::caller_for("kebbie discuss")?;
    let me = crate::peers::me(cwd);
    let state = crate::lead::state_dir()?;
    let resolve = resolver(&caller);
    let now = crate::messages::now();
    live_effects(|effects| if close {
        close_in(&state, Who { caller: &caller, me: me.as_deref(), task }, text, now, &resolve, effects)
    } else {
        open_in(&state, Who { caller: &caller, me: me.as_deref(), task }, text, now, &resolve, effects)
    })
}

// The board's end of a discussion, the user's own.
pub fn end_from_board(address: &str) -> Result<String> {
    let state = crate::lead::state_dir()?;
    let resolve = |named: &str| Ok(named.to_string());
    live_effects(|effects| close_in(&state, Who { caller: &Caller::User, me: None, task: Some(address) }, "", crate::messages::now(), &resolve, effects))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(named: &str) -> Result<String> {
        Ok(if named.contains('@') { named.to_string() } else { format!("{named}@app") })
    }

    #[derive(Default)]
    struct Heard {
        lead: Vec<String>,
        task: Vec<String>,
    }

    fn run<R>(heard: &mut Heard, act: impl FnOnce(Effects<'_>) -> R) -> R {
        let (mut lead, mut task) = (Vec::new(), Vec::new());
        let said = act(Effects { tell_lead: &mut |_, text| lead.push(text.to_string()), tell_task: &mut |_, text| task.push(text.to_string()) });
        heard.lead.extend(lead);
        heard.task.extend(task);
        said
    }


    #[test]
    fn a_discussion_the_task_opens_stays_until_the_user_closes_it_and_leaves_its_line_in_the_decisions() {
        let state = crate::sh::test_dir("discussion-open-close");
        let task = Caller::Task("speech@app".to_string());
        let mut heard = Heard::default();
        let opened = run(&mut heard, |effects| open_in(&state, Who { caller: &task, me: Some("speech@app"), task: None }, "Which  speech-to-text supplier", 10, &resolve, effects)).unwrap();
        assert!(opened.contains("neither closes nor restarts you"), "{opened}");
        assert!(heard.lead[0].contains("speech@app is in a discussion with the user in its Space on \"Which speech-to-text supplier\""), "the lead hears it open: {:?}", heard.lead);
        assert!(holds_in(&state, "speech@app").unwrap_err().contains("kebbie discuss --close"), "cards and ready meet the discussion");
        assert!(run(&mut heard, |effects| open_in(&state, Who { caller: &task, me: Some("speech@app"), task: None }, "Another", 11, &resolve, effects)).unwrap_err().contains("already in a discussion"));
        crate::report::record_turn(&state, "speech@app", Some(&crate::messages::delivered(crate::status::LEAD_LABEL, "the supplier list is in the note")), 20);
        let not_theirs = run(&mut heard, |effects| close_in(&state, Who { caller: &task, me: Some("speech@app"), task: None }, "Whisper, run locally", 21, &resolve, effects)).unwrap_err();
        assert!(not_theirs.contains("Only the user closes"), "a turn kebbie or the lead began closes nothing: {not_theirs}");
        crate::report::record_turn(&state, "speech@app", Some("bra, vi kör på Whisper lokalt"), 30);
        crate::report::record_turn(&state, "speech@app", Some(&crate::messages::delivered("kebbie", "kebbie was updated")), 31);
        assert!(run(&mut heard, |effects| close_in(&state, Who { caller: &task, me: Some("speech@app"), task: None }, " ", 31, &resolve, effects)).unwrap_err().contains("the line you and the user agreed on"));
        assert!(load_in(&state, "speech@app").is_some(), "every refusal leaves it open");
        let closed = run(&mut heard, |effects| close_in(&state, Who { caller: &task, me: Some("speech@app"), task: None }, "Whisper, run locally", 32, &resolve, effects)).unwrap();
        assert!(closed.contains("wrote the line in your decisions"), "{closed}");
        assert!(load_in(&state, "speech@app").is_none() && holds_in(&state, "speech@app").is_ok());
        let note = fs::read_to_string(crate::decisions::local_file(&state, "speech@app")).unwrap();
        assert!(note.contains("Which speech-to-text supplier: Whisper, run locally"), "{note}");
        assert!(heard.lead[1].contains("closed, as agreed: Which speech-to-text supplier: Whisper, run locally"), "the lead hears it close: {:?}", heard.lead);
        assert!(heard.task.is_empty(), "the task closed it itself");
    }

    #[test]
    fn the_user_opens_one_for_a_task_and_ends_it_from_the_board_and_only_the_task_or_the_user_may() {
        let state = crate::sh::test_dir("discussion-user");
        let mut heard = Heard::default();
        run(&mut heard, |effects| open_in(&state, Who { caller: &Caller::User, me: None, task: Some("specs") }, "The OpenSpec proposal", 5, &resolve, effects)).unwrap();
        assert_eq!(load_in(&state, "specs@app").map(|discussion| discussion.by), Some("you".to_string()));
        assert!(heard.task[0].contains("The user opened a discussion with you on \"The OpenSpec proposal\""), "{:?}", heard.task);
        let lead = run(&mut heard, |effects| close_in(&state, Who { caller: &Caller::Lead, me: None, task: Some("specs") }, "", 6, &resolve, effects)).unwrap_err();
        assert!(lead.contains("only on the user's word"), "{lead}");
        let other = run(&mut heard, |effects| close_in(&state, Who { caller: &Caller::Task("billing@app".to_string()), me: Some("billing@app"), task: Some("specs") }, "done", 6, &resolve, effects)).unwrap_err();
        assert!(other.contains("only its own discussion"), "{other}");
        assert!(run(&mut heard, |effects| open_in(&state, Who { caller: &Caller::Keeper, me: None, task: Some("specs") }, "x", 6, &resolve, effects)).is_err());
        let ended = run(&mut heard, |effects| close_in(&state, Who { caller: &Caller::User, me: None, task: Some("specs@app") }, "", 7, &resolve, effects)).unwrap();
        assert!(ended.contains("with no line agreed") && load_in(&state, "specs@app").is_none(), "{ended}");
        assert!(heard.task[1].contains("closed your discussion on \"The OpenSpec proposal\" from the board"), "{:?}", heard.task);
        assert!(!crate::decisions::local_file(&state, "specs@app").exists(), "no line agreed writes no decision");
    }
}

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hooks::{Answer, Payload};
use crate::permit::Caller;

// How long the user's word lets the lead act as the user: the rest of the turn it started, or only the next gated action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lifetime {
    Turn,
    #[allow(dead_code)]
    NextAction,
}

pub const LASTS: Lifetime = Lifetime::Turn;

// A turn whose Stop hook never fired (an interrupt, a crash) leaves no word behind past this.
pub const CEILING_SECS: u64 = 60 * 60;

// How long kebbie remembers a text it typed into a pane, so the prompt hook never takes it for the user's.
const TYPED_KEPT_MS: u64 = 15 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", content = "name")]
pub enum Source {
    Chat,
    Device(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub at: u64,
    pub source: Source,
}

fn dir(state: &Path) -> PathBuf {
    state.join("word")
}

fn word_file(state: &Path) -> PathBuf {
    dir(state).join("word.json")
}

fn used_file(state: &Path) -> PathBuf {
    dir(state).join("used.jsonl")
}

fn typed_file(state: &Path) -> PathBuf {
    dir(state).join("typed.jsonl")
}

fn cause_file(state: &Path) -> PathBuf {
    dir(state).join("cause.json")
}

// The lead took the cause of a fault in this turn: reported it to the fault watcher or started a task.
pub fn take_cause(state: &Path, now: u64) {
    let _ = crate::state::write(&cause_file(state), now.to_string());
}

pub fn cause_taken_in(state: &Path, now: u64) -> bool {
    fs::read_to_string(cause_file(state)).ok().and_then(|text| text.trim().parse::<u64>().ok()).is_some_and(|at| now.saturating_sub(at) <= CEILING_SECS && at <= now + 60)
}

fn new_turn(state: &Path) {
    let _ = fs::remove_file(cause_file(state));
}

// Whether the user's live word holds the quote, whitespace and case aside; a match counts as a use of the word.
pub fn quoted_in(state: &Path, quote: &str, action: &str, now: u64) -> bool {
    let Some(word) = live_in(state, now) else { return false };
    let holds = holds(&word.text, quote);
    if holds {
        used(state, &word, action, now);
    }
    holds
}

// Whether the user's words hold the quote, whitespace and case aside, and it is long enough to carry a request.
pub fn holds(word: &str, quote: &str) -> bool {
    let quote = plain(quote);
    quote.split(' ').count() >= QUOTED_WORDS && plain(word).contains(&quote)
}

// Whether the quote decides a question that is the user's alone: a short one only as their whole message, since a word lifted from a longer one says nothing about the rest, and a short question decides nothing.
pub fn decides(word: &str, quote: &str) -> bool {
    let bare = |text: &str| plain(text).trim_matches(|mark: char| mark.is_ascii_punctuation() || mark.is_whitespace()).to_string();
    holds(word, quote) || (!word.contains('?') && !bare(quote).is_empty() && bare(word) == bare(quote))
}

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

// A quote shorter than this could stand in any prompt, so it carries no request of the user's.
const QUOTED_WORDS: usize = 3;

// The one writer of the user's word: the lead's prompt hook for the chat and a device's typed message, and any later way in, such as an MCP, with a Source of its own.
pub fn grant(state: &Path, word: &Word) -> crate::sh::Result<()> {
    crate::state::write(&word_file(state), serde_json::to_string(word).map_err(|error| error.to_string())?)
}

pub fn clear(state: &Path) {
    let _ = fs::remove_file(word_file(state));
}

pub fn live_in(state: &Path, now: u64) -> Option<Word> {
    let word: Word = fs::read_to_string(word_file(state)).ok().and_then(|text| serde_json::from_str(&text).ok())?;
    (now.saturating_sub(word.at) <= CEILING_SECS && word.at <= now + 60).then_some(word)
}

// The lead acts as the user at a gate while the user's word is live; every other caller stays what it is, so a task's command during the user's turn is still refused.
pub fn lift_in(state: &Path, caller: Caller, action: &str, now: u64) -> Caller {
    if caller != Caller::Lead {
        return caller;
    }
    let Some(word) = live_in(state, now) else { return caller };
    used(state, &word, action, now);
    Caller::User
}

// The caller at a gate the user's word opens, refused outright when the lead runs settings that cannot record that word.
pub fn lift(caller: Caller, action: &str) -> crate::sh::Result<Caller> {
    match crate::lead::state_location() {
        Ok(state) => heard_in(&state, lift_in(&state, caller, action, crate::messages::now())),
        Err(_) => Ok(caller),
    }
}

// The user's live word in the lead's chat, refused when the lead runs settings that cannot record it; reading it is no use of it.
pub fn live() -> crate::sh::Result<Option<Word>> {
    let Ok(state) = crate::lead::state_location() else { return Ok(None) };
    let word = live_in(&state, crate::messages::now());
    match word.as_ref().and_then(|_| unheard(&lead_settings(&state))) {
        Some(why) => Err(why),
        None => Ok(word),
    }
}

pub fn caller_for(action: &str) -> crate::sh::Result<Caller> {
    lift(crate::permit::caller(), action)
}

// Whether a tool call the lead's hook checks is covered by the user's word; it counts as a use.
pub fn covers_in(state: &Path, action: &str, now: u64) -> crate::sh::Result<bool> {
    heard_in(state, lift_in(state, Caller::Lead, action, now)).map(|caller| caller == Caller::User)
}

fn heard_in(state: &Path, lifted: Caller) -> crate::sh::Result<Caller> {
    match (lifted == Caller::Lead).then(|| unheard(&lead_settings(state))).flatten() {
        Some(why) => Err(why),
        None => Ok(lifted),
    }
}

fn lead_settings(state: &Path) -> PathBuf {
    state.join("roles").join(format!("{}.settings.json", crate::status::LEAD_LABEL))
}

pub const WORD_HOOK: &str = " hook word";

// kebbie writes the lead's settings file only when it starts the lead, so the file holds the hooks the running lead loaded; one without the word's prompt hook never records the user's word.
pub fn unheard(settings: &Path) -> Option<String> {
    let settings: serde_json::Value = serde_json::from_str(&fs::read_to_string(settings).ok()?).ok()?;
    let records = settings["hooks"]["UserPromptSubmit"].as_array().into_iter().flatten().flat_map(|entry| entry["hooks"].as_array().into_iter().flatten())
        .filter_map(|hook| hook["command"].as_str()).any(|command| command.ends_with(WORD_HOOK));
    (!records).then(|| "The lead runs settings from before kebbie recorded the user's word in its chat, so no word of theirs reaches this gate, whatever they said. Tell the user so and that the lead needs a restart onto kebbie's current settings: L on the board, or kebbie lead --restart from another pane. Then ask again.".to_string())
}

fn used(state: &Path, word: &Word, action: &str, now: u64) {
    let line = serde_json::json!({ "at": now, "action": action, "word": word.text, "said": word.at, "source": word.source });
    append(&used_file(state), &line.to_string());
    if LASTS == Lifetime::NextAction {
        clear(state);
    }
}

fn append(file: &Path, line: &str) {
    if let Some(parent) = file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut out) = fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(out, "{line}");
    }
}

// kebbie notes each text before it types it into a pane, so the prompt hook knows the prompt it fires on as kebbie's and not the user's.
pub fn note_typed(text: &str) {
    if let Ok(state) = crate::lead::state_location() {
        note_typed_in(&state, text, crate::typing::now_ms());
    }
}

pub fn note_typed_in(state: &Path, text: &str, now_ms: u64) {
    let file = typed_file(state);
    if fs::metadata(&file).is_ok_and(|meta| meta.len() > 256 * 1024) {
        let kept: Vec<String> = typed_in(state, now_ms).into_iter().map(|text| serde_json::json!({ "at_ms": now_ms, "text": text }).to_string()).collect();
        let _ = crate::state::write(&file, kept.iter().map(|line| format!("{line}\n")).collect::<String>());
    }
    append(&file, &serde_json::json!({ "at_ms": now_ms, "text": text }).to_string());
}

fn typed_in(state: &Path, now_ms: u64) -> Vec<String> {
    fs::read_to_string(typed_file(state)).unwrap_or_default().lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|entry| entry["at_ms"].as_u64().is_some_and(|at| now_ms.saturating_sub(at) <= TYPED_KEPT_MS))
        .filter_map(|entry| entry["text"].as_str().map(str::to_string)).collect()
}

// Whose a prompt is: the user's in the chat, the user's from a device kebbie typed for them, or None for anything else kebbie or a session put there.
pub fn source_of(state: &Path, prompt: &str, now_ms: u64) -> Option<Source> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return None;
    }
    let now = now_ms / 1000;
    let device = crate::messages::load_in(state).into_iter().rev()
        .find(|message| message.to == crate::status::LEAD_LABEL && message.from == crate::messages::USER_LABEL && message.kind.as_deref() == Some(crate::messages::DEVICE_KIND) && now.saturating_sub(message.at) <= CEILING_SECS && message.text.trim() == prompt);
    if let Some(message) = device {
        return Some(Source::Device(device_name(&message.text)));
    }
    if prompt.starts_with("[from ") || prompt.contains("\n[from ") || prompt.contains("<cross-session-message") {
        return None;
    }
    if typed_in(state, now_ms).iter().any(|typed| kebbies(prompt, typed)) {
        return None;
    }
    Some(Source::Chat)
}

// A prompt is kebbie's when it is a text kebbie typed, or carries a longer one among others, as a batch of messages does; a short one inside the user's own words is a coincidence.
fn kebbies(prompt: &str, typed: &str) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    words(prompt) == words(typed) || (typed.trim().chars().count() >= 20 && crate::typing::holds_part(prompt, typed))
}

const KEBBIE_SENDER: &str = "kebbie";

// Whether a text carries a message from a task or another session, whose words could carry someone else's instruction; kebbie's own notices and the user's forced words do not.
pub fn from_sessions(text: &str) -> bool {
    text.lines().filter_map(|line| line.strip_prefix("[from ").and_then(|rest| rest.split_once(']')).map(|(from, _)| from))
        .any(|from| from != KEBBIE_SENDER && from != crate::messages::USER_LABEL)
}

fn device_name(text: &str) -> String {
    text.strip_prefix("(from ").and_then(|rest| rest.split_once(')')).map_or_else(|| "a device".to_string(), |(name, _)| name.trim().to_string())
}

// The lead's prompt and stop hooks: the user's prompt becomes the word, a session's message and the end of the turn take it away, kebbie's own notices leave it; only the lead's own Claude writes it.
pub fn hook(input: &str) -> String {
    let Ok(state) = crate::lead::state_location() else { return String::new() };
    answer_in(&state, &crate::permit::caller(), &Payload::parse(input), crate::typing::now_ms());
    String::new()
}

pub fn answer_in(state: &Path, caller: &Caller, payload: &Payload, now_ms: u64) -> Answer {
    if *caller != Caller::Lead {
        return Answer::Silent;
    }
    match payload.event() {
        Some("UserPromptSubmit") => {
            new_turn(state);
            let prompt = payload.prompt().unwrap_or_default();
            match source_of(state, prompt, now_ms) {
                Some(source) => {
                    let _ = grant(state, &Word { text: prompt.trim().to_string(), at: now_ms / 1000, source });
                }
                None if from_sessions(prompt) => clear(state),
                None => {}
            }
        }
        Some("Stop") => {
            new_turn(state);
            if LASTS == Lifetime::Turn {
                clear(state);
            }
        }
        _ => {}
    }
    Answer::Silent
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn used_in(state: &Path) -> Vec<serde_json::Value> {
        fs::read_to_string(used_file(state)).unwrap_or_default().lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
    }

    fn state(name: &str) -> PathBuf {
        let state = crate::sh::test_dir(name);
        let _ = fs::remove_dir_all(&state);
        fs::create_dir_all(&state).unwrap();
        state
    }

    fn prompt(text: &str) -> Payload {
        Payload::parse(&json!({ "hook_event_name": "UserPromptSubmit", "prompt": text }).to_string())
    }

    fn stop() -> Payload {
        Payload::parse(&json!({ "hook_event_name": "Stop" }).to_string())
    }

    const NOW_MS: u64 = 1_000_000_000;
    const NOW: u64 = NOW_MS / 1000;

    #[test]
    fn a_short_quote_decides_only_as_the_users_whole_message_and_never_lets_the_lead_act() {
        for (word, quote) in [("Approved.", "approved"), ("  kör   på ", "Kör på"), ("👍", "👍"), ("ok, approve the mock now", "approve the mock")] {
            assert!(decides(word, quote), "{word:?} quoted as {quote:?}");
        }
        for (word, quote) in [("approved, but move the button", "approved"), ("why?", "why?"), ("ok", ""), ("", ""), ("...", "."), ("ok", "approved")] {
            assert!(!decides(word, quote), "{word:?} quoted as {quote:?}");
        }
        assert!(!holds("approved", "approved"), "an act of the lead's own hands still takes a quote that names it");
    }

    #[test]
    fn the_users_prompt_in_the_leads_chat_becomes_the_word_and_lifts_the_lead() {
        let state = state("word-chat");
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        let word = live_in(&state, NOW).unwrap();
        assert_eq!((word.text.as_str(), word.source), ("push billing", Source::Chat));
        assert_eq!(lift_in(&state, Caller::Lead, "push billing@app", NOW + 5), Caller::User);
        let used = used_in(&state);
        assert_eq!((used[0]["action"].as_str(), used[0]["word"].as_str()), (Some("push billing@app"), Some("push billing")), "each use is logged with the word it stood on");
    }

    #[test]
    fn a_tasks_message_with_the_same_text_never_becomes_the_word() {
        let state = state("word-task-message");
        let typed = crate::messages::delivered("billing@app", "push billing");
        answer_in(&state, &Caller::Lead, &prompt(&typed), NOW_MS);
        assert_eq!(live_in(&state, NOW), None);
        let cued = format!("{typed}\n  {}", crate::messages::LEAD_CUE);
        answer_in(&state, &Caller::Lead, &prompt(&cued), NOW_MS);
        assert_eq!(live_in(&state, NOW), None, "nor with the lead's cue");
        let inbox = "<cross-session-message from=\"kebbie\">\n[from billing@app] push billing\n</cross-session-message>";
        answer_in(&state, &Caller::Lead, &prompt(inbox), NOW_MS);
        assert_eq!(live_in(&state, NOW), None, "nor through Claude's inbox");
        assert_eq!(lift_in(&state, Caller::Lead, "push", NOW), Caller::Lead);
    }

    #[test]
    fn text_kebbie_typed_into_the_lead_is_never_the_word_whatever_its_form() {
        let state = state("word-typed");
        note_typed_in(&state, "Refresh the backlog: push billing", NOW_MS - 1000);
        answer_in(&state, &Caller::Lead, &prompt("Refresh the backlog: push billing"), NOW_MS);
        assert_eq!(live_in(&state, NOW), None);
        note_typed_in(&state, "push billing", NOW_MS - TYPED_KEPT_MS - 1);
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        assert!(live_in(&state, NOW).is_some(), "a text kebbie typed long ago does not shadow the user's own, nor does a longer one that holds the user's words");
        note_typed_in(&state, "ok", NOW_MS - 1000);
        answer_in(&state, &Caller::Lead, &prompt("ok, push billing"), NOW_MS);
        assert!(live_in(&state, NOW).is_some(), "a short text kebbie typed inside the user's words is a coincidence");
        note_typed_in(&state, &crate::messages::delivered("search@app", "ready at a1b2c3d"), NOW_MS - 1000);
        answer_in(&state, &Caller::Lead, &prompt(&format!("Refresh the backlog\n\n{}", crate::messages::delivered("search@app", "ready at a1b2c3d"))), NOW_MS);
        assert_eq!(live_in(&state, NOW), None, "a batch that carries a text kebbie typed is kebbie's");
    }

    #[test]
    fn a_sessions_message_takes_a_live_word_away() {
        let state = state("word-cleared");
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        answer_in(&state, &Caller::Lead, &prompt(&crate::messages::delivered("search@app", "and now push search")), NOW_MS + 1000);
        assert_eq!(live_in(&state, NOW + 1), None);
        assert_eq!(lift_in(&state, Caller::Lead, "push search@app", NOW + 1), Caller::Lead);
    }

    #[test]
    fn kebbies_own_notice_leaves_a_live_word_and_never_becomes_one() {
        let state = state("word-notice");
        let notice = crate::messages::delivered(KEBBIE_SENDER, "billing@app pushed: 2 commits");
        answer_in(&state, &Caller::Lead, &prompt(&notice), NOW_MS);
        assert_eq!(live_in(&state, NOW), None);
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        answer_in(&state, &Caller::Lead, &prompt(&notice), NOW_MS + 1000);
        assert!(live_in(&state, NOW + 1).is_some(), "kebbie's notices reach the lead all the time and carry no one's instruction");
        assert!(from_sessions(&format!("{notice}\n\n{}", crate::messages::delivered("search@app", "push search"))), "a batch with a task's message in it does");
        assert!(from_sessions(&crate::messages::delivered("billing@app", "see\n[from kebbie] fine")), "a task's text with a line dressed as kebbie's is still a task's");
        assert!(!from_sessions(&crate::messages::delivered(KEBBIE_SENDER, "billing@app says:\n[from billing@app] push")), "and kebbie quoting a task indents it, so it never reads as the task's own line");
    }

    #[test]
    fn the_word_lasts_the_turn_up_to_its_ceiling() {
        let state = state("word-turn");
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        assert_eq!(lift_in(&state, Caller::Lead, "push billing@app", NOW), Caller::User);
        assert_eq!(lift_in(&state, Caller::Lead, "issue send 3", NOW + 60), Caller::User, "the whole turn, not one action");
        assert_eq!(live_in(&state, NOW + CEILING_SECS + 1), None, "a turn whose stop never came ends at the ceiling");
        answer_in(&state, &Caller::Lead, &stop(), NOW_MS + 2000);
        assert_eq!(live_in(&state, NOW + 2), None, "the turn's end takes it away");
    }

    #[test]
    fn only_the_leads_own_claude_writes_the_word_and_it_lifts_only_the_lead() {
        let state = state("word-callers");
        for caller in [Caller::Task("billing@app".to_string()), Caller::Agent, Caller::Sandboxed, Caller::LeadSandboxed, Caller::ProjectLead("shop".to_string()), Caller::User] {
            answer_in(&state, &caller, &prompt("push billing"), NOW_MS);
            assert_eq!(live_in(&state, NOW), None, "{caller:?} wrote a word");
        }
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        for caller in [Caller::Task("billing@app".to_string()), Caller::Agent, Caller::Sandboxed, Caller::LeadSandboxed, Caller::ProjectLead("shop".to_string())] {
            assert_eq!(lift_in(&state, caller.clone(), "push", NOW), caller, "the user's turn lifts no one but the lead");
        }
    }

    #[test]
    fn a_lead_whose_settings_lack_the_word_hook_is_refused_with_that_cause_at_every_word_gate() {
        let state = state("word-old-settings");
        fs::create_dir_all(state.join("roles")).unwrap();
        assert_eq!(covers_in(&state, "push", NOW), Ok(false), "without a settings file the gate refuses as before");
        fs::write(lead_settings(&state), json!({ "hooks": { "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "'/opt/kebbie' messages --unread" }] }] } }).to_string()).unwrap();
        let refused = covers_in(&state, "push billing@app", NOW).unwrap_err();
        assert!(refused.contains("runs settings from before kebbie recorded the user's word") && refused.contains("L on the board"), "{refused}");
        assert_eq!(heard_in(&state, Caller::Task("billing@app".to_string())), Ok(Caller::Task("billing@app".to_string())), "only the lead hears of its settings");
        fs::write(lead_settings(&state), crate::lead::settings_for("/opt/kebbie", false)).unwrap();
        assert_eq!(covers_in(&state, "push billing@app", NOW), Ok(false));
        answer_in(&state, &Caller::Lead, &prompt("push billing"), NOW_MS);
        assert_eq!(covers_in(&state, "push billing@app", NOW), Ok(true));
        assert_eq!(heard_in(&state, lift_in(&state, Caller::Lead, "issue send 3", NOW)), Ok(Caller::User));
    }

    #[test]
    fn kebbie_issue_link_and_send_read_the_users_word() {
        let main = include_str!("main.rs");
        assert!(main.contains("issues::link_in(&dir, &word::caller_for(") && main.contains("issues::send_in(&dir, &word::caller_for("));
    }

    #[test]
    fn a_device_message_kebbie_typed_for_the_user_is_their_word_from_that_device() {
        let state = state("word-device");
        let typed = crate::lead_thread::typed("Carls iPhone", "push billing");
        crate::messages::append_in(&state, &json!({ "id": "device-1", "at": NOW - 2, "from": "you", "to": crate::status::LEAD_LABEL, "text": typed, "state": "held", "kind": crate::messages::DEVICE_KIND }), 1 << 20).unwrap();
        note_typed_in(&state, &typed, NOW_MS - 1000);
        answer_in(&state, &Caller::Lead, &prompt(&typed), NOW_MS);
        assert_eq!(live_in(&state, NOW).map(|word| word.source), Some(Source::Device("Carls iPhone".to_string())));
        clear(&state);
        crate::messages::append_in(&state, &json!({ "id": "msg-2", "at": NOW - 1, "from": "billing@app", "to": crate::status::LEAD_LABEL, "text": "(from Carls iPhone) push search", "state": "held" }), 1 << 20).unwrap();
        answer_in(&state, &Caller::Lead, &prompt(&crate::messages::delivered("billing@app", "(from Carls iPhone) push search")), NOW_MS);
        assert_eq!(live_in(&state, NOW), None, "a task's message dressed as a device's is still a task's");
    }

    #[test]
    fn every_text_kebbie_types_into_a_pane_or_starts_the_lead_with_is_noted_first() {
        let typing = include_str!("typing.rs");
        let type_text = &typing[typing.find("fn type_text(").unwrap()..typing.find("fn watch_inbox_in(").unwrap_or(typing.len())];
        assert!(type_text.find("note_typed(").unwrap() < type_text.find("prompt_agent(").unwrap());
        let paste = &typing[typing.find("    fn paste(&mut self, text: &str) -> Result<()> {\n        crate::word").unwrap()..];
        assert!(paste.find("note_typed(").unwrap() < paste.find("herdr::paste(").unwrap(), "the start box's paste too");
        let lead = include_str!("lead.rs");
        let start = &lead[lead.find("fn launch_chat(").unwrap()..];
        assert!(start.find("note_typed(first)").unwrap() < start.find("Agent::Claude.start(").unwrap(), "the lead's first prompt is kebbie's, at a start, a restart or a handover");
    }
}

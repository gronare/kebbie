use std::path::{Path, PathBuf};

use serde_json::json;

use super::*;

fn target() -> Target {
    Target { address: "billing@app".to_string(), session: "1b2c".to_string(), cwd: PathBuf::from("/wt/wt2.app") }
}

fn claude_said(answer: &str) -> String {
    json!({ "type": "result", "is_error": false, "result": answer, "total_cost_usd": 0.37, "duration_ms": 4000, "usage": { "input_tokens": 2, "cache_creation_input_tokens": 92000, "cache_read_input_tokens": 0, "output_tokens": 61 }, "modelUsage": { "claude-sonnet-5-5": {} } }).to_string()
}

fn session(address: &str, pane: Option<&str>, agent: Option<crate::agent::Agent>) -> Session {
    Session { address: address.to_string(), task: Some("billing".to_string()), pane: pane.map(str::to_string), status: Some("working".to_string()), agent, asks: None }
}

#[test]
fn a_side_question_runs_a_reading_fork_of_the_conversation_in_its_folder_and_keeps_the_answer() {
    let dir = crate::sh::test_dir("side-ask");
    let mut seen: Vec<(PathBuf, Vec<String>)> = Vec::new();
    let asked = ask_in(&dir, USER_LABEL, &target(), "why per line?", &mut |cwd: &Path, args: &[String]| {
        seen.push((cwd.to_path_buf(), args.to_vec()));
        Ok(claude_said("Because rates differ per line."))
    }).unwrap();
    assert_eq!(asked.answer.as_deref(), Some("Because rates differ per line."));
    let (cwd, args) = &seen[0];
    assert_eq!(cwd, Path::new("/wt/wt2.app"), "Claude finds a conversation only under the folder it ran in");
    let flags: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(&flags[..flags.len() - 1], ["-p", "--resume", "1b2c", "--fork-session", "--no-session-persistence", "--setting-sources", "", "--strict-mcp-config", "--tools", "Read,Grep,Glob", "--model", "sonnet", "--output-format", "json"]);
    let prompt = flags.last().unwrap();
    assert!(prompt.contains("beside your running turn") && prompt.contains("change nothing") && prompt.ends_with("Question: why per line?"), "{prompt}");
    let costs = std::fs::read_to_string(dir.join("helper-costs.jsonl")).unwrap();
    assert!(costs.contains("\"task\":\"billing@app\"") && costs.contains("\"step\":\"side\""), "{costs}");
    assert_eq!(yours_in(&dir, Some("billing@app")), vec![asked]);
}

#[test]
fn a_follow_up_carries_the_earlier_side_questions_to_the_same_session() {
    let dir = crate::sh::test_dir("side-follow-up");
    ask_in(&dir, USER_LABEL, &target(), "why per line?", &mut |_: &Path, _: &[String]| Ok(claude_said("Rates differ."))).unwrap();
    let mut prompt = String::new();
    ask_in(&dir, USER_LABEL, &target(), "and rounding?", &mut |_: &Path, args: &[String]| {
        prompt = args.last().unwrap().clone();
        Ok(claude_said("Per invoice."))
    }).unwrap();
    assert!(prompt.contains("Q: why per line?\nA: Rates differ.\n") && prompt.ends_with("Question: and rounding?"), "{prompt}");
}

#[test]
fn a_fork_that_fails_leaves_the_question_marked_failed_and_says_why() {
    let dir = crate::sh::test_dir("side-failed");
    let error = ask_in(&dir, USER_LABEL, &target(), "why?", &mut |_: &Path, _: &[String]| Err("claude failed: No conversation found".to_string())).unwrap_err();
    assert!(error.contains("billing@app: no answer: claude failed: No conversation found"), "{error}");
    let asked = &yours_in(&dir, None)[0];
    assert_eq!((asked.answer.as_deref(), asked.failed.as_deref()), (None, Some("claude failed: No conversation found")));
    let empty = ask_in(&dir, USER_LABEL, &target(), "why?", &mut |_: &Path, _: &[String]| Ok(claude_said(""))).unwrap_err();
    assert!(empty.contains("empty answer"), "{empty}");
}

#[test]
fn a_side_question_never_enters_the_message_log_that_deliveries_type_from() {
    let dir = crate::sh::test_dir("side-apart");
    let asked = ask_in(&dir, USER_LABEL, &target(), "why?", &mut |_: &Path, _: &[String]| Ok(claude_said("Because."))).unwrap();
    assert!(crate::messages::load_in(&dir).is_empty(), "a held message is typed into a pane by delivery, flush, force and steer");
    let mut queued = Vec::new();
    bring_in(&dir, &asked.id, &mut |address, text| {
        queued.push((address.to_string(), text.to_string()));
        Ok("queued".to_string())
    }).unwrap();
    assert!(crate::messages::load_in(&dir).is_empty(), "bringing it back goes through the user's own queue, not a side record");
    assert_eq!(queued, [("billing@app".to_string(), brought_text("why?", "Because."))]);
}

#[test]
fn bringing_an_answer_back_queues_it_once_with_its_question_and_says_who_answered() {
    let dir = crate::sh::test_dir("side-bring");
    let asked = ask_in(&dir, USER_LABEL, &target(), "why per line?", &mut |_: &Path, _: &[String]| Ok(claude_said("Rates differ."))).unwrap();
    let text = brought_text(&asked.question, asked.answer.as_deref().unwrap());
    assert_eq!(text.lines().next(), Some("Asked beside your turn: why per line?"), "the queued list shows the first line, so it names the question");
    assert!(text.contains("A copy of your conversation answered, which you did not see: Rates differ."), "{text}");
    bring_in(&dir, &asked.id, &mut |_, _| Ok("queued".to_string())).unwrap();
    assert!(yours_in(&dir, None).is_empty(), "a brought answer leaves the list");
    let again = bring_in(&dir, &asked.id, &mut |_, _| panic!("queued twice")).unwrap_err();
    assert!(again.contains("brought back or dropped already"), "{again}");
    let failed_queue = ask_in(&dir, USER_LABEL, &target(), "q", &mut |_: &Path, _: &[String]| Ok(claude_said("a"))).unwrap();
    assert!(bring_in(&dir, &failed_queue.id, &mut |_, _| Err("no session".to_string())).is_err());
    assert_eq!(yours_in(&dir, None).len(), 1, "an answer the queue refused stays to bring back");
}

#[test]
fn the_leads_side_questions_are_its_own_and_are_not_listed_or_brought_back_as_yours() {
    let dir = crate::sh::test_dir("side-lead");
    let asked = ask_in(&dir, LEAD_LABEL, &target(), "where are you?", &mut |_: &Path, args: &[String]| {
        assert!(args.last().unwrap().contains("kebbie's lead asks this"));
        Ok(claude_said("Testing."))
    }).unwrap();
    assert!(yours_in(&dir, None).is_empty());
    assert!(bring_in(&dir, &asked.id, &mut |_, _| panic!("queued as the user's")).unwrap_err().contains("the lead tells the session itself"));
}

#[test]
fn a_dropped_answer_leaves_the_list() {
    let dir = crate::sh::test_dir("side-drop");
    let asked = ask_in(&dir, USER_LABEL, &target(), "q", &mut |_: &Path, _: &[String]| Ok(claude_said("a"))).unwrap();
    append_in(&dir, &json!({ "id": asked.id, "state": "dropped" })).unwrap();
    assert!(yours_in(&dir, None).is_empty());
}

#[test]
fn only_the_user_and_the_lead_ask_since_a_fork_reads_the_whole_conversation() {
    assert_eq!(asker(&Caller::User).unwrap(), USER_LABEL);
    assert_eq!(asker(&Caller::Lead).unwrap(), LEAD_LABEL);
    assert!(asker(&Caller::Task("other@app".to_string())).unwrap_err().contains("cannot ask one"));
    assert!(asker(&Caller::Agent).is_err());
}

#[test]
fn the_fork_takes_the_live_conversation_and_folder_from_herdr_and_refuses_codex() {
    let agents = vec![json!({ "pane_id": "w1:p2", "cwd": "/wt/wt2.app", "agent_session": { "kind": "id", "value": "7d1d" } })];
    let found = target_of(&session("billing@app", Some("w1:p2"), Some(crate::agent::Agent::Claude)), &agents).unwrap();
    assert_eq!(found, Target { address: "billing@app".to_string(), session: "7d1d".to_string(), cwd: PathBuf::from("/wt/wt2.app") });
    assert!(target_of(&session("billing@app", Some("w1:p2"), Some(crate::agent::Agent::Codex)), &agents).unwrap_err().contains("runs Codex"));
    assert!(target_of(&session("billing@app", None, None), &agents).unwrap_err().contains("no Claude running"));
    let unnamed = vec![json!({ "pane_id": "w1:p2", "cwd": "/wt/wt2.app" })];
    assert!(target_of(&session("billing@app", Some("w1:p2"), None), &unnamed).unwrap_err().contains("names no conversation"));
}

#[test]
fn a_question_unanswered_past_the_forks_timeout_shows_as_stopped_not_as_being_answered() {
    let asked = Asked { id: "s".to_string(), at: 1_000, from: USER_LABEL.to_string(), to: "billing@app".to_string(), question: "q".to_string(), answer: None, failed: None, brought: false, dropped: false };
    assert_eq!(yours_from(vec![asked.clone()], None, 1_000 + 60)[0].failed, None);
    assert_eq!(yours_from(vec![asked], None, 1_000 + TIMEOUT.as_secs() + 61)[0].failed.as_deref(), Some(STOPPED));
}

#[test]
fn the_side_log_keeps_only_the_last_days_questions_once_it_grows() {
    let dir = crate::sh::test_dir("side-compact");
    let now = 10 * LISTED;
    let old = json!({ "id": "old", "at": now - LISTED - 1, "from": "you", "to": "a@x", "question": "q" });
    let new = json!({ "id": "new", "at": now - 60, "from": "you", "to": "a@x", "question": "q" });
    std::fs::write(dir.join(FILE), [old, json!({ "id": "old", "answer": "a" }), new, json!({ "id": "new", "answer": "b" })].iter().map(|line| format!("{line}\n")).collect::<String>()).unwrap();
    compact_in(&dir, now).unwrap();
    let left = load_in(&dir);
    assert_eq!(left.iter().map(|asked| (asked.id.as_str(), asked.answer.as_deref())).collect::<Vec<_>>(), [("new", Some("b"))]);
}

#[test]
fn the_fork_runs_in_kebbies_own_environment_and_finds_claude_on_its_path() {
    let source = include_str!("../side.rs");
    let body = &source[source.find("fn run_claude(").unwrap()..source.find("// Your answer, sent").unwrap()];
    assert!(body.contains("reviewer_env(std::env::vars())") && body.contains(".env_clear().envs(env)") && body.contains("claude_path(&env)"), "a task's environment would point the fork at another Claude home");
}

#[test]
fn a_side_questions_price_follows_the_conversations_size_as_herdr_shows_it() {
    assert_eq!(price("250k").as_deref(), Some("about $1.00"));
    assert_eq!(price("1.2M").as_deref(), Some("about $4.80"));
    assert_eq!(price("41k").as_deref(), Some("about $0.16"));
    assert_eq!(price("?"), None);
    assert_eq!(price("0k"), None);
}

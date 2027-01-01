use std::fs;
use std::path::Path;
use std::process::Output;

use crate::scenarios::lab::{CLAUDE_SCREEN, Lab, stderr, stdout};

const UNKNOWN: &str = "  A question kebbie has never seen\n\n  ❯ 1. Go on\n    2. Leave\n";

fn report_as(lab: &Lab, worktree: &Path, session: &str) -> Output {
    lab.command().env("CLAUDE_CODE_SESSION_ID", session).current_dir(worktree).args(["report", "--state", "working", "--next", "nothing", "reading the code"]).output().unwrap()
}

#[test]
fn a_task_whose_claude_never_became_ready_reports_as_itself_and_gets_its_prompt_once_the_user_answered() {
    let lab = Lab::new("stuck-start");
    lab.screen("claude", UNKNOWN);
    fs::write(lab.root.join("start-stuck"), r#"{"error":{"code":"agent_not_ready","message":"the agent is not ready"}}"#).unwrap();
    fs::write(lab.root.join("answers/agent-get.json"), r#"{"result":{"agent":{"interactive_ready":false,"agent_status":"unknown"}}}"#).unwrap();
    let started = lab.run(&["-C", lab.app(), "start", "search", "Add the search page"]);
    let call = lab.herdr_calls().into_iter().find(|call| call[..2] == ["agent", "start"]).unwrap();
    let session = call[call.iter().position(|arg| arg == "--session-id").unwrap() + 1].clone();

    let worktree = lab.worktree(1);
    let own = report_as(&lab, &worktree, &session);
    assert!(own.status.success(), "the Claude kebbie started is the task's: {}", stderr(&own));
    let other = report_as(&lab, &worktree, "0036eaa8-ba19-449d-b744-6e8251445968");
    assert!(!other.status.success() && stderr(&other).contains("is not search@app's"), "another session still is not: {}", stderr(&other));

    assert!(started.status.success() && stdout(&started).contains("never became ready") && stdout(&started).contains("kebbie types the task's prompt in"), "the start says what it waits for: {}\n{}", stdout(&started), stderr(&started));
    assert!(lab.prompts_to("search").is_empty(), "nothing is typed into a question kebbie does not know");
    lab.screen("p_search", CLAUDE_SCREEN);
    lab.keeper_round();
    assert_eq!(lab.prompts_to("search"), ["Add the search page"], "the held prompt goes in once the box is free");
}

#[test]
fn a_start_that_ran_no_claude_leaves_no_session_record() {
    let lab = Lab::new("refused-start");
    fs::write(lab.root.join("start-refused"), r#"{"error":{"code":"agent_kind_unknown","message":"no such agent"}}"#).unwrap();
    let started = lab.run(&["-C", lab.app(), "start", "search", "Add the search page"]);
    assert!(!started.status.success() && stderr(&started).contains("herdr would not start Claude"), "{}\n{}", stdout(&started), stderr(&started));
    assert!(lab.worktree(1).exists() && !lab.state.join("sessions/search@app").exists(), "no agent ran, so no session is the task's");
}

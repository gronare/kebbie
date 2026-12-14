use std::cell::RefCell;

use serde_json::{Value, json};

use super::*;

struct Seen {
    calls: RefCell<Vec<String>>,
}

fn with_tools<T>(seen: &Seen, run: impl FnOnce(&Tools) -> T) -> T {
    with_refused(seen, &|_| None, run)
}

fn with_refused<T>(seen: &Seen, refused: crate::mcp::Refused, run: impl FnOnce(&Tools) -> T) -> T {
    let mark = |line: String| seen.calls.borrow_mut().push(line);
    run(&Tools {
        status: &|caller| {
            mark(format!("status by {}", crate::permit::describe(caller)));
            Ok("kebbie-mcp@kebbie  working".to_string())
        },
        next: &|_| Ok("PUSH, IN THIS ORDER".to_string()),
        questions: &|_| Ok("id q1 from a@kebbie".to_string()),
        answer: &|caller, id, choice, comment| {
            mark(format!("answer {id} {choice:?} {comment:?} by {}", crate::permit::describe(caller)));
            if id == "gone" { Err("No open question gone".to_string()) } else { Ok("Answered".to_string()) }
        },
        tell: &|_, to, text, steer| {
            mark(format!("tell {to}: {text}{}", if steer { " (steered)" } else { "" }));
            Ok(format!("Told {to}."))
        },
        side: &|caller, to, question| {
            mark(format!("side {to}: {question} by {}", crate::permit::describe(caller)));
            Ok(format!("{to} answers beside its turn"))
        },
        side_answers: &|_| Ok("No side answer waits for you.".to_string()),
        side_bring: &|_, id| {
            mark(format!("bring {id}"));
            Ok("queued".to_string())
        },
        push: &|caller, task| {
            mark(format!("push {task} by {}", crate::permit::describe(caller)));
            Ok("Pushed 9f3c2a1 to main".to_string())
        },
        start: &|_, repo, prompt, name| {
            mark(format!("start in {repo}: {prompt} as {name:?}"));
            Ok("Started".to_string())
        },
        backlog_add: &|caller, text, repo, priority| {
            mark(format!("backlog {text:?} in {repo:?} [{priority}] by {}", crate::permit::describe(caller)));
            Ok("Added to the backlog".to_string())
        },
        refused,
    })
}

fn phone() -> Caller {
    Caller::Hub { account: "acc".to_string(), name: "claude.ai".to_string() }
}

fn ask(seen: &Seen, request: Value) -> Value {
    let response = with_tools(seen, |tools| respond(&phone(), &request.to_string(), tools)).expect("a request gets a response");
    serde_json::from_str(&response).unwrap()
}

fn call(seen: &Seen, name: &str, arguments: Value) -> Value {
    ask(seen, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
}

#[test]
fn the_tool_list_names_each_tool_with_a_schema_claude_can_call() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    let listed = ask(&seen, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["status", "next", "questions", "answer", "tell", "side", "side_answers", "side_bring", "push", "start", "backlog_add"]);
    assert!(listed["result"]["tools"].as_array().unwrap().iter().all(|tool| tool["inputSchema"]["type"] == "object"));
    assert_eq!(listed["id"], 1);
}

#[test]
fn a_call_runs_the_tool_as_the_caller_the_hub_names_and_returns_its_text() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    let status = call(&seen, "status", json!({}));
    assert_eq!(status["result"]["content"][0]["text"], "kebbie-mcp@kebbie  working");
    assert_eq!(status["result"]["isError"], false);
    assert_eq!(seen.calls.borrow().as_slice(), ["status by the user, from claude.ai"]);
}

#[test]
fn an_answer_counts_its_option_from_one_and_passes_the_comment() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    call(&seen, "answer", json!({ "id": "q1", "choice": 2, "comment": "kör" }));
    call(&seen, "answer", json!({ "id": "q2" }));
    assert_eq!(seen.calls.borrow().as_slice(), ["answer q1 Some(1) \"kör\" by the user, from claude.ai", "answer q2 None \"\" by the user, from claude.ai"]);
}

#[test]
fn a_message_waits_for_the_turn_unless_it_steers() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    call(&seen, "tell", json!({ "to": "fix@shop", "text": "vänta" }));
    call(&seen, "tell", json!({ "to": "fix@shop", "text": "stopp", "steer": true }));
    assert_eq!(seen.calls.borrow().as_slice(), ["tell fix@shop: vänta", "tell fix@shop: stopp (steered)"]);
}

#[test]
fn a_tool_that_fails_says_why_as_an_error_result_and_bad_arguments_are_refused() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    let failed = call(&seen, "answer", json!({ "id": "gone" }));
    assert_eq!((failed["result"]["isError"].clone(), failed["result"]["content"][0]["text"].clone()), (json!(true), json!("No open question gone")));
    assert_eq!(call(&seen, "answer", json!({ "id": "q1", "choice": 0 }))["error"]["code"], -32602);
    assert_eq!(call(&seen, "tell", json!({ "to": "lead" }))["error"]["code"], -32602);
    assert_eq!(call(&seen, "rm", json!({}))["error"]["code"], -32602);
    assert_eq!(seen.calls.borrow().len(), 1);
}

#[test]
fn a_notification_gets_no_response_and_unreadable_json_or_an_unknown_method_an_error() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    assert_eq!(with_tools(&seen, |tools| respond(&phone(), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, tools)), None);
    let broken: Value = serde_json::from_str(&with_tools(&seen, |tools| respond(&phone(), "{", tools)).unwrap()).unwrap();
    assert_eq!(broken["error"]["code"], -32700);
    assert_eq!(ask(&seen, json!({ "jsonrpc": "2.0", "id": "a", "method": "resources/list" }))["error"]["code"], -32601);
    assert_eq!(ask(&seen, json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {} }))["result"]["serverInfo"]["name"], "kebbie");
}

#[test]
fn only_the_user_or_the_hub_on_their_behalf_uses_the_tools() {
    assert!(allowed(&phone()).is_ok());
    assert!(allowed(&Caller::User).is_ok());
    for caller in [Caller::Lead, Caller::Task("a@kebbie".to_string()), Caller::Agent, Caller::Keeper] {
        assert!(allowed(&caller).is_err(), "{caller:?}");
    }
}

#[test]
fn a_tool_hub_commands_leaves_out_is_not_listed_and_refused_with_the_machines_own_words() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    let refused = |kind: Kind| (kind == Kind::Answer).then(|| "Not answered: mac takes no answers from the hub.".to_string());
    let respond_to = |request: Value| -> Value { serde_json::from_str(&with_refused(&seen, &refused, |tools| respond(&phone(), &request.to_string(), tools)).unwrap()).unwrap() };
    let listed = respond_to(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["status", "next", "questions", "tell", "side", "side_answers", "push", "start", "backlog_add"], "tell and side still reach the lead");
    let answered = respond_to(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "answer", "arguments": { "id": "q1" } } }));
    assert_eq!((answered["result"]["isError"].clone(), answered["result"]["content"][0]["text"].clone()), (json!(true), json!("Not answered: mac takes no answers from the hub.")));
    let to_task = respond_to(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "tell", "arguments": { "to": "fix@shop", "text": "hej" } } }));
    assert_eq!(to_task["result"]["isError"], true, "a message to a task goes with answers");
    respond_to(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "tell", "arguments": { "to": "lead", "text": "hej" } } }));
    assert_eq!(seen.calls.borrow().as_slice(), ["tell lead: hej"]);
}

#[test]
fn push_and_start_run_as_the_user_from_the_connector_and_follow_hub_commands() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    assert_eq!(call(&seen, "push", json!({ "task": "fix@shop" }))["result"]["content"][0]["text"], "Pushed 9f3c2a1 to main");
    call(&seen, "start", json!({ "repo": "shop", "prompt": "Round the totals" }));
    assert_eq!(call(&seen, "push", json!({}))["error"]["code"], -32602);
    assert_eq!(seen.calls.borrow().as_slice(), ["push fix@shop by the user, from claude.ai", "start in shop: Round the totals as \"\""]);
    let refused = |kind: Kind| matches!(kind, Kind::Push | Kind::Start).then(|| format!("Not done: mac takes no {} from the hub.", kind.name()));
    let pushed: Value = serde_json::from_str(&with_refused(&seen, &refused, |tools| respond(&phone(), &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "push", "arguments": { "task": "fix@shop" } } }).to_string(), tools)).unwrap()).unwrap();
    assert_eq!((pushed["result"]["isError"].clone(), pushed["result"]["content"][0]["text"].clone()), (json!(true), json!("Not done: mac takes no push from the hub.")));
    assert_eq!(seen.calls.borrow().len(), 2, "nothing pushed past hub.commands");
}

#[test]
fn an_idea_from_the_connector_is_filed_as_the_user_and_follows_hub_commands() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    assert_eq!(call(&seen, "backlog_add", json!({ "text": "Sortera boardet per repo", "priority": "high" }))["result"]["content"][0]["text"], "Added to the backlog");
    call(&seen, "backlog_add", json!({ "text": "Mörkt läge", "repo": "shop" }));
    assert_eq!(call(&seen, "backlog_add", json!({ "text": "  " }))["error"]["code"], -32602);
    assert_eq!(seen.calls.borrow().as_slice(), ["backlog \"Sortera boardet per repo\" in \"\" [high] by the user, from claude.ai", "backlog \"Mörkt läge\" in \"shop\" [] by the user, from claude.ai"]);
    let refused = |kind: Kind| (kind == Kind::Idea).then(|| "Not added: mac takes no ideas from the hub.".to_string());
    let listed: Value = serde_json::from_str(&with_refused(&seen, &refused, |tools| respond(&phone(), &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(), tools)).unwrap()).unwrap();
    assert!(listed["result"]["tools"].as_array().unwrap().iter().all(|tool| tool["name"] != "backlog_add"));
    let added: Value = serde_json::from_str(&with_refused(&seen, &refused, |tools| respond(&phone(), &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "backlog_add", "arguments": { "text": "x" } } }).to_string(), tools)).unwrap()).unwrap();
    assert_eq!((added["result"]["isError"].clone(), added["result"]["content"][0]["text"].clone()), (json!(true), json!("Not added: mac takes no ideas from the hub.")));
    assert_eq!(seen.calls.borrow().len(), 2, "nothing filed past hub.commands");
}

#[test]
fn a_side_question_from_the_connector_asks_as_the_user_and_follows_hub_commands_as_tell_does() {
    let seen = Seen { calls: RefCell::new(Vec::new()) };
    assert_eq!(call(&seen, "side", json!({ "to": "fix@shop", "question": "why per line?" }))["result"]["content"][0]["text"], "fix@shop answers beside its turn");
    call(&seen, "side_bring", json!({ "id": "s1" }));
    assert_eq!(call(&seen, "side_answers", json!({}))["result"]["content"][0]["text"], "No side answer waits for you.");
    assert_eq!(call(&seen, "side", json!({ "to": "lead" }))["error"]["code"], -32602);
    assert_eq!(seen.calls.borrow().as_slice(), ["side fix@shop: why per line? by the user, from claude.ai", "bring s1"]);
    let refused = |kind: Kind| (kind == Kind::Answer).then(|| "Not asked: mac takes no answers from the hub.".to_string());
    let respond_to = |request: Value| -> Value { serde_json::from_str(&with_refused(&seen, &refused, |tools| respond(&phone(), &request.to_string(), tools)).unwrap()).unwrap() };
    let to_task = respond_to(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "side", "arguments": { "to": "fix@shop", "question": "q" } } }));
    assert_eq!(to_task["result"]["isError"], true, "a side question to a task goes with answers, as a message to it does");
    respond_to(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "side", "arguments": { "to": "lead", "question": "q" } } }));
    assert_eq!(seen.calls.borrow().last().unwrap(), "side lead: q by the user, from claude.ai");
}

#[test]
fn a_slow_side_answer_lets_the_hub_command_end_before_the_hubs_own_wait() {
    assert!(SIDE_WAIT < std::time::Duration::from_secs(25), "the hub gives up on a call after 25 seconds");
    let source = include_str!("../mcp.rs");
    let body = &source[source.find("fn side(to: &str").unwrap()..source.find("// A bare name stands").unwrap()];
    assert!(body.contains("std::thread::spawn") && body.contains("recv_timeout(SIDE_WAIT)") && body.contains("side_answers lists the answer"), "{body}");
}

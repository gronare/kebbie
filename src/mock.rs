use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::questions::Asked;
use crate::sh::Result;

pub const DONE: (&str, &str) = ("Done", "the mock is done: write your plan from the user's reactions to it");
pub const DONE_KEY: char = 'y';
pub const TITLE: &str = "Mock to review";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub comments: u64,
    pub resolved: bool,
}

// The keeper's last reading of a mock's comment threads; error says why the latest reading gave none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Read {
    pub threads: BTreeMap<String, Thread>,
    pub at: u64,
    pub error: Option<String>,
}

impl Read {
    pub fn open(&self) -> usize {
        self.threads.values().filter(|thread| !thread.resolved).count()
    }
}

pub fn asked(url: &str, text: &str) -> Result<Asked> {
    let url = url.trim();
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return Err(format!("kebbie ask --mock takes the mock's https address, as the artifact's publish gave it, not \"{url}\""));
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("kebbie ask --mock <url> needs a line on what the mock shows: kebbie ask --mock <url> \"<what the user is looking at>\"".to_string());
    }
    let (label, meaning) = DONE;
    Ok(Asked { text: format!("{text} {url}"), options: vec![(label.to_string(), meaning.to_string())], recommend: 0, comment: Vec::new() })
}

pub fn file(state: &Path, question: &str) -> PathBuf {
    state.join("mocks").join(format!("{question}.json"))
}

pub fn load(state: &Path, question: &str) -> Option<Read> {
    serde_json::from_str(&std::fs::read_to_string(file(state, question)).ok()?).ok()
}

fn threads(read: Option<&Read>) -> String {
    match read {
        None => "its comments not read yet".to_string(),
        Some(Read { error: Some(error), .. }) => format!("its comments could not be read: {error}"),
        Some(read) => crate::status::plural(read.open(), "open thread"),
    }
}

pub fn row(read: Option<&Read>) -> String {
    format!("{} · {}", TITLE.to_lowercase(), threads(read))
}

pub fn title(read: Option<&Read>) -> String {
    format!("{TITLE} · {}", threads(read))
}

pub const EVERY: u64 = 30;
pub const READ_EVERY: u64 = 120;
const TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const READ_TOOL: &str = "mcp__claude-artifacts__read_comments";

fn run_dir(state: &Path) -> PathBuf {
    state.join("mocks").join("read")
}

fn run_file(state: &Path, kind: &str) -> PathBuf {
    run_dir(state).join(format!("reader.{kind}"))
}

pub fn save(state: &Path, question: &str, read: &Read) -> Result<()> {
    crate::state::private_dir(&state.join("mocks"))?;
    crate::state::write(&file(state, question), serde_json::to_string(read).map_err(|error| error.to_string())?)
}

pub fn is_reader(args: &str) -> bool {
    args.contains(" mock read --run ") && args.split_whitespace().any(|word| Path::new(word).file_name().is_some_and(|name| name.to_string_lossy().starts_with("kebbie")))
}

fn alive(state: &Path) -> bool {
    let pid = fs::read_to_string(run_file(state, "running")).unwrap_or_default().trim().to_string();
    !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()) && crate::sh::run("ps", &["-p", &pid, "-o", "args="], None).is_ok_and(|args| is_reader(&args))
}

fn open_mocks(messages: &[crate::messages::Message]) -> Vec<(String, String, String)> {
    crate::questions::open_now(messages).into_iter()
        .filter_map(|message| Some((message.id.clone(), message.from.clone(), message.question.as_ref()?.mock.clone()?)))
        .collect()
}

// The keeper's routine: one reader at a time, for the mock read longest ago, through the trusted spawn, so a task never writes a reading.
pub fn tick(state: &Path) -> Vec<String> {
    let env = crate::trusted_spawn::reviewer_env(std::env::vars());
    tick_with(state, &crate::messages::load(), &env, crate::messages::now(), &begin)
}

type Start<'a> = dyn Fn(&Path, &str, &[(String, String)]) -> Result<()> + 'a;

pub fn tick_with(state: &Path, messages: &[crate::messages::Message], env: &[(String, String)], now: u64, start: &Start<'_>) -> Vec<String> {
    let open = open_mocks(messages);
    prune(state, &open);
    if alive(state) {
        return Vec::new();
    }
    let _ = fs::remove_file(run_file(state, "running"));
    let due = open.iter().map(|(id, task, _)| (id, task, load(state, id).map_or(0, |read| read.at))).filter(|(_, _, at)| at + READ_EVERY <= now).min_by_key(|(_, _, at)| *at);
    let Some((id, task, _)) = due else { return Vec::new() };
    match start(state, id, env) {
        Ok(()) => vec![format!("mocks: reading the comments on {task}'s mock")],
        Err(error) => {
            let mut read = load(state, id).unwrap_or_default();
            (read.at, read.error) = (now, Some(error.clone()));
            let _ = save(state, id, &read);
            vec![format!("mocks: the reading of {task}'s mock could not start ({error})")]
        }
    }
}

fn prune(state: &Path, open: &[(String, String, String)]) {
    for entry in fs::read_dir(state.join("mocks")).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(id) = name.strip_suffix(".json") && !open.iter().any(|(open, _, _)| open == id) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn begin(state: &Path, id: &str, env: &[(String, String)]) -> Result<()> {
    let claude = crate::trusted_spawn::claude_path(env).ok_or("kebbie found no claude on the keeper's PATH")?;
    let kebbie = crate::peers::own_exe()?;
    crate::state::private_dir(&run_dir(state))?;
    let command = crate::trusted_spawn::command(&kebbie, &crate::lead::install_root()?, &["mock", "read", "--run", id], env, &claude);
    let pid = crate::trusted_spawn::launch(command, &run_file(state, "log"), &run_file(state, "run"), &format!("{id}\n"))?;
    crate::state::write(&run_file(state, "running"), pid.to_string())
}

// A task's chain is refused before the record is read, so it cannot use up the keeper's run.
fn claim(state: &Path, caller: &crate::permit::Caller, presented: &str, id: &str) -> Result<()> {
    let refused = || format!("This reading of mock {id} was not started by kebbie's keeper, so it records nothing.");
    if matches!(caller, crate::permit::Caller::Task(_) | crate::permit::Caller::Sandboxed | crate::permit::Caller::LeadSandboxed) {
        return Err(refused());
    }
    let record = fs::read_to_string(run_file(state, "run")).ok();
    let _ = fs::remove_file(run_file(state, "run"));
    let named = record.as_deref().and_then(|record| record.lines().nth(1)).is_some_and(|named| named.trim() == id);
    if named && crate::trusted_spawn::trusted(caller, presented, record.as_deref()) { Ok(()) } else { Err(refused()) }
}

pub fn run(id: &str) -> Result<String> {
    let presented = crate::trusted_spawn::presented();
    let state = crate::lead::state_dir()?;
    claim(&state, &crate::permit::caller(), &presented, id)?;
    let messages = crate::messages::load();
    let Some((_, task, url)) = open_mocks(&messages).into_iter().find(|(open, _, _)| open == id) else { return Ok(format!("Mock {id} no longer waits on the user")) };
    let claude = crate::trusted_spawn::claude_from_keeper()?;
    let read = read_threads(&claude, &url);
    let said = settle(&state, id, &task, &url, read, crate::messages::now(), &|to, text| crate::messages::hand_to(to, text))?;
    let _ = fs::remove_file(run_file(&state, "running"));
    Ok(said)
}

fn read_threads(claude: &Path, url: &str) -> Result<BTreeMap<String, Thread>> {
    let dir = std::env::temp_dir();
    let mut command = std::process::Command::new(claude);
    command.args(crate::agent::claude::artifact_reader_args()).arg(prompt(url)).env("CLAUDE_CODE_ARTIFACT", "1").current_dir(dir);
    let done = crate::sh::output_with_timeout(command, TIMEOUT).map_err(|error| format!("claude: {error}"))?.ok_or("the reader outran its five minutes")?;
    threads_in(&done.stdout)
}

fn prompt(url: &str) -> String {
    format!("Call {READ_TOOL} once, with slug {url} and no thread, then stop. Its result is read by kebbie, not by you: say nothing about it, and call no other tool.")
}

// The threads come from the tool's own result, never from the model's retelling, so a missing tool reads as failed rather than as no threads.
pub fn threads_in(stream: &str) -> Result<BTreeMap<String, Thread>> {
    let events: Vec<Value> = stream.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let contents = |event: &Value| event["message"]["content"].as_array().cloned().unwrap_or_default();
    let calls: Vec<String> = events.iter().filter(|event| event["type"] == "assistant").flat_map(contents)
        .filter(|part| part["type"] == "tool_use" && part["name"] == READ_TOOL).filter_map(|part| part["id"].as_str().map(str::to_string)).collect();
    let result = events.iter().filter(|event| event["type"] == "user").flat_map(contents)
        .find(|part| part["type"] == "tool_result" && part["tool_use_id"].as_str().is_some_and(|id| calls.iter().any(|call| call == id)))
        .ok_or("Claude Code read no comments: it has no artifact tools here, or the reader did not call read_comments")?;
    let text = match &result["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join(""),
        _ => String::new(),
    };
    if result["is_error"] == true {
        return Err(format!("read_comments refused: {}", text.chars().take(200).collect::<String>()));
    }
    let read: Value = serde_json::from_str(&text).map_err(|_| format!("read_comments answered no JSON: {}", text.chars().take(200).collect::<String>()))?;
    let listed = read["threads"].as_array().ok_or("read_comments answered without a thread list")?;
    listed.iter().map(|thread| thread_of(thread).ok_or_else(|| format!("read_comments answered a thread with no id kebbie knows, its fields: {}", thread.as_object().map(|fields| fields.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default()))).collect()
}

fn thread_of(thread: &Value) -> Option<(String, Thread)> {
    let id = ["id", "thread_id", "thread"].iter().find_map(|key| thread[*key].as_str().map(str::to_string).or_else(|| thread[*key].as_u64().map(|id| id.to_string())))?;
    let comments = ["comment_count", "comments_count", "count"].iter().find_map(|key| thread[*key].as_u64())
        .or_else(|| thread["comments"].as_u64()).or_else(|| thread["comments"].as_array().map(|all| all.len() as u64)).unwrap_or(1);
    let resolved = thread["resolved"].as_bool().unwrap_or(false)
        || thread["status"].as_str().is_some_and(|status| status.eq_ignore_ascii_case("resolved"))
        || thread["resolved_at"].as_str().is_some_and(|at| !at.is_empty());
    Some((id, Thread { comments, resolved }))
}

// The task hears of each open thread that is new or has new comments since the last reading; resolving one says nothing.
pub fn settle(state: &Path, id: &str, task: &str, url: &str, threads: Result<BTreeMap<String, Thread>>, now: u64, tell: &dyn Fn(&str, &str) -> Result<()>) -> Result<String> {
    let before = load(state, id).unwrap_or_default();
    let threads = match threads {
        Ok(threads) => threads,
        Err(error) => {
            save(state, id, &Read { threads: before.threads, at: now, error: Some(error.clone()) })?;
            return Err(format!("The comments on {task}'s mock could not be read: {error}"));
        }
    };
    let changed: Vec<(String, u64)> = threads.iter().filter(|(thread, now)| !now.resolved && before.threads.get(*thread).is_none_or(|was| was.resolved || was.comments < now.comments)).map(|(thread, now)| (thread.clone(), now.comments)).collect();
    if !changed.is_empty() {
        let listed = changed.iter().map(|(thread, comments)| format!("{thread} ({})", crate::status::plural(*comments as usize, "comment"))).collect::<Vec<_>>().join(", ");
        tell(task, &format!("The user commented in your mock {url}: {} new or changed, {listed}. Read each with read_comments and its thread, revise and republish the mock, then reply in the thread and resolve it, and end your turn with kebbie report --state needs-you --next \"review the mock again: <what changed>\". Their Done still comes as their answer to your question.", crate::status::plural(changed.len(), "thread")))?;
    }
    let read = Read { threads, at: now, error: None };
    save(state, id, &read)?;
    Ok(format!("{task}'s mock: {} open, {} told", crate::status::plural(read.open(), "thread"), changed.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mock_is_asked_with_its_link_last_and_done_as_its_one_answer() {
        let asked = asked("https://claude.ai/artifact/abc", "The refunds page,\n with the totals on top.").unwrap();
        assert_eq!(asked.text, "The refunds page, with the totals on top. https://claude.ai/artifact/abc");
        assert_eq!((asked.options.len(), asked.options[0].0.as_str(), asked.recommend), (1, "Done", 0), "Done is the user's act, never a recommendation");
        assert!(asked.comment.is_empty());
        assert!(super::asked("claude.ai/artifact/abc", "x").is_err() && super::asked("https://a b", "x").is_err() && super::asked("https://claude.ai/artifact/abc", " ").is_err());
    }

    #[test]
    fn the_row_counts_the_open_threads_and_says_when_none_were_read() {
        assert_eq!(row(None), "mock to review · its comments not read yet");
        let mut read = Read::default();
        read.threads.insert("t1".to_string(), Thread { comments: 2, resolved: false });
        read.threads.insert("t2".to_string(), Thread { comments: 1, resolved: true });
        assert_eq!(row(Some(&read)), "mock to review · 1 open thread");
        assert_eq!(title(Some(&read)), "Mock to review · 1 open thread");
        read.error = Some("Claude Code has no artifact tools".to_string());
        assert_eq!(row(Some(&read)), "mock to review · its comments could not be read: Claude Code has no artifact tools");
        let state = crate::sh::test_dir("mock-read");
        save(&state, "question-1", &Read::default()).unwrap();
        assert_eq!(load(&state, "question-1"), Some(Read::default()));
        std::fs::remove_dir_all(state).unwrap();
    }

    fn stream(result: &str, is_error: bool) -> String {
        let call = serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "toolu_1", "name": READ_TOOL, "input": { "slug": "https://claude.ai/artifact/abc" } }] } });
        let answer = serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_1", "content": [{ "type": "text", "text": result }], "is_error": is_error }] } });
        let said = serde_json::json!({ "type": "result", "result": "0 threads" });
        format!("{call}\n{answer}\n{said}\n")
    }

    #[test]
    fn the_threads_come_from_the_tools_own_result_and_a_missing_tool_is_a_failed_read() {
        let listed = r#"{"notice":"…","threads":[{"id":"th_1","comment_count":2,"resolved":false},{"thread_id":"th_2","comments":[{},{},{}],"status":"resolved"},{"id":"th_3","resolved_at":"2026-12-05T10:00:00Z"},{"id":"th_4"}]}"#;
        let threads = threads_in(&stream(listed, false)).unwrap();
        assert_eq!(threads["th_1"], Thread { comments: 2, resolved: false });
        assert_eq!(threads["th_2"], Thread { comments: 3, resolved: true });
        assert!(threads["th_3"].resolved && !threads["th_4"].resolved && threads["th_4"].comments == 1);
        assert_eq!(threads_in(&stream(r#"{"threads":[]}"#, false)).unwrap().len(), 0, "no threads is a read too");
        let told = serde_json::json!({ "type": "result", "result": "{\"threads\":[{\"id\":\"made-up\"}]}" }).to_string();
        assert!(threads_in(&told).unwrap_err().contains("no artifact tools"), "the model's retelling is never read as the tool's answer");
        assert!(threads_in(&stream("not allowed", true)).unwrap_err().contains("refused"));
        assert!(threads_in(&stream("plain words", false)).unwrap_err().contains("no JSON"));
        let unknown = threads_in(&stream(r#"{"threads":[{"id":"th_1"},{"uuid":"x","text":"the user's words"}]}"#, false)).unwrap_err();
        assert!(unknown.contains("text, uuid") && !unknown.contains("the user's words"), "a thread kebbie cannot read fails the reading with its field names, never its text: {unknown}");
    }

    #[test]
    fn the_task_hears_of_new_or_changed_open_threads_and_never_of_a_resolved_or_unchanged_one() {
        let state = crate::sh::test_dir("mock-settle");
        let heard = std::cell::RefCell::new(Vec::new());
        let tell = |to: &str, text: &str| { heard.borrow_mut().push((to.to_string(), text.to_string())); Ok(()) };
        let thread = |comments, resolved| Thread { comments, resolved };
        let first: BTreeMap<String, Thread> = [("a".to_string(), thread(1, false)), ("b".to_string(), thread(1, true))].into();
        settle(&state, "q1", "refunds@web", "https://claude.ai/artifact/abc", Ok(first.clone()), 100, &tell).unwrap();
        assert_eq!(heard.borrow().len(), 1);
        let (to, text) = heard.borrow()[0].clone();
        assert!(to == "refunds@web" && text.contains("1 thread new or changed, a (1 comment)") && text.contains("https://claude.ai/artifact/abc") && text.contains("resolve it") && text.contains("--state needs-you"), "{text}");
        settle(&state, "q1", "refunds@web", "https://claude.ai/artifact/abc", Ok(first), 200, &tell).unwrap();
        assert_eq!(heard.borrow().len(), 1, "an unchanged reading tells nothing");
        let later: BTreeMap<String, Thread> = [("a".to_string(), thread(2, true)), ("b".to_string(), thread(2, false)), ("c".to_string(), thread(1, false))].into();
        settle(&state, "q1", "refunds@web", "https://claude.ai/artifact/abc", Ok(later), 300, &tell).unwrap();
        assert!(heard.borrow()[1].1.contains("2 threads new or changed, b (2 comments), c (1 comment)"), "a reopened thread and a new one; the resolved one says nothing: {}", heard.borrow()[1].1);
        let failed = settle(&state, "q1", "refunds@web", "https://claude.ai/artifact/abc", Err("Claude Code read no comments".to_string()), 400, &tell).unwrap_err();
        assert!(failed.contains("could not be read"));
        let kept = load(&state, "q1").unwrap();
        assert_eq!((kept.at, kept.threads.len(), kept.error.as_deref()), (400, 3, Some("Claude Code read no comments")), "a failed read keeps the last threads and says it failed");
        assert!(row(Some(&kept)).contains("could not be read"), "the row shows a failed read as failed, never as zero threads");
        assert_eq!(heard.borrow().len(), 2);
        std::fs::remove_dir_all(state).unwrap();
    }

    fn mock_question(id: &str, from: &str) -> String {
        format!(r#"{{"id":"{id}","at":1,"from":"{from}","to":"you","text":"The page https://claude.ai/artifact/{id}","state":"asked","question":{{"options":[{{"label":"Done","meaning":"done"}}],"recommend":1,"mock":"https://claude.ai/artifact/{id}"}}}}"#)
    }

    #[test]
    fn the_keeper_reads_the_mock_read_longest_ago_one_at_a_time_and_forgets_a_mock_no_longer_open() {
        let state = crate::sh::test_dir("mock-tick");
        let log = [mock_question("q1", "refunds@web"), mock_question("q2", "search@web"), r#"{"id":"q3","at":1,"from":"x@web","to":"you","text":"Which?","state":"asked","question":{"options":[{"label":"A","meaning":"a"},{"label":"B","meaning":"b"}],"recommend":1}}"#.to_string()].join("\n");
        let messages = crate::messages::fold(&log);
        save(&state, "q1", &Read { at: 900, ..Read::default() }).unwrap();
        save(&state, "gone", &Read::default()).unwrap();
        let started = std::cell::RefCell::new(Vec::new());
        let start = |_: &Path, id: &str, _: &[(String, String)]| { started.borrow_mut().push(id.to_string()); Ok(()) };
        assert_eq!(tick_with(&state, &messages, &[], 1_000, &start), ["mocks: reading the comments on search@web's mock"]);
        assert_eq!(started.borrow().as_slice(), ["q2"], "the mock never read goes first; the plain question is no mock");
        assert!(load(&state, "gone").is_none(), "a reading of a mock no longer waiting goes");
        save(&state, "q2", &Read { at: 1_000, ..Read::default() }).unwrap();
        assert!(tick_with(&state, &messages, &[], 1_010, &start).is_empty(), "neither is due yet");
        let refuse = |_: &Path, _: &str, _: &[(String, String)]| Err("no claude".to_string());
        assert_eq!(tick_with(&state, &messages, &[], 9_000, &refuse), ["mocks: the reading of refunds@web's mock could not start (no claude)"]);
        assert_eq!(load(&state, "q1").unwrap().error.as_deref(), Some("no claude"), "the row shows why");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn only_a_reader_the_keeper_started_records_a_reading() {
        let state = crate::sh::test_dir("mock-claim");
        crate::state::private_dir(&run_dir(&state)).unwrap();
        let record = format!("{}\nq1\n", crate::trusted_spawn::digest("nonce"));
        crate::state::write(&run_file(&state, "run"), &record).unwrap();
        assert!(claim(&state, &crate::permit::Caller::Task("refunds@web".to_string()), "nonce", "q1").is_err());
        crate::state::write(&run_file(&state, "run"), &record).unwrap();
        assert!(claim(&state, &crate::permit::Caller::Agent, "nonce", "q2").is_err(), "the keeper's record names the mock it started");
        crate::state::write(&run_file(&state, "run"), &record).unwrap();
        assert!(claim(&state, &crate::permit::Caller::Agent, "nonce", "q1").is_ok());
        assert!(is_reader("/x/kebbie mock read --run q1") && !is_reader("/bin/sh -c kebbie mock read --run"));
        std::fs::remove_dir_all(state).unwrap();
    }
}

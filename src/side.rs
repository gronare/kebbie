use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::messages::{USER_LABEL, new_id, now};
use crate::peers::{self, Session};
use crate::permit::Caller;
use crate::sh::Result;
use crate::status::LEAD_LABEL;

const FILE: &str = "side.jsonl";
pub const MODEL: &str = "sonnet";
const TIMEOUT: Duration = Duration::from_secs(300);
const LISTED: u64 = 24 * 3600;
const RECALLED: u64 = 3600;
const RECALLED_COUNT: usize = 3;
const COMPACT_BYTES: u64 = 256 * 1024;
const STOPPED: &str = "the asking stopped before an answer came";

// A question asked beside a session's turn and what the copy of its conversation answered; kept apart from the message log, so no delivery ever types it into a pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub id: String,
    pub at: u64,
    pub from: String,
    pub to: String,
    pub question: String,
    pub answer: Option<String>,
    pub failed: Option<String>,
    pub brought: bool,
    pub dropped: bool,
}

// The live conversation a side question forks: herdr's id for it, and the folder Claude keeps it under.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub address: String,
    pub session: String,
    pub cwd: PathBuf,
}

pub type Run<'a> = &'a mut dyn FnMut(&Path, &[String]) -> Result<String>;

fn file_in(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn ask(to: &str, question: &str) -> Result<String> {
    ask_as(&crate::permit::caller(), to, question)
}

pub fn ask_as(caller: &Caller, to: &str, question: &str) -> Result<String> {
    Ok(asked_as(caller, to, question)?.iter().map(answered).collect::<Vec<_>>().join("\n\n"))
}

pub fn asked_as(caller: &Caller, to: &str, question: &str) -> Result<Vec<Asked>> {
    let question = question.trim();
    if question.is_empty() {
        return Err("kebbie side needs a question: kebbie side <task|task@repo|lead> \"<question>\"".to_string());
    }
    let from = asker(caller)?;
    let sessions = peers::sessions()?;
    let recipients = peers::resolve(to, from, &sessions)?;
    let agents = crate::herdr::agents()?;
    let dir = crate::lead::state_dir()?;
    recipients.into_iter().map(|session| ask_in(&dir, from, &target_of(session, &agents)?, question, &mut run_claude)).collect()
}

fn answered(asked: &Asked) -> String {
    let bring = if asked.from == USER_LABEL { format!("\n(kebbie side --bring {} sends it to {} as your message)", asked.id, asked.to) } else { String::new() };
    format!("{} answers beside its turn, from a copy of its conversation:\n{}{bring}", asked.to, asked.answer.as_deref().unwrap_or_default())
}

pub(crate) fn asker(caller: &Caller) -> Result<&'static str> {
    match caller {
        Caller::User => Ok(USER_LABEL),
        Caller::Lead => Ok(LEAD_LABEL),
        other => Err(format!("a side question is the user's or the lead's; {} cannot ask one, since it reads another session's whole conversation. Tell the lead what you need to know.", crate::permit::describe(other))),
    }
}

pub(crate) fn target_of(session: &Session, agents: &[Value]) -> Result<Target> {
    let address = &session.address;
    if session.agent == Some(crate::agent::Agent::Codex) {
        return Err(format!("{address} runs Codex; a side question needs a Claude session"));
    }
    let pane = session.pane.as_deref().ok_or_else(|| format!("{address} has no Claude running; nothing was asked"))?;
    let agent = agents.iter().find(|agent| agent["pane_id"].as_str() == Some(pane)).ok_or_else(|| format!("{address}: herdr no longer lists its pane; nothing was asked"))?;
    let id = &agent["agent_session"];
    let session_id = id["value"].as_str().filter(|value| id["kind"] == "id" && !value.is_empty()).ok_or_else(|| format!("{address}: herdr names no conversation for its Claude yet; ask again once it has started"))?;
    let cwd = agent["cwd"].as_str().filter(|cwd| !cwd.is_empty()).ok_or_else(|| format!("{address}: herdr names no folder for its Claude"))?;
    Ok(Target { address: address.clone(), session: session_id.to_string(), cwd: PathBuf::from(cwd) })
}

pub(crate) fn ask_in(dir: &Path, from: &str, target: &Target, question: &str, run: Run) -> Result<Asked> {
    let id = new_id("side");
    let earlier: Vec<Asked> = load_in(dir).into_iter().filter(|asked| asked.to == target.address && asked.from == from && asked.answer.is_some() && !asked.dropped && now().saturating_sub(asked.at) < RECALLED).collect();
    let earlier = &earlier[earlier.len().saturating_sub(RECALLED_COUNT)..];
    append_in(dir, &json!({ "id": id, "at": now(), "from": from, "to": target.address, "question": question }))?;
    let outcome = run(&target.cwd, &fork_args(&target.session, &prompt(from, question, earlier))).and_then(|stdout| answer_of(dir, &target.address, &stdout));
    match outcome {
        Ok(answer) => {
            append_in(dir, &json!({ "id": id, "answer": answer }))?;
            find_in(dir, &id)
        }
        Err(error) => {
            append_in(dir, &json!({ "id": id, "failed": error }))?;
            Err(format!("{}: no answer: {error}", target.address))
        }
    }
}

// A headless copy of the conversation that reads but never writes, with no settings, hooks or MCP of the user's or kebbie's, kept on no disk.
pub(crate) fn fork_args(session: &str, prompt: &str) -> Vec<String> {
    ["-p", "--resume", session, "--fork-session", "--no-session-persistence", "--setting-sources", "", "--strict-mcp-config", "--tools", "Read,Grep,Glob", "--model", MODEL, "--output-format", "json", prompt]
        .iter().map(|word| word.to_string()).collect()
}

fn prompt(from: &str, question: &str, earlier: &[Asked]) -> String {
    let who = if from == LEAD_LABEL { "kebbie's lead" } else { "The user" };
    let mut text = format!("[kebbie side question] {who} asks this beside your running turn. You are a copy of this conversation: your answer goes to {}, and the session itself never sees this question or your answer. Answer from what you know and can read here, briefly; change nothing and start nothing. When the answer needs work the session would have to do, say what it would take.\n\n", if from == LEAD_LABEL { "the lead" } else { "the user" });
    if !earlier.is_empty() {
        text.push_str("Earlier side questions about this conversation, from the last hour:\n");
        for asked in earlier {
            text.push_str(&format!("Q: {}\nA: {}\n", asked.question, asked.answer.as_deref().unwrap_or_default()));
        }
        text.push('\n');
    }
    text.push_str(&format!("Question: {question}"));
    text
}

fn answer_of(dir: &Path, address: &str, stdout: &str) -> Result<String> {
    let result: Value = serde_json::from_str(stdout.trim()).map_err(|_| format!("Claude answered with no result: {}", stdout.trim().chars().take(300).collect::<String>()))?;
    let _ = crate::helper_cost::record_in(dir, &format!("{address}.side"), &result, now());
    let answer = result["result"].as_str().unwrap_or_default().trim().to_string();
    if result["is_error"] == true || answer.is_empty() {
        return Err(if answer.is_empty() { "Claude returned an empty answer".to_string() } else { answer });
    }
    Ok(answer)
}

// kebbie's own environment, never a task's, so the fork finds the conversation under the user's own Claude home.
fn run_claude(cwd: &Path, args: &[String]) -> Result<String> {
    let env = crate::trusted_spawn::reviewer_env(std::env::vars());
    let claude = crate::trusted_spawn::claude_path(&env).ok_or("claude is not on kebbie's PATH")?;
    let mut command = std::process::Command::new(claude);
    command.args(args).env_clear().envs(env).current_dir(cwd).stdin(std::process::Stdio::null());
    let done = crate::sh::output_with_timeout(command, TIMEOUT).map_err(|error| format!("claude: {error}"))?
        .ok_or_else(|| format!("Claude gave no answer within {} seconds", TIMEOUT.as_secs()))?;
    if done.code != Some(0) && done.stdout.trim().is_empty() {
        return Err(format!("claude failed: {}", done.stderr.trim()));
    }
    Ok(done.stdout)
}

// Your answer, sent to the session it is about as your message, which waits for its turn to end as one from c does.
pub fn bring(id: &str) -> Result<String> {
    let dir = crate::lead::state_dir()?;
    bring_in(&dir, id, &mut |address, text| crate::messages::queue_from_user(address, text))
}

pub(crate) fn bring_in(dir: &Path, id: &str, queue: &mut dyn FnMut(&str, &str) -> Result<String>) -> Result<String> {
    let asked = find_in(dir, id)?;
    if asked.from != USER_LABEL {
        return Err("only a side question of yours is brought back; the lead tells the session itself".to_string());
    }
    if asked.brought || asked.dropped {
        return Err("that answer was brought back or dropped already".to_string());
    }
    let answer = asked.answer.as_deref().ok_or("that side question has no answer yet")?;
    let said = queue(&asked.to, &brought_text(&asked.question, answer))?;
    append_in(dir, &json!({ "id": asked.id, "state": "brought" }))?;
    Ok(said)
}

pub fn brought_text(question: &str, answer: &str) -> String {
    format!("Asked beside your turn: {question}\nA copy of your conversation answered, which you did not see: {answer}")
}

pub fn drop(id: &str) -> Result<()> {
    let dir = crate::lead::state_dir()?;
    find_in(&dir, id)?;
    append_in(&dir, &json!({ "id": id, "state": "dropped" }))
}

// Your side questions to a session from the last day still to bring back or drop, oldest first; None lists them for every session.
pub fn yours(address: Option<&str>) -> Vec<Asked> {
    crate::lead::state_dir().map(|dir| yours_in(&dir, address)).unwrap_or_default()
}

pub(crate) fn yours_in(dir: &Path, address: Option<&str>) -> Vec<Asked> {
    yours_from(load_in(dir), address, now())
}

// A question still unanswered past the fork's timeout lost its asker, so it shows as failed rather than as being answered.
pub(crate) fn yours_from(asked: Vec<Asked>, address: Option<&str>, now: u64) -> Vec<Asked> {
    asked.into_iter()
        .filter(|asked| asked.from == USER_LABEL && !asked.brought && !asked.dropped && now.saturating_sub(asked.at) < LISTED)
        .filter(|asked| address.is_none_or(|address| asked.to == address))
        .map(|asked| match asked.answer.is_none() && asked.failed.is_none() && now.saturating_sub(asked.at) > TIMEOUT.as_secs() + 60 {
            true => Asked { failed: Some(STOPPED.to_string()), ..asked },
            false => asked,
        })
        .collect()
}

// What one side question to a conversation of this size costs: Sonnet writes it to the cache at about $4 a million tokens.
pub fn price(context: &str) -> Option<String> {
    let text = context.trim().to_ascii_lowercase();
    let (number, scale) = match (text.strip_suffix('m'), text.strip_suffix('k')) {
        (Some(number), _) => (number, 1e6),
        (_, Some(number)) => (number, 1e3),
        _ => (text.as_str(), 1.0),
    };
    let tokens = number.trim().parse::<f64>().ok().filter(|tokens| *tokens > 0.0)? * scale;
    Some(format!("about ${:.2}", tokens * 4.0 / 1e6))
}

pub fn list() -> String {
    let asked = yours(None);
    if asked.is_empty() {
        return "No side answer waits for you. Ask one with kebbie side <task|task@repo|lead> \"<question>\".".to_string();
    }
    asked.iter().map(|asked| {
        let state = match (&asked.answer, &asked.failed) {
            (Some(answer), _) => answer.clone(),
            (None, Some(failed)) => format!("(no answer: {failed})"),
            (None, None) => "(being answered)".to_string(),
        };
        format!("{}  {}  {}\nQ: {}\nA: {state}", asked.id, crate::messages::age(asked.at), asked.to, asked.question)
    }).collect::<Vec<_>>().join("\n\n")
}

fn find_in(dir: &Path, id: &str) -> Result<Asked> {
    load_in(dir).into_iter().find(|asked| asked.id == id).ok_or_else(|| format!("no side question {id}"))
}

fn append_in(dir: &Path, record: &Value) -> Result<()> {
    let file = file_in(dir);
    if std::fs::metadata(&file).is_ok_and(|meta| meta.len() > COMPACT_BYTES) {
        compact_in(dir, now())?;
    }
    let mut opened = crate::state::append_to(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    writeln!(opened, "{record}").map_err(|error| format!("{}: {error}", file.display()))
}

// Only the questions of the last day are listed, so older records go; the file is replaced whole, so a reader never sees it half written.
pub(crate) fn compact_in(dir: &Path, now: u64) -> Result<()> {
    let file = file_in(dir);
    let lines = std::fs::read_to_string(&file).unwrap_or_default();
    let kept: std::collections::BTreeSet<String> = fold(&lines).into_iter().filter(|asked| now.saturating_sub(asked.at) < LISTED).map(|asked| asked.id).collect();
    let rest: String = lines.lines().filter(|line| serde_json::from_str::<Value>(line).ok().and_then(|record| record["id"].as_str().map(|id| kept.contains(id))).unwrap_or(false)).map(|line| format!("{line}\n")).collect();
    crate::state::write(&file, rest)
}

pub(crate) fn load_in(dir: &Path) -> Vec<Asked> {
    fold(&std::fs::read_to_string(file_in(dir)).unwrap_or_default())
}

pub(crate) fn fold(lines: &str) -> Vec<Asked> {
    let mut asked: Vec<Asked> = Vec::new();
    for record in lines.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        let text = |key: &str| record[key].as_str().map(str::to_string);
        let Some(id) = text("id") else { continue };
        if let Some(question) = text("question") {
            asked.push(Asked { id, at: record["at"].as_u64().unwrap_or(0), from: text("from").unwrap_or_default(), to: text("to").unwrap_or_default(), question, answer: None, failed: None, brought: false, dropped: false });
            continue;
        }
        let Some(found) = asked.iter_mut().find(|asked| asked.id == id) else { continue };
        if let Some(answer) = text("answer") {
            found.answer = Some(answer);
        }
        if let Some(failed) = text("failed") {
            found.failed = Some(failed);
        }
        match record["state"].as_str() {
            Some("brought") => found.brought = true,
            Some("dropped") => found.dropped = true,
            _ => {}
        }
    }
    asked
}

#[cfg(test)]
mod tests;

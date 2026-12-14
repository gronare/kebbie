use kebbie_hub_protocol::Kind;
use serde_json::{Value, json};

use crate::permit::Caller;
use crate::sh::Result;

pub type Refused<'a> = &'a dyn Fn(Kind) -> Option<String>;
type Answer<'a> = &'a dyn Fn(&Caller, &str, Option<usize>, &str) -> Result<String>;

pub const PROTOCOL_VERSION: &str = "2025-06-18";

// What each tool does, given as functions so tests drive the protocol without touching the user's tasks.
pub struct Tools<'a> {
    pub status: &'a dyn Fn(&Caller) -> Result<String>,
    pub next: &'a dyn Fn(&Caller) -> Result<String>,
    pub questions: &'a dyn Fn(&Caller) -> Result<String>,
    pub answer: Answer<'a>,
    pub tell: &'a dyn Fn(&Caller, &str, &str, bool) -> Result<String>,
    pub side: &'a dyn Fn(&Caller, &str, &str) -> Result<String>,
    pub side_bring: &'a dyn Fn(&Caller, &str) -> Result<String>,
    pub side_answers: &'a dyn Fn(&Caller) -> Result<String>,
    pub push: &'a dyn Fn(&Caller, &str) -> Result<String>,
    pub start: &'a dyn Fn(&Caller, &str, &str, &str) -> Result<String>,
    pub backlog_add: &'a dyn Fn(&Caller, &str, &str, &str) -> Result<String>,
    pub refused: Refused<'a>,
}

fn is_lead(to: &str) -> bool {
    to == "lead" || crate::peers::is_lead_label(to)
}

// The kind of hub command a tool stands in for, so hub.commands holds for a connector as for the phone; reading needs none.
fn needs(tool: &str, arguments: &Value) -> Option<Kind> {
    match tool {
        "answer" => Some(Kind::Answer),
        "tell" if arguments.get("to").and_then(Value::as_str).is_some_and(is_lead) => Some(Kind::LeadMessage),
        "tell" => Some(Kind::Answer),
        "side" if arguments.get("to").and_then(Value::as_str).is_some_and(is_lead) => Some(Kind::LeadMessage),
        "side" | "side_bring" => Some(Kind::Answer),
        "push" => Some(Kind::Push),
        "start" => Some(Kind::Start),
        "backlog_add" => Some(Kind::Idea),
        _ => None,
    }
}

fn list(refused: Refused) -> Value {
    let none = json!({ "type": "object", "properties": {} });
    let all = json!({ "tools": [
        { "name": "status", "description": "Every kebbie task on this machine: its state, what it reports and what it waits for from you.", "inputSchema": none },
        { "name": "next", "description": "What waits for you now, in the order to take it: questions, pushes, devices to approve.", "inputSchema": none },
        { "name": "questions", "description": "The questions open for you, each with its id and options, to answer with the answer tool.", "inputSchema": none },
        { "name": "answer", "description": "Answer an open question by its id: pick an option by its number, and add a comment where the option takes one.", "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "The question's id, as questions lists it." },
                "choice": { "type": "integer", "minimum": 1, "description": "The option's number, from 1; leave it out for a free answer." },
                "comment": { "type": "string", "description": "Your words with the answer." }
            },
            "required": ["id"]
        } },
        { "name": "tell", "description": "Write to the lead, or to a task by its name, as you. A working session gets it when its turn ends, unless you steer.", "inputSchema": {
            "type": "object",
            "properties": {
                "to": { "type": "string", "description": "lead, a task's name, or task@repo." },
                "text": { "type": "string", "description": "The message." },
                "steer": { "type": "boolean", "description": "Stop the session's turn and send at once, to correct it mid-turn." }
            },
            "required": ["to", "text"]
        } },
        { "name": "side", "description": "Ask the lead or a working task something beside its turn, which goes on: a copy of its conversation answers, reading only, and the session never sees the question. Each question reads the whole conversation, so it costs what the conversation is long.", "inputSchema": {
            "type": "object",
            "properties": {
                "to": { "type": "string", "description": "lead, a task's name, or task@repo." },
                "question": { "type": "string", "description": "What you want to know." }
            },
            "required": ["to", "question"]
        } },
        { "name": "side_answers", "description": "Your side answers still to bring back, with their ids; one that took longer than the connector waits lands here.", "inputSchema": none },
        { "name": "side_bring", "description": "Send a side answer and its question to the session it is about, as your message; it goes in when its turn ends.", "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "The answer's id, as side gives it." }
            },
            "required": ["id"]
        } },
        { "name": "push", "description": "Push a ready task's branch to its repo's default branch, through every check a push from the board passes.", "inputSchema": {
            "type": "object",
            "properties": {
                "task": { "type": "string", "description": "task@repo, or the task's name when only one repo has it." }
            },
            "required": ["task"]
        } },
        { "name": "start", "description": "Start a new task in a repo with what you want done, as n on the board does.", "inputSchema": {
            "type": "object",
            "properties": {
                "repo": { "type": "string", "description": "The repo's name, as status shows it." },
                "prompt": { "type": "string", "description": "What the task is to do." },
                "name": { "type": "string", "description": "The task's name; left out, kebbie names it from the prompt." }
            },
            "required": ["repo", "prompt"]
        } },
        { "name": "backlog_add", "description": "Add an idea to kebbie's backlog, as n on the board does: it shows on the board at once and kebbie's writer writes it out as a vault note and picks its repo. Use it, not a vault tool, for work in the user's kebbie repos.", "inputSchema": {
            "type": "object",
            "properties": {
                "text": { "type": "string", "description": "The idea in the user's words: what they want and why." },
                "repo": { "type": "string", "description": "The repo it belongs to, as status shows it; left out, the writer picks one." },
                "priority": { "type": "string", "enum": ["urgent", "high", "medium", "low"], "description": "Left out, it has none." }
            },
            "required": ["text"]
        } }
    ] });
    let taken = |tool: &Value| match tool["name"].as_str() {
        Some("answer") => refused(Kind::Answer).is_none(),
        Some("tell" | "side") => refused(Kind::LeadMessage).is_none() || refused(Kind::Answer).is_none(),
        Some("side_bring") => refused(Kind::Answer).is_none(),
        Some("push") => refused(Kind::Push).is_none(),
        Some("start") => refused(Kind::Start).is_none(),
        Some("backlog_add") => refused(Kind::Idea).is_none(),
        _ => true,
    };
    let tools: Vec<Value> = all["tools"].as_array().into_iter().flatten().filter(|tool| taken(tool)).cloned().collect();
    json!({ "tools": tools })
}

fn text_of(arguments: &Value, key: &str) -> Option<String> {
    arguments.get(key).and_then(Value::as_str).map(str::to_string)
}

fn call(caller: &Caller, params: &Value, tools: &Tools) -> std::result::Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "tools/call needs a tool name".to_string()))?;
    let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    if let Some(text) = needs(name, &arguments).and_then(tools.refused) {
        return Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
    }
    let required = |key: &str| text_of(&arguments, key).filter(|value| !value.trim().is_empty()).ok_or((-32602, format!("{name} needs {key}")));
    let ran = match name {
        "status" => (tools.status)(caller),
        "next" => (tools.next)(caller),
        "questions" => (tools.questions)(caller),
        "answer" => {
            let id = required("id")?;
            let choice = match arguments.get("choice") {
                None | Some(Value::Null) => None,
                Some(value) => Some(value.as_u64().filter(|number| *number >= 1).ok_or((-32602, "choice is an option's number, from 1".to_string()))? as usize - 1),
            };
            (tools.answer)(caller, &id, choice, &text_of(&arguments, "comment").unwrap_or_default())
        }
        "tell" => (tools.tell)(caller, &required("to")?, &required("text")?, arguments.get("steer").and_then(Value::as_bool).unwrap_or(false)),
        "side" => (tools.side)(caller, &required("to")?, &required("question")?),
        "side_bring" => (tools.side_bring)(caller, &required("id")?),
        "side_answers" => (tools.side_answers)(caller),
        "push" => (tools.push)(caller, &required("task")?),
        "start" => (tools.start)(caller, &required("repo")?, &required("prompt")?, &text_of(&arguments, "name").unwrap_or_default()),
        "backlog_add" => (tools.backlog_add)(caller, &required("text")?, &text_of(&arguments, "repo").unwrap_or_default(), &text_of(&arguments, "priority").unwrap_or_default()),
        other => return Err((-32602, format!("kebbie has no tool {other}"))),
    };
    let (text, failed) = match ran {
        Ok(text) => (text, false),
        Err(error) => (error, true),
    };
    Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": failed }))
}

// One JSON-RPC message in, its response out; a notification gets none.
pub fn respond(caller: &Caller, request: &str, tools: &Tools) -> Option<String> {
    let Ok(request) = serde_json::from_str::<Value>(request) else {
        return Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "kebbie could not read the request as JSON" } }).to_string());
    };
    let id = request.get("id").cloned()?;
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let outcome = match request.get("method").and_then(Value::as_str) {
        Some("initialize") => Ok(json!({ "protocolVersion": PROTOCOL_VERSION, "capabilities": { "tools": {} }, "serverInfo": { "name": "kebbie", "version": env!("CARGO_PKG_VERSION") } })),
        Some("ping") => Ok(json!({})),
        Some("tools/list") => Ok(list(tools.refused)),
        Some("tools/call") => call(caller, &params, tools),
        Some(method) => Err((-32601, format!("kebbie does not serve {method}"))),
        None => Err((-32600, "the request names no method".to_string())),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    }.to_string())
}

fn name_of(caller: &Caller) -> String {
    match caller {
        Caller::Hub { name, .. } => name.clone(),
        other => crate::permit::describe(other),
    }
}

fn questions_text() -> Result<String> {
    let messages = crate::messages::load();
    let open = crate::questions::open_now(&messages);
    if open.is_empty() {
        return Ok("No question waits for you.".to_string());
    }
    Ok(open.iter().map(|question| format!("id {} from {}:\n{}", question.id, question.from, crate::questions::text(question))).collect::<Vec<_>>().join("\n\n"))
}

// A message to the lead goes in as the user's own prompt, as the phone's does; one to a task arrives from the user.
fn tell(caller: &Caller, to: &str, text: &str, steer: bool) -> Result<String> {
    let typed = crate::lead_thread::typed(&name_of(caller), text);
    if steer {
        return crate::messages::steer_as(&Caller::User, to, Some(&typed));
    }
    if is_lead(to) {
        let state = crate::lead::state_dir()?;
        crate::messages::hold_for_lead_in(&state, &typed)?;
        let _ = crate::messages::flush();
        return Ok("Held for the lead; it goes in as your word once the lead is free.".to_string());
    }
    let sessions = crate::peers::sessions()?;
    let recipients = crate::peers::resolve(to, crate::messages::USER_LABEL, &sessions)?;
    let said: Result<Vec<String>> = recipients.iter().map(|session| crate::messages::queue_from_user(&session.address, &typed).map(|said| format!("{}: {said}", session.address))).collect();
    Ok(said?.join("\n"))
}

const SIDE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

// The connector asks as the user, so its answers list and come back as the user's; past the wait the answer lands in side_answers, and the machine's other hub commands go on meanwhile.
fn side(to: &str, question: &str) -> Result<String> {
    let to = if is_lead(to) { to.to_string() } else { address_of(to)? };
    let (sent, got) = std::sync::mpsc::channel();
    let (address, question) = (to.clone(), question.to_string());
    std::thread::spawn(move || {
        let _ = sent.send(crate::side::asked_as(&Caller::User, &address, &question));
    });
    let Ok(asked) = got.recv_timeout(SIDE_WAIT) else {
        return Ok(format!("{to} is still answering beside its turn; side_answers lists the answer once it lands."));
    };
    Ok(asked?.iter().map(|asked| format!("{} answers beside its turn, from a copy of its conversation:\n{}\n(side_bring with id {} sends it to the session)", asked.to, asked.answer.as_deref().unwrap_or_default(), asked.id)).collect::<Vec<_>>().join("\n\n"))
}

// A bare name stands for its task only while one repo has it running.
fn address_of(task: &str) -> Result<String> {
    if task.contains('@') {
        return Ok(task.to_string());
    }
    let sessions = crate::peers::sessions()?;
    let halves: Vec<&str> = sessions.iter().filter(|session| session.task.as_deref() == Some(task)).map(|session| session.address.as_str()).collect();
    match halves.as_slice() {
        [address] => Ok(address.to_string()),
        [] => Err(format!("No task {task} runs on this machine; name it as task@repo")),
        many => Err(format!("{task} runs in more than one repo: name one of {}", many.join(", "))),
    }
}

fn done((outcome, text): crate::hub::commands::Done) -> Result<String> {
    if outcome == kebbie_hub_protocol::Outcome::Done { Ok(text) } else { Err(text) }
}

fn allowed(caller: &Caller) -> Result<()> {
    match caller {
        Caller::User | Caller::Hub { .. } => Ok(()),
        other => Err(format!("kebbie's tools act as the user; {} cannot use them", crate::permit::describe(other))),
    }
}

pub fn respond_here(caller: &Caller, request: &str, refused: Refused) -> Option<String> {
    respond(caller, request, &Tools {
        status: &|caller| allowed(caller).and_then(|_| crate::status::text()),
        next: &|caller| allowed(caller).and_then(|_| crate::next::print()),
        questions: &|caller| allowed(caller).and_then(|_| questions_text()),
        answer: &|caller, id, choice, comment| allowed(caller).and_then(|_| crate::questions::answer_as(caller, id, choice, comment).map_err(String::from)),
        tell: &|caller, to, text, steer| allowed(caller).and_then(|_| tell(caller, to, text, steer)),
        side: &|caller, to, question| allowed(caller).and_then(|_| side(to, question)),
        side_bring: &|caller, id| allowed(caller).and_then(|_| crate::side::bring(id)),
        side_answers: &|caller| allowed(caller).map(|_| crate::side::list()),
        push: &|caller, task| allowed(caller).and_then(|_| address_of(task)).and_then(|address| done(crate::hub::commands::pushed(crate::tasks::push_as(caller, &address, None)))),
        start: &|caller, repo, prompt, name| allowed(caller).and_then(|_| done(crate::hub::start::start_task(caller, &kebbie_hub_protocol::StartTask { repo: repo.to_string(), name: name.to_string(), prompt: prompt.to_string() }))),
        backlog_add: &|caller, text, repo, priority| allowed(caller).and_then(|_| done(crate::hub::backlog::add(caller, text, repo, priority))),
        refused,
    })
}

#[cfg(test)]
mod tests;

use std::path::Path;

use serde_json::{Value, json};

use crate::journey_page::Answer;
use crate::messages::Message;

const PAGE: &str = include_str!("page.html");

pub fn link(served: &str, project: &str) -> String {
    format!("{}/project/{project}/", served.trim_end_matches('/'))
}

fn built_line(id: &str, line: &str) -> Value {
    match crate::card_images::image_in(line) {
        Some((alt, name)) => json!({ "i": format!("image/{id}/{name}"), "a": alt }),
        None => json!(line),
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > 300 { format!("{}…", line.chars().take(300).collect::<String>()) } else { line.to_string() }
}

fn kind(message: &Message) -> &'static str {
    match &message.question {
        Some(question) if question.mock.is_some() => "mock",
        Some(question) if question.plan.is_some() => "plan",
        _ => "question",
    }
}

fn named(state: &Path, address: &str) -> String {
    crate::status::kept_title(state, address).unwrap_or_else(|| address.to_string())
}

// What a project's page shows: the project, what landed with its card, what runs, what waits on the user, and every mock its tasks asked.
pub fn data(state: &Path, project: &str, messages: &[Message], open: &[&Message], now: u64) -> Option<Value> {
    let kept = crate::projects::load(state, project)?;
    let ours = crate::projects::answering(state, project);
    let lead = kept.lead_address();
    let asks = |message: &Message| ours.contains(&message.from) || message.from == lead;
    let landed: Vec<Value> = crate::project_landed::all(state, project).into_iter().map(|(id, card)| {
        let built: Vec<Value> = card.built.iter().map(|line| built_line(&id, line)).collect();
        json!({ "id": id, "task": card.address, "title": card.title, "at": card.at, "onto": card.onto, "headline": card.headline, "built": built, "decisions": card.decisions })
    }).collect();
    let journeys = crate::journey::all(state);
    let running: Vec<Value> = crate::projects::members(state, project).iter().map(|address| {
        let phase = journeys.iter().find(|journal| &journal.address == address).and_then(|journal| journal.steps.last()).map(|step| crate::journey_page::phase_label(&step.phase).to_string()).unwrap_or_default();
        json!({ "task": address, "title": named(state, address), "phase": phase })
    }).collect();
    let waiting: Vec<Value> = open.iter().filter(|message| asks(message)).map(|message| {
        json!({ "from": named(state, &message.from), "text": first_line(&message.text), "kind": kind(message), "at": message.at })
    }).collect();
    let mocks: Vec<Value> = messages.iter().filter(|message| asks(message)).filter_map(|message| {
        let url = message.question.as_ref()?.mock.clone()?;
        let text = message.text.trim().strip_suffix(url.as_str()).unwrap_or(&message.text).trim().to_string();
        let reviewing = open.iter().any(|open| open.id == message.id);
        let comments = crate::mock::load(state, &message.id).filter(|read| read.error.is_none()).map(|read| read.open());
        Some(json!({ "from": named(state, &message.from), "text": first_line(&text), "url": url, "reviewing": reviewing, "comments": comments, "at": message.at }))
    }).collect();
    Some(json!({ "name": kept.name, "goal": kept.goal, "from": kept.from, "repos": kept.repos, "now": now, "landed": landed, "running": running, "waiting": waiting, "mocks": mocks }))
}

fn image_kind(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

// The routes under the token's project/<name>/: the page, its data and the images its kept cards name.
pub fn answer(rest: &str, state: &Path, now: u64) -> Option<Answer> {
    let (project, rest) = rest.strip_prefix("/project/")?.split_once('/').unwrap_or((rest.strip_prefix("/project/")?, "\u{0}"));
    crate::projects::check_name(project).ok()?;
    crate::projects::load(state, project)?;
    Some(match rest {
        "\u{0}" => Answer::moved(format!("{project}/")),
        "" => Answer::ok("text/html; charset=utf-8", PAGE),
        "data.json" => {
            let messages = crate::messages::load_in(state);
            let open = crate::questions::open_now(&messages);
            Answer::ok("application/json", data(state, project, &messages, &open, now)?.to_string())
        }
        image => {
            let (id, name) = image.strip_prefix("image/")?.split_once('/')?;
            let file = crate::project_landed::image(state, project, id, name)?;
            Answer::ok(image_kind(name), std::fs::read(file).ok()?)
        }
    })
}

#[cfg(test)]
mod tests;

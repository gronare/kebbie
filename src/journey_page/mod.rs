use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{Value, json};

use crate::journey::{Journal, Step};
use crate::sh::Result;

const PAGE: &str = include_str!("page.html");
pub const PORT: u16 = 7460;
const PORTS_TRIED: u16 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leg {
    Queue,
    Setup,
    Agent,
    Elsewhere,
    You,
    PushWait,
    Ci,
    AfterPush,
}

// After the first push a task that rests is checking its push, not waiting for another task.
fn leg(phase: &str, pushed: bool) -> Option<Leg> {
    Some(match phase {
        "queued" => Leg::Queue,
        "starting" => Leg::Setup,
        "working" => Leg::Agent,
        "idle" | "closing" if pushed => Leg::AfterPush,
        "idle" => Leg::Elsewhere,
        "closing" => Leg::AfterPush,
        "needs-you" => Leg::You,
        "ready" | "staged" | "pushing" => Leg::PushWait,
        "ci-running" | "ci-red" | "on-branch" => Leg::Ci,
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trip {
    pub address: String,
    pub steps: Vec<Step>,
    pub ended: Option<u64>,
}

// One address can carry several tasks over time: a step after an end begins the next one.
pub fn trips(journal: &Journal) -> Vec<Trip> {
    let mut trips: Vec<Trip> = Vec::new();
    let mut steps: Vec<Step> = Vec::new();
    for step in &journal.steps {
        if step.phase == "ended" {
            if !steps.is_empty() {
                trips.push(Trip { address: journal.address.clone(), steps: std::mem::take(&mut steps), ended: Some(step.at) });
            }
        } else {
            steps.push(step.clone());
        }
    }
    if !steps.is_empty() {
        trips.push(Trip { address: journal.address.clone(), steps, ended: None });
    }
    trips
}

pub fn legs(trip: &Trip, now: u64) -> Vec<(Leg, u64, u64)> {
    let end = trip.ended.unwrap_or(now);
    let mut pushed = false;
    let mut legs: Vec<(Leg, u64, u64)> = Vec::new();
    for (index, step) in trip.steps.iter().enumerate() {
        pushed |= step.phase == "ci-running";
        let until = trip.steps.get(index + 1).map_or(end, |next| next.at).min(end);
        let Some(leg) = leg(&step.phase, pushed) else { continue };
        if until <= step.at {
            continue;
        }
        match legs.last_mut() {
            Some(last) if last.0 == leg && last.2 == step.at => last.2 = until,
            _ => legs.push((leg, step.at, until)),
        }
    }
    legs
}

fn why_label(why: &str) -> &str {
    match why {
        "report" => "reported",
        "question" => "a question",
        "verify" => "a check",
        "stopped" => "stopped",
        "failed" => "the push failed",
        "unreported" => "a turn ended unreported",
        "nothing-to-push" => "nothing to push",
        "left-line" => "left the push line",
        "not-staged" => "not staged on main",
        "unseen" => "CI not seen",
        "unreadable" => "CI unreadable",
        "cancelled" => "CI cancelled",
        "blocked" => "blocked too long",
        "done" => "done",
        "dropped" => "dropped",
        other => other,
    }
}

pub(crate) fn phase_label(phase: &str) -> &str {
    match phase {
        "queued" => "queued",
        "starting" => "starting",
        "working" => "working",
        "idle" => "resting",
        "needs-you" => "needs you",
        "ready" => "ready",
        "staged" => "staged on local main",
        "pushing" => "in the push line",
        "ci-running" => "pushed, CI running",
        "ci-red" => "CI red",
        "on-branch" => "on a branch",
        "closing" => "closing",
        "ended" => "ended",
        other => other,
    }
}

fn index(leg: Leg) -> u8 {
    leg as u8
}

fn minutes(at: u64, origin: u64) -> f64 {
    ((at.saturating_sub(origin)) as f64 / 6.0).round() / 10.0
}

fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

pub fn data(state: &Path, now: u64) -> Value {
    let trips: Vec<Trip> = crate::journey::all(state).iter().flat_map(trips).collect();
    let origin = trips.iter().filter_map(|trip| trip.steps.first().map(|step| step.at)).min().unwrap_or(now);
    let tasks: Vec<Value> = trips.iter().map(|trip| {
        let (name, repo) = trip.address.split_once('@').unwrap_or((trip.address.as_str(), ""));
        let first = trip.steps.first().map_or(now, |step| step.at);
        let started = trip.steps.iter().find(|step| step.phase != "queued").map_or(first, |step| step.at);
        let pushed = trip.steps.iter().find(|step| step.phase == "ci-running").map(|step| minutes(step.at, origin));
        let end = trip.ended.unwrap_or(now);
        let title = read_text(&state.join("titles").join(&trip.address)).unwrap_or_default();
        let recipe = crate::recipe::load(state, &trip.address).map(|recipe| recipe.name).unwrap_or_default();
        let segs: Vec<Value> = legs(trip, now).into_iter().map(|(leg, from, until)| json!([index(leg), minutes(from, origin), minutes(until, origin)])).collect();
        let mut events: Vec<Value> = trip.steps.iter().map(|step| json!([minutes(step.at, origin), phase_label(&step.phase), step.why.as_deref().map(why_label).unwrap_or_default(), ""])).collect();
        if let Some(ended) = trip.ended {
            events.push(json!([minutes(ended, origin), phase_label("ended"), "", ""]));
        }
        json!({ "n": name, "t": title, "r": [repo], "rc": recipe, "a": false, "c": minutes(first, origin), "s": minutes(started, origin), "p": pushed, "e": minutes(end, origin), "o": trip.ended.is_none(), "g": segs, "v": events })
    }).collect();
    json!({ "t0": origin, "now": minutes(now, origin), "tasks": tasks })
}

fn token_file(state: &Path) -> PathBuf {
    state.join("journeys-token")
}

// The token keeps the link stable across restarts, so a bookmarked page keeps working.
pub fn token(state: &Path) -> Result<String> {
    if let Some(token) = read_text(&token_file(state)).filter(|token| token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit())) {
        return Ok(token);
    }
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom").and_then(|mut random| random.read_exact(&mut bytes)).map_err(|error| error.to_string())?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    crate::state::write(&token_file(state), &token)?;
    Ok(token)
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: &'static str,
    pub kind: &'static str,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn ok(kind: &'static str, body: impl Into<Vec<u8>>) -> Answer {
        Answer { status: "200 OK", kind, body: body.into() }
    }

    pub fn moved(to: String) -> Answer {
        Answer { status: "301 Moved Permanently", kind: "text/plain; charset=utf-8", body: to.into_bytes() }
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn not_found() -> Answer {
    Answer { status: "404 Not Found", kind: "text/plain; charset=utf-8", body: b"not found\n".to_vec() }
}

pub fn answer(path: &str, token: &str, state: &Path, now: u64) -> Answer {
    let path = path.split('?').next().unwrap_or_default();
    let Some(rest) = path.strip_prefix('/').and_then(|rest| rest.strip_prefix(token)) else { return not_found() };
    match rest {
        "" => Answer::moved(format!("/{token}/")),
        "/" => Answer::ok("text/html; charset=utf-8", PAGE),
        "/data.json" => Answer::ok("application/json", data(state, now).to_string()),
        project => crate::project_page::answer(project, state, now).unwrap_or_else(not_found),
    }
}

fn reply(mut stream: TcpStream, token: &str, state: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let answer = match (parts.next(), parts.next()) {
        (Some("GET"), Some(path)) => answer(path, token, state, crate::messages::now()),
        _ => not_found(),
    };
    let location = if answer.status.starts_with("301") { format!("Location: {}\r\n", answer.text()) } else { String::new() };
    let head = format!("HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{location}Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", answer.status, answer.kind, answer.body.len());
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&answer.body));
}

// The address the user's own machine reaches this one on: the end of their ssh connection here, else the first address the host names, else this machine alone.
pub fn host() -> IpAddr {
    let ssh = std::env::var("SSH_CONNECTION").ok().and_then(|connection| connection.split_whitespace().nth(2).and_then(|ip| ip.parse().ok()));
    let named = || crate::sh::run("hostname", &["-I"], None).ok().and_then(|out| out.split_whitespace().find_map(|ip| ip.parse::<Ipv4Addr>().ok()).map(IpAddr::V4));
    ssh.or_else(named).unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

pub fn bind(host: IpAddr, port: u16) -> Result<(TcpListener, u16)> {
    for port in port..port.saturating_add(PORTS_TRIED) {
        if let Ok(listener) = TcpListener::bind((host, port)) {
            return Ok((listener, port));
        }
    }
    Err(format!("no free port from {port} on {host}"))
}

pub fn link(host: IpAddr, port: u16, token: &str) -> String {
    match host {
        IpAddr::V6(ip) => format!("http://[{ip}]:{port}/{token}/"),
        IpAddr::V4(ip) => format!("http://{ip}:{port}/{token}/"),
    }
}

pub fn serve(listener: TcpListener, token: String, state: PathBuf) {
    for stream in listener.incoming().flatten() {
        let (token, state) = (token.clone(), state.clone());
        std::thread::spawn(move || reply(stream, &token, &state));
    }
}

static SERVED: OnceLock<std::result::Result<String, String>> = OnceLock::new();

// The board serves the page from its own process, once, and hands back the same link on every press.
pub fn serve_in_background(state: &Path) -> Result<String> {
    SERVED.get_or_init(|| {
        let token = token(state)?;
        let host = host();
        let (listener, port) = bind(host, PORT)?;
        let state = state.to_path_buf();
        let token_served = token.clone();
        std::thread::spawn(move || serve(listener, token_served, state));
        Ok(link(host, port, &token))
    }).clone()
}

pub fn cli(host_given: Option<&str>, port_given: Option<&str>) -> Result<String> {
    let state = crate::lead::state_dir()?;
    let host = match host_given {
        Some(given) => given.parse().map_err(|_| format!("kebbie journeys --host takes an IP address, not {given}"))?,
        None => host(),
    };
    let port = match port_given {
        Some(given) => given.parse().map_err(|_| format!("kebbie journeys --port takes a port number, not {given}"))?,
        None => PORT,
    };
    let token = token(&state)?;
    let (listener, port) = bind(host, port)?;
    println!("Task journeys: {}", link(host, port, &token));
    println!("Serving until you stop it (Ctrl-C).");
    serve(listener, token, state);
    Ok(String::new())
}

#[cfg(test)]
mod tests;

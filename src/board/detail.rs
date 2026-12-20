use std::time::{Duration, Instant};

use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph};
use ratatui::Frame;
use ratatui::layout::Size;

use crate::herdr;
use crate::keys::{self, Act};
use crate::messages;
use crate::permit::Permit;
use crate::peers;
use crate::repo::name_of;
use crate::evidence;
use crate::report;
use crate::status::Item;
use crate::tasks;
use super::card::card_lines;
use super::columns::absence;
use super::images::{ImageAt, render_image};
use super::link::{Link, file_link, note_urls};
use super::{App, Mode};
use super::widgets::{BLUE, GREEN, MAUVE, MUTED, PEACH, RED, SUBTEXT, SURFACE, TEAL, TEXT, YELLOW, ago, bold, cut, plural, split_at_width, style, wrap};

#[derive(Default)]
pub(super) struct Detail {
    pub(super) branch: String,
    pub(super) commits: Vec<tasks::Commit>,
    pub(super) changed: Vec<String>,
    pub(super) card: Option<(report::Card, bool)>,
    pub(super) tests: Option<evidence::Shown>,
    pub(super) dev_server: bool,
    pub(super) dev_worker: bool,
    pub(super) server_name: String,
    pub(super) worker_name: String,
    pub(super) runs: Vec<String>,
}

// Claude's last message is the last "● " block on screen, up to its footer lines.
fn last_message(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim_end).collect();
    let bullet = |line: &str| ["● ", "⏺ "].iter().any(|marker| line.trim_start().starts_with(marker));
    let Some(start) = lines.iter().rposition(|line| bullet(line)) else { return String::new() };
    let stop = |line: &str| {
        let line = line.trim_start();
        ["✻", "※", "─", "❯", "⏵", "╭", "╰", "· "].iter().any(|marker| line.starts_with(marker))
    };
    lines[start..].iter().take_while(|line| !stop(line))
        .map(|line| line.trim()).filter(|line| !line.is_empty())
        .collect::<Vec<_>>().join(" ").trim_start_matches("● ").trim_start_matches("⏺ ").to_string()
}

// The end of a long message, where Claude puts its question, cut at a word.
fn tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let rest: String = text.chars().skip(count - max_chars).collect();
    format!("…{}", rest.split_once(' ').map_or(rest.as_str(), |(_, words)| words))
}

// Fallback for a session that has not reported yet: Claude Code's own "※ recap:" under a finished run, free text that can be switched off.
fn recap(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim_end).collect();
    let Some(start) = lines.iter().rposition(|line| line.starts_with("※ recap:")) else { return String::new() };
    let continued = lines[start + 1..].iter().take_while(|line| line.starts_with("  ") && !line.trim().is_empty());
    std::iter::once(&lines[start]).chain(continued).map(|line| line.trim()).collect::<Vec<_>>().join(" ")
        .trim_start_matches("※ recap:").replace("(disable recaps in /config)", "").trim().to_string()
}

impl App {
    pub(super) fn detail(&mut self, item: &Item) -> Option<std::rc::Rc<Detail>> {
        let path = item.path.clone()?;
        // One ask per worktree until it is answered, so git slower than the 4 s under load never stacks asks the one detailer thread works through for minutes.
        let asked = self.pending_details.contains(&path) || self.asked_details.get(&path).is_some_and(|at| at.elapsed() < Duration::from_secs(4));
        if !asked && let Some(requests) = &self.detail_requests && requests.send((path.clone(), item.repo.clone())).is_ok() {
            self.asked_details.insert(path.clone(), Instant::now());
            self.pending_details.insert(path.clone());
        }
        self.details.get(&path).cloned()
    }

    fn agent_screen(&mut self, pane: &str) -> String {
        let read = pane.to_string();
        self.screens.get(pane, Duration::from_secs(4), move || herdr::read_agent(&read).unwrap_or_default()).unwrap_or_default()
    }
}

// A question asked through kebbie shows from the log; a prompt on screen outranks it.
fn asked_question(item: &Item) -> Option<&messages::Message> {
    item.question.as_ref().filter(|_| item.agent.as_ref().is_none_or(|agent| agent.status != "blocked"))
}

fn question_summary(message: &messages::Message, width: usize) -> String {
    let count = message.question.as_ref().map_or(0, |question| question.options.len());
    let plan = message.question.as_ref().is_some_and(|question| question.plan.is_some());
    let inbox = keys::key(Act::Card);
    let suffix = if plan { format!(" · plan to approve · {inbox}") } else { format!(" · {} · {inbox}", plural(count, "option")) };
    let one_line = crate::plan_brief::title(&message.text).split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}{suffix}", cut(&one_line, width.saturating_sub(suffix.chars().count()).max(8)))
}

// The verdict stays in the detail the user opens before a push; only the line under the row leaves findings to the lead.
fn verdict_chip(shown: &crate::review::Shown) -> Option<(String, Color)> {
    if shown.running {
        return Some(("review running".to_string(), BLUE));
    }
    let verdict = shown.verdict.as_ref()?;
    let label = if verdict.ok { "review ok".to_string() } else { format!("review: {}", verdict.summary()) };
    Some(match (shown.stale, verdict.ok) {
        (true, _) => (format!("{label} (stale)"), MUTED),
        (false, true) => (label, GREEN),
        (false, false) => (label, PEACH),
    })
}

// A check under way or a push past it; breaks and an unchecked task are the lead's, which hears them as messages.
fn rules_fact(item: &Item) -> Option<String> {
    use crate::status::RulesShown;
    match item.rules_shown()? {
        rules @ (RulesShown::Checking { .. } | RulesShown::Overridden { .. }) => rules.note(),
        _ => None,
    }
}

pub(super) fn permit_chip(permit: Option<Permit>) -> Option<(String, Color)> {
    match permit? {
        Permit::Task => Some(("kebbie pushes".to_string(), GREEN)),
        Permit::Repo => Some(("kebbie pushes (repo)".to_string(), TEAL)),
    }
}

pub(super) fn follow_chip(item: &Item) -> Option<(String, Color)> {
    item.follows.then(|| ("follows main".to_string(), BLUE))
}

pub(super) fn bypass_chip(item: &Item) -> Option<(String, Color)> {
    item.bypass.then(|| ("bypass permissions: Claude asks for no permission".to_string(), PEACH))
}

const LABEL: usize = 8;

pub(super) fn field(label: &str, value: Vec<Span<'static>>) -> Line<'static> {
    let mut spans = vec![Span::styled(format!("{label:<LABEL$}"), style(MUTED))];
    spans.extend(value);
    Line::from(spans)
}

fn wrapped_field(label: &str, text: &str, color: Color, width: usize, max_lines: usize) -> Vec<Line<'static>> {
    wrap(text, width.saturating_sub(LABEL), max_lines).into_iter().enumerate()
        .map(|(index, part)| field(if index == 0 { label } else { "" }, vec![Span::styled(part, style(color))])).collect()
}

// The check a pushed task waits on the user for: what to check, why only they can, what the task ran and what landed.
pub(super) fn check_lines(item: &Item, width: usize) -> Vec<Line<'static>> {
    let Some(held) = item.check.as_ref().filter(|_| item.group() == crate::status::Group::ToCheck) else { return Vec::new() };
    let mut lines = wrapped_field("check", &held.what, TEXT, width, 3);
    if let Some(why) = &held.why {
        lines.extend(wrapped_field("why you", why, SUBTEXT, width, 3));
    }
    if !held.ran.is_empty() {
        let ran: Vec<String> = held.ran.iter().map(|ran| match ran.exit {
            Some(0) => format!("{} ✓", ran.command),
            Some(code) => format!("{} ✗ {code}", ran.command),
            None => format!("{} · in the background", ran.command),
        }).collect();
        lines.extend(wrapped_field("it ran", &ran.join(" · "), SUBTEXT, width, 3));
    }
    if let Some(landed) = held.landed.as_deref().and_then(|landed| landed.lines().last()) {
        lines.extend(wrapped_field("landed", landed, MUTED, width, 1));
    }
    lines.push(field("answer", vec![Span::styled(keys::key(Act::Card).to_string(), style(MAUVE)), Span::styled(" Verified closes it · Not yet · Something is wrong", style(SUBTEXT))]));
    lines
}

// The page the task named to test, whether or not its dev server runs now.
pub(super) fn test_line(item: &Item, width: usize) -> Vec<Line<'static>> {
    item.test_url.as_deref().map(|url| url_lines("test", Vec::new(), url, width)).unwrap_or_default()
}

// The running dev server's address, whole.
pub(super) fn server_line(item: &Item, configured: bool, name: &str, width: usize) -> Option<Vec<Line<'static>>> {
    if !item.server {
        return configured.then(|| vec![field(name, vec![Span::styled(format!("○ off · {} starts it", keys::key(Act::Server)), style(MUTED))])]);
    }
    let Some(url) = &item.url else { return Some(vec![field(name, vec![Span::styled("● running", style(GREEN))])]) };
    Some(url_lines(name, vec![Span::styled("● running", style(GREEN)), Span::raw("  ")], url, width))
}

const LEAST_URL_ROOM: usize = 10;

// The whole URL as plain text, never cut: what does not fit runs on over the next rows under the value column, so a terminal's own URL detection and copy see every character; link_urls links it.
pub(super) fn url_lines(label: &str, lead: Vec<Span<'static>>, url: &str, width: usize) -> Vec<Line<'static>> {
    note_urls(url);
    let room = width.saturating_sub(LABEL).max(LEAST_URL_ROOM);
    let first = room.saturating_sub(lead.iter().map(Span::width).sum());
    let (mut lines, rest) = if first >= LEAST_URL_ROOM {
        let head = split_at_width(url, first).remove(0);
        let rest = url[head.len()..].to_string();
        let mut spans = lead;
        spans.push(Span::styled(head, style(TEAL)));
        (vec![field(label, spans)], rest)
    } else {
        (vec![field(label, lead)], url.to_string())
    };
    if !rest.is_empty() {
        lines.extend(split_at_width(&rest, room).into_iter().map(|part| field("", vec![Span::styled(part, style(TEAL))])));
    }
    lines
}

fn ci_lines(item: &Item, width: usize) -> Vec<Line<'static>> {
    let Some(ci) = &item.ci else { return Vec::new() };
    let (mark, color) = match ci.state {
        crate::ci::State::Running => ("◐ ", YELLOW),
        crate::ci::State::Cancelled { .. } | crate::ci::State::Unknown { .. } => ("○ ", MUTED),
        crate::ci::State::Failed { .. } => ("● ", PEACH),
    };
    let mut lines = vec![field("ci", vec![Span::styled(mark, style(color)), Span::styled(item.ci_note().unwrap_or_else(|| ci.note()), style(TEXT))])];
    for (title, url) in ci_urls(item).into_iter().take(4) {
        lines.extend(url_lines("", vec![Span::styled(cut(&title, 16), style(MUTED)), Span::raw("  ")], &url, width));
    }
    lines
}

// Each CI run's title and address, or the failed run's when CI named no runs.
fn ci_urls(item: &Item) -> Vec<(String, String)> {
    let Some(ci) = &item.ci else { return Vec::new() };
    let mut urls: Vec<(String, String)> = ci.runs.iter().map(|run| (run.title().to_string(), run.url.clone())).collect();
    if urls.is_empty() && let crate::ci::State::Failed { url, .. } | crate::ci::State::Cancelled { url, .. } = &ci.state {
        urls.push(("run".to_string(), url.clone()));
    }
    urls.into_iter().filter(|(_, url)| !url.is_empty()).collect()
}

// The task's latest recorded test run: green on the code as it is, yellow on older code, red when it failed.
pub(super) fn tests_line(tests: &evidence::Shown, width: usize) -> Line<'static> {
    field("tests", tests_spans(tests, width.saturating_sub(LABEL + 2)))
}

pub(super) fn tests_spans(tests: &evidence::Shown, width: usize) -> Vec<Span<'static>> {
    let color = match tests.mark {
        evidence::Mark::Covered => GREEN,
        evidence::Mark::Stale => YELLOW,
        evidence::Mark::Failed => RED,
        evidence::Mark::Unknown => PEACH,
    };
    vec![Span::styled(format!("{} ", tests.symbol()), style(color)), Span::styled(cut(&tests.text, width), style(color))]
}

// What the task has started and still runs, so a server or daemon it left is seen before it holds a port the next task needs.
pub(super) fn runs_lines(detail: &Detail, width: usize) -> Vec<Line<'static>> {
    if detail.runs.is_empty() {
        return Vec::new();
    }
    wrapped_field("runs", &detail.runs.join(", "), SUBTEXT, width, 3)
}

fn worker_line(item: &Item, configured: bool, name: &str) -> Option<Line<'static>> {
    if item.worker {
        Some(field(name, vec![Span::styled("● running", style(GREEN))]))
    } else {
        configured.then(|| field(name, vec![Span::styled(format!("○ off · {} starts it", keys::key(Act::Worker)), style(MUTED))]))
    }
}

fn review_text(item: &Item) -> (String, Color) {
    if let Some(chip) = item.verdict.as_ref().and_then(verdict_chip) {
        return chip;
    }
    match item.review {
        Some((read, total)) => (format!("{read}/{total} read in the split"), if read == total { GREEN } else { SUBTEXT }),
        None => ("not sent".to_string(), MUTED),
    }
}

pub(super) fn changed_text(changed: &[String], width: usize) -> String {
    let mut shown: Vec<&str> = Vec::new();
    for name in changed {
        let used: usize = shown.iter().map(|name| name.chars().count() + 2).sum();
        if used + name.chars().count() + 4 > width && !shown.is_empty() {
            break;
        }
        shown.push(name);
    }
    let rest = changed.len() - shown.len();
    let more = if rest > 0 { format!(" +{rest}") } else { String::new() };
    format!("{}{more}", shown.join(", "))
}

fn report_text(app: &mut App, item: &Item, width: usize) -> Option<(String, String, Color)> {
    let agent = item.agent.as_ref()?;
    let screen = app.agent_screen(&agent.pane);
    let question = |text: String| tail(&text, width.saturating_sub(LABEL) * 4);
    let found = match &item.report {
        _ if agent.status == "blocked" => ("asks".to_string(), question(last_message(&screen)), PEACH),
        Some(report) if report.report.as_ref().is_some_and(|report| report.state == "needs-you") && !last_message(&screen).is_empty() => {
            ("asks".to_string(), question(last_message(&screen)), PEACH)
        }
        Some(report) => {
            let state = report.report.as_ref().map(|report| report.state.replace('-', " ")).unwrap_or_default();
            ("report".to_string(), format!("{state} · {} · {}", ago(report.at), report.text), TEXT)
        }
        None => match recap(&screen) {
            recap if !recap.is_empty() => ("recap".to_string(), recap, SUBTEXT),
            _ => ("said".to_string(), last_message(&screen), SUBTEXT),
        },
    };
    (!found.1.is_empty()).then_some(found)
}

fn state_spans(app: &App, item: &Item) -> Vec<Span<'static>> {
    let mut facts: Vec<(String, Color)> = Vec::new();
    facts.extend(absence(item).map(|absent| (absent.to_string(), YELLOW)));
    facts.extend(item.push_note().map(|note| (note, MUTED)));
    if let Some(git) = &item.git && git.behind > 0 {
        facts.push((format!("{} behind {}", git.behind, git.upstream.trim_start_matches("origin/")), MUTED));
    }
    if let Some(git) = &item.git && git.uncommitted > 0 {
        facts.push((format!("{}, not ready to push", plural(git.uncommitted, "uncommitted file")), YELLOW));
    }
    let halves: Vec<String> = app.tasks.iter().filter(|other| other.name == item.name && other.place != item.place).map(|other| other.place.clone()).collect();
    if !halves.is_empty() {
        facts.push((format!("same task in {}", halves.join(", ")), TEAL));
    }
    facts.extend(rules_fact(item).map(|note| (note, MUTED)));
    facts.extend(permit_chip(item.permit));
    facts.extend(follow_chip(item));
    facts.extend(bypass_chip(item));
    let mut spans = Vec::new();
    for (index, (text, color)) in facts.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", style(MUTED)));
        }
        spans.push(Span::styled(text, style(color)));
    }
    spans
}

// Addresses the card, the last report and the questions the task asked since it started name, such as a mock, a preview or a pull request, once each.
pub(super) fn named_urls(item: &Item, card: Option<&report::Card>) -> Vec<String> {
    let report = item.report.as_ref().map(|message| [message.text.as_str(), message.report.as_ref().map_or("", |report| report.next.as_str())].join(" ")).unwrap_or_default();
    let text = [card.map_or("", |card| card.text.as_str()), report.as_str(), item.asked.as_str()].join(" ");
    let mut urls: Vec<String> = Vec::new();
    for word in text.split(|character: char| character.is_whitespace() || "()<>[]\"'`".contains(character)) {
        let url = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if (url.starts_with("https://") || url.starts_with("http://")) && url.len() > 8 && !urls.iter().any(|seen| seen == url) && item.url.as_deref() != Some(url) && item.test_url.as_deref() != Some(url) {
            urls.push(url.to_string());
        }
    }
    urls
}

// The row already says what the task wants and how far it got; unfolded it adds only where it lives, its links and its note.
pub(super) fn unfolded_lines(app: &mut App, item: &Item, width: usize) -> Vec<Line<'static>> {
    let detail = app.detail(item).unwrap_or_default();
    let mut lines = check_lines(item, width);
    let branch = if detail.branch.is_empty() { item.name.clone() } else { detail.branch.clone() };
    let place = item.path.as_deref().map(|path| format!(" · {}", name_of(path))).unwrap_or_default();
    let made = item.queued.as_ref().map_or(String::new(), |queued| format!(", made from {} when it starts", queued.base));
    lines.push(field("branch", vec![Span::styled(format!("{branch}{place}{made}"), style(SUBTEXT))]));
    lines.extend(server_line(item, detail.dev_server, &detail.server_name, width).unwrap_or_default());
    lines.extend(test_line(item, width));
    lines.extend(worker_line(item, detail.dev_worker, &detail.worker_name));
    lines.extend(runs_lines(&detail, width));
    lines.extend(ci_lines(item, width));
    for url in named_urls(item, detail.card.as_ref().map(|(card, _)| card)).into_iter().take(4) {
        lines.extend(url_lines("link", Vec::new(), &url, width));
    }
    if let Some(note) = note_of(app, item) {
        lines.push(field("note", vec![Span::styled(format!("vault: {note}"), style(TEAL))]));
    }
    lines
}

// Every address the task's row links, all of them and in full, by what each is; the note opens in Obsidian.
pub(super) fn task_links(app: &App, item: &Item) -> Vec<(String, String)> {
    let card = item.path.as_ref().and_then(|path| app.details.get(path)).and_then(|detail| detail.card.as_ref().map(|(card, _)| card));
    task_urls(item, card, note_of(app, item).as_deref())
}

// The board's task links from what the task holds, its card and its note, so the phone gets the same set.
pub(crate) fn task_urls(item: &Item, card: Option<&report::Card>, note: Option<&str>) -> Vec<(String, String)> {
    let mut links: Vec<(String, String)> = item.test_url.iter().map(|url| (crate::test_url::LABEL.to_string(), url.clone())).collect();
    if item.server && let Some(url) = &item.url {
        links.push(("Open the dev server".to_string(), url.clone()));
    }
    let runs = ci_urls(item);
    let single = runs.len() == 1;
    links.extend(runs.into_iter().map(|(title, url)| (if single { "Open the CI run".to_string() } else { format!("Open the CI run {}", cut(&title, 24)) }, url)));
    links.extend(named_urls(item, card).into_iter().map(|url| (link_label(&url), url)));
    links.extend(note.map(|note| ("Open in Obsidian".to_string(), obsidian_url(note))));
    let mut seen: Vec<String> = Vec::new();
    for (label, _) in &mut links {
        let count = seen.iter().filter(|other| *other == label).count();
        seen.push(label.clone());
        if count > 0 {
            *label = format!("{label} {}", count + 1);
        }
    }
    links
}

pub(crate) fn link_label(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let named = if rest.contains("/actions/runs/") {
        "the CI run"
    } else if host.ends_with("github.com") && rest.contains("/pull/") {
        "the pull request"
    } else if rest.contains("/artifact/") || rest.to_lowercase().contains("mock") {
        "the mock"
    } else if host.starts_with("localhost") || host.starts_with("127.0.0.1") {
        "the dev server"
    } else {
        return format!("Open {}", cut(host, 30));
    };
    format!("Open {named}")
}

pub(super) fn obsidian_url(note: &str) -> String {
    let mut url = String::from("obsidian://open?file=");
    for byte in note.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => url.push(byte as char),
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

pub(super) fn panel_lines(app: &mut App, item: &Item, width: usize) -> (Vec<Line<'static>>, Vec<Link>, Vec<ImageAt>) {
    let detail = app.detail(item).unwrap_or_default();
    let mut lines = Vec::new();
    let mut links = Vec::new();
    let mut images = Vec::new();
    let mut head = vec![Span::styled(item.titled(), bold(MAUVE))];
    let mut where_ = Vec::new();
    if let Some(path) = &item.path {
        where_.push(name_of(path));
    }
    if !detail.branch.is_empty() && (detail.branch != item.name || item.title.is_some()) {
        where_.push(detail.branch.clone());
    }
    if let Some(git) = &item.git {
        where_.push(format!("{} ahead · {} behind", git.ahead, git.behind));
    }
    if !where_.is_empty() {
        head.push(Span::styled(format!(" · {}", where_.join(" · ")), style(MUTED)));
    }
    lines.push(Line::from(head));
    let state = state_spans(app, item);
    if !state.is_empty() {
        lines.push(Line::from(state));
    }
    lines.push(Line::default());
    if let Some(note) = item.queued_note() {
        lines.extend(wrapped_field("waits", &note, if item.waiting().is_some() { TEXT } else { PEACH }, width, 6));
        let (now, drop) = (item.start_now_means().unwrap_or_default(), item.drop_means().unwrap_or_default());
        lines.extend(wrapped_field("options", &format!("{} starts it now: {now}. {} drops the wait: {drop}.", keys::key(Act::Go), keys::key(Act::Drop)), MUTED, width, 6));
    } else if let Some(asked) = asked_question(item) {
        lines.push(field("asks", vec![Span::styled(question_summary(asked, width.saturating_sub(LABEL)), style(PEACH))]));
    } else if let Some((label, text, color)) = report_text(app, item, width) {
        lines.extend(wrapped_field(&label, &text, color, width, 6));
    } else if item.agent.is_none() {
        lines.push(field("claude", vec![Span::styled(format!("not running in its Space · {} restarts it", keys::key(Act::Go)), style(MUTED))]));
    }
    lines.extend(server_line(item, detail.dev_server, &detail.server_name, width).unwrap_or_default());
    lines.extend(test_line(item, width));
    lines.extend(worker_line(item, detail.dev_worker, &detail.worker_name));
    lines.extend(runs_lines(&detail, width));
    lines.extend(ci_lines(item, width));
    if item.git.as_ref().is_some_and(|git| git.ahead > 0) || item.verdict.is_some() || item.review.is_some() {
        let (text, color) = review_text(item);
        lines.push(field("review", vec![Span::styled(text, style(color))]));
    }
    if let Some((text, color)) = super::send_review::second_part(item) {
        lines.extend(wrapped_field("second", &text, color, width, 2));
    }
    if let Some(tests) = &detail.tests {
        lines.push(tests_line(tests, width));
    }
    if !detail.changed.is_empty() {
        lines.push(field("changed", vec![Span::styled(changed_text(&detail.changed, width.saturating_sub(LABEL)), style(TEXT))]));
    } else if let Some(git) = &item.git && git.changed > 0 {
        lines.push(field("changed", vec![Span::styled(plural(git.changed, "file"), style(TEXT))]));
    }
    if let Some(note) = note_of(app, item) {
        lines.push(field("note", vec![Span::styled(format!("vault: {note}"), style(TEAL))]));
    }
    if !detail.commits.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled("commits", style(MUTED))));
        for commit in detail.commits.iter().rev().take(8) {
            let subject = commit.message.lines().next().unwrap_or_default();
            lines.push(Line::from(vec![
                Span::raw("  "), Span::styled(commit.sha.chars().take(7).collect::<String>(), style(MUTED)), Span::raw(" "),
                Span::styled(cut(subject, width.saturating_sub(10)), style(TEXT)),
            ]));
        }
        if detail.commits.len() > 8 {
            lines.push(Line::from(Span::styled(format!("  … {} more", detail.commits.len() - 8), style(MUTED))));
        }
    }
    if let Some((card, current)) = &detail.card {
        lines.push(Line::default());
        let base = item.path.clone().unwrap_or_default();
        for line in card_lines(card, *current, width) {
            let path = card_image(&line).map(|path| base.join(path));
            let area = Size::new(width as u16, 14);
            if let (Some(file), Some(shown)) = (&path, card_image(&line)) {
                links.extend(file_link(&shown, file));
            }
            match path.as_ref().and_then(|path| app.image_size(path, area).map(|size| (path.clone(), size.height))) {
                Some((path, rows)) => {
                    lines.push(line);
                    images.push(ImageAt { line: lines.len(), path, rows, area });
                    lines.extend((0..rows).map(|_| Line::default()));
                }
                None => lines.push(line),
            }
        }
    }
    lines.push(Line::default());
    let mut foot = vec![Span::styled("⏎", style(MAUVE)), Span::styled(" options", style(MUTED))];
    if let Some(opens) = app.s_opens(item) {
        foot.extend([Span::styled(" · ", style(MUTED)), Span::styled(keys::key(Act::Card).to_string(), style(MAUVE)), Span::styled(format!(" {opens}"), style(MUTED))]);
    }
    lines.push(Line::from(foot));
    (lines, links, images)
}

// An image line of the card, as card_lines draws it: the marker, the path, then its alt text.
fn card_image(line: &Line) -> Option<String> {
    let first = line.spans.first()?;
    (first.content == "▣ ").then(|| line.spans.get(1).map(|span| span.content.to_string())).flatten()
}

pub(super) fn note_of(app: &App, item: &Item) -> Option<String> {
    let address = peers::address(&item.name, &item.place);
    app.ongoing.iter().find(|note| note.task.as_deref() == Some(address.as_str()) || note.also.contains(&address)).map(|note| note.key.clone())
}

pub(super) fn draw_panel(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::new().borders(Borders::LEFT | Borders::RIGHT).border_style(style(SURFACE)).padding(Padding::horizontal(2));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(item) = app.selected_task() else {
        frame.render_widget(Paragraph::new(Span::styled("No task selected.", style(MUTED))), inner);
        return;
    };
    let (lines, links, images) = panel_lines(app, &item, inner.width as usize);
    frame.render_widget(Paragraph::new(lines), inner);
    app.links.extend(links);
    let resting = matches!(app.mode, Mode::Normal);
    for image in images.into_iter().filter(|_| resting) {
        let top = inner.y + image.line as u16;
        if image.line as u16 + image.rows > inner.height {
            continue;
        }
        if let Some(Some(protocol)) = app.images.get(&(image.path, image.area.width, image.area.height)) {
            let size = protocol.size();
            render_image(frame, protocol, Rect::new(inner.x, top, size.width.min(inner.width), size.height));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{Duration, Instant};

    use ratatui::crossterm::event::KeyCode;
    use ratatui::style::Color;
    use ratatui::text::Line;
    use ratatui_image::picker::Picker;

    use super::*;
    use crate::board::test_support::*;
    use crate::messages;
    use crate::evidence;
    use crate::report;
    use crate::tasks;
    use crate::board::columns::{group_color, row_facts};
    use crate::board::images::{Graphics, spawn_decoder};
    use crate::board::push::push_lines;
    use crate::board::widgets::{BLUE, GREEN, MUTED, PEACH, RED, YELLOW};

    #[test]
    fn a_worktree_whose_detail_is_still_being_read_is_not_asked_again_however_often_the_board_draws() {
        let item = served("refunds");
        let mut app = test_app(vec![item.clone()]);
        let (requests, asked) = std::sync::mpsc::channel();
        app.detail_requests = Some(requests);
        app.detail(&item);
        app.asked_details.insert(PathBuf::from("/work/wt2.web"), Instant::now() - Duration::from_secs(60));
        for _ in 0..20 {
            app.detail(&item);
        }
        assert_eq!(asked.try_iter().count(), 1, "git slower than 4 s under load queued one read, not one per draw");
        app.pending_details.remove(Path::new("/work/wt2.web"));
        app.detail(&item);
        assert_eq!(asked.try_iter().count(), 1, "once answered and older than 4 s it is read again");
    }

    #[test]
    fn the_page_a_task_named_to_test_is_its_first_link_and_a_line_of_its_own() {
        let mut item = served("refunds");
        assert_eq!(task_urls(&item, None, None).first().map(|(label, _)| label.as_str()), Some("Open the dev server"), "without a page named, the row links the dev server's root only");
        item.test_url = Some("https://wt2.web.test/orders/12/refund".to_string());
        item.report.as_mut().unwrap().text = "done, try https://wt2.web.test/orders/12/refund".to_string();
        assert_eq!(task_urls(&item, None, None)[..2], [
            ("Open the page to test".to_string(), "https://wt2.web.test/orders/12/refund".to_string()),
            ("Open the dev server".to_string(), "https://wt2.web.test".to_string()),
        ], "the page to test leads, once, and the root stays");
        assert_eq!(test_line(&item, 60).iter().map(Line::to_string).collect::<Vec<_>>(), ["test    https://wt2.web.test/orders/12/refund"]);
        item.server = false;
        assert_eq!(task_urls(&item, None, None)[0].1, "https://wt2.web.test/orders/12/refund", "the page stays linked while the server is off");
    }

    #[test]
    fn a_link_the_task_asked_the_user_about_stays_among_its_links_after_the_answer() {
        let mut item = served("search-filters");
        assert!(!named_urls(&item, None).iter().any(|url| url.contains("artifact")));
        item.asked = "Approve this mockup of the filters.\n\nMockup: https://claude.ai/artifact/abc123".to_string();
        assert_eq!(named_urls(&item, None), ["https://claude.ai/artifact/abc123"]);
        assert!(task_urls(&item, None, None).contains(&("Open the mock".to_string(), "https://claude.ai/artifact/abc123".to_string())), "the row's links, and the phone's");
    }

    #[test]
    fn an_unfolded_row_adds_only_where_the_task_lives_its_links_and_what_s_gives() {
        let mut app = carded(true);
        let card = &mut std::rc::Rc::get_mut(app.details.get_mut(Path::new("/work/wt2.web")).unwrap()).unwrap().card.as_mut().unwrap().0;
        card.text.push_str("\nThe mock: https://claude.ai/artifact/abc123, and the server https://wt2.web.test.");
        app.tasks[0].report.as_mut().unwrap().text = "mock at https://claude.ai/artifact/abc123 ready".to_string();
        let (rows, _) = render(&mut app, 84, 50);
        let screen = rows.join("\n");
        let lines: Vec<&str> = screen.lines().map(untied).filter(|line| !line.is_empty()).collect();
        let row = lines.iter().position(|line| line.contains("search-filters")).unwrap_or_else(|| panic!("{screen}"));
        let worker = format!("worker  ○ off · {} starts it", keys::key(Act::Worker));
        assert_eq!(lines[row + 1..row + 5], ["branch  search-filters · wt2.web", "server  ● running  https://wt2.web.test", worker.as_str(), "link    https://claude.ai/artifact/abc123"], "{screen}");
        assert!(lines[row + 5].starts_with("⏎ options · s the card · 2 images"), "{screen}");
        assert_eq!(screen.matches("search-filters").count(), 2, "the name once on the row, once as the branch: {screen}");
        for gone in ["Filters show on the search page", "report", "review", "changed", "plan written"] {
            assert!(!screen.contains(gone), "{gone} belongs on the card, not the row: {screen}");
        }
        std::rc::Rc::get_mut(app.details.get_mut(Path::new("/work/wt2.web")).unwrap()).unwrap().card.as_mut().unwrap().1 = false;
        let (rows, _) = render(&mut app, 84, 50);
        assert!(rows.join("\n").contains("s the card · 2 images · code changed since"), "{}", rows.join("\n"));
        let mut bare = test_app(vec![served("search-filters")]);
        with_detail(&mut bare);
        let (rows, _) = render(&mut bare, 84, 50);
        assert!(!rows.join("\n").contains(" s "), "no card, nothing for s: {}", rows.join("\n"));
        bare.handle_normal(key(KeyCode::Char('s')));
        assert!(bare.toast.as_ref().is_some_and(|toast| toast.notice.headline == "No sign-off card yet"));
    }

    #[test]
    fn the_panel_names_a_second_opinion_reading_and_what_it_found_once_done_under_the_review_line() {
        let panel = |item: &Item| {
            let mut app = test_app(vec![item.clone()]);
            let (lines, _, _) = panel_lines(&mut app, item, 46);
            lines.iter().map(|line| line.spans.iter().map(|span| span.content.to_string()).collect::<String>()).collect::<Vec<_>>()
        };
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        let second = |points, running, stale| Some(crate::review::SecondShown { by: "codex-review".to_string(), points, running, stale, file: PathBuf::new() });
        for (points, running, stale, said) in [(None, true, false, "second  codex-review reading…"), (Some(0), false, false, "second  codex-review: no points"), (Some(2), false, false, "second  codex-review: 2 points"), (Some(1), false, true, "second  codex-review: 1 point (stale)")] {
            item.second = second(points, running, stale);
            for verdict in [None, Some(crate::status::tests::in_review(false, 3, true, false))] {
                item.verdict = verdict;
                let lines = panel(&item);
                let at = lines.iter().position(|line| line == said).unwrap_or_else(|| panic!("{said} whole on its own line, in a panel 46 wide: {lines:#?}"));
                assert!(at > 0 && lines[at - 1].starts_with("review  "), "right under the review line: {lines:#?}");
            }
        }
        item.second = None;
        assert!(!panel(&item).iter().any(|line| line.starts_with("second")), "{:#?}", panel(&item));
    }

    #[test]
    fn the_panel_names_the_rules_check() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.git.as_mut().unwrap().approved = false;
        item.rules = Some(crate::rules_check::Shown::Checking);
        let app = test_app(vec![item.clone()]);
        let shown: String = state_spans(&app, &item).iter().map(|span| span.content.to_string()).collect();
        assert!(shown.contains("checking project rules"), "{shown}");
        item.rules = Some(crate::rules_check::Shown::Broken(2, Vec::new()));
        let shown: String = state_spans(&app, &item).iter().map(|span| span.content.to_string()).collect();
        assert!(!shown.contains("breaks") && !shown.contains("rules"), "breaks are the lead's, which hears them: {shown}");
        item.rules = None;
        let shown: String = state_spans(&app, &item).iter().map(|span| span.content.to_string()).collect();
        assert!(!shown.contains("rules"), "an unchecked task says nothing of the rules: {shown}");
        item.rules = Some(crate::rules_check::Shown::Broken(1, Vec::new()));
        item.git.as_mut().unwrap().approved = true;
        item.git.as_mut().unwrap().approved_by = Some(crate::tasks::ApprovedBy::Lead);
        let shown: String = state_spans(&app, &item).iter().map(|span| span.content.to_string()).collect();
        assert!(shown.contains("pushed past the rules check by the lead"), "{shown}");
    }

    #[test]
    fn a_needs_you_row_shows_its_title_and_what_it_wants_on_one_line_with_no_you_prefix() {
        let mut item = served("rows-say-what");
        item.title = Some("Board task rows".to_string());
        let report = item.report.as_mut().unwrap().report.as_mut().unwrap();
        report.state = "needs-you".to_string();
        report.next = "approve the mock of the task rows for Needs you, Working and Ready to push before anything is built".to_string();
        crate::status::tests::rederive(&mut item);
        let mut ready = served("search-filters");
        ready.report.as_mut().unwrap().report.as_mut().unwrap().next = "review the 2 commits and the card, then push and close".to_string();
        let mut app = test_app(vec![item, ready]);
        app.work_selected = 1;
        let rows = render(&mut app, 84, 40).0;
        let screen = rows.join("\n");
        assert!(screen.contains("○ Board task rows") && !screen.contains("○ rows-say-what"), "the title, not the branch: {screen}");
        assert!(!screen.contains("you:"), "{screen}");
        let wanted: Vec<String> = rows.iter().skip_while(|row| !row.contains("Board task rows")).skip(1).take_while(|row| !row.contains("READY TO PUSH")).map(|row| untied(row).trim().to_string()).filter(|row| !row.is_empty()).collect();
        assert_eq!(wanted.len(), 1, "what it wants is one line: {screen}");
        assert!(wanted[0].starts_with("approve the mock of the task rows") && wanted[0].ends_with('…'), "{screen}");
        assert!(!screen.contains("review the 2 commits"), "the lead approved it, so Ready to push asks nothing: {screen}");
    }

    #[test]
    fn the_task_row_the_panel_and_the_push_dialog_show_the_latest_test_run() {
        let covered = evidence::Shown { mark: evidence::Mark::Covered, text: "cargo test · 493 passed · at a1b2c3d".to_string() };
        let mut app = test_app(vec![served("search-filters")]);
        with_detail(&mut app);
        let (rows, _) = render(&mut app, 84, 50);
        assert!(!rows.join("\n").contains("tests "), "no run recorded, no tests line");
        std::rc::Rc::get_mut(app.details.get_mut(Path::new("/work/wt2.web")).unwrap()).unwrap().tests = Some(covered.clone());
        let (rows, _) = render(&mut app, 84, 50);
        assert!(!rows.join("\n").contains("tests "), "the unfolded row leaves the run to the panel and the card");
        let (rows, buffer) = render(&mut app, 170, 50);
        let at = rows.iter().position(|row| row.contains("tests   ✓ cargo test · 493 passed · at a1b2c3d")).unwrap_or_else(|| panic!("{}", rows.join("\n")));
        let column = rows[at].chars().position(|char| char == '✓').unwrap() as u16;
        assert_eq!(buffer[(column, at as u16)].fg, GREEN, "a pass on the code as it is is green");
        let commits = vec![tasks::Commit { sha: "1111111aaaa".to_string(), message: "Add refunds".to_string() }];
        let stale = evidence::Shown { mark: evidence::Mark::Stale, text: "cargo test · 493 passed · at a1b2c3d, code changed since".to_string() };
        let (lines, first) = push_lines(None, Some(&stale), &commits, &Default::default(), 0, 88);
        assert!(lines[0].to_string().starts_with("TESTS ─"));
        assert_eq!(lines[1].to_string(), "  ○ cargo test · 493 passed · at a1b2c3d, code changed since");
        assert_eq!(lines[1].spans[2].style.fg, Some(YELLOW));
        assert_eq!(first.commits[0], 4, "the tests section sits above the commits");
        let failed = evidence::Shown { mark: evidence::Mark::Failed, text: "cargo test failed · 2 failed · at a1b2c3d".to_string() };
        let (lines, _) = push_lines(None, Some(&failed), &commits, &Default::default(), 0, 88);
        assert_eq!(lines[1].spans[2].style.fg, Some(RED));
        let unknown = evidence::Shown { mark: evidence::Mark::Unknown, text: "cargo test result unknown, piped · at a1b2c3d".to_string() };
        let (lines, _) = push_lines(None, Some(&unknown), &commits, &Default::default(), 0, 88);
        assert_eq!(lines[1].to_string(), "  ? cargo test result unknown, piped · at a1b2c3d");
        assert_eq!(lines[1].spans[2].style.fg, Some(PEACH), "neither the green of a pass nor the red of a fail");
    }

    #[test]
    fn a_push_under_way_shows_under_ready_to_push_and_in_its_panel_with_who_asked() {
        let mut item = served("search-filters");
        item.agent.as_mut().unwrap().status = "working".to_string();
        let mut app = test_app(vec![item]);
        with_detail(&mut app);
        let (rows, _) = render(&mut app, 170, 40);
        assert!(!rows.join("\n").contains("pushing for"), "no intent, nothing waits: {}", rows.join("\n"));
        for (by, word) in [(tasks::PushBy::User, "you"), (tasks::PushBy::Lead, "the lead")] {
            app.tasks[0].push_waits = Some(tasks::PendingPush { by, work: tasks::PushWork::Tests, at: 0, ahead: 0, after: None, red: None });
            let shown = format!("pushing for {word} · its Claude runs the tests");
            let (rows, buffer) = render(&mut app, 170, 40);
            let at: Vec<usize> = rows.iter().enumerate().filter(|(_, row)| row.contains(&shown)).map(|(at, _)| at).collect();
            assert_eq!(at.len(), 1, "the panel: {}", rows.join("\n"));
            let row = rows.iter().position(|row| row.contains(&format!("▌◐ search-filters  pushing for {word}"))).unwrap_or_else(|| panic!("the row, in the Work column: {}", rows.join("\n")));
            assert!(rows[..row].iter().any(|above| above.contains("READY TO PUSH")), "under Ready to push while it runs: {}", rows.join("\n"));
            let panel = rows[at[0]].split('│').nth(1).unwrap();
            assert_eq!(panel.trim(), shown, "the panel's state line: {}", rows.join("\n"));
            let column = rows[at[0]].find(&shown).map(|byte| rows[at[0]][..byte].chars().count()).unwrap() as u16;
            assert_eq!(buffer[(column, at[0] as u16)].fg, MUTED, "muted in the panel");
        }
    }

    #[test]
    fn a_watched_task_shows_its_ci_state_and_links_each_run() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 0);
        assert!(ci_lines(&item, 60).is_empty());
        let run = crate::ci::Run { id: 42, name: "CI".to_string(), workflow: "CI".to_string(), status: "in_progress".to_string(), conclusion: String::new(), url: "https://github.com/acme/web/actions/runs/42".to_string() };
        item.ci = Some(crate::ci::Watch {
            address: "billing@web".to_string(), repo: PathBuf::new(), slug: "acme/web".to_string(), sha: "abcdef0".to_string(),
            started_at: 0, checked_at: None, close: true, runs: vec![run], state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        });
        crate::status::tests::rederive(&mut item);
        let lines = ci_lines(&item, 80);
        assert_eq!(lines.iter().map(Line::to_string).collect::<Vec<_>>(), ["ci      ◐ CI running: CI", "        CI  https://github.com/acme/web/actions/runs/42"]);
        let lines = ci_lines(&item, 40);
        assert_eq!(lines.iter().map(Line::to_string).collect::<Vec<_>>(), ["ci      ◐ CI running: CI", "        CI  https://github.com/acme/web/", "        actions/runs/42"], "never cut: the rest runs on under the value column, nothing inserted in it");
        assert_eq!(row_facts(&item, None), "CI running: CI");
        assert_eq!(group_color(item.group()), YELLOW);
    }

    #[test]
    fn a_waiting_row_names_what_it_waits_for_and_a_row_waited_for_what_it_blocks() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.waits_on = Some(crate::tasks::WaitsOn { after: vec![("rounding@api".to_string(), "ready to push".to_string())], names: vec!["Rounding field in api".to_string()], line: "Waits.".to_string() });
        assert_eq!(row_facts(&item, None), "2 commits · waits for Rounding field in api");
        item.waits_on = None;
        item.blocks = vec!["Bill in cents".to_string(), "Search".to_string()];
        assert_eq!(row_facts(&item, None), "2 commits · blocks Bill in cents and Search");
    }

    #[test]
    fn a_task_started_with_a_profile_other_than_task_shows_it_beside_its_name_on_its_row_and_in_its_panel() {
        let mut app = test_app(vec![served("search-filters")]);
        with_detail(&mut app);
        let (rows, _) = render(&mut app, 170, 50);
        assert!(!rows.join("\n").contains("· task"), "the built-in task is not named: {}", rows.join("\n"));
        app.tasks[0].profile = Some("designer".to_string());
        let (rows, _) = render(&mut app, 170, 50);
        assert!(rows.iter().filter(|row| row.contains("search-filters · designer")).count() >= 2, "on its row and at the head of its panel: {}", rows.join("\n"));
        let mut item = crate::status::tests::task(Some("idle"), None, 0);
        assert_eq!((item.titled(), item.to_json()["profile"].as_str()), ("billing".to_string(), Some("task")));
        item.profile = Some("designer".to_string());
        assert_eq!((item.titled(), item.to_json()["profile"].as_str()), ("billing · designer".to_string(), Some("designer")), "kebbie status --json names it too");
    }

    #[test]
    fn a_task_whose_claude_bypasses_permissions_is_marked_on_its_row_and_named_in_its_panel() {
        let mut app = test_app(vec![served("search-filters")]);
        with_detail(&mut app);
        let (rows, _) = render(&mut app, 170, 50);
        assert!(!rows.join("\n").contains("bypass"), "{}", rows.join("\n"));
        app.tasks[0].bypass = true;
        let (rows, buffer) = render(&mut app, 170, 50);
        assert!(rows.iter().any(|row| row.contains("search-filters") && row.contains("2 commits · bypass")), "{}", rows.join("\n"));
        let at = rows.iter().position(|row| row.contains("bypass permissions: Claude asks for no permission")).unwrap_or_else(|| panic!("{}", rows.join("\n")));
        let column = rows[at].find("bypass permissions").map(|byte| rows[at][..byte].chars().count()).unwrap() as u16;
        assert_eq!(buffer[(column, at as u16)].fg, PEACH);
        let mut fresh = crate::status::tests::task(Some("idle"), None, 0);
        fresh.bypass = true;
        assert_eq!(row_facts(&fresh, None), "nothing yet · bypass");
    }

    #[test]
    fn the_open_task_lists_what_it_runs_by_program_pid_and_port() {
        let mut app = test_app(vec![served("search-filters")]);
        with_detail(&mut app);
        let (rows, _) = render(&mut app, 170, 50);
        assert!(!rows.iter().any(|row| row.contains("runs ")), "nothing running, no line: {}", rows.join("\n"));
        let path = PathBuf::from("/work/wt2.web");
        let runs = vec!["puma (pid 4121, :3002)".to_string(), "spring (pid 4130)".to_string()];
        app.details.insert(path, std::rc::Rc::new(Detail { branch: "search-filters".to_string(), runs, ..Detail::default() }));
        let (rows, _) = render(&mut app, 170, 50);
        assert!(rows.iter().any(|row| row.contains("runs    puma (pid 4121, :3002), spring (pid 4130)")), "{}", rows.join("\n"));
    }

    #[test]
    fn the_server_line_shows_the_whole_address_only_while_the_dev_server_runs() {
        let mut item = crate::status::tests::task(Some("idle"), None, 0);
        item.url = Some("https://wt1.app.dev".to_string());
        let text = |lines: Vec<Line>| lines.iter().map(Line::to_string).collect::<Vec<_>>();
        assert_eq!(text(server_line(&item, true, "server", 60).unwrap()), ["server  ○ off · w starts it"], "an address from config is not a running server");
        assert!(server_line(&item, false, "server", 60).is_none(), "no dev_server, no line");
        assert_eq!(text(server_line(&item, true, "web", 60).unwrap()), ["web     ○ off · w starts it"], "the label is worktree.server_name");
        item.server = true;
        assert_eq!(text(server_line(&item, true, "server", 60).unwrap()), ["server  ● running  https://wt1.app.dev"]);
        item.url = None;
        assert_eq!(text(server_line(&item, true, "server", 60).unwrap()), ["server  ● running"], "dev_url off, or no port for {{port}}");
        item.url = Some("https://a-very-long-worktree-name.example.dev/path".to_string());
        let lines = server_line(&item, true, "server", 40).unwrap();
        assert!(lines.iter().all(|line| line.width() <= 40), "{:?}", text(lines.clone()));
        assert_eq!(text(lines), ["server  ● running  https://a-very-long-w", "        orktree-name.example.dev/path"]);
        item.url = Some("https://x.example/abcdefghijklmnop".to_string());
        assert_eq!(text(server_line(&item, true, "server", 28).unwrap()), ["server  ● running  ", "        https://x.example/ab", "        cdefghijklmnop"], "too little room after the state starts the address on its own row");
    }

    #[test]
    fn the_card_shows_the_review_verdict_and_marks_it_stale_once_head_moves() {
        let shown = |ok: bool, findings: usize, stale: bool, running: bool| crate::review::Shown {
            verdict: Some(crate::review::Verdict { ok, sha: "abc".to_string(), findings, ..Default::default() }), stale, running, held: true, file: PathBuf::from("/state/verdicts/billing@web.md"), looped: None, at: 0,
        };
        assert_eq!(verdict_chip(&shown(true, 0, false, false)), Some(("review ok".to_string(), GREEN)));
        assert_eq!(verdict_chip(&shown(false, 3, false, false)), Some(("review: 3 findings".to_string(), PEACH)));
        assert_eq!(verdict_chip(&shown(false, 3, true, false)), Some(("review: 3 findings (stale)".to_string(), MUTED)));
        assert_eq!(verdict_chip(&shown(true, 0, false, true)), Some(("review running".to_string(), BLUE)));
        assert_eq!(verdict_chip(&crate::review::Shown { verdict: None, stale: false, running: false, held: true, file: PathBuf::new(), looped: None, at: 0 }), None);
    }

    #[test]
    fn the_question_is_the_end_of_claudes_last_message_in_either_bullet() {
        let screen = "⏺ Read the note.\n\n⏺ Fråga 1: Ska push spärras?\n  A (min rekommendation): visa redo först efter godkännande.\n\n✻ Crunched for 24s\n❯ \n";
        assert_eq!(last_message(screen), "Fråga 1: Ska push spärras? A (min rekommendation): visa redo först efter godkännande.");
        assert_eq!(tail("one two three four five", 10), "…four five");
        assert_eq!(tail("short", 10), "short");
    }

    #[test]
    fn a_question_asked_through_kebbie_shows_on_one_line_with_its_option_count_and_a_prompt_on_screen_over_it() {
        let asked = messages::fold(QUESTION).remove(0);
        let mut item = crate::status::tests::task(Some("idle"), Some("needs-you"), 0);
        assert!(asked_question(&item).is_none(), "a question in plain text keeps the screen fallback");
        item.question = Some(asked.clone());
        assert_eq!(asked_question(&item).map(|message| message.id.as_str()), Some("q1"));
        item.agent.as_mut().unwrap().status = "blocked".to_string();
        assert!(asked_question(&item).is_none());
        assert_eq!(question_summary(&asked, 60), "Which queue for refund mails? · 3 options · s");
        assert_eq!(question_summary(&asked, 30), "Which queue f… · 3 options · s");
    }

    #[test]
    fn the_recap_is_the_last_one_on_screen_with_its_continuation() {
        let screen = "※ recap: An older one.\n\n● Done.\n\n※ recap: We're adding search; the branch is rebased. Next, leave your\n  comments in the split. (disable recaps in /config)\n\n❯ \n";
        assert_eq!(recap(screen), "We're adding search; the branch is rebased. Next, leave your comments in the split.");
        assert_eq!(recap("● Nothing to recap.\n"), "");
    }

    #[test]
    fn a_task_card_shows_its_question_on_one_line_with_how_many_options_it_has() {
        let mut item = crate::status::tests::task(Some("idle"), Some("needs-you"), 0);
        item.question = Some(messages::fold(QUESTION).remove(0));
        let mut app = test_app(vec![item]);
        let (rows, _) = render(&mut app, 170, 40);
        let screen = rows.join("\n");
        assert!(screen.contains("asks    Which queue for refund mails? · 3 options · s"), "{screen}");
        assert!(!screen.contains("reuse the jobs") && !screen.contains("one less service"), "{screen}");
    }

    #[test]
    fn a_card_image_draws_in_the_panel_with_graphics_and_shows_its_path_without() {
        let dir = PathBuf::from(format!("/tmp/kc{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("after.png");
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30])).save(&png).unwrap();
        let card = |text: String| report::Card { sha: "abcdef0123".to_string(), text, file: PathBuf::from("/state/cards/x.md"), data: None };
        let mut app = test_app(vec![served("search-filters")]);
        with_detail(&mut app);
        let text = format!("Refunds show.\n![after]({})\n![before](/nowhere/before.png)", png.display());
        std::rc::Rc::get_mut(app.details.get_mut(Path::new("/work/wt2.web")).unwrap()).unwrap().card = Some((card(text), true));
        let (rows, _) = render(&mut app, 170, 50);
        let screen = rows.join("\n");
        assert!(screen.contains(&format!("▣ {}  after", png.display())) && screen.contains("▣ /nowhere/before.png  before"), "{screen}");
        app.graphics = Graphics::Ready(Picker::halfblocks());
        (app.image_requests, app.image_results) = spawn_decoder().map(|(requests, results)| (Some(requests), Some(results))).unwrap();
        let (rows, _) = render(&mut app, 170, 50);
        assert!(rows.join("\n").contains(&format!("▣ {}  after", png.display())), "the path shows while the image decodes off the drawing thread");
        let waited = Instant::now();
        while app.decoded.get(&png).is_none_or(Option::is_none) && waited.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(10));
            app.take_images();
        }
        let (rows, buffer) = render(&mut app, 170, 50);
        let (_, y) = find(&rows, &format!("{}  after", png.display()))[0];
        let red = Color::Rgb(200, 30, 30);
        assert!((0..170).any(|x| buffer[(x, y as u16 + 1)].bg == red || buffer[(x, y as u16 + 1)].fg == red), "the image under its line: {}", rows.join("\n"));
        assert!(rows.join("\n").contains("▣ /nowhere/before.png  before"), "a missing file stays a path");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

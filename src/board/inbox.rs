use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Wrap};
use ratatui::Frame;
use ratatui_textarea::{TextArea, WrapMode};

use crate::herdr;
use crate::keys::{self, Act};
use crate::messages::{self, Message};
use crate::peers;
use crate::status::Item;
use crate::questions;
use crate::notice::{Notice, Tone};
use super::{App, Hit, Mode};
use super::card::{WIDE, draw_image_pane, rich_wrap};
use super::widgets::{BLUE, FAINT, GREEN, MANTLE, MAUVE, MUTED, PEACH, RED, SUBTEXT, SURFACE, TEAL, TEXT, YELLOW, bold, centered, faint_behind, fill, fit, rule, section_header, style};

pub(super) struct QuestionWindow {
    id: String,
    selected: usize,
    pub(super) option: usize,
    pub(super) scroll: u16,
    shift: i32,
    pub(super) typing: bool,
    pub(super) comment: TextArea<'static>,
    notice: Option<(bool, String)>,
    picked: bool,
    confirming: bool,
    opened: Instant,
}

fn comment_field() -> TextArea<'static> {
    let mut comment = TextArea::default();
    comment.set_placeholder_text("comment (optional)");
    comment.set_cursor_line_style(Style::new());
    comment.set_style(style(TEXT));
    comment.set_wrap_mode(WrapMode::WordOrGlyph);
    comment
}

// The field grows a row for each line the text wraps to inside its border, so nothing typed goes out of sight, up to a height that still leaves the question in view.
fn comment_rows(comment: &TextArea, width: usize) -> usize {
    let inside = width.saturating_sub(2).max(1);
    let wrapped: usize = comment.lines().iter().map(|line| line.chars().count() / inside + 1).sum();
    (wrapped + 2).clamp(3, 10)
}

impl QuestionWindow {
    fn new(questions: &[Message], selected: usize) -> Self {
        let mut window = Self { id: String::new(), selected: 0, option: 0, scroll: 0, shift: 0, typing: false, comment: comment_field(), notice: None, picked: false, confirming: false, opened: super::clock::instant() };
        window.select(questions, selected);
        window
    }

    // Another question never inherits this one's option or comment.
    pub(super) fn select(&mut self, questions: &[Message], selected: usize) {
        self.selected = selected.min(questions.len().saturating_sub(1));
        let message = questions.get(self.selected);
        let id = message.map(|message| message.id.clone()).unwrap_or_default();
        if id != self.id {
            self.comment = comment_field();
            self.typing = false;
            self.opened = super::clock::instant();
        }
        self.id = id;
        self.option = message.and_then(|message| message.question.as_ref()).map_or(0, |question| if question.mock.is_some() { question.options.len() } else { question.recommend.saturating_sub(1) });
        (self.picked, self.confirming) = (false, false);
        self.scroll = 0;
        self.shift = 0;
    }

    // The list changes under the window as questions open and close; the selection follows its question, not its row.
    pub(super) fn follow(&mut self, questions: &[Message]) {
        match questions.iter().position(|message| message.id == self.id) {
            Some(at) => self.selected = at,
            None if self.id.is_empty() => self.select(questions, 0),
            None => {
                self.select(questions, self.selected);
                self.notice = Some((false, "The question you had open was answered or closed elsewhere; its choice and comment are cleared.".to_string()));
            }
        }
    }

    // A click selects an answer, and opens the comment field of one that takes a comment; it never sends.
    pub(super) fn click(&mut self, questions: &[Message], index: usize) {
        (self.option, self.picked, self.confirming) = (index, true, false);
        let message = questions.get(self.selected);
        let answers = message.map(answers).unwrap_or_default();
        self.typing = false;
        if let Some(answer) = answers.get(index).filter(|answer| answer.takes_comment) {
            self.open_comment(answer, message.is_some_and(asks_secret));
        }
    }

    // The Enters that opened the window (Needs-you row, menu) must not also send the answer under the cursor.
    fn settled(&self) -> bool {
        self.picked || super::clock::instant().saturating_duration_since(self.opened) >= SETTLE
    }

    fn pick(&mut self, option: usize) {
        (self.option, self.picked, self.confirming) = (option, true, false);
        self.shift = 0;
    }

    pub(super) fn wheel(&mut self, questions: &[Message], rows: i32) {
        let planned = questions.get(self.selected).and_then(|message| message.question.as_ref()).is_some_and(|question| question.plan.is_some());
        self.page(planned, rows);
    }

    fn page(&mut self, planned: bool, rows: i32) {
        if planned {
            self.scroll = self.scroll.saturating_add_signed(rows as i16);
        } else {
            self.shift += rows;
        }
    }

    // A key is typed behind a mask, so it never shows on the screen, in a screenshot or over a shoulder.
    fn open_comment(&mut self, answer: &Answer, secret: bool) {
        let key = secret && answer.choice == Some(crate::secrets::FILL_IN);
        self.comment.set_placeholder_text(match (key, answer.choice) {
            (true, _) => "paste the key",
            (false, None) => "your answer",
            (false, Some(_)) => "your comment",
        });
        if key {
            self.comment.set_mask_char('•');
        } else {
            self.comment.clear_mask_char();
        }
        self.typing = true;
    }

    fn comment(&self) -> String {
        self.comment.lines().join("\n").trim().to_string()
    }
}

struct Answer {
    key: char,
    short: String,
    label: String,
    about: String,
    meaning: String,
    recommended: bool,
    choice: Option<usize>,
    takes_comment: bool,
}

const PLAN_KEYS: [(char, &str); 4] = [('a', "approve"), ('c', "comment"), ('r', "changes"), ('x', "reject")];
const OWN_WORDS: &str = "In my own words";
// A key no Enter, arrow or split escape sequence produces, so a plan is approved only on purpose.
const CONFIRM: char = 'y';

fn answers(message: &Message) -> Vec<Answer> {
    let question = message.question.as_ref();
    let plan = question.is_some_and(|question| question.plan.is_some());
    let mut answers: Vec<Answer> = question.map(|question| question.options.clone()).unwrap_or_default().into_iter().enumerate().map(|(index, (label, meaning))| {
        let planned = questions::PLAN_OPTIONS.iter().position(|(plan_label, _)| *plan_label == label).filter(|_| plan);
        let (key, short) = match planned {
            Some(at) => (PLAN_KEYS[at].0, PLAN_KEYS[at].1.to_string()),
            None => (char::from_digit(index as u32 + 1, 10).unwrap_or(' '), label.clone()),
        };
        let recommended = question.is_some_and(|question| question.recommend == index + 1);
        let about = if recommended { format!("recommended · {meaning}") } else { meaning.clone() };
        let takes_comment = question.is_some_and(|question| question.comment.contains(&index));
        Answer { key, short, label, about, meaning, recommended, choice: Some(index), takes_comment }
    }).collect();
    if asks_secret(message) {
        return answers;
    }
    answers.push(Answer {
        key: 'w', short: "own words".to_string(), label: OWN_WORDS.to_string(), about: "the comment is the whole answer".to_string(),
        meaning: "write the answer yourself".to_string(), recommended: false, choice: None, takes_comment: true,
    });
    answers
}

// A key's answers are Fill in and Decline alone: words of the user's own would reach the task's transcript.
fn asks_secret(message: &Message) -> bool {
    message.question.as_ref().is_some_and(|question| question.secret.is_some())
}

// What o opens: a vault plan's note in Obsidian, a file plan's kept copy.
fn plan_target(message: &Message) -> Option<OsString> {
    let plan = message.question.as_ref()?.plan.as_deref()?;
    if let Some(key) = plan.strip_prefix(questions::VAULT_PLAN) {
        return Some(super::detail::obsidian_url(key).into());
    }
    let file = PathBuf::from(plan);
    file.is_file().then(|| file.into_os_string())
}

// A vault plan is an obsidian:// link the user's own machine opens; a plan file lives only where the board runs.
fn plan_link(target: &OsString) -> bool {
    target.to_string_lossy().contains("://")
}

// A question's pictures in the order the board steps through them: the question's own first, then by option.
fn pictures(message: &Message) -> Vec<(Option<usize>, PathBuf)> {
    message.question.as_ref().map(|question| question.images.iter().map(|(option, path)| (*option, PathBuf::from(path))).collect()).unwrap_or_default()
}

// The picture beside the options: the picked option's own, else the question's, else the first.
fn shown_picture(pictures: &[(Option<usize>, PathBuf)], option: usize) -> Option<usize> {
    pictures.iter().position(|(at, _)| *at == Some(option)).or_else(|| pictures.iter().position(|(at, _)| at.is_none())).or((!pictures.is_empty()).then_some(0))
}

fn picture_name(file: &std::path::Path) -> String {
    file.file_name().map_or_else(|| file.display().to_string(), |name| name.to_string_lossy().into_owned())
}

fn picture_line(file: &std::path::Path, indent: usize) -> Line<'static> {
    Line::from(vec![Span::raw(" ".repeat(indent)), Span::styled("▣ ", style(TEAL)), Span::styled(picture_name(file), style(MUTED))])
}

impl App {
    pub(super) fn question_of(&self, item: &Item) -> Option<usize> {
        self.questions_on(item).first().copied()
    }

    // Every waiting question that belongs on the task's row, its own first; the header counts these, so the row must say how many it holds.
    pub(super) fn questions_on(&self, item: &Item) -> Vec<usize> {
        let address = peers::address(&item.name, &item.place);
        let own = (0..self.questions.len()).filter(|at| self.questions[*at].from == address);
        let kebbies = (0..self.questions.len()).filter(|at| self.questions[*at].from != address && questions::kebbies_about(&self.questions[*at], &address));
        own.chain(kebbies).collect()
    }

    pub(super) fn questions_waiting(&self, items: &[&Item]) -> usize {
        items.iter().map(|item| self.questions_on(item).len()).sum()
    }

    // A folded project's line counts its lead's and its tasks' questions, which the main board keeps off its rows.
    pub(super) fn questions_of_project(&self, project: &str) -> usize {
        self.project_questions.iter().find(|(name, _)| name == project).map_or(0, |(_, count)| *count)
    }

    // The questions no task's row carries, a project lead's among them, by their place in the inbox; each gets a row of its own under Needs you.
    pub(super) fn questions_without_row_at(&self) -> Vec<usize> {
        let rowless = questions::without_row(&self.questions, &self.tasks);
        (0..self.questions.len()).filter(|at| rowless.iter().any(|question| std::ptr::eq(*question, &self.questions[*at]))).collect()
    }

    pub(super) fn questions_without_row(&self) -> usize {
        self.questions_without_row_at().len()
    }

    fn task_of(&self, from: &str) -> Option<&Item> {
        self.tasks.iter().find(|item| peers::address(&item.name, &item.place) == from)
    }

    pub(super) fn open_questions(&mut self, at: Option<usize>) {
        if self.questions.is_empty() {
            if self.open_fixed() {
                return;
            }
            self.subject = Some(super::notices::Subject::plain("inbox"));
            self.show(Notice::new(Tone::NotNow, "No questions are waiting").ok());
            return;
        }
        self.mode = Mode::Questions(Box::new(QuestionWindow::new(&self.questions, at.unwrap_or(0))));
    }

    pub(super) fn handle_questions(&mut self, mut window: Box<QuestionWindow>, key: KeyEvent) {
        let map = keys::map();
        let count = self.questions.len().max(1);
        let answers = self.questions.get(window.selected).map(answers).unwrap_or_default();
        let planned = self.questions.get(window.selected).and_then(|message| message.question.as_ref()).is_some_and(|question| question.plan.is_some());
        let count_answers = answers.len().max(1);
        let busy = self.answering.is_some();
        if window.typing {
            match key.code {
                KeyCode::Esc => window.typing = false,
                KeyCode::PageUp => window.page(planned, -PAGE),
                KeyCode::PageDown => window.page(planned, PAGE),
                KeyCode::Enter if !busy => self.send(&mut window, &answers),
                KeyCode::Enter => {}
                _ => {
                    window.comment.input(key);
                }
            }
            self.mode = Mode::Questions(window);
            return;
        }
        if window.confirming {
            match key.code {
                KeyCode::Char(CONFIRM) if busy => window.notice = Some((false, "An answer is still sending; press y again once it is through.".to_string())),
                KeyCode::Char(CONFIRM) => {
                    (window.confirming, window.notice) = (false, None);
                    self.send(&mut window, &answers);
                }
                _ => (window.confirming, window.notice) = (false, None),
            }
            self.mode = Mode::Questions(window);
            return;
        }
        let pressed = match key.code {
            KeyCode::Char(character) if !busy => answers.iter().position(|answer| answer.key == character),
            _ => None,
        };
        let open = map.codes(Act::OpenImage).contains(&key.code);
        let larger = map.codes(Act::Fullscreen).contains(&key.code);
        let shown = self.questions.get(window.selected).filter(|_| !planned).map(pictures).unwrap_or_default();
        let picture = shown_picture(&shown, window.option);
        match key.code {
            _ if pressed.is_some() => {
                window.pick(pressed.unwrap_or_default());
                self.choose(&mut window, &answers);
            }
            KeyCode::Esc => return,
            KeyCode::Char(character) if character == keys::key(Act::Close) => return,
            KeyCode::Tab if self.tab_questions => window.select(&self.questions, (window.selected + 1) % count),
            KeyCode::BackTab if self.tab_questions => window.select(&self.questions, (window.selected + count - 1) % count),
            KeyCode::Up | KeyCode::Char('k') => window.pick((window.option + count_answers - 1) % count_answers),
            KeyCode::Down | KeyCode::Char('j') => window.pick((window.option + 1) % count_answers),
            KeyCode::Left if planned => window.pick((window.option + count_answers - 1) % count_answers),
            KeyCode::Right if planned => window.pick((window.option + 1) % count_answers),
            KeyCode::PageUp => window.page(planned, -PAGE),
            KeyCode::PageDown => window.page(planned, PAGE),
            KeyCode::Enter if !busy && window.settled() => self.choose(&mut window, &answers),
            KeyCode::Char(character) if character == keys::key(Act::Go) => {
                let workspace = self.questions.get(window.selected).and_then(|message| self.task_of(&message.from)).and_then(|item| item.workspace.clone());
                match workspace {
                    Some(workspace) => {
                        let _ = herdr::focus_workspace(&workspace);
                        self.close_overlay(false);
                        return;
                    }
                    None => window.notice = Some((false, "Its task has no Space open.".to_string())),
                }
            }
            _ if larger && self.protocol().is_some() && picture.is_some() => {
                let files = shown.into_iter().map(|(_, file)| file).collect();
                self.mode = Mode::Fullscreen { files, index: picture.unwrap_or_default(), back: Box::new(Mode::Questions(window)) };
                return;
            }
            _ if open && picture.is_some() => {
                if let Some((_, file)) = picture.and_then(|at| shown.get(at)) {
                    self.open_image(&file.clone());
                }
            }
            _ if open => {
                match self.questions.get(window.selected).and_then(plan_target) {
                    Some(target) if plan_link(&target) => self.open_link(&target.to_string_lossy()),
                    Some(target) => self.open_file(&target),
                    None => {}
                }
            }
            _ => {}
        }
        self.mode = Mode::Questions(window);
    }

    fn choose(&mut self, window: &mut QuestionWindow, answers: &[Answer]) {
        let Some(answer) = answers.get(window.option) else { return };
        let message = self.questions.get(window.selected);
        let planned = message.and_then(|message| message.question.as_ref()).is_some_and(|question| question.plan.is_some());
        if answer.takes_comment {
            window.open_comment(answer, message.is_some_and(asks_secret));
        } else if planned {
            window.confirming = true;
            window.notice = Some((false, format!("{} the plan as written? {CONFIRM} sends it, any other key goes back.", answer.label)));
        } else {
            self.send(window, answers);
        }
    }

    fn send(&mut self, window: &mut QuestionWindow, answers: &[Answer]) {
        let (Some(message), Some(answer)) = (self.questions.get(window.selected), answers.get(window.option)) else { return };
        let comment = if answer.takes_comment { window.comment() } else { String::new() };
        if answer.takes_comment && comment.is_empty() {
            window.typing = true;
            let missing = if answer.choice.is_none() { "In your own words: write the answer in the comment field first.".to_string() } else { format!("{}: write your comment first.", answer.label) };
            window.notice = Some((false, missing));
            return;
        }
        let (sender, result) = mpsc::channel();
        let id = message.id.clone();
        let asked = id.clone();
        let choice = answer.choice;
        thread::spawn(move || {
            let _ = sender.send(questions::answer(&asked, choice, &comment));
        });
        self.answering = Some((id, result));
        window.notice = Some((true, "Answering…".to_string()));
    }

    pub(super) fn follow_questions(&mut self) {
        let Mode::Questions(window) = &mut self.mode else { return };
        if !self.questions.is_empty() {
            return window.follow(&self.questions);
        }
        self.mode = Mode::Normal;
        if self.answering.is_none() {
            self.subject = Some(super::notices::Subject::plain("inbox"));
            self.show(Notice::new(Tone::NotNow, "The question you had open was answered or closed elsewhere").ok());
        }
    }

    // The answer outlives the window: it is read and shown even after its question closed elsewhere and took the window with it.
    pub(super) fn poll_answer(&mut self) {
        let Some((id, receiver)) = &self.answering else { return };
        let Ok(result) = receiver.try_recv() else { return };
        let id = id.clone();
        self.answering = None;
        if let (Err(error), Mode::Questions(window)) = (&result, &mut self.mode) {
            window.notice = Some((false, error.clone()));
            return;
        }
        if result.is_ok() {
            self.questions.retain(|question| question.id != id);
            let _ = self.refresh.send(());
        }
        let Mode::Questions(window) = &mut self.mode else {
            if matches!(self.mode, Mode::Normal) {
                self.subject = Some(super::notices::Subject::plain("answer"));
                self.show(result);
            } else {
                self.say(result.unwrap_or_else(|error| error));
            }
            return;
        };
        let text = result.unwrap_or_default();
        if self.questions.is_empty() || !self.next_question {
            self.subject = Some(super::notices::Subject::plain("answer"));
            self.show(Ok(text));
            return;
        }
        let at = if window.id == id { window.selected } else { self.questions.iter().position(|question| question.id == window.id).unwrap_or(window.selected) };
        window.select(&self.questions, at);
        window.notice = Some((true, text));
    }
}

#[derive(Clone)]
struct PlanStyle;

impl tui_markdown::StyleSheet for PlanStyle {
    fn heading(&self, level: u8) -> Style {
        if level <= 2 { bold(MAUVE) } else { bold(TEXT) }
    }

    fn code(&self) -> Style {
        style(PEACH)
    }

    fn link(&self) -> Style {
        style(BLUE).add_modifier(Modifier::UNDERLINED)
    }

    fn blockquote(&self) -> Style {
        style(SUBTEXT)
    }

    fn heading_meta(&self) -> Style {
        style(MUTED)
    }

    fn metadata_block(&self) -> Style {
        style(MUTED)
    }

    fn heading_marker(&self, _level: u8) -> &str {
        ""
    }

    fn code_block_fence(&self) -> &str {
        ""
    }

    fn list_marker(&self) -> Style {
        style(MAUVE)
    }
}

pub fn markdown(text: &str) -> Text<'static> {
    let rendered = tui_markdown::from_str_with_options(text, &tui_markdown::Options::new(PlanStyle));
    Text::from(rendered.lines.into_iter().map(|line| {
        let spans: Vec<Span<'static>> = line.spans.into_iter().map(|span| Span::styled(span.content.into_owned(), span.style)).collect();
        let mut owned = Line::from(spans).style(line.style);
        owned.alignment = line.alignment;
        owned
    }).collect::<Vec<_>>())
}

fn split_address(address: &str) -> (String, String) {
    match address.split_once('@') {
        Some((name, place)) => (name.to_string(), place.to_string()),
        None => (address.to_string(), String::new()),
    }
}

pub(super) fn plan_header(scroll: u16, last: u16, changed: bool, width: usize) -> Line<'static> {
    let mut extra = Vec::new();
    if last > 0 {
        extra.push(Span::styled(format!("{}%", u32::from(scroll) * 100 / u32::from(last)), style(MUTED)));
    }
    if changed {
        extra.push(Span::styled("changed since asked", style(YELLOW)));
    }
    section_header("PLAN", extra, width)
}

fn answer_row(answers: &[Answer], option: usize, area: Rect, hits: &mut Vec<(Rect, Hit)>) -> Line<'static> {
    let mut spans = Vec::new();
    let mut x = 0usize;
    for (index, answer) in answers.iter().enumerate() {
        let active = index == option;
        let ending = answer.label.starts_with("Reject");
        let label = match (active, ending) {
            (true, true) => bold(RED),
            (true, false) => bold(MAUVE),
            (false, true) => style(RED),
            (false, false) => style(TEXT),
        };
        let background = if active { Style::new().bg(SURFACE) } else { Style::new() };
        if index > 0 {
            spans.push(Span::raw(" "));
            x += 1;
        }
        let key = answer.key.to_string();
        let short = format!(" {}", answer.short);
        let width = key.chars().count() + short.chars().count();
        let shown = width.min((area.width as usize).saturating_sub(x));
        if shown > 0 {
            hits.push((Rect::new(area.x + x as u16, area.y, shown as u16, 1), Hit::Answer(index)));
        }
        x += width;
        spans.push(Span::styled(key, style(MAUVE).patch(background)));
        spans.push(Span::styled(short, label.patch(background)));
    }
    fit(spans, area.width as usize)
}

fn question_keys(typing: bool, plan: bool, several: bool, open: bool) -> String {
    let map = keys::map();
    if typing {
        return format!("{} send · pgup pgdn scroll · {} back to the answers", map.label(Act::Options), map.label(Act::Back));
    }
    let mut keys = pick_hints(if plan { format!("↑ ↓ {} pick", map.label(Act::Switch)) } else { "↑ ↓ pick".to_string() });
    if several {
        keys.push(format!("{} next", map.label(Act::Lead)));
    }
    if open {
        keys.push(format!("{} open the plan", map.label(Act::OpenImage)));
    }
    keys.push(format!("{} its Space", map.label(Act::Go)));
    keys.push(format!("{} close", map.label(Act::Back)));
    keys.join(" · ")
}

pub(super) const RELAYED: &str = "answered through the lead";

fn relay_mark(message: &Message) -> String {
    if questions::relayed(message) { format!(" · {RELAYED}") } else { String::new() }
}

fn question_list(questions: &[Message], selected: usize, area: Rect, hits: &mut Vec<(Rect, Hit)>) -> Vec<Line<'static>> {
    let width = area.width as usize;
    let mut lines = vec![section_header("QUESTIONS", vec![Span::styled(questions.len().to_string(), style(MUTED))], width)];
    for (index, message) in questions.iter().enumerate() {
        let active = index == selected;
        let (name, place) = split_address(&message.from);
        let kind = if message.question.as_ref().is_some_and(|question| question.plan.is_some()) { "plan" } else { "ask " };
        let row = fit(vec![
            Span::raw(if active { "▸ " } else { "  " }), Span::styled(format!("{kind}  "), style(YELLOW)), Span::styled(name, if active { bold(TEXT) } else { style(TEXT) }),
            Span::styled(format!("  {place} · {}{}", messages::age(message.at), relay_mark(message)), style(MUTED)),
        ], width);
        let y = area.y + 1 + index as u16;
        if y < area.bottom() {
            hits.push((Rect::new(area.x, y, area.width, 1), Hit::Question(index)));
        }
        lines.push(if active { row.style(Style::new().bg(SURFACE)) } else { row });
    }
    lines
}

const MOST_PLAN_LINKS: usize = 3;

// The web addresses a question names, in its text and in its answers' meanings.
fn question_urls(message: &Message) -> Vec<String> {
    let meanings = message.question.iter().flat_map(|question| question.options.iter().map(|(_, meaning)| meaning.as_str()));
    super::link::urls_in(&std::iter::once(message.text.as_str()).chain(meanings).collect::<Vec<_>>().join("\n"))
}

// Every web address the brief and the plan name gets a row of its own above the plan, mocks first, so the user never searches the plan's text for one.
fn plan_link_lines(urls: &[String], width: usize) -> Vec<Line<'static>> {
    rowed(urls).into_iter().flat_map(|(label, url)| {
        let label = match label.as_str() {
            "Open the mock" => "mock",
            "Open the CI run" => "CI run",
            "Open the pull request" => "PR",
            "Open the dev server" => "server",
            _ => "link",
        };
        super::detail::url_lines(label, Vec::new(), &url, width)
    }).collect()
}

fn rowed(urls: &[String]) -> Vec<(String, String)> {
    let mut named: Vec<(String, String)> = urls.iter().map(|url| (super::link_label(url), url.clone())).collect();
    named.sort_by_key(|(label, _)| label != "Open the mock");
    named.truncate(MOST_PLAN_LINKS);
    named
}

// A link drawn on a row of its own leaves the question's text, so the user meets it once; a link past the rows stays where it was written.
fn without_rowed(text: &str, urls: &[String]) -> String {
    let mut rowed: Vec<String> = rowed(urls).into_iter().map(|(_, url)| url).collect();
    if rowed.is_empty() {
        return text.to_string();
    }
    rowed.sort_by_key(|url| std::cmp::Reverse(url.len()));
    let lines: Vec<String> = text.lines().filter_map(|line| {
        if !rowed.iter().any(|url| line.contains(url.as_str())) {
            return Some(line.to_string());
        }
        let mut line = line.to_string();
        for url in &rowed {
            while let Some(close) = line.find(&format!("]({url})")) {
                let Some(open) = line[..close].rfind('[') else { break };
                line = format!("{}{}{}", &line[..open], &line[open + 1..close], &line[close + url.len() + 3..]);
            }
            line = line.replace(&format!("<{url}>"), "").replace(&format!("({url})"), "").replace(url.as_str(), "");
        }
        let indent: String = line.chars().take_while(|char| char.is_whitespace()).collect();
        let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let words = words.trim_end_matches([':', ' ']);
        (!words.is_empty()).then(|| format!("{indent}{words}"))
    }).collect();
    lines.join("\n").trim().to_string()
}

// A plan's brief reads above the plan, in the plan's own scroll, its first line staying the question.
fn brief_and_plan(text: &str, plan: &str) -> String {
    match text.split_once('\n').map(|(_, brief)| brief.trim()).filter(|brief| !brief.is_empty()) {
        Some(brief) => format!("{brief}\n\n---\n\n{plan}"),
        None => plan.to_string(),
    }
}

pub(super) fn draw_questions(frame: &mut Frame, app: &mut App) -> Vec<(Rect, Hit)> {
    let mut hits = Vec::new();
    let selected = match &app.mode { Mode::Questions(window) => window.selected, _ => return hits };
    let plan = app.questions.get(selected).cloned().and_then(|message| {
        let question = message.question.clone()?;
        if !app.plans.contains_key(&message.id) {
            let text = message.text.clone();
            let read = app.plan_reads.get(&message.id, Duration::from_secs(5), move || questions::plan_text(&question).map(|plan| brief_and_plan(&text, &plan)));
            let read = read.flatten()?;
            let mut links = question_urls(&message);
            links.extend(super::link::urls_in(&read).into_iter().filter(|url| !links.contains(url)).collect::<Vec<_>>());
            app.plan_links.insert(message.id.clone(), links);
            app.plans.insert(message.id.clone(), markdown(&read));
        }
        app.plans.get(&message.id).cloned()
    });
    let questions = app.questions.clone();
    let links = questions.get(selected).map(|message| app.plan_links.get(&message.id).cloned().unwrap_or_else(|| question_urls(message))).unwrap_or_default();
    let viewer = app.viewer.is_some();
    let protocol = app.protocol().is_some();
    let tab = app.tab_questions;
    let Mode::Questions(window) = &mut app.mode else { return hits };
    let Some(message) = questions.get(window.selected) else { return hits };
    let question = message.question.as_ref();
    let planned = question.is_some_and(|question| question.plan.is_some());
    let (name, _) = split_address(&message.from);
    if !planned {
        let shown = pictures(message);
        let pane = draw_ask(frame, window, message, questions.len(), tab, (!shown.is_empty(), protocol, viewer), &mut hits);
        if let (Some(pane), Some(at)) = (pane, shown_picture(&shown, window.option)) {
            let (option, file) = &shown[at];
            let about = option.and_then(|option| message.question.as_ref()?.options.get(option)).map_or_else(|| "the question".to_string(), |(label, _)| label.clone());
            draw_image_pane(frame, app, file, (&picture_name(file), &about), (at, shown.len()), pane, true);
        }
        return hits;
    }
    let full = frame.area();
    let area = centered(full, (full.width * 92 / 100).max(40), (full.height * 84 / 100).max(16));
    frame.render_widget(Clear, area);
    let title = format!(" question {}/{} · {} · {name}{} ", window.selected + 1, questions.len(), if planned { "plan" } else { "ask" }, relay_mark(message));
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(style(MAUVE)).padding(Padding::horizontal(1))
        .title(Span::styled(title, bold(MAUVE))).style(Style::new().bg(MANTLE));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [body, line, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)]).areas(inner);
    let main = if inner.width >= WIDE {
        let left = (inner.width * 3 / 10).clamp(30, 48);
        let [list, _, bar, _, main] = Layout::horizontal([Constraint::Length(left), Constraint::Length(2), Constraint::Length(1), Constraint::Length(2), Constraint::Min(1)]).areas(body);
        frame.render_widget(Paragraph::new((0..bar.height).map(|_| Line::from(Span::styled("│", style(FAINT)))).collect::<Vec<_>>()), bar);
        let lines = question_list(&questions, window.selected, list, &mut hits);
        frame.render_widget(Paragraph::new(fill(lines, list.width as usize)), list);
        main
    } else {
        body
    };
    let width = main.width as usize;
    let answers = answers(message);
    window.option = window.option.min(answers.len().saturating_sub(1));
    let shown = without_rowed(if planned { crate::plan_brief::title(&message.text) } else { message.text.as_str() }, &links);
    let asked: Vec<Line> = rich_wrap(&shown, width, 4, TEXT).into_iter().map(|line| line.style(Style::new().add_modifier(Modifier::BOLD))).collect();
    let comment_rows = comment_rows(&window.comment, width) as u16;
    let answer_height = if window.typing { 2 + comment_rows } else { 3 };
    let link_lines = plan_link_lines(&links, width);
    let [asked_area, links_area, plan_area, answer_area] = Layout::vertical([Constraint::Length(asked.len() as u16), Constraint::Length(link_lines.len() as u16), Constraint::Min(0), Constraint::Length(answer_height)]).areas(main);
    frame.render_widget(Paragraph::new(asked), asked_area);
    frame.render_widget(Paragraph::new(link_lines), links_area);
    if planned && plan_area.height > 0 {
        let [header, text] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(plan_area);
        let changed = question.is_some_and(questions::plan_changed);
        let plan = plan.unwrap_or_else(|| {
            let source = question.and_then(|question| question.plan.clone()).unwrap_or_default();
            markdown(&brief_and_plan(&message.text, &format!("not readable yet: {source}")))
        });
        super::link::note_lines(&plan.lines);
        let paragraph = Paragraph::new(plan).wrap(Wrap { trim: false });
        let last = (paragraph.line_count(text.width) as u16).saturating_sub(text.height);
        window.scroll = window.scroll.min(last);
        frame.render_widget(Paragraph::new(plan_header(window.scroll, last, changed, width)), header);
        frame.render_widget(paragraph.scroll((window.scroll, 0)), text);
    }
    let [answer_header, choices, rest] = Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1)]).areas(answer_area);
    frame.render_widget(Paragraph::new(section_header("ANSWER", Vec::new(), width)), answer_header);
    let chosen = answers.get(window.option);
    if window.typing {
        let about = chosen.map_or(Vec::new(), |answer| vec![Span::styled(answer.label.clone(), bold(TEXT)), Span::styled(format!(" · {}", answer.about), style(MUTED))]);
        frame.render_widget(Paragraph::new(fit(about, width)), choices);
        window.comment.set_block(Block::bordered().border_type(BorderType::Rounded).border_style(style(MAUVE)));
        window.comment.set_cursor_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_widget(&window.comment, rest);
    } else {
        let row = answer_row(&answers, window.option, choices, &mut hits);
        frame.render_widget(Paragraph::new(row), choices);
        let about = chosen.map(|answer| answer.about.clone()).unwrap_or_default();
        frame.render_widget(Paragraph::new(fit(vec![Span::styled(about, style(MUTED))], width)), Rect { height: 1, ..rest });
    }
    frame.render_widget(Paragraph::new(rule(line.width as usize)), line);
    let mut keys = Vec::new();
    if let Some((ok, notice)) = &window.notice {
        keys.push(Span::styled(format!("{} {} · ", if *ok { "✓" } else { "!" }, notice.split_whitespace().collect::<Vec<_>>().join(" ")), style(if *ok { GREEN } else { RED })));
    }
    let open = plan_target(message).is_some_and(|target| viewer || plan_link(&target));
    keys.push(Span::styled(question_keys(window.typing, planned, tab && questions.len() > 1, open), style(MUTED)));
    frame.render_widget(Paragraph::new(fit(keys, foot.width as usize)), foot);
    hits
}

const ASK_WIDTH: u16 = 80;
const PICTURE_WIDTH: u16 = 64;
const PICTURE_HEIGHT: u16 = 26;
const PAGE: i32 = 10;
const SETTLE: Duration = Duration::from_millis(500);
const INDENT: usize = 5;

fn pick_hints(pick: String) -> Vec<String> {
    vec![pick, format!("{} send", keys::map().label(Act::Options)), "pgup pgdn scroll".to_string()]
}

fn ask_keys(typing: bool, (options, own_words): (usize, bool), several: bool, wide: bool, (larger, open): (bool, bool)) -> String {
    let map = keys::map();
    if typing {
        return format!("{} send · pgup pgdn scroll · {} back to the answers", map.label(Act::Options), map.label(Act::Back));
    }
    let range = if options > 1 { format!("1–{options}") } else { "1".to_string() };
    let mut keys = vec![format!("{range} answer")];
    if own_words {
        keys.push("w own words".to_string());
    }
    if larger {
        keys.push(format!("{} picture larger", map.label(Act::Fullscreen)));
    }
    if open {
        keys.push(format!("{} open picture", map.label(Act::OpenImage)));
    }
    if wide {
        keys.extend(pick_hints("↑ ↓ pick".to_string()));
    }
    if several {
        keys.push(format!("{} next", map.label(Act::Lead)));
    }
    if wide {
        keys.push(format!("{} its Space", map.label(Act::Go)));
    }
    keys.push(format!("{} close", map.label(Act::Back)));
    keys.join(" · ")
}

struct AskBody {
    lines: Vec<Line<'static>>,
    blocks: Vec<(usize, usize)>,
    field: Option<usize>,
}

fn ask_body(message: &Message, answers: &[Answer], option: usize, typing: bool, comment_rows: usize, width: usize) -> AskBody {
    let mut lines = vec![Line::default()];
    let urls = question_urls(message);
    lines.extend(rich_wrap(&without_rowed(&message.text, &urls), width, usize::MAX, TEXT).into_iter().map(|line| line.style(Style::new().add_modifier(Modifier::BOLD))));
    let links = plan_link_lines(&urls, width);
    if !links.is_empty() {
        lines.push(Line::default());
        lines.extend(links);
    }
    let shown = pictures(message);
    let own = shown.iter().find(|(option, _)| option.is_none());
    if let Some((_, file)) = own {
        lines.push(picture_line(file, 0));
    }
    lines.push(Line::default());
    let mut blocks = Vec::new();
    let mut field = None;
    let worded = answers.iter().any(|answer| answer.choice.is_none());
    for (index, answer) in answers.iter().enumerate() {
        let own = answer.choice.is_none();
        if own {
            lines.push(Line::from(Span::styled("┄".repeat(width), style(FAINT))));
        }
        let active = index == option;
        let start = lines.len();
        let label = if active { bold(MAUVE) } else { style(TEXT) };
        let mut head = vec![Span::styled(if active { "▸ " } else { "  " }, style(MAUVE)), Span::styled(answer.key.to_string(), bold(MAUVE)), Span::raw("  "), Span::styled(answer.label.clone(), label)];
        let used: usize = head.iter().map(Span::width).sum();
        let recommended = "recommended";
        let beside = answer.recommended && used + recommended.len() + 2 <= width;
        if beside {
            head.push(Span::raw(" ".repeat(width - used - recommended.len())));
            head.push(Span::styled(recommended, style(GREEN)));
        }
        lines.push(Line::from(head));
        let indent = " ".repeat(INDENT);
        // With no own-words row, as for a key, the field opens under the option it answers.
        if typing && (own || (!worded && active && answer.takes_comment)) {
            field = Some(lines.len());
            lines.extend((0..comment_rows).map(|_| Line::default()));
        } else {
            if answer.recommended && !beside {
                lines.push(Line::from(vec![Span::raw(indent.clone()), Span::styled(recommended, style(GREEN))]));
            }
            let color = if own { MUTED } else { SUBTEXT };
            for line in rich_wrap(&without_rowed(&answer.meaning, &urls), width.saturating_sub(INDENT + 1), usize::MAX, color) {
                let mut spans = vec![Span::raw(indent.clone())];
                spans.extend(line.spans);
                lines.push(Line::from(spans));
            }
            if let Some((_, file)) = shown.iter().find(|(option, _)| answer.choice.is_some() && *option == answer.choice) {
                lines.push(picture_line(file, INDENT));
            }
        }
        if active {
            for line in &mut lines[start..] {
                line.style = line.style.bg(SURFACE);
            }
        }
        blocks.push((start, lines.len()));
        if answers.get(index + 1).is_some_and(|next| next.choice.is_some()) {
            lines.push(Line::default());
        }
    }
    lines.push(Line::default());
    AskBody { lines, blocks, field }
}

fn ask_offset(block: (usize, usize), rows: usize, view: usize) -> usize {
    let (start, end) = block;
    if rows <= view || end <= view {
        return 0;
    }
    (end - view).min(start)
}

// With pictures and room beside the options the window widens by a pane that shows the picked option's picture; returns that pane.
fn draw_ask(frame: &mut Frame, window: &mut QuestionWindow, message: &Message, count: usize, tab: bool, (pictured, protocol, viewer): (bool, bool, bool), hits: &mut Vec<(Rect, Hit)>) -> Option<Rect> {
    let full = frame.area();
    faint_behind(frame);
    let beside = pictured && full.width >= ASK_WIDTH + PICTURE_WIDTH / 2 + 4;
    let width = if beside { (ASK_WIDTH + PICTURE_WIDTH).min(full.width.saturating_sub(4)) } else { ASK_WIDTH.min(full.width.saturating_sub(4)) };
    let inner_width = ASK_WIDTH.min(width).saturating_sub(4) as usize;
    let answers = answers(message);
    window.option = window.option.min(answers.len().saturating_sub(1));
    let comment_rows = comment_rows(&window.comment, inner_width.saturating_sub(INDENT));
    let body = ask_body(message, &answers, window.option, window.typing, comment_rows, inner_width);
    let height = if beside { (body.lines.len() as u16 + 4).max(PICTURE_HEIGHT) } else { body.lines.len() as u16 + 4 };
    let area = centered(full, width, height);
    frame.render_widget(Clear, area);
    let (name, _) = split_address(&message.from);
    let title = if width >= 70 { format!(" question {}/{count} · ask · {name}{} ", window.selected + 1, relay_mark(message)) } else { format!(" {}/{count} · {name} ", window.selected + 1) };
    let age = messages::age(message.at);
    let age = if age == "now" { " now ".to_string() } else { format!(" {age} ago ") };
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(style(MAUVE)).padding(Padding::horizontal(1))
        .title(Span::styled(title, bold(MAUVE))).title_top(Line::from(Span::styled(age, style(MUTED))).right_aligned()).style(Style::new().bg(MANTLE));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [upper, line, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)]).areas(inner);
    let (text, pane) = if beside {
        let [text, _, pane] = Layout::horizontal([Constraint::Length(inner_width as u16), Constraint::Length(2), Constraint::Min(1)]).areas(upper);
        (text, Some(pane))
    } else {
        (upper, None)
    };
    let view = text.height as usize;
    let follow = ask_offset(body.blocks.get(window.option).copied().unwrap_or_default(), body.lines.len(), view) as i32;
    let offset = (follow + window.shift).clamp(0, body.lines.len().saturating_sub(view) as i32);
    window.shift = offset - follow;
    let offset = offset as usize;
    frame.render_widget(Paragraph::new(body.lines[offset.min(body.lines.len())..].to_vec()), text);
    let visible = |row: usize| (offset..offset + view).contains(&row);
    for (index, (start, end)) in body.blocks.iter().enumerate() {
        let first = (*start).max(offset);
        let last = (*end).min(offset + view);
        if first < last {
            hits.push((Rect::new(text.x, text.y + (first - offset) as u16, text.width, (last - first) as u16), Hit::Answer(index)));
        }
    }
    if let Some(at) = body.field.filter(|at| visible(*at)) {
        let y = text.y + (at - offset) as u16;
        let rows = (comment_rows as u16).min(text.bottom().saturating_sub(y));
        let field = Rect::new(text.x + INDENT as u16, y, text.width.saturating_sub(INDENT as u16), rows);
        window.comment.set_block(Block::bordered().border_type(BorderType::Rounded).border_style(style(MAUVE)));
        window.comment.set_cursor_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_widget(&window.comment, field);
    }
    frame.render_widget(Paragraph::new(rule(line.width as usize)), line);
    let mut keys = Vec::new();
    if let Some((ok, notice)) = &window.notice {
        keys.push(Span::styled(format!("{} {} · ", if *ok { "✓" } else { "!" }, notice.split_whitespace().collect::<Vec<_>>().join(" ")), style(if *ok { GREEN } else { RED })));
    }
    let options = answers.iter().filter(|answer| answer.choice.is_some()).count();
    keys.push(Span::styled(ask_keys(window.typing, (options, !asks_secret(message)), tab && count > 1, inner_width >= 70, (pictured && protocol, pictured && viewer)), style(MUTED)));
    frame.render_widget(Paragraph::new(fit(keys, foot.width as usize)), foot);
    pane
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    use ratatui::widgets::Paragraph;

    use super::*;
    use crate::board::test_support::*;
    use crate::messages;
    use crate::report;
    use crate::board::card::card_lines;
    use crate::board::{App, Hit, Mode};
    use crate::board::widgets::{FAINT, MANTLE, SURFACE, YELLOW};

    fn press(app: &mut App, code: KeyCode) {
        let Mode::Questions(window) = std::mem::replace(&mut app.mode, Mode::Normal) else { panic!("the questions window is open") };
        app.handle_questions(window, KeyEvent::from(code));
    }

    fn long_plan(app: &mut App) {
        app.questions = messages::fold(&[QUESTION, PLAN].join("\n"));
        let steps: String = (1..=40).map(|step| format!("- plan step {step}\n")).collect();
        app.plans.insert("q2".to_string(), markdown(&format!("## Problem\n\nThe payload says *amount*.\n\n{steps}")));
    }

    fn pictured(dir: &std::path::Path) -> (App, PathBuf, PathBuf) {
        let (mut app, wide, tall) = imaged(dir);
        app.mode = Mode::Normal;
        let line = serde_json::json!({"id":"qi","at":1,"from":"bids@web","to":"you","text":"Which look marks the leading bid?","state":"asked","question":{"options":[{"label":"Strip","meaning":"a green strip on the card"},{"label":"Row","meaning":"a Leading row under the price"}],"recommend":1,"images":[{"option":0,"path":wide.display().to_string()},{"option":1,"path":tall.display().to_string()}]}});
        app.questions = messages::fold(&line.to_string());
        app.open_questions(None);
        (app, wide, tall)
    }

    #[test]
    fn a_key_is_typed_behind_a_mask_and_never_in_the_users_own_words() {
        let mut app = test_app(Vec::new());
        let line = serde_json::json!({"id":"qs","at":1,"from":"payments@web","to":"you","text":"Fill in STRIPE_KEY: for the refund test","state":"asked","kind":"secret","question":{"options":[{"label":"Fill in","meaning":"put the key in the task's environment","comment":true},{"label":"Decline","meaning":"the task goes on without it"}],"recommend":1,"secret":{"name":"STRIPE_KEY","file":"/tmp/kebbie-1/wt1-abc/secrets.env"}}});
        app.questions = messages::fold(&line.to_string());
        app.open_questions(None);
        let (rows, _) = render(&mut app, 120, 40);
        assert!(!rows.join("\n").contains("own words"), "a key question offers no answer in the user's own words: {}", rows.join("\n"));
        press(&mut app, KeyCode::Char('1'));
        for char in "zqxv".chars() {
            press(&mut app, KeyCode::Char(char));
        }
        let (rows, _) = render(&mut app, 120, 40);
        let screen = rows.join("\n");
        assert!(screen.contains("••••") && !screen.contains("zqxv"), "the key shows only as its mask: {screen}");
        let Mode::Questions(window) = &app.mode else { panic!("the window stays open") };
        assert_eq!(window.comment(), "zqxv", "and is sent as typed");
    }

    #[test]
    fn a_question_shows_the_picked_options_picture_beside_the_options_and_f_shows_it_larger() {
        let dir = PathBuf::from(format!("/tmp/kq{}", std::process::id()));
        let (mut app, _, tall) = pictured(&dir);
        let (rows, buffer) = render(&mut app, 160, 48);
        let screen = rows.join("\n");
        let (strip, row) = (row_of(&rows, "Strip"), row_of(&rows, "Row"));
        assert!(strip < row_of(&rows, "▣ wide.png") && row_of(&rows, "▣ wide.png") < row && row < row_of(&rows, "▣ tall.png"), "each option names its picture under it: {screen}");
        let red: Vec<u16> = (0..48).flat_map(|y| (0..160).map(move |x| (x, y))).filter(|at| coloured(&buffer[*at], (200, 30, 30))).map(|(x, _)| x).collect();
        assert!(!red.is_empty() && red.iter().all(|x| *x > 80), "the recommended option's picture is drawn beside the options: {screen}");
        assert!(screen.contains("1/2 wide.png  Strip") && screen.contains("f picture larger"), "the pane names the picture and its option: {screen}");
        press(&mut app, KeyCode::Down);
        let (rows, buffer) = render(&mut app, 160, 48);
        assert!((0..48).any(|y| (0..160).any(|x| coloured(&buffer[(x, y)], (30, 30, 200)))) && rows.join("\n").contains("2/2 tall.png"), "the picked option's picture: {}", rows.join("\n"));
        press(&mut app, KeyCode::Char('f'));
        let Mode::Fullscreen { files, index, .. } = &app.mode else { panic!("f shows the picture alone") };
        assert_eq!((files.len(), *index, &files[1]), (2, 1, &tall));
        let (rows, _) = render(&mut app, 160, 48);
        assert!(!rows.join("\n").contains("Which look"), "the picture is alone over the board");
        crate::board::test_support::press(&mut app, key(KeyCode::Esc));
        let Mode::Questions(window) = &app.mode else { panic!("esc goes back to the question") };
        assert_eq!(window.option, 1, "with the option the user picked");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_question_with_pictures_has_the_board_ask_the_terminal_how_it_draws_images() {
        let dir = PathBuf::from(format!("/tmp/kqp{}", std::process::id()));
        let (mut app, _, _) = pictured(&dir);
        app.graphics = crate::board::images::Graphics::Pending { wanted: false };
        let (rows, _) = render(&mut app, 160, 48);
        assert!(matches!(app.graphics, crate::board::images::Graphics::Pending { wanted: true }), "the pane wants its picture before any image protocol is known: {}", rows.join("\n"));
        assert!(rows.join("\n").contains("1/2 wide.png  Strip") && !rows.join("\n").contains("f picture larger"), "the pane shows the picture's name meanwhile, and f waits for a protocol");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn in_a_narrow_window_a_question_names_its_pictures_under_the_options() {
        let dir = PathBuf::from(format!("/tmp/kqn{}", std::process::id()));
        let (mut app, _, _) = pictured(&dir);
        let (rows, buffer) = render(&mut app, 80, 40);
        let screen = rows.join("\n");
        assert!(screen.contains("▣ wide.png") && screen.contains("▣ tall.png") && !screen.contains("1/2 wide.png"), "{screen}");
        assert!(!(0..40).any(|y| (0..80).any(|x| coloured(&buffer[(x, y)], (200, 30, 30)))), "no pane beside the options: {screen}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_mock_in_the_inbox_recommends_nothing_and_starts_on_the_users_own_words() {
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(r#"{"id":"qm","at":1,"from":"refunds@web","to":"you","text":"The refunds page https://claude.ai/artifact/abc","state":"asked","question":{"options":[{"label":"Done","meaning":"the mock is done"}],"recommend":0,"mock":"https://claude.ai/artifact/abc"}}"#);
        app.open_questions(None);
        let Mode::Questions(window) = &app.mode else { panic!("the questions window is open") };
        assert_eq!(window.option, 1, "a reflex ⏎ never calls the mock done");
        let (rows, _) = render(&mut app, 120, 40);
        assert!(!rows.join("\n").contains("recommended"), "{}", rows.join("\n"));
    }

    fn row_of(rows: &[String], text: &str) -> usize {
        find(rows, text).first().unwrap_or_else(|| panic!("{text} is not on screen:\n{}", rows.join("\n"))).1
    }

    #[test]
    fn a_plans_brief_reads_under_its_first_line_and_above_the_plan() {
        let dir = std::env::temp_dir().join(format!("kebbie-plan-brief-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("plan.md");
        std::fs::write(&plan, "## Steps\n\n- plan step 1\n").unwrap();
        let asked = questions::parse(&[], None, true, "Approve retries for declined cards.\n\n**What you get**\n- A declined card is tried once more.").unwrap();
        app_with(&asked, &plan, |rows| {
            let screen = rows.join("\n");
            let (title, brief, step) = (row_of(rows, "Approve retries for declined cards."), row_of(rows, "What you get"), row_of(rows, "plan step 1"));
            assert!(title < brief && brief < step && screen.contains("A declined card is tried once more."), "{screen}");
        });
        assert_eq!(brief_and_plan("Which queue?", "the plan"), "the plan", "a question of one line has no brief");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn app_with(asked: &questions::Asked, plan: &std::path::Path, check: impl Fn(&[String])) {
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(&questions::record("q7", 20, "pay@web", asked, Some(&plan.display().to_string()), None).to_string());
        app.open_questions(Some(0));
        check(&render(&mut app, 80, 30).0);
    }

    #[test]
    fn in_a_narrow_window_the_plan_takes_the_height_and_the_answers_sit_on_one_row_above_the_keys() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        let (rows, _) = render(&mut app, 60, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("question 2/2 · plan · payload"), "{screen}");
        assert!(screen.contains("Approve this plan?") && screen.contains("PLAN 0% ─"), "{screen}");
        assert!(screen.contains("Problem") && !screen.contains("## Problem") && screen.contains("The payload says amount."), "{screen}");
        let plan_lines = rows.iter().filter(|row| row.contains("plan step")).count();
        assert!(plan_lines >= 12, "the plan gets most of the window, {plan_lines} lines: {screen}");
        assert!(!screen.contains("/state/plans") && !screen.contains("waiting ·"), "no path line and no list: {screen}");
        let answers = row_of(&rows, "a approve");
        assert!(rows[answers].contains("c comment") && rows[answers].contains("r changes"), "{screen}");
        assert_eq!(row_of(&rows, "recommended · build it as planned"), answers + 1, "the selected answer's meaning under the row");
        assert!(rows[answers].contains("x reject w own words"), "every answer fits a 60-column window: {screen}");
        assert!(rows[answers + 2].contains("────") && rows[answers + 3].contains("│ ↑ ↓ ← → pick · ⏎ send · pgup pgdn scroll"), "the footer: a rule, then the keys: {screen}");
        assert!(rows[answers + 4].contains("╰"), "the keys are the window's last inner row: {screen}");
        assert_eq!(row_of(&rows, "ANSWER ─"), answers - 1);
        assert_eq!(app.hits.iter().filter(|(_, hit)| matches!(hit, Hit::Question(_))).count(), 0, "no list in a narrow window");
        assert_eq!(app.hits.iter().filter(|(_, hit)| matches!(hit, Hit::Answer(_))).count(), 5, "four plan answers and in my own words");
    }

    #[test]
    fn left_and_right_move_the_selected_answer_and_its_meaning_and_a_click_selects_one() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        let (_, buffer) = render(&mut app, 60, 30);
        let surface = |buffer: &ratatui::buffer::Buffer, rows: &[String], text: &str| {
            let (x, y) = find(rows, text)[0];
            buffer[(x as u16, y as u16)].bg == SURFACE
        };
        let rows: Vec<String> = (0..30).map(|y| (0..60).map(|x| buffer[(x, y)].symbol()).collect()).collect();
        assert!(surface(&buffer, &rows, "approve") && !surface(&buffer, &rows, "comment"));
        press(&mut app, KeyCode::Right);
        let (rows, buffer) = render(&mut app, 60, 30);
        assert!(surface(&buffer, &rows, "comment") && !surface(&buffer, &rows, "approve"), "the selection moved");
        assert!(rows.join("\n").contains("build it, taking the comment in") && !rows.join("\n").contains("build it as planned"), "the meaning follows the selection");
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        let (rows, _) = render(&mut app, 60, 30);
        assert!(rows.join("\n").contains("the comment is the whole answer"), "left from the first wraps to in my own words");
        let (x, y) = find(&rows, "x reject")[0];
        assert_eq!(app.hit_at(x as u16 + 1, y as u16), Some(Hit::Answer(3)));
        click(&mut app, x as u16 + 1, y as u16);
        let (rows, _) = render(&mut app, 60, 30);
        assert!(rows.join("\n").contains("drop this approach"), "a click selects the answer");
    }

    #[test]
    fn an_answer_that_takes_a_comment_opens_the_comment_box_in_place_of_the_row_and_esc_returns() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        let (before, _) = render(&mut app, 60, 30);
        let plan_before = before.iter().filter(|row| row.contains("plan step")).count();
        press(&mut app, KeyCode::Char('c'));
        let (rows, _) = render(&mut app, 60, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("Approve with a comment · build it, taking") && screen.contains("your comment"), "{screen}");
        assert!(!screen.contains("a approve") && screen.contains("esc back to the answers"), "{screen}");
        let plan_after = rows.iter().filter(|row| row.contains("plan step")).count();
        assert_eq!(plan_before - plan_after, 2, "the plan gives up only the box's rows: {screen}");
        press(&mut app, KeyCode::Char('a'));
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(app.answering.is_none() && window.comment() == "a", "a letter in the box is text, not an answer");
        press(&mut app, KeyCode::PageDown);
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(window.scroll > 0 && window.typing, "pgdn scrolls the plan while typing");
        press(&mut app, KeyCode::Esc);
        let (rows, _) = render(&mut app, 60, 30);
        let screen = rows.join("\n");
        assert!(matches!(app.mode, Mode::Questions(_)) && screen.contains("a approve") && !screen.contains("your comment"), "esc goes back to the answers: {screen}");
    }

    #[test]
    fn a_paste_goes_into_the_comment_box_and_never_answers_the_question() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        assert!(app.take_paste("a".to_string()).is_some(), "with the box closed the paste is passed on, not taken as the answer a");
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(app.answering.is_none() && !window.typing);
        press(&mut app, KeyCode::Char('c'));
        assert_eq!(app.take_paste("see /var/x.png".to_string()), None);
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(app.answering.is_none() && window.comment() == "see /var/x.png");
    }

    #[test]
    fn tab_moves_to_the_next_question_when_tab_questions_is_on_and_the_title_counts_it() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.tab_questions = true;
        app.open_questions(Some(0));
        let screen = render(&mut app, 100, 30).0.join("\n");
        assert!(screen.contains("question 1/2 · ask · billing") && screen.contains("tab next"), "{screen}");
        assert!(screen.contains("1  Sidekiq") && screen.contains("2  Solid Queue") && screen.contains("w  In my own words") && !screen.contains("PLAN"), "a plain question lists its options: {screen}");
        assert!(render(&mut app, 60, 30).0.join("\n").contains("╭ 1/2 · billing "), "a narrow title keeps the count and the task");
        press(&mut app, KeyCode::Tab);
        assert!(render(&mut app, 60, 30).0.join("\n").contains("question 2/2 · plan · payload"));
        press(&mut app, KeyCode::Tab);
        assert!(render(&mut app, 100, 30).0.join("\n").contains("question 1/2 · ask · billing"), "tab wraps around");
    }

    #[test]
    fn tab_stays_on_the_open_question_when_tab_questions_is_off() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(0));
        let screen = render(&mut app, 100, 30).0.join("\n");
        assert!(screen.contains("question 1/2 · ask · billing") && !screen.contains("tab next"), "the count stays, the hint goes: {screen}");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::BackTab);
        assert!(render(&mut app, 100, 30).0.join("\n").contains("question 1/2 · ask · billing"), "tab and shift-tab leave the question open");
    }

    #[test]
    fn a_question_the_lead_marked_answered_says_so_and_keeps_its_answers() {
        let mut app = test_app(Vec::new());
        app.questions = crate::messages::fold(&format!("{QUESTION}\n{}", r#"{"id":"q1","at":20,"state":"relayed"}"#));
        app.open_questions(Some(0));
        let screen = render(&mut app, 100, 30).0.join("\n");
        assert!(screen.contains("question 1/1 · ask · billing · answered through the lead") && screen.contains("2  Solid Queue"), "{screen}");
    }

    #[test]
    fn a_wide_window_keeps_the_list_on_the_left_of_a_bar() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        let (rows, buffer) = render(&mut app, 160, 40);
        let screen = rows.join("\n");
        let (list_x, header) = find(&rows, "QUESTIONS 2")[0];
        let (x, y) = find(&rows, "▸ plan  payload")[0];
        assert_eq!(y, header + 2, "{screen}");
        assert!(buffer[(x as u16, y as u16)].bg == SURFACE, "the selected question on the surface, as the card's images");
        let bar = rows[y].chars().enumerate().position(|(at, character)| character == '│' && at > list_x).expect("a bar right of the list");
        assert_eq!(buffer[(bar as u16, y as u16)].fg, FAINT);
        let (plan_x, _) = find(&rows, "Approve this plan?")[0];
        assert!(plan_x > bar && find(&rows, "a approve")[0].0 > bar, "the question and answers right of the bar: {screen}");
        assert_eq!(app.hits.iter().filter(|(_, hit)| matches!(hit, Hit::Question(_))).count(), 2);
        click(&mut app, list_x as u16 + 4, (header + 1) as u16);
        assert!(render(&mut app, 160, 40).0.join("\n").contains("question 1/2 · ask · billing"), "a click on a question opens it");
    }

    #[test]
    fn the_plan_header_shows_the_scroll_position_and_a_change_since_asked() {
        let header = plan_header(19, 50, true, 60);
        let shown = header.to_string();
        assert!(shown.starts_with("PLAN 38% changed since asked ─"), "{shown}");
        assert!(header.spans.iter().any(|span| span.content == "changed since asked" && span.style.fg == Some(YELLOW)));
        assert!(plan_header(0, 0, false, 60).to_string().starts_with("PLAN ──"), "a plan that fits shows no position");
    }

    #[test]
    fn the_question_window_follows_its_question_when_others_close_and_clears_when_its_own_does() {
        let mut questions = three_questions();
        let mut window = QuestionWindow::new(&questions, 1);
        window.option = 0;
        window.comment.insert_str("use the first");
        questions.remove(0);
        window.follow(&questions);
        assert_eq!((window.selected, window.id.as_str(), window.option, window.comment().as_str()), (0, "b", 0, "use the first"), "B stays selected with its choice");
        assert!(window.notice.is_none());
        questions.remove(0);
        window.follow(&questions);
        assert_eq!((window.id.as_str(), window.option, window.comment().as_str()), ("c", 1, ""), "C does not inherit B's choice or comment");
        assert!(window.notice.as_ref().is_some_and(|(ok, text)| !ok && text.contains("answered or closed elsewhere")));
        let mut window = QuestionWindow::new(&three_questions(), 0);
        window.option = 0;
        window.comment.insert_str("for a");
        window.select(&three_questions(), 1);
        assert_eq!((window.option, window.comment().as_str()), (1, ""), "moving in the list resets the option and comment");
    }

    #[test]
    fn in_my_own_words_comes_last_and_opens_a_field_under_its_row_with_the_options_kept() {
        let mut app = test_app(Vec::new());
        app.questions = three_questions();
        app.open_questions(Some(0));
        let (rows, _) = render(&mut app, 60, 30);
        let own = row_of(&rows, "w  In my own words");
        assert!(row_of(&rows, "2  Two") < own && row_of(&rows, "┄┄┄") == own - 1, "{}", rows.join("\n"));
        assert_eq!(app.hits.iter().filter(|(_, hit)| matches!(hit, Hit::Answer(_))).count(), 3);
        press(&mut app, KeyCode::Char('w'));
        let (rows, _) = render(&mut app, 60, 30);
        let screen = rows.join("\n");
        assert!(row_of(&rows, "your answer") > row_of(&rows, "w  In my own words") && screen.contains("1  One") && screen.contains("2  Two"), "{screen}");
        assert!(screen.contains("esc back to the answers"), "{screen}");
        press(&mut app, KeyCode::Enter);
        let Mode::Questions(window) = &app.mode else { panic!("the window stays open") };
        assert!(app.answering.is_none() && window.typing, "an empty answer in your own words is refused");
        assert!(window.notice.as_ref().is_some_and(|(ok, text)| !ok && text.contains("own words")));
    }

    const LONG_ASK: &str = r#"{"id":"q9","at":10,"from":"routines@kebbie","to":"lead","text":"The keeper runs the routines when no board is open, and an open board runs them itself, so a routine can start twice when a board opens in the middle of a keeper run. Which side should own the routine schedule from now on?","state":"asked","question":{"options":[{"label":"Keeper only","meaning":"the keeper runs every routine whether a board is open or not; the board shows each routine's last and next run"},{"label":"Board first","meaning":"an open board runs the routines and the keeper stands down while a board answers on its socket"},{"label":"Both, with a lock","meaning":"either side may run a routine, but takes a lock file in the state directory first and the other skips it"},{"label":"Per routine","meaning":"each routine names its owner in its file; a routine without one stays with the keeper as today"}],"recommend":1}}"#;

    fn window_rows(rows: &[String]) -> (usize, usize) {
        let top = rows.iter().position(|row| row.contains('╭')).expect("a window");
        let bottom = rows.iter().rposition(|row| row.contains('╰')).expect("a window");
        (top, bottom)
    }

    #[test]
    fn a_plain_question_sizes_its_window_to_its_content_and_shows_every_meaning_in_full() {
        let mut app = test_app(vec![served("search-filters")]);
        app.questions = messages::fold(QUESTION);
        app.open_questions(Some(0));
        let (rows, buffer) = render(&mut app, 140, 40);
        let screen = rows.join("\n");
        let (top, bottom) = window_rows(&rows);
        assert_eq!(bottom - top + 1, 19, "a short question gets a short window: {screen}");
        let left = rows[top].chars().position(|character| character == '╭').unwrap();
        let right = rows[top].chars().position(|character| character == '╮').unwrap();
        assert_eq!(right - left + 1, 80, "{screen}");
        assert!(buffer[(left as u16, (top - 1) as u16)].bg != MANTLE && buffer[(left as u16, (bottom + 1) as u16)].bg != MANTLE, "the board shows above and below");
        for meaning in ["reuse the jobs", "one less service", "no queue at all", "write the answer yourself"] {
            assert!(screen.contains(meaning), "{meaning}: {screen}");
        }
        let recommended = row_of(&rows, "2  Solid Queue");
        assert!(rows[recommended].contains("recommended") && rows[recommended].contains("▸"), "the recommended answer is marked and selected first: {screen}");
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(LONG_ASK);
        app.open_questions(Some(0));
        let (rows, _) = render(&mut app, 60, 44);
        let screen = rows.join("\n");
        let (top, bottom) = window_rows(&rows);
        let text = rows[top + 1..bottom].iter().map(|row| row.trim().trim_matches('│')).collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        let asked = messages::fold(LONG_ASK).remove(0);
        assert!(text.contains(&asked.text), "the whole question: {screen}");
        for (_, meaning) in &asked.question.unwrap().options {
            assert!(text.contains(meaning.as_str()), "{meaning}: {screen}");
        }
        assert!(!text.contains('…'), "nothing is cut: {screen}");
    }

    #[test]
    fn the_board_behind_a_plain_question_is_dimmed_and_a_plan_keeps_its_window() {
        let mut app = test_app(vec![served("search-filters")]);
        long_plan(&mut app);
        app.open_questions(Some(0));
        let (rows, buffer) = render(&mut app, 140, 40);
        let (x, y) = find(&rows, "WORK")[0];
        let cell = &buffer[(x as u16, y as u16)];
        assert!(cell.fg == FAINT && !cell.modifier.contains(Modifier::BOLD), "the board behind is drawn faint");
        app.open_questions(Some(1));
        let (rows, buffer) = render(&mut app, 140, 40);
        let (x, y) = find(&rows, "WORK")[0];
        assert!(buffer[(x as u16, y as u16)].fg != FAINT, "a plan's window leaves the board as it is");
        let (top, bottom) = window_rows(&rows);
        assert_eq!(bottom - top + 1, 40 * 84 / 100, "a plan keeps its tall window");
    }

    #[test]
    fn up_and_down_move_the_selected_answer_and_left_and_right_do_not() {
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(QUESTION);
        app.open_questions(Some(0));
        let selected = |app: &mut App, label: &str| {
            let (rows, buffer) = render(app, 100, 30);
            let (x, y) = find(&rows, label)[0];
            rows[y].contains('▸') && buffer[(x as u16, y as u16)].bg == SURFACE && buffer[(x as u16, y as u16 + 1)].bg == SURFACE
        };
        assert!(selected(&mut app, "2  Solid Queue"));
        press(&mut app, KeyCode::Down);
        assert!(selected(&mut app, "3  Inline") && !selected(&mut app, "2  Solid Queue"), "the block under the label moves with it");
        press(&mut app, KeyCode::Right);
        assert!(selected(&mut app, "3  Inline"), "right does nothing in a list");
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Up);
        assert!(selected(&mut app, "1  Sidekiq"));
        press(&mut app, KeyCode::Up);
        assert!(selected(&mut app, "w  In my own words"), "up from the first wraps to in my own words");
        press(&mut app, KeyCode::Enter);
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(window.typing, "enter on in my own words opens its field");
    }

    #[test]
    fn a_question_taller_than_the_pane_scrolls_to_the_selected_answer_and_keeps_title_and_keys() {
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(LONG_ASK);
        app.open_questions(Some(0));
        let (rows, _) = render(&mut app, 60, 24);
        assert!(rows.join("\n").contains("Which side should own"), "the question shows first: {}", rows.join("\n"));
        for _ in 0..3 {
            press(&mut app, KeyCode::Down);
        }
        let (rows, _) = render(&mut app, 60, 24);
        let screen = rows.join("\n");
        assert!(screen.contains("▸ 4  Per routine") && screen.contains("stays with the keeper as"), "{screen}");
        assert!(screen.contains("1/1 · routines") && screen.contains("1–4 answer · w own words"), "{screen}");
        let (x, y) = find(&rows, "4  Per routine")[0];
        assert_eq!(app.hit_at(x as u16, y as u16), Some(Hit::Answer(3)), "the hits follow the scroll");
    }

    #[test]
    fn page_up_and_down_scroll_a_tall_question_back_to_its_top_and_down_to_its_end() {
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(LONG_ASK);
        app.open_questions(Some(0));
        for _ in 0..3 {
            press(&mut app, KeyCode::Down);
        }
        let shows = |app: &mut App, text: &str| render(app, 60, 24).0.join("\n").contains(text);
        assert!(!shows(&mut app, "Which side should own"), "the selected answer pushed the question off");
        for _ in 0..5 {
            press(&mut app, KeyCode::PageUp);
        }
        assert!(shows(&mut app, "Which side should own"), "pgup reaches the top of the question");
        press(&mut app, KeyCode::PageDown);
        assert!(!shows(&mut app, "Which side should own"), "pgdn moves at once after pgup went past the top");
        for _ in 0..5 {
            press(&mut app, KeyCode::PageDown);
            render(&mut app, 60, 24);
        }
        let end = render(&mut app, 60, 24).0;
        press(&mut app, KeyCode::PageUp);
        assert_ne!(render(&mut app, 60, 24).0, end, "pgup moves at once after pgdn went past the end");
        press(&mut app, KeyCode::Down);
        assert!(shows(&mut app, "▸ w  In my own words") && !shows(&mut app, "Which side should own"), "picking an answer brings it into view");
        for _ in 0..5 {
            let wheel = ratatui::crossterm::event::MouseEvent { kind: ratatui::crossterm::event::MouseEventKind::ScrollUp, column: 30, row: 12, modifiers: ratatui::crossterm::event::KeyModifiers::NONE };
            app.work_mouse(wheel, None);
            render(&mut app, 60, 24);
        }
        assert!(shows(&mut app, "Which side should own"), "the wheel scrolls it as pgup does");
    }

    #[test]
    fn up_and_down_pick_an_answer_in_a_plan_too_and_page_keys_scroll_the_plan() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('j'));
        let screen = render(&mut app, 60, 30).0.join("\n");
        assert!(screen.contains("revise and ask again") && screen.contains("PLAN 0% ─"), "down and j pick, the plan stays put: {screen}");
        press(&mut app, KeyCode::Up);
        let screen = render(&mut app, 60, 30).0.join("\n");
        assert!(screen.contains("taking the comment in"), "{screen}");
        press(&mut app, KeyCode::PageDown);
        let screen = render(&mut app, 60, 30).0.join("\n");
        assert!(!screen.contains("PLAN 0% ─") && screen.contains("taking the comment in"), "pgdn scrolls the plan and keeps the answer: {screen}");
    }

    #[test]
    fn o_opens_a_vault_plan_in_obsidian_and_its_window_says_so() {
        let asked = questions::parse(&[], None, true, "Approve the test plan for the recent fixes.").unwrap();
        let question = messages::fold(&questions::record("q9", 20, "verify@kebbie", &asked, Some("vault:Projects/kebbie-verify recent.md"), None).to_string()).remove(0);
        assert_eq!(plan_target(&question), Some(OsString::from("obsidian://open?file=Projects%2Fkebbie-verify%20recent.md")));
        let mut app = test_app(Vec::new());
        app.viewer = Some("xdg-open");
        app.questions = vec![question];
        app.open_questions(Some(0));
        let screen = render(&mut app, 170, 40).0.join("\n");
        assert!(screen.contains("o open the plan"), "{screen}");
        app.viewer = None;
        let copied = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = copied.clone();
        app.copier = std::sync::Arc::new(move |text| {
            seen.lock().unwrap().push(text.to_string());
            Ok(crate::hub::card::Copied::ByTerminal)
        });
        let screen = render(&mut app, 170, 40).0.join("\n");
        assert!(screen.contains("o open the plan"), "with no browser where the board runs o still reaches the plan: {screen}");
        press(&mut app, KeyCode::Char('o'));
        assert_eq!(copied.lock().unwrap().as_slice(), ["obsidian://open?file=Projects%2Fkebbie-verify%20recent.md"], "the link goes to the user's own clipboard");
    }

    #[test]
    fn a_plan_that_cannot_be_read_yet_is_read_again_on_the_next_draw() {
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(&PLAN.replace("/state/plans/payload@api-20.md", "/nowhere/kebbie-plan.md"));
        app.open_questions(None);
        render(&mut app, 170, 40);
        assert!(app.plans.is_empty(), "nothing is cached for a plan that is not there");
    }

    #[test]
    fn a_plan_not_readable_yet_still_shows_its_brief_and_links_the_mock_in_it() {
        let brief = (1..=30).map(|line| format!("- what you get, part {line}")).collect::<Vec<_>>().join("\n");
        let asked = questions::parse(&[], None, true, &format!("Approve this mockup of a clearer invoice page.\n\n**What you get**\n{brief}\n\nMockup: https://claude.ai/artifact/abc123")).unwrap();
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(&questions::record("q8", 20, "pay@web", &asked, Some("/nowhere/kebbie-plan.md"), None).to_string());
        app.open_questions(Some(0));
        let (rows, _) = render(&mut app, 80, 30);
        assert!(rows.join("\n").contains("part 1"), "the brief shows: {}", rows.join("\n"));
        for _ in 0..4 {
            press(&mut app, KeyCode::PageDown);
        }
        let (rows, buffer) = render(&mut app, 80, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("Mockup: https://claude.ai/artifact/abc123") && screen.contains("not readable yet: /nowhere/kebbie-plan.md"), "a long brief scrolls to its link: {screen}");
        assert_whole_link(&buffer, "https://claude.ai/artifact/abc123", 1, "the mock where the user answers");
    }

    #[test]
    fn a_mock_named_deep_in_a_plan_shows_as_its_own_link_row_without_scrolling() {
        let dir = crate::sh::test_dir("plan-mock-link");
        let plan = dir.join("plan.md");
        let steps = (1..=40).map(|line| format!("- step {line}")).collect::<Vec<_>>().join("\n");
        std::fs::write(&plan, format!("## Plan\n\n{steps}\n\n## Mockup\n\n[the invoice page](https://claude.ai/artifact/abc123)\n")).unwrap();
        let asked = questions::parse(&[], None, true, "Approve this mockup of the page https://acme.dev/spec asks for.\n\nYou get a clearer invoice page.").unwrap();
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(&questions::record("q9", 20, "pay@web", &asked, Some(plan.to_str().unwrap()), None).to_string());
        app.open_questions(Some(0));
        render(&mut app, 80, 30);
        let (rows, buffer) = render(&mut app, 80, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("mock    https://claude.ai/artifact/abc123") && !screen.contains("step 40"), "the mock's row shows above the plan's first page: {screen}");
        assert_whole_link(&buffer, "https://claude.ai/artifact/abc123", 1, "the mock's row");
        assert!(screen.find("mock    https://claude.ai").unwrap() < screen.find("link    https://acme.dev/spec").unwrap(), "the question's own link keeps its row, after the mock: {screen}");
    }

    #[test]
    fn a_link_with_a_row_of_its_own_is_not_printed_again_in_the_question_or_its_answer() {
        let state = crate::sh::test_dir("verify-link-once");
        let recorded = r#"[{"address":"mock-to-review@kebbie","at":1796485840,"id":"kq-4489249c11de","kind":"verify","stage":null,"text":"Lämna en kommentar på var och en av de tre rutorna på provsidan. Svara Verified när de finns där. https://claude.ai/artifact/RErucJT4jA8miCTtAw5iJn"}]"#;
        std::fs::write(state.join("kebbie-questions.json"), recorded).unwrap();
        let asked = questions::parse(&["Keep it: the page as [the mock](https://claude.ai/artifact/abc123) shows it", "Drop it: no new page"], Some("1"), false, "Do you want the clearer invoice page? See https://acme.dev/spec").unwrap();
        let mut app = test_app(Vec::new());
        app.questions = crate::kebbie_questions::as_messages(&state);
        app.questions.extend(messages::fold(&questions::record("q11", 20, "pay@web", &asked, None, None).to_string()));
        for (at, urls) in [(0, vec!["https://claude.ai/artifact/RErucJT4jA8miCTtAw5iJn"]), (1, vec!["https://claude.ai/artifact/abc123", "https://acme.dev/spec"])] {
            app.open_questions(Some(at));
            let (rows, buffer) = render(&mut app, 100, 40);
            let screen = rows.join("\n");
            for url in urls {
                assert_eq!(screen.matches(url).count(), 1, "{url} once, on its row: {screen}");
                assert_whole_link(&buffer, url, 1, "the link's row");
            }
            assert!(screen.contains("Verified när de finns där.") || screen.contains("Do you want the clearer invoice page? See"), "the words around the link stay: {screen}");
        }
        assert!(without_rowed("the page as [the mock](https://claude.ai/artifact/abc123) shows it", &["https://claude.ai/artifact/abc123".to_string()]) == "the page as the mock shows it");
        let five: Vec<String> = (1..=5).map(|at| format!("https://acme.dev/{at}")).collect();
        assert!(without_rowed(&five.join(" "), &five).contains("https://acme.dev/5"), "a link past the rows stays in the text");
    }

    #[test]
    fn a_mock_named_in_an_asks_answer_shows_as_its_own_link_row() {
        let asked = questions::parse(&["Keep it: the invoice page as the mock at https://claude.ai/artifact/abc123 shows it", "Drop it: no new page"], Some("1"), false, "Do you want the clearer invoice page?").unwrap();
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(&questions::record("q10", 20, "pay@web", &asked, None, None).to_string());
        app.open_questions(Some(0));
        let (rows, _) = render(&mut app, 100, 40);
        assert!(rows.join("\n").contains("mock    https://claude.ai/artifact/abc123"), "{}", rows.join("\n"));
    }

    #[test]
    fn a_plan_rendered_as_markdown_carries_no_escape_and_a_card_image_path_is_shown_as_text() {
        let text = markdown(&format!("# Plan {ESCAPES}\n\n- step [link](javascript:alert(1)) {ESCAPES}\n\n```sh\n{ESCAPES}\n```\n"));
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
        terminal.draw(|frame| frame.render_widget(Paragraph::new(text.clone()), frame.area())).unwrap();
        no_escape_reaches_the_terminal(terminal.backend().buffer(), "a markdown plan");
        let card = report::Card { sha: "abc".to_string(), text: format!("![alt {ESCAPES}](../../etc/passwd)\n{ESCAPES}"), file: PathBuf::from("/state/cards/x.md"), data: None };
        let lines = card_lines(&card, true, 60);
        let shown: String = lines.iter().map(|line| line.to_string()).collect::<Vec<_>>().join("\n");
        assert!(shown.contains("▣ ../../etc/passwd"), "an image is shown by its path, read by the user before anything opens it: {shown}");
        terminal.draw(|frame| frame.render_widget(Paragraph::new(lines.clone()), frame.area())).unwrap();
        no_escape_reaches_the_terminal(terminal.backend().buffer(), "a card");
    }

    const CHANGES: &str = r#"{"id":"q3","at":30,"from":"search-filters@PLACE","to":"you","text":"Approve the mock?","state":"asked","question":{"options":[{"label":"Approve","meaning":"build it","comment":false},{"label":"Approve with changes","meaning":"build it, taking your comment in","comment":true}],"recommend":1}}"#;

    fn typing(app: &App) -> (bool, bool, Option<String>) {
        let Mode::Questions(window) = &app.mode else { panic!("the questions window is open") };
        (window.typing, app.answering.is_some(), window.notice.as_ref().map(|(_, text)| text.clone()))
    }

    fn with_changes(app: &mut App) {
        let place = app.tasks.first().map(|item| item.place.clone()).unwrap_or_default();
        app.questions = messages::fold(&CHANGES.replace("PLACE", &place));
    }

    #[test]
    fn an_option_marked_for_a_comment_opens_the_field_on_its_digit_and_sends_only_with_text() {
        let mut app = test_app(Vec::new());
        with_changes(&mut app);
        app.open_questions(Some(0));
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(typing(&app), (true, false, None), "the digit opens the field instead of sending");
        assert!(render(&mut app, 100, 30).0.join("\n").contains("your comment"));
        press(&mut app, KeyCode::Enter);
        let (open, sent, notice) = typing(&app);
        assert!(open && !sent && notice.is_some_and(|notice| notice.contains("Approve with changes: write your comment first")), "empty text asks again");
        press(&mut app, KeyCode::Esc);
        assert!(!typing(&app).0, "esc goes back to the answers");
        press(&mut app, KeyCode::Enter);
        let (open, sent, _) = typing(&app);
        assert!(open && !sent, "enter on the selected marked option opens the field again");
        for character in "smaller".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        assert!(typing(&app).1, "with text it sends");
    }

    #[test]
    fn a_long_comment_wraps_onto_new_rows_and_the_field_grows_so_none_of_it_goes_out_of_sight() {
        let mut app = test_app(Vec::new());
        with_changes(&mut app);
        app.open_questions(Some(0));
        press(&mut app, KeyCode::Char('w'));
        let words = "first second third fourth fifth sixth seventh eighth ninth tenth eleventh twelfth thirteenth fourteenth fifteenth sixteenth seventeenth lastword";
        for character in words.chars() {
            press(&mut app, KeyCode::Char(character));
        }
        let screen = render(&mut app, 60, 30).0.join("\n");
        assert!(screen.contains("first") && screen.contains("lastword"), "{screen}");
    }

    fn snapshot_without(app: &mut App, id: &str) {
        app.questions.retain(|question| question.id != id);
        app.follow_questions();
    }

    #[test]
    fn a_question_answered_elsewhere_while_its_comment_is_typed_closes_the_window_and_gives_the_board_back() {
        let mut app = test_app(vec![served("search-filters"), served("payments")]);
        with_changes(&mut app);
        app.open_questions(Some(0));
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('x'));
        assert_eq!(typing(&app), (true, false, None));
        snapshot_without(&mut app, "q3");
        let (rows, _) = render(&mut app, 112, 40);
        let screen = rows.join("\n");
        assert!(!matches!(app.mode, Mode::Questions(_)), "a window with no question left would draw nothing and still take every key: {screen}");
        assert!(screen.contains("answered or closed"), "the board says why the window went: {screen}");
        crate::board::test_support::press(&mut app, KeyEvent::from(KeyCode::Down));
        assert_eq!(app.work_selected, 1, "keys move the board again");
        let (rows, _) = render(&mut app, 112, 40);
        let (x, y) = find(&rows, "search-filters")[0];
        click(&mut app, x as u16, y as u16);
        assert_eq!(app.work_selected, 0, "clicks reach the board again");
    }

    #[test]
    fn an_answer_in_flight_when_its_question_closes_elsewhere_still_lands_on_the_board() {
        let mut app = test_app(vec![served("search-filters")]);
        app.questions = three_questions();
        app.open_questions(Some(0));
        let (sender, receiver) = mpsc::channel();
        app.answering = Some(("a".to_string(), receiver));
        snapshot_without(&mut app, "b");
        assert!(matches!(app.mode, Mode::Questions(_)), "another question going leaves the window open");
        app.questions.clear();
        app.follow_questions();
        assert!(matches!(app.mode, Mode::Normal), "the last question going closes the window even mid-send");
        sender.send(Err("That question was answered already".to_string())).unwrap();
        app.poll_answer();
        assert!(app.answering.is_none(), "the answer resolves after its window closed");
        let (rows, _) = render(&mut app, 112, 40);
        assert!(rows.join("\n").contains("answered already"), "its outcome is shown: {}", rows.join("\n"));
        app.mode = Mode::Normal;
        crate::board::test_support::press(&mut app, KeyEvent::from(KeyCode::Char('i')));
        assert!(!matches!(app.mode, Mode::Questions(_)), "an empty inbox never opens an empty window");
    }

    #[test]
    fn a_sent_answer_closes_the_window_on_its_row_unless_next_question_is_on() {
        for next_question in [true, false] {
            let mut app = test_app(vec![served("search-filters")]);
            app.next_question = next_question;
            app.questions = three_questions();
            let row = app.selected_task().map(|item| item.name);
            app.open_questions(Some(0));
            let (sender, receiver) = mpsc::channel();
            app.answering = Some(("a".to_string(), receiver));
            sender.send(Ok("Answered.".to_string())).unwrap();
            app.poll_answer();
            let shown = app.toast.as_ref().map(|toast| toast.notice.headline.clone());
            match &app.mode {
                Mode::Questions(window) => assert!(next_question && window.id == "b" && shown.is_none(), "on: the window opens the next question"),
                _ => assert!(!next_question && shown.as_deref() == Some("Answered."), "off: back on the board with the answer's notice, {shown:?}"),
            }
            assert!(row.is_some() && app.selected_task().map(|item| item.name) == row, "the cursor stays on the row it answered from");
        }
    }

    #[test]
    fn an_option_without_the_mark_still_sends_on_its_digit() {
        let mut app = test_app(Vec::new());
        with_changes(&mut app);
        app.open_questions(Some(0));
        press(&mut app, KeyCode::Char('1'));
        let (open, sent, _) = typing(&app);
        assert!(!open && sent, "a plain option answers at once");
    }

    #[test]
    fn a_click_on_a_marked_option_opens_its_field_and_a_click_on_a_plain_one_only_selects_it() {
        let mut app = test_app(Vec::new());
        with_changes(&mut app);
        app.open_questions(Some(0));
        let (rows, _) = render(&mut app, 100, 30);
        let (x, y) = find(&rows, "Approve with changes")[0];
        click(&mut app, x as u16 + 1, y as u16);
        assert_eq!(typing(&app), (true, false, None));
        press(&mut app, KeyCode::Esc);
        let (rows, _) = render(&mut app, 100, 30);
        let (x, y) = find(&rows, "1  Approve")[0];
        click(&mut app, x as u16 + 3, y as u16);
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert_eq!((window.option, window.typing, app.answering.is_some()), (0, false, false), "a click never sends");
    }

    #[test]
    fn the_cards_s_and_the_enter_menu_reach_the_same_comment_field() {
        let mut app = crate::board::test_support::carded(false);
        with_changes(&mut app);
        render(&mut app, 112, 40);
        app.handle_normal(KeyEvent::from(KeyCode::Char('s')));
        assert!(matches!(app.mode, Mode::Questions(_)), "s opens the question");
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(typing(&app), (true, false, None), "from the card's s");
        app.mode = Mode::Normal;
        app.handle_normal(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Options(0)) && app.choices()[0].label == "Answer its question");
        app.handle_options(0, Some(crate::keys::Act::Options), KeyEvent::from(KeyCode::Enter));
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(typing(&app), (true, false, None), "from the enter menu");
    }

    fn planned_row() -> App {
        let mut app = crate::board::test_support::carded(false);
        let place = app.tasks[0].place.clone();
        app.questions = messages::fold(&crate::board::test_support::PLAN.replace("payload@api", &format!("search-filters@{place}")));
        render(&mut app, 112, 40);
        app
    }

    fn feed(app: &mut App, bytes: &[KeyCode]) {
        for code in bytes {
            crate::board::test_support::press(app, KeyEvent::from(*code));
        }
    }

    #[test]
    fn enters_and_arrows_on_a_plans_row_never_approve_it() {
        let opened = std::time::Instant::now();
        crate::board::clock::pin_instant(opened);
        let mut app = planned_row();
        feed(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Enter, KeyCode::Enter]);
        let Mode::Questions(window) = &app.mode else { panic!("the burst opens the window") };
        assert!(app.answering.is_none() && !window.confirming && window.notice.is_none(), "Enters right after the window opens do nothing");
        crate::board::clock::pin_instant(opened + SETTLE);
        feed(&mut app, &[KeyCode::Enter]);
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(app.answering.is_none() && window.confirming, "an Enter once the window settled takes the highlighted approve, which still waits for y");
        crate::board::clock::pin_instant(opened);
        let mut app = planned_row();
        feed(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Down, KeyCode::Up, KeyCode::Enter, KeyCode::Enter, KeyCode::Right, KeyCode::Left, KeyCode::Enter]);
        assert!(app.answering.is_none(), "arrows onto Approve and Enter only ask for the confirm");
        let mut app = planned_row();
        feed(&mut app, &[KeyCode::Enter, KeyCode::Esc, KeyCode::Char('['), KeyCode::Char('B')]);
        assert!(app.answering.is_none(), "an arrow split into esc and letters answers nothing");
    }

    #[test]
    fn a_plans_approve_waits_for_y_and_any_other_key_takes_it_back() {
        let mut app = planned_row();
        feed(&mut app, &[KeyCode::Char('s'), KeyCode::Char('a')]);
        let (_, sent, notice) = typing(&app);
        assert!(!sent && notice.as_deref() == Some("Approve the plan as written? y sends it, any other key goes back."), "{notice:?}");
        feed(&mut app, &[KeyCode::Enter]);
        assert_eq!(typing(&app), (false, false, None), "Enter is not the confirm");
        feed(&mut app, &[KeyCode::Char('a')]);
        let (sender, receiver) = std::sync::mpsc::channel();
        app.answering = Some(("other".to_string(), receiver));
        feed(&mut app, &[KeyCode::Char('y')]);
        let Mode::Questions(window) = &app.mode else { panic!() };
        assert!(window.confirming && window.notice.as_ref().is_some_and(|(_, text)| text.starts_with("An answer is still sending")), "y mid-send says so and keeps the confirm");
        drop(sender);
        app.answering = None;
        feed(&mut app, &[KeyCode::Esc]);
        feed(&mut app, &[KeyCode::Down, KeyCode::Up, KeyCode::Enter, KeyCode::Char('y')]);
        assert!(typing(&app).1, "picked, chosen, then y sends it");
    }

    #[test]
    fn enter_sends_the_highlighted_answer_once_the_window_has_been_open_half_a_second() {
        let opened = std::time::Instant::now();
        crate::board::clock::pin_instant(opened);
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(crate::board::test_support::QUESTION);
        app.open_questions(Some(0));
        crate::board::clock::pin_instant(opened + SETTLE - Duration::from_millis(1));
        press(&mut app, KeyCode::Enter);
        assert_eq!(typing(&app), (false, false, None), "an Enter before 500 ms does nothing and says nothing");
        crate::board::clock::pin_instant(opened + SETTLE);
        press(&mut app, KeyCode::Enter);
        let Mode::Questions(window) = &app.mode else { panic!() };
        let recommended = app.questions[0].question.as_ref().map(|question| question.recommend.saturating_sub(1));
        assert!(typing(&app).1 && Some(window.option) == recommended, "the preselected, recommended answer goes on Enter");
    }

    #[test]
    fn an_enter_right_after_the_next_question_opens_waits_half_a_second() {
        let answered = std::time::Instant::now();
        crate::board::clock::pin_instant(answered - SETTLE);
        let mut app = test_app(vec![served("search-filters")]);
        (app.next_question, app.tab_questions) = (true, true);
        app.questions = three_questions();
        app.open_questions(Some(0));
        crate::board::clock::pin_instant(answered);
        let (sender, receiver) = mpsc::channel();
        app.answering = Some(("a".to_string(), receiver));
        sender.send(Ok("Answered.".to_string())).unwrap();
        app.poll_answer();
        press(&mut app, KeyCode::Enter);
        let Mode::Questions(window) = &app.mode else { panic!("the next question is open") };
        assert!(window.id == "b" && app.answering.is_none(), "an Enter right after the advance sends nothing");
        crate::board::clock::pin_instant(answered + SETTLE);
        press(&mut app, KeyCode::Enter);
        assert!(typing(&app).1, "an Enter 500 ms later sends the second question's answer");
        crate::board::clock::pin_instant(answered + SETTLE * 2);
        app.answering = None;
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Enter);
        assert!(app.answering.is_none(), "Tab to another question settles again too");
    }

    #[test]
    fn a_picked_answer_goes_on_enter_at_once() {
        crate::board::clock::pin_instant(std::time::Instant::now());
        let mut app = test_app(Vec::new());
        app.questions = messages::fold(crate::board::test_support::QUESTION);
        app.open_questions(Some(0));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(typing(&app).1, "a picked answer goes on Enter");
    }

    #[test]
    fn a_plans_commented_answers_need_their_comment_too() {
        let mut app = test_app(Vec::new());
        long_plan(&mut app);
        app.open_questions(Some(1));
        press(&mut app, KeyCode::Char('r'));
        press(&mut app, KeyCode::Enter);
        let (open, sent, notice) = typing(&app);
        assert!(open && !sent && notice.is_some_and(|notice| notice.starts_with("Ask for changes")), "a plan asked before the mark existed still needs the text");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('a'));
        assert!(!typing(&app).1, "approve asks for its confirm");
        press(&mut app, KeyCode::Char('y'));
        assert!(typing(&app).1, "y sends it");
    }
}

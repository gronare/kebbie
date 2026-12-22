use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::{Clear, Paragraph, Wrap};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::evidence;
use crate::notice::{Notice, Tone};
use crate::report;
use crate::tasks;
use super::card::{indented, push_card_lines};
use super::detail::tests_spans;
use super::editor::{MessageEditor, Rewrite};
use super::{App, Hit, Mode};
use super::steps::mark_color;
use super::widgets::{GREEN, MAUVE, MUTED, SURFACE, TEXT, YELLOW, bold, centered, cut, fit, modal_block, rule, section_header, style, text_width, wrap};

// What the push window marks on its commits: which the user accepted, their subtasks by number and title, the subtasks pushed already and those with no commit yet, and the last of the pushable run.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Marks {
    accepted: Vec<bool>,
    steps: Vec<Option<tasks::SubtaskState>>,
    numbers: Vec<Option<usize>>,
    titles: Vec<Option<String>>,
    stays: Vec<tasks::Subtask>,
    rows: Vec<Option<tasks::Placed>>,
    through: Option<usize>,
    run: bool,
    working: bool,
    bound: Option<usize>,
    before: Option<Box<Before>>,
}

// What the window says above the commits: what the task waits for, where the push goes, the default branch none of its commits is on, and the subtasks pushed already.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Before {
    pushed: Vec<usize>,
    waits: Option<String>,
    to: Option<To>,
    base: Option<String>,
}

// The branches a repo with push.branch offers, and the one picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct To {
    offers: Vec<crate::push_target::Offer>,
    at: usize,
}

impl Marks {
    pub(super) fn of(commits: &[tasks::Commit], accepted: Vec<bool>, subtasks: &tasks::Subtasks, last: Option<&str>) -> Self {
        let subtask = |commit: &tasks::Commit| subtasks.holding(&commit.sha);
        Self {
            steps: commits.iter().map(|commit| subtask(commit).map(|subtask| subtask.state.clone())).collect(),
            numbers: commits.iter().map(|commit| subtask(commit).map(|subtask| subtask.number)).collect(),
            titles: commits.iter().map(|commit| subtask(commit).map(|subtask| subtask.title.clone())).collect(),
            stays: subtasks.items.iter().filter(|subtask| subtask.commits.is_empty()).cloned().collect(),
            rows: commits.iter().map(|commit| subtasks.order.iter().find(|row| row.sha == commit.sha).cloned()).collect(),
            through: last.and_then(|last| commits.iter().position(|commit| commit.sha == last)),
            run: subtasks.listed(),
            accepted,
            working: false,
            before: (!subtasks.pushed.is_empty()).then(|| Box::new(Before { pushed: subtasks.pushed.iter().map(|subtask| subtask.number).collect(), ..Before::default() })),
            bound: commits.iter().position(|commit| subtasks.order.iter().find(|row| row.sha == commit.sha).and_then(|row| row.stage.as_deref()).is_some_and(|stage| tasks::rollout::held_by(&subtasks.stages, stage).is_some()) || subtasks.out_of_stage.as_deref() == Some(commit.sha.as_str())),
        }
    }

    // A task that waits for another is pushed from this window ahead of it, so the window says what it waits for before y or p.
    pub(super) fn waiting(self, waits: Option<String>) -> Self {
        let before = Before { waits, ..self.before.map(|before| *before).unwrap_or_default() };
        Self { before: Some(Box::new(before)), ..self }
    }

    // A repo with push.branch names where the push goes before y or p, its rule first.
    pub(super) fn to(self, offers: Vec<crate::push_target::Offer>) -> Self {
        let before = Before { to: (!offers.is_empty()).then_some(To { offers, at: 0 }), ..self.before.map(|before| *before).unwrap_or_default() };
        Self { before: Some(Box::new(before)), ..self }
    }

    // The default branch, so the window says the commits it lists are none of them on it.
    pub(super) fn based(self, base: Option<String>) -> Self {
        let before = Before { base, ..self.before.map(|before| *before).unwrap_or_default() };
        Self { before: Some(Box::new(before)), ..self }
    }

    fn base(&self) -> &str {
        self.before.as_ref().and_then(|before| before.base.as_deref()).map_or("the default branch", |base| base.strip_prefix("origin/").unwrap_or(base))
    }

    fn offered(&self) -> Option<&To> {
        self.before.as_ref().and_then(|before| before.to.as_ref())
    }

    // t moves to the next branch the repo offers.
    pub(super) fn next_target(self) -> Self {
        let before = self.before.map(|before| Box::new(Before { to: before.to.map(|to| To { at: (to.at + 1) % to.offers.len(), ..to }), ..*before }));
        Self { before, ..self }
    }

    // None follows the repo's rule; only a branch picked with t goes as its template.
    pub(super) fn chosen(&self) -> Option<String> {
        self.offered().filter(|to| to.at > 0).and_then(|to| to.offers.get(to.at)).map(|offer| offer.template.clone())
    }

    pub(super) fn picks_target(&self) -> bool {
        self.offered().is_some_and(|to| to.offers.len() > 1)
    }

    // While its agent works, the window pushes only the accepted run and rewrites nothing.
    pub(super) fn while_working(self, working: bool) -> Self {
        Self { working, ..self }
    }

    pub(super) fn through(&self) -> Option<usize> {
        self.through
    }

    // Never past a stage that is not met: the commit before the first one it holds is the last a push may take.
    pub(super) fn last_pushable(&self, commits: usize) -> usize {
        let last = if self.working { self.through.unwrap_or(0) } else { commits.saturating_sub(1) };
        self.bound.map_or(last, |bound| last.min(bound.saturating_sub(1)))
    }

    pub(super) fn step_of(&self, index: usize) -> Option<usize> {
        self.numbers.get(index).copied().flatten()
    }

    // What p pushes through: with subtasks, the end of the pushable run whatever is picked; without, the commit picked.
    pub(super) fn end_of(&self, index: usize) -> usize {
        match self.through.filter(|_| self.run) {
            Some(through) => through,
            None => index,
        }
    }

    // Whether p pushes the pushable run rather than the commits up to the one picked.
    pub(super) fn pushes_run(&self) -> bool {
        self.run && self.through.is_some()
    }

    fn opens_step(&self, index: usize) -> bool {
        index == 0 || self.step_of(index) != self.step_of(index - 1)
    }

    // Reads the task's state, so only the board's own keys call it, never a test.
    pub(super) fn read(path: &Path, commits: &[tasks::Commit], working: bool) -> Self {
        let subtasks = tasks::subtasks_for(path, working);
        let marked = tasks::accepted_in(path);
        let accepted = commits.iter().map(|commit| marked.iter().any(|(sha, accepted)| *sha == commit.sha && *accepted)).collect();
        Self::of(commits, accepted, &subtasks, tasks::last_accepted_through(&marked, &subtasks).as_deref())
    }

    fn any_accepted(&self) -> bool {
        self.accepted.contains(&true)
    }

    fn stepped(&self) -> bool {
        self.numbers.iter().any(Option::is_some) || !self.stays.is_empty()
    }

    pub(super) fn start(&self) -> usize {
        self.through.unwrap_or(0)
    }

    fn tick(&self, index: usize) -> Span<'static> {
        if self.accepted.get(index) == Some(&true) { Span::styled("✓ ", style(GREEN)) } else { Span::raw("  ") }
    }

    // How many of the listed commits a subtask holds; None counts those outside every subtask.
    fn held_by(&self, number: Option<usize>) -> usize {
        self.numbers.iter().filter(|held| **held == number).count()
    }

    // The heading over a run of commits: the subtask's mark, number and whole title, and how many commits it brings; commits outside every subtask get one too, so none reads as part of the subtask above it.
    fn heading(&self, index: usize, width: usize) -> Vec<Line<'static>> {
        let number = self.step_of(index);
        let run = self.numbers[index..].iter().take_while(|held| **held == number).count();
        let again = self.numbers[..index].contains(&number);
        let total = self.held_by(number);
        let count = if again { format!("{run} more of its {total} commits") } else if run == 1 { "1 commit".to_string() } else { format!("{run} commits") };
        let (mark, title) = match (self.steps.get(index).cloned().flatten(), self.titles.get(index).cloned().flatten()) {
            (Some(state), Some(title)) => (Span::styled(format!("{} ", tasks::subtask_mark(&state)), style(mark_color(&state))), title),
            _ => (Span::styled("! ", style(YELLOW)), "In no subtask".to_string()),
        };
        let lead = vec![Span::raw("  "), mark, self.number(number)];
        let room = width.saturating_sub(lead.iter().map(Span::width).sum::<usize>());
        let said = format!("{title}{} · {count}", if again { ", continued" } else { "" });
        wrap(&said, room.max(12), 6).into_iter().enumerate().map(|(row, part)| {
            let mut spans = if row == 0 { lead.clone() } else { vec![Span::raw(" ".repeat(width.saturating_sub(room)))] };
            spans.push(Span::styled(part, bold(TEXT)));
            Line::from(spans)
        }).collect()
    }

    // What a push through the commit at end takes, by subtask: "subtask 4", "1 of subtask 4's 5 commits"; None without subtasks.
    fn takes(&self, end: usize) -> Option<String> {
        if !self.stepped() {
            return None;
        }
        let mut whole: Vec<usize> = Vec::new();
        let mut parts: Vec<String> = Vec::new();
        let taken = &self.numbers[..=end.min(self.numbers.len().saturating_sub(1))];
        let mut seen: Vec<Option<usize>> = Vec::new();
        for number in taken {
            if seen.contains(number) {
                continue;
            }
            seen.push(*number);
            let (count, total) = (taken.iter().filter(|held| *held == number).count(), self.held_by(*number));
            match number {
                Some(number) if count == total => whole.push(*number),
                Some(number) => parts.push(format!("{count} of subtask {number}'s {total} commits")),
                None => parts.push(format!("{count} in no subtask")),
            }
        }
        let mut said = Vec::new();
        if !whole.is_empty() {
            said.push(format!("{} {}", if whole.len() == 1 { "subtask" } else { "subtasks" }, numbers_said(&whole)));
        }
        said.extend(parts);
        Some(and_said(&said))
    }

    fn number_width(&self) -> usize {
        self.numbers.iter().flatten().copied().chain(self.stays.iter().map(|subtask| subtask.number)).map(|number| number.to_string().len()).max().unwrap_or(0)
    }

    fn number(&self, number: Option<usize>) -> Span<'static> {
        let shown = number.map(|number| number.to_string()).unwrap_or_default();
        Span::styled(format!("{shown:>width$} ", width = self.number_width()), style(MUTED))
    }

    fn row(&self, index: usize) -> Option<&tasks::Placed> {
        self.rows.get(index).and_then(Option::as_ref)
    }

    // A group's bracket down the left of its commits: ┌ on the first, │ between, └ on the last.
    fn bracket(&self, index: usize) -> Option<&'static str> {
        let group = self.row(index)?.group.as_deref()?;
        let same = |at: usize| self.row(at).and_then(|row| row.group.as_deref()) == Some(group);
        let above = index > 0 && same(index - 1);
        let below = same(index + 1);
        Some(match (above, below) {
            (false, true) => "┌",
            (true, true) => "│",
            (true, false) => "└",
            (false, false) => "[",
        })
    }

    fn grouped(&self) -> bool {
        self.rows.iter().flatten().any(|row| row.group.is_some())
    }

    // What follows a commit's subject: its own test run and, for one kebbie moved, where it came from.
    fn tail(&self, index: usize) -> Vec<Span<'static>> {
        let Some(row) = self.row(index) else { return Vec::new() };
        let mut spans = Vec::new();
        if let Some(tests) = &row.tests {
            spans.push(match tests.state {
                kebbie_hub_protocol::TestsState::Passed => Span::styled("  tests ✓", style(GREEN)),
                kebbie_hub_protocol::TestsState::Failed => Span::styled("  tests ✗", style(YELLOW)),
                kebbie_hub_protocol::TestsState::Running => Span::styled("  testing…", style(MUTED)),
                kebbie_hub_protocol::TestsState::NotRun => Span::styled("  not tested", style(MUTED)),
            });
        }
        if let Some(moved) = &row.moved {
            spans.push(Span::styled(format!("  ↑ moved from {}", moved.from), style(MUTED)));
        }
        spans
    }
}

// 1–3 for a run of three or more, else 1 and 3.
fn numbers_said(numbers: &[usize]) -> String {
    let run = numbers.windows(2).all(|pair| pair[1] == pair[0] + 1);
    if run && numbers.len() > 2 {
        return format!("{}–{}", numbers[0], numbers[numbers.len() - 1]);
    }
    and_said(&numbers.iter().map(usize::to_string).collect::<Vec<_>>())
}

fn and_said(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

const THROUGH: &str = "  ◂ through here";

fn commit_line(commit: &tasks::Commit, index: usize, active: bool, marks: &Marks, width: usize) -> Line<'static> {
    let subject = commit.message.lines().next().unwrap_or_default().to_string();
    let mut spans = vec![Span::raw(if active { "▸ " } else { "  " })];
    if marks.any_accepted() || marks.stepped() {
        spans.push(marks.tick(index));
    }
    if marks.stepped() {
        spans.push(marks.number(None));
    }
    if marks.grouped() {
        spans.push(Span::styled(format!("{} ", marks.bracket(index).unwrap_or(" ")), style(MAUVE)));
    }
    spans.extend([Span::styled(commit.sha.chars().take(7).collect::<String>(), style(MUTED)), Span::raw(" ")]);
    let through = marks.through == Some(index);
    let extra = marks.tail(index);
    let tail = if through { text_width(THROUGH) } else { 0 } + extra.iter().map(Span::width).sum::<usize>();
    let used: usize = spans.iter().map(Span::width).sum::<usize>() + tail;
    let subject = if tail > 0 { cut(&subject, width.saturating_sub(used)) } else { subject };
    spans.push(Span::styled(subject, if active { bold(MAUVE) } else { style(TEXT) }));
    spans.extend(extra);
    if through {
        spans.push(Span::styled(THROUGH, style(GREEN)));
    }
    fit(spans, width).style(if active { Style::new().bg(SURFACE) } else { Style::new() })
}

// A subtask with no commit yet, under the commits, so the user sees what stays.
fn stays_line(step: &tasks::Subtask, marks: &Marks, width: usize) -> Line<'static> {
    let what = if step.state == tasks::SubtaskState::InProgress { "in progress, stays" } else { "planned" };
    fit(vec![
        Span::raw("  "), Span::styled(format!("{} ", tasks::subtask_mark(&step.state)), style(MUTED)), marks.number(Some(step.number)), Span::raw(" ".repeat(8)),
        Span::styled(step.title.clone(), style(MUTED)), Span::styled(format!("  {what}"), style(MUTED)),
    ], width)
}

// Where in the push window's body the COMMITS header and each commit are, since subtask headings sit between the commits.
#[derive(Debug, PartialEq)]
pub(super) struct Rows {
    pub header: usize,
    pub commits: Vec<usize>,
}

// The push window's body at a width, and where its commits are; the keys are drawn under it by `push_keys`.
pub(super) fn push_lines(card: Option<&(report::Card, bool)>, tests: Option<&evidence::Shown>, commits: &[tasks::Commit], marks: &Marks, selected: usize, width: usize) -> (Vec<Line<'static>>, Rows) {
    let mut lines: Vec<Line> = Vec::new();
    if let Some((card, current)) = card {
        lines.extend(push_card_lines(card, *current, width));
        lines.push(Line::default());
    }
    if let Some(tests) = tests {
        lines.push(section_header("TESTS", Vec::new(), width));
        lines.push(indented(Line::from(tests_spans(tests, width.saturating_sub(4))), 2));
        lines.push(Line::default());
    }
    if let Some(waits) = marks.before.as_ref().and_then(|before| before.waits.as_ref()) {
        lines.push(section_header("WAITS", Vec::new(), width));
        let said = format!("{waits} Pushing it now puts it out before them.");
        lines.extend(wrap(&said, width.saturating_sub(2), 6).into_iter().map(|part| Line::from(vec![Span::raw("  "), Span::styled(part, style(YELLOW))])));
        lines.push(Line::default());
    }
    if let Some(to) = marks.offered() {
        lines.push(section_header("TO", Vec::new(), width));
        for (index, offer) in to.offers.iter().enumerate() {
            let picked = index == to.at;
            let (branch, about) = offer.shown.split_once(" · ").map_or((offer.shown.as_str(), None), |(branch, about)| (branch, Some(about)));
            let mut spans = vec![Span::raw(if picked { "▸ " } else { "  " }), Span::styled(branch.to_string(), if picked { bold(MAUVE) } else { style(TEXT) })];
            if let Some(about) = about {
                spans.push(Span::styled(format!("  {about}"), style(if picked && index + 1 == to.offers.len() { YELLOW } else { MUTED })));
            }
            lines.push(fit(spans, width));
        }
        lines.push(Line::default());
    }
    let none_out = format!("{}, none on {} yet", commits.len(), marks.base());
    let header = lines.len();
    lines.push(section_header("COMMITS", vec![Span::styled(none_out, style(MUTED))], width));
    if let Some(pushed) = marks.before.as_ref().map(|before| &before.pushed).filter(|pushed| !pushed.is_empty()) {
        let (word, verb) = if pushed.len() == 1 { ("Subtask", "is") } else { ("Subtasks", "are") };
        lines.push(Line::from(vec![Span::raw("  "), Span::styled(format!("{word} {} {verb} pushed already; only what is listed here goes out.", numbers_said(pushed)), style(MUTED))]));
    }
    let mut at = Vec::with_capacity(commits.len());
    for (index, commit) in commits.iter().enumerate() {
        if marks.stepped() && marks.opens_step(index) {
            lines.extend(marks.heading(index, width));
        }
        at.push(lines.len());
        lines.push(commit_line(commit, index, index == selected, marks, width));
    }
    lines.extend(marks.stays.iter().map(|step| stays_line(step, marks, width)));
    if let Some(commit) = commits.get(selected) {
        lines.push(Line::default());
        lines.push(section_header("MESSAGE", vec![Span::styled(commit.sha.chars().take(7).collect::<String>(), style(MUTED))], width));
        let bar = || Span::styled("▎ ", style(MAUVE));
        for line in commit.message.lines() {
            let wrapped = if line.is_empty() { vec![String::new()] } else { wrap(line, width.saturating_sub(4), 6) };
            lines.extend(wrapped.into_iter().map(|part| Line::from(vec![Span::raw("  "), bar(), Span::styled(part, style(TEXT))])));
        }
    }
    (lines, Rows { header, commits: at })
}

// With subtasks and a pushable run, selected is the run's last commit; with subtasks each push says which of them it takes.
pub(super) fn push_keys(commits: usize, selected: usize, marks: &Marks, scrolls: bool) -> Line<'static> {
    let (through, working, run) = (marks.through, marks.working, marks.pushes_run());
    let takes = |end: usize| marks.takes(end).map(|takes| format!(" ({takes})")).unwrap_or_default();
    let the_run = || if selected == 0 { format!("p push the accepted run, 1 commit{}", takes(selected)) } else { format!("p push the accepted run, {} commits{}", selected + 1, takes(selected)) };
    if working {
        let mut keys = if run { format!("{}, the task keeps working", the_run()) } else { format!("p push {} accepted{}, the task keeps working", selected + 1, takes(selected)) };
        if through.is_some_and(|through| through > 0) {
            keys.push_str(" · ↑ ↓ commit");
        }
        if scrolls {
            keys.push_str(" · pgup pgdn scroll");
        }
        keys.push_str(" · esc cancel");
        return Line::from(vec![Span::styled("Push?  ", style(YELLOW)), Span::styled(keys, style(MUTED))]);
    }
    let keep = if run {
        format!("{} and keep it open", the_run())
    } else if through == Some(selected) {
        format!("p push {} accepted{}, the task keeps working", selected + 1, takes(selected))
    } else if commits > 1 {
        format!("p push the first {}{} and keep it open", selected + 1, takes(selected))
    } else {
        "p push and keep it open".to_string()
    };
    let all = commits.saturating_sub(1);
    let mut keys = if commits > 1 {
        format!("y push all {commits}{} and close · {keep} · e edit message · s squash into one · ↑ ↓ commit", takes(all))
    } else {
        format!("y push and close · {keep} · e edit message")
    };
    if scrolls {
        keys.push_str(" · pgup pgdn scroll");
    }
    keys.push_str(" · esc cancel");
    Line::from(vec![Span::styled("Push?  ", style(YELLOW)), Span::styled(keys, style(MUTED))])
}

// Where the push window's body is scrolled to; free once PgUp, PgDn or the wheel moved it, else it follows the selected commit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Scroll {
    top: u16,
    free: bool,
}

// What p finds on its thread: the commits to offer with their marks, card and tests, or why there is nothing to push yet.
pub(super) enum Opening {
    Window(Box<Opened>),
    Said(crate::sh::Result<String>),
}

pub(super) struct Opened {
    pub commits: Vec<tasks::Commit>,
    pub selected: usize,
    pub card: Option<(report::Card, bool)>,
    pub tests: Option<evidence::Shown>,
    pub marks: Marks,
    pub scroll: Scroll,
}

fn opening(path: &Path, busy: bool, turn: bool, held: bool, waits: Option<String>) -> Opening {
    let commits = match tasks::commits(path) {
        Ok(commits) if commits.is_empty() => return Opening::Said(Notice::new(Tone::NotNow, "Nothing to push: it has no commits yet").ok()),
        Ok(commits) => commits,
        Err(error) => return Opening::Said(Err(error)),
    };
    let base = crate::repo::main_checkout(path).and_then(|repo| crate::repo::default_branch(&repo)).ok();
    let marks = Marks::read(path, &commits, turn).while_working(busy).waiting(waits).to(tasks::push_offers(path)).based(base);
    if busy && marks.through().is_none() {
        return Opening::Said(Notice::new(Tone::NotNow, "Not yet: its Claude is still working").next("This opens once it reports, or once you accept its first subtask.").ok());
    }
    let selected = if held { commits.len() - 1 } else { marks.start() };
    Opening::Window(Box::new(Opened { selected, card: report::card_for(path), tests: evidence::for_path(path), marks, commits, scroll: Scroll::default() }))
}

// A push goes out ahead of the tasks its task waits for; a wait for the lead orders no push.
fn waited_past(item: &crate::status::Item) -> Option<String> {
    item.waits_on.as_ref().filter(|waits| !waits.after.is_empty()).map(|waits| waits.line.clone())
}

impl App {
    // p reads the task's commits on a thread while a small window says so; esc closes it and what the thread finds is dropped.
    pub(super) fn open_push(&mut self, item: &crate::status::Item, path: PathBuf) {
        let (busy, turn, held) = (super::options::busy(item), item.turn_under_way(), item.held_by_uncommitted().is_some());
        let waits = waited_past(item);
        let (sender, read) = mpsc::channel();
        let reading = path.clone();
        thread::spawn(move || {
            let _ = sender.send(opening(&reading, busy, turn, held, waits));
        });
        self.mode = Mode::PushOpening { path, label: format!("Reading {}'s commits…", item.name), read };
    }

    pub(super) fn poll_push_opening(&mut self) {
        let Mode::PushOpening { read, .. } = &self.mode else { return };
        let opened = match read.try_recv() {
            Ok(opened) => opened,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Opening::Said(Err("Reading its commits stopped without an answer.".to_string())),
        };
        let Mode::PushOpening { path, .. } = std::mem::replace(&mut self.mode, Mode::Normal) else { return };
        match opened {
            Opening::Window(opened) => {
                let Opened { commits, selected, card, tests, marks, scroll } = *opened;
                self.mode = Mode::ConfirmPush { path, commits, selected, card, tests, marks, scroll };
            }
            Opening::Said(said) => {
                self.about_path("push", &path);
                self.show(said);
            }
        }
    }
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_push(&mut self, path: PathBuf, commits: Vec<tasks::Commit>, selected: usize, (card, tests, marks): (Option<(report::Card, bool)>, Option<evidence::Shown>, Marks), scroll: Scroll, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y' | 'e' | 's') if marks.working => self.mode = Mode::ConfirmPush { path, commits, selected, card, tests, marks, scroll },
            KeyCode::Char(key @ ('y' | 'p')) => {
                let keep_open = key == 'p';
                let end = marks.end_of(selected);
                let through = if keep_open { commits.get(end) } else { commits.last() };
                let Some(through) = through.map(|commit| commit.sha.clone()) else { return };
                let name = self.tasks.iter().find(|item| item.path.as_deref() == Some(path.as_path())).map_or_else(|| crate::repo::name_of(&path), |item| item.name.clone());
                let label = self.push_label(&name);
                let pushed = path.clone();
                let to = marks.chosen();
                self.push_in_background(label, vec![(name, path)], move |pusher| pusher(&pushed, Some(&through), keep_open, to.as_deref()));
            }
            KeyCode::Char('t') if marks.picks_target() => self.mode = Mode::ConfirmPush { path, commits, selected, card, tests, marks: marks.next_target(), scroll },
            KeyCode::Up | KeyCode::Char('k') => self.mode = Mode::ConfirmPush { path, commits, selected: selected.saturating_sub(1), card, tests, marks, scroll: scroll.follow() },
            KeyCode::Down | KeyCode::Char('j') => {
                let selected = (selected + 1).min(marks.last_pushable(commits.len()));
                self.mode = Mode::ConfirmPush { path, commits, selected, card, tests, marks, scroll: scroll.follow() };
            }
            KeyCode::PageUp => self.mode = Mode::ConfirmPush { path, commits, selected, card, tests, marks, scroll: scroll.by(-10) },
            KeyCode::PageDown => self.mode = Mode::ConfirmPush { path, commits, selected, card, tests, marks, scroll: scroll.by(10) },
            KeyCode::Char('s') if commits.len() > 1 => {
                let (sender, receiver) = mpsc::channel();
                let draft_path = path.clone();
                thread::spawn(move || {
                    let _ = sender.send(tasks::draft_squash_message(&draft_path));
                });
                let mut editor = MessageEditor::new(path, commits, (0, Scroll::default()), (card, tests, marks), Rewrite::Squash, "");
                editor.text.set_placeholder_text("Claude is drafting a message from the commits and the diff…");
                editor.draft = Some(receiver);
                self.mode = Mode::EditMessage(Box::new(editor));
            }
            KeyCode::Char('e') => {
                let Some(commit) = commits.get(selected) else { return };
                let (sha, message) = (commit.sha.clone(), commit.message.clone());
                self.mode = Mode::EditMessage(Box::new(MessageEditor::new(path, commits, (selected, scroll), (card, tests, marks), Rewrite::Reword(sha), &message)));
            }
            _ => {}
        }
    }
}

impl Scroll {
    pub(super) fn follow(self) -> Self {
        Self { free: false, ..self }
    }

    pub(super) fn by(self, rows: i32) -> Self {
        Self { top: (i32::from(self.top) + rows).clamp(0, i32::from(u16::MAX)) as u16, free: true }
    }

    fn settle(self, selected: u16, header: u16, height: u16, last: u16) -> Self {
        let mut top = self.top;
        if !self.free {
            top = top.min(selected).max((selected + 1).saturating_sub(height));
            if selected - header < height {
                top = top.min(header);
            }
        }
        Self { top: top.min(last), ..self }
    }
}

const PUSH_WIDTH: u16 = 96;

pub(super) fn draw_push(frame: &mut Frame, app: &mut App) -> Vec<(Rect, Hit)> {
    let Mode::ConfirmPush { commits, selected, card, tests, marks, scroll, .. } = &mut app.mode else { return Vec::new() };
    let width = PUSH_WIDTH.min(frame.area().width.saturating_sub(4));
    let inner_width = width.saturating_sub(4);
    let (lines, placed) = push_lines(card.as_ref(), tests.as_ref(), commits, marks, *selected, inner_width as usize);
    super::link::note_lines(&lines);
    let mut starts = Vec::with_capacity(lines.len() + 1);
    let mut rows = 0u16;
    for line in &lines {
        starts.push(rows);
        rows = rows.saturating_add(Paragraph::new(line.clone()).wrap(Wrap { trim: false }).line_count(inner_width) as u16);
    }
    starts.push(rows);
    let body_rows = rows;
    let end = marks.end_of(*selected);
    let keys_rows = |scrolls: bool| Paragraph::new(push_keys(commits.len(), end, marks, scrolls)).wrap(Wrap { trim: false }).line_count(inner_width) as u16;
    let room = frame.area().height.saturating_sub(4);
    let scrolls = body_rows + 1 + keys_rows(false) > room;
    let mut keys = push_keys(commits.len(), end, marks, scrolls);
    if marks.picks_target() {
        keys.spans.push(Span::styled(" · t branch", style(MUTED)));
    }
    let foot_rows = keys_rows(scrolls);
    let area = centered(frame.area(), width, body_rows + 1 + foot_rows + 2);
    let block = modal_block("push".to_string());
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    let [body, line, foot] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(foot_rows)]).areas(inner);
    let commit_row = |index: usize| starts[placed.commits[index]];
    *scroll = scroll.settle(commit_row(*selected), starts[placed.header], body.height, body_rows.saturating_sub(body.height));
    let top = scroll.top;
    frame.render_widget(Paragraph::new(lines.clone()).wrap(Wrap { trim: false }).scroll((top, 0)), body);
    frame.render_widget(Paragraph::new(rule(inner_width as usize)), line);
    frame.render_widget(Paragraph::new(keys).wrap(Wrap { trim: false }), foot);
    let mut hits = Vec::new();
    for index in 0..commits.len() {
        let Some(row) = commit_row(index).checked_sub(top) else { continue };
        if row < body.height {
            hits.push((Rect::new(area.x, body.y + row, area.width, 1), Hit::Commit(index)));
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ratatui::text::Line;

    use super::*;
    use crate::board::widgets::{GREEN, MUTED, YELLOW};
    use crate::evidence;
    use crate::report;
    use crate::tasks;

    #[test]
    fn the_window_warns_of_the_tasks_a_push_goes_out_before_and_not_of_a_wait_for_the_lead() {
        let mut item = crate::status::tests::task(Some("idle"), Some("blocked"), 1);
        let waits = |after: &[(&str, &str)]| crate::tasks::WaitsOn { after: after.iter().map(|(address, state)| (address.to_string(), state.to_string())).collect(), names: Vec::new(), line: "Waits.".to_string() };
        item.waits_on = Some(waits(&[("rounding@api", "working")]));
        assert_eq!(waited_past(&item).as_deref(), Some("Waits."));
        item.waits_on = Some(waits(&[]));
        assert_eq!(waited_past(&item), None);
    }

    #[test]
    fn p_reads_the_commits_behind_a_small_window_that_esc_closes() {
        use crate::board::test_support::*;
        use ratatui::crossterm::event::KeyCode;
        let mut item = served("billing");
        item.path = Some(PathBuf::from("/nowhere/kebbie-push-opening"));
        let mut app = test_app(vec![item]);
        app.act(crate::keys::Act::Push);
        assert!(matches!(app.mode, Mode::PushOpening { .. }), "p opens at once");
        assert!(render(&mut app, 100, 30).0.join("\n").contains("Reading billing's commits…"));
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal), "esc closes it");
        app.act(crate::keys::Act::Push);
        let start = std::time::Instant::now();
        while matches!(app.mode, Mode::PushOpening { .. }) {
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "the read never came");
            app.poll_push_opening();
        }
        assert!(matches!(app.mode, Mode::Message(_)), "what it found shows once read");
    }

    #[test]
    fn the_push_dialog_parts_the_card_tests_commits_and_message_under_their_own_headers() {
        let text = |lines: &[Line]| lines.iter().map(|line| line.spans.iter().map(|span| span.content.to_string()).collect::<String>()).collect::<Vec<_>>().join("\n");
        let commits = vec![tasks::Commit { sha: "1111111aaaa".to_string(), message: "Add refunds\n\nso a customer gets money back".to_string() }, tasks::Commit { sha: "2222222bbbb".to_string(), message: "Show refunds".to_string() }];
        let card = report::Card { sha: "abcdef0123".to_string(), text: "Refunds show on the **billing** page.\n\n![the refund row](/tmp/kebbie-shots/refund.png)\nTo check: 30 days.".to_string(), file: PathBuf::from("/state/cards/billing@web.md"), data: None };
        let tests = evidence::Shown { mark: evidence::Mark::Covered, text: "cargo test · 412 passed · at abcdef0".to_string() };
        let (lines, Rows { commits: placed, .. }) = push_lines(Some(&(card, true)), Some(&tests), &commits, &Marks::default(), 0, 60);
        let screen = text(&lines);
        let rule = |head: &str| format!("{head} {}", "─".repeat(60 - head.chars().count() - 1));
        assert!(screen.starts_with(&format!("{}\n  Refunds show on the billing page.\n\n  To check: 30 days.\n  ▣ refund.png  the refund row\n\n", rule("CARD ✓ current at abcdef0"))), "{screen}");
        assert!(lines[1].spans.iter().any(|span| span.content == "billing" && span.style.add_modifier.contains(ratatui::style::Modifier::BOLD)), "**billing** is bold without its stars");
        assert!(!screen.contains("/tmp/kebbie-shots"), "an image shows by its file name: {screen}");
        assert!(screen.contains(&format!("{}\n  ✓ cargo test · 412 passed · at abcdef0\n\n{}\n", rule("TESTS"), rule("COMMITS 2, none on the default branch yet"))), "{screen}");
        assert!(text(&lines[placed[0]..placed[0] + 1]).contains("▸ 1111111 Add refunds"), "the first commit is where the mouse hits are counted from");
        assert!(screen.ends_with(&format!("{}\n  ▎ Add refunds\n  ▎ \n  ▎ so a customer gets money back", rule("MESSAGE 1111111"))), "{screen}");
        let bar = lines.iter().find(|line| line.to_string().contains("so a customer")).unwrap();
        assert_eq!(bar.spans[1].style.fg, Some(MAUVE), "the message hangs off a mauve bar");
        let (lines, _) = push_lines(None, None, &commits, &Marks::default(), 1, 60);
        let screen = text(&lines);
        assert!(screen.contains("MESSAGE 2222222") && screen.contains("  ▎ Show refunds") && !screen.contains("money back"), "the message follows the selection: {screen}");
        assert!(push_keys(2, 1, &Marks::default(), false).to_string().contains("p push the first 2 and keep it open"));
        let stale = report::Card { sha: "abcdef0123".to_string(), text: (0..40).map(|index| format!("line {index}")).collect::<Vec<_>>().join("\n"), file: PathBuf::from("/state/cards/billing@web.md"), data: None };
        let (lines, _) = push_lines(Some(&(stale, false)), None, &commits, &Marks::default(), 0, 60);
        let screen = text(&lines);
        assert!(screen.contains("CARD ○ written at abcdef0, code changed since") && screen.contains("  … the rest in /state/cards/billing@web.md") && !screen.contains("line 20"), "{screen}");
        let (lines, Rows { commits: placed, .. }) = push_lines(None, None, &commits[..1], &Marks::default(), 0, 60);
        assert_eq!(placed[0], 1, "under the COMMITS header");
        assert_eq!(lines.len(), 7, "the body ends with the message; the keys are drawn apart");
        assert_eq!(push_keys(1, 0, &Marks::default(), false).to_string(), "Push?  y push and close · p push and keep it open · e edit message · esc cancel");
        assert!(push_keys(3, 1, &Marks { through: Some(1), run: true, ..Marks::default() }, false).to_string().contains("p push the accepted run, 2 commits and keep it open"), "with subtasks p pushes the run");
        let waiting = Marks::default().waiting(Some("Waits for Rounding field (ready to push).".to_string()));
        let (lines, Rows { commits: placed, .. }) = push_lines(None, None, &commits[..1], &waiting, 0, 100);
        let screen = text(&lines);
        let wide = |head: &str| format!("{head} {}", "─".repeat(100 - head.chars().count() - 1));
        assert!(screen.starts_with(&format!("{}\n  Waits for Rounding field (ready to push). Pushing it now puts it out before them.\n\n{}", wide("WAITS"), wide("COMMITS 1, none on the default branch yet"))), "a task that waits says so before its commits: {screen}");
        assert_eq!(placed[0], 4, "the commits move down under it");
    }

    #[test]
    fn a_repo_with_push_branch_names_where_the_push_goes_and_t_picks_another() {
        let text = |lines: &[Line]| lines.iter().map(|line| line.spans.iter().map(|span| span.content.to_string()).collect::<String>()).collect::<Vec<_>>().join("\n");
        let commits = vec![tasks::Commit { sha: "1111111aaaa".to_string(), message: "Add refunds".to_string() }];
        let offer = |template: &str, shown: &str| crate::push_target::Offer { template: template.to_string(), shown: shown.to_string() };
        let marks = Marks::default().to(vec![offer("release/{next}", "release/3.5 · new: kebbie creates it from master, push.prepare first"), offer("feature/{task}", "feature/billing"), offer(crate::push_target::DEFAULT_BRANCH, "master · the default branch, only because you pick it")]);
        let (lines, Rows { commits: placed, .. }) = push_lines(None, None, &commits, &marks, 0, 90);
        let screen = text(&lines);
        assert!(screen.starts_with("TO ") && screen.contains("\n▸ release/3.5  new: kebbie creates it from master, push.prepare first\n  feature/billing\n  master  the default branch, only because you pick it\n\nCOMMITS"), "{screen}");
        assert_eq!((placed[0], marks.chosen(), marks.picks_target()), (6, None, true), "the rule needs no pick");
        let picked = marks.next_target();
        assert_eq!(picked.chosen().as_deref(), Some("feature/{task}"));
        let main = picked.next_target();
        assert_eq!(main.chosen().as_deref(), Some(crate::push_target::DEFAULT_BRANCH));
        assert_eq!(main.next_target().chosen(), None, "t wraps round to the rule");
        let (lines, _) = push_lines(None, None, &commits, &Marks::default(), 0, 90);
        assert!(!text(&lines).contains("TO "), "a repo that pushes to main names nothing");
    }

    #[test]
    fn a_group_is_bracketed_and_a_commit_carries_its_tests_and_where_it_was_moved_from() {
        let text = |lines: &[Line]| lines.iter().map(|line| line.spans.iter().map(|span| span.content.to_string()).collect::<String>()).collect::<Vec<_>>();
        let commits: Vec<tasks::Commit> = ["1", "2", "3"].iter().map(|sha| tasks::Commit { sha: sha.repeat(40), message: format!("Commit {sha}") }).collect();
        let row = |sha: &str, group: Option<&str>| tasks::Placed { sha: sha.repeat(40), subject: format!("Commit {sha}"), subtask: "model".to_string(), group: group.map(str::to_string), ..tasks::Placed::default() };
        let mut subtasks = tasks::Subtasks { order: vec![row("1", Some("g1")), row("2", Some("g1")), row("3", None)], ..Default::default() };
        subtasks.order[0].tests = Some(kebbie_hub_protocol::CommitTests { state: kebbie_hub_protocol::TestsState::Passed, at: Some(1) });
        subtasks.order[2].moved = Some(kebbie_hub_protocol::Moved { from: 1, reason: "first".to_string() });
        let marks = Marks::of(&commits, vec![false; 3], &subtasks, None);
        let (lines, Rows { commits: placed, .. }) = push_lines(None, None, &commits, &marks, 2, 80);
        let rows = text(&lines[placed[0]..placed[0] + 3]);
        assert!(rows[0].contains("┌ 1111111 Commit 1") && rows[0].ends_with("tests ✓"), "{rows:?}");
        assert!(rows[1].contains("└ 2222222 Commit 2"), "{rows:?}");
        assert!(rows[2].contains("  3333333 Commit 3") && rows[2].ends_with("↑ moved from 1"), "{rows:?}");
    }

    fn pushing(app: &mut crate::board::App, commits: usize, card_lines: usize) {
        let commits = (0..commits).map(|index| tasks::Commit { sha: format!("{index:07}abc"), message: format!("Commit number {index}\n\nthe body of {index}") }).collect();
        let text = (0..card_lines).map(|index| format!("card line {index}")).collect::<Vec<_>>().join("\n");
        let card = report::Card { sha: "abcdef0123".to_string(), text, file: PathBuf::from("/state/cards/x.md"), data: None };
        app.mode = crate::board::Mode::ConfirmPush { path: PathBuf::from("/work/wt2.web"), commits, selected: 0, card: Some((card, true)), tests: None, marks: Marks::default(), scroll: Scroll::default() };
    }

    #[test]
    fn a_tall_push_window_scrolls_its_body_under_keys_that_stay_at_the_bottom() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        pushing(&mut app, 60, 18);
        let (rows, _) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("Push?") && screen.contains("esc cancel") && screen.contains("pgup pgdn scroll"), "{screen}");
        assert!(screen.contains("card line 0") && screen.contains("0000000 Commit number 0"), "{screen}");
        for _ in 0..40 {
            press(&mut app, key(KeyCode::Down));
        }
        let (rows, buffer) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("Push?") && screen.contains("esc cancel"), "the keys stay on screen: {screen}");
        let (x, y) = find(&rows, "▸ 0000040 Commit number 40")[0];
        assert_eq!(buffer[(x as u16 + 10, y as u16)].bg, SURFACE, "the selected commit is highlighted");
        assert!(!screen.contains("0000000 ") && !screen.contains("card line 0"), "the top scrolled away: {screen}");
        let keys_row = find(&rows, "Push?")[0].1;
        assert!(y < keys_row && rows[keys_row - 1].contains("────"), "the commit sits above the rule and the keys: {screen}");
        let (x, y) = find(&rows, "0000035 Commit number 35")[0];
        assert_eq!(click(&mut app, x as u16, y as u16), None);
        assert!(matches!(app.mode, crate::board::Mode::ConfirmPush { selected: 35, .. }), "a click on a scrolled commit selects that commit");
        let (rows, _) = render(&mut app, 100, 30);
        assert_eq!(find(&rows, "▸ 0000035 Commit number 35")[0].1, y, "a click on a visible commit does not move the list");
        for _ in 0..3 {
            press(&mut app, key(KeyCode::PageDown));
        }
        let (rows, _) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("MESSAGE 0000035") && screen.contains("the body of 35") && screen.contains("Push?"), "pgdn reads on to the message: {screen}");
        let wheel = ratatui::crossterm::event::MouseEvent { kind: ratatui::crossterm::event::MouseEventKind::ScrollUp, column: 50, row: 10, modifiers: ratatui::crossterm::event::KeyModifiers::NONE };
        assert_eq!(app.work_mouse(wheel, None), None);
        let (wheeled, _) = render(&mut app, 100, 30);
        assert_eq!(find(&wheeled, "MESSAGE 0000035")[0].1, find(&rows, "MESSAGE 0000035")[0].1 + 3, "the wheel scrolls the body, not the selection");
        assert!(matches!(app.mode, crate::board::Mode::ConfirmPush { selected: 35, .. }));
        press(&mut app, key(KeyCode::Up));
        let (rows, _) = render(&mut app, 100, 30);
        assert!(!find(&rows, "▸ 0000034 Commit number 34").is_empty(), "moving the selection brings it back into view: {}", rows.join("\n"));
    }

    #[test]
    fn five_hundred_commits_render_with_hits_on_the_rows_they_are_drawn_on() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        pushing(&mut app, 500, 18);
        for _ in 0..450 {
            press(&mut app, key(KeyCode::Down));
        }
        let (rows, _) = render(&mut app, 100, 30);
        let (x, y) = find(&rows, "▸ 0000450 Commit number 450")[0];
        assert_eq!(app.hit_at(x as u16, y as u16), Some(crate::board::Hit::Commit(450)));
        let (x, y) = find(&rows, "0000440 Commit number 440")[0];
        assert_eq!(app.hit_at(x as u16, y as u16), Some(crate::board::Hit::Commit(440)), "{}", rows.join("\n"));
    }

    #[test]
    fn a_wide_character_subject_takes_one_row() {
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        pushing(&mut app, 3, 1);
        if let crate::board::Mode::ConfirmPush { commits, .. } = &mut app.mode {
            commits[0].message = "退款".repeat(40);
        }
        let (rows, _) = render(&mut app, 100, 30);
        let y = find(&rows, "▸ 0000000 退")[0].1;
        assert!(rows[y].contains("…") && rows[y + 1].contains("0000001 Commit number 1"), "{}", rows.join("\n"));
        assert_eq!(app.hit_at(10, (y + 1) as u16), Some(crate::board::Hit::Commit(1)));
    }

    #[test]
    fn editing_a_message_and_backing_out_keeps_the_view() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        pushing(&mut app, 60, 18);
        for _ in 0..30 {
            press(&mut app, key(KeyCode::Down));
        }
        press(&mut app, key(KeyCode::PageDown));
        let (before, _) = render(&mut app, 100, 30);
        press(&mut app, key(KeyCode::Char('e')));
        assert!(matches!(app.mode, crate::board::Mode::EditMessage(_)));
        press(&mut app, key(KeyCode::Esc));
        let (after, _) = render(&mut app, 100, 30);
        assert_eq!(before, after);
    }

    #[test]
    fn on_a_short_screen_the_commits_and_keys_win_over_the_card() {
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        pushing(&mut app, 5, 18);
        let (rows, _) = render(&mut app, 100, 14);
        let screen = rows.join("\n");
        assert!(screen.contains("▸ 0000000 Commit number 0") && screen.contains("COMMITS 5") && screen.contains("Push?"), "{screen}");
        assert!(!screen.contains("card line 0"), "{screen}");
    }

    #[test]
    fn a_short_push_window_shows_everything_with_the_keys_under_the_message() {
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        pushing(&mut app, 2, 1);
        let (rows, _) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        let message = find(&rows, "the body of 0")[0].1;
        assert!(rows[message + 1].contains("────") && rows[message + 2].contains("Push?  y push all 2 and close") && rows[message + 3].contains("esc cancel") && rows[message + 4].contains("╰"), "{screen}");
        assert!(screen.contains("card line 0") && !screen.contains("pgup"), "{screen}");
    }

    // The rendered rows as one line, the window's borders gone, so a key line that wraps reads whole.
    fn flat(rows: &[String]) -> String {
        rows.iter().map(|row| row.trim().trim_matches('│').trim()).collect::<Vec<_>>().join(" ")
    }

    fn three() -> Vec<tasks::Commit> {
        ["Charge through a PaymentGateway", "Add Stripe as the gateway", "Log the gateway's answers"].iter().enumerate().map(|(index, subject)| tasks::Commit { sha: format!("{0}{0}abcdef{0}{0}", index + 1), message: subject.to_string() }).collect()
    }

    fn window(marks: Marks) -> crate::board::App {
        use crate::board::test_support::*;
        let mut app = test_app(vec![served("search-filters")]);
        app.mode = crate::board::Mode::ConfirmPush { path: PathBuf::from("/work/wt2.web"), commits: three(), selected: marks.start(), card: None, tests: None, marks, scroll: Scroll::default() };
        app
    }

    #[test]
    fn accepted_commits_are_ticked_and_the_window_starts_on_the_last_of_the_accepted_run() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        let commits = three();
        let marks = Marks::of(&commits, vec![true, true, false], &tasks::Subtasks::default(), Some(&commits[1].sha));
        assert_eq!(marks.start(), 1);
        let mut app = window(marks);
        let (rows, buffer) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().copied().unwrap_or_else(|| panic!("{text:?} in:\n{screen}"));
        let (x, y) = at("✓ 11abcde Charge through a PaymentGateway");
        assert_eq!(buffer[(x as u16, y as u16)].fg, GREEN);
        assert!(!rows[y].contains('▸') && !rows[y].contains("through here"), "{screen}");
        let (_, y) = at("▸ ✓ 22abcde Add Stripe as the gateway  ◂ through here");
        let (x, _) = at("◂ through here");
        assert_eq!(buffer[(x as u16, y as u16)].fg, GREEN);
        assert!(!find(&rows, "▸ ✓ 22abcde").is_empty() && !find(&rows, "    33abcde Log the gateway's answers").is_empty(), "an unaccepted commit has no mark: {screen}");
        assert!(screen.contains("p push 2 accepted, the task keeps working") && !screen.contains("p push the first"), "{screen}");
        press(&mut app, key(KeyCode::Down));
        let (rows, _) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("p push the first 3 and keep it open") && screen.contains("22abcde Add Stripe as the gateway  ◂ through here"), "the mark stays on the last accepted commit: {screen}");
        let gap = Marks::of(&commits, vec![false, true, false], &tasks::Subtasks::default(), None);
        assert_eq!(gap.start(), 0, "the first commit is not accepted, so the window starts at the top");
    }

    #[test]
    fn while_its_claude_works_the_window_pushes_only_the_accepted_run_and_rewrites_nothing() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        let commits = three();
        let marks = Marks::of(&commits, vec![true, true, false], &tasks::Subtasks::default(), Some(&commits[1].sha)).while_working(true);
        let mut app = window(marks);
        let (rows, _) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("Push?  p push 2 accepted, the task keeps working · ↑ ↓ commit · esc cancel"), "{screen}");
        assert!(!screen.contains("y push all") && !screen.contains("e edit message") && !screen.contains("s squash"), "{screen}");
        press(&mut app, key(KeyCode::Down));
        assert!(matches!(app.mode, crate::board::Mode::ConfirmPush { selected: 1, .. }), "the selection stops at the last accepted commit");
        for refused in ['y', 'e', 's'] {
            press(&mut app, key(KeyCode::Char(refused)));
            assert!(matches!(app.mode, crate::board::Mode::ConfirmPush { selected: 1, .. }), "{refused} leaves the window as it is while its Claude works");
        }
        press(&mut app, key(KeyCode::Up));
        let (rows, _) = render(&mut app, 100, 30);
        assert!(rows.join("\n").contains("p push 1 accepted, the task keeps working"));
    }

    #[test]
    fn without_accepted_commits_or_steps_the_window_is_as_before() {
        use crate::board::test_support::*;
        let commits = three();
        let mut plain = window(Marks::default());
        let mut read = window(Marks::of(&commits, vec![false; 3], &tasks::Subtasks::default(), None));
        let (before, _) = render(&mut plain, 100, 30);
        let (after, _) = render(&mut read, 100, 30);
        assert_eq!(before, after);
        let body = after.join("\n");
        let commits = &body[body.find("COMMITS").unwrap()..body.find("Push?").unwrap()];
        assert!(commits.contains("▸ 11abcde Charge through a PaymentGateway") && !commits.contains('✓') && !commits.contains("through here"), "{body}");
    }

    #[test]
    fn with_subtasks_each_heads_its_commits_with_its_title_those_without_one_show_what_stays_and_p_pushes_the_run() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        use crate::board::steps::tests::{held, ordered, pushed_one, step};
        let commits = three();
        let subtasks = ordered(tasks::Subtasks { pushed: pushed_one(), items: vec![
            held(1, "Gateway", &[&commits[0].sha], true),
            held(2, "Stripe", &[&commits[1].sha, &commits[2].sha], false),
            step(3, "Remove the old client", tasks::SubtaskState::InProgress),
            step(4, "Docs", tasks::SubtaskState::Planned),
        ], ..tasks::Subtasks::default() });
        let mut app = window(Marks::of(&commits, vec![true, false, false], &subtasks, Some(&commits[0].sha)));
        let (rows, buffer) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().copied().unwrap_or_else(|| panic!("{text:?} in:\n{screen}"));
        at("Subtask 1 is pushed already; only what is listed here goes out.");
        let gateway = at("✓ 2 Gateway · 1 commit").1;
        assert_eq!(at("▸ ✓   11abcde Charge through a PaymentGateway  ◂ through here").1, gateway + 1, "{screen}");
        let (x, y) = at("● 3 Stripe · 2 commits");
        assert_eq!(buffer[(x as u16, y as u16)].fg, YELLOW);
        assert_eq!((at("22abcde Add Stripe as the gateway").1, at("33abcde Log the gateway's answers").1), (y + 1, y + 2), "a subtask's commits sit under its heading: {screen}");
        let (x, y) = at("◐ 4         Remove the old client  in progress, stays");
        assert_eq!(buffer[(x as u16, y as u16)].fg, MUTED);
        assert_eq!(buffer[(x as u16 + 20, y as u16)].fg, MUTED, "what stays is muted whole");
        at("○ 5         Docs  planned");
        assert!(at("◐ 4").1 > at("33abcde").1 && at("◐ 4").1 < at("MESSAGE").1, "the subtasks that stay sit under the commits: {screen}");
        let keys = flat(&rows);
        assert!(keys.contains("p push the accepted run, 1 commit (subtask 2) and keep it open") && keys.contains("y push all 3 (subtasks 2 and 3) and close"), "{keys}");
        let (x, y) = at("22abcde Add Stripe");
        assert_eq!(app.hit_at(x as u16, y as u16), Some(crate::board::Hit::Commit(1)), "the headings sit between the commits, and the hits still land on them");
        press(&mut app, key(KeyCode::Down));
        let (rows, _) = render(&mut app, 100, 30);
        assert!(flat(&rows).contains("p push the accepted run, 1 commit (subtask 2) and keep it open"), "p pushes the run whatever commit is picked: {}", flat(&rows));
        let marks = Marks::of(&commits, vec![true, false, false], &subtasks, Some(&commits[0].sha));
        assert_eq!((marks.end_of(0), marks.end_of(1), marks.end_of(2)), (0, 0, 0), "p pushes through the end of the pushable run");
        assert_eq!(Marks::default().end_of(1), 1, "without subtasks, through the selected commit");
    }

    #[test]
    fn the_push_window_names_the_subtask_each_commit_belongs_to_what_is_out_already_and_what_p_pushes() {
        use ratatui::crossterm::event::KeyCode;
        use crate::board::test_support::*;
        use crate::board::steps::tests::{held, ordered, step};
        let skeleton = || -> Vec<tasks::Commit> { (1..=5).map(|index| tasks::Commit { sha: format!("{0}{0}{0}{0}{0}{0}{0}fff", index), message: format!("Skeleton commit {index}") }).collect() };
        let commits = skeleton();
        let shas: Vec<&str> = commits.iter().map(|commit| commit.sha.as_str()).collect();
        let pushed = (0..3).map(|index| tasks::Subtask { pushed: vec![format!("{index}aaaaaa")], ..step(index, &format!("Earlier {}", index + 1), tasks::SubtaskState::Pushed) }).collect();
        let title = "Item lists show a skeleton while they load";
        let subtasks = ordered(tasks::Subtasks { pushed, items: vec![held(3, title, &shas, false)], ..Default::default() });
        let marks = Marks::of(&commits, vec![false; 5], &subtasks, None).based(Some("origin/master".to_string()));
        let mut app = test_app(vec![served("search-filters")]);
        app.mode = crate::board::Mode::ConfirmPush { path: PathBuf::from("/work/wt2.web"), commits: skeleton(), selected: 0, card: None, tests: None, marks, scroll: Scroll::default() };
        let (rows, _) = render(&mut app, 100, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().copied().unwrap_or_else(|| panic!("{text:?} in:\n{screen}"));
        at("COMMITS 5, none on master yet");
        at("Subtasks 1–3 are pushed already; only what is listed here goes out.");
        let heading = at(&format!("● 4 {title} · 5 commits")).1;
        for (index, commit) in commits.iter().enumerate() {
            assert_eq!(at(&commit.sha[..7]).1, heading + 1 + index, "every commit sits under subtask 4's heading: {screen}");
        }
        let keys = flat(&rows);
        assert!(keys.contains("y push all 5 (subtask 4) and close") && keys.contains("p push the first 1 (1 of subtask 4's 5 commits) and keep it open"), "{keys}");
        for _ in 0..4 {
            press(&mut app, key(KeyCode::Down));
        }
        let (rows, _) = render(&mut app, 100, 30);
        assert!(flat(&rows).contains("p push the first 5 (subtask 4) and keep it open"), "{}", flat(&rows));
        let (lines, _) = push_lines(None, None, &commits, &Marks::of(&commits, vec![false; 5], &subtasks, None), 0, 40);
        let narrow = lines.iter().map(Line::to_string).collect::<Vec<_>>().join(" ");
        assert!(narrow.split_whitespace().collect::<Vec<_>>().join(" ").contains(&format!("{title} · 5 commits")), "a long title wraps whole rather than being cut: {narrow}");
        let stray = ordered(tasks::Subtasks { items: vec![held(0, "Skeleton", &shas[..2], false), held(1, "Docs", &shas[3..], false)], ..Default::default() });
        let (lines, _) = push_lines(None, None, &commits, &Marks::of(&commits, vec![false; 5], &stray, None), 0, 100);
        let stray_screen = lines.iter().map(Line::to_string).collect::<Vec<_>>().join("\n");
        assert!(stray_screen.contains("  !   In no subtask · 1 commit\n      3333333"), "a commit no subtask holds gets its own heading, never the one above it: {stray_screen}");
        let split = ordered(tasks::Subtasks { items: vec![held(0, "Skeleton", &[shas[0], shas[2]], false), held(1, "Docs", &[shas[1], shas[3], shas[4]], false)], ..Default::default() });
        let marks = Marks::of(&commits, vec![false; 5], &split, None);
        let (lines, _) = push_lines(None, None, &commits, &marks, 0, 100);
        let split_screen = lines.iter().map(Line::to_string).collect::<Vec<_>>().join("\n");
        assert!(split_screen.contains("1 Skeleton, continued · 1 more of its 2 commits"), "a subtask resumed after another's commit says so: {split_screen}");
        assert_eq!(marks.takes(2).as_deref(), Some("subtask 1 and 1 of subtask 2's 3 commits"));
    }
}


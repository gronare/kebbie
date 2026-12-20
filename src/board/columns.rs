use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::backlog;
use crate::keys::{self, Act};
use crate::permit::Permit;
use crate::status::{Checkout, Group, Item};
use crate::tasks;
use super::card::card_hint;
use super::detail::unfolded_lines;
use super::steps::{accept_wanted, cursor_line, step_lines, to_accept_note};
use crate::config::OngoingAt;
use super::{App, BacklogRow, Column, Hit, item_card};
use super::widgets::{BLUE, FAINT, GREEN, LAVENDER, MAUVE, MUTED, PEACH, RED, SUBTEXT, SURFACE, TEAL, TEXT, YELLOW, bold, card_text, chips, column_title, cut, group_line, options_hint, plural, row, style, wrap};

pub(super) fn group_color(group: Group) -> Color {
    match group {
        Group::NeedsYou => PEACH,
        Group::Working => BLUE,
        Group::InReview => TEAL,
        Group::ReadyToPush => GREEN,
        Group::GoingOut => BLUE,
        Group::CiRunning => YELLOW,
        Group::OnBranch => TEAL,
        Group::Idle => MUTED,
        Group::WaitingOn => MAUVE,
        Group::Queued => MAUVE,
        Group::Parked => MUTED,
        Group::ToCheck => SUBTEXT,
    }
}

fn priority_color(priority: &str) -> Color {
    match priority {
        "urgent" => RED,
        "high" => PEACH,
        "medium" => YELLOW,
        _ => MUTED,
    }
}

fn priority_icon(priority: &str) -> &'static str {
    match priority {
        "urgent" | "high" => "▲",
        "medium" => "■",
        _ => "·",
    }
}

// The glyph says only where the agent's turn stands, so it never borrows the ✓ and ✗ that mark passing tests and accepted commits.
const VERDICT_MARKS: [&str; 2] = ["✓", "✗"];

fn status_icon(item: &Item) -> Span<'static> {
    let (glyph, color) = turn_glyph(item);
    debug_assert!(!VERDICT_MARKS.contains(&glyph));
    Span::styled(glyph, style(color))
}

fn turn_glyph(item: &Item) -> (&'static str, Color) {
    if item.queued.is_some() {
        return ("⧗", MAUVE);
    }
    match item.agent.as_ref().map(|agent| agent.status.as_str()) {
        Some("blocked") => ("●", PEACH),
        Some("done") => ("◆", TEXT),
        Some("working") => ("◐", BLUE),
        Some(_) => ("○", MUTED),
        None => ("·", MUTED),
    }
}

// A task can outlive its Space or its Claude; kebbie start brings them back.
pub(super) fn absence(item: &Item) -> Option<&'static str> {
    if item.queued.is_some() {
        return None;
    }
    match (&item.workspace, &item.agent) {
        (None, None) => Some("no Space"),
        (Some(_), None) => Some("no Claude"),
        _ => None,
    }
}

// A push this board runs says its step in place of the push line's note, which lags behind it.
pub(super) fn row_facts(item: &Item, pushing: Option<String>) -> String {
    if item.queued.is_some() {
        return String::new();
    }
    let Some(git) = &item.git else { return String::new() };
    let mut parts: Vec<String> = absence(item).map(str::to_string).into_iter().collect();
    parts.extend(item.out_for(crate::messages::now()));
    parts.extend(item.git_error().map(|_| crate::status::GIT_UNREAD.to_string()));
    parts.extend(item.back_to_work());
    parts.extend(item.ci_note());
    parts.extend(item.recover_note());
    parts.extend(pushing.or_else(|| item.push_note()));
    if let Some(to_accept) = to_accept_note(item) {
        parts.push(to_accept);
    } else if git.ahead > 0 {
        parts.push(plural(git.ahead, "commit"));
    }
    if git.uncommitted > 0 {
        parts.push(plural(git.uncommitted, "uncommitted file"));
    }
    if git.changed > git.uncommitted {
        parts.push(plural(git.changed - git.uncommitted, "untracked file"));
    }
    if git.behind > 0 {
        parts.push(format!("{} behind", git.behind));
    }
    parts.extend(item.review_note());
    parts.extend(item.unrecorded.clone());
    if let Some(waits) = &item.waits_on {
        parts.push(format!("waits for {}", tasks::and_list(&waits.names)));
    }
    if !item.blocks.is_empty() {
        parts.push(format!("blocks {}", tasks::and_list(&item.blocks)));
    }
    if item.permit == Some(Permit::Task) {
        parts.push("kebbie pushes".to_string());
    }
    if parts.len() == usize::from(absence(item).is_some()) {
        parts.push("nothing yet".to_string());
    }
    if item.bypass {
        parts.push("bypass".to_string());
    }
    parts.join(" · ")
}

// A worktree pool is per repo, so free worktrees are counted per repo; start makes a new one when a repo has none.
fn free_worktrees(checkouts: &[Checkout]) -> String {
    let free: Vec<String> = checkouts.iter().filter(|checkout| checkout.free_slots > 0)
        .map(|checkout| format!("{} {}", checkout.name, checkout.free_slots)).collect();
    if free.is_empty() { String::new() } else { format!(" · free worktrees: {}", free.join(", ")) }
}

pub fn suggested_name(title: &str) -> String {
    const FILLER: [&str; 12] = ["a", "an", "the", "and", "of", "for", "to", "on", "in", "with", "s", "before"];
    tasks::ascii_fold(&title.to_lowercase()).split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty() && !FILLER.contains(word)).take(4).collect::<Vec<_>>().join("-")
}

// One word of a row's right field in its own colour, such as a backlog item's questions waiting on the user.
fn tinted(mut line: Line<'static>, tint: Option<(String, Color)>) -> Line<'static> {
    let Some((word, color)) = tint else { return line };
    let Some(last) = line.spans.pop() else { return line };
    match last.content.split_once(word.as_str()) {
        Some((before, after)) => {
            let (before, after) = (before.to_string(), after.to_string());
            line.spans.extend([Span::styled(before, last.style), Span::styled(word, last.style.fg(color)), Span::styled(after, last.style)]);
        }
        None => line.spans.push(last),
    }
    line
}

fn key_hint(pairs: &[(String, &str)]) -> Line<'static> {
    let mut spans = vec![Span::raw("   ")];
    for (index, (key, label)) in pairs.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", style(MUTED)));
        }
        spans.push(Span::styled(key.clone(), style(MAUVE)));
        spans.push(Span::styled(format!(" {label}"), style(MUTED)));
    }
    Line::from(spans).style(Style::new().bg(SURFACE))
}

// The selected row with its whole name, wrapped, and the facts on its first line.
fn wrapped_row(icon: Span<'static>, name: &str, facts: &str, width: usize) -> Vec<Line<'static>> {
    let name_width = width.saturating_sub(facts.chars().count() + 5);
    let chunks = wrap(name, name_width, 4);
    let highlight = Style::new().bg(SURFACE);
    chunks.into_iter().enumerate().map(|(index, chunk)| {
        if index == 0 {
            let padding = name_width.saturating_sub(chunk.chars().count());
            Line::from(vec![
                Span::styled("▌", style(MAUVE)), icon.clone(), Span::raw(" "), Span::styled(chunk, bold(TEXT)),
                Span::raw(" ".repeat(padding + 2)), Span::styled(facts.to_string(), style(MUTED)),
            ]).style(highlight)
        } else {
            Line::from(vec![Span::raw("   "), Span::styled(chunk, bold(TEXT))]).style(highlight)
        }
    }).collect()
}

// The row's own line names one question at most, so a row holding more, or only kebbie's, says how many wait.
fn questions_line(app: &App, item: &Item) -> Option<String> {
    let waiting = app.questions_on(item).len();
    let named = usize::from(item.question.is_some()) + usize::from(item.group() == Group::ToCheck);
    (waiting > named).then(|| if waiting == 1 { "1 question waits on you".to_string() } else { format!("{waiting} questions wait on you") })
}

// One line under the row, cut with … however wide the text is: the selected row unfolds its detail below instead.
fn under_row(text: &str, color: Color, highlighted: bool, width: usize) -> Line<'static> {
    let line = Line::from(vec![Span::raw("   "), Span::styled(cut(text, width.saturating_sub(4)), style(color))]);
    if highlighted { line.style(Style::new().bg(SURFACE)) } else { line }
}

// The facts span is drawn muted whole; one fact in it takes its own colour.
fn tint(line: &mut Line<'static>, fact: &str, color: Color) {
    let Some(at) = line.spans.iter().rposition(|span| span.content.contains(fact)) else { return };
    let span = line.spans.remove(at);
    let (before, after) = span.content.split_once(fact).unwrap_or_default();
    let parts = [(before.to_string(), span.style), (fact.to_string(), span.style.fg(color)), (after.to_string(), span.style)];
    for (offset, (text, style)) in parts.into_iter().enumerate() {
        line.spans.insert(at + offset, Span::styled(text, style));
    }
}

pub(super) type Rows = Vec<(usize, usize, Hit)>;

const ROUTINE_MARKER: &str = " routine";

fn running_dot(item: &Item) -> bool {
    item.server || item.worker
}

// The lines under a task's title hang on a rule in the column of its status glyph, beside the selection bar when it is selected.
fn hang(lines: &mut [Line<'static>], bar: Span<'static>, highlight: bool) {
    let last = lines.len().saturating_sub(1);
    for (at, line) in lines.iter_mut().enumerate() {
        if let Some(first) = line.spans.first_mut()
            && let Some(rest) = first.content.strip_prefix("  ").map(str::to_string)
        {
            first.content = rest.into();
        }
        line.spans.insert(0, bar.clone());
        line.spans.insert(1, Span::styled(if at == last { "╰" } else { "│" }, style(FAINT)));
        if highlight && line.style.bg != Some(super::widgets::RAISED) {
            line.style = line.style.bg(SURFACE);
        }
    }
}

// The empty lines between tasks are the first to go when the column is too short for them.
fn without_spacers(lines: Vec<Line<'static>>, selected_line: usize, rows: Rows, spacers: &[usize]) -> (Vec<Line<'static>>, usize, Rows) {
    let before = |line: usize| spacers.iter().filter(|spacer| **spacer < line).count();
    let kept = lines.into_iter().enumerate().filter(|(at, _)| !spacers.contains(at)).map(|(_, line)| line).collect();
    let rows = rows.into_iter().map(|(start, end, hit)| (start - before(start), end - before(end), hit)).collect();
    (kept, selected_line - before(selected_line), rows)
}

pub(super) fn work_lines(app: &mut App, width: usize, unfold: bool, height: usize) -> (Vec<Line<'static>>, usize, Rows) {
    app.asks_focused();
    let open = app.column == Column::Work;
    let off_tasks = open && (app.offer_panel.focused || app.comment_panel.focused || app.ask_focus.is_some());
    let focused = open && !app.in_messages && !off_tasks;
    let boundary = app.comment_boundary();
    let put_comments = |app: &App, lines: &mut Vec<Line<'static>>, rows: &mut Rows, selected_line: &mut usize, after: bool| {
        let (comments, comment_rows, comment_selected) = super::comments::comment_lines(app, width, lines.len() + usize::from(after), open && !app.in_messages);
        if comments.is_empty() {
            return;
        }
        if after {
            lines.push(Line::default());
        }
        rows.extend(comment_rows);
        if let Some(line) = comment_selected {
            *selected_line = line;
        }
        lines.extend(comments);
    };
    let right = match app.filter_of(Column::Work) {
        Some(filter) => format!("{} / {filter}", plural((0..app.tasks.len()).filter(|index| app.shown(Column::Work, *index)).count(), "task")),
        None => format!("{}{}", plural(app.tasks.len(), "task"), free_worktrees(&app.checkouts)),
    };
    let mut lines = column_title("WORK", right, focused, width);
    let mut selected_line = 0;
    let mut current: Option<Group> = None;
    let tasks = app.tasks.clone();
    let mut rows = Vec::new();
    let mut spacers = Vec::new();
    let groups = app.groups.clone();
    let rank = |group: Group| groups.iter().position(|shown| *shown == group).unwrap_or(usize::MAX);
    let mut machine = app.machine_lines.clone();
    let needs_count = tasks.iter().enumerate().filter(|(index, other)| other.parked.is_none() && app.folded(other).is_none() && other.group() == Group::NeedsYou && app.shown(Column::Work, *index)).count();
    let machine_count = machine.len();
    let put_machine = |lines: &mut Vec<Line<'static>>, machine: &mut Vec<String>, header: bool| {
        if machine.is_empty() {
            return;
        }
        if header {
            if !lines.is_empty() && lines.last() != Some(&Line::default()) {
                lines.push(Line::default());
            }
            lines.push(group_line(Group::NeedsYou.title(), machine.len(), group_color(Group::NeedsYou)));
        }
        for text in machine.drain(..) {
            lines.push(Line::default());
            lines.extend(wrap(&format!("! {text}"), width.saturating_sub(4), 8).into_iter().map(|text| Line::from(vec![Span::raw("   "), Span::styled(text, style(PEACH))])));
        }
    };
    let asks = app.asks_shown().len();
    let ask_boundary = app.ask_boundary();
    let focused_column = open && !app.in_messages;
    let put_asks = |app: &App, lines: &mut Vec<Line<'static>>, rows: &mut Rows, selected_line: &mut usize, current: &mut Option<Group>| {
        if asks == 0 {
            return;
        }
        if *current != Some(Group::NeedsYou) {
            if current.is_some() {
                lines.push(Line::default());
            }
            lines.push(group_line(Group::NeedsYou.title(), asks + machine_count, group_color(Group::NeedsYou)));
            *current = Some(Group::NeedsYou);
        }
        let (ask_lines, ask_rows, ask_selected) = super::asks::ask_lines(app, width, lines.len(), focused_column);
        rows.extend(ask_rows);
        if let Some(line) = ask_selected {
            *selected_line = line;
        }
        lines.extend(ask_lines);
    };
    let mut in_projects = false;
    for (index, item) in tasks.iter().enumerate() {
        if in_projects && current.is_none() && app.folded(item).is_none() && app.shown(Column::Work, index) {
            lines.push(Line::default());
        }
        if index == ask_boundary {
            put_asks(app, &mut lines, &mut rows, &mut selected_line, &mut current);
        }
        if !machine.is_empty() && needs_count == 0 && current != Some(Group::NeedsYou) && app.folded(item).is_none() && (item.parked.is_some() || rank(item.group()) > rank(Group::NeedsYou)) && app.shown(Column::Work, index) {
            put_machine(&mut lines, &mut machine, true);
            current = Some(Group::NeedsYou);
        }
        if current == Some(Group::NeedsYou) && (item.parked.is_some() || item.group() != Group::NeedsYou) && app.shown(Column::Work, index) {
            put_machine(&mut lines, &mut machine, false);
        }
        if index == boundary {
            put_comments(app, &mut lines, &mut rows, &mut selected_line, current.is_some());
            if app.comments_shown() && current.is_none() {
                lines.push(Line::default());
            }
        }
        if !app.shown(Column::Work, index) {
            continue;
        }
        if let Some(project) = app.folded(item) {
            if !in_projects {
                lines.push(group_line("PROJECTS", app.folded_projects(), if app.projects_need_user() { PEACH } else { MUTED }));
                in_projects = true;
            }
            let selected = index == app.work_selected && !off_tasks;
            if selected {
                selected_line = lines.len();
            }
            rows.push((lines.len(), lines.len() + 1, Hit::Task(index)));
            lines.push(super::fold::project_line(project, &app.folded_items(project), app.questions_of_project(project), selected, focused));
            continue;
        }
        if let Some(shelf) = app.shelf_of(item).filter(|shelf| current != Some(shelf.group())) {
            if current.is_some() {
                lines.push(Line::default());
            }
            current = Some(shelf.group());
            let shelved = app.shelf_items(shelf);
            if !app.shelf_open(shelf) {
                let selected = index == app.work_selected && !off_tasks;
                if selected {
                    selected_line = lines.len();
                }
                rows.push((lines.len(), lines.len() + 1, Hit::Task(index)));
                lines.push(super::park::collapsed_line(shelf, &shelved, app.questions_waiting(&shelved), selected, focused));
                continue;
            }
            lines.push(super::park::open_header(shelf, &shelved, app.questions_waiting(&shelved)));
        }
        if current != Some(item.group()) {
            if current.is_some() {
                lines.push(Line::default());
            }
            let count = tasks.iter().enumerate().filter(|(other_index, other)| other.group() == item.group() && app.folded(other).is_none() && app.shown(Column::Work, *other_index)).count() + if item.group() == Group::NeedsYou { asks + machine_count } else { 0 };
            lines.push(group_line(item.group().title(), count, group_color(item.group())));
            current = Some(item.group());
        }
        spacers.push(lines.len());
        lines.push(Line::default());
        let selected = index == app.work_selected && !off_tasks;
        if selected {
            selected_line = lines.len();
        }
        let cursor = if selected && focused { app.subtask_at(item) } else { None };
        let place = (app.checkouts.len() > 1).then_some(item.place.as_str());
        let start = lines.len();
        let dot = running_dot(item);
        let marker = if item.routine.is_some() { ROUTINE_MARKER } else { "" };
        let pushing = app.job_note_for(item);
        let facts = match item.parked {
            Some(parked) => format!("{} · {}", super::park::back(parked), row_facts(item, pushing.clone())),
            None => row_facts(item, pushing.clone()),
        };
        let title = match item.project.as_deref().filter(|_| app.project.is_none()) {
            Some(project) => format!("{project} · {}", item.titled()),
            None => item.titled(),
        };
        let mut line = row(selected, focused, status_icon(item), &title, place, &facts, width.saturating_sub(if dot { 2 } else { 0 } + marker.chars().count()));
        if let Some(to_accept) = to_accept_note(item) {
            tint(&mut line, &to_accept, YELLOW);
        }
        if let Some(back) = item.back_to_work() {
            tint(&mut line, &back, LAVENDER);
        }
        if let Some(pushing) = &pushing {
            tint(&mut line, pushing, BLUE);
        }
        if !marker.is_empty() {
            line.spans.insert(4, Span::styled(marker, style(MUTED)));
        }
        if dot {
            line.spans.extend([Span::raw(" "), Span::styled("●", style(GREEN))]);
        }
        lines.push(line);
        if let Some(at) = cursor {
            selected_line = lines.len() + cursor_line(item, at);
        }
        let reads = if item.lead_pushes() { Vec::new() } else { app.subtask_reads(item) };
        lines.extend(step_lines(item, selected && open && unfold, width, cursor, &reads));
        if let Some(held) = item.check.as_ref().filter(|_| item.group() == Group::ToCheck) {
            lines.push(under_row(&format!("check: {}", held.what), SUBTEXT, selected && open && unfold, width));
        } else if let Some(wanted) = item.wanted(&keys::key(Act::Go).to_string()).or_else(|| accept_wanted(item)) {
            lines.push(under_row(&wanted, PEACH, selected && open && unfold, width));
        } else if let Some(waiting) = item.waiting() {
            lines.push(under_row(waiting, MUTED, selected && open && unfold, width));
        }
        if let Some(waiting) = questions_line(app, item) {
            lines.push(under_row(&waiting, YELLOW, selected && open && unfold, width));
        }
        if let Some(notes) = item.queued_notes() {
            lines.push(under_row(&notes, MUTED, selected && open && unfold, width));
        }
        if selected && open && unfold {
            let detail = unfolded_lines(app, item, width.saturating_sub(4));
            lines.extend(detail.into_iter().map(|line| {
                let mut spans = vec![Span::raw("   ")];
                spans.extend(line.spans);
                Line::from(spans).style(Style::new().bg(SURFACE))
            }));
            if let Some(at) = cursor {
                lines.push(super::subtasks::row_hint(super::steps::accept_offered(item, &super::steps::walked(item)[at])));
            } else {
                let mut hint = app.s_gives(item).map_or_else(options_hint, |gives| card_hint(&gives));
                if !super::steps::walked(item).is_empty() {
                    hint.spans.extend([Span::styled(" · ", style(MUTED)), Span::styled(keys::map().label(Act::Subtasks), style(MAUVE)), Span::styled(" subtasks", style(MUTED))]);
                }
                if super::detail::note_of(app, item).is_some() {
                    let label = if super::note_window::reads_note(app, item) { " read its note" } else { " its note" };
                    hint.spans.extend([Span::styled(" · ", style(MUTED)), Span::styled(keys::key(Act::Note).to_string(), style(MAUVE)), Span::styled(label, style(MUTED))]);
                }
                lines.push(hint);
            }
        }
        let bar = if selected { Span::styled("▌", style(if focused { MAUVE } else { FAINT })) } else { Span::raw(" ") };
        hang(&mut lines[start + 1..], bar, selected && focused);
        rows.push((start, lines.len(), Hit::Task(index)));
    }
    if in_projects && current.is_none() && asks > 0 {
        lines.push(Line::default());
    }
    if ask_boundary >= tasks.len() {
        put_asks(app, &mut lines, &mut rows, &mut selected_line, &mut current);
    }
    put_machine(&mut lines, &mut machine, current != Some(Group::NeedsYou));
    if tasks.is_empty() {
        lines.push(Line::from(Span::styled(format!("No tasks. {} starts one, or pick one from the backlog.", keys::key(Act::New)), style(MUTED))));
    }
    if boundary >= tasks.len() {
        put_comments(app, &mut lines, &mut rows, &mut selected_line, true);
    }
    let (offers, offer_rows, offer_selected) = super::bug_report::offer_lines(app, width, lines.len());
    rows.extend(offer_rows);
    selected_line = offer_selected.unwrap_or(selected_line);
    lines.extend(offers);
    let (fixed, fixed_rows, fixed_selected) = super::bug_report::fixed_lines(app, width, lines.len());
    rows.extend(fixed_rows);
    selected_line = fixed_selected.unwrap_or(selected_line);
    lines.extend(fixed);
    let leftovers: Vec<String> = app.checkouts.iter().filter(|checkout| checkout.changed > 0)
        .map(|checkout| format!("{}: {} changed outside tasks", checkout.name, plural(checkout.changed, "file"))).collect();
    if !leftovers.is_empty() {
        lines.push(Line::default());
        for leftover in leftovers {
            lines.push(Line::from(vec![Span::styled("! ", style(YELLOW)), Span::styled(leftover, style(MUTED))]));
        }
    }
    if lines.len() > height {
        return without_spacers(lines, selected_line, rows, &spacers);
    }
    (lines, selected_line, rows)
}

fn ongoing_rows(app: &App, order: &[BacklogRow], focused: bool, width: usize, lines: &mut Vec<Line<'static>>, rows: &mut Rows) -> Option<usize> {
    let mut selected_line = None;
    let today = backlog::today();
    lines.push(Line::from(vec![Span::styled("ONGOING", bold(TEAL)), Span::styled(format!("  {}", app.ongoing.len()), style(FAINT)), Span::styled("  vault notes in progress", style(MUTED))]));
    for (note_index, note) in app.ongoing.iter().enumerate() {
        let index = row_index(order, BacklogRow::Ongoing(note_index));
        if !app.shown(Column::Backlog, index) {
            continue;
        }
        let selected = index == app.backlog_selected;
        if selected {
            selected_line = Some(lines.len());
        }
        let (icon, facts) = match (&note.task, &note.claim) {
            (Some(task), _) => (Span::styled("↳", style(TEAL)), format!("task {task}")),
            (None, Some(claim)) => (Span::styled("◇", style(if claim.stale(today) { MUTED } else { BLUE })), claim.shown(today)),
            (None, None) => (Span::styled("○", style(PEACH)), "no task · ⏎ details".to_string()),
        };
        rows.push((lines.len(), lines.len() + 1, Hit::Entry(index)));
        lines.push(row(selected, focused, icon, &note.title, None, &facts, width));
    }
    selected_line
}

fn found_rows(app: &App, order: &[BacklogRow], focused: bool, width: usize, lines: &mut Vec<Line<'static>>, rows: &mut Rows) -> Option<usize> {
    let mut selected_line = None;
    lines.push(Line::from(vec![Span::styled(crate::found::SECTION.to_uppercase(), bold(PEACH)), Span::styled(format!("  {}", app.found.len()), style(FAINT)), Span::styled("  noticed outside their own work", style(MUTED))]));
    for (found_index, item) in app.found.iter().enumerate() {
        let index = row_index(order, BacklogRow::Found(found_index));
        if !app.shown(Column::Backlog, index) {
            continue;
        }
        let selected = index == app.backlog_selected;
        if selected {
            selected_line = Some(lines.len());
        }
        let icon = Span::styled(if item.count > 1 { "◆" } else { "◇" }, style(if item.count > 1 { YELLOW } else { PEACH }));
        let start = lines.len();
        if selected && focused {
            lines.extend(wrapped_row(icon, &item.line, "", width));
            let mut shown = vec![(item.repo.clone(), TEAL), (item.found_by(), SUBTEXT)];
            if item.state == crate::found::State::Kept {
                shown.push(("kept".to_string(), SUBTEXT));
            }
            lines.push(chips(shown));
            lines.push(options_hint());
        } else {
            let times = if item.count > 1 { format!("{}×", item.count) } else { String::new() };
            lines.push(row(selected, focused, icon, &item.line, None, &times, width));
        }
        rows.push((start, lines.len(), Hit::Entry(index)));
    }
    selected_line
}

fn row_index(order: &[BacklogRow], wanted: BacklogRow) -> usize {
    order.iter().position(|row| *row == wanted).unwrap_or(usize::MAX)
}

// The items of the Backlog column in the order given: under one NEEDS YOU header, or under their priority's; the selected one's line when it is among them.
#[allow(clippy::too_many_arguments)]
fn entry_rows(app: &App, order: &[BacklogRow], entries: &[usize], needs_you: bool, focused: bool, width: usize, lines: &mut Vec<Line<'static>>, rows: &mut Rows) -> Option<usize> {
    let mut selected_line = None;
    let mut current: Option<&str> = None;
    let shown: Vec<usize> = entries.iter().copied().filter(|entry| app.shown(Column::Backlog, row_index(order, BacklogRow::Entry(*entry)))).collect();
    for &entry_index in &shown {
        let entry = &app.backlog.entries[entry_index];
        let index = row_index(order, BacklogRow::Entry(entry_index));
        if needs_you && current.is_none() {
            lines.push(group_line(Group::NeedsYou.title(), shown.len(), group_color(Group::NeedsYou)));
            current = Some("");
        }
        if !needs_you && current != Some(entry.priority.as_str()) {
            if current.is_some() {
                lines.push(Line::default());
            }
            let count = entries.iter().filter(|other| app.backlog.entries[**other].priority == entry.priority).count();
            lines.push(group_line(&entry.priority.to_uppercase(), count, priority_color(&entry.priority)));
            current = Some(&entry.priority);
        }
        let selected = index == app.backlog_selected;
        if selected {
            selected_line = Some(lines.len());
        }
        let icon = Span::styled(priority_icon(&entry.priority), style(priority_color(&entry.priority)));
        let start = lines.len();
        if selected && focused {
            lines.extend(wrapped_row(icon, &entry.title, &entry.age, width));
            let kind = match entry.source.as_str() { "linear" => entry.reference.clone(), "local" => "local item".to_string(), "kept" => "kept by kebbie".to_string(), _ => "vault note".to_string() };
            let mut facts = vec![(entry.area.clone(), TEAL), (kind, SUBTEXT)];
            if !entry.age.is_empty() {
                facts.push((format!("{} old", entry.age), SUBTEXT));
            }
            lines.push(chips(facts));
            let about = item_card::about(entry);
            if !about.is_empty() {
                lines.extend(card_text("about", &about, FAINT, width, 2));
            }
            if !entry.shape.kept {
                lines.extend(card_text("starts as", &suggested_name(&entry.title), FAINT, width, 2));
            }
            lines.push(if item_card::has_card(entry) { key_hint(&[(keys::map().label(Act::Options), "card"), (keys::map().label(Act::Go), "start")]) } else { options_hint() });
        } else {
            let (facts, tint) = item_card::row_facts(entry);
            lines.push(tinted(row(selected, focused, icon, &entry.title, None, &facts, width), tint));
            if let Some(working) = item_card::lead_line(entry) {
                lines.push(under_row(working, if entry.shape.waiting > 0 { PEACH } else { MUTED }, false, width));
            }
        }
        rows.push((start, lines.len(), Hit::Entry(index)));
    }
    selected_line
}

pub(super) fn backlog_lines(app: &App, width: usize) -> (Vec<Line<'static>>, usize, Rows) {
    let focused = app.column == Column::Backlog && !app.in_messages;
    let right = match app.filter_of(Column::Backlog) {
        Some(filter) => format!("{} / {filter}", plural((0..app.backlog_len()).filter(|index| app.shown(Column::Backlog, *index)).count(), "item")),
        None => format!("{} items", app.backlog.entries.len() + app.found.len()),
    };
    let mut lines = column_title("BACKLOG", right, focused, width);
    let mut rows = Vec::new();
    let order = app.backlog_rows();
    let mut selected_line = 0;
    let asks = app.backlog_asks();
    if let Some(line) = entry_rows(app, &order, &asks, true, focused, width, &mut lines, &mut rows) {
        selected_line = line;
    }
    if asks.iter().any(|ask| app.shown(Column::Backlog, row_index(&order, BacklogRow::Entry(*ask)))) {
        lines.push(Line::default());
    }
    if app.ongoing_at == OngoingAt::Top && !app.ongoing.is_empty() {
        if let Some(line) = ongoing_rows(app, &order, focused, width, &mut lines, &mut rows) {
            selected_line = line;
        }
        lines.push(Line::default());
    }
    if !app.found.is_empty() {
        if let Some(line) = found_rows(app, &order, focused, width, &mut lines, &mut rows) {
            selected_line = line;
        }
        lines.push(Line::default());
    }
    let rest: Vec<usize> = (0..app.backlog.entries.len()).filter(|index| !asks.contains(index)).collect();
    if let Some(line) = entry_rows(app, &order, &rest, false, focused, width, &mut lines, &mut rows) {
        selected_line = line;
    }
    if app.backlog.entries.is_empty() {
        let empty = backlog::empty_text(&app.sources);
        lines.push(Line::from(Span::styled(empty, style(MUTED))));
    }
    if app.ongoing_at == OngoingAt::Bottom && !app.ongoing.is_empty() {
        lines.push(Line::default());
        if let Some(line) = ongoing_rows(app, &order, focused, width, &mut lines, &mut rows) {
            selected_line = line;
        }
    }
    (lines, selected_line, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::test_support::*;

    #[test]
    fn a_row_glyph_never_borrows_a_verdict_mark_whatever_the_turn() {
        for status in [Some("blocked"), Some("done"), Some("working"), Some("idle"), Some("unknown"), None] {
            let item = crate::status::tests::task(status, Some("ready"), 1);
            let icon = status_icon(&item);
            assert!(!VERDICT_MARKS.contains(&icon.content.as_ref()), "{status:?} shows {}", icon.content);
            assert_ne!(icon.style.fg, Some(GREEN), "{status:?} is green, the colour of passing tests and accepted commits");
        }
    }

    #[test]
    fn ready_tasks_with_the_same_review_and_tests_show_no_check_whether_their_turn_was_seen_or_not() {
        let mut seen = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        seen.name = "seen".to_string();
        let mut unseen = crate::status::tests::task(Some("done"), Some("ready"), 1);
        unseen.name = "unseen".to_string();
        let mut app = test_app(vec![seen, unseen]);
        let (rows, _) = render(&mut app, 140, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("READY TO PUSH"), "{screen}");
        assert!(screen.contains("◆ unseen") && !screen.contains("✓ unseen"), "a turn not yet seen is ◆, never the green check: {screen}");
        assert!(screen.contains("○ seen") && !screen.contains("✓ seen"), "{screen}");
    }
    use crate::keys::Act;
    use crate::status::Checkout;

    #[test]
    fn found_by_tasks_heads_the_backlog_with_how_often_and_by_whom_and_its_options() {
        let mut app = test_app(Vec::new());
        let item = |id: &str, line: &str, sources: &[&str]| crate::found::Item { id: id.to_string(), line: line.to_string(), repo: "app".to_string(), sources: sources.iter().map(|source| source.to_string()).collect(), count: sources.len() as u32, first_at: 0, last_at: 0, state: crate::found::State::Open, outcome: None, raised: false };
        app.found = vec![item("f1", "The VAT rounding test is flaky on main", &["billing@app", "search@app"]), item("f2", "The README's install step names an old flag", &["billing@app"])];
        app.column = Column::Backlog;
        app.backlog_selected = 0;
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        println!("{screen}");
        assert!(screen.contains("FOUND BY TASKS  2  noticed outside their own work"), "{screen}");
        assert!(screen.contains("BACKLOG") && screen.contains("2 items"), "{screen}");
        assert!(screen.contains("◆ The VAT rounding test is flaky on main") && screen.contains("app") && screen.contains("found 2× · by billing, search"), "the selected item shows whole, with its repo and who found it: {screen}");
        assert!(screen.contains("◇ The README's install step names"), "{screen}");
        let labels: Vec<String> = app.choices().into_iter().map(|choice| choice.label).collect();
        assert_eq!(labels, ["Start a task", "Add to a running task", "Keep in backlog", "Dismiss"], "no task of the item's is running here");
        app.act(Act::Go);
        assert!(matches!(&app.mode, crate::board::Mode::Input { purpose: crate::board::input::Purpose::FoundName(id), buffer, .. } if id == "f1" && buffer == "the-vat-rounding"), "start asks for a name, suggested from the line");
    }
    use crate::board::input::Purpose;
    use crate::board::{Column, Mode, Ongoing};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn the_disk_line_closes_needs_you_and_stands_as_its_own_group_when_no_task_needs_you() {
        let line = "Disk: 12.3 GB free of 242.0 GB, below 30 GB (disk.trim_below)";
        let mut asking = crate::status::tests::task(Some("blocked"), None, 0);
        asking.name = "asking".to_string();
        let mut working = crate::status::tests::task(Some("working"), None, 0);
        working.name = "working".to_string();
        let mut app = test_app(vec![asking.clone(), working.clone()]);
        app.machine_lines = vec![line.to_string()];
        let (rows, _) = render(&mut app, 140, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().map(|found| found.1).unwrap_or_else(|| panic!("no {text}: {screen}"));
        assert!(at("asking") < at("! Disk: 12.3 GB free") && at("! Disk: 12.3 GB free") < at("WORKING"), "the line ends Needs you: {screen}");
        assert!(screen.contains("NEEDS YOU") && screen.contains("2"), "{screen}");
        let mut quiet = test_app(vec![working]);
        quiet.machine_lines = vec![line.to_string()];
        let (rows, _) = render(&mut quiet, 140, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().map(|found| found.1).unwrap_or_else(|| panic!("no {text}: {screen}"));
        assert!(at("NEEDS YOU") < at("! Disk: 12.3 GB free") && at("! Disk: 12.3 GB free") < at("WORKING"), "Needs you holds the line alone: {screen}");
        let mut none = test_app(vec![asking]);
        none.machine_lines = Vec::new();
        let (rows, _) = render(&mut none, 140, 30);
        assert!(!rows.join("\n").contains("Disk:"));
    }

    #[test]
    fn the_disk_line_follows_the_backlog_rows_under_one_needs_you_that_counts_both() {
        let line = "Disk: 12.3 GB free of 242.0 GB, below 30 GB (disk.trim_below)";
        let mut working = crate::status::tests::task(Some("working"), None, 0);
        working.name = "working".to_string();
        let mut asking = crate::status::tests::task(Some("blocked"), None, 0);
        asking.name = "asking".to_string();
        for (tasks, count) in [(vec![working.clone()], 3), (vec![asking, working], 4)] {
            let mut app = test_app(tasks);
            app.backlog.entries = vec![waiting_item("Rounding per invoice", "high", "5 d", 2), waiting_item("Links show used pages", "medium", "1 d", 1)];
            app.backlog.entries.iter_mut().for_each(|entry| entry.shape.start = true);
            app.machine_lines = vec![line.to_string()];
            let (rows, _) = render(&mut app, 140, 30);
            let screen = rows.join("\n");
            let at = |text: &str| find(&rows, text).first().map(|found| found.1).unwrap_or_else(|| panic!("no {text}: {screen}"));
            assert_eq!(find(&rows, "NEEDS YOU").len(), 1, "one heading: {screen}");
            assert!(screen.contains(&format!("NEEDS YOU  {count}")), "the tasks, the items and the disk line: {screen}");
            assert!(at("NEEDS YOU") < at("Rounding per invoice") && at("Rounding per invoice") < at("! Disk: 12.3 GB free") && at("! Disk: 12.3 GB free") < at("WORKING"), "the disk line closes the group after the items: {screen}");
        }
    }

    #[test]
    fn the_clock_line_joins_the_disk_line_under_needs_you_and_counts_there() {
        let mut working = crate::status::tests::task(Some("working"), None, 0);
        working.name = "working".to_string();
        let mut app = test_app(vec![working]);
        app.machine_lines = vec!["Disk: 12.3 GB free of 242.0 GB, below 30 GB (disk.trim_below)".to_string(), crate::clock::line(23_316).unwrap()];
        let (rows, _) = render(&mut app, 200, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().map(|found| found.1).unwrap_or_else(|| panic!("no {text}: {screen}"));
        assert!(at("NEEDS YOU") < at("! Disk:") && at("! Disk:") < at("! Clock: this machine runs 6h 28m behind the hub") && at("! Clock:") < at("WORKING"), "{screen}");
        let header = rows.iter().find(|row| row.contains("NEEDS YOU")).unwrap();
        assert!(header.contains('2'), "both lines count: {header}");
    }

    #[test]
    fn a_suggested_name_keeps_letters_with_diacritics() {
        assert_eq!(suggested_name("kebbie – återanvänd worktree tar med förra uppgiftens databas"), "kebbie-ateranvand-worktree-tar");
        assert_eq!(crate::tasks::slug("Föräldraledighet över jul").unwrap(), "foraldraledighet-over-jul");
    }

    #[test]
    fn a_task_moved_back_under_working_says_why_in_lavender_on_the_board_and_the_phone() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.report.as_mut().unwrap().at = 0;
        item.verdict = Some(crate::review::Shown { at: crate::messages::now(), ..crate::status::tests::in_review(false, 2, false, false) });
        let back = "back in Working: its review asked for changes";
        assert!(item.summary_on(crate::status::Surface::User).contains(back), "the phone's row carries the same sentence");
        let mut app = test_app(vec![item]);
        let (rows, buffer) = render(&mut app, 140, 30);
        let found = find(&rows, back);
        let (x, y) = *found.first().unwrap_or_else(|| panic!("{}", rows.join("\n")));
        assert!(coloured(&buffer[(x as u16, y as u16)], (0xb4, 0xbe, 0xfe)) && !coloured(&buffer[(x as u16, y as u16)], (0xf9, 0xe2, 0xaf)), "lavender, never yellow: nothing waits on you");
    }

    #[test]
    fn the_assessors_word_is_the_leads_and_never_shows_under_the_task_row() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        for word in [crate::assessment::Word::Review { reason: "changes how VAT is rounded".to_string() }, crate::assessment::Word::Suggested { reason: "changes how VAT is rounded".to_string() }, crate::assessment::Word::NotAssessed, crate::assessment::Word::Assessing, crate::assessment::Word::NoReview { reason: "wording".to_string() }] {
            item.assessment = Some(word.clone());
            let mut app = test_app(vec![item.clone()]);
            app.work_selected = 9;
            let (rows, _) = render(&mut app, 120, 30);
            let screen = rows.join("\n");
            assert!(!screen.contains(&word.text()) && !screen.contains("review"), "{screen}");
        }
    }

    #[test]
    fn under_a_task_row_neither_its_recipe_nor_a_second_opinion_nor_the_rules_check_shows() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.recipe = Some(crate::recipe::Recipe { name: "small-fix".to_string(), why: "one function and its test".to_string(), by: "the lead".to_string() });
        item.second = Some(crate::review::SecondShown { by: "codex".to_string(), points: None, running: true, stale: false, file: std::path::PathBuf::new() });
        for (rules, by) in [(Some(crate::rules_check::Shown::Checking), None), (Some(crate::rules_check::Shown::Broken(1, Vec::new())), Some(crate::tasks::ApprovedBy::Lead)), (None, Some(crate::tasks::ApprovedBy::User))] {
            item.rules = rules;
            item.git.as_mut().unwrap().approved = by.is_some();
            item.git.as_mut().unwrap().approved_by = by;
            for selected in [0, 9] {
                let mut app = test_app(vec![item.clone()]);
                app.work_selected = selected;
                let (rows, _) = render(&mut app, 120, 30);
                let work: String = rows.iter().map(|row| row.chars().take(66).collect::<String>()).collect::<Vec<_>>().join("\n");
                for lead in ["recipe", "small fix", "second opinion", "rules", "checking"] {
                    assert!(!work.contains(lead), "{lead} is the lead's: {work}");
                }
            }
        }
    }

    #[test]
    fn a_pushed_tasks_check_waits_under_to_check_and_out_of_needs_you_and_the_questions() {
        let mut out = crate::status::tests::task(Some("idle"), Some("ready"), 0);
        out.phase = Some(crate::phase::Record { phase: crate::phase::Phase::NeedsYou(crate::phase::Why::Verify), since: crate::messages::now() - 2 * 86_400, by: "verify".to_string(), from: None });
        out.check = Some(crate::verify_after::Held { what: "send the lead a message from the phone".to_string(), why: Some("only your paired phone reaches the hub".to_string()), landed: Some("3f2a91c Let a phone message wait".to_string()), asked: Some("k1".to_string()), ran: vec![crate::verify_after::Ran { command: "kebbie hub status".to_string(), exit: Some(0) }, crate::verify_after::Ran { command: "curl -s hub/board".to_string(), exit: Some(7) }], ..Default::default() });
        let verify = format!(r#"{{"id":"k1","at":30,"from":"billing@web","to":"you","kind":"{}","text":"billing is out. Check: send the lead a message from the phone.","state":"asked","question":{{"options":[{{"label":"Verified","meaning":"closes it"}},{{"label":"Not yet","meaning":"later"}}],"recommend":0}}}}"#, crate::kebbie_questions::VERIFY_KIND);
        assert_eq!((out.group(), out.wanted("enter")), (Group::ToCheck, None), "nothing is wanted of the user now");
        for selected in [9, 0] {
            let mut app = test_app(vec![out.clone()]);
            app.questions = crate::messages::fold(&verify);
            app.work_selected = selected;
            let (rows, _) = render(&mut app, 120, 30);
            let screen = rows.join("\n");
            assert!(screen.contains("TO CHECK") && !screen.contains("NEEDS YOU"), "{screen}");
            assert_eq!(app.s_question(&out), Some(0), "s on the row opens the check to answer it");
            assert!(screen.contains("check: send the lead a message from the phone") && screen.contains("out 2 d"), "{screen}");
            assert!(screen.contains("◌ 1 to check") && screen.contains("● 0 need you") && !screen.contains("? 1 question") && !screen.contains("question waits on you"), "the header counts the check apart from what needs an answer now: {screen}");
            assert_eq!(screen.contains("why you") && screen.contains("only your paired phone reaches the hub") && screen.contains("Verified closes it · Not yet · Something is wrong"), selected == 0, "the selected row says why only the user can make it: {screen}");
            assert!(!screen.contains("3f2a91c") && !screen.contains("it ran") && !screen.contains("kebbie hub status"), "what the task ran and what landed stay off the user's card: {screen}");
        }
    }

    #[test]
    fn free_worktrees_are_counted_per_repo() {
        let checkout = |name: &str, free_slots| Checkout { name: name.to_string(), changed: 0, free_slots, busy_slots: 0 };
        assert_eq!(free_worktrees(&[checkout("kebbie", 1), checkout("web", 0), checkout("api", 2)]), " · free worktrees: kebbie 1, api 2");
        assert_eq!(free_worktrees(&[checkout("web", 0)]), "");
    }

    #[test]
    fn a_note_another_machine_works_on_says_which_and_asks_before_it_starts_here() {
        use ratatui::crossterm::event::KeyCode;
        let today = crate::backlog::today();
        let day = |back: i64| { let (year, month, date) = crate::when::civil(today - back); format!("{year:04}-{month:02}-{date:02}") };
        let claim = |since: &str, updated: &str| crate::vault::Claim { machine: "devbox".to_string(), task: "billing".to_string(), repo: "web".to_string(), since: format!("{since}T08:00:00Z"), updated: updated.to_string() };
        let mut app = test_app(vec![served("search-filters")]);
        app.ongoing = vec![
            Ongoing { also: Vec::new(), key: "Projects/web-billing.md".to_string(), title: "web billing".to_string(), area: "web".to_string(), task: None, claim: Some(claim(&day(2), &day(2))), ..Ongoing::default() },
            Ongoing { also: Vec::new(), key: "Projects/web-old.md".to_string(), title: "web old".to_string(), area: "web".to_string(), task: None, claim: Some(claim(&day(30), &day(20))), ..Ongoing::default() },
        ];
        app.column = Column::Backlog;
        let (rows, _) = render(&mut app, 200, 50);
        let screen = rows.join("\n");
        assert!(screen.contains("working on devbox · billing") && !screen.contains("no task · ⏎ details"), "{screen}");
        assert!(screen.contains("working on devbox · billing · stale 20 d"), "a claim quiet for more than 14 days shows as stale: {screen}");
        app.column = Column::Backlog;
        app.backlog_selected = 0;
        assert_eq!(app.choices()[0].label, "Start here too");
        app.act(Act::Go);
        assert!(matches!(&app.mode, Mode::ConfirmClaimed { entry, about, machine, nudged: false } if machine == "devbox" && entry.reference == "Projects/web-billing.md" && about.starts_with("kebbie working on devbox · billing since")), "go asks first");
        let (rows, _) = render(&mut app, 200, 50);
        assert!(rows.join("\n").contains("Start it here and take the note over from devbox?"), "{}", rows.join("\n"));
        press(&mut app, key(KeyCode::Char('n')));
        assert!(matches!(app.mode, Mode::Normal), "n leaves it to the other machine");
        app.act(Act::Go);
        press(&mut app, key(KeyCode::Char('y')));
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::ClaimedName(entry), buffer, .. } if entry.reference == "Projects/web-billing.md" && buffer == "web-billing"), "y asks for the task's name, and the start passes --anyway");
        app.mode = Mode::Normal;
        app.backlog.entries = vec![crate::backlog::Entry { source: "vault".to_string(), title: "web billing".to_string(), priority: "high".to_string(), area: "web".to_string(), reference: "Projects/web-billing.md".to_string(), summary: String::new(), age: String::new(), shape: Default::default() }];
        app.backlog_selected = 2;
        app.act(Act::Go);
        assert!(matches!(app.mode, Mode::ConfirmClaimed { .. }), "the same note in the Backlog column asks too");
        let source = include_str!("input.rs");
        assert!(source.contains("Purpose::ClaimedName(entry) => (entry, text, None, true)") && source.contains("command.arg(\"--anyway\")"));
    }

    #[test]
    fn a_refresh_that_cannot_read_the_vault_keeps_the_note_line_and_the_ongoing_notes() {
        let empty = || crate::backlog::Backlog { updated: None, vault: Default::default(), entries: Vec::new() };
        let mut app = test_app(vec![served("search-filters")]);
        let note = Ongoing { also: vec!["search-filters@web".to_string()], key: "Projects/search-filters.md".to_string(), title: "search filters".to_string(), area: "web".to_string(), task: Some("search-filters@api".to_string()), ..Ongoing::default() };
        app.take_lists(empty(), Vec::new(), Some(vec![note]));
        let shows = |app: &mut App| render(app, 84, 50).0.join("\n").contains("note    vault: Projects/search-filters.md");
        assert!(shows(&mut app), "the other half's task finds the note");
        app.take_lists(empty(), Vec::new(), None);
        assert!(shows(&mut app) && app.ongoing.len() == 1, "a failed read draws the notes it read last");
        app.take_lists(empty(), Vec::new(), Some(Vec::new()));
        assert!(!shows(&mut app) && app.ongoing.is_empty(), "a read that finds none clears them");
    }

    #[test]
    fn ongoing_notes_head_the_backlog_with_their_task_or_a_resume() {
        let mut app = test_app(vec![served("search-filters")]);
        app.ongoing = vec![
            Ongoing { also: Vec::new(), key: "Projects/search-filters.md".to_string(), title: "search filters".to_string(), area: "web".to_string(), task: Some("search-filters@web".to_string()), claim: None, ..Ongoing::default() },
            Ongoing { also: Vec::new(), key: "Projects/docs-refresh.md".to_string(), title: "docs refresh".to_string(), area: "shop".to_string(), task: None, claim: None, ..Ongoing::default() },
        ];
        let screen = render(&mut app, 84, 50).0.join("\n");
        assert!(screen.contains("note    vault: Projects/search-filters.md"), "the task shows its note: {screen}");
        app.column = Column::Backlog;
        let (rows, _) = render(&mut app, 84, 50);
        let screen = rows.join("\n");
        let (_, backlog) = find(&rows, "BACKLOG")[0];
        let (_, ongoing) = find(&rows, "ONGOING")[0];
        assert!(backlog < ongoing && screen.contains("task search-filters@web") && screen.contains("no task · ⏎ details"), "{screen}");
        app.backlog_selected = 1;
        assert_eq!(app.choices()[0].label, "Resume as task");
        app.act(Act::Go);
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::BacklogName(entry), .. } if entry.reference == "Projects/docs-refresh.md" && entry.source == "vault"));
        app.mode = Mode::Normal;
        app.backlog_selected = 0;
        app.act(Act::Go);
        assert!(app.column == Column::Work && app.work_selected == 0, "a note with a task goes to it");
    }

    #[test]
    fn each_backlog_row_says_its_state_and_the_selected_one_its_card_or_options() {
        use crate::backlog::Entry;
        use crate::backlog_file::{Shape, State};
        let mut app = test_app(Vec::new());
        let item = |title: &str, reference: &str, source: &str, age: &str, shape: Shape| Entry { source: source.to_string(), title: title.to_string(), priority: "high".to_string(), area: "web".to_string(), reference: reference.to_string(), summary: "You stay signed in when you reload a page.".to_string(), age: age.to_string(), shape };
        app.backlog.entries = vec![
            item("Rounding per invoice", "Projects/rounding.md", "vault", "3 d", Shape { state: Some(State::Drafting), waiting: 2, ..Shape::default() }),
            item("Retry a failed CI push", "Projects/retry.md", "vault", "0 d", Shape { state: Some(State::Drafting), ..Shape::default() }),
            item("Session drops on reload", "Projects/session.md", "vault", "6 d", Shape { state: Some(State::Ready), ..Shape::default() }),
            item("ci push retry flaky", "kept:abc123", "kept", "0 d", Shape { state: Some(State::ToWrite), kept: true, ..Shape::default() }),
        ];
        (app.column, app.backlog_selected) = (Column::Backlog, 2);
        let (rows, buffer) = render(&mut app, 124, 30);
        let screen = rows.join("\n");
        for wanted in ["Rounding per invoice", "2 questions · 3 d", "drafting · 0 d", "the lead is writing it out from the code, the", "Session drops on reload", "to write · 0 d", "the lead files it in the vault"] {
            assert!(screen.contains(wanted), "{wanted}:\n{screen}");
        }
        let (x, y) = find(&rows, "2 questions · 3 d")[0];
        assert!(coloured(&buffer[(x as u16, y as u16)], (0xf9, 0xe2, 0xaf)) && !coloured(&buffer[(x as u16 + 12, y as u16)], (0xf9, 0xe2, 0xaf)), "the questions alone are yellow");
        app.column = Column::Backlog;
        app.backlog_selected = 0;
        let screen = render(&mut app, 124, 30).0.join("\n");
        assert!(screen.contains("drafting: 2 questions wait on you before it") && screen.contains("⏎ card · g start") && screen.contains("vault note"), "{screen}");
        app.backlog_selected = 2;
        let screen = render(&mut app, 124, 30).0.join("\n");
        assert!(screen.contains("You stay signed in when you reload a page.") && screen.contains("starts as"), "a ready item's about is its goal: {screen}");
        app.backlog_selected = 3;
        let screen = render(&mut app, 124, 30).0.join("\n");
        assert!(screen.contains("kept by kebbie") && screen.contains("to write: the lead writes it out and files it") && screen.contains("⏎ options") && !screen.contains("starts as"), "{screen}");
        press(&mut app, key(KeyCode::Char('g')));
        assert!(matches!(app.mode, Mode::Normal) && app.notice.as_ref().is_some_and(|(text, _)| text.contains("has yet to write it out")), "a kept row has nothing to start yet");
        press(&mut app, key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Options(_)), "a kept row has no card: ⏎ is its options");
    }

    fn waiting_item(title: &str, priority: &str, age: &str, waiting: usize) -> crate::backlog::Entry {
        use crate::backlog_file::{Shape, State};
        let shape = Shape { state: Some(if waiting > 0 { State::Drafting } else { State::Ready }), waiting, ..Shape::default() };
        crate::backlog::Entry { source: "vault".to_string(), title: title.to_string(), priority: priority.to_string(), area: "web".to_string(), reference: format!("Projects/{}.md", title.to_lowercase().replace(' ', "-")), age: age.to_string(), shape, ..crate::backlog::Entry::default() }
    }

    #[test]
    fn the_backlog_page_heads_with_needs_you_newest_first_and_the_tab_counts_them() {
        let mut app = test_app(Vec::new());
        app.backlog.entries = vec![waiting_item("Rounding per invoice", "high", "5 d", 2), waiting_item("Session drops on reload", "low", "9 d", 0), waiting_item("Links show used pages", "medium", "1 d", 1)];
        app.column = Column::Backlog;
        app.backlog_selected = 2;
        let (rows, _) = render(&mut app, 124, 30);
        let screen = rows.join("\n");
        let at = |text: &str| find(&rows, text).first().map_or(usize::MAX, |found| found.1);
        assert!(at("NEEDS YOU  2") < at("Links show used pages") && at("Links show used pages") < at("Rounding per invoice") && at("Rounding per invoice") < at("LOW  1"), "{screen}");
        assert!(!screen.contains("HIGH") && !screen.contains("MEDIUM"), "an item under Needs you leaves its priority's group: {screen}");
        assert!(screen.contains("you: answer on its card"), "{screen}");
        assert!(screen.contains("2 Backlog ?2"), "the tab counts the items waiting on you: {screen}");
        assert_eq!(app.selected_entry().map(|entry| entry.title), Some("Session drops on reload".to_string()), "the cursor's rows run in the order drawn");
        app.backlog_selected = 0;
        assert_eq!(app.selected_entry().map(|entry| entry.title), Some("Links show used pages".to_string()));
        app.backlog.entries.iter_mut().for_each(|entry| entry.shape.waiting = 0);
        let screen = render(&mut app, 124, 30).0.join("\n");
        assert!(!screen.contains("NEEDS YOU") && !screen.contains("?2"), "{screen}");
    }

    #[test]
    fn a_vault_note_that_is_a_draft_shows_to_write_and_a_written_one_in_any_shape_does_not() {
        use crate::backlog_file::State;
        let state = crate::sh::test_dir("board-vault-to-write");
        let written = "## Background\n\nB.\n\n## Goal\n\nThe phone app runs native.\n\n## What we know\n\nK.\n\n## Open questions\n\n## Out of scope\n\nO.\n\n## Source\n\nS.\n";
        let empty_goal = written.replace("The phone app runs native.", "");
        let bodies = serde_json::json!({ "Projects/written.md": { "mtime": null, "body": written }, "Projects/old.md": { "mtime": null, "body": "One line from before the template." }, "Projects/empty.md": { "mtime": null, "body": empty_goal } });
        std::fs::write(crate::backlog::bodies_file(&state), bodies.to_string()).unwrap();
        let note = |title: &str, reference: &str| crate::backlog::Entry { source: "vault".to_string(), title: title.to_string(), priority: "high".to_string(), area: "ios".to_string(), reference: reference.to_string(), age: "25 d".to_string(), ..Default::default() };
        let entries = vec![note("Native app", "Projects/written.md"), note("Old idea", "Projects/old.md"), note("Empty goal", "Projects/empty.md"), note("Not read yet", "Projects/unread.md")];
        let mut items: Vec<(crate::backlog::Entry, Option<String>)> = entries.into_iter().map(|entry| (entry, None)).collect();
        let builtin = crate::item_template::Template::builtin();
        crate::backlog::shape_all(&mut items, &Default::default(), None, &state, &crate::backlog::Templates { local: builtin.clone(), vault: builtin });
        let shaped: Vec<crate::backlog::Entry> = items.into_iter().map(|(entry, _)| entry).collect();
        assert_eq!(shaped.iter().map(|entry| entry.shape.state).collect::<Vec<_>>(), [Some(State::Ready), Some(State::ToWrite), Some(State::Ready), None], "one line is a draft, a written note with an empty section is not, and a note with no copy yet is read, never judged to write");
        let mut app = test_app(Vec::new());
        app.backlog.entries = shaped;
        app.column = Column::Backlog;
        let screen = render(&mut app, 124, 30).0.join("\n");
        let line = |title: &str| screen.lines().find(|line| line.contains(title)).unwrap_or_default().to_string();
        assert!(line("Old idea").contains("to write · 25 d"), "{screen}");
        assert!(!line("Native app").contains("to write") && !line("Empty goal").contains("to write"), "{screen}");
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn a_merged_row_points_at_the_note_it_went_into_and_opens_it() {
        use crate::backlog_file::{Shape, State};
        let mut app = test_app(Vec::new());
        let note = crate::backlog::Entry { source: "vault".to_string(), title: "kebbie-ios: native iOS app".to_string(), priority: "high".to_string(), area: "ios".to_string(), reference: "Projects/kebbie-ios.md".to_string(), age: "25 d".to_string(), shape: Shape { state: Some(State::Ready), ..Shape::default() }, ..Default::default() };
        let merged = crate::backlog::Entry { source: "kept".to_string(), title: "Native app for the Duo · merged into kebbie-ios: native iOS app".to_string(), priority: "high".to_string(), reference: "kept:abc123".to_string(), age: "0 d".to_string(), shape: Shape { state: Some(State::Ready), kept: true, into: "Projects/kebbie-ios.md".to_string(), ..Shape::default() }, ..Default::default() };
        app.backlog.entries = vec![merged, note];
        (app.column, app.backlog_selected) = (Column::Backlog, 0);
        let screen = render(&mut app, 124, 30).0.join("\n");
        assert!(screen.contains("Native app for the Duo · merged into kebbie-ios") && screen.contains("merged into the note Projects/kebbie-ios.md: ⏎ opens it"), "{screen}");
        assert_eq!(app.merged_note(&app.backlog.entries[0].clone()).area, "ios", "the note as the backlog lists it");
    }

    fn two_notes_and_two_entries(app: &mut crate::board::App) {
        app.ongoing = vec![
            Ongoing { also: Vec::new(), key: "Projects/search-filters.md".to_string(), title: "search filters".to_string(), area: "web".to_string(), task: Some("search-filters@web".to_string()), claim: None, ..Ongoing::default() },
            Ongoing { also: Vec::new(), key: "Projects/docs-refresh.md".to_string(), title: "docs refresh".to_string(), area: "shop".to_string(), task: None, claim: None, ..Ongoing::default() },
        ];
        let entry = |title: &str, reference: &str| crate::backlog::Entry { source: "vault".to_string(), title: title.to_string(), priority: "high".to_string(), area: "web".to_string(), reference: reference.to_string(), summary: String::new(), age: String::new(), shape: Default::default() };
        app.backlog.entries = vec![entry("nightly import", "Projects/nightly.md"), entry("price alerts", "Projects/alerts.md")];
    }

    #[test]
    fn work_groups_follow_the_configured_order_and_the_rest_keep_theirs() {
        let mut working = crate::status::tests::task(Some("working"), None, 0);
        working.name = "busy-one".to_string();
        let mut blocked = crate::status::tests::task(Some("blocked"), None, 0);
        blocked.name = "stuck-one".to_string();
        let items = vec![blocked, working, served("ready-one")];
        let groups: Vec<Group> = items.iter().map(Item::group).collect();
        assert!(groups.windows(2).all(|pair| pair[0] < pair[1]), "three groups in today's order: {groups:?}");
        let mut app = test_app(Vec::new());
        app.groups = crate::config::group_order(&[groups[2]]);
        app.set_tasks(items);
        let (rows, _) = render(&mut app, 84, 40);
        let at = |group: Group| find(&rows, group.title())[0].1;
        assert!(at(groups[2]) < at(groups[0]) && at(groups[0]) < at(groups[1]), "the listed group first, the others after it in today's order:\n{}", rows.join("\n"));
        assert_eq!(app.selected_task().map(|item| item.name).as_deref(), Some("ready-one"), "the top row is the first task");
    }

    #[test]
    fn ongoing_at_the_bottom_follows_the_backlog_and_keys_clicks_and_filters_act_on_the_row_shown() {
        let mut app = test_app(vec![served("search-filters")]);
        two_notes_and_two_entries(&mut app);
        app.ongoing_at = crate::config::OngoingAt::Bottom;
        app.column = Column::Backlog;
        let (rows, _) = render(&mut app, 84, 50);
        let (_, ongoing) = find(&rows, "ONGOING")[0];
        let (_, alerts) = find(&rows, "price alerts")[0];
        assert!(find(&rows, "HIGH")[0].1 < alerts && alerts < ongoing && ongoing < find(&rows, "docs refresh")[0].1, "{}", rows.join("\n"));
        app.backlog_selected = 0;
        assert_eq!(app.choices()[0].label, "Start as task");
        app.act(Act::Go);
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::BacklogName(entry), .. } if entry.reference == "Projects/nightly.md"), "the top row is the first backlog entry");
        app.mode = Mode::Normal;
        let (rows, _) = render(&mut app, 84, 50);
        let (x, y) = find(&rows, "docs refresh")[0];
        click(&mut app, x as u16, y as u16);
        assert_eq!(app.selected_ongoing().map(|note| note.key).as_deref(), Some("Projects/docs-refresh.md"), "a click selects the note it lands on");
        let (rows, _) = render(&mut app, 84, 50);
        let (x, y) = find(&rows, "docs refresh")[0];
        click(&mut app, x as u16, y as u16);
        assert!(matches!(&app.mode, Mode::NoteCard { key, .. } if key == "Projects/docs-refresh.md"), "a second click opens its card");
        app.mode = Mode::Normal;
        app.set_filter("docs".to_string());
        app.act(Act::Go);
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::BacklogName(entry), label, .. } if entry.reference == "Projects/docs-refresh.md" && label.starts_with("Resume")), "filtering selects the note shown");
        app.mode = Mode::Normal;
        app.set_filter("alerts".to_string());
        let (rows, _) = render(&mut app, 84, 50);
        assert!(!rows.join("\n").contains("docs refresh"), "{}", rows.join("\n"));
        app.act(Act::Go);
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::BacklogName(entry), .. } if entry.reference == "Projects/alerts.md"));
        app.mode = Mode::Normal;
        app.set_filter(String::new());
        app.backlog_selected = 2;
        app.act(Act::Go);
        assert!(app.column == Column::Work && app.work_selected == 0, "the first note, below the entries, goes to its task");
    }

    #[test]
    fn hidden_ongoing_leaves_only_the_backlog() {
        let mut app = test_app(vec![served("search-filters")]);
        two_notes_and_two_entries(&mut app);
        app.ongoing_at = crate::config::OngoingAt::Hidden;
        app.column = Column::Backlog;
        let (rows, _) = render(&mut app, 84, 50);
        let screen = rows.join("\n");
        assert!(!screen.contains("ONGOING") && !screen.contains("docs refresh") && screen.contains("price alerts"), "{screen}");
        app.move_selection(1);
        app.move_selection(1);
        assert_eq!(app.backlog_selected, 1, "the selection stops at the last entry");
        assert_eq!(app.selected_entry().map(|entry| entry.reference).as_deref(), Some("Projects/alerts.md"));
    }

    #[test]
    fn enter_on_an_ongoing_note_opens_a_card_with_what_the_note_is_about() {
        let body = "# Search filters that remember\n\n## Problem\nFilters reset on every visit, see https://example.com/issues/12 for the report.\n\n## Lösning\nKeep price and size in the URL.\n\n## Beslut\nNot for the card.\n";
        let mut app = test_app(vec![served("search-filters")]);
        let title = "search filters that remember price and size across visits and devices";
        let claim = crate::vault::Claim { machine: "devbox".to_string(), task: "billing".to_string(), repo: "web".to_string(), since: "2026-10-19T08:00:00Z".to_string(), updated: "2026-10-20".to_string() };
        app.ongoing = vec![Ongoing { also: Vec::new(),
            key: "Projects/search-filters.md".to_string(), title: title.to_string(), area: "web".to_string(), task: Some("search-filters@web".to_string()), claim: Some(claim),
            status: "active".to_string(), summary: "Filters survive a reload.".to_string(), opening: super::super::note_card::opening(body),
        }];
        app.column = Column::Backlog;
        let (rows, _) = render(&mut app, 84, 50);
        assert!(!rows.join("\n").contains(title), "the row cuts the title");
        press(&mut app, key(KeyCode::Enter));
        assert!(matches!(&app.mode, Mode::NoteCard { key, .. } if key == "Projects/search-filters.md"));
        let (rows, buffer) = render(&mut app, 120, 50);
        let screen: String = rows.iter().map(|row| row.trim().trim_matches('│').trim()).collect::<Vec<_>>().join("\n");
        for wanted in [title, "area      web", "status    active", "summary   Filters survive a reload.", "works on  devbox · billing · since 2026-10-19", "task      search-filters@web · runs here", "note      vault: Projects/search-filters.md", "Problem", "Lösning", "Keep price and size in the URL.", "g go to its task"] {
            assert!(screen.contains(wanted), "{wanted:?} in:\n{screen}");
        }
        assert!(!screen.contains("Not for the card") && !screen.contains("Search filters that remember\n"), "the card shows the opening sections, not the heading or the rest:\n{screen}");
        assert_whole_link(&buffer, "https://example.com/issues/12", 1, "a URL in the note");
        press(&mut app, key(KeyCode::Char('g')));
        assert!(app.column == Column::Work && app.work_selected == 0 && matches!(app.mode, Mode::Normal), "g in the card does what the note offers");
    }

    #[test]
    fn a_long_note_scrolls_in_its_card() {
        let mut app = test_app(Vec::new());
        let body: String = (1..=60).map(|line| format!("line {line} of the problem\n")).collect();
        app.ongoing = vec![Ongoing { also: Vec::new(), key: "Projects/long.md".to_string(), title: "long".to_string(), area: "web".to_string(), opening: super::super::note_card::opening(&format!("## Problem\n{body}")), ..Ongoing::default() }];
        app.column = Column::Backlog;
        press(&mut app, key(KeyCode::Enter));
        let (rows, _) = render(&mut app, 100, 30);
        assert!(!rows.join("\n").contains("line 60 ") && rows.join("\n").contains("scroll"), "{}", rows.join("\n"));
        for _ in 0..100 {
            press(&mut app, key(KeyCode::Down));
            render(&mut app, 100, 30);
        }
        let (rows, _) = render(&mut app, 100, 30);
        assert!(rows.join("\n").contains("line 60 of the problem"), "{}", rows.join("\n"));
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal));
    }

    fn four_tasks() -> Vec<Item> {
        ["push-notice", "ci-cancelled", "subtask-steps", "feed-hang"].iter().map(|name| {
            let mut item = crate::status::tests::task(Some("working"), None, 1);
            item.name = name.to_string();
            crate::status::tests::in_phase(&mut item, crate::phase::Phase::Working);
            item
        }).collect()
    }

    fn work_side(row: &str) -> String {
        row.chars().take(62).collect::<String>()
    }

    #[test]
    fn tasks_stand_as_blocks_a_line_apart_each_hanging_on_a_rule_under_its_status_glyph() {
        let mut app = test_app(four_tasks());
        let (rows, _) = render(&mut app, 120, 40);
        let screen = rows.join("\n");
        let group = find(&rows, "WORKING")[0].1;
        assert!(work_side(&rows[group + 1]).trim().is_empty(), "a line under the group's title: {screen}");
        let mut ends = Vec::new();
        for name in ["push-notice", "ci-cancelled", "subtask-steps", "feed-hang"] {
            let at = find(&rows, &format!("◐ {name}"))[0].1;
            assert!(work_side(&rows[at - 1]).trim().is_empty(), "an empty line before {name}: {screen}");
            let glyph = rows[at].chars().position(|character| character == '◐').unwrap();
            let rule = |row: usize| rows[row].chars().nth(glyph);
            if name != "push-notice" {
                assert!(!matches!(rule(at + 1), Some('│' | '╰')), "nothing under {name} is the user's, so nothing hangs under it: {screen}");
                ends.push((at, at));
                continue;
            }
            let mut end = at + 1;
            while rule(end) == Some('│') {
                end += 1;
            }
            assert!(end > at + 1, "the open task's detail hangs over lines on the rule: {screen}");
            assert_eq!(rule(end), Some('╰'), "{name}'s block ends on ╰ under its glyph: {screen}");
            assert!(work_side(&rows[end]).contains("options"), "{screen}");
            ends.push((at, end));
        }
        let (first, last) = ends[0];
        assert!(rows[first..=last].iter().all(|row| row.chars().nth(2) == Some('▌')), "the bar runs down the whole selected block: {screen}");
        let (_, buffer) = render(&mut app, 120, 40);
        assert_eq!(buffer[(3, last as u16)].fg, FAINT, "the rule is drawn faint");
        assert_eq!(buffer[(20, last as u16)].bg, SURFACE, "the selection's background covers the block's last line");
        let (second, second_end) = ends[1];
        assert!((second..=second_end).all(|row| rows[row].chars().nth(2) == Some(' ')), "{screen}");
    }

    #[test]
    fn a_task_block_draws_unselected_while_the_cursor_is_on_the_issues_row_or_the_fixed_block() {
        let mut app = test_app(four_tasks());
        let offer = |id: &str| super::super::bug_report::Offer { id: id.to_string(), report: crate::report_wire::BugReport { kind: None, title: format!("bug {id}"), text: String::new(), version: "0.26.0".to_string(), os: "macos".to_string() } };
        app.offers = vec![offer("a1"), offer("b2"), offer("c3")];
        app.fixed = Some(crate::issue_recheck::Fixed { version: "0.27.0".to_string(), titles: vec!["push hid git's error".to_string()], bugs: vec!["a0".to_string()], wishes: 0, last: 0 });
        app.work_selected = 3;
        press(&mut app, key(KeyCode::Down));
        assert!(app.offer_panel.focused && !app.offer_panel.on_fixed, "↓ from the last task selects the issues row");
        let check = |app: &mut App, on: &str| {
            let (rows, buffer) = render(app, 120, 40);
            let screen = rows.join("\n");
            let start = find(&rows, "◐ feed-hang")[0].1;
            let glyph = rows[start].chars().position(|character| character == '◐').unwrap();
            let mut end = start + 1;
            while matches!(rows[end].chars().nth(glyph), Some('│')) {
                end += 1;
            }
            for row in start..=end {
                assert_ne!(rows[row].chars().nth(2), Some('▌'), "no bar on the task's line {row} while {on} is selected: {screen}");
                for x in 0..60u16 {
                    assert_ne!(buffer[(x, row as u16)].bg, SURFACE, "no selection background at ({x}, {row}) while {on} is selected: {screen}");
                }
            }
            assert_eq!(rows.iter().filter(|row| work_side(row).contains('▌')).count(), 1, "only {on} carries the bar: {screen}");
        };
        check(&mut app, "the issues row");
        app.focus_fixed();
        check(&mut app, "the fixed block");
    }

    #[test]
    fn a_short_column_drops_the_empty_lines_between_tasks_first_and_keeps_the_rule_and_the_bar() {
        let mut app = test_app(four_tasks());
        let (rows, _) = render(&mut app, 120, 16);
        let screen = rows.join("\n");
        let group = find(&rows, "WORKING")[0].1;
        assert!(rows[group + 1].contains("▌◐ push-notice"), "no empty line under the group's title: {screen}");
        let second = find(&rows, "◐ ci-cancelled")[0].1;
        assert!(rows[second - 1].contains('╰') && rows[second - 1].chars().nth(2) == Some('▌'), "the task above ends right over it, its bar kept: {screen}");
        let third = find(&rows, "◐ subtask-steps")[0].1;
        assert!(rows[third - 1].contains("◐ ci-cancelled"), "{screen}");
    }

    #[test]
    fn every_question_the_header_counts_shows_on_a_row_of_the_board() {
        let verify = |id: &str, from: &str| format!(r#"{{"id":"{id}","at":30,"from":"{from}","to":"you","kind":"{}","text":"Check it on the phone","state":"asked","question":{{"options":[{{"label":"Verified","meaning":"it holds"}},{{"label":"Not yet","meaning":"later"}}],"recommend":0}}}}"#, crate::kebbie_questions::VERIFY_KIND);
        let mut asking = crate::status::tests::task(Some("idle"), Some("needs-you"), 1);
        asking.question = crate::messages::fold(QUESTION).into_iter().next();
        let mut working = crate::status::tests::task(Some("working"), Some("working"), 1);
        working.name = "search".to_string();
        let mut folded = crate::status::tests::task(Some("working"), Some("working"), 1);
        folded.name = "infra".to_string();
        folded.project = Some("hub".to_string());
        let mut parked = crate::status::tests::task(Some("idle"), Some("working"), 1);
        parked.name = "docs".to_string();
        parked.parked = Some(tasks::Parked { until: None });
        let mut app = test_app(vec![asking, working, folded, parked]);
        let asked = crate::messages::fold(&[QUESTION.to_string(), verify("k1", "billing@web"), verify("k2", "search@web"), verify("k3", "infra@web"), verify("k4", "docs@web"), verify("k5", &crate::projects::lead_address("hub")), verify("k6", "ended@web")].join("\n"));
        (app.questions, app.project_questions) = super::super::of_project(None, &app.tasks, asked);
        let (rows, _) = render(&mut app, 140, 50);
        let screen = rows.join("\n");
        assert!(screen.contains("? 5 questions"), "the main board counts no question of a folded project: {screen}");
        assert!(screen.contains("? ended@web") && screen.contains("a question · ⏎ opens it"), "a question whose asker has no row gets one of its own: {screen}");
        assert!(screen.contains("2 questions wait on you"), "the asking task's row counts kebbie's question beside its own: {screen}");
        assert!(screen.contains("1 question waits on you"), "a working task's row shows kebbie's question on it: {screen}");
        assert!(screen.contains("hub · 1 working · 2 questions") && !screen.contains("? hub · lead"), "the folded project line counts its tasks' and its lead's questions, and neither gets a row: {screen}");
        assert!(screen.contains("1 parked · 1 question"), "the parked line counts kebbie's question on a parked task: {screen}");
    }

    #[test]
    fn a_project_leads_plan_question_keeps_its_row_and_its_key_in_the_narrow_pane_its_board_opens_in() {
        let asked = r#"{"id":"spec1","at":30,"from":"shop.lead","to":"you","text":"Approve the checkout spec?","state":"asked","question":{"options":[{"label":"Approve","meaning":"build it"},{"label":"Change it","meaning":"say what"}],"recommend":1,"plan":"vault:Projects/shop.md"}}"#;
        for (width, wording) in [(140, "a plan to approve · ⏎ opens it"), (40, "plan · ⏎ opens it"), (30, "⏎ opens it")] {
            let mut app = test_app(Vec::new());
            app.project = Some("shop".to_string());
            app.questions = crate::messages::fold(asked);
            let (rows, _) = render(&mut app, width, 30);
            let screen = rows.join("\n");
            assert!(screen.contains("NEEDS YOU") && screen.contains("? shop · lead") && screen.contains(wording), "at {width} columns, with the compact header's ? 1 only, the empty project board still names the lead's question and its key: {screen}");
        }
    }

    #[test]
    fn a_project_leads_plan_question_has_a_row_on_its_projects_board_that_opens_it() {
        let asked = r#"{"id":"spec1","at":30,"from":"shop.lead","to":"you","text":"Approve the checkout spec?","state":"asked","question":{"options":[{"label":"Approve","meaning":"build it"},{"label":"Change it","meaning":"say what"}],"recommend":1,"plan":"vault:Projects/shop.md"}}"#;
        let mut app = test_app(Vec::new());
        app.project = Some("shop".to_string());
        app.questions = crate::messages::fold(asked);
        let (rows, _) = render(&mut app, 140, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("NEEDS YOU") && screen.contains("? shop · lead") && screen.contains("a plan to approve · ⏎ opens it"), "the lead's question stands as a row under Needs you though the project has no task: {screen}");
        assert_eq!(app.asks_shown(), [super::super::asks::Ask::Question(0)]);
        app.focus_asks(0);
        app.open_ask();
        assert!(matches!(app.mode, Mode::Questions(_)), "⏎ opens the questions window at it");
        let (rows, _) = render(&mut app, 140, 30);
        assert!(rows.join("\n").contains("Approve the checkout spec?"), "{}", rows.join("\n"));
    }

    #[test]
    fn a_question_no_task_owns_counts_under_needs_you_and_kebbie_next_lists_it() {
        let restart = r#"{"id":"r1","at":30,"from":"kebbie","to":"you","kind":"restart","about":"pane-7","text":"lead: restart anyway?","state":"asked","question":{"options":[{"label":"Yes","meaning":"now"},{"label":"No","meaning":"later"}],"recommend":2}}"#;
        let mut app = test_app(vec![crate::status::tests::task(Some("working"), Some("working"), 1)]);
        app.questions = crate::messages::fold(restart);
        let (rows, _) = render(&mut app, 160, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("● 1 need you") && screen.contains("? 1 question") && screen.contains("? kebbie"), "the header counts it under Needs you, where it has a row of its own: {screen}");
        let next = app.next();
        assert_eq!(next.rows.iter().map(|row| (row.part, row.address.as_str())).collect::<Vec<_>>(), [(crate::next::Part::Stopped, "r1")], "kebbie next lists it");
        assert!(next.text(30, &|_| 0).contains("lead: restart anyway?"), "{}", next.text(30, &|_| 0));
        assert_eq!(crate::questions::without_row(&app.questions, &app.tasks).len(), app.questions_without_row(), "the header and kebbie next count the same questions");
    }
}

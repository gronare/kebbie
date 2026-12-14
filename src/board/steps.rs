use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::keys::{self, Act};
use super::review_data::short;
use super::subtasks::read_text;
use crate::status::Item;
use crate::tasks::{self, Subtask, SubtaskState};
use super::widgets::{BLUE, FAINT, GREEN, MAUVE, MUTED, RAISED, RED, SURFACE, TEAL, TEXT, YELLOW, bold, cut, plural, style, text_width};

const INDENT: &str = "    ";

// A task of one subtask is that subtask, so its row would only repeat the task's.
pub(super) fn rows_shown(item: &Item) -> bool {
    item.subtasks.pushed.len() + item.subtasks.items.len() > 1
}

// The subtask rows the cursor walks through: the open ones, as listed.
pub(super) fn walked(item: &Item) -> &[Subtask] {
    if rows_shown(item) { &item.subtasks.items } else { &[] }
}

fn waiting(subtask: &Subtask) -> bool {
    subtask.state == SubtaskState::Ready
}

// Accepting a ready subtask is the user's and means something when task.require_accept holds the push for it, or when the task the lead does not push is still building a later subtask, so the push can take this one ahead; otherwise the push takes what is committed, accepted or not.
pub(super) fn accept_matters(item: &Item, subtask: &Subtask) -> bool {
    item.to_accept.is_some() || (!item.lead_pushes() && !item.reported_ready() && item.subtasks.items.iter().skip_while(|other| other.id != subtask.id).skip(1).any(|later| matches!(later.state, SubtaskState::Planned | SubtaskState::InProgress)))
}

pub(super) fn accept_offered(item: &Item, subtask: &Subtask) -> bool {
    waiting(subtask) && accept_matters(item, subtask)
}

pub(super) fn accept_count(item: &Item) -> usize {
    to_accept(item).count()
}

fn to_accept(item: &Item) -> impl Iterator<Item = &Subtask> {
    item.subtasks.items.iter().filter(|subtask| accept_offered(item, subtask))
}

// The commits of the pushable run at the top of the push order, which a push may take while the task keeps working.
pub(super) fn accepted_run(item: &Item) -> usize {
    item.subtasks.pushable.as_ref().map_or(0, |run| run.count)
}

pub(super) fn to_accept_note(item: &Item) -> Option<String> {
    let count = item.to_accept.as_ref().map_or_else(|| accept_count(item), |waits| waits.count);
    (count > 0).then(|| format!("{} to accept", plural(count, "subtask")))
}

// A changes verdict holds the task in review, so no subtask is offered to accept over it.
pub(super) fn accept_wanted(item: &Item) -> Option<String> {
    if item.held_by_changes() {
        return None;
    }
    let subtask = to_accept(item).next()?;
    Some(format!("accept “{}” · {} review", subtask.title, keys::key(Act::Review)))
}

// A ready subtask is drawn in the user's yellow only while accepting it is the user's and means something; one the lead pushes, or one the push takes as committed, waits on no one.
pub(super) fn step_color(item: &Item, step: &Subtask) -> Color {
    if step.state == SubtaskState::Ready && (item.lead_pushes() || !accept_matters(item, step)) { TEAL } else { mark_color(&step.state) }
}

pub(super) fn mark_color(state: &SubtaskState) -> Color {
    match state {
        SubtaskState::Planned => MUTED,
        SubtaskState::InProgress => BLUE,
        SubtaskState::Ready => YELLOW,
        SubtaskState::Accepted | SubtaskState::Pushed => GREEN,
    }
}

// The state word, or in its place the read count once one is read for the subtask, and for an accepted subtask behind one that is not, which number it waits for.
fn state_word(item: &Item, subtask: &Subtask, read: Option<(usize, usize)>) -> String {
    let waits = subtask.waits_for.as_ref().and_then(|title| item.subtasks.items.iter().find(|other| other.title == *title));
    let shown = read.map_or_else(|| tasks::subtask_word(&subtask.state).to_string(), read_text);
    match (&subtask.state, waits) {
        (SubtaskState::Planned, _) => String::new(),
        (SubtaskState::Accepted, Some(other)) => format!("waits for {} · {shown}", other.number),
        _ => shown,
    }
}

// The title whole, or as many whole words as fit with an ellipsis; None when not even one word does.
pub(super) fn whole_words(text: &str, room: usize) -> Option<String> {
    if text_width(text) <= room {
        return Some(text.to_string());
    }
    let mut kept = String::new();
    for word in text.split_whitespace() {
        let next = if kept.is_empty() { word.to_string() } else { format!("{kept} {word}") };
        if text_width(&next) + 1 > room {
            break;
        }
        kept = next;
    }
    (!kept.is_empty()).then(|| format!("{kept}…"))
}

fn shortened(title: &str, room: usize) -> String {
    whole_words(title, room).unwrap_or_else(|| cut(title, room.max(1)))
}

// The state word always stands; the title is cut to the room beside it.
fn fitted(title: &str, state: &str, room: usize) -> (String, String) {
    if state.is_empty() || room < text_width(state) + 3 {
        return (shortened(title, room), String::new());
    }
    (shortened(title, room.saturating_sub(text_width(state) + 2)), state.to_string())
}

fn step_line(item: &Item, step: &Subtask, width: usize, on: bool, read: Option<(usize, usize)>) -> Line<'static> {
    let number = format!("{} ", step.number);
    let room = width.saturating_sub(INDENT.len() + 2 + number.len());
    let (title, label) = fitted(&step.title, &state_word(item, step, read), room);
    let color = step_color(item, step);
    let planned = step.state == SubtaskState::Planned;
    let gap = room.saturating_sub(text_width(&title) + text_width(&label));
    let indent = if on { vec![Span::raw("  "), Span::styled("▌ ", style(MAUVE))] } else { vec![Span::raw(INDENT)] };
    Line::from([indent, vec![
        Span::styled(tasks::subtask_mark(&step.state), style(color)), Span::raw(" "),
        Span::styled(number, style(MUTED)), Span::styled(title, if on { bold(TEXT) } else { style(if planned { MUTED } else { TEXT }) }),
        Span::raw(" ".repeat(gap)), Span::styled(label, style(color)),
    ]].concat())
}

// Under a subtask with commits, dimmed: its first commit's short sha and subject, and how many more it holds; none when the subject says what the title says.
fn commit_line(step: &Subtask, width: usize) -> Option<Line<'static>> {
    let first = step.commits.first().filter(|first| !crate::card::similar(&first.subject, &step.title))?;
    let lead = INDENT.len() + 2 + step.number.to_string().len() + 1;
    let more = if step.commits.len() > 1 { format!("  +{}", step.commits.len() - 1) } else { String::new() };
    let sha = short(&first.sha).to_string();
    let room = width.saturating_sub(lead + text_width(&sha) + 1 + text_width(&more));
    Some(Line::from(vec![Span::raw(" ".repeat(lead)), Span::styled(sha, style(FAINT)), Span::raw(" "), Span::styled(cut(&first.subject, room.max(1)), style(MUTED)), Span::styled(more, style(MUTED))]))
}

// The task's stages under its subtasks, each with where it stands; the pushable run stops at the first not met.
fn stage_lines(stages: &[kebbie_hub_protocol::Stage], width: usize) -> Vec<Line<'static>> {
    stages.iter().enumerate().map(|(at, stage)| {
        let color = match stage.state {
            kebbie_hub_protocol::StageState::Met => GREEN,
            kebbie_hub_protocol::StageState::Failed => RED,
            kebbie_hub_protocol::StageState::Pushed | kebbie_hub_protocol::StageState::Waiting => YELLOW,
            kebbie_hub_protocol::StageState::Open | kebbie_hub_protocol::StageState::Locked => MUTED,
        };
        let word = tasks::rollout::stage_word(stage, stages);
        let head = format!("stage {} ", at + 1);
        let room = width.saturating_sub(INDENT.len() + 2 + head.len());
        let (title, label) = fitted(&stage.title, &word, room);
        let gap = room.saturating_sub(text_width(&title) + text_width(&label));
        Line::from(vec![
            Span::raw(INDENT), Span::styled(tasks::rollout::mark(stage.state), style(color)), Span::raw(" "), Span::styled(head, style(MUTED)),
            Span::styled(title, style(TEXT)), Span::raw(" ".repeat(gap)), Span::styled(label, style(color)),
        ])
    }).collect()
}

// The line the subtask under the cursor sits on, counted from the first of step_lines.
pub(super) fn cursor_line(item: &Item, at: usize) -> usize {
    usize::from(!item.subtasks.pushed.is_empty()) + item.subtasks.items.iter().take(at).map(|step| 1 + usize::from(commit_line(step, 80).is_some())).sum::<usize>()
}

pub(super) fn step_lines(item: &Item, highlighted: bool, width: usize, cursor: Option<usize>, reads: &[Option<(usize, usize)>]) -> Vec<Line<'static>> {
    if !item.subtasks.listed() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut lit = Vec::new();
    if rows_shown(item) {
        if !item.subtasks.pushed.is_empty() {
            lines.push(Line::from(vec![Span::raw(INDENT), Span::styled(format!("↑ {} pushed", item.subtasks.pushed.len()), style(MUTED))]));
        }
        for (at, step) in item.subtasks.items.iter().enumerate() {
            let on = cursor == Some(at);
            let read = reads.get(at).copied().flatten();
            lit.extend(on.then_some(lines.len()));
            lines.push(step_line(item, step, width, on, read));
            if let Some(line) = commit_line(step, width) {
                lit.extend(on.then_some(lines.len()));
                lines.push(line);
            }
        }
    }
    lines.extend(stage_lines(&item.subtasks.stages, width));
    lines.into_iter().enumerate().map(|(at, line)| match (lit.contains(&at), highlighted) {
        (true, _) => line.style(Style::new().bg(RAISED)),
        (false, true) => line.style(Style::new().bg(SURFACE)),
        (false, false) => line,
    }).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::test_support::*;
    use crate::phase::Phase;
    use crate::tasks::Subtasks;

    pub(crate) fn step(index: usize, title: &str, state: SubtaskState) -> Subtask {
        Subtask { id: format!("s{}", index + 1), number: index + 1, title: title.to_string(), state, commits: Vec::new(), pushed: Vec::new(), extra: false, added: None, contiguous: true, waits_for: None }
    }

    // The subtask done and holding the commits shas, all accepted or none.
    pub(crate) fn holds(step: &mut Subtask, shas: &[&str], accepted: bool) {
        step.state = if accepted { SubtaskState::Accepted } else { SubtaskState::Ready };
        step.commits = shas.iter().map(|sha| tasks::SubtaskCommit { sha: sha.to_string(), subject: format!("subject of {sha}"), accepted }).collect();
    }

    pub(crate) fn held(index: usize, title: &str, shas: &[&str], accepted: bool) -> Subtask {
        let mut held = step(index, title, SubtaskState::Planned);
        holds(&mut held, shas, accepted);
        held
    }

    pub(crate) fn pushed_one() -> Vec<Subtask> {
        vec![Subtask { pushed: vec!["1111111aaaa".to_string()], ..step(0, "Say what a gateway is", SubtaskState::Pushed) }]
    }

    pub(crate) use crate::tasks::ordered;

    pub(crate) fn stripe() -> Subtasks {
        ordered(Subtasks { pushed: pushed_one(), items: vec![
            held(1, "Charge through a PaymentGateway", &["2222222bbbb"], false),
            step(2, "Add Stripe as the gateway", SubtaskState::InProgress),
            step(3, "Remove the old payment client", SubtaskState::Planned),
        ], ..Subtasks::default() })
    }

    pub(crate) fn stepped(steps: Subtasks) -> Item {
        let mut item = crate::status::tests::task(Some("working"), Some("working"), 2);
        item.name = "stripe".to_string();
        item.title = Some("Switch the payment provider to Stripe".to_string());
        item.place = "billing".to_string();
        crate::status::tests::in_phase(&mut item, Phase::Working);
        item.subtasks = ordered(steps);
        item
    }

    fn two_repos(app: &mut crate::board::App) {
        let checkout = |name: &str| crate::status::Checkout { name: name.to_string(), changed: 0, free_slots: 0, busy_slots: 1 };
        app.checkouts = vec![checkout("billing"), checkout("web")];
    }

    fn cell_fg(rows: &[String], buffer: &ratatui::buffer::Buffer, text: &str) -> Option<Color> {
        let (x, y) = find(rows, text)[0];
        Some(buffer[(x as u16, y as u16)].fg)
    }

    #[test]
    fn a_task_with_steps_lists_them_under_its_row_in_their_colours_and_stays_under_working() {
        let mut app = test_app(vec![stepped(stripe())]);
        two_repos(&mut app);
        app.work_selected = 9;
        let (rows, buffer) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        let at = find(&rows, "◐ Switch the payment provider")[0].1;
        let block: Vec<String> = rows[at..at + 7].iter().map(|row| untied(row).to_string()).collect();
        assert!(block[0].ends_with("billing · 1 subtask to accept"), "the commits count gives way to what waits for you: {screen}");
        assert_eq!(block[1], "↑ 1 pushed", "{screen}");
        assert!(block[2].starts_with("● 2 Charge through a PaymentGateway ") && block[2].ends_with(" ready"), "{screen}");
        assert_eq!(block[3], "2222222 subject of 2222222bbbb", "its first commit under it, dimmed: {screen}");
        assert!(block[4].starts_with("◐ 3 Add Stripe as the gateway ") && block[4].ends_with(" in progress"), "{screen}");
        assert_eq!(block[5], "○ 4 Remove the old payment client", "a planned step has nothing on the right: {screen}");
        assert_eq!(block[6], "accept “Charge through a PaymentGateway” · r review", "named by its title: {screen}");
        let column = |row: usize, mark: char| rows[row].chars().position(|character| character == mark).unwrap_or_default();
        assert!(column(at + 1, '↑') == column(at, '◐') + 3 && column(at + 2, '●') == column(at + 1, '↑'), "the steps sit indented under the row: {screen}");
        assert_eq!(column(at + 1, '│'), column(at, '◐'), "on the rule under the status glyph: {screen}");
        assert!(find(&rows, "WORKING")[0].1 < at && !screen.contains("NEEDS YOU"), "a step to accept leaves the task under Working: {screen}");
        assert_eq!(cell_fg(&rows, &buffer, "1 subtask to accept"), Some(YELLOW));
        assert_eq!(cell_fg(&rows, &buffer, "↑ 1 pushed"), Some(MUTED));
        assert_eq!(cell_fg(&rows, &buffer, "● 2"), Some(YELLOW));
        assert_eq!(cell_fg(&rows, &buffer, "subject of 2222222bbbb"), Some(MUTED));
        assert!(!screen.contains("rules"), "a check that passed says nothing: {screen}");
        assert_eq!(cell_fg(&rows, &buffer, "◐ 3"), Some(BLUE));
        assert_eq!(cell_fg(&rows, &buffer, "○ 4"), Some(MUTED));
        assert_eq!(cell_fg(&rows, &buffer, "Remove the old"), Some(MUTED), "a planned step is muted whole");
        assert_eq!(cell_fg(&rows, &buffer, "Add Stripe"), Some(TEXT));
    }

    #[test]
    fn an_accepted_step_is_green_and_the_next_one_waiting_is_the_one_to_accept() {
        let mut steps = stripe();
        holds(&mut steps.items[0], &["2222222bbbb"], true);
        holds(&mut steps.items[1], &["3333333cccc"], false);
        steps.items[2].state = SubtaskState::InProgress;
        let mut item = stepped(steps);
        item.git.as_mut().unwrap().approved = false;
        let mut app = test_app(vec![item]);
        app.work_selected = 9;
        let (rows, buffer) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        let accepted = find(&rows, "✓ 2 Charge through a PaymentGateway")[0].1;
        assert!(rows[accepted].trim_end().ends_with("accepted"), "{screen}");
        assert_eq!(cell_fg(&rows, &buffer, "✓ 2"), Some(GREEN));
        let waiting = find(&rows, "● 3 Add Stripe as the gateway")[0].1;
        assert!(rows[waiting].trim_end().ends_with("ready"), "no rules approval and nothing checked under Working says only its state: {screen}");
        assert!(screen.contains("accept “Add Stripe as the gateway” · r review") && screen.contains("1 subtask to accept"), "named by its title, while a later subtask is still being built: {screen}");
        let mut all = stripe();
        all.items.truncate(1);
        holds(&mut all.items[0], &["2222222bbbb"], true);
        let mut app = test_app(vec![stepped(all)]);
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        assert!(!screen.contains("to accept") && !screen.contains("accept 2") && screen.contains("2 commits"), "nothing to accept, the row counts its commits as it does without steps: {screen}");
    }

    #[test]
    fn a_ready_task_with_a_step_to_accept_waits_under_needs_you_only_while_accepting_is_required() {
        let mut steps = stripe();
        holds(&mut steps.items[1], &["3333333cccc"], false);
        holds(&mut steps.items[2], &["4444444dddd"], false);
        let mut item = stepped(steps);
        crate::status::tests::in_phase(&mut item, Phase::Ready { head: None });
        let mut app = test_app(vec![item.clone()]);
        app.work_selected = 9;
        let (rows, buffer) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        let at = find(&rows, "Switch the payment provider to Stripe")[0].1;
        assert!(screen.contains("READY TO PUSH") && !screen.contains("NEEDS YOU") && !screen.contains("accept") && rows[at].trim_end().ends_with("2 commits"), "every subtask ready and no task.require_accept: the push takes them all, so nothing asks to accept: {screen}");
        assert_eq!((cell_fg(&rows, &buffer, "● 3"), cell_fg(&rows, &buffer, "● 4")), (Some(TEAL), Some(TEAL)), "a ready subtask nothing waits on is never drawn in the user's yellow: {screen}");
        let mut planned = stepped(stripe());
        crate::status::tests::in_phase(&mut planned, Phase::Ready { head: None });
        let mut app = test_app(vec![planned]);
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 120, 30);
        assert!(!rows.join("\n").contains("accept"), "a task reported ready is pushed whole, a subtask it never marked done with it: {}", rows.join("\n"));
        item.to_accept = Some(crate::status::tests::waiting_to_accept(2, 1));
        let mut app = test_app(vec![item]);
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        let at = find(&rows, "Switch the payment provider to Stripe")[0].1;
        assert!(find(&rows, "NEEDS YOU")[0].1 < at && !screen.contains("READY TO PUSH"), "{screen}");
        assert!(rows[at].trim_end().ends_with(" 1 subtask to accept") && screen.contains("accept “Step 2” · r review"), "{screen}");
        let (rows, buffer) = render(&mut app, 120, 30);
        assert_eq!(cell_fg(&rows, &buffer, "● 3"), Some(YELLOW), "with task.require_accept a ready subtask waits on the user");
    }

    #[test]
    fn a_ready_subtasks_card_draws_its_state_by_the_same_rule_as_its_row() {
        let mut steps = stripe();
        holds(&mut steps.items[1], &["3333333cccc"], false);
        holds(&mut steps.items[2], &["4444444dddd"], false);
        let mut item = stepped(steps);
        crate::status::tests::in_phase(&mut item, Phase::Ready { head: None });
        let state_color = |item: &Item| super::super::subtasks::subtask_card(item, &item.subtasks.items[1], &Default::default(), 80)[0].spans[0].style.fg;
        assert_eq!(state_color(&item), Some(TEAL), "the push takes it as committed, so its card does not ask in the user's yellow");
        item.to_accept = Some(crate::status::tests::waiting_to_accept(2, 1));
        assert_eq!(state_color(&item), Some(YELLOW));
    }

    #[test]
    fn a_commit_subject_that_says_what_its_subtask_title_says_shows_once() {
        let mut steps = stripe();
        steps.items[0].commits[0].subject = "Charge every order through the PaymentGateway".to_string();
        holds(&mut steps.items[1], &["3333333cccc"], false);
        let mut app = test_app(vec![stepped(steps)]);
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        assert!(!screen.contains("2222222") && screen.contains("3333333 subject of 3333333cccc"), "the same words twice show once, other words stay: {screen}");
        let item = app.tasks[0].clone();
        assert_eq!(cursor_line(&item, 2), 1 + 1 + 2, "the cursor counts the line that is not there");
    }

    #[test]
    fn a_task_without_steps_shows_its_row_as_before() {
        let plain = crate::status::tests::task(Some("working"), Some("working"), 2);
        let mut app = test_app(vec![plain.clone()]);
        app.work_selected = 9;
        let (before, _) = render(&mut app, 120, 30);
        let mut with_empty = plain;
        with_empty.subtasks = Subtasks::default();
        let mut app = test_app(vec![with_empty]);
        app.work_selected = 9;
        let (after, _) = render(&mut app, 120, 30);
        assert_eq!(before, after);
        let screen = after.join("\n");
        let at = find(&after, "◐ billing")[0].1;
        assert!(after[at].contains("2 commits") && !screen.contains("pushed") && !screen.contains("accept") && !after[at + 1].contains('○'), "{screen}");
    }

    const LONG: &str = "Round VAT once per invoice and rate instead of on every line";

    fn long_steps() -> Subtasks {
        Subtasks { items: vec![
            held(0, LONG, &["2222222bbbb"], false),
            step(1, LONG, SubtaskState::InProgress),
            step(2, LONG, SubtaskState::Planned),
        ], ..Subtasks::default() }
    }

    fn step_rows(rows: &[String]) -> Vec<String> {
        rows.iter().map(|row| untied(row)).filter(|row| ['●', '◐', '○', '✓'].iter().any(|mark| row.starts_with(&format!("{mark} ")) && row.chars().nth(2).is_some_and(|digit| digit.is_ascii_digit()))).map(str::to_string).collect()
    }

    #[test]
    fn a_long_step_title_gives_way_so_its_state_always_shows() {
        let mut item = stepped(long_steps());
        item.path = Some(std::path::PathBuf::from("/work/wt1.billing"));
        let mut app = test_app(vec![item]);
        app.subtask_io.count = std::rc::Rc::new(|_, step| (!step.commits.is_empty()).then_some((1, 2)));
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 100, 30);
        let lines = step_rows(&rows);
        assert_eq!(lines, ["● 1 Round VAT once per invoice and…     1/2 read", "◐ 2 Round VAT once per invoice and…  in progress", "○ 3 Round VAT once per invoice and rate instead…"], "{}", rows.join("\n"));
        let (rows, _) = render(&mut app, 60, 30);
        assert_eq!(step_rows(&rows), ["● 1 Round VAT once per invoice and rate…    1/2 read", "◐ 2 Round VAT once per invoice and…      in progress", "○ 3 Round VAT once per invoice and rate instead of…"], "{}", rows.join("\n"));
        for width in [100u16, 80, 60, 45] {
            let (rows, _) = render(&mut app, width, 30);
            let screen = rows.join("\n");
            let lines = step_rows(&rows);
            assert_eq!(lines.len(), 3, "{width}: {screen}");
            assert!(lines[0].ends_with(" 1/2 read"), "{width}: the read count stands: {screen}");
            assert!(lines[1].ends_with(" in progress"), "{width}: {screen}");
            for line in &lines {
                let title = line.chars().skip(4).collect::<String>().split("  ").next().unwrap_or_default().to_string();
                assert!(title == LONG || title.ends_with('…') && LONG.starts_with(title.trim_end_matches('…')), "{width}: a title is whole or cut with …: {screen}");
            }
            assert!(lines[0].contains('…'), "{width}: {screen}");
            assert!(lines.iter().all(|line| text_width(line) <= usize::from(width)), "{width}: {screen}");
        }
    }

    #[test]
    fn a_task_the_lead_pushes_shows_no_read_count_no_accept_and_no_yellow_under_its_row() {
        let mut item = stepped(stripe());
        item.path = Some(std::path::PathBuf::from("/work/wt1.billing"));
        let shown = |item: &Item| {
            let mut app = test_app(vec![item.clone()]);
            app.subtask_io.count = std::rc::Rc::new(|_, step| (!step.commits.is_empty()).then_some((0, 9)));
            app.work_selected = 9;
            let (rows, buffer) = render(&mut app, 120, 30);
            let ready = cell_fg(&rows, &buffer, "● 2");
            (rows.join("\n"), ready)
        };
        let (screen, ready) = shown(&item);
        assert!(screen.contains("0/9 read") && screen.contains("1 subtask to accept") && screen.contains("accept “Charge through a PaymentGateway”"), "the user pushes it, so reading and accepting are his: {screen}");
        assert_eq!(ready, Some(YELLOW), "{screen}");
        for permit in [crate::permit::Permit::Repo, crate::permit::Permit::Task] {
            item.permit = Some(permit);
            let (screen, ready) = shown(&item);
            for users in ["/9 read", "to accept", "accept “", "review"] {
                assert!(!screen.contains(users), "{permit:?}: the lead pushes it, so {users} is not the user's: {screen}");
            }
            assert_eq!(ready, Some(TEAL), "{permit:?}: a ready subtask the lead pushes is not in the user's yellow: {screen}");
            assert!(screen.contains("ready"), "the subtask still says where it stands: {screen}");
        }
    }

    #[test]
    fn the_title_is_cut_before_the_state_word_and_a_ready_step_never_names_the_rules_check() {
        let fit = |room| fitted("Charge through a PaymentGateway", "committed", room);
        assert_eq!(fit(70), ("Charge through a PaymentGateway".to_string(), "committed".to_string()), "room for both, nothing cut");
        assert_eq!(fit(30), ("Charge through a…".to_string(), "committed".to_string()), "the title is cut, the state word stays");
        assert_eq!(fit(13), ("C…".to_string(), "committed".to_string()), "a word too long for the room is cut inside it");
        assert_eq!(fit(11), ("Charge…".to_string(), String::new()), "only a row too narrow for the state word drops it");
        assert_eq!(fitted("Charge through a PaymentGateway", "", 20), ("Charge through a…".to_string(), String::new()), "a planned step has no label");
        assert_eq!(whole_words("Charge through a PaymentGateway", 4), None);
        assert_eq!(whole_words("Charge through a PaymentGateway", 9), Some("Charge…".to_string()));
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.subtasks = stripe();
        item.subtasks.items[0].state = SubtaskState::Ready;
        for rules in [Some(crate::rules_check::Shown::Checking), Some(crate::rules_check::Shown::Broken(1, Vec::new()))] {
            item.rules = rules;
            item.git.as_mut().unwrap().approved_by = Some(crate::tasks::ApprovedBy::Lead);
            let line: String = step_line(&item, &item.subtasks.items[0], 120, false, None).spans.iter().map(|span| span.content.to_string()).collect();
            assert!(!line.contains("rules") && !line.contains("checking"), "the rules check is the lead's and stays off the step: {line}");
        }
    }

    #[test]
    fn a_task_held_by_its_reviews_findings_shows_neither_them_nor_a_subtask_to_accept_under_its_row() {
        let mut steps = stripe();
        holds(&mut steps.items[1], &["3333333cccc"], false);
        let mut item = stepped(steps);
        crate::status::tests::in_phase(&mut item, Phase::Ready { head: Some("abc".to_string()) });
        let mut verdict = crate::status::tests::in_review(false, 4, false, false);
        verdict.verdict.as_mut().unwrap().first = Some("src/tasks/landed.rs:313 — later_runs returns the runs after the push in the wrong order, so the newest run is read as the oldest and a green CI shows red".to_string());
        item.verdict = Some(verdict);
        let mut app = test_app(vec![item]);
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 80, 30);
        let screen = rows.join("\n");
        assert!(!screen.contains("landed.rs") && !screen.contains("review asks") && !screen.contains("more)"), "the findings are the lead's: {screen}");
        assert!(!screen.contains("accept “"), "the verdict holds it, not a subtask to accept: {screen}");
    }

    #[test]
    fn a_long_line_for_the_user_under_a_row_is_cut_to_one_line() {
        let mut item = stepped(stripe());
        crate::status::tests::in_phase(&mut item, Phase::NeedsYou(crate::phase::Why::Report));
        item.report.as_mut().unwrap().report.as_mut().unwrap().next = "read the long explanation of why the deploy window was moved, then decide whether the stage should wait for tomorrow morning or go tonight".to_string();
        let mut app = test_app(vec![item]);
        let (rows, _) = render(&mut app, 60, 30);
        let at = rows.iter().position(|row| row.contains("read the long")).unwrap_or_else(|| panic!("{}", rows.join("\n")));
        assert!(rows[at].trim_end().ends_with('…') && !rows[at + 1].contains("tomorrow"), "{}", rows.join("\n"));
    }

    #[test]
    fn a_task_with_many_ready_unchecked_subtasks_says_nothing_of_the_check() {
        let steps = Subtasks { items: (0..16).map(|index| held(index, &format!("Subtask {index}"), &[&format!("{index:07}aaaa")], false)).collect(), ..Subtasks::default() };
        let mut item = stepped(steps);
        crate::status::tests::in_phase(&mut item, Phase::Ready { head: None });
        item.git.as_mut().unwrap().approved = false;
        assert_eq!(item.rules_shown(), None);
        let mut app = test_app(vec![item]);
        app.work_selected = 9;
        let (rows, _) = render(&mut app, 120, 40);
        let screen = rows.join("\n");
        assert!(!screen.contains("not checked"), "{screen}");
        assert!(step_rows(&rows).iter().all(|row| row.ends_with("ready")), "{screen}");
    }

    #[test]
    fn the_status_line_counts_the_commits_waiting_for_your_accept() {
        let mut second = stripe();
        holds(&mut second.items[1], &["3333333cccc"], false);
        let mut other = stepped(second);
        other.name = "other".to_string();
        let mut app = test_app(vec![stepped(stripe()), other, crate::status::tests::task(Some("idle"), None, 3)]);
        let (rows, buffer) = render(&mut app, 200, 30);
        assert!(rows[1].contains("✓ 1 ready to push   ◆ 3 to accept   ? 0 questions"), "{}", rows[1]);
        assert_eq!(cell_fg(&rows, &buffer, "◆ 3 to accept"), Some(YELLOW));
        let (rows, buffer) = render(&mut app, 60, 30);
        assert!(rows[1].contains("◐ 2   ✓ 1   ◆ 3 ") && !rows[1].contains("to accept"), "{}", rows[1]);
        assert_eq!(cell_fg(&rows, &buffer, "◆ 3"), Some(YELLOW));
        let mut app = test_app(vec![crate::status::tests::task(Some("idle"), None, 3)]);
        let (wide, _) = render(&mut app, 200, 30);
        let (narrow, _) = render(&mut app, 60, 30);
        assert!(!wide[1].contains('◆') && !narrow[1].contains('◆'), "nothing to accept, no count: {}\n{}", wide[1], narrow[1]);
    }
}

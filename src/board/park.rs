use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::keys::{self, Act};
use crate::notice::{Notice, Tone};
use crate::peers;
use crate::status::{Group, Item};
use crate::tasks;
use super::widgets::{FAINT, MAUVE, MUTED, PEACH, RED, SURFACE, TEXT, bold, modal, plural, style, text_width};
use super::clock::{now, offset};
use super::{App, Column, Hit, Mode};
use ratatui::style::Style;

const CHOICES: [&str; 4] = ["Tomorrow", "Monday", "A date…", "I bring it back"];
const DATE_HINT: &str = "fri · 24 nov · 2026-12-01";
const KEY_GAP: usize = 3;
const AFTER_KEY: usize = 2;
const MIN_WIDTH: usize = 39;

pub(super) fn back(parked: tasks::Parked) -> String {
    parked.back(now(), &offset)
}

fn monday(now: u64, offset: &dyn Fn(i64) -> i64) -> crate::sh::Result<u64> {
    tasks::park_until("mon", now, offset)?.ok_or_else(|| "Monday is no time".to_string())
}

// A date typed in the window: a day alone is its 09:00, and only a time to come counts.
pub(super) fn typed_date(text: &str, now: u64, offset: &dyn Fn(i64) -> i64) -> Option<u64> {
    (!text.trim().is_empty()).then(|| tasks::park_until(text, now, offset).ok().flatten()).flatten()
}

// Each choice with the time it means, when it means one.
pub(super) fn park_times(now: u64, offset: &dyn Fn(i64) -> i64) -> [Option<String>; 4] {
    let brief = |at: crate::sh::Result<u64>| at.ok().map(|at| crate::when::brief(at, now, offset, false));
    [brief(tasks::park_morning_in(1, now, offset)), brief(monday(now, offset)), None, None]
}

fn window_width(name: &str) -> usize {
    (text_width(&park_title(name)) + 14).max(MIN_WIDTH)
}

fn park_title(name: &str) -> String {
    format!("Park {name} until")
}

fn right_aligned(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
    let used: usize = left.iter().chain(&right).map(|span| text_width(&span.content)).sum();
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(width.saturating_sub(used).max(1))));
    spans.extend(right);
    spans
}

pub(super) fn draw_park(frame: &mut Frame, name: &str, index: usize, date: Option<&str>) -> Vec<(Rect, Hit)> {
    let width = window_width(name);
    let inner = width - 4;
    let time_edge = inner - KEY_GAP - 1 - AFTER_KEY;
    let lines = match date {
        Some(typed) => {
            let shown = match typed_date(typed, now(), &offset) {
                Some(at) => Span::styled(crate::when::brief(at, now(), &offset, true), style(TEXT)),
                None if typed.trim().is_empty() => Span::raw(""),
                None => Span::styled("?", style(MUTED)),
            };
            vec![
                Line::from(right_aligned(vec![Span::styled("› ", style(MAUVE)), Span::styled(typed.to_string(), style(TEXT)), Span::styled("▏", style(MAUVE))], vec![shown], time_edge)),
                Line::from(Span::styled(DATE_HINT, style(MUTED))),
                Line::from(Span::styled("⏎ park · esc back", style(FAINT))),
            ]
        }
        None => {
            let times = park_times(now(), &offset);
            let mut lines: Vec<Line<'static>> = CHOICES.iter().zip(times).enumerate().map(|(position, (label, time))| {
                let active = position == index;
                let left = vec![Span::raw(if active { "▸ " } else { "  " }), Span::styled(label.to_string(), if active { bold(MAUVE) } else { style(TEXT) })];
                let right = vec![Span::styled(time.unwrap_or_default(), style(MUTED)), Span::raw(" ".repeat(KEY_GAP)), Span::styled((position + 1).to_string(), style(MUTED)), Span::raw(" ".repeat(AFTER_KEY))];
                let line = Line::from(right_aligned(left, right, inner));
                if active { line.style(Style::new().bg(SURFACE)) } else { line }
            }).collect();
            lines.push(Line::from(Span::styled("⏎ park · esc cancel", style(FAINT))));
            lines
        }
    };
    let area = modal(frame, park_title(name), lines, width as u16);
    if date.is_some() {
        return Vec::new();
    }
    (0..CHOICES.len() as u16).map(|choice| (Rect::new(area.x, area.y + 1 + choice, area.width, 1), Hit::Choice(choice as usize))).filter(|(rect, _)| rect.y + 1 < area.bottom()).collect()
}

// Parked tasks, and those waiting only for their branch to reach main, each fold into one line, as neither asks anything of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shelf {
    Parked,
    OnBranch,
}

impl Shelf {
    const ALL: [Shelf; 2] = [Shelf::Parked, Shelf::OnBranch];

    pub(super) fn group(self) -> Group {
        match self {
            Shelf::Parked => Group::Parked,
            Shelf::OnBranch => Group::OnBranch,
        }
    }

    pub(super) fn subject(self) -> &'static str {
        match self {
            Shelf::Parked => "park",
            Shelf::OnBranch => "on-branch",
        }
    }

    fn counted(self) -> &'static str {
        match self {
            Shelf::Parked => "parked",
            Shelf::OnBranch => "waiting for main",
        }
    }
}

pub(super) fn waiting_counts(shelved: &[&Item], questions: usize) -> Vec<String> {
    let red = shelved.iter().filter(|item| item.ci.as_ref().is_some_and(|ci| !ci.running())).count();
    let mut counts = Vec::new();
    if questions > 0 {
        counts.push(plural(questions, "question"));
    }
    if red > 0 {
        counts.push(format!("{red} red CI"));
    }
    counts
}

pub(super) fn collapsed_text(shelf: Shelf, shelved: &[&Item], questions: usize) -> String {
    let mut parts = vec![format!("{} {}", shelved.len(), shelf.counted())];
    parts.extend(waiting_counts(shelved, questions));
    parts.push(format!("{} shows them", keys::map().label(Act::Options)));
    parts.join(" · ")
}

pub(super) fn collapsed_line(shelf: Shelf, shelved: &[&Item], questions: usize, selected: bool, focused: bool) -> Line<'static> {
    let waiting = !waiting_counts(shelved, questions).is_empty();
    let marker = if selected && focused { Span::styled("▌", bold(super::widgets::MAUVE)) } else { Span::raw(" ") };
    let line = Line::from(vec![marker, Span::styled("◌ ", style(MUTED)), Span::styled(collapsed_text(shelf, shelved, questions), style(if waiting { PEACH } else { MUTED }))]);
    if selected { line.style(Style::new().bg(SURFACE)) } else { line }
}

pub(super) fn open_header(shelf: Shelf, shelved: &[&Item], questions: usize) -> Line<'static> {
    let mut spans = vec![Span::styled(shelf.group().title(), bold(MUTED)), Span::styled(format!("  {}", shelved.len()), style(FAINT))];
    for count in waiting_counts(shelved, questions) {
        spans.push(Span::styled(format!(" · {count}"), style(if count.contains("CI") { RED } else { PEACH })));
    }
    spans.push(Span::styled(format!("  {} hides them", keys::map().label(Act::Back)), style(FAINT)));
    Line::from(spans)
}

impl App {
    // A task folded into its project's line stays there.
    pub(super) fn shelf_of(&self, item: &Item) -> Option<Shelf> {
        if self.folded(item).is_some() {
            return None;
        }
        Shelf::ALL.into_iter().find(|shelf| shelf.group() == item.group())
    }

    pub(super) fn shelf_open(&self, shelf: Shelf) -> bool {
        self.open_shelves.contains(&shelf)
    }

    fn first_on(&self, shelf: Shelf) -> Option<usize> {
        (0..self.tasks.len()).find(|index| self.shelf_of(&self.tasks[*index]) == Some(shelf) && self.filtered(Column::Work, *index))
    }

    pub(super) fn shelf_hidden(&self, index: usize) -> bool {
        self.tasks.get(index).and_then(|item| self.shelf_of(item)).is_some_and(|shelf| !self.shelf_open(shelf) && self.first_on(shelf) != Some(index))
    }

    // The collapsed line stands where its first task is, and keys on it act on the line, never on that task.
    pub(super) fn on_shelf_line(&self) -> Option<Shelf> {
        if self.column != Column::Work {
            return None;
        }
        let shelf = self.tasks.get(self.work_selected).and_then(|item| self.shelf_of(item))?;
        (!self.shelf_open(shelf) && self.first_on(shelf) == Some(self.work_selected)).then_some(shelf)
    }

    // The open shelf the selected task stands on, which esc folds back.
    pub(super) fn open_shelf_here(&self) -> Option<Shelf> {
        self.tasks.get(self.work_selected).and_then(|item| self.shelf_of(item)).filter(|shelf| self.shelf_open(*shelf))
    }

    pub(super) fn shelf_items(&self, shelf: Shelf) -> Vec<&Item> {
        self.tasks.iter().enumerate().filter(|(index, item)| self.shelf_of(item) == Some(shelf) && self.filtered(Column::Work, *index)).map(|(_, item)| item).collect()
    }

    pub(super) fn show_shelf(&mut self, shelf: Shelf, open: bool) {
        self.open_shelves.retain(|open| *open != shelf);
        if open {
            self.open_shelves.push(shelf);
        } else if let Some(first) = self.first_on(shelf).filter(|_| self.tasks.get(self.work_selected).and_then(|item| self.shelf_of(item)) == Some(shelf)) {
            self.work_selected = first;
        }
    }

    pub(super) fn settle_selection(&mut self) {
        if self.shelf_hidden(self.work_selected) && let Some(first) = self.tasks.get(self.work_selected).and_then(|item| self.shelf_of(item)).and_then(|shelf| self.first_on(shelf)) {
            self.work_selected = first;
        }
        if let Some(line) = self.project_line_of(self.work_selected) {
            self.work_selected = line;
        }
    }

    pub(super) fn press_park(&mut self, item: Item) {
        let address = peers::address(&item.name, &item.place);
        if item.parked.is_some() {
            self.about("park", &item.name);
            let result = crate::lead::state_dir().and_then(|state| tasks::unpark_address(&state, &address, now()));
            return self.parked_now(&address, None, result);
        }
        self.mode = Mode::Park { address, name: item.name, index: 0, date: None };
    }

    pub(super) fn choose_park(&mut self, address: String, name: String, index: usize, date: Option<String>, act: Option<Act>, key: KeyEvent) {
        if let Some(mut typed) = date {
            match key.code {
                KeyCode::Esc => self.mode = Mode::Park { address, name, index, date: None },
                KeyCode::Enter => match typed_date(&typed, now(), &offset) {
                    Some(at) => self.park(address, name, Ok(Some(at))),
                    None => self.mode = Mode::Park { address, name, index, date: Some(typed) },
                },
                KeyCode::Backspace => {
                    typed.pop();
                    self.mode = Mode::Park { address, name, index, date: Some(typed) };
                }
                KeyCode::Char(character) => {
                    typed.push(character);
                    self.mode = Mode::Park { address, name, index, date: Some(typed) };
                }
                _ => self.mode = Mode::Park { address, name, index, date: Some(typed) },
            }
            return;
        }
        match (key.code, act) {
            (KeyCode::Char(digit @ '1'..='4'), _) => self.pick_park(address, name, digit as usize - '1' as usize),
            (_, Some(Act::Move)) if matches!(key.code, KeyCode::Up | KeyCode::Char('k')) => self.mode = Mode::Park { address, name, index: index.saturating_sub(1), date: None },
            (_, Some(Act::Move)) => self.mode = Mode::Park { address, name, index: (index + 1).min(CHOICES.len() - 1), date: None },
            (_, Some(Act::Options)) => self.pick_park(address, name, index),
            (_, Some(Act::Back | Act::Close)) => {}
            _ => self.mode = Mode::Park { address, name, index, date: None },
        }
    }

    pub(super) fn pick_park(&mut self, address: String, name: String, index: usize) {
        match index {
            0 => self.park(address, name, tasks::park_morning_in(1, now(), &offset).map(Some)),
            1 => self.park(address, name, monday(now(), &offset).map(Some)),
            2 => self.mode = Mode::Park { address, name, index, date: Some(String::new()) },
            _ => self.park(address, name, Ok(None)),
        }
    }

    fn park(&mut self, address: String, name: String, until: crate::sh::Result<Option<u64>>) {
        self.about("park", &name);
        let result = until.and_then(|until| crate::lead::state_dir().and_then(|state| tasks::park_address(&state, &address, until, now(), &offset)).map(|text| (until, text)));
        match result {
            Ok((until, text)) => self.parked_now(&address, Some(tasks::Parked { until }), Ok(text)),
            Err(error) => self.show(Err(error)),
        }
    }

    // The row moves at once; the refresh that follows reads the same from the state.
    fn parked_now(&mut self, address: &str, parked: Option<tasks::Parked>, result: crate::sh::Result<String>) {
        if result.is_ok() {
            let next = self.tasks.iter().enumerate().skip(self.work_selected + 1).chain(self.tasks.iter().enumerate().take(self.work_selected).collect::<Vec<_>>().into_iter().rev())
                .find(|(_, item)| item.parked.is_none() && peers::address(&item.name, &item.place) != address).map(|(_, item)| (item.name.clone(), item.place.clone()));
            let mut items = self.tasks.clone();
            if let Some(item) = items.iter_mut().find(|item| peers::address(&item.name, &item.place) == address) {
                item.parked = parked;
            }
            self.set_tasks(items);
            let keep = if parked.is_some() { next } else { Some(address.split_once('@').map(|(name, place)| (name.to_string(), place.to_string())).unwrap_or_default()) };
            if let Some(index) = keep.and_then(|(name, place)| self.tasks.iter().position(|item| item.name == name && item.place == place)) {
                self.work_selected = index;
            }
            self.settle_selection();
            let _ = self.refresh.send(());
        }
        self.show(result);
    }
}

pub(super) fn not_on_the_line(shelf: Shelf) -> crate::sh::Result<String> {
    let (line, tasks) = match shelf {
        Shelf::Parked => ("the parked line", "the parked tasks"),
        Shelf::OnBranch => ("the waiting for main line", "the tasks waiting for main"),
    };
    Notice::new(Tone::NotNow, format!("That is {line}")).next(format!("{} shows {tasks} first.", keys::map().label(Act::Options))).ok()
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyCode;

    use super::*;
    use crate::board::test_support::*;
    use crate::status::Group;

    // Thursday 22 Oct 2026, 12:00 UTC.
    const NOON: u64 = 1_792_670_400;

    fn red_ci(item: &mut Item) {
        item.ci = Some(crate::ci::Watch {
            address: format!("{}@{}", item.name, item.place), repo: std::path::PathBuf::new(), slug: "acme/web".to_string(), sha: "abc".to_string(), started_at: 1, checked_at: None, close: true, runs: Vec::new(),
            state: crate::ci::State::Failed { at: 2, what: "CI · test".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        });
    }

    fn board_with_two_parked() -> crate::board::App {
        crate::board::clock::pin(NOON, 0);
        let mut asking = served("refund-mails");
        asking.question = crate::messages::fold(&QUESTION.replace("billing@web", "refund-mails@web")).into_iter().next();
        asking.parked = Some(tasks::Parked { until: None });
        let mut red = served("nightly-import");
        red_ci(&mut red);
        red.parked = Some(tasks::Parked { until: Some(now() + 3600) });
        let mut app = test_app(Vec::new());
        app.questions = asking.question.clone().into_iter().collect();
        app.set_tasks(vec![red, served("search-filters"), asking]);
        app
    }

    #[test]
    fn parked_tasks_leave_their_groups_for_one_line_that_counts_what_waits() {
        let mut app = board_with_two_parked();
        assert_eq!(app.tasks.iter().map(|item| (item.name.as_str(), item.group())).collect::<Vec<_>>(), [("search-filters", Group::ReadyToPush), ("nightly-import", Group::Parked), ("refund-mails", Group::Parked)], "a question or red CI keeps a parked task parked, last");
        let (rows, _) = render(&mut app, 110, 30);
        let screen = rows.join("\n");
        let line = find(&rows, "2 parked")[0];
        assert_eq!(rows[line.1].trim_end(), "  ▌◌ 2 parked · 1 question · 1 red CI · ⏎ shows them".replace('▌', " "), "{screen}");
        assert!(find(&rows, "READY TO PUSH")[0].1 < line.1 && !screen.contains("NEEDS YOU") && !screen.contains("nightly-import") && !screen.contains("refund-mails"), "{screen}");
        press(&mut app, key(KeyCode::Down));
        assert!((app.on_shelf_line() == Some(Shelf::Parked)), "the line is the last row");
        press(&mut app, key(KeyCode::Down));
        assert!((app.on_shelf_line() == Some(Shelf::Parked)), "nothing hides below it");
        let (rows, _) = render(&mut app, 110, 30);
        assert_eq!(rows[find(&rows, "2 parked")[0].1].trim_end(), "  ▌◌ 2 parked · 1 question · 1 red CI · ⏎ shows them", "selected, it is a row like any other");
        for task_key in ['g', 'Z'] {
            press(&mut app, key(KeyCode::Char(task_key)));
            let (rows, _) = render(&mut app, 110, 30);
            assert!(rows.join("\n").contains("That is the parked line") && !app.shelf_open(Shelf::Parked), "{task_key} on the line never reaches a hidden task, and Z only parks or brings back");
            app.mode = Mode::Normal;
        }
        assert_eq!(tasks::park_of(&crate::lead::state_dir().unwrap(), "nightly-import@web", now()), None, "Z on the line brought no task back");
        press(&mut app, key(KeyCode::Enter));
        assert!(app.shelf_open(Shelf::Parked) && matches!(app.mode, Mode::Normal) && app.selected_task().is_some_and(|item| item.name == "nightly-import"), "⏎ on the line shows them");
        let (rows, _) = render(&mut app, 110, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("PARKED  2 · 1 question · 1 red CI  esc hides them"), "{screen}");
        let left = |text: &str| find(&rows, text).into_iter().find(|(x, _)| *x < 55).unwrap().1;
        let row = &rows[left("nightly-import")];
        assert!(row.contains(&format!("back {}", crate::when::shown(NOON + 3600, NOON, &offset))) && row.contains("back 13:00 today") && rows[left("refund-mails")].contains("back when you unpark it"), "{screen}");
        assert!(!screen.contains("answer a question"), "outside Needs you it asks nothing of you: {screen}");
        press(&mut app, key(KeyCode::Down));
        press(&mut app, key(KeyCode::Esc));
        assert!(!app.shelf_open(Shelf::Parked) && (app.on_shelf_line() == Some(Shelf::Parked)), "esc folds them back into the line, with the selection on it");
        let (rows, _) = render(&mut app, 110, 30);
        let (x, y) = find(&rows, "2 parked")[0];
        app.work_selected = 0;
        click(&mut app, x as u16, y as u16);
        assert!(!app.shelf_open(Shelf::Parked) && (app.on_shelf_line() == Some(Shelf::Parked)), "a click selects the line");
        click(&mut app, x as u16, y as u16);
        assert!(app.shelf_open(Shelf::Parked) && matches!(app.mode, Mode::Normal), "a click on the selected line shows them, as ⏎ does");
    }

    #[test]
    fn tasks_waiting_for_main_fold_into_one_line_as_parked_ones_do() {
        crate::board::clock::pin(NOON, 0);
        let mut waiting: Vec<Item> = ["native-menu", "invoice-export"].into_iter().map(|name| {
            let mut item = served(name);
            crate::status::tests::in_phase(&mut item, crate::phase::Phase::OnBranch { sha: "abc".to_string(), branch: "release/3.5".to_string() });
            item
        }).collect();
        let mut app = test_app(Vec::new());
        waiting.insert(0, served("search-filters"));
        app.set_tasks(waiting);
        let (rows, _) = render(&mut app, 110, 30);
        let screen = rows.join("\n");
        assert_eq!(rows[find(&rows, "2 waiting for main")[0].1].trim_end(), "   ◌ 2 waiting for main · ⏎ shows them", "{screen}");
        assert!(!screen.contains("native-menu") && !screen.contains("invoice-export") && !screen.contains("WAITING FOR WORK") && !screen.contains("ON BRANCH"), "out of sight: {screen}");
        press(&mut app, key(KeyCode::Down));
        assert_eq!(app.on_shelf_line(), Some(Shelf::OnBranch));
        press(&mut app, key(KeyCode::Char('g')));
        let (rows, _) = render(&mut app, 110, 30);
        assert!(rows.join("\n").contains("That is the waiting for main line"), "a task key on the line reaches no hidden task");
        app.mode = Mode::Normal;
        press(&mut app, key(KeyCode::Enter));
        assert!(app.shelf_open(Shelf::OnBranch) && !app.shelf_open(Shelf::Parked) && app.selected_task().is_some_and(|item| item.name == "native-menu"), "⏎ shows them");
        let (rows, _) = render(&mut app, 110, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("ON BRANCH, WAITING FOR MAIN  2  esc hides them") && screen.contains("invoice-export"), "{screen}");
        press(&mut app, key(KeyCode::Down));
        press(&mut app, key(KeyCode::Esc));
        assert!(!app.shelf_open(Shelf::OnBranch) && app.on_shelf_line() == Some(Shelf::OnBranch), "esc folds them back, the selection on the line");
    }

    #[test]
    fn space_or_right_on_the_parked_line_never_steps_into_a_hidden_tasks_subtasks() {
        let mut app = board_with_two_parked();
        let mut tasks = app.tasks.clone();
        for item in tasks.iter_mut().filter(|item| item.parked.is_some()) {
            item.subtasks = crate::board::steps::tests::stripe();
        }
        app.set_tasks(tasks);
        press(&mut app, key(KeyCode::Down));
        assert!((app.on_shelf_line() == Some(Shelf::Parked)));
        let (rows, _) = render(&mut app, 110, 30);
        assert!(!rows.join("\n").contains("space subtasks"), "{}", rows.join("\n"));
        press(&mut app, key(KeyCode::Char(' ')));
        assert!(app.subtask_row.is_none() && !matches!(app.mode, Mode::Subtasks), "space steps into nothing on the parked line");
        press(&mut app, key(KeyCode::Right));
        let (rows, _) = render(&mut app, 110, 30);
        assert!(app.subtask_row.is_none() && !matches!(app.mode, Mode::Subtasks) && rows.join("\n").contains("That is the parked line"), "{}", rows.join("\n"));
    }

    fn window(rows: &[String], name: &str, height: usize) -> Vec<String> {
        let (left, top) = find(rows, &format!("╭ Park {name} until"))[0];
        rows[top..top + height].iter().map(|row| row.chars().skip(left).take(39).collect()).collect()
    }

    #[test]
    fn the_park_window_offers_tomorrow_first_with_the_time_each_choice_means_and_parks_with_enter() {
        crate::board::clock::pin(NOON, 0);
        let mut app = test_app(vec![served("search-filters"), served("parkwin-next")]);
        press(&mut app, key(KeyCode::Char('Z')));
        assert!(matches!(&app.mode, Mode::Park { address, index: 0, date: None, .. } if address == "search-filters@web"));
        let (rows, _) = render(&mut app, 110, 30);
        let [tomorrow, monday, ..] = park_times(now(), &offset);
        let row = |marker: &str, label: &str, time: &str, key: char| format!("│ {marker}{label}{}{time}   {key}   │", " ".repeat(29 - 2 - label.chars().count() - time.chars().count()));
        assert_eq!(window(&rows, "search-filters", 7), [
            "╭ Park search-filters until ──────────╮".to_string(),
            row("▸ ", "Tomorrow", tomorrow.as_deref().unwrap(), '1'),
            row("  ", "Monday", monday.as_deref().unwrap(), '2'),
            row("  ", "A date…", "", '3'),
            row("  ", "I bring it back", "", '4'),
            "│ ⏎ park · esc cancel                 │".to_string(),
            "╰─────────────────────────────────────╯".to_string(),
        ], "{}", rows.join("\n"));
        assert_eq!((tomorrow.as_deref(), monday.as_deref()), (Some("fri 09:00"), Some("mon 09:00")), "the weekday of tomorrow at 09:00, and Monday's");
        press(&mut app, key(KeyCode::Enter));
        let state = crate::lead::state_dir().unwrap();
        assert_eq!(tasks::park_of(&state, "search-filters@web", now()), tasks::park_morning_in(1, now(), &offset).ok().map(|until| tasks::Parked { until: Some(until) }), "Z then ⏎ parks it until tomorrow at 09:00");
        assert_eq!(app.selected_task().map(|item| item.name).as_deref(), Some("parkwin-next"), "the selection stays on the work in front of you");
        assert!(app.tasks.iter().any(|item| item.name == "search-filters" && item.group() == Group::Parked));
        app.mode = Mode::Normal;
        app.show_shelf(Shelf::Parked, true);
        app.work_selected = app.tasks.iter().position(|item| item.name == "search-filters").unwrap();
        press(&mut app, key(KeyCode::Char('Z')));
        assert_eq!(tasks::park_of(&state, "search-filters@web", now()), None, "Z on a parked task brings it back now");
        assert!(app.tasks.iter().any(|item| item.name == "search-filters" && item.group() == Group::ReadyToPush));
    }

    #[test]
    fn a_date_turns_the_window_into_a_field_that_reads_the_date_as_you_type() {
        crate::board::clock::pin(NOON, 0);
        let mut app = test_app(vec![served("parkwin-date")]);
        press(&mut app, key(KeyCode::Char('Z')));
        press(&mut app, key(KeyCode::Char('3')));
        assert!(matches!(&app.mode, Mode::Park { date: Some(typed), .. } if typed.is_empty()));
        for character in "thu".chars() {
            press(&mut app, key(KeyCode::Char(character)));
        }
        let (rows, _) = render(&mut app, 110, 30);
        let thursday = crate::when::brief(typed_date("thu", now(), &offset).unwrap(), now(), &offset, true);
        assert_eq!(window(&rows, "parkwin-date", 5), [
            "╭ Park parkwin-date until ────────────╮".to_string(),
            format!("│ › thu▏{}{thursday}       │", " ".repeat(29 - 6 - thursday.chars().count())),
            "│ fri · 24 nov · 2026-12-01           │".to_string(),
            "│ ⏎ park · esc back                   │".to_string(),
            "╰─────────────────────────────────────╯".to_string(),
        ], "{}", rows.join("\n"));
        assert_eq!(thursday, "thu 29 oct 09:00", "on a Thursday afternoon thu is next week's");
        for _ in 0..3 {
            press(&mut app, key(KeyCode::Backspace));
        }
        for character in "soon".chars() {
            press(&mut app, key(KeyCode::Char(character)));
        }
        let (rows, _) = render(&mut app, 110, 30);
        assert_eq!(window(&rows, "parkwin-date", 2)[1], format!("│ › soon▏{}?       │", " ".repeat(29 - 7 - 1)), "a date it cannot read is a dim ?");
        press(&mut app, key(KeyCode::Enter));
        assert!(matches!(&app.mode, Mode::Park { date: Some(typed), .. } if typed == "soon"), "⏎ on a date it cannot read parks nothing");
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(&app.mode, Mode::Park { index: 2, date: None, .. }), "esc goes back to the four choices");
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn monday_a_date_or_until_brought_back() {
        crate::board::clock::pin(NOON, 0);
        let state = crate::lead::state_dir().unwrap();
        let park = |choice: char, typed: Option<&str>| {
            let mut app = test_app(vec![served("parkwin-pick")]);
            press(&mut app, key(KeyCode::Char('Z')));
            press(&mut app, key(KeyCode::Char(choice)));
            if let Some(typed) = typed {
                for character in typed.chars() {
                    press(&mut app, key(KeyCode::Char(character)));
                }
                press(&mut app, key(KeyCode::Enter));
            }
            let parked = tasks::park_of(&state, "parkwin-pick@web", now());
            tasks::unpark_address(&state, "parkwin-pick@web", now()).ok();
            parked
        };
        assert_eq!(park('2', None), Some(tasks::Parked { until: tasks::park_until("mon 09:00", now(), &offset).unwrap() }), "Monday at 09:00, as a later start reads mon");
        assert_eq!(park('3', Some("2027-01-04")), Some(tasks::Parked { until: tasks::park_until("2027-01-04 09:00", now(), &offset).unwrap() }), "the date the way a later start takes it, at 09:00");
        assert_eq!(park('4', None), Some(tasks::Parked { until: None }));
        assert_eq!(typed_date("unparked", now(), &offset), None, "the field takes a date, not the way to park until brought back");
    }

    #[test]
    fn a_parked_task_comes_back_by_itself_when_its_time_comes() {
        crate::board::clock::pin(NOON, 0);
        let state = crate::lead::state_dir().unwrap();
        tasks::park_address(&state, "parkwin-time@web", Some(now() + 60), now(), &offset).unwrap();
        assert!(tasks::park_of(&state, "parkwin-time@web", now()).is_some());
        assert_eq!(tasks::park_of(&state, "parkwin-time@web", now() + 60), None, "the board's next refresh reads it back in its group");
        let mut item = served("parkwin-time");
        item.parked = tasks::park_of(&state, "parkwin-time@web", now() + 60);
        assert_eq!(item.group(), Group::ReadyToPush);
        tasks::unpark_address(&state, "parkwin-time@web", now()).ok();
    }

    #[test]
    fn tomorrow_and_monday_are_the_users_local_days_across_midnight_month_and_year() {
        let morning = |day: i64, offset: i64| (day * 86_400 + 9 * 3600 - offset) as u64;
        let new_years_eve = crate::recover::days_from_civil(2026, 12, 31) as u64 * 86_400 + 23 * 3600 + 59 * 60 + 30;
        let times = park_times(new_years_eve, &|_| 0);
        assert_eq!((times[0].as_deref(), times[1].as_deref()), (Some("fri 09:00"), Some("mon 09:00")), "23:59:30 on Thursday 31 Dec");
        assert_eq!(tasks::park_morning_in(1, new_years_eve, &|_| 0).unwrap(), morning(crate::recover::days_from_civil(2027, 1, 1), 0), "tomorrow is 1 Jan 2027");
        assert_eq!(monday(new_years_eve, &|_| 0).unwrap(), morning(crate::recover::days_from_civil(2027, 1, 4), 0));
        let after_midnight_local = crate::recover::days_from_civil(2026, 10, 31) as u64 * 86_400 + 23 * 3600 + 30 * 60;
        let cet = |_: i64| 3600;
        assert_eq!(park_times(after_midnight_local, &cet)[0].as_deref(), Some("mon 09:00"), "23:30 UTC on Saturday 31 Oct is 00:30 on Sunday 1 Nov at UTC+1, so tomorrow is Monday");
        assert_eq!(tasks::park_morning_in(1, after_midnight_local, &cet).unwrap(), morning(crate::recover::days_from_civil(2026, 11, 2), 3600));
        let leap = crate::recover::days_from_civil(2028, 2, 28) as u64 * 86_400 + 12 * 3600;
        assert_eq!(tasks::park_morning_in(1, leap, &|_| 0).unwrap(), morning(crate::recover::days_from_civil(2028, 2, 29), 0), "28 Feb in a leap year is followed by the 29th");
    }
}

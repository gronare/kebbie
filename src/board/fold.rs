use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::keys::{self, Act};
use crate::notice::{Notice, Tone};
use crate::status::{Group, Item};
use super::widgets::{FAINT, MAUVE, MUTED, PEACH, SURFACE, TEXT, bold, plural, style};
use super::{App, Column};

// The main board folds every project task but a parked one into its project's line; the user answers and pushes it on the project's own board.
pub(super) fn folds(on_project_board: bool, item: &Item) -> Option<&str> {
    item.project.as_deref().filter(|_| !on_project_board && item.parked.is_none())
}

pub(super) fn needs_user(items: &[&Item], questions: usize) -> bool {
    questions > 0 || items.iter().any(|item| matches!(item.group(), Group::NeedsYou | Group::ReadyToPush))
}

pub(super) fn line_text(project: &str, items: &[&Item], questions: usize) -> String {
    let mut counts: Vec<(Group, usize)> = Vec::new();
    for item in items {
        match counts.iter_mut().find(|(group, _)| *group == item.group()) {
            Some((_, count)) => *count += 1,
            None => counts.push((item.group(), 1)),
        }
    }
    let mut said: Vec<String> = counts.iter().map(|(group, count)| format!("{count} {}", group.title().to_lowercase())).collect();
    if questions > 0 {
        said.push(plural(questions, "question"));
    }
    format!("{project} · {}", said.join(" · "))
}

pub(super) fn project_line(project: &str, items: &[&Item], questions: usize, selected: bool, focused: bool) -> Line<'static> {
    let marker = if selected && focused { Span::styled("▌", bold(MAUVE)) } else { Span::raw(" ") };
    let color = if needs_user(items, questions) { PEACH } else { TEXT };
    let mut spans = vec![marker, Span::styled("▸ ", style(MUTED)), Span::styled(line_text(project, items, questions), style(color))];
    if selected {
        spans.push(Span::styled(format!("  {} its board", keys::map().label(Act::Options)), style(FAINT)));
    }
    let line = Line::from(spans);
    if selected { line.style(Style::new().bg(SURFACE)) } else { line }
}

impl App {
    pub(super) fn folded<'a>(&self, item: &'a Item) -> Option<&'a str> {
        folds(self.project.is_some(), item)
    }

    fn first_of(&self, project: &str) -> Option<usize> {
        (0..self.tasks.len()).find(|index| self.folded(&self.tasks[*index]) == Some(project) && self.filtered(Column::Work, *index))
    }

    pub(super) fn folded_items(&self, project: &str) -> Vec<&Item> {
        self.tasks.iter().enumerate().filter(|(index, item)| self.folded(item) == Some(project) && self.filtered(Column::Work, *index)).map(|(_, item)| item).collect()
    }

    // A selection on a folded task that does not hold its project's line moves onto the line.
    pub(super) fn project_line_of(&self, index: usize) -> Option<usize> {
        self.project_hidden(index).then(|| self.tasks.get(index).and_then(|item| self.folded(item)).and_then(|project| self.first_of(project))).flatten()
    }

    pub(super) fn folded_prefix(&self) -> usize {
        self.tasks.iter().take_while(|item| self.folded(item).is_some()).count()
    }

    pub(super) fn projects_need_user(&self) -> bool {
        let mut projects: Vec<&str> = self.tasks.iter().filter_map(|item| self.folded(item)).collect();
        projects.dedup();
        projects.into_iter().any(|project| needs_user(&self.folded_items(project), self.questions_of_project(project)))
    }

    pub(super) fn folded_projects(&self) -> usize {
        let mut projects: Vec<&str> = self.tasks.iter().enumerate().filter(|(index, _)| self.filtered(Column::Work, *index)).filter_map(|(_, item)| self.folded(item)).collect();
        projects.dedup();
        projects.len()
    }

    pub(super) fn project_hidden(&self, index: usize) -> bool {
        self.tasks.get(index).and_then(|item| self.folded(item)).is_some_and(|project| self.first_of(project) != Some(index))
    }

    pub(super) fn on_project_line(&self) -> Option<String> {
        if self.column != Column::Work {
            return None;
        }
        self.tasks.get(self.work_selected).and_then(|item| self.folded(item)).map(str::to_string)
    }

    pub(super) fn open_project_line(&mut self, project: String) {
        self.subject = Some(super::notices::Subject::plain("project"));
        self.in_background(format!("Opening {project}'s Space"), move || {
            let state = crate::lead::state_dir()?;
            let found = crate::projects::load(&state, &project).ok_or_else(|| format!("No open project {project}; kebbie project lists them"))?;
            crate::project_lead::open(&state, &found)
        });
    }
}

pub(super) fn not_on_the_line(project: &str) -> crate::sh::Result<String> {
    Notice::new(Tone::NotNow, format!("That is the line of the project {project}")).next(format!("{} opens its board, where its tasks are.", keys::map().label(Act::Options))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::test_support::test_app;

    fn task(name: &str, project: Option<&str>, group: &str) -> Item {
        let mut item = crate::status::tests::task(Some(group), None, 0);
        item.name = name.to_string();
        item.project = project.map(str::to_string);
        item
    }

    #[test]
    fn a_projects_tasks_fold_into_one_line_first_even_those_that_need_the_user() {
        let mut app = test_app(Vec::new());
        let asking = task("pay", Some("shop"), "blocked");
        assert_eq!(asking.group(), Group::NeedsYou);
        app.set_tasks(vec![task("cart", Some("shop"), "working"), asking, task("search", Some("shop"), "working"), task("fix", None, "working")]);
        assert_eq!(app.tasks.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["pay", "cart", "search", "fix"], "the project's tasks come first, the one that asks among them");
        assert!(!app.project_hidden(0) && app.project_hidden(1) && app.project_hidden(2), "the project's first folded task holds its line");
        assert_eq!((app.folded_projects(), app.folded_prefix(), line_text("shop", &app.folded_items("shop"), 0)), (1, 3, "shop · 1 needs you · 2 working".to_string()));
        app.work_selected = 0;
        assert_eq!(app.on_project_line().as_deref(), Some("shop"));
        app.work_selected = 2;
        app.settle_selection();
        assert_eq!(app.work_selected, 0, "a selection on a task folded behind the line moves onto the line");
        app.project = Some("shop".to_string());
        assert!(app.on_project_line().is_none() && !app.project_hidden(2), "the project's own board folds nothing");
    }

    #[test]
    fn a_task_ready_to_push_folds_too_and_a_parked_one_keeps_its_shelf() {
        let mut parked = task("old", Some("shop"), "working");
        parked.parked = Some(crate::tasks::Parked { until: None });
        let mut ready = task("cart", Some("shop"), "idle");
        crate::status::tests::in_phase(&mut ready, crate::phase::Phase::Ready { head: None });
        assert_eq!(ready.group(), Group::ReadyToPush);
        assert_eq!((folds(false, &ready), folds(false, &parked), folds(true, &ready)), (Some("shop"), None, None));
        assert!(needs_user(&[&ready], 0) && needs_user(&[], 1) && !needs_user(&[&task("search", Some("shop"), "working")], 0), "the line lights up for a task that needs the user or a question");
    }

    #[test]
    fn the_projects_heading_counts_only_the_project_lines_a_filter_leaves() {
        let mut app = test_app(Vec::new());
        app.set_tasks(vec![task("cart", Some("shop"), "working"), task("invoice", Some("billing"), "working")]);
        assert_eq!(app.folded_projects(), 2);
        app.filter = Some((Column::Work, "cart".to_string()));
        assert_eq!((app.folded_projects(), app.folded_items("billing").len()), (1, 0), "the heading counts the lines drawn under it");
    }

    #[test]
    fn the_main_board_draws_a_project_line_that_counts_what_needs_the_user() {
        let mut app = test_app(Vec::new());
        let mut asking = task("pay", Some("shop"), "blocked");
        asking.title = Some("Pay by card".to_string());
        app.set_tasks(vec![task("cart", Some("shop"), "working"), asking, task("search", Some("shop"), "working")]);
        app.project_questions = vec![("shop".to_string(), 2)];
        let (rows, _) = super::super::test_support::render(&mut app, 120, 30);
        let text = rows.join("\n");
        let projects = rows.iter().position(|row| row.contains("PROJECTS  1")).expect(&text);
        assert!(rows[projects + 1].contains("▸ shop · 1 needs you · 2 working · 2 questions"), "{text}");
        app.work_selected = 0;
        let (rows, _) = super::super::test_support::render(&mut app, 120, 30);
        assert!(rows.iter().any(|row| row.contains("▸ shop") && row.contains("⏎ its board")), "the selected line names where ⏎ takes the user: {}", rows.join("\n"));
        assert!(!text.contains("Pay by card") && !text.contains("cart") && !text.contains("search") && !text.contains("NEEDS YOU"), "the folded tasks have no rows, the one that asks neither: {text}");
    }
}

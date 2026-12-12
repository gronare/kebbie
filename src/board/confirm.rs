use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::keys::Act;
use crate::tasks;
use super::{App, Hit, Mode};
use super::widgets::{Choice, MUTED, confirm_lines, modal, options_lines, plural, style};

impl App {
    pub(super) fn confirm_reset(&mut self, path: PathBuf, name: String, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') => {
                self.about("reset", &name);
                self.task_in_background(&name, Some(path.clone().as_path()), "resetting", format!("Resetting {name}"), move || tasks::reset(&path, None));
            }
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmReset { path, name, nudged: true },
        }
    }

    pub(super) fn confirm_done(&mut self, path: PathBuf, name: String, discards: Vec<String>, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') => {
                self.about("done", &name);
                let label = format!("Closing {name}");
                if discards.is_empty() {
                    self.task_in_background(&name, Some(path.clone().as_path()), "closing", label, move || tasks::done(&path, None));
                } else {
                    self.task_in_background(&name, Some(path.clone().as_path()), "closing", label, move || tasks::done_discarding(&path, None, &discards));
                }
            }
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmDone { path, name, discards, nudged: true },
        }
    }

    pub(super) fn confirm_dismiss(&mut self, path: PathBuf, name: String, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') => {
                self.about("ci", &name);
                let label = format!("Dismissing the CI of {name}");
                self.task_in_background(&name.clone(), Some(path.clone().as_path()), "dismissing its CI", label, move || tasks::dismiss_ci(&path, Some(&name), None));
            }
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmDismiss { path, name, nudged: true },
        }
    }

    pub(super) fn confirm_unreviewed(&mut self, item: crate::status::Item, path: PathBuf, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') => self.open_push(&item, path),
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmUnreviewed { item: Box::new(item), path, nudged: true },
        }
    }

    pub(super) fn confirm_queued(&mut self, name: String, about: String, now: bool, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') if now => {
                self.about("start", &name);
                self.task_in_background(&name.clone(), None, "starting", format!("Starting {name}"), move || tasks::start_now(&name));
            }
            KeyCode::Char('y') => {
                self.about("queued", &name);
                self.task_in_background(&name.clone(), None, "dropping its wait", format!("Dropping the wait of {name}"), move || tasks::drop_wait(&name));
            }
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmQueued { name, about, now, nudged: true },
        }
    }

    pub(super) fn confirm_claimed(&mut self, entry: crate::backlog::Entry, about: String, machine: String, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') => {
                let buffer = super::suggested_name(&entry.title);
                self.mode = Mode::Input { purpose: super::Purpose::ClaimedName(entry), label: "Start here too as task: name".to_string(), buffer };
            }
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmClaimed { entry, about, machine, nudged: true },
        }
    }

    pub(super) fn choose_restart(&mut self, index: usize, act: Option<Act>, key: KeyEvent) {
        match (key.code, act) {
            (KeyCode::Char('1'), _) => self.pick_restart(0),
            (KeyCode::Char('2'), _) => self.pick_restart(1),
            (_, Some(Act::Move)) if matches!(key.code, KeyCode::Up | KeyCode::Char('k')) => self.mode = Mode::RestartLead(0),
            (_, Some(Act::Move)) => self.mode = Mode::RestartLead(1),
            (_, Some(Act::Options)) => self.pick_restart(index),
            (_, Some(Act::Back | Act::Close)) => {}
            _ => self.mode = Mode::RestartLead(index),
        }
    }

    pub(super) fn pick_restart(&mut self, index: usize) {
        if index == 0 { self.start_lead_fresh() } else { self.resume_lead() }
    }

    pub(super) fn confirm_drop(&mut self, path: PathBuf, name: String, force: bool, key: KeyEvent, cancels: bool) {
        match key.code {
            KeyCode::Char('y') => {
                self.about("drop", &name);
                let (dropper, dropped) = (self.dropper.clone(), path.clone());
                let Some(job) = self.task_in_background(&name, Some(path.as_path()), "dropping", format!("Dropping {name}"), move || dropper(&dropped, force)) else { return };
                if !force {
                    job.ask_again(move |error| error.contains(tasks::FORCE).then(|| {
                        let said = crate::notice::Notice::read(error, true).headline;
                        Mode::ConfirmDrop { path, name: format!("{name}: {said}"), force: true, nudged: false }
                    }));
                }
            }
            _ if cancels => {}
            _ => self.mode = Mode::ConfirmDrop { path, name, force, nudged: true },
        }
    }
}

pub(super) fn draw_reset(frame: &mut Frame, name: &str, nudged: bool) {
    modal(frame, "reset".to_string(), confirm_lines(name, Some("Its changes and commits go, its Claude stops, its worktree is freed and its Space closes. The backlog item it came from returns."), "Reset this task?", nudged), 72);
}

pub(super) fn draw_done(frame: &mut Frame, name: &str, discards: &[String], nudged: bool) {
    modal(frame, "done".to_string(), confirm_lines(name, Some(&done_about(discards)), "Close this task as done?", nudged), 72);
}

fn done_about(discards: &[String]) -> String {
    if discards.is_empty() {
        return "Its commits are on the default branch already: its worktree is freed and its Space closes.".to_string();
    }
    format!("Nothing was built. Its {} {} discarded: {}. Its worktree is freed, its Space closes and its note is closed, not put back in the backlog.", plural(discards.len(), "uncommitted change"), if discards.len() == 1 { "is" } else { "are" }, tasks::and_list(discards))
}

pub(super) fn draw_dismiss(frame: &mut Frame, name: &str, nudged: bool) {
    modal(frame, "dismiss its CI".to_string(), confirm_lines(name, Some("Its failed, cancelled or unread run is kept on record with the reason its Claude gave, the push waiting for a fix is dropped, and the task closes once its commits are on main."), "Dismiss its CI?", nudged), 72);
}

pub(super) fn draw_unreviewed(frame: &mut Frame, item: &crate::status::Item, nudged: bool) {
    let why = item.next_for_you().unwrap_or_default();
    modal(frame, "push without a pass".to_string(), confirm_lines(&item.name, Some(&format!("kebbie stopped sending its review back ({why}). The push window opens as for any push; its reviewer's last verdict stays on record.")), "Push without a reviewer's pass?", nudged), 72);
}

pub(super) fn draw_queued(frame: &mut Frame, name: &str, about: &str, now: bool, nudged: bool) {
    let (title, question) = if now { ("start now", "Start it now?") } else { ("drop the wait", "Drop the wait?") };
    modal(frame, title.to_string(), confirm_lines(name, Some(about), question, nudged), 72);
}

pub(super) fn draw_claimed(frame: &mut Frame, title: &str, about: &str, machine: &str, nudged: bool) {
    modal(frame, "worked on elsewhere".to_string(), confirm_lines(title, Some(about), &format!("Start it here and take the note over from {machine}?"), nudged), 72);
}

pub(super) fn restart_choices() -> Vec<Choice> {
    let row = |key: char, label: &str, about: &str| Choice { key, act: None, label: label.to_string(), about: about.to_string(), link: None, run: None };
    vec![
        row('1', "New conversation", "from its role and the vault; the old one stays on disk"),
        row('2', "Resume this conversation", "as to pick up a new Claude Code"),
    ]
}

pub(super) fn draw_restart_lead(frame: &mut Frame, index: usize, why: &str) -> Vec<(Rect, Hit)> {
    let mut lines = options_lines(restart_choices(), index, 56);
    lines.insert(lines.len() - 1, Line::from(Span::styled(why.to_string(), style(MUTED))));
    let area = modal(frame, "Restart the lead".to_string(), lines, 62);
    (0..2u16).map(|choice| (Rect::new(area.x, area.y + 1 + 2 * choice, area.width, 2), Hit::Choice(choice as usize))).filter(|(rect, _)| rect.y + 1 < area.bottom()).collect()
}

pub(super) fn draw_drop(frame: &mut Frame, name: &str, force: bool, nudged: bool) {
    let question = if force { "Discard its changes and commits?" } else { "Drop this task?" };
    modal(frame, "drop".to_string(), confirm_lines(name, Some(DROP_MEANS), question, nudged), 72);
}

pub(super) const DROP_MEANS: &str = "It ends as not done: its Claude stops, its worktree is freed, its Space closes and the note it started from goes back to the backlog. Use Done for a task whose work is finished.";

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ratatui::crossterm::event::KeyCode;

    use crate::board::test_support::*;
    use crate::board::Mode;


    #[test]
    fn done_on_a_task_that_built_nothing_names_the_changes_it_discards_and_the_note_it_closes() {
        let about = super::done_about(&["Gemfile.lock".to_string(), "db/schema.rb".to_string()]);
        assert!(about.starts_with("Nothing was built. Its 2 uncommitted changes are discarded: Gemfile.lock and db/schema.rb."), "{about}");
        assert!(about.contains("not put back in the backlog"));
        assert!(super::done_about(&[]).contains("on the default branch already"));
        assert!(super::DROP_MEANS.contains("goes back to the backlog") && super::DROP_MEANS.contains("Done"), "the drop question says what a drop does");
    }
    #[test]
    fn dismissing_a_red_ci_is_offered_only_on_a_red_ci_and_asks_first() {
        let mut item = crate::status::tests::task(Some("idle"), None, 1);
        item.path = Some(PathBuf::from("/nowhere/wt1.app"));
        let mut green = test_app(vec![item.clone()]);
        green.handle_normal(key(KeyCode::Char('C')));
        assert!(matches!(green.mode, Mode::Normal), "no red CI, nothing to dismiss");
        assert!(!crate::board::options::task_choices(Some(&item), None, None).iter().any(|choice| choice.act == Some(crate::keys::Act::DismissCi)));
        item.ci = Some(crate::ci::Watch {
            address: "billing@web".to_string(), repo: PathBuf::new(), slug: "acme/web".to_string(), sha: "abc".to_string(), started_at: 1, checked_at: None, close: true, runs: Vec::new(),
            state: crate::ci::State::Failed { at: 2, what: "deploy · release · Deploy".to_string(), url: String::new() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        });
        assert!(crate::board::options::task_choices(Some(&item), None, None).iter().any(|choice| choice.act == Some(crate::keys::Act::DismissCi) && choice.label == "Dismiss the red CI"));
        let mut waiting = item.clone();
        let inherited = crate::ci::Inherited { from: "1111111".to_string(), since: "0000000".to_string(), what: "ci · clippy".to_string(), url: String::new(), culprit: None };
        waiting.ci = waiting.ci.map(|ci| crate::ci::Watch { state: crate::ci::State::Running, pushed: crate::ci::Pushed { inherited: Some(inherited), ..crate::ci::Pushed::default() }, ..ci });
        assert!(crate::board::options::task_choices(Some(&waiting), None, None).iter().any(|choice| choice.act == Some(crate::keys::Act::DismissCi) && choice.label == "Dismiss the inherited red CI"), "a red it inherited and waits out is the user's to dismiss too");
        let mut inherited_app = test_app(vec![waiting]);
        inherited_app.handle_normal(key(KeyCode::Char('C')));
        assert!(matches!(inherited_app.mode, Mode::ConfirmDismiss { .. }), "C asks before it dismisses an inherited red too");
        let mut app = test_app(vec![item]);
        app.handle_normal(key(KeyCode::Char('C')));
        assert!(matches!(app.mode, Mode::ConfirmDismiss { nudged: false, .. }), "C asks before it dismisses");
        let (rows, _) = render(&mut app, 100, 30);
        assert!(rows.join("\n").contains("Dismiss its CI?"));
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn p_on_a_review_kebbie_stopped_sending_back_asks_to_push_without_a_pass() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.path = Some(PathBuf::from("/nowhere/wt1.app"));
        let line = "review stopped after 3 rounds: all 4 findings fixed, 37 lines changed since the last review".to_string();
        item.verdict = Some(crate::review::Shown { looped: Some(crate::review::Looped { rounds: 3, line, ways: "p pushes without a reviewer's pass".to_string(), ..Default::default() }), ..crate::status::tests::in_review(false, 4, true, false) });
        assert!(crate::board::options::task_choices(Some(&item), None, None).iter().any(|choice| choice.act == Some(crate::keys::Act::Push) && choice.label == "Push without a reviewer's pass"), "the menu offers the push too");
        let mut app = test_app(vec![item.clone()]);
        app.handle_normal(key(KeyCode::Char('p')));
        assert!(matches!(app.mode, Mode::ConfirmUnreviewed { nudged: false, .. }), "p asks first instead of refusing");
        let shown = render(&mut app, 120, 30).0.join("\n");
        assert!(shown.contains("Push without a reviewer's pass?") && shown.contains("review stopped after 3 rounds"), "{shown}");
        press(&mut app, key(KeyCode::Char('y')));
        assert!(matches!(app.mode, Mode::PushOpening { .. }), "y opens the push window");
        let mut held = item;
        held.verdict = Some(crate::status::tests::in_review(false, 4, false, false));
        let mut app = test_app(vec![held]);
        app.handle_normal(key(KeyCode::Char('p')));
        assert!(!matches!(app.mode, Mode::ConfirmUnreviewed { .. } | Mode::PushOpening { .. }), "a review still under way keeps refusing the push");
    }

    #[test]
    fn d_on_a_task_that_built_nothing_asks_naming_the_changes_it_discards() {
        let worktree = crate::sh::test_dir("built-nothing");
        crate::repo::git(&worktree, &["init", "--quiet"]).unwrap();
        crate::repo::git(&worktree, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--allow-empty", "-m", "first"]).unwrap();
        std::fs::write(worktree.join("Gemfile.lock"), "generated").unwrap();
        let mut item = crate::status::tests::task(Some("idle"), Some("needs-you"), 0);
        item.path = Some(worktree.clone());
        item.git.as_mut().unwrap().changed = 1;
        item.git.as_mut().unwrap().made_nothing = true;
        let mut app = test_app(vec![item.clone()]);
        app.handle_normal(key(KeyCode::Char('d')));
        assert!(matches!(&app.mode, Mode::ConfirmDone { discards, .. } if discards == &["Gemfile.lock".to_string()]), "d asks, naming the file it discards");
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(screen.contains("Nothing was built") && screen.contains("Gemfile.lock"), "{screen}");
        std::fs::remove_file(worktree.join("Gemfile.lock")).unwrap();
        let mut gone = test_app(vec![item]);
        gone.handle_normal(key(KeyCode::Char('d')));
        assert!(!matches!(gone.mode, Mode::ConfirmDone { .. }), "with nothing left to name, it never asks to discard");
        std::fs::remove_dir_all(worktree).unwrap();
    }

    #[test]
    fn done_asks_first_and_a_confirmation_takes_only_y_n_or_esc() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        item.path = Some(PathBuf::from("/nowhere/wt1.app"));
        let mut app = test_app(vec![item]);
        app.handle_normal(key(KeyCode::Char('d')));
        assert!(matches!(app.mode, Mode::ConfirmDone { nudged: false, .. }), "d asks before it closes the task");
        press(&mut app, key(KeyCode::Char('k')));
        assert!(matches!(app.mode, Mode::ConfirmDone { nudged: true, .. }), "another key keeps the question");
        let (rows, _) = render(&mut app, 100, 30);
        assert!(rows.join("\n").contains("press y or n"));
        press(&mut app, key(KeyCode::Char('n')));
        assert!(matches!(app.mode, Mode::Normal));
        app.handle_normal(key(KeyCode::Char('x')));
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal), "esc cancels a drop");
        app.handle_normal(key(KeyCode::Char('z')));
        press(&mut app, key(KeyCode::Char('q')));
        assert!(matches!(app.mode, Mode::Normal), "q closes a question like esc");
    }

    #[test]
    fn a_queued_task_starts_now_on_enter_and_drops_its_wait_on_the_drop_key_after_asking() {
        let mut item = crate::status::tests::task(None, None, 0);
        (item.name, item.git, item.title) = ("web-billing".to_string(), None, Some("Bill in cents".to_string()));
        let waiting = "Waits for Billing totals (ready to push). Starts by itself once it is pushed and CI is green.";
        item.queued = Some(crate::status::Queued { after: vec![("billing@api".to_string(), "ready to push".to_string())], blocked: None, waiting: waiting.to_string(), names: vec!["Billing totals".to_string()], base: "main".to_string(), at: None, backlog: true, notes: Vec::new() });
        let mut app = test_app(vec![item]);
        let (rows, _) = render(&mut app, 200, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("QUEUED") && screen.contains("⧗ Bill in cents") && !screen.contains("billing@api"), "the row has its title and names the other task by its own: {screen}");
        let (narrow, _) = render(&mut app, 80, 30);
        let at = narrow.iter().position(|row| untied(row).starts_with("Waits for Billing totals")).unwrap_or_else(|| panic!("{}", narrow.join("\n")));
        assert!(untied(&narrow[at]).trim_end().ends_with('…') && !narrow[at + 1].contains("CI is green"), "the wait under the row is one line, cut: {}", narrow.join("\n"));
        app.tasks[0].queued.as_mut().unwrap().notes = vec!["The api sends rounding as a string".to_string()];
        let (noted, _) = render(&mut app, 100, 30);
        let at = noted.iter().position(|row| untied(row).starts_with("Waits for Billing totals")).unwrap_or_else(|| panic!("{}", noted.join("\n")));
        assert!(untied(&noted[at + 1]).starts_with("Noted for its start: The api sends"), "a note has its own line under the wait: {}", noted.join("\n"));
        app.tasks[0].queued.as_mut().unwrap().notes.clear();
        let menu: Vec<_> = crate::board::options::task_choices(app.selected_task().as_ref(), None, None).into_iter().map(|choice| (choice.act, choice.about)).collect();
        assert_eq!(menu, [
            (Some(crate::keys::Act::Go), "from main, without the changes from Billing totals; its Claude is told what is missing (asks first)".to_string()),
            (Some(crate::keys::Act::StartAt), "type a time and it starts then, once what it waits for is done too".to_string()),
            (Some(crate::keys::Act::Drop), "it never starts, and its backlog item goes back to the backlog (asks first)".to_string()),
        ]);
        app.handle_normal(key(KeyCode::Char('g')));
        assert!(matches!(&app.mode, Mode::ConfirmQueued { now: true, nudged: false, name, about } if name == "web-billing" && about.starts_with("Waits for Billing totals (ready to push). Starts") && about.ends_with("Started now, it begins from main, without the changes from Billing totals; its Claude is told what is missing.")), "go asks before it starts the task early");
        let (rows, _) = render(&mut app, 200, 30);
        assert!(rows.join("\n").contains("Start it now?"));
        press(&mut app, key(KeyCode::Char('n')));
        assert!(matches!(app.mode, Mode::Normal));
        app.handle_normal(key(KeyCode::Char('x')));
        assert!(matches!(app.mode, Mode::ConfirmQueued { now: false, .. }), "the drop key asks to drop the wait");
        press(&mut app, key(KeyCode::Esc));
        app.handle_normal(key(KeyCode::Char('p')));
        assert!(matches!(app.mode, Mode::Normal), "a task's keys a queued row does not offer do nothing");
        app.handle_normal(key(KeyCode::Char('s')));
        assert!(app.toast.as_ref().is_some_and(|toast| toast.notice.headline == "It is queued and has no worktree yet"), "the card key, offered on every row, says what a queued row takes");
    }

    #[test]
    fn l_sets_when_a_queued_task_or_a_backlog_item_starts() {
        use crate::board::input::{Purpose, START_AT_LABEL};
        let mut item = crate::status::tests::task(None, None, 0);
        (item.name, item.git) = ("nightly".to_string(), None);
        item.queued = Some(crate::status::Queued { after: Vec::new(), blocked: None, waiting: "Starts 02:00 tomorrow.".to_string(), names: Vec::new(), base: "main".to_string(), at: Some("02:00 tomorrow".to_string()), backlog: false, notes: Vec::new() });
        let mut app = test_app(vec![item]);
        let menu: Vec<_> = crate::board::options::task_choices(app.selected_task().as_ref(), None, None).into_iter().map(|choice| (choice.label, choice.about)).collect();
        assert_eq!(menu, [
            ("Start it now".to_string(), "from main now instead of 02:00 tomorrow (asks first)".to_string()),
            ("Start at…".to_string(), "now 02:00 tomorrow; type another time and it starts then".to_string()),
            ("Drop the wait".to_string(), "it never starts and leaves the board (asks first)".to_string()),
        ], "the options box says when it starts");
        app.handle_normal(key(KeyCode::Char('l')));
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::StartAt(name), label, .. } if name == "nightly" && label == START_AT_LABEL));
        for character in "soonish".chars() {
            press(&mut app, key(KeyCode::Char(character)));
        }
        press(&mut app, key(KeyCode::Enter));
        assert!(matches!(&app.mode, Mode::Message(text) if text.contains("\"soonish\" is not a time")), "a time kebbie cannot read is refused on the board");
        app.mode = Mode::Normal;
        app.column = crate::board::Column::Backlog;
        app.backlog.entries = vec![crate::backlog::Entry { source: "vault".to_string(), title: "Nightly import".to_string(), priority: "high".to_string(), area: "web".to_string(), reference: "Projects/nightly.md".to_string(), summary: String::new(), age: String::new(), shape: Default::default() }];
        app.backlog_selected = 0;
        app.handle_normal(key(KeyCode::Char('l')));
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::BacklogLaterName(entry), buffer, .. } if entry.reference == "Projects/nightly.md" && buffer == "nightly-import"));
        press(&mut app, key(KeyCode::Enter));
        assert!(matches!(&app.mode, Mode::Input { purpose: Purpose::BacklogLaterAt(_, name), label, .. } if name == "nightly-import" && label == START_AT_LABEL), "after its name, the time");
    }
}

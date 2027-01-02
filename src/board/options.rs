use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::Frame;

use crate::backlog::{self, Entry};
use crate::config::Source;
use crate::keys::Act;
use crate::permit::Permit;
use crate::status::{Group, Item};
use super::{App, Column, Hit, Mode, Ongoing};
use super::detail::task_links;
use super::space::{Process, settings_of};
use super::widgets::{Choice, Run, choice, menu_lines, modal, options_lines, plural};

pub(super) fn task_choices(item: Option<&Item>, dev_server: Option<&str>, dev_worker: Option<&str>) -> Vec<Choice> {
    if let Some((now, drop)) = item.and_then(|item| item.start_now_means().zip(item.drop_means())) {
        return vec![
            choice(Act::Go, "Start it now", &format!("{now} (asks first)")),
            choice(Act::StartAt, "Start at…", &item.and_then(Item::start_at_means).unwrap_or_default()),
            choice(Act::Drop, "Drop the wait", &format!("{drop} (asks first)")),
        ];
    }
    let go = if item.is_some_and(|item| item.agent.is_none()) {
        choice(Act::Go, "Restart it", "reopen its Space and its Claude, resuming its last conversation")
    } else {
        choice(Act::Go, "Go to its Space", "jump to the task's Space")
    };
    let mut choices = vec![
        go,
        choice(Act::Chat, "Message its Claude", "send it a line, or ask beside its turn, without leaving"),
        choice(Act::Review, "Open the review", "the review split next to its Claude"),
    ];
    if let Some(command) = dev_server {
        choices.push(if item.is_some_and(|item| item.server) {
            choice(Act::Server, "Stop the dev server", "ctrl-c to its server tab")
        } else {
            choice(Act::Server, "Start the dev server", &format!("{command} in a tab of its Space"))
        });
    }
    if let Some(command) = dev_worker {
        choices.push(if item.is_some_and(|item| item.worker) {
            choice(Act::Worker, "Stop the worker", "ctrl-c to its worker tab")
        } else {
            choice(Act::Worker, "Start the worker", &format!("{command} in a tab of its Space"))
        });
    }
    let out = item.is_some_and(pushed_out);
    if !item.is_some_and(busy) {
        if item.and_then(|item| item.git.as_ref()).is_some_and(|git| git.ahead > 0) {
            choices.push(if item.is_some_and(Item::awaiting_review) {
                choice(Act::SendReview, "Withdraw from review", "the review menu, whose v takes it out: its reviewer stops, its verdict goes, push is offered again")
            } else {
                choice(Act::SendReview, "Send to review", "the review menu: the reviewer review.profile names, or a second opinion too; the task waits under In review until its reviewer passes it")
            });
        }
        if let Some(git) = item.filter(|item| item.push_waits.is_none() && !out).and_then(|item| item.git.as_ref()).filter(|git| git.behind > 0) {
            choices.push(choice(Act::Rebase, &format!("Rebase onto {}", trunk(git)), "fetch and rebase it now, without pushing; a conflict goes to its Claude"));
        }
        if !out {
            choices.push(choice(Act::Tidy, "Tidy commits", "its Claude reshapes them by the rules skill"));
        }
        if item.is_some_and(Item::in_push_line) {
            choices.push(choice(Act::Push, "Take out of the push line", "nothing of it is pushed; it waits under Ready to push until you push it again, at the end of the line"));
        } else if item.is_some_and(Item::review_stopped) && !out {
            choices.push(choice(Act::Push, "Push without a reviewer's pass", "kebbie stopped sending its review back: asks first, then opens the push window as for any push"));
        } else if item.and_then(Item::push_hold).is_none() && !out {
            choices.push(choice(Act::Push, "Push", "its card and commits: push them all and close, or the first few and keep it open; it joins its repo's push line and is rebased when its turn comes"));
        }
        choices.push(match item.and_then(|item| item.git.as_ref()) {
            Some(git) if item.is_some_and(|item| item.landed.is_some()) => choice(Act::Done, "Done", &format!("its commits landed on {}: close it and free the worktree", trunk(git))),
            Some(git) if git.ahead == 0 && git.changed == 0 => choice(Act::Done, "Done", &format!("close it: everything is on {}, and the worktree is freed", trunk(git))),
            Some(git) if item.is_some_and(built_nothing) => choice(Act::Done, "Done", &format!("close it: nothing was built, its {} discarded and the worktree freed (asks first, naming them)", plural(git.changed, "uncommitted change") + if git.changed == 1 { " is" } else { " are" })),
            _ => choice(Act::Done, "Done", "already pushed elsewhere: close it and free the worktree"),
        });
    } else if let Some(accepted) = item.map(super::steps::accepted_run).filter(|accepted| *accepted > 0) {
        choices.push(choice(Act::Push, &format!("Push the accepted run, {}", if accepted == 1 { "1 commit".to_string() } else { format!("{accepted} commits") }), "the commits from the top whose subtasks you accepted go out while its Claude keeps working; the rest waits until you accept it"));
    }
    if item.is_some_and(reruns_ci) {
        choices.push(choice(Act::RerunCi, "Re-run CI", "gh runs its failed or cancelled runs again; kebbie watches them and closes the task once they are green"));
    }
    match item.and_then(|item| item.ci.as_ref()).map(|ci| &ci.state) {
        Some(crate::ci::State::Running) if item.and_then(|item| item.ci.as_ref()).is_some_and(|ci| ci.pushed.inherited.is_some()) => choices.push(choice(Act::DismissCi, "Dismiss the inherited red CI", "stop waiting for the push that made it red to be fixed: kept on record, and the task closes once its commits are on main (asks first)")),
        Some(crate::ci::State::Failed { .. }) => choices.push(choice(Act::DismissCi, "Dismiss the red CI", "the failure is not the code's (a deploy window, infra, a flake): kept on record, and the task closes once its commits are on main (asks first)")),
        Some(crate::ci::State::Cancelled { .. }) => choices.push(choice(Act::DismissCi, "Dismiss the cancelled CI", "leave the run cancelled: kept on record, and the task closes once its commits are on main (asks first)")),
        Some(crate::ci::State::Unknown { refused: true, .. }) => choices.push(choice(Act::DismissCi, "Dismiss the unknown CI", "GitHub refused to re-run its deploy: kept on record, and the task closes once its commits are on main (asks first)")),
        Some(crate::ci::State::Unknown { .. }) => choices.push(choice(Act::DismissCi, "Dismiss the unknown CI", "gh could not read its runs: kept on record, and the task closes once its commits are on main (asks first)")),
        Some(crate::ci::State::Running) | None => {}
    }
    if item.is_some_and(Item::is_task) && !out {
        choices.push(if item.is_some_and(|item| item.permit == Some(Permit::Task)) {
            choice(Act::Permit, "Take back push permission", "kebbie no longer pushes it; it waits for you under Ready to push")
        } else {
            choice(Act::Permit, "Let kebbie push it", "kebbie pushes this task under your permission once it is ready and its commits are approved; done, drop and reset take it back")
        });
    }
    if let Some(git) = item.filter(|_| !out).and_then(|item| item.git.as_ref()) {
        let about = if item.is_some_and(|item| item.follows) {
            "on: the keeper rebases it when main moves, while its Claude is idle and its files are committed; never pushes. Choose it to switch off"
        } else {
            "the keeper rebases it whenever main moves, while its Claude is idle and its files are committed; a conflict goes to its Claude, nothing is pushed"
        };
        choices.push(choice(Act::Follow, &format!("Keep rebased on {}", trunk(git)), about));
    }
    if item.is_some_and(Item::is_task) {
        choices.push(match item.and_then(|item| item.parked) {
            Some(parked) => choice(Act::Park, "Bring it back now", &format!("parked, {}: it goes back to its group", super::park::back(parked))),
            None => choice(Act::Park, "Park until later", "tomorrow, Monday, a date or until you bring it back: it leaves its group, the lead's summaries and your notifications, and keeps working"),
        });
    }
    choices.push(choice(Act::Reset, "Reset", "stop it for good: its work goes, its backlog item comes back (asks first)"));
    choices.push(choice(Act::Drop, "Drop", "end it as not done: its changes and commits go, and its note goes back to the backlog (asks first)"));
    choices
}

// A staged task can always be taken off; one goes on only in a repo that stages, once it is ready and out of review.
pub(super) fn stage_choice(item: &Item, stages: bool) -> Option<Choice> {
    if item.staged {
        return Some(choice(Act::Stage, "Take off local main", "its commits leave the main checkout's main, the other staged tasks stay; nothing is pushed and its branch keeps them"));
    }
    let ready = item.git.as_ref().is_some_and(|git| git.ahead > 0) && !busy(item) && item.push_hold().is_none() && !item.awaiting_review() && item.ci.is_none();
    (stages && ready).then(|| choice(Act::Stage, "Put on local main to try it", "its commits go on the main checkout's main, unpushed, after any staged before it; it closes once you push main"))
}

// The branch never made a commit and its worktree holds changes, so Done discards them, and asks naming them.
pub(super) fn built_nothing(item: &Item) -> bool {
    item.landed.is_none() && item.ci.is_none() && item.git.as_ref().is_some_and(|git| git.made_nothing && git.ahead == 0 && git.changed > 0)
}

// Every commit is on the default branch and kebbie watches its CI or saw it land: nothing is left to rebase, tidy, push or keep rebased.
fn pushed_out(item: &Item) -> bool {
    item.git.as_ref().is_some_and(|git| git.ahead == 0) && (item.ci.is_some() || item.landed.is_some())
}

// A pushed task whose CI failed or was cancelled, with nothing left on its branch.
pub(super) fn reruns_ci(item: &Item) -> bool {
    pushed_out(item) && item.ci.as_ref().is_some_and(|ci| !ci.rerunnable().is_empty() && (!ci.running() || !ci.cancelled().is_empty()))
}

fn trunk(git: &crate::status::Git) -> &str {
    git.upstream.trim_start_matches("origin/")
}

// While its Claude works, the branch can still move, so the steps that rewrite, push or close it wait.
// A ready task under Working for its review's findings or its push's tests keeps its review and push choices.
pub(super) fn busy(item: &Item) -> bool {
    (item.group() == Group::Working && !matches!(item.phase(), Some(crate::phase::Phase::Ready { .. } | crate::phase::Phase::Staged { .. } | crate::phase::Phase::Pushing { .. }))) || item.turn_under_way()
}

pub(super) fn ongoing_choices(note: &Ongoing) -> Vec<Choice> {
    vec![match (&note.task, &note.claim) {
        (Some(_), _) => choice(Act::Go, "Go to its task", "select the task that works on this note"),
        (None, Some(claim)) => choice(Act::Go, "Start here too", &format!("kebbie on {} works on it as {}; a task here too (asks first)", claim.machine, claim.task)),
        (None, None) => choice(Act::Go, "Resume as task", "a worktree, a Space and Claude with the note as its prompt"),
    }]
}

pub(super) fn ongoing_entry(note: &Ongoing) -> Entry {
    Entry {
        source: "vault".to_string(), title: note.title.clone(), priority: "none".to_string(), area: note.area.clone(),
        reference: note.key.clone(), summary: String::new(), age: String::new(), shape: Default::default(),
    }
}

// What a task found outside its own work: a task of its own, more work for a running task, or nothing.
pub(super) fn found_choices(item: &crate::found::Item, target: Option<&str>) -> Vec<Choice> {
    let add = match target {
        Some(task) => choice(Act::Chat, &format!("Add to {task}"), "that task gets it as more work from you, and plans it in (asks for the task, filled in)"),
        None => choice(Act::Chat, "Add to a running task", "the task you name gets it as more work from you"),
    };
    vec![
        choice(Act::Go, "Start a task", &format!("a worktree, a Space and Claude in {}, with it and who found it as the prompt", item.repo)),
        add,
        choice(Act::Park, "Keep in backlog", "it stays under Found by tasks, and the card it came from shows it kept"),
        choice(Act::Drop, "Dismiss", "it leaves Found by tasks; nothing is started"),
    ]
}

pub(super) fn backlog_choices(sources: &[Source], entry: Option<&Entry>, now: u64) -> Vec<Choice> {
    let mut choices = Vec::new();
    if let Some(entry) = entry.filter(|entry| crate::backlog_file::writable(entry, now)) {
        let label = crate::backlog_file::stale_ask(entry, now).map_or("Write it out".to_string(), |at| format!("Write it out again (asked {} ago)", crate::backlog_file::asked_ago(at, now)));
        choices.push(Choice { key: '⏎', act: None, label, about: "the lead writes it out in place by the skill and shows it to you; the row shows writing… until it is saved".to_string(), link: None, run: Some(Run::WriteOut) });
        if super::item_card::has_card(entry) {
            choices.push(Choice { key: ' ', act: None, label: "Open the card".to_string(), about: "the item as it stands, with its questions".to_string(), link: None, run: Some(Run::OpenCard) });
        }
    }
    choices.push(choice(Act::Go, "Start as task", "a worktree, a Space and Claude with this as its prompt"));
    choices.push(choice(Act::StartAt, "Start at…", "the same, at a time you type: it waits under Queued until then"));
    choices.push(choice(Act::Refresh, "Refresh the backlog", &backlog::refresh_label(sources)));
    if crate::config::filing(sources).is_some() {
        choices.push(choice(Act::New, "Add an item", "a line and a priority; the lead writes it out"));
    }
    choices
}

impl App {
    pub(super) fn choices(&self) -> Vec<Choice> {
        match self.column {
            Column::Work => {
                let item = self.tasks.get(self.work_selected);
                let settings = item.and_then(settings_of);
                let command = |process: Process| settings.as_ref().zip(item.and_then(|item| item.repo.as_deref())).and_then(|(settings, repo)| process.command(settings, repo));
                let mut choices = task_choices(item, command(Process::Server).as_deref(), command(Process::Worker).as_deref());
                if let Some(staging) = item.and_then(|item| stage_choice(item, settings.as_ref().is_some_and(|settings| settings.stage_on_main.value))) {
                    let after = choices.iter().position(|choice| choice.act == Some(Act::Push)).map_or(choices.len(), |at| at + 1);
                    choices.insert(after, staging);
                }
                if let Some(discussion) = item.and_then(|item| item.discussion.as_ref()) {
                    choices.retain(|choice| choice.act != Some(Act::Go));
                    choices.splice(0..0, discussion_choices(discussion));
                } else if let Some(url) = item.and_then(Item::mock_url) {
                    choices.splice(0..0, mock_choices(url));
                } else if item.is_some_and(|item| self.s_question(item).is_some()) {
                    choices.insert(0, choice(Act::Card, "Answer its question", "the questions window, at this task's question"));
                } else if item.is_some_and(|item| self.card_of(item).is_some()) {
                    let after = choices.iter().position(|choice| choice.act == Some(Act::Review)).map_or(choices.len(), |at| at + 1);
                    choices.insert(after, choice(Act::Card, "Show the card", "its sign-off card with its images; p goes on to push"));
                }
                if let Some(item) = item.filter(|item| super::detail::note_of(self, item).is_some()) {
                    let read = choice(Act::Note, "Read its note", "the task's vault note in a window, rendered");
                    if super::note_window::reads_note(self, item) && self.s_question(item).is_none() {
                        choices.insert(0, read);
                    } else {
                        let after = choices.iter().rposition(|choice| menu_group(choice.act) == "SESSION").map_or(0, |at| at + 1);
                        choices.insert(after, read);
                    }
                }
                if let Some(item) = item {
                    let after = choices.iter().rposition(|choice| matches!(menu_group(choice.act), "SESSION" | "DEV")).map_or(0, |at| at + 1);
                    let links = task_links(self, item).into_iter().filter(|(_, url)| Some(url.as_str()) != item.mock_url()).collect();
                    choices.splice(after..after, link_choices(links));
                }
                choices
            }
            Column::Backlog => match self.backlog_row(self.backlog_selected) {
                Some(super::BacklogRow::Ongoing(note)) => ongoing_choices(&self.ongoing[note]),
                Some(super::BacklogRow::Found(found)) => found_choices(&self.found[found], self.found_target(&self.found[found]).as_deref()),
                _ => backlog_choices(&self.sources, self.selected_entry().as_ref(), crate::messages::now()),
            },
        }
    }
}

pub(super) fn mock_choices(url: &str) -> Vec<Choice> {
    vec![
        Choice { key: 'o', act: Some(Act::Card), label: "Open the mock".to_string(), about: format!("comment in it; its Claude gets each new thread · {url}"), link: Some(url.to_string()), run: None },
        Choice { key: crate::mock::DONE_KEY, act: Some(Act::Card), label: "The mock is done".to_string(), about: "tells its Claude, as your answer, to write its plan from the mock".to_string(), link: None, run: Some(Run::MockDone) },
    ]
}

pub(super) fn discussion_choices(discussion: &crate::discussion::Discussion) -> Vec<Choice> {
    vec![
        choice(Act::Go, "Go to its Space", &format!("talk it through with its Claude · {}", discussion.topic)),
        Choice { key: crate::mock::DONE_KEY, act: Some(Act::Card), label: "End the discussion".to_string(), about: "closes it with no line agreed; say you are done in its Space to keep what you agreed".to_string(), link: None, run: Some(Run::EndDiscussion) },
    ]
}

// Keys 1 to 9, one per link, so a task opens at most nine of its links from here.
pub(super) fn link_choices(links: Vec<(String, String)>) -> Vec<Choice> {
    links.into_iter().zip('1'..='9').map(|((label, url), key)| Choice { key, act: None, label, about: url.clone(), link: Some(url), run: None }).collect()
}

fn menu_group(act: Option<Act>) -> &'static str {
    match act {
        None => "LINKS",
        Some(Act::Inbox | Act::Go | Act::Chat | Act::Review | Act::Card | Act::Note) => "SESSION",
        Some(Act::Server | Act::Worker) => "DEV",
        Some(Act::Reset | Act::Drop) => "END IT",
        Some(Act::Park) => "LATER",
        _ => "BRANCH",
    }
}

impl App {
    pub(super) fn handle_options(&mut self, index: usize, act: Option<Act>, key: KeyEvent) {
        let choices = self.choices();
        let count = choices.len();
        let typed = match key.code {
            KeyCode::Char(' ') => None,
            KeyCode::Char(character) => choices.iter().find(|choice| choice.key == character),
            _ => None,
        };
        match (typed, act) {
            (Some(chosen), _) => self.run_choice(chosen),
            (None, Some(Act::Move)) if matches!(key.code, KeyCode::Up | KeyCode::Char('k')) => self.mode = Mode::Options(index.saturating_sub(1)),
            (None, Some(Act::Move)) => self.mode = Mode::Options((index + 1).min(count.saturating_sub(1))),
            (None, Some(Act::Options)) => {
                if let Some(chosen) = choices.get(index) {
                    self.run_choice(chosen);
                }
            }
            (None, Some(Act::Back | Act::Close)) => {}
            _ => self.mode = Mode::Options(index),
        }
    }

    pub(super) fn run_choice(&mut self, chosen: &Choice) {
        match (&chosen.link, chosen.act, chosen.run) {
            (Some(url), _, _) => self.open_link(url),
            (None, _, Some(Run::MockDone)) => self.mock_done(),
            (None, _, Some(Run::EndDiscussion)) => self.end_discussion(),
            (None, Some(act), _) => self.act(act),
            (None, None, Some(Run::WriteOut)) => {
                if let Some(entry) = self.selected_entry() {
                    self.write_out(&entry);
                }
            }
            (None, None, Some(Run::OpenCard)) => {
                if let Some(entry) = self.selected_entry() {
                    self.open_item_card(entry);
                }
            }
            (None, None, None) => {}
        }
    }
}

impl App {
    // Every link the board opens goes through here: with no browser where the board runs (over ssh, headless) the address goes to the clipboard of the machine the user sits at, through OSC 52.
    pub(super) fn open_link(&mut self, url: &str) {
        if self.viewer.is_some() {
            return self.open_file(url);
        }
        match (self.copier)(url) {
            Ok(how) => self.say(format!("{}: {url}", super::comments::copied("the address", how))),
            Err(error) => self.say(format!("Could not copy the address ({error}): {url}")),
        }
    }

    fn end_discussion(&mut self) {
        let Some(item) = self.selected_task().filter(|item| item.discussion.is_some()) else { return };
        let (name, address) = (item.name.clone(), crate::peers::address(&item.name, &item.place));
        self.in_background(format!("Ending the discussion with {name}"), move || crate::discussion::end_from_board(&address));
    }

    fn mock_done(&mut self) {
        let Some(item) = self.selected_task().filter(|item| item.mock_url().is_some()) else { return };
        let Some(id) = item.question.as_ref().map(|question| question.id.clone()) else { return };
        let name = item.name.clone();
        self.in_background(format!("Telling {name} the mock is done"), move || crate::questions::answer(&id, Some(0), ""));
    }
}

fn running(item: &Item, act: Option<Act>) -> bool {
    match act {
        Some(Act::Server) => item.server,
        Some(Act::Worker) => item.worker,
        Some(Act::Follow) => item.follows,
        _ => false,
    }
}

pub(super) fn draw_options(frame: &mut Frame, app: &App, index: usize) -> Vec<(Rect, Hit)> {
    let mut modal_hits = Vec::new();
    if app.column == Column::Work {
            let item = app.selected_task();
            let title: String = item.as_ref().map(|item| item.name.clone()).unwrap_or_default().chars().take(44).collect();
            let on = |act: Option<Act>| item.as_ref().is_some_and(|item| running(item, act));
            let (lines, at) = menu_lines(&app.choices(), index, 48, on, menu_group);
            let area = modal(frame, title, lines, 52);
            for (choice, line) in at.into_iter().enumerate() {
                let y = area.y + 1 + line as u16;
                if y < area.bottom().saturating_sub(1) {
                    modal_hits.push((Rect::new(area.x, y, area.width, 1), Hit::Choice(choice)));
                }
            }
    } else {
            let title = app.selected_ongoing().map(|note| note.title).or_else(|| app.selected_entry().map(|entry| entry.title)).unwrap_or_default();
            let title: String = title.chars().take(52).collect();
            let count = app.choices().len();
            let area = modal(frame, title, options_lines(app.choices(), index, 56), 62);
            for choice in 0..count {
                let y = area.y + 1 + 2 * choice as u16;
                if y + 1 < area.bottom() {
                    modal_hits.push((Rect::new(area.x, y, area.width, 2), Hit::Choice(choice)));
                }
            }
    }
    modal_hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::test_support::*;
    use crate::config::Source;
    use crate::keys::Act;
    use crate::permit::Permit;
    use crate::status::Item;
    use crate::board::columns::row_facts;
    use crate::board::detail::permit_chip;
    use crate::board::{Hit, Mode};
    use crate::board::keys_window::shown;
    use crate::keys::Ctx;
    use crate::board::widgets::{GREEN, TEAL};

    #[test]
    fn the_backlog_column_adds_an_item_where_new_items_are_filed() {
        let keys = |sources: &[Source]| backlog_choices(sources, None, 0).iter().map(|choice| choice.key).collect::<String>();
        assert_eq!(keys(&[Source::Local]), "glRn");
        assert_eq!(keys(&[Source::Vault, Source::Linear]), "glRn", "with the vault the lead files it there");
        assert_eq!(keys(&[Source::Linear]), "glR", "Linear is only read");
    }

    #[test]
    fn write_it_out_is_offered_only_for_an_item_to_write_that_no_one_is_writing() {
        use crate::backlog_file::{Shape, State};
        let now = 1_794_744_000;
        let item = |source: &str, state: Option<State>, writing: Option<u64>| Entry { source: source.to_string(), reference: "Projects/x.md".to_string(), shape: Shape { state, writing, ..Shape::default() }, ..Entry::default() };
        let labels = |entry: Entry| backlog_choices(&[Source::Vault, Source::Linear], Some(&entry), now).into_iter().map(|choice| choice.label).collect::<Vec<_>>();
        assert_eq!(labels(item("vault", Some(State::ToWrite), None))[..3], ["Write it out", "Open the card", "Start as task"], "first, then the card");
        assert_eq!(labels(item("kept", Some(State::ToWrite), None))[..2], ["Write it out", "Start as task"], "a kept row has no card");
        assert_eq!(labels(item("local", Some(State::ToWrite), None))[0], "Write it out");
        let first = |entry: Entry| labels(entry)[0].clone();
        assert_eq!(first(item("vault", Some(State::Drafting), Some(now - 23 * 3600))), "Start as task", "asked under a day ago: writing…");
        assert_eq!(first(item("vault", Some(State::Drafting), Some(now - 26 * 3600))), "Write it out again (asked 26 h ago)", "a request the lead left a day may go again");
        assert_eq!(first(item("vault", Some(State::Drafting), None)), "Start as task", "the lead is drafting it");
        assert_eq!(first(item("vault", Some(State::Ready), None)), "Start as task", "written out");
        assert_eq!(first(item("vault", None, None)), "Start as task", "its text has not reached this machine");
        assert_eq!(first(item("linear", Some(State::ToWrite), None)), "Start as task", "a Linear issue is written in Linear");
        let write = backlog_choices(&[Source::Vault], Some(&item("vault", Some(State::ToWrite), None)), now).into_iter().find(|choice| choice.run == Some(Run::WriteOut)).unwrap();
        assert_eq!((write.act, write.key), (None, '⏎'), "no key of its own: ⏎ on it in the options");
    }

    #[test]
    fn enter_on_an_item_to_write_opens_its_options_and_on_any_other_its_card() {
        use crate::backlog_file::{Shape, State};
        let mut app = test_app(Vec::new());
        let note = |reference: &str, state: State| Entry { source: "vault".to_string(), title: reference.to_string(), reference: reference.to_string(), shape: Shape { state: Some(state), ..Shape::default() }, ..Entry::default() };
        app.backlog.entries = vec![note("Projects/old.md", State::ToWrite), note("Projects/written.md", State::Ready)];
        (app.column, app.backlog_selected) = (Column::Backlog, 0);
        app.open_options();
        assert!(matches!(app.mode, Mode::Options(0)), "an item to write opens its options");
        assert_eq!(app.choices()[0].label, "Write it out");
        app.mode = Mode::Normal;
        app.backlog_selected = 1;
        app.open_options();
        assert!(!matches!(app.mode, Mode::Options(_)), "a written item opens its card, not the options");
    }

    #[test]
    fn done_on_a_task_with_nothing_left_says_everything_is_on_main() {
        let done = |item: &Item| task_choices(Some(item), None, None).into_iter().find(|choice| choice.act == Some(Act::Done)).unwrap().about;
        assert_eq!(done(&crate::status::tests::task(Some("idle"), None, 0)), "close it: everything is on main, and the worktree is freed", "a task kept open after its last push");
        assert_eq!(done(&crate::status::tests::task(Some("idle"), None, 2)), "already pushed elsewhere: close it and free the worktree");
        let mut nothing = crate::status::tests::task(Some("idle"), None, 0);
        nothing.git.as_mut().unwrap().changed = 3;
        assert_eq!(done(&nothing), "already pushed elsewhere: close it and free the worktree", "a branch that made commits, pushed and kept open, never reads as having built nothing");
        nothing.git.as_mut().unwrap().made_nothing = true;
        assert!(built_nothing(&nothing));
        assert_eq!(done(&nothing), "close it: nothing was built, its 3 uncommitted changes are discarded and the worktree freed (asks first, naming them)", "setup's files never leave a task that built nothing with drop as its only end");
        nothing.landed = Some(crate::tasks::LandedUnsure::Turn);
        assert!(!built_nothing(&nothing), "a task whose commits landed built something");
        let drop = task_choices(Some(&crate::status::tests::task(Some("idle"), None, 0)), None, None).into_iter().find(|choice| choice.act == Some(Act::Drop)).unwrap().about;
        assert!(drop.contains("not done") && drop.contains("back to the backlog"), "drop says what it does: {drop}");
    }

    fn watched(state: crate::ci::State, conclusion: &str) -> crate::ci::Watch {
        let run = crate::ci::Run { id: 7, name: "deploy".to_string(), workflow: "deploy".to_string(), status: "completed".to_string(), conclusion: conclusion.to_string(), url: String::new() };
        crate::ci::Watch {
            address: "billing@web".to_string(), repo: std::path::PathBuf::new(), slug: "acme/web".to_string(), sha: "abc".to_string(), started_at: 1, checked_at: None, close: true, runs: vec![run],
            state, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        }
    }

    #[test]
    fn a_pushed_task_offers_no_branch_actions_and_re_runs_a_red_or_cancelled_ci() {
        let keys = |item: &Item| task_choices(Some(item), None, None).iter().map(|choice| choice.key).collect::<String>();
        let mut pushed = crate::status::tests::task(Some("idle"), None, 0);
        pushed.git.as_mut().unwrap().behind = 2;
        let fresh = keys(&pushed);
        assert!(fresh.contains('e') && fresh.contains('t') && fresh.contains('u'), "a task with no commits yet still rebases, tidies and follows main: {fresh}");
        pushed.ci = Some(watched(crate::ci::State::Failed { at: 2, what: "deploy · release".to_string(), url: String::new() }, "failure"));
        assert_eq!(keys(&pushed), "gcrdGCZzx", "landed: no rebase, tidy, push, lead push or keep rebased; re-run and dismiss its red CI");
        pushed.ci = Some(watched(crate::ci::State::Running, "cancelled"));
        assert_eq!(keys(&pushed), "gcrdGZzx", "a cancelled run re-runs too");
        pushed.ci.as_mut().unwrap().runs[0] = crate::ci::Run { status: "in_progress".to_string(), conclusion: String::new(), ..pushed.ci.as_ref().unwrap().runs[0].clone() };
        assert_eq!(keys(&pushed), "gcrdZzx", "while CI runs there is nothing to re-run");
    }

    #[test]
    fn a_deploy_github_refused_to_re_run_re_runs_and_dismisses_saying_github_refused() {
        let mut pushed = crate::status::tests::task(Some("idle"), None, 0);
        let unknown = |refused| watched(crate::ci::State::Unknown { at: 2, error: "HTTP 403".to_string(), refused }, "cancelled");
        let dismiss = |item: &Item| task_choices(Some(item), None, None).into_iter().find(|choice| choice.act == Some(Act::DismissCi)).unwrap().about;
        pushed.ci = Some(unknown(true));
        assert!(reruns_ci(&pushed), "G re-runs the refused deploy");
        assert!(dismiss(&pushed).starts_with("GitHub refused to re-run its deploy"), "{}", dismiss(&pushed));
        pushed.ci = Some(unknown(false));
        assert!(dismiss(&pushed).starts_with("gh could not read its runs"), "{}", dismiss(&pushed));
    }

    #[test]
    fn a_working_task_offers_no_tidy_push_or_done() {
        let keys = |item: &Item| task_choices(Some(item), None, None).iter().map(|choice| choice.key).collect::<String>();
        assert_eq!(keys(&crate::status::tests::task(Some("working"), None, 1)), "gcrauZzx");
        assert_eq!(keys(&crate::status::tests::task(Some("idle"), Some("ready"), 1)), "gcrvtpdauZzx");
        assert_eq!(keys(&crate::status::tests::task(Some("idle"), Some("ready"), 0)), "gcrtpdauZzx", "no commits, nothing to review");
    }

    #[test]
    fn a_working_task_in_subtasks_offers_to_push_the_accepted_run_at_the_top() {
        use crate::board::steps::tests::{holds, stepped, stripe};
        let keys = |item: &Item| task_choices(Some(item), None, None).iter().map(|choice| choice.key).collect::<String>();
        let mut steps = stripe();
        assert_eq!(keys(&stepped(steps.clone())), "gcrauZzx", "nothing accepted, nothing to push");
        holds(&mut steps.items[0], &["2222222bbbb"], true);
        let item = stepped(steps.clone());
        assert!(busy(&item));
        let push = task_choices(Some(&item), None, None).into_iter().find(|choice| choice.act == Some(Act::Push)).expect("push offered while it works");
        assert_eq!(push.label, "Push the accepted run, 1 commit");
        assert_eq!(keys(&item), "gcrpauZzx", "only push: tidy, done, review and rebase still wait for its turn");
        holds(&mut steps.items[1], &["3333333cccc"], false);
        steps.items.swap(0, 1);
        assert!(!task_choices(Some(&stepped(steps)), None, None).iter().any(|choice| choice.act == Some(Act::Push)), "an accepted subtask behind one that is not cannot go out on its own");
    }

    #[test]
    fn a_task_in_review_offers_no_push_until_its_reviewer_passes_it() {
        let keys = |item: &Item| task_choices(Some(item), None, None).iter().map(|choice| choice.key).collect::<String>();
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        item.verdict = Some(crate::status::tests::in_review(false, 2, false, false));
        assert_eq!(keys(&item), "gcrvtdauZzx");
        assert_eq!(row_facts(&item, None), format!("1 commit · {}", crate::status::FIXING_FINDINGS), "the findings are the lead's and the task's");
        item.agent.as_mut().unwrap().status = "working".to_string();
        assert_eq!(row_facts(&item, None), format!("1 commit · {}", crate::status::FIXING_FINDINGS), "its Claude is at the findings");
        item.agent.as_mut().unwrap().status = "idle".to_string();
        item.unrecorded = Some("script/test is not recorded as a test run: add it to task.test_commands".to_string());
        assert!(row_facts(&item, None).ends_with(" · script/test is not recorded as a test run: add it to task.test_commands"), "{}", row_facts(&item, None));
        item.unrecorded = None;
        let withdraw = task_choices(Some(&item), None, None).into_iter().find(|choice| choice.key == 'v').unwrap();
        assert_eq!(withdraw.label, "Withdraw from review", "the push stays the user's: a task in review can always be taken out");
        item.verdict = None;
        assert_eq!(keys(&item), "gcrvtpdauZzx", "withdrawn, it offers push again");
        assert_eq!(task_choices(Some(&item), None, None).into_iter().find(|choice| choice.key == 'v').unwrap().label, "Send to review");
        item.verdict = Some(crate::status::tests::in_review(false, 2, false, false));
        item.verdict = Some(crate::status::tests::in_review(true, 0, false, false));
        assert_eq!(keys(&item), "gcrvtpdauZzx");
        assert_eq!(row_facts(&item, None), "1 commit · reviewed");
    }

    #[test]
    fn a_ready_task_whose_claude_takes_a_turn_stays_ready_but_push_waits_for_the_turn() {
        let mut item = crate::status::tests::task(Some("working"), Some("ready"), 1);
        assert!(item.group() == crate::status::Group::ReadyToPush && busy(&item));
        item.agent.as_mut().unwrap().status = "idle".to_string();
        assert!(!busy(&item));
    }

    #[test]
    fn a_ready_task_goes_on_local_main_only_where_the_repo_stages_and_a_staged_one_comes_off() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        assert!(stage_choice(&item, false).is_none(), "a repo without worktree.stage_on_main offers nothing");
        let on = stage_choice(&item, true).unwrap();
        assert_eq!((on.key, on.label.as_str()), ('M', "Put on local main to try it"));
        item.agent.as_mut().unwrap().status = "working".to_string();
        assert!(stage_choice(&item, true).is_none(), "not while its Claude works");
        item.agent.as_mut().unwrap().status = "idle".to_string();
        item.staged = true;
        assert_eq!(stage_choice(&item, false).unwrap().label, "Take off local main", "a staged task comes off whatever the setting says now");
        assert!(shown(crate::keys::map(), Ctx::Work, false).iter().any(|(key, wide)| key == "M" && wide.contains("local main")), "the keys window lists it under PUSH");
    }

    #[test]
    fn a_task_in_the_push_line_offers_to_leave_it_and_no_rebase_and_a_red_cis_fix_offers_neither() {
        use crate::tasks::{PendingPush, PushBy, PushWork};
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        item.git.as_mut().unwrap().behind = 2;
        let labels = |item: &Item| task_choices(Some(item), None, None).into_iter().map(|choice| choice.label).collect::<Vec<_>>();
        assert!(labels(&item).contains(&"Rebase onto main".to_string()) && labels(&item).contains(&"Push".to_string()));
        item.push_waits = Some(PendingPush { by: PushBy::User, work: PushWork::Turn, at: 1, ahead: 1, after: None, held: None });
        assert!(labels(&item).contains(&"Take out of the push line".to_string()) && !labels(&item).iter().any(|label| label.starts_with("Rebase")), "{:?}", labels(&item));
        item.push_waits = Some(PendingPush { by: PushBy::User, work: PushWork::Ci, at: 1, ahead: 0, after: None, held: None });
        assert!(!labels(&item).contains(&"Take out of the push line".to_string()), "a red CI's fix is not in a line: {:?}", labels(&item));
    }

    #[test]
    fn a_ready_task_the_lead_has_not_approved_still_offers_push_and_close() {
        let mut unchecked = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        unchecked.git.as_mut().unwrap().approved = false;
        unchecked.rules = Some(crate::rules_check::Shown::Lead);
        assert!(unchecked.group() == crate::status::Group::ReadyToPush);
        assert!(task_choices(Some(&unchecked), None, None).iter().any(|choice| choice.key == 'p'));
        assert_eq!(row_facts(&unchecked, None), "1 commit", "the rules check has a line of its own under the row");
    }

    #[test]
    fn a_task_without_its_claude_shows_why_and_g_restarts_it() {
        let gone = crate::status::tests::task(None, None, 1);
        assert_eq!(row_facts(&gone, None), "no Space · 1 commit");
        assert_eq!(task_choices(Some(&gone), None, None)[0].label, "Restart it");
        let mut shell_only = crate::status::tests::task(None, None, 0);
        shell_only.workspace = Some("w1".to_string());
        assert_eq!(row_facts(&shell_only, None), "no Claude · nothing yet");
        let running = crate::status::tests::task(Some("idle"), None, 0);
        assert_eq!(row_facts(&running, None), "nothing yet");
        assert_eq!(task_choices(Some(&running), None, None)[0].label, "Go to its Space");
    }

    #[test]
    fn the_user_gives_and_takes_back_the_leads_push_permission_per_task_and_the_card_shows_it() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        let permission = |item: &Item| task_choices(Some(item), None, None).into_iter().find(|choice| choice.key == 'a').map(|choice| choice.label);
        assert_eq!(permission(&item).as_deref(), Some("Let kebbie push it"));
        assert!(!row_facts(&item, None).contains("kebbie pushes"));
        item.permit = Some(Permit::Task);
        assert_eq!(permission(&item).as_deref(), Some("Take back push permission"));
        assert!(row_facts(&item, None).ends_with("kebbie pushes"), "{}", row_facts(&item, None));
        assert_eq!(permit_chip(item.permit), Some(("kebbie pushes".to_string(), GREEN)));
        item.permit = Some(Permit::Repo);
        assert_eq!(permission(&item).as_deref(), Some("Let kebbie push it"), "the repo's permission is switched on the Areas page");
        assert_eq!(permit_chip(item.permit), Some(("kebbie pushes (repo)".to_string(), TEAL)));
        assert_eq!(permit_chip(None), None);
        let mut session = item.clone();
        session.git = None;
        assert_eq!(permission(&session), None, "a session outside a task has nothing to push");
    }

    #[test]
    fn rebase_onto_main_is_offered_only_when_the_task_is_behind_and_not_mid_turn() {
        let keys = |item: &Item| task_choices(Some(item), None, None).iter().map(|choice| choice.key).collect::<String>();
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        assert!(!keys(&item).contains('e'), "up to date: nothing to rebase");
        item.git.as_mut().unwrap().behind = 3;
        assert_eq!(keys(&item), "gcrvetpdauZzx");
        let rebase = task_choices(Some(&item), None, None).into_iter().find(|choice| choice.key == 'e').unwrap();
        assert_eq!(rebase.label, "Rebase onto main");
        assert_eq!(menu_group(rebase.act), "BRANCH");
        let mut working = crate::status::tests::task(Some("working"), None, 1);
        working.git.as_mut().unwrap().behind = 3;
        assert!(!keys(&working).contains('e'), "its Claude is mid-turn");
    }

    #[test]
    fn keep_rebased_on_main_is_a_toggle_with_the_running_marker_and_a_chip_in_the_detail() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 1);
        let marked = |item: &Item| {
            let choices = task_choices(Some(item), None, None);
            let at = choices.iter().position(|choice| choice.act == Some(Act::Follow)).unwrap();
            let (lines, rows) = menu_lines(&choices, 0, 48, |act| running(item, act), menu_group);
            (choices[at].label.clone(), lines[rows[at]].to_string())
        };
        let (label, line) = marked(&item);
        assert_eq!(label, "Keep rebased on main");
        assert!(line.ends_with("  u") && !line.contains('●'), "off by default: {line}");
        assert_eq!(crate::board::detail::follow_chip(&item), None);
        item.follows = true;
        let (_, line) = marked(&item);
        assert!(line.ends_with("● u"), "{line}");
        assert_eq!(crate::board::detail::follow_chip(&item), Some(("follows main".to_string(), crate::board::widgets::BLUE)));
        assert_eq!(menu_group(Some(Act::Follow)), "BRANCH");
        let mut session = item.clone();
        session.git = None;
        assert!(!task_choices(Some(&session), None, None).iter().any(|choice| choice.act == Some(Act::Follow)), "a session outside a task has no branch");
    }

    #[test]
    fn w_is_offered_only_with_a_dev_server() {
        let keys = |dev_server: Option<&str>| task_choices(None, dev_server, None).iter().map(|choice| choice.key).collect::<String>();
        assert_eq!(keys(None), "gcrtpdzx");
        assert_eq!(keys(Some("bin/dev")), "gcrwtpdzx");
        let start = task_choices(None, Some("npm run dev"), None);
        assert_eq!((start[3].label.as_str(), start[3].about.as_str()), ("Start the dev server", "npm run dev in a tab of its Space"));
    }

    #[test]
    fn b_is_offered_only_with_a_dev_worker() {
        let keys = |dev_worker: Option<&str>| task_choices(None, Some("bin/dev"), dev_worker).iter().map(|choice| choice.key).collect::<String>();
        assert_eq!(keys(None), "gcrwtpdzx");
        assert_eq!(keys(Some("bin/jobs")), "gcrwbtpdzx");
        assert_eq!(task_choices(None, None, Some("bin/jobs")).iter().map(|choice| choice.key).collect::<String>(), "gcrbtpdzx", "a worker needs no dev server");
        let mut item = crate::status::tests::task(Some("idle"), None, 0);
        let labels = |item: &Item| task_choices(Some(item), Some("bin/dev"), Some("bin/jobs")).into_iter().filter(|choice| "wb".contains(choice.key)).map(|choice| choice.label).collect::<Vec<_>>();
        assert_eq!(labels(&item), ["Start the dev server", "Start the worker"]);
        item.server = true;
        item.worker = true;
        assert_eq!(labels(&item), ["Stop the dev server", "Stop the worker"]);
    }

    #[test]
    fn the_task_menu_groups_its_choices_and_says_only_what_the_highlighted_one_does() {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 2);
        item.server = true;
        let choices = task_choices(Some(&item), Some("bin/dev"), Some("bin/jobs"));
        let (lines, at) = menu_lines(&choices, 7, 48, |act| act == Some(Act::Server) && item.server, menu_group);
        let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
        assert_eq!(text.iter().filter(|line| ["SESSION", "DEV", "BRANCH", "END IT"].contains(&line.as_str())).count(), 4, "{text:#?}");
        assert!(text[at[3]].starts_with("  Stop the dev server") && text[at[3]].ends_with("● w"), "{}", text[at[3]]);
        assert!(text[at[7]].starts_with("▸ Push") && text[at[7]].ends_with("  p"), "{}", text[at[7]]);
        assert!(at.iter().all(|line| text[*line].chars().count() == 48));
        assert!(text.contains(&choices[7].about) && !text.contains(&choices[6].about), "only the highlighted choice's description");
        let mut app = test_app(vec![item]);
        app.mode = Mode::Options(2);
        let (rows, _) = render(&mut app, 96, 40);
        let screen = rows.join("\n");
        assert!(screen.contains("SESSION") && screen.contains("BRANCH") && screen.contains("END IT"), "{screen}");
        for (rect, hit) in &app.hits {
            let Hit::Choice(index) = hit else { panic!("only choices are hit in the menu") };
            let label = &app.choices()[*index].label;
            assert!(rows[rect.y as usize].contains(label.as_str()), "the hit for {label} is on its line");
        }
        assert_eq!(app.hits.len(), app.choices().len());
    }

    fn linked_app() -> App {
        let mut item = served("search-filters");
        item.place = "web".to_string();
        let run = |id: u64, name: &str| crate::ci::Run { id, name: name.to_string(), workflow: name.to_string(), status: "completed".to_string(), conclusion: "failure".to_string(), url: format!("https://github.com/acme/web/actions/runs/{id}") };
        item.ci = Some(crate::ci::Watch {
            address: "search-filters@web".to_string(), repo: std::path::PathBuf::new(), slug: "acme/web".to_string(), sha: "abcdef0".to_string(),
            started_at: 0, checked_at: None, close: true, runs: vec![run(42, "CI"), run(43, "Lint")], state: crate::ci::State::Running, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        });
        let long = format!("https://claude.ai/artifact/{}", "a1b2c3d4".repeat(12));
        item.report.as_mut().unwrap().text = format!("mock at {long} and the PR https://github.com/acme/web/pull/7, also https://docs.example.org/guide");
        let mut app = test_app(vec![item]);
        with_detail(&mut app);
        app.ongoing = vec![Ongoing { also: Vec::new(), key: "Projects/search filters.md".to_string(), title: "search filters".to_string(), area: "web".to_string(), task: Some("search-filters@web".to_string()), claim: None, ..Ongoing::default() }];
        app
    }

    #[test]
    fn the_task_menu_lists_each_link_by_what_it_is_with_its_full_address() {
        let app = linked_app();
        let links: Vec<(char, String, String)> = app.choices().into_iter().filter(|choice| choice.link.is_some()).map(|choice| (choice.key, choice.label, choice.about)).collect();
        let long = format!("https://claude.ai/artifact/{}", "a1b2c3d4".repeat(12));
        assert_eq!(links, [
            ('1', "Open the dev server".to_string(), "https://wt2.web.test".to_string()),
            ('2', "Open the CI run CI".to_string(), "https://github.com/acme/web/actions/runs/42".to_string()),
            ('3', "Open the CI run Lint".to_string(), "https://github.com/acme/web/actions/runs/43".to_string()),
            ('4', "Open the mock".to_string(), long),
            ('5', "Open the pull request".to_string(), "https://github.com/acme/web/pull/7".to_string()),
            ('6', "Open docs.example.org".to_string(), "https://docs.example.org/guide".to_string()),
            ('7', "Open in Obsidian".to_string(), "obsidian://open?file=Projects%2Fsearch%20filters.md".to_string()),
        ]);
        let groups: Vec<&str> = app.choices().iter().map(|choice| menu_group(choice.act)).collect();
        let first = groups.iter().position(|group| *group == "LINKS").unwrap();
        assert_eq!((groups[first - 1], groups[first + 7]), ("SESSION", "BRANCH"), "LINKS follows the session and dev choices, before BRANCH: {groups:?}");
    }

    #[test]
    fn a_link_the_row_cuts_is_shown_whole_in_the_menu() {
        let mut app = linked_app();
        let at = app.choices().iter().position(|choice| choice.label == "Open the mock").unwrap();
        app.mode = Mode::Options(at);
        let (rows, _) = render(&mut app, 96, 50);
        let screen: String = rows.iter().map(|row| row.trim_matches(|character: char| character == ' ' || character == '│')).collect();
        assert!(screen.contains(&format!("https://claude.ai/artifact/{}", "a1b2c3d4".repeat(12))), "the whole address on the description line: {}", rows.join("\n"));
        assert!(rows.join("\n").contains("LINKS"));
    }

    #[test]
    fn a_link_key_opens_its_address_and_without_a_browser_copies_it_to_the_users_clipboard() {
        let dir = std::env::temp_dir().join(format!("kebbie-menu-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let opener = dir.join("open");
        let opened = dir.join("opened");
        crate::executable::write(&opener, format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", opened.display())).unwrap();
        let mut app = linked_app();
        app.viewer = Some(Box::leak(opener.display().to_string().into_boxed_str()));
        app.mode = Mode::Options(0);
        press(&mut app, key(KeyCode::Char('7')));
        assert!(matches!(app.mode, Mode::Normal));
        let started = std::time::Instant::now();
        let read = std::iter::repeat_with(|| std::fs::read_to_string(&opened).ok().filter(|text| !text.is_empty())).find(|read| read.is_some() || { std::thread::sleep(std::time::Duration::from_millis(20)); started.elapsed() > std::time::Duration::from_secs(30) }).flatten();
        assert_eq!(read.as_deref(), Some("obsidian://open?file=Projects%2Fsearch%20filters.md"));
        app.viewer = None;
        let copied = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = copied.clone();
        app.copier = std::sync::Arc::new(move |text| {
            seen.lock().unwrap().push(text.to_string());
            Ok(crate::hub::card::Copied::ByTerminal)
        });
        app.mode = Mode::Options(0);
        press(&mut app, key(KeyCode::Char('5')));
        assert_eq!(copied.lock().unwrap().as_slice(), ["https://github.com/acme/web/pull/7"], "over ssh the whole address goes to the clipboard of the machine the user sits at");
        assert!(app.notice.as_ref().is_some_and(|(text, _)| text == "Sent the address to your terminal's clipboard: https://github.com/acme/web/pull/7"), "{:?}", app.notice);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_task_in_a_discussion_shows_it_under_needs_you_and_its_menu_goes_to_its_space_first() {
        let mut item = crate::status::tests::task(Some("idle"), Some("working"), 0);
        (item.name, item.place) = ("specs".to_string(), "web".to_string());
        item.discussion = Some(crate::discussion::Discussion { topic: "The OpenSpec proposal".to_string(), at: 1, by: "specs@web".to_string() });
        assert_eq!(item.group(), crate::status::Group::NeedsYou, "an idle task in a discussion waits on the user, whatever it last reported");
        let mut answering = item.clone();
        answering.agent.as_mut().unwrap().status = "working".to_string();
        assert_ne!(answering.group(), crate::status::Group::NeedsYou, "while it answers, the turn is its own");
        let mut landed = item.clone();
        landed.landed = Some(crate::tasks::LandedUnsure::Talking);
        assert_eq!((landed.group(), landed.wanted("g")), (crate::status::Group::NeedsYou, Some("discussing with you in its Space · The OpenSpec proposal".to_string())), "a landed task in a discussion says so, never that kebbie closes it soon");
        let mut app = test_app(vec![item]);
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("NEEDS YOU") && screen.contains("discussing with you in its Space · The OpenSpec proposal") && !screen.contains("answer a question"), "{screen}");
        let choices = app.choices();
        assert_eq!((choices[0].act, choices[0].label.as_str()), (Some(Act::Go), "Go to its Space"));
        assert_eq!((choices[1].key, choices[1].label.as_str(), choices[1].run), ('y', "End the discussion", Some(Run::EndDiscussion)));
        assert_eq!(choices.iter().filter(|choice| choice.act == Some(Act::Go)).count(), 1, "one way to its Space");
    }

    fn mocked(read: Option<crate::mock::Read>) -> Item {
        let mut item = crate::status::tests::task(Some("idle"), Some("needs-you"), 0);
        (item.name, item.place) = ("refunds".to_string(), "web".to_string());
        let asked = r#"{"id":"q-mock","at":1,"from":"refunds@web","to":"you","text":"The refunds page, totals on top. https://claude.ai/artifact/abc","state":"asked","question":{"options":[{"label":"Done","meaning":"the mock is done"}],"recommend":1,"mock":"https://claude.ai/artifact/abc"}}"#;
        item.question = Some(crate::messages::fold(asked).remove(0));
        item.mock = read;
        item
    }

    #[test]
    fn a_mock_to_review_shows_under_its_task_with_its_open_threads_and_never_as_a_question() {
        let mut read = crate::mock::Read::default();
        read.threads.insert("t1".to_string(), crate::mock::Thread { comments: 2, resolved: false });
        read.threads.insert("t2".to_string(), crate::mock::Thread { comments: 1, resolved: true });
        let mut app = test_app(vec![mocked(Some(read))]);
        let (rows, _) = render(&mut app, 120, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("NEEDS YOU") && screen.contains("mock to review · 1 open thread") && !screen.contains("answer a question"), "{screen}");
        let mut app = test_app(vec![mocked(None)]);
        let (rows, _) = render(&mut app, 120, 30);
        assert!(rows.join("\n").contains("mock to review · its comments not read yet"), "before the keeper's first read the row says so, never zero threads");
    }

    #[test]
    fn a_tasks_menu_opens_its_mock_with_o_first_and_calls_it_done_as_the_users_answer() {
        let mut app = test_app(vec![mocked(None)]);
        let choices = app.choices();
        assert_eq!((choices[0].key, choices[0].label.as_str(), choices[0].link.as_deref()), ('o', "Open the mock", Some("https://claude.ai/artifact/abc")));
        assert_eq!((choices[1].key, choices[1].label.as_str(), choices[1].run), ('y', "The mock is done", Some(Run::MockDone)));
        assert!(!choices.iter().any(|choice| choice.label == "Answer its question"), "the mock is no question to answer");
        assert_eq!(choices.iter().filter(|choice| choice.link.as_deref() == Some("https://claude.ai/artifact/abc")).count(), 1, "the mock's link is not listed twice");
        app.mode = Mode::Options(0);
        press(&mut app, key(KeyCode::Char('y')));
        assert!(app.jobs.iter().any(|job| app.job_line(job).contains("Telling refunds the mock is done")), "Done is sent as the user's answer to the task's mock");
    }

    #[test]
    fn links_are_labelled_by_what_they_are() {
        use crate::board::detail::link_label;
        assert_eq!(link_label("https://github.com/acme/web/actions/runs/9"), "Open the CI run");
        assert_eq!(link_label("https://github.com/acme/web/pull/7"), "Open the pull request");
        assert_eq!(link_label("https://claude.ai/code/artifact/42"), "Open the mock");
        assert_eq!(link_label("https://acme.dev/mocks/checkout.html"), "Open the mock");
        assert_eq!(link_label("http://localhost:3002/admin"), "Open the dev server");
        assert_eq!(link_label("https://staging.acme.dev/x"), "Open staging.acme.dev");
    }

    #[test]
    fn the_task_menu_puts_each_key_in_its_group() {
        assert_eq!(menu_group(Some(Act::Inbox)), "SESSION");
        assert_eq!(menu_group(Some(Act::Server)), "DEV");
        assert_eq!(menu_group(Some(Act::Drop)), "END IT");
        assert_eq!(menu_group(Some(Act::Push)), "BRANCH");
        assert_eq!(menu_group(Some(Act::Permit)), "BRANCH");
        let help = shown(crate::keys::map(), Ctx::Work, false);
        let labels: Vec<&str> = help.iter().map(|(key, _)| key.as_str()).collect();
        for key in ['n', 'g', 'c', 'r', 'w', 'b', 'v', 'a', 'e', 'u', 'p', 'd', 'z', 'x', 'R', 'A', 'U', 'i', 'm', 'q', '/'] {
            assert!(labels.iter().any(|label| label.split_whitespace().any(|word| word == key.to_string())), "{key} is not in the keys help: {labels:?}");
        }
    }
}

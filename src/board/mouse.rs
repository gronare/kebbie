use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;
use ratatui::DefaultTerminal;

use crate::area_page::Effect;
use crate::keys::{self, Act};
use super::message_log::Fold;
use super::{App, Column, Hit, Mode, Page};

impl App {
    pub(super) fn hit_at(&self, column: u16, row: u16) -> Option<Hit> {
        self.hits.iter().find(|(area, _)| area.contains(Position::new(column, row))).map(|(_, hit)| *hit)
    }

    // A click selects a row or focuses the pane it falls in, a click on the selected row of the focused pane opens its options, and the wheel moves through whatever is in front.
    pub(super) fn mouse(&mut self, event: MouseEvent, terminal: &mut DefaultTerminal) {
        if self.release_on_drag(&event) {
            return;
        }
        let hit = self.hit_at(event.column, event.row);
        if let (Some(Hit::Tab(page)), MouseEventKind::Down(MouseButton::Left)) = (hit, event.kind) {
            if page == Page::Settings { self.open_settings() } else { self.go_page(page) }
            return;
        }
        if self.page == Page::Settings {
            let effect = self.settings.pointer(event);
            return self.after_settings(effect, Some(terminal));
        }
        if self.page == Page::Routines {
            let effect = self.routines.mouse(event, Some(terminal));
            return self.after_routines(effect, None);
        }
        if self.page == Page::Areas {
            if let Effect::Left = self.areas.mouse(event) {
                self.close_overlay(false);
            }
            return;
        }
        if let Some(key) = self.work_mouse(event, hit) {
            self.handle(key, terminal);
        }
    }

    // A drag is the user reaching for text: the board lets go of the mouse so the next drag selects in herdr or the terminal, on every page and window alike.
    pub(super) fn release_on_drag(&mut self, event: &MouseEvent) -> bool {
        if let MouseEventKind::Drag(MouseButton::Left) = event.kind {
            self.mouse_released = true;
        }
        self.mouse_released
    }

    pub(super) fn work_mouse(&mut self, event: MouseEvent, hit: Option<Hit>) -> Option<KeyEvent> {
        let normal = matches!(self.mode, Mode::Normal);
        match event.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                if let Mode::EditMessage(editor) = &mut self.mode {
                    editor.text.input(event);
                    return None;
                }
                if let Mode::Questions(window) = &mut self.mode {
                    window.wheel(&self.questions, if event.kind == MouseEventKind::ScrollUp { -3 } else { 3 });
                    return None;
                }
                if let Mode::ConfirmPush { scroll, .. } = &mut self.mode {
                    *scroll = scroll.by(if event.kind == MouseEventKind::ScrollUp { -3 } else { 3 });
                    return None;
                }
                match hit {
                    Some(Hit::Task(_)) if normal => (self.column, self.in_messages, self.offer_panel.focused, self.comment_panel.focused, self.ask_focus) = (Column::Work, false, false, false, None),
                    Some(Hit::Entry(_)) if normal => (self.column, self.in_messages, self.offer_panel.focused, self.comment_panel.focused, self.ask_focus) = (Column::Backlog, false, false, false, None),
                    Some(Hit::Beside) if normal => self.focus_beside(),
                    Some(Hit::Offer(_)) if normal && (!self.offer_panel.focused || self.offer_panel.on_fixed) => self.focus_offers(self.offer_panel.selected),
                    Some(Hit::Fixed) if normal && !self.fixed_focused() => self.focus_fixed(),
                    Some(Hit::Comment(_)) if normal && !self.comment_panel.focused => self.focus_comments(self.comment_panel.selected),
                    Some(Hit::Ask(index)) if normal && self.ask_focus.is_none() => self.focus_asks(index),
                    Some(Hit::Messages(_)) if normal && self.fold == Fold::Open => self.in_messages = true,
                    _ => {}
                }
                Some(KeyEvent::from(if event.kind == MouseEventKind::ScrollUp { KeyCode::Up } else { KeyCode::Down }))
            }
            MouseEventKind::Down(MouseButton::Left) => {
                match (hit, &mut self.mode) {
                    (Some(Hit::Beside), Mode::Normal | Mode::Subtasks) => self.focus_beside(),
                    (Some(Hit::Tasks), Mode::Normal) => (self.column, self.in_messages, self.offer_panel.focused, self.comment_panel.focused, self.beside.focused, self.ask_focus) = (Column::Work, false, false, false, false, None),
                    (Some(Hit::Tasks), Mode::Subtasks) => self.beside.focused = false,
                    (Some(Hit::Task(index)), Mode::Subtasks) if index == self.work_selected => self.beside.focused = false,
                    (Some(Hit::Task(index)), Mode::Subtasks) => {
                        self.leave_subtasks();
                        self.work_selected = index;
                    }
                    (Some(Hit::Task(index)), Mode::Normal) => {
                        let again = self.column == Column::Work && self.work_selected == index && !self.in_messages && !self.offer_panel.focused && !self.comment_panel.focused && self.ask_focus.is_none() && !self.beside.focused;
                        self.beside.focused = false;
                        (self.column, self.work_selected, self.in_messages, self.offer_panel.focused, self.comment_panel.focused, self.ask_focus) = (Column::Work, index, false, false, false, None);
                        if let Some(shelf) = self.on_shelf_line().filter(|_| again) {
                            self.show_shelf(shelf, true);
                        } else if let Some(project) = self.on_project_line().filter(|_| again) {
                            self.open_project_line(project);
                        } else if again {
                            self.mode = Mode::Options(0);
                        }
                    }
                    (Some(Hit::Entry(index)), Mode::Normal) => {
                        let again = self.column == Column::Backlog && self.backlog_selected == index && !self.in_messages;
                        (self.column, self.backlog_selected, self.in_messages, self.offer_panel.focused, self.comment_panel.focused, self.ask_focus) = (Column::Backlog, index, false, false, false, None);
                        if again {
                            self.open_options();
                        }
                    }
                    (Some(Hit::Offer(index)), Mode::Normal) => {
                        let shown = self.offer_panel.shown;
                        let again = self.offer_panel.focused && !self.offer_panel.on_fixed && (self.offer_panel.selected == index || !shown);
                        self.focus_offers(index);
                        match (again, shown) {
                            (true, true) => {
                                self.open_report();
                            }
                            (true, false) => self.show_offers(),
                            _ => {}
                        }
                    }
                    (Some(Hit::Fixed), Mode::Normal) => {
                        let again = self.fixed_focused();
                        self.focus_fixed();
                        if again {
                            self.mode = Mode::FixedOptions(0);
                        }
                    }
                    (Some(Hit::Ask(index)), Mode::Normal) => {
                        let again = self.ask_focus == Some(index);
                        self.focus_asks(index);
                        if again {
                            self.open_ask();
                        }
                    }
                    (Some(Hit::Comment(index)), Mode::Normal) => {
                        let open = self.comments_open();
                        let again = self.comment_panel.focused && (self.comment_panel.selected == index || !open);
                        self.focus_comments(index);
                        match (again, open) {
                            (true, true) => self.open_comment(),
                            (true, false) => self.comment_panel.opened = true,
                            _ => {}
                        }
                    }
                    (Some(Hit::Messages(None)), Mode::Normal) if self.fold == Fold::Open => self.in_messages = true,
                    (Some(Hit::Messages(None)), Mode::Normal) => self.press_m(),
                    (Some(Hit::Messages(Some(index))), Mode::Normal) => {
                        let back = self.messages.len().saturating_sub(index + 1);
                        let again = self.in_messages && self.message_back == back;
                        (self.in_messages, self.message_back) = (true, back);
                        if again {
                            return Some(KeyEvent::from(KeyCode::Enter));
                        }
                    }
                    (Some(Hit::Key(code)), Mode::Normal) => {
                        self.in_messages &= code == keys::map().code(Act::Messages);
                        self.offer_panel.focused = false;
                        self.comment_panel.focused = false;
                        self.ask_focus = None;
                        return Some(KeyEvent::from(code));
                    }
                    (Some(Hit::Choice(index)), Mode::Options(_)) => {
                        if let Some(chosen) = self.choices().get(index).filter(|choice| choice.act.is_some() || choice.link.is_some()) {
                            self.mode = Mode::Normal;
                            self.run_choice(chosen);
                        }
                    }
                    (Some(Hit::Choice(index)), Mode::SubtaskOptions(_)) => self.handle_subtask_options(index, keys::map().act(self.ctx(), &KeyEvent::from(KeyCode::Enter)), KeyEvent::from(KeyCode::Enter)),
                    (Some(Hit::Choice(index)), Mode::Park { address, name, .. }) => {
                        let (address, name) = (address.clone(), name.clone());
                        self.mode = Mode::Normal;
                        self.pick_park(address, name, index);
                    }
                    (Some(Hit::Choice(index)), Mode::Next(window)) => {
                        let window = *window;
                        self.click_next(window, index);
                    }
                    (Some(Hit::Choice(index)), Mode::PushAll { order, .. }) => {
                        let order = std::mem::take(order);
                        self.push_all(order, index);
                    }
                    (Some(Hit::Key(code)), Mode::Next(_) | Mode::PushAll { .. } | Mode::Device { .. } | Mode::Subtasks) => return Some(KeyEvent::from(code)),
                    (None, Mode::Next(_) | Mode::PushAll { .. }) => self.mode = Mode::Normal,
                    (Some(Hit::Choice(index)), Mode::ReviewMenu(_)) => {
                        if let Mode::ReviewMenu(menu) = std::mem::replace(&mut self.mode, Mode::Normal) {
                            self.pick_review(&menu, index, None);
                        }
                    }
                    (Some(Hit::Choice(index)), Mode::RestartLead(_)) => {
                        self.mode = Mode::Normal;
                        self.pick_restart(index);
                    }
                    (Some(Hit::Choice(index)), Mode::FixedOptions(_)) => {
                        self.mode = Mode::Normal;
                        self.pick_fixed(index);
                    }
                    (Some(Hit::Commit(index)), Mode::ConfirmPush { selected, commits, marks, .. }) => *selected = index.min(marks.last_pushable(commits.len())),
                    (Some(Hit::CardImage(index)), Mode::Card { image, .. }) => *image = index,
                    (Some(Hit::Question(index)), Mode::Questions(window)) => window.select(&self.questions, index),
                    (Some(Hit::Answer(index)), Mode::Questions(window)) => window.click(&self.questions, index),
                    (None, Mode::SubtaskOptions(_)) => self.mode = Mode::Subtasks,
                    (None, Mode::Message(text)) => {
                        let text = text.clone();
                        self.mode = Mode::Normal;
                        self.back_from_message(&text);
                    }
                    (None, Mode::Options(_) | Mode::ReviewMenu(_) | Mode::RestartLead(_) | Mode::FixedOptions(_) | Mode::Park { .. } | Mode::Help(_)) => self.mode = Mode::Normal,
                    (None, Mode::Update) => {
                        self.mode = Mode::Normal;
                        self.handle_update(KeyEvent::from(KeyCode::Esc));
                    }
                    _ => {}
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseEvent, MouseEventKind};

    use crate::board::test_support::*;
    use crate::board::message_log::Fold;
    use crate::board::Hit;

    #[test]
    fn the_mouse_hits_rows_messages_and_status_hints_where_they_are_drawn() {
        let mut app = test_app(vec![crate::status::tests::task(Some("idle"), None, 0), served("search-filters")]);
        app.messages = some_messages(3);
        app.fold = Fold::Line;
        let (rows, _) = render(&mut app, 112, 40);
        let (x, y) = find(&rows, "▸ messages")[0];
        for (hint, code) in [("⏎ options", KeyCode::Enter), ("i inbox", KeyCode::Char('i')), ("? keys", KeyCode::Char('?'))] {
            let (hx, hy) = find(&rows, hint).into_iter().last().unwrap();
            assert_eq!(app.hit_at(hx as u16, hy as u16), Some(Hit::Key(code)), "{hint}");
            assert_eq!(app.hit_at((hx + hint.chars().count() - 1) as u16, hy as u16), Some(Hit::Key(code)), "the end of {hint}");
            assert_eq!(click(&mut app, hx as u16, hy as u16), Some(key(code)));
        }
        assert_eq!(click(&mut app, x as u16, y as u16), None);
        assert!(app.fold == Fold::Open && app.in_messages, "a click on the messages line opens them, selected");
        let (rows, _) = render(&mut app, 112, 40);
        let (x, y) = find(&rows, "note number 0")[0];
        assert_eq!(app.hit_at(x as u16, y as u16), Some(Hit::Messages(Some(0))));
        assert_eq!(click(&mut app, x as u16, y as u16), None);
        assert_eq!(app.selected_message().unwrap().id, "m0");
        assert_eq!(click(&mut app, x as u16, y as u16), Some(key(KeyCode::Enter)), "a second click reads it");
        let (x, y) = find(&rows, "search-filters")[0];
        assert_eq!(app.hit_at(x as u16, y as u16), Some(Hit::Task(1)));
        click(&mut app, x as u16, y as u16);
        assert!(!app.in_messages && app.work_selected == 1, "a click on a task takes the selection back to it");
        let (rows, _) = render(&mut app, 112, 40);
        let (x, y) = find(&rows, "▾ messages  m selects")[0];
        click(&mut app, x as u16, y as u16);
        assert!(app.in_messages && app.fold == Fold::Open, "a click on the open panel's title goes into it");
        app.in_messages = false;
        let (x, y) = find(&rows, "note number 2")[0];
        let wheel = app.work_mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: x as u16, row: y as u16, modifiers: KeyModifiers::NONE }, app.hit_at(x as u16, y as u16));
        assert!(wheel == Some(key(KeyCode::Up)) && app.in_messages, "the wheel over the messages scrolls them");
    }

    #[test]
    fn a_drag_over_a_card_hands_the_mouse_to_the_terminal_on_every_page_until_a_key() {
        use ratatui::crossterm::event::MouseButton;
        for page in [crate::board::Page::Work, crate::board::Page::Backlog, crate::board::Page::Areas, crate::board::Page::Routines, crate::board::Page::Settings] {
            let mut app = carded(true);
            app.page = page;
            let drag = |kind| MouseEvent { kind, column: 30, row: 6, modifiers: KeyModifiers::NONE };
            assert!(!app.release_on_drag(&drag(MouseEventKind::Down(MouseButton::Left))), "a click stays the board's: {page:?}");
            assert!(app.release_on_drag(&drag(MouseEventKind::Drag(MouseButton::Left))), "a drag lets go of the mouse: {page:?}");
            let (rows, _) = render(&mut app, 112, 40);
            assert!(!find(&rows, "Mouse handed to the terminal").is_empty(), "the bottom line says how to select and how to get the mouse back: {page:?}");
            app.handle_key(key(KeyCode::Char('p')), None);
            assert!(!app.mouse_released && matches!(app.mode, crate::board::Mode::Normal), "the key takes the mouse back and does nothing else, so p pushes nothing: {page:?}");
        }
        let source = include_str!("mouse.rs");
        let mouse = &source[source.find("pub(super) fn mouse(").unwrap()..];
        assert!(mouse[..mouse.find("let hit").unwrap()].contains("release_on_drag("), "the release comes before any page or window takes the event");
        let board = include_str!("mod.rs");
        assert!(board.contains("terminal::mouse_capture(&mut std::io::stdout(), captured)"), "the board's loop turns capture off while the mouse is released");
    }
}

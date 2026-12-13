use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use crate::messages::Message;
use crate::notice::{Notice, Tone};
use super::{App, Mode};
use super::widgets::{MAUVE, MUTED, RED, SURFACE, TEXT, YELLOW, modal, style};

// The c window: a line to the task's Claude, queued while it works or sent as steering, and the user's queued lines, picked with ↑ ↓.
pub(super) struct Chat {
    pub(super) address: String,
    pub(super) name: String,
    pub(super) buffer: String,
    pub(super) steer: bool,
    pub(super) picked: Option<usize>,
    pub(super) editing: Option<String>,
}

impl Chat {
    pub(super) fn new(address: String, name: String) -> Chat {
        Chat { address, name, buffer: String::new(), steer: false, picked: None, editing: None }
    }
}

impl App {
    pub(super) fn queued_for(&self, address: &str) -> Vec<Message> {
        self.tasks.iter().find(|item| super::subtasks::address_of(item) == address).map(|item| item.queued_from_you.clone()).unwrap_or_default()
    }

    pub(super) fn handle_chat(&mut self, mut chat: Box<Chat>, key: KeyEvent) {
        let queued = self.queued_for(&chat.address);
        if let Some(at) = chat.picked {
            let Some(message) = queued.get(at).cloned() else {
                chat.picked = None;
                return self.mode = Mode::Chat(chat);
            };
            match key.code {
                KeyCode::Up => chat.picked = Some(at.saturating_sub(1)),
                KeyCode::Down => chat.picked = (at + 1 < queued.len()).then_some(at + 1),
                KeyCode::Esc => chat.picked = None,
                KeyCode::Char('e') => {
                    chat.picked = None;
                    chat.buffer = message.text.clone();
                    chat.editing = Some(message.id);
                    chat.steer = false;
                }
                KeyCode::Char('S') => return self.steer_from_chat(&chat, None),
                KeyCode::Char('x') => {
                    chat.picked = None;
                    self.mode = Mode::Chat(chat);
                    return self.in_place(move || crate::messages::drop_queued(&message.id).map(|_| "Dropped your queued message".to_string()));
                }
                _ => {}
            }
            return self.mode = Mode::Chat(chat);
        }
        match key.code {
            KeyCode::Esc if chat.editing.is_some() => {
                chat.editing = None;
                chat.buffer.clear();
            }
            KeyCode::Esc => return,
            KeyCode::Up if !queued.is_empty() && chat.editing.is_none() => chat.picked = Some(queued.len() - 1),
            KeyCode::Tab if chat.editing.is_none() => chat.steer = !chat.steer,
            KeyCode::Enter => return self.send_chat(chat),
            KeyCode::Backspace => {
                chat.buffer.pop();
            }
            KeyCode::Char(character) => chat.buffer.push(character),
            _ => {}
        }
        self.mode = Mode::Chat(chat);
    }

    fn send_chat(&mut self, mut chat: Box<Chat>) {
        let text = chat.buffer.trim().to_string();
        if text.is_empty() {
            return self.mode = Mode::Chat(chat);
        }
        if let Some(id) = chat.editing.take() {
            chat.buffer.clear();
            self.mode = Mode::Chat(chat);
            return self.in_place(move || crate::messages::edit_queued(&id, &text).map(|_| "Changed your queued message".to_string()));
        }
        if chat.steer {
            return self.steer_from_chat(&chat, Some(text));
        }
        self.about("message", &chat.name);
        let (address, name) = (chat.address.clone(), chat.name.clone());
        self.in_background(format!("Sending your message to {name}"), move || crate::messages::queue_from_user(&address, &text).map(|said| Notice::new(Tone::Done, &said).to_string())
            .map_err(|error| Notice::new(Tone::Failed, "Nothing was sent").next(error).detail("message", &text).to_string()));
    }

    fn steer_from_chat(&mut self, chat: &Chat, text: Option<String>) {
        self.about("message", &chat.name);
        let (address, name) = (chat.address.clone(), chat.name.clone());
        self.in_background(format!("Steering {name}: stopping its turn"), move || crate::messages::steer_as(&crate::permit::Caller::User, &address, text.as_deref()).map(|said| Notice::new(Tone::Done, format!("Steered {name}")).next(said).to_string())
            .map_err(|error| Notice::new(Tone::Failed, "Nothing was sent").next(error).detail("message", text.as_deref().unwrap_or("your queued messages")).to_string()));
    }

    // The window stays open: the change shows in its list once the board reads the log again.
    fn in_place(&mut self, act: impl FnOnce() -> crate::sh::Result<String> + Send + 'static) {
        self.in_background("Changing your queued message".to_string(), move || act().map(|said| Notice::new(Tone::Done, said).to_string()).map_err(|error| Notice::new(Tone::Failed, "Your queued message was not changed").next(error).to_string()));
    }
}

pub(super) fn draw_chat(frame: &mut Frame, chat: &Chat, queued: &[Message]) {
    let title = if chat.steer { format!("Steer {}", chat.name) } else if chat.editing.is_some() { format!("Change your queued message to {}", chat.name) } else { format!("Message to {}", chat.name) };
    let mut lines = Vec::new();
    if !queued.is_empty() {
        lines.push(Line::from(Span::styled("Queued, goes in when its turn ends:", style(MUTED))));
        for (at, message) in queued.iter().enumerate() {
            let line = Line::from(vec![Span::styled(format!("{}  ", crate::messages::age(message.at)), style(MUTED)), Span::styled(message.text.lines().next().unwrap_or_default().to_string(), style(TEXT))]);
            lines.push(if chat.picked == Some(at) { line.style(ratatui::style::Style::new().bg(SURFACE)) } else { line });
        }
        let keys = if chat.picked.is_some() { "e change · S steer now with what is queued · x drop · esc back to the box" } else { "↑ picks one to change, drop or steer with" };
        lines.push(Line::from(Span::styled(keys, style(MUTED))));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(vec![Span::styled(chat.buffer.clone(), style(TEXT)), Span::styled("▏", style(MAUVE))]));
    lines.push(Line::from(match (chat.editing.is_some(), chat.steer) {
        (true, _) => vec![Span::styled("⏎ keep the change", style(YELLOW)), Span::styled(" · it stays queued · esc leaves it as it was", style(MUTED))],
        (false, false) => vec![Span::styled("⏎ queue", style(YELLOW)), Span::styled(" · waits for its turn to end · tab steer now · esc cancel", style(MUTED))],
        (false, true) => vec![Span::styled("⏎ steer now", style(RED)), Span::styled(" · stops its turn and sends this at once · tab queue · esc cancel", style(MUTED))],
    }));
    modal(frame, title, lines, 80);
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyCode;
    use serde_json::json;

    use crate::board::test_support::*;
    use super::super::Mode;

    fn queued(id: &str, text: &str) -> crate::messages::Message {
        crate::messages::fold(&json!({ "id": id, "at": 1, "from": "you", "to": "billing@app", "text": text, "state": "held", "kind": crate::messages::QUEUED_KIND }).to_string()).remove(0)
    }

    #[test]
    fn c_queues_by_default_tab_turns_it_to_steering_and_up_picks_a_queued_line_to_change() {
        let mut item = crate::status::tests::task(Some("working"), None, 0);
        item.name = "billing".to_string();
        item.place = "app".to_string();
        item.queued_from_you = vec![queued("q1", "use the totals field"), queued("q2", "and a tset")];
        let mut app = test_app(vec![item]);
        app.handle_normal(key(KeyCode::Char('c')));
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("Message to billing") && screen.contains("⏎ queue · waits for its turn to end · tab steer now"), "{screen}");
        assert!(screen.contains("Queued, goes in when its turn ends:") && screen.contains("use the totals field") && screen.contains("and a tset"), "{screen}");
        press(&mut app, key(KeyCode::Tab));
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("Steer billing") && screen.contains("⏎ steer now · stops its turn and sends this at once"), "{screen}");
        press(&mut app, key(KeyCode::Tab));
        press(&mut app, key(KeyCode::Up));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.picked == Some(1)), "↑ picks the last queued line");
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("e change · S steer now with what is queued · x drop"), "{screen}");
        press(&mut app, key(KeyCode::Char('e')));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.buffer == "and a tset" && chat.editing.as_deref() == Some("q2") && chat.picked.is_none()));
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("Change your queued message to billing") && screen.contains("⏎ keep the change"), "{screen}");
        press(&mut app, key(KeyCode::Tab));
        assert!(matches!(&app.mode, Mode::Chat(chat) if !chat.steer), "a change stays queued; tab does not turn it into steering");
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.editing.is_none() && chat.buffer.is_empty()), "esc leaves the queued line as it was");
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal));
    }
}

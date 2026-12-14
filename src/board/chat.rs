use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use crate::messages::Message;
use crate::side::Asked;
use crate::notice::{Notice, Tone};
use super::{App, Mode};
use super::widgets::{BLUE, MAUVE, MUTED, RED, SURFACE, TEAL, TEXT, YELLOW, modal, style};

// The c window: a line to the task's Claude, queued while it works, sent as steering or asked beside its turn, with the user's queued lines and side answers below, picked with ↑ ↓.
pub(super) struct Chat {
    pub(super) address: String,
    pub(super) name: String,
    pub(super) buffer: String,
    pub(super) way: Way,
    pub(super) picked: Option<usize>,
    pub(super) editing: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Way {
    Queue,
    Steer,
    Side,
}

impl Way {
    fn next(self) -> Way {
        match self {
            Way::Queue => Way::Steer,
            Way::Steer => Way::Side,
            Way::Side => Way::Queue,
        }
    }
}

impl Chat {
    pub(super) fn new(address: String, name: String) -> Chat {
        Chat { address, name, buffer: String::new(), way: Way::Queue, picked: None, editing: None }
    }
}

enum Picked {
    Queued(Box<Message>),
    Side(Asked),
}

impl App {
    pub(super) fn queued_for(&self, address: &str) -> Vec<Message> {
        self.tasks.iter().find(|item| super::subtasks::address_of(item) == address).map(|item| item.queued_from_you.clone()).unwrap_or_default()
    }

    pub(super) fn price_for(&self, address: &str) -> Option<String> {
        self.tasks.iter().find(|item| super::subtasks::address_of(item) == address).and_then(|item| item.agent.as_ref()?.context.as_deref().and_then(crate::side::price))
    }

    pub(super) fn side_for(&self, address: &str) -> Vec<Asked> {
        self.tasks.iter().find(|item| super::subtasks::address_of(item) == address).map(|item| item.side_answers.clone()).unwrap_or_default()
    }

    pub(super) fn handle_chat(&mut self, mut chat: Box<Chat>, key: KeyEvent) {
        let queued = self.queued_for(&chat.address);
        let side = self.side_for(&chat.address);
        let listed = queued.len() + side.len();
        if let Some(at) = chat.picked {
            let picked = match (queued.get(at), at.checked_sub(queued.len()).and_then(|at| side.get(at))) {
                (Some(message), _) => Picked::Queued(Box::new(message.clone())),
                (None, Some(asked)) => Picked::Side(asked.clone()),
                (None, None) => {
                    chat.picked = None;
                    return self.mode = Mode::Chat(chat);
                }
            };
            match (key.code, picked) {
                (KeyCode::Up, _) => chat.picked = Some(at.saturating_sub(1)),
                (KeyCode::Down, _) => chat.picked = (at + 1 < listed).then_some(at + 1),
                (KeyCode::Esc, _) => chat.picked = None,
                (KeyCode::Char('e'), Picked::Queued(message)) => {
                    chat.picked = None;
                    chat.buffer = message.text.clone();
                    chat.editing = Some(message.id.clone());
                    chat.way = Way::Queue;
                }
                (KeyCode::Char('S'), Picked::Queued(_)) => return self.steer_from_chat(&chat, None),
                (KeyCode::Char('x'), Picked::Queued(message)) => {
                    chat.picked = None;
                    self.mode = Mode::Chat(chat);
                    return self.in_place(move || crate::messages::drop_queued(&message.id).map(|_| "Dropped your queued message".to_string()));
                }
                (KeyCode::Char('b'), Picked::Side(asked)) if asked.answer.is_some() => {
                    chat.picked = None;
                    self.mode = Mode::Chat(chat);
                    self.in_background("Bringing the side answer back".to_string(), move || crate::side::bring(&asked.id).map(|said| Notice::new(Tone::Done, "Brought the side answer back").next(said).to_string())
                        .map_err(|error| Notice::new(Tone::Failed, "The side answer was not brought back").next(error).to_string()));
                    return;
                }
                (KeyCode::Char('x'), Picked::Side(asked)) => {
                    chat.picked = None;
                    self.mode = Mode::Chat(chat);
                    self.in_background("Dropping the side answer".to_string(), move || crate::side::drop(&asked.id).map(|_| Notice::new(Tone::Done, "Dropped the side answer").to_string())
                        .map_err(|error| Notice::new(Tone::Failed, "The side answer was not dropped").next(error).to_string()));
                    return;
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
            KeyCode::Up if listed > 0 && chat.editing.is_none() => chat.picked = Some(listed - 1),
            KeyCode::Tab if chat.editing.is_none() => chat.way = chat.way.next(),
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
        match chat.way {
            Way::Steer => return self.steer_from_chat(&chat, Some(text)),
            Way::Side => return self.ask_beside(chat, text),
            Way::Queue => {}
        }
        self.about("message", &chat.name);
        let (address, name) = (chat.address.clone(), chat.name.clone());
        self.in_background(format!("Sending your message to {name}"), move || crate::messages::queue_from_user(&address, &text).map(|said| Notice::new(Tone::Done, &said).to_string())
            .map_err(|error| Notice::new(Tone::Failed, "Nothing was sent").next(error).detail("message", &text).to_string()));
    }

    // The window stays open, so the answer shows in its list once the board reads the side log again.
    fn ask_beside(&mut self, mut chat: Box<Chat>, text: String) {
        self.about("message", &chat.name);
        let (address, name) = (chat.address.clone(), chat.name.clone());
        chat.buffer.clear();
        self.mode = Mode::Chat(chat);
        self.in_background(format!("Asking {name} beside its turn"), move || crate::side::asked_as(&crate::permit::Caller::User, &address, &text)
            .map(|asked| Notice::new(Tone::Done, format!("{name} answered beside its turn")).next(asked.iter().filter_map(|asked| asked.answer.as_deref()).collect::<Vec<_>>().join("\n")).to_string())
            .map_err(|error| Notice::new(Tone::Failed, "No side answer").next(error).detail("question", &text).to_string()));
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

pub(super) fn draw_chat(frame: &mut Frame, chat: &Chat, queued: &[Message], side: &[Asked], price: Option<String>) {
    let title = match (chat.editing.is_some(), chat.way) {
        (true, _) => format!("Change your queued message to {}", chat.name),
        (false, Way::Queue) => format!("Message to {}", chat.name),
        (false, Way::Steer) => format!("Steer {}", chat.name),
        (false, Way::Side) => format!("Ask {} beside its turn", chat.name),
    };
    let picked = |at: usize, line: Line<'static>| if chat.picked == Some(at) { line.style(ratatui::style::Style::new().bg(SURFACE)) } else { line };
    let mut lines = Vec::new();
    if !queued.is_empty() {
        lines.push(Line::from(Span::styled("Queued, goes in when its turn ends:", style(MUTED))));
        for (at, message) in queued.iter().enumerate() {
            lines.push(picked(at, Line::from(vec![Span::styled(format!("{}  ", crate::messages::age(message.at)), style(MUTED)), Span::styled(message.text.lines().next().unwrap_or_default().to_string(), style(TEXT))])));
        }
    }
    if !side.is_empty() {
        if !queued.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(Span::styled("Asked beside its turn:", style(MUTED))));
        for (at, asked) in side.iter().enumerate() {
            let at = queued.len() + at;
            lines.push(picked(at, Line::from(vec![Span::styled(format!("{}  ", crate::messages::age(asked.at)), style(MUTED)), Span::styled("Q ", style(BLUE)), Span::styled(asked.question.clone(), style(TEXT))])));
            let answer = match (&asked.answer, &asked.failed) {
                (Some(answer), _) => Span::styled(answer.clone(), style(TEXT)),
                (None, Some(failed)) => Span::styled(format!("no answer: {failed}"), style(RED)),
                (None, None) => Span::styled("being answered…".to_string(), style(MUTED)),
            };
            lines.push(picked(at, Line::from(vec![Span::styled("     A ", style(TEAL)), answer])));
        }
    }
    if !queued.is_empty() || !side.is_empty() {
        let keys = match chat.picked {
            Some(at) if at >= queued.len() => "b bring it back · it goes in as your message once its turn ends · x drop · esc back",
            Some(_) => "e change · S steer now with what is queued · x drop · esc back to the box",
            None => "↑ picks one to change, drop, steer with or bring back",
        };
        lines.push(Line::from(Span::styled(keys, style(MUTED))));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(vec![Span::styled(chat.buffer.clone(), style(TEXT)), Span::styled("▏", style(MAUVE))]));
    lines.push(Line::from(match (chat.editing.is_some(), chat.way) {
        (true, _) => vec![Span::styled("⏎ keep the change", style(YELLOW)), Span::styled(" · it stays queued · esc leaves it as it was", style(MUTED))],
        (false, Way::Queue) => vec![Span::styled("⏎ queue", style(YELLOW)), Span::styled(" · waits for its turn to end · tab steer now · esc cancel", style(MUTED))],
        (false, Way::Steer) => vec![Span::styled("⏎ steer now", style(RED)), Span::styled(" · stops its turn and sends this at once · tab ask beside · esc cancel", style(MUTED))],
        (false, Way::Side) => vec![Span::styled("⏎ ask beside", style(TEAL)), Span::styled(format!(" · a copy of its conversation answers, its turn goes on{} · tab queue · esc cancel", price.map(|price| format!(" · {price}")).unwrap_or_default()), style(MUTED))],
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
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.way == super::Way::Queue), "a change stays queued; tab does not turn it into steering");
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.editing.is_none() && chat.buffer.is_empty()), "esc leaves the queued line as it was");
        press(&mut app, key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn tab_a_second_time_asks_beside_the_turn_and_the_answers_list_below_the_queue_to_bring_back() {
        let mut item = crate::status::tests::task(Some("working"), None, 0);
        item.name = "billing".to_string();
        item.place = "app".to_string();
        item.queued_from_you = vec![queued("q1", "use the totals field")];
        let asked = |id: &str, question: &str, answer: Option<&str>| crate::side::Asked { id: id.to_string(), at: 1, from: "you".to_string(), to: "billing@app".to_string(), question: question.to_string(), answer: answer.map(str::to_string), failed: None, brought: false, dropped: false };
        item.side_answers = vec![asked("s1", "why per line?", Some("Rates differ per line.")), asked("s2", "and rounding?", None)];
        item.agent.as_mut().unwrap().context = Some("121k".to_string());
        let mut app = test_app(vec![item]);
        app.handle_normal(key(KeyCode::Char('c')));
        press(&mut app, key(KeyCode::Tab));
        press(&mut app, key(KeyCode::Tab));
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("Ask billing beside its turn") && screen.contains("⏎ ask beside · a copy of its conversation answers, its turn goes on") && screen.contains("tab queue · esc cancel") && screen.contains("$0.48"), "{screen}");
        assert!(screen.contains("Queued, goes in when its turn ends:") && screen.contains("Asked beside its turn:"), "{screen}");
        assert!(screen.contains("Q why per line?") && screen.contains("A Rates differ per line.") && screen.contains("A being answered…"), "{screen}");
        press(&mut app, key(KeyCode::Up));
        press(&mut app, key(KeyCode::Up));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.picked == Some(1)), "↑ walks from the last side answer up into the queue");
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("b bring it back · it goes in as your message once its turn ends"), "{screen}");
        press(&mut app, key(KeyCode::Char('e')));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.picked == Some(1) && chat.editing.is_none()), "a side answer is not edited");
        press(&mut app, key(KeyCode::Up));
        let screen = render(&mut app, 120, 40).0.join("\n");
        assert!(screen.contains("e change · S steer now with what is queued · x drop"), "{screen}");
        press(&mut app, key(KeyCode::Esc));
        press(&mut app, key(KeyCode::Tab));
        assert!(matches!(&app.mode, Mode::Chat(chat) if chat.way == super::Way::Queue), "tab goes round to queueing again");
    }
}

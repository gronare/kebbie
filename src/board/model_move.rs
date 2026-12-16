use std::path::PathBuf;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use crate::agent_check::Move;
use crate::config::AgentUpdates;
use super::widgets::{Answer, GREEN, MAUVE, MUTED, RED, TEXT, answer_lines, bold, modal, style};
use super::{App, Mode, Page};

const WIDTH: u16 = 72;

// Where a move reads and writes: the check's record, the profiles' files and Codex's model list.
#[derive(Clone, Debug)]
pub(super) struct Places {
    pub(super) state: PathBuf,
    pub(super) profiles: PathBuf,
    pub(super) codex_home: PathBuf,
}

impl Places {
    pub(super) fn current() -> Option<Places> {
        Some(Places { state: crate::lead::state_dir().ok()?, profiles: crate::profiles::dir(), codex_home: crate::agent::codex::home()? })
    }
}

pub(super) struct Offer {
    moves: Vec<Move>,
    places: Places,
    choice: usize,
    outcome: Option<Vec<Result<String, String>>>,
}

impl Offer {
    fn to(&self) -> &str {
        self.moves.first().map_or("", |moved| moved.to.as_str())
    }
}

fn muted(text: impl Into<String>) -> Line<'static> {
    Line::from(Span::styled(text.into(), style(MUTED)))
}

pub(super) fn lines(offer: &Offer, width: usize) -> Vec<Line<'static>> {
    let to = offer.to().to_string();
    let mut lines = Vec::new();
    match &offer.outcome {
        Some(said) => {
            let failed = said.iter().any(Result::is_err);
            lines.push(Line::from(Span::styled(if failed { "✗ Not every profile moved".to_string() } else { format!("✓ Moved to {to}") }, bold(if failed { RED } else { GREEN }))));
            for line in said {
                lines.push(match line {
                    Ok(line) => Line::from(Span::styled(line.clone(), style(TEXT))),
                    Err(error) => Line::from(Span::styled(error.lines().next().unwrap_or_default().to_string(), style(RED))),
                });
            }
            lines.push(Line::default());
            lines.push(muted("Running tasks keep the model they started with."));
            lines.push(Line::default());
            lines.push(muted("any key closes"));
        }
        None => {
            lines.push(Line::from(Span::styled(format!("Move to {to}?"), bold(MAUVE))));
            lines.push(muted(format!("Codex puts {to} ahead of the model these profiles pin:")));
            lines.push(Line::default());
            for moved in &offer.moves {
                lines.push(Line::from(Span::styled(format!("  {}  {} → {to}", moved.profile, moved.from), style(TEXT))));
            }
            lines.push(Line::default());
            let answers = [Answer::new(&format!("Move them to {to}"), "writes the new model in each profile's file", ()), Answer::new("Not now", &format!("asked again when Codex puts a newer model than {to} ahead"), ())];
            answer_lines(&mut lines, &mut Vec::new(), &answers, offer.choice, width);
            lines.push(Line::default());
            lines.push(muted("Running tasks keep the model they started with."));
            lines.push(Line::default());
            lines.push(muted("↑ ↓ choose · ⏎ answer · esc ask later"));
        }
    }
    lines
}

pub(super) fn draw(frame: &mut Frame, app: &App) {
    if let Some(offer) = &app.model_offer {
        modal(frame, "codex model".to_string(), lines(offer, WIDTH as usize - 4), WIDTH);
    }
}

impl App {
    // The daily check's moves open the window once the board is idle; esc leaves them to the next board, "Not now" to a newer model, and notify to the notice alone.
    pub(super) fn offer_model_moves(&mut self, moves: Vec<Move>, places: Option<Places>) {
        let Some(places) = places else { return };
        let fresh = moves.iter().any(|moved| !self.model_later.contains(&moved.key()));
        let idle = matches!(self.mode, Mode::Normal) && matches!(self.page, Page::Work | Page::Backlog) && self.update.is_none() && self.agent_offer.is_none() && self.model_offer.is_none();
        if moves.is_empty() || !fresh || !idle || (self.agent_mode)() == AgentUpdates::Notify {
            return;
        }
        self.model_offer = Some(Offer { moves, places, choice: 0, outcome: None });
        self.mode = Mode::ModelMove;
    }

    pub(super) fn handle_model_move(&mut self, key: KeyEvent) {
        let Some(mut offer) = self.model_offer.take() else {
            self.mode = Mode::Normal;
            return;
        };
        self.mode = Mode::ModelMove;
        if offer.outcome.is_some() {
            self.mode = Mode::Normal;
            return;
        }
        match key.code {
            KeyCode::Up | KeyCode::Down => offer.choice = 1 - offer.choice,
            KeyCode::Enter if offer.choice == 0 => {
                let models = crate::agent::codex::cached_models(&offer.places.codex_home).unwrap_or_default();
                let said = crate::agent_check::move_profiles(&offer.places.profiles, &models, &offer.moves);
                if said.iter().any(Result::is_err) {
                    self.model_later.extend(offer.moves.iter().map(Move::key));
                }
                offer.outcome = Some(said);
            }
            KeyCode::Enter => {
                let _ = crate::agent_check::decline(&offer.places.state, &offer.moves);
                self.model_later.extend(offer.moves.iter().map(Move::key));
                self.mode = Mode::Normal;
                return;
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                self.model_later.extend(offer.moves.iter().map(Move::key));
                self.mode = Mode::Normal;
                return;
            }
            _ => {}
        }
        self.model_offer = Some(offer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::test_support::*;

    fn places(name: &str) -> Places {
        let dir = crate::sh::test_dir(name);
        let places = Places { state: dir.join("state"), profiles: dir.join("profiles"), codex_home: dir.join("codex") };
        for folder in [&places.state, &places.profiles, &places.codex_home] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(places.codex_home.join("models_cache.json"), crate::agent::codex::CACHE_FIXTURE).unwrap();
        std::fs::write(places.profiles.join("codex-review.toml"), "kind = \"review\"\nagent = \"codex\"\nmodel = \"gpt-6-astra\"\n").unwrap();
        places
    }

    fn moves() -> Vec<Move> {
        vec![Move { profile: "codex-review".to_string(), from: "gpt-6-astra".to_string(), to: "gpt-6.1-sol".to_string() }]
    }

    fn app() -> App {
        let mut app = test_app(Vec::new());
        app.agent_mode = std::sync::Arc::new(|| AgentUpdates::Ask);
        app
    }

    #[test]
    fn a_newer_codex_model_opens_a_window_that_moves_the_profiles_only_on_enter() {
        let places = places("model-move");
        let mut app = app();
        app.offer_model_moves(moves(), Some(places.clone()));
        assert!(matches!(app.mode, Mode::ModelMove));
        let shown = render(&mut app, 100, 30).0.join("\n");
        println!("--- codex model window ---\n{shown}");
        for line in ["╭ codex model ", "Move to gpt-6.1-sol?", "Codex puts gpt-6.1-sol ahead of the model these profiles pin:", "codex-review  gpt-6-astra → gpt-6.1-sol", "▌Move them to gpt-6.1-sol", "Not now", "Running tasks keep the model they started with.", "↑ ↓ choose · ⏎ answer · esc ask later"] {
            assert!(shown.contains(line), "{line:?} missing from:\n{shown}");
        }
        let file = places.profiles.join("codex-review.toml");
        assert!(std::fs::read_to_string(&file).unwrap().contains("gpt-6-astra"), "nothing moves before ⏎");
        press(&mut app, key(KeyCode::Enter));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "kind = \"review\"\nagent = \"codex\"\nmodel = \"gpt-6.1-sol\"\n");
        let shown = render(&mut app, 100, 30).0.join("\n");
        assert!(shown.contains("✓ Moved to gpt-6.1-sol") && shown.contains("codex-review: gpt-6-astra → gpt-6.1-sol"), "{shown}");
        press(&mut app, key(KeyCode::Char('x')));
        assert!(matches!(app.mode, Mode::Normal) && app.model_offer.is_none());
        let _ = std::fs::remove_dir_all(places.state.parent().unwrap());
    }

    #[test]
    fn not_now_is_kept_esc_lasts_the_board_and_notify_opens_no_window() {
        let places = places("model-move-no");
        let mut app = app();
        app.offer_model_moves(moves(), Some(places.clone()));
        press(&mut app, key(KeyCode::Down));
        press(&mut app, key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Normal));
        assert!(std::fs::read_to_string(places.profiles.join("codex-review.toml")).unwrap().contains("gpt-6-astra"), "Not now moves nothing");
        let profiles = crate::profiles::list_in(&places.profiles).0;
        assert!(crate::agent_check::model_offer(&places.state, &profiles).is_empty(), "Not now is kept past this board");
        let mut later = self::app();
        later.offer_model_moves(moves(), Some(places.clone()));
        press(&mut later, key(KeyCode::Esc));
        later.offer_model_moves(moves(), Some(places.clone()));
        assert!(matches!(later.mode, Mode::Normal), "esc asks again on the next board, not on the next snapshot");
        let mut busy = self::app();
        busy.page = Page::Settings;
        busy.offer_model_moves(moves(), Some(places.clone()));
        assert!(matches!(busy.mode, Mode::Normal), "never over the Settings page, whose keys would answer it");
        busy.page = Page::Work;
        busy.mode = Mode::Update;
        busy.offer_model_moves(moves(), Some(places.clone()));
        assert!(matches!(busy.mode, Mode::Update), "never over another window");
        let mut quiet = self::app();
        quiet.agent_mode = std::sync::Arc::new(|| AgentUpdates::Notify);
        quiet.offer_model_moves(moves(), Some(places.clone()));
        assert!(matches!(quiet.mode, Mode::Normal), "notify is the notice alone");
        let _ = std::fs::remove_dir_all(places.state.parent().unwrap());
    }

    #[test]
    fn a_move_that_fails_says_why_and_is_not_offered_again_on_this_board() {
        let places = places("model-move-fail");
        let mut app = app();
        let gone = vec![Move { profile: "nobody".to_string(), from: "gpt-6-astra".to_string(), to: "gpt-6.1-sol".to_string() }];
        app.offer_model_moves(gone.clone(), Some(places.clone()));
        press(&mut app, key(KeyCode::Enter));
        let shown = render(&mut app, 100, 30).0.join("\n");
        assert!(shown.contains("✗ Not every profile moved"), "{shown}");
        press(&mut app, key(KeyCode::Enter));
        app.offer_model_moves(gone, Some(places.clone()));
        assert!(matches!(app.mode, Mode::Normal), "the next snapshot does not open it again");
        let _ = std::fs::remove_dir_all(places.state.parent().unwrap());
    }
}

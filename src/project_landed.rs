use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// Why a card is forgotten: only work that landed is kept in its project, so a forget must say which it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leaving<'a> {
    Landed { onto: &'a str },
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Decided {
    pub text: String,
    pub by: String,
}

// A landed task's card as its project keeps it, its images beside it in the same folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Landed {
    pub address: String,
    pub title: String,
    pub at: u64,
    pub onto: String,
    pub headline: String,
    pub built: Vec<String>,
    pub decisions: Vec<Decided>,
}

const RECORD: &str = "card.json";

fn dir(state: &Path, project: &str) -> PathBuf {
    state.join("projects").join("landed").join(project)
}

fn plain(part: &str) -> bool {
    !part.is_empty() && !part.starts_with('.') && part.chars().all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | '.' | '@'))
}

// The card a project task signed off goes into its project's record before kebbie forgets it, with copies of its images, so what landed outlives the task.
pub fn keep(state: &Path, address: &str, onto: &str, now: u64) -> Option<PathBuf> {
    let project = crate::projects::answers_to(state, address)?;
    let card = crate::card::load(state, address)?;
    let base = dir(state, &project);
    let folder = (1..).map(|at| base.join(if at == 1 { format!("{now}-{address}") } else { format!("{now}-{address}-{at}") })).find(|folder| !folder.exists())?;
    crate::state::private_dir(&folder).ok()?;
    let mut taken: Vec<String> = Vec::new();
    let built = card.built.iter().map(|line| {
        let Some((alt, path)) = crate::card_images::image_in(line) else { return line.clone() };
        let file = Path::new(path);
        let Some(name) = file.file_name().map(|name| name.to_string_lossy().to_string()).filter(|_| file.is_file()) else { return line.clone() };
        let name = (1..).map(|at| if at == 1 { name.clone() } else { format!("{at}-{name}") }).find(|name| !taken.contains(name) && name != RECORD).unwrap_or(name);
        match fs::copy(file, folder.join(&name)) {
            Ok(_) => {
                taken.push(name.clone());
                format!("![{alt}]({name})")
            }
            Err(_) => line.clone(),
        }
    }).collect();
    let decisions = card.decisions.iter().filter(|decision| decision.replaced_by.is_none()).map(|decision| Decided { text: decision.text.clone(), by: decision.by.word().to_string() }).collect();
    let title = crate::status::kept_title(state, address).unwrap_or_default();
    let landed = Landed { address: address.to_string(), title, at: now, onto: onto.to_string(), headline: card.headline.clone(), built, decisions };
    crate::state::write(&folder.join(RECORD), serde_json::to_string_pretty(&landed).ok()?).ok()?;
    Some(folder)
}

// Every card a project kept, newest first, each with the name of its folder.
pub fn all(state: &Path, project: &str) -> Vec<(String, Landed)> {
    let mut found: Vec<(String, Landed)> = fs::read_dir(dir(state, project)).into_iter().flatten().flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().to_string();
            let landed: Landed = serde_json::from_str(&fs::read_to_string(entry.path().join(RECORD)).ok()?).ok()?;
            Some((id, landed))
        }).collect();
    found.sort_by(|a, b| b.1.at.cmp(&a.1.at).then_with(|| b.0.cmp(&a.0)));
    found
}

// An image the page asks for is served only from inside a kept card's own folder.
pub fn image(state: &Path, project: &str, id: &str, name: &str) -> Option<PathBuf> {
    [project, id, name].iter().all(|part| plain(part)).then_some(())?;
    (name != RECORD).then_some(())?;
    let file = dir(state, project).join(id).join(name);
    file.is_file().then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_landed::Leaving;

    fn sign_off(state: &Path, address: &str, built: Vec<String>) {
        let decision = crate::card::Decision { text: "Frakten visas i varukorgen".to_string(), by: crate::card::By::You, source: None, at: None, replaced_by: None, obstacle: None };
        let data = crate::card::Data { version: 1, changed_at: None, headline: "Varukorgen räknar frakt".to_string(), built, decisions: vec![decision], noticed: Vec::new(), recorded: Vec::new(), previous: None };
        crate::card::save(state, address, &data).unwrap();
    }

    #[test]
    fn a_landed_project_tasks_card_and_screenshots_outlive_the_forget() {
        let root = crate::sh::test_dir("project-landed");
        let (state, scratch) = (root.join("state"), root.join("scratch"));
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("cart.png"), "pixels").unwrap();
        crate::projects::join(&state, "cart@web", "shop").unwrap();
        let kept = crate::card_images::keep(&state, "cart@web", &scratch, &format!("![the cart]({})", scratch.join("cart.png").display()));
        sign_off(&state, "cart@web", vec!["The cart shows shipping.".to_string(), kept.text.clone()]);
        crate::projects::leave(&state, "cart@web");
        crate::report::forget_card_in(&state, "cart@web", Leaving::Landed { onto: "main" });
        assert!(crate::card::load(&state, "cart@web").is_none() && !crate::card_images::dir(&state, "cart@web").exists(), "the task's own card is gone");
        let landed = all(&state, "shop");
        assert_eq!(landed.len(), 1, "the project keeps what landed");
        let (id, card) = &landed[0];
        assert_eq!((card.headline.as_str(), card.onto.as_str(), card.decisions[0].by.as_str()), ("Varukorgen räknar frakt", "main", "you"));
        assert_eq!(card.built, ["The cart shows shipping.", "![the cart](cart.png)"]);
        assert_eq!(fs::read_to_string(image(&state, "shop", id, "cart.png").unwrap()).unwrap(), "pixels", "the screenshot is kept beside the card");
        assert_eq!((image(&state, "shop", id, "../x"), image(&state, "shop", id, RECORD), image(&state, "shop", "..", "cart.png")), (None, None, None), "the page reaches nothing outside a kept card's images");
        crate::report::forget_card_in(&state, "cart@web", Leaving::Landed { onto: "main" });
        assert_eq!(all(&state, "shop").len(), 1, "a second forget finds no card and keeps nothing twice");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dropped_task_or_one_outside_any_project_keeps_nothing() {
        let state = crate::sh::test_dir("project-landed-dropped");
        crate::projects::join(&state, "pay@web", "shop").unwrap();
        sign_off(&state, "pay@web", vec!["Pay.".to_string()]);
        crate::report::forget_card_in(&state, "pay@web", Leaving::Dropped);
        sign_off(&state, "solo@web", vec!["Solo.".to_string()]);
        crate::report::forget_card_in(&state, "solo@web", Leaving::Landed { onto: "main" });
        assert!(all(&state, "shop").is_empty() && crate::card::load(&state, "pay@web").is_none() && crate::card::load(&state, "solo@web").is_none());
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn every_forget_of_a_card_says_whether_its_work_landed() {
        let finish = include_str!("tasks/finish.rs");
        let close = &finish[finish.find("\npub(super) fn close_task(").unwrap()..];
        assert!(close[..close.find("\n}\n").unwrap()].contains("forget_closed(task_of(&slot), &repo, &state, leaving)"), "a close forgets the card as landed only when it built something");
        let push = include_str!("tasks/push.rs");
        assert_eq!(push.matches("forget_card_in(state, address, Leaving::Landed { onto: target })").count() + push.matches("forget_card_in(state, &address, Leaving::Landed { onto: branch })").count(), 2, "both pushes that forget a card keep it as landed");
    }
}

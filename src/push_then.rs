use std::fs;
use std::path::{Path, PathBuf};

use crate::actions::{Action, Answers, Work};
use crate::sh::Result;

pub struct Landed<'a> {
    pub repo: &'a Path,
    pub task: &'a str,
    pub sha: &'a str,
}

fn answers(landed: &Landed) -> Answers {
    let short = &landed.sha[..7.min(landed.sha.len())];
    let repo = crate::repo::name_of(landed.repo);
    [("sha", landed.sha), ("short", short), ("repo", repo.as_str()), ("task", landed.task)].into_iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

// The action a push.then target names, from the repo config of the repo it names.
fn find(target: &str) -> Result<(PathBuf, Action)> {
    let (repo, id) = target.split_once(':').ok_or_else(|| format!("{target} is not repo:action"))?;
    let path = crate::repo::locate(repo)?;
    let file = crate::config::repo_file(&path);
    let (actions, _) = crate::actions::load_from(&file);
    let action = actions.into_iter().find(|action| action.id == id).ok_or_else(|| format!("{} has no action {id}", crate::config::shown(&file)))?;
    Ok((path, action))
}

fn prompt(action: &Action, landed: &Landed, answers: &Answers) -> Result<String> {
    let Work::Task(template) = &action.work else {
        return Err(format!("{} is a script action, which runs only on your y on the Areas page; push.then starts task actions", action.title));
    };
    if let Some(missing) = action.asks.iter().find(|ask| crate::actions::answer(answers, ask).is_none()) {
        return Err(format!("{} asks for {{{missing}}}, which a push does not give; push.then fills {{sha}}, {{short}}, {{repo}} and {{task}}", action.title));
    }
    let short = &landed.sha[..7.min(landed.sha.len())];
    let from = crate::peers::address(landed.task, &crate::repo::name_of(landed.repo));
    Ok(format!("{}\n\nkebbie started this task on its own: the push of {from} landed {short} on {}'s default branch, and push.then in that repo's config names this action ({}).", crate::actions::render(template, answers)?, crate::repo::name_of(landed.repo), action.title))
}

fn marker(state: &Path, landed: &Landed, target: &str) -> PathBuf {
    let name = crate::tasks::slug(&format!("{} {target} {}", crate::repo::name_of(landed.repo), landed.sha)).unwrap_or_else(|_| landed.sha.to_string());
    state.join("push-then").join(name)
}

// Each target starts once per landed commit, whichever of CI green or an unwatched push gets here first.
fn claim(state: &Path, landed: &Landed, target: &str) -> bool {
    let file = marker(state, landed, target);
    file.parent().is_some_and(|dir| fs::create_dir_all(dir).is_ok()) && fs::OpenOptions::new().write(true).create_new(true).open(&file).is_ok()
}

pub type Starter<'a> = &'a mut dyn FnMut(&Path, &str, &str) -> Result<String>;

// Every push.then target of the landed repo, started once; each line says what started or why not.
pub fn run_in(state: &Path, landed: &Landed, targets: &[String], find: &dyn Fn(&str) -> Result<(PathBuf, Action)>, start: Starter) -> Vec<std::result::Result<String, String>> {
    let answers = answers(landed);
    let short = &landed.sha[..7.min(landed.sha.len())];
    targets.iter().filter(|target| claim(state, landed, target)).map(|target| {
        let (repo, action) = find(target).map_err(|error| format!("push.then {target} after {short}: {error}"))?;
        let prompt = prompt(&action, landed, &answers).map_err(|error| format!("push.then {target} after {short}: {error}"))?;
        let name = crate::tasks::slug(&format!("{} {short}", action.id)).map_err(|error| format!("push.then {target}: {error}"))?;
        start(&repo, &name, &prompt).map(|_| format!("{} ({target}) started as {} after {short} landed", action.title, crate::peers::address(&name, &crate::repo::name_of(&repo)))).map_err(|error| format!("push.then {target} after {short}: {error}"))
    }).collect()
}

// A push of a task landed on the repo's default branch: what the repo's push.then names starts now, and the lead hears it.
pub fn after(state: &Path, repo: &Path, task: &str, sha: &str) {
    let targets = match crate::config::resolve(Some(repo)) {
        Ok(loaded) => loaded.settings.push_then.value,
        Err(error) => {
            eprintln!("kebbie could not read push.then for {}: {error}", crate::repo::name_of(repo));
            return;
        }
    };
    if targets.is_empty() {
        return;
    }
    let landed = Landed { repo, task, sha };
    let mut start = |repo: &Path, name: &str, prompt: &str| crate::board::start_described(repo, name, prompt, None);
    for line in run_in(state, &landed, &targets, &find, &mut start) {
        let (kind, text) = match line {
            Ok(text) => (crate::messages::ToLead::TaskStarted, text),
            Err(error) => (crate::messages::ToLead::PushFailed, format!("{error}. Fix the action or push.then in the repo config; what it would do has not started.")),
        };
        if let Err(error) = crate::messages::to_lead_about(&crate::peers::address(task, &crate::repo::name_of(repo)), kind, &text) {
            eprintln!("Could not tell the lead: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kebbie-push-then-{}-{}", std::process::id(), crate::messages::new_id("t")));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn task_action(id: &str, prompt: &str, asks: &[&str]) -> Action {
        Action { id: id.to_string(), key: 'P', title: format!("Action {id}"), about: String::new(), asks: asks.iter().map(|ask| ask.to_string()).collect(), work: Work::Task(prompt.to_string()), then: Vec::new(), source: "ops.toml".to_string() }
    }

    #[test]
    fn a_landed_push_starts_each_action_push_then_names_once_with_the_pushed_commit_and_nothing_without_it() {
        let state = state();
        let sha = "4f2a9c1d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39";
        let landed = Landed { repo: Path::new("/code/hub"), task: "fix-login", sha };
        let find = |target: &str| match target {
            "hub-ops:pin-hub" => Ok((PathBuf::from("/code/hub-ops"), task_action("pin-hub", "Pin {repo} to {sha} and deploy it", &[]))),
            other => Err(format!("{other} is unknown")),
        };
        let started: std::cell::RefCell<Vec<(PathBuf, String, String)>> = std::cell::RefCell::new(Vec::new());
        let mut start = |repo: &Path, name: &str, prompt: &str| { started.borrow_mut().push((repo.to_path_buf(), name.to_string(), prompt.to_string())); Ok(String::new()) };
        let said = run_in(&state, &landed, &["hub-ops:pin-hub".to_string()], &find, &mut start);
        assert_eq!(said, [Ok("Action pin-hub (hub-ops:pin-hub) started as pin-hub-4f2a9c1@hub-ops after 4f2a9c1 landed".to_string())]);
        assert_eq!(started.borrow().len(), 1);
        let (repo, name, prompt) = started.borrow()[0].clone();
        assert_eq!((repo.as_path(), name.as_str()), (Path::new("/code/hub-ops"), "pin-hub-4f2a9c1"));
        assert!(prompt.starts_with(&format!("Pin hub to {sha} and deploy it\n\n")), "the action's words open the prompt, so they are its title: {prompt}");
        assert!(prompt.contains("fix-login@hub"), "{prompt}");
        assert!(run_in(&state, &landed, &["hub-ops:pin-hub".to_string()], &find, &mut start).is_empty(), "CI green after an unwatched push starts nothing twice");
        assert!(run_in(&state, &landed, &[], &find, &mut start).is_empty());
        assert_eq!(started.borrow().len(), 1);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_target_kebbie_cannot_start_on_its_own_says_why_and_starts_nothing() {
        let state = state();
        let landed = Landed { repo: Path::new("/code/hub"), task: "fix-login", sha: "4f2a9c1d8e7b" };
        let find = |target: &str| match target {
            "ops:release" => Ok((PathBuf::from("/code/ops"), Action { work: Work::Script(crate::actions::Script { bump: Vec::new(), run: vec!["make".to_string()], commit: None, tag: None, push: false }), ..task_action("release", "", &[]) })),
            "ops:asks" => Ok((PathBuf::from("/code/ops"), task_action("asks", "Bump to {version}", &["version"]))),
            other => Err(format!("{other} is unknown")),
        };
        let mut start = |_: &Path, _: &str, _: &str| -> Result<String> { panic!("nothing starts") };
        let said = run_in(&state, &landed, &["ops:release".to_string(), "ops:asks".to_string(), "ops:gone".to_string()], &find, &mut start);
        let errors: Vec<String> = said.into_iter().map(|line| line.unwrap_err()).collect();
        assert!(errors[0].contains("script action"), "{}", errors[0]);
        assert!(errors[1].contains("{version}"), "{}", errors[1]);
        assert!(errors[2].contains("ops:gone is unknown"), "{}", errors[2]);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn every_way_a_push_lands_on_the_default_branch_runs_push_then() {
        let ci = include_str!("ci.rs");
        for function in ["\nfn green(", "\nfn staged_without_ci("] {
            let body = &ci[ci.find(function).unwrap()..];
            assert!(body[..body.find("\n}\n").unwrap()].contains("push_then::after("), "CI green or no CI at all on a watched push: {function}");
        }
        let push = include_str!("tasks/push.rs");
        let deliver = &push[push.find("\npub(super) fn deliver(").unwrap()..];
        let unwatched = &deliver[deliver.find("Ci::Unwatched").unwrap()..];
        assert!(unwatched[..unwatched.find("\n    }").unwrap()].contains("push_then::after("), "a push kebbie does not watch has landed once it went");
    }
}

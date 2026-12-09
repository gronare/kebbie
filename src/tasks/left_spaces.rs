use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::herdr;
use crate::messages;
use crate::peers;
use crate::repo::name_of;
use super::finish::closing;
use super::pool::{same_path, slots};

pub(crate) const EVERY: u64 = 60;

#[derive(Debug, PartialEq)]
pub(super) struct Left {
    pub workspace: String,
    pub task: String,
    pub path: PathBuf,
}

// The task a Space belongs to is its agent's name, which kebbie starts it under, or else its label, which kebbie gives it.
fn task_in(space: &Value, agents: &[Value]) -> Option<String> {
    agents.iter().filter(|agent| crate::agent::Agent::of(agent).is_some() && agent["workspace_id"] == space["workspace_id"])
        .find_map(|agent| agent["name"].as_str().map(str::to_string))
        .or_else(|| space["label"].as_str().map(str::to_string))
}

// A Space on a free worktree whose task's end is on record outlived its task, so nothing it holds is anyone's; one with no such record may be a Claude kebbie knows nothing of, and stays.
pub(super) fn left_on(spaces: &[Value], agents: &[Value], free: &[PathBuf], ended: impl Fn(&str) -> bool) -> Vec<Left> {
    spaces.iter().filter_map(|space| {
        let path = PathBuf::from(space["worktree"]["checkout_path"].as_str()?);
        free.iter().any(|slot| same_path(slot, &path)).then_some(())?;
        let task = task_in(space, agents).filter(|task| ended(task))?;
        Some(Left { workspace: space["workspace_id"].as_str()?.to_string(), task, path })
    }).collect()
}

// A close under way still closes its own Space last, so a task being closed is not yet one that ended.
fn ended_in<'a>(state: &'a Path, repo: &Path, messages: &'a [messages::Message]) -> impl Fn(&str) -> bool + 'a {
    let repo = name_of(repo);
    move |task: &str| {
        let address = peers::address(task, &repo);
        messages.iter().any(|message| message.ended && message.to == address) && !closing(state, &address)
    }
}

pub(super) struct Closed {
    pub paths: Vec<PathBuf>,
    pub lines: Vec<String>,
}

// Closes every Space an ended task left on a free worktree of the repo; a herdr that does not answer leaves them for the next look.
pub(super) fn close_in(state: &Path, repo: &Path) -> Closed {
    let (Ok(spaces), Ok(agents)) = (herdr::workspaces(), herdr::agents()) else { return Closed { paths: Vec::new(), lines: Vec::new() } };
    close_listed(state, repo, &spaces, &agents, &messages::load_with_rotated_in(state))
}

// git is asked which worktrees are free only for a repo that has a Space an ended task's name is on.
fn close_listed(state: &Path, repo: &Path, spaces: &[Value], agents: &[Value], messages: &[messages::Message]) -> Closed {
    let ended = ended_in(state, repo, messages);
    let mut closed = Closed { paths: Vec::new(), lines: Vec::new() };
    let pooled: Vec<PathBuf> = spaces.iter().filter(|space| task_in(space, agents).is_some_and(|task| ended(&task)))
        .filter_map(|space| space["worktree"]["checkout_path"].as_str().map(PathBuf::from)).collect();
    if pooled.is_empty() {
        return closed;
    }
    let Ok(slots) = slots(repo) else { return closed };
    let free: Vec<PathBuf> = slots.into_iter().filter(|slot| slot.free).map(|slot| slot.path).collect();
    for left in left_on(spaces, agents, &free, ended) {
        let folder = name_of(&left.path);
        closed.lines.push(match herdr::close_workspace(&left.workspace) {
            Ok(()) => format!("closed the Space {} left on {folder}", left.task),
            Err(error) => format!("the Space {} left on {folder} did not close: {error}", left.task),
        });
        closed.paths.push(left.path);
    }
    closed
}

// The keeper's look over every repo with a Space on one of its linked worktrees.
pub(crate) fn tick(state: &Path) -> Vec<String> {
    let (Ok(spaces), Ok(agents)) = (herdr::workspaces(), herdr::agents()) else { return Vec::new() };
    let mut repos: Vec<PathBuf> = spaces.iter().filter(|space| space["worktree"]["is_linked_worktree"] == true || space["worktree"]["checkout_path"] != space["worktree"]["repo_root"])
        .filter_map(|space| space["worktree"]["repo_root"].as_str().map(PathBuf::from)).collect();
    repos.sort();
    repos.dedup();
    if repos.is_empty() {
        return Vec::new();
    }
    let messages = messages::load_with_rotated_in(state);
    repos.iter().flat_map(|repo| close_listed(state, repo, &spaces, &agents, &messages).lines).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn space(id: &str, label: &str, path: &str) -> Value {
        json!({ "workspace_id": id, "label": label, "worktree": { "checkout_path": path, "repo_root": "/r/app" } })
    }

    fn agent(name: &str, workspace: &str) -> Value {
        json!({ "name": name, "agent": "claude", "workspace_id": workspace })
    }

    #[test]
    fn a_space_an_ended_task_left_on_a_free_worktree_is_left_over_by_its_agents_name() {
        let spaces = [space("w1", "renamed title", "/r/wt1.app"), space("w2", "billing", "/r/wt2.app"), space("w3", "lead", "/r/app")];
        let agents = [agent("search", "w1"), agent("billing", "w2")];
        let free = [PathBuf::from("/r/wt1.app"), PathBuf::from("/r/wt2.app")];
        let left = left_on(&spaces, &agents, &free, |task| task == "search");
        assert_eq!(left, vec![Left { workspace: "w1".to_string(), task: "search".to_string(), path: PathBuf::from("/r/wt1.app") }], "billing has no end on record, and the main checkout is no free worktree");
    }

    #[test]
    fn a_space_whose_claude_is_gone_is_known_by_its_label() {
        let left = left_on(&[space("w1", "search", "/r/wt1.app")], &[], &[PathBuf::from("/r/wt1.app")], |task| task == "search");
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn a_space_on_a_worktree_a_task_holds_is_never_left_over() {
        let left = left_on(&[space("w1", "search", "/r/wt1.app")], &[agent("search", "w1")], &[], |_| true);
        assert!(left.is_empty());
    }

    #[test]
    fn a_task_ended_once_its_end_is_on_record() {
        let state = std::env::temp_dir().join(format!("kebbie-left-spaces-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        messages::log_end_in(&state, "search", "app", "done", None, None).unwrap();
        let loaded = messages::load_with_rotated_in(&state);
        let ended = ended_in(&state, Path::new("/r/app"), &loaded);
        assert!(ended("search") && !ended("billing"));
        let _ = std::fs::remove_dir_all(&state);
    }
}

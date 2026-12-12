use std::path::{Path, PathBuf};

use crate::config;
use crate::herdr;
use crate::repo;
use crate::sh::Result;

pub const USAGE: &str = "kebbie server starts your worktree's dev server in the server tab of your Space, as the board's w does; kebbie server --stop stops it";

// A tab of that name from an earlier run, with its shell back at the prompt, gets reused.
fn idle_tab_pane(workspace: &str, label: &str) -> Option<String> {
    tab_panes(workspace, label)?.into_iter().find(|pane| matches!(herdr::foreground(pane), Ok(None)))
}

pub fn busy_tab_pane(workspace: &str, label: &str) -> Option<String> {
    tab_panes(workspace, label)?.into_iter().find(|pane| matches!(herdr::foreground(pane), Ok(Some(_))))
}

fn tab_panes(workspace: &str, label: &str) -> Option<Vec<String>> {
    let tabs: Vec<String> = herdr::tabs_in(workspace).ok()?.into_iter()
        .filter(|tab| tab["label"] == label).filter_map(|tab| tab["tab_id"].as_str().map(str::to_string)).collect();
    Some(herdr::panes_in(workspace).ok()?.into_iter()
        .filter(|pane| pane["tab_id"].as_str().is_some_and(|tab| tabs.iter().any(|candidate| candidate == tab)))
        .filter_map(|pane| pane["pane_id"].as_str().map(str::to_string))
        .collect())
}

// export rather than a PORT= prefix, so the port reaches every part of a compound command; bash, zsh and fish all take it.
pub fn with_port(command: &str, port: Option<u16>) -> String {
    port.map_or_else(|| command.to_string(), |port| format!("export PORT={port}; {command}"))
}

pub fn start(workspace: &str, worktree: &Path, tab: &str, command: &str, port: Option<u16>) -> Result<()> {
    idle_tab_pane(workspace, tab).map(Ok).unwrap_or_else(|| herdr::create_tab(workspace, worktree, tab))
        .and_then(|pane| herdr::run_in_pane(&pane, &with_port(command, port)))
}

pub fn stop(pane: &str) -> Result<()> {
    herdr::send_keys(pane, &["ctrl+c"])
}

struct Place {
    me: String,
    worktree: PathBuf,
    repo: PathBuf,
    settings: config::Settings,
}

fn place(cwd: &Path) -> Result<Place> {
    let me = crate::peers::me(cwd).filter(|me| me != crate::status::LEAD_LABEL)
        .ok_or_else(|| crate::peers::not_its_session(cwd).unwrap_or_else(|| format!("kebbie server runs in a task's worktree. {USAGE}")))?;
    let worktree = crate::verify_weigh::worktree_of(cwd).map_err(|_| format!("{me}: kebbie server runs in the task's worktree"))?;
    let repo = repo::main_checkout(&worktree)?;
    let settings = config::resolve(Some(&repo))?.settings;
    Ok(Place { me, worktree, repo, settings })
}

fn place_of(address: &str) -> Result<Place> {
    let (task, place) = address.split_once('@').ok_or_else(|| format!("{address} names no repo"))?;
    let repo = repo::pooled_checkouts().into_iter().find(|repo| repo::name_of(repo) == place).ok_or_else(|| format!("No repo {place} on this machine"))?;
    place_in(repo, task, address)
}

fn place_in(repo: PathBuf, task: &str, address: &str) -> Result<Place> {
    let worktree = crate::tasks::find_task(&repo, Some(task), &repo)?.path;
    let settings = config::resolve(Some(&repo))?.settings;
    Ok(Place { me: address.to_string(), worktree, repo, settings })
}

pub fn unset(repo: &Path) -> String {
    let name = repo.file_name().map_or_else(|| repo.display().to_string(), |name| name.to_string_lossy().into_owned());
    format!("{name} has no dev server: worktree.dev_server is not set for it (kebbie config shows where). Ask the user with kebbie ask whether to set it, naming the command that starts the repo's dev server; once it is set, kebbie server starts it")
}

struct Server {
    workspace: String,
    tab: String,
    at: String,
    running: Option<String>,
}

fn server(worktree: &Path, repo: &Path, settings: &config::Settings) -> Result<Server> {
    let workspace = herdr::workspace_for(worktree)?.ok_or_else(|| format!("No Space is open for {}: kebbie server starts the dev server in a tab of your task's Space", worktree.display()))?;
    let tab = settings.server_name.value.clone();
    let running = busy_tab_pane(&workspace, &tab);
    let at = config::dev_url(settings.dev_url.value.as_deref(), repo, worktree).map(|url| format!(" at {url}")).unwrap_or_default();
    Ok(Server { workspace, tab, at, running })
}

fn launch(worktree: &Path, server: &Server, command: &str) -> Result<String> {
    let Server { workspace, tab, at, running } = server;
    if running.is_some() {
        return Ok(format!("The dev server already runs{at}, in the {tab} tab of your Space"));
    }
    let port = repo::worktree_port(worktree);
    start(workspace, worktree, tab, command, port)?;
    let on = port.map(|port| format!(" on port {port}")).unwrap_or_default();
    Ok(format!("Started the dev server{on}{at} with {command}, in the {tab} tab of your Space; kebbie server --stop stops it"))
}

pub fn command(cwd: &Path, stopping: bool) -> Result<String> {
    let Place { me, worktree, repo, settings } = place(cwd)?;
    let found = server(&worktree, &repo, &settings)?;
    if stopping {
        return match &found.running {
            Some(pane) => stop(pane).map(|_| format!("Stopping the dev server in the {} tab of your Space", found.tab)),
            None => Ok("The dev server is not running".to_string()),
        };
    }
    let command = config::setup_command_in(settings.dev_server.value.clone(), &repo).ok_or_else(|| unset(&repo))?;
    if found.running.is_none() && repo::sandboxed_worktree(&worktree) {
        crate::kebbie_questions::ask_serve(&crate::lead::state_dir()?, &me, &format!("{me} asks to start its dev server with {command}, which runs its worktree's own code outside its sandbox. Start it?"))?;
        return Ok(format!("Asked the user on your row whether to start the dev server with {command}: your task is sandboxed and the server runs outside the sandbox, so it starts on their Start. Their answer reaches you as a message from kebbie; go on meanwhile with work that needs no server."));
    }
    launch(&worktree, &found, &command)
}

// The user's Start on a sandboxed task's question: the server that task asked for, started from outside its sandbox.
pub fn serve(address: &str) -> Result<String> {
    let Place { worktree, repo, settings, .. } = place_of(address)?;
    let command = config::setup_command_in(settings.dev_server.value.clone(), &repo).ok_or_else(|| unset(&repo))?;
    launch(&worktree, &server(&worktree, &repo, &settings)?, &command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_reaches_every_part_of_the_command() {
        assert_eq!(with_port("bin/dev", Some(3002)), "export PORT=3002; bin/dev");
        assert_eq!(with_port("bin/dev", None), "bin/dev");
    }

    #[test]
    fn a_repo_without_a_dev_server_sends_the_task_to_the_user_for_one() {
        let said = unset(Path::new("/src/shop"));
        assert!(said.starts_with("shop has no dev server") && said.contains("kebbie ask") && said.contains("worktree.dev_server"), "{said}");
    }

    #[test]
    fn the_users_start_finds_the_worktree_of_the_task_that_asked() {
        let (dir, _origin, slot, _) = crate::tasks::test_support::task_with_a_commit("provsida");
        let address = crate::peers::me(&slot.path).unwrap();
        let found = place_in(dir.clone(), "provsida", &address).unwrap();
        assert_eq!((found.worktree, found.me), (slot.path.clone(), address.clone()));
        let nested = slot.path.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        repo::git(&nested, &["init", "--quiet"]).unwrap();
        assert!(place(&nested).is_err(), "a repo the task made inside its worktree is not its worktree");
        std::fs::create_dir_all(slot.path.join("src")).unwrap();
        assert_eq!(place(&slot.path.join("src")).unwrap().worktree, slot.path, "a folder inside the worktree is the worktree");
        assert!(place_of("nobody@nowhere").err().is_some_and(|error| error.contains("No repo nowhere")));
    }

    #[test]
    fn the_command_refuses_outside_a_task() {
        let dir = std::env::temp_dir().join(format!("kebbie-server-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let refused = command(&dir, false).unwrap_err();
        assert!(refused.contains("kebbie server") && !refused.contains("Started"), "{refused}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::config;
use crate::herdr;
use crate::lead::state_dir;
use crate::repo::{ahead_behind, branch_exists, changed_count, default_branch, git, git_writing, is_clean, main_checkout, name_of, setup_line, slot_number, slot_path, worktree_port, worktrees};
use crate::sh::Result;
use super::launch::{clear_tmp, open_space};
use super::{fast_forward_main, fetch, slug};

// Git is the only state: a slot on a task branch is busy; a clean detached or wt<N> slot is free, and one whose status git cannot read is busy, so it never fails the list.
pub struct Slot {
    pub number: usize,
    pub path: PathBuf,
    pub task: Option<String>,
    pub free: bool,
    pub head: Option<String>,
}

pub fn slots(repo: &Path) -> Result<Vec<Slot>> {
    listed(repo, true)
}

// The slots on a task's branch, which are never free, without reading whether each placeholder is clean.
pub fn task_slots(repo: &Path) -> Result<Vec<Slot>> {
    Ok(listed(repo, false)?.into_iter().filter(|slot| slot.task.is_some()).collect())
}

fn listed(repo: &Path, read_free: bool) -> Result<Vec<Slot>> {
    let mut list = Vec::new();
    let all = worktrees(repo)?;
    let checked_out: HashSet<&str> = all.iter().filter_map(|worktree| worktree.branch.as_deref()).collect();
    for worktree in &all {
        let Some(number) = slot_number(repo, &worktree.path) else { continue };
        if !worktree.path.exists() {
            continue;
        }
        let placeholder = worktree.branch.as_deref().is_none_or(|branch| branch == format!("wt{number}"));
        // A release that did not remove its record leaves it behind, and the slot may hold another task since; with its branch gone, only a live session keeps it.
        let record = recorded_task(&worktree.path).filter(|task| {
            let live = worktree.branch.as_deref() == Some(task.as_str()) || branch_exists(repo, task) || super::launch::has_session(task, repo);
            if !live && let Some(file) = task_record(&worktree.path) {
                let _ = std::fs::remove_file(file);
            }
            live
        });
        let recorded = record.clone().filter(|task| worktree.branch.as_deref() != Some(task.as_str()) && !checked_out.contains(task.as_str()));
        let task = recorded.or_else(|| if placeholder { None } else { worktree.branch.clone() });
        if let (None, Some(task), Some(file)) = (&record, &task, task_record(&worktree.path).filter(|file| !file.exists())) {
            let _ = std::fs::write(file, task);
        }
        let free = task.is_none() && read_free && is_clean(&worktree.path).unwrap_or(false);
        list.push(Slot { number, path: worktree.path.clone(), task, free, head: worktree.head.clone() });
    }
    list.sort_by_key(|slot| slot.number);
    Ok(list)
}

pub fn find_task(repo: &Path, name: Option<&str>, cwd: &Path) -> Result<Slot> {
    let wanted = name.map(slug).transpose()?;
    let found = task_slots(repo)?.into_iter().find(|slot| match &wanted {
        Some(task) => slot.task.as_ref() == Some(task),
        None => slot.task.is_some() && cwd.starts_with(&slot.path),
    });
    found.ok_or_else(|| match name {
        Some(name) => format!("No task \"{name}\" in {}'s worktrees", name_of(repo)),
        None => "Not inside a task's worktree; name the task".to_string(),
    })
}

// The task a slot was claimed for, so a task whose worktree is on another commit or branch stays that task while its own branch is checked out nowhere.
pub(super) fn task_record(path: &Path) -> Option<PathBuf> {
    crate::repo::git_dir_of(path).map(|git_dir| git_dir.join("kebbie-task"))
}

fn recorded_task(path: &Path) -> Option<String> {
    std::fs::read_to_string(task_record(path)?).ok().map(|text| text.trim().to_string()).filter(|task| !task.is_empty())
}

pub fn task_of(slot: &Slot) -> &str {
    slot.task.as_deref().unwrap_or_default()
}

pub(super) fn create_slot(repo: &Path, upstream: &str) -> Result<Slot> {
    let taken: HashSet<usize> = worktrees(repo)?.iter().filter_map(|worktree| slot_number(repo, &worktree.path)).collect();
    let mut number = 1;
    while taken.contains(&number) || slot_path(repo, number).exists() {
        number += 1;
    }
    let path = slot_path(repo, number);
    git(repo, &["worktree", "add", "--detach", &path.to_string_lossy(), &crate::repo::tracking(upstream)])?;
    if let Some(git_dir) = crate::repo::git_dir_of(&path) {
        crate::sandbox::deny_new_slot(&crate::lead::roles_dir()?, &name_of(repo), &git_dir.canonicalize().unwrap_or(git_dir))?;
    }
    Ok(Slot { number, path, task: None, free: true, head: None })
}

pub fn list(cwd: &Path) -> Result<Vec<Value>> {
    let repo = main_checkout(cwd)?;
    let upstream = default_branch(&repo)?;
    let template = config::resolve(Some(&repo)).ok().and_then(|loaded| loaded.settings.dev_url.value);
    slots(&repo)?.into_iter().map(|slot| {
        let (ahead, behind) = ahead_behind(&slot.path, &upstream)?;
        Ok(json!({
            "slot": name_of(&slot.path),
            "path": slot.path,
            "task": slot.task,
            "free": slot.free,
            "changed": changed_count(&slot.path)?,
            "setup": setup_line(&slot.path),
            "ahead": ahead,
            "behind": behind,
            "port": worktree_port(&slot.path),
            "url": config::dev_url(template.as_deref(), &repo, &slot.path),
        }))
    }).collect()
}

// -D because callers have already checked the commits are on upstream; git's -d checks the main checkout's local branch, which is still behind right after a push.
pub(super) fn release(repo: &Path, slot: &Slot, upstream: &str) -> Result<Option<String>> {
    let command = config::resolve(Some(repo)).ok().and_then(|loaded| loaded.settings.release_command.value);
    let freed = release_with(repo, slot, upstream, &build_folders(repo), command, crate::repo::sandboxed_worktree(&slot.path))?;
    crate::lead::forget_roles(&crate::peers::address(task_of(slot), &name_of(repo)));
    Ok(freed)
}

pub(super) fn build_folders(repo: &Path) -> Vec<String> {
    config::resolve(Some(repo)).map(|loaded| loaded.settings.clean_on_release.value).unwrap_or_else(|_| vec!["target".to_string()])
}

// The build output and the landed agent worktrees go once the task's work is on upstream; the line says what went and which agent worktrees stayed.
fn tidy(repo: &Path, worktree: &Path, upstream: &str, folders: &[String]) -> Option<String> {
    tidied(repo, upstream, clean_build_output(worktree, folders), Vec::new())
}

// A pushed task whose session stays open may still build, so its build output stays then, until the close removes it; what may go is worked out before the check, so nothing slow sits between the check and the removal.
pub(super) fn tidy_open(repo: &Path, worktree: &Path, address: &str, upstream: &str, folders: &[String], procs: &Path) -> Option<String> {
    sweep_aside(worktree);
    let output = removable(worktree, folders);
    let why = if crate::disk_trim::building_in(&crate::builds::current(), address) {
        Some("its task builds there")
    } else if !procs.is_dir() {
        Some("kebbie cannot see what runs there")
    } else {
        crate::disk_trim::in_use(worktree, false, procs).then_some("a program runs in the worktree")
    };
    match why {
        Some(why) => tidied(repo, upstream, Vec::new(), output.iter().map(|folder| format!("{folder}/ ({why})")).collect()),
        None => tidied(repo, upstream, remove(worktree, output), Vec::new()),
    }
}

fn tidied(repo: &Path, upstream: &str, output: Vec<(String, u64)>, mut kept: Vec<String>) -> Option<String> {
    let mut removed: Vec<(String, u64)> = output.into_iter().map(|(folder, bytes)| (format!("{folder}/"), bytes)).collect();
    let (agents, stayed) = super::agent_worktrees::clean(repo, upstream);
    removed.extend(agents);
    kept.extend(stayed);
    let went = (!removed.is_empty()).then(|| format!("removed {}", removed.iter().map(|(what, bytes)| format!("{what} ({})", size(*bytes))).collect::<Vec<_>>().join(", ")));
    let stayed = (!kept.is_empty()).then(|| format!("kept {}", kept.join(", ")));
    let said: Vec<String> = went.into_iter().chain(stayed).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

// The worktree is back on upstream before the release command runs, so the repo's own version of it runs and never one the task changed; in a sandboxed worktree a program path git does not track as upstream has it is not run at all.
pub(super) fn release_with(repo: &Path, slot: &Slot, upstream: &str, folders: &[String], command: Option<String>, sandboxed: bool) -> Result<Option<String>> {
    let stopped = stop_programs(&slot.path, std::path::Path::new("/proc"));
    let on = git(&slot.path, &["branch", "--show-current"]).unwrap_or_default();
    let claimed = task_record(&slot.path).and_then(|record| record.metadata().ok()?.modified().ok());
    git_writing(&slot.path, &["switch", "--quiet", "--detach", &crate::repo::tracking(upstream)])?;
    let ran = config::setup_command_in(command, &slot.path).map(|command| match foreign_program(&command, &slot.path).filter(|_| sandboxed) {
        Some(program) => format!("{command} not run: {program} is not {upstream}'s own"),
        None => run_release(&command, &slot.path, RELEASE_CEILING),
    });
    clear_tmp(&slot.path);
    if let Some(record) = task_record(&slot.path)
        && let Err(error) = std::fs::remove_file(&record)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!("{} could not be removed, so the slot would still read as {}: {error}", record.display(), task_of(slot)));
    }
    let default = upstream.split_once('/').map_or(upstream, |(_, branch)| branch);
    let mine = |branch: &str| !branch.is_empty() && branch != default && branch != format!("wt{}", slot.number) && branch_exists(repo, branch);
    let task = task_of(slot);
    let mut kept = None;
    if mine(task) {
        // Closing checked only the commit the worktree was on, so a task branch it had left may hold commits found nowhere else.
        match (on != task).then(|| super::finish::unlanded(repo, upstream, task)) {
            Some(Ok(missing)) if !missing.is_empty() => kept = Some(format!("kept branch {task}, which has {} not on {default}", crate::board::widgets::plural(missing.len(), "commit"))),
            Some(Err(error)) => kept = Some(format!("kept branch {task}, as its commits could not be compared with {default}: {error}")),
            _ => kept = deleted(repo, task),
        }
    }
    // The slot may be on a branch the user had before the task, with commits only there; only one created since the slot was claimed is the task's.
    if on != task && mine(&on) && claimed.is_some_and(|claimed| created_since(repo, &on, claimed)) {
        kept = kept.into_iter().chain(deleted(repo, &on)).reduce(|one, other| format!("{one}; {other}"));
    }
    let freed = tidy(repo, &slot.path, upstream, folders);
    let said: Vec<String> = stopped.into_iter().chain(ran).chain(kept).chain(freed).collect();
    Ok((!said.is_empty()).then(|| said.join("; ")))
}

// What the task started goes before its worktree is switched back, so no server keeps a port, a file or the temp folder the next task gets.
pub(super) fn stop_programs(worktree: &Path, procs: &Path) -> Option<String> {
    let tmp = super::launch::task_tmp(worktree).ok()?;
    crate::task_processes::stop_in(procs, worktree, &tmp, &std::collections::HashSet::new())
}

// The slot is free by now, so a branch that will not go is said in the freed line and never fails the release.
fn deleted(repo: &Path, branch: &str) -> Option<String> {
    git(repo, &["branch", "-D", branch]).err().map(|error| format!("kept branch {branch}, as git could not delete it: {error}"))
}

fn created_since(repo: &Path, branch: &str, since: std::time::SystemTime) -> bool {
    let since = since.duration_since(std::time::UNIX_EPOCH).map_or(u64::MAX, |since| since.as_secs());
    // A reflog expires, and its oldest entry left may then be a commit on a branch the user had long before; only its creation line dates it.
    let reflog = git(repo, &["reflog", "show", "--date=unix", "--format=%gd%x09%gs", &format!("refs/heads/{branch}")]).unwrap_or_default();
    let created = reflog.lines().last().and_then(|oldest| oldest.split_once('\t')).filter(|(_, subject)| subject.starts_with("branch: Created from")).and_then(|(at, _)| at.rsplit_once('{')?.1.trim_end_matches('}').parse::<u64>().ok());
    created.is_some_and(|created| created >= since)
}

fn foreign_program(command: &str, worktree: &Path) -> Option<String> {
    let program = command.split_whitespace().next().filter(|program| program.contains('/'))?;
    let tracked = git(worktree, &["ls-files", "--error-unmatch", "--", program]).is_ok();
    let unchanged = git(worktree, &["status", "--porcelain", "--ignored", "--", program]).is_ok_and(|status| status.is_empty());
    (!tracked || !unchanged).then(|| program.to_string())
}

const RELEASE_CEILING: std::time::Duration = std::time::Duration::from_secs(120);

// What the release command did, for the freed line; a failure is said there and never stops the release.
pub(super) fn run_release(command: &str, worktree: &Path, ceiling: std::time::Duration) -> String {
    let mut shell = std::process::Command::new("sh");
    shell.args(["-c", command]).current_dir(worktree);
    match crate::sh::output_with_timeout(shell, ceiling) {
        Ok(Some(done)) if done.code == Some(0) => format!("ran {command}"),
        Ok(Some(done)) => {
            let why = done.stderr.lines().chain(done.stdout.lines()).rfind(|line| !line.trim().is_empty()).map_or(String::new(), |line| format!(": {}", line.trim()));
            let exit = done.code.map_or("a signal".to_string(), |code| format!("exit {code}"));
            format!("{command} failed ({exit}){why}")
        }
        Ok(None) => format!("{command} stopped after {} s", ceiling.as_secs()),
        Err(error) => format!("{command} did not start: {error}"),
    }
}

// Only output git ignores and tracks nothing in is removed, and target only in a Rust worktree; a symlink is never followed.
pub(crate) fn clean_build_output(worktree: &Path, folders: &[String]) -> Vec<(String, u64)> {
    sweep_aside(worktree);
    remove(worktree, removable(worktree, folders))
}

const ASIDE: &str = "kebbie-removed.";

// A removal cut off after its rename leaves gigabytes in the worktree's git folder, where nothing else looks for them, so every cleanup begins by finishing it.
fn sweep_aside(worktree: &Path) {
    let Some(entries) = crate::repo::git_dir_of(worktree).and_then(|own| std::fs::read_dir(own).ok()) else { return };
    for entry in entries.flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(ASIDE)) {
        let _ = std::fs::remove_dir_all(entry.path());
    }
}

fn removable(worktree: &Path, folders: &[String]) -> Vec<String> {
    folders.iter().filter(|folder| {
        if !std::fs::symlink_metadata(worktree.join(folder)).is_ok_and(|meta| meta.is_dir()) || (*folder == "target" && !worktree.join("Cargo.toml").is_file()) {
            return false;
        }
        let tracked = git(worktree, &["ls-files", "--", folder]).map(|files| !files.is_empty()).unwrap_or(true);
        !tracked && crate::sh::succeeds("git", &["check-ignore", "--quiet", &format!("{folder}/")], Some(worktree))
    }).cloned().collect()
}

// Each folder leaves the worktree in one rename into the worktree's git folder before the slow deletion, so a build that starts meanwhile makes a folder of its own; on another disk, where it cannot be renamed, it is deleted in place.
fn remove(worktree: &Path, folders: Vec<String>) -> Vec<(String, u64)> {
    let own = crate::repo::git_dir_of(worktree);
    let moved: Vec<(String, PathBuf)> = folders.into_iter().enumerate().map(|(at, folder)| {
        let path = worktree.join(&folder);
        let gone = own.as_ref().map(|own| own.join(format!("{ASIDE}{at}"))).filter(|gone| std::fs::rename(&path, gone).is_ok());
        (folder, gone.unwrap_or(path))
    }).collect();
    moved.into_iter().filter_map(|(folder, path)| {
        let bytes = bytes_in(&path);
        std::fs::remove_dir_all(&path).is_ok().then_some((folder, bytes))
    }).collect()
}

pub(crate) fn bytes_in(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    entries.flatten().map(|entry| match entry.metadata() {
        Ok(meta) if meta.is_dir() => bytes_in(&entry.path()),
        Ok(meta) => meta.len(),
        Err(_) => 0,
    }).sum()
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn stash_index(repo: &Path, message: &str) -> Result<Option<usize>> {
    Ok(git(repo, &["stash", "list", "--format=%gs"])?.lines().position(|line| line.ends_with(message)))
}

// Held from finding a free slot until the new task's branch is on it, so two starts of one repo never take the same slot.
pub(super) struct SlotLock(std::fs::File);

impl SlotLock {
    pub(super) fn take(repo: &Path) -> Result<SlotLock> {
        use std::os::fd::AsRawFd;
        let lock = PathBuf::from(git(repo, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?).join("kebbie-slots.lock");
        let file = crate::state::append_to(&lock).map_err(|error| format!("{}: {error}", lock.display()))?;
        // SAFETY: flock on a descriptor this File owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(format!("{}: {}", lock.display(), std::io::Error::last_os_error()));
        }
        Ok(SlotLock(file))
    }
}

impl Drop for SlotLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

// A free slot, or a new one, with `onto` putting the task's branch on it before another start may look; a Space an ended task left on a free slot closes first, so its Claude does not keep the slot from being reused.
pub(super) fn claim_slot(repo: &Path, upstream: &str, task: &str, onto: impl FnOnce(&Slot) -> Result<()>) -> Result<Slot> {
    let left = state_dir().map(|state| super::left_spaces::close_in(&state, repo).paths).unwrap_or_default();
    claim_slot_beside(repo, upstream, task, &beside_left(agent_worktrees(), &left), onto)
}

// herdr may list a Space a moment after it closed, so a slot whose leftover Space was just closed is never counted busy by it; the claim's own look then waits it out.
fn beside_left(agents_in: Vec<PathBuf>, left: &[PathBuf]) -> Vec<PathBuf> {
    agents_in.into_iter().filter(|path| !left.iter().any(|left| same_path(left, path))).collect()
}

// The worktrees whose herdr Space runs an agent; a herdr that does not answer has no Space to reuse, so it names none.
fn agent_worktrees() -> Vec<PathBuf> {
    let (Ok(spaces), Ok(agents)) = (herdr::workspaces(), herdr::agents()) else { return Vec::new() };
    worktrees_running_agents(&spaces, &agents)
}

fn worktrees_running_agents(spaces: &[Value], agents: &[Value]) -> Vec<PathBuf> {
    spaces.iter().filter(|space| agents.iter().any(|agent| crate::agent::Agent::of(agent).is_some() && agent["workspace_id"] == space["workspace_id"]))
        .filter_map(|space| space["worktree"]["checkout_path"].as_str().map(PathBuf::from)).collect()
}

pub(super) fn same_path(one: &Path, other: &Path) -> bool {
    one == other || one.canonicalize().is_ok_and(|one| other.canonicalize().is_ok_and(|other| one == other))
}

// A clean detached slot with an agent in its Space is a task kebbie has no record of, and herdr would hand the new task its busy pane.
fn claim_slot_beside(repo: &Path, upstream: &str, task: &str, agents_in: &[PathBuf], onto: impl FnOnce(&Slot) -> Result<()>) -> Result<Slot> {
    let _alone = SlotLock::take(repo)?;
    let slot = match slots(repo)?.into_iter().find(|slot| slot.free && !agents_in.iter().any(|agent| same_path(agent, &slot.path))) {
        Some(slot) => slot,
        None => create_slot(repo, upstream)?,
    };
    onto(&slot)?;
    if let Some(record) = task_record(&slot.path) {
        let _ = std::fs::write(record, task);
    }
    Ok(slot)
}

pub fn move_work(cwd: &Path, name: &str, files: &[String], pane: Option<&str>, focus: bool) -> Result<String> {
    let repo = main_checkout(cwd)?;
    let task = slug(name)?;
    let config::Settings { setup_skill, setup_command, .. } = config::resolve(Some(&repo))?.settings;
    let prepare = config::setup_command_in(setup_command.value, &repo).map_or(String::new(), |command| format!(", which prepares it with {command}"));
    if slots(&repo)?.iter().any(|slot| slot.task.as_deref() == Some(task.as_str())) {
        return Err(format!("{task} already has a worktree; use kebbie start {task} to go there"));
    }
    fetch(&repo)?;
    let upstream = default_branch(&repo)?;
    let local = upstream.trim_start_matches("origin/");
    let current = git(&repo, &["branch", "--show-current"])?;
    let existing = branch_exists(&repo, &task);
    let staged = super::stage::load(&state_dir()?, &repo);
    if !existing && !staged.is_empty() {
        let tasks: Vec<String> = staged.into_iter().map(|entry| entry.task).collect();
        return Err(format!("{} on local {local}, and kebbie move would take their commits along; push {local}, or take them off with kebbie try --off, first", super::and_list(&tasks).to_string() + if tasks.len() == 1 { " is staged" } else { " are staged" }));
    }
    if !existing && current != local {
        return Err(format!("The main checkout is on {current}, not {local}; to move that work, use its branch name: kebbie move {current}"));
    }

    let message = format!("kebbie move {task}");
    if !files.is_empty() {
        let mut args = vec!["stash", "push", "--include-untracked", "--message", message.as_str(), "--"];
        args.extend(files.iter().map(String::as_str));
        git_writing(&repo, &args)?;
    }
    let stashed = |error: String| -> String {
        if files.is_empty() { error } else { format!("{error}\nThe moved files are kept in the stash \"{message}\" (git stash list).") }
    };

    if existing && current == task {
        git_writing(&repo, &["switch", "--quiet", local]).map_err(stashed)?;
    } else if !existing {
        git(&repo, &["branch", &task]).map_err(stashed)?;
        if ahead_behind(&repo, &upstream)?.0 > 0 {
            git_writing(&repo, &["reset", "--quiet", "--keep", &crate::repo::tracking(&upstream)]).map_err(stashed)?;
        }
    }

    let slot = claim_slot(&repo, &upstream, &task, |slot| {
        crate::push_block::warn_if_off(crate::push_block::install(&slot.path, &state_dir()?)?);
        git_writing(&slot.path, &["switch", "--quiet", &task]).map(|_| ())
    }).map_err(stashed)?;
    if let Some(index) = stash_index(&repo, &message)? {
        git_writing(&slot.path, &["stash", "pop", "--quiet", &format!("stash@{{{index}}}")]).map_err(stashed)?;
    }

    let space = open_space(&repo, &slot, &task, focus)?;
    if let Some(pane) = pane {
        herdr::move_pane_to_new_tab(pane, &space.workspace_id, &task, focus)?;
    }
    let main = fast_forward_main(&repo, &upstream)?;
    Ok(format!("Moved {task} to {}. {main}.\nSet it up: {} in {}{prepare}.", slot.path.display(), config::follow(&setup_skill.value), slot.path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::test_support::*;
    use crate::repo::{git, is_clean, name_of, setup_line, slot_path};
    use crate::tasks::started::started_file_in;

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn a_released_worktree_loses_only_the_listed_build_output_git_ignores_and_tracks_nothing_in() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let worktree = &slot.path;
        std::fs::write(worktree.join(".gitignore"), "target/\nnode_modules/\ndist/\n").unwrap();
        write(&worktree.join("dist/keep.js"), 1);
        git(worktree, &["add", "--force", ".gitignore", "dist/keep.js"]).unwrap();
        git(worktree, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "-m", "dist"]).unwrap();
        write(&worktree.join("target/debug/kebbie"), 3000);
        write(&worktree.join("node_modules/.cache/babel"), 10);
        write(&worktree.join("node_modules/left-pad/index.js"), 1);
        write(&worktree.join("dist/bundle.js"), 5);
        write(&worktree.join("build/out.o"), 5);
        let all = ["target", "node_modules/.cache", "dist", "build"].map(str::to_string);
        assert_eq!(clean_build_output(worktree, &all), [("node_modules/.cache".to_string(), 10)], "target only where there is a Cargo.toml; dist holds a tracked file; build is not ignored");
        assert!(worktree.join("target/debug/kebbie").exists() && worktree.join("dist/bundle.js").exists() && worktree.join("build/out.o").exists() && worktree.join("node_modules/left-pad/index.js").exists());
        std::fs::write(worktree.join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(clean_build_output(worktree, &[]), [], "[] keeps everything");
        let aside = crate::repo::git_dir_of(worktree).unwrap().join(format!("{ASIDE}0"));
        assert_eq!(clean_build_output(worktree, &all), [("target".to_string(), 3000)]);
        assert!(!aside.exists(), "the folder moved aside is deleted too");
        write(&aside.join("left"), 7);
        assert_eq!(clean_build_output(worktree, &all), []);
        assert!(!aside.exists(), "what a removal cut off midway left goes at the next cleanup, though no target is there");
        write(&worktree.join("target/debug/kebbie"), 3000);
        let unseen = tidy_open(&dir, worktree, "billing@app", "origin/main", &all, &dir.join("no-proc"));
        assert!(unseen.is_some_and(|said| said.contains("kept target/ (kebbie cannot see what runs there)")) && worktree.join("target/debug/kebbie").exists());
        assert_eq!(clean_build_output(worktree, &all), [("target".to_string(), 3000)]);
        assert!(!worktree.join("target").exists() && worktree.join("dist/keep.js").exists());
        let outside = dir.with_extension("outside");
        write(&outside.join("precious"), 4);
        std::os::unix::fs::symlink(&outside, worktree.join("target")).unwrap();
        assert_eq!(clean_build_output(worktree, &all), [], "a symlinked target is never followed");
        assert!(outside.join("precious").exists());
        std::fs::remove_dir_all(outside).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn releasing_a_worktree_frees_its_target_by_default_and_says_how_much() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        upstream_commit(&dir, ".gitignore", "target/\n", "ignore target");
        upstream_commit(&dir, "Cargo.toml", "[package]\n", "a Rust repo");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        write(&slot.path.join("target/release/kebbie"), 2_500_000);
        let freed = release(&dir, &slot, &upstream).unwrap();
        assert_eq!(freed.as_deref(), Some("removed target/ (2.5 MB)"));
        assert!(!slot.path.join("target").exists() && slot.path.join("Cargo.toml").exists());
        assert_eq!(release(&dir, &find_free(&dir, &slot), &upstream).ok().flatten(), None, "nothing left to free");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_release_stops_what_the_task_left_running_in_its_worktree_and_says_so() {
        if !Path::new("/proc").is_dir() {
            return;
        }
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let server = crate::task_processes::tests::detached_in(&slot.path);
        let freed = release_with(&dir, &slot, &upstream, &[], None, false).unwrap().unwrap_or_default();
        assert!(server.gone(), "the detached server in the worktree outlived the release: {freed}");
        assert!(freed.starts_with(&format!("stopped 1 program: sleep (pid {})", server.pid)), "{freed}");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_release_removes_the_landed_agent_worktrees_and_names_each_it_keeps_and_why() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let done = agent_worktree(&dir, &upstream, "agent-done");
        untouched_for_two_days(&done);
        let dirty = agent_worktree(&dir, &upstream, "agent-dirty");
        std::fs::write(dirty.join("draft"), "draft").unwrap();
        let freed = release(&dir, &slot, &upstream).unwrap().unwrap_or_default();
        assert!(freed.starts_with("removed .claude/worktrees/agent-done (") && freed.ends_with("; kept .claude/worktrees/agent-dirty (uncommitted changes)"), "{freed}");
        assert!(!done.exists() && dirty.join("draft").exists());
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_release_command_runs_in_the_worktree_back_on_upstream_and_a_failure_is_said_but_frees_it_all_the_same() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let marker = dir.with_extension("released");
        let command = format!("git rev-parse HEAD > {}", crate::sh::quote(&marker.to_string_lossy()));
        let freed = release_with(&dir, &slot, &upstream, &[], Some(command.clone()), false).unwrap();
        assert_eq!(freed, Some(format!("ran {command}")));
        assert_eq!(std::fs::read_to_string(&marker).unwrap().trim(), git(&dir, &["rev-parse", &upstream]).unwrap(), "it ran with the worktree back on upstream");
        let again = find_free(&dir, &slot);
        assert_eq!(release_with(&dir, &again, &upstream, &[], Some("echo no such database >&2; exit 3".to_string()), false).unwrap().as_deref(), Some("echo no such database >&2; exit 3 failed (exit 3): no such database"));
        assert!(find_task(&dir, Some("again"), &dir).is_err(), "the worktree was freed after the failure");
        assert_eq!(run_release("sleep 5", &slot.path, std::time::Duration::from_secs(1)), "sleep 5 stopped after 1 s");
        let _ = std::fs::remove_file(marker);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_sandboxed_task_never_has_its_own_version_of_the_release_program_run() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let marker = dir.with_extension("released");
        let script = |who: &str| format!("#!/bin/sh\nprintf {who} > {}\n", crate::sh::quote(&marker.to_string_lossy()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        upstream_commit(&dir, "bin/x", &script("upstream"), "the repo's release program");
        upstream_commit(&dir, ".gitignore", "bin/y\n", "ignore bin/y");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        std::fs::write(slot.path.join("bin/x"), script("task")).unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "-am", "the task's own bin/x"]).unwrap();
        let freed = release_with(&dir, &slot, &upstream, &[], Some("sh bin/x".to_string()), true).unwrap();
        assert_eq!(freed.as_deref(), Some("ran sh bin/x"));
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "upstream", "the task's committed bin/x is not the one run");
        let again = find_free(&dir, &slot);
        std::fs::write(again.path.join("bin/y"), script("task")).unwrap();
        let freed = release_with(&dir, &again, &upstream, &[], Some("bin/y".to_string()), true).unwrap();
        assert_eq!(freed, Some(format!("bin/y not run: bin/y is not {upstream}'s own")), "a program upstream does not track is not run in a sandboxed worktree");
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "upstream");
        let _ = std::fs::remove_file(marker);
        cleanup(dir, origin, &slot);
    }

    fn find_free(dir: &Path, slot: &Slot) -> Slot {
        git(&slot.path, &["switch", "--quiet", "--create", "again"]).unwrap();
        find_task(dir, Some("again"), dir).unwrap()
    }

    #[test]
    fn sizes_read_in_the_unit_that_fits() {
        assert_eq!([size(999), size(1000), size(2_500_000), size(33_500_000_000)], ["999 B", "1.0 KB", "2.5 MB", "33.5 GB"]);
    }

    #[test]
    fn a_new_slot_is_denied_to_the_sandboxed_tasks_already_running_in_its_repo() {
        let dir = repo();
        let first = create_slot(&dir, "HEAD").unwrap();
        let roles = crate::lead::roles_dir().unwrap();
        let file = roles.join(format!("billing@{}.settings.json", name_of(&dir)));
        std::fs::write(&file, serde_json::json!({ "permissions": { "deny": [] }, "sandbox": { "filesystem": { "denyWrite": [] } } }).to_string()).unwrap();
        let second = create_slot(&dir, "HEAD").unwrap();
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let git_dir = crate::repo::git_dir_of(&second.path).unwrap().canonicalize().unwrap();
        assert_eq!(written["sandbox"]["filesystem"]["denyWrite"], json!([git_dir.display().to_string()]), "the running task's shell cannot write the new slot's git dir");
        assert_eq!(written["permissions"]["deny"], json!([format!("Edit(/{}/**)", git_dir.display())]));
        std::fs::remove_file(file).unwrap();
        for slot in [first, second] {
            git(&dir, &["worktree", "remove", "--force", &slot.path.to_string_lossy()]).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_slot_is_a_detached_worktree_with_its_setup_note_in_its_git_dir() {
        let dir = repo();
        let slot = create_slot(&dir, "HEAD").unwrap();
        assert!(slot.path.join("a").exists());
        assert_eq!(slot.path, slot_path(&dir, 1));
        assert_eq!(setup_line(&slot.path), None);
        let note = crate::repo::setup_note(&slot.path).unwrap();
        assert!(note.parent().unwrap().canonicalize().unwrap().starts_with(dir.join(".git/worktrees").canonicalize().unwrap()), "{}", note.display());
        std::fs::write(&note, "# wt1.app set up 2026-10-17 by task billing\n- gems: bundle install\n").unwrap();
        assert_eq!(setup_line(&slot.path).as_deref(), Some("wt1.app set up 2026-10-17 by task billing"));
        assert!(is_clean(&slot.path).unwrap());
        git(&dir, &["worktree", "remove", "--force", &slot.path.to_string_lossy()]).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_task_address_and_its_files_follow_the_slug_not_the_name_given() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        assert_eq!(find_task(&dir, Some("Billing"), &dir).unwrap().path, slot.path);
        assert_eq!(find_task(&dir, Some("BILLING!"), &dir).unwrap().task.as_deref(), Some("billing"));
        assert!(find_task(&dir, Some("../billing"), &dir).is_ok(), "the slug of a path is the task");
        assert!(find_task(&dir, Some("search"), &dir).err().unwrap().contains("No task \"search\""));
        assert!(find_task(&dir, None, &dir).err().unwrap().contains("name the task"));
        assert_eq!(find_task(&dir, None, &slot.path.join("src")).unwrap().task.as_deref(), Some("billing"), "a folder under the worktree is that task");
        let state = state_of(&dir);
        let file = started_file_in(&state, "billing", &dir).unwrap();
        assert_eq!(file, state.join("started").join(format!("billing@{}", name_of(&dir))));
        assert!(file.parent().unwrap().starts_with(&state));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_start_waits_for_another_start_of_the_repo_to_put_its_branch_on_the_slot_before_it_looks_for_a_free_one() {
        let dir = repo();
        let free = create_slot(&dir, "HEAD").unwrap();
        let held = SlotLock::take(&dir).unwrap();
        let second = std::thread::spawn({
            let dir = dir.clone();
            move || claim_slot(&dir, "HEAD", "search", |slot| git(&slot.path, &["switch", "--quiet", "-c", "search"]).map(|_| ())).unwrap().path
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!second.is_finished(), "the second start looks for a slot only once the first has let go");
        git(&free.path, &["switch", "--quiet", "-c", "billing"]).unwrap();
        drop(held);
        let taken = second.join().unwrap();
        assert_ne!(taken, free.path, "the slot the first start took is no longer free");
        assert_eq!(find_task(&dir, Some("billing"), &dir).unwrap().path, free.path);
        assert_eq!(find_task(&dir, Some("search"), &dir).unwrap().path, taken);
        for path in [free.path, taken] {
            git(&dir, &["worktree", "remove", "--force", &path.to_string_lossy()]).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_task_whose_worktree_is_on_another_commit_or_branch_stays_that_task_until_released() {
        let (dir, origin, first, upstream) = task_with_a_commit("billing");
        let slot = claim_slot(&dir, &upstream, "search", |slot| git(&slot.path, &["switch", "--quiet", "-c", "search", &upstream]).map(|_| ())).unwrap();
        let listed = || slots(&dir).unwrap().into_iter().find(|listed| listed.path == slot.path).map(|listed| (listed.task, listed.free)).unwrap();
        git(&slot.path, &["switch", "--quiet", "--detach", "HEAD~1"]).unwrap();
        assert_eq!(listed(), (Some("search".to_string()), false), "a detached task is still its task, and never handed to a start");
        assert_eq!(find_task(&dir, None, &slot.path.join("sub")).unwrap().path, slot.path, "kebbie ask and tell find it from its worktree");
        git(&slot.path, &["switch", "--quiet", "-c", "spike"]).unwrap();
        assert_eq!(listed(), (Some("search".to_string()), false), "a new branch of its own is no new task");
        git(&slot.path, &["switch", "--quiet", "search"]).unwrap();
        git(&dir, &["branch", "-D", "spike"]).unwrap();
        let found = find_task(&dir, Some("search"), &dir).unwrap();
        release(&dir, &found, &upstream).unwrap();
        assert_eq!(listed(), (None, true), "a released slot is free again");
        git(&dir, &["worktree", "remove", "--force", &slot.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &first);
    }

    #[test]
    fn a_task_claimed_before_slots_kept_records_keeps_its_name_once_listed_even_after_its_branch_is_gone_until_released() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let address = crate::peers::address("billing", &name_of(&dir));
        let state = crate::lead::state_location().unwrap();
        let session = state.join("sessions").join(&address);
        std::fs::create_dir_all(session.parent().unwrap()).unwrap();
        std::fs::write(&session, "").unwrap();
        let roles = crate::lead::roles_dir().unwrap();
        std::fs::write(roles.join(format!("{address}.md")), "role").unwrap();
        let _ = std::fs::remove_file(task_record(&slot.path).unwrap());
        let listed = || slots(&dir).unwrap().into_iter().find(|listed| listed.path == slot.path).map(|listed| (listed.task, listed.free)).unwrap();
        assert_eq!(listed(), (Some("billing".to_string()), false));
        assert_eq!(recorded_task(&slot.path).as_deref(), Some("billing"), "a live slot without a record gets one from its branch");
        git(&slot.path, &["switch", "--quiet", "-c", "billing-v2"]).unwrap();
        git(&dir, &["branch", "-D", "billing"]).unwrap();
        assert_eq!(listed(), (Some("billing".to_string()), false), "its name is its record's, not the new branch's, though the old branch is gone");
        let found = find_task(&dir, Some("billing"), &dir).unwrap();
        release(&dir, &found, &upstream).unwrap();
        assert_eq!(listed(), (None, true), "released, it is free");
        assert!(!branch_exists(&dir, "billing-v2") && recorded_task(&slot.path).is_none(), "the branch it made and moved to goes with its record");
        assert!(!roles.join(format!("{address}.md")).exists(), "and its role file");
        std::fs::remove_file(&session).unwrap();
        git(&slot.path, &["switch", "--quiet", "-c", "search"]).unwrap();
        std::fs::write(task_record(&slot.path).unwrap(), "billing").unwrap();
        assert_eq!(listed(), (Some("search".to_string()), false), "a record an older release left, of a task with no branch and no session, is not the task now on the slot");
        assert_eq!(recorded_task(&slot.path).as_deref(), Some("search"), "it is replaced by the slot's own");
        git(&slot.path, &["switch", "--quiet", "-c", "billing"]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_release_deletes_only_branches_the_task_made_and_never_the_default_branch() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let default = upstream.split_once('/').unwrap().1.to_string();
        git(&slot.path, &["switch", "--quiet", "-c", "shared"]).unwrap();
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(task_record(&slot.path).unwrap()).unwrap().set_modified(later).unwrap();
        git(&dir, &["switch", "--quiet", "--detach"]).unwrap();
        release_with(&dir, &slot, &upstream, &[], None, false).unwrap();
        assert!(!branch_exists(&dir, "billing") && branch_exists(&dir, "shared"), "a branch the slot is on that is older than its claim keeps its commits");
        git(&slot.path, &["switch", "--quiet", "-c", "main-work"]).unwrap();
        let named_for_default = Slot { task: Some(default.clone()), ..find_task(&dir, Some("main-work"), &dir).unwrap() };
        release_with(&dir, &named_for_default, &upstream, &[], None, false).unwrap();
        assert!(branch_exists(&dir, &default), "a task named for the default branch never deletes it");
        git(&slot.path, &["switch", "--quiet", "-c", "long-held"]).unwrap();
        commit(&slot.path, "e", "fifth");
        git(&dir, &["reflog", "delete", "refs/heads/long-held@{1}"]).unwrap();
        let task = Slot { task: Some("search".to_string()), ..find_task(&dir, Some("long-held"), &dir).unwrap() };
        release_with(&dir, &task, &upstream, &[], None, false).unwrap();
        assert!(branch_exists(&dir, "long-held"), "a branch whose reflog lost its creation is not taken for the task's, though its oldest entry left is newer than the claim");
        git(&dir, &["switch", "--quiet", &default]).unwrap();
        git(&slot.path, &["switch", "--quiet", "-c", "billing"]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_release_from_another_branch_keeps_the_task_branch_while_it_holds_commits_not_on_upstream() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        git(&slot.path, &["switch", "--quiet", "--detach", &upstream]).unwrap();
        let freed = release_with(&dir, &slot, &upstream, &[], None, false).unwrap().unwrap_or_default();
        assert!(branch_exists(&dir, "billing"), "the commit only billing has stays reachable");
        assert!(freed.contains("kept branch billing, which has 1 commit not on"), "{freed}");
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), "billing"]).unwrap();
        release_with(&dir, &slot, &upstream, &[], None, false).unwrap();
        assert!(!branch_exists(&dir, "billing"), "once upstream has its commits it goes");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_release_that_cannot_remove_the_slots_record_fails_and_keeps_the_tasks_branch() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let record = task_record(&slot.path).unwrap();
        let _ = std::fs::remove_file(&record);
        std::fs::create_dir_all(record.join("held")).unwrap();
        let error = release_with(&dir, &slot, &upstream, &[], None, false).unwrap_err();
        assert!(error.contains("could not be removed") && error.contains("billing"), "{error}");
        assert!(branch_exists(&dir, "billing"), "the task's branch stays for a release that can finish");
        std::fs::remove_dir_all(&record).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_free_slot_git_cannot_read_counts_as_busy_and_leaves_the_other_slots_listed() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let broken = create_slot(&dir, "HEAD").unwrap();
        std::fs::write(crate::repo::git_dir_of(&broken.path).unwrap().join("index"), "not an index").unwrap();
        assert!(is_clean(&broken.path).is_err(), "git status fails in it");
        let listed = slots(&dir).unwrap();
        assert_eq!(listed.iter().map(|slot| (slot.task.as_deref(), slot.free)).collect::<Vec<_>>(), [(Some("billing"), false), (None, false)], "the broken slot is no task and never handed to a start");
        assert_eq!(find_task(&dir, Some("billing"), &dir).unwrap().path, slot.path, "the task beside it is still found");
        git(&dir, &["worktree", "remove", "--force", &broken.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_slot_is_free_only_on_its_placeholder_branch_or_detached_and_clean() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let slots_now = slots(&dir).unwrap();
        assert_eq!(slots_now.len(), 1);
        assert!(!slots_now[0].free && slots_now[0].task.as_deref() == Some("billing"));
        std::fs::remove_file(task_record(&slot.path).unwrap()).unwrap();
        git(&slot.path, &["switch", "--quiet", "--detach"]).unwrap();
        assert!(slots(&dir).unwrap()[0].free, "a detached clean slot is free");
        std::fs::write(slot.path.join("scratch"), "x").unwrap();
        assert!(!slots(&dir).unwrap()[0].free, "an untracked file makes it busy, so a start never takes it");
        assert_eq!(slots(&dir).unwrap()[0].task, None, "but it is no task either");
        std::fs::remove_file(slot.path.join("scratch")).unwrap();
        git(&slot.path, &["switch", "--quiet", "-c", "wt1"]).unwrap();
        assert!(slots(&dir).unwrap()[0].free, "the wt<N> placeholder branch is free");
        git(&slot.path, &["switch", "--quiet", "billing"]).unwrap();
        git(&dir, &["branch", "-D", "wt1"]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_worktree_runs_an_agent_when_a_claude_or_codex_sits_in_its_space_and_not_for_a_shell_or_another_space() {
        let spaces = [
            json!({ "workspace_id": "w1", "worktree": { "checkout_path": "/p/wt1.app" } }),
            json!({ "workspace_id": "w2", "worktree": { "checkout_path": "/p/wt2.app" } }),
            json!({ "workspace_id": "w3", "worktree": { "checkout_path": "/p/wt3.app" } }),
            json!({ "workspace_id": "lead" }),
        ];
        let agents = [
            json!({ "workspace_id": "w1", "agent": crate::agent::Agent::Claude.kind() }),
            json!({ "workspace_id": "w3", "agent": crate::agent::Agent::Codex.kind() }),
            json!({ "workspace_id": "w2", "agent": "bash" }),
            json!({ "workspace_id": "lead", "agent": crate::agent::Agent::Claude.kind() }),
        ];
        assert_eq!(worktrees_running_agents(&spaces, &agents), [PathBuf::from("/p/wt1.app"), PathBuf::from("/p/wt3.app")]);
        assert!(worktrees_running_agents(&spaces, &[]).is_empty(), "Spaces with no agent hold no worktree");
    }

    #[test]
    fn a_slot_whose_leftover_space_was_just_closed_is_not_busy_though_herdr_still_lists_its_agent() {
        let agents = vec![PathBuf::from("/p/wt1.app"), PathBuf::from("/p/wt2.app")];
        assert_eq!(beside_left(agents, &[PathBuf::from("/p/wt1.app")]), [PathBuf::from("/p/wt2.app")]);
    }

    #[test]
    fn a_start_never_takes_a_detached_slot_whose_space_runs_an_agent_though_no_record_names_its_task() {
        let (dir, origin, busy, upstream) = task_with_a_commit("medicine");
        std::fs::remove_file(task_record(&busy.path).unwrap()).unwrap();
        git(&busy.path, &["switch", "--quiet", "--detach", "HEAD~1"]).unwrap();
        assert!(slots(&dir).unwrap().iter().any(|slot| slot.path == busy.path && slot.free), "git alone reads the slot as free");
        let free = create_slot(&dir, "HEAD").unwrap();
        let mut touched = Vec::new();
        let taken = claim_slot_beside(&dir, &upstream, "swedish", std::slice::from_ref(&busy.path), |slot| {
            touched.push(slot.path.clone());
            git(&slot.path, &["switch", "--quiet", "-c", "swedish"]).map(|_| ())
        }).unwrap();
        assert_eq!((taken.path.clone(), touched), (free.path.clone(), vec![free.path.clone()]), "the free slot is taken, and the busy one's Space and branch are never touched");
        assert_eq!(git(&busy.path, &["branch", "--show-current"]).unwrap(), "", "the busy slot stays on the commit its task checked out");
        git(&dir, &["worktree", "remove", "--force", &free.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &busy);
    }

    #[test]
    fn the_task_slots_and_find_task_list_the_pool_without_a_git_status_in_any_placeholder() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let free = create_slot(&dir, "HEAD").unwrap();
        let mut listed = Vec::new();
        let gits = crate::sh::spawned::gits_during(|| {
            listed = task_slots(&dir).unwrap();
            assert_eq!(find_task(&dir, Some("billing"), &dir).unwrap().path, slot.path);
        });
        assert_eq!(gits.iter().filter(|run| run.starts_with("status")).count(), 0, "a status per placeholder on every message flush and menu tick is what this list leaves out: {gits:?}");
        assert_eq!(listed.iter().map(|slot| (slot.task.as_deref(), slot.free, slot.path.clone())).collect::<Vec<_>>(), [(Some("billing"), false, slot.path.clone())]);
        git(&dir, &["worktree", "remove", "--force", &free.path.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }
}

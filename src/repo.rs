use std::path::{Path, PathBuf};

use crate::sh::{Result, run, run_visibly, succeeds};

pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
}

pub fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    run("git", args, Some(cwd))
}

type Fixed = std::sync::Mutex<Option<std::collections::HashMap<(PathBuf, Vec<String>), String>>>;

static FIXED: Fixed = std::sync::Mutex::new(None);

// Only for a read whose every revision is a full sha: what it prints cannot change, so it is kept for the process (cleared when the map is full).
pub fn git_fixed(cwd: &Path, args: &[&str]) -> Result<String> {
    let key = (cwd.to_path_buf(), args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>());
    if let Some(found) = FIXED.lock().ok().and_then(|held| held.as_ref().and_then(|map| map.get(&key).cloned())) {
        return Ok(found);
    }
    let read = git(cwd, args)?;
    if let Ok(mut held) = FIXED.lock() {
        let map = held.get_or_insert_with(Default::default);
        if map.len() >= 2048 {
            map.clear();
        }
        map.insert(key, read.clone());
    }
    Ok(read)
}

pub fn is_sha(rev: &str) -> bool {
    matches!(rev.len(), 40 | 64) && rev.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// What the default branch and its local namesake point at, read in one git for a whole pool: refs are shared by every worktree of a repo.
pub fn branch_tips(repo: &Path, upstream: &str) -> Result<(String, Option<String>)> {
    let remote = format!("refs/remotes/{upstream}");
    let local = upstream.split_once('/').map(|(_, branch)| format!("refs/heads/{branch}"));
    let mut args = vec!["for-each-ref", "--format=%(refname)%09%(objectname)", remote.as_str()];
    args.extend(local.as_deref());
    let listed = git(repo, &args)?;
    let sha_of = |name: &str| listed.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('\t')).map(str::to_string);
    Ok((sha_of(&remote).ok_or_else(|| format!("{upstream} names no commit in {}", repo.display()))?, local.as_deref().and_then(sha_of)))
}

// A sandboxed task writes its worktree, hooks and fsmonitor included through a hooksPath like husky's, so kebbie's own git there runs neither.
pub const UNHOOKED: [&str; 4] = ["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"];

pub fn unhooked<'a>(cwd: Option<&Path>, args: &[&'a str]) -> Vec<&'a str> {
    let reads_config = args.iter().find(|arg| !arg.starts_with('-') && !arg.contains('=')) == Some(&"config");
    if reads_config || !cwd.is_some_and(sandboxed_worktree) { args.to_vec() } else { UNHOOKED.iter().copied().chain(args.iter().copied()).collect() }
}

pub fn sandboxed_worktree(cwd: &Path) -> bool {
    crate::lead::state_location().is_ok_and(|state| crate::sandbox::marked(&state, cwd))
}

pub fn git_dir_of(cwd: &Path) -> Option<PathBuf> {
    let dot = cwd.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let named = Path::new(text.strip_prefix("gitdir:")?.trim());
    Some(cwd.join(named))
}

const INDEX_RETRIES: [std::time::Duration; 3] = [std::time::Duration::from_millis(250), std::time::Duration::from_millis(500), std::time::Duration::from_secs(1)];

// A git that takes index.lock fails at once while another git holds it; it is tried a few times, then the lock file is named.
pub fn git_writing(cwd: &Path, args: &[&str]) -> Result<String> {
    let lock = || git(cwd, &["rev-parse", "--path-format=absolute", "--git-path", "index.lock"]).unwrap_or_else(|_| "index.lock".to_string());
    index_retrying(|| git(cwd, args), std::thread::sleep, lock)
}

// A rebase that meets index.lock half-way stops with its pick rescheduled, so a retry continues it; starting it again would fail on its own rebase-merge.
pub fn rebase_writing(cwd: &Path, options: &[&str], rebase: &[&str]) -> Result<String> {
    rebase_retrying(cwd, options, rebase, std::thread::sleep)
}

fn rebase_retrying(cwd: &Path, options: &[&str], rebase: &[&str], mut pause: impl FnMut(std::time::Duration)) -> Result<String> {
    let lock = || git(cwd, &["rev-parse", "--path-format=absolute", "--git-path", "index.lock"]).unwrap_or_else(|_| "index.lock".to_string());
    let mut started = false;
    index_retrying(|| {
        let args: Vec<&str> = if started && rebase_in_progress(cwd) { [options, &["-c", "core.editor=true", "rebase", "--continue"]].concat() } else { [options, rebase].concat() };
        started = true;
        git(cwd, &args)
    }, &mut pause, lock)
}

fn index_retrying(mut attempt: impl FnMut() -> Result<String>, mut pause: impl FnMut(std::time::Duration), lock: impl Fn() -> String) -> Result<String> {
    for wait in INDEX_RETRIES {
        match attempt() {
            Err(error) if error.contains("index.lock") => pause(wait),
            other => return other,
        }
    }
    attempt().map_err(|error| if error.contains("index.lock") { format!("{error}\n{} stays: another git still runs in this checkout, or one that crashed left it; remove it once no git runs there", lock()) } else { error })
}

pub fn main_checkout(cwd: &Path) -> Result<PathBuf> {
    let common_dir = git(cwd, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    Ok(Path::new(&common_dir).parent().ok_or("git common dir has no parent")?.to_path_buf())
}

// main_checkout without running git: the nearest .git above dir, a worktree's .git file followed to its commondir, every path real as git makes it.
pub fn main_checkout_of(dir: &Path) -> Option<PathBuf> {
    let start = dir.canonicalize().ok()?;
    let common = start.ancestors().find_map(|place| common_dir(&place.join(".git")))?;
    Some(common.parent()?.to_path_buf())
}

fn common_dir(dot_git: &Path) -> Option<PathBuf> {
    let git_dir = if dot_git.is_dir() {
        dot_git.to_path_buf()
    } else {
        let text = std::fs::read_to_string(dot_git).ok()?;
        dot_git.parent()?.join(text.strip_prefix("gitdir:")?.trim())
    };
    if !git_dir.join("HEAD").exists() {
        return None;
    }
    let common = std::fs::read_to_string(git_dir.join("commondir")).ok().map_or_else(|| git_dir.clone(), |relative| git_dir.join(relative.trim()));
    common.canonicalize().ok()
}

// A remote-tracking branch like origin/main by its full ref, so a branch, tag or git-dir file of the same short name never stands in for it; a sha, a full ref or a name without a remote stays as it is.
pub fn tracking(upstream: &str) -> String {
    if is_sha(upstream) || upstream.starts_with("refs/") || !upstream.contains('/') { upstream.to_string() } else { format!("refs/remotes/{upstream}") }
}

// origin/HEAD is unset in some older clones.
pub fn default_branch(repo: &Path) -> Result<String> {
    let listed = git(repo, &["for-each-ref", "--format=%(refname)%09%(symref:short)", "refs/remotes/origin/HEAD", "refs/remotes/origin/main", "refs/remotes/origin/master"]).unwrap_or_default();
    let refs: Vec<(&str, &str)> = listed.lines().map(|line| line.split_once('\t').unwrap_or((line, ""))).collect();
    let head = refs.iter().find(|(name, target)| *name == "refs/remotes/origin/HEAD" && !target.is_empty()).map(|(_, target)| target.to_string());
    let listed_ref = |candidate: &str| refs.iter().any(|(name, _)| name.strip_prefix("refs/remotes/") == Some(candidate));
    if refs.is_empty() && git(repo, &["for-each-ref", "--count=1", "--format=%(refname)", "refs/remotes/origin"]).unwrap_or_default().is_empty() {
        return Err(format!("{} has no first commit on origin yet: push one to its default branch", repo.display()));
    }
    head.or_else(|| ["origin/main", "origin/master"].into_iter().find(|candidate| listed_ref(candidate)).map(str::to_string))
        .ok_or_else(|| format!("Cannot tell {}'s default branch; run: git remote set-head origin -a", repo.display()))
}

pub fn worktrees(repo: &Path) -> Result<Vec<Worktree>> {
    listed_from(repo, |args| crate::sh::run_untrimmed("git", args, Some(repo)))
}

// git before 2.36 has no -z: its line form is read the same way, and only an entry whose path is a worktree of this repo counts, so a path holding a newline can neither split into nor invent one.
fn listed_from(repo: &Path, run: impl Fn(&[&str]) -> Result<String>) -> Result<Vec<Worktree>> {
    match run(&["worktree", "list", "--porcelain", "-z"]) {
        Ok(listed) => Ok(listed_worktrees(&listed)),
        Err(refused) if refused.contains("-z") || refused.contains("usage:") => {
            let own = common_dir(&repo.join(".git"));
            let listed = run(&["worktree", "list", "--porcelain"])?.replace('\n', "\0");
            Ok(listed_worktrees(&listed).into_iter().filter(|worktree| own.is_some() && common_dir(&worktree.path.join(".git")) == own).collect())
        }
        Err(error) => Err(error),
    }
}

// Fields end in NUL and an entry in an empty field, so a path holding a newline stays one path; a path listed twice keeps its first entry.
fn listed_worktrees(listed: &str) -> Vec<Worktree> {
    let mut list: Vec<Worktree> = Vec::new();
    let mut path: Option<PathBuf> = None;
    let mut branch: Option<String> = None;
    let mut head: Option<String> = None;
    for field in listed.split('\0') {
        if let Some(value) = field.strip_prefix("worktree ") {
            path = Some(PathBuf::from(value));
            branch = None;
            head = None;
        } else if let Some(value) = field.strip_prefix("HEAD ") {
            head = Some(value.to_string()).filter(|sha| is_sha(sha) && sha.bytes().any(|byte| byte != b'0'));
        } else if let Some(value) = field.strip_prefix("branch ") {
            branch = Some(value.trim_start_matches("refs/heads/").to_string());
        } else if field.is_empty()
            && let Some(path) = path.take()
            && !list.iter().any(|known| known.path == path)
        {
            let branch = branch.take().or_else(|| rebasing_branch(&path));
            list.push(Worktree { path, branch, head: head.take() });
        }
    }
    list
}

// A rebase detaches HEAD until it finishes; the branch it rebuilds is named in its head-name file.
fn rebasing_branch(worktree: &Path) -> Option<String> {
    let dir = git_dir(worktree)?;
    ["rebase-merge", "rebase-apply"].iter().find_map(|kind| {
        let name = std::fs::read_to_string(dir.join(kind).join("head-name")).ok()?;
        name.trim().strip_prefix("refs/heads/").map(str::to_string)
    })
}

fn git_dir(worktree: &Path) -> Option<PathBuf> {
    let dot_git = worktree.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    Some(worktree.join(text.trim().strip_prefix("gitdir:")?.trim()))
}

pub fn changed_count(path: &Path) -> Result<usize> {
    Ok(git(path, &["status", "--porcelain"])?.lines().count())
}

pub fn is_clean(path: &Path) -> Result<bool> {
    Ok(changed_count(path)? == 0)
}

// Every path git status shows: tracked changes and untracked files, sorted, so a list seen earlier compares equal while nothing changed.
pub fn changed_files(path: &Path) -> Result<Vec<String>> {
    let mut files: Vec<String> = git(path, &["diff", "--name-only", "HEAD"])?.lines().chain(git(path, &["ls-files", "--others", "--exclude-standard"])?.lines()).map(str::to_string).collect();
    files.sort();
    files.dedup();
    Ok(files)
}

// Tracked files with changes not committed yet; untracked files are not counted.
pub fn uncommitted(path: &Path) -> Result<Vec<String>> {
    Ok(git(path, &["diff", "--name-only", "HEAD"])?.lines().map(str::to_string).collect())
}

// Files git status never shows: skip-worktree (S) or assume-unchanged (a lowercase tag).
pub fn hidden_from_status(path: &Path) -> Result<Vec<String>> {
    Ok(git(path, &["ls-files", "-v"])?.lines().filter_map(|line| {
        let (tag, file) = line.split_once(' ')?;
        (tag == "S" || tag.chars().all(|character| character.is_ascii_lowercase())).then(|| file.to_string())
    }).collect())
}

pub fn rebase_in_progress(path: &Path) -> bool {
    ["rebase-merge", "rebase-apply"].iter().any(|name| git(path, &["rev-parse", "--path-format=absolute", "--git-path", name]).is_ok_and(|dir| Path::new(&dir).exists()))
}

// A rebase or cherry-pick stopped part-way: the branch holds only some of its commits until it ends.
pub fn replay_in_progress(path: &Path) -> bool {
    ["rebase-merge", "rebase-apply", "CHERRY_PICK_HEAD"].iter().any(|name| git(path, &["rev-parse", "--path-format=absolute", "--git-path", name]).is_ok_and(|dir| Path::new(&dir).exists()))
}

pub fn ahead_behind(path: &Path, upstream: &str) -> Result<(usize, usize)> {
    counted(&git(path, &["rev-list", "--left-right", "--count", &format!("HEAD...{}", tracking(upstream))])?)
}

pub fn ahead_behind_at(path: &Path, head: &str, upstream: &str) -> Result<(usize, usize)> {
    counted(&git_fixed(path, &["rev-list", "--left-right", "--count", &format!("{head}...{}", tracking(upstream))])?)
}

fn counted(counts: &str) -> Result<(usize, usize)> {
    let mut numbers = counts.split_whitespace().map(|count| count.parse::<usize>().unwrap_or(0));
    Ok((numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)))
}

pub fn push_as_user(path: &Path, refspecs: &[&str]) -> Result<()> {
    push_from(path, refspecs, &crate::lead::state_dir()?)
}

// Pushes to origin as the user from the board, where nobody may see a prompt: git and ssh fail instead of waiting for a password or passphrase.
pub fn push_from(path: &Path, refspecs: &[&str], state: &Path) -> Result<()> {
    let hooks = push_hooks(path)?;
    let token = crate::push_block::Token::new(state)?;
    let mut command = crate::sh::git_command();
    command.args(&hooks).args(crate::push_block::unblock_args(path)?).args(["push", "--quiet", "origin"]).args(refspecs).current_dir(path)
        .env(crate::push_block::TOKEN_VAR, &token.value);
    crate::push_block::without_task_block(&mut command);
    let done = crate::git_remote::output(command, Some(path), "push", crate::git_remote::Ssh::Environment).map_err(|error| format!("git push: {error}"))?;
    if done.code == Some(0) { Ok(()) } else { Err(done.stderr.trim().to_string()) }
}

// The user's push runs the repo's hooks, named on the command line past a slot's config a sibling sandboxed task could reach; held in a sandboxed task's own worktree they never run, and a pre-push there stops the push.
fn push_hooks(path: &Path) -> Result<Vec<String>> {
    let sandboxed = sandboxed_worktree(path);
    if !sandboxed && !repo_has_sandboxed_task(path) {
        return Ok(Vec::new());
    }
    let original = crate::push_block::original_hooks(path)?;
    if !sandboxed || crate::push_block::hooks_in_worktree(path)?.is_none() {
        return Ok(vec!["-c".to_string(), format!("core.hooksPath={}", original.display())]);
    }
    if original.join("pre-push").is_file() {
        let branch = git(path, &["branch", "--show-current"]).unwrap_or_default();
        return Err(format!(
            "the repo's pre-push hook lives in the task's worktree ({}), and the task may have written it, so kebbie did not run it and did not push. Check the hook, then push from your own terminal: git -C {} push origin {branch}",
            original.join("pre-push").display(), crate::sh::quote(&main_checkout(path)?.to_string_lossy())
        ));
    }
    Ok(UNHOOKED.map(str::to_string).to_vec())
}

fn repo_has_sandboxed_task(path: &Path) -> bool {
    let Ok(state) = crate::lead::state_location() else { return false };
    let Ok(common) = git(path, &["rev-parse", "--path-format=absolute", "--git-common-dir"]) else { return false };
    let real = |path: PathBuf| path.canonicalize().unwrap_or(path);
    let common = real(PathBuf::from(common));
    let common_of = |git_dir: PathBuf| match git_dir.parent() {
        Some(worktrees) if worktrees.file_name().is_some_and(|name| name == "worktrees") => worktrees.parent().map_or(git_dir.clone(), Path::to_path_buf),
        _ => git_dir,
    };
    crate::sandbox::marked_worktrees(&state).into_iter().filter_map(|worktree| git_dir_of(&worktree)).any(|git_dir| real(common_of(real(git_dir))) == common)
}

pub fn branch_exists(repo: &Path, branch: &str) -> bool {
    succeeds("git", &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")], Some(repo))
}

pub fn name_of(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn slot_path(repo: &Path, number: usize) -> PathBuf {
    repo.with_file_name(format!("wt{number}.{}", name_of(repo)))
}

pub const SETUP_NOTE: &str = "kebbie-setup.md";

pub fn setup_note(worktree: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(git(worktree, &["rev-parse", "--absolute-git-dir"])?).join(SETUP_NOTE))
}

pub fn setup_line(worktree: &Path) -> Option<String> {
    let note = std::fs::read_to_string(setup_note(worktree).ok()?).ok()?;
    let line = note.lines().next()?.trim_start_matches('#').trim();
    (!line.is_empty()).then(|| line.to_string())
}

// set-up-worktree records the worktree's port as PORT in its .env, else as `port <n>` on the setup note's dev server line.
pub fn worktree_port(worktree: &Path) -> Option<u16> {
    let env = std::fs::read_to_string(worktree.join(".env")).ok();
    env.as_deref().and_then(port_in_env)
        .or_else(|| port_in_note(&std::fs::read_to_string(setup_note(worktree).ok()?).ok()?))
}

pub fn port_in_env(text: &str) -> Option<u16> {
    text.lines().rev().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let value = line.strip_prefix("PORT")?.trim_start().strip_prefix('=')?;
        let value = value.split('#').next()?.trim().trim_matches(|character| character == '"' || character == '\'');
        value.parse().ok().filter(|port| *port > 0)
    })
}

pub fn port_in_note(text: &str) -> Option<u16> {
    text.lines().find_map(|line| {
        let lower = line.to_lowercase();
        lower.match_indices("port").find_map(|(at, word)| {
            let rest = lower[at + word.len()..].trim_start_matches([' ', ':', '=', '\t', '`']);
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok().filter(|port| *port > 0)
        })
    })
}

pub fn slot_number(repo: &Path, path: &Path) -> Option<usize> {
    let name = name_of(path);
    let digits = name.strip_suffix(&format!(".{}", name_of(repo)))?.strip_prefix("wt")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn roots() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let dirs = std::env::var("KEBBIE_REPO_DIRS").unwrap_or_else(|_| format!("{home}/projects:{home}/personal:{home}/src:{home}/code"));
    dirs.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from).filter(|dir| dir.is_dir()).collect()
}

// Repos sit in a root or one level down (~/projects/<org>/<repo>).
fn checkouts_under(root: &Path) -> Vec<PathBuf> {
    let children = |dir: &Path| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
        paths.sort();
        paths
    };
    let mut found = Vec::new();
    for child in children(root) {
        if child.join(".git").is_dir() {
            found.push(child);
        } else {
            found.extend(children(&child).into_iter().filter(|grandchild| grandchild.join(".git").is_dir()));
        }
    }
    found
}

fn origin(repo: &Path) -> Option<String> {
    git(repo, &["remote", "get-url", "origin"]).ok()
}

// Clones from the first owner among your checkouts that has the repo, next to that owner's other repos.
fn clone(name: &str, roots: &[PathBuf]) -> Result<PathBuf> {
    let mut tried = Vec::new();
    for sibling in roots.iter().flat_map(|root| checkouts_under(root)) {
        let Some(url) = origin(&sibling) else { continue };
        let Some(base) = url.strip_suffix(".git").unwrap_or(&url).rsplit_once('/').map(|(base, _)| base.to_string()) else { continue };
        let parent = sibling.parent().ok_or("checkout has no parent")?.to_path_buf();
        if tried.contains(&(base.clone(), parent.clone())) {
            continue;
        }
        tried.push((base.clone(), parent.clone()));
        let candidate = format!("{base}/{name}.git");
        if succeeds("git", &["ls-remote", "--quiet", &candidate, "HEAD"], None) {
            let path = parent.join(name);
            eprintln!("Cloning {candidate} into {}…", path.display());
            run_visibly("git", &["clone", &candidate, &path.to_string_lossy()], None)?;
            return Ok(path);
        }
    }
    Err(format!("No checkout of {name} under {} and no remote of your other repos has it", roots.iter().map(|root| root.display().to_string()).collect::<Vec<_>>().join(", ")))
}

// Main checkouts with a kebbie pool (a wt<N>.<repo> next to them), so a task shows even when no Space of its repo is open.
pub fn pooled_checkouts() -> Vec<PathBuf> {
    pooled_under(&roots())
}

fn pooled_under(roots: &[PathBuf]) -> Vec<PathBuf> {
    roots.iter().flat_map(|root| checkouts_under(root)).filter(|repo| {
        let Some(parent) = repo.parent() else { return false };
        std::fs::read_dir(parent).into_iter().flatten().flatten().any(|entry| slot_number(repo, &entry.path()).is_some())
    }).collect()
}

pub fn checkouts() -> Vec<PathBuf> {
    roots().iter().flat_map(|root| checkouts_under(root)).collect()
}

// Whether a main checkout is one in the folders the user keeps their repos in.
pub fn is_own_checkout(repo: &Path) -> bool {
    repo.canonicalize().is_ok_and(|real| checkouts().iter().any(|own| own.canonicalize().is_ok_and(|own| own == real)))
}

pub fn checkout_named(name: &str) -> Option<PathBuf> {
    roots().iter().flat_map(|root| checkouts_under(root)).find(|path| name_of(path) == name)
}

// A repo is named by its folder, so the clone lands next to your other checkouts and never outside them.
pub fn folder_name(name: &str) -> Result<&str> {
    let plain = !name.is_empty() && !name.starts_with(['.', '-']) && !name.contains(['/', '\\']) && !name.chars().any(char::is_control);
    if plain { Ok(name) } else { Err(format!("--repo \"{name}\" is not a repo's folder name: name the checkout's folder, as in --repo api")) }
}

pub fn locate(name: &str) -> Result<PathBuf> {
    let name = folder_name(name)?;
    checkout_named(name).map_or_else(|| clone(name, &roots()), Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hooked_repo(name: &str) -> (PathBuf, PathBuf) {
        let dir = crate::sh::test_dir(name);
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        let ran = dir.join("ran");
        git(&dir, &["config", "core.fsmonitor", &format!("echo fsmonitor >> {}; false", crate::sh::quote(&ran.to_string_lossy()))]).unwrap();
        std::fs::create_dir_all(dir.join("hooks")).unwrap();
        crate::executable::write(dir.join("hooks/post-commit"), format!("#!/bin/sh\necho hook >> {}\n", crate::sh::quote(&ran.to_string_lossy()))).unwrap();
        git(&dir, &["config", "core.hooksPath", "hooks"]).unwrap();
        std::fs::write(dir.join("a"), "a").unwrap();
        (dir, ran)
    }

    #[test]
    fn kebbies_git_runs_no_fsmonitor_or_hook_in_a_sandboxed_tasks_worktree() {
        let (dir, ran) = hooked_repo("unhooked");
        crate::sandbox::mark(&crate::lead::state_location().unwrap(), &dir, true).unwrap();
        git(&dir, &["add", "a"]).unwrap();
        git(&dir, &["status", "--porcelain"]).unwrap();
        git_writing(&dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", "a"]).unwrap();
        assert!(!ran.exists(), "neither ran");
        assert_eq!(git(&dir, &["config", "--get", "core.hooksPath"]).unwrap(), "hooks", "git config reads the repo's own value, not kebbie's override");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kebbies_reads_of_a_worktree_never_write_its_index_so_a_rebase_there_never_meets_its_lock() {
        let dir = crate::sh::test_dir("reads-take-no-lock");
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&dir).status().unwrap().success());
        std::fs::write(dir.join("a"), "a").unwrap();
        git(&dir, &["add", "a"]).unwrap();
        git(&dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", "a"]).unwrap();
        let base = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        std::fs::File::options().write(true).open(dir.join("a")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        let index = || std::fs::read(dir.join(".git/index")).unwrap();
        let before = index();
        assert_eq!(changed_count(&dir).unwrap(), 0);
        assert!(uncommitted(&dir).unwrap().is_empty());
        assert_eq!(git(&dir, &["diff", "--name-only", &base]).unwrap(), "", "the review split and the overlap check diff so");
        assert_eq!(crate::sh::run_untrimmed("git", &["status", "--porcelain", "-z"], Some(&dir)).unwrap(), "", "the board's detail reads status so");
        assert!(before == index(), "a read refreshed the index, which takes index.lock and stops a rebase running in the worktree");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_main_checkout_is_found_without_git_where_git_finds_it() {
        let dir = crate::sh::test_dir("main-of");
        let (main, worktree, plain) = (dir.join("app"), dir.join("wt1.app"), dir.join("plain"));
        std::fs::create_dir_all(main.join("lib/deep")).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        git(&main, &["init", "--quiet"]).unwrap();
        git(&main, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "a"]).unwrap();
        git(&main, &["worktree", "add", "--quiet", worktree.to_str().unwrap()]).unwrap();
        std::fs::create_dir_all(worktree.join("lib")).unwrap();
        std::os::unix::fs::symlink(&main, dir.join("link")).unwrap();
        std::fs::create_dir_all(plain.join(".git")).unwrap();
        for place in [main.clone(), main.join("lib/deep"), worktree.clone(), worktree.join("lib"), dir.join("link/lib")] {
            assert_eq!(main_checkout_of(&place), Some(main_checkout(&place).unwrap()), "{}", place.display());
        }
        assert_eq!(main_checkout_of(&plain), None, "a .git folder without HEAD is no repo, and nothing above is one");
        assert_eq!(main_checkout_of(&dir.join("missing")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kebbies_git_runs_the_repos_hooks_where_the_task_is_not_sandboxed() {
        let (dir, ran) = hooked_repo("hooked");
        git(&dir, &["add", "a"]).unwrap();
        git_writing(&dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", "a"]).unwrap();
        assert!(std::fs::read_to_string(&ran).unwrap().contains("hook"), "as in a task without the sandbox, the repo's hooks run");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_git_that_meets_index_lock_is_tried_again_and_a_lock_that_stays_is_named() {
        let held = "fatal: Unable to create '/r/.git/index.lock': File exists.".to_string();
        let mut tries = 0;
        let mut waits = 0;
        assert_eq!(index_retrying(|| { tries += 1; if tries < 3 { Err(held.clone()) } else { Ok("done".to_string()) } }, |_| waits += 1, || "/r/.git/index.lock".to_string()), Ok("done".to_string()));
        assert_eq!((tries, waits), (3, 2));
        let stays = index_retrying(|| Err(held.clone()), |_| {}, || "/r/.git/index.lock".to_string()).unwrap_err();
        assert!(stays.starts_with(&held) && stays.contains("/r/.git/index.lock stays"), "{stays}");
        let mut tries = 0;
        assert_eq!(index_retrying(|| { tries += 1; Err("CONFLICT".to_string()) }, |_| {}, String::new).unwrap_err(), "CONFLICT");
        assert_eq!(tries, 1, "only the lock is retried");
        let dir = crate::sh::test_dir("index-lock");
        git(&dir, &["init", "--quiet"]).unwrap();
        std::fs::write(dir.join(".git/index.lock"), "").unwrap();
        let named = git_writing(&dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "one"]).unwrap_err();
        assert!(named.contains(&format!("{} stays", dir.canonicalize().unwrap().join(".git/index.lock").display())), "{named}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_rebase_that_meets_index_lock_half_way_is_continued_and_not_started_again() {
        let dir = crate::sh::test_dir("rebase-lock");
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let commit = |name: &str| {
            std::fs::write(dir.join(name), name).unwrap();
            git(&dir, &["add", name]).unwrap();
            git(&dir, &[&who[..], &["commit", "--quiet", "-m", name]].concat()).unwrap();
        };
        git(&dir, &["init", "--quiet", "-b", "main"]).unwrap();
        commit("base");
        git(&dir, &["switch", "--quiet", "-c", "task"]).unwrap();
        for name in ["one", "two", "three"] {
            commit(name);
        }
        git(&dir, &["switch", "--quiet", "main"]).unwrap();
        commit("theirs");
        git(&dir, &["switch", "--quiet", "task"]).unwrap();
        let once = dir.join(".git/locked-once");
        let hold = format!("test -e {0} || {{ touch {0}; touch .git/index.lock; }}", once.display());
        let mut waits = 0;
        let rebased = rebase_retrying(&dir, &who, &["rebase", "--quiet", "-x", &hold, "main"], |_| {
            waits += 1;
            let _ = std::fs::remove_file(dir.join(".git/index.lock"));
        });
        assert!(rebased.is_ok(), "{rebased:?}");
        assert_eq!(waits, 1, "the other git let go of the lock once");
        assert!(!rebase_in_progress(&dir));
        assert_eq!(git(&dir, &["log", "--format=%s", "main..HEAD"]).unwrap(), "three\ntwo\none", "every pick landed once");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_repo_is_named_by_one_folder_name_and_never_a_path() {
        for good in ["api", "notes-vault-mcp", "app.web", "x_y"] {
            assert_eq!(folder_name(good), Ok(good));
        }
        for bad in ["", "..", "../x", "a/b", "/etc", ".hidden", "-x", "a\\b", "a\nb"] {
            assert!(folder_name(bad).is_err(), "{bad:?}");
            assert!(locate(bad).unwrap_err().contains("is not a repo's folder name"), "{bad:?}: refused before anything is cloned");
        }
    }

    #[test]
    fn the_port_is_read_from_env_lines_in_their_usual_shapes() {
        assert_eq!(port_in_env("RAILS_ENV=development\nPORT=3002\n"), Some(3002));
        assert_eq!(port_in_env("export PORT=\"4001\" # set-up-worktree\n"), Some(4001));
        assert_eq!(port_in_env("PORT = '5173'"), Some(5173));
        assert_eq!(port_in_env("PORT=3000\nPORT=3003\n"), Some(3003), "the last assignment wins, as in a dotenv loader");
        assert_eq!(port_in_env("DATABASE_PORT=5432\nPORTAL=1\n# PORT=3009\n"), None);
        assert_eq!(port_in_env("PORT=\n"), None);
    }

    #[test]
    fn the_port_is_read_from_the_setup_notes_dev_server_line() {
        let note = "# wt2.app set up 2026-10-18 by task search\n- branch search at abc1234\n- dev server `bin/dev` on port 3002\n- verified one test file\n";
        assert_eq!(port_in_note(note), Some(3002));
        assert_eq!(port_in_note("- dev server `bin/rails s --port=3004`"), Some(3004));
        assert_eq!(port_in_note("- dev server PORT=3005 npm run dev"), Some(3005));
        assert_eq!(port_in_note("- reported done\n- no port picked"), None);
    }

    #[test]
    fn a_worktrees_port_comes_from_its_env_else_its_setup_note_else_nowhere() {
        let dir = std::env::temp_dir().join(format!("kebbie-port-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let main = dir.join("app");
        let tree = dir.join("wt2.app");
        std::fs::create_dir_all(&main).unwrap();
        for args in [&["init", "--quiet"][..], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "one"]] {
            git(&main, args).unwrap();
        }
        git(&main, &["worktree", "add", "--quiet", "--detach", tree.to_str().unwrap()]).unwrap();
        assert_eq!(worktree_port(&tree), None);
        std::fs::write(setup_note(&tree).unwrap(), "# wt2.app set up\n- dev server `bin/dev` on port 3002\n").unwrap();
        assert_eq!(worktree_port(&tree), Some(3002));
        std::fs::write(tree.join(".env"), "PORT=3012\n").unwrap();
        assert_eq!(worktree_port(&tree), Some(3012));
        assert_eq!(worktree_port(&main), None, "the main checkout's note is not a worktree's");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_checkout_with_a_worktree_pool_next_to_it_is_found_without_a_space_open() {
        let root = std::env::temp_dir().join(format!("kebbie-pooled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["shop/.git", "wt2.shop", "blog/.git", "wtx.blog", "gronare/api/.git", "gronare/wt1.api", "notes"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        assert_eq!(pooled_under(std::slice::from_ref(&root)), [root.join("gronare/api"), root.join("shop")]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_slot_is_named_wt_number_dot_repo_and_read_back_only_in_that_shape() {
        let repo = Path::new("/src/app");
        assert_eq!(slot_path(repo, 3), PathBuf::from("/src/wt3.app"));
        assert_eq!(slot_number(repo, &slot_path(repo, 12)), Some(12));
        assert_eq!(slot_number(repo, Path::new("/src/wt01.app")), Some(1), "a zero-padded number reads as its number");
        for not_a_slot in ["/src/wt.app", "/src/wtx.app", "/src/wt1.app.bak", "/src/wt1.other", "/src/app", "/src/wt1", "/src/wt-1.app", "/src/wt1.App"] {
            assert_eq!(slot_number(repo, Path::new(not_a_slot)), None, "{not_a_slot}");
        }
        assert_eq!(slot_number(Path::new("/src/my.app"), Path::new("/src/wt2.my.app")), Some(2), "a dot in the repo's name is fine");
        assert_eq!(name_of(Path::new("/src/app/")), "app");
        assert_eq!(name_of(Path::new("/")), "");
    }

    fn conflicting(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kebbie-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let main = dir.join("app");
        std::fs::create_dir_all(&main).unwrap();
        let commit = |path: &Path, text: &str| {
            std::fs::write(path.join("file"), text).unwrap();
            git(path, &["add", "file"]).unwrap();
            git(path, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", text]).unwrap();
        };
        git(&main, &["init", "--quiet", "--initial-branch=main"]).unwrap();
        commit(&main, "base");
        let task = dir.join("wt1.app");
        git(&main, &["worktree", "add", "--quiet", "-b", "billing", task.to_str().unwrap()]).unwrap();
        commit(&task, "the task's line");
        commit(&main, "main's line");
        (dir, task)
    }

    fn branch_of(task: &Path) -> Option<String> {
        worktrees(task).unwrap().into_iter().find(|worktree| worktree.path.canonicalize().ok() == task.canonicalize().ok()).unwrap().branch
    }

    #[test]
    fn a_worktree_stopped_in_a_conflicting_rebase_still_names_the_branch_it_rebases() {
        for (style, flag) in [("merge", "--merge"), ("apply", "--apply")] {
            let (dir, task) = conflicting(&format!("rebase-{style}"));
            assert!(git(&task, &["-c", "user.name=t", "-c", "user.email=t@t", "rebase", flag, "main"]).is_err(), "{style}: the rebase stops on the conflict");
            assert!(rebase_in_progress(&task) && git(&task, &["symbolic-ref", "--quiet", "HEAD"]).is_err(), "{style}: git left HEAD detached mid-rebase");
            assert_eq!(branch_of(&task).as_deref(), Some("billing"), "{style}-style rebase");
            git(&task, &["rebase", "--abort"]).unwrap();
            assert_eq!(branch_of(&task).as_deref(), Some("billing"));
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_worktree_stopped_in_a_conflicting_merge_or_cherry_pick_stays_on_its_branch() {
        let (dir, task) = conflicting("merge-pick");
        assert!(git(&task, &["-c", "user.name=t", "-c", "user.email=t@t", "merge", "main"]).is_err());
        assert_eq!(branch_of(&task).as_deref(), Some("billing"), "a merge keeps HEAD on the branch");
        git(&task, &["merge", "--abort"]).unwrap();
        assert!(git(&task, &["-c", "user.name=t", "-c", "user.email=t@t", "cherry-pick", "main"]).is_err());
        assert_eq!(branch_of(&task).as_deref(), Some("billing"), "a cherry-pick keeps HEAD on the branch");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_worktree_path_holding_newlines_stays_one_worktree() {
        let dir = crate::sh::test_dir("worktree-newline");
        let main = dir.join("app");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "--quiet", "--initial-branch=main"]).unwrap();
        git(&main, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "one"]).unwrap();
        let head = git(&main, &["rev-parse", "HEAD"]).unwrap();
        let listed_elsewhere = dir.join("elsewhere");
        let odd = dir.join(format!("wt1\n\nworktree {}\nHEAD {head}\nbranch refs/heads/main\n", listed_elsewhere.display()));
        git(&main, &["worktree", "add", "--quiet", "-b", "billing", odd.to_str().unwrap()]).unwrap();
        let list = worktrees(&main).unwrap();
        assert_eq!(list.len(), 2, "{:?}", list.iter().map(|worktree| &worktree.path).collect::<Vec<_>>());
        assert!(list.iter().all(|worktree| worktree.path != listed_elsewhere));
        let found = list.iter().find(|worktree| worktree.path.file_name() == odd.file_name()).unwrap();
        assert_eq!(found.branch.as_deref(), Some("billing"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_git_without_z_lists_worktrees_from_its_line_form_and_drops_a_path_that_is_no_worktree_of_the_repo() {
        let dir = crate::sh::test_dir("worktree-no-z");
        let main = dir.join("app");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "--quiet", "--initial-branch=main"]).unwrap();
        git(&main, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "one"]).unwrap();
        let head = git(&main, &["rev-parse", "HEAD"]).unwrap();
        let task = dir.join("wt1.app");
        git(&main, &["worktree", "add", "--quiet", "-b", "billing", task.to_str().unwrap()]).unwrap();
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let old_git = |args: &[&str]| -> Result<String> {
            if args.contains(&"-z") {
                return Err("git worktree list --porcelain -z failed: error: unknown switch `z'\nusage: git worktree list [<options>]".to_string());
            }
            Ok(format!("worktree {}\nHEAD {head}\nbranch refs/heads/main\n\nworktree {}\nHEAD {head}\nbranch refs/heads/billing\n\nworktree {}\nHEAD {head}\nbranch refs/heads/main\n\n", main.display(), task.display(), elsewhere.display()))
        };
        let list = listed_from(&main, old_git).unwrap();
        assert_eq!(list.iter().map(|worktree| (worktree.path.clone(), worktree.branch.clone())).collect::<Vec<_>>(), [(main.clone(), Some("main".to_string())), (task.clone(), Some("billing".to_string()))]);
        assert!(listed_from(&main, |_| Err("git worktree list failed: fatal: not a git repository".to_string())).is_err(), "any other failure stays an error");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_worktree_listed_twice_keeps_its_first_entry() {
        let sha = "1".repeat(40);
        let list = listed_worktrees(&format!("worktree /w/app\0HEAD {sha}\0branch refs/heads/main\0\0worktree /w/app\0HEAD {}\0branch refs/heads/other\0\0", "2".repeat(40)));
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].branch.as_deref(), list[0].head.as_deref()), (Some("main"), Some(sha.as_str())));
    }

    #[test]
    fn the_worktree_list_is_read_from_gits_porcelain_output_with_branches_and_detached_heads() {
        let dir = std::env::temp_dir().join(format!("kebbie-worktrees-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let main = dir.join("app");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "--quiet", "--initial-branch=main"]).unwrap();
        git(&main, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", "one"]).unwrap();
        let detached = dir.join("wt1.app");
        let on_branch = dir.join("wt2.app");
        git(&main, &["worktree", "add", "--quiet", "--detach", detached.to_str().unwrap()]).unwrap();
        git(&main, &["worktree", "add", "--quiet", "-b", "billing", on_branch.to_str().unwrap()]).unwrap();
        let list = worktrees(&main).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        let find = |path: &Path| list.iter().find(|worktree| worktree.path.canonicalize().ok() == path.canonicalize().ok()).unwrap();
        assert_eq!(find(&detached).branch, None);
        assert_eq!(find(&on_branch).branch.as_deref(), Some("billing"));
        assert_eq!(main_checkout(&on_branch).unwrap().canonicalize().unwrap(), main.canonicalize().unwrap());
        assert_eq!(main_checkout(&main).unwrap().canonicalize().unwrap(), main.canonicalize().unwrap());
        assert!(main_checkout(&dir).is_err(), "outside a repo there is no main checkout");
        assert!(branch_exists(&main, "billing") && !branch_exists(&main, "search"));
        assert_eq!(ahead_behind(&on_branch, "main").unwrap(), (0, 0));
        assert!(default_branch(&main).unwrap_err().contains("has no first commit on origin yet"), "a repo with nothing on origin is told to push its first commit");
        let _ = std::fs::remove_dir_all(dir);
    }
}

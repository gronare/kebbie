use std::path::{Path, PathBuf};

use crate::config;
use crate::lead::state_dir;
use crate::peers;
use crate::repo::{ahead_behind, checkout_named, default_branch, git, is_sha, main_checkout, name_of};
use crate::sh::Result;
use super::pool::{find_task, task_of};

// The change rev makes where it left upstream, without context or line numbers, so a clean rebase, a reworded message or a squash keeps it.
fn code(path: &Path, upstream: &str, rev: &str) -> Result<String> {
    once_for_shas(&CODES, path, upstream, rev, || {
        let base = git(path, &["merge-base", rev, &crate::repo::tracking(upstream)])?;
        let diff = git(path, &["diff", "-U0", "--no-color", "--no-ext-diff", "--text", "--no-textconv", &base, rev])?;
        Ok(hashed(changed_lines(&diff).as_bytes()))
    })
}

static CODES: super::accept::Cached<String> = std::sync::Mutex::new(None);
static REBASED: super::accept::Cached<bool> = std::sync::Mutex::new(None);
static FINGERPRINTS: super::accept::Cached<String> = std::sync::Mutex::new(None);

// What two full shas make never changes, so the board reads it once however often it refreshes.
fn once_for_shas(cache: &super::accept::Cached<String>, path: &Path, upstream: &str, rev: &str, read: impl FnOnce() -> Result<String>) -> Result<String> {
    if !(is_sha(upstream) && is_sha(rev)) {
        return read();
    }
    super::accept::cached(cache, (&format!("{}\t{upstream}", path.display()), rev), read)
}

// A -U0 diff without its index and hunk lines, so the same change reads alike wherever it sits in the file.
pub(super) fn changed_lines(diff: &str) -> String {
    diff.lines().filter(|line| !(line.starts_with("index ") || line.starts_with("@@"))).collect::<Vec<_>>().join("\n")
}

pub(super) fn hashed(bytes: &[u8]) -> String {
    let mut hasher = Fnv::default();
    hasher.write(bytes);
    format!("{:016x}", hasher.0)
}

pub fn same_code(path: &Path, upstream: &str, one: &str, other: &str) -> bool {
    one == other || matches!((code(path, upstream, one), code(path, upstream, other)), (Ok(one), Ok(other)) if one == other) || rebased(path, upstream, one, other)
}

// A clean rebase can change the diff and not the code: main made one of the same edits, took in a commit, or renamed the file. So where the diffs differ, git says whether other is one rebased.
fn rebased(path: &Path, upstream: &str, one: &str, other: &str) -> bool {
    let named = if is_sha(upstream) { Ok(upstream.to_string()) } else { git(path, &["rev-parse", &crate::repo::tracking(upstream)]) };
    let Ok(upstream) = named else { return false };
    let read = || super::push::is_clean_rebase(path, &upstream, one, other);
    if !(is_sha(one) && is_sha(other)) {
        return read().unwrap_or(false);
    }
    super::accept::cached(&REBASED, (&format!("{}\t{upstream}", path.display()), &format!("{one} {other}")), read).unwrap_or(false)
}

// The same commits, each its message and its change, so a clean rebase keeps them and a split, squash or reword does not.
pub fn same_commits(path: &Path, upstream: &str, one: &str, other: &str) -> bool {
    one == other || matches!((fingerprint_at(path, upstream, one), fingerprint_at(path, upstream, other)), (Ok(one), Ok(other)) if one == other)
}

// One line per commit, of its message and its added or removed lines without line numbers or context, so a clean rebase keeps each line and commits upstream absorbs below the task's own only drop lines.
pub(super) fn fingerprint(path: &Path, upstream: &str) -> Result<String> {
    fingerprint_at(path, upstream, "HEAD")
}

pub(crate) fn fingerprint_at(path: &Path, upstream: &str, rev: &str) -> Result<String> {
    once_for_shas(&FINGERPRINTS, path, upstream, rev, || fingerprint_now(path, upstream, rev))
}

fn fingerprint_now(path: &Path, upstream: &str, rev: &str) -> Result<String> {
    let range = format!("{}..{rev}", crate::repo::tracking(upstream));
    Ok(super::accept::patches(path, &["--reverse", &range])?.iter().map(commit_line).collect::<Vec<_>>().join("\n"))
}

fn commit_line(commit: &super::accept::Patch) -> String {
    let mut hasher = Fnv::default();
    hasher.write(commit.message.as_bytes());
    hasher.write(&[0xff]);
    hasher.write(changed_lines(&commit.changes).trim().as_bytes());
    format!("{:016x}", hasher.0)
}

// After a clean rebase from before to HEAD, a commit whose diff it changed keeps the approval and the acceptance it had; the old lines stay beside the new.
pub(super) fn carry(state: &Path, address: &str, path: &Path, upstream: &str, before: &str) -> Result<()> {
    let head = git(path, &["rev-parse", "HEAD"])?;
    if head == before || !same_code(path, upstream, before, &head) {
        return Ok(());
    }
    let commits = |rev: &str| super::accept::patches(path, &["--reverse", &format!("{}..{rev}", crate::repo::tracking(upstream))]);
    let (old, new) = (commits(before)?, commits(&head)?);
    let pairs: Vec<(usize, usize)> = kept_commits(&old, &new).into_iter().filter(|(was, now)| commit_line(&old[*was]) != commit_line(&new[*now])).collect();
    if pairs.is_empty() {
        return Ok(());
    }
    if let Ok(stored) = std::fs::read_to_string(approval_file(state, address)) {
        let (by, approved) = read_approval(&stored);
        let crossed: Vec<String> = pairs.iter().filter(|(was, _)| approved.lines().any(|line| line.trim() == commit_line(&old[*was]))).map(|(_, now)| commit_line(&new[*now])).collect();
        if !crossed.is_empty() {
            record_approval(state, address, &format!("{}\n{}", approved.trim_end(), crossed.join("\n")), by)?;
        }
    }
    let accepted = super::accept::codes_in(state, address);
    let (was_keys, now_keys) = (super::accept::keys_of(&old), super::accept::keys_of(&new));
    for (was, now) in pairs {
        if accepted.contains(&was_keys[was]) {
            super::accept::set_in(state, address, &now_keys[now], true)?;
        }
    }
    Ok(())
}

// Each new commit beside the old one it came from: a rebase keeps messages and order and only drops commits, so a message is matched in turn, and one it dropped a commit of is left unmatched.
fn kept_commits(old: &[super::accept::Patch], new: &[super::accept::Patch]) -> Vec<(usize, usize)> {
    let named = |commits: &[super::accept::Patch], message: &str| commits.iter().enumerate().filter(|(_, commit)| commit.message == message).map(|(at, _)| at).collect::<Vec<_>>();
    new.iter().enumerate().filter_map(|(now, commit)| {
        let (was, held) = (named(old, &commit.message), named(new, &commit.message));
        (was.len() == held.len()).then(|| held.iter().position(|at| *at == now).map(|turn| (was[turn], now)))?
    }).collect()
}

// An approval covers what goes out while each of its commits, its message and its change, is one the lead checked, in any order, so a move in the push order or a push of the first commits keeps it and a changed line does not.
pub(super) fn covers(approved: &str, current: &str) -> bool {
    let mut approved: Vec<&str> = approved.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let current: Vec<&str> = current.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    !current.is_empty() && current.iter().all(|line| approved.iter().position(|one| one == line).map(|at| approved.remove(at)).is_some())
}

// FNV-1a: stable across Rust versions, unlike DefaultHasher, so an approval survives a kebbie upgrade.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf29ce484222325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
}

pub(super) fn approval_file(state: &Path, address: &str) -> PathBuf {
    state.join("approved").join(address)
}

// Who gave a task's rules approval: the reviewer's check passed, or the user or the lead pushed past it with kebbie approve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovedBy {
    Reviewer,
    User,
    Lead,
}

impl ApprovedBy {
    fn key(self) -> &'static str {
        match self {
            ApprovedBy::Reviewer => "reviewer",
            ApprovedBy::User => "user",
            ApprovedBy::Lead => "lead",
        }
    }

    fn of(key: &str) -> Option<ApprovedBy> {
        [ApprovedBy::Reviewer, ApprovedBy::User, ApprovedBy::Lead].into_iter().find(|by| by.key() == key)
    }
}

const BY: &str = "by: ";

pub(crate) fn record_approval(state: &Path, address: &str, fingerprint: &str, by: ApprovedBy) -> Result<()> {
    crate::state::write(&approval_file(state, address), format!("{BY}{}\n{fingerprint}", by.key()))
}

// A file without its by line was written before kebbie recorded who approved, when only the reviewer's check wrote one unasked.
fn read_approval(stored: &str) -> (ApprovedBy, &str) {
    match stored.split_once('\n') {
        Some((first, rest)) if first.starts_with(BY) => (ApprovedBy::of(first[BY.len()..].trim()).unwrap_or(ApprovedBy::Reviewer), rest),
        None if stored.starts_with(BY) => (ApprovedBy::of(stored[BY.len()..].trim()).unwrap_or(ApprovedBy::Reviewer), ""),
        _ => (ApprovedBy::Reviewer, stored),
    }
}

pub(crate) fn approval_by(state: &Path, address: &str, fingerprint: &str) -> Option<ApprovedBy> {
    let stored = std::fs::read_to_string(approval_file(state, address)).ok()?;
    let (by, approved) = read_approval(&stored);
    covers(approved, fingerprint).then_some(by)
}

pub(crate) fn approval_holds(state: &Path, address: &str, fingerprint: &str) -> bool {
    approval_by(state, address, fingerprint).is_some()
}

fn forget_approval_in(state: &Path, address: &str) {
    let _ = std::fs::remove_file(approval_file(state, address));
}

pub(super) fn forget_approval(task: &str, repo: &Path) {
    if let Ok(state) = state_dir() {
        forget_approval_in(&state, &peers::address(task, &name_of(repo)));
    }
}

// The lead's or the user's word that the task's commits hold to the rules skill, until a commit changes; the reviewer gives it on its own when a task reports ready.
pub fn approve(cwd: &Path, name: Option<&str>) -> Result<String> {
    approve_as(&crate::permit::caller(), cwd, name)
}

fn refused(caller: &crate::permit::Caller) -> String {
    format!("approve is the lead's check of a task's commits; {} cannot approve them", crate::permit::describe(caller))
}

// Whose approval it is: the user's, the lead's, or a project's lead's on its own project's task, as the lead's.
fn approver(state: &Path, caller: &crate::permit::Caller, address: &str) -> Result<ApprovedBy> {
    match crate::permit::for_tasks(state, caller, &[address.to_string()]) {
        crate::permit::Caller::Lead => Ok(ApprovedBy::Lead),
        crate::permit::Caller::User => Ok(ApprovedBy::User),
        other => Err(refused(&other)),
    }
}

// Read from the Claude above, not the folder, which kebbie -C or a cd sets to anything.
fn approve_as(caller: &crate::permit::Caller, cwd: &Path, name: Option<&str>) -> Result<String> {
    use crate::permit::Caller;
    if !matches!(caller, Caller::Lead | Caller::User | Caller::ProjectLead(_)) {
        return Err(refused(caller));
    }
    let repo = main_checkout(cwd)?;
    let slot = find_task(&repo, name, cwd)?;
    let task = task_of(&slot);
    let address = peers::address(task, &name_of(&repo));
    let by = approver(&state_dir()?, caller, &address)?;
    let upstream = default_branch(&repo)?;
    if ahead_behind(&slot.path, &upstream)?.0 == 0 {
        return Err(format!("{task} has no commits to approve"));
    }
    record_approval(&state_dir()?, &address, &fingerprint(&slot.path, &upstream)?, by)?;
    Ok(approved_said(&address, &crate::repo::uncommitted(&slot.path)?))
}

// The approval is of the commits alone, so files left uncommitted never take it back; they keep a push of everything from going out, which the user hears of here.
fn approved_said(address: &str, dirty: &[String]) -> String {
    let approved = format!("{address}'s commits pass the rules check on your word; a new or changed commit takes that back.");
    if dirty.is_empty() {
        return approved;
    }
    format!("{approved} Its uncommitted {} ({}) still keep it from Ready to push: commit or stash them, or push the commits alone from the board's push window with p, which keeps the files as they are.", if dirty.len() == 1 { "file" } else { "files" }, super::and_list(dirty))
}

// What the lead is asked when the reviewer gave no rules verdict, or None when there is nothing new for it to check.
pub fn rules_check(cwd: &Path) -> Result<Option<String>> {
    let repo = main_checkout(cwd)?;
    let slot = find_task(&repo, None, cwd)?;
    let task = task_of(&slot);
    let upstream = default_branch(&repo)?;
    let address = peers::address(task, &name_of(&repo));
    if ahead_behind(&slot.path, &upstream)?.0 == 0 || approved(&slot.path, &upstream, &address) {
        return Ok(None);
    }
    let rules = config::resolve(Some(&repo))?.settings.rules_skill.value;
    let sha = git(&slot.path, &["rev-parse", "--short", "HEAD"])?;
    Ok(Some(format!(
        "{address}{READY_AT}{sha}: check its commits against {} (git -C {} log -p {}..HEAD). When they hold, run \
         kebbie -C {} approve {task}; when one breaks a rule, kebbie tell {address} which commit and what to fix.",
        config::rules_named(&rules), slot.path.display(), crate::repo::tracking(&upstream), repo.display()
    )))
}

const READY_AT: &str = " is ready at ";

pub fn rules_check_task(text: &str) -> Option<&str> {
    text.split_once(READY_AT).map(|(address, _)| address).filter(|address| !address.contains(char::is_whitespace))
}

// What a rules check asks about, its task and sha: "billing@app is ready at a1b2c3d".
pub fn rules_check_subject(text: &str) -> Option<&str> {
    rules_check_task(text)?;
    text.split_once(": ").map(|(subject, _)| subject)
}

// A task still waits for a rules check while it has commits and no approval matches them.
pub fn awaits_check(address: &str) -> bool {
    let Some((task, repo)) = address.split_once('@') else { return false };
    let Some(repo) = checkout_named(repo) else { return false };
    let (Ok(slot), Ok(upstream)) = (find_task(&repo, Some(task), &repo), default_branch(&repo)) else { return false };
    ahead_behind(&slot.path, &upstream).is_ok_and(|(ahead, _)| ahead > 0) && !approved(&slot.path, &upstream, address)
}

pub fn approved(path: &Path, upstream: &str, address: &str) -> bool {
    let Ok(state) = state_dir() else { return false };
    approval_file(&state, address).exists() && fingerprint(path, upstream).is_ok_and(|current| approval_holds(&state, address, &current))
}

pub fn approved_at(path: &Path, tips: &super::SubtaskTips, address: &str) -> Option<ApprovedBy> {
    let state = state_dir().ok()?;
    if !approval_file(&state, address).exists() {
        return None;
    }
    approval_by(&state, address, &fingerprint_at(path, &tips.upstream, &tips.head).ok()?)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::tasks::test_support::*;
    use crate::repo::{ahead_behind, git};
    use crate::tasks::history::{reword, squash};

    #[test]
    fn a_commit_adding_a_png_is_one_fingerprint_line_of_its_own() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let first = commit_png(&slot.path, "a.png", "first logo");
        let before = fingerprint(&slot.path, &upstream).unwrap();
        commit_png(&slot.path, "b.png", "second logo");
        let lines: Vec<String> = fingerprint(&slot.path, &upstream).unwrap().lines().map(str::to_string).collect();
        assert_eq!(lines.len(), 3, "one line per commit, whatever NULs its PNG holds: {lines:?}");
        assert!(before.lines().all(|line| lines.contains(&line.to_string())), "the second commit leaves the first one's line as it was");
        assert_eq!(fingerprint_at(&slot.path, &upstream, &first).unwrap(), before);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn approving_a_task_with_uncommitted_files_says_they_hold_it_and_how_to_push_the_commits_alone() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let approved = fingerprint(&slot.path, &upstream).unwrap();
        std::fs::write(slot.path.join("d"), "a draft that waits on someone else").unwrap();
        assert_eq!(fingerprint(&slot.path, &upstream).unwrap(), approved, "the approval is of the commits, so the draft never takes it back");
        let said = approved_said("billing@app", &crate::repo::uncommitted(&slot.path).unwrap());
        assert!(said.starts_with("billing@app's commits pass the rules check on your word") && said.contains("uncommitted file (d) still keep it from Ready to push") && said.contains("push the commits alone"), "{said}");
        assert!(!approved_said("billing@app", &[]).contains("uncommitted"));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_fingerprint_reads_file_contents_whatever_the_attributes_say() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        std::fs::write(dir.join(".git/info/attributes"), "* -diff\n").unwrap();
        let before = (git(&slot.path, &["rev-parse", "HEAD"]).unwrap(), fingerprint(&slot.path, &upstream).unwrap());
        std::fs::write(slot.path.join("d"), "changed").unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "--no-edit", "-a"]).unwrap();
        let after = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        assert_ne!(fingerprint(&slot.path, &upstream).unwrap(), before.1, "a changed line takes the approval back");
        assert!(!same_code(&slot.path, &upstream, &before.0, &after), "a changed line is other code");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_fingerprint_stands_on_the_stored_commits_whatever_replace_refs_say() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let approved = fingerprint(&slot.path, &upstream).unwrap();
        let head = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        std::fs::write(slot.path.join("d"), "other").unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "--no-edit", "-a"]).unwrap();
        let other = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        git(&slot.path, &["reset", "--quiet", "--hard", &head]).unwrap();
        git(&slot.path, &["replace", &head, &other]).unwrap();
        assert_eq!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        assert!(!same_code(&slot.path, &upstream, &head, &other));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_task_is_read_against_the_remote_tracking_branch_when_a_branch_or_tag_shares_its_name() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let approved = fingerprint(&slot.path, &upstream).unwrap();
        let open = crate::tasks::accept::open_commits(&slot.path, &upstream).unwrap();
        for namesake in [format!("refs/heads/{upstream}"), format!("refs/tags/{upstream}")] {
            git(&dir, &["update-ref", &namesake, "billing"]).unwrap();
            assert_eq!(fingerprint(&slot.path, &upstream).unwrap(), approved, "{namesake}");
            assert_eq!(ahead_behind(&slot.path, &upstream).unwrap(), (1, 0), "{namesake}");
            assert_eq!(crate::tasks::accept::open_commits(&slot.path, &upstream).unwrap(), open, "{namesake}");
            git(&dir, &["update-ref", "-d", &namesake]).unwrap();
        }
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_clean_rebase_keeps_the_fingerprint_and_a_new_or_changed_commit_loses_it() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let approved = fingerprint(&slot.path, &upstream).unwrap();
        land_on_main(&dir, &upstream, |_| ());
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "rebase", "--quiet", &upstream]).unwrap();
        assert_eq!(ahead_behind(&slot.path, &upstream).unwrap(), (1, 0));
        assert_eq!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        let amend = |args: &[&str]| git(&slot.path, &[&["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend"], args].concat()).unwrap();
        amend(&["-m", "fourth, reworded"]);
        assert_ne!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        amend(&["-m", "fourth"]);
        assert_eq!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        std::fs::write(slot.path.join("d"), "changed").unwrap();
        git(&slot.path, &["add", "d"]).unwrap();
        amend(&["--no-edit"]);
        assert_ne!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        std::fs::write(slot.path.join("d"), "d").unwrap();
        git(&slot.path, &["add", "d"]).unwrap();
        amend(&["--no-edit"]);
        assert_eq!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        commit(&slot.path, "e", "fifth");
        assert_ne!(fingerprint(&slot.path, &upstream).unwrap(), approved);
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn an_approval_holds_when_the_default_branch_absorbs_commits_below_the_tasks_own() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let below = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        commit(&slot.path, "e", "fifth");
        let state = std::env::temp_dir().join(format!("kebbie-approvals-absorbed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        record_approval(&state, "billing@app", &fingerprint(&slot.path, &upstream).unwrap(), ApprovedBy::Reviewer).unwrap();
        git(&dir, &["update-ref", &format!("refs/remotes/{upstream}"), &below]).unwrap();
        assert_eq!(ahead_behind(&slot.path, &upstream).unwrap(), (1, 0));
        assert!(approval_holds(&state, "billing@app", &fingerprint(&slot.path, &upstream).unwrap()), "the task's own commit is unchanged; only its range shrank");
        commit(&slot.path, "f", "sixth");
        assert!(!approval_holds(&state, "billing@app", &fingerprint(&slot.path, &upstream).unwrap()), "a commit the lead never saw takes the approval back");
        assert!(covers("a\nb\nc", "b\nc") && covers("a\nb\nc", "a\nb\nc"), "the default branch took in the first ones");
        assert!(covers("a\nb\nc", "c\na\nb") && covers("a\nb\nc", "a\nb"), "a move in the push order, or a push of the first commits, goes out with checked commits only");
        assert!(!covers("a\nb\nc", "a\nd") && !covers("a\nb", "a\na") && !covers("a\nb", ""), "a commit the lead never saw, a second copy of one or nothing is not covered");
        std::fs::remove_dir_all(state).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn an_approval_holds_only_for_the_fingerprint_it_recorded_and_is_gone_once_forgotten() {
        let state = std::env::temp_dir().join(format!("kebbie-approvals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        assert!(!approval_holds(&state, "billing@app", "abc"));
        record_approval(&state, "billing@app", "abc", ApprovedBy::Reviewer).unwrap();
        assert!(approval_holds(&state, "billing@app", "abc"));
        assert!(!approval_holds(&state, "billing@app", "abd"));
        assert!(!approval_holds(&state, "billing@web", "abc"));
        forget_approval_in(&state, "billing@app");
        assert!(!approval_holds(&state, "billing@app", "abc"));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn an_approval_names_who_gave_it_and_a_file_without_the_name_is_the_reviewers() {
        let state = std::env::temp_dir().join(format!("kebbie-approvals-by-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        for by in [ApprovedBy::Reviewer, ApprovedBy::User, ApprovedBy::Lead] {
            record_approval(&state, "billing@app", "a\nb", by).unwrap();
            assert_eq!(approval_by(&state, "billing@app", "a\nb"), Some(by));
            assert_eq!(approval_by(&state, "billing@app", "b"), Some(by), "the default branch took in the first commit");
            assert_eq!(approval_by(&state, "billing@app", "a\nb\nc"), None);
        }
        crate::state::write(&approval_file(&state, "billing@app"), "a\nb").unwrap();
        assert_eq!(approval_by(&state, "billing@app", "a\nb"), Some(ApprovedBy::Reviewer), "a file kebbie wrote before it named who approved");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn only_the_lead_or_the_user_approves_whatever_folder_it_runs_from() {
        use crate::permit::Caller;
        for caller in [Caller::Task("billing@app".to_string()), Caller::Agent] {
            let refused = approve_as(&caller, Path::new("/nowhere"), Some("billing")).unwrap_err();
            assert!(refused.contains("lead's check") && refused.contains(&crate::permit::describe(&caller)), "a task's kebbie -C <worktree> approve is refused too: {refused}");
        }
        for caller in [Caller::Lead, Caller::User] {
            assert!(!approve_as(&caller, Path::new("/nowhere"), Some("billing")).unwrap_err().contains("lead's check"));
        }
    }

    #[test]
    fn a_project_lead_approves_its_own_projects_task_and_no_other() {
        use crate::permit::Caller;
        let state = crate::sh::test_dir("approval-project-lead");
        crate::projects::join(&state, "cart@app", "shop").unwrap();
        crate::projects::join(&state, "invoice@app", "billing").unwrap();
        let shop = Caller::ProjectLead("shop".to_string());
        assert_eq!(approver(&state, &shop, "cart@app").unwrap(), ApprovedBy::Lead);
        assert!(approver(&state, &shop, "invoice@app").unwrap_err().contains("the project lead of shop cannot approve"), "another project's task");
        assert!(approver(&state, &shop, "search@app").is_err(), "a task in no project");
        assert_eq!((approver(&state, &Caller::User, "search@app").unwrap(), approver(&state, &Caller::Lead, "search@app").unwrap()), (ApprovedBy::User, ApprovedBy::Lead));
        let source = include_str!("approval.rs");
        let body = &source[source.find("fn approve_as(").unwrap()..source.find("// The approval is of the commits alone").unwrap()];
        assert!(body.contains("let by = approver(&state_dir()?, caller, &address)?;") && body.contains("record_approval(&state_dir()?, &address, &fingerprint(&slot.path, &upstream)?, by)?"), "approve records only what approver allows");
    }

    #[test]
    fn the_code_survives_a_clean_rebase_a_reword_and_a_squash_and_not_a_changed_line() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        commit(&slot.path, "e", "fifth");
        let reviewed = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        land_on_main(&dir, &upstream, |_| ());
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "rebase", "--quiet", &upstream]).unwrap();
        let head = || git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        assert_ne!(head(), reviewed);
        assert!(same_code(&slot.path, &upstream, &reviewed, &head()), "a clean rebase keeps the reviewed code");
        reword(&slot.path, &head(), "fifth, reworded").unwrap();
        assert!(same_code(&slot.path, &upstream, &reviewed, &head()), "a new message keeps it");
        squash(&slot.path, "fourth and fifth").unwrap();
        assert_eq!(ahead_behind(&slot.path, &upstream).unwrap(), (1, 0));
        assert!(same_code(&slot.path, &upstream, &reviewed, &head()), "a squash keeps it");
        commit(&slot.path, "e", "fifth, changed");
        assert!(!same_code(&slot.path, &upstream, &reviewed, &head()), "a changed line is code the reviewer never read");
        assert!(!same_code(&slot.path, &upstream, "0000000000000000000000000000000000000000", &head()), "a sha that is gone is not the same code");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_fingerprint_is_fnv1a_so_an_approval_survives_a_rust_upgrade() {
        let mut hasher = Fnv::default();
        hasher.write(b"");
        assert_eq!(format!("{:016x}", hasher.0), "cbf29ce484222325");
        let mut hasher = Fnv::default();
        hasher.write(b"a");
        assert_eq!(format!("{:016x}", hasher.0), "af63dc4c8601ec8c");
        let mut split = Fnv::default();
        split.write(b"ab");
        split.write(b"c");
        let mut whole = Fnv::default();
        whole.write(b"abc");
        assert_eq!(split.0, whole.0);
    }
}

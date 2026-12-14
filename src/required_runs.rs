use std::path::Path;

use crate::config::{BeforePush, Settings};
use crate::evidence::{Outcome, Run};
use crate::repo::git;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Full,
    Lint,
    Tests(After),
}

// Why any green test run on HEAD is owed: the review had findings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum After {
    Findings,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Full => "its full suite",
            Kind::Lint => "its lint",
            Kind::Tests(_) => "its tests",
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Kind::Full => "tests.before_push = \"full\"",
            Kind::Lint => "tests.lint_command",
            Kind::Tests(After::Findings) => "its review had findings",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Required {
    pub kind: Kind,
    pub command: String,
}

// The full suite a repo's tasks must pass on HEAD before ready and push; a repo on related, or one that names no full command, asks for none.
pub fn full(settings: &Settings) -> Option<String> {
    settings.tests_full_command.value.clone().filter(|_| settings.tests_before_push.value == BeforePush::Full)
}

// Every run a repo's tasks must have green on HEAD before ready and push: the full suite under tests.before_push = "full", and the lint whenever the repo names one, each command of a lint joined by && on its own.
pub fn required(settings: &Settings) -> Vec<Required> {
    let full = full(settings).map(|command| Required { kind: Kind::Full, command });
    let lint = settings.tests_lint_command.value.iter().flat_map(|lint| crate::evidence::lint_parts(lint)).map(|command| Required { kind: Kind::Lint, command });
    full.into_iter().chain(lint).collect()
}

fn counts(run: &Run, required: &Required) -> bool {
    let same_runner = run.runner.trim_start_matches("./") == required.command.trim_start_matches("./");
    match required.kind {
        Kind::Full => same_runner && crate::evidence::whole_run(&run.command, &required.command),
        Kind::Lint => same_runner && crate::evidence::exact_run(&run.command, &required.command),
        Kind::Tests(_) => true,
    }
}

// What stands between the task and a required run on HEAD: none, or why its runs do not count.
pub fn missing(runs: &[Run], required: &Required, on_head: impl Fn(&Run) -> bool) -> Option<String> {
    if runs.iter().any(|run| run.result == Outcome::Passed && counts(run, required) && on_head(run)) {
        return None;
    }
    Some(match runs.iter().rev().find(|run| counts(run, required)) {
        None => "kebbie recorded no run of it in this task".to_string(),
        Some(run) if run.result == Outcome::Failed => format!("its latest run failed at {}", run.short()),
        Some(run) if run.result == Outcome::Unknown => format!("kebbie could not read how its latest run ended ({})", if run.why.is_empty() { "no result" } else { &run.why }),
        Some(run) => format!("its latest green run was at {}, and HEAD holds other code since", run.short()),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Owed {
    pub required: Required,
    pub why: String,
}

#[derive(Debug)]
pub struct Gap {
    pub owed: Vec<Owed>,
    pub from_main: Option<FromMain>,
}

// What a ready report owes, and the lint red on HEAD it was let off because the error came from the default branch and is fixed there.
#[derive(Debug, Default)]
pub struct Owing {
    pub gap: Option<Gap>,
    pub from_main: Option<FromMain>,
}

// The lint red on HEAD may have come with the branch's base: the default branch has moved on from where the branch left it, and no run disproves it. `shown` once the lint's latest runs are red on the base's tree and green on a commit of the default branch since, `fixed`.
#[derive(Clone, Debug, PartialEq)]
pub struct FromMain {
    pub lint: String,
    pub upstream: String,
    pub base: String,
    pub fixed: Option<String>,
    pub shown: bool,
}

impl Gap {
    // "its full suite", "its lint", or both, as the subject of a sentence.
    pub fn names(&self) -> String {
        self.distinct(|owed| owed.required.kind.name()).join(" and ")
    }

    pub fn commands(&self) -> String {
        self.joined(|owed| if owed.required.command.is_empty() { "the tests that cover your change".to_string() } else { format!("`{}`", owed.required.command) })
    }

    fn settings(&self) -> String {
        self.distinct(|owed| owed.required.kind.setting()).join(", ")
    }

    fn distinct(&self, each: impl Fn(&Owed) -> &'static str) -> Vec<&'static str> {
        let mut seen: Vec<&'static str> = Vec::new();
        for owed in &self.owed {
            if !seen.contains(&each(owed)) {
                seen.push(each(owed));
            }
        }
        seen
    }

    fn whys(&self) -> String {
        if let [owed] = self.owed.as_slice() {
            return owed.why.clone();
        }
        self.owed.iter().map(|owed| format!("for `{}`, {}", owed.required.command, owed.why)).collect::<Vec<_>>().join("; ")
    }

    fn joined(&self, each: impl Fn(&Owed) -> String) -> String {
        self.owed.iter().map(each).collect::<Vec<_>>().join(" and ")
    }
}

// The required runs a ready report still owes on HEAD; a run counts on the code it ran on, so one run before committing counts for the commit that holds the same tree. What kebbie cannot read is an error, so the gate stays shut.
pub fn owed(worktree: &Path, address: &str, excused: Option<&str>) -> crate::sh::Result<Owing> {
    let state = crate::lead::state_dir().map_err(unreadable("its state folder"))?;
    owed_in(&state, worktree, address, had_findings(&state, address)?, excused.map(str::to_string))
}

fn unreadable(what: &str) -> impl Fn(String) -> String + '_ {
    move |error| format!("kebbie cannot tell which test and lint runs this task owes, as it could not read {what} ({error}); fix that and try again")
}

// The review's latest verdict asked for changes the task makes in code, not only for the user's confirmation; no verdict file is no review, one kebbie cannot read or parse is an error.
fn had_findings(state: &Path, address: &str) -> crate::sh::Result<bool> {
    let file = crate::review::verdict_file(state, address);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(unreadable("the review's verdict")(error.to_string())),
    };
    let verdict = crate::review::parse_verdict(&text).ok_or_else(|| unreadable("the review's verdict")(format!("{} holds no verdict", file.display())))?;
    Ok(!verdict.ok && !verdict.asks_only_confirmation())
}

// HEAD holds the code a run ran on, rebased onto the default branch without a change of its own, which counts only while no run of the same command ran on HEAD's own code: each of HEAD's commits changes the same lines as one the run held, and each the run held that HEAD lacks reached the default branch, as a push of the first commits leaves it.
fn rebased_cleanly(worktree: &Path, upstream: &str, ran: &str, head: &str) -> bool {
    let codes = |range: String| crate::tasks::commit_codes(worktree, &[&range]).map(|codes| codes.into_iter().map(|(_, code)| code).collect::<Vec<_>>());
    let Ok(ran_base) = git(worktree, &["merge-base", ran, upstream]) else { return false };
    let (Ok(tested), Ok(now), Ok(landed)) = (codes(format!("{ran_base}..{ran}")), codes(format!("{upstream}..{head}")), codes(format!("{ran_base}..{upstream}"))) else { return false };
    holds_cleanly(tested, &now, &landed)
}

fn holds_cleanly(mut tested: Vec<String>, now: &[String], landed: &[String]) -> bool {
    if now.is_empty() {
        return false;
    }
    for code in now {
        let Some(at) = tested.iter().position(|held| held == code) else { return false };
        tested.remove(at);
    }
    tested.iter().all(|left| landed.contains(left))
}

// The branch's commits since the default branch, each with its own change, for asking which of them hold a run's code rebased cleanly; each run's code is read once.
pub struct Rebased {
    worktree: std::path::PathBuf,
    upstream: String,
    branch: Vec<(String, String)>,
    ran: std::cell::RefCell<std::collections::HashMap<String, Option<Held>>>,
}

// What a run's code held since it left the default branch, and what reached the default branch since, as each commit's own change.
type Held = (Vec<String>, Vec<String>);

impl Rebased {
    pub fn read(worktree: &Path, upstream: &str, head: &str) -> Option<Rebased> {
        let branch = crate::tasks::commit_codes(worktree, &["--reverse", &format!("{upstream}..{head}")]).ok()?;
        Some(Rebased { worktree: worktree.to_path_buf(), upstream: upstream.to_string(), branch, ran: Default::default() })
    }

    // The branch's commits, its last left out, that hold the code a run on `ran` tested, rebased onto the default branch without a change: a push's rebase leaves each part end so, while the last holds what the rebase put together and runs again.
    pub fn carried(&self, ran: &str) -> Vec<String> {
        let Some((last, earlier)) = self.branch.split_last() else { return Vec::new() };
        if earlier.is_empty() || last.0 == ran {
            return Vec::new();
        }
        let read = || {
            let codes = |range: String| crate::tasks::commit_codes(&self.worktree, &[&range]).ok().map(|codes| codes.into_iter().map(|(_, code)| code).collect::<Vec<_>>());
            let base = git(&self.worktree, &["merge-base", ran, &self.upstream]).ok()?;
            Some((codes(format!("{base}..{ran}"))?, codes(format!("{base}..{}", self.upstream))?))
        };
        let known = self.ran.borrow_mut().entry(ran.to_string()).or_insert_with(read).clone();
        let Some((tested, landed)) = known else { return Vec::new() };
        let codes: Vec<String> = earlier.iter().map(|(_, code)| code.clone()).collect();
        (0..earlier.len()).filter(|&end| holds_cleanly(tested.clone(), &codes[..=end], &landed)).map(|end| earlier[end].0.clone()).collect()
    }
}

// The files whose presence anywhere in the tree says a test runner can run there, the built-in test commands' among them.
const RUNNER_FILES: [&str; 16] = ["Cargo.toml", "package.json", "pyproject.toml", "setup.py", "setup.cfg", "pytest.ini", "tox.ini", "go.mod", "Gemfile", "mix.exs", "composer.json", "pom.xml", "build.gradle", "build.gradle.kts", "Makefile", "justfile"];

// Whether a test run can be made in this task at all: the repo names a test command, the task recorded a test run, or HEAD holds a test runner's file; a repo of skills or notes holds none, so its review findings owe no run that cannot happen. What kebbie cannot read counts as runnable, so the gate stays shut.
pub fn can_test(settings: &Settings, tests: &[Run], worktree: &Path) -> bool {
    if !settings.test_commands.value.is_empty() || settings.tests_full_command.value.is_some() || !tests.is_empty() {
        return true;
    }
    let Ok(files) = git(worktree, &["ls-tree", "-r", "--name-only", "HEAD"]) else { return true };
    files.lines().any(|file| RUNNER_FILES.contains(&file.rsplit('/').next().unwrap_or(file)))
}

// The test command a task is pointed to when any green test run will do: the one it ran last, else the repo's first named one.
fn suggested(settings: &Settings, tests: &[Run]) -> String {
    tests.last().map(|run| run.runner.clone()).or_else(|| settings.test_commands.value.first().cloned()).unwrap_or_default()
}

// Whether the change since the task's latest green test run, or with none since its branch left the default branch, touches only files the repo's CI starts no test run for, so no test could see what the findings changed.
fn unseen_by_tests(worktree: &Path, tests: &[Run], upstream: Option<&str>) -> bool {
    let green = tests.iter().rev().find(|run| run.result == Outcome::Passed).map(|run| run.code.clone());
    let Some(from) = green.or_else(|| upstream.and_then(|upstream| git(worktree, &["merge-base", "HEAD", upstream]).ok())) else { return false };
    crate::ci_skips::unseen_since(worktree, &from, "HEAD")
}

fn owed_in(state: &Path, worktree: &Path, address: &str, findings: bool, excused: Option<String>) -> crate::sh::Result<Owing> {
    let settings = crate::config::resolve(Some(worktree)).map(|loaded| loaded.settings).map_err(unreadable("the repo's config"))?;
    crate::evidence::settle(state, address, &crate::evidence::listed_for(&settings), crate::messages::now());
    let head = git(worktree, &["rev-parse", "HEAD"]).map_err(unreadable("the commit the runs must hold"))?;
    let head_tree = crate::evidence::tree_of(worktree, &head);
    let upstream = crate::repo::main_checkout(worktree).and_then(|repo| crate::repo::default_branch(&repo)).map(|upstream| crate::repo::tracking(&upstream)).ok();
    let on_head = |run: &Run| run.code == head || (head_tree.is_some() && crate::evidence::tree_of(worktree, &run.code) == head_tree);
    let judged = std::cell::RefCell::new(std::collections::HashMap::<String, bool>::new());
    let carried = |run: &Run| {
        if let Some(known) = judged.borrow().get(&run.code) {
            return *known;
        }
        let holds = upstream.as_deref().is_some_and(|upstream| rebased_cleanly(worktree, upstream, &run.code, &head));
        judged.borrow_mut().insert(run.code.clone(), holds);
        holds
    };
    let (tests, lints) = (crate::evidence::runs_in(state, address), crate::evidence::lint_runs_in(state, address));
    let mut required = required(&settings);
    if findings && !required.iter().any(|required| required.kind == Kind::Full) && can_test(&settings, &tests, worktree) && !unseen_by_tests(worktree, &tests, upstream.as_deref()) {
        required.push(Required { kind: Kind::Tests(After::Findings), command: suggested(&settings, &tests) });
    }
    if required.is_empty() {
        return Ok(Owing::default());
    }
    // A red test run whose cause the task found and leaves red answers the test run owed on HEAD while it is the latest and ran on HEAD's code; the lint and the full suite still need theirs.
    let excused_on_head = excused.is_some_and(|code| crate::evidence::latest(&tests).is_some_and(|run| run.result == Outcome::Failed && run.code == code && on_head(run)));
    let mut owed: Vec<Owed> = required.into_iter().filter(|required| !(excused_on_head && matches!(required.kind, Kind::Tests(_)))).filter_map(|required| {
        let runs = match required.kind { Kind::Full | Kind::Tests(_) => &tests, Kind::Lint => &lints };
        let ran_on_head = runs.iter().any(|run| counts(run, &required) && on_head(run));
        missing(runs, &required, |run| on_head(run) || (!ran_on_head && carried(run))).map(|why| Owed { required, why })
    }).collect();
    let from_main = owed.iter().find(|owed| owed.required.kind == Kind::Lint).and_then(|owed| from_main(worktree, &head, &lints, &owed.required));
    let shown = from_main.clone().filter(|from_main| from_main.shown);
    if let Some(shown) = &shown {
        owed.retain(|owed| !(owed.required.kind == Kind::Lint && owed.required.command == shown.lint));
    }
    let gap = (!owed.is_empty()).then(|| Gap { owed, from_main: from_main.filter(|from_main| !from_main.shown) });
    Ok(Owing { gap, from_main: shown })
}

// Whether the lint red on HEAD came from the default branch, by the lint's latest run on each tree: red on HEAD's, red on the base's and green on a commit of the default branch since shows it, also once that branch moved on again; a green run on the base or a red one there rules it out.
fn from_main(worktree: &Path, head: &str, lints: &[Run], lint: &Required) -> Option<FromMain> {
    let upstream = crate::repo::main_checkout(worktree).and_then(|repo| crate::repo::default_branch(&repo)).ok()?;
    let tip = git(worktree, &["rev-parse", &crate::repo::tracking(&upstream)]).ok()?;
    let base = git(worktree, &["merge-base", head, &tip]).ok()?;
    if base == tip {
        return None;
    }
    let ran: Vec<(Option<String>, Outcome)> = lints.iter().filter(|run| counts(run, lint)).map(|run| (crate::evidence::tree_of(worktree, &run.code), run.result)).collect();
    let latest_on = |rev: &str| {
        let tree = crate::evidence::tree_of(worktree, rev)?;
        ran.iter().rev().find(|(ran_on, _)| ran_on.as_deref() == Some(tree.as_str())).map(|(_, result)| *result)
    };
    if latest_on(head) != Some(Outcome::Failed) {
        return None;
    }
    let since = git(worktree, &["log", "--format=%H %T", &format!("{base}..{tip}")]).ok()?;
    let since: Vec<(&str, &str)> = since.lines().filter_map(|line| line.split_once(' ')).collect();
    let on_main = ran.iter().rev().find_map(|(ran_on, result)| since.iter().find(|(_, tree)| ran_on.as_deref() == Some(*tree)).map(|(commit, _)| (commit.to_string(), *result)));
    let on_base = latest_on(&base);
    if on_base == Some(Outcome::Passed) || on_main.as_ref().is_some_and(|(_, result)| *result == Outcome::Failed) {
        return None;
    }
    let fixed = on_main.filter(|(_, result)| *result == Outcome::Passed).map(|(commit, _)| commit);
    Some(FromMain { lint: lint.command.clone(), upstream, base, shown: on_base == Some(Outcome::Failed) && fixed.is_some(), fixed })
}

impl FromMain {
    // How a task shows it, put on its own branch: a detached worktree would be free to the pool.
    fn how_to_show(&self) -> String {
        let base = short(&self.base);
        format!(
            " When the lint fails on code that came from {upstream}, which has fixed it since your branch left it at {base}, show that instead, with your work committed and each step as a command of its own, since kebbie reads the code a run ran on once its line ends: put the base's code in your worktree with `git restore --source={base} --staged --worktree :/`, run `{lint}`, do the same with `--source={upstream}`, put your own code back with `git restore --source=HEAD --staged --worktree :/`, and report ready again. Stay on your branch: never check out another commit.",
            upstream = self.upstream, lint = self.lint
        )
    }

    // What the ready report says when kebbie took it with the lint red.
    pub fn taken(&self) -> String {
        format!(
            " kebbie took it with your lint red: `{lint}` fails too where your branch left {upstream} ({base}) and passes on {upstream} at {fixed}, so the error comes from {upstream} and is fixed there. The push rebases your branch onto {upstream} and sends it out as it stands.",
            lint = self.lint, upstream = self.upstream, base = short(&self.base), fixed = short(self.fixed.as_deref().unwrap_or_default())
        )
    }
}

fn short(sha: &str) -> &str {
    &sha[..7.min(sha.len())]
}

pub fn report_refusal(gap: &Gap) -> String {
    format!(
        "Not reported ready: this repo takes a ready report only on a green run of {} on HEAD ({}), and {}. Run {} in your worktree, each as a command of its own with no pipe after it, then report ready again; when one stays red on something your change did not cause, raise it with kebbie obstacle.",
        gap.names(), gap.settings(), gap.whys(), gap.commands()
    ) + &gap.from_main.as_ref().map(FromMain::how_to_show).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(command: &str, runner: &str, result: Outcome, code: &str) -> Run {
        Run { command: command.to_string(), runner: runner.to_string(), result, code: code.to_string(), sha: code.to_string(), ..Run::default() }
    }

    fn full(command: &str) -> Required {
        Required { kind: Kind::Full, command: command.to_string() }
    }

    fn lint(command: &str) -> Required {
        Required { kind: Kind::Lint, command: command.to_string() }
    }

    #[test]
    fn only_a_green_whole_run_of_the_full_command_on_head_counts() {
        let on = |code: &'static str| move |run: &Run| run.code == code;
        let cmd = "cargo test --locked";
        let req = full(cmd);
        assert_eq!(missing(&[run("cargo test --locked", cmd, Outcome::Passed, "head")], &req, on("head")), None);
        assert_eq!(missing(&[run("cd w && KEBBIE_STATE_DIR=x cargo test --locked -q 2>&1", cmd, Outcome::Passed, "head")], &req, on("head")), None, "flags and a redirection keep it whole");
        assert_eq!(missing(&[run("cargo test --locked evidence", cmd, Outcome::Passed, "head")], &req, on("head")).as_deref(), Some("kebbie recorded no run of it in this task"), "a filtered run is not the full suite");
        assert_eq!(missing(&[run("cargo test", "cargo test", Outcome::Passed, "head")], &req, on("head")).as_deref(), Some("kebbie recorded no run of it in this task"), "another command is not it");
        assert_eq!(missing(&[run("cargo test --locked", cmd, Outcome::Passed, "old1234")], &req, on("head")).as_deref(), Some("its latest green run was at old1234, and HEAD holds other code since"));
        assert_eq!(missing(&[run("cargo test --locked", cmd, Outcome::Passed, "head"), run("cargo test --locked", cmd, Outcome::Failed, "head")], &req, on("head")), None, "a green run on HEAD counts whatever came after; the red gate judges the latest run");
        assert_eq!(missing(&[run("cargo test --locked", cmd, Outcome::Failed, "abcdef0123")], &req, on("head")).as_deref(), Some("its latest run failed at abcdef0"));
        assert_eq!(missing(&[run("./scripts/check.sh", "scripts/check.sh", Outcome::Passed, "head")], &full("scripts/check.sh"), on("head")), None, "a leading ./ runs the same script");
    }

    #[test]
    fn only_a_green_run_of_exactly_the_lint_command_on_head_counts() {
        let on = |code: &'static str| move |run: &Run| run.code == code;
        let cmd = "cargo clippy --locked --all-targets -- -D warnings";
        let req = lint(cmd);
        assert_eq!(missing(&[run(cmd, cmd, Outcome::Passed, "head")], &req, on("head")), None);
        assert_eq!(missing(&[run(&format!("cd w && {cmd} 2>&1"), cmd, Outcome::Passed, "head")], &req, on("head")), None, "cd and a redirection keep it the same run");
        assert_eq!(missing(&[run(&format!("{cmd} -A clippy::all"), cmd, Outcome::Passed, "head")], &req, on("head")).as_deref(), Some("kebbie recorded no run of it in this task"), "a lint with warnings allowed is not the repo's lint");
        assert_eq!(missing(&[run(cmd, cmd, Outcome::Passed, "old1234")], &req, on("head")).as_deref(), Some("its latest green run was at old1234, and HEAD holds other code since"), "a rebase gives HEAD other code, so the lint runs again");
        assert_eq!(missing(&[run(cmd, cmd, Outcome::Failed, "head")], &req, on("head")).as_deref(), Some("its latest run failed at head"));
        assert_eq!(missing(&[run("cargo test --locked", "cargo test --locked", Outcome::Passed, "head")], &req, on("head")).as_deref(), Some("kebbie recorded no run of it in this task"), "a test run is no lint run");
    }

    #[test]
    fn a_repo_asks_for_the_full_suite_under_full_and_for_its_lint_whenever_it_names_one() {
        let mut settings = crate::config::settings(&crate::config::Worktree::default(), &crate::config::Machine::default());
        assert_eq!(required(&settings), [], "related with no lint is the default");
        settings.tests_full_command.value = Some("uv run pytest -q".to_string());
        assert_eq!(required(&settings), [], "a full command alone changes nothing");
        settings.tests_lint_command.value = Some("ruff check".to_string());
        assert_eq!(required(&settings), [lint("ruff check")], "the lint is required on related too");
        settings.tests_before_push.value = BeforePush::Full;
        assert_eq!(required(&settings), [full("uv run pytest -q"), lint("ruff check")]);
        settings.tests_full_command.value = None;
        assert_eq!(required(&settings), [lint("ruff check")], "full without a command stays on related, and doctor says so");
        settings.tests_lint_command.value = Some("cargo fmt --check && cargo clippy -- -D warnings".to_string());
        let both = required(&settings);
        assert_eq!(both, [lint("cargo fmt --check"), lint("cargo clippy -- -D warnings")], "each command of a lint joined by && is owed on its own");
        let line = "cargo fmt --check && cargo clippy -- -D warnings";
        let on = |run: &Run| run.code == "head";
        assert!(both.iter().all(|required| missing(&[run(line, "cargo fmt --check", Outcome::Passed, "head"), run(line, "cargo clippy -- -D warnings", Outcome::Passed, "head")], required, on).is_none()), "the line run word for word answers both");
        let gap = Gap { owed: both.into_iter().map(|required| Owed { required, why: "no run".to_string() }).collect(), from_main: None };
        assert!(report_refusal(&gap).contains("green run of its lint on HEAD (tests.lint_command)"), "{}", report_refusal(&gap));
    }

    #[test]
    fn the_gate_stays_shut_when_kebbie_cannot_read_the_repos_config() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        let file = crate::config::repo_file(&dir);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "[tests\nlint_command = ").unwrap();
        let refused = owed(&slot.path, &address, None).map(|_| ()).unwrap_err();
        assert!(refused.contains("could not read the repo's config"), "{refused}");
        let _ = std::fs::remove_file(file);
        let state = crate::lead::state_dir().unwrap();
        let verdict = crate::review::verdict_file(&state, &address);
        std::fs::create_dir_all(verdict.parent().unwrap()).unwrap();
        std::fs::write(&verdict, "half a verdi").unwrap();
        assert!(owed(&slot.path, &address, None).map(|_| ()).unwrap_err().contains("could not read the review's verdict"), "a verdict kebbie cannot parse never reads as no findings");
        let _ = std::fs::remove_file(&verdict);
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_none(), "no verdict at all is no review");
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_whose_only_test_run_kebbie_could_not_read_owes_no_run_after_a_rebase_it_never_had() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        let head = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        crate::evidence::save(&state, &address, &Run { command: "cargo test 2>&1 | tail -3".to_string(), runner: "cargo test".to_string(), result: Outcome::Unknown, sha: head.clone(), code: head, ..Run::default() }).unwrap();
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_none(), "the default branch has not moved under the task");
        let _ = std::fs::remove_file(crate::evidence::file(&state, &address));
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn after_findings_a_ready_report_owes_a_green_test_run_on_heads_tree_and_a_reworded_commit_keeps_it() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        crate::tasks::test_support::commit(&slot.path, "Cargo.toml", "[package]\n");
        let head = || git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        let verdict = crate::review::verdict_file(&state, &address);
        std::fs::create_dir_all(verdict.parent().unwrap()).unwrap();
        let owed_kinds = || owed(&slot.path, &address, None).unwrap().gap.map(|gap| gap.owed.iter().map(|owed| owed.required.kind).collect::<Vec<_>>());
        assert_eq!(owed_kinds(), None, "no review, nothing owed in a repo on related");
        std::fs::write(&verdict, format!("verdict: changes\nreviewed: {}\n\n- confirm: is the new wording what you want\n", head())).unwrap();
        assert_eq!(owed_kinds(), None, "a finding only the user can settle asks for no test run");
        std::fs::write(&verdict, format!("verdict: changes\nreviewed: {}\n\n- src/billing.rs:3 the total drops the tax\n", head())).unwrap();
        assert_eq!(owed_kinds(), Some(vec![Kind::Tests(After::Findings)]));
        let run = |code: &str, result: Outcome| crate::evidence::save(&state, &address, &Run { command: "cargo test --lib billing".to_string(), runner: "cargo test".to_string(), result, sha: code.to_string(), code: code.to_string(), ..Run::default() }).unwrap();
        run(&head(), Outcome::Failed);
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| report_refusal(&gap).contains("green run of its tests on HEAD (its review had findings)")));
        assert!(owed(&slot.path, &address, Some(&head())).unwrap().gap.is_none(), "a red run on HEAD whose cause the task found and leaves red, with --red-cause, answers the findings");
        let tested = head();
        run(&tested, Outcome::Passed);
        assert_eq!(owed_kinds(), None, "any green test run on HEAD answers the findings");
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "reworded"]).unwrap();
        assert_ne!(head(), tested);
        assert_eq!(owed_kinds(), None, "a reworded commit holds the same tree, so the run still counts");
        crate::tasks::test_support::commit(&slot.path, "fix", "the fix after the run");
        assert_eq!(owed_kinds(), Some(vec![Kind::Tests(After::Findings)]), "code committed after the run is untested");
        let older = head();
        crate::tasks::test_support::commit(&slot.path, "more", "more after the red run");
        run(&older, Outcome::Failed);
        assert!(owed(&slot.path, &address, Some(&older)).unwrap().gap.is_some(), "a red run on older code excuses nothing on HEAD");
        let _ = std::fs::remove_file(verdict);
        let _ = std::fs::remove_file(crate::evidence::file(&state, &address));
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn after_findings_a_task_in_a_repo_that_can_run_no_test_owes_no_run() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("skills");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("skills", &crate::repo::name_of(&dir));
        let head = crate::tasks::test_support::commit(&slot.path, "SKILL.md", "reword the skill");
        let verdict = crate::review::verdict_file(&state, &address);
        std::fs::create_dir_all(verdict.parent().unwrap()).unwrap();
        std::fs::write(&verdict, format!("verdict: changes\nreviewed: {head}\n\n- SKILL.md:1 the heading names the wrong step\n")).unwrap();
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_none(), "no test command, no runner's file and no run: the findings owe no run that cannot happen");
        crate::tasks::test_support::commit(&slot.path, "Makefile", "test:\n\ttrue\n");
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| gap.owed.iter().any(|owed| owed.required.kind == Kind::Tests(After::Findings))), "a runner's file in the tree can run tests, so the findings owe one");
        let _ = std::fs::remove_file(verdict);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn after_findings_a_change_only_to_files_ci_runs_no_test_for_owes_no_run() {
        use crate::tasks::test_support::{cleanup, commit, task_with_a_commit, upstream_commit};
        let (dir, origin, slot, upstream) = task_with_a_commit("docs");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("docs", &crate::repo::name_of(&dir));
        std::fs::create_dir_all(dir.join(".github/workflows")).unwrap();
        upstream_commit(&dir, "Cargo.toml", "[package]\n", "a crate");
        upstream_commit(&dir, ".github/workflows/ci.yml", "on:\n  push:\n    paths-ignore: ['docs/**', '**.md', 'd']\n  pull_request:\n    paths-ignore: ['docs/**', '**.md', 'd']\njobs: {}\n", "CI skips docs");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        std::fs::create_dir_all(slot.path.join("docs")).unwrap();
        let head = commit(&slot.path, "docs/guide.md", "reword the guide");
        let verdict = crate::review::verdict_file(&state, &address);
        std::fs::create_dir_all(verdict.parent().unwrap()).unwrap();
        std::fs::write(&verdict, format!("verdict: changes\nreviewed: {head}\n\n- docs/guide.md:1 the table header names the wrong column\n")).unwrap();
        let owes = || owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| gap.owed.iter().any(|owed| owed.required.kind == Kind::Tests(After::Findings)));
        let fixed = commit(&slot.path, "README.md", "fix the header");
        assert!(!owes(), "every file the branch changes is one CI starts no test run for, so the findings owe no run that could see them");
        assert_eq!(crate::evidence::brief_for(&state, &address, &slot.path, &fixed, &[], Some(&upstream)), crate::evidence::CI_SKIPS, "nor does the reviewer ask for one");
        std::fs::create_dir_all(slot.path.join("src")).unwrap();
        let code = commit(&slot.path, "src/lib.rs", "pub fn f() {}");
        assert!(owes(), "a file CI tests is in the change");
        assert_ne!(crate::evidence::brief_for(&state, &address, &slot.path, &code, &[], Some(&upstream)), crate::evidence::CI_SKIPS);
        crate::evidence::save(&state, &address, &Run { command: "cargo test".to_string(), runner: "cargo test".to_string(), result: Outcome::Passed, sha: code.clone(), code, ..Run::default() }).unwrap();
        assert!(!owes(), "green on HEAD");
        commit(&slot.path, "docs/more.md", "a docs-only fix after the green run");
        assert!(!owes(), "the change since the latest green run is one CI starts no test run for");
        std::fs::write(slot.path.join(".github/workflows/ci.yml"), "on:\n  push:\n    paths-ignore: ['**']\njobs: {}\n").unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "-am", "skip everything"]).unwrap();
        assert!(owes(), "a branch that changes the workflows cannot skip its own run");
        let _ = std::fs::remove_file(verdict);
        let _ = std::fs::remove_file(crate::evidence::file(&state, &address));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_lint_red_on_head_from_main_that_main_has_fixed_holds_no_ready_report() {
        use crate::tasks::test_support::{cleanup, task_with_a_commit, upstream_commit};
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        let cmd = "cargo clippy --locked --all-targets -- -D warnings";
        let file = crate::config::repo_file(&dir);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("[tests]\nlint_command = \"{cmd}\"\n")).unwrap();
        let rev = |rev: &str| git(&slot.path, &["rev-parse", rev]).unwrap();
        let (head, base) = (rev("HEAD"), rev(&upstream));
        let ran = |code: &str, result: Outcome| crate::evidence::save(&state, &address, &Run { command: cmd.to_string(), runner: cmd.to_string(), result, sha: code.to_string(), code: code.to_string(), lint: true, ..Run::default() }).unwrap();
        ran(&head, Outcome::Failed);
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| gap.from_main.is_none()), "on the tip of main, a red lint is the task's own");
        upstream_commit(&dir, "fix", "x", "main fixes its lint");
        let tip = rev(&upstream);
        let owing = owed(&slot.path, &address, None).unwrap();
        let refusal = report_refusal(owing.gap.as_ref().unwrap());
        assert!(owing.from_main.is_none() && refusal.contains(&format!("`git restore --source={} --staged --worktree :/`", &base[..7])) && refusal.contains(&format!("--source={upstream}")) && refusal.contains("each step as a command of its own") && refusal.contains("never check out another commit"), "the refusal says how to show it: {refusal}");
        ran(&base, Outcome::Failed);
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some(), "red on the base alone does not say main fixed it");
        crate::evidence::save(&state, &address, &Run { command: cmd.to_string(), runner: cmd.to_string(), result: Outcome::Unknown, why: "piped".to_string(), sha: tip.clone(), code: tip.clone(), lint: true, ..Run::default() }).unwrap();
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| gap.from_main.is_some_and(|from_main| !from_main.shown && from_main.fixed.is_none())), "a lint run on main whose result kebbie could not read shows nothing fixed");
        ran(&tip, Outcome::Passed);
        let owing = owed(&slot.path, &address, None).unwrap();
        assert!(owing.gap.is_none(), "red on HEAD and on the base, green on the tip: the error came from main");
        let taken = owing.from_main.unwrap().taken();
        assert!(taken.contains(&format!("passes on {upstream} at {}", &tip[..7])) && taken.contains(&format!("the error comes from {upstream} and is fixed there")) && taken.contains("sends it out as it stands"), "{taken}");
        upstream_commit(&dir, "later", "y", "another task's push");
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_none(), "the green run on main's commit still shows it once main moved on");
        ran(&tip, Outcome::Failed);
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| gap.from_main.is_none()), "red on the tip too: main has not fixed it");
        ran(&tip, Outcome::Passed);
        ran(&base, Outcome::Passed);
        assert!(owed(&slot.path, &address, None).unwrap().gap.is_some_and(|gap| gap.from_main.is_none()), "green on the base: the error is the task's");
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(crate::evidence::file(&state, &address));
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_restore_the_refusal_names_gives_a_run_the_bases_tree_and_puts_the_branch_back() {
        let (dir, origin, slot, upstream) = crate::tasks::test_support::task_with_a_commit("billing");
        let base = git(&slot.path, &["rev-parse", &upstream]).unwrap();
        git(&slot.path, &["restore", &format!("--source={}", &base[..7]), "--staged", "--worktree", ":/"]).unwrap();
        let (_, dirty, code) = crate::evidence::snapshot(&slot.path).unwrap();
        assert!(dirty && !slot.path.join("d").exists(), "the task's own file goes with its code");
        assert_eq!(crate::evidence::tree_of(&slot.path, &code), crate::evidence::tree_of(&slot.path, &base), "a lint run then counts on the base's tree");
        git(&slot.path, &["restore", "--source=HEAD", "--staged", "--worktree", ":/"]).unwrap();
        assert_eq!(git(&slot.path, &["status", "--porcelain"]).unwrap(), "", "the branch's code is back as committed");
        assert_eq!(git(&slot.path, &["branch", "--show-current"]).unwrap(), "billing", "it never left the branch, so the pool still sees the task");
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_refusals_name_each_command_to_run() {
        let no_run = |required: Required| Owed { required, why: "kebbie recorded no run of it in this task".to_string() };
        let gap = Gap { owed: vec![no_run(full("uv run pytest -q"))], from_main: None };
        let report = report_refusal(&gap);
        assert!(report.starts_with("Not reported ready:") && report.contains("Run `uv run pytest -q` in your worktree") && report.contains("kebbie obstacle"), "{report}");
        assert!(report.contains("each as a command of its own with no pipe after it") && !report.contains("nothing after it"), "an echo of its exit after the run is what the role recommends: {report}");
        let both = Gap { owed: vec![no_run(full("uv run pytest -q")), no_run(lint("ruff check"))], from_main: None };
        let report = report_refusal(&both);
        assert!(report.contains("green run of its full suite and its lint on HEAD (tests.before_push = \"full\", tests.lint_command)") && report.contains("Run `uv run pytest -q` and `ruff check` in your worktree") && report.contains("for `ruff check`, kebbie recorded no run"), "{report}");
    }

    #[test]
    fn a_clean_rebase_keeps_the_runs_a_ready_report_needs_and_a_change_of_code_does_not() {
        use crate::tasks::test_support::{cleanup, commit, task_with_a_commit, upstream_commit};
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        let cmd = "cargo clippy --locked --all-targets -- -D warnings";
        let file = crate::config::repo_file(&dir);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("[tests]\nlint_command = \"{cmd}\"\n")).unwrap();
        commit(&slot.path, "e", "fifth");
        let head = commit(&slot.path, "f", "sixth");
        crate::evidence::save(&state, &address, &Run { command: cmd.to_string(), runner: cmd.to_string(), result: Outcome::Passed, sha: head.clone(), code: head, lint: true, ..Run::default() }).unwrap();
        let owes = || owed(&slot.path, &address, None).unwrap().gap.is_some();
        assert!(!owes(), "green on HEAD");
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        assert!(!owes(), "a clean rebase over other work keeps the green lint, as it keeps the review's approval");
        let rebased = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        crate::evidence::save(&state, &address, &Run { command: cmd.to_string(), runner: cmd.to_string(), result: Outcome::Failed, sha: rebased.clone(), code: rebased.clone(), lint: true, ..Run::default() }).unwrap();
        assert!(owes(), "a lint red on the rebased code itself outweighs the green run from before the rebase");
        crate::evidence::save(&state, &address, &Run { command: cmd.to_string(), runner: cmd.to_string(), result: Outcome::Passed, sha: rebased.clone(), code: rebased, lint: true, ..Run::default() }).unwrap();
        let rebased_first = git(&slot.path, &["rev-parse", "HEAD~1"]).unwrap();
        git(&dir, &["merge", "--quiet", "--ff-only", &rebased_first]).unwrap();
        upstream_commit(&dir, "later", "y", "another task's push");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        assert_eq!(git(&slot.path, &["log", "--format=%s", &format!("{upstream}..HEAD")]).unwrap(), "sixth", "the first commits went out");
        assert!(!owes(), "the rest, rebased after its first commits were pushed, keeps the run too");
        std::fs::write(slot.path.join("f"), "changed").unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-am", "sixth, changed"]).unwrap();
        assert!(owes(), "code changed after the run is untested");
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(crate::evidence::file(&state, &address));
        cleanup(dir, origin, &slot);
    }
}

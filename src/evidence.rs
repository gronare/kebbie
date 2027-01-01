use std::collections::BTreeMap;
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use kebbie_hub_protocol::{CommitTests, TestsState};
use serde_json::{Value, json};

use crate::lead::state_dir;
use crate::peers;
use crate::repo::{default_branch, git, is_clean, main_checkout, name_of};
use crate::sh::Result;
use crate::tasks;

pub(crate) mod shell;

pub const DEFAULT_COMMANDS: [&str; 16] = [
    "cargo test", "cargo nextest", "bin/rails test", "bundle exec rails test", "bundle exec rspec", "bin/rspec", "rspec",
    "pytest", "python -m pytest", "uv run pytest", "npm test", "npm run test", "pnpm test", "yarn test", "go test", "mix test",
];

const KEPT: usize = 20;
const COMMAND_LIMIT: usize = 300;
const UNRECORDED_KEPT: usize = 3;
const OLDER_SHOWN: usize = 5;
const RUNNER_WORDS: [&str; 4] = ["test", "tests", "spec", "specs"];
const TASK_RUNNERS: [&str; 22] = ["make", "just", "rake", "npm", "pnpm", "yarn", "bun", "deno", "dotnet", "mvn", "gradle", "gradlew", "swift", "zig", "flutter", "dart", "mix", "go", "nx", "turbo", "task", "bundle"];
const NOT_LAUNCHERS: [&str; 30] = ["echo", "printf", "git", "gh", "kebbie", "grep", "rg", "ag", "cat", "less", "head", "tail", "sed", "awk", "man", "which", "type", "ls", "find", "chmod", "cp", "mv", "rm", "touch", "mkdir", "vim", "nano", "code", "diff", "wc"];
const TEST_TOOLS: [&str; 8] = ["jest", "vitest", "mocha", "phpunit", "ctest", "tox", "nox", "bats"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Outcome {
    Passed,
    Failed,
    #[default]
    Unknown,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub command: String,
    pub runner: String,
    pub result: Outcome,
    pub why: String,
    pub exit: Option<i64>,
    pub duration_ms: Option<u64>,
    pub summary: String,
    pub sha: String,
    pub dirty: bool,
    pub code: String,
    pub at: u64,
    pub background: String,
    pub transcript: String,
    pub says: Option<Exit>,
    pub worktree: String,
    pub read_to: u64,
    pub sandboxed: bool,
    pub in_line: usize,
    pub line: usize,
    pub lint: bool,
}

impl Run {
    pub fn to_json(&self) -> Value {
        json!({
            "command": self.command, "runner": self.runner, "result": self.result.name(), "ok": self.result == Outcome::Passed, "why": self.why, "exit": self.exit, "duration_ms": self.duration_ms,
            "summary": self.summary, "sha": self.sha, "dirty": self.dirty, "code": self.code, "at": self.at,
            "background": self.background, "transcript": self.transcript, "says": self.says.map(Exit::key), "worktree": self.worktree, "read_to": self.read_to, "sandboxed": self.sandboxed, "in_line": self.in_line, "line": self.line, "lint": self.lint,
        })
    }

    fn from_json(value: &Value) -> Option<Run> {
        let result = match value["result"].as_str() {
            Some("passed") => Outcome::Passed,
            Some("failed") => Outcome::Failed,
            Some(_) => Outcome::Unknown,
            None => if value["ok"].as_bool()? { Outcome::Passed } else { Outcome::Failed },
        };
        Some(Run {
            command: value["command"].as_str()?.to_string(),
            runner: value["runner"].as_str()?.to_string(),
            result,
            why: value["why"].as_str().unwrap_or_default().to_string(),
            exit: value["exit"].as_i64(),
            duration_ms: value["duration_ms"].as_u64(),
            summary: value["summary"].as_str().unwrap_or_default().to_string(),
            sha: value["sha"].as_str()?.to_string(),
            dirty: value["dirty"].as_bool().unwrap_or(false),
            code: value["code"].as_str()?.to_string(),
            at: value["at"].as_u64().unwrap_or(0),
            background: value["background"].as_str().unwrap_or_default().to_string(),
            transcript: value["transcript"].as_str().unwrap_or_default().to_string(),
            says: value["says"].as_str().map(Exit::from_key),
            worktree: value["worktree"].as_str().unwrap_or_default().to_string(),
            read_to: value["read_to"].as_u64().unwrap_or(0),
            in_line: value["in_line"].as_u64().map_or(1, |count| count as usize),
            line: value["line"].as_u64().or(value["in_line"].as_u64()).map_or(1, |count| count as usize),
            sandboxed: value["sandboxed"].as_bool().unwrap_or(true),
            lint: value["lint"].as_bool().unwrap_or(false),
        })
    }

    pub fn short(&self) -> String {
        self.sha.chars().take(7).collect()
    }
}

pub fn commands(configured: &[String]) -> Vec<String> {
    DEFAULT_COMMANDS.iter().map(|command| command.to_string()).chain(configured.iter().cloned()).collect()
}

// What kebbie records in a repo: the built-in list, task.test_commands, tests.full_command and tests.lint_command.
pub fn listed_for(settings: &crate::config::Settings) -> Vec<String> {
    commands(&settings.test_commands.value.iter().cloned().chain(settings.tests_full_command.value.clone()).chain(settings.tests_lint_command.value.iter().flat_map(|lint| lint_parts(lint))).collect::<Vec<_>>())
}

// The commands a tests.lint_command of commands joined by && runs, each one a lint of its own, since kebbie records each command of a line apart; any other line stays one command.
pub fn lint_parts(lint: &str) -> Vec<String> {
    let pieces = shell::pieces(lint);
    let joined = pieces.len() > 1 && pieces.iter().all(|(text, op)| matches!(op, None | Some(shell::Op::And)) && matches!(shell::piece(text), shell::Piece::Simple(_)));
    if joined { pieces.iter().map(|(text, _)| text.trim().to_string()).collect() } else { vec![lint.trim().to_string()] }
}

fn is_lint(runner: &str, lint: Option<&str>) -> bool {
    lint.is_some_and(|lint| lint_parts(lint).iter().any(|part| runner.trim_start_matches("./") == part.trim_start_matches("./")))
}

fn listed_in(repo: &Path) -> Vec<String> {
    crate::config::resolve(Some(repo)).map(|loaded| listed_for(&loaded.settings)).unwrap_or_else(|_| commands(&[]))
}

// The first command in the line that starts with `full` is it, with flags of its own and their values at most, so a run narrowed to some tests never counts as the whole suite.
pub fn whole_run(command: &str, full: &str) -> bool {
    first_run(command, full, whole_in)
}

// The first command in the line that starts with `wanted` is it, word for word, so a lint run with a warning allowed never counts as the repo's lint.
pub fn exact_run(command: &str, wanted: &str) -> bool {
    first_run(command, wanted, exact_in)
}

fn first_run(command: &str, wanted: &str, judge: fn(&str, &str) -> bool) -> bool {
    let listed = [wanted.to_string()];
    for (text, _) in shell::pieces(command) {
        match shell::piece(text) {
            shell::Piece::Simple(simple) if listed_start(simple, &listed).is_some() => return judge(simple, wanted),
            shell::Piece::Nested(inner) if find(&inner, &listed).is_some() => return first_run(&inner, wanted, judge),
            _ => {}
        }
    }
    false
}

fn exact_in(simple: &str, wanted: &str) -> bool {
    let bare = |word: &str| word.trim_start_matches("./").to_string();
    let words: Vec<String> = shell::split_words(simple).into_iter().take_while(|word| !redirection(word)).map(bare).collect();
    words == shell::split_words(wanted).into_iter().map(bare).collect::<Vec<_>>()
}

fn whole_in(simple: &str, full: &str) -> bool {
    let wanted = shell::split_words(full);
    let words: Vec<&str> = shell::split_words(simple).into_iter().take_while(|word| !redirection(word)).collect();
    let bare = |word: &str| word.trim_start_matches("./").to_string();
    if words.len() < wanted.len() || !words.iter().zip(&wanted).all(|(word, want)| bare(word) == bare(want)) {
        return false;
    }
    let valued = valued(wanted.first().map_or("", |program| program.rsplit('/').next().unwrap_or(program)));
    let mut rest = words.into_iter().skip(wanted.len()).peekable();
    while let Some(word) = rest.next() {
        if !word.starts_with('-') || narrowing(word) {
            return false;
        }
        if valued.contains(&word) {
            rest.next_if(|value| !value.starts_with('-'));
        }
    }
    true
}

// Only the listed program's own value flags take the next word, so a flag kebbie does not know for it (`cargo test -p app`, `pytest -vv`) followed by a word stays a filtered run.
fn valued(program: &str) -> &'static [&'static str] {
    match program {
        "xcodebuild" => &["-project", "-workspace", "-scheme", "-destination", "-configuration", "-sdk", "-arch", "-target", "-testPlan", "-derivedDataPath", "-resultBundlePath", "-xcconfig", "-toolchain"],
        "go" => &["-count", "-timeout", "-tags", "-parallel", "-cpu", "-coverprofile", "-covermode", "-coverpkg", "-p"],
        _ => &[],
    }
}

const NARROWING: [&str; 6] = ["-only-testing", "-skip-testing", "-only-test-configuration", "-skip-test-configuration", "-run", "-skip"];

fn narrowing(flag: &str) -> bool {
    let name = flag.split([':', '=']).next().unwrap_or(flag);
    NARROWING.contains(&name) || name.strip_prefix('-').is_some_and(|single| NARROWING.contains(&single))
}

fn redirection(word: &str) -> bool {
    word.starts_with(['>', '<']) || word.contains(">&") || word.starts_with(|char: char| char.is_ascii_digit() && word.contains('>'))
}

// The command a recorded run ran as a whole suite, a listed command with flags of its own at most, as doctor proposes it for tests.full_command.
pub fn whole_command(command: &str, listed: &[String]) -> Option<String> {
    let runner = recognise(command, listed)?;
    whole_run(command, runner).then(|| runner.trim_start_matches("./").to_string())
}

// The longest listed command a simple command starts with, whole words only.
fn listed_start<'a>(simple: &str, listed: &'a [String]) -> Option<&'a str> {
    let core = simple.trim_start_matches("./");
    listed.iter().map(|prefix| prefix.trim()).filter(|prefix| !prefix.is_empty())
        .filter(|prefix| { let bare = prefix.trim_start_matches("./"); core == bare || core.strip_prefix(bare).is_some_and(|rest| rest.starts_with(char::is_whitespace)) })
        .max_by_key(|prefix| prefix.len())
}

// Whether a line is a result line, and whether it is the kind one run prints several of (cargo's per test binary, go's per package), so such lines in a row are one run's.
fn result_kind(line: &str) -> Option<(&'static str, bool)> {
    let line = plain(line);
    let trimmed = line.trim();
    if trimmed.starts_with("test result: ") {
        return Some(("cargo", true));
    }
    if trimmed == "** TEST FAILED **" || trimmed == "** TEST SUCCEEDED **" {
        return Some(("xcode", true));
    }
    if generic(&line).is_some() {
        return Some(("generic", false));
    }
    if count(trimmed, "passing").is_some() || count(trimmed, "failing").is_some() {
        return Some(("mocha", true));
    }
    if ["ok ", "ok\t", "FAIL\t", "FAIL "].iter().any(|start| line.starts_with(start)) {
        return Some(("go", true));
    }
    None
}

// The output of a line that ran `runs` test commands, cut into one part per run after each run's result lines; none when the result lines do not count out to one block per run.
fn parts(output: &str, runs: usize) -> Option<Vec<String>> {
    let lines: Vec<&str> = output.lines().collect();
    let mut ends: Vec<usize> = Vec::new();
    let mut last: Option<(&str, bool)> = None;
    for (at, line) in lines.iter().enumerate() {
        let Some(kind) = result_kind(line) else { continue };
        match (last, ends.last_mut()) {
            (Some((was, true)), Some(end)) if was == kind.0 => *end = at,
            _ => ends.push(at),
        }
        last = Some(kind);
    }
    if ends.len() != runs {
        return None;
    }
    let mut start = 0;
    Some(ends.iter().enumerate().map(|(index, end)| {
        let stop = if index + 1 == runs { lines.len() } else { end + 1 };
        let part = lines[start..stop].join("\n");
        start = stop;
        part
    }).collect())
}

// What the line's exit says about the test command in it, from least to most.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub enum Exit {
    Silent(&'static str),
    ZeroOnly,
    Speaks,
}

impl Exit {
    fn least(self, other: Exit) -> Exit {
        if other < self { other } else { self }
    }

    fn key(self) -> &'static str {
        match self {
            Exit::Silent(why) => why,
            Exit::ZeroOnly => "zero only",
            Exit::Speaks => "speaks",
        }
    }

    fn from_key(key: &str) -> Exit {
        match key {
            "speaks" => Exit::Speaks,
            "zero only" => Exit::ZeroOnly,
            PIPED => Exit::Silent(PIPED),
            NO_EXIT => Exit::Silent(NO_EXIT),
            _ => Exit::Silent(OTHER),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found<'a> {
    pub runner: &'a str,
    pub exit: Exit,
    pub echo: Option<Echo>,
    pub moved: bool,
}

// An echo of $? right after the test command: the text it prints before the code, and what that code says about the test command.
#[derive(Clone, Debug, PartialEq)]
pub struct Echo {
    pub label: String,
    pub exit: Exit,
}

const PIPED: &str = "piped, so the exit is the pipe's";
const OTHER: &str = "the exit is another command's";
const NO_EXIT: &str = "Codex gives its hook no exit code: end the command with ; echo exit $?";
const CODEX_MARK: &str = "kebbie_from_codex";

// What the exit of the line says about the command at `at`: whole when nothing runs after it, only a zero after &&, nothing after a pipe without pipefail or after ; || &.
fn exit_of(pieces: &[(&str, Option<shell::Op>)], at: usize, errexit: bool, pipefail: bool) -> Exit {
    use shell::Op;
    let mut exit = exit_before(pieces, at, errexit, pipefail);
    if exit == Exit::Silent(OTHER) {
        return exit;
    }
    let mut after = pieces[at..].iter().map(|(_, op)| *op).skip_while(|op| *op == Some(Op::Pipe));
    if pieces[at].1 == Some(Op::Pipe) {
        exit = if pipefail { exit.least(Exit::ZeroOnly) } else { return Exit::Silent(PIPED) };
    }
    for op in after.by_ref() {
        match op {
            None => break,
            Some(Op::And | Op::Pipe) => exit = exit.least(Exit::ZeroOnly),
            Some(Op::Seq) if errexit => exit = exit.least(Exit::ZeroOnly),
            Some(Op::Seq | Op::Or | Op::Background) => return Exit::Silent(OTHER),
        }
    }
    exit
}

// What the exit of the command at `at`, read right after it, says about it: a command before it on && or a pipe with pipefail may have ended the line first, one before || may have run in its place.
fn exit_before(pieces: &[(&str, Option<shell::Op>)], at: usize, errexit: bool, pipefail: bool) -> Exit {
    use shell::Op;
    let mut exit = Exit::Speaks;
    for (text, op) in pieces[..at].iter().rev() {
        match op {
            Some(Op::Seq) if !errexit => break,
            Some(Op::Background) => break,
            Some(Op::Or) => return Exit::Silent(OTHER),
            Some(Op::Pipe) if pipefail => exit = exit.least(Exit::ZeroOnly),
            Some(Op::Seq | Op::And) if shell::piece(text) != shell::Piece::Setup => exit = exit.least(Exit::ZeroOnly),
            _ => {}
        }
    }
    exit
}

// The text an `echo … $?` right after the command at `at`, on ; or a newline, prints before the code; none when the echo goes to a file or quotes $? away.
fn echo_after(pieces: &[(&str, Option<shell::Op>)], at: usize) -> Option<String> {
    if pieces[at].1 != Some(shell::Op::Seq) {
        return None;
    }
    let words = shell::split_words(shell::unwrap(pieces.get(at + 1)?.0));
    let (first, rest) = words.split_first()?;
    if *first != "echo" {
        return None;
    }
    let flags: Vec<&&str> = rest.iter().take_while(|word| word.len() > 1 && word.starts_with('-') && word[1..].chars().all(|flag| "neE".contains(flag))).collect();
    if flags.iter().any(|flag| flag.contains('n')) {
        return None;
    }
    let mut printed = Vec::new();
    for word in &rest[flags.len()..] {
        if redirection(word) || word.starts_with('\'') && word.contains("$?") {
            return None;
        }
        printed.push(word.trim_matches(|char| char == '"' || char == '\''));
    }
    let printed = printed.join(" ");
    printed.find("$?").map(|at| printed[..at].to_string())
}

// The codes the output holds after `label`, in order.
fn echoed(output: &str, label: &str) -> Vec<i64> {
    output.lines().map(plain).filter_map(|line| {
        let rest = line.trim_end().strip_prefix(label)?;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty() && (!label.is_empty() || digits == rest)).then(|| digits.parse().ok()).flatten()
    }).collect()
}

fn sets(text: &str, flag: char, option: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.first() == Some(&"set") && (words.contains(&option) || words.iter().any(|word| word.starts_with('-') && !word.starts_with("--") && word.contains(flag)))
}

// Every listed command the line runs as a command of its own, in order, after cd, assignments, wrappers and any earlier command of a ; && || chain, each with what the line's exit says about it.
pub fn find_all<'a>(command: &str, listed: &'a [String]) -> Vec<Found<'a>> {
    let pieces = shell::pieces(command);
    let (mut errexit, mut pipefail, mut all) = (false, false, Vec::new());
    for (at, (text, _)) in pieces.iter().enumerate() {
        let found = match shell::piece(text) {
            shell::Piece::Simple(simple) => listed_start(simple, listed).map(|runner| Found { runner, exit: Exit::Speaks, echo: echo_after(&pieces, at).map(|label| Echo { label, exit: exit_before(&pieces, at, errexit, pipefail) }), moved: false }).into_iter().collect(),
            shell::Piece::Nested(inner) => find_all(&inner, listed),
            shell::Piece::Setup => {
                let text = shell::unwrap(text);
                errexit |= sets(text, 'e', "errexit");
                pipefail |= sets(text, 'o', "pipefail") && text.contains("pipefail");
                Vec::new()
            }
            shell::Piece::Hidden(..) => Vec::new(),
        };
        let (line, before) = (exit_of(&pieces, at, errexit, pipefail), exit_before(&pieces, at, errexit, pipefail));
        let moved = shell::moves_in(&pieces[at + 1..]);
        all.extend(found.into_iter().map(|found| Found { exit: found.exit.least(line), echo: found.echo.map(|echo| Echo { exit: echo.exit.least(before), ..echo }), moved: found.moved || moved, ..found }));
    }
    all
}

pub fn find<'a>(command: &str, listed: &'a [String]) -> Option<Found<'a>> {
    find_all(command, listed).into_iter().next()
}

pub fn recognise<'a>(command: &str, listed: &'a [String]) -> Option<&'a str> {
    find(command, listed).map(|found| found.runner)
}

// The words of a simple command up to the first redirection.
fn words(simple: &str) -> Vec<&str> {
    simple.split_whitespace().take_while(|word| !redirection(word)).collect()
}

fn runner_word(word: &str) -> bool {
    RUNNER_WORDS.contains(&word) || word.starts_with("test:") || word.starts_with("spec:")
}

// The start of a simple command that looks like a test run, kept conservative: a test script by path (script/test, bin/spec), a test tool, or a task runner given a test word (make test, npm run test).
fn test_like(simple: &str) -> Option<String> {
    let words = words(simple);
    let first = words.first()?.trim_start_matches("./");
    let name = first.rsplit('/').next().unwrap_or(first);
    if first.contains('/') && (RUNNER_WORDS.contains(&name) || name == "run-tests" || name == "run_tests") {
        return Some(words[0].to_string());
    }
    if TEST_TOOLS.contains(&name) || TEST_TOOLS.iter().any(|tool| first == format!("node_modules/.bin/{tool}")) {
        return Some(words[0].to_string());
    }
    if !TASK_RUNNERS.contains(&name) {
        return None;
    }
    let mut taken = 1;
    if words.get(1).is_some_and(|word| ["run", "exec", "run-script"].contains(word)) {
        taken = 2;
    }
    if name == "bundle" && words.get(2).is_some_and(|word| *word == "rake") {
        taken = 3;
    }
    words.get(taken).filter(|word| runner_word(word)).map(|_| words[..=taken].join(" "))
}

// A command in the line that looks like a test run kebbie will not record: one the list leaves out, or a listed one inside a loop, a condition or xargs.
pub fn unrecorded(command: &str, listed: &[String]) -> Option<String> {
    shell::pieces(command).into_iter().find_map(|(text, _)| match shell::piece(text) {
        shell::Piece::Simple(simple) => test_like(simple).filter(|_| listed_start(simple, listed).is_none()).or_else(|| launched(simple, listed)),
        shell::Piece::Nested(inner) => unrecorded(&inner, listed),
        shell::Piece::Hidden(keyword, simple) => {
            let simple = shell::unwrap(simple);
            listed_start(simple, listed).map(str::to_string).or_else(|| test_like(simple)).map(|start| format!("{keyword} {start}"))
        }
        shell::Piece::Setup => None,
    })
}

// A test command another command launches, as in `spring rspec` or `docker compose run web bin/rspec`, up to and including the test command, so listing that start records it.
fn launched(simple: &str, listed: &[String]) -> Option<String> {
    let words = words(simple);
    let first = words.first()?;
    if listed_start(simple, listed).is_some() || NOT_LAUNCHERS.contains(&first.rsplit('/').next().unwrap_or(first)) {
        return None;
    }
    (1..words.len()).filter(|at| !open_quote(&words[..*at].join(" "))).find_map(|at| {
        let rest = words[at..].join(" ");
        let start = listed_start(&rest, listed).map(str::to_string).or_else(|| test_like(&rest))?;
        Some(format!("{} {start}", words[..at].join(" ")))
    })
}

// Whether a quote opened in the text is still open at its end, so a word after it is part of a quoted argument.
fn open_quote(text: &str) -> bool {
    let (mut quote, mut escaped) = (None, false);
    for char in text.chars() {
        match (quote, char) {
            _ if escaped => escaped = false,
            (Some('\''), '\'') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => escaped = true,
            (Some(open), _) if char == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(char),
            _ => {}
        }
    }
    quote.is_some()
}

fn hidden(entry: &str) -> bool {
    matches!(shell::piece(entry), shell::Piece::Hidden(..))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub text: String,
    pub failed: bool,
    pub ran_none: bool,
}

fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(char) = chars.next() {
        if char == '\u{1b}' && chars.peek() == Some(&'[') {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(char);
        }
    }
    out
}

// The number right before a word starting with `noun`, as in "3 failed" or "12 examples,".
fn count(text: &str, noun: &str) -> Option<u64> {
    let words: Vec<&str> = text.split(|char: char| char.is_whitespace() || char == ',' || char == ';' || char == '|' || char == '(' || char == ')').filter(|word| !word.is_empty()).collect();
    words.windows(2).find(|pair| pair[1].starts_with(noun)).and_then(|pair| pair[0].parse().ok())
}

fn generic(line: &str) -> Option<Summary> {
    let trimmed = line.trim();
    let nonzero = |noun: &str| count(trimmed, noun).is_some_and(|count| count > 0);
    let zero = |noun: &str| count(trimmed, noun) == Some(0);
    if let Some(rest) = trimmed.strip_prefix("Summary [").and_then(|rest| rest.split_once(']')).map(|(_, rest)| rest.trim()) {
        let text = rest.split_once(": ").map_or(rest, |(_, counts)| counts).to_string();
        return Some(Summary { failed: nonzero("failed") || nonzero("timed"), ran_none: zero("test"), text });
    }
    if count(trimmed, "example").is_some() && count(trimmed, "failure").is_some() {
        return Some(Summary { failed: nonzero("failure") || nonzero("error"), ran_none: zero("example"), text: trimmed.to_string() });
    }
    if count(trimmed, "run").is_some() && count(trimmed, "assertion").is_some() {
        return Some(Summary { failed: nonzero("failure") || nonzero("error"), ran_none: zero("run"), text: trimmed.to_string() });
    }
    if count(trimmed, "test").is_some() && count(trimmed, "failure").is_some() {
        return Some(Summary { failed: nonzero("failure"), ran_none: zero("test"), text: trimmed.to_string() });
    }
    if trimmed.starts_with('=') && trimmed.ends_with('=') && trimmed.contains(" in ") {
        let text = trimmed.trim_matches(|char| char == '=' || char == ' ').to_string();
        if ["passed", "failed", "error", "no tests ran"].iter().any(|word| text.contains(word)) {
            return Some(Summary { failed: text.contains("failed") || text.contains("error"), ran_none: text.contains("no tests ran"), text });
        }
    }
    if let Some(rest) = trimmed.strip_prefix("Tests:").or_else(|| trimmed.strip_prefix("Tests ")) {
        let text = rest.trim().to_string();
        if text.contains("passed") || text.contains("failed") {
            return Some(Summary { failed: nonzero("failed"), ran_none: !nonzero("passed") && !nonzero("failed"), text });
        }
    }
    None
}

// The result lines of the common runners, read from the end of the output; cargo's and go's lines are summed over every test binary or package.
pub fn summary(output: &str) -> Option<Summary> {
    let lines: Vec<String> = output.lines().map(plain).collect();
    let cargo: Vec<&String> = lines.iter().filter(|line| line.trim_start().starts_with("test result: ")).collect();
    if !cargo.is_empty() {
        let sum = |noun: &str| cargo.iter().filter_map(|line| count(line, noun)).sum::<u64>();
        let (passed, failed) = (sum("passed"), sum("failed"));
        let broke = failed > 0 || cargo.iter().any(|line| line.contains("FAILED"));
        let text = if failed > 0 { format!("{passed} passed, {failed} failed") } else { format!("{passed} passed") };
        return Some(Summary { text, failed: broke, ran_none: passed == 0 && failed == 0 });
    }
    if let Some(failed) = lines.iter().rev().find_map(|line| match line.trim() { "** TEST FAILED **" => Some(true), "** TEST SUCCEEDED **" => Some(false), _ => None }) {
        let counts = lines.iter().rev().map(|line| line.trim()).find(|line| line.starts_with("Executed ") && count(line, "test").is_some());
        let text = counts.map_or(if failed { "TEST FAILED" } else { "TEST SUCCEEDED" }, |line| line.split(" in ").next().unwrap_or(line));
        return Some(Summary { text: text.to_string(), failed, ran_none: counts.is_some_and(|line| count(line, "test") == Some(0)) });
    }
    if let Some(found) = lines.iter().rev().find_map(|line| generic(line)) {
        return Some(found);
    }
    let passing = lines.iter().rev().find_map(|line| count(line.trim(), "passing"));
    let failing = lines.iter().rev().find_map(|line| count(line.trim(), "failing"));
    if passing.is_some() || failing.is_some() {
        let mut text = format!("{} passing", passing.unwrap_or(0));
        if let Some(failing) = failing {
            text.push_str(&format!(", {failing} failing"));
        }
        return Some(Summary { text, failed: failing.is_some_and(|count| count > 0), ran_none: passing.unwrap_or(0) == 0 && failing.unwrap_or(0) == 0 });
    }
    let ok = lines.iter().filter(|line| line.starts_with("ok ") || line.starts_with("ok\t")).count();
    let failed = lines.iter().filter(|line| line.starts_with("FAIL\t") || line.starts_with("FAIL ")).count();
    if ok > 0 || failed > 0 {
        let packages = |count: usize| if count == 1 { "1 package".to_string() } else { format!("{count} packages") };
        let text = if failed > 0 { format!("{} failed, {} ok", packages(failed), ok) } else { format!("{} ok", packages(ok)) };
        return Some(Summary { text, failed: failed > 0, ran_none: false });
    }
    None
}

pub fn file(state: &Path, address: &str) -> PathBuf {
    state.join("evidence").join(format!("{address}.jsonl"))
}

fn hook_file(state: &Path, address: &str) -> PathBuf {
    state.join("evidence").join(format!("{address}.hook.json"))
}

// What the hook saw besides test runs: when it last ran, when it last ran a command that could check something, since when a check waits for one, whether its next firing is kebbie's own report still running, and commands that looked like test runs but are not in the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub at: Option<u64>,
    pub ran: Option<u64>,
    pub check_since: Option<u64>,
    pub skip_next: bool,
    pub unrecorded: Vec<String>,
}

pub fn seen_in(state: &Path, address: &str) -> Seen {
    let value: Value = fs::read_to_string(hook_file(state, address)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    Seen { at: value["at"].as_u64(), ran: value["ran"].as_u64(), check_since: value["check_since"].as_u64(), skip_next: value["skip_next"].as_bool().unwrap_or(false), unrecorded: value["unrecorded"].as_array().into_iter().flatten().filter_map(|command| command.as_str().map(str::to_string)).collect() }
}

pub(crate) fn note_seen(state: &Path, address: &str, command: &str, unrecorded: Option<String>, at: u64) {
    let _lock = Lock::take(state, address);
    let mut seen = seen_in(state, address);
    seen.at = Some(at);
    if seen.skip_next {
        seen.skip_next = false;
    } else if checks_something(command) {
        seen.ran = Some(at);
    }
    if let Some(command) = unrecorded.map(|command| command.trim_start_matches("./").to_string()) {
        seen.unrecorded.retain(|known| *known != command);
        seen.unrecorded.push(command);
        let start = seen.unrecorded.len().saturating_sub(UNRECORDED_KEPT);
        seen.unrecorded.drain(..start);
    }
    write_seen(state, address, &seen);
}

fn write_seen(state: &Path, address: &str, seen: &Seen) {
    let _ = crate::state::write(&hook_file(state, address), json!({ "at": seen.at, "ran": seen.ran, "check_since": seen.check_since, "skip_next": seen.skip_next, "unrecorded": seen.unrecorded }).to_string());
}

// Called from inside a task's own kebbie report, whose hook fires once it ends: that firing is skipped, so a report never counts as the command that ran the check; since, when given, is when the check began to wait for one.
pub fn hold_for_check(state: &Path, address: &str, since: Option<u64>) {
    let _lock = Lock::take(state, address);
    let mut seen = seen_in(state, address);
    seen.skip_next = true;
    seen.check_since = since.or(seen.check_since);
    write_seen(state, address, &seen);
}

// A check holds only once the task ran a command after it began to wait for one; a task whose hook never ran, a Codex one, cannot show that and is taken at its word.
pub fn ran_since(seen: &Seen, since: Option<u64>) -> bool {
    since.is_none_or(|since| seen.at.is_none() || seen.ran.is_some_and(|ran| ran >= since))
}

// kebbie's commands that only speak to the board, and cd, echo and true, show nothing a check after the push could have seen; every other command might.
const ONLY_SPEAKS: [&str; 10] = ["report", "tell", "ask", "subtasks", "peers", "found", "order", "stages", "obstacle", "link"];

pub fn checks_something(command: &str) -> bool {
    shell::pieces(command).iter().any(|(piece, _)| {
        let words = shell::split_words(piece);
        let program = words.first().map(|word| word.trim_matches(['\'', '"'])).unwrap_or_default();
        let speaks = program.rsplit('/').next() == Some("kebbie") && words.get(1).is_some_and(|word| ONLY_SPEAKS.contains(word));
        !(speaks || ["cd", "echo", "true", ":"].contains(&program))
    })
}

// The newest test-like command a task ran that kebbie still leaves out, as the board says it.
pub fn unrecorded_note(seen: &Seen, listed: &[String]) -> Option<String> {
    let command = seen.unrecorded.iter().rev().find(|command| recognise(command, listed).is_none())?;
    Some(if hidden(command) {
        format!("{command} is not recorded as a test run: kebbie cannot tell its result inside a loop, a condition or xargs")
    } else {
        format!("{command} is not recorded as a test run: add it to task.test_commands")
    })
}

// What the hook tells the task's Claude about a test-like command it did not record.
fn unrecorded_context(command: &str) -> String {
    if hidden(command) {
        format!("kebbie did not record `{command}` as a test run: it cannot tell the result of a test command inside a loop, a condition or xargs. Run the test command as a command of its own to have its result recorded.")
    } else {
        format!("kebbie did not record `{command}` as a test run: it is not in task.test_commands, so no run of it counts. Ask the lead to add it now with `kebbie tell lead \"add {command} to task.test_commands\"`, run it again once it is added, and name it in your report.")
    }
}

pub fn unrecorded_for(state: &Path, address: &str, repo: &Path) -> Option<String> {
    unrecorded_note(&seen_in(state, address), &listed_in(repo))
}

// The newest run, where the runs of one line count as one: a red one among them is the newest, so a green run after it in the same line never hides it.
pub fn latest(runs: &[Run]) -> Option<&Run> {
    let last = runs.last()?;
    runs.iter().rev().take(last.in_line.max(1)).find(|run| run.result == Outcome::Failed).or(Some(last))
}

// The task's test runs; its runs of the repo's lint are a kind of their own, read only through lint_runs_in, so no reader of test runs ever takes a lint run for one.
pub fn runs_in(state: &Path, address: &str) -> Vec<Run> {
    all_runs_in(state, address).into_iter().filter(|run| !run.lint).collect()
}

// The task's test runs once every background run whose end its session's transcript holds is settled, so a gate never reads a run as still running that has ended red.
pub fn settled_runs_in(state: &Path, address: &str, worktree: &Path) -> Vec<Run> {
    settle(state, address, &listed_in(worktree), crate::messages::now());
    runs_in(state, address)
}

pub fn lint_runs_in(state: &Path, address: &str) -> Vec<Run> {
    all_runs_in(state, address).into_iter().filter(|run| run.lint).collect()
}

// A run that waited for a build slot or met a disk too full never ran, so it is no run, whatever an older kebbie saved of it.
fn never_ran(run: &Run) -> bool {
    run.why == QUEUED || run.why == LOW_DISK
}

// A record kebbie cannot read, or one a sandbox hides, is refused rather than answered as no run.
fn record_readable(state: &Path, address: &str, confined: bool) -> Result<()> {
    if confined {
        return Err(format!("kebbie cannot read the test runs it recorded for {address}: this shell runs in the task's sandbox, which hides kebbie's state in {}", state.display()));
    }
    let path = file(state, address);
    match fs::File::open(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("kebbie cannot read the test runs it recorded for {address} in {}: {error}", path.display())),
        _ => Ok(()),
    }
}

fn all_runs_in(state: &Path, address: &str) -> Vec<Run> {
    fs::read_to_string(file(state, address)).unwrap_or_default().lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter_map(|value| Run::from_json(&value)).filter(|run| !never_ran(run)).collect()
}

fn lock_file(state: &Path, address: &str) -> PathBuf {
    state.join("evidence").join(format!(".{address}.lock"))
}

// Held while a hook reads, changes and writes a task's runs, so two hooks at once never drop each other's run.
struct Lock {
    file: fs::File,
}

impl Lock {
    fn take(state: &Path, address: &str) -> Result<Lock> {
        let path = lock_file(state, address);
        let file = crate::state::append_to(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        // SAFETY: flock on a descriptor this File owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(format!("{}: {}", path.display(), std::io::Error::last_os_error()));
        }
        Ok(Lock { file })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
    }
}

pub fn save(state: &Path, address: &str, run: &Run) -> Result<()> {
    let _lock = Lock::take(state, address)?;
    let mut runs = all_runs_in(state, address);
    runs.push(run.clone());
    let over = |lint: bool| runs.iter().filter(|run| run.lint == lint).count().saturating_sub(KEPT);
    let (mut tests_over, mut lints_over) = (over(false), over(true));
    runs.retain(|run| {
        let over = if run.lint { &mut lints_over } else { &mut tests_over };
        let dropped = *over > 0;
        *over -= usize::from(dropped);
        !dropped
    });
    let text: String = runs.iter().map(|run| format!("{}\n", run.to_json())).collect();
    crate::state::write(&file(state, address), text)
}

pub fn forget(task: &str, repo: &Path) {
    if let Ok(state) = state_dir() {
        let address = peers::address(task, &name_of(repo));
        let _ = fs::remove_file(file(&state, &address));
        let _ = fs::remove_file(hook_file(&state, &address));
        let _ = fs::remove_file(lock_file(&state, &address));
        let _ = fs::remove_file(excuse_file(&state, &address));
    }
}

// The red test run a ready report left red once its cause was found (--red-cause), by the code it ran on.
pub fn excuse_file(state: &Path, address: &str) -> PathBuf {
    state.join("evidence").join(format!("{address}.red-cause"))
}

fn git_with(cwd: &Path, index: &Path, args: &[&str]) -> Result<String> {
    let output = crate::sh::git_command().args(crate::repo::unhooked(Some(cwd), args)).current_dir(cwd).env("GIT_INDEX_FILE", index)
        .env("GIT_AUTHOR_NAME", "kebbie").env("GIT_AUTHOR_EMAIL", "kebbie@localhost").env("GIT_COMMITTER_NAME", "kebbie").env("GIT_COMMITTER_EMAIL", "kebbie@localhost")
        .stdin(Stdio::null()).output().map_err(|error| format!("git: {error}"))?;
    if !output.status.success() {
        return Err(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

// HEAD, whether the tree had changes, and a commit of the tree as it was, so tests run before committing count for the commit that holds the same code.
pub fn snapshot(worktree: &Path) -> Result<(String, bool, String)> {
    let head = git(worktree, &["rev-parse", "HEAD"])?;
    let dirty = !is_clean(worktree)?;
    if !dirty {
        return Ok((head.clone(), false, head));
    }
    let real = PathBuf::from(git(worktree, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?);
    let index = real.with_file_name(format!("kebbie-evidence-{}.index", std::process::id()));
    // The copy keeps the index's mtime, or git stops rechecking entries as racy and misses a same-size change.
    let made = fs::copy(&real, &index).and_then(|_| fs::File::options().write(true).open(&index)?.set_modified(fs::metadata(&real)?.modified()?))
        .map_err(|error| format!("{}: {error}", index.display()))
        .and_then(|_| git_with(worktree, &index, &["add", "-A"]))
        .and_then(|_| git_with(worktree, &index, &["write-tree"]))
        .and_then(|tree| git_with(worktree, &index, &["commit-tree", &tree, "-p", &head, "-m", "kebbie: the tree a test run ran on"]));
    let _ = fs::remove_file(&index);
    Ok((head, true, made?))
}

pub struct Ended {
    pub command: String,
    pub runner: String,
    pub exit: Option<i64>,
    pub finished: bool,
    pub output: String,
    pub says: Exit,
    pub background: Option<String>,
    pub in_line: usize,
    pub line: usize,
    pub queued: bool,
    pub moved: bool,
}

// From a PostToolUse or PostToolUseFailure payload: each test command of the line and how it ended, none when it is no test run or did not run to its end.
pub fn outcome(input: &Value, listed: &[String]) -> Vec<Ended> {
    if input["tool_name"] != "Bash" {
        return Vec::new();
    }
    let Some(command) = input["tool_input"]["command"].as_str() else { return Vec::new() };
    let found = find_all(command, listed);
    if found.is_empty() {
        return Vec::new();
    }
    let Some(Ending { exit, finished, output, background, exit_known }) = ending(input) else { return Vec::new() };
    let found_count = found.len();
    let parts = if found_count > 1 { parts(&output, found_count).or_else(|| summary(&output).filter(|summary| summary.failed).map(|_| vec![output.clone(); found_count])) } else { Some(vec![output.clone()]) };
    found.iter().enumerate().map(|(at, one)| {
        let part = parts.as_ref().map(|parts| parts[at].clone()).unwrap_or_default();
        let own = own_exit(&found, at, &output);
        let queued = own.map_or_else(|| crate::builds::queued_in(&part) || (exit == Some(i64::from(crate::builds::QUEUED_EXIT)) && one.exit == Exit::Speaks), |(code, _)| code == i64::from(crate::builds::QUEUED_EXIT));
        let (exit, finished, says) = match own {
            Some((code, says)) => (Some(code), code == 0, says),
            None => (exit, finished, if exit_known { one.exit } else { Exit::Silent(NO_EXIT) }),
        };
        Ended {
            command: command.to_string(), runner: one.runner.to_string(), exit, finished, says, background: background.clone(), in_line: found_count, line: found_count, queued, output: part, moved: one.moved,
        }
    }).collect()
}

// The exit the test command at `at` of the line printed with an echo of $? right after it, and what it says, the echoes of one label matched in order.
fn own_exit(found: &[Found], at: usize, output: &str) -> Option<(i64, Exit)> {
    let echo = found.get(at)?.echo.as_ref()?;
    let same = |other: &Found| other.echo.as_ref().is_some_and(|other| other.label == echo.label);
    let codes = echoed(output, &echo.label);
    (codes.len() == found.iter().filter(|other| same(other)).count()).then_some(())?;
    Some((codes[found[..at].iter().filter(|earlier| same(earlier)).count()], echo.exit))
}

// How the Bash call ended: its exit, whether it ran to a zero exit, its output, its background id, and whether the exit is known at all.
struct Ending {
    exit: Option<i64>,
    finished: bool,
    output: String,
    background: Option<String>,
    exit_known: bool,
}

fn ending(input: &Value) -> Option<Ending> {
    let ended = |exit, finished, output: String, background| Some(Ending { exit, finished, output, background, exit_known: true });
    match input["hook_event_name"].as_str()? {
        "PostToolUse" if input[CODEX_MARK] == true => codex_ending(&input["tool_response"]),
        "PostToolUse" => {
            let response = &input["tool_response"];
            if let Some(id) = response["backgroundTaskId"].as_str() {
                return ended(None, false, String::new(), Some(id.to_string()));
            }
            if response["interrupted"] == true {
                return None;
            }
            let output = match response {
                Value::String(text) => text.clone(),
                _ => format!("{}\n{}", response["stdout"].as_str().unwrap_or_default(), response["stderr"].as_str().unwrap_or_default()),
            };
            ended(Some(0), true, output, (input["tool_input"]["run_in_background"] == true).then(String::new))
        }
        "PostToolUseFailure" if input["is_interrupt"] != true => {
            let error = input["error"].as_str().unwrap_or_default();
            let exit = error.lines().next().and_then(|line| line.strip_prefix("Exit code ")).and_then(|code| code.trim().parse().ok());
            ended(exit, false, error.to_string(), None)
        }
        _ => None,
    }
}

// Codex runs PostToolUse after a red command too and sends only its output, so the exit is unknown and the run is judged by its result line or its own echo of $?.
fn codex_ending(response: &Value) -> Option<Ending> {
    let output = match response {
        Value::Null => return None,
        Value::String(text) => text.clone(),
        _ => format!("{}\n{}", response["stdout"].as_str().unwrap_or_default(), response["stderr"].as_str().unwrap_or_default()),
    };
    let header = output.split_once("\nOutput:").map_or("", |(header, _)| header);
    match header.lines().find_map(|line| line.strip_prefix("Process exited with code ")).and_then(|code| code.trim().parse::<i64>().ok()) {
        Some(code) => Some(Ending { exit: Some(code), finished: code == 0, output, background: None, exit_known: true }),
        None => Some(Ending { exit: None, finished: false, output, background: None, exit_known: false }),
    }
}

// A Codex PostToolUse payload, marked so its run is never read as a Claude Code one, whose PostToolUse means a zero exit.
pub fn from_codex(input: &str) -> String {
    let mut value: Value = serde_json::from_str(input).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        fields.insert(CODEX_MARK.to_string(), Value::Bool(true));
    }
    value.to_string()
}

const IN_BACKGROUND: &str = "still running in the background";
const RAN_NONE: &str = "it ran no tests";
const QUEUED: &str = "it waited for a build slot and never ran";
const LOW_DISK: &str = "the disk under the worktree was too full for a build, so it never ran";
const NEVER_ENDED: &str = "kebbie never saw it end";
const PER_COMMIT: &str = "kebbie's own run of each commit";
const UNSAVED: &str = "kebbie could not save the uncommitted changes it ran on, so it counts for no commit";
const UNKEPT: &str = "kebbie could not write it to its state folder";
const MOVED: &str = "a git command after it in the same line changed the code checked out, so kebbie cannot tell which commit it ran on";
const BACKGROUND_GIVE_UP: u64 = 24 * 60 * 60;
const UNVERIFIED: &str = " · unverified: recorded without a sandbox";

// How a background command ended, as its <task-notification> in the session's transcript says: whether it ran to its end, its exit code when given, and its output file.
#[derive(Clone, Debug, PartialEq)]
pub struct End {
    pub ended: bool,
    pub exit: Option<i64>,
    pub output: Option<PathBuf>,
}

pub fn background_end(transcript: &str, id: &str) -> Option<End> {
    let wanted = |line: &&str| line.contains("<task-notification>") && line.contains(id) && !line.contains("\"type\":\"api-request");
    for line in transcript.lines().filter(wanted) {
        let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
        for notice in crate::restart::notices(&record) {
            for block in crate::restart::blocks(&notice, "task-notification") {
                let tag = |name: &str| crate::restart::blocks(block, name).first().map(|text| text.trim().to_string());
                if tag("task-id").as_deref() != Some(id) {
                    continue;
                }
                let Some(status) = tag("status") else { continue };
                let exit = tag("summary").and_then(|summary| summary.rsplit_once("(exit code ").and_then(|(_, rest)| rest.split([')', ':']).next()?.trim().parse().ok()));
                return Some(End { ended: status == "completed" || status == "failed", exit, output: tag("output-file").map(PathBuf::from) });
            }
        }
    }
    None
}

fn tail_of(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else { return String::new() };
    let length = file.metadata().map_or(0, |meta| meta.len());
    let _ = file.seek(SeekFrom::Start(length.saturating_sub(64 * 1024)));
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

// The run's result once its background command ended, from the exit and the output the notification names.
pub fn settled(run: &Run, end: &End, listed: &[String]) -> Run {
    let output = end.output.as_deref().map(tail_of).unwrap_or_default();
    let alone = run.in_line <= 1 && run.line <= 1;
    let summary = (if run.lint { alone } else { run.in_line <= 1 }).then(|| summary(&output)).flatten();
    let own = alone.then(|| own_exit(&find_all(&run.command, listed), 0, &output)).flatten();
    let says = own.map(|(_, says)| says).or(run.says).or_else(|| find(&run.command, listed).map(|found| found.exit)).unwrap_or(Exit::Silent(OTHER));
    let exit = own.map(|(code, _)| code).or(end.exit);
    let (result, why) = match (end.ended, exit) {
        (true, _) if summary.as_ref().is_none_or(|summary| summary.ran_none) && own.map_or(alone && crate::builds::queued_in(&output), |(code, _)| code == i64::from(crate::builds::QUEUED_EXIT)) => (Outcome::Unknown, held_back(&output)),
        (false, _) => match summary.as_ref() { Some(summary) if summary.failed => (Outcome::Failed, ""), _ => (Outcome::Unknown, "stopped before it ended") },
        (true, None) => judged(false, Exit::Silent("ended without an exit code"), summary.as_ref()),
        (true, Some(exit)) => judged(exit == 0, says, summary.as_ref()),
    };
    Run { result, why: why.to_string(), exit, summary: summary.map(|summary| summary.text).unwrap_or_default(), background: String::new(), transcript: String::new(), read_to: 0, ..run.clone() }
}

// The complete lines a transcript gained since byte `from`, and the byte after the last of them; a transcript shorter than `from` was replaced and is read from its start.
fn transcript_since(path: &Path, from: u64) -> Option<(String, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let from = if from > file.metadata().ok()?.len() { 0 } else { from };
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let complete = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    bytes.truncate(complete);
    Some((String::from_utf8_lossy(&bytes).into_owned(), from + complete as u64))
}

// Settles every run still in the background whose end the session's transcript now holds, reading only what it gained since the last look, and gives up on one that has not ended in a day; gives the runs it settled.
pub fn settle(state: &Path, address: &str, listed: &[String], now: u64) -> Vec<Run> {
    let Ok(_lock) = Lock::take(state, address) else { return Vec::new() };
    let mut runs = all_runs_in(state, address);
    let (mut changed, mut moved) = (Vec::new(), false);
    for run in runs.iter_mut().filter(|run| !run.background.is_empty() && !run.transcript.is_empty()) {
        if let Some((transcript, read_to)) = transcript_since(Path::new(&run.transcript), run.read_to) {
            moved |= read_to != run.read_to;
            run.read_to = read_to;
            if let Some(end) = background_end(&transcript, &run.background) {
                *run = settled(run, &end, listed);
                changed.push(run.clone());
                continue;
            }
        }
        if now.saturating_sub(run.at) >= BACKGROUND_GIVE_UP {
            *run = Run { result: Outcome::Unknown, why: NEVER_ENDED.to_string(), background: String::new(), transcript: String::new(), read_to: 0, ..run.clone() };
            changed.push(run.clone());
        }
    }
    if !changed.is_empty() || moved {
        let text: String = runs.iter().map(|run| format!("{}\n", run.to_json())).collect();
        let _ = crate::state::write(&file(state, address), text);
    }
    changed
}

// A result line that counts failures decides, one that counts no test at all proves nothing; else the exit, as far as it speaks for the test command.
fn judged(finished: bool, says: Exit, summary: Option<&Summary>) -> (Outcome, &'static str) {
    match (summary.map(|summary| summary.failed), says) {
        (Some(true), _) => (Outcome::Failed, ""),
        _ if summary.is_some_and(|summary| summary.ran_none) => (Outcome::Unknown, RAN_NONE),
        (_, Exit::Speaks) => (if finished { Outcome::Passed } else { Outcome::Failed }, ""),
        (Some(false), _) => (Outcome::Passed, ""),
        (None, Exit::ZeroOnly) if finished => (Outcome::Passed, ""),
        (None, Exit::ZeroOnly) => (Outcome::Unknown, "the exit may be another command's"),
        (None, Exit::Silent(why)) => (Outcome::Unknown, why),
    }
}

// The run a hook payload describes, with the worktree's state at that moment.
#[cfg(test)]
fn record_in(state: &Path, address: &str, worktree: &Path, listed: &[String], input: &Value, at: u64) -> Vec<Run> {
    record_with_lint(state, address, worktree, listed, None, input, at)
}

// The same, with the repo's lint command, whose runs are recorded as lint runs.
pub fn record_with_lint(state: &Path, address: &str, worktree: &Path, listed: &[String], lint: Option<&str>, input: &Value, at: u64) -> Vec<Run> {
    let ended = outcome(input, listed);
    let lints = ended.iter().filter(|ended| is_lint(&ended.runner, lint)).count();
    let tests = ended.len() - lints;
    ended.into_iter().map(|ended| { let in_line = if is_lint(&ended.runner, lint) { lints } else { tests }; Ended { in_line, line: lints + tests, ..ended } })
        .filter_map(|ended| record_one(state, address, worktree, input, ended, at, lint)).collect()
}

fn record_one(state: &Path, address: &str, worktree: &Path, input: &Value, ended: Ended, at: u64, lint: Option<&str>) -> Option<Run> {
    let Ended { command, runner, exit, finished, output, says, background, in_line, line, queued, moved } = ended;
    let background = background.filter(|_| !moved);
    let lint = is_lint(&runner, lint);
    let summary = if background.is_some() { None } else { summary(&output) };
    let (result, why) = if moved { (Outcome::Unknown, MOVED) } else if background.is_some() { (Outcome::Unknown, IN_BACKGROUND) } else if queued && summary.as_ref().is_none_or(|summary| summary.ran_none) { (Outcome::Unknown, held_back(&output)) } else { judged(finished, says, summary.as_ref()) };
    let (sha, dirty, code, saved) = match snapshot(worktree) {
        Ok((sha, dirty, code)) => (sha, dirty, code, true),
        Err(_) => (git(worktree, &["rev-parse", "HEAD"]).unwrap_or_default(), true, String::new(), false),
    };
    let (result, why, background) = if saved { (result, why, background) } else { (Outcome::Unknown, UNSAVED, None) };
    let command = if command.chars().count() > COMMAND_LIMIT { format!("{}…", command.chars().take(COMMAND_LIMIT).collect::<String>()) } else { command };
    let transcript = if background.as_deref().is_some_and(|id| !id.is_empty()) { input["transcript_path"].as_str().unwrap_or_default().to_string() } else { String::new() };
    let run = Run { command, runner, result, why: why.to_string(), exit, duration_ms: input["duration_ms"].as_u64(), summary: summary.map(|summary| summary.text).unwrap_or_default(), sha, dirty, code, at, background: background.unwrap_or_default(), transcript, says: Some(says), worktree: worktree.to_string_lossy().into_owned(), read_to: 0, sandboxed: crate::sandbox::marked(state, worktree), in_line, line, lint };
    if !never_ran(&run) && save(state, address, &run).is_err() {
        return Some(Run { result: Outcome::Unknown, why: UNKEPT.to_string(), ..run });
    }
    Some(run)
}

// The PostToolUse and PostToolUseFailure hooks on a task's Bash; it prints only what the task must hear about a test run kebbie could not record.
pub fn hook(address: &str, input: &str) -> String {
    let payload = crate::hooks::Payload::parse(input);
    let input = payload.value();
    let Some(cwd) = payload.cwd().map(PathBuf::from) else { return String::new() };
    let settings = crate::config::resolve(Some(&cwd)).map(|loaded| loaded.settings);
    if settings.as_ref().is_ok_and(|settings| settings.steps.value) && let Ok(state) = state_dir() {
        tasks::subtasks_noted_after(&state, address, input);
    }
    let lint = settings.as_ref().ok().and_then(|settings| settings.tests_lint_command.value.clone());
    let listed = settings.map(|settings| listed_for(&settings)).unwrap_or_else(|_| commands(&[]));
    let mut said = Vec::new();
    if payload.tool_name() == Some("Bash") && let Ok(state) = state_dir() {
        let command = payload.command().unwrap_or_default();
        let missed = unrecorded(command, &listed);
        said.extend(missed.as_deref().map(unrecorded_context));
        note_seen(&state, address, command, missed, crate::messages::now());
        if checks_something(command) {
            crate::verify_after::note_ran(&state, address, command, ending(input).and_then(|ended| ended.exit));
        }
    }
    let settled: Vec<Run> = state_dir().map(|state| settle(&state, address, &listed, crate::messages::now())).unwrap_or_default().into_iter().filter(|run| !run.lint).collect();
    let mut passed = passed_in(address, &settled);
    for run in recorded(address, &cwd, &listed, lint.as_deref(), input) {
        if run.result == Outcome::Passed && !run.lint {
            passed = passed.or_else(|| passed_in(address, std::slice::from_ref(&run)));
        }
        said.extend(ran_context(&run));
    }
    if let Some(worktree) = passed && let Ok(state) = state_dir() {
        crate::review::again_for_tests(&worktree, address, &crate::status::named(&state, address));
    }
    if said.is_empty() { String::new() } else { crate::hooks::Answer::Context { event: input["hook_event_name"].clone(), text: said.join("\n") }.render() }
}

// The worktree of the task under `address` that one of these runs passed in, wherever the shell that ran the hook stands now.
fn passed_in(address: &str, runs: &[Run]) -> Option<PathBuf> {
    runs.iter().filter(|run| run.result == Outcome::Passed && !run.worktree.is_empty()).map(|run| PathBuf::from(&run.worktree))
        .find(|worktree| peers::holder_at(worktree).as_deref() == Some(address))
}

fn recorded(address: &str, cwd: &Path, listed: &[String], lint: Option<&str>, input: &Value) -> Vec<Run> {
    if outcome(input, listed).is_empty() {
        return Vec::new();
    }
    let (Ok(top), Ok(state)) = (git(cwd, &["rev-parse", "--show-toplevel"]), state_dir()) else { return Vec::new() };
    if peers::me_as(Path::new(&top), input["session_id"].as_str().filter(|id| !id.is_empty())).as_deref() != Some(address) {
        return Vec::new();
    }
    record_with_lint(&state, address, Path::new(&top), listed, lint, input, crate::messages::now())
}

// Why a build held back never ran: a disk too full when its refusal says so, else its place in the build line.
fn held_back(output: &str) -> &'static str {
    if crate::builds::disk_refused_in(output) { LOW_DISK } else { QUEUED }
}

// What the task must hear about a run it just made: an unknown result, or a tree that differs from HEAD, whose run counts for HEAD only once a commit holds exactly that tree.
fn ran_context(run: &Run) -> Option<String> {
    if run.result == Outcome::Unknown {
        return Some(unknown_context(run));
    }
    if !run.dirty {
        return None;
    }
    let result = if run.result == Outcome::Passed { "passed" } else { "failed" };
    Some(format!("kebbie recorded `{}` ({result}) on uncommitted changes, so it does not count for HEAD {}: it counts only for a commit that holds exactly the tree it ran on. Commit those changes as they stand, or run it again once the tree matches the commit you mean to test.", run.runner, run.short()))
}

fn unknown_context(run: &Run) -> String {
    if run.why == LOW_DISK {
        return format!("kebbie recorded `{}` without a result: {LOW_DISK}; free space on that disk, then run it again.", run.runner);
    }
    if run.why == QUEUED {
        return format!("kebbie recorded `{}` without a result: {QUEUED}. Run it again once kebbie tells you a build slot is free.", run.runner);
    }
    if run.why == UNSAVED {
        return format!("kebbie recorded `{}` without a result: {UNSAVED}, HEAD included, as git could not add every file of the tree to a commit (a file it cannot read, or a folder that is a git repository without a commit). Commit those changes, then run it again with nothing left uncommitted.", run.runner);
    }
    if run.why == UNKEPT {
        return format!("kebbie could not record `{}`: {UNKEPT}, so it counts as no test run. Run it again once kebbie's state folder can be written to.", run.runner);
    }
    if run.why == MOVED {
        return format!("kebbie recorded `{}` without a result: {MOVED}. To test an earlier commit, check it out in one shell command (`git checkout --detach <sha>`), run the tests in the next, which kebbie records on that commit, and switch back in a third.", run.runner);
    }
    if run.lint {
        return format!("kebbie recorded `{}` without a result: {}. A ready report and every push wait for a green run of the repo's lint, and only a run whose result kebbie read counts, so saying in your report how it ended does not stand in for it: run it again in the foreground, as a command of its own, with no pipe after it.", run.runner, run.why);
    }
    if run.why == IN_BACKGROUND {
        let settles = if run.background.is_empty() { "kebbie cannot see how it ends" } else { "kebbie reads its result from the notice of its end at your next shell command" };
        return format!("kebbie recorded `{}` without a result: it is {IN_BACKGROUND}, and {settles}. Until then it counts as no test run: before you report, run it in the foreground, or say in your report how it ended.", run.runner);
    }
    format!("kebbie recorded `{}` without a result: {}. Run it again without a pipe after it, and with nothing after it or `; echo exit $?` right after it, or say in your report how it ended.", run.runner, run.why)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Covered,
    Stale,
    Failed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub mark: Mark,
    pub text: String,
}

impl Shown {
    pub fn symbol(&self) -> &'static str {
        match self.mark {
            Mark::Covered => "✓",
            Mark::Stale => "○",
            Mark::Failed => "✗",
            Mark::Unknown => "?",
        }
    }

    pub fn line(&self) -> String {
        format!("{} {}", self.symbol(), self.text)
    }
}

// The latest run against the code now: covered when it passed on the same code with a clean tree, failed or unknown whatever the code since.
pub fn shown(run: &Run, current: impl Fn(&str) -> bool, clean: bool) -> Shown {
    let counts = if run.summary.is_empty() { String::new() } else { format!(" · {}", run.summary) };
    let unverified = if run.sandboxed { "" } else { UNVERIFIED };
    match run.result {
        Outcome::Failed => return Shown { mark: Mark::Failed, text: format!("{} failed{counts} · at {}{unverified}", run.runner, run.short()) },
        Outcome::Unknown => {
            let why = if run.why.is_empty() { String::new() } else { format!(", {}", run.why) };
            return Shown { mark: Mark::Unknown, text: format!("{} result unknown{why}{counts} · at {}{unverified}", run.runner, run.short()) };
        }
        Outcome::Passed => {}
    }
    if clean && current(&run.code) {
        Shown { mark: Mark::Covered, text: format!("{}{counts} · at {}{unverified}", run.runner, run.short()) }
    } else {
        Shown { mark: Mark::Stale, text: format!("{}{counts} · at {}, code changed since{unverified}", run.runner, run.short()) }
    }
}

struct Task {
    path: PathBuf,
    upstream: String,
    address: String,
}

fn task_at(cwd: &Path, name: Option<&str>) -> Result<Task> {
    let repo = main_checkout(cwd)?;
    let slot = tasks::find_task(&repo, name, cwd)?;
    Ok(Task { upstream: default_branch(&repo)?, address: peers::address(tasks::task_of(&slot), &name_of(&repo)), path: slot.path })
}

impl Task {
    fn judge(&self, run: &Run) -> Shown {
        let head = git(&self.path, &["rev-parse", "HEAD"]).unwrap_or_default();
        shown(run, |code| tasks::same_code(&self.path, &self.upstream, code, &head), is_clean(&self.path).unwrap_or(false))
    }
}

// The line the board and the push dialog show for the task whose worktree this is.
pub fn for_path(path: &Path) -> Option<Shown> {
    let task = task_at(path, None).ok()?;
    let runs = runs_in(&state_dir().ok()?, &task.address);
    Some(task.judge(latest(&runs)?))
}

// Whether the hook that records test runs works in the task, so a missing run reads as no run only when it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hook {
    Works,
    NeverRan,
    Broken,
}

fn with_changes(run: &Run) -> &'static str {
    if run.dirty { " · with uncommitted changes" } else { "" }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

// Every run on the reviewed code, one line per command and test command in it, so a task that ran its tests fifty times still reads short; older runs only when none ran on that code.
pub fn brief(runs: &[Run], on_reviewed: impl Fn(&Run) -> bool, judge: impl Fn(&Run) -> Shown, hook: Hook, unrecorded: &[String]) -> String {
    let mut lines = Vec::new();
    let reviewed: Vec<&Run> = runs.iter().rev().filter(|run| on_reviewed(run)).collect();
    if !reviewed.is_empty() {
        lines.push("The test runs kebbie recorded on the code under review, one line per command and test command in it, newest first (✓ passed, ✗ failed, ? result unknown); weigh them in the Tests step:".to_string());
        let mut commands: Vec<(&str, &str)> = Vec::new();
        for run in &reviewed {
            if !commands.contains(&(run.command.as_str(), run.runner.as_str())) {
                commands.push((&run.command, &run.runner));
            }
        }
        for (command, runner) in commands {
            let same: Vec<&&Run> = reviewed.iter().filter(|run| run.command == command && run.runner == runner).collect();
            let newest = same[0];
            let tally = |result: Outcome| same.iter().filter(|run| run.result == result).count();
            let unknown = match tally(Outcome::Unknown) { 0 => String::new(), count => format!(", {count} unknown") };
            let tally = if same.len() == 1 { String::new() } else { format!(" · {} ({} passed, {} failed{unknown}), the newest:", plural(same.len(), "run"), tally(Outcome::Passed), tally(Outcome::Failed)) };
            lines.push(format!("- `{command}`{tally} {}{}", judge(newest).line(), with_changes(newest)));
        }
        if reviewed.iter().all(|run| run.result == Outcome::Unknown) {
            lines.push("kebbie saw none of these runs end with a result it could read, so they prove neither a pass nor a fail: treat them as no recorded run and ask in the Tests step which tests passed.".to_string());
        }
    } else if !runs.is_empty() {
        lines.push("No test run kebbie recorded ran on the code under review. The newest older ones (○ passed on older code, ✗ failed, ? result unknown), for the Tests step:".to_string());
        for run in runs.iter().rev().take(OLDER_SHOWN) {
            lines.push(format!("- {} · `{}`{}", judge(run).line(), run.command, with_changes(run)));
        }
    } else {
        lines.push(match hook {
            Hook::Works => "kebbie recorded no test run in this task: say whether the change needed one.".to_string(),
            Hook::NeverRan => "kebbie's hook that records test runs never ran in this task: either its Claude ran no shell command, or the hook is broken. So no recorded run does not prove that no test ran; ask in the Tests step which tests ran.".to_string(),
            Hook::Broken => "The task's hooks run a kebbie that is no longer installed, so the hook that records test runs is broken and nothing it ran was recorded. Say so in the Tests step: a missing record here is not a missing test run.".to_string(),
        });
    }
    let named = |hidden_ones: bool| unrecorded.iter().filter(|command| hidden(command) == hidden_ones).map(|command| format!("`{command}`")).collect::<Vec<_>>().join(", ");
    if unrecorded.iter().any(|command| !hidden(command)) {
        lines.push(format!("It also ran {}, which looks like a test run but is not in task.test_commands, so kebbie did not record its result.", named(false)));
    }
    if unrecorded.iter().any(|command| hidden(command)) {
        lines.push(format!("It also ran {} inside a loop, a condition or xargs, where kebbie cannot tell a test run's result, so it did not record it.", named(true)));
    }
    lines.join("\n")
}

fn hook_in(state: &Path, address: &str, seen: &Seen) -> Hook {
    let settings = state.join("roles").join(format!("{address}.settings.json"));
    let broken = fs::read_to_string(settings).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).is_some_and(|settings| !crate::restart::gone_hooks(&settings).is_empty());
    match (broken, seen.at) {
        (true, _) => Hook::Broken,
        (false, None) => Hook::NeverRan,
        (false, Some(_)) => Hook::Works,
    }
}

// A commit under review, with its order group and whether it ends a part: the last of its subtask's commits in branch order that no later commit of its group follows, or the branch's last.
#[derive(Clone, Debug, PartialEq)]
pub struct Reviewed {
    pub sha: String,
    pub subject: String,
    pub ends_part: bool,
    pub group: Option<String>,
}

pub const NO_TESTS: &str = "This repo can run no test: it names no test command, holds no test runner's file such as Cargo.toml or package.json, and kebbie recorded no test run in this task. So no run is owed here: ask for none, and in the Tests step judge only whether the change needs a test the repo lacks.";

pub const CI_SKIPS: &str = "Every file this branch changes is one the repo's CI starts no test run for, by the paths and paths-ignore filters of its workflows, so no test can see the change and no run is owed here: ask for none, and in the Tests step judge only whether the change needs a test the repo lacks.";

// A run counts for the review when it ran on the reviewed commit's tree, so a reworded commit keeps it; uncommitted work since does not make it stale, as the reviewer reads commits. With the default branch, a run also counts for each commit before the last that holds its code rebased cleanly.
pub fn brief_for(state: &Path, address: &str, worktree: &Path, sha: &str, commits: &[Reviewed], upstream: Option<&str>) -> String {
    let seen = seen_in(state, address);
    let listed = listed_in(worktree);
    settle(state, address, &listed, crate::messages::now());
    let unrecorded: Vec<String> = seen.unrecorded.iter().filter(|command| recognise(command, &listed).is_none()).cloned().collect();
    let runs = runs_in(state, address);
    if unrecorded.is_empty() && crate::commit_tests::results(state, address).is_empty() && crate::config::resolve(Some(worktree)).is_ok_and(|loaded| !crate::required_runs::can_test(&loaded.settings, &runs, worktree)) {
        return NO_TESTS.to_string();
    }
    if unrecorded.is_empty() && upstream.and_then(|upstream| crate::repo::git(worktree, &["merge-base", sha, upstream]).ok()).is_some_and(|base| crate::ci_skips::unseen_since(worktree, &base, sha)) {
        return CI_SKIPS.to_string();
    }
    let reviewed = tree_of(worktree, sha);
    let current = |code: &str| code == sha || (reviewed.is_some() && tree_of(worktree, code) == reviewed);
    let trees = trees_of(worktree, commits.iter().map(|commit| commit.sha.as_str()));
    let rebased = upstream.and_then(|upstream| crate::required_runs::Rebased::read(worktree, upstream, sha));
    let covered = |run: &Run| covered_by(worktree, &trees, rebased.as_ref(), &run.code);
    let judge = |run: &Run| match covered(run).first() {
        Some(commit) if !current(&run.code) && run.result == Outcome::Passed => on_commit(run, commit),
        _ => on_reviewed(shown(run, current, true), run),
    };
    let mut text = brief(&runs, |run| current(&run.code), judge, hook_in(state, address, &seen), &unrecorded);
    if commits.len() > 1 {
        text.push('\n');
        text.push_str(&each_commit(&runs, commits, |run| covered(run), &crate::commit_tests::results(state, address)));
    }
    text
}

// One line per commit under review with the newest result of each command that ran on its code, so per-commit runs read as covering their own commit.
pub fn each_commit(runs: &[Run], commits: &[Reviewed], covered: impl Fn(&Run) -> Vec<String>, kebbies: &BTreeMap<String, CommitTests>) -> String {
    let owners: Vec<Vec<String>> = runs.iter().map(&covered).collect();
    let mut lines = vec![format!("Each commit under review, oldest first, with the newest result of each test command kebbie recorded on its own code and of {PER_COMMIT}, which tests each commit apart from the task (✓ passed, ✗ failed, ? result unknown). A passing run is needed on each commit that ends a part, the last of its subtask's commits and the branch's last; a run on a commit a clean rebase carried over still counts for every commit but the branch's last, which needs one on its own code; a commit inside a part needs none, and commits in one order group go out together, so a push never stops inside a group:")];
    for commit in commits {
        let mut seen: Vec<(&str, &str)> = Vec::new();
        let own = kebbies.get(&commit.sha).map(|tests| tests.state);
        let mut results: Vec<String> = match own { Some(TestsState::Passed) => vec![format!("✓ {PER_COMMIT}")], Some(TestsState::Failed) => vec![format!("✗ {PER_COMMIT}")], Some(TestsState::Running) => vec![format!("? {PER_COMMIT}, still running")], _ => Vec::new() };
        for (run, owner) in runs.iter().zip(&owners).rev() {
            if !owner.contains(&commit.sha) || seen.contains(&(run.command.as_str(), run.runner.as_str())) {
                continue;
            }
            seen.push((&run.command, &run.runner));
            let symbol = match run.result { Outcome::Passed => "✓", Outcome::Failed => "✗", Outcome::Unknown => "?" };
            results.push(format!("{symbol} `{}`{}", run.command, with_changes(run)));
        }
        let group = commit.group.as_ref().map(|group| format!(" · order group {group}")).unwrap_or_default();
        let part = if commit.ends_part { " · ends a part" } else { "" };
        let passed = own == Some(TestsState::Passed) || runs.iter().zip(&owners).any(|(run, owner)| owner.contains(&commit.sha) && run.result == Outcome::Passed);
        let results = if results.is_empty() { "no run on its code".to_string() } else if passed { results.join(", ") } else { format!("{}, none passed", results.join(", ")) };
        lines.push(format!("- {} {}{group}{part}: {results}", &commit.sha[..7.min(commit.sha.len())], commit.subject));
    }
    lines.join("\n")
}

// A passing run on an earlier commit under review covers that commit, not the branch's last.
fn on_commit(run: &Run, commit: &str) -> Shown {
    let counts = if run.summary.is_empty() { String::new() } else { format!(" · {}", run.summary) };
    let unverified = if run.sandboxed { "" } else { UNVERIFIED };
    Shown { mark: Mark::Stale, text: format!("{}{counts} · covers commit {} under review, not the last{unverified}", run.runner, &commit[..7.min(commit.len())]) }
}

// In the brief a run on the reviewed code says so, since its own sha may be an older commit that holds the same tree.
fn on_reviewed(shown: Shown, run: &Run) -> Shown {
    if shown.mark != Mark::Covered {
        return shown;
    }
    let counts = if run.summary.is_empty() { String::new() } else { format!(" · {}", run.summary) };
    let unverified = if run.sandboxed { "" } else { UNVERIFIED };
    Shown { text: format!("{}{counts} · covers the reviewed code{unverified}", run.runner), ..shown }
}

pub fn trees_of<'a>(worktree: &Path, shas: impl IntoIterator<Item = &'a str>) -> Vec<(String, Option<String>)> {
    shas.into_iter().map(|sha| (sha.to_string(), tree_of(worktree, sha))).collect()
}

// The commits under review a run on `code` covers: the commit it ran on, every one holding its tree, and each before the branch's last that holds its code rebased cleanly; the reviewer's brief and the trigger that sends a task back to it both count by this.
pub fn covered_by(worktree: &Path, trees: &[(String, Option<String>)], rebased: Option<&crate::required_runs::Rebased>, code: &str) -> Vec<String> {
    let tree = tree_of(worktree, code);
    let carried = rebased.map(|rebased| rebased.carried(code)).unwrap_or_default();
    trees.iter().filter(|(commit, own)| commit == code || (own.is_some() && *own == tree) || carried.contains(commit)).map(|(commit, _)| commit.clone()).collect()
}

pub fn tree_of(worktree: &Path, rev: &str) -> Option<String> {
    git(worktree, &["rev-parse", &format!("{rev}^{{tree}}")]).ok()
}

fn duration(ms: u64) -> String {
    if ms < 60_000 { format!("{:.1}s", ms as f64 / 1000.0) } else { format!("{}m {}s", ms / 60_000, ms / 1000 % 60) }
}

pub fn print(cwd: &Path, name: Option<&str>, as_json: bool) -> Result<String> {
    let task = task_at(cwd, name)?;
    let state = state_dir()?;
    record_readable(&state, &task.address, crate::sandbox::confined())?;
    settle(&state, &task.address, &listed_in(&task.path), crate::messages::now());
    let runs = runs_in(&state, &task.address);
    if as_json {
        let items: Vec<Value> = runs.iter().rev().map(|run| {
            let mut value = run.to_json();
            let judged = task.judge(run);
            value["shown"] = json!(judged.line());
            value["current"] = json!(judged.mark == Mark::Covered);
            value
        }).collect();
        return serde_json::to_string_pretty(&json!({ "task": task.address, "runs": items })).map_err(|error| error.to_string());
    }
    if runs.is_empty() {
        return Ok(format!("No test run recorded for {}: kebbie records the test commands its Claude runs (task.test_commands adds to the built-in list).", task.address));
    }
    let mut lines = vec![format!("Test runs of {}, newest first:", task.address)];
    for run in runs.iter().rev() {
        let mut facts = vec![crate::board::widgets::ago(run.at)];
        facts.extend(run.duration_ms.map(duration));
        facts.extend(run.exit.map(|exit| format!("exit {exit}")));
        if run.dirty {
            facts.push("uncommitted changes".to_string());
        }
        lines.push(format!("{}\n    {} ({})", task.judge(run).line(), run.command, facts.join(" · ")));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(extra: &[&str]) -> Vec<String> {
        commands(&extra.iter().map(|command| command.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_test_command_is_known_by_its_start_after_cd_and_environment_assignments() {
        let list = listed(&[]);
        assert_eq!(recognise("cargo test", &list), Some("cargo test"));
        assert_eq!(recognise("cargo test --lib evidence 2>&1 | tail -20", &list), Some("cargo test"));
        assert_eq!(recognise("cd /src/wt1.app && RAILS_ENV=test bin/rails test test/models", &list), Some("bin/rails test"));
        assert_eq!(recognise("cd a && cd b && FOO='a b' BAR=\"c d\" pytest -q", &list), Some("pytest"));
        assert_eq!(recognise("env CI=1 npm test", &list), Some("npm test"));
        assert_eq!(recognise("uv run pytest tests/", &list), Some("uv run pytest"), "the longest listed command wins");
        assert_eq!(recognise("bundle exec rspec spec/models", &list), Some("bundle exec rspec"));
        assert_eq!(recognise("cargo testify", &list), None, "whole words only");
        assert_eq!(recognise("cargo build && cargo test", &list), Some("cargo test"), "any command of the chain counts");
        assert_eq!(recognise("echo cargo test", &list), None);
        assert_eq!(recognise("bin/test unit", &list), None);
        assert_eq!(recognise("bin/test unit", &listed(&["bin/test"])), Some("bin/test"), "a repo's own runner is added to the list");
        assert_eq!(recognise("make check", &listed(&["make check", ""])), Some("make check"));
        assert_eq!(recognise("./script/test --fast", &listed(&["script/test"])), Some("script/test"), "a leading ./ runs the same script");
        assert_eq!(recognise("cd app && ./script/test", &listed(&["script/test"])), Some("script/test"));
        assert_eq!(recognise("script/test", &listed(&["./script/test"])), Some("./script/test"));
    }

    #[test]
    fn a_whole_run_is_the_command_with_flags_of_its_own_at_most() {
        assert!(whole_run("cargo test --locked", "cargo test --locked"));
        assert!(whole_run("cd w && HERDR_BIN_PATH=false cargo test --locked -q 2>&1 | tail -3", "cargo test --locked"), "flags, assignments and what reads its output keep it whole");
        assert!(whole_run("./scripts/check.sh", "scripts/check.sh"));
        assert!(!whole_run("cargo test --locked evidence", "cargo test --locked"), "a filter narrows it");
        assert!(!whole_run("cargo test", "cargo test --locked"), "a shorter command is another one");
        assert!(!whole_run("cargo test --locked evidence; cargo test --locked", "cargo test --locked"), "the first run of it in the line is the one recorded");
        let full = "xcodebuild test";
        assert!(whole_run("xcodebuild test -project App.xcodeproj -scheme App", full), "a single-dash word flag takes the next word as its value");
        assert!(whole_run("xcodebuild test -scheme App -destination 'platform=iOS Simulator,name=iPhone 15' -quiet", full), "a quoted value with spaces is one value");
        assert!(whole_run("go test ./... -count 1 -v", "go test ./..."), "a value after the command's own words");
        assert!(whole_run("xcodebuild test -quiet -scheme App", full), "a flag followed by a flag has no value");
        assert!(!whole_run("cargo test -q evidence", "cargo test"), "a one-letter flag takes no value");
        assert!(!whole_run("xcodebuild test -project App.xcodeproj -only-testing AppTests/Login", full), "a run narrowed to some tests is not the whole suite");
        assert!(!whole_run("xcodebuild test -project App.xcodeproj -only-testing:AppTests/Login", full), "nor with its value joined on");
        assert!(!whole_run("go test ./... -run=TestLogin", "go test ./..."));
        assert!(!whole_run("pytest -vv tests/test_a.py", "pytest"), "stacked short flags take no value");
        assert!(!whole_run("rspec -fd spec/a_spec.rb", "rspec"));
        assert!(!whole_run("cargo test -p app", "cargo test"), "a value flag of one runner is no value flag of another");
        assert!(whole_run("go test ./... -p 4", "go test ./..."));
        assert!(!whole_run("xcodebuild test -scheme \"My App\" -only-testing:AppTests/Login", "xcodebuild test -scheme \"My App\""), "a quoted value in the command itself is one word");
        assert!(whole_run("xcodebuild test -scheme \"My App\" -quiet", "xcodebuild test -scheme \"My App\""));
        let list = listed(&["scripts/check.sh"]);
        assert_eq!(whole_command("uv run pytest -q", &list).as_deref(), Some("uv run pytest"));
        assert_eq!(whole_command("./scripts/check.sh", &list).as_deref(), Some("scripts/check.sh"));
        assert_eq!(whole_command("uv run pytest tests/test_a.py", &list), None);
        let mut settings = crate::config::settings(&crate::config::Worktree::default(), &crate::config::Machine::default());
        settings.tests_full_command.value = Some("make check".to_string());
        assert_eq!(recognise("make check", &listed_for(&settings)), Some("make check"), "the full command is recorded without being in task.test_commands");
    }

    #[test]
    fn the_repos_lint_is_recorded_and_counts_only_word_for_word() {
        let lint = "cargo clippy --locked --all-targets -- -D warnings";
        let mut settings = crate::config::settings(&crate::config::Worktree::default(), &crate::config::Machine::default());
        settings.tests_lint_command.value = Some(lint.to_string());
        assert_eq!(recognise(lint, &listed_for(&settings)), Some(lint), "the lint is recorded without being in task.test_commands");
        assert!(exact_run(lint, lint));
        assert!(exact_run(&format!("cd w && CARGO_TERM_COLOR=never {lint} 2>&1"), lint), "cd, assignments and a redirection keep it the same run");
        assert!(!exact_run(&format!("{lint} -A clippy::too_many_arguments"), lint), "a warning allowed after it is another lint");
        assert!(!exact_run("cargo clippy --locked -- -D warnings", lint), "a run without all targets is another lint");
        assert!(is_lint(lint, Some(lint)) && is_lint(&format!("./{lint}"), Some(lint)) && !is_lint("cargo test", Some(lint)) && !is_lint(lint, None));
    }

    #[test]
    fn lint_runs_are_a_kind_of_their_own_that_no_reader_of_test_runs_sees() {
        let dir = repo();
        let state = dir.join("state");
        let lint = "cargo clippy --locked --all-targets -- -D warnings";
        let list = listed(&[lint]);
        let red_tests = json!({ "hook_event_name": "PostToolUseFailure", "tool_name": "Bash", "tool_input": { "command": "cargo test --locked" }, "error": "Exit code 101\ntest result: FAILED. 1 passed; 1 failed" });
        record_with_lint(&state, "billing@app", &dir, &list, Some(lint), &red_tests, 1);
        let green_lint = record_with_lint(&state, "billing@app", &dir, &list, Some(lint), &passed(lint), 2);
        assert!(green_lint[0].lint && green_lint[0].result == Outcome::Passed);
        let tests = runs_in(&state, "billing@app");
        assert_eq!(tests.iter().map(|run| run.runner.as_str()).collect::<Vec<_>>(), ["cargo test"], "the board, the push dialog, the commit tests and the reviewer read test runs only");
        assert_eq!(latest(&tests).map(|run| run.result), Some(Outcome::Failed), "a green lint after a red test run leaves the tests red");
        assert_eq!(lint_runs_in(&state, "billing@app").iter().map(|run| run.runner.as_str()).collect::<Vec<_>>(), [lint]);
        settle(&state, "billing@app", &list, 3);
        assert_eq!((runs_in(&state, "billing@app").len(), lint_runs_in(&state, "billing@app").len()), (1, 1), "settling keeps both kinds");
        let both = record_with_lint(&state, "billing@app", &dir, &list, Some(lint), &passed(&format!("{lint} && cargo test --locked -q")), 4);
        assert_eq!(both.iter().map(|run| (run.lint, run.in_line)).collect::<Vec<_>>(), [(true, 1), (false, 1)], "a line's runs are counted per kind");
        assert_eq!(latest(&runs_in(&state, "billing@app")).map(|run| (run.result, run.at)), Some((Outcome::Passed, 4)), "green tests in a line with the lint end the earlier red run");
        let without = record_in(&state, "billing@app", &dir, &list, &passed(lint), 5);
        assert!(!without[0].lint, "a repo that names no lint records every listed run as a test run");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_test_command_after_a_separate_statement_or_a_wrapper_is_recorded() {
        let list = listed(&["script/test"]);
        for (command, runner) in [
            ("cd /src/wt1.app; script/test spec/a_spec.rb spec/b_spec.rb 2>&1 | grep examples", "script/test"),
            ("T=$(mktemp -d /tmp/kbj.XXXX); TMPDIR=$T script/test spec/javascripts/x_spec.js 2>&1 | tail -6; rm -rf $T", "script/test"),
            ("TMPDIR=$(mktemp -d); script/test", "script/test"),
            ("export CI=1; script/test", "script/test"),
            ("cd x; script/test", "script/test"),
            ("timeout 600 bin/rails test", "bin/rails test"),
            ("nice -n 5 cargo test", "cargo test"),
            ("time cargo test", "cargo test"),
            ("nohup npm test", "npm test"),
            ("set -euo pipefail\ncd app\nbin/rails test test/models", "bin/rails test"),
            ("bash -c 'cd app && script/test'", "script/test"),
            ("(cd app; cargo test)", "cargo test"),
        ] {
            assert_eq!(recognise(command, &list), Some(runner), "{command}");
        }
        for command in ["echo 'cd x; script/test'", "git commit -m 'run cargo test; fix'", "for f in a b; do script/test $f; done", "ls | xargs cargo test", "x=$(cargo test)", "set -e\ncat <<'EOF' > plan.md\ncargo test\nEOF"] {
            assert_eq!(recognise(command, &list), None, "{command}");
        }
    }

    #[test]
    fn every_test_command_of_a_chain_is_found_in_order_with_its_own_exit() {
        let list = listed(&["script/test"]);
        assert_eq!(recognise("cd /src/wt1.app; true; bin/rspec spec/some_spec.rb", &list), Some("bin/rspec"), "the reported line");
        assert_eq!(recognise("cd w; spring stop >/dev/null; script/test spec/a_spec.rb 2>&1 | grep -E \"examples|Failure\"", &list), Some("script/test"));
        let found = find_all("bin/rspec spec/a_spec.rb; timeout 60 npm test && echo done", &list);
        assert_eq!(found, [Found { runner: "bin/rspec", exit: Exit::Silent(OTHER), echo: None, moved: false }, Found { runner: "npm test", exit: Exit::ZeroOnly, echo: None, moved: false }]);
        assert_eq!(find_all("(cd app; cargo test) && bash -c 'pytest -q'", &list).iter().map(|found| found.runner).collect::<Vec<_>>(), ["cargo test", "pytest"]);
        assert_eq!(find_all("for f in a b; do script/test $f; done; echo cargo test", &list), []);
    }

    #[test]
    fn a_line_with_two_test_commands_records_each_with_its_own_result_line() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&[]);
        let mut both = passed("bin/rspec spec/a_spec.rb; npm test");
        both["tool_response"]["stdout"] = json!("F.\n\n2 examples, 1 failure\n\n> jest\nTests:       4 passed, 4 total\nTime: 1s");
        let runs = record_in(&state, "billing@app", &dir, &list, &both, 1);
        assert_eq!(runs.iter().map(|run| (run.runner.as_str(), run.result, run.summary.as_str(), run.in_line)).collect::<Vec<_>>(), [
            ("bin/rspec", Outcome::Failed, "2 examples, 1 failure", 2), ("npm test", Outcome::Passed, "4 passed, 4 total", 2),
        ]);
        assert_eq!(runs_in(&state, "billing@app").len(), 2);
        assert_eq!(latest(&runs_in(&state, "billing@app")).map(|run| run.runner.as_str()), Some("bin/rspec"), "the green run after it in the line never hides the red one");
        let mut cargo = passed("cargo test; cargo test --doc");
        cargo["tool_response"]["stdout"] = json!("test result: ok. 2 passed; 0 failed\ntest result: ok. 1 passed; 0 failed");
        let unsure = record_in(&state, "billing@app", &dir, &list, &cargo, 2);
        assert_eq!(unsure.iter().map(|run| (run.result, run.summary.as_str())).collect::<Vec<_>>(), [(Outcome::Unknown, ""), (Outcome::Passed, "")], "result lines that do not count out per run decide nothing, and only the last run's exit is its own");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failure_in_output_that_cannot_be_cut_per_run_fails_every_run_of_the_line() {
        let dir = repo();
        let state = dir.join("state");
        let mut cargo = passed("cargo test -p a; cargo test -p b");
        cargo["tool_response"]["stdout"] = json!("test result: FAILED. 1 passed; 1 failed\ntest result: ok. 3 passed; 0 failed");
        let runs = record_in(&state, "billing@app", &dir, &listed(&[]), &cargo, 1);
        assert_eq!(runs.iter().map(|run| run.result).collect::<Vec<_>>(), [Outcome::Failed, Outcome::Failed], "which run failed is unknown, so none of them is green");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_is_cut_after_each_runs_result_lines() {
        let cargo_then_jest = "Compiling x\ntest result: ok. 3 passed\nDoc-tests x\ntest result: ok. 1 passed\nPASS a.test.js\nTests: 2 passed, 2 total";
        let cut = parts(cargo_then_jest, 2).unwrap();
        assert_eq!(summary(&cut[0]).map(|found| found.text), Some("4 passed".to_string()), "a run's several cargo lines stay one block");
        assert_eq!(summary(&cut[1]).map(|found| found.text), Some("2 passed, 2 total".to_string()));
        assert_eq!(parts("2 examples, 0 failures\n3 examples, 1 failure", 2).map(|parts| parts.len()), Some(2), "two rspec runs are two blocks");
        assert_eq!(parts("2 examples, 0 failures", 2), None);
    }

    #[test]
    fn a_test_command_another_command_launches_is_named_up_to_the_test_command() {
        let list = listed(&[]);
        assert_eq!(unrecorded("cd x; bundle exec spring rspec spec/a_spec.rb", &list).as_deref(), Some("bundle exec spring rspec"));
        assert_eq!(unrecorded("docker compose run --rm web bin/rspec spec/a_spec.rb", &list).as_deref(), Some("docker compose run --rm web bin/rspec"));
        assert_eq!(unrecorded("npx jest src", &list).as_deref(), Some("npx jest"));
        assert_eq!(recognise("docker compose run --rm web bin/rspec spec/a_spec.rb", &listed(&["docker compose run --rm web bin/rspec"])), Some("docker compose run --rm web bin/rspec"), "listing the named start records it");
        for command in ["chmod +x bin/test", "git commit -m 'cargo test passes'", "echo npm test", "cat bin/test", "cargo build --tests", "uvx mindin log append \"ran npm test and it passed\"", "uvx mindin note 'then bin/rspec ran'"] {
            assert_eq!(unrecorded(command, &list), None, "{command}");
        }
        let input = json!({ "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": { "command": "spring rspec spec/a_spec.rb" }, "cwd": "/nowhere" });
        let said: Value = serde_json::from_str(&hook("launched-note@app", &input.to_string())).unwrap();
        let text = said["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(text.contains("`spring rspec`") && text.contains("kebbie tell lead \"add spring rspec to task.test_commands\"") && text.contains("run it again once it is added"), "{text}");
    }

    #[test]
    fn a_listed_test_command_kebbie_cannot_attribute_is_told_to_the_task() {
        let list = listed(&["script/test"]);
        assert_eq!(unrecorded("for f in a b; do script/test $f; done", &list).as_deref(), Some("do script/test"));
        assert_eq!(unrecorded("ls spec | xargs bin/rails test", &list).as_deref(), Some("xargs bin/rails test"));
        assert_eq!(unrecorded("cd x; script/test", &list), None, "a recorded run needs no note");
        assert_eq!(unrecorded("cd x; make test", &list).as_deref(), Some("make test"), "after a separate statement too");
        let seen = Seen { at: Some(1), ran: None, check_since: None, skip_next: false, unrecorded: vec!["do script/test".to_string()] };
        assert_eq!(unrecorded_note(&seen, &list).as_deref(), Some("do script/test is not recorded as a test run: kebbie cannot tell its result inside a loop, a condition or xargs"));
        let brief = brief(&[], |_| true, |run: &Run| shown(run, |_| true, true), Hook::Works, &["do script/test".to_string(), "make test".to_string()]);
        assert!(brief.contains("It also ran `make test`, which looks like a test run but is not in task.test_commands") && brief.contains("It also ran `do script/test` inside a loop"), "{brief}");
        let input = json!({ "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": { "command": "cd x; make test" }, "cwd": "/nowhere" });
        let said: Value = serde_json::from_str(&hook("unrecorded-note@app", &input.to_string())).unwrap();
        assert_eq!(said["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        assert!(said["hookSpecificOutput"]["additionalContext"].as_str().unwrap().starts_with("kebbie did not record `make test` as a test run"), "{said}");
        assert_eq!(hook("unrecorded-note@app", &json!({ "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": { "command": "ls" }, "cwd": "/nowhere" }).to_string()), "", "nothing to say, nothing printed");
    }

    #[test]
    fn each_runner_gives_its_result_line() {
        let cases = [
            ("running 3 tests\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured\n\nrunning 490 tests\ntest result: ok. 490 passed; 0 failed; 1 ignored", "493 passed", false),
            ("test result: FAILED. 488 passed; 2 failed; 0 ignored", "488 passed, 2 failed", true),
            ("\u{1b}[32mtest result: ok\u{1b}[0m. 5 passed; 0 failed", "5 passed", false),
            ("     Summary [  12.302s] 493 tests run: 493 passed, 2 skipped", "493 passed, 2 skipped", false),
            ("     Summary [   1.0s] 10 tests run: 9 passed, 1 failed, 0 skipped", "9 passed, 1 failed, 0 skipped", true),
            ("Finished in 0.5 seconds\n12 examples, 0 failures, 2 pending", "12 examples, 0 failures, 2 pending", false),
            ("12 examples, 1 failure", "12 examples, 1 failure", true),
            ("Finished in 1.2s\n40 runs, 98 assertions, 0 failures, 0 errors, 1 skips", "40 runs, 98 assertions, 0 failures, 0 errors, 1 skips", false),
            ("40 runs, 98 assertions, 0 failures, 2 errors, 0 skips", "40 runs, 98 assertions, 0 failures, 2 errors, 0 skips", true),
            ("============ 12 passed, 1 skipped in 0.34s ============", "12 passed, 1 skipped in 0.34s", false),
            ("=== 1 failed, 11 passed in 2.01s ===", "1 failed, 11 passed in 2.01s", true),
            ("Test Suites: 3 passed, 3 total\nTests:       1 failed, 11 passed, 12 total", "1 failed, 11 passed, 12 total", true),
            (" Test Files  4 passed (4)\n      Tests  12 passed (12)", "12 passed (12)", false),
            ("  12 passing (40ms)\n  1 failing", "12 passing, 1 failing", true),
            ("ok  \texample.com/a\t0.012s\n?   \texample.com/b\t[no test files]\nok  \texample.com/c\t0.3s", "2 packages ok", false),
            ("--- FAIL: TestX (0.00s)\nFAIL\nFAIL\texample.com/a\t0.01s\nok  \texample.com/c\t0.3s", "1 package failed, 1 ok", true),
            ("Finished in 0.1 seconds\n1 doctest, 12 tests, 0 failures", "1 doctest, 12 tests, 0 failures", false),
            ("Test Suite 'All tests' failed at 2026-11-06.\n\t Executed 12 tests, with 1 failure (0 unexpected) in 3.012 (3.020) seconds\n\n** TEST FAILED **", "Executed 12 tests, with 1 failure (0 unexpected)", true),
            ("\t Executed 12 tests, with 0 failures (0 unexpected) in 3.012 (3.020) seconds\n** TEST SUCCEEDED **", "Executed 12 tests, with 0 failures (0 unexpected)", false),
            ("Testing failed:\n\tUITests-Runner encountered an error\n** TEST FAILED **", "TEST FAILED", true),
        ];
        for (output, text, failed) in cases {
            assert_eq!(summary(output), Some(Summary { text: text.to_string(), failed, ran_none: false }), "{output}");
        }
        assert_eq!(summary("Compiling kebbie\nerror[E0425]: cannot find value"), None);
    }

    #[test]
    fn a_test_run_whose_result_line_counts_no_test_is_unknown_and_never_passed() {
        for output in [
            "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out", "     Summary [   0.0s] 0 tests run: 0 passed, 0 skipped",
            "0 examples, 0 failures", "0 runs, 0 assertions, 0 failures, 0 errors, 0 skips", "============ no tests ran in 0.01s ============", "  0 passing (1ms)",
            "\t Executed 0 tests, with 0 failures (0 unexpected) in 0.0 (0.0) seconds\n** TEST SUCCEEDED **",
        ] {
            let found = summary(output).unwrap();
            assert!(found.ran_none && !found.failed, "{output}");
            assert_eq!(judged(true, Exit::Speaks, Some(&found)), (Outcome::Unknown, RAN_NONE), "{output}");
        }
        assert!(!summary("test result: ok. 3 passed; 0 failed").unwrap().ran_none);
        assert_eq!(judged(false, Exit::Speaks, summary("test result: FAILED. 0 passed; 1 failed").as_ref()), (Outcome::Failed, ""));
        let dir = repo();
        let mut filtered = passed("cargo test no_such_test");
        filtered["tool_response"]["stdout"] = json!("running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 490 filtered out");
        let run = record_in(&dir.join("state"), "billing@app", &dir, &listed(&[]), &filtered, 1).remove(0);
        assert_eq!((run.result, run.why.as_str()), (Outcome::Unknown, RAN_NONE), "a filter that matched nothing is no pass");
        fs::remove_dir_all(dir).unwrap();
    }

    fn repo() -> PathBuf {
        let dir = crate::sh::test_dir("evidence");
        let run = |args: &[&str]| git(&dir, &[&["-c", "user.name=Ada", "-c", "user.email=ada@example.com"], args].concat()).unwrap();
        run(&["init", "--quiet", "--initial-branch=main"]);
        fs::write(dir.join("a"), "one\n").unwrap();
        run(&["add", "a"]);
        run(&["commit", "--quiet", "-m", "first"]);
        run(&["checkout", "--quiet", "-b", "billing"]);
        dir
    }

    fn commit_all(dir: &Path, message: &str) {
        git(dir, &["add", "-A"]).unwrap();
        git(dir, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "-m", message]).unwrap();
    }

    fn judge(dir: &Path, run: &Run) -> Shown {
        let head = git(dir, &["rev-parse", "HEAD"]).unwrap();
        shown(run, |code| tasks::same_code(dir, "main", code, &head), is_clean(dir).unwrap())
    }

    // The payload shapes of https://code.claude.com/docs/en/hooks, PostToolUse input and PostToolUseFailure input.
    fn passed(command: &str) -> Value {
        json!({
            "session_id": "abc123", "transcript_path": "/t.jsonl", "cwd": "/src", "permission_mode": "default", "hook_event_name": "PostToolUse",
            "tool_name": "Bash", "tool_input": { "command": command, "description": "Run test suite" },
            "tool_response": { "stdout": "running 2 tests\ntest result: ok. 2 passed; 0 failed; 0 ignored", "stderr": "", "interrupted": false, "isImage": false },
            "tool_use_id": "toolu_01ABC123", "duration_ms": 4187,
        })
    }

    fn failed(command: &str) -> Value {
        json!({
            "session_id": "abc123", "transcript_path": "/t.jsonl", "cwd": "/src", "permission_mode": "default", "hook_event_name": "PostToolUseFailure",
            "tool_name": "Bash", "tool_input": { "command": command, "description": "Run test suite" },
            "tool_use_id": "toolu_01ABC123", "error": "Exit code 1\nError: Cannot find module 'express'", "is_interrupt": false, "duration_ms": 4187,
        })
    }

    fn codex(command: &str, output: &str) -> Value {
        let payload = json!({
            "session_id": "019b-codex", "transcript_path": "/r.jsonl", "cwd": "/src", "model": "gpt-5.5", "permission_mode": "default", "hook_event_name": "PostToolUse", "turn_id": "t1",
            "tool_name": "Bash", "tool_use_id": "call_1", "tool_input": { "command": command }, "tool_response": output,
        });
        serde_json::from_str(&from_codex(&payload.to_string())).unwrap()
    }

    #[test]
    fn a_codex_tasks_test_runs_are_recorded_and_judged_by_their_output_since_codex_sends_no_exit() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&["bundle exec rspec"]);
        let green = "Finished in 2.1 seconds\n12 examples, 0 failures\n";
        let recorded = |command: &str, output: &str, at| { let run = record_in(&state, "billing@app", &dir, &list, &codex(command, output), at); assert_eq!(run.len(), 1, "{command}"); run.into_iter().next().unwrap() };
        let plain = recorded("bundle exec rspec", green, 1);
        assert_eq!((plain.result, plain.exit), (Outcome::Passed, None), "a green result line passes with no exit to read");
        assert_eq!(recorded("env -u DEVBOX bundle exec rspec", green, 2).runner, "bundle exec rspec", "an env prefix still counts as the command");
        assert_eq!(recorded("bundle exec rspec", "12 examples, 2 failures\n", 3).result, Outcome::Failed, "Codex runs PostToolUse after a red command too, so a red result line fails");
        let echoed = recorded("cargo test > /tmp/t.log 2>&1; echo exit $?", "exit 101\n", 4);
        assert_eq!((echoed.result, echoed.exit), (Outcome::Failed, Some(101)), "its own echo of $? gives the exit");
        assert_eq!(recorded("cargo test > /tmp/t.log 2>&1; echo exit $?", "exit 0\n", 5).result, Outcome::Passed);
        let silent = recorded("cargo test > /tmp/t.log 2>&1", "", 6);
        assert_eq!((silent.result, silent.why.as_str()), (Outcome::Unknown, NO_EXIT), "nothing to judge by is never taken for a zero exit");
        assert!(unknown_context(&silent).contains("echo exit $?"), "the task hears how to make the run count");
        let headed = recorded("cargo test", "Wall time: 1.2 seconds\nProcess exited with code 1\nOutput:\nerror[E0425]: cannot find value", 7);
        assert_eq!((headed.result, headed.exit), (Outcome::Failed, Some(1)), "Codex's own exit line, where its output carries one, decides");
        assert!(record_in(&state, "billing@app", &dir, &list, &codex("cargo test", "x"), 8).iter().all(|run| run.result != Outcome::Passed), "no result line and no exit is never a pass");
        let mut running = codex("cargo test", "");
        running["tool_response"] = Value::Null;
        assert!(record_in(&state, "billing@app", &dir, &list, &running, 9).is_empty(), "a command Codex reports while it still runs is none yet");
        let mut claude = codex("cargo test", "");
        claude.as_object_mut().unwrap().remove(CODEX_MARK);
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &claude, 10)[0].result, Outcome::Passed, "Claude Code's PostToolUse still means a zero exit");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_the_line_checks_another_commit_out_after_is_unknown_and_never_filed_on_the_commit_it_ends_on() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&[]);
        fs::write(dir.join("a"), "two\n").unwrap();
        commit_all(&dir, "second");
        let first = git(&dir, &["rev-parse", "HEAD~1"]).unwrap();
        let back = record_in(&state, "billing@app", &dir, &list, &passed(&format!("git checkout --detach {first} && cargo test; git checkout billing")), 1).remove(0);
        assert_eq!((back.result, back.why.as_str()), (Outcome::Unknown, MOVED), "the run tested {first}, not the HEAD the line ends on");
        assert!(unknown_context(&back).contains("run the tests in the next"), "the task hears how to test an earlier commit");
        let nested = record_in(&state, "billing@app", &dir, &list, &passed("(git -C . stash && cargo test && git stash pop)"), 2).remove(0);
        assert_eq!(nested.result, Outcome::Unknown, "a move inside a subshell counts too");
        let mut background = passed(&format!("git checkout --detach {first} && cargo test; git checkout billing"));
        background["tool_response"] = json!({ "stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "b1" });
        let waiting = record_in(&state, "billing@app", &dir, &list, &background, 3).remove(0);
        assert_eq!((waiting.why.as_str(), waiting.background.as_str()), (MOVED, ""), "a moved run moved to the background is no run to settle later as a pass");
        let kept = record_in(&state, "billing@app", &dir, &list, &passed("git stash list; cargo test && git stash show"), 3).remove(0);
        assert_eq!(kept.result, Outcome::Passed, "listing the stash moves nothing");
        git(&dir, &["checkout", "--quiet", "--detach", &first]).unwrap();
        let detached = record_in(&state, "billing@app", &dir, &list, &passed(&format!("git checkout --detach {first} && cargo test")), 4).remove(0);
        assert_eq!((detached.result, detached.sha.as_str()), (Outcome::Passed, first.as_str()), "a run on a detached HEAD is filed on the commit it ran on");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_hook_records_a_test_run_from_the_payload_and_skips_other_commands() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&[]);
        let run = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 100).remove(0);
        let head = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(run, Run { command: "cargo test".to_string(), runner: "cargo test".to_string(), result: Outcome::Passed, why: String::new(), exit: Some(0), duration_ms: Some(4187), summary: "2 passed".to_string(), sha: head.clone(), dirty: false, code: head, at: 100, background: String::new(), transcript: String::new(), says: Some(Exit::Speaks), worktree: dir.to_string_lossy().into_owned(), read_to: 0, sandboxed: false, in_line: 1, line: 1, lint: false });
        assert_eq!(runs_in(&state, "billing@app"), [run]);
        let broke = record_in(&state, "billing@app", &dir, &list, &failed("npm test"), 200).remove(0);
        assert!(broke.result == Outcome::Failed && broke.exit == Some(1) && broke.runner == "npm test");
        assert!(record_in(&state, "billing@app", &dir, &list, &passed("ls -la"), 300).is_empty());
        let mut interrupted = failed("cargo test");
        interrupted["is_interrupt"] = json!(true);
        assert!(record_in(&state, "billing@app", &dir, &list, &interrupted, 300).is_empty());
        let mut piped = passed("cargo test 2>&1 | tail -3");
        piped["tool_response"]["stdout"] = json!("test result: FAILED. 1 passed; 1 failed; 0 ignored");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &piped, 400).remove(0).result, Outcome::Failed, "a pipe hides the exit code, so the result line decides");
        let latest = runs_in(&state, "billing@app").pop().unwrap();
        for at in 0..30 {
            save(&state, "billing@app", &Run { at: 1000 + at, ..latest.clone() }).unwrap();
        }
        let kept = runs_in(&state, "billing@app");
        assert_eq!(kept.len(), KEPT);
        assert_eq!(kept.last().unwrap().at, 1029);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_exit_counts_only_as_far_as_it_is_the_test_commands_own() {
        let list = listed(&["xcodebuild test"]);
        for (command, exit) in [
            ("cargo test", Exit::Speaks), ("cd x && cargo test", Exit::Speaks), ("cd x; T=$(mktemp -d); TMPDIR=$T cargo test 2>&1", Exit::Speaks),
            ("cargo test 2>&1 | tail -6", Exit::Silent(PIPED)), ("xcodebuild test -scheme App 2>&1 | grep -E 'passed|failed' | tail -6", Exit::Silent(PIPED)),
            ("set -o pipefail; cargo test | tail -6", Exit::ZeroOnly), ("set -euo pipefail\ncargo test 2>&1 | tail -6", Exit::ZeroOnly),
            ("cargo build && cargo test", Exit::ZeroOnly), ("cargo test && cargo clippy", Exit::ZeroOnly), ("set -e; cargo test; rm -rf t", Exit::ZeroOnly),
            ("cargo test; rm -rf $T", Exit::Silent(OTHER)), ("cargo test || true", Exit::Silent(OTHER)), ("false || cargo test", Exit::Silent(OTHER)), ("cargo test &", Exit::Silent(OTHER)),
            ("bash -c 'cargo test | tail -3'", Exit::Silent(PIPED)), ("(cd app; cargo test) && echo ok", Exit::ZeroOnly), ("cat list | cargo test", Exit::Speaks),
        ] {
            assert_eq!(find(command, &list).map(|found| found.exit), Some(exit), "{command}");
        }
    }

    #[test]
    fn a_test_command_piped_into_another_is_judged_by_its_result_line_and_else_unknown() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&["xcodebuild test"]);
        let command = "xcodebuild test -scheme App -destination 'platform=iOS Simulator,name=iPhone 16' 2>&1 | grep -E 'Executed|TEST|error' | tail -6";
        let mut piped = passed(command);
        piped["tool_response"]["stdout"] = json!("Test Case '-[AppUITests testCheckout]' failed (4.2 seconds).\n\t Executed 12 tests, with 1 failure (0 unexpected) in 31.2 (31.3) seconds\n** TEST FAILED **");
        let run = record_in(&state, "billing@app", &dir, &list, &piped, 1).remove(0);
        assert_eq!((run.result, run.summary.as_str()), (Outcome::Failed, "Executed 12 tests, with 1 failure (0 unexpected)"), "tail's exit 0 is no pass");
        piped["tool_response"]["stdout"] = json!("Build succeeded");
        let run = record_in(&state, "billing@app", &dir, &list, &piped, 2).remove(0);
        assert_eq!((run.result, run.why.as_str()), (Outcome::Unknown, PIPED), "no result line, so the pipe's exit says nothing");
        let mut rest = passed("cargo test; rm -rf $T");
        rest["tool_response"]["stdout"] = json!("");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &rest, 3).remove(0).result, Outcome::Unknown, "the exit is rm's");
        let mut pipefail = passed("set -o pipefail; cargo test 2>&1 | grep -c ok");
        pipefail["tool_response"]["stdout"] = json!("2");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &pipefail, 4).remove(0).result, Outcome::Passed, "with pipefail a zero is the test's too");
        let mut broke = failed("cd app && cargo test 2>&1");
        broke["error"] = json!("Exit code 101");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &broke, 5).remove(0).result, Outcome::Failed, "nothing after it, so its exit is its own");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &failed("cargo build && cargo test"), 6).remove(0).result, Outcome::Unknown, "the build may have failed before the tests ran");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_echo_of_the_exit_right_after_the_test_command_is_its_own_exit() {
        let list = listed(&[]);
        let echo = |command: &str| find(command, &list).and_then(|found| found.echo);
        for (command, label, exit) in [
            ("cargo test > $TMPDIR/t.log 2>&1; echo exit $?; grep -E 'test result|panicked' $TMPDIR/t.log | head -30", "exit ", Exit::Speaks),
            ("cargo test --quiet a_release; echo \"red exit $?\"; git checkout -- src", "red exit ", Exit::Speaks),
            ("timeout 900 cargo test --quiet > $TMPDIR/r.log 2>&1; echo $?; tail -5 $TMPDIR/r.log", "", Exit::Speaks),
            ("cargo test\necho \"exit=$?\"", "exit=", Exit::Speaks), ("cargo test; echo -e \"exit $?\"", "exit ", Exit::Speaks),
            ("cargo build && cargo test; echo exit $?", "exit ", Exit::ZeroOnly),
            ("bash -c 'cargo test; echo done $?'", "done ", Exit::Speaks),
        ] {
            assert_eq!(echo(command), Some(Echo { label: label.to_string(), exit }), "{command}");
        }
        for command in ["cargo test; echo 'exit $?'", "cargo test; echo $? > code", "cargo test && echo $?", "cargo test | tail -3; echo $?", "cargo test; ls; echo $?", "false || cargo test; echo $?", "cargo test; echo -n exit $?; ls", "cargo test; echo -ne \"exit $?\"; ls"] {
            assert!(echo(command).is_none_or(|echo| echo.exit == Exit::Silent(OTHER)), "{command}");
        }
    }

    #[test]
    fn a_test_run_followed_by_an_echo_of_its_exit_is_judged_by_that_code() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&[]);
        let record = |command: &str, stdout: &str, at: u64| {
            let mut payload = passed(command);
            payload["tool_response"]["stdout"] = json!(stdout);
            record_in(&state, "billing@app", &dir, &list, &payload, at)
        };
        let run = record("cargo test --lib setup > $TMPDIR/t.log 2>&1; echo exit $?; grep -E 'FAILED|panicked' $TMPDIR/t.log | head -30", "exit 0", 1).remove(0);
        assert_eq!((run.result, run.exit), (Outcome::Passed, Some(0)), "the echo prints the test's own exit, the line's is head's");
        let run = record("cargo test --lib setup > $TMPDIR/t.log 2>&1; echo exit $?; grep -E 'FAILED|panicked' $TMPDIR/t.log", "exit 101\nthread 'setup::x' panicked at src/setup.rs:9", 2).remove(0);
        assert_eq!((run.result, run.exit), (Outcome::Failed, Some(101)));
        let run = record("cargo test --quiet a_release; echo \"red exit $?\"; git status --short", "error[E0425]: cannot find value\nred exit 101\n M src/pool.rs", 3).remove(0);
        assert_eq!(run.result, Outcome::Failed, "a compile error is the test command's own red");
        let both = record("cargo test --bin kebbie report:: > $TMPDIR/a.log 2>&1; echo unit $?; cargo test --test cli > $TMPDIR/b.log 2>&1; echo cli $?; grep -c ok $TMPDIR/a.log", "unit 0\ncli 101\n12", 4);
        assert_eq!(both.iter().map(|run| (run.result, run.exit)).collect::<Vec<_>>(), [(Outcome::Passed, Some(0)), (Outcome::Failed, Some(101))], "each run reads its own echo");
        let one_queued = record("cargo test a > a.log 2>&1; echo a $?; cargo test b; echo b $?", &format!("a 0\n{}\nb 75", crate::builds::queued_line(2, &crate::builds::Blocked::Full("alpha@app building".to_string()))), 14);
        assert_eq!(one_queued.iter().map(|run| (run.result, run.why.as_str())).collect::<Vec<_>>(), [(Outcome::Passed, ""), (Outcome::Unknown, QUEUED)], "the queue line is the queued run's alone");
        let twice = record("cargo test a; echo $?; cargo test b; echo $?", "test result: ok. 1 passed; 0 failed\n0\ntest result: ok. 2 passed; 0 failed\n0", 5);
        assert!(twice.iter().all(|run| run.result == Outcome::Passed), "echoes of one label are matched in order");
        let run = record("cargo test --locked --test release_notes > $TMPDIR/rn.log 2>&1; echo exit $?; grep -n FAILED $TMPDIR/rn.log | head -20", "exit 75", 9).remove(0);
        assert_eq!((run.result, run.why.as_str()), (Outcome::Unknown, QUEUED), "the queue's exit 75 with its line in the log is no red test");
        let run = record("cargo build && cargo test; echo exit $?", "exit 101", 6).remove(0);
        assert_eq!(run.result, Outcome::Unknown, "after && a non-zero may be the build's");
        let run = record("git status --short | wc -l; cargo test > t.log 2>&1; echo $?; tail -3 t.log", "0\n101\nerror: test failed", 10).remove(0);
        assert_eq!(run.result, Outcome::Unknown, "two bare codes for one echo say nothing");
        let role = "cargo test > $TMPDIR/t.log 2>&1; echo exit $?; grep -E \"test result|FAILED|panicked\" $TMPDIR/t.log";
        let run = record(role, "exit 0\ntest result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out", 11).remove(0);
        assert_eq!((run.result, run.summary.as_str()), (Outcome::Passed, "12 passed"), "the role's own example passes on a filtered run");
        let mut grep_found_nothing = failed(role);
        grep_found_nothing["error"] = json!("Exit code 1\nexit 0");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &grep_found_nothing, 12).remove(0).result, Outcome::Passed, "grep's exit 1 is not the test's");
        let run = record("cargo test; echo -n exit $?; echo 5", "exit 05", 13).remove(0);
        assert_eq!(run.result, Outcome::Unknown, "without its newline the next output runs into the code");
        let run = record("cargo test; echo exit $?", "nothing printed", 7).remove(0);
        assert_eq!((run.result, run.why.as_str()), (Outcome::Unknown, OTHER), "without its echo in the output the line's exit is echo's");
        let run = record("cargo test; echo exit $?", "test result: ok. 0 passed; 0 failed; 3 filtered out\nexit 0", 8).remove(0);
        assert_eq!((run.result, run.why.as_str()), (Outcome::Unknown, RAN_NONE), "a zero for no test at all proves nothing");
        let output = dir.join("bg.out");
        fs::write(&output, "exit 1\n").unwrap();
        let background = Run { command: "cargo test > t.log 2>&1; echo exit $?; tail -3 t.log".to_string(), background: "b1".to_string(), says: Some(Exit::Silent(OTHER)), ..run };
        let settled = settled(&background, &End { ended: true, exit: Some(0), output: Some(output) }, &list);
        assert_eq!((settled.result, settled.exit), (Outcome::Failed, Some(1)), "a background run settles by its echo too");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_test_run_the_build_queue_held_back_is_unknown_and_never_failed() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&[]);
        let line = crate::builds::queued_line(7, &crate::builds::Blocked::Full("alpha@app building".to_string()));
        let mut queued = failed("cargo test --locked --test cli");
        queued["error"] = json!(format!("Exit code 75\n{line}"));
        let run = record_in(&state, "billing@app", &dir, &list, &queued, 1).remove(0);
        assert_eq!((run.result, run.why.as_str(), run.exit), (Outcome::Unknown, QUEUED, Some(75)), "exit 75 from the queue is no red test");
        assert!(unknown_context(&run).ends_with("Run it again once kebbie tells you a build slot is free."), "the task is told to wait for its turn, not to drop a pipe");
        assert!(runs_in(&state, "billing@app").is_empty(), "a run the queue held back is never recorded as a run");
        let mut to_a_file = failed("cargo test --locked > $TMPDIR/t.log 2>&1");
        to_a_file["error"] = json!("Exit code 75");
        let run = record_in(&state, "billing@app", &dir, &list, &to_a_file, 1).remove(0);
        assert_eq!((run.result, run.why.as_str()), (Outcome::Unknown, QUEUED), "the queue's exit with its line in a log kebbie cannot read is still no red test");
        assert!(runs_in(&state, "billing@app").is_empty());
        save(&state, "billing@app", &Run { why: QUEUED.to_string(), ..run.clone() }).unwrap();
        assert!(runs_in(&state, "billing@app").is_empty(), "a queued run an older kebbie saved reads as none");
        let full = crate::builds::disk_refusal(Some(crate::disk::Space { free: 1, total: 100 }), Some(crate::disk::Limit::Percent(5))).unwrap();
        let mut no_room = failed("cargo test --locked");
        no_room["error"] = json!(format!("Exit code 75\n{full}"));
        let refused = record_in(&state, "billing@app", &dir, &list, &no_room, 1).remove(0);
        assert_eq!(refused.why, LOW_DISK, "a build the disk refused never ran either");
        let told = unknown_context(&refused);
        assert!(told.contains("free space") && !told.contains("build slot is free"), "a task the disk held back is not told to wait for a turn that never comes: {told}");
        let mut piped = passed("cargo test 2>&1 | tail -3");
        piped["tool_response"]["stdout"] = json!(full);
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &piped, 1).remove(0).why, LOW_DISK, "its line says so behind a pipe too");
        assert!(runs_in(&state, "billing@app").is_empty());
        let mut grepped = passed("cargo test 2>&1 | grep -E 'test result|no build slot'");
        grepped["tool_response"]["stdout"] = json!(line);
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &grepped, 2).remove(0).why, QUEUED);
        grepped["tool_response"]["stdout"] = json!("error: kebbie: a build slot is free, but it goes first to the tasks ahead of this one (alpha@app); it is 2nd in line, and kebbie tells it when its turn comes.");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &grepped, 2).remove(0).why, QUEUED, "a run behind tasks ahead in line never ran either");
        let mut red = passed("cargo test 2>&1 | grep -E 'test result|no build slot'");
        red["tool_response"]["stdout"] = json!(format!("{line}\ntest result: FAILED. 1 passed; 1 failed"));
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &red, 4).remove(0).result, Outcome::Failed, "a result line that counts failures outranks a queue line");
        let mut two = passed("cargo test a 2>&1 | tail -3; cargo test b 2>&1 | tail -3");
        two["tool_response"]["stdout"] = json!(format!("test result: ok. 3 passed; 0 failed\n{line}"));
        assert!(record_in(&state, "billing@app", &dir, &list, &two, 5).iter().all(|run| run.why != QUEUED), "a queue line kebbie cannot tie to one run of the line marks none of them");
        let mut later = passed("cargo test 2>&1 | tail -3; cargo clippy");
        later["tool_response"]["stdout"] = json!(format!("test result: ok. 3 passed; 0 failed\n{line}"));
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &later, 6).remove(0).result, Outcome::Passed, "a green result line outranks the queue line of a later build");
        let mut ran = passed("cargo test");
        ran["tool_response"]["stdout"] = json!("kebbie: no build slot is free for this task and no keeper runs to hand out turns; building without waiting.\ntest result: ok. 3 passed; 0 failed");
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &ran, 3).remove(0).result, Outcome::Passed, "a build that went on without the queue ran");
        let output = dir.join("bg.out");
        fs::write(&output, format!("{line}\n")).unwrap();
        let background = Run { background: "b1".to_string(), says: Some(Exit::Speaks), ..run };
        let end = End { ended: true, exit: Some(75), output: Some(output) };
        assert_eq!(settled(&background, &end, &list).why, QUEUED, "a background run the queue held back settles as unknown too");
        let ran_first = dir.join("bg2.out");
        fs::write(&ran_first, format!("test result: ok. 3 passed; 0 failed\n{line}\n")).unwrap();
        assert_eq!(settled(&Run { command: "cargo test 2>&1 | tail -3; cargo clippy".to_string(), says: Some(Exit::Silent(OTHER)), ..background.clone() }, &End { ended: true, exit: Some(75), output: Some(ran_first) }, &list).result, Outcome::Passed, "in the background too a result line that counts tests outranks a queue line");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_record_kebbie_cannot_read_is_refused_never_shown_as_no_run() {
        use std::os::unix::fs::PermissionsExt;
        let state = crate::sh::test_dir("evidence-unread");
        assert!(record_readable(&state, "billing@app", false).is_ok(), "no record yet is no run");
        assert!(record_readable(&state, "billing@app", true).unwrap_err().contains("sandbox"), "a sandbox hides the record, so its absence says nothing");
        save(&state, "billing@app", &Run { command: "cargo test".to_string(), result: Outcome::Passed, ..Run::default() }).unwrap();
        assert!(record_readable(&state, "billing@app", false).is_ok());
        fs::set_permissions(file(&state, "billing@app"), fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(file(&state, "billing@app")).is_err() {
            assert!(record_readable(&state, "billing@app", false).unwrap_err().contains("cannot read the test runs"), "a refused read is no empty record");
        }
        fs::set_permissions(file(&state, "billing@app"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn lint_runs_keep_their_own_twenty_however_many_test_runs_follow() {
        let state = crate::sh::test_dir("evidence-kept");
        save(&state, "billing@app", &Run { command: "cargo clippy".to_string(), result: Outcome::Passed, lint: true, ..Run::default() }).unwrap();
        for at in 0..(KEPT as u64 + 5) {
            save(&state, "billing@app", &Run { command: "cargo test".to_string(), at, ..Run::default() }).unwrap();
        }
        assert_eq!(lint_runs_in(&state, "billing@app").len(), 1, "test runs on unchanged code never push out the green lint a gate needs");
        assert_eq!(runs_in(&state, "billing@app").len(), KEPT);
        assert_eq!(runs_in(&state, "billing@app")[0].at, 5, "the oldest test runs go");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn each_command_of_a_lint_joined_by_and_is_a_lint_run() {
        assert_eq!(lint_parts("cargo fmt --check && cargo clippy -- -D warnings"), ["cargo fmt --check", "cargo clippy -- -D warnings"]);
        assert_eq!(lint_parts("cargo clippy -- -D warnings"), ["cargo clippy -- -D warnings"]);
        assert_eq!(lint_parts("ruff check; mypy ."), ["ruff check; mypy ."], "only && joins lints kebbie can tell apart");
        let dir = repo();
        let state = dir.join("state");
        let lint = "cargo fmt --check && cargo clippy -- -D warnings";
        let mut settings = crate::config::settings(&crate::config::Worktree::default(), &crate::config::Machine::default());
        settings.tests_lint_command.value = Some(lint.to_string());
        let runs = record_with_lint(&state, "billing@app", &dir, &listed_for(&settings), Some(lint), &passed(lint), 1);
        assert_eq!(runs.iter().map(|run| (run.runner.as_str(), run.lint)).collect::<Vec<_>>(), [("cargo fmt --check", true), ("cargo clippy -- -D warnings", true)]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_red_lint_in_a_background_line_with_green_tests_is_never_saved_green() {
        let dir = repo();
        let state = dir.join("state");
        let lint = "cargo clippy --locked --all-targets -- -D warnings";
        let list = listed(&[lint]);
        let transcript = dir.join("session.jsonl");
        fs::write(&transcript, "").unwrap();
        let mut both = passed(&format!("{lint}; cargo test"));
        both["tool_input"]["run_in_background"] = json!(true);
        both["tool_response"] = json!({ "stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "bl1" });
        both["transcript_path"] = json!(transcript.to_str().unwrap());
        assert_eq!(record_with_lint(&state, "billing@app", &dir, &list, Some(lint), &both, 1).len(), 2);
        let output = dir.join("bl1.output");
        fs::write(&output, "error: unused variable: `x`
error: could not compile `kebbie` due to 1 previous error
test result: ok. 3 passed; 0 failed; 0 ignored
").unwrap();
        fs::write(&transcript, notification("bl1", &output, "completed", "Background command completed (exit code 0)")).unwrap();
        settle(&state, "billing@app", &list, 10);
        let lints = lint_runs_in(&state, "billing@app");
        assert_eq!(lints.len(), 1);
        assert_ne!(lints[0].result, Outcome::Passed, "the tests' result line is not the lint's, and the line's exit is cargo test's");
        let mut red = both.clone();
        red["tool_input"]["command"] = json!(format!("cargo test; {lint}"));
        red["tool_response"]["backgroundTaskId"] = json!("bl2");
        record_with_lint(&state, "billing@app", &dir, &list, Some(lint), &red, 2);
        let output = dir.join("bl2.output");
        fs::write(&output, "test result: FAILED. 2 passed; 1 failed; 0 ignored\n").unwrap();
        fs::write(&transcript, notification("bl2", &output, "completed", "Background command completed (exit code 0)")).unwrap();
        settle(&state, "billing@app", &list, 10);
        assert_eq!(runs_in(&state, "billing@app").last().unwrap().result, Outcome::Failed, "the test run of the line still reads its own result lines");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn runs_saved_by_hooks_at_the_same_moment_are_all_kept() {
        let state = crate::sh::test_dir("evidence-parallel");
        let threads: Vec<_> = (0..4u64).map(|thread| {
            let state = state.clone();
            std::thread::spawn(move || for at in 0..5 { save(&state, "billing@app", &Run { command: "cargo test".to_string(), at: thread * 10 + at, ..Run::default() }).unwrap() })
        }).collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(runs_in(&state, "billing@app").len(), 20, "no save reads the file while another writes it");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_background_run_reads_only_what_the_transcript_gained_and_is_given_up_after_a_day() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&[]);
        let transcript = dir.join("session.jsonl");
        let old = format!("{}\n", json!({ "type": "user", "content": "x".repeat(4096) }));
        fs::write(&transcript, &old).unwrap();
        let mut background = passed("cargo test");
        background["tool_response"] = json!({ "stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "bx9" });
        background["transcript_path"] = json!(transcript.to_str().unwrap());
        record_in(&state, "billing@app", &dir, &list, &background, 100).remove(0);
        assert!(settle(&state, "billing@app", &list, 200).is_empty());
        assert_eq!(runs_in(&state, "billing@app")[0].read_to, old.len() as u64, "the next look starts where this one ended");
        let output = dir.join("bx9.output");
        fs::write(&output, "test result: ok. 3 passed; 0 failed\n").unwrap();
        let end = notification("bx9", &output, "completed", "Background command \"cargo test\" completed (exit code 0)");
        let mut grown = fs::OpenOptions::new().append(true).open(&transcript).unwrap();
        std::io::Write::write_all(&mut grown, &end.as_bytes()[..end.len() / 2]).unwrap();
        assert!(settle(&state, "billing@app", &list, 300).is_empty(), "half a line is left for the next look");
        assert_eq!(runs_in(&state, "billing@app")[0].read_to, old.len() as u64);
        std::io::Write::write_all(&mut grown, &end.as_bytes()[end.len() / 2..]).unwrap();
        assert_eq!(settle(&state, "billing@app", &list, 400)[0].result, Outcome::Passed);
        background["tool_response"]["backgroundTaskId"] = json!("bx10");
        record_in(&state, "billing@app", &dir, &list, &background, 1000).remove(0);
        assert!(settle(&state, "billing@app", &list, 1000 + BACKGROUND_GIVE_UP - 1).is_empty());
        let given_up = settle(&state, "billing@app", &list, 1000 + BACKGROUND_GIVE_UP);
        assert_eq!((given_up[0].result, given_up[0].why.as_str(), given_up[0].background.as_str()), (Outcome::Unknown, NEVER_ENDED, ""), "a notice that never lands stops costing a read");
        assert!(settle(&state, "billing@app", &list, 1000 + BACKGROUND_GIVE_UP + 1).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_settled_pass_goes_back_to_the_reviewer_for_its_own_task_and_never_for_the_worktree_the_shell_is_in() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let (other_dir, other_origin, other_slot, _) = crate::tasks::test_support::task_in_another_repo("api");
        let address = peers::address("billing", &name_of(&dir));
        let run = |worktree: &Path, result: Outcome| Run { result, worktree: worktree.to_string_lossy().into_owned(), ..Run::default() };
        assert_eq!(passed_in(&address, &[run(&other_slot.path, Outcome::Passed)]), None, "a pass of this task never sends the task the shell has cd'd into");
        assert_eq!(passed_in(&address, &[run(&slot.path, Outcome::Failed)]), None);
        assert_eq!(passed_in(&address, &[run(&other_slot.path, Outcome::Passed), run(&slot.path, Outcome::Passed)]), Some(slot.path.clone()));
        assert_eq!(passed_in(&address, &[Run { result: Outcome::Passed, ..Run::default() }]), None, "a run recorded before runs named their worktree");
        let source = include_str!("evidence.rs");
        let hook = &source[source.find("\npub fn hook(").unwrap()..];
        assert!(!hook[..hook.find("\n}\n").unwrap()].contains("show-toplevel"), "the hook's cwd never picks the task to send back");
        crate::tasks::test_support::cleanup(dir, origin, &slot);
        crate::tasks::test_support::cleanup(other_dir, other_origin, &other_slot);
    }

    fn notification(id: &str, output: &Path, status: &str, summary: &str) -> String {
        let content = format!("<task-notification>\n<task-id>{id}</task-id>\n<tool-use-id>toolu_01</tool-use-id>\n<output-file>{}</output-file>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>", output.display());
        format!("{}\n", json!({ "type": "queue-operation", "operation": "enqueue", "timestamp": "2026-11-06T10:00:00.000Z", "content": content }))
    }

    #[test]
    fn a_test_run_moved_to_the_background_is_unknown_until_its_end_settles_it() {
        let dir = repo();
        let state = dir.join("state");
        let list = listed(&["xcodebuild test"]);
        let transcript = dir.join("session.jsonl");
        fs::write(&transcript, "").unwrap();
        let mut timed_out = passed("xcodebuild test -scheme App");
        timed_out["tool_response"] = json!({ "stdout": "", "stderr": "", "interrupted": false, "isImage": false, "backgroundTaskId": "bx1", "timedOutAfterMs": 600000 });
        timed_out["transcript_path"] = json!(transcript.to_str().unwrap());
        let run = record_in(&state, "billing@app", &dir, &list, &timed_out, 1).remove(0);
        assert_eq!((run.result, run.why.as_str(), run.exit, run.background.as_str()), (Outcome::Unknown, IN_BACKGROUND, None, "bx1"), "moved to the background at its timeout, it has not ended");
        assert!(unknown_context(&run).contains("run it in the foreground, or say in your report how it ended"));
        let lint = unknown_context(&Run { lint: true, ..run.clone() });
        assert!(lint.contains("does not stand in for it: run it again in the foreground, as a command of its own, with no pipe after it.") && !lint.contains("or say in your report") && !lint.contains("nothing after it"), "a lint run is owed a green result, never an account of one, and an echo of its exit after it is fine: {lint}");
        assert!(settle(&state, "billing@app", &list, 10).is_empty(), "no notice of its end yet");
        let output = dir.join("bx1.output");
        fs::write(&output, "Test Case '-[AppUITests testCheckout]' failed\n\t Executed 40 tests, with 1 failure (0 unexpected) in 700.1 (700.2) seconds\n** TEST FAILED **\n").unwrap();
        fs::write(&transcript, notification("bx1", &output, "completed", "Background command \"xcodebuild test -scheme App\" completed (exit code 65)")).unwrap();
        let settled = settle(&state, "billing@app", &list, 10);
        assert_eq!(settled.len(), 1);
        assert_eq!((settled[0].result, settled[0].exit, settled[0].summary.as_str()), (Outcome::Failed, Some(65), "Executed 40 tests, with 1 failure (0 unexpected)"));
        assert_eq!(runs_in(&state, "billing@app").last().unwrap().result, Outcome::Failed, "the record holds the real result");
        assert!(settle(&state, "billing@app", &list, 10).is_empty(), "settled once");

        let mut explicit = passed("cargo test");
        explicit["tool_input"]["run_in_background"] = json!(true);
        explicit["tool_response"] = json!({ "stdout": "", "stderr": "", "interrupted": false, "backgroundTaskId": "bx2" });
        explicit["transcript_path"] = json!(transcript.to_str().unwrap());
        assert_eq!(record_in(&state, "billing@app", &dir, &list, &explicit, 2).remove(0).result, Outcome::Unknown, "started in the background on purpose, it is recorded too");
        let output = dir.join("bx2.output");
        fs::write(&output, "test result: ok. 3 passed; 0 failed; 0 ignored\n").unwrap();
        fs::write(&transcript, notification("bx2", &output, "completed", "Background command \"cargo test\" completed (exit code 0)")).unwrap();
        assert_eq!(settle(&state, "billing@app", &list, 10)[0].result, Outcome::Passed);

        let long = format!("cargo test {} 2>&1 | tail -3", "--features x ".repeat(30));
        let mut piped = explicit.clone();
        piped["tool_input"]["command"] = json!(long);
        piped["tool_response"]["backgroundTaskId"] = json!("bx4");
        let recorded = record_in(&state, "billing@app", &dir, &list, &piped, 3).remove(0);
        assert!(recorded.command.ends_with('…') && !recorded.command.contains("tail"), "the stored command is cut short");
        let output = dir.join("bx4.output");
        fs::write(&output, "Compiling kebbie\n").unwrap();
        fs::write(&transcript, notification("bx4", &output, "completed", "Background command completed (exit code 0)")).unwrap();
        assert_eq!((settle(&state, "billing@app", &list, 10)[0].result), Outcome::Unknown, "judged on the whole line as it ran, so tail's exit 0 is no pass");

        let mut stopped = explicit.clone();
        stopped["tool_response"]["backgroundTaskId"] = json!("bx3");
        record_in(&state, "billing@app", &dir, &list, &stopped, 3).remove(0);
        fs::write(&transcript, notification("bx3", &dir.join("none"), "killed", "Background command \"cargo test\" was stopped")).unwrap();
        assert_eq!(settle(&state, "billing@app", &list, 10)[0].why, "stopped before it ended", "a stopped run proves nothing");
        let mut unseen = passed("cargo test");
        unseen["tool_input"]["run_in_background"] = json!(true);
        let run = record_in(&state, "billing@app", &dir, &list, &unseen, 4).remove(0);
        assert!(run.result == Outcome::Unknown && run.background.is_empty() && unknown_context(&run).contains("cannot see how it ends"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_on_uncommitted_changes_is_recorded_and_the_task_hears_it_does_not_count_for_head() {
        let dir = repo();
        let state = std::env::temp_dir().join(format!("kebbie-evidence-unsaved-{}", std::process::id()));
        let list = listed(&[]);
        let head = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        let clean = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 1).remove(0);
        assert_eq!(ran_context(&clean), None, "a run on HEAD's own tree needs no word");
        fs::write(dir.join("a"), "two\n").unwrap();
        let dirty = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 2).remove(0);
        assert!(dirty.dirty && dirty.code != head);
        assert!(ran_context(&dirty).is_some_and(|said| said.contains(&format!("does not count for HEAD {}", &head[..7]))), "{:?}", ran_context(&dirty));
        let red = record_in(&state, "billing@app", &dir, &list, &failed("cargo test"), 3).remove(0);
        assert!(ran_context(&red).is_some_and(|said| said.contains("(failed) on uncommitted changes")));
        fs::create_dir(dir.join("nested")).unwrap();
        git(&dir.join("nested"), &["init", "--quiet"]).unwrap();
        assert!(snapshot(&dir).is_err(), "git add -A cannot add a repository without a commit, so the tree cannot be saved");
        let unsaved = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 4);
        assert_eq!(unsaved.len(), 1, "a run whose tree kebbie could not save is still recorded");
        assert!(unsaved[0].dirty && unsaved[0].sha == head && unsaved[0].code.is_empty() && (unsaved[0].result, unsaved[0].why.as_str()) == (Outcome::Unknown, UNSAVED));
        assert_eq!(runs_in(&state, "billing@app").last().map(|run| run.at), Some(4), "and kept, so evidence shows it");
        assert!(ran_context(&unsaved[0]).is_some_and(|said| said.contains("could not save the uncommitted changes")));
        fs::remove_dir_all(dir.join("nested")).unwrap();
        commit_all(&dir, "second");
        assert_eq!(judge(&dir, &unsaved[0]).mark, Mark::Unknown, "a clean HEAD never takes the unsaved run as its own");
        let unkept = record_in(&dir.join("a"), "billing@app", &dir, &list, &passed("cargo test"), 5).remove(0);
        assert_eq!((unkept.result, unkept.why.as_str()), (Outcome::Unknown, UNKEPT), "a run kebbie could not write is no pass");
        assert!(ran_context(&unkept).is_some_and(|said| said.starts_with("kebbie could not record `cargo test`")));
        let source = include_str!("evidence.rs");
        let hook = &source[source.find("\npub fn hook(").unwrap()..];
        assert!(hook[..hook.find("\n}\n").unwrap()].contains("said.extend(ran_context(&run))"), "the hook tells the task about every run it records");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_saved_tree_holds_a_same_size_change_git_can_tell_only_by_reading_the_file() {
        let dir = repo();
        git(&dir, &["config", "core.checkStat", "minimal"]).unwrap();
        let index = PathBuf::from(git(&dir, &["rev-parse", "--path-format=absolute", "--git-path", "index"]).unwrap());
        let when = fs::metadata(dir.join("a")).unwrap().modified().unwrap();
        fs::write(dir.join("a"), "two\n").unwrap();
        fs::File::options().write(true).open(dir.join("a")).unwrap().set_modified(when).unwrap();
        fs::File::options().write(true).open(&index).unwrap().set_modified(when).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let (_, dirty, code) = snapshot(&dir).unwrap();
        assert!(dirty, "git reads the racy entry and sees the change");
        assert_eq!(git(&dir, &["show", &format!("{code}:a")]).unwrap(), "two", "the saved tree is the code that ran, not the index's stale stat");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_is_current_until_the_code_changes_and_a_run_before_the_commit_counts_for_it() {
        let dir = repo();
        let state = std::env::temp_dir().join(format!("kebbie-evidence-state-{}", std::process::id()));
        crate::sandbox::mark(&state, &dir, true).unwrap();
        let list = listed(&[]);
        fs::write(dir.join("a"), "two\n").unwrap();
        let before = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 1).remove(0);
        assert!(before.dirty);
        assert_eq!(judge(&dir, &before).mark, Mark::Stale, "the change is not committed yet");
        commit_all(&dir, "second");
        assert_eq!(judge(&dir, &before).line(), format!("✓ cargo test · 2 passed · at {}", &before.sha[..7]), "the commit holds the code the tests ran on");
        fs::write(dir.join("a"), "three\n").unwrap();
        assert_eq!(judge(&dir, &before).mark, Mark::Stale, "a dirty tree is not the code that ran");
        commit_all(&dir, "third");
        let stale = judge(&dir, &before);
        assert_eq!(stale.line(), format!("○ cargo test · 2 passed · at {}, code changed since", &before.sha[..7]));
        let clean = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 2).remove(0);
        assert!(!clean.dirty && clean.code == clean.sha);
        assert_eq!(judge(&dir, &clean).mark, Mark::Covered);
        let broke = record_in(&state, "billing@app", &dir, &list, &failed("cargo test"), 3).remove(0);
        assert_eq!(judge(&dir, &broke).line(), format!("✗ cargo test failed · at {}", &broke.sha[..7]));
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_run_recorded_without_a_sandbox_says_so_wherever_it_shows() {
        let dir = repo();
        let state = crate::sh::test_dir("evidence-unverified");
        let list = listed(&[]);
        let open = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 1).remove(0);
        assert!(!open.sandboxed);
        assert_eq!(judge(&dir, &open).line(), format!("✓ cargo test · 2 passed · at {} · unverified: recorded without a sandbox", &open.sha[..7]), "a task outside the sandbox could have written this record itself");
        assert!(brief(std::slice::from_ref(&open), |_| true, |run| judge(&dir, run), Hook::Works, &[]).contains("unverified: recorded without a sandbox"));
        crate::sandbox::mark(&state, &dir, true).unwrap();
        let boxed = record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 2).remove(0);
        assert!(boxed.sandboxed && !judge(&dir, &boxed).line().contains("unverified"));
        let older = json!({ "command": "cargo test", "runner": "cargo test", "result": "passed", "sha": "a", "code": "a" });
        assert!(Run::from_json(&older).unwrap().sandboxed, "a run recorded before the flag is not labelled");
        assert!(!Run::from_json(&open.to_json()).unwrap().sandboxed);
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_reviewers_brief_says_a_run_on_the_reviewed_tree_covers_it_whatever_commit_it_ran_on() {
        let dir = repo();
        let state = crate::sh::test_dir("evidence-reviewed-tree");
        fs::write(dir.join("a"), "two\n").unwrap();
        commit_all(&dir, "the change");
        let run = record_in(&state, "billing@app", &dir, &listed(&[]), &passed("cargo test"), 1).remove(0);
        git(&dir, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "the change, reworded"]).unwrap();
        let reworded = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        assert_ne!(reworded, run.sha);
        let text = brief_for(&state, "billing@app", &dir, &reworded, &[], None);
        assert!(text.contains("✓ cargo test · 2 passed · covers the reviewed code") && !text.contains(&run.sha[..7]), "a reworded commit holds the same code, so the run covers it: {text}");
        fs::write(dir.join("a"), "three\n").unwrap();
        commit_all(&dir, "more");
        let head = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        let text = brief_for(&state, "billing@app", &dir, &head, &[reviewed(&reworded, "the change", false), reviewed(&head, "more", true)], None);
        assert!(text.contains("No test run kebbie recorded ran on the code under review"), "the last commit's code is not covered: {text}");
        assert!(text.contains(&format!("○ cargo test · 2 passed · covers commit {} under review, not the last", &reworded[..7])), "the run still covers the commit it ran on: {text}");
        assert!(text.contains(&format!("- {} more · ends a part: no run on its code", &head[..7])), "{text}");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_reviewers_brief_asks_for_no_run_in_a_repo_that_can_run_no_test() {
        let dir = repo();
        let state = crate::sh::test_dir("evidence-no-tests");
        fs::write(dir.join("SKILL.md"), "# a skill\n").unwrap();
        commit_all(&dir, "the skill");
        let first = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        fs::write(dir.join("SKILL.md"), "# a skill, reworded\n").unwrap();
        commit_all(&dir, "the wording");
        let head = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        let commits = [reviewed(&first, "the skill", true), reviewed(&head, "the wording", true)];
        assert_eq!(brief_for(&state, "skills@docs", &dir, &head, &commits, None), NO_TESTS, "no command, no runner's file, no run: nothing to ask for, not even per commit");
        fs::create_dir_all(dir.join("tool")).unwrap();
        fs::write(dir.join("tool/package.json"), "{}\n").unwrap();
        commit_all(&dir, "a package");
        let head = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        let text = brief_for(&state, "skills@docs", &dir, &head, &[], None);
        assert!(text.contains("no recorded run") && !text.contains("can run no test"), "a runner's file anywhere in the tree can run tests: {text}");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_push_rebase_keeps_the_runs_at_each_part_end_and_asks_a_new_one_only_of_the_branchs_last() {
        use crate::tasks::test_support::{cleanup, commit, task_with_a_commit, upstream_commit};
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = crate::sh::test_dir("evidence-push-rebase");
        let address = "billing@app";
        let fourth = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        let fifth = commit(&slot.path, "e", "fifth");
        let sixth = commit(&slot.path, "f", "sixth");
        for (at, sha) in [(1, &fourth), (2, &fifth), (3, &sixth)] {
            save(&state, address, &Run { command: "cargo test".to_string(), runner: "cargo test".to_string(), result: Outcome::Passed, sha: sha.clone(), code: sha.clone(), at, sandboxed: true, ..Run::default() }).unwrap();
        }
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        let shas = git(&slot.path, &["log", "--reverse", "--format=%H", &format!("{upstream}..HEAD")]).unwrap();
        let rebased: Vec<&str> = shas.lines().collect();
        let commits = [reviewed(rebased[0], "fourth", true), reviewed(rebased[1], "fifth", true), reviewed(rebased[2], "sixth", true)];
        let tracking = crate::repo::tracking(&upstream);
        let text = brief_for(&state, address, &slot.path, rebased[2], &commits, Some(&tracking));
        assert!(text.contains(&format!("- {} fourth · ends a part: ✓ `cargo test`", &rebased[0][..7])) && text.contains(&format!("- {} fifth · ends a part: ✓ `cargo test`", &rebased[1][..7])), "a clean rebase keeps each part end's green run: {text}");
        assert!(text.contains(&format!("- {} sixth · ends a part: no run on its code", &rebased[2][..7])), "the branch's last holds what the rebase put together, so it runs again: {text}");
        let branch = |path: &Path| git(path, &["log", "--reverse", "--format=%H", &format!("{upstream}..HEAD")]).unwrap().lines().map(str::to_string).collect::<Vec<_>>();
        git(&dir, &["merge", "--quiet", "--ff-only", rebased[0]]).unwrap();
        upstream_commit(&dir, "later", "y", "another task's push");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        let rest = branch(&slot.path);
        let commits = [reviewed(&rest[0], "fifth", true), reviewed(&rest[1], "sixth", true)];
        let text = brief_for(&state, address, &slot.path, &rest[1], &commits, Some(&tracking));
        assert!(text.contains(&format!("- {} fifth · ends a part: ✓ `cargo test`", &rest[0][..7])), "the rest, rebased after its first part went out, keeps its part end's run: {text}");
        assert!(text.contains(&format!("- {} sixth · ends a part: no run on its code", &rest[1][..7])), "{text}");
        git(&slot.path, &["reset", "--quiet", "--hard", &rest[0]]).unwrap();
        std::fs::write(slot.path.join("e"), "fifth, changed").unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-am", "fifth"]).unwrap();
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "cherry-pick", &rest[1]]).unwrap();
        upstream_commit(&dir, "again", "z", "a third push");
        git(&slot.path, &["rebase", "--quiet", &upstream]).unwrap();
        let changed = branch(&slot.path);
        let commits = [reviewed(&changed[0], "fifth", true), reviewed(&changed[1], "sixth", true)];
        let text = brief_for(&state, address, &slot.path, &changed[1], &commits, Some(&tracking));
        assert!(text.contains(&format!("- {} fifth · ends a part: no run on its code", &changed[0][..7])), "a part end whose own change differs from the run's runs again: {text}");
        assert!(!brief_for(&state, address, &slot.path, &rest[1], &[reviewed(&rest[0], "fifth", true), reviewed(&rest[1], "sixth", true)], None).contains("fifth · ends a part: ✓"), "without the default branch nothing is carried");
        let _ = fs::remove_dir_all(state);
        cleanup(dir, origin, &slot);
    }

    fn reviewed(sha: &str, subject: &str, ends_part: bool) -> Reviewed {
        Reviewed { sha: sha.to_string(), subject: subject.to_string(), ends_part, group: None }
    }

    #[test]
    fn kebbies_own_run_of_each_commit_covers_that_commit_in_the_reviewers_brief() {
        let dir = repo();
        let state = crate::sh::test_dir("evidence-kebbies-run");
        fs::write(dir.join("a"), "two\n").unwrap();
        commit_all(&dir, "the model");
        let first = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        fs::write(dir.join("a"), "three\n").unwrap();
        commit_all(&dir, "the view");
        let second = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        crate::state::write(&state.join("commit-tests").join("billing@app.json"), json!({ first.clone(): { "state": "passed", "at": 1, "noted": 1 }, second.clone(): { "state": "failed", "at": 2, "noted": 2 } }).to_string()).unwrap();
        let text = brief_for(&state, "billing@app", &dir, &second, &[reviewed(&first, "the model", true), reviewed(&second, "the view", true)], None);
        assert!(text.contains(&format!("- {} the model · ends a part: ✓ kebbie's own run of each commit\n", &first[..7])), "a commit kebbie's own run passed needs no run of the task's: {text}");
        assert!(text.contains(&format!("- {} the view · ends a part: ✗ kebbie's own run of each commit, none passed", &second[..7])), "{text}");
        crate::state::write(&state.join("commit-tests").join("billing@app.json"), json!({ second.clone(): { "state": "running", "at": 3, "noted": 3 } }).to_string()).unwrap();
        let running = brief_for(&state, "billing@app", &dir, &second, &[reviewed(&first, "the model", true), reviewed(&second, "the view", true)], None);
        assert!(running.contains(&format!("- {} the view · ends a part: ? kebbie's own run of each commit, still running, none passed", &second[..7])), "{running}");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_run_at_each_commit_covers_its_own_commit_in_the_reviewers_brief_whichever_ran_last() {
        let dir = repo();
        let state = crate::sh::test_dir("evidence-per-commit");
        let list = listed(&[]);
        fs::write(dir.join("a"), "two\n").unwrap();
        commit_all(&dir, "the model");
        let first = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        fs::write(dir.join("a"), "three\n").unwrap();
        commit_all(&dir, "the view");
        let second = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 1);
        git(&dir, &["reset", "--quiet", "--keep", &first]).unwrap();
        record_in(&state, "billing@app", &dir, &list, &passed("cargo test"), 2);
        git(&dir, &["reset", "--quiet", "--keep", &second]).unwrap();
        let commits = [reviewed(&first, "the model", true), reviewed(&second, "the view", true)];
        let text = brief_for(&state, "billing@app", &dir, &second, &commits, None);
        assert!(text.contains("- `cargo test` ✓ cargo test · 2 passed · covers the reviewed code"), "the last commit's section holds its own run only: {text}");
        assert!(!text.contains("No test run kebbie recorded ran on the code under review") && !text.contains("code changed since"), "the last commit's own run covers it although a run on the first came later: {text}");
        assert!(text.contains(&format!("- {} the model · ends a part: ✓ `cargo test`", &first[..7])), "the first commit's run counts for it: {text}");
        assert!(text.contains(&format!("- {} the view · ends a part: ✓ `cargo test`", &second[..7])), "{text}");
        let inside = brief_for(&state, "billing@app", &dir, &second, &[reviewed(&first, "the model", false), reviewed(&second, "the view", true)], None);
        assert!(inside.contains(&format!("- {} the model: ✓", &first[..7])), "a commit inside a part is not marked as ending one: {inside}");
        let bound = |sha: &str, subject: &str, ends_part: bool| Reviewed { group: Some("g1".to_string()), ..reviewed(sha, subject, ends_part) };
        let grouped = brief_for(&state, "billing@app", &dir, &second, &[bound(&first, "the model", false), bound(&second, "the view", true)], None);
        assert!(grouped.contains(&format!("- {} the model · order group g1: ✓", &first[..7])) && grouped.contains(&format!("- {} the view · order group g1 · ends a part: ✓", &second[..7])) && grouped.contains("a push never stops inside a group"), "the brief names each commit's order group: {grouped}");
        git(&dir, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--allow-empty", "-m", "the same tree"]).unwrap();
        let same = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        git(&dir, &["reset", "--quiet", "--keep", &first]).unwrap();
        record_in(&state, "billing@app", &dir, &list, &failed("cargo test"), 3);
        git(&dir, &["reset", "--quiet", "--keep", &same]).unwrap();
        fs::write(dir.join("a"), "four\n").unwrap();
        commit_all(&dir, "the broken one");
        let broken = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        record_in(&state, "billing@app", &dir, &list, &failed("cargo test"), 4);
        let text = brief_for(&state, "billing@app", &dir, &broken, &[reviewed(&first, "the model", true), reviewed(&second, "the view", false), reviewed(&same, "the same tree", true), reviewed(&broken, "the broken one", true)], None);
        assert!(text.contains(&format!("- {} the view: ✓ `cargo test`", &second[..7])) && text.contains(&format!("- {} the same tree · ends a part: ✓ `cargo test`", &same[..7])), "a run counts for every commit with its tree: {text}");
        assert!(text.contains(&format!("- {} the model · ends a part: ✗ `cargo test`\n", &first[..7])), "the newest result on a commit shows, and an older pass still counts: {text}");
        assert!(text.contains(&format!("- {} the broken one · ends a part: ✗ `cargo test`, none passed", &broken[..7])), "{text}");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_reviewer_reads_every_run_on_the_reviewed_code_one_line_per_command_and_older_ones_only_without_them() {
        let run = |at: u64, command: &str, ok: bool, code: &str| Run { command: command.to_string(), runner: "cargo test".to_string(), result: if ok { Outcome::Passed } else { Outcome::Failed }, why: String::new(), exit: Some(0), duration_ms: None, summary: "3 passed".to_string(), sha: format!("{at}abcdef0123"), dirty: at == 9, code: code.to_string(), at, background: String::new(), transcript: String::new(), says: None, worktree: String::new(), read_to: 0, sandboxed: true, in_line: 1, line: 1, lint: false };
        let mut runs = vec![run(1, "cargo test", false, "old")];
        for at in 2..9 {
            runs.push(run(at, "cargo test --lib evidence", at != 4, "reviewed"));
        }
        runs.push(run(9, "cargo test", true, "reviewed"));
        let judge = |run: &Run| shown(run, |code| code == "reviewed", true);
        let text = brief(&runs, |run| run.code == "reviewed", judge, Hook::Works, &[]);
        assert!(text.contains("weigh them in the Tests step"), "{text}");
        assert!(text.contains("- `cargo test --lib evidence` · 7 runs (6 passed, 1 failed), the newest: ✓ cargo test · 3 passed · at 8abcdef"), "every run on the reviewed code counts, not the newest five: {text}");
        assert!(text.contains("- `cargo test` ✓ cargo test · 3 passed · at 9abcdef · with uncommitted changes"), "{text}");
        assert!(text.find("`cargo test` ✓").unwrap() < text.find("`cargo test --lib evidence`").unwrap(), "newest command first: {text}");
        assert!(!text.contains("1abcdef"), "an older run is left out while runs on the reviewed code exist: {text}");
        assert_eq!(text.lines().count(), 3, "one line per command keeps it short: {text}");
        let older = brief(&runs, |_| false, |run| shown(run, |_| false, true), Hook::Works, &[]);
        assert!(older.starts_with("No test run kebbie recorded ran on the code under review") && older.lines().count() == 1 + OLDER_SHOWN, "{older}");
        assert!(brief(&[], |_| true, judge, Hook::Works, &[]).contains("recorded no test run"));
        let line = "bin/rspec spec/a_spec.rb; npm test";
        let both = [Run { runner: "bin/rspec".to_string(), result: Outcome::Failed, in_line: 2, ..run(10, line, false, "reviewed") }, Run { runner: "npm test".to_string(), in_line: 2, ..run(10, line, true, "reviewed") }];
        let text = brief(&both, |_| true, judge, Hook::Works, &[]);
        assert!(text.contains("✗ bin/rspec failed") && text.contains("✓ npm test"), "each test command of one line has its own line: {text}");
    }

    #[test]
    fn a_run_without_a_result_reads_as_unknown_and_counts_as_no_run_for_the_reviewer() {
        let run = Run { command: "cargo test | tail -3".to_string(), runner: "cargo test".to_string(), result: Outcome::Unknown, why: "piped".to_string(), exit: Some(0), duration_ms: None, summary: String::new(), sha: "abcdef0123".to_string(), dirty: false, code: "reviewed".to_string(), at: 1, background: String::new(), transcript: String::new(), says: Some(Exit::Silent(PIPED)), worktree: String::new(), read_to: 0, sandboxed: true, in_line: 1, line: 1, lint: false };
        let judge = |run: &Run| shown(run, |code| code == "reviewed", true);
        assert_eq!(judge(&run).line(), "? cargo test result unknown, piped · at abcdef0", "not a pass even on the code as it is");
        assert_eq!(Run::from_json(&run.to_json()), Some(run.clone()));
        assert_eq!(run.to_json()["ok"], false, "an older kebbie reading the file sees no pass");
        let older = json!({ "command": "cargo test", "runner": "cargo test", "ok": true, "sha": "a", "code": "a" });
        assert_eq!(Run::from_json(&older).map(|run| run.result), Some(Outcome::Passed), "a run recorded before results could be unknown");
        let text = brief(std::slice::from_ref(&run), |_| true, judge, Hook::Works, &[]);
        assert!(text.contains("- `cargo test | tail -3` ? cargo test result unknown, piped") && text.contains("treat them as no recorded run"), "{text}");
        let passed = Run { result: Outcome::Passed, why: String::new(), at: 2, command: "cargo test".to_string(), ..run.clone() };
        let both = brief(&[run.clone(), passed, run.clone()], |_| true, judge, Hook::Works, &[]);
        assert!(both.contains("2 runs (0 passed, 0 failed, 2 unknown)") && !both.contains("treat them as no recorded run"), "{both}");
    }

    #[test]
    fn the_reviewer_tells_a_broken_test_run_hook_from_no_test_run() {
        let judge = |run: &Run| shown(run, |_| true, true);
        let none = brief(&[], |_| true, judge, Hook::Works, &[]);
        let never = brief(&[], |_| true, judge, Hook::NeverRan, &[]);
        let broken = brief(&[], |_| true, judge, Hook::Broken, &[]);
        assert!(none.contains("recorded no test run") && !none.contains("broken"));
        assert!(never.contains("never ran in this task") && never.contains("does not prove that no test ran"), "{never}");
        assert!(broken.contains("hook that records test runs is broken") && broken.contains("not a missing test run"), "{broken}");
        assert!(brief(&[], |_| true, judge, Hook::Works, &["script/test".to_string()]).contains("It also ran `script/test`, which looks like a test run but is not in task.test_commands"));
        let state = crate::sh::test_dir("evidence-hook-health");
        assert_eq!(hook_in(&state, "billing@app", &Seen::default()), Hook::NeverRan);
        assert_eq!(hook_in(&state, "billing@app", &Seen { at: Some(1), ran: None, check_since: None, skip_next: false, unrecorded: Vec::new() }), Hook::Works);
        fs::create_dir_all(state.join("roles")).unwrap();
        fs::write(state.join("roles/billing@app.settings.json"), crate::agent::claude::settings("/home/u/.local/share/kebbie/gone/target/release/kebbie", "billing@app", None, None)).unwrap();
        assert_eq!(hook_in(&state, "billing@app", &Seen { at: Some(1), ran: None, check_since: None, skip_next: false, unrecorded: Vec::new() }), Hook::Broken, "settings whose hooks run a kebbie binary that is gone");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_command_that_looks_like_a_test_run_is_told_apart_conservatively() {
        for (command, prefix) in [
            ("script/test", "script/test"), ("./script/test --fast spec/models", "./script/test"), ("bin/test unit", "bin/test"), ("cd /src/wt1.app && CI=1 bin/spec", "bin/spec"),
            ("make test", "make test"), ("just test-all", ""), ("npm run test:unit", "npm run test:unit"), ("yarn spec", "yarn spec"), ("bundle exec rake spec", "bundle exec rake spec"),
            ("deno test -A", "deno test"), ("npx vitest run", "npx vitest"), ("vitest run", "vitest"), ("tox -e py312", "tox"), ("make test 2>&1 | tail", "make test"),
        ] {
            assert_eq!(unrecorded(command, &[]).unwrap_or_default(), prefix, "{command}");
        }
        for command in ["test -f Cargo.toml", "rg test src", "grep -r spec .", "git commit -m 'add test'", "ls tests", "cat spec/a_spec.rb", "echo make test", "make build", "vim test/x.rb", "npm install", "cargo build", "echo 'a; make test'"] {
            assert_eq!(unrecorded(command, &[]), None, "{command}");
        }
    }

    #[test]
    fn only_a_command_that_could_check_something_counts_as_run() {
        for command in ["curl -s https://api.example/key", "KEBBIE_STATE_DIR=/tmp/p/kebbie kebbie report --state ready \"x\"", "kebbie ci", "cd /src && cargo test", "echo hi | grep h", "gh run list"] {
            assert!(checks_something(command), "{command}");
        }
        for command in ["kebbie report --state ready --next nothing \"held; 401 | done\"", "'/opt/kebbie/kebbie' tell lead \"a && b\"", "cd /src/wt1.app && /bin/kebbie ask --verify \"x\"", "echo done; true", ""] {
            assert!(!checks_something(command), "{command}");
        }
        let state = crate::sh::test_dir("evidence-ran");
        note_seen(&state, "billing@app", "curl -s x", None, 3);
        note_seen(&state, "billing@app", "kebbie report --state ready \"held\"", None, 4);
        assert_eq!((seen_in(&state, "billing@app").at, seen_in(&state, "billing@app").ran), (Some(4), Some(3)), "a report is the hook running, not a check");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_hook_notes_that_it_ran_and_which_test_like_commands_the_list_leaves_out() {
        let state = crate::sh::test_dir("evidence-seen");
        assert_eq!(seen_in(&state, "billing@app"), Seen::default());
        note_seen(&state, "billing@app", "ls", None, 10);
        assert_eq!(seen_in(&state, "billing@app").at, Some(10));
        for (at, command) in [(11, "script/test"), (12, "bin/test"), (13, "./script/test"), (14, "make test"), (15, "tox")] {
            note_seen(&state, "billing@app", command, Some(command.to_string()), at);
        }
        let seen = seen_in(&state, "billing@app");
        assert_eq!((seen.at, seen.unrecorded.clone()), (Some(15), vec!["script/test".to_string(), "make test".to_string(), "tox".to_string()]), "./script/test and script/test are one entry");
        assert_eq!(unrecorded_note(&seen, &listed(&[])).as_deref(), Some("tox is not recorded as a test run: add it to task.test_commands"));
        assert_eq!(unrecorded_note(&seen, &listed(&["tox", "make test"])).as_deref(), Some("script/test is not recorded as a test run: add it to task.test_commands"), "once listed, the note moves on");
        assert_eq!(unrecorded_note(&seen, &listed(&["tox", "make test", "script/test"])), None);
        let dotted = Seen { at: Some(16), ran: None, check_since: None, skip_next: false, unrecorded: vec!["./script/test".to_string()] };
        assert_eq!(unrecorded_note(&dotted, &listed(&["script/test"])), None, "./script/test runs the listed script/test, so the row never asks to add it");
        let source = include_str!("evidence.rs");
        let hook = &source[source.find("\npub fn hook(").unwrap()..];
        assert!(hook.find("note_seen(").unwrap() < hook.find("recorded(address").unwrap(), "every Bash call counts as the hook running, test run or not");
        assert!(!DEFAULT_COMMANDS.contains(&"script/test") && !DEFAULT_COMMANDS.contains(&"bin/test"), "a repo's own runner stays its own config");
        fs::remove_dir_all(state).unwrap();
    }
}

use std::path::{Path, PathBuf};

use crate::agent::Agent;
use crate::hooks::{Answer, Payload};

const REASON: &str = "A task never pushes: kebbie refuses git push in a task's shell in every form but one, a plain git push whose every destination is a repository in the task's own temp folder, such as a probe's bare origin. The user pushes from the board, or the lead with kebbie push for a task the user gave push permission; report ready when the work is done.";
const COMPUTED_REMOVAL: &str = "kebbie refuses rm, rmdir and unlink on a path the shell computes ($VAR, $(…) or backticks): Claude Code would stop on a permission prompt only the user can answer. Leave a probe's folder in the task's temp folder, which kebbie clears when the task ends, or remove it by the literal path the probe printed.";
const PANE_COMMAND: &str = "A task has no herdr pane or agent commands: they type into the user's panes. Your worktree's dev server starts with kebbie server, in the server tab of your Space as the board's w does, and kebbie server --stop stops it; a message to another session goes through kebbie tell.";
pub const PANE_TYPING: [&str; 5] = ["pane send-keys", "pane send-text", "pane run", "agent send-keys", "agent prompt"];
const REMOVERS: [&str; 3] = ["rm", "rmdir", "unlink"];
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];
const WRAPPERS: [&str; 13] = ["env", "command", "exec", "nohup", "time", "nice", "sudo", "doas", "xargs", "timeout", "stdbuf", "caffeinate", "builtin"];
const PUSHING: [&str; 4] = ["push", "send-pack", "http-push", "receive-pack"];
// The options of git push that neither run a program nor name another destination.
const PLAIN_PUSH: [&str; 27] = [
    "-u", "--set-upstream", "-f", "--force", "--force-with-lease", "--force-if-includes", "--tags", "--follow-tags", "--all", "--branches", "--mirror", "-d", "--delete", "--prune",
    "-n", "--dry-run", "-q", "--quiet", "-v", "--verbose", "--porcelain", "--no-verify", "--verify", "--atomic", "--progress", "--no-progress", "--no-thin",
];
// Commands that change what a later git on the same line reads: its directory, its environment or its aliases.
const SHIFTING: [&str; 10] = ["cd", "pushd", "popd", "export", "unset", "set", "source", ".", "alias", "declare"];
// git's global options that take the next word as their value when written without `=`.
const GIT_VALUED: [&str; 8] = ["-c", "-C", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source"];

#[derive(Default)]
struct Parsed {
    words: Vec<String>,
    redirects: Vec<String>,
}

// The words of one shell command line, split into simple commands, each with the files its redirects name; a $(…) or `…` is a command line of its own, and the word it stands in keeps its $ or `.
fn commands(line: &str) -> Vec<Parsed> {
    let mut found: Vec<Parsed> = vec![Parsed::default()];
    let mut word: Option<String> = None;
    let mut redirect = false;
    let mut backtick = false;
    let mut chars = line.chars().peekable();
    let end_word = |found: &mut Vec<Parsed>, word: &mut Option<String>, redirect: &mut bool| {
        if let Some(done) = word.take() {
            let last = found.last_mut().unwrap();
            if std::mem::take(redirect) { last.redirects.push(done) } else { last.words.push(done) }
        }
    };
    while let Some(character) = chars.next() {
        match character {
            '\'' => {
                let text = word.get_or_insert_with(String::new);
                for quoted in chars.by_ref() {
                    if quoted == '\'' {
                        break;
                    }
                    text.push(quoted);
                }
            }
            '"' => {
                let text = word.get_or_insert_with(String::new);
                while let Some(quoted) = chars.next() {
                    match quoted {
                        '"' => break,
                        '\\' => text.extend(chars.next()),
                        '$' if chars.peek() == Some(&'(') => {
                            chars.next();
                            let inner = until_close(&mut chars, '(', ')');
                            let at = found.len() - 1;
                            found.splice(at..at, commands(&inner));
                            text.push_str(&format!("$({inner})"));
                        }
                        '`' => {
                            let inner: String = chars.by_ref().take_while(|next| *next != '`').collect();
                            let at = found.len() - 1;
                            found.splice(at..at, commands(&inner));
                            text.push_str(&format!("`{inner}`"));
                        }
                        other => text.push(other),
                    }
                }
            }
            '\\' => {
                if let Some(next) = chars.next().filter(|next| *next != '\n') {
                    word.get_or_insert_with(String::new).push(next);
                }
            }
            '<' | '>' => {
                end_word(&mut found, &mut word, &mut redirect);
                redirect = true;
            }
            '&' if redirect && word.is_none() || chars.peek() == Some(&'>') => {}
            '`' => {
                if !backtick {
                    word.get_or_insert_with(String::new).push('`');
                }
                backtick = !backtick;
                end_word(&mut found, &mut word, &mut redirect);
                redirect = false;
                found.push(Parsed::default());
            }
            ';' | '&' | '|' | '\n' | '(' | ')' | '{' | '}' => {
                end_word(&mut found, &mut word, &mut redirect);
                redirect = false;
                found.push(Parsed::default());
            }
            space if space.is_whitespace() => end_word(&mut found, &mut word, &mut redirect),
            other => word.get_or_insert_with(String::new).push(other),
        }
    }
    end_word(&mut found, &mut word, &mut redirect);
    found.retain(|command| !command.words.is_empty() || !command.redirects.is_empty());
    found
}

fn until_close(chars: &mut std::iter::Peekable<std::str::Chars>, open: char, close: char) -> String {
    let (mut depth, mut inner) = (1, String::new());
    for next in chars.by_ref() {
        if next == open {
            depth += 1;
        } else if next == close {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        inner.push(next);
    }
    inner
}

pub(crate) fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

pub(crate) fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit()))
}

// Past leading NAME=value words and wrappers such as env, command or nice, with their options.
fn program(words: &[String]) -> &[String] {
    let mut rest = words;
    loop {
        while rest.first().is_some_and(|word| assignment(word)) {
            rest = &rest[1..];
        }
        let Some(first) = rest.first() else { return rest };
        if !WRAPPERS.contains(&base(first)) {
            return rest;
        }
        rest = &rest[1..];
        while let Some(word) = rest.first().filter(|word| word.starts_with('-') || assignment(word) || word.chars().all(|c| c.is_ascii_digit() || c == '.')) {
            let valued = ["-u", "-n", "-I", "-s", "-k", "-S", "-g", "-C"].contains(&word.as_str());
            rest = &rest[if valued { 2.min(rest.len()) } else { 1 }..];
        }
    }
}

fn pushes_git(words: &[String]) -> bool {
    let mut rest = &words[1..];
    while let Some(word) = rest.first().filter(|word| word.starts_with('-')) {
        let value = if GIT_VALUED.contains(&word.as_str()) { rest.get(1).map(String::as_str) } else { word.split_once('=').map(|(_, value)| value) };
        if ["-c", "--config-env"].iter().any(|option| word == option || word.starts_with(&format!("{option}="))) && value.is_some_and(|value| value.to_ascii_lowercase().starts_with("alias.")) {
            return true;
        }
        rest = &rest[if GIT_VALUED.contains(&word.as_str()) { 2.min(rest.len()) } else { 1 }..];
    }
    match rest.first().map(String::as_str) {
        Some(command) if PUSHING.contains(&command) => true,
        Some("subtree") => rest.iter().any(|word| word == "push"),
        _ => false,
    }
}

// One simple command a line runs: the assignments and wrappers before its program, the program with its arguments, and the files its redirects name.
pub(crate) struct Simple {
    pub before: Vec<String>,
    pub words: Vec<String>,
    pub redirects: Vec<String>,
}

// Every simple command of a line, with the lines an eval or a shell's -c runs taken in as their own.
pub(crate) fn simple_commands(line: &str) -> Vec<Simple> {
    let mut found = Vec::new();
    for Parsed { words, redirects } in commands(line) {
        let rest = program(&words);
        let before = words[..words.len() - rest.len()].to_vec();
        match rest.first().map(|first| base(first)) {
            Some("eval") => found.extend(simple_commands(&rest[1..].join(" "))),
            Some(shell) if SHELLS.contains(&shell) => {
                let script = rest.iter().position(|word| word.starts_with('-') && !word.starts_with("--") && word.contains('c')).and_then(|at| rest.get(at + 1));
                found.extend(script.map(|script| simple_commands(script)).unwrap_or_default());
            }
            _ => {}
        }
        found.push(Simple { before, words: rest.to_vec(), redirects });
    }
    found
}

fn pushes_program(words: &[String]) -> bool {
    let Some(first) = words.first() else { return false };
    let name = base(first);
    name == "git" && pushes_git(words) || PUSHING.iter().any(|command| name == format!("git-{command}"))
}

// Whether a shell command line runs git push, in the forms a shell reaches it by (behind env, command or a shell's -c, after git's own options, through an alias set on the command line), to anywhere but a repository inside own, the task's temp folder; a push the guard cannot fully read counts as leaving it.
pub fn pushes_out(line: &str, cwd: Option<&Path>, own: Option<&Path>) -> bool {
    let commands = simple_commands(line);
    let pushing: Vec<&Simple> = commands.iter().filter(|command| pushes_program(&command.words)).collect();
    if pushing.is_empty() {
        return false;
    }
    let (Some(cwd), Some(own)) = (cwd, own.and_then(|own| own.canonicalize().ok())) else { return true };
    let shifts = commands.iter().any(|command| command.words.is_empty() || command.words.first().is_some_and(|first| SHIFTING.contains(&base(first))));
    shifts || !pushing.iter().all(|command| stays_in(command, cwd, &own))
}

// Whether one push is a plain git push, from a directory the line names literally, whose every destination resolves inside own.
fn stays_in(command: &Simple, cwd: &Path, own: &Path) -> bool {
    let words = &command.words;
    if !command.before.is_empty() || base(&words[0]) != "git" || words.iter().any(|word| word.contains(['$', '`'])) {
        return false;
    }
    let mut dir = cwd.to_path_buf();
    let mut rest = &words[1..];
    while rest.first().is_some_and(|word| word == "-C") {
        let Some(next) = rest.get(1) else { return false };
        dir = dir.join(next);
        rest = &rest[2..];
    }
    if rest.first().map(String::as_str) != Some("push") {
        return false;
    }
    let mut positional = Vec::new();
    let mut options_end = false;
    for word in &rest[1..] {
        if options_end || !word.starts_with('-') {
            positional.push(word.as_str());
        } else if word == "--" {
            options_end = true;
        } else if !PLAIN_PUSH.contains(&word.split_once('=').map_or(word.as_str(), |(option, _)| option)) {
            return false;
        }
    }
    let Some(repository) = positional.first().map(|word| word.to_string()).or_else(|| implicit_remote(&dir)) else { return false };
    let destinations = destinations(&dir, &repository);
    !destinations.is_empty() && destinations.iter().all(|url| local_path(url, &dir).is_some_and(|path| path.starts_with(own)))
}

// The remote a bare git push goes to, by the config git reads for it.
fn implicit_remote(dir: &Path) -> Option<String> {
    let branch = crate::repo::git(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).ok()?;
    let config = |key: String| crate::repo::git(dir, &["config", "--get", &key]).ok().filter(|value| !value.is_empty());
    config(format!("branch.{branch}.pushRemote")).or_else(|| config("remote.pushDefault".to_string())).or_else(|| config(format!("branch.{branch}.remote"))).or_else(|| Some("origin".to_string()))
}

// Every URL git push sends to for a repository argument: a remote's push URLs, or the argument itself rewritten as git rewrites it.
fn destinations(dir: &Path, repository: &str) -> Vec<String> {
    if let Ok(urls) = crate::repo::git(dir, &["remote", "get-url", "--push", "--all", repository]) {
        return urls.lines().map(str::to_string).filter(|url| !url.is_empty()).collect();
    }
    if crate::repo::git(dir, &["rev-parse", "--git-dir"]).is_err() {
        return Vec::new();
    }
    let rules = crate::repo::git(dir, &["config", "-z", "--get-regexp", r"^url\."]).unwrap_or_default();
    vec![rewritten(repository, &rules)]
}

// A URL after git's url.<base>.pushInsteadOf, else url.<base>.insteadOf: the longest matching prefix wins; rules is git config -z --get-regexp output.
fn rewritten(url: &str, rules: &str) -> String {
    let parsed: Vec<(&str, &str, &str)> = rules.split('\0').filter_map(|entry| {
        let (key, prefix) = entry.split_once('\n')?;
        let (base, kind) = key.strip_prefix("url.")?.rsplit_once('.')?;
        Some((base, kind, prefix))
    }).collect();
    let longest = |kind: &str| parsed.iter().filter(|(_, found, prefix)| found.eq_ignore_ascii_case(kind) && url.starts_with(prefix)).max_by_key(|(_, _, prefix)| prefix.len()).map(|(base, _, prefix)| format!("{base}{}", &url[prefix.len()..]));
    longest("pushinsteadof").or_else(|| longest("insteadof")).unwrap_or_else(|| url.to_string())
}

// The real path of a URL git reaches on this machine's file system, or None for one it reaches over a network.
fn local_path(url: &str, dir: &Path) -> Option<PathBuf> {
    let path = url.strip_prefix("file://").unwrap_or(url);
    if path.contains("://") || path.split('/').next().is_some_and(|first| first.contains(':')) {
        return None;
    }
    dir.join(path).canonicalize().ok()
}

// The task's temp folder, kebbie's per-task folder the shell's TMPDIR names, or None outside a task.
fn own_tmp() -> Option<PathBuf> {
    let tmp = PathBuf::from(std::env::var_os("TMPDIR")?).canonicalize().ok()?;
    (tmp.parent() == Some(crate::tasks::task_tmp_root().as_path())).then_some(tmp)
}

// Whether a shell command line removes a path the shell expands first, which Claude Code cannot check and so puts to the user.
pub fn removes_computed(line: &str) -> bool {
    simple_commands(line).iter().any(|command| command.words.first().is_some_and(|first| REMOVERS.contains(&base(first))) && command.words[1..].iter().any(|word| word.contains(['$', '`'])))
}

// Whether a shell command line has herdr type into a pane or an agent's box, which only the user and kebbie do.
pub fn types_into_pane(line: &str) -> bool {
    simple_commands(line).iter().any(|command| command.words.first().is_some_and(|first| base(first) == "herdr") && {
        let words: Vec<&str> = command.words[1..].iter().filter(|word| !word.starts_with('-')).map(String::as_str).collect();
        words.windows(2).take(2).any(|pair| PANE_TYPING.contains(&pair.join(" ").as_str()))
    })
}

// The PreToolUse hook on a Claude task's shell commands; cluster says what the task's kubectl and helm may reach.
pub fn hook(input: &str, cluster: crate::kube_guard::Cluster) -> String {
    answer(&Payload::parse(input), cluster, Agent::Claude).render()
}

pub(crate) fn answer(payload: &Payload, cluster: crate::kube_guard::Cluster, agent: Agent) -> Answer {
    let shell = payload.tool_name().is_none_or(|tool| tool == "Bash" || tool == "exec_command" || tool == "shell");
    let Some(command) = payload.command().filter(|_| shell) else { return Answer::Silent };
    Answer::deny_if(refusal(command, payload.cwd(), cluster, agent))
}

// The reason a task's shell hook refuses a command line on that agent, or None when it runs it.
pub fn refusal(command: &str, cwd: Option<&Path>, cluster: crate::kube_guard::Cluster, agent: Agent) -> Option<String> {
    if pushes_out(command, cwd, own_tmp().as_deref()) {
        Some(REASON.to_string())
    } else if agent == Agent::Claude && removes_computed(command) {
        Some(COMPUTED_REMOVAL.to_string())
    } else if types_into_pane(command) {
        Some(PANE_COMMAND.to_string())
    } else {
        crate::kube_guard::refusal(command, cluster, &crate::kube_guard::within(cwd))
    }
}

// What a task's shell hook refuses on that agent, in a line for whoever writes it commands to run.
pub fn refused_kinds(agent: Agent) -> String {
    let computed = if agent == Agent::Claude { ", rm, rmdir and unlink on a path the shell computes ($VAR, $(…) or backticks: name the literal path)" } else { "" };
    format!("git push but to a repository in the task's own temp folder, herdr's pane and agent typing commands{computed}, and kubectl and helm beyond the cluster its profile gives it")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn a_task_typing_into_a_pane_is_refused_and_sent_to_kebbie_server() {
        for line in ["herdr pane run p_1 'bin/dev'", "herdr pane send-keys p_1 enter", "herdr pane send-text p_1 hi", "herdr agent prompt lead hi", "herdr agent send-keys lead enter", "/usr/local/bin/herdr pane run p_1 x", "cd /x && herdr pane run p_1 x", "sh -c 'herdr pane run p_1 bin/dev'", "env PORT=3002 herdr pane run p_1 x", "herdr --socket /run/h.sock pane run p_1 x"] {
            let decision: Value = serde_json::from_str(&hook(&json!({ "tool_name": "Bash", "tool_input": { "command": line } }).to_string(), crate::kube_guard::Cluster::None)).unwrap();
            assert_eq!(decision["hookSpecificOutput"]["permissionDecision"], "deny", "{line:?}");
            assert!(decision["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains("dev server starts with kebbie server"), "{decision}");
        }
        for line in ["herdr pane read p_1", "herdr agent read p_1 --lines 20", "herdr pane list", "echo herdr pane run", "herdr pane read pane run"] {
            assert!(!types_into_pane(line), "{line:?} is let through");
        }
    }

    #[test]
    fn every_way_a_shell_reaches_git_push_is_refused() {
        for line in [
            "git push", "git push origin HEAD:main", "  git\tpush", "/usr/bin/git push", "git -c url.x.pushInsteadOf=y push origin", "git -C /src/app push", "git --git-dir=/src/app/.git push",
            "git --git-dir /src/app/.git --work-tree /src/app push", "git --no-pager -c a=b -C . push", "env git push", "env -i PATH=/usr/bin git push", "env -u GIT_CONFIG_COUNT git push",
            "GIT_CONFIG_COUNT=0 git push", "command git push", "exec git push", "nohup git push &", "nice -n 5 git push", "timeout 30 git push", "sudo -u ada git push",
            "sh -c 'git push'", "bash -lc \"git push origin main\"", "zsh -c 'cd x && git push'", "eval git push", "eval 'git push'", "git status && git push", "git log; git push",
            "git fetch || git push", "(git push)", "{ git push; }", "echo \"$(git push)\"", "echo `git push`", "x=$(git push)", "git commit -m x && git push --force",
            "git send-pack origin main", "git-push origin", "/usr/libexec/git-core/git-send-pack x", "git http-push x", "git -c alias.up=push up", "git -c alias.p='!git push' p",
            "git --config-env=alias.x=VAR x", "git subtree push --prefix=lib origin main", "xargs git push < remotes", "git pu\\sh", "g''it push", "git \"push\"",
            "cd /src/app\ngit push", "true | sh -c 'git push'",
        ] {
            assert!(pushes_out(line, None, None), "{line:?} gets through");
            let decision: Value = serde_json::from_str(&hook(&json!({ "tool_name": "Bash", "tool_input": { "command": line } }).to_string(), crate::kube_guard::Cluster::None)).unwrap();
            assert_eq!(decision["hookSpecificOutput"]["permissionDecision"], "deny", "{line:?}");
        }
    }

    #[test]
    fn the_roles_claim_only_what_the_task_settings_enforce() {
        let task = include_str!("../roles/task.md");
        let lead = include_str!("../skills/lead/PUSH.md");
        assert!(task.contains("Your shell has no GitHub token or git credential login, and kebbie refuses `git push` from it in every form but a plain push to a repository in your temp folder") && lead.contains("A task never pushes"));
        assert!(include_str!("../skills/playbook/PROBES.md").contains("its origin takes a plain `git push` from the probe"), "the probes page says how a probe fills its origin");
        assert!(task.contains("an ops task keeps the user's ssh agent for its ssh to other machines"));
        let settings: Value = serde_json::from_str(&crate::agent::claude::settings("/k", "billing@app", None, None)).unwrap();
        assert!(settings["hooks"]["PreToolUse"].as_array().unwrap().iter().any(|entry| entry["matcher"] == "Bash" && entry["hooks"][0]["command"] == "'/k' hook push-guard"), "the guard the roles name runs on every shell command");
        for (name, value) in crate::push_block::NO_LOGINS {
            assert_eq!(settings["env"][name], value, "{name}: the shell has no login");
        }
        let ops: Value = serde_json::from_str(&crate::agent::Agent::Claude.task_settings("/k", "billing@app", None, &crate::profiles::built_in(crate::profiles::OPS).unwrap(), false)).unwrap();
        assert!(ops["env"].get(crate::push_block::SSH_AGENT).is_none() && ops["env"]["GH_TOKEN"] == "" && ops["hooks"]["PreToolUse"][0]["hooks"][0]["command"] == "'/k' hook push-guard --own-cluster", "an unsandboxed ops task keeps the ssh agent, drops the token and meets the guard: {ops}");
    }

    fn git_in(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git").args(args).current_dir(dir).stderr(std::process::Stdio::null()).status().unwrap();
        assert!(status.success(), "git {args:?} in {}", dir.display());
    }

    #[test]
    fn a_push_reaches_only_a_repository_in_the_tasks_own_temp_folder() {
        let scratch = std::env::temp_dir().join(format!("kebbie-push-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let (own, outside) = (scratch.join("own"), scratch.join("outside.git"));
        std::fs::create_dir_all(&own).unwrap();
        git_in(&scratch, &["init", "-q", "--bare", "outside.git"]);
        git_in(&own, &["init", "-q", "--bare", "o.git"]);
        git_in(&own, &["clone", "-q", "o.git", "c"]);
        git_in(&own, &["clone", "-q", "o.git", "rewritten"]);
        let clone = own.join("c");
        git_in(&clone, &["remote", "add", "out", outside.to_str().unwrap()]);
        git_in(&own.join("rewritten"), &["config", &format!("url.{}.pushInsteadOf", outside.display()), own.join("o.git").to_str().unwrap()]);
        std::os::unix::fs::symlink(&outside, own.join("link.git")).unwrap();
        let o = own.join("o.git");
        for line in [
            "git push origin main".to_string(), "git push -u origin HEAD:main".to_string(), "git push".to_string(), "git push --force-with-lease=main origin main".to_string(),
            format!("git -C {} push origin main", clone.display()), "git push ../o.git main".to_string(), format!("git push file://{} main", o.display()),
            "git status && git push origin main".to_string(), "git commit -m x; git push origin --tags".to_string(), "git push -- origin main".to_string(),
        ] {
            assert!(!pushes_out(&line, Some(&clone), Some(&own)), "{line:?} to the probe's own origin is refused");
        }
        assert!(!pushes_out(&format!("git -C {} push origin main", clone.display()), Some(Path::new("/")), Some(&own)), "-C names the clone from anywhere");
        for line in [
            "git push out main", "git push ../link.git main", "git push origin main; git push out main", "git push git@github.com:a/b.git main", "git push https://github.com/a/b main",
            "git push origin main && git -C ../rewritten push", "cd /src/app && git push origin main", "pushd /src/app; git push origin", "export GIT_DIR=/src/app/.git; git push origin",
            "GIT_DIR=/src/app/.git git push origin", "env git push origin", "git -c remote.origin.pushurl=/src/app push origin", "git push --receive-pack=evil origin main", "git push --exec=evil origin",
            "git push --repo=out", "git push $REMOTE main", "git push \"$(cat r)\" main", "git send-pack ../o.git main", "git-push origin", "git -c alias.up=push up origin", "git push nosuch main",
        ] {
            assert!(pushes_out(line, Some(&clone), Some(&own)), "{line:?} gets through");
        }
        assert!(pushes_out("git push", Some(&own.join("rewritten")), Some(&own)), "a pushInsteadOf that sends origin outside is followed");
        assert!(pushes_out("git push origin main", Some(&clone), None) && pushes_out("git push origin main", None, Some(&own)), "outside a task, or with no directory, every push is refused");
        assert!(pushes_out("git push origin main", Some(&clone), Some(&own.join("c").join("sub"))), "a temp folder that does not exist holds nothing");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_probe_folder_is_removed_only_by_a_path_claude_code_can_read() {
        for line in [
            "rm -rf \"$(cat $TMPDIR/probe)\"", "rm -rf $(cat /tmp/x/probe)", "rm -rf `cat probe`", "rm -rf \"`cat probe`\"", "rm -rf \"$P/work\"", "rm -rf ${PROBE}", "rm -rf $TMPDIR/probe",
            "/bin/rm -r \"$dir\"", "rmdir \"$(cat probe)\"", "unlink $FILE", "cd /tmp && rm -rf \"$(cat probe)\"", "sh -c 'rm -rf \"$P\"'", "env rm -rf $P", "true; rm -rf -- \"$(cat probe)\"",
        ] {
            assert!(removes_computed(line), "{line:?} gets through");
            let decision: Value = serde_json::from_str(&hook(&json!({ "tool_name": "Bash", "tool_input": { "command": line } }).to_string(), crate::kube_guard::Cluster::None)).unwrap();
            assert_eq!(decision["hookSpecificOutput"]["permissionDecisionReason"], COMPUTED_REMOVAL, "{line:?}");
        }
        for line in ["rm -rf /tmp/kebbie-1001/wt1.app-a1b2c3/tmp.x7", "rm -f target/out.log", "rm -rf -- probe", "echo $(rm -rf probe)", "grep -r '$(cat' src", "cargo test > $TMPDIR/t.log", "git rm --cached \"$F\"", "cat $(ls) | rm -rf probe"] {
            assert!(!removes_computed(line), "{line:?} is refused");
        }
        assert!(include_str!("../skills/playbook/PROBES.md").contains("kebbie refuses an `rm` on a path the shell computes"), "the probes page names the refusal");
    }

    #[test]
    fn a_codex_task_removes_a_computed_path_its_claude_rule_does_not_reach() {
        let line = "rm \"$(git rev-parse --path-format=absolute --git-path CHERRY_PICK_HEAD)\"";
        let payload = |tool: &str, command: &str| Payload::parse(&json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": { "command": command } }).to_string());
        assert_eq!(answer(&payload("exec_command", line), crate::kube_guard::Cluster::None, Agent::Codex), Answer::Silent, "Codex has no permission prompt for it to stop on");
        assert_eq!(answer(&payload("Bash", line), crate::kube_guard::Cluster::None, Agent::Claude), Answer::Deny(COMPUTED_REMOVAL.to_string()));
        assert_eq!(answer(&payload("exec_command", "git push origin main"), crate::kube_guard::Cluster::None, Agent::Codex), Answer::Deny(REASON.to_string()), "the rest of the guard holds on Codex");
        assert!(!refused_kinds(Agent::Codex).contains("computes") && refused_kinds(Agent::Claude).contains("a path the shell computes"));
    }

    #[test]
    fn a_task_commits_fetches_and_talks_about_pushing_as_before() {
        for line in [
            "git status", "git commit -m 'git push later'", "git commit -m \"do not git push yet\"", "git log --grep push", "git stash push -m wip", "git fetch origin", "git rebase origin/main",
            "echo git push", "grep -r 'git push' docs", "git config --get remote.origin.pushurl", "cargo test push", "git branch push-fix", "git checkout -b push", "git show HEAD:push.rs",
            "kebbie report --state ready --next 'review, then push' 'Done'", "git worktree list", "rg \"git push\" src", "git -C /src/app log", "npm run push-docs", "git remote -v",
        ] {
            assert!(!pushes_out(line, None, None), "{line:?} is refused");
            assert_eq!(hook(&json!({ "tool_name": "Bash", "tool_input": { "command": line } }).to_string(), crate::kube_guard::Cluster::None), "", "{line:?}");
        }
        assert_eq!(hook(&json!({ "tool_name": "Edit", "tool_input": { "file_path": "/src/a.rs", "command": "git push" } }).to_string(), crate::kube_guard::Cluster::None), "", "only shell commands");
        assert_eq!(hook("not json", crate::kube_guard::Cluster::None), "");
    }

    #[test]
    fn a_refusal_prints_the_exact_deny_json_for_push_and_cluster_alike() {
        let deny = |reason: &str| format!(r#"{{"hookSpecificOutput":{{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":{}}}}}"#, Value::from(reason));
        let shell = |line: &str| json!({ "tool_name": "Bash", "tool_input": { "command": line }, "cwd": "/nowhere" }).to_string();
        assert_eq!(hook(&shell("git push"), crate::kube_guard::Cluster::None), deny(REASON));
        let within = crate::kube_guard::within(Some(std::path::Path::new("/nowhere")));
        for (line, cluster) in [("kubectl get pods", crate::kube_guard::Cluster::None), ("kubectl --context admin get nodes", crate::kube_guard::Cluster::Kubeconfig)] {
            let reason = crate::kube_guard::refusal(line, cluster, &within).unwrap();
            assert_eq!(hook(&shell(line), cluster), deny(&reason), "{line}");
        }
        assert_eq!(hook(&shell("kubectl get pods"), crate::kube_guard::Cluster::Kubeconfig), "");
    }
}

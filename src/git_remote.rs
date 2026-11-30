use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::sh::Timed;

// Under fetch::LOCK_STALE, so a fetch still running never has its lock taken over.
const LIMIT: Duration = Duration::from_secs(240);
// A push runs the repo's pre-push hook, which may test for minutes.
const PUSH_LIMIT: Duration = Duration::from_secs(30 * 60);
const GRACE: Duration = Duration::from_secs(5);
const TALKS: [&str; 6] = ["fetch", "pull", "push", "clone", "ls-remote", "submodule"];
const REMOTE_TALKS: [&str; 4] = ["update", "show", "prune", "set-head"];
const ALIVE: &str = "-o ConnectTimeout=30 -o ServerAliveInterval=15 -o ServerAliveCountMax=3";

#[derive(Clone, Copy, PartialEq)]
pub enum Ssh {
    Configured,
    // Never a folder's core.sshCommand: the folder may be a task's worktree, and this git carries the user's push.
    Environment,
}

pub fn verb<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut args = args.iter().copied();
    loop {
        match args.next()? {
            "-c" | "-C" | "--git-dir" | "--work-tree" => { args.next(); }
            option if option.starts_with('-') => {}
            "remote" => return args.find(|arg| !arg.starts_with('-')).filter(|sub| REMOTE_TALKS.contains(sub)).map(|_| "remote"),
            verb => return TALKS.contains(&verb).then_some(verb),
        }
    }
}

pub fn output(mut command: Command, cwd: Option<&Path>, verb: &str, ssh: Ssh) -> std::io::Result<Timed> {
    command.env("GIT_TERMINAL_PROMPT", "0").env("SSH_ASKPASS_REQUIRE", "never");
    keep_alive(&mut command, cwd, ssh, true);
    let limit = limit(verb);
    let started = Instant::now();
    Ok(crate::sh::output_ending(command, &|| started.elapsed() >= limit, GRACE)?.unwrap_or_else(|| Timed { code: None, stdout: String::new(), stderr: format!("git {verb} was stopped: no answer from the remote within {}", spelled(limit)) }))
}

pub fn keep_alive(command: &mut Command, cwd: Option<&Path>, ssh: Ssh, batch: bool) {
    for (name, value) in [("GIT_HTTP_LOW_SPEED_LIMIT", "1"), ("GIT_HTTP_LOW_SPEED_TIME", "60")] {
        if std::env::var_os(name).is_none() {
            command.env(name, value);
        }
    }
    if let Some(with_options) = ssh_command(own_ssh(cwd, ssh).as_deref(), batch) {
        command.env("GIT_SSH_COMMAND", with_options);
    }
}

// Options go last, as ssh keeps the first value it reads and so the user's own; another program than ssh may not know them.
fn ssh_command(own: Option<&str>, batch: bool) -> Option<String> {
    let own = own.map(str::trim).filter(|own| !own.is_empty()).unwrap_or("ssh");
    let program = own.split_whitespace().next()?.trim_matches(['\'', '"']);
    let is_ssh = Path::new(program).file_name().is_some_and(|name| name == "ssh");
    (is_ssh && !own.contains(['#', ';', '|', '&', '\n'])).then(|| format!("{own}{} {ALIVE}", if batch { " -o BatchMode=yes" } else { "" }))
}

fn own_ssh(cwd: Option<&Path>, ssh: Ssh) -> Option<String> {
    let set = |name: &str| std::env::var(name).ok().filter(|own| !own.trim().is_empty());
    if let Some(own) = set("GIT_SSH_COMMAND") {
        return Some(own);
    }
    if ssh == Ssh::Environment {
        return None;
    }
    let mut read = crate::sh::git_command();
    read.args(["config", "--get", "core.sshCommand"]).stdin(Stdio::null()).stderr(Stdio::null());
    if let Some(dir) = cwd {
        read.current_dir(dir);
    }
    let configured = read.output().ok().filter(|done| done.status.success()).map(|done| String::from_utf8_lossy(&done.stdout).trim().to_string()).filter(|own| !own.is_empty());
    configured.or_else(|| set("GIT_SSH").map(|own| crate::sh::quote(&own)))
}

fn spelled(limit: Duration) -> String {
    if limit.as_secs() >= 60 { format!("{} minutes", limit.as_secs() / 60) } else { format!("{} seconds", limit.as_secs()) }
}

#[cfg(test)]
thread_local!(static TEST_LIMIT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) });

#[cfg(test)]
pub fn with_limit<T>(limit: Duration, work: impl FnOnce() -> T) -> T {
    TEST_LIMIT.set(Some(limit));
    let done = work();
    TEST_LIMIT.set(None);
    done
}

fn limit(verb: &str) -> Duration {
    #[cfg(test)]
    if let Some(limit) = TEST_LIMIT.get() {
        return limit;
    }
    if verb == "push" { PUSH_LIMIT } else { LIMIT }
}

#[cfg(test)]
pub mod test_support {
    use super::*;
    use std::path::PathBuf;

    pub fn hanging(name: &str) -> (PathBuf, PathBuf) {
        let dir = crate::sh::test_dir(name);
        let ssh = dir.join("ssh");
        let pid = dir.join("pid");
        crate::executable::write(&ssh, format!("#!/bin/sh\necho $$ > '{}'\nexec sleep 600\n", pid.display())).unwrap();
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [&["init", "-q"][..], &["remote", "add", "origin", "ssh://git@hang.invalid/x.git"], &["config", "core.sshCommand", &ssh.to_string_lossy()]] {
            crate::repo::git(&repo, args).unwrap();
        }
        (repo, pid)
    }

    pub fn ended(pid: &Path) -> bool {
        let pid = std::fs::read_to_string(pid).expect("the ssh started").trim().to_string();
        !crate::sh::run("ps", &["-o", "stat=", "-p", &pid], None).is_ok_and(|stat| !stat.trim().is_empty() && !stat.trim().starts_with('Z'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::test_support::{ended, hanging};

    #[test]
    fn a_git_that_talks_to_a_remote_is_told_from_one_that_does_not() {
        for args in [&["fetch", "--quiet", "origin"][..], &["-c", "core.fsmonitor=false", "fetch"], &["-C", "/r", "push"], &["pull", "--ff-only"], &["ls-remote", "x"], &["clone", "x"]] {
            assert!(verb(args).is_some(), "{args:?}");
        }
        assert_eq!(verb(&["remote", "-v", "update"]), Some("remote"));
        for args in [&["log", "fetch"][..], &["remote", "get-url", "origin"], &["-c", "fetch", "status"], &["stash", "push"], &["config", "--get", "x"], &[]] {
            assert_eq!(verb(args), None, "{args:?}");
        }
    }

    #[test]
    fn a_hung_fetch_through_any_of_kebbies_git_is_stopped_with_its_ssh_and_says_so() {
        let (repo, pid) = hanging("hung-fetch");
        let began = Instant::now();
        let error = with_limit(Duration::from_secs(2), || crate::repo::git(&repo, &["fetch", "--quiet", "origin"])).unwrap_err();
        assert!(error.contains("git fetch was stopped: no answer from the remote within 2 seconds"), "{error}");
        assert!(began.elapsed() < Duration::from_secs(60), "{:?}", began.elapsed());
        assert!(ended(&pid), "the ssh the fetch started is still there");
        std::fs::remove_file(&pid).unwrap();
        assert!(!with_limit(Duration::from_secs(2), || crate::sh::succeeds("git", &["ls-remote", "origin"], Some(&repo))));
        assert!(ended(&pid));
        std::fs::remove_file(&pid).unwrap();
        assert!(with_limit(Duration::from_secs(2), || crate::update_check::git(&repo, &["fetch", "--quiet", "origin"])).unwrap_err().contains("was stopped"));
        assert!(ended(&pid));
    }

    #[test]
    fn the_users_own_ssh_keeps_its_options_first_and_another_program_gets_none() {
        assert_eq!(ssh_command(None, true), Some(format!("ssh -o BatchMode=yes {ALIVE}")));
        assert_eq!(ssh_command(Some("ssh -i ~/.ssh/deploy"), true), Some(format!("ssh -i ~/.ssh/deploy -o BatchMode=yes {ALIVE}")));
        assert_eq!(ssh_command(Some("'/opt/bin/ssh'"), false), Some(format!("'/opt/bin/ssh' {ALIVE}")));
        assert_eq!(ssh_command(Some("plink -batch"), true), None);
        assert_eq!(ssh_command(Some("ssh -i key # note"), true), None);
    }

    #[test]
    fn a_push_that_hangs_is_stopped_and_not_taken_for_a_ref_lock() {
        let (repo, _pid) = hanging("hung-push");
        std::fs::write(repo.join("a"), "a").unwrap();
        crate::repo::git(&repo, &["add", "a"]).unwrap();
        crate::repo::git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "a"]).unwrap();
        let error = with_limit(Duration::from_secs(2), || crate::repo::git(&repo, &["push", "origin", "HEAD:main"])).unwrap_err();
        assert!(error.contains("was stopped") && !crate::fetch::ref_lock_error(&error), "{error}");
    }

    #[test]
    fn a_git_that_is_stopped_gets_to_remove_its_lock_files() {
        let lock = crate::sh::test_dir("grace").join("main.lock");
        let script = format!("trap 'rm -f \"{0}\"; exit 1' TERM; : > \"{0}\"; while :; do sleep 0.05; done", lock.display());
        let mut held = Command::new("sh");
        held.args(["-c", &script]);
        let done = with_limit(Duration::from_secs(2), || output(held, None, "fetch", Ssh::Environment)).unwrap();
        assert!(done.code.is_none() && done.stderr.contains("was stopped"), "{done:?}");
        assert!(!lock.exists(), "a git stopped by KILL alone leaves its lock file, and every later fetch fails on it");
    }

    #[test]
    fn a_hung_push_of_the_users_is_stopped_and_never_runs_the_folders_ssh() {
        let (repo, pid) = hanging("hung-push-from");
        assert_eq!(own_ssh(Some(&repo), Ssh::Environment), None, "a task's worktree could name any program as core.sshCommand");
        assert!(own_ssh(Some(&repo), Ssh::Configured).is_some());
        let far = repo.with_file_name("far");
        std::fs::create_dir_all(&far).unwrap();
        crate::repo::git(&far, &["init", "-q", "--bare"]).unwrap();
        let hangs = repo.with_file_name("ssh");
        for args in [&["remote", "set-url", "origin", &far.to_string_lossy()][..], &["config", "remote.origin.receivepack", &hangs.to_string_lossy()], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "a"]] {
            crate::repo::git(&repo, args).unwrap();
        }
        let error = with_limit(Duration::from_secs(2), || crate::repo::push_from(&repo, &["HEAD:refs/heads/main"], &repo.with_file_name("state"))).unwrap_err();
        assert!(error.contains("git push was stopped: no answer from the remote"), "{error}");
        assert!(ended(&pid), "the receiving end the push started is still there");
    }

    #[test]
    fn a_git_with_the_limit_gets_the_ssh_and_http_options_that_end_a_silent_connection() {
        let (repo, _pid) = hanging("options");
        let mut shown = Command::new("env");
        shown.current_dir(&repo);
        let env = output(shown, Some(&repo), "fetch", Ssh::Configured).unwrap().stdout;
        let own = repo.with_file_name("ssh");
        for line in [format!("GIT_SSH_COMMAND={} -o BatchMode=yes {ALIVE}", own.display()), "GIT_HTTP_LOW_SPEED_LIMIT=1".to_string(), "GIT_HTTP_LOW_SPEED_TIME=60".to_string(), "GIT_TERMINAL_PROMPT=0".to_string(), "SSH_ASKPASS_REQUIRE=never".to_string()] {
            assert!(env.lines().any(|set| set == line), "{line} is not in {env}");
        }
        let env = output(Command::new("env"), Some(&repo), "push", Ssh::Environment).unwrap().stdout;
        assert!(env.lines().any(|set| set == format!("GIT_SSH_COMMAND=ssh -o BatchMode=yes {ALIVE}")), "{env}");
    }

    #[test]
    fn the_users_push_over_ssh_never_runs_the_folders_own_ssh() {
        let (repo, pid) = hanging("push-ssh");
        for args in [&["remote", "set-url", "origin", "ssh://git@127.0.0.1:1/x.git"][..], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "a"]] {
            crate::repo::git(&repo, args).unwrap();
        }
        let pushed = with_limit(Duration::from_secs(20), || crate::repo::push_from(&repo, &["HEAD:refs/heads/main"], &repo.with_file_name("state")));
        assert!(pushed.is_err(), "nothing listens there");
        assert!(!pid.exists(), "core.sshCommand ran, and a task may have written it");
    }

    #[test]
    fn a_clone_the_user_watches_ends_on_a_silent_connection_and_may_still_ask() {
        let (repo, _pid) = hanging("watched");
        let (ssh, said) = (repo.with_file_name("ssh"), repo.with_file_name("said"));
        crate::executable::write(&ssh, format!("#!/bin/sh\necho \"$@\" > '{}'\nexit 1\n", said.display())).unwrap();
        assert!(crate::sh::run_visibly("git", &["clone", "--quiet", "ssh://git@hang.invalid/x.git", "copy"], Some(&repo)).is_err());
        let said = std::fs::read_to_string(said).expect("the ssh ran");
        assert!(said.contains(ALIVE) && !said.contains("BatchMode"), "{said}");
    }

    // A git outside sh::run skips the limit, so each file that starts one is named here once its git is known to stay local or to be limited.
    #[test]
    fn no_git_is_started_past_the_limit_on_a_remote() {
        const KNOWN: [&str; 11] = ["sh.rs", "git_remote.rs", "evidence.rs", "jobs/mod.rs", "jobs/bundle.rs", "tasks/stage.rs", "tasks/history.rs", "fetch.rs", "update_check.rs", "repo.rs", "test_seal.rs"];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![root.clone()];
        let mut found = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let code = text.split("mod tests {").next().unwrap_or_default();
                    if code.contains("git_command()") || code.contains(r#"Command::new("git")"#) {
                        found.push(path.strip_prefix(&root).unwrap().to_string_lossy().to_string());
                    }
                }
            }
        }
        let outside: Vec<_> = found.iter().filter(|file| !KNOWN.contains(&file.as_str())).collect();
        assert!(outside.is_empty(), "start git through sh::run, so a remote that never answers is given up on: {outside:?}");
    }
}

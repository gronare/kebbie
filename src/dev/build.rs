use std::path::Path;

use crate::sh::Result;

pub const WAIT_AT_MOST: u64 = 45 * 60;
pub const RETRY_AFTER: u64 = 10 * 60;

// What a check after a push in kebbie's own repo needs from the installed kebbie, as closures so a test never runs a real update.
pub struct Builds<'a> {
    pub needed: &'a dyn Fn(&Path) -> bool,
    pub installed: &'a dyn Fn(&Path, &str) -> bool,
    pub keeper: &'a dyn Fn(&Path, &str) -> bool,
    pub update: &'a dyn Fn() -> Result<()>,
    pub running: &'a dyn Fn() -> bool,
}

impl Builds<'_> {
    // The binary on disk is new before the old keeper has stopped and before the update restarts the sessions, so a check waits for all three.
    pub fn ready(&self, repo: &Path, sha: &str) -> bool {
        (self.installed)(repo, sha) && (self.keeper)(repo, sha) && !(self.running)()
    }

    pub fn why_not(&self, repo: &Path, sha: &str) -> &'static str {
        if !(self.installed)(repo, sha) {
            "the installed kebbie still lacks it, so run kebbie update first when your check needs it"
        } else if !(self.keeper)(repo, sha) {
            "the installed kebbie holds it, but the keeper does not run it, so tell the lead first when your check needs the keeper"
        } else {
            "the installed kebbie and its keeper hold it, but kebbie update still runs"
        }
    }
}

pub fn live<T>(with: impl FnOnce(&Builds) -> T) -> T {
    with(&Builds { needed: &|repo| super::on() && kebbie_repo(repo), installed: &installed_holds, keeper: &keeper_holds, update: &start_update, running: &updating })
}

fn kebbie_repo(repo: &Path) -> bool {
    crate::faults::watch::kebbie_checkout().is_some_and(|checkout| crate::update::same_folder(&checkout, repo))
}

// The installed binary's own commit, asked of the binary, since a pulled checkout that failed to build runs the old code.
fn installed_built() -> Option<String> {
    let root = crate::lead::install_root().ok()?;
    crate::update_check::binary_version(&root.join("target/release/kebbie"))?.1
}

fn installed_holds(repo: &Path, sha: &str) -> bool {
    installed_built().is_some_and(|built| holds_in(repo, &built, sha))
}

// The keeper's own record of its build, whichever process asks; with the keeper off nothing old runs beside the install.
fn keeper_holds(repo: &Path, sha: &str) -> bool {
    let running = crate::lead::state_dir().ok().and_then(|state| crate::keeper::holder(&state));
    keeper_holds_in(running.as_ref(), crate::keeper::enabled(), |built| holds_in(repo, built, sha))
}

fn keeper_holds_in(running: Option<&crate::keeper::Holder>, enabled: bool, holds: impl Fn(&str) -> bool) -> bool {
    running.map_or(!enabled, |running| running.built.as_deref().is_some_and(holds))
}

// What runs of kebbie holds a commit: the installed binary and the keeper both.
pub fn running_holds(repo: &Path, sha: &str) -> bool {
    installed_holds(repo, sha) && keeper_holds(repo, sha)
}

// Asked of kebbie's full checkout, never of the install's one-commit clone, which cannot place an older commit.
pub fn holds_in(repo: &Path, built: &str, sha: &str) -> bool {
    let known = |commit: &str| crate::sh::succeeds("git", &["cat-file", "-e", &format!("{commit}^{{commit}}")], Some(repo));
    if !known(built) {
        let _ = crate::sh::run("git", &["fetch", "--quiet", "origin"], Some(repo));
    }
    known(built) && known(sha) && crate::sh::succeeds("git", &["merge-base", "--is-ancestor", sha, built], Some(repo))
}

fn pid_file() -> Result<std::path::PathBuf> {
    Ok(crate::lead::state_dir()?.join("ci").join("update.pid"))
}

// The update kebbie started is still running, so a second push waits for it rather than starting another beside it.
fn updating() -> bool {
    let pid = pid_file().ok().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default().trim().to_string();
    !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()) && crate::sh::args_of(&pid).is_ok_and(|args| args.split_whitespace().any(|word| word == "update"))
}

fn start_update() -> Result<()> {
    use std::os::unix::process::CommandExt;
    if updating() {
        return Ok(());
    }
    let file = crate::lead::state_dir()?.join("ci").join("update.log");
    let log = crate::state::append_to(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let mut command = std::process::Command::new(crate::peers::own_exe()?);
    command.arg("update").stdin(std::process::Stdio::null()).stdout(log.try_clone().map_err(|error| error.to_string())?).stderr(log)
        .env_remove("HERDR_PANE_ID").env_remove("HERDR_TAB_ID").env_remove("HERDR_WORKSPACE_ID");
    // SAFETY: setsid is async-signal-safe and touches nothing but the child, which outlives the keeper the update restarts.
    unsafe { command.pre_exec(|| if libc::setsid() == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    let child = command.spawn().map_err(|error| format!("kebbie update: {error}"))?;
    crate::state::write(&pid_file()?, child.id().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keeper_holds_a_push_by_the_build_it_recorded_never_by_what_is_installed() {
        let keeper = |built: Option<&str>| crate::keeper::Holder { pid: Some(7), built: built.map(str::to_string), ..Default::default() };
        let holds = |built: &str| built == "da8e94e";
        assert!(keeper_holds_in(Some(&keeper(Some("da8e94e"))), true, holds));
        assert!(!keeper_holds_in(Some(&keeper(Some("7ac173b"))), true, holds), "an old keeper");
        assert!(!keeper_holds_in(Some(&keeper(None)), true, holds), "a keeper from before keepers recorded their build");
        assert!(!keeper_holds_in(None, true, holds), "between the old keeper and the new one none runs");
        assert!(keeper_holds_in(None, false, holds), "with the keeper off only the install counts");
    }
}

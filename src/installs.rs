use std::path::{Path, PathBuf};

pub const KEEP_RECENT: usize = 2;
const INSTALLATIONS: &str = "github-installations";

// herdr installs each GitHub update as github-installations/kebbie-<repo>/<id>/checkout and never removes the folder before it.
fn installations_of(root: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    (root.file_name()? == "checkout").then_some(())?;
    let dir = root.parent()?.parent()?.parent()?;
    (dir.file_name()? == INSTALLATIONS).then(|| dir.to_path_buf())
}

// Whether a binary is one of herdr's installs of kebbie, target/release/kebbie in its checkout.
pub fn holds_binary(binary: &Path) -> bool {
    binary.ancestors().nth(3).is_some_and(|root| installations_of(root).is_some())
}

fn install_of(root: &Path) -> Option<PathBuf> {
    installations_of(root)?;
    root.canonicalize().ok()?.parent().map(Path::to_path_buf)
}

fn listed(installations: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let Ok(repos) = std::fs::read_dir(installations) else { return Vec::new() };
    let mut found: Vec<(PathBuf, std::time::SystemTime)> = repos.flatten()
        .filter(|repo| repo.file_name().to_str().and_then(|name| name.strip_prefix("kebbie-")).is_some_and(|hash| !hash.is_empty() && hash.chars().all(|c| c.is_ascii_hexdigit())))
        .filter_map(|repo| std::fs::read_dir(repo.path()).ok())
        .flatten()
        .flatten()
        .filter(|install| install.path().join("checkout").is_dir())
        .filter_map(|install| Some((install.path(), install.metadata().ok()?.modified().ok()?)))
        .collect();
    found.sort_by_key(|install| std::cmp::Reverse(install.1));
    found
}

// A running session names its role and settings by file on its command line, and those files can name the install it started on by its own path.
fn sessions_name(procs: &Path) -> Option<String> {
    let mut said = String::new();
    for entry in std::fs::read_dir(procs).ok()?.flatten() {
        let Ok(argv) = std::fs::read(entry.path().join("cmdline")) else { continue };
        let argv: Vec<String> = argv.split(|byte| *byte == 0).map(|arg| String::from_utf8_lossy(arg).to_string()).collect();
        said.push_str(&argv.join("\n"));
        for pair in argv.windows(2).filter(|pair| matches!(pair[0].as_str(), "--append-system-prompt-file" | "--settings")) {
            said.push_str(&std::fs::read_to_string(&pair[1]).unwrap_or_default());
        }
    }
    Some(said)
}

// Keeps every install a root names (herdr's and the current link's), the KEEP_RECENT newest besides them, any a process runs from or sits in, and any a running session's command line, role or settings names; an unreadable process table keeps them all.
pub fn prune(roots: &[PathBuf], procs: &Path) -> Vec<(PathBuf, u64)> {
    let Some(installations) = roots.iter().find_map(|root| installations_of(root)) else { return Vec::new() };
    let Some(sessions) = sessions_name(procs) else { return Vec::new() };
    let named: Vec<PathBuf> = roots.iter().filter_map(|root| install_of(root)).collect();
    let mut recent = 0;
    let mut removed = Vec::new();
    for (install, _) in listed(&installations) {
        let real = install.canonicalize().unwrap_or_else(|_| install.clone());
        if named.contains(&real) {
            continue;
        }
        if recent < KEEP_RECENT {
            recent += 1;
            continue;
        }
        if crate::disk_trim::in_use(&install, true, procs) || [&install, &real].iter().any(|path| sessions.contains(&format!("{}/", path.display()))) {
            continue;
        }
        let bytes = crate::tasks::bytes_in(&install);
        if std::fs::remove_dir_all(&install).is_ok() {
            removed.push((install, bytes));
        }
    }
    removed
}

// The roots an install in use is named by: the folder herdr runs kebbie from, and the link every config and the PATH reach it by.
pub fn roots_here(herdr_root: Option<&Path>) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    herdr_root.map(Path::to_path_buf).into_iter().chain(home.join(".local/share/kebbie/current").canonicalize().ok()).collect()
}

pub fn notes(removed: &[(PathBuf, u64)]) -> Vec<String> {
    removed.iter().map(|(install, bytes)| format!("disk: removed the old kebbie install {} ({})", install.display(), crate::disk::gb(*bytes))).collect()
}

// The folder the installs live in, for the disk round to watch, and what the ones kept take, for the lead's low-disk word.
pub fn folder(roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().find_map(|root| installations_of(root))
}

pub fn kept_line(roots: &[PathBuf]) -> Option<String> {
    let installations = folder(roots)?;
    let installs = listed(&installations);
    let bytes: u64 = installs.iter().map(|(install, _)| crate::tasks::bytes_in(install)).sum();
    Some(format!("kebbie keeps {} installs under {} ({}), the one in use and the {KEEP_RECENT} newest before it.", installs.len(), crate::disk::shown_path(&installations), crate::disk::gb(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(installations: &Path, id: &str, age: u64) -> PathBuf {
        let install = installations.join("kebbie-560bf17b269b").join(id);
        std::fs::create_dir_all(install.join("checkout/target/release")).unwrap();
        std::fs::write(install.join("checkout/target/release/kebbie"), vec![0u8; 1000]).unwrap();
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(age * 3600);
        std::fs::File::open(&install).unwrap().set_modified(when).unwrap();
        install
    }

    #[test]
    fn an_update_keeps_the_install_in_use_and_the_two_newest_and_removes_the_rest() {
        let root = crate::sh::test_dir("installs-prune");
        let installations = root.join("plugins").join(INSTALLATIONS);
        let procs = root.join("proc");
        std::fs::create_dir_all(&procs).unwrap();
        let olds: Vec<PathBuf> = (1..=6).map(|n| install(&installations, &format!("{n}00-0"), 10 - n)).collect();
        let current = install(&installations, "900-0", 0);
        let removed = prune(&[current.join("checkout")], &procs);
        let gone: Vec<&PathBuf> = removed.iter().map(|(install, _)| install).collect();
        assert_eq!(gone.len(), 4, "of seven installs the one in use and the two newest before it stay: {gone:?}");
        assert!(current.is_dir() && olds[5].is_dir() && olds[4].is_dir(), "the install in use and the two newest stay");
        assert!(olds[..4].iter().all(|old| !old.exists()), "every older install is removed");
        assert!(removed.iter().all(|(_, bytes)| *bytes >= 1000), "each removal says what it freed");
        assert!(prune(&[current.join("checkout")], &procs).is_empty(), "a second round finds nothing more to remove");
    }

    #[test]
    fn an_old_install_a_process_runs_from_or_the_link_names_stays() {
        let root = crate::sh::test_dir("installs-in-use");
        let installations = root.join("plugins").join(INSTALLATIONS);
        let procs = root.join("proc");
        let olds: Vec<PathBuf> = (1..=5).map(|n| install(&installations, &format!("{n}00-0"), 10 - n)).collect();
        let current = install(&installations, "900-0", 0);
        let keeper = procs.join("42");
        std::fs::create_dir_all(&keeper).unwrap();
        std::fs::write(keeper.join("comm"), "kebbie\n").unwrap();
        std::fs::write(keeper.join("stat"), "42 (kebbie) S 1 42 42 0 -1").unwrap();
        std::os::unix::fs::symlink("/", keeper.join("cwd")).unwrap();
        std::os::unix::fs::symlink(olds[0].join("checkout/target/release/kebbie"), keeper.join("exe")).unwrap();
        let link = root.join("current");
        std::os::unix::fs::symlink(olds[1].join("checkout"), &link).unwrap();
        let role = root.join("task.md");
        std::fs::write(&role, format!("Run {}/checkout/target/release/kebbie report", olds[2].display())).unwrap();
        let claude = procs.join("43");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("comm"), "claude\n").unwrap();
        std::fs::write(claude.join("stat"), "43 (claude) S 1 43 43 0 -1").unwrap();
        std::fs::write(claude.join("cmdline"), format!("claude\0--append-system-prompt-file\0{}\0", role.display())).unwrap();
        std::os::unix::fs::symlink("/", claude.join("cwd")).unwrap();
        std::os::unix::fs::symlink("/usr/bin/claude", claude.join("exe")).unwrap();
        std::fs::create_dir_all(installations.join("kebbie-hub-0a1b2c3d/100-0/checkout")).unwrap();
        let removed = prune(&[current.join("checkout"), link.canonicalize().unwrap()], &procs);
        assert!(removed.is_empty(), "the install a running session's role names stays: {removed:?}");
        assert!(installations.join("kebbie-hub-0a1b2c3d/100-0").is_dir(), "another plugin whose name starts with kebbie- is not kebbie's");
        std::fs::remove_dir_all(&claude).unwrap();
        let removed = prune(&[current.join("checkout"), link.canonicalize().unwrap()], &procs);
        assert_eq!(removed.iter().map(|(install, _)| install.clone()).collect::<Vec<_>>(), vec![olds[2].clone()], "only the install nothing holds, past the two newest, goes");
        assert!(olds[0].is_dir(), "a keeper still running an old binary keeps its install");
        assert!(olds[1].is_dir(), "the install the current link names stays");
        assert!(prune(&[current.join("checkout")], &root.join("no-proc")).is_empty(), "an unreadable process table keeps every install");
    }

    #[test]
    fn an_update_and_every_disk_round_prune_the_old_installs() {
        let update = include_str!("update.rs");
        let finish = &update[update.find("\nfn finish_in(").unwrap()..];
        assert!(finish[..finish.find("\n}\n").unwrap()].contains("crate::installs::prune("), "kebbie update removes the installs it leaves behind");
        let trim = include_str!("disk_trim.rs");
        let tick = &trim[trim.find("\npub fn tick(").unwrap()..];
        let tick = &tick[..tick.find("\n}\n").unwrap()];
        assert!(tick.contains("crate::installs::prune("), "the disk round removes installs that went out of use");
        assert!(tick.contains("crate::installs::folder(&roots)"), "the disk round watches the disk the installs sit on");
    }

    #[test]
    fn a_kebbie_run_from_a_checkout_outside_herdr_removes_nothing() {
        let root = crate::sh::test_dir("installs-dev");
        let checkout = root.join("projects/kebbie");
        std::fs::create_dir_all(&checkout).unwrap();
        assert!(prune(&[checkout], &root.join("proc")).is_empty());
    }
}

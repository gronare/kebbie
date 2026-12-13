use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const AGENTS: [&str; 2] = ["claude", "codex"];
const SHELLS: [&str; 5] = ["bash", "zsh", "sh", "fish", "dash"];
const SANDBOXES: [&str; 2] = ["bwrap", "sandbox-exec"];
const KEBBIE: &str = "kebbie";
const HERDR: &str = "herdr";
const GRACE: Duration = Duration::from_secs(3);

// A sweep stops what runs detached from a terminal and what the agent ran, so a shell or editor the user has open in the worktree stays; the panel also lists what runs at a terminal there, the dev server in the Space's server tab among it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    Stop,
    List,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub started: u64,
    pub program: String,
    pub zombie: bool,
    pub terminal: bool,
    pub cwd: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub tmpdir: Option<PathBuf>,
    pub serves: Vec<PathBuf>,
}

// The Unix sockets listening on the machine, by inode, so a herdr can be told by the socket it serves.
fn listening(procs: &Path) -> HashMap<String, PathBuf> {
    std::fs::read_to_string(procs.join("net/unix")).unwrap_or_default().lines().skip(1).filter_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        (fields.get(3) == Some(&"00010000")).then_some(())?;
        Some((fields.get(6)?.to_string(), PathBuf::from(fields.get(7)?)))
    }).collect()
}

fn served(dir: &Path, sockets: &HashMap<String, PathBuf>) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("fd")).into_iter().flatten().flatten()
        .filter_map(|fd| std::fs::read_link(fd.path()).ok())
        .filter_map(|link| sockets.get(link.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?).cloned())
        .collect()
}

// This user's processes, read from a /proc-shaped folder; None where there is none to read, as on macOS.
pub fn table(procs: &Path) -> Option<Vec<Process>> {
    let me = unsafe { libc::getuid() };
    let entries = std::fs::read_dir(procs).ok()?;
    let mut sockets = None;
    Some(entries.flatten().filter_map(|entry| {
        let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
        let dir = entry.path();
        std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&dir).ok()?).eq(&me).then_some(())?;
        let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
        let (head, rest) = stat.rsplit_once(')')?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let program = head.split_once('(').map(|(_, name)| name.to_string()).unwrap_or_default();
        let environ = std::fs::read(dir.join("environ")).unwrap_or_default();
        let serves = if program == HERDR { served(&dir, sockets.get_or_insert_with(|| listening(procs))) } else { Vec::new() };
        Some(Process {
            pid,
            parent: fields.get(1)?.parse().ok()?,
            started: fields.get(19)?.parse().ok()?,
            program,
            zombie: matches!(fields.first(), Some(&"Z" | &"X")),
            terminal: fields.get(4).is_some_and(|tty| *tty != "0"),
            cwd: std::fs::read_link(dir.join("cwd")).ok(),
            exe: std::fs::read_link(dir.join("exe")).ok(),
            tmpdir: environ.split(|byte| *byte == 0).find_map(|var| var.strip_prefix(b"TMPDIR=")).filter(|dir| !dir.is_empty()).map(|dir| PathBuf::from(String::from_utf8_lossy(dir).into_owned())),
            serves,
        })
    }).collect())
}

fn by_pid(all: &[Process]) -> HashMap<u32, &Process> {
    all.iter().map(|process| (process.pid, process)).collect()
}

fn ancestors<'a>(process: &'a Process, pids: &HashMap<u32, &'a Process>) -> Vec<&'a Process> {
    let mut chain = Vec::new();
    let mut at = process;
    while let Some(parent) = pids.get(&at.parent).filter(|parent| parent.pid != at.pid && chain.len() < 256) {
        chain.push(*parent);
        at = parent;
    }
    chain
}

// The agent, its sandbox, the shell it runs a command in and the tools it starts itself (its MCP servers, through npx or uv too) end with its Space; what it runs through that shell is the task's work.
fn the_agents_own(process: &Process, chain: &[&Process]) -> bool {
    if AGENTS.contains(&process.program.as_str()) || SANDBOXES.contains(&process.program.as_str()) {
        return true;
    }
    let mut below = process;
    for parent in chain {
        if AGENTS.contains(&parent.program.as_str()) {
            return std::ptr::eq(below, process) || !SHELLS.contains(&below.program.as_str());
        }
        if !SANDBOXES.contains(&parent.program.as_str()) {
            below = parent;
        }
    }
    false
}

// What a task started: a process carrying the worktree's temp folder, as every command its agent runs does, or one working or run from inside the worktree, and what those started in turn; never kebbie, herdr unless it serves a probe's socket in the temp folder, what a kebbie other than the task's build guard runs (the board's git, a release command), the agent's own, the exempt (the caller and its ancestors), nor a zombie.
pub fn started_in<'a>(worktree: &Path, tmp: &Path, all: &'a [Process], exempt: &HashSet<u32>, reach: Reach) -> Vec<&'a Process> {
    let worktree = worktree.canonicalize().unwrap_or_else(|_| worktree.to_path_buf());
    let tmp = tmp.canonicalize().unwrap_or_else(|_| tmp.to_path_buf());
    let pids = by_pid(all);
    let carries = |process: &Process| process.tmpdir.as_ref().is_some_and(|dir| dir.starts_with(&tmp));
    let marked = |process: &Process| carries(process)
        || process.cwd.as_ref().is_some_and(|cwd| cwd.starts_with(&worktree))
        || process.exe.as_ref().is_some_and(|exe| exe.starts_with(&worktree));
    all.iter().filter(|process| {
        let probes_herdr = |process: &Process| process.serves.iter().any(|socket| socket.starts_with(&tmp));
        if process.zombie || exempt.contains(&process.pid) || process.program == KEBBIE || (process.program == HERDR && !probes_herdr(process)) {
            return false;
        }
        let chain = ancestors(process, &pids);
        if chain.iter().any(|parent| parent.program == KEBBIE && !carries(parent)) || the_agents_own(process, &chain) {
            return false;
        }
        let by_agent = chain.iter().any(|parent| AGENTS.contains(&parent.program.as_str()));
        if process.terminal && !by_agent && (reach == Reach::Stop || SHELLS.contains(&process.program.as_str())) {
            return false;
        }
        marked(process) || chain.iter().any(|parent| marked(parent) && !exempt.contains(&parent.pid) && parent.program != HERDR)
    }).collect()
}

// Whether a task's agent still works in the worktree: one that lost its Space is gone with it.
pub fn agent_in(worktree: &Path, tmp: &Path, all: &[Process]) -> bool {
    let worktree = worktree.canonicalize().unwrap_or_else(|_| worktree.to_path_buf());
    let tmp = tmp.canonicalize().unwrap_or_else(|_| tmp.to_path_buf());
    all.iter().any(|process| !process.zombie && AGENTS.contains(&process.program.as_str())
        && (process.cwd.as_ref().is_some_and(|cwd| cwd.starts_with(&worktree)) || process.tmpdir.as_ref().is_some_and(|dir| dir.starts_with(&tmp))))
}

// The caller and every process above it, which a sweep never stops: kebbie done runs inside the task it ends.
pub fn me_and_above(all: &[Process]) -> HashSet<u32> {
    let me = std::process::id();
    let pids = by_pid(all);
    let mut exempt: HashSet<u32> = HashSet::from([me]);
    if let Some(process) = pids.get(&me) {
        exempt.extend(ancestors(process, &pids).into_iter().map(|process| process.pid));
    }
    exempt
}

// The TCP ports each listed process listens on, read from the sockets it holds.
pub fn ports(procs: &Path, pids: &[u32]) -> HashMap<u32, Vec<u16>> {
    let mut listening: HashMap<String, u16> = HashMap::new();
    for table in ["net/tcp", "net/tcp6"] {
        for line in std::fs::read_to_string(procs.join(table)).unwrap_or_default().lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.get(3) != Some(&"0A") {
                continue;
            }
            let port = fields.get(1).and_then(|local| local.rsplit_once(':')).and_then(|(_, port)| u16::from_str_radix(port, 16).ok());
            if let (Some(port), Some(inode)) = (port, fields.get(9)) {
                listening.insert(inode.to_string(), port);
            }
        }
    }
    pids.iter().map(|pid| {
        let mut held: Vec<u16> = std::fs::read_dir(procs.join(pid.to_string()).join("fd")).into_iter().flatten().flatten()
            .filter_map(|fd| std::fs::read_link(fd.path()).ok())
            .filter_map(|link| link.to_str()?.strip_prefix("socket:[")?.strip_suffix(']').and_then(|inode| listening.get(inode).copied()))
            .collect();
        held.sort_unstable();
        held.dedup();
        (*pid, held)
    }).collect()
}

// How a process is named on the board and in a line: its program, pid and ports, never its command line or a path.
pub fn named(process: &Process, ports: &HashMap<u32, Vec<u16>>) -> String {
    let ports: String = ports.get(&process.pid).into_iter().flatten().map(|port| format!(", :{port}")).collect();
    format!("{} (pid {}{ports})", process.program, process.pid)
}

fn the_same(procs: &Path, process: &Process) -> bool {
    let stat = std::fs::read_to_string(procs.join(process.pid.to_string()).join("stat")).unwrap_or_default();
    let Some((_, rest)) = stat.rsplit_once(')') else { return false };
    let fields: Vec<&str> = rest.split_whitespace().collect();
    !matches!(fields.first(), Some(&"Z" | &"X")) && fields.get(19).and_then(|started| started.parse::<u64>().ok()) == Some(process.started)
}

fn signal(process: &Process, signal: libc::c_int) {
    // SAFETY: a signal to a pid read from /proc this moment, whose start time still matches.
    unsafe { libc::kill(process.pid as libc::pid_t, signal) };
}

// TERM first, so a server can let go of its port and files; KILL for whatever is still the same process after the grace.
pub fn stop(procs: &Path, found: &[&Process]) {
    for process in found.iter().filter(|process| the_same(procs, process)) {
        signal(process, libc::SIGTERM);
    }
    let until = Instant::now() + GRACE;
    while found.iter().any(|process| the_same(procs, process)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    for process in found.iter().filter(|process| the_same(procs, process)) {
        signal(process, libc::SIGKILL);
    }
}

// Stops what a task started in the worktree and says what went, as a line for the freed message or the keeper's log.
pub fn stop_in(procs: &Path, worktree: &Path, tmp: &Path, exempt: &HashSet<u32>) -> Option<String> {
    let all = table(procs)?;
    let mut exempt = exempt.clone();
    exempt.extend(me_and_above(&all));
    let found = started_in(worktree, tmp, &all, &exempt, Reach::Stop);
    if found.is_empty() {
        return None;
    }
    let ports = ports(procs, &found.iter().map(|process| process.pid).collect::<Vec<_>>());
    let names: Vec<String> = found.iter().map(|process| named(process, &ports)).collect();
    stop(procs, &found);
    Some(format!("stopped {}: {}", crate::board::widgets::plural(found.len(), "program"), names.join(", ")))
}

// What a running task has started, by name, pid and port, for its panel.
pub fn running_in(procs: &Path, worktree: &Path, tmp: &Path) -> Vec<String> {
    let Some(all) = table(procs) else { return Vec::new() };
    let found = started_in(worktree, tmp, &all, &HashSet::new(), Reach::List);
    let ports = ports(procs, &found.iter().map(|process| process.pid).collect::<Vec<_>>());
    found.iter().map(|process| named(process, &ports)).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, program: &str) -> Process {
        Process { pid, parent, started: 1, program: program.to_string(), zombie: false, terminal: false, cwd: None, exe: None, tmpdir: None, serves: Vec::new() }
    }

    fn inside(mut process: Process) -> Process {
        process.cwd = Some(PathBuf::from("/w/wt1.app/src"));
        process
    }

    fn pids(found: Vec<&Process>) -> Vec<u32> {
        found.iter().map(|process| process.pid).collect()
    }

    fn found(all: &[Process], exempt: &[u32], reach: Reach) -> Vec<u32> {
        pids(started_in(Path::new("/w/wt1.app"), Path::new("/tmp/kebbie-1/wt1.app-abc"), all, &exempt.iter().copied().collect(), reach))
    }

    #[test]
    fn a_detached_server_in_the_worktree_and_what_it_started_are_the_tasks() {
        let all = [inside(process(10, 1, "ruby")), process(11, 10, "ruby"), process(12, 1, "ruby")];
        assert_eq!(found(&all, &[], Reach::Stop), vec![10, 11], "the child left the worktree but is still the server's; 12 runs elsewhere");
    }

    #[test]
    fn a_process_carrying_the_worktrees_temp_folder_is_the_tasks_wherever_it_works() {
        let mut daemon = process(10, 1, "spring");
        daemon.cwd = Some(PathBuf::from("/"));
        daemon.tmpdir = Some(PathBuf::from("/tmp/kebbie-1/wt1.app-abc"));
        let mut other = process(11, 1, "spring");
        other.tmpdir = Some(PathBuf::from("/tmp/kebbie-1/wt2.app-def"));
        assert_eq!(found(&[daemon, other], &[], Reach::Stop), vec![10]);
    }

    #[test]
    fn the_agent_its_tools_kebbie_and_what_kebbie_runs_are_never_the_tasks() {
        let all = [
            process(1, 0, "systemd"),
            inside(process(2, 1, "herdr")),
            inside(process(3, 2, "zsh")),
            inside(process(4, 3, "claude")),
            inside(process(5, 4, "node")),
            inside(process(6, 4, "bwrap")),
            inside(process(7, 6, "uvx")),
            inside(process(8, 4, "bash")),
            inside(process(9, 8, "cargo")),
            inside(process(10, 4, "uv")),
            inside(process(11, 10, "python")),
            inside(process(20, 3, "kebbie")),
            inside(process(21, 20, "sh")),
            inside(process(25, 21, "psql")),
            Process { tmpdir: Some(PathBuf::from("/tmp/kebbie-1/wt1.app-abc")), ..process(22, 8, "kebbie") },
            inside(process(23, 22, "cargo")),
            inside(process(24, 23, "rustc")),
        ];
        assert_eq!(found(&all, &[], Reach::Stop), vec![3, 9, 23, 24], "MCP servers (5, and 11 through uv), a tool behind the sandbox (7) and the shell the agent runs a command in (8) are the agent's; what the board's kebbie runs (21, 25) is kebbie's; the command, and a build behind the task's own build guard (23, 24), are the task's");
    }

    #[test]
    fn what_sits_at_a_terminal_is_stopped_only_when_the_agent_ran_it_and_listed_unless_a_shell() {
        let at_terminal = |process: Process| Process { terminal: true, ..process };
        let all = [
            at_terminal(inside(process(3, 1, "zsh"))),
            at_terminal(inside(process(4, 3, "nvim"))),
            inside(process(5, 3, "bin/dev")),
            at_terminal(process(6, 1, "claude")),
            at_terminal(inside(process(7, 6, "bash"))),
            at_terminal(inside(process(8, 7, "rails"))),
        ];
        assert_eq!(found(&all, &[], Reach::Stop), vec![5, 8], "the user's shell and editor stay; the detached server and what the agent ran go");
        assert_eq!(found(&all, &[], Reach::List), vec![4, 5, 8], "the panel lists what runs at a terminal too, but no bare shell");
    }

    #[test]
    fn the_caller_and_its_ancestors_are_spared_and_so_is_a_zombie() {
        let mut zombie = inside(process(9, 1, "ruby"));
        zombie.zombie = true;
        let all = [inside(process(3, 1, "bash")), inside(process(4, 3, "bash")), zombie];
        assert_eq!(found(&all, &[3, 4], Reach::Stop), Vec::<u32>::new());
    }

    #[test]
    fn an_agent_working_in_the_worktree_or_carrying_its_temp_folder_is_its_agent() {
        let elsewhere = Process { cwd: Some(PathBuf::from("/w/wt2.app")), ..process(4, 1, "claude") };
        let tmp = Path::new("/tmp/kebbie-1/wt1.app-abc");
        assert!(agent_in(Path::new("/w/wt1.app"), tmp, &[inside(process(4, 1, "claude"))]));
        assert!(agent_in(Path::new("/w/wt1.app"), tmp, &[Process { tmpdir: Some(tmp.to_path_buf()), ..elsewhere.clone() }]));
        assert!(!agent_in(Path::new("/w/wt1.app"), tmp, &[elsewhere, inside(process(5, 1, "ruby"))]));
    }

    #[test]
    fn a_herdr_a_probe_started_in_the_temp_folder_is_the_tasks_and_yours_is_never() {
        let tmp = PathBuf::from("/tmp/kebbie-1/wt1.app-abc");
        let probe = Process { tmpdir: Some(tmp.clone()), serves: vec![tmp.join("tmp.x/cfg/herdr/sessions/probe/herdr.sock")], ..process(10, 1, "herdr") };
        let yours = Process { tmpdir: Some(tmp.clone()), serves: vec![PathBuf::from("/home/u/.config/herdr/herdr.sock")], ..inside(process(11, 1, "herdr")) };
        let client = Process { tmpdir: Some(tmp), ..process(12, 1, "herdr") };
        assert_eq!(found(&[probe, yours, client], &[], Reach::Stop), vec![10], "a herdr serving your socket, or none, is never stopped, even started from the task");
    }

    #[test]
    fn listening_unix_sockets_are_read_by_inode() {
        let procs = std::env::temp_dir().join(format!("kebbie-net-unix-{}", std::process::id()));
        std::fs::create_dir_all(procs.join("net")).unwrap();
        std::fs::write(procs.join("net/unix"), "Num       RefCount Protocol Flags    Type St Inode Path\n0000: 00000002 00000000 00010000 0001 01 307587 /home/u/.config/herdr/herdr.sock\n0000: 00000003 00000000 00000000 0001 03 184299873\n0000: 00000003 00000000 00000000 0001 03 99 /tmp/connected.sock\n").unwrap();
        assert_eq!(listening(&procs), HashMap::from([("307587".to_string(), PathBuf::from("/home/u/.config/herdr/herdr.sock"))]));
        std::fs::remove_dir_all(procs).unwrap();
    }

    #[test]
    fn a_process_is_named_by_program_pid_and_port_never_its_path() {
        let mut server = inside(process(10, 1, "puma"));
        server.exe = Some(PathBuf::from("/w/wt1.app/bin/puma"));
        assert_eq!(named(&server, &HashMap::from([(10, vec![3001, 3002])])), "puma (pid 10, :3001, :3002)");
        assert_eq!(named(&server, &HashMap::new()), "puma (pid 10)");
    }

    #[test]
    fn the_table_reads_this_machines_processes_with_this_one_among_them() {
        if !Path::new("/proc").is_dir() {
            return;
        }
        let all = table(Path::new("/proc")).unwrap();
        let me = all.iter().find(|process| process.pid == std::process::id()).expect("this test's own process");
        assert_eq!(me.cwd.as_deref(), std::env::current_dir().ok().as_deref());
        assert!(me_and_above(&all).contains(&me.parent));
    }

    // A real program left in a folder, orphaned as a daemon is; dropping it kills what a test left running.
    pub(crate) struct Detached {
        pub(crate) pid: u32,
        started: u64,
    }

    pub(crate) fn detached_in(folder: &Path) -> Detached {
        let out = std::process::Command::new("sh").args(["-c", "setsid sleep 600 </dev/null >/dev/null 2>&1 & echo $!"]).current_dir(folder).output().unwrap();
        let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let started = table(Path::new("/proc")).unwrap().into_iter().find(|process| process.pid == pid).map_or(0, |process| process.started);
        Detached { pid, started }
    }

    impl Detached {
        fn running(&self) -> bool {
            the_same(Path::new("/proc"), &Process { pid: self.pid, started: self.started, ..process(self.pid, 0, "") })
        }

        pub(crate) fn gone(&self) -> bool {
            let until = Instant::now() + Duration::from_secs(5);
            while self.running() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            !self.running()
        }
    }

    impl Drop for Detached {
        fn drop(&mut self) {
            if self.running() {
                // SAFETY: the pid this test started, its start time checked a moment ago.
                unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
            }
        }
    }

    #[test]
    fn a_sweep_stops_a_real_detached_process_in_the_folder_and_names_it() {
        if !Path::new("/proc").is_dir() {
            return;
        }
        let folder = std::env::temp_dir().join(format!("kebbie-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let child = detached_in(&folder);
        let line = stop_in(Path::new("/proc"), &folder, &folder.join("no-tmp"), &HashSet::new()).unwrap();
        assert!(child.gone(), "the sleep in the folder is stopped");
        assert_eq!(line, format!("stopped 1 program: sleep (pid {})", child.pid));
        std::fs::remove_dir_all(folder).unwrap();
    }
}

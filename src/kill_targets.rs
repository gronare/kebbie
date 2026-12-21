pub const PROGRAMS: [&str; 3] = ["kill", "pkill", "killall"];

const OWN: [&str; 4] = ["kebbie", "herdr", "claude", "codex"];

// ps on Linux cuts a program's name to this length.
const NAME_CUT: usize = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub args: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Pid(u32),
    Name { text: String, any_case: bool },
    Pattern { text: String, full: bool, any_case: bool },
}

// What a kill command aims at; Unread when its words do not say it outright, as with a variable, a job, a process group or a list from a pipe.
#[derive(Clone, Debug, PartialEq)]
pub enum Aim {
    At(Vec<Target>),
    Unread,
}

#[derive(Debug, PartialEq)]
pub enum Hit {
    Own { name: String, pid: Option<u32> },
    Unread,
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn signal(flag: &str) -> bool {
    let name = flag.trim_start_matches('-');
    name.chars().all(|character| character.is_ascii_digit()) || (name.len() > 1 && name.chars().all(|character| character.is_ascii_uppercase() || character.is_ascii_digit()))
}

fn at(targets: Vec<Target>) -> Aim {
    if targets.is_empty() { Aim::Unread } else { Aim::At(targets) }
}

fn kill_aim(words: &[&str]) -> Option<Aim> {
    let rest = match words {
        ["-0" | "-l" | "-L" | "--list" | "--table", ..] | ["-s" | "-n" | "--signal", "0", ..] => return None,
        ["-s" | "-n" | "--signal", _, rest @ ..] => rest,
        [first, rest @ ..] if first.starts_with('-') && *first != "--" => rest,
        _ => words,
    };
    let rest = rest.strip_prefix(&["--"]).unwrap_or(rest);
    let pids: Option<Vec<Target>> = rest.iter().map(|word| word.parse().ok().filter(|pid| *pid > 0 && !word.starts_with('+')).map(Target::Pid)).collect();
    Some(pids.map_or(Aim::Unread, at))
}

fn killall_aim(words: &[&str]) -> Option<Aim> {
    let mut any_case = false;
    let mut names = Vec::new();
    for word in words {
        match *word {
            "-0" | "-l" | "--list" => return None,
            "--" | "--exact" | "--interactive" | "--quiet" | "--verbose" | "--wait" | "--signal" => {}
            "--ignore-case" => any_case = true,
            flag if flag.starts_with("--") => return Some(Aim::Unread),
            flag if flag.starts_with('-') && signal(flag) => {}
            // -s takes a signal on Linux and none on macOS, so the word after it is read as a name too.
            flag if flag.starts_with('-') && flag[1..].chars().all(|letter| "eiIqsvwz".contains(letter)) => any_case |= flag.contains('I'),
            flag if flag.starts_with('-') => return Some(Aim::Unread),
            name if !name.is_empty() && name.chars().all(|character| character.is_alphanumeric() || "._-+@:/ ".contains(character)) => names.push(name),
            _ => return Some(Aim::Unread),
        }
    }
    Some(at(names.into_iter().map(|name| Target::Name { text: base(name).to_string(), any_case }).collect()))
}

fn pkill_aim(words: &[&str]) -> Option<Aim> {
    let (mut full, mut any_case) = (false, false);
    let mut patterns = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match *word {
            "-0" => return None,
            "--signal" => if words.next() == Some(&"0") { return None },
            "--" | "--exact" | "--newest" | "--oldest" | "--echo" => {}
            "--full" => full = true,
            "--ignore-case" => any_case = true,
            flag if flag.starts_with("--signal=") => {}
            flag if flag.starts_with("--") => return Some(Aim::Unread),
            flag if flag.starts_with('-') && signal(flag) => {}
            flag if flag.starts_with('-') && flag[1..].chars().all(|letter| "efilnox".contains(letter)) => {
                full |= flag.contains('f');
                any_case |= flag.contains('i');
            }
            flag if flag.starts_with('-') => return Some(Aim::Unread),
            pattern if !pattern.is_empty() && pattern.chars().all(|character| character.is_alphanumeric() || "._-@:/= ".contains(character)) => patterns.push(pattern),
            _ => return Some(Aim::Unread),
        }
    }
    Some(at(patterns.into_iter().map(|text| Target::Pattern { text: text.to_string(), full, any_case }).collect()))
}

// None when the command only looks, as kill -0 does; fed is a command whose targets come from a pipe, as under xargs.
pub fn aim(program: &str, words: &[&str], fed: bool) -> Option<Aim> {
    let aim = match program {
        "kill" => kill_aim(words),
        "killall" => killall_aim(words),
        _ => pkill_aim(words),
    }?;
    Some(if fed { Aim::Unread } else { aim })
}

fn same(name: &str, text: &str, any_case: bool) -> bool {
    let equal = |text: &str| if any_case { name.to_lowercase() == text.to_lowercase() } else { name == text };
    equal(text) || (name.chars().count() == NAME_CUT && equal(&text.chars().take(NAME_CUT).collect::<String>()))
}

// A dot stands for any character, as in the regular expression pkill reads it as.
fn found_in(line: &str, text: &str, any_case: bool) -> bool {
    let letters = |text: &str| if any_case { text.to_lowercase() } else { text.to_string() }.chars().collect::<Vec<char>>();
    let (line, text) = (letters(line), letters(text));
    line.windows(text.len()).any(|part| part.iter().zip(&text).all(|(have, want)| have == want || *want == '.'))
}

impl Target {
    fn takes(&self, process: &Process) -> bool {
        let started_as = base(process.args.split_whitespace().next().unwrap_or_default());
        match self {
            Target::Pid(pid) => process.pid == *pid,
            Target::Name { text, any_case } => same(base(&process.name), text, *any_case) || same(started_as, text, *any_case),
            Target::Pattern { text, full, any_case } => found_in(base(&process.name), text, *any_case) || found_in(started_as, text, *any_case) || (*full && found_in(&process.args, text, *any_case)),
        }
    }

    // One of kebbie's own programs named outright, refused also when none runs at this moment.
    fn names_own(&self) -> Option<&'static str> {
        OWN.into_iter().find(|own| match self {
            Target::Pid(_) => false,
            Target::Name { text, any_case } => same(own, text, *any_case),
            Target::Pattern { text, any_case, .. } => found_in(own, text, *any_case) || text.split_whitespace().any(|word| base(word) == *own),
        })
    }
}

fn own(process: &Process) -> bool {
    let program = base(process.args.split_whitespace().next().unwrap_or_default());
    OWN.contains(&program) || OWN.contains(&base(&process.name)) || crate::permit::is_agent(&process.args)
        || process.args.split_whitespace().any(|word| word.split('/').any(|part| ["kebbie", "herdr"].contains(&part)))
}

fn above(process: &Process, all: &[Process]) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut parent = process.parent;
    while let Some(next) = all.iter().find(|other| other.pid == parent).filter(|next| next.pid != process.pid && !chain.contains(&next.pid)) {
        chain.push(next.pid);
        parent = next.parent;
    }
    chain
}

// The first process of kebbie's the command ends: one of its programs, an agent, what runs under those (every pane's shell runs under herdr), or what those run under.
pub fn hit(aim: &Aim, all: Option<&[Process]>) -> Option<Hit> {
    let Aim::At(targets) = aim else { return Some(Hit::Unread) };
    if let Some(name) = targets.iter().find_map(Target::names_own) {
        return Some(Hit::Own { name: name.to_string(), pid: None });
    }
    let Some(all) = all else { return Some(Hit::Unread) };
    if targets.iter().any(|target| matches!(target, Target::Pid(pid) if !all.iter().any(|process| process.pid == *pid))) {
        return Some(Hit::Unread);
    }
    let owned: Vec<&Process> = all.iter().filter(|process| own(process)).collect();
    let holds_own: std::collections::HashSet<u32> = owned.iter().flat_map(|process| above(process, all)).collect();
    all.iter().filter(|process| targets.iter().any(|target| target.takes(process)))
        .find(|process| holds_own.contains(&process.pid) || own(process) || above(process, all).iter().any(|pid| owned.iter().any(|process| process.pid == *pid)))
        .map(|process| Hit::Own { name: base(&process.name).to_string(), pid: Some(process.pid) })
}

fn read(table: &str, names: &str) -> Vec<Process> {
    let names: std::collections::HashMap<u32, &str> = names.lines().filter_map(|line| {
        let (pid, name) = line.trim().split_once(' ')?;
        Some((pid.parse().ok()?, name.trim()))
    }).collect();
    crate::permit::processes(table).into_iter().map(|(pid, parent, args)| {
        let name = names.get(&pid).map_or_else(|| args.split_whitespace().next().unwrap_or_default().to_string(), |name| name.to_string());
        Process { pid, parent, name, args }
    }).collect()
}

// The processes on this machine, read from ps, which macOS has where it has no /proc; None when ps does not answer.
pub fn processes() -> Option<Vec<Process>> {
    let table = crate::permit::process_table().ok()?;
    let names = crate::sh::run(crate::permit::PS, &["-A", "-o", "pid=,comm="], None).ok()?;
    let all = read(&table, &names);
    (!all.is_empty()).then_some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "    1     0 /sbin/launchd
  300     1 /Library/Developer/CoreSimulator/Profiles/com.apple.CoreSimulator.CoreSimulatorService
  310     1 /usr/local/bin/node /home/ada/shop/server.js
  400     1 /home/ada/.local/bin/herdr server
  410   400 /bin/zsh
  420   410 claude --settings /home/ada/.local/state/kebbie/roles/lead.settings.json
  430   400 -zsh
  440   430 ruby bin/rails server
  500     1 /home/ada/.local/share/kebbie/current/target/release/kebbie keeper
  510   500 git fetch origin
  520     1 node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js -p
  600     1 /Applications/iTerm.app/Contents/MacOS/iTerm2
  610   600 /home/ada/.local/bin/herdr
  700     1 /usr/bin/python3 /home/ada/shop/worker.py
";
    const NAMES: &str = "    1 /sbin/launchd\n  300 com.apple.CoreSimulator.CoreSimulatorService\n  310 node\n  400 herdr\n  410 zsh\n  420 claude\n  430 zsh\n  440 ruby\n  500 kebbie\n  510 git\n  520 node\n  600 /Applications/iTerm.app/Contents/MacOS/iTerm2\n  610 herdr\n  700 python3\n";

    fn ends(command: &str) -> Option<Hit> {
        let words: Vec<&str> = command.split_whitespace().collect();
        hit(&aim(words[0], &words[1..], false)?, Some(&read(TABLE, NAMES)))
    }

    fn own_pid(command: &str) -> Option<u32> {
        match ends(command) {
            Some(Hit::Own { pid, .. }) => pid,
            other => panic!("{command}: {other:?}"),
        }
    }

    #[test]
    fn a_process_kebbie_does_not_run_is_free_to_end() {
        for command in [
            "killall com.apple.CoreSimulator.CoreSimulatorService", "killall -9 -v com.apple.CoreSimulator.CoreSimulatorService", "killall -s KILL Simulator",
            "pkill -f CoreSimulatorService", "pkill -9 -x python3", "pkill -f shop/server.js", "pkill --signal TERM -f worker.py",
            "kill 300", "kill -9 300 700", "kill -s TERM 310", "kill -- 310", "killall NotRunning",
        ] {
            assert_eq!(ends(command), None, "{command}");
        }
    }

    #[test]
    fn a_process_kebbie_runs_is_held_however_it_is_named() {
        for (command, pid) in [
            ("kill 410", 410), ("kill -9 300 420", 420), ("kill 440", 440), ("kill 500", 500), ("kill 510", 510), ("kill 600", 600), ("kill 1", 1),
            ("killall ruby", 440), ("killall -9 zsh", 410), ("killall -I RUBY", 440), ("killall node", 520), ("killall iTerm2", 600),
            ("pkill rub", 440), ("pkill -f rails.server", 440), ("pkill -if BIN/RAILS", 440), ("pkill node", 520), ("pkill -f lead.settings.json", 420),
        ] {
            assert_eq!(own_pid(command), Some(pid), "{command}");
        }
        for command in ["killall herdr", "killall kebbie", "pkill claude", "pkill cla", "pkill -f codex", "killall /usr/local/bin/herdr"] {
            assert_eq!(own_pid(command), None, "{command} is held by its name alone");
        }
    }

    #[test]
    fn a_target_kebbie_cannot_read_is_held() {
        for command in ["kill", "kill $PID", "kill %1", "kill -- -300", "kill -9 -1", "kill 0", "kill 99999", "killall", "killall $NAME", "killall -u ada", "killall -r Core.*", "killall {herdr,x}", "pkill", "pkill -P 400", "pkill -u ada", "pkill -v node", "pkill her[d]r", "pkill -f `cat"] {
            assert_eq!(ends(command), Some(Hit::Unread), "{command}");
        }
        assert_eq!(aim("killall", &["Simulator"], true), Some(Aim::Unread), "a pipe adds targets of its own");
        assert_eq!(hit(&aim("kill", &["300"], false).unwrap(), None), Some(Hit::Unread), "no process table, no proof");
    }

    #[test]
    fn a_command_that_only_looks_has_no_aim() {
        for command in ["kill -0 420", "kill -s 0 420", "kill -l", "killall -0 herdr", "killall -l", "pkill -0 claude", "pkill --signal 0 claude"] {
            let words: Vec<&str> = command.split_whitespace().collect();
            assert_eq!(aim(words[0], &words[1..], false), None, "{command}");
        }
    }

    #[test]
    fn a_name_ps_cut_short_still_counts() {
        let all = read("  1 0 init\n 400 1 herdr server\n 450 400 /opt/a-long-program-name serve\n", "  1 init\n 400 herdr\n 450 a-long-program-\n");
        let cut = vec![Process { args: "[x]".to_string(), ..all[2].clone() }, all[1].clone()];
        assert_eq!(hit(&Aim::At(vec![Target::Name { text: "a-long-program-name".to_string(), any_case: false }]), Some(&cut)), Some(Hit::Own { name: "a-long-program-".to_string(), pid: Some(450) }));
    }
}

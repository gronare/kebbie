use std::path::Path;

use crate::kube_guard::Cluster;

// What kebbie answers when Codex is about to ask for approval: Ask leaves it to Codex's own reviewer in auto mode and to the user in every other.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Deny(String),
    Ask,
}

// The task an approval comes from: how it names kebbie, and whether its sandbox runs git that Codex has not yet been sent back into it with.
pub struct Place<'a> {
    pub kebbie: &'a [String],
    pub git_inside: bool,
}

const SANDBOXED_GIT: [&str; 21] = ["add", "am", "branch", "cherry-pick", "commit", "diff", "log", "ls-files", "merge", "mv", "rebase", "reset", "restore", "revert", "rm", "show", "stash", "status", "switch", "tag", "update-ref"];
const GIT_INSIDE: &str = "kebbie's sandbox lets git write this worktree's commits, index and refs, so this needs no approval: run it again as it is, without asking to leave the sandbox. If it fails there, ask for the same command again with the error as the reason, and it goes on to the user.";
// The vault tools a task keeps its note with; one that deletes, moves or closes a note stays with the user.
const VAULT_TOOLS: [&str; 14] = ["search", "read_file", "context", "changes", "template", "rules", "backlog", "list_files", "whoami", "write_file", "append_file", "backlog_add", "set_status", "log_append"];
const VAULT: &str = "mcp__vault__";

pub fn judge_tool(tool: &str) -> Verdict {
    if tool.strip_prefix(VAULT).is_some_and(|name| VAULT_TOOLS.contains(&name)) { Verdict::Allow } else { Verdict::Ask }
}

// An approved command runs outside every sandbox with nobody reading it, so Allow takes only a line kebbie reads in full, whose every command does no harm whatever arguments it has.
pub fn judge(line: &str, cwd: Option<&Path>, cluster: Cluster, place: &Place) -> Verdict {
    if let Some(reason) = crate::push_guard::refusal(line, cwd, cluster, super::Agent::Codex) {
        return Verdict::Deny(reason);
    }
    let commands = crate::push_guard::simple_commands(line);
    if let Some(reserved) = commands.iter().find_map(|command| reserved(&command.words, place.kebbie)) {
        return Verdict::Deny(format!("kebbie {reserved} is the user's, and kebbie refuses it to a task: say what you need with kebbie ask, or in your report."));
    }
    let git = |words: &[String]| words.first().is_some_and(|first| first == "git") && words.get(1).is_some_and(|verb| SANDBOXED_GIT.contains(&verb.as_str()));
    if place.git_inside && !commands.is_empty() && commands.iter().all(|command| command.before.is_empty() && command.redirects.is_empty() && git(&command.words)) {
        return Verdict::Deny(GIT_INSIDE.to_string());
    }
    let allowed = read(line).is_some_and(|commands| commands.iter().all(|words| harmless(words, place)));
    if allowed { Verdict::Allow } else { Verdict::Ask }
}

fn names(words: &[String], command: &str) -> bool {
    command.split(' ').enumerate().all(|(at, word)| words.get(at + 1).is_some_and(|given| given == word))
}

fn reserved(words: &[String], forms: &[String]) -> Option<&'static str> {
    let program = words.first()?;
    let kebbie = forms.contains(program) || Path::new(program).file_name().is_some_and(|name| name == "kebbie");
    crate::permit::USER_ONLY.into_iter().filter(|_| kebbie).find(|command| names(words, command))
}

// The words of each command on a line, or None for anything the shell expands, redirects or nests, but $?; a redirect to /dev/null or to the other stream is left out.
fn read(line: &str) -> Option<Vec<Vec<String>>> {
    let mut found: Vec<Vec<String>> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut rest = line;
    while let Some(character) = rest.chars().next() {
        let after = &rest[character.len_utf8()..];
        match character {
            ' ' | '\t' => {
                found.last_mut()?.extend(word.take());
                rest = after;
            }
            '\'' => {
                let (text, next) = after.split_once('\'')?;
                word.get_or_insert_default().push_str(text);
                rest = next;
            }
            '"' => {
                let (text, next) = after.split_once('"')?;
                if text.contains(['`', '\\', '!']) || text.replace("$?", "").contains('$') {
                    return None;
                }
                word.get_or_insert_default().push_str(text);
                rest = next;
            }
            '|' | '&' | ';' => {
                rest = match (character, after.chars().next()) {
                    ('|', Some('|')) | ('&', Some('&')) => &after[1..],
                    ('|', Some('&')) | ('&', _) => return None,
                    _ => after,
                };
                found.last_mut()?.extend(word.take());
                found.push(Vec::new());
            }
            '>' => {
                if word.take_if(|word| matches!(word.as_str(), "1" | "2")).is_none() && word.is_some() {
                    return None;
                }
                rest = redirected(after)?;
            }
            '$' => {
                rest = after.strip_prefix('?')?;
                word.get_or_insert_default().push_str("$?");
            }
            '`' | '\\' | '<' | '(' | ')' | '{' | '}' | '*' | '?' | '[' | ']' | '!' | '#' | '~' | '^' | '\n' | '\r' => return None,
            _ => {
                word.get_or_insert_default().push(character);
                rest = after;
            }
        }
    }
    found.last_mut()?.extend(word);
    found.iter().all(|words| !words.is_empty()).then_some(found)
}

// What follows a redirect to another stream or /dev/null; one to a file can follow a link out of the sandbox.
fn redirected(after: &str) -> Option<&str> {
    let rest = ["&1", "&2"].iter().find_map(|stream| after.strip_prefix(stream)).or_else(|| after.trim_start_matches(' ').strip_prefix("/dev/null"))?;
    ends(rest).then_some(rest)
}

fn ends(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with([' ', ';', '|', '&'])
}

fn harmless(words: &[String], place: &Place) -> bool {
    let Some((program, arguments)) = words.split_first() else { return false };
    if place.kebbie.contains(program) {
        return crate::sandbox::TASK_COMMANDS.iter().any(|command| names(words, command));
    }
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match program.as_str() {
        "ls" | "stat" | "du" | "df" | "free" | "uptime" | "nproc" | "uname" | "whoami" | "id" | "pwd" | "which" | "pgrep" | "echo" | "true" | "tr" => true,
        "date" => arguments.iter().all(|word| word.starts_with('+')),
        "ss" => arguments.iter().all(|word| !word.starts_with('-') || letters(word, "tulnpaxHw46")),
        "lsof" => arguments.iter().all(|word| ["-i", "-P", "-n", "-t", "-nP", "-Pn", "-sTCP:LISTEN"].contains(word) || word.strip_prefix("-i").unwrap_or(word).chars().all(|character| character.is_ascii_alphanumeric() || character == ':')),
        "ps" => lists_processes(&arguments),
        "herdr" => matches!(arguments[..], ["pane" | "tab" | "workspace" | "agent", "list"]),
        "grep" => reads_only_stdin(&arguments, "EFGPivwxcnoqshab", "ABCme", true),
        "head" | "tail" => reads_only_stdin(&arguments, "0123456789qv", "nc", false),
        "wc" => reads_only_stdin(&arguments, "clmwL", "", false),
        "cut" => reads_only_stdin(&arguments, "s", "dfcb", false),
        "sort" => reads_only_stdin(&arguments, "bdfghiMnRrVu", "kt", false),
        "uniq" => reads_only_stdin(&arguments, "cdiu", "", false),
        _ => false,
    }
}

fn letters(word: &str, known: &str) -> bool {
    word.strip_prefix('-').is_some_and(|flags| !flags.is_empty() && flags.chars().all(|flag| known.contains(flag)))
}

// ps prints each process's environment, keys included, for a BSD e and for some -o columns.
fn lists_processes(arguments: &[&str]) -> bool {
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let fine = match *word {
            "aux" | "ax" | "-e" | "-f" | "-ef" | "-A" | "-a" | "-w" | "-ww" => true,
            "-p" | "-u" => words.next().is_some_and(|value| value.chars().all(|character| character.is_ascii_alphanumeric() || ",_-".contains(character))),
            "-o" => words.next().is_some_and(|value| value.split(',').all(|column| ["pid", "ppid", "pgid", "user", "stat", "etime", "time", "pcpu", "pmem", "rss", "comm", "args", "command", "cmd"].contains(&column.trim_end_matches('=')))),
            _ => false,
        };
        if !fine {
            return false;
        }
    }
    true
}

// A filter on a pipe names no file, since a file outside the sandbox can be one the sandbox keeps from the task, by its own name or a link's.
fn reads_only_stdin(arguments: &[&str], flags: &str, valued: &str, pattern: bool) -> bool {
    let mut wants_pattern = pattern;
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        if let Some(given) = word.strip_prefix('-').filter(|given| !given.is_empty()) {
            let at = given.find(|flag| !flags.contains(flag));
            if let Some(at) = at {
                let (flag, value) = given[at..].split_at(given[at..].chars().next().map_or(0, char::len_utf8));
                if !valued.contains(flag) || value.is_empty() && words.next().is_none() {
                    return false;
                }
                wants_pattern &= flag != "e";
            }
        } else if wants_pattern {
            wants_pattern = false;
        } else {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(line: &str, git_inside: bool) -> Verdict {
        let kebbie = ["/opt/kebbie".to_string(), "kebbie".to_string()];
        judge(line, None, Cluster::None, &Place { kebbie: &kebbie, git_inside })
    }

    #[test]
    fn a_command_that_harms_nothing_is_approved_without_the_user() {
        for line in [
            "ls /home/ada/.cargo/bin | head -1", "ss -ltnp | grep -Ei 'kebbie|herdr|node' | cut -c 1-160", "ps aux | grep -v grep | sort -k 3 -rn | head -n 5", "ps -o pid,args -p 412", "herdr tab list | grep -i -C3 'openspec'",
            "lsof -nP -iTCP:3000 -sTCP:LISTEN", "pgrep -fl puma; df -h 2>/dev/null", "ls /opt 2>&1; echo \"exit $?\"", "kebbie report --state blocked --next nothing 'Waits on the lead; \"$(x)\" is text'", "/opt/kebbie tell lead 'two\nlines'", "kebbie review --show",
        ] {
            assert_eq!(said(line, true), Verdict::Allow, "{line}");
            assert_eq!(said(line, false), Verdict::Allow, "{line}");
        }
    }

    #[test]
    fn what_kebbie_reserves_for_the_user_is_refused_without_asking_them() {
        for line in ["git push origin HEAD", "sh -c 'git push'", "kebbie push", "cd /x && /opt/kebbie approve search", "env A=b /else/where/kebbie review --run x", "sh -c 'kebbie ci dismiss'", "herdr pane run p_1 ls", "ls; kebbie setup codex"] {
            assert!(matches!(said(line, true), Verdict::Deny(_)) && matches!(said(line, false), Verdict::Deny(_)), "{line}: {:?}", said(line, true));
        }
    }

    #[test]
    fn git_the_sandbox_already_runs_is_sent_back_into_it() {
        for line in ["git status", "git add a.rs && git commit -m 'Say why'", "git rebase main"] {
            assert_eq!(said(line, true), Verdict::Deny(GIT_INSIDE.to_string()), "{line}");
            assert_eq!(said(line, false), Verdict::Ask, "asked again, or unsandboxed, it is the user's: {line}");
        }
        for line in ["git -C /src/other commit -m x", "git fetch", "git config core.hooksPath x", "git commit -m x && npm ci"] {
            assert_eq!(said(line, true), Verdict::Ask, "{line}");
        }
    }

    #[test]
    fn what_kebbie_cannot_read_in_full_or_that_can_do_harm_stays_the_users() {
        for line in [
            "", "ls;", "ls & rm x", "rm -rf /home/ada/x", "cat /home/ada/.ssh/id_ed25519", "grep . /home/ada/.ssh/id_ed25519", "ls | grep . key", "ls | grep -r .", "ls | grep -f key", "ls | grep -rn x", "ls | sort -o /home/ada/.bashrc", "ls | sort --compress-program=sh",
            "ls | head key", "ls | wc --files0-from=key", "ls | uniq - /home/ada/.bashrc", "ls > /home/ada/.bashrc", "ls >/dev/nullx", "ls > $TMPDIR/../x", "ls > \"$TMPDIR/a/b\"", "echo $HOME", "echo \"$HOME\"", "echo $(id)", "echo `id`", "echo \"$(id)\"", "echo \"$?$(id)\"", "ls {a,b}", "ls *",
            "ls\nrm x", "ls |& sh", "ls | sh", "ls | xargs rm", "ls <(id)", "A=b ls", "env ls", "sudo ls", "./ls", "/tmp/ls", "ls \\; rm", "ps auxe", "ps aux e", "ps -eo environ", "ps -E", "ss -K dport = 22", "ss -D /home/ada/x", "date -s tomorrow",
            "herdr pane read p_1", "herdr pane close p_1", "kebbie", "kebbie docs x", "/else/where/kebbie report x", "./kebbie report x", "kebbie report \"$(cat key)\"", "npm ci", "curl https://example.com", "ssh box ls", "awk 'BEGIN{system(\"id\")}'", "sed -n 1e x", "python3 -c 1", "find / -delete", "tee x",
            "ls 'unclosed", "ls \"unclosed", "cargo test", "cargo test > $TMPDIR/t.log 2>&1; echo exit $?", "ls > $TMPDIR/x", "ls | grep x $TMPDIR/t.log",
        ] {
            assert_eq!(said(line, true), Verdict::Ask, "{line:?}");
            assert_eq!(said(line, false), Verdict::Ask, "{line:?}");
        }
    }

    #[test]
    fn a_codex_task_keeps_its_note_without_asking_and_deletes_none() {
        for tool in ["mcp__vault__search", "mcp__vault__read_file", "mcp__vault__append_file", "mcp__vault__write_file"] {
            assert_eq!(judge_tool(tool), Verdict::Allow, "{tool}");
        }
        for tool in ["mcp__vault__delete_file", "mcp__vault__move_file", "mcp__vault__close", "mcp__vaulted__search", "mcp__github__search", "apply_patch"] {
            assert_eq!(judge_tool(tool), Verdict::Ask, "{tool}");
        }
    }
}

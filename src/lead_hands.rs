use std::path::Path;

use crate::hooks::Payload;
use crate::kill_targets::{Aim, Hit, Process};

// The variable a hands-on command carries the user's own words in, when they asked for that act in this turn.
pub const ASKED: &str = "KEBBIE_USER_ASKED";

const HERDR_GROUPS: [&str; 6] = ["pane", "agent", "workspace", "tab", "session", "server"];

const HERDR_LOOKS: [&str; 12] = ["list", "get", "current", "read", "layout", "process-info", "neighbor", "edges", "explain", "wait", "wait-output", "help"];

const WRAPPERS: [&str; 17] = ["timeout", "nohup", "env", "command", "exec", "sudo", "xargs", "do", "then", "else", "if", "elif", "while", "until", "!", "{", "time"];

const SHELLS: [&str; 4] = ["bash", "sh", "zsh", "dash"];

const HERDR_VALUED: [&str; 4] = ["--session", "--machine", "--remote", "--socket"];

#[derive(Debug, PartialEq)]
pub struct HandsOn {
    pub act: String,
    pub kills: Option<Aim>,
    pub asked: Option<String>,
}

enum Runs {
    Act(String, Option<Aim>),
    Script(String),
}

fn program(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    (!name.is_empty() && name.chars().all(|character| character.is_ascii_alphanumeric() || character == '_')).then_some((name, value))
}

fn wrapper_option(word: &str) -> bool {
    word.starts_with('-') || assignment(word).is_some() || word.chars().all(|character| character.is_ascii_digit() || character == '.' || character == 's')
}

// What a simple command runs: an act on herdr's panes and sessions or on a process by hand, or a script a shell or eval runs; reading them is no act.
fn runs(words: &[String]) -> Option<Runs> {
    let mut rest = words.iter().map(String::as_str).skip_while(|word| assignment(word).is_some()).peekable();
    let mut fed = false;
    while let Some(wrapper) = rest.next_if(|word| WRAPPERS.contains(&program(word))) {
        fed |= program(wrapper) == "xargs";
        while rest.peek().is_some_and(|word| wrapper_option(word)) {
            rest.next();
        }
    }
    let first = program(rest.next()?);
    if first == "eval" {
        return Some(Runs::Script(rest.collect::<Vec<_>>().join(" ")));
    }
    if SHELLS.contains(&first) {
        return rest.skip_while(|word| *word != "-c" && !(word.starts_with('-') && !word.starts_with("--") && word.ends_with('c'))).nth(1).map(|script| Runs::Script(script.to_string()));
    }
    if crate::kill_targets::PROGRAMS.contains(&first) {
        return crate::kill_targets::aim(first, &rest.collect::<Vec<_>>(), fed).map(|aim| Runs::Act(first.to_string(), Some(aim)));
    }
    if first != "herdr" {
        return None;
    }
    let mut group = None;
    while let Some(word) = rest.next() {
        if HERDR_VALUED.contains(&word) {
            rest.next();
        } else if !word.starts_with('-') {
            group = Some(word);
            break;
        }
    }
    let group = group.filter(|group| HERDR_GROUPS.contains(group))?;
    match rest.find(|word| !word.starts_with('-')) {
        Some(verb) if !HERDR_LOOKS.contains(&verb) => Some(Runs::Act(format!("herdr {group} {verb}"), None)),
        _ => None,
    }
}

pub fn hands_on(command: &str) -> Vec<HandsOn> {
    crate::shell_write::commands(command).iter().flat_map(|words| {
        let asked = words.iter().map_while(|word| assignment(word)).find(|(name, _)| *name == ASKED).map(|(_, value)| value.to_string());
        match runs(words) {
            Some(Runs::Act(act, kills)) => vec![HandsOn { act, kills, asked }],
            Some(Runs::Script(script)) => hands_on(&script),
            None => Vec::new(),
        }
    }).collect()
}

fn refusal(act: &str, hit: Option<&Hit>, watcher: bool) -> String {
    let ends = match hit {
        Some(Hit::Own { name, pid }) => format!(" It would end {name}{}, which kebbie runs or which holds what kebbie runs.", pid.map(|pid| format!(" (pid {pid})")).unwrap_or_default()),
        Some(Hit::Unread) => " kebbie cannot read from this command which running processes it ends, so it counts them as its own; a process kebbie does not run goes through once you name it by its pid or its plain name.".to_string(),
        None => String::new(),
    };
    let take = if watcher { "report it now with kebbie fault \"<the user's words, verbatim>\", which starts its fix task," } else { "start the task that fixes it now, or, when kebbie's repo is not among kebbie areas, save it with kebbie issue add," };
    format!("kebbie refuses `{act}` by hand until you have taken the cause in this turn: a pane, a session or a process kebbie runs is repaired in kebbie's code, and the user hears of that fix first.{ends} When something is wrong in kebbie, {take} and open your reply with that line, naming the fix. Only then repair the live case by hand, when that is cheap and safe, and say it is a stopgap, never the fix. When the user asked in this turn's message for exactly this act, prefix the command with {ASKED}='<their words asking for it, verbatim>' instead. Otherwise leave it as it is and tell the user what you would change.")
}

// The lead's Bash command, refused while it repairs herdr or a process by hand before the cause is taken in this turn, unless the user's own words in this turn ask for that act.
pub fn answer_in(state: &Path, payload: &Payload, now: u64, watcher: bool) -> Option<String> {
    answer_among(state, payload, now, watcher, &crate::kill_targets::processes)
}

fn answer_among(state: &Path, payload: &Payload, now: u64, watcher: bool, processes: &dyn Fn() -> Option<Vec<Process>>) -> Option<String> {
    let acts = hands_on(payload.command()?);
    if acts.is_empty() || crate::word::cause_taken_in(state, now) {
        return None;
    }
    let running = acts.iter().any(|hands| hands.kills.is_some()).then(processes).flatten();
    acts.iter().find_map(|hands| {
        let hit = match &hands.kills {
            Some(aim) => Some(crate::kill_targets::hit(aim, running.as_deref())?),
            None => None,
        };
        let asked = hands.asked.as_deref().is_some_and(|asked| crate::word::quoted_in(state, asked, &hands.act, now));
        (!asked).then(|| refusal(&hands.act, hit.as_ref(), watcher))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word::{Source, Word};
    use serde_json::json;

    fn state(name: &str) -> std::path::PathBuf {
        let state = crate::sh::test_dir(name);
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        state
    }

    fn bash(command: &str) -> Payload {
        Payload::parse(&json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": command } }).to_string())
    }

    fn event(name: &str, prompt: &str) -> Payload {
        Payload::parse(&json!({ "hook_event_name": name, "prompt": prompt }).to_string())
    }

    const NOW: u64 = 1_000_000;

    fn answer(state: &Path, payload: &Payload, now: u64) -> Option<String> {
        answer_in(state, payload, now, true)
    }

    fn says(state: &Path, prompt: &str) {
        crate::word::grant(state, &Word { text: prompt.to_string(), at: NOW, source: Source::Chat }).unwrap();
    }

    #[test]
    fn the_leads_hand_repairs_from_the_incident_are_refused_until_the_fault_is_reported() {
        let state = state("lead-hands-incident");
        says(&state, "huge error. after update. you started a new lead in the board space. this is so wrong");
        for command in [
            "herdr pane send-text wW:p2 \"/exit\" && herdr pane send-keys wW:p2 Enter; sleep 4; kill -0 2951634 2>/dev/null && echo gone",
            "herdr pane run wW:p2 \"/home/u/.local/share/kebbie/current/target/release/kebbie board\" 2>&1 | tail -1",
            "for w in w3B w55; do herdr workspace close $w >/dev/null 2>&1 && echo closed; done",
            "pkill -f 'claude --resume 19313a42'",
            "kill 2951634",
            "cd /tmp && timeout 5 /usr/local/bin/herdr --session main agent prompt w1:p1 hi",
            "if herdr pane close wW:p2; then echo ok; fi",
            "while true; do herdr pane close wW:p2; done",
            "until herdr pane close wW:p2; do sleep 1; done",
            "echo wW:p2 | xargs -I{} herdr pane close {}",
            "bash -c 'herdr pane close wW:p2'",
            "sh -lc \"pkill -f claude\"",
            "eval herdr pane close wW:p2",
        ] {
            let refused = answer(&state, &bash(command), NOW).unwrap_or_else(|| panic!("{command} went through"));
            assert!(refused.contains("kebbie fault") && refused.contains("open your reply with that line"), "{refused}");
        }
        crate::faults::report_as(&state, &crate::permit::Caller::Lead, "you started a new lead in the board space", NOW).unwrap();
        assert_eq!(answer(&state, &bash("herdr pane send-text wW:p2 /exit"), NOW + 5), None, "once the fault is reported, the stopgap may follow");
        crate::word::answer_in(&state, &crate::permit::Caller::Lead, &event("Stop", ""), NOW * 1000);
        assert!(answer(&state, &bash("herdr pane send-text wW:p2 /exit"), NOW + 10).is_some(), "the next turn takes its own cause first");
    }

    #[test]
    fn starting_the_fix_task_takes_the_cause_and_a_new_prompt_clears_it() {
        let state = state("lead-hands-start");
        crate::word::take_cause(&state, NOW);
        assert_eq!(answer(&state, &bash("herdr pane close w1:p2"), NOW + 1), None);
        crate::word::answer_in(&state, &crate::permit::Caller::Lead, &event("UserPromptSubmit", "and now?"), NOW * 1000 + 2000);
        assert!(answer(&state, &bash("herdr pane close w1:p2"), NOW + 3).is_some());
    }

    #[test]
    fn the_users_own_words_asking_for_the_act_let_it_through() {
        let state = state("lead-hands-asked");
        says(&state, "Please close the empty pane on the right, I don't need it");
        assert_eq!(answer(&state, &bash("KEBBIE_USER_ASKED='close the empty pane on the right' herdr pane close w1:p3"), NOW), None);
        assert!(answer(&state, &bash("KEBBIE_USER_ASKED='close the board pane please' herdr pane close w1:p3"), NOW).is_some(), "words the user never said carry no request");
        assert!(answer(&state, &bash("KEBBIE_USER_ASKED='close' herdr pane close w1:p3"), NOW).is_some(), "one word stands in any prompt");
        assert!(answer(&state, &bash("KEBBIE_USER_ASKED='close the empty pane on the right' herdr pane close w1:p3; pkill claude"), NOW).is_some(), "the words cover only the command they prefix");
        crate::word::clear(&state);
        assert!(answer(&state, &bash("KEBBIE_USER_ASKED='close the empty pane on the right' herdr pane close w1:p3"), NOW).is_some(), "with no word of the user's live, no quote stands");
    }

    #[test]
    fn the_leads_tool_hook_refuses_the_incidents_repair_and_the_role_branch_names_its_unlock() {
        let state = state("lead-hands-hook");
        let home = state.join("home");
        let input = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": "herdr pane send-text wW:p2 \"/exit\" && herdr pane send-keys wW:p2 Enter" }, "cwd": "/" }).to_string();
        let lead = crate::lead::tool_answer_on(Some(&home), &crate::permit::Caller::Lead, Some(&state), &input, NOW, true);
        assert!(lead.contains("\"deny\"") && lead.contains("kebbie fault"), "{lead}");
        let own = crate::lead::tool_answer_on(Some(&home), &crate::permit::Caller::Lead, Some(&state), &input, NOW, false);
        assert!(own.contains("start the task that fixes it") && own.contains("kebbie issue add") && !own.contains("kebbie fault"), "without the watcher, kebbie fault does not exist: {own}");
        assert_eq!(crate::lead::tool_answer_on(Some(&home), &crate::permit::Caller::Task("x@app".to_string()), Some(&state), &input, NOW, true), "", "a task's own hooks guard a task");
    }

    #[test]
    fn a_quote_from_the_complaint_itself_passes_so_the_order_there_rests_on_the_lead() {
        let state = state("lead-hands-complaint");
        says(&state, "huge error. after update. you started a new lead in the board space. this is so wrong");
        assert_eq!(answer(&state, &bash("KEBBIE_USER_ASKED='you started a new' herdr pane send-text wW:p2 /exit"), NOW), None);
    }

    #[test]
    fn the_leads_settings_send_its_bash_through_the_hook_that_holds_the_barrier() {
        let settings: serde_json::Value = serde_json::from_str(&crate::lead::settings_for("/k", false)).unwrap();
        let routed = settings["hooks"]["PreToolUse"].as_array().unwrap().iter().any(|entry| entry["matcher"].as_str().is_some_and(|matcher| matcher.split('|').any(|tool| tool == "Bash")) && entry["hooks"][0]["command"].as_str().is_some_and(|command| command.ends_with("hook lead-memory")));
        assert!(routed, "{settings}");
    }

    #[test]
    fn the_leads_tool_hook_lets_a_killall_of_the_simulator_service_through() {
        let state = state("lead-hands-simulator");
        for command in ["killall com.apple.CoreSimulator.CoreSimulatorService", "killall -9 com.apple.CoreSimulator.CoreSimulatorService"] {
            let input = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": command }, "cwd": "/" }).to_string();
            assert_eq!(crate::lead::tool_answer_on(Some(&state.join("home")), &crate::permit::Caller::Lead, Some(&state), &input, NOW, true), "", "{command}");
        }
    }

    #[test]
    fn a_kill_is_refused_only_when_it_reaches_what_kebbie_runs() {
        let state = state("lead-hands-targets");
        let process = |pid, parent, args: &str| Process { pid, parent, name: args.split(' ').next().unwrap().to_string(), args: args.to_string() };
        let running = || Some(vec![process(1, 0, "launchd"), process(300, 1, "Simulator"), process(400, 1, "herdr server"), process(410, 400, "zsh")]);
        let answer = |command: &str, table: &dyn Fn() -> Option<Vec<Process>>| answer_among(&state, &bash(command), NOW, true, table);
        for command in ["killall Simulator", "sudo pkill -f Simulator", "kill -9 300; sleep 1; kill -0 300", "bash -c 'killall Simulator'"] {
            assert_eq!(answer(command, &running), None, "{command}");
        }
        let held = answer("killall Simulator; kill 410", &running).unwrap();
        assert!(held.contains("It would end zsh (pid 410)"), "{held}");
        for command in ["pgrep -f Simulator | xargs kill", "kill $(pgrep Simulator)", "for name in herdr; do killall $name; done"] {
            let held = answer(command, &running).unwrap_or_else(|| panic!("{command} went through"));
            assert!(held.contains("name it by its pid or its plain name"), "{command}: {held}");
        }
        assert!(answer("killall Simulator", &|| None).is_some(), "with no process table nothing shows it is not kebbie's");
        assert!(answer("herdr pane close w1:p2; killall Simulator", &running).is_some_and(|held| held.contains("`herdr pane close`")));
    }

    #[test]
    fn reading_herdr_and_running_kebbie_stay_open() {
        let state = state("lead-hands-reads");
        for command in ["herdr agent read w5X:p1 --source recent-unwrapped --lines 60 | grep -v x", "herdr workspace list | jq -r .result", "herdr pane process-info wW:p2", "kill -0 2951634 && echo alive", "herdr pane --help", "herdr --session main pane list", "kebbie lead --restart", "echo herdr pane close", "grep -n 'kill' src/lead.rs"] {
            assert_eq!(answer(&state, &bash(command), NOW), None, "{command}");
        }
    }
}

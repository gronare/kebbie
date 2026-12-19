use std::path::{Path, PathBuf};

use crate::hooks::Payload;

// Builds a lead leaves to a task or an agent, as the starts of their commands; a repo's test and lint commands join them where the lead runs in it.
const BUILDS: [&str; 16] = [
    "cargo build", "cargo check", "cargo clippy", "cargo install", "cargo bench", "npm run build", "pnpm build", "pnpm run build", "yarn build",
    "go build", "docker build", "docker compose build", "make", "mvn", "gradle", "gradlew",
];

// The test run or build a lead's Bash command would do in its own session, read with the commands of the repos it runs in; a subagent's call carries agent_id and does it apart.
pub fn own_run(payload: &Payload) -> Option<String> {
    own_run_with(payload, &listed_in)
}

fn own_run_with(payload: &Payload, listed_in: &dyn Fn(&Path) -> Vec<String>) -> Option<String> {
    let command = payload.command()?;
    if payload.value()["agent_id"].as_str().is_some_and(|id| !id.is_empty()) {
        return None;
    }
    let listed: Vec<String> = places(command, payload.cwd()).iter().flat_map(|dir| listed_in(dir)).chain(BUILDS.iter().map(|build| build.to_string())).collect();
    crate::evidence::find_all(command, &listed).first().map(|found| found.runner.to_string()).or_else(|| crate::evidence::unrecorded(command, &listed))
}

fn listed_in(dir: &Path) -> Vec<String> {
    crate::config::resolve(Some(dir)).map(|loaded| crate::evidence::listed_for(&loaded.settings)).unwrap_or_else(|_| crate::evidence::commands(&[]))
}

// The folders a command runs in: the hook's own and each one a cd in it moves to.
fn places(command: &str, cwd: Option<&Path>) -> Vec<PathBuf> {
    let base = cwd.map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    let moved = crate::shell_write::commands(command).into_iter().filter(|words| words.first().is_some_and(|word| word == "cd" || word == "pushd")).filter_map(|words| words.get(1).map(|dir| base.join(dir)));
    std::iter::once(base.clone()).chain(moved).collect()
}

pub fn refusal(runner: &str, kebbie: &str) -> String {
    format!("kebbie refuses `{runner}` in a lead's own session, in the foreground or as a background job: a test run or a build takes minutes, and the lead's session stays free for its tasks' messages and the user's word. Whether a task's branch is green is in the runs kebbie recorded for it: `{kebbie} evidence <task>` lists them newest first, each with its result and whether it covers the commit checked out now. When none covers it, ask the task to run its tests with `{kebbie} tell <task> \"...\"`. Work no task holds goes to an agent you start with the Agent tool, which runs it apart from your session, or to a task you start.")
}

// The herdr commands that add a pane, a tab or a Space, which a lead would keep a standing surface in beside its board and chat.
const SURFACES: [[&str; 2]; 4] = [["pane", "split"], ["tab", "create"], ["workspace", "create"], ["worktree", "create"]];

// The herdr command a lead's Bash command would add a surface with, as `herdr pane split`, in any command of the line: behind wrappers and assignments, in a subshell, a `bash -c` script or a command substitution.
pub fn own_surface(payload: &Payload) -> Option<String> {
    surface_in(payload.command()?)
}

fn surface_in(line: &str) -> Option<String> {
    use crate::evidence::shell::{piece, pieces, unwrap, Piece};
    pieces(line).into_iter().find_map(|(text, _)| {
        substitutions(text).iter().find_map(|inner| surface_in(inner)).or_else(|| match piece(text) {
            Piece::Simple(simple) => herdr_surface(unwrap(simple)),
            Piece::Nested(inner) => surface_in(&inner),
            Piece::Hidden(_, after) => surface_in(after),
            Piece::Setup => None,
        })
    })
}

// The scripts of a command's `$(…)` and backtick substitutions, which the shell runs even inside double quotes.
fn substitutions(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let (mut found, mut at, mut single) = (Vec::new(), 0, false);
    while at < chars.len() {
        match chars[at] {
            '\'' => single = !single,
            '$' if !single && chars.get(at + 1) == Some(&'(') => {
                let mut depth = 0;
                let close = (at + 1..chars.len()).find(|&end| {
                    depth += match chars[end] { '(' => 1, ')' => -1, _ => 0 };
                    depth == 0
                });
                let end = close.unwrap_or(chars.len());
                found.push(chars[at + 2..end].iter().collect());
                at = end;
            }
            '`' if !single => {
                let end = (at + 1..chars.len()).find(|&end| chars[end] == '`').unwrap_or(chars.len());
                found.push(chars[at + 1..end].iter().collect());
                at = end;
            }
            _ => {}
        }
        at += 1;
    }
    found
}

fn herdr_surface(simple: &str) -> Option<String> {
    let words = crate::evidence::shell::split_words(simple);
    let (herdr, rest) = words.split_first()?;
    if Path::new(herdr).file_name().is_none_or(|name| name != "herdr") {
        return None;
    }
    let mut named = Vec::new();
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match *word {
            "--session" | "--machine" | "--remote" => {
                rest.next();
            }
            word if word.starts_with('-') => {}
            word => named.push(word),
        }
    }
    SURFACES.iter().find(|surface| named.starts_with(&surface[..])).map(|surface| format!("herdr {} {}", surface[0], surface[1]))
}

pub fn surface_refusal(surface: &str) -> String {
    format!("kebbie refuses `{surface}` in a lead's own session: the lead's Space holds the board and the chat alone, and the board is where the user sees what needs them and what runs. A standing status, in a pane of yours or repeated in every reply, repeats the board and takes the screen where the user types. Say what is new for the user once, in your reply at the end of the turn, and leave what stands to the board.")
}

pub fn answer(payload: &Payload, kebbie: &str) -> Option<String> {
    own_run(payload).map(|runner| refusal(&runner, kebbie)).or_else(|| own_surface(payload).map(|surface| surface_refusal(&surface)))
}

// A project lead's PreToolUse hook on Bash: a test run, a build or a surface of its own in its Space is refused.
pub fn hook(input: &str) -> String {
    let kebbie = crate::peers::kebbie_command().unwrap_or_else(|_| "kebbie".to_string());
    crate::hooks::Answer::deny_if(answer(&Payload::parse(input), &kebbie)).render()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bash(command: &str, cwd: &Path, background: bool) -> Payload {
        Payload::parse(&json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": command, "run_in_background": background }, "cwd": cwd }).to_string())
    }

    #[test]
    fn the_leads_suite_from_a_tasks_worktree_is_refused_and_points_to_the_record() {
        let lead = crate::sh::test_dir("lead-runs-home");
        let worktree = crate::sh::test_dir("lead-runs-worktree");
        let input = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": format!("cd {} && cargo test > /tmp/t.log 2>&1; echo exit $?", worktree.display()) }, "cwd": lead }).to_string();
        let answer = crate::lead::tool_answer_on(Some(&lead), &crate::permit::Caller::Lead, None, &input, 1, true);
        assert!(answer.contains("\"deny\"") && answer.contains("`cargo test` in a lead's own session") && answer.contains("evidence <task>") && answer.contains("Agent tool"), "{answer}");
        for command in [format!("cd {} && script/test", worktree.display()), "timeout 900 cargo test --locked".to_string(), "make test".to_string(), "cd /x; bundle exec rspec spec/models".to_string()] {
            assert!(own_run(&bash(&command, &lead, false)).is_some(), "{command} went through");
        }
        assert_eq!(own_run(&bash(&format!("cd {} && cargo test", worktree.display()), &lead, true)).as_deref(), Some("cargo test"), "a background job still runs in the lead's session");
        for command in ["git -C /x log --oneline -5", "kebbie evidence fault-1@kebbie", "grep -rn 'cargo test' docs", "cat script/test", "ls target"] {
            assert_eq!(own_run(&bash(command, &lead, false)), None, "{command} is no test run");
        }
    }

    #[test]
    fn the_leads_own_prose_naming_a_test_run_or_a_build_goes_through() {
        let lead = crate::sh::test_dir("lead-runs-prose");
        for command in [
            "/opt/kebbie backlog add --priority low --repo kebbie \"Title\" - <<'EOF'\nmake the board show the queue\ncargo test must stay green\nEOF",
            "/opt/kebbie start x \"$(cat <<'EOF'\nmake sure cargo test passes\nEOF\n)\" --repo kebbie --recipe \"small fix: y\"",
            "/opt/kebbie tell t \"line one\nmake sure cargo test passes\nnpm run build too\"",
            "/opt/kebbie ask --plan vault:Projects/x.md - <<'EOF'\nmake test runs green\nEOF",
            "echo 'cargo build' && git log -1",
        ] {
            assert_eq!(own_run(&bash(command, &lead, false)), None, "{command} was refused");
        }
    }

    #[test]
    fn a_build_is_refused_and_an_agent_of_the_leads_runs_both() {
        let lead = crate::sh::test_dir("lead-runs-build");
        for command in ["cargo build --release", "cd /x && cargo clippy --locked --all-targets -- -D warnings", "npm run build", "make", "docker compose build web"] {
            assert!(own_run(&bash(command, &lead, false)).is_some(), "{command} went through");
        }
        let agent = Payload::parse(&json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "agent_id": "a32", "agent_type": "general-purpose", "tool_input": { "command": "cargo test" }, "cwd": lead }).to_string());
        assert_eq!(own_run(&agent), None, "an agent the lead started does the work apart from its session");
    }

    #[test]
    fn a_repos_own_test_command_is_refused_where_the_lead_moves_to_it() {
        let lead = crate::sh::test_dir("lead-runs-own-home");
        let worktree = crate::sh::test_dir("lead-runs-own");
        let listed = |dir: &Path| crate::evidence::commands(&if dir == worktree { vec!["check-all".to_string()] } else { Vec::new() });
        assert_eq!(own_run_with(&bash("check-all", &lead, false), &listed), None, "outside its repo the name is no test command");
        assert_eq!(own_run_with(&bash(&format!("cd {} && check-all", worktree.display()), &lead, false), &listed).as_deref(), Some("check-all"));
    }

    #[test]
    fn a_project_lead_gets_the_same_refusal_through_its_own_hook() {
        let settings: serde_json::Value = serde_json::from_str(&crate::project_lead::settings("/bin/kebbie", "shop.lead")).unwrap();
        let pre = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(pre["matcher"], "Bash");
        assert_eq!(pre["hooks"][0]["command"], "'/bin/kebbie' hook lead-runs");
        let lead = crate::sh::test_dir("lead-runs-project");
        let answer = crate::hooks::Answer::deny_if(answer(&bash("cargo test", &lead, false), "/bin/kebbie")).render();
        assert!(answer.contains("\"deny\"") && answer.contains("/bin/kebbie evidence <task>"), "{answer}");
    }

    #[test]
    fn a_lead_cannot_open_a_standing_pane_tab_or_space_of_its_own() {
        let lead = crate::sh::test_dir("lead-runs-surface");
        for (command, surface) in [
            ("herdr pane split w1:p2 --direction down --ratio 0.25", "herdr pane split"),
            ("cd /x && herdr pane split $HERDR_PANE_ID --direction down", "herdr pane split"),
            ("/usr/local/bin/herdr --session main tab create --label status", "herdr tab create"),
            ("herdr workspace create --cwd /x --label status; herdr pane run w2:p1 'watch kebbie next'", "herdr workspace create"),
            ("pane=$(herdr pane split w1:p2 --direction down | jq -r .result.pane.pane_id)", "herdr pane split"),
            ("echo \"made $(herdr pane split w1:p2)\"", "herdr pane split"),
            ("p=`herdr pane split w1:p2`", "herdr pane split"),
            ("X=1 herdr tab create", "herdr tab create"),
            ("timeout 5 herdr pane split w1:p2", "herdr pane split"),
            ("env herdr pane split w1:p2", "herdr pane split"),
            ("bash -c 'herdr pane split w1:p2 --direction down'", "herdr pane split"),
            ("(cd /x && herdr worktree create status)", "herdr worktree create"),
        ] {
            assert_eq!(own_surface(&bash(command, &lead, false)).as_deref(), Some(surface), "{command} went through");
        }
        let input = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": "herdr pane split w1:p2 --direction down" }, "cwd": lead }).to_string();
        let main = crate::lead::tool_answer_on(Some(&lead), &crate::permit::Caller::Lead, None, &input, 1, true);
        assert!(main.contains("\"deny\"") && main.contains("`herdr pane split` in a lead's own session") && main.contains("board"), "the main lead: {main}");
        let project = crate::hooks::Answer::deny_if(answer(&bash("herdr pane split w1:p2 --direction down", &lead, false), "/bin/kebbie")).render();
        assert!(project.contains("\"deny\""), "the project lead: {project}");
        for command in ["herdr agent read w1:p2 --source recent-unwrapped --lines 120", "herdr pane list", "herdr workspace list", "echo 'herdr pane split' && git log -1", "grep -rn 'pane split' src", "/opt/kebbie tell t \"a lead must not run herdr pane split\"", "echo '$(herdr pane split w1:p2)'"] {
            assert_eq!(own_surface(&bash(command, &lead, false)), None, "{command} adds no surface");
        }
    }
}

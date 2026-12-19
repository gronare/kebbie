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

pub fn answer(payload: &Payload, kebbie: &str) -> Option<String> {
    own_run(payload).map(|runner| refusal(&runner, kebbie))
}

// A project lead's PreToolUse hook on Bash: a test run or a build in its own session is refused.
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
}

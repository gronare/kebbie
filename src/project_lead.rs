use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::agent::Agent;
use crate::herdr;
use crate::projects::Project;
use crate::sh::Result;

const ALLOWED: [&str; 16] = ["peers", "tell", "messages", "status", "evidence", "start", "ask", "project", "subtasks", "recipe", "decide", "approve", "after", "wait", "answered", "obstacles"];

// kebbie refuses each of these to the project lead on any task outside its project, so its settings let them through.
const ON_OWN_TASKS: [&str; 5] = ["decide", "approve", "after", "wait", "answered"];

fn place(state: &Path, name: &str) -> PathBuf {
    state.join("projects").join("leads").join(name)
}

pub fn role_text(template: &str, project: &Project, kebbie: &str, language: &str) -> String {
    let about = match &project.from {
        Some(from) => format!("It starts from the plan `{from}`."),
        None => format!("It starts from this goal, in the user's words: {}", project.goal),
    };
    template.replace("{about}", &about).replace("{project}", &project.name).replace("{repos}", &project.repos.join(", ")).replace("{address}", &project.lead_address()).replace("{kebbie}", kebbie).replace("{language}", language)
}

pub fn settings(kebbie: &str, address: &str) -> String {
    let allow: Vec<String> = ALLOWED.iter().map(|command| format!("Bash({kebbie} {command}:*)")).collect();
    let deny: Vec<String> = crate::permit::USER_ONLY.iter().filter(|command| !ON_OWN_TASKS.contains(command)).map(|command| format!("Bash({kebbie} {command}:*)")).collect();
    let pre = json!([{ "matcher": "Bash", "hooks": [{ "type": "command", "command": format!("{} hook lead-runs", crate::sh::quote(kebbie)) }] }]);
    let settings = json!({ "hooks": { "PreToolUse": pre }, "permissions": { "allow": allow, "deny": deny }, "autoCompactEnabled": false });
    crate::inbox::with_inbox(&settings.to_string(), kebbie, address)
}

fn space_of(address: &str) -> Result<Option<String>> {
    Ok(herdr::workspaces()?.iter().find(|space| space["label"] == address).and_then(|space| space["workspace_id"].as_str().map(str::to_string)))
}

// The project lead's Space: the project's board on the left, its lead on the right, a new conversation each time it opens; a Space standing without its lead is closed and opened anew.
pub fn open(state: &Path, project: &Project) -> Result<String> {
    let address = project.lead_address();
    if let Some(space) = space_of(&address)? {
        if crate::lead::lead_agent(&herdr::agents()?, &space).is_some() {
            herdr::focus_workspace(&space)?;
            let panes: Vec<(String, Option<Vec<String>>)> = herdr::panes_in(&space).unwrap_or_default().into_iter().filter_map(|pane| pane["pane_id"].as_str().map(str::to_string)).map(|pane| { let argv = herdr::foreground(&pane).ok().flatten(); (pane, argv) }).collect();
            let board = board_pane_in(&panes, &project.name);
            return Ok(on_board(format!("The Space {address} is open already."), board.as_deref()));
        }
        herdr::close_workspace(&space)?;
    }
    let dir = place(state, &project.name);
    fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let kebbie = crate::peers::kebbie_command()?;
    let template = fs::read_to_string(crate::lead::install_root()?.join("roles/project-lead.md")).map_err(|error| format!("roles/project-lead.md: {error}"))?;
    let roles = crate::lead::roles_dir()?;
    let role = roles.join(format!("{address}.md"));
    crate::state::write(&role, role_text(&template, project, &kebbie, &crate::item_template::content_language()))?;
    let settings = crate::lead::write_settings(&roles, &address, &settings(&kebbie, &address))?;
    let space = herdr::create_workspace(&dir, &address)?;
    let board = space.root_pane_id.ok_or("herdr created the project's Space without a pane")?;
    let cd = format!("cd {}", crate::sh::quote(&dir.to_string_lossy()));
    herdr::run_in_pane(&board, &format!("{cd} && {} board --project {}", crate::sh::quote(&kebbie), crate::sh::quote(&project.name)))?;
    let chat = herdr::split_right(&board, &dir, "0.68")?;
    crate::agent::claude::wait_for_prompt(&chat)?;
    herdr::run_in_pane(&chat, &cd)?;
    let first = format!("Start the project {}: step 1 of your role.", project.name);
    let args = ["--append-system-prompt-file", &role.to_string_lossy(), "--settings", &settings.to_string_lossy(), &first].map(str::to_string);
    Agent::Claude.start(&address, &chat, &args.iter().map(String::as_str).collect::<Vec<_>>(), true)?;
    herdr::focus_workspace(&space.workspace_id)?;
    Ok(on_board(format!("The Space {address} opened: the project's board on the left, its lead on the right."), Some(&board)))
}

// The project's board pane: the one running its board, else the Space's first pane, where open started it.
fn board_pane_in(panes: &[(String, Option<Vec<String>>)], project: &str) -> Option<String> {
    let runs_board = |argv: &[String]| argv.windows(3).any(|words| words[0] == "board" && words[1] == "--project" && words[2] == project);
    panes.iter().find(|(_, argv)| argv.as_deref().is_some_and(runs_board)).or(panes.first()).map(|(pane, _)| pane.clone())
}

// The user answers on the project's board, so the cursor goes there; a failed move still leaves the Space open.
fn on_board(said: String, board: Option<&str>) -> String {
    match board.map(herdr::focus_pane) {
        Some(Ok(())) => said,
        Some(Err(error)) => format!("{said} kebbie could not put the cursor on its board: {error}"),
        None => format!("{said} kebbie found no pane for its board."),
    }
}

pub fn shut(address: &str) -> Result<()> {
    match space_of(address)? {
        Some(space) => herdr::close_workspace(&space),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_goes_to_the_pane_running_the_projects_board_else_the_spaces_first() {
        let argv = |words: &[&str]| Some(words.iter().map(|word| word.to_string()).collect::<Vec<_>>());
        let panes = vec![("w1:p1".to_string(), argv(&["claude", "--settings", "s.json"])), ("w1:p2".to_string(), argv(&["/opt/kebbie", "board", "--project", "billing"])), ("w1:p3".to_string(), argv(&["/opt/kebbie", "board", "--project", "shop"]))];
        assert_eq!(board_pane_in(&panes, "shop").as_deref(), Some("w1:p3"));
        assert_eq!(board_pane_in(&[("w1:p1".to_string(), None), ("w1:p2".to_string(), argv(&["claude"]))], "shop").as_deref(), Some("w1:p1"), "a board restarting runs nothing yet; open started it in the first pane");
        assert_eq!(board_pane_in(&[], "shop"), None);
    }

    fn shop(from: Option<&str>) -> Project {
        Project { name: "shop".to_string(), goal: "A shop that sells prints".to_string(), from: from.map(str::to_string), repos: vec!["api".to_string(), "web".to_string()], started: 7, questions: None, standing: None }
    }

    #[test]
    fn the_role_names_the_project_its_start_and_its_address() {
        let template = "# {project}\n{about}\nRepos: {repos}. Address {address}. Run {kebbie}; write {language}.";
        assert_eq!(role_text(template, &shop(None), "/bin/kebbie", "Swedish"), "# shop\nIt starts from this goal, in the user's words: A shop that sells prints\nRepos: api, web. Address shop.lead. Run /bin/kebbie; write Swedish.");
        assert!(role_text(template, &shop(Some("vault:Projects/shop-plan.md")), "k", "en").contains("It starts from the plan `vault:Projects/shop-plan.md`."));
        let shipped = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("roles/project-lead.md")).unwrap();
        let filled = role_text(&shipped, &shop(None), "/bin/kebbie", "Swedish");
        assert!(!filled.contains('{') && filled.contains("--project shop"), "every placeholder of roles/project-lead.md is filled: {filled}");
    }

    #[test]
    fn the_project_lead_keeps_its_standing_on_the_board_and_out_of_every_reply() {
        let shipped = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("roles/project-lead.md")).unwrap();
        let filled = role_text(&shipped, &shop(None), "/bin/kebbie", "Swedish");
        let voice = &filled[filled.find("## Your voice").unwrap()..];
        assert!(!voice.contains("End every turn with where the project stands"), "a reply that repeats the standing buries what changed: {voice}");
        assert!(voice.contains("never in this chat") && voice.contains("kebbie project standing shop"), "the standing has its place on the board, written by the lead: {voice}");
        assert!(ALLOWED.contains(&"project"), "the lead may run kebbie project standing without a prompt");
    }

    #[test]
    fn the_project_lead_runs_its_own_commands_and_hears_at_its_address() {
        let written: serde_json::Value = serde_json::from_str(&settings("/bin/kebbie", "shop.lead")).unwrap();
        let allow = written["permissions"]["allow"].to_string();
        assert!(allow.contains("Bash(/bin/kebbie start:*)") && allow.contains("Bash(/bin/kebbie ask:*)") && !allow.contains("push"), "{allow}");
        let deny = written["permissions"]["deny"].to_string();
        assert!(["push", "try", "stage", "choose", "notify", "project start", "project close", "away"].iter().all(|command| deny.contains(&format!("Bash(/bin/kebbie {command}:*)"))), "what is the user's stays denied: {deny}");
        assert!(ON_OWN_TASKS.iter().all(|command| allow.contains(&format!("Bash(/bin/kebbie {command}:*)")) && !deny.contains(&format!("Bash(/bin/kebbie {command}:*)"))), "kebbie checks these against the project's tasks: {deny}");
        assert_eq!(written["hooks"]["SessionStart"][0]["hooks"][0]["command"], "'/bin/kebbie' hook inbox 'shop.lead'");
    }
}

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::sh::Result;

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    pub goal: String,
    pub from: Option<String>,
    pub repos: Vec<String>,
    pub started: u64,
    pub questions: Option<Vec<String>>,
    pub standing: Option<Standing>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub text: String,
    pub at: u64,
}

impl Project {
    pub fn lead_address(&self) -> String {
        lead_address(&self.name)
    }

    fn to_json(&self) -> Value {
        json!({ "name": self.name, "goal": self.goal, "from": self.from, "repos": self.repos, "started": self.started, "questions": self.questions, "standing": self.standing.as_ref().map(|standing| json!({ "text": standing.text, "at": standing.at })) })
    }

    fn of_json(value: &Value) -> Option<Project> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        Some(Project {
            name: text("name").filter(|name| !name.is_empty())?,
            goal: text("goal").unwrap_or_default(),
            from: text("from"),
            repos: value["repos"].as_array().into_iter().flatten().filter_map(|repo| repo.as_str().map(str::to_string)).collect(),
            started: value["started"].as_u64().unwrap_or_default(),
            questions: value["questions"].as_array().map(|questions| questions.iter().filter_map(|question| question.as_str().map(str::to_string)).collect()),
            standing: value["standing"]["text"].as_str().map(|text| Standing { text: text.to_string(), at: value["standing"]["at"].as_u64().unwrap_or_default() }),
        })
    }
}

pub const LEAD_SUFFIX: &str = ".lead";

pub fn lead_address(name: &str) -> String {
    format!("{name}{LEAD_SUFFIX}")
}

pub fn of_lead(address: &str) -> Option<&str> {
    address.strip_suffix(LEAD_SUFFIX).filter(|name| check_name(name).is_ok())
}

// The hub takes only task@repo addresses, so a project lead goes to the phone as shop.lead@shop; no task name holds a dot, so it is never a task's.
pub fn on_phone(address: &str) -> String {
    of_lead(address).map_or_else(|| address.to_string(), |project| format!("{address}@{project}"))
}

pub fn from_phone(address: &str) -> &str {
    address.split_once('@').filter(|(lead, project)| of_lead(lead) == Some(*project)).map_or(address, |(lead, _)| lead)
}

fn dir(state: &Path) -> PathBuf {
    state.join("projects")
}

fn file(state: &Path, name: &str) -> PathBuf {
    dir(state).join(format!("{name}.json"))
}

pub fn check_name(name: &str) -> Result<()> {
    let plain = !name.is_empty() && name.len() <= 40 && name.starts_with(|first: char| first.is_ascii_lowercase()) && name.chars().all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '-');
    if plain { Ok(()) } else { Err(format!("\"{name}\" is no project name: use lower-case letters, digits and -, starting with a letter, as in shop or hub-billing")) }
}

pub fn load(state: &Path, name: &str) -> Option<Project> {
    let value: Value = serde_json::from_str(&fs::read_to_string(file(state, name)).ok()?).ok()?;
    Project::of_json(&value)
}

pub fn all(state: &Path) -> Vec<Project> {
    let mut projects: Vec<Project> = fs::read_dir(dir(state)).into_iter().flatten().flatten()
        .map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .filter_map(|path| path.file_stem().map(|stem| stem.to_string_lossy().to_string()))
        .filter_map(|name| load(state, &name)).collect();
    projects.sort_by(|a, b| a.name.cmp(&b.name));
    projects
}

fn save(state: &Path, project: &Project) -> Result<()> {
    crate::state::write(&file(state, &project.name), project.to_json().to_string())
}

fn member_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join("members").join(address)
}

pub fn member_of(state: &Path, address: &str) -> Option<String> {
    fs::read_to_string(member_file(state, address)).ok().map(|name| name.trim().to_string()).filter(|name| !name.is_empty())
}

pub fn join(state: &Path, address: &str, project: &str) -> Result<()> {
    let _ = fs::remove_file(left_file(state, address));
    crate::state::write(&member_file(state, address), project)
}

// The halves that started, or were queued, join the project; a half that failed to start does not, and a task started outside any project forgets one an earlier task by its name left.
pub fn join_started(state: &Path, addresses: &[String], started: &[bool], project: Option<&str>) -> Vec<String> {
    let Some(project) = project else {
        for address in addresses {
            let _ = fs::remove_file(left_file(state, address));
        }
        return Vec::new();
    };
    addresses.iter().zip(started).filter(|(_, started)| **started).filter_map(|(address, _)| join(state, address, project).err().map(|error| format!("{address} was not kept in its project: {error}"))).collect()
}

fn left_file(state: &Path, address: &str) -> PathBuf {
    dir(state).join("left").join(address)
}

// A task that ended keeps the project it left, so what kebbie says of its landing and CI still reaches that project's lead.
pub fn leave(state: &Path, address: &str) {
    if let Some(project) = member_of(state, address) {
        let _ = crate::state::write(&left_file(state, address), project);
    }
    let _ = fs::remove_file(member_file(state, address));
}

pub fn answers_to(state: &Path, address: &str) -> Option<String> {
    member_of(state, address).or_else(|| fs::read_to_string(left_file(state, address)).ok().map(|name| name.trim().to_string()).filter(|name| !name.is_empty()))
}

pub fn members(state: &Path, project: &str) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir(state).join("members")).into_iter().flatten().flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|address| member_of(state, address).as_deref() == Some(project)).collect();
    found.sort();
    found
}

// Every task that answers to the project, the ones still in it and the ones that ended there.
pub fn answering(state: &Path, project: &str) -> Vec<String> {
    let mut found = members(state, project);
    found.extend(fs::read_dir(dir(state).join("left")).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|address| member_of(state, address).is_none() && answers_to(state, address).as_deref() == Some(project)));
    found.sort();
    found
}

// A project's task that tells the lead tells its project's lead, while that lead runs; otherwise the main lead.
pub fn lead_of(state: &Path, from: &str, to: &str, sessions: &[crate::peers::Session]) -> Option<String> {
    let project = member_of(state, from).filter(|_| to == crate::status::LEAD_LABEL)?;
    let lead = lead_address(&project);
    sessions.iter().any(|session| session.address == lead).then_some(lead)
}

// A project's lead starts tasks only into its own project; starting and closing a project is the user's, or the lead's on their word.
pub fn may_start_in(caller: &crate::permit::Caller, project: Option<&str>) -> Result<()> {
    match caller {
        crate::permit::Caller::ProjectLead(own) if project != Some(own.as_str()) => Err(format!("the project lead of {own} starts tasks only into its own project: add --project {own}")),
        _ => Ok(()),
    }
}

// A project's lead reaches the queue only past may_start_in, with its own project named, so its start queues behind a task or a time as the lead's does.
pub fn queues_as(caller: &crate::permit::Caller) -> crate::permit::Caller {
    match caller {
        crate::permit::Caller::ProjectLead(_) => crate::permit::Caller::Lead,
        other => other.clone(),
    }
}

pub fn may_run(caller: &crate::permit::Caller, what: &str) -> Result<()> {
    use crate::permit::Caller;
    match caller {
        Caller::User | Caller::Hub { .. } | Caller::Lead => Ok(()),
        other => Err(format!("{what} is the user's, or the lead's on their word; {} cannot", crate::permit::describe(other))),
    }
}

// A task joins an open project only in the project's own repos, so its lead never answers for work elsewhere.
pub fn taking(state: &Path, project: &str, addresses: &[String]) -> Result<String> {
    let open = load(state, project).ok_or_else(|| format!("--project {project}: no open project by that name; kebbie project lists them"))?;
    if let Some(address) = addresses.iter().find(|address| !open.repos.iter().any(|repo| address.split_once('@').is_some_and(|(_, at)| at == repo))) {
        return Err(format!("--project {project}: {address} is outside the project's repos ({})", open.repos.join(", ")));
    }
    Ok(open.name)
}

pub struct Start<'a> {
    pub name: &'a str,
    pub goal: Option<&'a str>,
    pub from: Option<&'a str>,
    pub repos: &'a [&'a str],
}

const START_USAGE: &str = "kebbie project start <name> \"<goal>\" --repo <repo> …, or kebbie project start <name> --from vault:<note> --repo <repo> … to start from a plan you wrote";

// A project starts from a goal or from a plan in the vault; a repo not there yet, or with no first commit on origin, is kept to create, as building it can be the project's first step.
pub fn start(state: &Path, wanted: &Start, now: u64, repo_ready: &dyn Fn(&str) -> Result<String>, read_note: &dyn Fn(&str) -> Option<String>) -> Result<Project> {
    check_name(wanted.name)?;
    if load(state, wanted.name).is_some() {
        return Err(format!("A project {} is open already; kebbie project {} shows it", wanted.name, wanted.name));
    }
    let goal = wanted.goal.map(str::trim).filter(|goal| !goal.is_empty());
    let from = wanted.from.map(str::trim).filter(|from| !from.is_empty());
    if goal.is_none() && from.is_none() {
        return Err(format!("A project needs its goal or the plan it starts from: {START_USAGE}"));
    }
    if let Some(from) = from.filter(|from| !from.starts_with("vault:") || from.len() == "vault:".len()) {
        return Err(format!("--from names a note in the vault, as --from vault:Projects/shop-plan.md, not \"{from}\""));
    }
    if wanted.repos.is_empty() {
        return Err(format!("Name the project's repos with --repo: {START_USAGE}"));
    }
    let repos = wanted.repos.iter().map(|repo| crate::repo::folder_name(repo).map(|_| repo_ready(repo).unwrap_or_else(|_| repo.to_string()))).collect::<Result<Vec<_>>>()?;
    let questions = from.map(|from| crate::project_questions::kept_at_start(from, read_note)).transpose()?;
    let project = Project { name: wanted.name.to_string(), goal: goal.unwrap_or_default().to_string(), from: from.map(str::to_string), repos, started: now, questions, standing: None };
    save(state, &project)?;
    Ok(project)
}

pub fn close(state: &Path, name: &str) -> Result<Project> {
    let project = load(state, name).ok_or_else(|| format!("No open project {name}; kebbie project lists them"))?;
    for address in members(state, name) {
        leave(state, &address);
    }
    fs::remove_file(file(state, name)).map_err(|error| format!("{}: {error}", file(state, name).display()))?;
    Ok(project)
}

fn line(project: &Project) -> String {
    let about = if project.goal.is_empty() { project.from.clone().unwrap_or_default() } else { project.goal.clone() };
    format!("  {:<20} {}  ({})", project.name, about, project.repos.join(" · "))
}

pub fn listed(state: &Path) -> String {
    let projects = all(state);
    if projects.is_empty() {
        return format!("No open projects. {START_USAGE}.");
    }
    format!("Open projects:\n{}", projects.iter().map(line).collect::<Vec<_>>().join("\n"))
}

// Each repo no task can start in yet, with what it lacks, read anew each time so a repo created since shows as ready.
pub fn to_create(project: &Project, repo_ready: &dyn Fn(&str) -> Result<String>) -> Vec<String> {
    project.repos.iter().filter_map(|repo| repo_ready(repo).err()).collect()
}

fn to_create_said(missing: &[String]) -> String {
    format!("{}; no task starts in a repo until its first commit is on origin", missing.join(" · "))
}

pub fn shown(state: &Path, name: &str, repo_ready: &dyn Fn(&str) -> Result<String>) -> Result<String> {
    let project = load(state, name).ok_or_else(|| format!("No open project {name}; kebbie project lists them"))?;
    let mut lines = vec![format!("Project {}", project.name)];
    if !project.goal.is_empty() {
        lines.push(format!("  goal   {}", project.goal));
    }
    if let Some(from) = &project.from {
        lines.push(format!("  from   {from}"));
    }
    lines.push(format!("  repos  {}", project.repos.join(" · ")));
    let missing = to_create(&project, repo_ready);
    if !missing.is_empty() {
        lines.push(format!("  to create  {}", to_create_said(&missing)));
    }
    lines.push(format!("  lead   {}", project.lead_address()));
    if let Some(standing) = &project.standing {
        lines.push(format!("  standing  {} ({} ago)", standing.text, crate::messages::age(standing.at)));
    }
    if let Some(questions) = &project.questions {
        lines.push(format!("  open questions for you  {}", open_questions(questions)));
    }
    Ok(lines.join("\n"))
}

pub fn started_said(project: &Project, repo_ready: &dyn Fn(&str) -> Result<String>) -> String {
    let mut said = crate::notice::Notice::new(crate::notice::Tone::Done, format!("Project {} started", project.name));
    if !project.goal.is_empty() {
        said = said.detail("goal", &project.goal);
    }
    if let Some(from) = &project.from {
        said = said.detail("from", from);
    }
    if let Some(questions) = &project.questions {
        said = said.detail("open questions for you", open_questions(questions));
    }
    said = said.detail("repos", project.repos.join(" · "));
    let missing = to_create(project, repo_ready);
    if !missing.is_empty() {
        said = said.detail("to create", to_create_said(&missing));
    }
    said.detail("lead", project.lead_address()).to_string()
}

fn open_questions(questions: &[String]) -> String {
    if questions.is_empty() {
        return "none: the plan has no unticked box under Open questions".to_string();
    }
    questions.iter().enumerate().map(|(index, question)| format!("{}. {question}", index + 1)).collect::<Vec<_>>().join(" · ")
}

fn opened(state: &Path, project: &Project) -> String {
    crate::project_lead::open(state, project).unwrap_or_else(|error| format!("The project lead's Space did not open: {error}. kebbie project open {} tries again.", project.name))
}

fn repo_ready(name: &str) -> Result<String> {
    let repo = crate::repo::locate(name).map_err(|_| format!("{name} has no checkout yet: create it beside your other repos' remote with a first commit on its default branch, and kebbie clones it"))?;
    crate::repo::default_branch(&repo).map_err(|error| format!("{name}: {error}"))?;
    Ok(crate::repo::name_of(&repo))
}

const STANDING_USAGE: &str = "kebbie project standing <name> \"<the milestone under way, the scenarios that hold, the next step>\"";

// The standing is the project's board line, so the lead's chat never has to carry it; only its own lead, the main lead or the user writes it.
pub fn set_standing(state: &Path, caller: &crate::permit::Caller, name: &str, text: &str, now: u64) -> Result<Project> {
    use crate::permit::Caller;
    match caller {
        Caller::User | Caller::Hub { .. } | Caller::Lead => {}
        Caller::ProjectLead(own) if own == name => {}
        other => return Err(format!("the standing of {name} is its lead's to write; {} cannot", crate::permit::describe(other))),
    }
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("Give the standing: {STANDING_USAGE}"));
    }
    if text.contains('\n') {
        return Err(format!("The standing is the one line its board shows: write it without line breaks. {STANDING_USAGE}"));
    }
    let mut project = load(state, name).ok_or_else(|| format!("No open project {name}; kebbie project lists them"))?;
    project.standing = Some(Standing { text: text.to_string(), at: now });
    save(state, &project)?;
    Ok(project)
}

pub fn command(words: &[String], from: Option<&str>, repos: &[&str]) -> Result<String> {
    let state = crate::lead::state_dir()?;
    match (words.first().map(String::as_str), words.get(1)) {
        (None, _) => Ok(listed(&state)),
        (Some("start"), Some(name)) => {
            may_run(&crate::permit::caller(), "kebbie project start")?;
            let goal = words[2..].join(" ");
            let project = start(&state, &Start { name, goal: Some(goal.as_str()), from, repos }, crate::messages::now(), &repo_ready, &crate::questions::vault_text)?;
            Ok(format!("{}\n{}", started_said(&project, &repo_ready), opened(&state, &project)))
        }
        (Some("open"), Some(name)) => load(&state, name).ok_or_else(|| format!("No open project {name}; kebbie project lists them")).map(|project| opened(&state, &project)),
        (Some("close"), Some(name)) => may_run(&crate::permit::caller(), "kebbie project close").and_then(|_| close(&state, name)).map(|project| {
            let shut = crate::project_lead::shut(&project.lead_address()).err().map(|error| format!(" Its Space stays open: {error}")).unwrap_or_default();
            format!("Closed the project {}.{shut}", project.name)
        }),
        (Some("show"), Some(name)) => shown(&state, name, &repo_ready),
        (Some("standing"), Some(name)) => set_standing(&state, &crate::permit::caller(), name, &words[2..].join(" "), crate::messages::now()).map(|project| format!("{}'s board shows its standing now: {}", project.name, project.standing.map(|standing| standing.text).unwrap_or_default())),
        (Some(name), None) if !["start", "open", "close", "show", "standing"].contains(&name) => shown(&state, name, &repo_ready),
        _ => Err(format!("{START_USAGE}; kebbie project lists the open projects, kebbie project show <name> shows one, kebbie project open <name> opens its lead's Space again, kebbie project close <name> closes it, {STANDING_USAGE} puts the project's standing on its board")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(name: &str) -> Result<String> {
        if name == "empty" { Err("empty has no first commit on origin yet".to_string()) } else { Ok(name.to_string()) }
    }

    #[test]
    fn a_project_starts_before_its_new_repo_has_a_first_commit_and_shows_it_to_create() {
        let state = crate::sh::test_dir("projects-new-repo");
        let shop = start_in(&state, "shop", None, Some("vault:Projects/shop-plan.md"), &["api", "empty"]).unwrap();
        assert_eq!(shop.repos, ["api", "empty"], "a repo with no first commit yet is the project's to create");
        let to_create = "to create  empty has no first commit on origin yet; no task starts in a repo until its first commit is on origin";
        assert!(shown(&state, "shop", &ready).unwrap().contains(to_create) && started_said(&shop, &ready).contains("empty has no first commit on origin yet"));
        assert!(!shown(&state, "shop", &|name| Ok(name.to_string())).unwrap().contains("to create"), "once it has its first commit the repo reads as ready");
        let real = include_str!("projects.rs");
        assert!(!real[..real.find("#[cfg(test)]").unwrap()].contains("repo_ready(repo)).collect::<Result"), "no repo's readiness refuses a start");
    }

    fn start_in(state: &Path, name: &str, goal: Option<&str>, from: Option<&str>, repos: &[&str]) -> Result<Project> {
        start(state, &Start { name, goal, from, repos }, 7, &ready, &|_| Some(String::new()))
    }

    #[test]
    fn a_project_starts_from_a_goal_or_a_plan_and_lists_until_closed() {
        let state = crate::sh::test_dir("projects-start");
        let shop = start_in(&state, "shop", Some("A shop that sells"), None, &["api", "web"]).unwrap();
        assert_eq!((shop.repos.clone(), shop.lead_address(), shop.started), (vec!["api".to_string(), "web".to_string()], "shop.lead".to_string(), 7));
        let billing = start_in(&state, "billing", None, Some("vault:Projects/billing-plan.md"), &["hub"]).unwrap();
        assert_eq!(billing.from.as_deref(), Some("vault:Projects/billing-plan.md"));
        let open = listed(&state);
        assert!(open.find("billing").unwrap() < open.find("shop").unwrap() && open.contains("A shop that sells") && open.contains("vault:Projects/billing-plan.md"), "{open}");
        assert!(shown(&state, "shop", &ready).unwrap().contains("lead   shop.lead"));
        assert_eq!(close(&state, "shop").unwrap().name, "shop");
        assert!(!listed(&state).contains("shop") && load(&state, "shop").is_none());
        assert!(close(&state, "shop").unwrap_err().contains("No open project shop"));
    }

    #[test]
    fn a_project_from_a_plan_keeps_the_questions_it_leaves_to_the_user() {
        let state = crate::sh::test_dir("projects-questions");
        let plan = "## Open questions\n- [ ] Ship abroad?\n- Which test, settled in the work\n";
        let shop = start(&state, &Start { name: "shop", goal: None, from: Some("vault:Projects/shop-plan.md"), repos: &["web"] }, 7, &ready, &|key| (key == "Projects/shop-plan.md").then(|| plan.to_string())).unwrap();
        assert_eq!(load(&state, "shop").unwrap().questions, Some(vec!["Ship abroad?".to_string()]));
        assert_eq!(shop.questions, Some(vec!["Ship abroad?".to_string()]));
        assert!(shown(&state, "shop", &ready).unwrap().contains("open questions for you  1. Ship abroad?") && started_said(&shop, &ready).contains("1. Ship abroad?"), "the user sees which questions the lead must ask");
        let none = start(&state, &Start { name: "plain", goal: None, from: Some("vault:Projects/plain.md"), repos: &["web"] }, 7, &ready, &|_| Some("## Goal\nA shop.\n".to_string())).unwrap();
        assert!(started_said(&none, &ready).contains("none: the plan has no unticked box"), "a plan whose questions kebbie found none of says so");
        let unread = start(&state, &Start { name: "cart", goal: None, from: Some("vault:Projects/gone.md"), repos: &["web"] }, 7, &ready, &|_| None).unwrap_err();
        assert!(unread.contains("could not read vault:Projects/gone.md") && load(&state, "cart").is_none(), "{unread}");
        assert_eq!(start_in(&state, "goal", Some("A goal"), None, &["web"]).unwrap().questions, None);
    }

    #[test]
    fn a_task_joins_an_open_project_in_its_repos_and_leaves_it_on_close() {
        let state = crate::sh::test_dir("projects-members");
        start_in(&state, "shop", Some("goal"), None, &["api", "web"]).unwrap();
        assert_eq!(taking(&state, "shop", &["cart@api".to_string(), "cart@web".to_string()]).unwrap(), "shop");
        assert!(taking(&state, "shop", &["cart@hub".to_string()]).unwrap_err().contains("outside the project's repos (api, web)"));
        assert!(taking(&state, "billing", &["cart@api".to_string()]).unwrap_err().contains("no open project"));
        join(&state, "cart@api", "shop").unwrap();
        join(&state, "pay@api", "shop").unwrap();
        assert_eq!((member_of(&state, "cart@api").as_deref(), members(&state, "shop")), (Some("shop"), vec!["cart@api".to_string(), "pay@api".to_string()]));
        leave(&state, "pay@api");
        assert_eq!(members(&state, "shop"), vec!["cart@api".to_string()]);
        assert_eq!(answers_to(&state, "pay@api").as_deref(), Some("shop"), "a task that left still answers to its project for what kebbie says of its end");
        join_started(&state, &["pay@api".to_string()], &[true], None);
        assert_eq!(answers_to(&state, "pay@api"), None, "a later task by the same name outside the project answers to no project");
        close(&state, "shop").unwrap();
        assert_eq!(member_of(&state, "cart@api"), None, "closing a project frees its tasks");
        assert!(all(&state).is_empty(), "the members folder is no project");
    }

    #[test]
    fn the_halves_that_start_join_the_project_and_a_failed_half_does_not() {
        let state = crate::sh::test_dir("projects-join-started");
        let halves = ["cart@api".to_string(), "cart@web".to_string()];
        assert!(join_started(&state, &halves, &[true, false], Some("shop")).is_empty());
        assert_eq!((member_of(&state, "cart@api").as_deref(), member_of(&state, "cart@web")), (Some("shop"), None));
        join_started(&state, &["pay@api".to_string()], &[true], None);
        assert_eq!(member_of(&state, "pay@api"), None, "a start without --project joins nothing");
        let main = include_str!("main.rs");
        assert_eq!(main.matches("projects::join_started(&state, &addresses, started, project.as_deref())").count(), 1, "kebbie start keeps the membership of the halves it started and the ones it queued, in one place");
    }

    #[test]
    fn a_project_named_members_lists_once_beside_the_members_folder() {
        let state = crate::sh::test_dir("projects-named-members");
        start_in(&state, "members", Some("goal"), None, &["api"]).unwrap();
        join(&state, "cart@api", "members").unwrap();
        assert_eq!(all(&state).iter().map(|project| project.name.as_str()).collect::<Vec<_>>(), ["members"]);
    }

    #[test]
    fn a_projects_task_tells_its_project_lead_while_it_runs() {
        let state = crate::sh::test_dir("projects-lead-of");
        join(&state, "cart@api", "shop").unwrap();
        let session = |address: &str| crate::peers::Session { address: address.to_string(), task: None, pane: None, status: None, agent: None, asks: None };
        let both = [session("lead"), session("shop.lead")];
        assert_eq!(lead_of(&state, "cart@api", "lead", &both).as_deref(), Some("shop.lead"));
        assert_eq!(lead_of(&state, "cart@api", "pay@api", &both), None, "a task is told as named");
        assert_eq!(lead_of(&state, "pay@api", "lead", &both), None, "a task outside the project tells the main lead");
        assert_eq!(lead_of(&state, "cart@api", "lead", &[session("lead")]), None, "with its Space closed the main lead hears it");
    }

    #[test]
    fn a_project_keeps_the_standing_its_own_lead_writes_and_refuses_it_to_anyone_else() {
        use crate::permit::Caller;
        let state = crate::sh::test_dir("projects-standing");
        start_in(&state, "shop", Some("A shop"), None, &["api"]).unwrap();
        crate::state::write(&file(&state, "billing"), json!({ "name": "billing", "goal": "Invoices", "repos": ["api"], "started": 3 }).to_string()).unwrap();
        assert_eq!(load(&state, "billing").map(|project| project.standing), Some(None), "a project kept before standings loads with none");
        let wrote = set_standing(&state, &Caller::ProjectLead("shop".to_string()), "shop", "  Milestone 2 of 4: 9 of 14 scenarios hold; next the cart  ", 1_000).unwrap();
        assert_eq!(wrote.standing, Some(Standing { text: "Milestone 2 of 4: 9 of 14 scenarios hold; next the cart".to_string(), at: 1_000 }));
        assert_eq!(load(&state, "shop").and_then(|project| project.standing).map(|standing| standing.at), Some(1_000), "the standing is kept in the project's file");
        assert!(shown(&state, "shop", &ready).unwrap().contains("standing  Milestone 2 of 4: 9 of 14 scenarios hold; next the cart"));
        assert!(set_standing(&state, &Caller::ProjectLead("billing".to_string()), "shop", "mine now", 2_000).unwrap_err().contains("its lead's to write"), "another project's lead writes only its own");
        assert!(set_standing(&state, &Caller::Task("cart@api".to_string()), "shop", "done", 2_000).is_err(), "a task never writes its project's standing");
        assert!(set_standing(&state, &Caller::ProjectLead("shop".to_string()), "shop", "line one\nline two", 2_000).unwrap_err().contains("one line"));
        assert!(set_standing(&state, &Caller::ProjectLead("shop".to_string()), "shop", "  ", 2_000).is_err());
        assert!(set_standing(&state, &Caller::Lead, "shop", "Milestone 3 of 4", 3_000).is_ok() && set_standing(&state, &Caller::User, "gone", "x", 3_000).is_err());
        assert_eq!(load(&state, "shop").and_then(|project| project.standing).map(|standing| standing.text).as_deref(), Some("Milestone 3 of 4"), "a refused write leaves the last standing");
    }

    #[test]
    fn a_project_lead_starts_tasks_only_into_its_project_and_never_starts_or_closes_one() {
        use crate::permit::Caller;
        let shop = Caller::ProjectLead("shop".to_string());
        assert!(may_start_in(&shop, Some("shop")).is_ok());
        assert!(may_start_in(&shop, None).unwrap_err().contains("--project shop"));
        assert!(may_start_in(&shop, Some("billing")).is_err());
        assert!(may_start_in(&Caller::Lead, None).is_ok() && may_start_in(&Caller::Task("cart@api".to_string()), Some("shop")).is_ok());
        assert!(may_run(&shop, "kebbie project close").unwrap_err().contains("the project lead of shop cannot"));
        assert_eq!((queues_as(&shop), queues_as(&Caller::Task("cart@api".to_string()))), (Caller::Lead, Caller::Task("cart@api".to_string())), "its start queues behind a running task as the lead's does");
        let main = include_str!("main.rs");
        let start = &main[main.find("Some(\"start\") => {").unwrap()..];
        let (checked, queued) = (start.find("projects::may_start_in(&caller, arguments.value(\"--project\"))?").unwrap(), start.find("tasks::queue_as(&projects::queues_as(&caller)").unwrap());
        assert!(checked < queued, "the project is checked before a start queues as the lead's");
        let command = include_str!("projects.rs");
        let command = &command[command.find("pub fn command(").unwrap()..command.find("#[cfg(test)]").unwrap()];
        assert!(command.contains("may_run(&crate::permit::caller(), \"kebbie project start\")?") && command.contains("may_run(&crate::permit::caller(), \"kebbie project close\")"), "project start and close ask who runs them");
        assert!(may_run(&Caller::Task("cart@api".to_string()), "kebbie project start").is_err() && may_run(&Caller::User, "kebbie project start").is_ok() && may_run(&Caller::Lead, "kebbie project start").is_ok());
    }

    #[test]
    fn a_start_refuses_what_would_leave_the_project_unable_to_run() {
        let state = crate::sh::test_dir("projects-refuse");
        assert!(start_in(&state, "Shop", Some("goal"), None, &["api"]).unwrap_err().contains("no project name"));
        assert!(start_in(&state, "shop", None, None, &["api"]).unwrap_err().contains("needs its goal or the plan"));
        assert!(start_in(&state, "shop", None, Some("Projects/plan.md"), &["api"]).unwrap_err().contains("--from names a note in the vault"));
        assert!(start_in(&state, "shop", Some("goal"), None, &[]).unwrap_err().contains("--repo"));
        assert!(start_in(&state, "shop", Some("goal"), None, &["api", "../api"]).unwrap_err().contains("not a repo's folder name"));
        assert!(load(&state, "shop").is_none(), "a refused start leaves no project behind");
        start_in(&state, "shop", Some("goal"), None, &["api"]).unwrap();
        assert!(start_in(&state, "shop", Some("again"), None, &["api"]).unwrap_err().contains("open already"));
    }
}

use std::path::Path;

use crate::sh::Result;
use crate::vault::Claim;
use crate::vault_card::Store;
use crate::vault_cli::{self, Cli, Released, Wrote};

pub fn open(cli: &Cli, task: &str, worktree: &Path, item: Option<&str>) -> Result<String> {
    cli.open(task, worktree, Some(task), item.filter(|item| vault_cli::is_note(item))).map(|opened| opened.path)
}

const STALE_TRIES: usize = 3;

// The note's text with a change applied, written over the etag it was read at and read again when someone wrote between; Ok(false) when the change leaves it as it is.
fn rewrite(store: &dyn Store, note: &str, change: impl Fn(&str) -> Option<String>) -> Result<bool> {
    for _ in 0..STALE_TRIES {
        let (text, etag) = store.read(note)?;
        let Some(changed) = change(&text).filter(|changed| *changed != text) else { return Ok(false) };
        if store.write(note, &etag, &changed)? == Wrote::Saved {
            return Ok(true);
        }
    }
    Err(format!("{note} changed under each of {STALE_TRIES} writes"))
}

fn split_front(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    Some((&rest[..end], &rest[end..]))
}

fn front_value(text: &str, name: &str) -> Option<String> {
    let (front, _) = split_front(text)?;
    front.lines().find_map(|line| line.strip_prefix(&format!("{name}:"))).map(|value| value.trim().trim_matches(['"', '\'']).to_string())
}

fn with_front(text: &str, name: &str, value: &str) -> Option<String> {
    let (front, rest) = split_front(text)?;
    let prefix = format!("{name}:");
    let quoted = serde_json::to_string(value).ok()?;
    let mut found = false;
    let lines: Vec<String> = front.lines().map(|line| if !found && line.starts_with(&prefix) {
        found = true;
        format!("{name}: {quoted}")
    } else {
        line.to_string()
    }).collect();
    found.then(|| format!("---\n{}{rest}", lines.join("\n")))
}

// The start prompt quoted under the template's goal heading, so a heading inside the prompt never splits the note; a goal already written is kept.
pub fn with_goal(text: &str, prompt: &str, template: &crate::item_template::Template) -> Option<String> {
    let quoted = prompt.trim().lines().map(|line| if line.trim().is_empty() { ">".to_string() } else { format!("> {line}") }).collect::<Vec<_>>().join("\n");
    if quoted.is_empty() {
        return None;
    }
    let key = template.goal_key()?;
    let body_at = split_front(text).map_or(0, |(front, _)| 4 + front.len() + 4);
    let (head, body) = text.split_at(body_at.min(text.len()));
    if !template.text(body, key).is_empty() {
        return None;
    }
    match template.replace(body, key, &quoted) {
        Some(body) => Some(format!("{head}{body}")),
        None => Some(format!("{}\n\n## {}\n\n{quoted}\n", text.trim_end(), template.heading(key)?)),
    }
}

// A new note gets the task's start prompt as its goal, so it says what the task is for whether or not the task ever writes in it.
pub fn seed(store: &dyn Store, note: &str, prompt: Option<&str>, template: &crate::item_template::Template) -> Result<bool> {
    let Some(prompt) = prompt.filter(|prompt| !prompt.trim().is_empty()) else { return Ok(false) };
    rewrite(store, note, |text| with_goal(text, prompt, template))
}

// The title the session gave itself replaces the placeholder, the task's name, that the note was opened with; a title someone wrote is kept.
pub fn name(store: &dyn Store, note: &str, task: &str, title: &str) -> Result<bool> {
    rewrite(store, note, |text| front_value(text, "title").filter(|stored| stored == task).and_then(|_| with_front(text, "title", title)))
}

fn named_file(state: &Path, address: &str) -> std::path::PathBuf {
    state.join("note-titles").join(address)
}

// The (address, note, task, title) of each task whose session title has not yet been offered to its note.
pub fn unnamed(state: &Path, tasks: &[(String, String, String)]) -> Vec<(String, String, String, String)> {
    tasks.iter().filter_map(|(address, task, title)| {
        let note = linked(state, address)?;
        let offered = std::fs::read_to_string(named_file(state, address)).ok();
        (offered.as_deref() != Some(title.as_str())).then(|| (address.clone(), note, task.clone(), title.clone()))
    }).collect()
}

// Each title is offered once: a note whose title was already changed keeps it, and the offer is not repeated.
pub fn name_all(store: &dyn Store, state: &Path, unnamed: &[(String, String, String, String)]) {
    for (address, note, task, title) in unnamed {
        match name(store, note, task, title) {
            Ok(_) => {
                let _ = crate::state::write(&named_file(state, address), title);
            }
            Err(error) => vault_cli::warn_log(state, &format!("{address}: {note} did not take its title ({error})")),
        }
    }
}

// A started/ entry holds one item per line: the task's vault note, and the backlog item it came from when that is not the note.
pub fn items(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|item| !item.is_empty()).map(str::to_string).collect()
}

pub fn note_in(text: &str) -> Option<String> {
    items(text).into_iter().find(|item| vault_cli::is_note(item))
}

pub fn linked(state: &Path, address: &str) -> Option<String> {
    std::fs::read_to_string(state.join("started").join(address)).ok().and_then(|text| note_in(&text))
}

fn halves(state: &Path, task: &str, address: &str) -> Vec<String> {
    let prefix = format!("{task}@");
    std::fs::read_dir(state.join("started")).into_iter().flatten().flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| name.starts_with(&prefix) && name != address)
        .collect()
}

// One task across repos has one note: a half started after another takes the note the first one opened.
pub fn shared(state: &Path, task: &str, address: &str) -> Option<String> {
    halves(state, task, address).iter().find_map(|half| linked(state, half))
}

pub fn held_elsewhere(state: &Path, task: &str, address: &str, note: &str) -> bool {
    halves(state, task, address).iter().any(|half| linked(state, half).as_deref() == Some(note))
}

pub fn log_line(task: &str, commits: &[(String, String)]) -> String {
    format!("{task}: {}", commits.iter().map(|(_, subject)| subject.as_str()).collect::<Vec<_>>().join("; "))
}

// `git log --format=%h %s` lines as (sha, subject).
pub fn commits(log: &str) -> Vec<(String, String)> {
    log.lines().filter_map(|line| line.split_once(' ').map(|(sha, subject)| (sha.to_string(), subject.to_string()))).collect()
}

// Ok(None) when there is nothing to log, Ok(Some(path)) for the log note written.
pub fn log_push(cli: &Cli, worktree: &Path, task: &str, log: &str) -> std::result::Result<Option<String>, String> {
    let commits = commits(log);
    if commits.is_empty() {
        return Ok(None);
    }
    let shas: Vec<&str> = commits.iter().map(|(sha, _)| sha.as_str()).collect();
    cli.log(worktree, Some(task), &log_line(task, &commits), &shas).map(Some)
}

pub fn logged_text(logged: &std::result::Result<Option<String>, String>) -> String {
    match logged {
        Ok(Some(path)) => path.clone(),
        Ok(None) => String::new(),
        Err(error) => format!("not written ({error}); write it with the vault's log tool"),
    }
}

// Ok(Some(claim)) is another machine's claim, which a start refuses without --anyway; a vault without claims claims nothing.
pub fn claim(cli: &Cli, note: &str, task: &str, repo: &str, anyway: bool) -> std::result::Result<Option<Claim>, String> {
    if !cli.claims {
        return Ok(None);
    }
    cli.claim(note, task, repo, anyway).map(|claimed| match claimed {
        vault_cli::Claimed::Mine => None,
        vault_cli::Claimed::Held(claim) => Some(claim),
    })
}

// Held when another machine has taken the note over, so this machine leaves it as it is; a failed release is logged and lets the end go on.
pub fn release(cli: &Cli, state: &Path, note: &str, task: &str) -> Released {
    if !cli.claims {
        return Released::Done;
    }
    cli.release(note, task).unwrap_or_else(|error| {
        vault_cli::warn_log(state, &format!("{note}: its claim was not cleared ({error})"));
        Released::Done
    })
}

// A claim of this same task under a machine name kebbie no longer goes by, such as the host's name before [machine] name was set, would keep a done task's note open for good.
pub fn release_at_done(cli: &Cli, state: &Path, note: &str, task: &str, repo: &str) -> Released {
    match release(cli, state, note, task) {
        Released::Held(claim) if claim.task == task && claim.repo == repo => cli.release_whoever(note).unwrap_or_else(|error| {
            vault_cli::warn_log(state, &format!("{note}: the claim {} wrote for {task} was not cleared ({error})", claim.machine));
            Released::Held(claim)
        }),
        released => released,
    }
}

pub fn gone_text(note: &str) -> String {
    format!("{note} is gone from the vault, and its claim with it")
}

// A push or a ready report renews the task's claim, so a note still worked on never reads as stale on the other machine.
pub fn heartbeat(cli: &Cli, state: &Path, address: &str) {
    let Some(note) = linked(state, address).filter(|_| cli.claims) else { return };
    let (task, repo) = address.rsplit_once('@').unwrap_or((address, ""));
    match claim(cli, &note, task, repo, false) {
        Ok(None) => {}
        Ok(Some(held)) => vault_cli::warn_log(state, &format!("{address}: {note} is held by {} · {}, so its claim was not renewed", held.machine, held.task)),
        Err(error) => vault_cli::warn_log(state, &format!("{address}: the claim on {note} was not renewed ({error})")),
    }
}

pub fn refusal(note: &str, claim: &Claim, today: i64) -> String {
    crate::notice::Notice::new(crate::notice::Tone::You, format!("Not started: {} works on it", claim.machine))
        .next("Its vault note is claimed by kebbie on another machine.")
        .you("Start it with --anyway to work on it here too, or pick another item.")
        .detail("note", note).detail("claim", format!("{} since {}", claim.shown(today), claim.since)).to_string()
}

pub fn held_text(note: &str, claim: &Claim, today: i64) -> String {
    format!("{note} is left as it is: {}", claim.shown(today))
}

pub fn close(cli: &Cli, note: &str) -> std::result::Result<String, String> {
    cli.close(note).map(|path| if path.is_empty() { note.to_string() } else { path })
}

pub fn to_backlog(cli: &Cli, note: &str) -> std::result::Result<String, String> {
    cli.backlog(note).map(|path| if path.is_empty() { note.to_string() } else { path })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault_cli::fake::Fake;

    fn link(state: &Path, address: &str, item: &str) {
        std::fs::create_dir_all(state.join("started")).unwrap();
        std::fs::write(state.join("started").join(address), item).unwrap();
    }

    #[test]
    fn a_start_with_the_vault_on_opens_a_note_for_the_task() {
        let fake = Fake::new("start");
        fake.answer("task-open", r#"{"path":"Projects/kebbie-billing.md","created":true,"repo":"kebbie","area":"kebbie"}"#);
        assert_eq!(open(&fake.cli, "billing", Path::new("/src/wt1.kebbie"), None).unwrap(), "Projects/kebbie-billing.md");
        assert_eq!(open(&fake.cli, "billing", Path::new("/src/wt1.kebbie"), Some("local:Fix login")).unwrap(), "Projects/kebbie-billing.md");
        assert_eq!(fake.calls(), ["task open --name billing --cwd /src/wt1.kebbie --branch=billing"; 2], "a local item or a Linear id is no vault note to claim");
    }

    #[test]
    fn a_start_from_a_vault_backlog_item_claims_that_note() {
        let fake = Fake::new("claim");
        fake.answer("task-open", r#"{"path":"Projects/kebbie-refunds.md","created":false,"repo":"kebbie","area":"kebbie"}"#);
        assert_eq!(open(&fake.cli, "refunds", Path::new("/src/wt2.kebbie"), Some("Projects/kebbie-refunds.md")).unwrap(), "Projects/kebbie-refunds.md");
        assert_eq!(fake.calls(), ["task open --name refunds --cwd /src/wt2.kebbie --branch=refunds --note=Projects/kebbie-refunds.md"]);
    }

    #[test]
    fn a_started_entry_keeps_the_note_next_to_the_backlog_item_it_came_from() {
        assert_eq!(items("Projects/kebbie-billing.md\nlocal:Fix login\n"), ["Projects/kebbie-billing.md", "local:Fix login"]);
        assert_eq!(note_in("local:Fix login\nProjects/kebbie-billing.md").as_deref(), Some("Projects/kebbie-billing.md"));
        assert_eq!(note_in("ABC-12"), None);
        assert_eq!(items("Projects/old.md"), ["Projects/old.md"], "an entry from before reads as it did");
    }

    #[test]
    fn the_halves_of_one_task_share_one_note() {
        let fake = Fake::new("halves");
        let state = fake.state();
        assert_eq!(shared(&state, "billing", "billing@api"), None);
        link(&state, "billing@web", "Projects/web-billing.md\nlocal:Fix login");
        link(&state, "billingx@other", "Projects/other.md");
        assert_eq!(shared(&state, "billing", "billing@api").as_deref(), Some("Projects/web-billing.md"));
        assert_eq!(shared(&state, "billing", "billing@web"), None, "a half is no other half of itself");
        assert!(held_elsewhere(&state, "billing", "billing@api", "Projects/web-billing.md"));
        assert!(!held_elsewhere(&state, "billing", "billing@web", "Projects/web-billing.md"));
        assert!(!held_elsewhere(&state, "billing", "billing@api", "Projects/other.md"));
    }

    #[test]
    fn a_push_logs_one_line_of_its_commit_subjects_with_their_shas() {
        let fake = Fake::new("push");
        fake.answer("log-append", r#"{"path":"Log/kebbie-logg.md"}"#);
        let said = logged_text(&log_push(&fake.cli, Path::new("/src/wt1.kebbie"), "billing", "a1b2c3d Add refunds\ne4f5a6b Show refunds on the invoice"));
        assert_eq!(said, "Log/kebbie-logg.md");
        assert_eq!(fake.calls(), ["log append --cwd /src/wt1.kebbie --branch=billing --line=billing: Add refunds; Show refunds on the invoice --commit a1b2c3d --commit e4f5a6b"]);
        fake.fail("log-append", "S3 unreachable");
        assert!(logged_text(&log_push(&fake.cli, Path::new("/src/wt1.kebbie"), "billing", "a1b2c3d Add refunds")).contains("not written (vault log append: S3 unreachable)"), "a failing vault never fails the push");
        assert_eq!(log_push(&fake.cli, Path::new("/src/wt1.kebbie"), "billing", ""), Ok(None));
    }

    #[test]
    fn done_closes_the_note_without_checking_its_sections() {
        let fake = Fake::new("done");
        fake.answer("task-close", r#"{"path":"Archive/kebbie-billing.md"}"#);
        assert_eq!(close(&fake.cli, "Projects/kebbie-billing.md").unwrap(), "Archive/kebbie-billing.md");
        assert_eq!(fake.calls(), ["task close Projects/kebbie-billing.md"]);
    }

    #[test]
    fn a_vault_without_claims_is_never_asked_to_claim_or_release() {
        let fake = Fake::new("no-claims");
        let state = fake.state();
        assert_eq!(claim(&fake.cli, "Projects/x.md", "billing", "api", false), Ok(None));
        assert_eq!(release(&fake.cli, &state, "Projects/x.md", "billing"), Released::Done);
        link(&state, "billing@api", "Projects/x.md");
        heartbeat(&fake.cli, &state, "billing@api");
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
    }

    #[test]
    fn a_release_that_fails_is_logged_and_never_holds_the_end_up() {
        let fake = Fake::new("release-down");
        let state = fake.state();
        fake.fail("task-release", "S3 unreachable");
        assert_eq!(release(&fake.claiming(), &state, "Projects/x.md", "billing"), Released::Done);
        assert!(std::fs::read_to_string(state.join("vault.log")).unwrap().contains("Projects/x.md: its claim was not cleared (vault task release: S3 unreachable)"));
    }

    #[test]
    fn a_push_or_a_ready_report_renews_the_tasks_claim() {
        let fake = Fake::new("heartbeat");
        let state = fake.state();
        heartbeat(&fake.claiming(), &state, "billing@api");
        assert!(fake.calls().is_empty(), "a task without a vault note renews nothing");
        link(&state, "billing@api", "Projects/api-billing.md\nlocal:Fix login");
        fake.answer("task-claim", r#"{"path":"Projects/api-billing.md","claimed":true,"claim":{"machine":"mac","task":"billing","repo":"api","since":"2026-10-20T08:00:00Z"}}"#);
        heartbeat(&fake.claiming(), &state, "billing@api");
        assert_eq!(fake.calls(), ["task claim Projects/api-billing.md --machine mac --task billing --repo api"]);
        fake.answer("task-claim", r#"{"path":"Projects/api-billing.md","claimed":false,"claim":{"machine":"devbox","task":"x","since":"2026-10-21T08:00:00Z"}}"#);
        heartbeat(&fake.claiming(), &state, "billing@api");
        assert!(std::fs::read_to_string(state.join("vault.log")).unwrap().contains("held by devbox · x, so its claim was not renewed"), "a heartbeat never takes a note over");
        let report = include_str!("report.rs");
        assert!(report.contains("crate::task_note::heartbeat(&cli, &state, &me)"));
    }

    #[test]
    fn the_refusal_names_the_machine_the_task_and_the_override() {
        let held = Claim { machine: "devbox".to_string(), task: "search".to_string(), repo: "web".to_string(), since: "2026-10-20T08:00:00Z".to_string(), updated: String::new() };
        let today = crate::backlog::epoch_day("2026-10-22").unwrap();
        let said = refusal("Projects/x.md", &held, today);
        assert!(said.contains("Not started: devbox works on it") && said.contains("--anyway") && said.contains("working on devbox · search since 2026-10-20T08:00:00Z") && said.contains("Projects/x.md"), "{said}");
        assert_eq!(held_text("Projects/x.md", &held, today), "Projects/x.md is left as it is: working on devbox · search");
        assert_eq!(gone_text("Projects/x.md"), "Projects/x.md is gone from the vault, and its claim with it");
    }

    #[test]
    fn a_reset_puts_the_note_back_in_the_backlog() {
        let fake = Fake::new("reset");
        fake.answer("task-backlog", r#"{"path":"Projects/kebbie-billing.md"}"#);
        assert_eq!(to_backlog(&fake.cli, "Projects/kebbie-billing.md").unwrap(), "Projects/kebbie-billing.md");
        assert_eq!(fake.calls(), ["task backlog Projects/kebbie-billing.md"]);
    }

    // KEBBIE_VAULT_E2E=<wrapper> VAULT_PATH=<scratch vault> cargo test -- --ignored real_vault; the wrapper's folder holds wt1.orchard, a worktree of a repo the vault knows.
    #[test]
    #[ignore]
    fn real_vault_open_log_done_close() {
        let Some(wrapper) = std::env::var_os("KEBBIE_VAULT_E2E").map(std::path::PathBuf::from) else { return };
        let vault = std::path::PathBuf::from(std::env::var("VAULT_PATH").expect("VAULT_PATH names the scratch vault"));
        let worktree = wrapper.parent().unwrap().join("wt1.orchard");
        let cli = Cli::new(vec![wrapper.to_string_lossy().to_string()]);
        let state = std::env::temp_dir().join(format!("kebbie-e2e-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let address = "prune@orchard";
        let probe = cli.probe(true).unwrap();
        assert!(probe.on(), "{probe:?}");
        let note = open(&cli, "prune", &worktree, None).unwrap();
        eprintln!("opened {note}");
        link(&state, address, &note);
        let file = vault.join(&note);
        let skeleton = std::fs::read_to_string(&file).unwrap();
        eprintln!("{skeleton}");
        let sha = crate::sh::run("git", &["rev-parse", "--short", "HEAD"], Some(&worktree)).unwrap();
        let logged = log_push(&cli, &worktree, "prune", &format!("{sha} Track the pruning")).unwrap().unwrap();
        let log = std::fs::read_to_string(vault.join(&logged)).unwrap();
        eprintln!("logged in {logged}: {}", log.lines().last().unwrap_or_default());
        assert!(log.contains(&sha) && log.contains("prune: Track the pruning"), "{log}");
        let closed = close(&cli, &note).unwrap();
        eprintln!("closed to {closed}");
        assert!(closed.starts_with("Archive/") && vault.join(&closed).exists() && !file.exists());
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_log_line_is_the_subjects_joined_and_the_commits_are_read_from_gits_short_log() {
        let parsed = commits("a1b2c3d Add refunds\ne4f5a6b Show refunds; twice\n\nnosubject\n");
        assert_eq!(parsed, [("a1b2c3d".to_string(), "Add refunds".to_string()), ("e4f5a6b".to_string(), "Show refunds; twice".to_string())]);
        assert_eq!(log_line("billing", &parsed), "billing: Add refunds; Show refunds; twice");
        assert_eq!(log_line("billing", &[]), "billing: ");
        assert_eq!(items("  \n Projects/x.md \n\n local:y \n"), ["Projects/x.md", "local:y"]);
    }

    struct Memory {
        text: std::cell::RefCell<String>,
        stale: std::cell::Cell<usize>,
    }

    impl Memory {
        fn new(text: &str) -> Self {
            Self { text: std::cell::RefCell::new(text.to_string()), stale: std::cell::Cell::new(0) }
        }
    }

    impl Store for Memory {
        fn read(&self, _key: &str) -> Result<(String, String)> {
            Ok((self.text.borrow().clone(), "etag".to_string()))
        }

        fn write(&self, _key: &str, _etag: &str, text: &str) -> Result<Wrote> {
            if self.stale.get() > 0 {
                self.stale.set(self.stale.get() - 1);
                self.text.borrow_mut().push_str("\nthe task's own line\n");
                return Ok(Wrote::Stale);
            }
            *self.text.borrow_mut() = text.to_string();
            Ok(Wrote::Saved)
        }

        fn close(&self, key: &str) -> Result<String> {
            Ok(key.to_string())
        }
    }

    const OPENED: &str = "---\ntitle: fault-cfff82\nstatus: active\nkind: task\n---\n\n## Bakgrund\n\n## Mål\n\n## Det vi vet\n\n## Källa\n";

    fn swedish() -> crate::item_template::Template {
        crate::item_template::Template::parse(r#"{"sections":[{"key":"background","heading":"Bakgrund","required":true},{"key":"goal","heading":"Mål","required":true},{"key":"known","heading":"Det vi vet","required":false},{"key":"source","heading":"Källa","required":true}]}"#).unwrap()
    }

    #[test]
    fn a_new_note_says_what_the_task_is_for_from_its_start_prompt() {
        let vault = Memory::new(OPENED);
        vault.stale.set(1);
        let prompt = "Show disk warnings on the board\n\n## Not a heading of the note\nkeep it short";
        assert!(seed(&vault, "Projects/kebbie-fault-cfff82.md", Some(prompt), &swedish()).unwrap());
        let text = vault.text.borrow().clone();
        assert!(text.contains("## Mål\n\n> Show disk warnings on the board\n>\n> ## Not a heading of the note\n> keep it short\n\n## Det vi vet"), "{text}");
        assert!(text.starts_with("---\ntitle: fault-cfff82\n"), "the frontmatter stays as opened: {text}");
        assert!(text.contains("the task's own line"), "a write that lost to the task's own is read again, not over it: {text}");
        assert!(!seed(&vault, "Projects/kebbie-fault-cfff82.md", Some("Another goal"), &swedish()).unwrap(), "a goal already written is kept");
        assert!(!vault.text.borrow().contains("Another goal"));
        assert!(!seed(&Memory::new(OPENED), "n.md", None, &swedish()).unwrap(), "a start without a prompt has no goal to write");
    }

    #[test]
    fn a_note_without_the_goal_heading_gets_one() {
        let vault = Memory::new("---\ntitle: billing\n---\n\n## Decisions\n");
        assert!(seed(&vault, "n.md", Some("Bill monthly"), &crate::item_template::Template::builtin()).unwrap());
        assert!(vault.text.borrow().ends_with("## Decisions\n\n## Goal\n\n> Bill monthly\n"), "{}", vault.text.borrow());
    }

    #[test]
    fn the_sessions_title_replaces_the_placeholder_title_once() {
        let state = std::env::temp_dir().join(format!("kebbie-note-titles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        link(&state, "fault-cfff82@kebbie", "Projects/kebbie-fault-cfff82.md");
        let tasks = [("fault-cfff82@kebbie".to_string(), "fault-cfff82".to_string(), "Fill new task notes".to_string()), ("other@kebbie".to_string(), "other".to_string(), "No note".to_string())];
        let vault = Memory::new(OPENED);
        let unnamed = unnamed(&state, &tasks);
        assert_eq!(unnamed.len(), 1, "a task without a note has no title to write");
        name_all(&vault, &state, &unnamed);
        assert!(vault.text.borrow().starts_with("---\ntitle: \"Fill new task notes\"\nstatus: active\n"), "{}", vault.text.borrow());
        assert!(super::unnamed(&state, &tasks).is_empty(), "a title is offered once");
        let renamed = Memory::new("---\ntitle: Disk warnings on the board\n---\n");
        assert!(!name(&renamed, "n.md", "fault-cfff82", "Fill new task notes").unwrap(), "a title someone wrote is kept");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_task_start_writes_the_goal_into_the_note_it_opens() {
        let launch = include_str!("tasks/launch.rs");
        let start = &launch[launch.find("fn launch_new(").unwrap()..];
        assert!(start[..start.find("\n}\n").unwrap()].contains("seed_goal(cli, &note, prompt)"), "launch_new seeds the note it opened");
        let cards = include_str!("vault_card.rs");
        assert!(cards.contains("crate::task_note::name_all(&cli, state, &unnamed)"), "the vault routine names notes");
    }
}

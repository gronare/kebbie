use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::sh::Result;
use crate::vault_card::Store;
use crate::vault_cli::Wrote;

// A task's history lives once, in its note: the vault's when it has one, else kebbie's own in its state, both with a Decisions section. kebbie writes every line itself, since a task's agent asked to record a decision on its own work (no review, say) is refused by its auto-mode check.
#[derive(Debug, PartialEq)]
pub enum Note {
    Vault(String),
    Local(PathBuf),
    Written,
}

pub const HEADING: &str = "## Decisions";
const STALE_TRIES: usize = 3;

pub fn local_file(state: &Path, address: &str) -> PathBuf {
    state.join("notes").join(format!("{address}.md"))
}

fn told_file(state: &Path, address: &str) -> PathBuf {
    state.join("decisions-told").join(address)
}

pub fn of(state: &Path, address: &str) -> Note {
    match crate::task_note::linked(state, address) {
        Some(note) => Note::Vault(note),
        None => Note::Local(local_file(state, address)),
    }
}

// The vault note takes the line through the vault command; when it cannot, kebbie's own note keeps it, so no decision ever waits on an agent to write it.
pub fn write(state: &Path, address: &str, line: &str, now: u64) -> Result<Note> {
    let vault = match of(state, address) {
        Note::Vault(_) => crate::vault_cli::detect(),
        _ => None,
    };
    write_with(state, address, line, now, vault.as_ref().map(|cli| cli as &dyn Store))
}

fn write_with(state: &Path, address: &str, line: &str, now: u64, vault: Option<&dyn Store>) -> Result<Note> {
    let local = local_file(state, address);
    let told = told_file(state, address);
    let known = [&local, &told].iter().map(|file| fs::read_to_string(file).unwrap_or_default()).collect::<Vec<_>>().join("\n");
    if known.lines().any(|known| known == line || known.strip_prefix("- ").and_then(|dated| dated.split_once(": ")).is_some_and(|(_, said)| said == line)) {
        return Ok(Note::Written);
    }
    let dated = format!("- {}: {line}", crate::issues::today(now));
    if let Note::Vault(key) = of(state, address) {
        match vault.ok_or_else(|| "the vault command is not on".to_string()).and_then(|vault| write_into(vault, &key, &dated)) {
            Ok(()) => {
                if !told.exists() {
                    crate::state::write(&told, String::new())?;
                }
                let mut opened = fs::OpenOptions::new().append(true).open(&told).map_err(|error| format!("{}: {error}", told.display()))?;
                writeln!(opened, "{line}").map_err(|error| format!("{}: {error}", told.display()))?;
                return Ok(Note::Vault(key));
            }
            Err(error) => crate::vault_cli::warn_log(state, &format!("{address}: {key} did not take the decision, so kebbie's own note {} keeps it ({error}): {line}", local.display())),
        }
    }
    append(&local, address, &dated)?;
    Ok(Note::Local(local))
}

fn write_into(vault: &dyn Store, key: &str, dated: &str) -> Result<()> {
    for _ in 0..STALE_TRIES {
        let (text, etag) = vault.read(key)?;
        if vault.write(key, &etag, &with_decision(&text, dated))? == Wrote::Saved {
            return Ok(());
        }
    }
    Err(format!("{key} changed under each of {STALE_TRIES} writes"))
}

fn is_heading(line: &str) -> bool {
    line.trim_end().eq_ignore_ascii_case(HEADING)
}

// The line goes last in the note's Decisions section, which is added at the end of a note that has none.
pub fn with_decision(text: &str, line: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(head) = lines.iter().position(|known| is_heading(known)) else {
        return format!("{}\n\n{HEADING}\n\n{line}\n", text.trim_end());
    };
    let end = lines[head + 1..].iter().position(|known| known.starts_with("# ") || known.starts_with("## ")).map_or(lines.len(), |at| head + 1 + at);
    let mut last = end;
    while last > head + 1 && lines[last - 1].trim().is_empty() {
        last -= 1;
    }
    let mut out: Vec<&str> = lines[..last].to_vec();
    if last == head + 1 {
        out.push("");
    }
    out.push(line);
    if end < lines.len() {
        out.push("");
        out.extend(&lines[end..]);
    }
    format!("{}\n", out.join("\n"))
}

fn append(file: &Path, address: &str, line: &str) -> Result<()> {
    let fresh = !file.exists();
    if fresh {
        crate::state::write(file, format!("# {address}\n\n## Decisions\n\n"))?;
    }
    let mut opened = fs::OpenOptions::new().append(true).open(file).map_err(|error| format!("{}: {error}", file.display()))?;
    writeln!(opened, "{line}").map_err(|error| format!("{}: {error}", file.display()))
}

// A task that ends takes its note to notes/ended/, so a later task by the same name starts a note of its own.
pub fn archive(state: &Path, address: &str, now: u64) {
    let _ = fs::remove_file(told_file(state, address));
    let file = local_file(state, address);
    if file.exists() {
        let ended = state.join("notes/ended").join(format!("{address}.{now}.md"));
        if let Err(error) = crate::state::private_dir(&state.join("notes/ended")).and_then(|_| fs::rename(&file, &ended).map_err(|error| error.to_string())) {
            eprintln!("kebbie: {address}'s note stays in {}: {error}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeVault {
        text: RefCell<String>,
        stale: RefCell<usize>,
        refuse: bool,
    }

    impl FakeVault {
        fn new(text: &str) -> Self {
            Self { text: RefCell::new(text.to_string()), stale: RefCell::new(0), refuse: false }
        }
    }

    impl Store for FakeVault {
        fn read(&self, _key: &str) -> Result<(String, String)> {
            if self.refuse {
                return Err("vault read: offline".to_string());
            }
            Ok((self.text.borrow().clone(), "etag".to_string()))
        }

        fn write(&self, _key: &str, _etag: &str, text: &str) -> Result<Wrote> {
            if *self.stale.borrow() > 0 {
                *self.stale.borrow_mut() -= 1;
                self.text.borrow_mut().push_str("the task's own edit\n");
                return Ok(Wrote::Stale);
            }
            *self.text.borrow_mut() = text.to_string();
            Ok(Wrote::Saved)
        }

        fn close(&self, key: &str) -> Result<String> {
            Ok(key.to_string())
        }
    }

    fn linked(state: &Path, address: &str, note: &str) {
        fs::create_dir_all(state.join("started")).unwrap();
        fs::write(state.join("started").join(address), format!("{note}\n")).unwrap();
    }

    const NOTE: &str = "---\ntitle: billing\nstatus: active\n---\n\n## Bakgrund\n\nVAT.\n\n## Källa\n\nbranch billing\n";

    #[test]
    fn without_a_vault_note_kebbie_keeps_the_tasks_decisions_in_its_own_note() {
        let state = crate::sh::test_dir("decisions-local");
        let note = write(&state, "billing@app", "recipe: small fix, because one function and its test (the lead)", 1_792_670_400).unwrap();
        assert_eq!(note, Note::Local(state.join("notes/billing@app.md")));
        write(&state, "billing@app", "review suggested: changes how VAT is rounded", 1_792_670_400).unwrap();
        assert_eq!(fs::read_to_string(state.join("notes/billing@app.md")).unwrap(), "# billing@app\n\n## Decisions\n\n- 2026-10-22: recipe: small fix, because one function and its test (the lead)\n- 2026-10-22: review suggested: changes how VAT is rounded\n");
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn kebbie_writes_the_no_review_line_into_the_tasks_vault_note_itself() {
        let state = crate::sh::test_dir("decisions-vault");
        linked(&state, "billing@app", "Projects/app-billing.md");
        let vault = FakeVault::new(NOTE);
        let note = write_with(&state, "billing@app", "no review: wording in two templates", 1_792_670_400, Some(&vault)).unwrap();
        assert_eq!(note, Note::Vault("Projects/app-billing.md".to_string()));
        assert_eq!(*vault.text.borrow(), format!("{}\n## Decisions\n\n- 2026-10-22: no review: wording in two templates\n", NOTE));
        write_with(&state, "billing@app", "obstacle o1 (no fixture): decided by the investigator", 1_792_756_800, Some(&vault)).unwrap();
        assert!(vault.text.borrow().ends_with("## Decisions\n\n- 2026-10-22: no review: wording in two templates\n- 2026-10-23: obstacle o1 (no fixture): decided by the investigator\n"), "{}", vault.text.borrow());
        assert!(!state.join("notes").exists(), "the vault note holds it, kebbie's own note none");
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn a_decision_goes_last_in_the_notes_decisions_section_wherever_it_stands() {
        let text = "## Mål\n\nfast\n\n## Decisions\n\n- 2026-10-22: recipe: small fix\n\n\n## Källa\n\nbranch\n";
        assert_eq!(with_decision(text, "- 2026-10-23: no review: wording"), "## Mål\n\nfast\n\n## Decisions\n\n- 2026-10-22: recipe: small fix\n- 2026-10-23: no review: wording\n\n## Källa\n\nbranch\n");
        assert_eq!(with_decision("## Decisions\n## Källa\n", "- x"), "## Decisions\n\n- x\n\n## Källa\n");
        assert_eq!(with_decision("# billing\n", "- x"), "# billing\n\n## Decisions\n\n- x\n");
    }

    #[test]
    fn a_note_the_task_edits_meanwhile_is_read_again_and_keeps_both() {
        let state = crate::sh::test_dir("decisions-stale");
        linked(&state, "billing@app", "Projects/app-billing.md");
        let vault = FakeVault::new(NOTE);
        *vault.stale.borrow_mut() = 2;
        write_with(&state, "billing@app", "no review: wording", 1_792_670_400, Some(&vault)).unwrap();
        let text = vault.text.borrow();
        assert!(text.contains("the task's own edit\nthe task's own edit\n") && text.ends_with("- 2026-10-22: no review: wording\n"), "{text}");
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn a_vault_that_cannot_take_the_line_leaves_it_in_kebbies_own_note_never_with_an_agent() {
        let state = crate::sh::test_dir("decisions-fallback");
        linked(&state, "billing@app", "Projects/app-billing.md");
        let refusing = FakeVault { refuse: true, ..FakeVault::new(NOTE) };
        assert_eq!(write_with(&state, "billing@app", "no review: wording", 1_792_670_400, Some(&refusing)).unwrap(), Note::Local(local_file(&state, "billing@app")));
        let stale = FakeVault::new(NOTE);
        *stale.stale.borrow_mut() = STALE_TRIES;
        write_with(&state, "billing@app", "review suggested: VAT", 1_792_670_400, Some(&stale)).unwrap();
        write_with(&state, "billing@app", "recipe: small fix, because one function (the lead)", 1_792_670_400, None).unwrap();
        assert_eq!(fs::read_to_string(local_file(&state, "billing@app")).unwrap(), "# billing@app\n\n## Decisions\n\n- 2026-10-22: no review: wording\n- 2026-10-22: review suggested: VAT\n- 2026-10-22: recipe: small fix, because one function (the lead)\n");
        assert!(fs::read_to_string(state.join("vault.log")).unwrap().contains("Projects/app-billing.md did not take the decision"));
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn a_line_the_note_holds_already_is_not_written_again() {
        let state = crate::sh::test_dir("decisions-once");
        write(&state, "billing@app", "no review: wording", 1_792_670_400).unwrap();
        assert_eq!(write(&state, "billing@app", "no review: wording", 1_792_756_800).unwrap(), Note::Written, "a second ready on the same commit");
        linked(&state, "search@app", "Projects/app-search.md");
        let vault = FakeVault::new(NOTE);
        write_with(&state, "search@app", "no review: wording", 1_792_670_400, Some(&vault)).unwrap();
        assert_eq!(write_with(&state, "search@app", "no review: wording", 1_792_670_400, Some(&vault)).unwrap(), Note::Written);
        assert_eq!(vault.text.borrow().matches("no review: wording").count(), 1);
        archive(&state, "search@app", 1_792_670_400);
        assert_eq!(write_with(&state, "search@app", "no review: wording", 1_792_670_400, Some(&vault)).unwrap(), Note::Vault("Projects/app-search.md".to_string()), "a later task by the name starts afresh");
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn a_codex_tasks_vault_note_takes_the_line_from_kebbie_too() {
        let state = crate::sh::test_dir("decisions-codex");
        linked(&state, "billing@app", "Projects/app-billing.md");
        crate::state::write(&state.join("sessions/billing@app"), r#"{"session":null,"mode":null,"profile":"codex-build","agent":"codex"}"#).unwrap();
        let vault = FakeVault::new(NOTE);
        assert_eq!(write_with(&state, "billing@app", "no review: wording", 1_792_670_400, Some(&vault)).unwrap(), Note::Vault("Projects/app-billing.md".to_string()));
        assert!(vault.text.borrow().ends_with("- 2026-10-22: no review: wording\n"));
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn a_task_that_ends_leaves_its_note_behind_and_a_later_one_by_its_name_starts_its_own() {
        let state = crate::sh::test_dir("decisions-ended");
        write(&state, "billing@app", "recipe: small fix, because the old one (the lead)", 1_792_670_400).unwrap();
        archive(&state, "billing@app", 1_792_670_400);
        assert!(!local_file(&state, "billing@app").exists());
        assert!(fs::read_to_string(state.join("notes/ended/billing@app.1792670400.md")).unwrap().contains("because the old one"));
        write(&state, "billing@app", "recipe: research, because a new question (the lead)", 1_792_756_800).unwrap();
        assert_eq!(fs::read_to_string(local_file(&state, "billing@app")).unwrap(), "# billing@app\n\n## Decisions\n\n- 2026-10-23: recipe: research, because a new question (the lead)\n");
        archive(&state, "search@app", 1_792_670_400);
        let _ = fs::remove_dir_all(state);
    }

    #[test]
    fn no_decision_is_ever_handed_to_a_tasks_agent_to_write() {
        let source = include_str!("decisions.rs");
        let code = &source[..source.find("#[cfg(test)]").unwrap()];
        assert!(!code.contains("with the vault tools") && !code.contains("Write into") && !code.contains("pub fn for_the_task"), "kebbie writes its decisions itself");
        for caller in [include_str!("assessment.rs"), include_str!("report.rs"), include_str!("obstacle.rs"), include_str!("recipe.rs")] {
            assert!(!caller.contains("decisions section of your note"), "a caller asks an agent to write a decision");
        }
    }
}

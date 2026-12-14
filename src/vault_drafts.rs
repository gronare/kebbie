use std::path::{Path, PathBuf};

use crate::backlog::Entry;
use crate::backlog_file::State;
use crate::sh::Result;
use crate::vault_machines::Machine;

pub const EVERY: u64 = 30;

const WHO: &str = "kebbie, for a draft written straight into the vault,";

fn file(state: &Path) -> PathBuf {
    state.join("vault-drafts-seen.json")
}

fn seen(state: &Path) -> Option<Vec<String>> {
    std::fs::read_to_string(file(state)).ok().and_then(|raw| serde_json::from_str(&raw).ok())
}

// A vault note that waits to be written out and no one is writing yet; a row kebbie keeps is the lead's to file.
fn draft(entry: &Entry) -> bool {
    entry.source == "vault" && entry.shape.state == Some(State::ToWrite) && entry.shape.writing.is_none() && !entry.shape.kept
}

// One machine writes the vault's drafts out, so two writers never edit the same note: the ideas machine, else the first by name.
pub fn writes_here(machines: &[Machine], me: &str) -> bool {
    let chosen = machines.iter().find(|machine| machine.ideas).or_else(|| machines.iter().min_by_key(|machine| machine.name.to_lowercase()));
    chosen.is_none_or(|machine| machine.name.eq_ignore_ascii_case(me))
}

// The drafts to hand to the writer, and what is seen after: the first round only learns the drafts that wait already, as those wait on w.
pub fn new_drafts<'a>(entries: &'a [Entry], seen: Option<&[String]>) -> (Vec<&'a Entry>, Vec<String>) {
    let drafts: Vec<&Entry> = entries.iter().filter(|entry| draft(entry)).collect();
    let Some(seen) = seen else {
        return (Vec::new(), drafts.iter().map(|entry| entry.reference.clone()).collect());
    };
    let fresh: Vec<&Entry> = drafts.into_iter().filter(|entry| !seen.contains(&entry.reference)).collect();
    let mut kept: Vec<String> = seen.iter().filter(|reference| entries.iter().any(|entry| &entry.reference == *reference)).cloned().collect();
    kept.extend(fresh.iter().map(|entry| entry.reference.clone()));
    (fresh, kept)
}

pub fn run_on(state: &Path, entries: &[Entry], write: &dyn Fn(&Entry) -> Result<String>) -> Result<Vec<String>> {
    if !entries.iter().any(|entry| entry.source == "vault") {
        return Ok(Vec::new());
    }
    let (fresh, now_seen) = new_drafts(entries, seen(state).as_deref());
    let notes = fresh.iter().map(|entry| match write(entry) {
        Ok(_) => format!("drafts: {} handed to the writer", entry.reference),
        Err(error) => format!("drafts: {} not handed ({error}); it waits on w", entry.reference),
    }).collect();
    crate::state::write(&file(state), serde_json::to_string(&now_seen).map_err(|error| error.to_string())?)?;
    Ok(notes)
}

fn machines() -> Vec<Machine> {
    let now = crate::messages::now();
    let me = crate::vault_machines::me(now);
    match crate::vault_cli::detect() {
        Some(cli) => crate::vault_machines::read(&cli, &me, now),
        None => vec![me],
    }
}

// The keeper's round: a draft that appears in the vault's backlog, written there from claude.ai or by any Claude, is written out as an idea from n is.
pub fn tick(state: &Path) -> Vec<String> {
    if crate::config::filing(&crate::config::sources().unwrap_or_default()) != Some(crate::config::Source::Vault) || !writes_here(&machines(), &crate::config::machine()) {
        return Vec::new();
    }
    let entries = crate::backlog::load().entries;
    let (dir, now) = (crate::backlog_file::dir(), crate::messages::now());
    let write = |entry: &Entry| crate::backlog_file::write_out(state, entry, WHO, &dir, now, &|text| crate::backlog_writer::hand(state, text, &crate::permit::Caller::Keeper, &crate::backlog_file::tell_lead));
    run_on(state, &entries, &write).unwrap_or_else(|error| vec![format!("drafts: {error}")])
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::backlog_file::Shape;

    fn entry(reference: &str, source: &str, shape: Shape) -> Entry {
        Entry { source: source.to_string(), title: format!("Item {reference}"), reference: reference.to_string(), shape, ..Entry::default() }
    }

    fn to_write() -> Shape {
        Shape { state: Some(State::ToWrite), ..Shape::default() }
    }

    fn machine(name: &str, ideas: bool) -> Machine {
        Machine { name: name.to_string(), ideas, repos: Vec::new(), seen: 0 }
    }

    #[test]
    fn the_first_round_learns_the_waiting_drafts_and_later_rounds_hand_only_new_ones() {
        let state = crate::sh::test_dir("vault-drafts");
        let handed = RefCell::new(Vec::new());
        let write = |entry: &Entry| { handed.borrow_mut().push(entry.reference.clone()); Ok("Sent".to_string()) };
        let old = entry("Projects/old.md", "vault", to_write());
        assert!(run_on(&state, &[], &write).unwrap().is_empty() && seen(&state).is_none(), "a round that read no vault learns nothing");
        assert!(run_on(&state, std::slice::from_ref(&old), &write).unwrap().is_empty(), "a draft waiting before kebbie watched waits on w");
        let new = entry("Projects/new.md", "vault", to_write());
        let others = [
            entry("Projects/written.md", "vault", Shape { state: Some(State::Ready), ..Shape::default() }),
            entry("Projects/writing.md", "vault", Shape { writing: Some(5), ..to_write() }),
            entry("kept:abc123", "kept", Shape { kept: true, ..to_write() }),
            entry("local:fix", "local", to_write()),
        ];
        let entries: Vec<Entry> = [old.clone(), new.clone()].into_iter().chain(others).collect();
        assert_eq!(run_on(&state, &entries, &write).unwrap(), ["drafts: Projects/new.md handed to the writer"]);
        assert!(run_on(&state, &entries, &write).unwrap().is_empty(), "a draft is handed once, even while it still reads to write");
        assert_eq!(handed.borrow().as_slice(), ["Projects/new.md"]);
        assert_eq!(seen(&state).unwrap(), ["Projects/old.md", "Projects/new.md"]);
        run_on(&state, std::slice::from_ref(&new), &write).unwrap();
        assert_eq!(seen(&state).unwrap(), ["Projects/new.md"], "a note gone from the backlog leaves the list");
    }

    #[test]
    fn a_draft_the_writer_could_not_take_is_seen_and_waits_on_w() {
        let state = crate::sh::test_dir("vault-drafts-failed");
        let written = entry("Projects/written.md", "vault", Shape { state: Some(State::Ready), ..Shape::default() });
        run_on(&state, std::slice::from_ref(&written), &|_| unreachable!()).unwrap();
        let failing = |_: &Entry| -> Result<String> { Err("the lead is not running".to_string()) };
        assert_eq!(run_on(&state, &[written.clone(), entry("Projects/new.md", "vault", to_write())], &failing).unwrap(), ["drafts: Projects/new.md not handed (the lead is not running); it waits on w"]);
    }

    #[test]
    fn the_ideas_machine_writes_the_drafts_else_the_first_by_name() {
        assert!(writes_here(&[machine("mac", false), machine("devbox", true)], "devbox"));
        assert!(!writes_here(&[machine("mac", false), machine("devbox", true)], "mac"));
        assert!(writes_here(&[machine("Mac", false), machine("devbox", false)], "devbox"));
        assert!(!writes_here(&[machine("mac", false), machine("devbox", false)], "mac"));
        assert!(writes_here(&[], "devbox"), "a machine that reads no list writes its own");
    }
}

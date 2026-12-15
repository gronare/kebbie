use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

pub const KEPT: Duration = Duration::from_secs(60 * 24 * 3600);

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub at: u64,
    pub phase: String,
    pub why: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Journal {
    pub address: String,
    pub steps: Vec<Step>,
}

fn dir(state: &Path) -> PathBuf {
    state.join("journeys")
}

fn file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.jsonl"))
}

fn step_of(line: &str) -> Option<Step> {
    let value: Value = serde_json::from_str(line).ok()?;
    Some(Step { at: value["at"].as_u64()?, phase: value["phase"].as_str()?.to_string(), why: value["why"].as_str().map(str::to_string) })
}

fn read(path: &Path) -> Vec<Step> {
    fs::read_to_string(path).unwrap_or_default().lines().filter_map(step_of).collect()
}

// A step that repeats the last one adds nothing, so a phase rewritten with a new count or sha stays one step.
pub fn note(state: &Path, address: &str, at: u64, phase: &str, why: Option<&str>) {
    let path = file(state, address);
    if read(&path).last().is_some_and(|last| last.phase == phase && last.why.as_deref() == why) {
        return;
    }
    if crate::state::private_dir(&dir(state)).is_err() {
        return;
    }
    if let Ok(mut out) = crate::state::append_to(&path) {
        let _ = writeln!(out, "{}", json!({ "at": at, "phase": phase, "why": why }));
    }
}

pub fn all(state: &Path) -> Vec<Journal> {
    let Ok(entries) = fs::read_dir(dir(state)) else { return Vec::new() };
    let mut journals: Vec<Journal> = entries.flatten().filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_string();
        let address = name.strip_suffix(".jsonl").filter(|_| !name.starts_with('.'))?.to_string();
        Some(Journal { steps: read(&entry.path()), address })
    }).filter(|journal| !journal.steps.is_empty()).collect();
    journals.sort_by(|a, b| a.address.cmp(&b.address));
    journals
}

// A journal untouched for longer than KEPT goes; one still written to stays whole.
pub fn prune(state: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir(state)) else { return };
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|modified| now.duration_since(modified).ok()).is_some_and(|age| age > KEPT);
        if old && entry.file_name().to_string_lossy().ends_with(".jsonl") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> PathBuf {
        crate::sh::test_dir(name)
    }

    fn steps(state: &Path, address: &str) -> Vec<(u64, String, Option<String>)> {
        read(&file(state, address)).into_iter().map(|step| (step.at, step.phase, step.why)).collect()
    }

    #[test]
    fn each_new_phase_is_one_step_and_a_repeat_adds_none() {
        let dir = state("journey-steps");
        note(dir.as_path(), "pay@web", 10, "queued", None);
        note(dir.as_path(), "pay@web", 20, "starting", None);
        note(dir.as_path(), "pay@web", 25, "starting", None);
        note(dir.as_path(), "pay@web", 30, "needs-you", Some("question"));
        note(dir.as_path(), "pay@web", 40, "needs-you", Some("report"));
        let said = |phase: &str, why: Option<&str>| (phase.to_string(), why.map(str::to_string));
        let got: Vec<(u64, (String, Option<String>))> = steps(dir.as_path(), "pay@web").into_iter().map(|(at, phase, why)| (at, (phase, why))).collect();
        assert_eq!(got, vec![(10, said("queued", None)), (20, said("starting", None)), (30, said("needs-you", Some("question"))), (40, said("needs-you", Some("report")))]);
    }

    #[test]
    fn a_line_that_does_not_read_is_skipped_and_the_rest_kept() {
        let dir = state("journey-unreadable");
        note(dir.as_path(), "pay@web", 10, "starting", None);
        let mut out = crate::state::append_to(&file(dir.as_path(), "pay@web")).unwrap();
        writeln!(out, "not json").unwrap();
        note(dir.as_path(), "pay@web", 20, "working", None);
        assert_eq!(steps(dir.as_path(), "pay@web").len(), 2);
    }

    #[test]
    fn a_journal_untouched_past_the_kept_window_is_pruned() {
        let dir = state("journey-prune");
        note(dir.as_path(), "old@web", 10, "starting", None);
        prune(dir.as_path(), SystemTime::now() + KEPT - Duration::from_secs(60));
        assert_eq!(steps(dir.as_path(), "old@web").len(), 1, "inside the window it stays");
        prune(dir.as_path(), SystemTime::now() + KEPT + Duration::from_secs(60));
        assert!(steps(dir.as_path(), "old@web").is_empty(), "past the window it goes");
    }

    #[test]
    fn a_phase_change_a_queued_start_and_an_end_each_write_a_step() {
        let dir = state("journey-writers");
        crate::phase::record(dir.as_path(), "pay@web", "test", &crate::phase::Event::Started { prompted: true });
        crate::phase::record(dir.as_path(), "pay@web", "test", &crate::phase::Event::Asked);
        crate::messages::log_end_in(dir.as_path(), "pay", "web", "done", None, None).unwrap();
        let phases: Vec<(String, Option<String>)> = steps(dir.as_path(), "pay@web").into_iter().map(|(_, phase, why)| (phase, why)).collect();
        assert_eq!(phases, vec![("starting".to_string(), None), ("needs-you".to_string(), Some("question".to_string())), ("ended".to_string(), Some("done".to_string()))]);
        let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tasks/after.rs")).unwrap();
        assert!(source.contains("crate::journey::note(state, &wait.address(), wait.at, \"queued\", None)"), "a queued task notes its queue time when its wait is saved");
    }
}

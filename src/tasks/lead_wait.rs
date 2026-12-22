use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::messages::{Message, Report};
use crate::notice::{Notice, Tone};
use crate::peers::task_part;
use crate::phase::{Phase, Why};
use crate::permit::Caller;
use crate::sh::Result;
use super::waiting::{WaitsOn, waiter, who};

// A wait only the lead ends, such as its turn on a shared machine; kept apart from a wait for tasks, which orders pushes and ends by itself once they land.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LeadWait {
    pub address: String,
    pub what: String,
    by: String,
    known: bool,
}

fn dir(state: &Path) -> PathBuf {
    state.join("lead-waits")
}

fn file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.json"))
}

pub(crate) fn load(state: &Path, address: &str) -> Option<LeadWait> {
    let value: Value = serde_json::from_str(&fs::read_to_string(file(state, address)).ok()?).ok()?;
    Some(LeadWait { address: address.to_string(), what: value["what"].as_str()?.to_string(), by: value["by"].as_str()?.to_string(), known: value["known"].as_bool().unwrap_or(false) })
}

fn save(state: &Path, wait: &LeadWait) -> Result<()> {
    crate::state::write(&file(state, &wait.address), json!({ "what": wait.what, "by": wait.by, "known": wait.known }).to_string())
}

pub(super) fn all(state: &Path) -> Vec<LeadWait> {
    let Ok(entries) = fs::read_dir(dir(state)) else { return Vec::new() };
    let mut found: Vec<LeadWait> = entries.flatten().filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_string();
        load(state, name.strip_suffix(".json").filter(|_| !name.starts_with('.'))?)
    }).collect();
    found.sort_by(|one, other| one.address.cmp(&other.address));
    found
}

pub(super) fn recorded(state: &Path, address: &str) -> bool {
    load(state, address).is_some()
}

pub(super) fn forget(state: &Path, address: &str) {
    let _ = fs::remove_file(file(state, address));
}

pub(super) fn set_in(state: &Path, caller: &Caller, address: &str, what: &str, tell: &mut dyn FnMut(&str, &str)) -> Result<String> {
    let by = waiter(&crate::permit::for_tasks(state, caller, &[address.to_string()]))?;
    let task = task_part(address);
    let what = what.split_whitespace().collect::<Vec<_>>().join(" ");
    if what.is_empty() {
        return Err(format!("--on-lead needs what the task waits for: kebbie wait {task} --on-lead \"<its turn on the build machine, or your go>\""));
    }
    let blocked = crate::phase::load(state, address).is_some_and(|record| matches!(record.phase, Phase::Idle | Phase::NeedsYou(Why::Blocked)));
    save(state, &LeadWait { address: address.to_string(), what: what.clone(), by: by.to_string(), known: blocked })?;
    tell(address, &format!("{} recorded that this task waits for the lead: {what}. The lead tells you when to go on; report blocked while you wait, as a report of any other state ends the wait.", who(by)));
    Notice::new(Tone::Done, format!("It waits for the lead: {what}"))
        .next(format!("It shows under Waiting on until the lead tells it to go on: kebbie wait {task} --off ends the wait and tells it so.")).detail("task", address).ok()
}

pub(super) fn off_in(state: &Path, by: &str, wait: &LeadWait, tell: &mut dyn FnMut(&str, &str)) -> Result<String> {
    forget(state, &wait.address);
    crate::phase::record(state, &wait.address, "lead", &crate::phase::Event::Resumed);
    tell(&wait.address, &format!("{} ended this task's wait for the lead ({}): go on with the work that waited for it.", who(by), wait.what));
    Notice::new(Tone::Done, format!("It no longer waits for the lead: {}", wait.what)).next("kebbie told it to go on.").detail("task", &wait.address).ok()
}

// The lead's go often arrives as a plain message, so the task's next report of anything but blocked, or one naming a task, ends the wait whoever recorded it; the first one after a wait recorded mid-turn keeps it, as the task had not read of it.
pub(super) fn reported(state: &Path, me: &str, report: &Report) -> String {
    let Some(wait) = load(state, me) else { return String::new() };
    let blocked = report.state == "blocked" && report.after.is_empty();
    if blocked || (!wait.known && report.after.is_empty()) {
        let _ = save(state, &LeadWait { known: true, ..wait.clone() });
        return format!(" This task still waits for the lead: {}.", wait.what);
    }
    forget(state, me);
    format!(" This task no longer waits for the lead: {}.", wait.what)
}

// Whether the task and its lead exchanged a word since the task's last report, so the lead knows what a blocked report is about; the log holds no such report yet.
pub(crate) fn lead_knows(log: &[Message], me: &str) -> bool {
    let is_lead = |address: &str| address == crate::status::LEAD_LABEL || crate::projects::of_lead(address).is_some();
    log.iter().rev()
        .take_while(|message| !(message.ended && message.to == me || message.report.is_some() && message.from == me))
        .any(|message| message.question.is_none() && (message.from == me && is_lead(&message.to) || message.to == me && is_lead(&message.from) && !message.held))
}

pub(super) fn shown_line(wait: &LeadWait) -> String {
    format!("{} waits for the lead: {}", wait.address, wait.what)
}

pub(super) fn waits_on(wait: &LeadWait) -> WaitsOn {
    WaitsOn { after: Vec::new(), names: vec![format!("the lead: {}", wait.what)], line: format!("Waits for the lead: {}. The lead tells it when to go on.", wait.what.trim_end_matches('.')) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phase::Event;
    use crate::status::{Group, LEAD_LABEL};

    const ME: &str = "billing@web";

    fn message(from: &str, to: &str, report: Option<&str>) -> Message {
        let mut message = crate::status::tests::task(None, Some(report.unwrap_or("blocked")), 0).report.unwrap();
        (message.from, message.to) = (from.to_string(), to.to_string());
        if report.is_none() {
            message.report = None;
        }
        message
    }

    fn report(state: &str, after: &[&str]) -> Report {
        Report { state: state.to_string(), next: "nothing".to_string(), head: None, after: after.iter().map(|after| after.to_string()).collect() }
    }

    #[test]
    fn the_lead_knows_of_a_wait_only_when_it_and_the_task_spoke_since_the_tasks_last_report() {
        let (working, asked, told) = (message(ME, LEAD_LABEL, Some("working")), message(ME, LEAD_LABEL, None), message(LEAD_LABEL, ME, None));
        assert!(!lead_knows(&[], ME) && !lead_knows(std::slice::from_ref(&working), ME), "a report alone is what the notice is about");
        assert!(lead_knows(&[working.clone(), asked.clone()], ME) && lead_knows(&[working.clone(), told.clone()], ME));
        assert!(!lead_knows(&[asked.clone(), working.clone()], ME), "spoken of before the last report");
        assert!(!lead_knows(&[working.clone(), Message { held: true, ..told.clone() }], ME), "the task has not read it, so it is not why it waits");
        assert!(!lead_knows(&[working.clone(), message("search@web", LEAD_LABEL, None), message("kebbie", ME, None)], ME), "another task's word, or kebbie's");
        assert!(!lead_knows(&[asked, Message { ended: true, ..message("kebbie", ME, None) }], ME), "an earlier task by the same name");
        assert!(lead_knows(&[working, message(ME, "shop.lead", None)], ME), "a project's task speaks with its project's lead");
    }

    #[test]
    fn a_wait_for_the_lead_shows_under_waiting_on_until_the_lead_or_the_task_ends_it_and_holds_no_push() {
        let state = crate::sh::test_dir("lead-wait");
        let mut said = Vec::new();
        let mut tell = |to: &str, text: &str| said.push((to.to_string(), text.to_string()));
        assert!(set_in(&state, &Caller::Task(ME.to_string()), ME, "its turn", &mut tell).unwrap_err().contains("the lead's"));
        assert!(set_in(&state, &Caller::Lead, ME, "  ", &mut tell).unwrap_err().contains("needs what the task waits for"));
        crate::phase::record(&state, ME, "report", &Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        set_in(&state, &Caller::Lead, ME, "its turn on the build machine", &mut tell).unwrap();
        assert!(super::super::kebbie_ends_wait(&state, ME, 200, &crate::builds::Queue::default()), "neither the notice nor the half hour runs on it");
        assert_eq!(super::super::waiting::refuse_push(&state, ME, "billing"), Ok(()));

        let mut items = vec![crate::next::tests::ready("billing", "web", 5)];
        super::super::mark_waits(&state, &[], &mut items);
        for (phase, group) in [(Phase::Idle, Group::WaitingOn), (Phase::NeedsYou(Why::Blocked), Group::WaitingOn), (Phase::Working, Group::Working), (Phase::NeedsYou(Why::Unreported), Group::NeedsYou)] {
            items[0].phase = Some(crate::phase::Record { phase: phase.clone(), since: 1, by: "report".to_string(), from: None });
            assert_eq!(items[0].group(), group, "{phase:?}");
        }
        items[0].phase = Some(crate::phase::Record { phase: Phase::Idle, since: 1, by: "report".to_string(), from: None });
        assert_eq!(items[0].summary(), "Waits for the lead: its turn on the build machine. The lead tells it when to go on.");

        assert!(reported(&state, ME, &report("blocked", &[])).contains("still waits for the lead: its turn") && recorded(&state, ME));
        assert!(reported(&state, ME, &report("working", &[])).contains("no longer waits") && !recorded(&state, ME), "the lead's go came as a message");
        set_in(&state, &Caller::Lead, ME, "its turn", &mut tell).unwrap();
        assert!(reported(&state, ME, &report("blocked", &["deploy@ops"])).contains("no longer waits") && !recorded(&state, ME), "it waits for a task now");
        crate::phase::record(&state, ME, "lead", &Event::Resumed);
        set_in(&state, &Caller::Lead, ME, "its turn", &mut tell).unwrap();
        assert!(reported(&state, ME, &report("working", &[])).contains("still waits") && recorded(&state, ME), "recorded mid-turn, the report that ends that turn comes before the task has read of it");
        assert!(reported(&state, ME, &report("working", &[])).contains("no longer waits") && !recorded(&state, ME));
        set_in(&state, &Caller::Lead, ME, "its turn", &mut tell).unwrap();
        super::super::waiting::off_in(&state, &Caller::Lead, ME, &mut tell).unwrap();
        assert!(!recorded(&state, ME));
        assert_eq!(crate::phase::load(&state, ME).unwrap().phase, Phase::Working);
        drop(tell);
        assert!(said.iter().all(|(to, _)| to == ME) && said.last().unwrap().1.contains("The lead ended this task's wait for the lead (its turn): go on"), "{said:?}");
        fs::remove_dir_all(state).unwrap();
    }
}

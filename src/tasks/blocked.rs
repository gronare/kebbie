use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::messages::{self, Message};

pub const EVERY: u64 = 60;
pub const WAIT: u64 = 30 * 60;

// A blocked task kebbie cannot end the wait of (no recorded wait, no obstacle) goes under Needs you after WAIT, and its lead hears why.
pub fn tick(state: &Path) -> Vec<String> {
    let now = messages::now();
    let idle = idle_since(state, now);
    if idle.is_empty() {
        return Vec::new();
    }
    let reports = messages::latest_reports(&messages::load());
    let held_elsewhere = |address: &str| super::wait_recorded(state, address) || crate::obstacle::shown_in(state, address).is_some() || super::park::load(state, address, now).is_some();
    tick_in(state, now, &idle, &reports, &held_elsewhere, &mut |address, text| {
        if let Err(error) = messages::to_lead_about(address, messages::ToLead::TaskBlocked, text) {
            eprintln!("Could not tell the lead that {address} is blocked: {error}");
        }
    })
}

fn tick_in(state: &Path, now: u64, idle: &[String], reports: &HashMap<String, Message>, held_elsewhere: &dyn Fn(&str) -> bool, tell: &mut dyn FnMut(&str, &str)) -> Vec<String> {
    let mut notes = Vec::new();
    for address in idle {
        let Some(report) = reports.get(address).filter(|message| message.report.as_ref().is_some_and(|report| report.state == "blocked")) else { continue };
        if held_elsewhere(address) || !crate::phase::blocked_too_long(state, address, report.at, now, WAIT) {
            continue;
        }
        let text = format!("{address} has been blocked for {} on a wait kebbie cannot end: {}. kebbie now shows it under Needs you. Answer it, or when it waits on a task record that with `kebbie wait {} --on <task[@repo]>`.", crate::keeper::span(now.saturating_sub(report.at)), report.text, crate::peers::task_part(address));
        tell(address, &text);
        notes.push(format!("{address} blocked past {}", crate::keeper::span(WAIT)));
    }
    notes
}

// Only an Idle phase older than WAIT can be due, so most rounds read no message log.
fn idle_since(state: &Path, now: u64) -> Vec<String> {
    let Ok(entries) = fs::read_dir(state.join("phase")) else { return Vec::new() };
    entries.flatten().filter_map(|entry| entry.file_name().to_str().and_then(|name| name.strip_suffix(".json")).filter(|address| !address.starts_with('.')).map(str::to_string))
        .filter(|address| crate::phase::load(state, address).is_some_and(|record| record.phase == crate::phase::Phase::Idle && now.saturating_sub(record.since) + 5 >= WAIT))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phase::{Event, Phase, Why};

    fn blocked_report(address: &str, text: &str, at: u64) -> Message {
        let mut message = crate::status::tests::task(None, Some("blocked"), 0).report.unwrap();
        message.from = address.to_string();
        message.text = text.to_string();
        message.at = at;
        message
    }

    fn report_blocked(state: &Path, address: &str) -> u64 {
        crate::phase::record(state, address, "report", &Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        messages::now()
    }

    fn phase(state: &Path, address: &str) -> Phase {
        crate::phase::load(state, address).unwrap().phase
    }

    #[test]
    fn a_task_blocked_on_a_wait_kebbie_cannot_end_needs_the_user_after_half_an_hour_and_its_lead_hears_once() {
        let state = crate::sh::test_dir("blocked-too-long");
        let address = "billing@app";
        let at = report_blocked(&state, address);
        let reports = HashMap::from([(address.to_string(), blocked_report(address, "review asks for changes only the lead can make", at))]);
        let idle = [address.to_string()];
        let mut told = Vec::new();
        let mut tell = |to: &str, text: &str| told.push((to.to_string(), text.to_string()));
        assert!(tick_in(&state, at + WAIT - 1, &idle, &reports, &|_| false, &mut tell).is_empty(), "not before its time");
        assert_eq!(phase(&state, address), Phase::Idle);
        assert_eq!(tick_in(&state, at + WAIT, &idle, &reports, &|_| false, &mut tell), ["billing@app blocked past 30m"]);
        assert_eq!(phase(&state, address), Phase::NeedsYou(Why::Blocked));
        assert!(tick_in(&state, at + 3 * WAIT, &idle, &reports, &|_| false, &mut tell).is_empty(), "the lead hears once per blocked stretch");
        report_blocked(&state, address);
        assert_eq!(phase(&state, address), Phase::NeedsYou(Why::Blocked), "a further blocked report does not hide it again");
        drop(tell);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].0, address);
        assert!(told[0].1.contains("blocked for 30m") && told[0].1.contains("review asks for changes only the lead can make") && told[0].1.contains("kebbie wait billing --on"), "{}", told[0].1);
        crate::phase::record(&state, address, "lead", &Event::Resumed);
        assert_eq!(phase(&state, address), Phase::Working, "a decision delivered takes it up again");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_blocked_report_on_a_task_already_waiting_for_work_counts_from_the_report() {
        let state = crate::sh::test_dir("blocked-kept-open");
        crate::phase::record(&state, "billing@app", "push", &Event::KeptOpen { clean: true, rest: 0, steps_left: false, head: None });
        let at = report_blocked(&state, "billing@app") + 600;
        let reports = HashMap::from([("billing@app".to_string(), blocked_report("billing@app", "waits on the gitops deploy", at))]);
        let idle = ["billing@app".to_string()];
        assert_eq!(crate::phase::load(&state, "billing@app").unwrap().by, "push", "the blocked report left the phase as it was");
        assert!(tick_in(&state, at + WAIT - 1, &idle, &reports, &|_| false, &mut |_, _| {}).is_empty(), "the half hour runs from the report, not from when it began waiting for work");
        assert_eq!(tick_in(&state, at + WAIT, &idle, &reports, &|_| false, &mut |_, _| {}).len(), 1);
        assert_eq!(phase(&state, "billing@app"), Phase::NeedsYou(Why::Blocked));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_wait_kebbie_ends_itself_or_a_task_that_waits_for_work_stays_where_it_is() {
        let state = crate::sh::test_dir("blocked-held");
        let at = report_blocked(&state, "billing@app");
        crate::phase::record(&state, "search@app", "start", &Event::Started { prompted: false });
        report_blocked(&state, "rates@app");
        let reports = HashMap::from([("billing@app".to_string(), blocked_report("billing@app", "waits on deploy", at)), ("search@app".to_string(), blocked_report("search@app", "an earlier tenure", at - 4 * WAIT)), ("rates@app".to_string(), blocked_report("rates@app", "waits", at))]);
        let mut working = reports.clone();
        working.get_mut("rates@app").unwrap().report.as_mut().unwrap().state = "working".to_string();
        let idle = ["billing@app".to_string(), "search@app".to_string(), "rates@app".to_string()];
        let mut told = 0;
        let notes = tick_in(&state, at + 10 * WAIT, &idle, &working, &|address| address == "billing@app", &mut |_, _| told += 1);
        assert!(notes.is_empty() && told == 0, "{notes:?}");
        for address in idle {
            assert_eq!(phase(&state, &address), Phase::Idle, "{address}: a recorded wait, obstacle or park, a report from before it waited for work, a report that is not blocked");
        }
        std::fs::remove_dir_all(state).unwrap();
    }
}

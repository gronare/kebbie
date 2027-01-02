use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::board::widgets::plural;
use crate::keys::{self, Act};
use crate::keeper::REASONS;
use crate::known::{self, Record};
use crate::messages::Message;
use crate::notice::{Notice, Tone};
use crate::restart::{HELD, HOOKS_GONE, KEBBIE_UPDATE, LEAD_NO_ROLE, OUTSIDE_LEAD_DIR, SETTINGS_BEHIND, SETTINGS_OVERDUE};
use crate::sh::Result;
use crate::status::{Group, Item, LEAD_LABEL};
use crate::tasks::SubtaskState;

pub fn behind_of(record: Option<&Record>) -> Option<(String, String)> {
    let record = record?;
    let to = &record.known.kebbie;
    (record.started.as_deref() != Some(to.as_str())).then(|| (record.started.clone().unwrap_or_else(|| "an earlier kebbie".to_string()), to.clone()))
}

pub fn versions() -> Option<(String, String)> {
    behind_of(known::load_in(&crate::lead::roles_dir().ok()?, LEAD_LABEL).as_ref())
}

struct Cause {
    runs: String,
    on: String,
    short: String,
}

// A lead without its role outranks the other reasons, as kebbie refuses it the lead's commands, then hooks it lacks, which restart it in the user's pane too, then a kebbie update; a line without reasons comes from a keeper older than this kebbie, so it is the update's.
fn cause(reasons: &[&str]) -> Cause {
    let cause = |runs: &str, on: &str, short: &str| Cause { runs: runs.to_string(), on: on.to_string(), short: short.to_string() };
    let reason = [LEAD_NO_ROLE, SETTINGS_BEHIND, KEBBIE_UPDATE].into_iter().find(|first| reasons.contains(first)).or_else(|| reasons.first().copied()).unwrap_or(KEBBIE_UPDATE);
    if reason == LEAD_NO_ROLE {
        cause("without kebbie's lead settings", "with kebbie's lead settings", "Lead without its settings")
    } else if reason == SETTINGS_BEHIND {
        cause("without hooks kebbie added since it started", "with kebbie's current hooks", "Lead lacks new hooks")
    } else if reason == KEBBIE_UPDATE {
        cause("the old kebbie", "on the new kebbie", "Lead on old kebbie")
    } else if claude_reason(reason) {
        cause("an older Claude Code", "on the new Claude Code", "Lead on old Claude Code")
    } else if reason == OUTSIDE_LEAD_DIR {
        cause("outside its own folder", "in its own folder", "Lead outside its folder")
    } else if reason == HOOKS_GONE {
        cause("hooks of a kebbie that is gone", "with working hooks", "Lead hooks broken")
    } else if reason == "MCP servers changed" {
        cause("MCP servers from before they changed", "with the changed MCP servers", "Lead on old MCP servers")
    } else if let Some(names) = reason.strip_prefix("plugin ").and_then(|rest| rest.strip_suffix(" updated")) {
        let plugin = if names.contains(", ") { "plugins" } else { "plugin" };
        cause(&format!("the old {plugin} {names}"), &format!("with the updated {plugin} {names}"), &format!("Lead on old {names}"))
    } else {
        cause("older code", "on the new code", "Lead on older code")
    }
}

fn claude_reason(reason: &str) -> bool {
    reason.starts_with("Claude Code ") || reason == "a newer Claude Code"
}

// A restart that left these standing would leave them again, so the line names what mends them instead of the key.
fn unmendable(reasons: &[&str]) -> [String; 2] {
    if reasons.iter().any(|reason| claude_reason(reason)) {
        ["↻ The lead's shell starts the same older Claude Code, so a restart cannot update it · put the new one first on that shell's PATH".to_string(), "↻ Lead on old Claude Code · fix PATH".to_string()]
    } else if reasons.contains(&HOOKS_GONE) {
        ["↻ The lead's hooks still run a kebbie that is gone after a restart · kebbie doctor shows the fix".to_string(), "↻ Lead hooks broken · kebbie doctor".to_string()]
    } else {
        ["↻ The lead stays stale after a restart and another would not mend it · kebbie restart says why".to_string(), "↻ Lead stuck stale · kebbie restart".to_string()]
    }
}

// `stale` is the restart routine's "label: said" lines with their reasons after keeper::REASONS; the line shows only while the lead is among them.
pub fn line(stale: &[String], auto: bool, width: usize) -> Option<String> {
    let entry = stale.iter().find_map(|line| line.strip_prefix(LEAD_LABEL).and_then(|rest| rest.strip_prefix(": ")))?;
    let (said, reasons) = entry.split_once(REASONS).map_or((entry, Vec::new()), |(said, reasons)| (said, reasons.split("; ").collect::<Vec<_>>()));
    if said == "restarted" {
        return None;
    }
    let key = keys::map().label(Act::RestartLead);
    let cause = cause(&reasons);
    let held = said.strip_prefix(HELD);
    let wordings = if held.is_some_and(|why| why.starts_with("a restart onto ")) {
        [format!("↻ A restart left the lead on the old kebbie · {key} tries again"), format!("↻ Lead still on old kebbie · {key} retries")]
    } else if held.is_some_and(|why| !why.starts_with("restarted ")) {
        unmendable(&reasons)
    } else if said.starts_with("restart failed") {
        [format!("↻ The lead's restart {} failed · {key} tries again", cause.on), format!("↻ Lead restart failed · {key} retries")]
    } else if !auto || said.contains("run kebbie restart") {
        [format!("↻ The lead runs {} until you restart it · {key} restarts it", cause.runs), format!("↻ {} · {key} restarts", cause.short)]
    } else if said.starts_with("you are in it") && reasons.contains(&SETTINGS_BEHIND) {
        let minutes = SETTINGS_OVERDUE / 60;
        [format!("↻ The lead restarts {} when you leave it, or in your pane after {minutes} min · {key} restarts it now", cause.on), format!("↻ Lead lacks new hooks, restarts soon · {key} now")]
    } else if said.starts_with("you are in it") {
        [format!("↻ The lead restarts {} when you leave it · {key} restarts it now", cause.on), format!("↻ Lead restarts when you leave · {key} now")]
    } else {
        [format!("↻ The lead restarts {} when it's idle · {key} restarts it now", cause.on), format!("↻ Lead restarts when idle · {key} now")]
    };
    let [long, short] = wordings;
    Some(if crate::board::widgets::text_width(&long) <= width { long } else { short })
}

pub const FRESH: usize = 0;
pub const RESUME: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Going {
    Working,
    InReview,
    Obstacle,
    Question,
    Owed,
    Unpushed,
    Subtasks,
}

impl Going {
    fn words(self, one: bool) -> &'static str {
        match (self, one) {
            (Going::Working, true) => "is working",
            (Going::Working, false) => "are working",
            (Going::InReview, true) => "is in review",
            (Going::InReview, false) => "are in review",
            (Going::Obstacle, true) => "has an obstacle open",
            (Going::Obstacle, false) => "have obstacles open",
            (Going::Question, true) => "has a question open",
            (Going::Question, false) => "have questions open",
            (Going::Owed, true) => "waits on the lead's answer",
            (Going::Owed, false) => "wait on the lead's answer",
            (Going::Unpushed, true) => "has unpushed work",
            (Going::Unpushed, false) => "have unpushed work",
            (Going::Subtasks, true) => "has open subtasks",
            (Going::Subtasks, false) => "have open subtasks",
        }
    }
}

// A parked or queued task waits on the user and keeps nothing going; a task counts once, under the first kind that holds.
fn going(item: &Item, owed: &HashSet<String>) -> Option<Going> {
    if item.parked.is_some() || item.queued.is_some() || !item.is_task() {
        return None;
    }
    let group = item.group();
    let unpushed = item.git.as_ref().is_some_and(|git| git.ahead > 0 || git.uncommitted > 0);
    if group == Group::Working || item.turn_under_way() {
        Some(Going::Working)
    } else if group == Group::InReview || item.verdict.as_ref().is_some_and(|shown| shown.running) {
        Some(Going::InReview)
    } else if item.obstacle.as_ref().is_some_and(|obstacle| obstacle.state.open()) {
        Some(Going::Obstacle)
    } else if item.question.is_some() {
        Some(Going::Question)
    } else if owed.contains(&crate::peers::address(&item.name, &item.place)) {
        Some(Going::Owed)
    } else if unpushed && (item.held_behind_another() || matches!(group, Group::ReadyToPush | Group::GoingOut | Group::NeedsYou)) {
        Some(Going::Unpushed)
    } else if item.subtasks.items.iter().any(|subtask| matches!(subtask.state, SubtaskState::Planned | SubtaskState::InProgress)) {
        Some(Going::Subtasks)
    } else {
        None
    }
}

// The tasks whose latest word between them and the lead is their own.
fn owed_by_lead(messages: &[Message]) -> HashSet<String> {
    let mut latest: HashMap<&str, &Message> = HashMap::new();
    for message in messages.iter().filter(|message| crate::messages::is_told(message)) {
        let task = match (message.from.as_str(), message.to.as_str()) {
            (LEAD_LABEL, to) if to.contains('@') => to,
            (from, LEAD_LABEL) if from.contains('@') => from,
            _ => continue,
        };
        latest.insert(task, message);
    }
    latest.into_iter().filter(|(task, message)| message.from == *task).map(|(task, _)| task.to_string()).collect()
}

// The choice L preselects and the line that says why: resume while any work is going on, fresh only when nothing is.
pub fn preset(items: &[Item], messages: &[Message]) -> (usize, String) {
    let owed = owed_by_lead(messages);
    let mut counts: BTreeMap<Going, usize> = BTreeMap::new();
    for kind in items.iter().filter_map(|item| going(item, &owed)) {
        *counts.entry(kind).or_default() += 1;
    }
    if counts.is_empty() {
        return (FRESH, "fresh: nothing is going on".to_string());
    }
    let parts: Vec<String> = counts.into_iter().enumerate().map(|(position, (kind, count))| {
        let who = if position == 0 { plural(count, "task") } else { count.to_string() };
        format!("{who} {}", kind.words(count == 1))
    }).collect();
    (RESUME, format!("resume: {}", parts.join(", ")))
}

// The lead's context share from its status line, from the keeper's own mark restart.lead_context on: a fixed share here would leave the board silent while the keeper already acts on a full lead.
pub fn context_line(used: Option<f64>, limit: u64, width: usize) -> Option<String> {
    let used = used.filter(|used| *used >= limit as f64)?.round().min(100.0);
    let key = keys::map().label(Act::RestartLead);
    let long = format!("The lead's context is {used}% full · {key} to restart it fresh");
    Some(if crate::board::widgets::text_width(&long) <= width { long } else { format!("Lead context {used}% · {key}") })
}

// A lead with time left before the window fills asks again; past this it may have missed the request.
pub const HANDOVER_WAIT: u64 = 30 * 60;

#[derive(Debug, PartialEq)]
pub enum Handover {
    Ask,
    Wait,
    Restart,
}

// A request stands for the conversation it went to, and only a handover saved after it counts.
pub fn handover_step(request: Option<&Value>, session: &str, written: Option<u64>, now: u64) -> Handover {
    let Some(asked) = request.filter(|request| request["session"] == session).and_then(|request| request["at"].as_u64()) else { return Handover::Ask };
    if written.is_some_and(|written| written > asked) {
        Handover::Restart
    } else if now.saturating_sub(asked) >= HANDOVER_WAIT {
        Handover::Ask
    } else {
        Handover::Wait
    }
}

fn request_file(state: &Path) -> Result<PathBuf> {
    Ok(crate::restart::restart_dir(state)?.join("lead-handover.json"))
}

pub fn load_request(state: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(request_file(state).ok()?).ok()?).ok()
}

pub fn save_request(state: &Path, session: &str, at: u64) -> Result<()> {
    crate::state::write(&request_file(state)?, json!({ "session": session, "at": at }).to_string())
}

pub fn forget_request(state: &Path) {
    if let Ok(file) = request_file(state) {
        let _ = std::fs::remove_file(file);
    }
}

pub fn handover_written(state: &Path) -> Option<u64> {
    let modified = std::fs::metadata(crate::lead::handover_file(state)).and_then(|metadata| metadata.modified()).ok()?;
    modified.duration_since(std::time::UNIX_EPOCH).ok().map(|since| since.as_secs())
}

pub fn handover_request(kebbie: &str, used: f64) -> String {
    format!("Your context is {used:.0}% full, and you never compact, so kebbie starts you on a new conversation once you are idle and the user is out of your pane. Write your handover now with {} <<'EOF' … EOF: where each task stands, the decisions since your last vault note, and what waits on the user. Anything you said you would do and have not done goes to {kebbie} promise before the handover, with no condition when it is due now, since the handover is never checked against what was done; leave registered promises out, kebbie keeps them for your next conversation. Then end your turn.", crate::lead::handover_command(kebbie))
}

pub fn handover_said(used: f64) -> String {
    format!("Restarted the lead on a new conversation that reads its handover first, as its context was {used:.0}% full.")
}

const HANDOVER_WHY: &str = "its context was nearly full, so it starts a new conversation from its handover";

// Through kebbie_command, so the start records the version that runs it; a refusal comes back as an error, on which the keeper's round keeps its request and tries the restart again.
pub fn restart_with_handover() -> Result<String> {
    match crate::sh::attempt(&crate::peers::kebbie_command()?, &["lead", "--restart", "--anyway", "--handover", "--why", HANDOVER_WHY], None)? {
        Ok(said) => Ok(said),
        Err(error) if error.is_empty() => Err("kebbie lead --restart --handover failed".to_string()),
        Err(error) => Err(error),
    }
}

pub fn outcome(ran: std::result::Result<String, String>) -> Result<String> {
    match ran {
        Ok(said) => Ok(said),
        Err(why) if why.starts_with(crate::lead::REFUSED) => Ok(Notice::new(Tone::NotNow, why).next(format!("{} tries again.", keys::map().label(Act::RestartLead))).to_string()),
        Err(error) if error.is_empty() => Err("kebbie lead --restart failed".to_string()),
        Err(error) => Err(error),
    }
}

// Through kebbie_command, so the start records the version that runs it.
pub fn restart_now() -> Result<String> {
    outcome(crate::sh::attempt(&crate::peers::kebbie_command()?, &["lead", "--restart", "--why", "L on the board resumed it"], None)?)
}

pub fn fresh_now() -> Result<String> {
    outcome(crate::sh::attempt(&crate::peers::kebbie_command()?, &["lead", "--restart", "--fresh", "--why", "L on the board started it on a new conversation"], None)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::known::Snapshot;

    fn told(started: Option<&str>, known: &str) -> Record {
        Record { started: started.map(str::to_string), known: Snapshot { kebbie: known.to_string(), ..Snapshot::default() } }
    }

    #[test]
    fn the_versions_differ_from_the_update_until_the_lead_runs_the_kebbie_it_was_told_of() {
        assert_eq!(behind_of(Some(&told(Some("kebbie 0.26.1"), "kebbie 0.26.2"))), Some(("kebbie 0.26.1".to_string(), "kebbie 0.26.2".to_string())));
        assert_eq!(behind_of(Some(&told(None, "kebbie 0.26.2"))), Some(("an earlier kebbie".to_string(), "kebbie 0.26.2".to_string())));
        assert_eq!(behind_of(None), None);
        let dir = crate::sh::test_dir("lead-restart-record");
        let snapshot = |kebbie: &str| Snapshot { kebbie: kebbie.to_string(), ..Snapshot::default() };
        known::began_in(&dir, LEAD_LABEL, &snapshot("kebbie 0.26.2"), true, &mut |_| Ok(())).unwrap();
        assert_eq!(behind_of(known::load_in(&dir, LEAD_LABEL).as_ref()), None, "the restart records the kebbie it started on");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_board_line_shows_while_the_lead_is_stale_and_says_what_happens_and_which_key_restarts_it() {
        let stale = |said: &str| vec!["billing@app: restarts when idle".to_string(), format!("lead: {said}{REASONS}{KEBBIE_UPDATE}")];
        assert_eq!(line(&["billing@app: restarts when idle".to_string()], true, 120), None, "no line while the lead is not stale");
        assert_eq!(line(&stale("restarted"), true, 120), None, "the round that restarted it shows no line");
        assert_eq!(line(&stale("restarts when idle"), true, 120).unwrap(), "↻ The lead restarts on the new kebbie when it's idle · L restarts it now");
        assert_eq!(line(&stale("not restarted yet: the lead is working"), true, 120).unwrap(), "↻ The lead restarts on the new kebbie when it's idle · L restarts it now");
        assert_eq!(line(&stale("you are in it: restarts when you leave it"), true, 120).unwrap(), "↻ The lead restarts on the new kebbie when you leave it · L restarts it now");
        assert_eq!(line(&stale("restart failed: Claude did not come back"), true, 120).unwrap(), "↻ The lead's restart on the new kebbie failed · L tries again");
        assert_eq!(line(&stale("stale: run kebbie restart when you want it"), false, 120).unwrap(), "↻ The lead runs the old kebbie until you restart it · L restarts it", "with restart.auto off nothing restarts it on its own");
        for said in ["restarts when idle", "you are in it: restarts when you leave it", "restart failed: Claude did not come back", "stale: run kebbie restart when you want it"] {
            for width in [76, 116, 40] {
                let shown = line(&stale(said), true, width).unwrap();
                assert!(crate::board::widgets::text_width(&shown) <= width, "{shown} is cut at {width}");
                assert!(!shown.contains('(') && !shown.contains("2026"), "no commit or date: {shown}");
            }
        }
    }

    fn lead(said: &str, reasons: &[&str]) -> Vec<String> {
        crate::keeper::stale_lines(&[crate::restart::Line { label: LEAD_LABEL.to_string(), said: said.to_string(), stale: true, reasons: reasons.iter().map(|reason| reason.to_string()).collect() }])
    }

    #[test]
    fn the_line_names_why_the_lead_is_stale_and_says_old_kebbie_only_for_a_kebbie_update() {
        let manual = crate::restart::Verdict::Manual.words(false);
        assert_eq!(line(&lead(&manual, &["MCP servers changed"]), false, 120).unwrap(), "↻ The lead runs MCP servers from before they changed until you restart it · L restarts it");
        assert_eq!(line(&lead(&manual, &[OUTSIDE_LEAD_DIR]), false, 120).unwrap(), "↻ The lead runs outside its own folder until you restart it · L restarts it");
        assert_eq!(line(&lead(&manual, &["a newer Claude Code"]), false, 120).unwrap(), "↻ The lead runs an older Claude Code until you restart it · L restarts it");
        assert_eq!(line(&lead(&manual, &["plugin vault updated"]), false, 120).unwrap(), "↻ The lead runs the old plugin vault until you restart it · L restarts it");
        assert_eq!(line(&lead(&manual, &[HOOKS_GONE]), false, 120).unwrap(), "↻ The lead runs hooks of a kebbie that is gone until you restart it · L restarts it");
        assert_eq!(line(&lead("restarts when idle", &["plugin vault, kebbie updated"]), true, 120).unwrap(), "↻ The lead restarts with the updated plugins vault, kebbie when it's idle · L restarts it now");
        assert_eq!(line(&lead(&manual, &["MCP servers changed", KEBBIE_UPDATE]), false, 120).unwrap(), "↻ The lead runs the old kebbie until you restart it · L restarts it", "a kebbie update is named first");
        assert_eq!(line(&lead(&manual, &["it runs without its task role"]), false, 120).unwrap(), "↻ The lead runs older code until you restart it · L restarts it", "a reason without its own wording claims no kebbie update");
        assert_eq!(line(&lead("restarted", &[KEBBIE_UPDATE]), true, 120), None, "the reasons do not keep the restarted round's line up");
        assert_eq!(line(&lead(&manual, &[KEBBIE_UPDATE, LEAD_NO_ROLE]), false, 120).unwrap(), "↻ The lead runs without kebbie's lead settings until you restart it · L restarts it", "a lead kebbie refuses its commands is named first");
        assert_eq!(line(&lead(&crate::restart::Verdict::Focused.words(true), &[LEAD_NO_ROLE]), true, 120).unwrap(), "↻ The lead restarts with kebbie's lead settings when you leave it · L restarts it now");
        let focused = crate::restart::Verdict::Focused.words(true);
        assert_eq!(line(&lead(&focused, &[KEBBIE_UPDATE, SETTINGS_BEHIND]), true, 120).unwrap(), "↻ The lead restarts with kebbie's current hooks when you leave it, or in your pane after 30 min · L restarts it now", "hooks it lacks are named first, with the bound on the wait");
        assert_eq!(line(&lead(&focused, &[SETTINGS_BEHIND]), true, 40).unwrap(), "↻ Lead lacks new hooks, restarts soon · L now");
        assert_eq!(line(&lead(&manual, &[SETTINGS_BEHIND]), false, 120).unwrap(), "↻ The lead runs without hooks kebbie added since it started until you restart it · L restarts it");
        for reasons in [["MCP servers changed"], [OUTSIDE_LEAD_DIR], ["a newer Claude Code"], [HOOKS_GONE], [KEBBIE_UPDATE]] {
            let shown = line(&lead(&manual, &reasons), false, 40).unwrap();
            assert!(crate::board::widgets::text_width(&shown) <= 40, "{shown} is cut at 40");
            assert_eq!(shown.contains("kebbie"), reasons == [KEBBIE_UPDATE], "{shown}");
        }
    }

    #[test]
    fn a_lead_held_for_a_reason_a_restart_cannot_mend_says_what_mends_it_and_offers_no_l() {
        let claude = format!("{HELD}a restart brought back the same Claude Code (/opt/devbox/claude-2.1.296/bin/claude), so the pane starts that one; restarting again cannot update it");
        for auto in [true, false] {
            let shown = line(&lead(&claude, &["a newer Claude Code"]), auto, 200).unwrap();
            assert_eq!(shown, "↻ The lead's shell starts the same older Claude Code, so a restart cannot update it · put the new one first on that shell's PATH");
            assert!(!shown.contains("L ") && !shown.contains("old kebbie"), "{shown}");
        }
        let hooks = format!("{HELD}its hooks run a kebbie that is gone after a restart already; restarting again would not mend it");
        assert_eq!(line(&lead(&hooks, &[HOOKS_GONE]), false, 200).unwrap(), "↻ The lead's hooks still run a kebbie that is gone after a restart · kebbie doctor shows the fix");
        assert_eq!(line(&lead(&claude, &["a newer Claude Code"]), false, 40).unwrap(), "↻ Lead on old Claude Code · fix PATH");
        let cooldown = format!("{HELD}restarted 1 min ago; the next restart waits 30 min");
        assert_eq!(line(&lead(&cooldown, &["MCP servers changed"]), false, 120).unwrap(), "↻ The lead runs MCP servers from before they changed until you restart it · L restarts it", "L skips the cooldown");
        let stuck = format!("{HELD}a restart onto kebbie 0.30.0 left it on kebbie 0.29.0; restarting again would not move it");
        assert_eq!(line(&lead(&stuck, &[KEBBIE_UPDATE]), true, 120).unwrap(), "↻ A restart left the lead on the old kebbie · L tries again", "L restarts by hand, which this hold lets through");
    }

    #[test]
    fn a_refused_restart_shows_its_plain_reason_and_a_failure_stays_an_error() {
        let refused = outcome(Err("Not restarted: the lead is working.".to_string())).unwrap();
        assert!(refused.contains("Not restarted: the lead is working.") && refused.contains("L tries again") && !refused.contains("kebbie lead --restart"), "{refused}");
        assert_eq!(Notice::parse(&refused).map(|notice| notice.tone), Some(Tone::NotNow));
        assert_eq!(outcome(Err("Claude did not come back in pane p_9".to_string())), Err("Claude did not come back in pane p_9".to_string()));
        assert_eq!(outcome(Ok("Restarted the lead.".to_string())), Ok("Restarted the lead.".to_string()));
    }

    #[test]
    fn the_context_line_shows_only_once_the_leads_context_is_nearly_full_and_never_when_unknown() {
        assert_eq!(context_line(None, 85, 120), None, "an unknown share shows nothing");
        assert_eq!(context_line(Some(84.4), 85, 120), None);
        assert_eq!(context_line(Some(87.4), 85, 120).unwrap(), "The lead's context is 87% full · L to restart it fresh");
        assert_eq!(context_line(Some(85.0), 85, 30).unwrap(), "Lead context 85% · L", "a narrow board takes the short wording");
        assert_eq!(context_line(Some(103.0), 85, 120).unwrap(), "The lead's context is 100% full · L to restart it fresh");
        assert_eq!(context_line(Some(62.0), 60, 120).unwrap(), "The lead's context is 62% full · L to restart it fresh", "the mark is restart.lead_context");
    }

    #[test]
    fn a_full_lead_is_asked_for_its_handover_once_and_restarted_only_on_a_handover_saved_after_the_request() {
        let asked = json!({ "session": "s1", "at": 1_000 });
        assert_eq!(handover_step(None, "s1", None, 1_000), Handover::Ask, "nothing asked yet");
        assert_eq!(handover_step(Some(&asked), "s1", None, 1_060), Handover::Wait, "asked, nothing saved yet");
        assert_eq!(handover_step(Some(&asked), "s1", Some(900), 1_060), Handover::Wait, "a handover from before the request is an older one");
        assert_eq!(handover_step(Some(&asked), "s1", Some(1_030), 1_060), Handover::Restart);
        assert_eq!(handover_step(Some(&asked), "s2", Some(1_030), 1_060), Handover::Ask, "a request to another conversation does not count");
        assert_eq!(handover_step(Some(&asked), "s1", None, 1_000 + HANDOVER_WAIT), Handover::Ask, "a request left unanswered is made again");
        let dir = crate::sh::test_dir("lead-handover-request");
        assert_eq!(load_request(&dir), None);
        save_request(&dir, "s1", 1_000).unwrap();
        assert_eq!(handover_step(load_request(&dir).as_ref(), "s1", Some(1_001), 1_001), Handover::Restart, "the request survives a keeper restart");
        assert_eq!(handover_step(Some(&asked), "s1", Some(1_000), 1_000), Handover::Wait, "a request made again after a failed restart waits for a newer handover");
        assert_eq!(handover_written(&dir), None);
        std::fs::write(crate::lead::handover_file(&dir), "billing: ready to push").unwrap();
        assert!(handover_written(&dir).is_some_and(|at| at >= 1_000));
        forget_request(&dir);
        assert_eq!(load_request(&dir), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_request_names_what_the_handover_holds_and_the_board_hears_one_line() {
        let asked = handover_request("/opt/kebbie/kebbie", 78.4);
        assert!(asked.starts_with("Your context is 78% full") && asked.contains("/opt/kebbie/kebbie handover <<'EOF'") && asked.contains("where each task stands, the decisions since your last vault note, and what waits on the user") && asked.contains("Anything you said you would do and have not done goes to /opt/kebbie/kebbie promise before the handover, with no condition when it is due now, since the handover is never checked against what was done; leave registered promises out, kebbie keeps them for your next conversation."), "{asked}");
        assert_eq!(handover_said(78.4), "Restarted the lead on a new conversation that reads its handover first, as its context was 78% full.");
    }

    #[test]
    fn only_the_routine_restarts_a_full_lead_and_the_user_in_its_pane_makes_its_handover_stale() {
        let source = include_str!("restart.rs");
        let run = &source[source.find("\npub fn run_counted(").unwrap()..];
        assert!(run.contains("if lead && pane.focused {\n            crate::lead_restart::forget_request(&state);"), "the user in the lead's pane makes its handover stale");
        assert!(run.contains("Mode::Routine { .. } => config::lead_context_limit()"), "only the routine starts the lead fresh on its own");
    }

    #[test]
    fn l_preselects_resume_while_any_work_is_going_on_and_fresh_only_when_nothing_is() {
        use crate::phase::{Phase, Why};
        use crate::status::tests::{in_phase, task};
        let named = |name: &str, mut item: Item| {
            item.name = name.to_string();
            item
        };
        let mut ready = named("ready", task(Some("idle"), Some("ready"), 2));
        in_phase(&mut ready, Phase::Ready { head: None });
        let mut asks = named("asks", task(Some("idle"), Some("needs-you"), 1));
        in_phase(&mut asks, Phase::NeedsYou(Why::Report));
        let mut pushed_asks = named("pushed", task(Some("idle"), Some("needs-you"), 0));
        in_phase(&mut pushed_asks, Phase::NeedsYou(Why::Report));
        let mut blocked = named("blocked", task(Some("idle"), None, 0));
        in_phase(&mut blocked, Phase::Idle);
        blocked.obstacle = Some(crate::obstacle::Shown { id: "o1".to_string(), state: crate::obstacle::State::Asked, text: "S3 refuses".to_string() });
        let mut between = named("between", task(Some("idle"), None, 0));
        in_phase(&mut between, Phase::Idle);
        between.subtasks.items = vec![crate::tasks::Subtask { id: "s2".to_string(), number: 2, title: "Second".to_string(), state: SubtaskState::Planned, commits: Vec::new(), pushed: Vec::new(), extra: false, added: None, contiguous: true, waits_for: None }];
        let mut waiting = named("waiting", task(Some("idle"), None, 0));
        in_phase(&mut waiting, Phase::Idle);
        let mut parked = named("parked", task(Some("working"), None, 3));
        parked.parked = Some(crate::tasks::Parked { until: None });
        let idle = || named("idle", task(Some("idle"), None, 0));
        assert_eq!(preset(&[], &[]), (FRESH, "fresh: nothing is going on".to_string()), "an empty board starts the lead clean");
        assert_eq!(preset(&[idle(), pushed_asks.clone(), parked.clone()], &[]), (FRESH, "fresh: nothing is going on".to_string()), "an idle task, a pushed one that asks and a parked one keep nothing going");
        let working = || named("working", task(Some("working"), None, 0));
        assert_eq!(preset(&[working(), named("other", task(Some("working"), None, 0)), named("third", task(Some("working"), None, 0))], &[]), (RESUME, "resume: 3 tasks are working".to_string()));
        assert_eq!(preset(&[ready.clone(), asks.clone()], &[]), (RESUME, "resume: 2 tasks have unpushed work".to_string()), "ready or needs-you with commits not out");
        assert_eq!(preset(&[blocked.clone()], &[]).1, "resume: 1 task has an obstacle open");
        assert_eq!(preset(&[between.clone()], &[]).1, "resume: 1 task has open subtasks", "idle between subtasks is still work under way");
        let told = |id: &str, from: &str, to: &str| format!(r#"{{"id":"{id}","at":10,"from":"{from}","to":"{to}","text":"which queue?"}}"#);
        let owed = crate::messages::fold(&told("m1", "waiting@web", "lead"));
        assert_eq!(preset(&[waiting.clone()], &owed).1, "resume: 1 task waits on the lead's answer");
        let answered = crate::messages::fold(&[told("m1", "waiting@web", "lead"), told("m2", "lead", "waiting@web")].join("\n"));
        assert_eq!(preset(&[waiting.clone()], &answered).0, FRESH, "a thread the lead answered last is closed");
        assert_eq!(preset(&[working(), ready, asks, blocked, between, waiting, parked, idle()], &owed).1, "resume: 1 task is working, 1 has an obstacle open, 1 waits on the lead's answer, 2 have unpushed work, 1 has open subtasks", "each task counts once, the kinds in one line");
    }
}

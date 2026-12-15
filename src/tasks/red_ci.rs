use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::messages;
use crate::notice::{Notice, Tone};
use crate::peers;
use crate::permit::Caller;
use crate::repo::{main_checkout, name_of};
use crate::sh::Result;
use super::intent::{self, Work};
use super::pool::{find_task, task_of};

fn dir(state: &Path) -> PathBuf {
    state.join("red-ci")
}

fn file(state: &Path, address: &str) -> PathBuf {
    dir(state).join(format!("{address}.json"))
}

fn read(state: &Path, address: &str) -> Value {
    fs::read_to_string(file(state, address)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_else(|| json!({}))
}

// A hold whose watch is gone, as a done or dropped task leaves it, is still red until CI goes green over it or the user dismisses it.
fn red(state: &Path, address: &str) -> Option<crate::ci::Watch> {
    match crate::ci::load(state, address) {
        Some(watch) => Some(watch).filter(crate::ci::Watch::dismissable),
        None => crate::ci::held_red(state, address),
    }
}

// Main went green over the red run, or the user dismissed it: its hold ends, and with it the red watch, the push waiting for its fix and the waits it blocked.
pub(crate) fn over(state: &Path, red: &crate::ci::Watch) -> Vec<String> {
    crate::ci::end_red(state, &red.address);
    if crate::ci::load(state, &red.address).is_some_and(|watch| watch.sha == red.sha && !watch.running()) {
        crate::ci::forget(state, &red.address);
    }
    if intent::pending(state, &red.address).is_some_and(|pending| pending.work == Work::Ci) {
        intent::forget(state, &red.address);
    }
    super::after::red_ci_superseded(state, &red.address)
}

pub(crate) fn outside_reason(state: &Path, address: &str) -> Option<String> {
    let watch = red(state, address)?;
    let said = read(state, address)["outside"].clone();
    (said["sha"].as_str() == Some(watch.sha.as_str())).then(|| said["reason"].as_str().map(str::to_string)).flatten()
}

pub(crate) fn dismissed(state: &Path, address: &str) -> Vec<Value> {
    read(state, address)["dismissed"].as_array().cloned().unwrap_or_default()
}

// Every dismissed entry of the repo's tasks, kept until a task closes.
pub(crate) fn dismissed_in(state: &Path, repo: &str) -> Vec<Value> {
    let tail = format!("@{repo}.json");
    let names = fs::read_dir(dir(state)).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().to_str().map(str::to_string));
    names.filter_map(|name| name.strip_suffix(".json").filter(|_| name.ends_with(&tail)).map(str::to_string)).flat_map(|address| dismissed(state, &address)).collect()
}

pub(crate) fn forget(state: &Path, address: &str) {
    let _ = fs::remove_file(file(state, address));
}

pub(crate) fn outside_as(state: &Path, caller: &Caller, reason: &str) -> Result<String> {
    let Caller::Task(address) = caller else {
        return Err("kebbie ci outside is the task's word on its own red CI, run by its Claude; the user dismisses a red CI with kebbie ci dismiss".to_string());
    };
    if reason.trim().is_empty() {
        return Err("kebbie ci outside needs the reason: kebbie ci outside \"<what failed, outside the code>\"".to_string());
    }
    let watch = red(state, address).ok_or_else(|| format!("{address} has no red CI to speak of"))?;
    let mut record = read(state, address);
    record["outside"] = json!({ "reason": reason.trim(), "sha": watch.sha, "at": messages::now() });
    crate::state::write(&file(state, address), record.to_string())?;
    let text = format!("{address} says the red CI on {} is outside the code: {}. Only the user can dismiss it (kebbie ci dismiss).", watch.short(), reason.trim());
    if let Err(error) = messages::to_lead_about(address, messages::ToLead::CiOutside, &text) {
        eprintln!("Could not tell the lead: {error}");
    }
    Notice::new(Tone::Done, "Recorded: the red CI is outside the code").next("The board says so on its row; the user decides whether to dismiss it.").detail("task", address).ok()
}

pub fn outside(reason: &str) -> Result<String> {
    outside_as(&crate::lead::state_dir()?, &crate::permit::caller(), reason)
}

pub(crate) fn dismiss_as(state: &Path, caller: &Caller, cwd: &Path, name: Option<&str>, why: Option<&str>) -> Result<String> {
    crate::permit::user_only_as(caller, "dismissing a red CI")?;
    let repo = main_checkout(cwd)?;
    let (task, open) = match (find_task(&repo, name, cwd), name) {
        (Ok(slot), _) => (task_of(&slot).to_string(), true),
        (Err(_), Some(name)) if crate::ci::held(state, &peers::address(peers::task_part(name), &name_of(&repo))) => (peers::task_part(name).to_string(), false),
        (Err(error), _) => return Err(error),
    };
    let task = task.as_str();
    let address = peers::address(task, &name_of(&repo));
    let Some(watch) = red(state, &address) else {
        return Notice::new(Tone::NotNow, "No red CI to dismiss").detail("task", task).err();
    };
    let why = why.map(str::trim).filter(|why| !why.is_empty()).map(str::to_string).or_else(|| outside_reason(state, &address)).unwrap_or_else(|| "dismissed by the user".to_string());
    let what = match &watch.state {
        crate::ci::State::Failed { what, url, .. } | crate::ci::State::Cancelled { what, url, .. } => json!({ "what": what, "url": url }),
        crate::ci::State::Unknown { error, .. } => json!({ "what": error }),
        crate::ci::State::Running => watch.pushed.inherited.as_ref().map_or_else(|| json!({}), |inherited| json!({ "what": inherited.what, "url": inherited.url })),
    };
    let named = match &watch.state {
        crate::ci::State::Cancelled { .. } => "cancelled",
        crate::ci::State::Unknown { .. } => "unknown",
        crate::ci::State::Failed { .. } | crate::ci::State::Running => "red",
    };
    let entry = json!({ "sha": watch.sha, "failed": what, "state": named, "why": why, "at": messages::now() });
    let mut record = read(state, &address);
    record.as_object_mut().map(|record| record.remove("outside"));
    let mut archived = dismissed(state, &address);
    archived.push(entry);
    record["dismissed"] = json!(archived);
    crate::state::write(&file(state, &address), record.to_string())?;
    if crate::ci::held(state, &address) && crate::ci::last_red(state, &watch) {
        super::unblocked::tell(&watch.repo, std::slice::from_ref(&address), &super::unblocked::dismissed(&watch));
    }
    over(state, &watch);
    crate::ci::forget(state, &address);
    let then = if !open {
        "Its task has ended, so nothing closes; the repo's pushes no longer wait on it."
    } else if super::landed::kept_open(state, &address) {
        "It stays open, as the user chose when pushing it."
    } else {
        "kebbie closes the task once its commits are on the default branch."
    };
    if open {
        crate::phase::record(state, &address, "dismiss", &crate::phase::Event::Dismissed { kept_open: super::landed::kept_open(state, &address) });
    }
    let text = format!("The user dismissed the {named} CI of {address} on {}: {why}. {then}", watch.short());
    if let Err(error) = messages::to_lead_about(&address, messages::ToLead::CiDismissed, &text) {
        eprintln!("Could not tell the lead: {error}");
    }
    Notice::new(Tone::Done, format!("Dismissed the {named} CI")).next(then).detail("task", task).detail("why", why).ok()
}

pub fn dismiss(cwd: &Path, name: Option<&str>, why: Option<&str>) -> Result<String> {
    dismiss_as(&crate::lead::state_dir()?, &crate::permit::caller(), cwd, name, why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::test_support::*;

    fn red_watch(dir: &Path, address: &str) -> crate::ci::Watch {
        crate::ci::Watch {
            address: address.to_string(), repo: dir.to_path_buf(), slug: "acme/app".to_string(), sha: "abcdef0123".to_string(), started_at: 1, checked_at: None, close: true, runs: Vec::new(),
            state: crate::ci::State::Failed { at: 2, what: "deploy · release · Deploy".to_string(), url: "https://ci/1".to_string() }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        }
    }

    #[test]
    fn the_task_may_say_its_red_ci_is_outside_the_code_and_only_the_user_dismisses_it() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::ci::save(&state, &red_watch(&dir, &address)).unwrap();
        intent::after_red_ci(&state, &dir, &address, intent::By::User).unwrap();
        assert!(outside_as(&state, &Caller::Lead, "deploy window").is_err(), "the lead does not speak for the task");
        outside_as(&state, &Caller::Task(address.clone()), "pushed outside the deploy window").unwrap();
        assert_eq!(outside_reason(&state, &address).as_deref(), Some("pushed outside the deploy window"));
        assert!(crate::ci::load(&state, &address).is_some(), "saying it waives nothing");
        for caller in [Caller::Task(address.clone()), Caller::Lead, Caller::Agent] {
            assert!(dismiss_as(&state, &caller, &dir, Some("billing"), None).unwrap_err().contains("the user's call"));
        }
        assert!(crate::ci::load(&state, &address).is_some() && intent::pending(&state, &address).is_some());
        let said = dismiss_as(&state, &Caller::User, &dir, Some("billing"), None).unwrap();
        assert!(said.contains("Dismissed the red CI"), "{said}");
        assert!(crate::ci::load(&state, &address).is_none() && intent::pending(&state, &address).is_none(), "the watch and the push waiting for a fix go");
        let archived = dismissed(&state, &address);
        assert_eq!((archived[0]["why"].as_str(), archived[0]["failed"]["what"].as_str()), (Some("pushed outside the deploy window"), Some("deploy · release · Deploy")), "the task's reason is the record's when the user gives none");
        assert!(dismiss_as(&state, &Caller::User, &dir, Some("billing"), Some("again")).unwrap_err().contains("No red CI"));
        crate::ci::save(&state, &red_watch(&dir, &address)).unwrap();
        crate::tasks::landed::keep_open(&state, &address, true);
        let kept = dismiss_as(&state, &Caller::User, &dir, Some("billing"), Some("a flake")).unwrap();
        assert!(kept.contains("It stays open, as the user chose") && !kept.contains("kebbie closes"), "{kept}");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn dismissing_the_last_red_run_tells_the_blocked_tasks_of_its_repo() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let at = |task: &str| peers::address(task, &name_of(&dir));
        let red = red_watch(&dir, &at("billing"));
        crate::ci::save(&state, &red).unwrap();
        crate::ci::hold_red(&state, &red);
        let blocked = messages::Report { state: "blocked".to_string(), next: "nothing".to_string(), head: None, after: Vec::new() };
        messages::log_report(&at("copy"), &blocked, "waiting for main").unwrap();
        dismiss_as(&state, &Caller::User, &dir, Some("billing"), Some("a flake")).unwrap();
        let told: Vec<String> = messages::load().into_iter().filter(|message| message.to == at("copy")).map(|message| message.text).collect();
        assert!(told.len() == 1 && told[0].starts_with("The user dismissed the red CI of") && told[0].contains("did not go green"), "{told:?}");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_user_may_dismiss_the_hold_a_dropped_red_task_left() {
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::repo::git(&slot.path, &["push", "--quiet", "origin", &format!("HEAD:{}", upstream.trim_start_matches("origin/"))]).unwrap();
        crate::repo::git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        super::super::finish::finish(&dir, &slot, &upstream, &state, None).unwrap();
        crate::ci::hold_red(&state, &red_watch(&dir, &address));
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_some());
        let said = dismiss_as(&state, &Caller::User, &dir, Some("billing"), Some("main fixed by hand")).unwrap();
        assert!(said.contains("Dismissed the red CI"), "{said}");
        assert!(crate::ci::holding(&state, &dir, "copy@app").is_none(), "the hold ends without a watch or a task");
        assert_eq!(dismissed(&state, &address)[0]["why"].as_str(), Some("main fixed by hand"));
        assert!(dismiss_as(&state, &Caller::User, &dir, Some("billing"), None).is_err(), "nothing left to dismiss");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_red_hold_under_a_running_fix_is_not_dismissed_and_its_watch_stays() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        crate::ci::hold_red(&state, &red_watch(&dir, &address));
        crate::ci::save(&state, &crate::ci::Watch { sha: "fedcba9876".to_string(), state: crate::ci::State::Running, ..red_watch(&dir, &address) }).unwrap();
        assert!(dismiss_as(&state, &Caller::User, &dir, Some("billing"), None).unwrap_err().contains("No red CI"), "the fix's CI is running");
        assert!(outside_as(&state, &Caller::Task(address.clone()), "a flake").is_err());
        assert!(crate::ci::load(&state, &address).is_some_and(|watch| watch.running()) && crate::ci::held(&state, &address), "the running watch and the hold stay");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn the_user_may_dismiss_a_red_ci_the_task_inherited_and_waits_out() {
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let address = peers::address("billing", &name_of(&dir));
        let inherited = crate::ci::Inherited { from: "1111111aaa".to_string(), since: "0000000bbb".to_string(), what: "ci · clippy".to_string(), url: "https://ci/9".to_string(), culprit: Some("ledger@app".to_string()) };
        let waiting = crate::ci::Watch { state: crate::ci::State::Running, pushed: crate::ci::Pushed { inherited: Some(inherited), ..crate::ci::Pushed::default() }, ..red_watch(&dir, &address) };
        crate::ci::save(&state, &waiting).unwrap();
        assert!(waiting.dismissable() && waiting.running(), "it waits under CI running, yet the user may dismiss it");
        let said = dismiss_as(&state, &Caller::User, &dir, Some("billing"), Some("main is fixed by hand")).unwrap();
        assert!(said.contains("Dismissed the red CI"), "{said}");
        assert!(crate::ci::load(&state, &address).is_none(), "the waiting watch goes");
        let archived = dismissed(&state, &address);
        assert_eq!((archived[0]["state"].as_str(), archived[0]["failed"]["what"].as_str(), archived[0]["failed"]["url"].as_str(), archived[0]["why"].as_str()), (Some("red"), Some("ci · clippy"), Some("https://ci/9"), Some("main is fixed by hand")), "the record keeps the red it inherited");
        cleanup(dir, origin, &slot);
    }
}

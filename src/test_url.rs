use std::fs;
use std::path::{Path, PathBuf};

use crate::sh::Result;

pub const FLAG: &str = "--test-url";
pub const LABEL: &str = "Open the page to test";

fn file(state: &Path, address: &str) -> PathBuf {
    state.join("test-url").join(format!("{address}.txt"))
}

// A full http(s) address as given; a path joined onto the dev server's address, so its host and port are the worktree's own.
pub fn resolve(given: &str, dev_url: Option<&str>) -> Result<String> {
    let given = given.trim();
    if given.is_empty() || given.chars().any(char::is_whitespace) {
        return Err(format!("{FLAG} takes one address: the page to test, as http://… or as a path such as /orders/12/refund on the dev server"));
    }
    if (given.starts_with("https://") || given.starts_with("http://")) && given.len() > 8 {
        return Ok(given.to_string());
    }
    if given.starts_with('/') {
        let base = dev_url.ok_or(format!("{FLAG} {given} is a path, and this repo names no dev server address to put it on: give the whole address (http://…), or set worktree.dev_url (kebbie config shows where)"))?;
        return Ok(format!("{}{given}", base.trim_end_matches('/')));
    }
    Err(format!("{FLAG} \"{given}\" is neither an address (http://…) nor a path on the dev server (/…)"))
}

pub fn save(state: &Path, address: &str, url: &str) -> Result<()> {
    crate::state::write(&file(state, address), url)
}

pub fn load(state: &Path, address: &str) -> Option<String> {
    fs::read_to_string(file(state, address)).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

pub fn forget(state: &Path, address: &str) {
    let _ = fs::remove_file(file(state, address));
}

// A ready report while the task's dev server runs names the page the user tests, so its link reaches the row instead of staying in the task's chat.
pub fn named_when_ready(ready: bool, given: bool, kept: bool, server_running: bool) -> Result<()> {
    if !ready || given || kept || !server_running {
        return Ok(());
    }
    Err(format!("Not reported ready: your dev server runs, and you named no page to test. Add {FLAG} <the page>, as http://… or as a path such as /orders/12/refund on the dev server, so the board and the phone link the user straight to it; {FLAG} / when the change shows on the start page."))
}

#[cfg(test)]
thread_local! {
    pub static SERVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn server_running(worktree: &Path) -> bool {
    #[cfg(test)]
    if SERVING.with(std::cell::Cell::get) {
        return true;
    }
    crate::herdr::workspace_for(worktree).ok().flatten().and_then(|id| crate::herdr::workspace_tokens(&id).ok()).is_some_and(|tokens| tokens["server"].is_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_lands_on_the_worktrees_dev_server() {
        assert_eq!(resolve("/orders/12/refund", Some("http://localhost:3002/")).unwrap(), "http://localhost:3002/orders/12/refund");
        assert_eq!(resolve(" https://wt2.shop.dev/orders?id=4 ", None).unwrap(), "https://wt2.shop.dev/orders?id=4");
        assert!(resolve("/orders", None).unwrap_err().contains("worktree.dev_url"));
        assert!(resolve("orders/12", Some("http://localhost:3002")).unwrap_err().contains("neither an address"));
        assert!(resolve("http://a b", None).unwrap_err().contains("one address"));
    }

    #[test]
    fn the_link_stays_until_the_task_ends() {
        let state = crate::sh::test_dir("test-url-kept");
        save(&state, "billing@shop", "http://localhost:3002/refunds").unwrap();
        assert_eq!(load(&state, "billing@shop").as_deref(), Some("http://localhost:3002/refunds"));
        forget(&state, "billing@shop");
        assert_eq!(load(&state, "billing@shop"), None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_ready_report_with_the_dev_server_running_names_the_page() {
        assert!(named_when_ready(true, false, false, true).unwrap_err().contains("--test-url"));
        assert!(named_when_ready(true, true, false, true).is_ok());
        assert!(named_when_ready(true, false, true, true).is_ok(), "a page named in an earlier report stands");
        assert!(named_when_ready(true, false, false, false).is_ok(), "no dev server, no page to name");
        assert!(named_when_ready(false, false, false, true).is_ok());
    }

    #[test]
    fn a_report_names_the_page_and_later_reports_keep_it() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        let report = |url: Option<&str>| crate::report::report(&slot.path, Some("working"), Some("nothing"), None, &[], None, None, None, url, "refunds");
        assert!(report(Some("/orders/12/refund")).unwrap_err().contains("worktree.dev_url"), "a path needs the dev server's address");
        assert_eq!(load(&state, &address), None, "a refused report names nothing");
        assert!(report(Some("https://wt2.shop.dev/orders/12/refund")).unwrap().contains("link the page to test: https://wt2.shop.dev/orders/12/refund"));
        report(None).unwrap();
        assert_eq!(load(&state, &address).as_deref(), Some("https://wt2.shop.dev/orders/12/refund"), "a later report without it keeps the page");
        forget(&state, &address);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_ready_report_from_a_task_serving_its_dev_server_is_refused_until_it_names_the_page() {
        let (dir, origin, slot, _) = crate::tasks::test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &crate::repo::name_of(&dir));
        let ready = |url: Option<&str>| crate::report::report(&slot.path, Some("ready"), Some("push and close"), None, &[], None, None, None, url, "refunds done");
        SERVING.with(|serving| serving.set(true));
        let refused = ready(None).unwrap_err();
        assert!(refused.contains("you named no page to test") && refused.contains("--test-url /"), "{refused}");
        assert_eq!(load(&state, &address), None);
        let named = ready(Some("https://wt2.shop.dev/orders/12/refund"));
        assert!(named.as_ref().err().is_none_or(|error| !error.contains("named no page")), "{named:?}");
        assert_eq!(load(&state, &address).as_deref(), Some("https://wt2.shop.dev/orders/12/refund"), "the page is kept whatever else the report meets");
        assert!(ready(None).err().is_none_or(|error| !error.contains("named no page")), "a page named earlier stands");
        SERVING.with(|serving| serving.set(false));
        forget(&state, &address);
        crate::tasks::test_support::cleanup(dir, origin, &slot);
    }
}

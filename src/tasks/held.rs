use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::stopped::STALLS_AFTER;

fn file(state: &Path, address: &str) -> PathBuf {
    state.join("push-held").join(address)
}

fn save(state: &Path, address: &str, since: u64, told: bool) -> bool {
    crate::state::write(&file(state, address), json!({ "since": since, "told": told }).to_string()).map_err(|error| eprintln!("Could not keep how long the push of {address} is held: {error}")).is_ok()
}

// A push held behind a task that goes first, counted from the first round that saw it: how long, once, when the lead is to hear of it. One kept from before the push was queued is an earlier push's.
pub(super) fn overdue(state: &Path, address: &str, queued: u64, now: u64) -> Option<u64> {
    let kept = std::fs::read_to_string(file(state, address)).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let Some((since, told)) = kept.and_then(|kept| Some((kept["since"].as_u64()?, kept["told"].as_bool()?))).filter(|(since, _)| *since >= queued) else {
        save(state, address, now.max(queued), false);
        return None;
    };
    let waited = now.saturating_sub(since);
    // Unsaved, the lead would hear it every round.
    (!told && waited >= STALLS_AFTER && save(state, address, since, true)).then_some(waited)
}

pub(super) fn forget(state: &Path, address: &str) {
    let _ = std::fs::remove_file(file(state, address));
}

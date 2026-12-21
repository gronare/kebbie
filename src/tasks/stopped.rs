use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::approval::covers;
use super::intent::{Intent, Through};

// How long kebbie works on getting a stopped push under the user's permission out before the user hears of it, and how far apart its tries are before and after that.
pub(crate) const STALLS_AFTER: u64 = 30 * 60;
const RETRY_EVERY: u64 = 5 * 60;
const RETRY_STALLED_EVERY: u64 = 30 * 60;

// A push under the user's permission that failed, left its line or was refused a place in it: why, since when, and what kebbie did about it; kept until the push goes out or the user takes it over.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stopped {
    pub why: String,
    pub since: u64,
    pub stalled: bool,
    pub refused: Option<String>,
    pub(super) tried: u64,
    pub(super) asked: bool,
    pub(super) fingerprint: Option<String>,
    pub(super) through: Through,
    pub(super) to: Option<String>,
}

impl Stopped {
    fn new(why: &str, now: u64) -> Stopped {
        Stopped { why: one_line(why), since: now, stalled: false, refused: None, tried: now, asked: false, fingerprint: None, through: Through::All, to: None }
    }

    #[cfg(test)]
    pub(crate) fn of(why: &str, refused: Option<&str>, stalled: bool) -> Stopped {
        Stopped { refused: refused.map(str::to_string), stalled, ..Stopped::new(why, 1) }
    }

    // One written by a kebbie from before stops were kept, or by a push that ended without a word.
    pub(super) fn found(now: u64) -> Stopped {
        Stopped { tried: 0, ..Stopped::new("its push stopped before it went out", now) }
    }

    pub(super) fn retry_due(&self, now: u64) -> bool {
        now.saturating_sub(self.tried) >= if self.stalled { RETRY_STALLED_EVERY } else { RETRY_EVERY }
    }

    pub(super) fn same_commits(&self, current: &str) -> bool {
        self.fingerprint.as_deref().is_none_or(|pushed| covers(pushed, current))
    }

    fn to_json(&self) -> Value {
        let through = match self.through {
            Through::All => Value::Null,
            Through::First { count, of } => json!({ "count": count, "of": of }),
        };
        json!({ "why": self.why, "since": self.since, "stalled": self.stalled, "refused": self.refused, "tried": self.tried, "asked": self.asked, "fingerprint": self.fingerprint, "through": through, "to": self.to })
    }

    fn from_json(value: &Value) -> Option<Stopped> {
        let number = |value: &Value| value.as_u64().and_then(|number| usize::try_from(number).ok());
        let through = match &value["through"] {
            Value::Null => Through::All,
            through => Through::First { count: number(&through["count"])?, of: number(&through["of"])? },
        };
        let text = |key: &str| value[key].as_str().map(str::to_string);
        Some(Stopped {
            why: text("why")?, since: value["since"].as_u64()?, stalled: value["stalled"].as_bool()?, refused: text("refused"),
            tried: value["tried"].as_u64()?, asked: value["asked"].as_bool()?, fingerprint: text("fingerprint"), through, to: text("to"),
        })
    }
}

// The headline and git's own error, on the one line the board has for them.
pub(super) fn one_line(why: &str) -> String {
    let spaced = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some(notice) = crate::notice::Notice::parse(why) else { return spaced(why) };
    let error = notice.details.iter().find(|(label, _)| label == "error").or_else(|| notice.details.iter().find(|(label, _)| label == "why")).map(|(_, error)| spaced(error));
    match error {
        Some(error) => format!("{}: {error}", notice.headline),
        None => notice.headline,
    }
}

fn file(state: &Path, address: &str) -> PathBuf {
    state.join("push-stopped").join(address)
}

pub(crate) fn load(state: &Path, address: &str) -> Option<Stopped> {
    Stopped::from_json(&serde_json::from_str(&std::fs::read_to_string(file(state, address)).ok()?).ok()?)
}

pub(super) fn save(state: &Path, address: &str, stopped: &Stopped) {
    if let Err(error) = crate::state::write(&file(state, address), stopped.to_json().to_string()) {
        eprintln!("Could not keep why the push of {address} stopped: {error}");
    }
}

pub(super) fn forget(state: &Path, address: &str) {
    let _ = std::fs::remove_file(file(state, address));
}

// True on the first failure of these commits; a later one keeps the time the first counts from.
pub(super) fn failed(state: &Path, push: &Intent, fingerprint: &str, why: &str, now: u64) -> bool {
    let before = load(state, &push.address).filter(|before| before.refused.is_none() && before.fingerprint.as_deref().is_some_and(|pushed| covers(pushed, fingerprint)));
    let first = before.is_none();
    let fresh = Stopped { fingerprint: Some(fingerprint.to_string()), through: push.through, to: push.to.clone(), ..Stopped::new(why, now) };
    let kept = match before {
        Some(before) => Stopped { since: before.since, stalled: before.stalled, asked: before.asked, ..fresh },
        None => fresh,
    };
    save(state, &push.address, &kept);
    first
}

// Each time out of the line counts its own time, as REPUSHES bounds how often that happens.
pub(super) fn left(state: &Path, push: &Intent, why: &str, now: u64) {
    save(state, &push.address, &Stopped { through: push.through, to: push.to.clone(), ..Stopped::new(why, now) });
}

// A ready report the line's checks refuse is tried every round, so only its time counts on.
pub(super) fn refused(state: &Path, address: &str, report: &str, why: &str, now: u64) -> Stopped {
    let before = load(state, address).filter(|before| before.refused.as_deref() == Some(report));
    let fresh = Stopped { refused: Some(report.to_string()), ..Stopped::new(why, now) };
    let kept = match before {
        Some(before) => Stopped { since: before.since, stalled: before.stalled, tried: before.tried, ..fresh },
        None => fresh,
    };
    if load(state, address).as_ref() != Some(&kept) {
        save(state, address, &kept);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_says_its_reason_on_one_line_and_reads_back_as_written() {
        let state = crate::sh::test_dir("push-stopped");
        let stopped = Stopped { fingerprint: Some("abc".to_string()), through: Through::First { count: 1, of: 2 }, to: Some("release".to_string()), refused: Some("r1".to_string()), ..Stopped::new("✗ Not pushed: git refused the push\n  error: fatal: transport\n    not allowed", 7) };
        assert_eq!(stopped.why, "Not pushed: git refused the push: fatal: transport not allowed");
        save(&state, "billing@app", &stopped);
        assert_eq!(load(&state, "billing@app"), Some(stopped));
        std::fs::remove_dir_all(state).unwrap();
    }
}

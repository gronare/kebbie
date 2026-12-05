use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::questions::Asked;
use crate::sh::Result;

pub const DONE: (&str, &str) = ("Done", "the mock is done: write your plan from the user's reactions to it");
pub const DONE_KEY: char = 'y';
pub const TITLE: &str = "Mock to review";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub comments: u64,
    pub resolved: bool,
}

// The keeper's last reading of a mock's comment threads; error says why the latest reading gave none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Read {
    pub threads: BTreeMap<String, Thread>,
    pub at: u64,
    pub error: Option<String>,
}

impl Read {
    pub fn open(&self) -> usize {
        self.threads.values().filter(|thread| !thread.resolved).count()
    }
}

pub fn asked(url: &str, text: &str) -> Result<Asked> {
    let url = url.trim();
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return Err(format!("kebbie ask --mock takes the mock's https address, as the artifact's publish gave it, not \"{url}\""));
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("kebbie ask --mock <url> needs a line on what the mock shows: kebbie ask --mock <url> \"<what the user is looking at>\"".to_string());
    }
    let (label, meaning) = DONE;
    Ok(Asked { text: format!("{text} {url}"), options: vec![(label.to_string(), meaning.to_string())], recommend: 0, comment: Vec::new() })
}

pub fn file(state: &Path, question: &str) -> PathBuf {
    state.join("mocks").join(format!("{question}.json"))
}

pub fn load(state: &Path, question: &str) -> Option<Read> {
    serde_json::from_str(&std::fs::read_to_string(file(state, question)).ok()?).ok()
}

fn threads(read: Option<&Read>) -> String {
    match read {
        None => "its comments not read yet".to_string(),
        Some(Read { error: Some(error), .. }) => format!("its comments could not be read: {error}"),
        Some(read) => crate::status::plural(read.open(), "open thread"),
    }
}

pub fn row(read: Option<&Read>) -> String {
    format!("{} · {}", TITLE.to_lowercase(), threads(read))
}

pub fn title(read: Option<&Read>) -> String {
    format!("{TITLE} · {}", threads(read))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mock_is_asked_with_its_link_last_and_done_as_its_one_answer() {
        let asked = asked("https://claude.ai/artifact/abc", "The refunds page,\n with the totals on top.").unwrap();
        assert_eq!(asked.text, "The refunds page, with the totals on top. https://claude.ai/artifact/abc");
        assert_eq!((asked.options.len(), asked.options[0].0.as_str(), asked.recommend), (1, "Done", 0), "Done is the user's act, never a recommendation");
        assert!(asked.comment.is_empty());
        assert!(super::asked("claude.ai/artifact/abc", "x").is_err() && super::asked("https://a b", "x").is_err() && super::asked("https://claude.ai/artifact/abc", " ").is_err());
    }

    #[test]
    fn the_row_counts_the_open_threads_and_says_when_none_were_read() {
        assert_eq!(row(None), "mock to review · its comments not read yet");
        let mut read = Read::default();
        read.threads.insert("t1".to_string(), Thread { comments: 2, resolved: false });
        read.threads.insert("t2".to_string(), Thread { comments: 1, resolved: true });
        assert_eq!(row(Some(&read)), "mock to review · 1 open thread");
        assert_eq!(title(Some(&read)), "Mock to review · 1 open thread");
        read.error = Some("Claude Code has no artifact tools".to_string());
        assert_eq!(row(Some(&read)), "mock to review · its comments could not be read: Claude Code has no artifact tools");
        let state = crate::sh::test_dir("mock-read");
        std::fs::create_dir_all(state.join("mocks")).unwrap();
        std::fs::write(file(&state, "question-1"), serde_json::to_string(&Read::default()).unwrap()).unwrap();
        assert_eq!(load(&state, "question-1"), Some(Read::default()));
        std::fs::remove_dir_all(state).unwrap();
    }
}

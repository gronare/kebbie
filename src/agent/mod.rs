pub(crate) mod claude;
pub(crate) mod codex;
pub(crate) mod codex_approval;
pub(crate) mod codex_setup;
pub(crate) mod login;

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::profiles::Profile;
use crate::sh::Result;
use crate::tasks::Session;

pub(crate) use claude::wait_for_prompt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Agent {
    Claude,
    Codex,
}

#[derive(Debug, PartialEq)]
pub enum Started {
    Ready,
    AwaitsTrust,
    AwaitsBypass,
    AwaitsHooks,
    AwaitsSignIn,
    AwaitsModel,
    AwaitsUpdate,
    BypassDisabled,
    Unsettled(String),
}

impl Started {
    // What the agent asks in its Space before it takes a prompt; the answer is the user's, so kebbie sends it no key.
    pub fn asks(&self) -> Option<&'static str> {
        match self {
            Started::AwaitsTrust => Some("whether you trust its folder"),
            Started::AwaitsBypass => Some("you to accept bypass permissions mode"),
            Started::AwaitsHooks => Some("whether to trust the hooks it found new or changed"),
            Started::AwaitsSignIn => Some("you to sign in"),
            Started::AwaitsModel => Some("which model to use, after its notice of a new one"),
            Started::AwaitsUpdate => Some("whether to update it first"),
            Started::Unsettled(_) => Some("something kebbie does not recognise"),
            Started::Ready | Started::BypassDisabled => None,
        }
    }

    // For a caller with no one to hold a prompt for: an agent that may run but never showed itself ready is its error.
    pub fn settled(self) -> Result<Started> {
        match self {
            Started::Unsettled(why) => Err(format!("{why}; see what it waits for there")),
            started => Ok(started),
        }
    }
}

pub struct TaskFiles<'a> {
    pub address: &'a str,
    pub settings: &'a Path,
    pub role: &'a Path,
    pub sandboxed: bool,
    pub git_dir: Option<&'a Path>,
    pub tmp: Option<&'a Path>,
    pub hidden: &'a [String],
    pub codex_roots: &'a [String],
    pub trusted: Option<&'a Path>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Helper {
    Investigator,
    Writer,
}

pub struct Reviewer<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub settings: &'a Path,
    pub prompt: &'a Path,
    pub rules: Option<&'a Path>,
    pub docs: Option<&'a Path>,
    pub answer: &'a Path,
}

// The agents setup chose: Claude always, Codex once kebbie's plugin is in Codex's home in any state, as the setup guide reads it.
pub fn chosen_with(codex_plugin: &codex::Installed) -> Vec<Agent> {
    Agent::ALL.into_iter().filter(|agent| *agent == Agent::Claude || *codex_plugin != codex::Installed::Missing).collect()
}

pub fn chosen_in(codex_home: Option<&Path>) -> Vec<Agent> {
    chosen_with(&codex_home.map_or(codex::Installed::Missing, codex::plugin_state))
}

pub fn chosen() -> Vec<Agent> {
    chosen_in(codex::home().as_deref())
}

impl Agent {
    pub const ALL: [Agent; 2] = [Agent::Claude, Agent::Codex];

    pub fn not_set_up(self) -> String {
        format!("{} is not set up: kebbie setup {}", self.name(), self.key())
    }

    pub fn key(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
        }
    }

    pub fn named(name: &str) -> Result<Agent> {
        if let Some(agent) = Agent::ALL.into_iter().find(|agent| agent.key() == name) {
            return Ok(agent);
        }
        let known = Agent::ALL.map(|agent| format!("\"{}\"", agent.key())).join(", ");
        Err(format!("\"{name}\" is not an agent kebbie runs; use {known}"))
    }

    // The kind herdr starts it as and reports for its pane.
    pub fn kind(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    pub fn of(herdr_agent: &Value) -> Option<Agent> {
        Agent::ALL.into_iter().find(|agent| herdr_agent["agent"] == agent.kind())
    }

    pub fn task_settings(self, kebbie: &str, address: &str, dirs: Option<&crate::sandbox::TaskDirs>, profile: &Profile, sandbox: bool) -> String {
        match self {
            Agent::Claude => claude::with_profile(&claude::with_secrets(&claude::with_build_guard(&crate::inbox::with_inbox(&claude::settings(kebbie, address, dirs, sandbox.then_some(&profile.sandbox)), kebbie, address), kebbie), kebbie, dirs), profile),
            Agent::Codex => serde_json::json!({ "agent": "codex" }).to_string(),
        }
    }

    pub fn start_args(self, mode: Option<&str>, profile: &Profile, files: &TaskFiles, session: &Session) -> Vec<String> {
        match self {
            Agent::Claude => claude::start_args(mode, profile, files.settings, files.role, session),
            Agent::Codex => codex::start_args(mode, profile, files, session),
        }
    }

    pub fn start(self, name: &str, pane: &str, args: &[&str], trusted: bool) -> Result<Started> {
        let name = &crate::herdr::agent_name(name);
        match self {
            Agent::Claude => claude::start_claude(name, pane, args, trusted),
            Agent::Codex => codex::start(name, pane, args, trusted),
        }
    }

    pub fn trusted_by_user(self, dir: &Path) -> bool {
        match self {
            Agent::Claude => claude::trusted_by_user(dir),
            Agent::Codex => codex::trusted_by_user(dir),
        }
    }

    pub fn end(self, pane: &str) -> Result<()> {
        match self {
            Agent::Claude => claude::end_claude(pane),
            Agent::Codex => codex::end(pane),
        }
    }

    pub fn home(self) -> Option<PathBuf> {
        match self {
            Agent::Claude => claude::home(),
            Agent::Codex => codex::home(),
        }
    }

    pub fn transcripts_dir(self, home: &Path, folder: &Path) -> PathBuf {
        match self {
            Agent::Claude => claude::transcripts_dir(home, folder),
            Agent::Codex => home.join("sessions"),
        }
    }

    // The conversation file of this session, looked for first under the folder it ran in.
    pub fn session_transcript(self, home: &Path, folder: Option<&Path>, session: &str) -> Option<PathBuf> {
        match self {
            Agent::Claude => crate::restart::transcript(home, folder, session),
            Agent::Codex => codex::transcript(home, session),
        }
    }

    // The newest conversation the agent began in this folder since a time, as its session id.
    pub fn latest_session(self, home: &Path, folder: &Path, since: std::time::SystemTime) -> Option<String> {
        match self {
            Agent::Claude => crate::tasks::latest_transcript(&claude::transcripts_dir(home, folder), since),
            Agent::Codex => codex::latest_session(home, folder, since),
        }
    }

    pub(crate) fn screens(self) -> &'static claude::Screens {
        match self {
            Agent::Claude => &claude::CLAUDE,
            Agent::Codex => &codex::SCREENS,
        }
    }

    pub fn draft(self, screen: &str) -> crate::typing::Draft {
        match self {
            Agent::Claude => crate::typing::draft(screen),
            Agent::Codex => codex::draft(screen),
        }
    }

    pub fn user_messages(self, transcript: &str) -> Vec<String> {
        match self {
            Agent::Claude => claude::user_messages(transcript),
            Agent::Codex => codex::user_messages_at(transcript).into_iter().map(|(_, text)| text).collect(),
        }
    }

    pub fn user_messages_at(self, transcript: &str) -> Vec<(Option<u64>, String)> {
        match self {
            Agent::Claude => claude::user_messages_at(transcript),
            Agent::Codex => codex::user_messages_at(transcript),
        }
    }

    pub fn resume_args(self, argv: &[String], session: &str) -> std::result::Result<Vec<String>, String> {
        match self {
            Agent::Claude => resume_args(&claude::ARGS, argv, session),
            Agent::Codex => resume_args(&codex::ARGS, argv, session),
        }
    }

    pub fn lacks_role(self, argv: &[String]) -> bool {
        match self {
            Agent::Claude => claude::lacks_role(argv),
            Agent::Codex => codex::lacks_role(argv),
        }
    }

    pub fn reviewer_command(self, reviewer: &Reviewer) -> (&'static str, Vec<String>) {
        match self {
            Agent::Claude => ("claude", claude::reviewer_args(reviewer)),
            Agent::Codex => ("codex", codex::reviewer_args(reviewer)),
        }
    }

    pub fn investigator_command(self, reviewer: &Reviewer, kebbie: &str, helper: Helper) -> (&'static str, Vec<String>) {
        match self {
            Agent::Claude => ("claude", claude::investigator_args(reviewer, kebbie, helper)),
            Agent::Codex => ("codex", codex::investigator_args(reviewer)),
        }
    }

    // Claude reads its role as a system prompt from a file; Codex's exec has none, so the role leads the brief.
    pub fn reviewer_input(self, prompt: &Path, input: &str) -> Result<String> {
        match self {
            Agent::Claude => Ok(input.to_string()),
            Agent::Codex => Ok(format!("{}\n\n---\n\n{input}", std::fs::read_to_string(prompt).map_err(|error| format!("{}: {error}", prompt.display()))?.trim_end())),
        }
    }

    pub fn reviewer_settings(self, kebbie: &str, sandbox: bool) -> String {
        claude::reviewer_settings(kebbie, sandbox)
    }
}

// What an agent's command line holds, as kebbie reads it to start the same process again on another session.
pub(crate) struct ArgSpec {
    pub program: &'static str,
    pub runtimes: &'static [&'static str],
    pub script: fn(&str) -> bool,
    pub switches: &'static [&'static str],
    pub values: &'static [&'static str],
    pub optionals: &'static [&'static str],
    pub many: &'static [&'static str],
    pub dropped_switches: &'static [&'static str],
    pub dropped_values: &'static [&'static str],
    pub dropped_optionals: &'static [&'static str],
    pub refused: &'static [&'static str],
    pub before: &'static [&'static str],
    pub after: &'static [&'static str],
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// The process's own flags, without its conversation and prompt, between the spec's before and after words and the session; an option kebbie cannot place is refused, since its next word could be a prompt that would be sent again.
fn resume_args(spec: &ArgSpec, argv: &[String], session: &str) -> std::result::Result<Vec<String>, String> {
    let start = match argv {
        [program, ..] if base(program) == spec.program => 1,
        [program, script, ..] if spec.runtimes.iter().any(|name| base(program).starts_with(name)) && (spec.script)(script) => 2,
        [] => return Err("its command line is empty".to_string()),
        [program, ..] => return Err(format!("its command is {}, not {}", base(program), spec.program)),
    };
    let words = &argv[start..];
    let next_is_value = |index: usize| words.get(index).is_some_and(|word| !word.starts_with('-'));
    let mut kept: Vec<String> = spec.before.iter().map(|word| word.to_string()).collect();
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        index += 1;
        if word == "--" {
            break;
        }
        if !word.starts_with('-') || word == "-" {
            continue;
        }
        let flag = word.split_once('=').map_or(word, |(flag, _)| flag);
        let inline = flag.len() < word.len();
        if spec.refused.contains(&flag) {
            return Err(format!("it runs with {flag}, which a resumed session cannot keep"));
        }
        if spec.dropped_switches.contains(&flag) {
            continue;
        }
        if spec.dropped_values.contains(&flag) {
            index += usize::from(!inline);
            continue;
        }
        if spec.dropped_optionals.contains(&flag) {
            index += usize::from(!inline && next_is_value(index));
            continue;
        }
        kept.push(word.to_string());
        if spec.switches.contains(&flag) || inline {
            continue;
        }
        if spec.values.contains(&flag) {
            let value = words.get(index).ok_or(format!("its {flag} has no value"))?;
            kept.push(value.clone());
            index += 1;
        } else if spec.optionals.contains(&flag) {
            if next_is_value(index) {
                kept.push(words[index].clone());
                index += 1;
            }
        } else if spec.many.contains(&flag) {
            while next_is_value(index) {
                kept.push(words[index].clone());
                index += 1;
            }
        } else {
            return Err(format!("it runs with {flag}, an option kebbie does not know"));
        }
    }
    kept.extend(spec.after.iter().map(|word| word.to_string()));
    kept.push(session.to_string());
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_is_named_by_its_key_and_its_pane_by_the_kind_herdr_reports() {
        assert_eq!(Agent::named("claude"), Ok(Agent::Claude));
        assert_eq!(Agent::named("codex"), Ok(Agent::Codex));
        assert_eq!(Agent::named("vim").unwrap_err(), "\"vim\" is not an agent kebbie runs; use \"claude\", \"codex\"");
        assert_eq!(Agent::of(&serde_json::json!({ "agent": "claude" })), Some(Agent::Claude));
        assert_eq!(Agent::of(&serde_json::json!({ "agent": "codex" })), Some(Agent::Codex));
        assert_eq!(Agent::of(&serde_json::json!({ "agent": "gemini" })), None, "a pane of an agent kebbie has no adapter for is not kebbie's");
        assert_eq!(Agent::Codex.kind(), "codex", "herdr agent start --kind codex");
    }

    #[test]
    fn claude_is_always_chosen_and_codex_once_kebbies_plugin_is_in_its_home_in_any_state() {
        let home = crate::sh::test_dir("agent-chosen");
        assert_eq!(chosen_in(None), [Agent::Claude]);
        assert_eq!(chosen_in(Some(&home)), [Agent::Claude], "no plugin: Codex was not chosen in setup");
        codex::install(&home, "/opt/kebbie").unwrap();
        assert_eq!(chosen_in(Some(&home)), [Agent::Claude, Agent::Codex]);
        assert_eq!(chosen_with(&codex::Installed::Stale(vec!["hooks/hooks.json"])), [Agent::Claude, Agent::Codex], "an out-of-date plugin is still a choice, for setup to bring along");
        assert_eq!(chosen_with(&codex::Installed::UnderOldId(home.clone())), [Agent::Claude, Agent::Codex]);
        assert_eq!(chosen_with(&codex::Installed::Replaced(vec![home.clone()])), [Agent::Claude, Agent::Codex]);
        assert_eq!(Agent::Codex.not_set_up(), "Codex is not set up: kebbie setup codex");
        std::fs::remove_dir_all(home).unwrap();
    }
}

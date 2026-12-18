use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::messages::{self, Message, USER_LABEL};
use crate::peers;
use crate::questions::Unanswered;
use crate::sh::Result;

pub const KIND: &str = "secret";
pub const FLAG: &str = "--secret";
const FILE: &str = "secrets.env";
const VALUES: &str = "secrets";
const MAX_VALUE_BYTES: usize = 8 * 1024;

pub const FILL_IN: usize = 0;
pub const OPTIONS: [(&str, &str); 2] = [
    ("Fill in", "put the key in the task's environment, never in its transcript"),
    ("Decline", "the task goes on without it"),
];

pub const NOT_IN_AN_ANSWER: &str = "A key goes in through Fill in's own field, sealed to the machine alone, or on the board at the machine; an answer is no place for it.";

// The file every command of the task sources, in the task's own temp folder, which kebbie deletes with the task.
pub fn file_in(tmp: &Path) -> PathBuf {
    tmp.join(FILE)
}

pub fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    let shaped = name.chars().next().is_some_and(|first| first.is_ascii_uppercase() || first == '_')
        && name.chars().all(|char| char.is_ascii_uppercase() || char.is_ascii_digit() || char == '_');
    if !shaped || name.len() > 64 {
        return Err(format!("{FLAG} takes the environment variable's name in capitals, digits and _, as OPENAI_API_KEY, not \"{name}\""));
    }
    Ok(name.to_string())
}

// A pasted key often ends in a newline; a PEM key keeps the ones inside it.
fn check_value(value: &str) -> std::result::Result<&str, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Fill in takes the key; paste it before sending, or choose Decline".to_string());
    }
    if value.len() > MAX_VALUE_BYTES || value.chars().any(|char| char.is_control() && char != '\n') {
        return Err("The key must be text, at most 8 KiB, with no control characters but line breaks".to_string());
    }
    Ok(value)
}

// Each key in a file of its own beside the env file, which is written whole from them, so no value is ever parsed back out of shell text.
fn values_dir(file: &Path) -> PathBuf {
    file.with_file_name(VALUES)
}

pub fn store(file: &Path, name: &str, value: &str) -> Result<()> {
    let name = check_name(name)?;
    let value = check_value(value)?;
    let dir = values_dir(file);
    crate::state::write(&dir.join(&name), value)?;
    let mut names: Vec<String> = std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?.flatten()
        .filter_map(|entry| check_name(&entry.file_name().to_string_lossy()).ok()).collect();
    names.sort();
    let lines = names.iter().map(|name| {
        let value = std::fs::read_to_string(dir.join(name)).map_err(|error| format!("{}: {error}", dir.join(name).display()))?;
        Ok(format!("export {name}={}\n", crate::sh::quote(&value)))
    }).collect::<Result<String>>()?;
    crate::state::write(file, lines)
}

// The rules that keep Claude's Read tool from showing a key in the transcript; the temp folder stays the task's to write.
pub fn deny_rules(tmp: &Path) -> Vec<String> {
    let file = file_in(tmp);
    vec![format!("Read(/{})", file.display()), format!("Read(/{}/**)", values_dir(&file).display())]
}

pub fn source_line(file: &Path) -> String {
    let file = crate::sh::quote(&file.to_string_lossy());
    format!("[ -f {file} ] && . {file}\n")
}

// kebbie's SessionStart hook: Claude Code runs its env file's lines before every command, so a key filled in mid-session reaches the next one.
pub fn hook(file: Option<&str>) -> String {
    let (Some(file), Some(env_file)) = (file, std::env::var_os("CLAUDE_ENV_FILE")) else { return String::new() };
    if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(env_file) {
        let _ = std::io::Write::write_all(&mut out, source_line(Path::new(file)).as_bytes());
    }
    String::new()
}

// The file a question names, kept to a task's temp folder so no log line can point the key anywhere else.
fn target(message: &Message) -> std::result::Result<(String, PathBuf), Unanswered> {
    let secret = message.question.as_ref().and_then(|question| question.secret.clone()).ok_or_else(|| Unanswered::Failed("That question names no key".to_string()))?;
    let root = crate::tasks::task_tmp_root();
    let file = PathBuf::from(&secret.file);
    let inside = file.parent().is_some_and(|dir| dir.parent() == Some(root.as_path())) && file.file_name().is_some_and(|name| name == FILE);
    if !inside {
        return Err(Unanswered::Failed(format!("The question's key file is not in a task's temp folder under {}", root.display())));
    }
    Ok((secret.name, file))
}

pub fn told(name: &str) -> String {
    format!("{name} is set in your environment: every command you run from now on has ${name}. Never print it, echo it, write it to a file, or put it in a commit, message or note.")
}

// Where a key may come from: the board at the machine, or a phone's command sealed to the machine alone; any other answer may only decline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Through {
    Board,
    Sealed,
    Answer,
}

// The key goes into the task's file and nowhere else: the task, the lead and the log learn only that it is set; a decline carries its comment like any answer.
pub fn answer(message: &Message, choice: Option<usize>, value: &str, sessions: &[peers::Session], through: Through, late: bool) -> std::result::Result<String, Unanswered> {
    let (name, file) = target(message)?;
    let (text, copy) = match choice {
        Some(FILL_IN) if through == Through::Answer => return Err(Unanswered::NotAllowed(NOT_IN_AN_ANSWER.to_string())),
        Some(FILL_IN) => {
            store(&file, &name, check_value(value).map_err(Unanswered::Invalid)?).map_err(Unanswered::Failed)?;
            (told(&name), format!("{} asked for {name}; the user filled it in {}, and it is in the task's environment", message.from, if through == Through::Sealed { "on the phone" } else { "on the board" }))
        }
        Some(_) => {
            let text = crate::questions::answer_text(message, choice, value).map_err(Unanswered::Invalid)?;
            let copy = format!("{} asked for {name}; the user declined{}", message.from, if value.trim().is_empty() { String::new() } else { format!(": {}", value.trim()) });
            (text, copy)
        }
        None => return Err(Unanswered::Invalid(format!("Choose Fill in or Decline: a key is never sent in your own words, which reach the task's transcript ({name})"))),
    };
    let told = match sessions.iter().find(|session| session.address == message.from) {
        Some(task) => messages::send_locked(USER_LABEL, &[task], &text, sessions, Some(&message.id), Some("answer"))?.join(" "),
        None => {
            messages::hold_for(USER_LABEL, &message.from, &text, Some(&message.id), Some("answer"))?;
            format!("{} has no session now; held, and delivered when it runs.", message.from)
        }
    };
    if late || !sessions.iter().any(|session| session.address == message.from) {
        messages::append(&json!({ "id": message.id, "at": messages::now(), "state": "answered" }))?;
    }
    messages::copy_to_lead_locked(&message.from, &copy, None, sessions)?;
    crate::hub::notices::settle(crate::hub::notices::Subject::Question, &message.from);
    let title = if choice == Some(FILL_IN) { "Set" } else { "Declined" };
    Ok(crate::notice::Notice::new(crate::notice::Tone::Done, title).next(told).detail("task", &message.from).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_shell_variable_in_capitals() {
        assert_eq!(check_name(" OPENAI_API_KEY ").unwrap(), "OPENAI_API_KEY");
        for bad in ["", "openai", "1KEY", "KEY-NAME", "KEY NAME", "PATH;rm"] {
            assert!(check_name(bad).is_err(), "{bad:?} is no variable name");
        }
    }

    #[test]
    fn the_env_file_exports_each_key_quoted_and_only_its_owner_reads_them() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("kebbie-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = file_in(&dir);
        store(&file, "API_KEY", "one\n").unwrap();
        store(&file, "OTHER", "two").unwrap();
        store(&file, "API_KEY", "three").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "export API_KEY='three'\nexport OTHER='two'\n", "a name filled in again replaces its value");
        store(&file, "PEM", "-----BEGIN KEY-----\nit's $HOME `id`\n-----END KEY-----").unwrap();
        for written in [file.clone(), dir.join(VALUES).join("PEM")] {
            assert_eq!(std::fs::metadata(&written).unwrap().permissions().mode() & 0o777, 0o600, "{}", written.display());
        }
        let out = std::process::Command::new("sh").arg("-c").arg(format!("{}printf %s \"$PEM\"", source_line(&file).replace('\n', ";"))).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "-----BEGIN KEY-----\nit's $HOME `id`\n-----END KEY-----", "the shell reads the value as typed, expanding nothing");
        assert!(store(&file, "KEY", "a\u{7}b").is_err() && store(&file, "KEY", "  ").is_err() && store(&file, "KEY", &"x".repeat(MAX_VALUE_BYTES + 1)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

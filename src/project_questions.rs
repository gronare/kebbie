use crate::messages::{Message, USER_LABEL};
use crate::projects::Project;
use crate::sh::Result;

pub const FLAG: &str = "--open-question";

// The questions a plan note leaves to the user before work starts: its `- [ ]` lines under Open questions.
pub fn blocking_in(body: &str) -> Vec<String> {
    crate::item_template::for_source("vault").questions_in(body).into_iter().filter(|question| question.blocks).map(|question| question.text).collect()
}

// Read when the project starts, so a lead that ticks or rewrites the note's questions cannot settle them for the user.
pub fn kept_at_start(from: &str, read: &dyn Fn(&str) -> Option<String>) -> Result<Vec<String>> {
    let key = from.strip_prefix("vault:").unwrap_or(from);
    let body = read(key).ok_or_else(|| format!("kebbie could not read {from}: it reads the plan's open questions when the project starts, so its lead puts each to you before you approve the spec. Check the note's path in the vault and start the project again"))?;
    Ok(blocking_in(&body))
}

fn questions_of(project: &Project, read: &dyn Fn(&str) -> Option<String>) -> Result<Vec<String>> {
    match (&project.questions, &project.from) {
        (Some(kept), _) => Ok(kept.clone()),
        (None, Some(from)) => read(from.strip_prefix("vault:").unwrap_or(from)).map(|body| blocking_in(&body)).ok_or_else(|| format!("kebbie could not read {from}, the plan this project started from, so it cannot tell which of its open questions wait for the user; tell the lead with kebbie tell lead, and try again once the vault answers")),
        (None, None) => Ok(Vec::new()),
    }
}

// Only the user's own answer counts: a question marked answered as its task ended, or settled elsewhere through the lead, carries no word of theirs.
fn answered_by_user(messages: &[Message], question: &Message) -> bool {
    messages.iter().any(|message| message.from == USER_LABEL && message.to == question.from && message.about.as_deref() == Some(question.id.as_str()) && message.kind.as_deref() == Some("answer"))
}

// Which of the plan's questions no question from this lead, answered by the user, has put to them yet; numbered as the plan lists them.
pub fn unasked<'a>(questions: &'a [String], messages: &[Message], lead: &str) -> Vec<(usize, &'a str)> {
    questions.iter().enumerate().filter(|(_, text)| {
        !messages.iter().any(|message| message.from == lead && message.question.as_ref().is_some_and(|asked| asked.open_question.as_deref() == Some(text.as_str())) && answered_by_user(messages, message))
    }).map(|(index, text)| (index + 1, text.as_str())).collect()
}

fn numbered(questions: &[(usize, &str)]) -> String {
    questions.iter().map(|(number, text)| format!("\n  {number}. {text}")).collect()
}

pub struct Asking<'a> {
    pub me: &'a str,
    pub open_question: Option<&'a str>,
    pub plan: bool,
    pub mock: bool,
}

// A project lead's question: which of its plan's open questions it puts to the user, and its spec only once the user answered every one.
pub fn check(asking: &Asking, project: Option<&Project>, messages: &[Message], read: &dyn Fn(&str) -> Option<String>) -> Result<Option<String>> {
    let Some(project) = project.filter(|project| project.lead_address() == asking.me) else {
        return match asking.open_question {
            Some(_) => Err(format!("kebbie ask {FLAG} is a project lead's, for a question its plan leaves to the user")),
            None => Ok(None),
        };
    };
    let questions = questions_of(project, read)?;
    if let Some(wanted) = asking.open_question {
        if asking.plan || asking.mock {
            return Err(format!("kebbie ask {FLAG} asks one of the plan's open questions with its own options; it takes no --plan or --mock"));
        }
        let listed = numbered(&questions.iter().enumerate().map(|(index, text)| (index + 1, text.as_str())).collect::<Vec<_>>());
        let number = wanted.trim().parse::<usize>().ok().filter(|number| (1..=questions.len()).contains(number));
        return match number {
            Some(number) => Ok(Some(questions[number - 1].clone())),
            None if questions.is_empty() => Err(format!("The plan {} leaves no open question to the user, so kebbie ask {FLAG} has none to ask", project.from.as_deref().unwrap_or(&project.goal))),
            None => Err(format!("kebbie ask {FLAG} takes the number of one of the plan's open questions:{listed}")),
        };
    }
    if !asking.plan {
        return Ok(None);
    }
    let left = unasked(&questions, messages, asking.me);
    if left.is_empty() {
        return Ok(None);
    }
    Err(format!(
        "The plan {} leaves these questions to the user, and they have not answered them yet:{}\nPut each to them before the spec, one at a time, as kebbie ask {FLAG} <number> --option \"<label>: <what they get>\" --option \"<label>: <what they get>\" --recommend <n> \"<the question in their words>\", and write their answers into the spec. Your own proposal on one of them is not a decision taken.",
        project.from.as_deref().unwrap_or_default(),
        numbered(&left),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PLAN: &str = "# Shop\n\n## Goal\nA shop.\n\n## Open questions\n- [ ] Card payments or invoices?\n- [ ] Ship abroad?\n- Which test covers checkout, settled in the work\n- [x] Name it Prints?\n";

    fn shop(questions: Option<Vec<String>>) -> Project {
        Project { name: "shop".to_string(), goal: String::new(), from: Some("vault:Projects/shop-plan.md".to_string()), repos: vec!["web".to_string()], started: 7, questions, standing: None }
    }

    fn kept() -> Option<Vec<String>> {
        Some(blocking_in(PLAN))
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    fn asking<'a>(open_question: Option<&'a str>, plan: bool) -> Asking<'a> {
        Asking { me: "shop.lead", open_question, plan, mock: false }
    }

    fn log(lines: &[serde_json::Value]) -> Vec<Message> {
        crate::messages::fold(&lines.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"))
    }

    fn asked(id: &str, open_question: &str) -> serde_json::Value {
        json!({ "id": id, "at": 1, "from": "shop.lead", "to": "lead", "text": "Kort eller faktura?", "state": "asked", "question": { "options": [{ "label": "Kort", "meaning": "a" }, { "label": "Faktura", "meaning": "b" }], "recommend": 1, "open_question": open_question } })
    }

    fn answer(about: &str) -> serde_json::Value {
        json!({ "id": format!("a-{about}"), "at": 2, "from": USER_LABEL, "to": "shop.lead", "text": "Kort", "state": "logged", "about": about, "kind": "answer" })
    }

    #[test]
    fn only_the_plans_unticked_questions_wait_on_the_user() {
        assert_eq!(blocking_in(PLAN), ["Card payments or invoices?", "Ship abroad?"]);
        assert_eq!(kept_at_start("vault:Projects/shop-plan.md", &|key| (key == "Projects/shop-plan.md").then(|| PLAN.to_string())).unwrap(), ["Card payments or invoices?", "Ship abroad?"]);
        assert!(kept_at_start("vault:Projects/gone.md", &none).unwrap_err().contains("could not read vault:Projects/gone.md"), "a plan kebbie cannot read is no plan without questions");
    }

    #[test]
    fn a_project_lead_cannot_put_its_spec_up_while_a_plan_question_waits_on_the_user() {
        let refused = check(&asking(None, true), Some(&shop(kept())), &[], &none).unwrap_err();
        assert!(refused.contains("1. Card payments or invoices?") && refused.contains("2. Ship abroad?") && refused.contains("kebbie ask --open-question <number>"), "{refused}");
        let one = log(&[asked("q1", "Card payments or invoices?"), answer("q1")]);
        let refused = check(&asking(None, true), Some(&shop(kept())), &one, &none).unwrap_err();
        assert!(!refused.contains("Card payments") && refused.contains("2. Ship abroad?"), "the answered one is settled: {refused}");
        let unanswered = log(&[asked("q1", "Card payments or invoices?"), asked("q2", "Ship abroad?"), answer("q1")]);
        assert!(check(&asking(None, true), Some(&shop(kept())), &unanswered, &none).unwrap_err().contains("2. Ship abroad?"), "asking is not enough: the user answers");
        for mark in ["relayed", "answered"] {
            let marked = log(&[asked("q1", "Card payments or invoices?"), answer("q1"), asked("q2", "Ship abroad?"), json!({ "id": "q2", "at": 3, "state": mark })]);
            assert!(check(&asking(None, true), Some(&shop(kept())), &marked, &none).unwrap_err().contains("2. Ship abroad?"), "a question marked {mark} with no answer of the user's is not answered");
        }
        let both = log(&[asked("q1", "Card payments or invoices?"), answer("q1"), asked("q2", "Ship abroad?"), answer("q2")]);
        assert_eq!(check(&asking(None, true), Some(&shop(kept())), &both, &none).unwrap(), None);
    }

    #[test]
    fn the_questions_kept_at_the_start_hold_though_the_note_changes() {
        let ticked = "## Open questions\n- [x] Card payments or invoices?\n";
        assert!(check(&asking(None, true), Some(&shop(kept())), &[], &|_| Some(ticked.to_string())).is_err(), "ticking the note does not answer for the user");
        assert!(check(&asking(None, true), Some(&shop(None)), &[], &|_| Some(PLAN.to_string())).unwrap_err().contains("Ship abroad?"), "a project kept no questions reads its plan when it asks");
        assert!(check(&asking(None, true), Some(&shop(None)), &[], &none).unwrap_err().contains("could not read"), "an unread plan refuses rather than lets the spec through");
    }

    #[test]
    fn the_open_question_flag_names_one_of_the_plans_questions() {
        assert_eq!(check(&asking(Some("2"), false), Some(&shop(kept())), &[], &none).unwrap().as_deref(), Some("Ship abroad?"));
        assert!(check(&asking(Some("3"), false), Some(&shop(kept())), &[], &none).unwrap_err().contains("1. Card payments or invoices?\n  2. Ship abroad?"));
        assert!(check(&asking(Some("1"), true), Some(&shop(kept())), &[], &none).unwrap_err().contains("takes no --plan"));
        assert!(check(&Asking { me: "billing@web", open_question: Some("1"), plan: false, mock: false }, None, &[], &none).unwrap_err().contains("project lead's"));
        assert_eq!(check(&Asking { me: "billing@web", open_question: None, plan: true, mock: false }, None, &[], &none).unwrap(), None, "a task's plan is not a project's spec");
        let goal = Project { from: None, goal: "A shop".to_string(), questions: None, ..shop(None) };
        assert_eq!(check(&asking(None, true), Some(&goal), &[], &none).unwrap(), None, "a project from a goal has no plan questions");
    }

    #[test]
    fn kebbie_ask_runs_the_check_before_it_records_the_question() {
        let source = include_str!("questions.rs");
        let ask = &source[source.find("pub fn ask(").unwrap()..];
        let check = ask.find("crate::project_questions::check(").expect("kebbie ask checks a project lead's plan questions");
        assert!(check < ask.find("messages::append(&record)").unwrap(), "the check refuses before the question reaches the board");
    }
}

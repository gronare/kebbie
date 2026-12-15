use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use kebbie_hub_protocol::{Link, LinkKind, MAX_LINKS, MAX_QUESTION_BODY_CHARS, MAX_QUESTION_TITLE_CHARS, is_link_url};
use kebbie_hub_protocol::{Agent, AgentStatus, Board, Checkout, Ci, CiState, Counts, Git, Group, Item, Later, LaterState, MAX_RULE_NAMES, NextPart, NextRow, OverrideBy, Prompt, PromptOption, PushPermission, Question, QuestionOption, Recover, Report, RoutineSummary, Rules, RulesOverride, RulesState, SecondOpinion, Verdict, VerdictOutcome};
use kebbie_hub_protocol::{CheckShown, MAX_CHECK_LINE_CHARS, MAX_CHECK_RAN, MAX_RAN_COMMAND_CHARS, Ran};
use kebbie_hub_protocol::{Added, Assessment, AssessmentWord, Judgement, MAX_ASSESSMENT_REASON_CHARS, DecidedBy, DecisionKind, KebbieQuestion, MAX_ADDED_REASON_CHARS, MAX_OBSTACLE_CHARS, Obstacle, ObstacleDecision, ObstacleState, OrderRow, Pushable, Stage, Subtask, SubtaskState};

use super::blobs::{Attachment, PLAN_LIMIT};
use crate::menu::Menu;
use crate::next::{self, Part};
use crate::status::{self, Surface};

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

// What the board reads beyond the items: the menu on each blocked agent's screen by address, each profile's model by name, the repos whose subtasks must be accepted, and each task's latest obstacle by address.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub menus: BTreeMap<String, Menu>,
    pub models: BTreeMap<String, String>,
    pub home: Option<String>,
    pub accepting: BTreeSet<String>,
    pub obstacles: BTreeMap<String, Obstacle>,
    pub kebbie: BTreeMap<String, Vec<crate::kebbie_questions::Asked>>,
    pub assessed: BTreeMap<String, u64>,
    pub cards: BTreeMap<String, String>,
    pub notes: BTreeMap<String, String>,
    pub leads: Vec<crate::messages::Message>,
}

fn group(group: status::Group) -> Option<Group> {
    Some(match group {
        status::Group::NeedsYou => Group::NeedsYou,
        status::Group::ToCheck => Group::ToCheck,
        status::Group::Working | status::Group::GoingOut => Group::Working,
        status::Group::InReview => Group::ToReview,
        status::Group::ReadyToPush => Group::ReadyToPush,
        status::Group::CiRunning => Group::CiRunning,
        status::Group::Idle | status::Group::WaitingOn | status::Group::OnBranch => Group::Idle,
        status::Group::Queued | status::Group::Parked => return None,
    })
}

fn agent(item: &status::Item, seen: &Seen) -> Option<Agent> {
    let running = item.agent.as_ref()?;
    let status = match running.status.as_str() {
        "working" => AgentStatus::Working,
        "blocked" => AgentStatus::Blocked,
        "idle" => AgentStatus::Idle,
        "done" => AgentStatus::Done,
        _ => return None,
    };
    let model = item.profile.as_ref().and_then(|profile| seen.models.get(profile)).cloned();
    Some(Agent { status, kind: Some(running.kind.key().to_string()), model })
}

fn report(item: &status::Item) -> Option<Report> {
    let message = item.report.as_ref()?;
    let report = message.report.as_ref()?;
    Some(Report { state: report.state.clone(), next: message.next_for_you().map(str::to_string), summary: message.text.clone(), at: message.at })
}

const ANSWER: &str = "answer: ";

fn fits_title(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= MAX_QUESTION_TITLE_CHARS && !text.chars().any(char::is_control)
}

// What is asked on one line and the rest as its body: the question's first line when more follow, else the report's next when the question starts with it.
pub fn title_and_body(text: &str, next: Option<&str>) -> (Option<String>, Option<String>) {
    let text = text.trim();
    let body = |rest: &str| -> Option<String> {
        let rest: String = rest.trim().chars().map(|char| if char.is_control() && char != '\n' { ' ' } else { char }).collect();
        (!rest.is_empty()).then_some(rest)
    };
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim();
    if !rest.trim().is_empty() && fits_title(first) {
        return (Some(first.to_string()), body(rest));
    }
    let next = next.map(|next| next.strip_prefix(ANSWER).unwrap_or(next).trim()).filter(|next| fits_title(next));
    if let Some((next, after)) = next.and_then(|next| Some((next, text.strip_prefix(next)?))) {
        return (Some(next.to_string()), body(after));
    }
    if fits_title(text) { (Some(text.to_string()), None) } else { (None, None) }
}

fn local_host(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    ["localhost", "127.", "0.0.0.0", "[::1]"].iter().any(|local| host.starts_with(local))
}

// The board's own link label as the phone names it: what the link is, without the verb.
fn link(label: &str, url: &str) -> Option<Link> {
    if local_host(url) || !is_link_url(url) {
        return None;
    }
    let named = label.strip_prefix("Open ").unwrap_or(label);
    let named = named.strip_prefix("the ").unwrap_or(named);
    let (kind, label) = if url.starts_with("obsidian://") {
        (LinkKind::Note, "Vault note".to_string())
    } else if named.starts_with("CI run") {
        (LinkKind::Ci, named.to_string())
    } else if let Some(more) = named.strip_prefix("pull request") {
        (LinkKind::Pr, format!("Pull request{more}"))
    } else if let Some(more) = named.strip_prefix("mock") {
        (LinkKind::Mock, format!("Mockup{more}"))
    } else if let Some(more) = named.strip_prefix("page to test") {
        (LinkKind::Dev, format!("Page to test{more}"))
    } else if let Some(more) = named.strip_prefix("dev server") {
        (LinkKind::Dev, format!("Dev server{more}"))
    } else {
        (LinkKind::Other, named.to_string())
    };
    let label: String = label.chars().take(kebbie_hub_protocol::MAX_LINK_LABEL_CHARS).collect();
    (!label.trim().is_empty()).then_some(Link { kind, label, url: url.to_string() })
}

fn unique(links: impl IntoIterator<Item = Link>) -> Vec<Link> {
    let mut kept: Vec<Link> = Vec::new();
    for link in links {
        if kept.len() < MAX_LINKS && !kept.iter().any(|seen| seen.url == link.url) {
            kept.push(link);
        }
    }
    kept
}

fn urls_in(text: &str) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for word in text.split(|character: char| character.is_whitespace() || "()<>[]\"'`".contains(character)) {
        let url = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if (url.starts_with("https://") || url.starts_with("http://")) && url.len() > 8 && !urls.iter().any(|seen| seen == url) {
            urls.push(url.to_string());
        }
    }
    urls
}

// A question's link rows, mocks first, so the mock a question asks about is the first row the phone shows.
fn question_links(text: &str, kept: Vec<Link>) -> Vec<Link> {
    let mut links: Vec<Link> = kept.into_iter().chain(urls_in(text).into_iter().filter_map(|url| link(&crate::board::link_label(&url), &url))).collect();
    links.sort_by_key(|link| link.kind != LinkKind::Mock);
    unique(links)
}

// Every address a question's plan names joins its link rows, so a mock named only in the plan note reaches the phone as a row of its own.
fn add_plan_links(board: &mut Board, plans: &BTreeMap<String, String>) {
    for item in &mut board.items {
        if let (Some(question), Some(plan)) = (item.question.as_mut(), plans.get(&item.address)) {
            question.links = question_links(plan, std::mem::take(&mut question.links));
        }
    }
}

// Every question the phone shows, by the address it shows under: a shown task's own, and each project lead's, which no task carries.
fn asked<'a>(items: &'a [status::Item], leads: &'a [crate::messages::Message]) -> Vec<(String, &'a crate::messages::Message)> {
    let tasks = items.iter().filter(|item| item.is_task() && group(item.group()).is_some()).filter_map(|item| Some((crate::peers::address(&item.name, &item.place), item.question.as_ref()?)));
    tasks.chain(leads.iter().map(|message| (crate::projects::on_phone(&message.from), message))).collect()
}

// The plan's text for each question asked with one, read once for its links and its attachment.
fn plan_texts(items: &[status::Item], leads: &[crate::messages::Message]) -> BTreeMap<String, String> {
    asked(items, leads).into_iter().filter_map(|(address, message)| {
        let asked = message.question.as_ref().filter(|asked| asked.plan.is_some())?;
        Some((address, crate::questions::plan_text(asked)?))
    }).collect()
}

// A project's lead is no task, so its open question reaches the phone as an item of its own under Needs you, answered by the lead's address as a task's question is by the task's.
fn lead_item(message: &crate::messages::Message) -> Option<Item> {
    let project = crate::projects::of_lead(&message.from)?;
    let asked = message.question.as_ref()?;
    let next = if asked.plan.is_some() { "read and approve the plan" } else { "answer the question" };
    Some(Item {
        address: crate::projects::on_phone(&message.from),
        group: Group::NeedsYou,
        urgency: 1,
        summary: format!("{project}'s lead asks you"),
        next_for_you: Some(next.to_string()),
        agent: None,
        report: None,
        question: Some(question_of(message, None, None)?),
        prompt: None,
        git: None,
        head: None,
        verdict: None,
        push_permission: None,
        push_waits: None,
        follows_main: false,
        ci: None,
        recover: None,
        routine: None,
        card: None,
        subtasks: None,
        order: None,
        pushable: None,
        require_accept: None,
        obstacle: None,
        stages: None,
        kebbie_questions: None,
        title: Some(format!("{project} · lead")),
        profile: None,
        recipe: None,
        assessment: None,
        second_opinion: None,
        review: None,
        links: Vec::new(),
    })
}

// Every address the Mac board's task links name, from the task, its card and its note; the dev server only when it is not on this machine.
pub fn task_links(item: &status::Item, address: &str, seen: &Seen) -> Vec<Link> {
    let card = seen.cards.get(address).map(|text| crate::report::Card { sha: String::new(), text: text.clone(), file: std::path::PathBuf::new(), data: None });
    unique(crate::board::task_urls(item, card.as_ref(), seen.notes.get(address).map(String::as_str)).into_iter().filter_map(|(label, url)| link(&label, &url)))
}

// The plan reaches the phone as a blob the relay attaches, so its path or vault key stays on the machine.
fn question(item: &status::Item) -> Option<Question> {
    let message = item.question.as_ref()?;
    let next = item.report.as_ref().and_then(|report| report.next_for_you()).or_else(|| message.next_for_you());
    question_of(message, next, item.mock.as_ref())
}

// A key's Fill in takes no note: the phone sends the key in a Secret command of its own, never as an answer's comment.
fn phone_option(asked: &crate::messages::Question, index: usize, label: &str, meaning: &str) -> QuestionOption {
    let comment = asked.comment.contains(&index) && !(asked.secret.is_some() && index == crate::secrets::FILL_IN);
    QuestionOption { label: label.to_string(), meaning: meaning.to_string(), comment }
}

fn question_of(message: &crate::messages::Message, next: Option<&str>, mock: Option<&crate::mock::Read>) -> Option<Question> {
    let asked = message.question.as_ref()?;
    let (title, body) = match (asked.mock.as_deref(), title_and_body(&message.text, next)) {
        (Some(url), _) => (Some(crate::mock::title(mock)), Some(message.text.replace(url, "").trim().to_string()).filter(|body| !body.is_empty())),
        (None, (_, Some(body))) if body.chars().count() > MAX_QUESTION_BODY_CHARS => (None, None),
        (None, split) => split,
    };
    let meanings = asked.options.iter().map(|(_, meaning)| meaning.as_str());
    let links = question_links(&std::iter::once(message.text.as_str()).chain(meanings).collect::<Vec<_>>().join("\n"), Vec::new());
    Some(Question {
        title,
        body,
        links,
        plan_note: None,
        id: message.id.clone(),
        text: message.text.clone(),
        options: asked.options.iter().enumerate().map(|(index, (label, meaning))| phone_option(asked, index, label, meaning)).collect(),
        recommend: u8::try_from(asked.recommend).ok().filter(|recommend| *recommend > 0),
        secret: asked.secret.as_ref().map(|secret| secret.name.clone()),
        kept_for_user: asked.waits,
        plan: None,
        plan_at: None,
        at: message.at,
    })
}

// A screen shows the task's paths and the user's home; the phone gets them relative, with kebbie's own path as its name.
fn local_paths_out(text: &str, item: &status::Item, seen: &Seen) -> String {
    let mut text = text.to_string();
    if let Ok(exe) = std::env::current_exe() {
        text = text.replace(&exe.to_string_lossy().to_string(), "kebbie");
    }
    for root in [item.path.as_ref(), item.repo.as_ref()].into_iter().flatten() {
        let root = root.to_string_lossy().to_string();
        text = text.replace(&format!("{root}/"), "").replace(&root, ".");
    }
    if let Some(home) = seen.home.as_deref().filter(|home| home.len() > 1) {
        text = text.replace(&format!("{}/", home.trim_end_matches('/')), "~/");
    }
    text
}

// The prompt carries the id kebbie choose takes, worked out from the screen as read, before any path leaves it.
fn prompt(item: &status::Item, address: &str, seen: &Seen) -> Option<Prompt> {
    let running = item.agent.as_ref().filter(|agent| agent.status == "blocked")?;
    let menu = seen.menus.get(address)?;
    let options = menu.options.iter().enumerate().map(|(index, label)| PromptOption {
        label: local_paths_out(label, item, seen),
        takes_text: crate::menu::takes_text(label),
        key: Some(crate::menu::key_of(label, running.kind).map_or_else(|| (index + 1).to_string(), str::to_string)),
    }).collect();
    Some(Prompt { id: crate::menu::fingerprint(address, menu), question: local_paths_out(&menu.question, item, seen), options })
}

fn git(item: &status::Item) -> Option<Git> {
    let git = item.git.as_ref()?;
    Some(Git { upstream: git.upstream.trim_start_matches("origin/").to_string(), ahead: count(git.ahead), behind: count(git.behind), uncommitted: count(git.uncommitted), rules: rules(item) })
}

// The rules check as the phone shows it: a pass of the reviewer's is ok, kebbie approve by the user or the lead is an override of a check that broke or never finished.
fn rules(item: &status::Item) -> Option<Rules> {
    use status::RulesShown;
    let broke = |found: usize, names: Vec<String>| (RulesState::Breaks, Some(count(found.max(1))), names.into_iter().take(found.clamp(1, MAX_RULE_NAMES)).collect());
    let (state, breaks, names, by) = match item.rules_shown()? {
        RulesShown::Ok => (RulesState::Ok, None, Vec::new(), None),
        RulesShown::Checking { .. } => (RulesState::Checking, None, Vec::new(), None),
        RulesShown::Breaks { count: found, names } => {
            let (state, breaks, names) = broke(found, names);
            (state, breaks, names, None)
        }
        RulesShown::Overridden { by, breaks: found } => {
            let by = Some(if by == crate::tasks::ApprovedBy::Lead { OverrideBy::Lead } else { OverrideBy::User });
            match found {
                Some((found, names)) => {
                    let (state, breaks, names) = broke(found, names);
                    (state, breaks, names, by)
                }
                None => (RulesState::Checking, None, Vec::new(), by),
            }
        }
    };
    Some(Rules { state, breaks, names, overridden: by.map(|by| RulesOverride { by }) })
}

fn verdict(item: &status::Item) -> Option<Verdict> {
    let shown = item.verdict.as_ref()?;
    let verdict = shown.verdict.as_ref();
    Some(Verdict {
        verdict: verdict.map(|verdict| if verdict.ok { VerdictOutcome::Ok } else { VerdictOutcome::Changes }),
        findings: verdict.map(|verdict| count(verdict.findings)),
        sha: verdict.map(|verdict| verdict.sha.clone()),
        stale: shown.stale,
        running: shown.running,
        held: Some(shown.held),
    })
}

fn ci(item: &status::Item) -> Option<Ci> {
    Some(match &item.ci.as_ref()?.state {
        crate::ci::State::Running => Ci { state: CiState::Running, failure: None },
        crate::ci::State::Failed { what, .. } => Ci { state: CiState::Failed, failure: Some(what.clone()) },
        crate::ci::State::Cancelled { what, .. } => Ci { state: CiState::Failed, failure: Some(format!("cancelled: {what}")) },
        crate::ci::State::Unknown { error, refused: true, .. } => Ci { state: CiState::Failed, failure: Some(format!("unknown: GitHub refused to re-run it: {error}")) },
        crate::ci::State::Unknown { error, .. } => Ci { state: CiState::Failed, failure: Some(format!("unknown: gh could not read it: {error}")) },
    })
}

fn subtask_state(state: &crate::tasks::SubtaskState) -> SubtaskState {
    match state {
        crate::tasks::SubtaskState::Planned => SubtaskState::Planned,
        crate::tasks::SubtaskState::InProgress => SubtaskState::InProgress,
        crate::tasks::SubtaskState::Ready => SubtaskState::Ready,
        crate::tasks::SubtaskState::Accepted => SubtaskState::Accepted,
        crate::tasks::SubtaskState::Pushed => SubtaskState::Pushed,
    }
}

fn line_within(text: &str, limit: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(limit).collect()
}

// A subtask as the phone shows it: an open one with its commits, a pushed one with the commits it had on the branch, and one pushed before kebbie noted its commits not at all.
fn subtask(shown: &crate::tasks::Subtask, rules: Option<&Rules>) -> Option<Subtask> {
    let commits: Vec<String> = if shown.state == crate::tasks::SubtaskState::Pushed { shown.pushed.clone() } else { shown.commits.iter().map(|commit| commit.sha.clone()).collect() };
    if shown.state == crate::tasks::SubtaskState::Pushed && commits.is_empty() {
        return None;
    }
    let added = shown.added.as_ref().map(|added| Added { at: added.at, reason: line_within(&added.reason, MAX_ADDED_REASON_CHARS) }).filter(|added| !added.reason.is_empty());
    let rules = (!shown.commits.is_empty()).then(|| rules.cloned()).flatten();
    Some(Subtask { id: shown.id.clone(), title: shown.title.clone(), state: subtask_state(&shown.state), commits, added, rules })
}

// The push order as the phone gets it: a group whose commits do not sit together, or that holds one commit, is left unmarked, as the protocol takes only whole groups; the pushable run was counted with every group, so it splits none.
fn wire_order(order: &[crate::tasks::Placed]) -> Vec<OrderRow> {
    let mut rows: Vec<OrderRow> = order.iter().map(crate::tasks::Placed::row).collect();
    let groups: Vec<String> = rows.iter().filter_map(|row| row.group.clone()).collect();
    for group in groups {
        let at: Vec<usize> = rows.iter().enumerate().filter(|(_, row)| row.group.as_deref() == Some(group.as_str())).map(|(at, _)| at).collect();
        let whole = at.len() >= 2 && at.windows(2).all(|pair| pair[1] == pair[0] + 1) && kebbie_hub_protocol::is_subtask_id(&group);
        if !whole {
            for at in at {
                rows[at].group = None;
            }
        }
    }
    rows
}

type Plan = (Option<Vec<Subtask>>, Option<Vec<OrderRow>>, Option<Pushable>, Option<bool>, Option<Vec<Stage>>);

// Stages go out only while the push order keeps to them, every group within one stage, so the board still checks; the run kebbie counted stops at them either way.
fn wire_stages(subtasks: &crate::tasks::Subtasks, order: &mut [OrderRow]) -> Option<Vec<Stage>> {
    let spans = |group: &str| {
        let mut stages = order.iter().filter(|row| row.group.as_deref() == Some(group)).map(|row| row.stage.as_deref());
        let first = stages.next();
        stages.any(|stage| Some(stage) != first)
    };
    let whole = !subtasks.stages.is_empty() && subtasks.out_of_stage.is_none() && !order.iter().filter_map(|row| row.group.as_deref()).any(spans);
    if !whole {
        for row in order.iter_mut() {
            row.stage = None;
        }
        return None;
    }
    Some(subtasks.stages.clone())
}

fn plan(item: &status::Item, seen: &Seen) -> Plan {
    let subtasks = &item.subtasks;
    if !subtasks.listed() {
        return (None, None, None, None, None);
    }
    let rules = rules(item);
    let listed: Vec<Subtask> = subtasks.pushed.iter().chain(&subtasks.items).filter_map(|shown| subtask(shown, rules.as_ref())).collect();
    let mut order = wire_order(&subtasks.order);
    let stages = wire_stages(subtasks, &mut order);
    let pushable = subtasks.pushable.as_ref().map(|run| Pushable { count: count(run.count), through: run.through.clone(), subtasks: run.subtasks.clone() });
    (Some(listed), Some(order), pushable, Some(seen.accepting.contains(&item.place)), stages)
}

// kebbie's own questions on the task, at most the protocol's four, a stage named only while it waits on the user.
fn kebbie_questions(address: &str, stages: Option<&[Stage]>, check: Option<&crate::verify_after::Held>, seen: &Seen) -> Option<Vec<KebbieQuestion>> {
    let wired: Vec<KebbieQuestion> = seen.kebbie.get(address)?.iter().filter_map(|asked| {
        let wired = crate::kebbie_questions::wire(asked, stages.unwrap_or_default())?;
        Some(KebbieQuestion { check: check.filter(|_| asked.kind == crate::kebbie_questions::Kind::Solved).and_then(check_shown), ..wired })
    }).collect();
    (!wired.is_empty()).then(|| wired[wired.len().saturating_sub(kebbie_hub_protocol::MAX_KEBBIE_QUESTIONS)..].to_vec())
}

// The check after the push as the phone's card shows it, each line cut to what the protocol takes.
fn check_shown(held: &crate::verify_after::Held) -> Option<CheckShown> {
    let line = |text: &str| Some(text.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|line| !line.is_empty()).map(|line| crate::board::widgets::cut(&line, MAX_CHECK_LINE_CHARS));
    let ran = held.ran.iter().rev().take(MAX_CHECK_RAN).rev().filter_map(|ran| Some(Ran { command: crate::board::widgets::cut(&line(&ran.command)?, MAX_RAN_COMMAND_CHARS), exit: ran.exit })).collect();
    Some(CheckShown { what: line(&held.what)?, why: held.why.as_deref().and_then(line), ran, landed: held.landed.as_deref().and_then(|landed| landed.lines().last()).and_then(line) })
}

// A task's latest obstacle as the phone shows it, with the decision on it; one decided in the lead's or the user's own words, which name no kind, stays off.
pub fn obstacle(found: &crate::obstacle::Obstacle) -> Option<Obstacle> {
    use crate::obstacle::{By, Kind, State};
    let text = |text: &str| -> String { text.chars().filter(|char| !char.is_control() || *char == '\n').take(MAX_OBSTACLE_CHARS).collect::<String>().trim().to_string() };
    let decision = match &found.decision {
        Some(decided) => {
            let kind = match decided.kind {
                Kind::Workaround => DecisionKind::Workaround,
                Kind::Subtask => DecisionKind::Subtask,
                Kind::Task => DecisionKind::Task,
                Kind::Ask => DecisionKind::Ask,
                Kind::Said => return None,
            };
            let by = match decided.by {
                By::Investigator => DecidedBy::Investigator,
                By::Lead => DecidedBy::Lead,
                By::You => DecidedBy::You,
            };
            Some(ObstacleDecision { kind, by, text: text(&decided.line()) })
        }
        None => None,
    };
    let state = match (&decision, found.state) {
        (Some(decided), _) if decided.kind == DecisionKind::Ask => ObstacleState::Asked,
        (Some(_), _) => ObstacleState::Decided,
        (None, State::Raised | State::Investigating) => ObstacleState::Investigating,
        (None, State::Asked) => ObstacleState::Asked,
        (None, State::WithLead) => ObstacleState::WithLead,
        (None, State::Decided) => return None,
    };
    let shown = Obstacle { id: found.id.clone(), state, text: text(&found.text), at: found.at, decision };
    (kebbie_hub_protocol::is_subtask_id(&shown.id) && !shown.text.is_empty() && shown.decision.as_ref().is_none_or(|decided| !decided.text.is_empty())).then_some(shown)
}

// The assessor's word as the phone offers Send to review on it: a review it recommends says why; one being assessed has no reason or time yet.
pub fn assessment(word: &crate::assessment::Word, at: Option<u64>) -> Option<Assessment> {
    use crate::assessment::Word;
    let reason = |reason: &str| Some(reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_ASSESSMENT_REASON_CHARS).collect::<String>()).filter(|reason| !reason.is_empty());
    let (word, reason) = match word {
        Word::Assessing => return Some(Assessment::Judged(Judgement { word: AssessmentWord::Assessing, reason: None, at: None })),
        Word::NotAssessed => return None,
        Word::NoReview { reason: why } => (AssessmentWord::NotNeeded, reason(why)),
        Word::Suggested { reason: why } | Word::Review { reason: why } => (AssessmentWord::Recommended, Some(reason(why).unwrap_or_else(|| "the assessor gave no reason".to_string()))),
    };
    Some(Assessment::Judged(Judgement { word, reason, at }))
}

// Only what the protocol allow-lists: no path, pane, Space, dev server address or host leaves the machine.
pub fn item(item: &status::Item, seen: &Seen) -> Option<Item> {
    if !item.is_task() {
        return None;
    }
    let group = group(item.group())?;
    let address = crate::peers::address(&item.name, &item.place);
    let (subtasks, order, pushable, require_accept, stages) = plan(item, seen);
    let kebbie_questions = kebbie_questions(&address, stages.as_deref(), item.check.as_ref(), seen);
    Some(Item {
        group,
        urgency: item.urgency(),
        summary: item.summary_on(Surface::User),
        next_for_you: item.next_for_you().map(str::to_string),
        agent: agent(item, seen),
        report: report(item),
        question: question(item),
        prompt: prompt(item, &address, seen),
        git: git(item),
        head: item.git.as_ref().and_then(|git| git.head.clone()),
        verdict: verdict(item),
        push_permission: item.permit.map(|permit| match permit { crate::permit::Permit::Task => PushPermission::Task, crate::permit::Permit::Repo => PushPermission::Repo }),
        push_waits: item.push_note(),
        follows_main: item.follows,
        ci: ci(item),
        recover: item.recover_note().map(|note| Recover { note }),
        routine: item.routine.clone(),
        card: None,
        subtasks,
        order,
        pushable,
        require_accept,
        obstacle: seen.obstacles.get(&address).cloned(),
        stages,
        kebbie_questions,
        title: item.title.clone(),
        profile: item.profile.clone(),
        recipe: item.recipe.as_ref().map(|recipe| crate::recipe::shown_name(&recipe.name).to_string()),
        assessment: item.assessment.as_ref().and_then(|word| assessment(word, seen.assessed.get(&address).copied())),
        second_opinion: item.second.as_ref().map(|second| SecondOpinion { by: second.by.clone(), points: second.points.map(count), running: second.running }),
        review: super::review::offer(item),
        links: task_links(item, &address, seen),
        address,
    })
}

fn line(row: &next::Row) -> String {
    let said = match row.part {
        Part::Push => return row.what.clone(),
        Part::Stopped => row.short.clone(),
        Part::Read | Part::Device | Part::Ask => row.what.clone(),
    };
    [Some(said), next::waits_wide(&row.waits)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

// The rows N and kebbie next show, in their order, worked out by the same function; a project lead's question goes under the lead's address, as its item does.
pub fn next_rows(items: &[status::Item], leads: &[crate::messages::Message]) -> (Vec<NextRow>, Counts) {
    let next = next::of(items).with_rowless(&leads.iter().collect::<Vec<_>>());
    let rows = next.rows.iter().filter_map(|row| Some((row, match row.part { Part::Stopped => NextPart::Stopped, Part::Push => NextPart::Push, Part::Read => NextPart::Read, Part::Device | Part::Ask => return None }))).enumerate().map(|(at, (row, part))| NextRow {
        part,
        address: leads.iter().find(|question| question.id == row.address).map_or_else(|| row.address.clone(), |question| crate::projects::on_phone(&question.from)),
        rank: count(at + 1),
        line: line(row),
        since: row.since,
        waits_behind: count(row.waits.len()),
    }).collect();
    (rows, Counts { working: count(next.working), queued: count(next.queued), parked: count(next.parked) })
}

// Queued and parked tasks leave the groups; the phone lists them apart, a parked one with whether a question waits on it.
fn later(item: &status::Item) -> Option<Later> {
    if !item.is_task() {
        return None;
    }
    let state = match item.group() {
        status::Group::Queued => LaterState::Queued,
        status::Group::Parked => LaterState::Parked,
        _ => return None,
    };
    let line = match state {
        LaterState::Queued => item.queued_note().unwrap_or_default(),
        LaterState::Parked => item.summary_on(Surface::User),
    };
    let asks = item.question.is_some() || item.agent.as_ref().is_some_and(|agent| agent.status == "blocked");
    Some(Later { address: crate::peers::address(&item.name, &item.place), title: item.title.clone(), state, line, until: item.parked.and_then(|parked| parked.until), question: asks })
}

pub fn routines(state: &Path, now: u64) -> Vec<RoutineSummary> {
    crate::routines::load().0.into_iter().map(|routine| {
        let kept = crate::routines::load_state(state, &routine.id);
        let next_run = Some(crate::routines::next_run(routine.schedule, &kept, now, &crate::recover::local_offset)).filter(|at| routine.enabled && *at > now);
        RoutineSummary { id: routine.id, title: routine.title, repo: routine.repo, mode: routine.mode.key().to_string(), next_run, last_outcome: kept.last_outcome.map(|outcome| outcome.key().to_string()) }
    }).collect()
}

// The board's revision is the relay's to set when it seals the board.
pub fn build(items: &[status::Item], checkouts: &[status::Checkout], routines: Vec<RoutineSummary>, away_since: Option<u64>, seen: &Seen) -> Board {
    let (next, counts) = next_rows(items, &seen.leads);
    Board {
        rev: 0,
        kebbie: env!("CARGO_PKG_VERSION").to_string(),
        away_since,
        checkouts: checkouts.iter().map(|checkout| Checkout { repo: checkout.name.clone(), free_worktrees: count(checkout.free_slots), busy_worktrees: count(checkout.busy_slots) }).collect(),
        routines,
        items: items.iter().filter_map(|shown| item(shown, seen)).chain(seen.leads.iter().filter_map(lead_item)).collect(),
        sessions_outside_tasks: count(items.iter().filter(|item| !item.is_task()).count()),
        next: Some(next),
        counts: Some(counts),
        later: Some(items.iter().filter_map(later).collect()),
        accepts: Some(super::commands::accepted(crate::config::hub_commands(), crate::config::hub_approve_from())),
        devices: None,
        backlog: None,
        lead: None,
        idea_machine: crate::config::is_idea_machine(),
    }
}

// A screen that cannot be read leaves that task's prompt off the board this time.
fn seen(items: &[status::Item]) -> Seen {
    let menus = items.iter().filter(|item| item.is_task()).filter_map(|item| {
        let agent = item.agent.as_ref().filter(|agent| agent.status == "blocked")?;
        let screen = crate::herdr::read_agent(&agent.pane).ok()?;
        Some((crate::peers::address(&item.name, &item.place), crate::menu::parse_for(&screen, agent.kind)?))
    }).collect();
    let models = crate::profiles::load_all_in(&crate::profiles::dir()).0.into_iter().filter_map(|profile| Some((profile.name, profile.model?))).collect();
    let accepting = items.iter().filter_map(|item| Some((item.place.clone(), item.repo.as_ref()?))).filter(|(_, repo)| crate::tasks::accept_required(repo)).map(|(place, _)| place).collect();
    let state = crate::lead::state_dir().ok();
    let obstacles = items.iter().filter(|item| item.is_task()).filter_map(|item| {
        let address = crate::peers::address(&item.name, &item.place);
        let latest = crate::obstacle::load(state.as_deref()?, &address).into_iter().rev().find(|found| found.source != crate::obstacle::Source::Found)?;
        Some((address, obstacle(&latest)?))
    }).collect();
    let mut kebbie: BTreeMap<String, Vec<crate::kebbie_questions::Asked>> = BTreeMap::new();
    for asked in state.as_deref().map(crate::kebbie_questions::load).unwrap_or_default() {
        kebbie.entry(asked.address.clone()).or_default().push(asked);
    }
    let assessed = items.iter().filter(|item| item.assessment.is_some()).filter_map(|item| {
        let address = crate::peers::address(&item.name, &item.place);
        Some((address.clone(), crate::assessment::at_in(state.as_deref()?, &address)?))
    }).collect();
    let tasks: Vec<String> = items.iter().filter(|item| item.is_task()).map(|item| crate::peers::address(&item.name, &item.place)).collect();
    let cards = state.as_deref().map(|state| tasks.iter().filter_map(|address| Some((address.clone(), crate::report::card_in(state, address)?.text))).collect()).unwrap_or_default();
    let notes = state.as_deref().map(|state| tasks.iter().filter_map(|address| Some((address.clone(), crate::task_note::linked(state, address)?.trim_start_matches(crate::questions::VAULT_PLAN).to_string()))).collect()).unwrap_or_default();
    let leads = crate::questions::open_now(&crate::messages::load()).into_iter().filter(|question| crate::projects::of_lead(&question.from).is_some()).cloned().collect();
    Seen { menus, models, home: std::env::var("HOME").ok(), accepting, obstacles, kebbie, assessed, cards, notes, leads }
}

// HEAD still makes the change the card was written for, by the push dialog's rule; the answer is kept per (card, HEAD) so the board loop runs git only when either moves.
fn card_current(item: &status::Item, sha: &str) -> bool {
    static KNOWN: Mutex<BTreeMap<(String, String), bool>> = Mutex::new(BTreeMap::new());
    let Some((git, head)) = item.git.as_ref().and_then(|git| Some((git, git.head.as_deref()?))) else { return false };
    if head == sha {
        return true;
    }
    let Some(path) = item.path.as_ref() else { return false };
    let key = (sha.to_string(), head.to_string());
    if let Some(known) = KNOWN.lock().ok().and_then(|known| known.get(&key).copied()) {
        return known;
    }
    let current = crate::tasks::same_code(path, &git.upstream, sha, head);
    if let Ok(mut known) = KNOWN.lock() {
        if known.len() >= 256 {
            known.clear();
        }
        known.insert(key, current);
    }
    current
}

// A vault plan goes as the note's body as it stands on this board, with the note's time, so the phone reads it as the backlog card reads a note; a file plan goes as the markdown it was asked with.
fn plan_attachment(address: &str, asked: &crate::messages::Question, text: Option<&String>, state: &Path) -> Option<Attachment> {
    let text = text.filter(|text| !text.trim().is_empty() && text.len() <= PLAN_LIMIT)?.clone();
    let at = asked.plan_at.and_then(|millis| u64::try_from(millis / 1000).ok());
    let note = asked.plan.as_deref().and_then(|plan| plan.strip_prefix(crate::questions::VAULT_PLAN));
    let vault = note.and_then(|key| {
        let item = kebbie_hub_protocol::ItemKey::vault(key).ok()?;
        let changed = crate::vault::Index::open().ok().and_then(|index| index.changed_at(key)).map(|seconds| seconds as u64);
        Some(note_plan(address, &text, item, changed.or(at)?, state))
    });
    vault.flatten().or(Some(Attachment::Plan { address: address.to_string(), text, at }))
}

pub fn note_plan(address: &str, text: &str, item: kebbie_hub_protocol::ItemKey, updated: u64, state: &Path) -> Option<Attachment> {
    let template = crate::item_template::for_vault();
    let key = item.as_str().trim_start_matches(crate::questions::VAULT_PLAN);
    let questions = super::backlog::open_questions(text, key, state, &template);
    let body = serde_json::to_string(&super::backlog::body_of_item(text, &template, questions)).ok().filter(|body| body.len() <= PLAN_LIMIT)?;
    Some(Attachment::PlanNote { address: address.to_string(), text: body, item, updated })
}

#[cfg(test)]
pub fn attachments(items: &[status::Item], state: &Path) -> Vec<Attachment> {
    attachments_with(items, &[], &plan_texts(items, &[]), state)
}

// A card kept as data goes up as the structured card with the choices made on its noticed lines; a card written before that, or a routine's findings, as the text it is.
fn attachments_with(items: &[status::Item], leads: &[crate::messages::Message], plans: &BTreeMap<String, String>, state: &Path) -> Vec<Attachment> {
    let found = crate::found::load(state);
    let planned = asked(items, leads).into_iter().filter_map(|(address, message)| {
        let asked = message.question.as_ref().filter(|asked| asked.plan.is_some())?;
        plan_attachment(&address, asked, plans.get(&address), state)
    });
    let cards = items.iter().filter(|item| item.is_task() && group(item.group()).is_some()).filter_map(|item| {
        let address = crate::peers::address(&item.name, &item.place);
        crate::report::card_in(state, &address).filter(|card| !card.text.is_empty() && card.text.len() <= PLAN_LIMIT).map(|card| {
            let current = card_current(item, &card.sha);
            let wired = card.data.as_ref().and_then(|data| crate::card::wire(data, &found)).and_then(|wired| serde_json::to_string(&wired).ok());
            let data = wired.is_some();
            let text = wired.unwrap_or(card.text);
            Attachment::Card { address: address.clone(), text, sha: card.sha, current, data }
        })
    });
    planned.chain(cards).collect()
}

pub fn gather(state: &Path, now: u64) -> crate::sh::Result<(Board, Vec<Attachment>)> {
    let (items, checkouts) = status::gather_with_checkouts()?;
    Ok(gathered(&items, &checkouts, state, now))
}

pub(crate) fn gathered(items: &[status::Item], checkouts: &[status::Checkout], state: &Path, now: u64) -> (Board, Vec<Attachment>) {
    let seen = seen(items);
    let mut board = build(items, checkouts, routines(state, now), crate::permit::away_since_in(state), &seen);
    let plans = plan_texts(items, &seen.leads);
    add_plan_links(&mut board, &plans);
    let (backlog, bodies) = super::backlog::gather(state);
    board.backlog = Some(backlog);
    (board, attachments_with(items, &seen.leads, &plans, state).into_iter().chain(bodies).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::messages::{Message, Question as Asked};
    use crate::phase::Phase;
    use crate::status::tests::{in_phase, task};

    pub(crate) fn asking(name: &str, place: &str) -> status::Item {
        let mut item = task(Some("idle"), Some("needs-you"), 1);
        item.name = name.to_string();
        item.place = place.to_string();
        item.question = Some(Message {
            id: "1761069540-4411-0-question".to_string(), at: 1_761_069_540, from: format!("{name}@{place}"), to: "you".to_string(), text: "Keep the old endpoint for a release?".to_string(), held: false, report: None, ended: false,
            question: Some(Asked { options: vec![("Keep it".to_string(), "deprecate now".to_string()), ("Remove it".to_string(), "drop it in this task".to_string())], recommend: 2, plan: Some("/Users/someone/plans/refunds.md".to_string()), plan_at: None, comment: Vec::new(), answered: false, waits: false, relayed: None, images: Vec::new(), mock: None, open_question: None, secret: None }),
            about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        });
        in_phase(&mut item, Phase::NeedsYou(crate::phase::Why::Question));
        item
    }

    #[test]
    fn a_deploy_github_refused_to_re_run_says_github_refused_on_the_phone() {
        let mut item = task(Some("idle"), None, 0);
        let watch = |refused| crate::ci::Watch { address: "billing@web".to_string(), repo: std::path::PathBuf::new(), slug: "acme/web".to_string(), sha: "abc".to_string(), started_at: 1, checked_at: None, close: true, runs: Vec::new(), state: crate::ci::State::Unknown { at: 2, error: "HTTP 403".to_string(), refused }, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default() };
        item.ci = Some(watch(true));
        assert_eq!(ci(&item).and_then(|ci| ci.failure).as_deref(), Some("unknown: GitHub refused to re-run it: HTTP 403"));
        item.ci = Some(watch(false));
        assert_eq!(ci(&item).and_then(|ci| ci.failure).as_deref(), Some("unknown: gh could not read it: HTTP 403"));
    }

    #[test]
    fn a_question_reaches_the_phone_as_its_title_its_body_and_its_links() {
        let split = |text: &str, next: Option<&str>| title_and_body(text, next);
        assert_eq!(split("Keep the old endpoint?\nClients on the old app still call it.\n\nMore.", None), (Some("Keep the old endpoint?".to_string()), Some("Clients on the old app still call it.\n\nMore.".to_string())), "the first line when more lines follow");
        let one = "Is this the app to build? The mockup of the native iOS app. https://claude.ai/artifact/PtjPD12V3DKH1RV5e1dfn3";
        assert_eq!(split(one, Some("answer: Is this the app to build?")), (Some("Is this the app to build?".to_string()), Some("The mockup of the native iOS app. https://claude.ai/artifact/PtjPD12V3DKH1RV5e1dfn3".to_string())), "else the report's next where the question starts with it");
        assert_eq!(split("Keep the old endpoint?", None), (Some("Keep the old endpoint?".to_string()), None));
        assert_eq!(split(&"x ".repeat(200), Some("answer: something else")), (None, None), "a long line with no title stays the question's text alone");
        let mut item = asking("refunds", "shop");
        item.question.as_mut().unwrap().text = one.to_string();
        item.report = Some(Message { report: Some(crate::messages::Report { state: "needs-you".to_string(), next: "answer: Is this the app to build?".to_string(), head: None, after: Vec::new() }), ..item.question.clone().unwrap() });
        let board = build(&[item], &[], Vec::new(), None, &Seen::default());
        let question = board.items[0].question.as_ref().unwrap();
        assert_eq!(question.title.as_deref(), Some("Is this the app to build?"));
        assert_eq!(question.text, one, "the whole text stays for a phone that reads no title");
        assert_eq!(question.links, [Link { kind: LinkKind::Mock, label: "Mockup".to_string(), url: "https://claude.ai/artifact/PtjPD12V3DKH1RV5e1dfn3".to_string() }]);
        assert_eq!(kebbie_hub_protocol::Payload::Board(board.clone()).validate(), Ok(()));
    }

    #[test]
    fn a_mock_to_review_reaches_the_phone_with_its_open_threads_its_link_and_done() {
        let url = "https://claude.ai/artifact/PtjPD12V3DKH1RV5e1dfn3";
        let mut item = asking("refunds", "shop");
        let message = item.question.as_mut().unwrap();
        message.text = format!("The refunds page, totals on top. {url}");
        let asked = message.question.as_mut().unwrap();
        (asked.options, asked.recommend, asked.plan, asked.mock) = (vec![(crate::mock::DONE.0.to_string(), crate::mock::DONE.1.to_string())], 1, None, Some(url.to_string()));
        let mut read = crate::mock::Read::default();
        read.threads.insert("t1".to_string(), crate::mock::Thread { comments: 1, resolved: false });
        item.mock = Some(read);
        let board = build(&[item.clone()], &[], Vec::new(), None, &Seen::default());
        let question = board.items[0].question.as_ref().unwrap();
        assert_eq!((question.title.as_deref(), question.body.as_deref()), (Some("Mock to review · 1 open thread"), Some("The refunds page, totals on top.")));
        assert_eq!(question.links.first().map(|link| (link.kind, link.url.as_str())), Some((LinkKind::Mock, url)));
        assert_eq!(question.options.iter().map(|option| option.label.as_str()).collect::<Vec<_>>(), ["Done"]);
        assert_eq!(kebbie_hub_protocol::Payload::Board(board.clone()).validate(), Ok(()));
        item.mock = None;
        let board = build(&[item], &[], Vec::new(), None, &Seen::default());
        assert_eq!(board.items[0].question.as_ref().unwrap().title.as_deref(), Some("Mock to review · its comments not read yet"));
    }

    #[test]
    fn a_mock_named_only_in_the_plan_or_an_answer_reaches_the_phone_as_the_questions_first_link() {
        let dir = crate::sh::test_dir("plan-links");
        let plan = dir.join("plan.md");
        std::fs::write(&plan, "## Plan\n\nThe PR: https://github.com/acme/shop/pull/42\n\n## Mockup\n\n[the refunds page](https://claude.ai/artifact/abc123)\n").unwrap();
        let mut item = asking("refunds", "shop");
        item.question.as_mut().unwrap().question.as_mut().unwrap().plan = Some(plan.to_string_lossy().to_string());
        let items = [item];
        let mut board = build(&items, &[], Vec::new(), None, &Seen::default());
        add_plan_links(&mut board, &plan_texts(&items, &[]));
        let shown: Vec<(LinkKind, &str)> = board.items[0].question.as_ref().unwrap().links.iter().map(|link| (link.kind, link.url.as_str())).collect();
        assert_eq!(shown, [(LinkKind::Mock, "https://claude.ai/artifact/abc123"), (LinkKind::Pr, "https://github.com/acme/shop/pull/42")]);
        assert_eq!(kebbie_hub_protocol::Payload::Board(board.clone()).validate(), Ok(()));
        let mut item = asking("refunds", "shop");
        item.question.as_mut().unwrap().question.as_mut().unwrap().options[0].1 = "the page as https://claude.ai/artifact/xyz shows it".to_string();
        let board = build(&[item], &[], Vec::new(), None, &Seen::default());
        assert_eq!(board.items[0].question.as_ref().unwrap().links.iter().map(|link| link.url.as_str()).collect::<Vec<_>>(), ["https://claude.ai/artifact/xyz"], "an answer's meaning names it");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mock_after_as_many_links_as_the_phone_takes_still_reaches_it() {
        let others: String = (0..MAX_LINKS).map(|index| format!("https://acme.dev/page/{index}\n")).collect();
        let links = question_links(&format!("{others}https://claude.ai/artifact/abc123"), Vec::new());
        assert_eq!((links.len(), links[0].url.as_str()), (MAX_LINKS, "https://claude.ai/artifact/abc123"));
    }

    #[test]
    fn a_task_names_the_links_the_mac_board_names_and_none_that_opens_only_on_this_machine() {
        let mut item = asking("refunds", "shop");
        item.server = true;
        item.url = Some("http://localhost:3003".to_string());
        item.report = Some(Message { text: "drew the mock: https://claude.ai/artifact/abc, draft PR https://github.com/acme/shop/pull/42".to_string(), ..item.question.clone().unwrap() });
        let seen = Seen { cards: BTreeMap::from([("refunds@shop".to_string(), "Built it. CI https://github.com/acme/shop/actions/runs/7".to_string())]), notes: BTreeMap::from([("refunds@shop".to_string(), "Projects/refunds.md".to_string())]), ..Seen::default() };
        let links = &build(&[item], &[], Vec::new(), None, &seen).items[0].links;
        let shown: Vec<(LinkKind, &str, &str)> = links.iter().map(|link| (link.kind, link.label.as_str(), link.url.as_str())).collect();
        assert_eq!(shown, [
            (LinkKind::Ci, "CI run", "https://github.com/acme/shop/actions/runs/7"),
            (LinkKind::Mock, "Mockup", "https://claude.ai/artifact/abc"),
            (LinkKind::Pr, "Pull request", "https://github.com/acme/shop/pull/42"),
            (LinkKind::Note, "Vault note", "obsidian://open?file=Projects%2Frefunds.md"),
        ], "the dev server on localhost opens nowhere on the phone, so it stays here");
    }

    #[test]
    fn the_page_a_task_named_to_test_reaches_the_phone_when_the_phone_can_open_it() {
        let mut item = asking("refunds", "shop");
        item.test_url = Some("https://wt2.shop.dev/orders/12/refund".to_string());
        let links = &build(&[item.clone()], &[], Vec::new(), None, &Seen::default()).items[0].links;
        assert_eq!(links.first().map(|link| (link.kind, link.label.as_str(), link.url.as_str())), Some((LinkKind::Dev, "Page to test", "https://wt2.shop.dev/orders/12/refund")));
        item.test_url = Some("http://localhost:3002/orders/12/refund".to_string());
        assert!(build(&[item], &[], Vec::new(), None, &Seen::default()).items[0].links.iter().all(|link| !link.url.contains("localhost")), "a page on this machine opens nowhere on the phone");
    }

    #[test]
    fn a_project_leads_plan_question_reaches_the_phone_as_its_own_item_with_the_plan_attached() {
        let dir = crate::sh::test_dir("lead-plan");
        let plan = dir.join("spec.md");
        std::fs::write(&plan, "## Spec\n\nCheckout in three steps.\n").unwrap();
        let mut asked = asking("cart", "api").question.unwrap();
        asked.from = crate::projects::lead_address("shop");
        asked.question.as_mut().unwrap().plan = Some(plan.to_string_lossy().to_string());
        let seen = Seen { leads: vec![asked.clone()], ..Seen::default() };
        let board = build(&[], &[], Vec::new(), None, &seen);
        let item = board.items.iter().find(|item| item.address == "shop.lead@shop").expect("the lead's question is an item on the phone");
        assert_eq!((item.group, item.title.as_deref(), item.next_for_you.as_deref()), (Group::NeedsYou, Some("shop · lead"), Some("read and approve the plan")));
        assert_eq!(item.question.as_ref().map(|question| question.id.as_str()), Some(asked.id.as_str()));
        assert_eq!(board.next.iter().flatten().map(|row| (row.part, row.address.as_str())).collect::<Vec<_>>(), [(NextPart::Stopped, "shop.lead@shop")], "Next lists it under the lead's address, so its row opens the item");
        assert_eq!(kebbie_hub_protocol::Payload::Board(board.clone()).validate(), Ok(()));
        let attached = attachments_with(&[], &seen.leads, &plan_texts(&[], &seen.leads), &dir);
        let notice = crate::hub::notices::About::Question { address: asked.from.clone(), text: "Approve the spec?".to_string(), recommended: None }.notice("mac", Vec::new());
        assert_eq!((notice.title.as_str(), kebbie_hub_protocol::Payload::Notice(notice.clone()).validate()), ("shop · lead", Ok(())), "its notice is one the hub takes, and opens the lead's item: {:?}", notice.open);
        assert!(attached.iter().any(|attachment| matches!(attachment, Attachment::Plan { address, text, .. } if address == "shop.lead@shop" && text.contains("Checkout in three steps"))), "the plan goes with it: {attached:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_phone_gathers_every_project_leads_open_question_and_answers_it_by_the_leads_address() {
        let project = format!("leadphone{}", std::process::id());
        let lead = crate::projects::lead_address(&project);
        let id = crate::messages::new_id("question");
        crate::messages::append(&serde_json::json!({ "id": id, "at": crate::messages::now(), "from": lead, "to": "you", "text": "Approve the spec?", "state": "asked", "question": { "options": [{ "label": "Approve", "meaning": "build it" }, { "label": "Change it", "meaning": "say what" }], "recommend": 1, "plan": "vault:Projects/spec.md" } })).unwrap();
        let gathered = seen(&[]);
        assert!(gathered.leads.iter().any(|question| question.id == id), "the lead's open question is gathered for the phone");
        let phone = crate::projects::on_phone(&lead);
        assert!(build(&[], &[], Vec::new(), None, &gathered).items.iter().any(|item| item.address == phone && item.question.as_ref().is_some_and(|question| question.id == id)));
        assert_eq!(crate::questions::shown_under(&id).as_deref(), Some(lead.as_str()), "the phone's answer names the address the item carries");
        let (outcome, said) = super::super::commands::answered(&crate::permit::Caller::hub("acc_01"), &kebbie_hub_protocol::Answer { address: phone.clone(), question: id.clone(), choice: Some(0), comment: String::new() });
        assert_eq!(outcome, kebbie_hub_protocol::Outcome::Done, "the phone answers it by the item's address: {said:?}");
        assert!(!seen(&[]).leads.iter().any(|question| question.id == id), "an answered question leaves the phone");
    }

    #[test]
    fn a_vault_plan_goes_to_the_phone_as_the_notes_body_with_its_time_and_a_new_body_as_a_new_blob() {
        let state = crate::sh::test_dir("plan-note-blob");
        let key = kebbie_hub_protocol::ItemKey::vault("Projects/refunds.md").unwrap();
        let note = |text: &str, updated: u64| note_plan("refunds@shop", text, key.clone(), updated, &state).unwrap();
        let body = "## Goal\n\nRefunds round like invoices.\n\n## Open questions\n\n- [ ] Half up or to even?\n";
        let first = note(body, 1_000);
        let mut board = build(&[asking("refunds", "shop")], &[], Vec::new(), None, &Seen::default());
        board.items[0].question.as_mut().unwrap().plan_at = Some(5);
        let dir = crate::sh::test_dir("plan-note-blobs");
        let put = std::cell::RefCell::new(Vec::new());
        let shown = super::super::blobs::attach(&dir, &board, std::slice::from_ref(&first), 2_000, |id, ciphertext| { put.borrow_mut().push((id.clone(), ciphertext.to_vec())); Ok(()) });
        let question = shown.items[0].question.as_ref().unwrap();
        let plan = question.plan.clone().unwrap();
        assert_eq!(plan.media_type, kebbie_hub_protocol::BACKLOG_BODY_MEDIA_TYPE);
        assert_eq!((question.plan_note.as_ref().map(|note| (note.key.as_str(), note.updated)), question.plan_at), (Some(("vault:Projects/refunds.md", 1_000)), None));
        let opened: kebbie_hub_protocol::BacklogBody = serde_json::from_slice(&kebbie_hub_protocol::open_blob(&plan, &put.borrow()[0].1).unwrap()).unwrap();
        assert_eq!(opened.questions.iter().map(|question| question.text.as_str()).collect::<Vec<_>>(), ["Half up or to even?"]);
        let changed = super::super::blobs::attach(&dir, &board, &[note(&body.replace("like invoices", "exactly like invoices"), 3_000)], 3_000, |_, _| Ok(()));
        let again = changed.items[0].question.as_ref().unwrap();
        assert_ne!(again.plan.as_ref().unwrap().id, plan.id, "the note changed, so the phone reads a new body");
        assert_eq!(again.plan_note.as_ref().unwrap().updated, 3_000);
        let _ = (std::fs::remove_dir_all(state), std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_task_reaches_the_board_with_its_question_and_nothing_local() {
        let mut item = asking("refunds", "shop");
        item.path = Some("/Users/someone/projects/wt3.shop".into());
        item.repo = Some("/Users/someone/projects/shop".into());
        item.workspace = Some("w_secret_space".to_string());
        item.url = Some("http://localhost:3003".to_string());
        item.agent.as_mut().unwrap().pane = "w1:p9".to_string();
        item.git.as_mut().unwrap().head = Some("9f3c2a1e5b7d4c6a8b0e2f4d6c8a0b2e4f6d8c0a".to_string());
        let board = build(&[item], &[], Vec::new(), None, &Seen::default());
        let shown = &board.items[0];
        assert_eq!(shown.address, "refunds@shop");
        assert_eq!(shown.group, Group::NeedsYou);
        let question = shown.question.as_ref().unwrap();
        assert_eq!((question.text.as_str(), question.options.len(), question.recommend), ("Keep the old endpoint for a release?", 2, Some(2)));
        assert_eq!(question.options[1].label, "Remove it");
        assert!(!question.options[0].comment && !question.options[1].comment, "neither option takes a comment");
        assert!(question.plan.is_none(), "a plan path stays on the machine");
        assert_eq!(shown.git.as_ref().unwrap().upstream, "main");
        let text = serde_json::to_string(&board).unwrap();
        for local in ["/Users/someone", "w_secret_space", "localhost:3003", "w1:p9"] {
            assert!(!text.contains(local), "{local} leaked: {text}");
        }
    }

    #[test]
    fn what_is_going_out_reaches_the_phone_under_working_with_its_place_and_never_under_ready_to_push() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        crate::status::tests::in_phase(&mut item, crate::phase::Phase::Ready { head: None });
        item.permit = Some(crate::permit::Permit::Repo);
        let shown = &build(&[item.clone()], &[], Vec::new(), None, &Seen::default()).items[0];
        assert_eq!((shown.group, shown.summary.as_str()), (Group::Working, "2 commits · kebbie pushes it under your permission"));
        item.permit = None;
        item.push_waits = Some(crate::tasks::PendingPush { by: crate::tasks::PushBy::Lead, work: crate::tasks::PushWork::Turn, at: 5, ahead: 1, after: None, red: None });
        crate::status::tests::in_phase(&mut item, crate::phase::Phase::Pushing { ahead: 1 });
        let shown = &build(&[item], &[], Vec::new(), None, &Seen::default()).items[0];
        assert_eq!((shown.group, shown.summary.as_str()), (Group::Working, "2 commits · pushing for the lead · 2nd in line"));
    }

    pub(crate) fn listed(id: &str, number: usize, title: &str, state: crate::tasks::SubtaskState, shas: &[&str], accepted: bool) -> crate::tasks::Subtask {
        let commits = shas.iter().map(|sha| crate::tasks::SubtaskCommit { sha: sha.repeat(40 / sha.len().max(1)), subject: format!("Subject of {sha}"), accepted }).collect();
        crate::tasks::Subtask { id: id.to_string(), number, title: title.to_string(), state, commits, pushed: Vec::new(), extra: false, added: None, contiguous: true, waits_for: None }
    }

    #[test]
    fn a_pushed_tasks_check_reaches_the_phone_under_to_check_with_why_what_ran_and_what_landed() {
        let mut item = task(Some("idle"), Some("ready"), 0);
        crate::status::tests::in_phase(&mut item, crate::phase::Phase::NeedsYou(crate::phase::Why::Verify));
        let ran = (0..7).map(|at| crate::verify_after::Ran { command: format!("curl -s\n https://app.example/{at}"), exit: Some(at) }).collect();
        item.check = Some(crate::verify_after::Held { what: "the refunds page shows totals on your phone".to_string(), why: Some("only your iPhone renders them".to_string()), landed: Some("abc1234 Add refunds\ndef5678 Show totals".to_string()), ran, ..Default::default() });
        let address = crate::peers::address(&item.name, &item.place);
        let asked = |id: &str, kind| crate::kebbie_questions::Asked { id: id.to_string(), address: address.clone(), kind, text: "billing is out. Check: the refunds page shows totals on your phone.".to_string(), stage: None, at: 9 };
        let seen = Seen { kebbie: BTreeMap::from([(address.clone(), vec![asked("kq-1", crate::kebbie_questions::Kind::Solved), asked("kq-2", crate::kebbie_questions::Kind::Close)])]), ..Seen::default() };
        let board = build(std::slice::from_ref(&item), &[], Vec::new(), None, &seen);
        board.check().unwrap();
        let sent = &board.items[0];
        assert_eq!((sent.group, sent.next_for_you.as_deref()), (Group::ToCheck, None), "no push asked of the user");
        let questions = sent.kebbie_questions.as_ref().unwrap();
        let check = questions[0].check.as_ref().expect("the check rides on its question");
        assert_eq!((check.what.as_str(), check.why.as_deref(), check.landed.as_deref()), ("the refunds page shows totals on your phone", Some("only your iPhone renders them"), Some("def5678 Show totals")));
        assert_eq!(check.ran.iter().map(|ran| (ran.command.as_str(), ran.exit)).collect::<Vec<_>>().first(), Some(&("curl -s https://app.example/2", Some(2))), "the last five, each on one line");
        assert_eq!(check.ran.len(), kebbie_hub_protocol::MAX_CHECK_RAN);
        assert!(questions[1].check.is_none(), "only the check after the push carries it");
    }

    #[test]
    fn a_task_in_stages_reaches_the_phone_with_its_stages_and_kebbies_question_and_out_of_stage_order_with_none() {
        use crate::tasks::SubtaskState as Listing;
        use kebbie_hub_protocol::{Requirement, RequirementKind, StageState};
        let mut item = task(Some("working"), Some("working"), 2);
        item.subtasks = crate::tasks::ordered(crate::tasks::Subtasks { items: vec![listed("fill", 1, "Backfill", Listing::Accepted, &["a"], true), listed("cut", 2, "Drop", Listing::Accepted, &["b"], true)], ..Default::default() });
        item.subtasks.order[0].stage = Some("fill".to_string());
        item.subtasks.order[1].stage = Some("cut".to_string());
        let stage = |id: &str, state, kind, through: Option<&str>| Stage { id: id.to_string(), title: id.to_string(), state, requirement: Requirement { kind, detail: (kind != RequirementKind::Deploy).then(|| "it holds".to_string()) }, through: through.map(|sha| sha.repeat(40)), pushed_at: through.map(|_| 5), met_at: None, note: None };
        item.subtasks.stages = vec![stage("fill", StageState::Waiting, RequirementKind::Verified, Some("f")), stage("cut", StageState::Locked, RequirementKind::Deploy, None)];
        item.subtasks.pushable = crate::tasks::rollout_run(&item.subtasks.order, &item.subtasks.stages);
        let address = crate::peers::address(&item.name, &item.place);
        let asked = crate::kebbie_questions::Asked { id: "kq-0a1b2c".to_string(), address: address.clone(), kind: crate::kebbie_questions::Kind::Verify, text: "fill is out. it holds".to_string(), stage: Some("fill".to_string()), at: 9 };
        let seen = Seen { kebbie: BTreeMap::from([(address, vec![asked])]), ..Seen::default() };
        let board = build(std::slice::from_ref(&item), &[], Vec::new(), None, &seen);
        board.check().unwrap();
        let sent = &board.items[0];
        assert_eq!(sent.stages.as_ref().map(|stages| stages.len()), Some(2));
        assert_eq!(sent.pushable.as_ref().map(|run| run.count), Some(1), "the waiting stage holds the drop's commit");
        let question = &sent.kebbie_questions.as_ref().unwrap()[0];
        assert_eq!((question.stage.as_deref(), question.options.len()), (Some("fill"), 3));
        item.subtasks.out_of_stage = Some("b".repeat(40));
        let out = build(std::slice::from_ref(&item), &[], Vec::new(), None, &seen);
        out.check().unwrap();
        assert!(out.items[0].stages.is_none() && out.items[0].order.as_ref().unwrap().iter().all(|row| row.stage.is_none()), "out of stage order, the stages stay off so the board still checks");
    }

    #[test]
    fn the_rules_check_reaches_the_phone_as_its_state_on_the_task_and_each_committed_subtask_and_never_as_approved() {
        use crate::tasks::SubtaskState as Listing;
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.subtasks = crate::tasks::ordered(crate::tasks::Subtasks { items: vec![listed("model", 1, "Model", Listing::Accepted, &["a"], true), listed("docs", 2, "Docs", Listing::Planned, &[], false)], ..Default::default() });
        let sent = |item: &status::Item| {
            let board = build(std::slice::from_ref(item), &[], Vec::new(), None, &Seen::default());
            board.check().unwrap();
            let shown = &board.items[0];
            let subtasks = shown.subtasks.as_ref().unwrap();
            assert_eq!(subtasks[0].rules, shown.git.as_ref().unwrap().rules, "a committed subtask carries the task's check");
            assert_eq!(subtasks[1].rules, None, "a subtask with no commit has nothing checked");
            assert!(!serde_json::to_string(&board).unwrap().contains("approved"));
            shown.git.as_ref().unwrap().rules.clone()
        };
        let rules = |state, breaks: Option<u32>, names: &[&str], by: Option<OverrideBy>| Some(Rules { state, breaks, names: names.iter().map(|name| name.to_string()).collect(), overridden: by.map(|by| RulesOverride { by }) });
        assert_eq!(sent(&item), rules(RulesState::Ok, None, &[], None), "the reviewer's pass");
        item.git.as_mut().unwrap().approved = false;
        item.rules = Some(crate::rules_check::Shown::Checking);
        assert_eq!(sent(&item), rules(RulesState::Checking, None, &[], None));
        item.rules = Some(crate::rules_check::Shown::Lead);
        assert_eq!(sent(&item), rules(RulesState::Checking, None, &[], None), "the lead checks it");
        item.rules = Some(crate::rules_check::Shown::Broken(1, vec!["Body says why".to_string(), "One change".to_string()]));
        assert_eq!(sent(&item), rules(RulesState::Breaks, Some(1), &["Body says why"], None), "never more names than breaks");
        item.git.as_mut().unwrap().approved = true;
        item.git.as_mut().unwrap().approved_by = Some(crate::tasks::ApprovedBy::Lead);
        assert_eq!(sent(&item), rules(RulesState::Breaks, Some(1), &["Body says why"], Some(OverrideBy::Lead)));
        item.rules = None;
        item.git.as_mut().unwrap().approved_by = Some(crate::tasks::ApprovedBy::User);
        assert_eq!(sent(&item), rules(RulesState::Checking, None, &[], Some(OverrideBy::User)), "past a check that gave no breaks");
        item.git.as_mut().unwrap().approved = false;
        assert_eq!(sent(&item), None, "a check not asked for sends nothing");
    }

    #[test]
    fn an_option_that_takes_the_users_comment_tells_the_phone_so() {
        let mut item = asking("refunds", "shop");
        item.question.as_mut().unwrap().question.as_mut().unwrap().comment = vec![1];
        let board = build(&[item], &[], Vec::new(), None, &Seen::default());
        let options = &board.items[0].question.as_ref().unwrap().options;
        assert_eq!(options.iter().map(|option| option.comment).collect::<Vec<_>>(), [false, true], "the phone asks for a comment exactly where kebbie refuses an answer without one");
    }

    #[test]
    fn each_commit_reaches_the_phone_with_its_own_acceptance_group_tests_and_move_and_a_split_group_goes_unmarked() {
        use crate::tasks::SubtaskState as Listing;
        use kebbie_hub_protocol::{CommitTests, Moved, TestsState};
        let mut item = task(Some("working"), Some("working"), 3);
        let mut model = listed("model", 1, "Model", Listing::Ready, &["a", "b", "c"], false);
        model.commits[0].accepted = true;
        item.subtasks = crate::tasks::ordered(crate::tasks::Subtasks { items: vec![model], ..Default::default() });
        item.subtasks.order[0].group = Some("g1".to_string());
        item.subtasks.order[1].group = Some("g1".to_string());
        item.subtasks.order[1].tests = Some(CommitTests { state: TestsState::Passed, at: Some(5) });
        item.subtasks.order[2].moved = Some(Moved { from: 1, reason: "it prepares the model".to_string() });
        item.subtasks.pushable = crate::tasks::run_of(&item.subtasks.order);
        let board = build(std::slice::from_ref(&item), &[], Vec::new(), None, &Seen::default());
        board.check().unwrap();
        let order = board.items[0].order.as_ref().unwrap();
        assert_eq!(order.iter().map(|row| (row.accepted, row.group.as_deref())).collect::<Vec<_>>(), [(true, Some("g1")), (false, Some("g1")), (false, None)]);
        assert_eq!((order[1].tests.as_ref().map(|tests| tests.state), order[2].moved.as_ref().map(|moved| moved.from)), (Some(TestsState::Passed), Some(1)));
        assert_eq!(board.items[0].pushable, None, "the accepted commit waits for the other half of its group");
        item.subtasks.order[2].group = Some("g1".to_string());
        item.subtasks.order[1].group = None;
        let split = build(std::slice::from_ref(&item), &[], Vec::new(), None, &Seen::default());
        split.check().unwrap();
        assert!(split.items[0].order.as_ref().unwrap().iter().all(|row| row.group.is_none()), "a group whose commits do not sit together goes out unmarked, so the board still checks");
    }

    #[test]
    fn a_task_with_subtasks_reaches_the_board_with_each_subtask_its_push_order_and_run_and_a_task_without_them_carries_none() {
        use crate::tasks::SubtaskState as Listing;
        let mut item = task(Some("working"), Some("working"), 2);
        item.name = "stripe".to_string();
        item.place = "billing".to_string();
        let pushed = crate::tasks::Subtask { pushed: vec!["1".repeat(40)], added: Some(crate::tasks::SubtaskAdded { at: 9, reason: "Amounts carry no\ncurrency".to_string(), by: "investigator".to_string() }), ..listed("currency", 1, "Name the currency", Listing::Pushed, &[], false) };
        item.subtasks = crate::tasks::ordered(crate::tasks::Subtasks { pushed: vec![pushed], items: vec![
            listed("gateway", 2, "Charge through a PaymentGateway", Listing::Accepted, &["2"], true),
            listed("stripe", 3, "Add Stripe as the gateway", Listing::Ready, &["3", "c"], false),
            listed("remove-old", 4, "Remove the old payment client", Listing::InProgress, &["4"], false),
            listed("docs", 5, "Docs", Listing::Planned, &[], false),
        ], ..Default::default() });
        let mut plain = task(Some("working"), Some("working"), 2);
        plain.name = "search".to_string();
        let mut old = plain.clone();
        old.name = "dates".to_string();
        old.subtasks = crate::tasks::Subtasks { pushed: vec![listed("1", 1, "Model", Listing::Pushed, &[], false)], ..Default::default() };
        let board = build(&[item, plain, old], &[], Vec::new(), None, &Seen::default());
        board.check().unwrap();
        let shown = &board.items[0];
        let subtasks = shown.subtasks.as_ref().unwrap();
        assert_eq!(subtasks.iter().map(|subtask| (subtask.id.as_str(), subtask.state, subtask.commits.len())).collect::<Vec<_>>(), [
            ("currency", SubtaskState::Pushed, 1),
            ("gateway", SubtaskState::Accepted, 1),
            ("stripe", SubtaskState::Ready, 2),
            ("remove-old", SubtaskState::InProgress, 1),
            ("docs", SubtaskState::Planned, 0),
        ]);
        assert_eq!(subtasks[0].added, Some(Added { at: 9, reason: "Amounts carry no currency".to_string() }), "why it was added, on one line");
        assert_eq!(shown.order.as_ref().unwrap().iter().map(|row| row.subtask.as_str()).collect::<Vec<_>>(), ["gateway", "stripe", "stripe", "remove-old"], "the push order, top first");
        assert_eq!(shown.pushable, Some(Pushable { count: 1, through: "2".repeat(40), subtasks: vec!["gateway".to_string()] }));
        assert_eq!(shown.require_accept, Some(false));
        assert!(serde_json::to_value(shown).unwrap().get("steps").is_none(), "subtasks, never steps");
        assert_eq!((board.items[1].subtasks.as_ref(), board.items[1].order.as_ref()), (None, None));
        assert!(!serde_json::to_string(&board.items[1]).unwrap().contains("subtasks"), "a task without subtasks carries none");
        assert_eq!(board.items[2].subtasks.as_ref().map(Vec::len), Some(0), "a subtask pushed before kebbie noted its commits is left off");
    }

    #[test]
    fn a_tasks_latest_obstacle_reaches_the_phone_with_its_decision_and_who_took_it() {
        use crate::obstacle::{By, Decision, Kind, Obstacle as Kept, Source, State};
        let kept = |state, decision: Option<Decision>| Kept { id: "o1".to_string(), at: 7, source: Source::Task, text: "the index stores titles only (src/index.py:88)".to_string(), on: String::new(), state, worktree: Default::default(), question: None, decision, replan: false, found: None };
        let decided = |kind| Some(Decision { kind, by: By::Investigator, at: 8, reason: "The index has no frontmatter.".to_string(), plan: String::new(), replaced_by: None, subtask: Some("Store frontmatter".to_string()), task: None, standing: None, fold: None });
        assert_eq!(obstacle(&kept(State::Investigating, None)).map(|shown| (shown.state, shown.decision)), Some((ObstacleState::Investigating, None)));
        let shown = obstacle(&kept(State::Decided, decided(Kind::Subtask))).unwrap();
        assert_eq!((shown.state, shown.at, shown.decision.as_ref().map(|decision| (decision.kind, decision.by, decision.text.as_str()))), (ObstacleState::Decided, 7, Some((DecisionKind::Subtask, DecidedBy::Investigator, "subtask first: Store frontmatter, because the index has no frontmatter (investigator)"))));
        assert_eq!(obstacle(&kept(State::Decided, decided(Kind::Ask))).unwrap().state, ObstacleState::Asked, "a decision to ask is asked of you");
        assert_eq!(obstacle(&kept(State::Decided, decided(Kind::Said))), None, "a decision in someone's own words names no kind the phone knows");
        let mut item = task(Some("idle"), None, 1);
        item.name = "lint".to_string();
        let seen = Seen { obstacles: BTreeMap::from([(crate::peers::address("lint", &item.place), shown)]), ..Seen::default() };
        let board = build(&[item], &[], Vec::new(), None, &seen);
        board.check().unwrap();
        assert_eq!(board.items[0].obstacle.as_ref().map(|shown| shown.id.as_str()), Some("o1"));
    }

    #[test]
    fn sessions_outside_tasks_are_counted_and_queued_tasks_wait_off_the_board() {
        let mut session = task(Some("working"), None, 0);
        session.git = None;
        let mut queued = task(None, None, 0);
        queued.git = None;
        queued.queued = Some(status::Queued { after: Vec::new(), blocked: None, waiting: "waits for 18:00".to_string(), names: Vec::new(), base: "main".to_string(), at: None, backlog: false, notes: Vec::new() });
        let mut blocked = queued.clone();
        blocked.name = "rounding".to_string();
        blocked.queued.as_mut().unwrap().blocked = Some("refunds was dropped".to_string());
        let mut working = task(Some("working"), Some("working"), 2);
        working.name = "search".to_string();
        let board = build(&[session, queued, blocked, working], &[status::Checkout { name: "web".to_string(), changed: 3, free_slots: 2, busy_slots: 4 }], Vec::new(), Some(7), &Seen::default());
        assert_eq!(board.sessions_outside_tasks, 1);
        assert_eq!(board.items.iter().map(|item| (item.address.as_str(), item.group)).collect::<Vec<_>>(), [("rounding@web", Group::NeedsYou), ("search@web", Group::Working)]);
        assert_eq!((board.checkouts[0].repo.as_str(), board.checkouts[0].free_worktrees, board.checkouts[0].busy_worktrees), ("web", 2, 4));
        assert_eq!(board.away_since, Some(7));
    }

    #[test]
    fn next_on_the_board_is_kebbie_nexts_order_with_its_counts_and_no_board_keys() {
        use crate::next::tests::{asking as waiting_on_you, queued_after, ready, result, working};
        let mut prompted = waiting_on_you("hub", "kebbie", 3);
        prompted.question = None;
        prompted.agent.as_mut().unwrap().status = "blocked".to_string();
        prompted.agent.as_mut().unwrap().kind = crate::agent::Agent::Codex;
        prompted.agent.as_mut().unwrap().answer = status::answer_in_space(crate::agent::Agent::Codex);
        let items = [ready("copy-typo", "web", 180), ready("card-component", "web", 60), queued_after("pricing", "web", &["card-component@web"]), waiting_on_you("billing-vat", "web", 42), prompted, result("research", "web", 10), working("search")];
        let board = build(&items, &[], Vec::new(), None, &Seen::default());
        let expected = crate::next::of(&items);
        let rows = board.next.as_ref().unwrap();
        assert_eq!(rows.iter().map(|row| row.address.as_str()).collect::<Vec<_>>(), expected.rows.iter().map(|row| row.address.as_str()).collect::<Vec<_>>(), "the same order as N and kebbie next");
        assert_eq!(rows.iter().map(|row| row.rank).collect::<Vec<_>>(), (1..=rows.len() as u32).collect::<Vec<_>>());
        assert_eq!(rows.iter().map(|row| row.part).collect::<Vec<_>>(), [NextPart::Stopped, NextPart::Stopped, NextPart::Push, NextPart::Push, NextPart::Read]);
        let card = rows.iter().find(|row| row.address == "card-component@web").unwrap();
        assert_eq!((card.line.as_str(), card.waits_behind), ("2 commits · pricing waits on it", 1));
        let codex = rows.iter().find(|row| row.address == "hub@kebbie").unwrap();
        assert_eq!(codex.line, "answer Codex's prompt", "{rows:?}");
        assert!(rows.iter().all(|row| !row.line.contains("goes there") && !row.line.contains(" v ")), "{rows:?}");
        assert_eq!(board.counts, Some(Counts { working: count(expected.working), queued: 1, parked: 0 }));
        let empty = build(&[working("one")], &[], Vec::new(), None, &Seen::default());
        assert_eq!(empty.next, Some(Vec::new()), "an empty Next is sent, so the phone can say nothing needs you");
    }

    const CODEX_APPROVAL: &str = "  Would you like to run the following command?\n\n  Environment: local\n\n  Reason: May I record that this task is waiting on the lead?\n\n  $ /Users/u/.local/bin/kebbie report --state blocked --next nothing 'Read-only\n  inspection complete.' in /Users/u/projects/wt2.kebbie/src\n\n\n› 1. Yes, proceed (y)\n  2. Yes, and don't ask again for commands that start with `/Users/u/.local/bin/kebbie\n     report` (p)\n  3. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n";

    #[test]
    fn a_codex_approval_reaches_the_board_as_its_prompt_with_the_id_kebbie_choose_takes_and_no_local_path() {
        let mut item = task(Some("blocked"), Some("working"), 1);
        item.name = "hub".to_string();
        item.place = "kebbie".to_string();
        item.path = Some("/Users/u/projects/wt2.kebbie".into());
        item.title = Some("Clarify machine removal".to_string());
        let agent = item.agent.as_mut().unwrap();
        agent.kind = crate::agent::Agent::Codex;
        agent.answer = status::answer_in_space(crate::agent::Agent::Codex);
        let menu = crate::menu::parse_for(CODEX_APPROVAL, crate::agent::Agent::Codex).unwrap();
        let seen = Seen { menus: BTreeMap::from([("hub@kebbie".to_string(), menu.clone())]), models: BTreeMap::from([("task".to_string(), "gpt-6.1-sol".to_string())]), home: Some("/Users/u".to_string()), accepting: BTreeSet::new(), obstacles: BTreeMap::new(), kebbie: BTreeMap::new(), assessed: BTreeMap::new(), ..Seen::default() };
        let board = build(std::slice::from_ref(&item), &[], Vec::new(), None, &seen);
        let shown = &board.items[0];
        let prompt = shown.prompt.as_ref().unwrap();
        assert_eq!(prompt.id, crate::menu::fingerprint("hub@kebbie", &menu), "the id is the one the lead's relay and kebbie choose use");
        assert_eq!(prompt.options.iter().map(|option| (option.key.as_deref(), option.takes_text)).collect::<Vec<_>>(), [(Some("y"), false), (Some("p"), false), (Some("esc"), false)]);
        assert_eq!(prompt.options[0].label, "Yes, proceed (y)");
        assert!(prompt.question.starts_with("Would you like to run the following command?\nEnvironment: local\nReason: May I record"), "{}", prompt.question);
        assert!(prompt.question.contains("$ ~/.local/bin/kebbie report") && prompt.question.ends_with("inspection complete.' in src"), "{}", prompt.question);
        assert_eq!(shown.agent.as_ref().map(|agent| (agent.status, agent.kind.as_deref(), agent.model.as_deref())), Some((AgentStatus::Blocked, Some("codex"), Some("gpt-6.1-sol"))));
        assert_eq!(shown.title.as_deref(), Some("Clarify machine removal"));
        assert_eq!(shown.next_for_you.as_deref(), Some("answer Codex's prompt in its Space or through the lead"));
        assert!(!serde_json::to_string(&board).unwrap().contains("/Users/u"), "no local path leaves the machine");
        assert!(board.accepts.as_deref().is_some_and(|kinds| kinds.contains(&kebbie_hub_protocol::Kind::PromptAnswer)), "the phone offers a prompt's options only to a machine that takes the answer");
        let mut claude = item.clone();
        claude.agent.as_mut().unwrap().kind = crate::agent::Agent::Claude;
        let numbered = crate::menu::parse_for("Bash command\n  cp a b\nDo you want to proceed?\n❯ 1. Yes\n  2. No, and tell Claude what to do differently (esc)\n", crate::agent::Agent::Claude).unwrap();
        let seen = Seen { menus: BTreeMap::from([("hub@kebbie".to_string(), numbered)]), ..Seen::default() };
        let keys: Vec<Option<String>> = build(&[claude], &[], Vec::new(), None, &seen).items[0].prompt.as_ref().unwrap().options.iter().map(|option| option.key.clone()).collect();
        assert_eq!(keys, [Some("1".to_string()), Some("2".to_string())], "a Claude menu is answered by number");
        item.agent.as_mut().unwrap().status = "idle".to_string();
        assert_eq!(build(&[item], &[], Vec::new(), None, &seen).items[0].prompt, None, "only a blocked agent's screen is a prompt");
    }

    #[test]
    fn queued_and_parked_tasks_are_listed_apart_with_their_line_and_whether_a_question_waits() {
        use crate::next::tests::{asking as waiting_on_you, queued_after};
        let mut parked = waiting_on_you("herdr-app", "kebbie", 30);
        parked.parked = Some(crate::tasks::Parked { until: Some(1_761_100_000) });
        let mut quiet = task(Some("idle"), Some("working"), 0);
        quiet.name = "quiet".to_string();
        quiet.parked = Some(crate::tasks::Parked { until: None });
        let mut queued = queued_after("mail-dns", "shop", &["billing-site@shop"]);
        queued.title = Some("Mail DNS to Migadu".to_string());
        queued.queued.as_mut().unwrap().waiting = "waits for billing-site to push".to_string();
        let board = build(&[parked, quiet, queued], &[], Vec::new(), None, &Seen::default());
        assert!(board.items.is_empty(), "they leave the groups");
        let later: Vec<(&str, LaterState, &str, Option<u64>, bool)> = board.later.as_ref().unwrap().iter().map(|later| (later.address.as_str(), later.state, later.line.as_str(), later.until, later.question)).collect();
        assert_eq!(later[0], ("herdr-app@kebbie", LaterState::Parked, later[0].2, Some(1_761_100_000), true));
        assert_eq!(later[1].1, LaterState::Parked);
        assert!(!later[1].4);
        assert_eq!(later[2], ("mail-dns@shop", LaterState::Queued, "waits for billing-site to push", None, false));
        assert_eq!(board.later.as_ref().unwrap()[2].title.as_deref(), Some("Mail DNS to Migadu"));
        assert_eq!(board.counts.as_ref().map(|counts| (counts.queued, counts.parked)), Some((1, 2)));
    }

    #[test]
    fn texts_for_the_phone_name_the_tasks_own_agent_and_no_board_key() {
        let mut held = task(Some("idle"), Some("ready"), 2);
        held.verdict = Some(crate::status::tests::in_review(false, 2, false, false));
        held.agent.as_mut().unwrap().kind = crate::agent::Agent::Codex;
        held.recipe = Some(crate::recipe::Recipe { name: "small-fix".to_string(), why: "one file".to_string(), by: "lead".to_string() });
        held.assessment = Some(crate::assessment::Word::Suggested { reason: "touches money".to_string() });
        assert!(held.summary().ends_with("withdraw with v to push without a pass"), "the lead's summary keeps its key: {}", held.summary());
        let assessed = Seen { assessed: BTreeMap::from([(crate::peers::address(&held.name, &held.place), 1_761_069_300)]), ..Seen::default() };
        let shown = &build(std::slice::from_ref(&held), &[], Vec::new(), None, &assessed).items[0];
        assert_eq!(shown.summary, format!("2 commits · {}", crate::status::FIXING_FINDINGS), "its findings are the lead's; the phone reads them from the verdict");
        assert_eq!(shown.verdict.as_ref().unwrap().held, Some(true));
        assert_eq!(shown.second_opinion, None);
        let mut seconded = held.clone();
        seconded.second = Some(crate::review::SecondShown { by: "codex-review".to_string(), points: Some(2), running: false, stale: false, file: "/state/second/billing@web.md".into() });
        let second = build(&[seconded], &[], Vec::new(), None, &Seen::default()).items[0].second_opinion.clone();
        assert_eq!(second, Some(SecondOpinion { by: "codex-review".to_string(), points: Some(2), running: false }), "the second opinion goes without its file");
        assert_eq!((shown.recipe.as_deref(), shown.profile.as_deref()), (Some(crate::recipe::shown_name("small-fix")), Some("task")));
        assert_eq!(shown.assessment, Some(Assessment::Judged(Judgement { word: AssessmentWord::Recommended, reason: Some("touches money".to_string()), at: Some(1_761_069_300) })), "the assessor's word as data, with why and when");
        assert_eq!(assessment(&crate::assessment::Word::Assessing, Some(5)), Some(Assessment::Judged(Judgement { word: AssessmentWord::Assessing, reason: None, at: None })), "a word still being given has no reason or time");
        assert_eq!(assessment(&crate::assessment::Word::NotAssessed, None), None);
        assert_eq!(assessment(&crate::assessment::Word::NoReview { reason: "docs only".to_string() }, Some(5)), Some(Assessment::Judged(Judgement { word: AssessmentWord::NotNeeded, reason: Some("docs only".to_string()), at: Some(5) })));
        let mut fixing = task(Some("idle"), Some("ready"), 1);
        fixing.agent.as_mut().unwrap().kind = crate::agent::Agent::Codex;
        fixing.push_waits = Some(crate::tasks::PendingPush { by: crate::tasks::PushBy::User, work: crate::tasks::PushWork::Ci, at: 5, ahead: 0, after: None, red: None });
        let board = build(std::slice::from_ref(&fixing), &[], Vec::new(), None, &Seen::default());
        assert_eq!(board.items[0].push_waits.as_deref(), Some("pushing for you · its Codex fixes the red CI"));
        let mut stepped = task(Some("working"), Some("working"), 1);
        stepped.subtasks = crate::tasks::Subtasks { items: vec![listed("docs", 1, "Docs", crate::tasks::SubtaskState::Planned, &[], false)], ..Default::default() };
        assert_eq!(build(std::slice::from_ref(&stepped), &[], Vec::new(), None, &Seen::default()).items[0].require_accept, Some(false), "without task.require_accept push takes what is committed");
        let accepting = Seen { accepting: BTreeSet::from(["web".to_string()]), ..Seen::default() };
        assert_eq!(build(&[stepped], &[], Vec::new(), None, &accepting).items[0].require_accept, Some(true), "with task.require_accept in its repo each subtask waits on your accept");
    }

    #[test]
    fn a_card_stays_current_through_a_clean_rebase_and_not_after_a_new_code_commit_and_git_runs_once_per_head() {
        use crate::repo::git;
        let dir = crate::sh::test_dir("board-card-rebase");
        let run = |args: &[&str]| git(&dir, &[&["-c", "user.name=Ada", "-c", "user.email=ada@example.com"], args].concat()).unwrap();
        run(&["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(dir.join("a"), "one\n").unwrap();
        run(&["add", "a"]);
        run(&["commit", "--quiet", "-m", "first"]);
        run(&["checkout", "--quiet", "-b", "refunds"]);
        std::fs::write(dir.join("refund"), "cents\n").unwrap();
        run(&["add", "refund"]);
        run(&["commit", "--quiet", "-m", "Refund in cents"]);
        let card = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        run(&["checkout", "--quiet", "main"]);
        std::fs::write(dir.join("b"), "two\n").unwrap();
        run(&["add", "b"]);
        run(&["commit", "--quiet", "-m", "main moves"]);
        run(&["checkout", "--quiet", "refunds"]);
        run(&["rebase", "--quiet", "main"]);
        let rebased = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        assert_ne!(rebased, card);
        let mut item = task(Some("idle"), Some("ready"), 1);
        item.path = Some(dir.clone());
        item.git.as_mut().unwrap().upstream = "main".to_string();
        item.git.as_mut().unwrap().head = Some(rebased.clone());
        assert!(card_current(&item, &card), "a clean rebase onto a moved main keeps the card current");
        std::fs::write(dir.join("refund"), "whole crowns\n").unwrap();
        run(&["commit", "--quiet", "-am", "Refund in crowns"]);
        let changed = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        item.git.as_mut().unwrap().head = Some(changed);
        assert!(!card_current(&item, &card), "a new code commit makes the card not current");
        std::fs::remove_dir_all(&dir).unwrap();
        item.git.as_mut().unwrap().head = Some(rebased);
        assert!(card_current(&item, &card), "the answer for this card and HEAD is kept, so git does not run again");
    }
}

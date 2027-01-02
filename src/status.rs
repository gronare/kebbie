use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::herdr;
use crate::messages::{self, Message};
use crate::peers;
use crate::phase::{Phase, Why};
use crate::repo::{changed_count, default_branch, git, name_of, pooled_checkouts, uncommitted};
use crate::sh::Result;
use crate::tasks::{self, slots};

pub const LEAD_LABEL: &str = "lead";
pub const CHECKING: &str = "lead checking project rules";
pub const REVIEWER_CHECKING: &str = "checking project rules";
pub const STAGED: &str = "on local main · waiting for your push";
pub const GIT_UNREAD: &str = "git cannot read its worktree";
pub const UNSENT_START: &str = "its start prompt is typed but not sent";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsYou,
    Working,
    InReview,
    ReadyToPush,
    GoingOut,
    CiRunning,
    OnBranch,
    Idle,
    WaitingOn,
    Queued,
    ToCheck,
    Parked,
}

impl Group {
    pub const ALL: [Group; 11] = [Group::NeedsYou, Group::Working, Group::InReview, Group::ReadyToPush, Group::GoingOut, Group::CiRunning, Group::OnBranch, Group::Idle, Group::WaitingOn, Group::Queued, Group::ToCheck];

    pub fn key(self) -> &'static str {
        match self {
            Group::NeedsYou => "needs-you",
            Group::Working => "working",
            Group::InReview => "in-review",
            Group::ReadyToPush => "ready-to-push",
            Group::GoingOut => "going-out",
            Group::CiRunning => "ci-running",
            Group::OnBranch => "on-branch",
            Group::Idle => "waiting-for-work",
            Group::WaitingOn => "waiting-on",
            Group::Queued => "queued",
            Group::ToCheck => "to-check",
            Group::Parked => "parked",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Group::NeedsYou => "NEEDS YOU",
            Group::Working => "WORKING",
            Group::InReview => "IN REVIEW",
            Group::ReadyToPush => "READY TO PUSH",
            Group::GoingOut => "GOING OUT",
            Group::CiRunning => "CI RUNNING",
            Group::OnBranch => "ON BRANCH, WAITING FOR MAIN",
            Group::Idle => "WAITING FOR WORK",
            Group::WaitingOn => "WAITING ON",
            Group::Queued => "QUEUED",
            Group::ToCheck => "TO CHECK",
            Group::Parked => "PARKED",
        }
    }
}

#[derive(Clone)]
pub struct Agent {
    pub pane: String,
    pub status: String,
    pub title: String,
    pub context: Option<String>,
    pub answer: String,
    pub kind: crate::agent::Agent,
}

// The rules check as the board shows it; a pass of the reviewer's is Ok, and only the user's own word is ever called approved.
#[derive(Clone, Debug, PartialEq)]
pub enum RulesShown {
    Ok,
    Checking { lead: bool },
    Breaks { count: usize, names: Vec<String> },
    Overridden { by: tasks::ApprovedBy, breaks: Option<(usize, Vec<String>)> },
}

impl RulesShown {
    pub fn key(&self) -> &'static str {
        match self {
            RulesShown::Ok => "ok",
            RulesShown::Checking { .. } => "checking",
            RulesShown::Breaks { .. } => "breaks",
            RulesShown::Overridden { by: tasks::ApprovedBy::Lead, .. } => "past-by-lead",
            RulesShown::Overridden { .. } => "past-by-user",
        }
    }

    pub fn note(&self) -> Option<String> {
        Some(match self {
            RulesShown::Ok => return None,
            RulesShown::Checking { lead: false } => REVIEWER_CHECKING.to_string(),
            RulesShown::Checking { lead: true } => CHECKING.to_string(),
            RulesShown::Breaks { count, .. } => breaks(*count),
            RulesShown::Overridden { by, .. } => past_the_check(*by),
        })
    }
}

pub const BACK_SHOWN_FOR: u64 = 30 * 60;

pub const FIXING_FINDINGS: &str = "fixing what its review asks";

pub const NO_VERDICT: &str = "its review gave no verdict: send it again with v, or withdraw it to push without a pass";

pub const PERMIT_PUSHES: &str = "kebbie pushes it under your permission";
pub const UNANSWERED: &str = "a question of its waits for your answer, so only you push it";

pub fn breaks(count: usize) -> String {
    format!("breaks {}", plural(count, "project rule"))
}

pub fn past_the_check(by: tasks::ApprovedBy) -> String {
    format!("pushed past the rules check by {}", if by == tasks::ApprovedBy::Lead { "the lead" } else { "you" })
}

#[derive(Clone)]
pub struct Git {
    pub upstream: String,
    pub ahead: usize,
    pub behind: usize,
    pub changed: usize,
    pub uncommitted: usize,
    pub approved: bool,
    pub approved_by: Option<tasks::ApprovedBy>,
    pub head: Option<String>,
    pub error: Option<String>,
    pub uncommitted_files: Vec<String>,
    pub push_to: Option<String>,
    pub made_nothing: bool,
}

// How a prompt in the agent's own pane is answered, which the board shows while it waits there.
pub fn answer_in_space(agent: crate::agent::Agent) -> String {
    format!("answer {}'s prompt{IN_SPACE}", agent.name())
}

const IN_SPACE: &str = " in its Space or through the lead";

// The lead's summary names findings, rule breaks and obstacles; the user's rows, on the board and the phone, leave them to the lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Lead,
    User,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub after: Vec<(String, String)>,
    pub blocked: Option<String>,
    pub waiting: String,
    pub names: Vec<String>,
    pub base: String,
    pub at: Option<String>,
    pub backlog: bool,
    pub notes: Vec<String>,
}

#[derive(Clone)]
pub struct Item {
    pub review: Option<(usize, usize)>,
    pub verdict: Option<crate::review::Shown>,
    pub second: Option<crate::review::SecondShown>,
    pub rules: Option<crate::rules_check::Shown>,
    pub permit: Option<crate::permit::Permit>,
    pub follows: bool,
    pub bypass: bool,
    pub profile: Option<String>,
    pub server: bool,
    pub worker: bool,
    pub url: Option<String>,
    pub test_url: Option<String>,
    pub name: String,
    pub title: Option<String>,
    pub place: String,
    pub repo: Option<PathBuf>,
    pub path: Option<PathBuf>,
    pub workspace: Option<String>,
    pub agent: Option<Agent>,
    pub git: Option<Git>,
    pub report: Option<Message>,
    pub question: Option<Message>,
    pub unanswered: bool,
    pub asked: String,
    pub ci: Option<crate::ci::Watch>,
    pub recover: Option<crate::recover::Record>,
    pub routine: Option<String>,
    pub push_waits: Option<tasks::PendingPush>,
    pub out_but_for_a_check: bool,
    pub queued: Option<Queued>,
    pub held_by_draft: Option<String>,
    pub held_messages: usize,
    pub queued_from_you: Vec<Message>,
    pub side_answers: Vec<crate::side::Asked>,
    pub unsent_start: bool,
    pub phase: Option<crate::phase::Record>,
    pub landed: Option<tasks::LandedUnsure>,
    pub ci_outside: Option<String>,
    pub check: Option<crate::verify_after::Held>,
    pub ci_dismissed: Vec<Value>,
    pub unrecorded: Option<String>,
    pub push_left: Option<String>,
    pub left_times: usize,
    pub push_stopped: Option<tasks::StoppedPush>,
    pub push_spent: bool,
    pub staged: bool,
    pub subtasks: tasks::Subtasks,
    pub to_accept: Option<tasks::Unaccepted>,
    pub parked: Option<tasks::Parked>,
    pub assessment: Option<crate::assessment::Word>,
    pub assessing: bool,
    pub recipe: Option<crate::recipe::Recipe>,
    pub project: Option<String>,
    pub obstacle: Option<crate::obstacle::Shown>,
    pub built: Built,
    pub build_wait: Option<usize>,
    pub waits_on: Option<tasks::WaitsOn>,
    pub blocks: Vec<String>,
    pub mock: Option<crate::mock::Read>,
    pub discussion: Option<crate::discussion::Discussion>,
}

// The files a task's commits change and when its first commit was made, which orders two pushes of the same files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    pub files: Vec<String>,
    pub first_at: Option<u64>,
}

impl Item {
    // A push kebbie stopped between taking it from the line and sending it leaves Pushing behind with nothing in the line; the task is ready again.
    fn settle_orphaned_push(&mut self) {
        let head = self.git.as_ref().and_then(|git| git.head.clone());
        if let Some(record) = self.phase.as_mut().filter(|record| matches!(record.phase, Phase::Pushing { .. })).filter(|_| self.push_waits.is_none()) {
            record.phase = Phase::Ready { head };
        }
    }

    // A red CI's push waits for its fix outside the line, so it is never taken out of one.
    pub fn in_push_line(&self) -> bool {
        self.push_waits.as_ref().is_some_and(|pending| pending.work != tasks::PushWork::Ci)
    }

    pub fn is_task(&self) -> bool {
        self.git.is_some() || self.queued.is_some()
    }

    pub fn titled(&self) -> String {
        let shown = self.title.as_deref().unwrap_or(&self.name);
        match self.profile.as_deref() {
            Some(profile) if profile != crate::profiles::TASK => format!("{shown} · {profile}"),
            _ => shown.to_string(),
        }
    }

    // A queued task starts with its own --profile, else the repo's task.profile.
    fn queued_from(shown: tasks::WaitShown, configured: Option<&str>) -> Item {
        let tasks::WaitShown { wait, after, names, waiting, title, base, at } = shown;
        Item {
            review: None, verdict: None, second: None, rules: None, permit: None, follows: false, bypass: false, profile: Some(crate::profiles::chosen(wait.profile.as_deref(), None, configured).to_string()), server: false, worker: false, url: None, test_url: None,
            name: wait.task.clone(), title, place: name_of(&wait.repo), repo: Some(wait.repo.clone()), path: None, workspace: None, agent: None, git: None,
            report: None, question: None, unanswered: false, asked: String::new(), ci: None, recover: None, routine: None, push_waits: None, out_but_for_a_check: false,
            queued: Some(Queued { after, blocked: wait.blocked.clone(), waiting, names, base, at, backlog: wait.backlog.is_some(), notes: wait.notes.clone() }),
            held_by_draft: None, held_messages: 0, queued_from_you: Vec::new(), side_answers: Vec::new(), unsent_start: false, phase: None, landed: None, ci_outside: None, check: None, ci_dismissed: Vec::new(), unrecorded: None, push_left: None, left_times: 0, push_stopped: None, push_spent: false, staged: false, subtasks: tasks::Subtasks::default(), to_accept: None, parked: None, assessment: None, assessing: false, recipe: None, project: None, obstacle: None, built: Built::default(), build_wait: None, waits_on: None, blocks: Vec::new(), mock: None, discussion: None,
        }
    }

    // Commits and no tracked file left uncommitted; how far behind the default branch it is plays no part, push rebases first.
    fn committed(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.ahead > 0 && git.uncommitted == 0)
    }

    fn pushable(&self) -> bool {
        self.committed() && self.git.as_ref().is_some_and(|git| git.approved)
    }

    // A task that reported ready has its rules checked by the reviewer, or by the lead once kebbie asked it; kebbie approve by the user or the lead pushes past the check.
    pub fn rules_shown(&self) -> Option<RulesShown> {
        use crate::rules_check::Shown;
        let git = self.git.as_ref().filter(|git| git.ahead > 0)?;
        let breaks = match &self.rules {
            Some(Shown::Broken(count, names)) => Some((*count, names.clone())),
            _ => None,
        };
        if git.approved {
            return Some(match git.approved_by.unwrap_or(tasks::ApprovedBy::Reviewer) {
                tasks::ApprovedBy::Reviewer => RulesShown::Ok,
                by => RulesShown::Overridden { by, breaks },
            });
        }
        if self.group() == Group::Working || self.push_waits.is_some() {
            return None;
        }
        Some(match &self.rules {
            Some(Shown::Checking) => RulesShown::Checking { lead: false },
            Some(Shown::Lead) => RulesShown::Checking { lead: true },
            Some(Shown::Broken(count, names)) => RulesShown::Breaks { count: *count, names: names.clone() },
            None => return None,
        })
    }

    pub fn rules_note(&self) -> Option<String> {
        self.rules_shown()?.note()
    }

    // A confirmation question stands only while the verdict it came from does: current, with no reviewer reading again.
    fn drop_settled_confirmation(&mut self) {
        let confirming = self.question.as_ref().is_some_and(|question| question.kind.as_deref() == Some(crate::review::QUESTION_KIND));
        let stands = self.verdict.as_ref().is_some_and(|shown| !shown.running && !shown.stale && shown.verdict.as_ref().is_some_and(crate::review::Verdict::asks_only_confirmation));
        if confirming && !stands {
            self.question = None;
        }
    }

    // Ready with commits, kept from push only by tracked files left uncommitted: the push window's keep-open push takes the commits and leaves the files.
    pub fn held_by_uncommitted(&self) -> Option<String> {
        let git = self.git.as_ref().filter(|git| git.ahead > 0 && git.uncommitted > 0)?;
        if !matches!(self.phase(), Some(Phase::NeedsYou(Why::NothingToPush))) {
            return None;
        }
        let verb = if git.uncommitted == 1 { "holds" } else { "hold" };
        Some(format!("{} {verb} it: {} · {} then p pushes the commits and keeps them", plural(git.uncommitted, "uncommitted file"), tasks::and_list(&git.uncommitted_files), crate::keys::key(crate::keys::Act::Push)))
    }

    // A changes verdict on the current code with no reviewer running holds the task; what it asks reaches the lead and the task, never the board.
    pub fn held_by_changes(&self) -> bool {
        self.verdict.as_ref().filter(|shown| shown.held && !shown.running && !shown.stale).and_then(|shown| shown.verdict.as_ref()).is_some_and(|verdict| !verdict.ok)
    }

    pub fn review_stopped(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.ahead > 0) && self.verdict.as_ref().is_some_and(crate::review::Shown::stopped)
    }

    fn review_stop_line(&self) -> Option<&str> {
        self.verdict.as_ref().filter(|_| self.review_stopped())?.looped.as_ref().map(|looped| looped.line.as_str())
    }

    // What of its review the push gate would refuse a push for now, by the gate's own rule.
    pub(crate) fn push_hold(&self) -> Option<crate::review::Hold> {
        let shown = self.verdict.as_ref();
        self.git.as_ref().filter(|git| git.ahead > 0).and_then(|_| crate::review::hold(self.assessing, shown, |_| shown.is_some_and(|shown| !shown.stale)))
    }

    // Where a ready task waits while its review holds the push: every hold names its group, so none is left under Ready to push.
    fn held_group(&self) -> Option<Group> {
        use crate::review::Hold;
        Some(match self.push_hold()? {
            Hold::Assessing | Hold::Running | Hold::Stale => Group::InReview,
            Hold::Changes(_) if self.fixing_findings() => Group::Working,
            Hold::Changes(_) => Group::InReview,
            Hold::NoVerdict => Group::NeedsYou,
        })
    }

    fn reviewer_reading(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.ahead > 0) && self.verdict.as_ref().is_some_and(|shown| shown.running)
    }

    // A verdict on the current code that asks for changes: its agent works on the findings until new commits make it stale, or, for a review that holds no push, until it reports ready again.
    pub fn fixing_findings(&self) -> bool {
        let Some(shown) = self.verdict.as_ref().filter(|shown| !shown.running && !shown.stale && shown.verdict.as_ref().is_some_and(|verdict| !verdict.ok && !verdict.asks_only_confirmation())) else { return false };
        self.git.as_ref().is_some_and(|git| git.ahead > 0) && (shown.held || self.report.as_ref().is_none_or(|report| report.at <= shown.at))
    }

    // A held review that ended without a verdict keeps the push held until you send it again or withdraw it.
    fn review_gave_none(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.ahead > 0) && self.verdict.as_ref().is_some_and(|shown| shown.held && !shown.running && shown.verdict.is_none())
    }

    // A ready task kebbie moved back under Working says why for half an hour after the move, on the board and the phone alike.
    pub fn back_to_work(&self) -> Option<String> {
        self.back_to_work_at(messages::now())
    }

    pub(crate) fn back_to_work_at(&self, now: u64) -> Option<String> {
        if self.group() != Group::Working {
            return None;
        }
        let (why, at) = if self.fixing_findings() {
            ("its review asked for changes", self.verdict.as_ref().map_or(0, |shown| shown.at))
        } else if self.push_fixing() && let Some(pending) = &self.push_waits {
            (if pending.work == tasks::PushWork::Conflict { "its rebase onto main conflicted" } else { "main changed its files, so it runs the tests again" }, pending.at)
        } else {
            return None;
        };
        (now.saturating_sub(at) < BACK_SHOWN_FOR).then(|| format!("back in Working: {why}"))
    }

    // A push that waits on its agent to run the tests or resolve a conflict is work, not yet going out.
    fn push_fixing(&self) -> bool {
        self.push_waits.as_ref().is_some_and(|pending| matches!(pending.work, tasks::PushWork::Tests | tasks::PushWork::Conflict) && !self.reported_since(pending.at, "ready"))
    }

    // In the push line behind a task that goes first: nothing of it is going out until that one is.
    pub(crate) fn held_behind_another(&self) -> bool {
        matches!(self.phase(), Some(Phase::Pushing { .. })) && self.push_waits.as_ref().is_some_and(|pending| matches!(pending.held, Some(tasks::PushHeld::First(_))))
    }

    // Sent to review and not passed yet: push waits with it.
    pub fn awaiting_review(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.ahead > 0) && self.verdict.as_ref().is_some_and(|shown| shown.held && shown.pending())
    }

    // Neutral words only: findings and a review that gave no verdict reach the lead as messages; a pushed task's review is of code already out, so CI running shows none.
    pub fn review_note(&self) -> Option<String> {
        if matches!(self.phase(), Some(Phase::CiRunning { .. } | Phase::OnBranch { .. })) {
            return None;
        }
        let hold = self.push_hold();
        if hold == Some(crate::review::Hold::Assessing) {
            return Some("review being assessed · waits on the assessor".to_string());
        }
        let shown = self.verdict.as_ref()?;
        Some(match shown.verdict.as_ref() {
            _ if shown.running && !shown.held => "review running · push not held".to_string(),
            _ if shown.running => "review running · waits on the reviewer".to_string(),
            Some(_) if hold == Some(crate::review::Hold::Stale) => "review stale · read again at its next ready report".to_string(),
            Some(_) if shown.stale => "review stale".to_string(),
            Some(verdict) if verdict.ok => "reviewed".to_string(),
            Some(_) if self.fixing_findings() && self.back_to_work().is_none() => FIXING_FINDINGS.to_string(),
            Some(verdict) if hold.is_some() && verdict.asks_only_confirmation() && self.question.is_none() => "review findings being settled".to_string(),
            _ => return None,
        })
    }

    // The lead's summary also names the findings and a review that gave no verdict; the board's and the phone's rows never do.
    fn review_note_for_lead(&self) -> Option<String> {
        if matches!(self.phase(), Some(Phase::CiRunning { .. } | Phase::OnBranch { .. })) {
            return None;
        }
        let shown = self.verdict.as_ref().filter(|shown| !shown.running && !shown.stale)?;
        let withdraw = "withdraw with v to push without a pass";
        match shown.verdict.as_ref() {
            Some(verdict) if verdict.ok => None,
            Some(verdict) if self.turn_under_way() || !shown.held => Some(format!("review: {}", verdict.summary())),
            Some(verdict) => Some(format!("review: {} · {withdraw}", verdict.summary())),
            None if shown.held => Some(format!("review gave no verdict · {withdraw}")),
            None => None,
        }
    }

    fn review_note_on(&self, surface: Surface) -> Option<String> {
        match surface {
            Surface::Lead => self.review_note_for_lead().or_else(|| self.review_note()),
            Surface::User => self.review_note(),
        }
    }

    pub fn report_state(&self) -> Option<&str> {
        self.report.as_ref()?.report.as_ref().map(|report| report.state.as_str())
    }

    fn side_note(&self) -> Option<String> {
        let answered = self.side_answers.iter().filter(|asked| asked.answer.is_some()).count();
        match answered {
            0 => self.side_answers.iter().any(|asked| asked.answer.is_none() && asked.failed.is_none()).then(|| "side question being answered".to_string()),
            1 => Some("1 side answer".to_string()),
            many => Some(format!("{many} side answers")),
        }
    }

    fn phase_note(&self) -> Option<String> {
        match self.phase()? {
            Phase::Closing => Some("pushed · kebbie closes it".to_string()),
            Phase::NeedsYou(Why::Failed) => Some(match &self.push_stopped {
                Some(stop) => format!("its push failed: {}", stop.why),
                None => "kebbie could not finish its push or close it; the lead has why".to_string(),
            }),
            Phase::NeedsYou(Why::LeftLine) => Some(self.left_note()),
            Phase::NeedsYou(Why::Unseen) => self.ci.as_ref().map(crate::ci::Watch::note),
            Phase::NeedsYou(Why::Blocked) => Some(format!("blocked {} with no wait kebbie can end · answer it or tell the lead", crate::keeper::span(messages::now().saturating_sub(self.report.as_ref().map_or(0, |report| report.at))))),
            Phase::NeedsYou(Why::Verify) => self.check.as_ref().map(|held| format!("check: {} · answer Verified to close it", held.what)),
            Phase::NeedsYou(Why::NotStaged) => Some(format!("kebbie could not put it on local main again within {} minutes; stage it once the main checkout is clear", tasks::STAGE_WAIT / 60)),
            _ => None,
        }
    }

    pub fn ci_note(&self) -> Option<String> {
        let note = self.ci.as_ref().map(crate::ci::Watch::note)?;
        Some(match &self.ci_outside {
            Some(reason) => format!("{note} · its {} says outside the code: {reason}", self.agent_name()),
            None => note,
        })
    }

    fn recovering(&self) -> Option<&crate::recover::Record> {
        let record = self.recover.as_ref()?;
        let newer_report = self.report.as_ref().is_some_and(|report| report.at > record.error_at);
        let working = self.agent.as_ref().is_some_and(|agent| agent.status == "working");
        (!newer_report && !working).then_some(record)
    }

    pub fn recover_note(&self) -> Option<String> {
        self.recovering().map(crate::recover::Record::note)
    }

    pub fn push_note(&self) -> Option<String> {
        self.push_note_at(messages::now())
    }

    fn push_note_at(&self, now: u64) -> Option<String> {
        let pending = self.push_waits.as_ref()?;
        let stalled = self.report.as_ref().is_some_and(|report| now.saturating_sub(report.at) > PUSH_STALLS_AFTER);
        let who = match pending.by {
            tasks::PushBy::User | tasks::PushBy::Hub { .. } => "for you",
            tasks::PushBy::Lead => "for the lead",
            tasks::PushBy::Keeper => "under your permission",
        };
        let agent = self.agent_name();
        let turn = pending.work == tasks::PushWork::Turn;
        if turn || (self.reported_since(pending.at, "ready") && self.git.as_ref().is_some_and(|git| git.approved)) {
            let place = match &pending.held {
                Some(held) => held.note(),
                None if pending.ahead > 0 => tasks::place_in_line(pending.ahead, pending.after.as_deref()),
                None if !turn && stalled => format!("ready for a while, but kebbie has not seen its {agent} take the request; push again"),
                None => "kebbie pushes it now".to_string(),
            };
            return Some(format!("pushing {who} · {place}"));
        }
        let what = match pending.work {
            _ if self.reported_since(pending.at, "ready") => "the new commits' rules are checked".to_string(),
            tasks::PushWork::Turn | tasks::PushWork::Tests => format!("its {agent} runs the tests"),
            tasks::PushWork::Conflict => format!("its {agent} resolves the conflict"),
            tasks::PushWork::Ci => format!("its {agent} fixes the red CI"),
        };
        Some(format!("pushing {who} · {what}"))
    }

    // Where a task another push waits for stands: what it waits for itself, else its group on the board.
    fn waits_itself(&self) -> String {
        match (self.group(), &self.waits_on, self.push_waits.as_ref().and_then(|pending| pending.held.as_ref())) {
            (Group::ToCheck, ..) => "waits for your check".to_string(),
            (Group::NeedsYou, ..) if self.question.is_some() => "waits for your answer".to_string(),
            (Group::NeedsYou, ..) => "waits for you".to_string(),
            (Group::WaitingOn, Some(waits), _) => format!("waits for {}", tasks::and_list(&waits.names)),
            (Group::WaitingOn | Group::GoingOut, _, Some(tasks::PushHeld::First(first))) => format!("waits for {}", tasks::and_list(&first.iter().map(|one| one.name().to_string()).collect::<Vec<_>>())),
            (group, ..) => group.title().to_lowercase(),
        }
    }

    fn reported_since(&self, at: u64, state: &str) -> bool {
        self.report.as_ref().is_some_and(|report| report.at > at && report.report.as_ref().is_some_and(|report| report.state == state))
    }

    // The task's own agent by name, for texts that say who does the work; one that is gone is the agent.
    pub fn agent_name(&self) -> &'static str {
        self.agent.as_ref().map_or("agent", |agent| agent.kind.name())
    }

    pub fn turn_under_way(&self) -> bool {
        self.agent.as_ref().is_some_and(|agent| agent.status == "working")
    }

    pub(crate) fn phase(&self) -> Option<&Phase> {
        self.phase.as_ref().map(|record| &record.phase)
    }

    fn blocked_on_a_prompt(&self) -> bool {
        self.agent.as_ref().is_some_and(|agent| agent.status == "blocked")
    }

    // What wants the user now, whatever the phase: Claude's own prompt, a question, a draft holding messages back, or work that landed and waits for them.
    pub(crate) fn wants_you_now(&self) -> bool {
        self.blocked_on_a_prompt() || self.unsent_start || self.question.is_some() || self.held_by_draft.is_some() || self.landed.is_some_and(tasks::LandedUnsure::waits_for_you) || self.git_error().is_some()
    }

    // Ready with nothing to push, a clean tree and nothing asked of the user: kebbie closes it once its turn is over, so it never waits under Needs you; a routine's findings wait for the user to read them.
    pub(crate) fn done_asking_nothing(&self) -> bool {
        self.routine.is_none() && self.git.as_ref().is_some_and(|git| git.ahead == 0 && git.uncommitted == 0) && self.report.as_ref().and_then(|message| message.report.as_ref()).is_some_and(|report| report.state == "ready" && report.asks_nothing())
    }

    pub fn git_error(&self) -> Option<&str> {
        self.git.as_ref()?.error.as_deref()
    }

    // A task's group is its kept phase, which only the actors that move it write; herdr's working or idle is the row's icon, never its group.
    pub fn group(&self) -> Group {
        if self.parked.is_some() {
            return Group::Parked;
        }
        if let Some(queued) = &self.queued {
            return if queued.blocked.is_some() { Group::NeedsYou } else { Group::Queued };
        }
        if self.unsent_start {
            return Group::NeedsYou;
        }
        if self.discussion.is_some() && self.agent.as_ref().is_none_or(|agent| agent.status != "working") {
            return Group::NeedsYou;
        }
        let Some(phase) = self.phase() else {
            return match self.agent.as_ref().map(|agent| agent.status.as_str()) {
                Some("blocked" | "done") => Group::NeedsYou,
                Some("working") => Group::Working,
                _ => Group::Idle,
            };
        };
        if self.wants_you_now() {
            return Group::NeedsYou;
        }
        let waits = match &self.waits_on {
            Some(waits) if waits.after.is_empty() => matches!(phase, Phase::Idle | Phase::NeedsYou(Why::Blocked)),
            Some(_) => matches!(phase, Phase::Idle | Phase::Ready { .. } | Phase::Staged { .. } | Phase::NeedsYou(Why::Report | Why::Unreported | Why::NothingToPush | Why::Blocked)),
            None => false,
        };
        if waits {
            return Group::WaitingOn;
        }
        if matches!(phase, Phase::Ready { .. } | Phase::Staged { .. }) && let Some(group) = self.held_group() {
            return group;
        }
        match phase {
            Phase::Starting | Phase::Working | Phase::Closing => Group::Working,
            Phase::Idle if self.obstacle.as_ref().is_some_and(|obstacle| obstacle.state != crate::obstacle::State::Asked) => Group::Working,
            Phase::Idle => Group::Idle,
            Phase::NeedsYou(Why::Blocked) if self.obstacle.as_ref().is_some_and(|obstacle| obstacle.state != crate::obstacle::State::Asked) => Group::Working,
            Phase::NeedsYou(Why::LeftLine) if self.lead_pushes() && self.left_times <= tasks::REPUSHES && self.push_stall().is_none() => Group::GoingOut,
            Phase::NeedsYou(Why::Failed) if self.lead_pushes() && self.push_stall().is_none() && self.git.as_ref().is_some_and(|git| git.ahead > 0) => Group::GoingOut,
            Phase::NeedsYou(Why::Verify) => Group::ToCheck,
            Phase::NeedsYou(Why::NothingToPush) if self.done_asking_nothing() => Group::Idle,
            Phase::NeedsYou(_) | Phase::CiRed { .. } => Group::NeedsYou,
            Phase::Ready { .. } if self.review_stopped() => Group::NeedsYou,
            Phase::Ready { .. } | Phase::Staged { .. } if self.reviewer_reading() => Group::InReview,
            Phase::Ready { .. } | Phase::Staged { .. } if self.fixing_findings() => Group::Working,
            Phase::Ready { .. } | Phase::Staged { .. } if self.to_accept.is_some() => Group::NeedsYou,
            Phase::Pushing { .. } if self.push_fixing() => Group::Working,
            Phase::Pushing { .. } if self.held_behind_another() => Group::WaitingOn,
            Phase::Pushing { .. } => Group::GoingOut,
            Phase::Ready { .. } if self.lead_pushes() && self.push_stall().is_some() => Group::NeedsYou,
            Phase::Ready { .. } if self.lead_pushes() => Group::GoingOut,
            Phase::Ready { .. } | Phase::Staged { .. } => Group::ReadyToPush,
            Phase::CiRunning { .. } => Group::CiRunning,
            Phase::OnBranch { .. } => Group::OnBranch,
        }
    }

    // The phase a task had before phases were kept, read once from what the board showed for it then.
    pub(crate) fn derive_legacy(&self) -> Phase {
        let reported_after = |at: u64| self.report.as_ref().is_some_and(|report| report.at > at);
        if self.push_waits.is_some() {
            return Phase::Pushing { ahead: 0 };
        }
        if let Some(ci) = self.ci.as_ref().filter(|ci| !reported_after(ci.since())) {
            match ci.state {
                crate::ci::State::Failed { .. } => return Phase::CiRed { sha: ci.sha.clone() },
                crate::ci::State::Cancelled { .. } => return Phase::NeedsYou(Why::Cancelled),
                crate::ci::State::Unknown { .. } => return Phase::NeedsYou(Why::Unreadable),
                crate::ci::State::Running if ci.close => return Phase::CiRunning { sha: ci.sha.clone() },
                crate::ci::State::Running => {}
            }
        }
        if self.recover.as_ref().is_some_and(|record| record.kind == crate::recover::Kind::Stuck && !reported_after(record.error_at)) {
            return Phase::NeedsYou(Why::Stopped);
        }
        let head = self.git.as_ref().and_then(|git| git.head.clone());
        match (self.report_state(), self.agent.as_ref().map(|agent| agent.status.as_str())) {
            (Some("working"), _) | (None, Some("working")) => Phase::Working,
            (Some("needs-you"), _) => Phase::NeedsYou(if self.question.is_some() { Why::Question } else { Why::Report }),
            (Some("blocked"), _) => Phase::Idle,
            (Some("ready"), _) if self.committed() => Phase::Ready { head },
            (Some("ready"), _) => Phase::NeedsYou(Why::NothingToPush),
            (_, Some("done")) => Phase::NeedsYou(Why::Unreported),
            _ if self.pushable() => Phase::Ready { head },
            _ => Phase::Idle,
        }
    }

    // Within Needs you: a question on screen first, then what the task asks of you, then what is ready, then the rest.
    pub fn urgency(&self) -> u8 {
        if self.group() != Group::NeedsYou {
            return 0;
        }
        if self.queued.is_some() {
            return 1;
        }
        if self.blocked_on_a_prompt() {
            return 0;
        }
        if self.wants_you_now() {
            return 1;
        }
        match self.phase() {
            Some(Phase::NeedsYou(Why::NothingToPush)) => 2,
            Some(Phase::NeedsYou(Why::Unreported)) | None => 3,
            Some(_) => 1,
        }
    }

    // How long a pushed task's check has waited on the user, as its row says it.
    pub fn out_for(&self, now: u64) -> Option<String> {
        let since = self.phase.as_ref().filter(|_| self.group() == Group::ToCheck)?.since;
        Some(format!("out {}", crate::next::waited(now.saturating_sub(since))))
    }

    // A turn under way has most likely taken up what the last report asked.
    pub fn next_for_you(&self) -> Option<&str> {
        if let Some(queued) = &self.queued {
            return queued.blocked.as_ref().map(|_| "start it anyway or drop the wait");
        }
        if self.blocked_on_a_prompt() {
            return self.agent.as_ref().map(|agent| agent.answer.as_str());
        }
        if self.unsent_start {
            return Some("send its start prompt: it is typed into its input box but not sent");
        }
        if self.turn_under_way() || self.recovering().is_some() || matches!(self.phase(), Some(Phase::Pushing { .. } | Phase::CiRunning { .. } | Phase::CiRed { .. } | Phase::OnBranch { .. } | Phase::NeedsYou(Why::Cancelled | Why::Unreadable | Why::Verify) | Phase::Closing)) {
            return None;
        }
        if let Some(held) = &self.held_by_draft {
            return Some(held);
        }
        // A looped review holds the push even with a stale verdict, so it goes before a step to accept, as on the board's row.
        if let Some(line) = self.review_stop_line() {
            return Some(line);
        }
        if self.review_gave_none() {
            return Some(NO_VERDICT);
        }
        if let Some(waits) = self.accept_waits().filter(|_| !self.held_by_changes()) {
            return Some(&waits.next);
        }
        if let Some(stall) = self.push_stall() {
            return Some(&stall.why);
        }
        self.report.as_ref()?.next_for_you()
    }

    // What the user is wanted for, in a few words; outside Needs you the group says it all.
    pub fn wanted(&self, go: &str) -> Option<String> {
        if self.group() != Group::NeedsYou {
            return None;
        }
        if let Some(queued) = &self.queued {
            return queued.blocked.as_ref().map(|blocked| format!("{blocked}: start it anyway or drop the wait"));
        }
        if self.blocked_on_a_prompt() {
            return self.agent.as_ref().map(|agent| format!("{} · {go} goes there", agent.answer.trim_end_matches(IN_SPACE)));
        }
        if self.unsent_start {
            return Some(format!("{UNSENT_START} · {} sends it", crate::keys::map().label(crate::keys::Act::Options)));
        }
        if let Some(error) = self.git_error() {
            return Some(format!("git cannot read its worktree: {error}"));
        }
        if let Some(discussion) = &self.discussion {
            return Some(crate::discussion::row(discussion));
        }
        if let Some(landed) = self.landed_note() {
            return Some(landed);
        }
        if self.recovering().is_some() || matches!(self.phase(), Some(Phase::CiRed { .. } | Phase::NeedsYou(Why::Cancelled | Why::Unreadable))) {
            return None;
        }
        if let Some(held) = &self.held_by_draft {
            return Some(held.clone());
        }
        if let Some(stall) = self.push_stall().filter(|_| self.question.is_none()) {
            return Some(format!("kebbie has not got it pushed for {}: {} · it keeps trying, or push it yourself", crate::keeper::span(messages::now().saturating_sub(stall.since)), stall.why));
        }
        if matches!(self.phase(), Some(Phase::NeedsYou(Why::LeftLine))) && self.question.is_none() {
            return Some(self.left_note());
        }
        if let Some(message) = self.question.as_ref().filter(|message| message.kind.as_deref() == Some(crate::review::QUESTION_KIND)) {
            return Some(format!("confirm what its review asks · {}", message.text.split_once(": ").map_or(message.text.as_str(), |(_, asks)| asks)));
        }
        if self.mock_url().is_some() {
            return Some(crate::mock::row(self.mock.as_ref()));
        }
        if let Some(question) = self.question.as_ref().and_then(|message| message.question.as_ref()) {
            let asked = if question.plan.is_some() { "approve the plan".to_string() } else { format!("answer a question · {}", plural(question.options.len(), "option")) };
            return Some(if self.held_messages == 0 { asked } else { format!("{asked} · held: {}", plural(self.held_messages, "message")) });
        }
        if let Some(looped) = self.verdict.as_ref().filter(|_| self.review_stopped()).and_then(|shown| shown.looped.as_ref()) {
            return Some(if looped.ways.is_empty() { looped.line.clone() } else { format!("{} · {}", looped.line, looped.ways) });
        }
        if self.review_gave_none() {
            return Some(NO_VERDICT.to_string());
        }
        if let Some(held) = self.held_by_uncommitted().filter(|_| !self.held_by_changes()) {
            return Some(held);
        }
        if let Some(waits) = self.accept_waits().filter(|_| !self.held_by_changes()) {
            return Some(format!("{} · {} review", waits.next, crate::keys::key(crate::keys::Act::Review)));
        }
        self.report.as_ref()?.next_for_you().map(str::to_string)
    }

    pub fn mock_url(&self) -> Option<&str> {
        self.question.as_ref()?.question.as_ref()?.mock.as_deref()
    }

    // Why the push line refuses the latest ready report; one of an earlier report says nothing of this one.
    fn push_refusal(&self) -> Option<&tasks::StoppedPush> {
        let report = self.report.as_ref()?;
        self.push_stopped.as_ref().filter(|stop| stop.refused.as_deref() == Some(report.id.as_str()))
    }

    // A push under the user's permission that kebbie has not got out in time, so the user hears of it; a refused ready report stalls only while it is the latest.
    fn push_stall(&self) -> Option<&tasks::StoppedPush> {
        let stop = self.push_stopped.as_ref().filter(|stop| stop.stalled)?;
        let of_now = match self.phase()? {
            Phase::NeedsYou(Why::Failed | Why::LeftLine) => stop.refused.is_none(),
            Phase::Ready { .. } => self.push_refusal().is_some(),
            _ => false,
        };
        (of_now && self.lead_pushes()).then_some(stop)
    }

    // Under the user's permission kebbie pushes it once per ready report, so one whose push was taken out of the line, or went out in part, waits for the user or the next report. The lead holds push permission for it, so accepting and pushing it are the lead's unless task.require_accept leaves accepting to the user; a held review not passed yet refuses its push.
    pub fn lead_pushes(&self) -> bool {
        crate::permit::kebbie_pushes(self.permit, self.to_accept.is_some(), self.awaiting_review()) && !self.unanswered && !self.push_spent
    }

    // A task that reported ready is pushed whole, so without task.require_accept nothing in it waits on accepting.
    pub fn reported_ready(&self) -> bool {
        matches!(self.phase(), Some(Phase::Ready { .. } | Phase::Staged { .. }))
    }

    // With task.require_accept on, a ready task waits on you to accept its next step before it can be pushed.
    pub fn accept_waits(&self) -> Option<&tasks::Unaccepted> {
        self.to_accept.as_ref().filter(|_| matches!(self.phase(), Some(Phase::Ready { .. } | Phase::Staged { .. })))
    }

    fn left_note(&self) -> String {
        let note = match &self.push_left {
            Some(why) => format!("out of the push line: {why}"),
            None => "out of the push line before it went out; push it again when it is ready".to_string(),
        };
        if self.permit.is_some() && self.left_times > tasks::REPUSHES { format!("{note} · it left {} times, so kebbie pushes it no more", self.left_times) } else { note }
    }

    pub fn landed_note(&self) -> Option<String> {
        let main = self.git.as_ref()?.upstream.trim_start_matches("origin/");
        self.landed.map(|why| why.said(main, crate::keys::key(crate::keys::Act::Done)))
    }

    pub fn queued_note(&self) -> Option<String> {
        let queued = self.queued.as_ref()?;
        Some(match &queued.blocked {
            Some(blocked) => blocked.clone(),
            None => queued.waiting.clone(),
        })
    }

    // What waits on a queued row's second line; a blocked one says it under Needs you.
    pub fn waiting(&self) -> Option<&str> {
        self.queued.as_ref().filter(|queued| queued.blocked.is_none()).map(|queued| queued.waiting.as_str())
    }

    pub fn queued_notes(&self) -> Option<String> {
        crate::tasks::queued_notes_line(&self.queued.as_ref()?.notes)
    }

    pub fn start_now_means(&self) -> Option<String> {
        let queued = self.queued.as_ref()?;
        Some(match (queued.names.is_empty(), &queued.at) {
            (true, Some(at)) => format!("from {} now instead of {at}", queued.base),
            (true, None) => format!("from {} now", queued.base),
            (false, _) => format!("from {}, without the changes from {}; its Claude is told what is missing", queued.base, tasks::and_list(&queued.names)),
        })
    }

    pub fn start_at_means(&self) -> Option<String> {
        let queued = self.queued.as_ref()?;
        let then = if queued.names.is_empty() { "it starts then" } else { "it starts then, once what it waits for is done too" };
        Some(match &queued.at {
            Some(at) => format!("now {at}; type another time and {then}"),
            None => format!("type a time and {then}"),
        })
    }

    pub fn drop_means(&self) -> Option<&'static str> {
        let queued = self.queued.as_ref()?;
        Some(if queued.backlog { "it never starts, and its backlog item goes back to the backlog" } else { "it never starts and leaves the board" })
    }

    pub fn summary(&self) -> String {
        self.summary_on(Surface::Lead)
    }

    pub fn summary_on(&self, surface: Surface) -> String {
        if let Some(note) = self.queued_note() {
            return note;
        }
        if let Some(waits) = self.waits_on.as_ref().filter(|_| self.group() == Group::WaitingOn) {
            return waits.line.clone();
        }
        let Some(git) = &self.git else {
            return format!("{} session outside a task worktree", self.agent.as_ref().map_or("Agent", |agent| agent.kind.name()));
        };
        let work = self.work(git, surface);
        match (&self.workspace, &self.agent) {
            (None, None) => format!("no Space · {work}"),
            (Some(_), None) => format!("no agent · {work}"),
            _ => work,
        }
    }

    fn work(&self, git: &Git, surface: Surface) -> String {
        if self.group() == Group::GoingOut || self.held_behind_another() {
            let note = self.push_note().unwrap_or_else(|| {
                let pushes = self.push_refusal().map_or_else(|| PERMIT_PUSHES.to_string(), |stop| format!("not pushed under your permission yet: {}", stop.why));
                self.phase_note().map_or_else(|| pushes.clone(), |why| format!("{why} · {pushes}"))
            });
            return if git.ahead == 0 { note } else { format!("{} · {note}", plural(git.ahead, "commit")) };
        }
        if self.group() == Group::ReadyToPush && self.staged {
            return format!("{} · {STAGED}", plural(git.ahead, "commit"));
        }
        if let (Group::OnBranch, Some(Phase::OnBranch { branch, .. })) = (self.group(), self.phase()) {
            return format!("{} on {branch} · kebbie closes it once they reach {}", plural(git.ahead, "commit"), git.upstream.trim_start_matches("origin/"));
        }
        if self.group() == Group::ReadyToPush {
            let review: String = self.rules_note().filter(|_| surface == Surface::Lead).into_iter().chain(self.review_note_on(surface)).chain(self.unrecorded.clone()).map(|note| format!(" · {note}")).collect();
            let behind = if git.behind > 0 { format!(" · {} behind {}", git.behind, git.upstream.trim_start_matches("origin/")) } else { String::new() };
            let turn = if self.turn_under_way() { format!(" · its {} is taking a turn", self.agent_name()) } else { String::new() };
            let dirty = if git.uncommitted > 0 { format!(" · {}", plural(git.uncommitted, "uncommitted file")) } else { String::new() };
            let to = git.push_to.as_ref().map(|branch| format!(" to {branch}")).unwrap_or_default();
            let unanswered = if self.unanswered && self.permit.is_some() { format!(" · {UNANSWERED}") } else { String::new() };
            return format!("{} · ready to push{to}{dirty}{behind}{review}{turn}{unanswered}", plural(git.ahead, "commit"));
        }
        let mut parts: Vec<String> = self.git_error().map(|_| GIT_UNREAD.to_string()).into_iter().chain(self.back_to_work()).chain(self.build_wait.map(crate::builds::board_note)).chain((!self.queued_from_you.is_empty()).then(|| format!("{} queued from you", self.queued_from_you.len()))).chain(self.side_note()).chain(self.obstacle.as_ref().filter(|_| surface == Surface::Lead).map(crate::obstacle::Shown::note)).chain(crate::tasks::rollout::note(&self.subtasks.stages)).chain(self.staged.then(|| STAGED.to_string())).chain(self.phase_note()).chain(self.ci_note()).chain(self.recover_note()).chain(self.push_note()).chain(self.landed.filter(|why| !why.waits_for_you()).and(self.landed_note())).collect();
        if git.ahead > 0 {
            parts.push(plural(git.ahead, "commit"));
        }
        if let Some(waits) = self.accept_waits() {
            parts.push(format!("{} to accept", plural(waits.count, "subtask")));
        }
        if git.uncommitted > 0 {
            parts.push(plural(git.uncommitted, "uncommitted file"));
        }
        if git.changed > git.uncommitted {
            parts.push(plural(git.changed - git.uncommitted, "untracked file"));
        }
        if git.behind > 0 {
            parts.push(format!("{} behind {}", git.behind, git.upstream.trim_start_matches("origin/")));
        }
        parts.extend(self.rules_note().filter(|_| surface == Surface::Lead));
        parts.extend(self.review_note_on(surface));
        parts.extend(self.unrecorded.clone());
        if parts.is_empty() { "nothing yet".to_string() } else { parts.join(" · ") }
    }

    pub fn to_json(&self) -> Value {
        let mut shown = self.shown_json();
        shown["staged"] = json!(self.staged);
        shown["next_for_you"] = json!(self.next_for_you());
        shown["assessment"] = json!(self.assessment.as_ref().map(crate::assessment::Word::text));
        shown["second_opinion"] = json!(self.second.as_ref().map(crate::review::SecondShown::to_json));
        shown["recipe"] = self.recipe.as_ref().map_or(Value::Null, crate::recipe::Recipe::to_json);
        shown["project"] = json!(self.project);
        shown["subtasks"] = if self.subtasks.listed() { tasks::subtasks_json(&self.subtasks) } else { Value::Null };
        shown["order"] = if self.subtasks.listed() { tasks::order_json(&self.subtasks) } else { Value::Null };
        shown["stages"] = if self.subtasks.stages.is_empty() { Value::Null } else { tasks::rollout::stages_json(&self.subtasks.stages) };
        shown["pushable"] = tasks::pushable_json(&self.subtasks);
        shown["obstacle"] = self.obstacle.as_ref().map_or(Value::Null, |obstacle| json!({ "id": obstacle.id, "state": obstacle.state.word(), "text": obstacle.text }));
        shown["parked_until"] = self.parked.map_or(Value::Null, |parked| parked.until.map_or(json!(tasks::UNPARKED), |at| json!(at)));
        shown["waits_on"] = self.waits_on.as_ref().map_or(Value::Null, |waits| waits.after.iter().map(|(address, state)| json!({ "address": address, "state": state })).collect());
        shown["blocks"] = json!(self.blocks);
        shown["test_url"] = json!(self.test_url);
        shown
    }

    fn shown_json(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title.as_deref().unwrap_or(&self.name),
            "place": self.place,
            "kind": if self.queued.is_some() { "queued" } else if self.is_task() { "task" } else { "session" },
            "after": self.queued.as_ref().map(|queued| queued.after.iter().map(|(address, state)| json!({ "address": address, "state": state })).collect::<Vec<_>>()),
            "blocked": self.queued.as_ref().and_then(|queued| queued.blocked.clone()),
            "waiting": self.waiting(),
            "group": self.group().title(),
            "phase": self.phase.as_ref().map(crate::phase::Record::to_json),
            "summary": self.summary(),
            "repo": self.repo,
            "path": self.path,
            "workspace": self.workspace,
            "agent": self.agent.as_ref().map(|agent| json!({
                "pane": agent.pane, "status": agent.status, "title": agent.title, "context": agent.context,
            })),
            "review": self.review.map(|(read, total)| json!({ "read": read, "files": total })),
            "verdict": self.verdict.as_ref().map(crate::review::Shown::to_json),
            "follows_main": self.follows,
            "bypass_permissions": self.bypass,
            "profile": self.profile,
            "push_permission": self.permit.map(|permit| match permit { crate::permit::Permit::Task => "task", crate::permit::Permit::Repo => "repo" }),
            "report": self.report.as_ref().and_then(|message| Some(json!({
                "state": message.report.as_ref()?.state, "next": message.report.as_ref()?.next, "summary": message.text, "age": messages::age(message.at),
            }))),
            "question": self.question.as_ref().and_then(|message| {
                let question = message.question.as_ref()?;
                let options: Vec<Value> = question.options.iter().enumerate().map(|(index, (label, meaning))| json!({ "label": label, "meaning": meaning, "comment": question.comment.contains(&index) })).collect();
                Some(json!({ "text": message.text, "options": options, "recommend": question.recommend, "plan": question.plan, "kept_for_user": question.waits, "answered_through_lead": question.relayed.is_some(), "age": messages::age(message.at) }))
            }),
            "ci": self.ci.as_ref().map(crate::ci::Watch::to_json),
            "recover": self.recover.as_ref().map(|record| { let mut shown = record.to_json(); shown["note"] = json!(record.note()); shown }),
            "routine": self.routine,
            "push_waits": self.push_waits.as_ref().map(|pending| pending.by.key()),
            "push_ahead": self.push_waits.as_ref().filter(|pending| pending.work == tasks::PushWork::Turn).map(|pending| pending.ahead),
            "landed": self.landed_note(),
            "ci_outside": self.ci_outside,
            "ci_dismissed": self.ci_dismissed,
            "server": self.server,
            "url": self.url,
            "worker": self.worker,
            "git": self.git.as_ref().map(|git| json!({
                "upstream": git.upstream, "ahead": git.ahead, "behind": git.behind, "changed": git.changed, "uncommitted": git.uncommitted, "rules": self.rules_shown().map(|rules| rules.key()),
            })),
        })
    }
}

// Files the task changed since it left the default branch, and how many of them the review has marked read
// (marks are "path<TAB>content hash" lines, kept per worktree by the review split).
fn review_progress(path: &Path, shas: &Shas, uncommitted: Option<&[String]>) -> Option<(usize, usize)> {
    let base = fork_point_at(path, shas).ok()?;
    let mut files: Vec<String> = match uncommitted.filter(|_| base == shas.tips.head) {
        Some(uncommitted) => uncommitted.to_vec(),
        None => git(path, &["diff", "--name-only", &base]).ok()?.lines().map(str::to_string).collect(),
    };
    files.extend(git(path, &["ls-files", "--others", "--exclude-standard"]).ok()?.lines().map(str::to_string));
    if files.is_empty() {
        return None;
    }
    let marks_dir = crate::lead::state_location().ok()?;
    let marks = fs::read_to_string(marks_dir.join(path.to_string_lossy().replace('/', "_"))).unwrap_or_default();
    let existing: Vec<&String> = files.iter().filter(|file| path.join(file).exists()).collect();
    let mut args = vec!["hash-object", "--"];
    args.extend(existing.iter().map(|file| file.as_str()));
    let hashes = if existing.is_empty() { String::new() } else { git(path, &args).unwrap_or_default() };
    let read = existing.iter().zip(hashes.lines())
        .filter(|(file, hash)| marks.lines().any(|line| line == format!("{file}\t{hash}")))
        .count();
    Some((read, files.len()))
}

const TITLES: &str = "titles";

pub(crate) fn kept_title(state: &Path, address: &str) -> Option<String> {
    crate::title::clean(None, fs::read_to_string(state.join(TITLES).join(address)).ok()?.trim(), "")
}

// A task as the board shows it, with the name or address kebbie knows it by: "Title (name)", or the name alone while it has no title.
pub fn named(state: &Path, id: &str) -> String {
    let task = peers::task_part(id);
    let address = if id.contains('@') { Some(id.to_string()) } else { None };
    let title = address.as_deref().and_then(|address| kept_title(state, address)).or_else(|| title_by_task(state, task));
    match title {
        Some(title) if !title.eq_ignore_ascii_case(task) => format!("{title} ({id})"),
        _ => id.to_string(),
    }
}

const COMMAND_WORDS: [&str; 36] = [
    "tell", "choose", "approve", "push", "land", "review", "follow", "done", "drop", "ci", "dismiss", "outside", "restart", "after", "try", "stage", "unstage",
    "accept", "accepted", "steps", "subtasks", "order", "report", "ask", "evidence", "move", "reset", "rebase", "tidy", "start", "decide", "defer", "answered", "hold", "retry", "reopen",
];

// An address right after `kebbie <subcommand>` is the command's argument, which a title in front of it would break.
fn in_command(before: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or(before);
    let Some(at) = line.rfind("kebbie ") else { return false };
    line[at + "kebbie ".len()..].split_whitespace().all(|word| COMMAND_WORDS.contains(&word) || word.starts_with('-') || word.contains('/') || word.starts_with('<') || word.starts_with('"'))
}

// Each task address in a text kebbie writes for the lead or the user, as "Title (address)" when the board shows a title for it; inside backticks or as a command's argument it stays as it is.
pub fn with_titles_in(state: &Path, text: &str) -> String {
    let address_char = |character: char| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.');
    let mut out = String::new();
    let mut copied = 0;
    for (at, _) in text.match_indices('@') {
        if at < copied {
            continue;
        }
        let start = text[..at].rfind(|character: char| !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))).map_or(0, |index| index + 1);
        let end = text[at + 1..].find(|character: char| !address_char(character)).map_or(text.len(), |index| at + 1 + index);
        let end = start.max(at + 1 + text[at + 1..end].trim_end_matches('.').len());
        if start == at || end == at + 1 || start < copied {
            continue;
        }
        let address = &text[start..end];
        let task = &text[start..at];
        let Some(title) = kept_title(state, address).filter(|title| !title.eq_ignore_ascii_case(task)) else { continue };
        let before = &text[..start];
        if before.matches('`').count() % 2 == 1 || in_command(before) || before.ends_with(&format!("{title} (")) || before.ends_with("[from ") {
            continue;
        }
        out.push_str(&text[copied..start]);
        out.push_str(&format!("{title} ({address})"));
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

pub fn with_titles(text: &str) -> String {
    match crate::lead::state_location() {
        Ok(state) => with_titles_in(&state, text),
        Err(_) => text.to_string(),
    }
}

// A bare task name finds its title when exactly one kept title belongs to a task of that name.
fn title_by_task(state: &Path, task: &str) -> Option<String> {
    let prefix = format!("{task}@");
    let mut found = fs::read_dir(state.join(TITLES)).ok()?.flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix));
    let first = found.next()?;
    if found.next().is_some() {
        return None;
    }
    kept_title(state, &first.file_name().to_string_lossy())
}

pub(crate) fn keep_title(state: &Path, address: &str, title: &str) {
    if !title.trim().is_empty() {
        let _ = crate::state::write(&state.join(TITLES).join(address), title.trim());
    }
}

pub(crate) fn forget_title(state: &Path, address: &str) {
    let _ = fs::remove_file(state.join(TITLES).join(address));
}

// Claude names its session after the first prompt; kept per task so the title outlives the session. A default title, or none yet, shows the task's name.
pub(crate) fn title_of(state: &Path, address: &str, seen: Option<&str>, repo: &str, task: &str, folder: &str) -> Option<String> {
    let file = state.join(TITLES).join(address);
    let seen = seen.and_then(|title| crate::title::clean(None, title, repo)).filter(|title| !["Claude", "Claude Code", "Codex", task, folder].iter().any(|default| title.eq_ignore_ascii_case(default)));
    let kept = kept_title(state, address);
    if let Some(seen) = seen {
        if kept.as_deref() != Some(seen.as_str()) {
            let _ = crate::state::write(&file, &seen);
        }
        return Some(seen);
    }
    kept
}

// The shas everything a task's commits show stands on, so a read keyed on them is read once until one of them moves.
#[derive(Clone, Debug)]
struct Shas {
    tips: tasks::SubtaskTips,
    local: Option<String>,
}

impl Shas {
    fn read(path: &Path, upstream: &str) -> Result<Shas> {
        let tips = git(path, &["rev-parse", &crate::repo::tracking(upstream), "HEAD"])?;
        let (upstream_sha, head) = tips.split_once('\n').ok_or_else(|| format!("git rev-parse {upstream} HEAD printed one sha"))?;
        let local = upstream.split_once('/').and_then(|(_, branch)| git(path, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).ok());
        Ok(Shas { tips: tasks::SubtaskTips { upstream: upstream_sha.to_string(), head: head.to_string() }, local })
    }
}

// The task's own commits start where it left the default branch, local or remote, whichever is newer; local commits not pushed yet are not the task's.
pub fn fork_point(path: &Path, upstream: &str) -> Result<String> {
    fork_point_at(path, &Shas::read(path, upstream)?)
}

fn fork_point_at(path: &Path, shas: &Shas) -> Result<String> {
    let mut args = vec!["merge-base", shas.tips.head.as_str(), shas.tips.upstream.as_str()];
    args.extend(shas.local.as_deref());
    crate::repo::git_fixed(path, &args)
}

// The task's commits not yet on the default branch, so one pushed rebased elsewhere stops counting before its Claude rebases, from the fork point.
// Ahead, behind, changed and the uncommitted files; a worktree git cannot read fails here alone, so its row shows the error and the rest of the board reads on.
fn git_counts(path: &Path, shas: &Shas) -> Result<(usize, usize, usize, Vec<String>)> {
    let (_, behind) = crate::repo::ahead_behind_at(path, &shas.tips.head, &shas.tips.upstream)?;
    Ok((own_commits_at(path, shas)?, behind, changed_count(path)?, uncommitted(path)?))
}

fn own_commits(path: &Path, upstream: &str) -> Result<usize> {
    own_commits_at(path, &Shas::read(path, upstream)?)
}

fn own_commits_at(path: &Path, shas: &Shas) -> Result<usize> {
    let open = tasks::open_commits_at(path, &shas.tips)?;
    let Ok(base) = fork_point_at(path, shas) else { return Ok(open.len()) };
    let own = crate::repo::git_fixed(path, &["rev-list", &format!("{base}..{}", shas.tips.head)])?;
    Ok(open.iter().filter(|commit| own.lines().any(|sha| sha == commit.sha)).count())
}

fn built(path: &Path, shas: &Shas) -> Built {
    let Ok(base) = fork_point_at(path, shas) else { return Built::default() };
    let head = shas.tips.head.as_str();
    let files = crate::repo::git_fixed(path, &["diff", "--name-only", &base, head]).map(|out| out.lines().map(str::to_string).collect()).unwrap_or_default();
    let first_at = crate::repo::git_fixed(path, &["log", "--reverse", "--format=%ct", &format!("{base}..{head}")]).ok().and_then(|out| out.lines().next()?.trim().parse().ok());
    Built { files, first_at }
}

// What a ready report stands on: commits of the task's own and no tracked file left uncommitted.
pub(crate) fn committed_at(path: &Path) -> bool {
    let Ok(upstream) = crate::repo::main_checkout(path).and_then(|repo| default_branch(&repo)) else { return false };
    own_commits(path, &upstream).is_ok_and(|ahead| ahead > 0) && uncommitted(path).is_ok_and(|files| files.is_empty())
}

// Where a push of the repo's rule goes, read once per refresh; a rule kebbie cannot resolve, or one a command answers, shows as its template.
fn push_to(repo: &Path, upstream: &str, rule: &crate::push_target::Rule, task: &str) -> String {
    match rule.source {
        crate::push_target::Source::Command(_) => rule.branch.replace(crate::config::TASK_PLACE, task),
        _ => crate::push_target::resolve(repo, upstream, rule, &rule.branch, task).map_or_else(|_| rule.branch.replace(crate::config::TASK_PLACE, task), |target| target.branch),
    }
}

pub fn plural(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

fn agent_from(value: &Value) -> Agent {
    let shown = value["display_agent"].as_str().or(value["terminal_title_stripped"].as_str());
    let kind = crate::agent::Agent::of(value).unwrap_or(crate::agent::Agent::Claude);
    let title = shown.and_then(|shown| crate::title::clean(Some(kind), shown, "")).unwrap_or_else(|| kind.name().to_string());
    let status = value["agent_status"].as_str().unwrap_or("unknown").to_string();
    let answer = value[crate::agent::codex::ASKS_KEY].as_str().map_or_else(|| answer_in_space(kind), |asks| format!("answer {} in its Space: it asks {asks}", kind.name()));
    Agent { pane: value["pane_id"].as_str().unwrap_or_default().to_string(), status, title, context: value["tokens"]["ctx"].as_str().map(str::to_string), answer, kind }
}

pub struct Checkout {
    pub name: String,
    pub changed: usize,
    pub free_slots: usize,
    pub busy_slots: usize,
}

impl Checkout {
    pub fn to_json(&self) -> Value {
        json!({ "repo": self.name, "changed": self.changed, "free_worktrees": self.free_slots, "busy_worktrees": self.busy_slots })
    }
}

// Repos open in herdr and repos with a worktree pool on disk, once each however their paths are spelled.
pub(crate) fn known_repos(workspaces: &[Value], pooled: Vec<PathBuf>) -> BTreeSet<PathBuf> {
    workspaces.iter().filter_map(|workspace| workspace["worktree"]["repo_root"].as_str()).map(PathBuf::from).chain(pooled)
        .map(|repo| repo.canonicalize().unwrap_or(repo)).collect()
}

// The main checkout of a repo kebbie knows: leftover uncommitted files there, and its worktree pool.
fn checkout_of(repo: &Path, pool: &[tasks::Slot]) -> Option<Checkout> {
    Some(Checkout {
        name: name_of(repo),
        changed: changed_count(repo).ok()?,
        free_slots: pool.iter().filter(|slot| slot.free).count(),
        busy_slots: pool.iter().filter(|slot| !slot.free).count(),
    })
}

// Every task in a pooled worktree of a repo kebbie knows, then every other Claude session, sorted by what they need.
pub fn running_url(repo: &Path, worktree: &Path) -> Option<String> {
    let settings = crate::config::resolve(Some(repo)).ok()?.settings;
    crate::config::dev_url(settings.dev_url.value.as_deref(), repo, worktree)
}

fn held_messages(log: &[Message], address: &str) -> usize {
    log.iter().filter(|message| message.held && message.to == address && !matches!(message.kind.as_deref(), Some(messages::NOTICE_KIND | messages::QUEUED_KIND))).count()
}

pub(crate) fn queued_from_you(log: &[Message], address: &str) -> Vec<Message> {
    log.iter().filter(|message| message.held && message.to == address && message.kind.as_deref() == Some(messages::QUEUED_KIND)).cloned().collect()
}

// What this task asked the user since it last started, answered or not, so a link a question carried stays among the row's links.
pub(crate) fn asked_since_start(log: &[Message], address: &str) -> String {
    let start = log.iter().rposition(|message| message.ended && message.to == address).map_or(0, |at| at + 1);
    log[start..].iter().filter(|message| message.from == address && message.question.is_some()).map(|message| message.text.as_str()).collect::<Vec<_>>().join("\n")
}

// Messages that wait because the task's input box holds the user's own text: the row says what clears the way.
pub(crate) fn held_by_draft(log: &[Message], task: &str, address: &str) -> Option<String> {
    let held: Vec<&Message> = log.iter().filter(|message| message.held && message.to == address && message.kind.as_deref() != Some(messages::NOTICE_KIND)).collect();
    let (waiting, draft) = (held.len(), held.iter().any(|message| message.why.as_deref() == Some(messages::DRAFT_HOLD)));
    draft.then(|| format!("clear the draft in its input box, or kebbie tell --force {task} \"<text>\" ({} held)", plural(waiting, "message")))
}

const PUSH_STALLS_AFTER: u64 = 600;

// The line names the push in front by its task and a task that goes out first by its address; the row shows their titles, and what the one it waits for waits for itself.
fn name_push_fronts(items: &mut [Item]) {
    let titles: Vec<(Option<PathBuf>, String, String)> = items.iter().map(|item| (item.repo.clone(), item.name.clone(), item.titled())).collect();
    let open: Vec<(String, Option<PathBuf>, String, String)> = items.iter().filter(|item| item.git.is_some()).map(|item| (peers::address(&item.name, &item.place), item.repo.clone(), item.title.clone().unwrap_or_else(|| item.name.clone()), item.waits_itself())).collect();
    for item in items.iter_mut() {
        let repo = item.repo.clone();
        let Some(pending) = item.push_waits.as_mut() else { continue };
        if let Some(tasks::PushHeld::First(first)) = pending.held.as_mut() {
            for one in first {
                if let Some((_, other, title, waits)) = open.iter().find(|(address, ..)| *address == one.address) {
                    one.title = Some(if *other == repo { title.clone() } else { format!("{title} in {}", other.as_deref().map(name_of).unwrap_or_default()) });
                    one.waits = Some(waits.clone());
                }
            }
        }
        let red = match pending.held.as_mut() {
            Some(tasks::PushHeld::Red(red)) => Some(red),
            _ => None,
        };
        for named in pending.after.as_mut().into_iter().chain(red) {
            if let Some((_, _, title)) = titles.iter().find(|(other, name, _)| *other == repo && name == named) {
                *named = title.clone();
            }
        }
    }
}

// Only a read of every pool knows which tasks are gone.
fn sweep_phases(state: &Path, items: &[Item], every_pool_read: bool, began: u64) {
    if every_pool_read {
        let live: Vec<String> = items.iter().filter_map(|item| Some(peers::address(&item.name, &name_of(item.repo.as_deref()?)))).collect();
        crate::phase::sweep(state, &live, began);
    }
}

fn configured_profile_of(repo: &Path) -> Option<String> {
    crate::config::resolve(Some(repo)).ok().and_then(|config| config.settings.profile.value)
}

pub fn gather() -> Result<Vec<Item>> {
    let workspaces = herdr::workspaces()?;
    let agents = herdr::agents()?;
    Ok(gather_in(&workspaces, agents, known_repos(&workspaces, pooled_checkouts()), crate::lead::state_dir().ok(), false).0)
}

// The tasks and the main checkouts in one read, each repo's worktrees listed once for both.
pub fn gather_with_checkouts() -> Result<(Vec<Item>, Vec<Checkout>)> {
    let workspaces = herdr::workspaces()?;
    let agents = herdr::agents()?;
    Ok(gather_in(&workspaces, agents, known_repos(&workspaces, pooled_checkouts()), crate::lead::state_dir().ok(), true))
}

fn gather_in(workspaces: &[Value], agents: Vec<Value>, repos: BTreeSet<PathBuf>, state: Option<PathBuf>, with_checkouts: bool) -> (Vec<Item>, Vec<Checkout>) {
    let agents: Vec<Value> = agents.into_iter().filter(|agent| crate::agent::Agent::of(agent).is_some()).collect();
    let label_of = |id: &str| {
        workspaces.iter().find(|workspace| workspace["workspace_id"] == id)
            .and_then(|workspace| workspace["label"].as_str()).unwrap_or(id).to_string()
    };
    let workspace_at = |path: &PathBuf| {
        workspaces.iter().find(|workspace| workspace["worktree"]["checkout_path"].as_str() == path.to_str())
            .and_then(|workspace| workspace["workspace_id"].as_str()).map(str::to_string)
    };

    let began = messages::now();
    let log = messages::load();
    let side = crate::lead::state_location().map(|dir| crate::side::load_in(&dir)).unwrap_or_default();
    let reports = messages::latest_reports(&log);
    let questions = crate::questions::open_now(&log);
    let mut items = Vec::new();
    let mut task_workspaces = BTreeSet::new();
    let mut every_pool_read = true;
    let mut configured_profiles = BTreeMap::new();
    let mut checkouts = Vec::new();
    for repo in &repos {
        let pool = if with_checkouts { slots(repo) } else { tasks::task_slots(repo) };
        if with_checkouts && let Ok(pool) = &pool {
            checkouts.extend(checkout_of(repo, pool));
        }
        let (Ok(upstream), Ok(pool)) = (default_branch(repo), pool) else {
            every_pool_read = false;
            continue;
        };
        let tips = crate::repo::branch_tips(repo, &upstream).ok();
        let config = crate::config::resolve(Some(repo)).ok();
        let steps_on = config.as_ref().is_some_and(|config| config.settings.steps.value);
        let rule = config.as_ref().and_then(|config| crate::push_target::Rule::of(&config.settings));
        let shared_to = rule.as_ref().filter(|rule| !rule.branch.contains(crate::config::TASK_PLACE)).map(|rule| push_to(repo, &upstream, rule, ""));
        let configured_profile = config.and_then(|config| config.settings.profile.value);
        configured_profiles.insert(repo.clone(), configured_profile.clone());
        let upstream_sha = tips.as_ref().filter(|_| steps_on).map(|(sha, _)| sha.clone());
        let accept_required = tasks::accept_required(repo);
        for slot in pool {
            let Some(task) = slot.task else { continue };
            let workspace = workspace_at(&slot.path);
            if let Some(id) = &workspace {
                task_workspaces.insert(id.clone());
            }
            let address = peers::address(&task, &name_of(repo));
            let agent = workspace.as_ref()
                .and_then(|id| agents.iter().find(|agent| agent["workspace_id"].as_str() == Some(id.as_str())))
                .map(|agent| agent_from(&crate::agent::codex::read_question(agent, &address)));
            let agent_title = agent.as_ref().map(|agent| agent.title.clone());
            let working = agent.as_ref().is_some_and(|agent| agent.status == "working");
            let shas = match (&tips, &slot.head) {
                (Some((upstream_sha, local)), Some(head)) => Ok(Shas { tips: tasks::SubtaskTips { upstream: upstream_sha.clone(), head: head.clone() }, local: local.clone() }),
                _ => Shas::read(&slot.path, &upstream),
            };
            let counts = shas.as_ref().map_err(String::clone).and_then(|shas| git_counts(&slot.path, shas));
            let read_files = counts.as_ref().ok().map(|(_, _, _, files)| files.clone());
            let ((ahead, behind, changed, uncommitted_files), error) = match counts {
                Ok(counts) => (counts, None),
                Err(error) => ((0, 0, 0, Vec::new()), Some(error)),
            };
            let shas = shas.ok();
            let uncommitted = uncommitted_files.len();
            let approved_by = if ahead > 0 { shas.as_ref().and_then(|shas| tasks::approved_at(&slot.path, &shas.tips, &address)) } else { None };
            let approved = approved_by.is_some();
            let head = shas.as_ref().map(|shas| shas.tips.head.clone());
            let tokens = workspace.as_ref().and_then(|id| herdr::workspace_tokens(id).ok()).unwrap_or_default();
            let server = tokens["server"].is_string();
            let steps = match (state.as_deref(), &upstream_sha, &head) {
                (Some(state), Some(upstream), Some(head)) => tasks::subtasks_read(state, &slot.path, &address, &tasks::SubtaskTips { upstream: upstream.clone(), head: head.clone() }, working),
                _ => tasks::Subtasks::default(),
            };
            let counted = error.is_none();
            let mut item = Item {
                review: shas.as_ref().and_then(|shas| review_progress(&slot.path, shas, read_files.as_deref())),
                verdict: shas.as_ref().and_then(|shas| crate::review::shown_at(&address, &slot.path, &shas.tips)),
                second: shas.as_ref().and_then(|shas| crate::review::second_shown(&address, &slot.path, &shas.tips)),
                rules: state.as_deref().zip(shas.as_ref()).and_then(|(state, shas)| crate::rules_check::shown(state, &address, &slot.path, &shas.tips)),
                permit: crate::permit::of(&address, &name_of(repo)),
                follows: tasks::follows(&address),
                bypass: tasks::bypasses(&address),
                profile: Some(crate::profiles::chosen(None, tasks::profile_of(&address).as_deref(), configured_profile.as_deref()).to_string()),
                server,
                worker: tokens["worker"].is_string(),
                url: if server { running_url(repo, &slot.path) } else { None },
                test_url: state.as_deref().and_then(|state| crate::test_url::load(state, &address)),
                place: name_of(repo),
                repo: Some(repo.clone()),
                path: Some(slot.path.clone()),
                workspace,
                agent,
                git: Some(Git { upstream: upstream.clone(), ahead, behind, changed, uncommitted, approved, approved_by, head, error, uncommitted_files, push_to: shared_to.clone().or_else(|| rule.as_ref().map(|rule| push_to(repo, &upstream, rule, &task))), made_nothing: ahead == 0 && changed > 0 && tasks::made_nothing(&slot.path, &upstream) }),
                report: reports.get(&address).map(|report| messages::shown_report(&log, report)),
                question: questions.iter().find(|question| question.from == address).or_else(|| questions.iter().find(|question| crate::questions::kebbies_about(question, &address))).map(|question| (*question).clone()),
                unanswered: crate::questions::push_waits_on(&log, &address).is_some(),
                asked: asked_since_start(&log, &address),
                ci: state.as_deref().and_then(|state| crate::ci::load(state, &address)),
                recover: state.as_deref().and_then(|state| crate::recover::load(state, &address)),
                routine: state.as_deref().and_then(|state| crate::routines::run_of(state, &address)).map(|(id, _)| id),
                push_waits: state.as_deref().and_then(|state| tasks::pending_push_in(state, &address, &log)),
                out_but_for_a_check: counted && state.as_deref().is_some_and(|state| tasks::out_but_for_a_check(state, &address, ahead)),
                queued: None,
                held_by_draft: held_by_draft(&log, &task, &address),
                held_messages: held_messages(&log, &address),
                queued_from_you: queued_from_you(&log, &address),
                side_answers: crate::side::yours_from(side.clone(), Some(&address), began),
                unsent_start: state.as_deref().is_some_and(|state| crate::typing::unsent_in(state, &address).is_some()),
                landed: state.as_deref().and_then(|state| tasks::landed_mark(state, &address, &slot.path)),
                ci_outside: state.as_deref().and_then(|state| tasks::ci_outside_reason(state, &address)),
                check: state.as_deref().filter(|state| crate::verify_after::waiting(state, &address)).and_then(|state| crate::verify_after::load(state, &address)),
                ci_dismissed: state.as_deref().map(|state| tasks::ci_dismissed(state, &address)).unwrap_or_default(),
                unrecorded: state.as_deref().and_then(|state| crate::evidence::unrecorded_for(state, &address, repo)),
                push_left: state.as_deref().and_then(|state| tasks::push_left(state, &address)),
                left_times: state.as_deref().map_or(0, |state| tasks::push_left_count(state, &address)),
                push_stopped: state.as_deref().and_then(|state| tasks::push_stopped(state, &address)),
                push_spent: state.as_deref().zip(reports.get(&address)).is_some_and(|(state, report)| tasks::push_spent(state, &address, &report.id)),
                staged: state.as_deref().is_some_and(|state| tasks::staged(state, repo, &address)),
                subtasks: steps,
                to_accept: state.as_deref().filter(|_| accept_required && ahead > 0).zip(shas.as_ref()).and_then(|(state, shas)| tasks::unaccepted_at(state, &address, &slot.path, &shas.tips)),
                parked: state.as_deref().and_then(|state| tasks::park_of(state, &address, began)),
                assessment: state.as_deref().and_then(|state| crate::assessment::word_in(state, &address)),
                assessing: state.as_deref().is_some_and(|state| crate::assessment::holds_push(state, &address)),
                recipe: state.as_deref().and_then(|state| crate::recipe::load(state, &address)),
                project: state.as_deref().and_then(|state| crate::projects::member_of(state, &address)),
                obstacle: state.as_deref().and_then(|state| crate::obstacle::shown_in(state, &address)),
                built: match shas.as_ref().filter(|_| ahead > 0) { Some(shas) => built(&slot.path, shas), None => Built::default() },
                build_wait: state.as_deref().and_then(|_| crate::builds::place(&address)),
                waits_on: None,
                blocks: Vec::new(),
                mock: None,
                discussion: None,
                phase: None,
                title: state.as_deref().and_then(|state| title_of(state, &address, agent_title.as_deref(), &name_of(repo), &task, &name_of(&slot.path))),
                name: task,
            };
            item.phase = Some(match state.as_deref() {
                Some(state) => crate::phase::current(state, &address, || item.derive_legacy()),
                None => crate::phase::Record { phase: item.derive_legacy(), since: messages::now(), by: "migration".to_string(), from: None },
            });
            item.discussion = state.as_deref().and_then(|state| crate::discussion::load_in(state, &address));
            item.mock = state.as_deref().zip(item.question.as_ref().filter(|question| question.question.as_ref().is_some_and(|asked| asked.mock.is_some()))).and_then(|(state, question)| crate::mock::load(state, &question.id));
            item.drop_settled_confirmation();
            item.push_spent &= item.reported_ready();
            item.settle_orphaned_push();
            items.push(item);
        }
    }
    if let Some(state) = state.as_deref() {
        sweep_phases(state, &items, every_pool_read, began);
    }
    if let Some(state) = state.as_deref() {
        let queued: Vec<Item> = tasks::waits_shown(state, &items).into_iter()
            .map(|shown| {
                let configured = configured_profiles.get(&shown.wait.repo).cloned().unwrap_or_else(|| configured_profile_of(&shown.wait.repo));
                Item::queued_from(shown, configured.as_deref())
            })
            .map(|item| { let address = peers::address(&item.name, &item.place); Item { recipe: crate::recipe::load(state, &address), project: crate::projects::member_of(state, &address), ..item } }).collect();
        items.extend(queued);
        tasks::mark_waits(state, &log, &mut items);
    }
    name_push_fronts(&mut items);
    for agent in &agents {
        let workspace = agent["workspace_id"].as_str().unwrap_or_default().to_string();
        let label = label_of(&workspace);
        if task_workspaces.contains(&workspace) || label == LEAD_LABEL {
            continue;
        }
        let agent = agent_from(agent);
        items.push(Item {
            review: None,
            verdict: None,
            second: None,
            rules: None,
            permit: None,
            follows: false,
            bypass: false,
            profile: None,
            server: false,
            worker: false,
            url: None,
            test_url: None,
            name: agent.title.clone(),
            title: None,
            place: label,
            repo: None,
            path: None,
            workspace: Some(workspace),
            agent: Some(agent),
            git: None,
            report: None,
            question: None,
            unanswered: false,
            asked: String::new(),
            ci: None,
            recover: None,
            routine: None,
            push_waits: None,
            out_but_for_a_check: false,
            queued: None,
            held_by_draft: None,
            held_messages: 0,
            queued_from_you: Vec::new(),
            side_answers: Vec::new(),
            unsent_start: false,
            phase: None,
            landed: None,
            ci_outside: None,
            check: None,
            ci_dismissed: Vec::new(),
            unrecorded: None,
            push_left: None,
            left_times: 0,
            push_stopped: None,
            push_spent: false,
            staged: false,
            subtasks: tasks::Subtasks::default(),
            to_accept: None,
            parked: None,
            assessment: None, assessing: false,
            recipe: None,
            project: None,
            obstacle: None,
            built: Built::default(),
            build_wait: None,
            waits_on: None,
            blocks: Vec::new(),
            mock: None,
            discussion: None,
        });
    }
    // A task's halves in different repos sit together within a group, after what needs you most.
    items.sort_by(|one, other| (!one.is_task(), one.group(), one.urgency(), &one.name).cmp(&(!other.is_task(), other.group(), other.urgency(), &other.name)));
    (items, checkouts)
}

pub fn text() -> Result<String> {
    let items = gather()?;
    if items.is_empty() {
        return Ok("Nothing running.".to_string());
    }
    let mut lines = Vec::new();
    let mut group = None;
    let mut tasks = true;
    for item in &items {
        if tasks && !item.is_task() {
            tasks = false;
            group = None;
            lines.push("\n— other Claude sessions —".to_string());
        }
        if group != Some(item.group()) {
            group = Some(item.group());
            lines.push(format!("\n{}", item.group().title()));
        }
        let halves: Vec<&str> = items.iter().filter(|other| other.is_task() && other.name == item.name && other.place != item.place).map(|other| other.place.as_str()).collect();
        let place = if halves.is_empty() || !item.is_task() { item.place.clone() } else { format!("{}, same task in {}", item.place, halves.join(", ")) };
        lines.push(format!("  {}  ({place})\n    {}", item.name, item.summary()));
        if let Some(report) = &item.report {
            lines.push(format!("    {} ({})", report.text, crate::messages::age(report.at)));
        }
        if let Some(next) = item.next_for_you() {
            lines.push(format!("    you: {next}"));
        }
        if let Some(question) = &item.question {
            lines.push(format!("    {}", crate::questions::text(question).replace('\n', "\n    ")));
        }
    }
    Ok(lines.join("\n").trim_start().to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::messages::Report;
    use crate::phase::Event;

    #[test]
    fn messages_name_a_task_by_its_title_with_the_name_kebbie_knows_it_by() {
        let state = crate::sh::test_dir("status-titles");
        keep_title(&state, "analytics-session-id@app", "Session ids in analytics");
        keep_title(&state, "same@app", "same");
        let titled = |text: &str| with_titles_in(&state, text);
        assert_eq!(titled("CI failed for analytics-session-id@app (abc1234): CI · test."), "CI failed for Session ids in analytics (analytics-session-id@app) (abc1234): CI · test.");
        assert_eq!(titled("analytics-session-id@app landed on main."), "Session ids in analytics (analytics-session-id@app) landed on main.", "a sentence's final dot is not the address's");
        assert_eq!(titled("kebbie rebased analytics-session-id@app onto origin/main"), "kebbie rebased Session ids in analytics (analytics-session-id@app) onto origin/main");
        for kept in ["answer with kebbie choose analytics-session-id@app 2", "kebbie tell analytics-session-id@app which commit", "run `kebbie review analytics-session-id@app`", "billing@app has no title", "mail ada@example.com", "same@app is its own title", "[from analytics-session-id@app] ready"] {
            assert_eq!(titled(kept), kept, "a command's argument, a quote, an untitled task or an address that is no task stays as it is");
        }
        let once = titled("analytics-session-id@app is ready");
        assert_eq!(titled(&once), once, "a text already titled is not titled twice");
        assert_eq!(named(&state, "analytics-session-id@app"), "Session ids in analytics (analytics-session-id@app)");
        assert_eq!(named(&state, "analytics-session-id"), "Session ids in analytics (analytics-session-id)", "a bare name finds the one task of that name");
        assert_eq!(named(&state, "billing"), "billing");
        keep_title(&state, "analytics-session-id@web", "Another half");
        assert_eq!(named(&state, "analytics-session-id"), "analytics-session-id", "a name two repos share stays a name");
        std::fs::remove_dir_all(state).unwrap();
        let global = crate::lead::state_location().unwrap();
        keep_title(&global, "zz-titled@app", "Titled one");
        let reported = crate::messages::fold(r#"{"id":"1","at":1,"from":"zz-titled@app","to":"lead","text":"done","state":"logged","report":{"state":"ready","next":"nothing"}}"#);
        assert_eq!(crate::messages::report_line(&reported[0]), "- Titled one (zz-titled@app) (ready): done — you: nothing", "the lead's report digest");
        assert_eq!(crate::notice::Notice::new(crate::notice::Tone::Done, "Pushed").detail("task", "zz-titled@app").details[0].1, "Titled one (zz-titled@app)");
        let _ = std::fs::remove_file(global.join(TITLES).join("zz-titled@app"));
        for source in [include_str!("messages/lead.rs"), include_str!("notify.rs"), include_str!("notice.rs")] {
            assert!(source.contains("with_titles"), "lead messages, desktop notices and kebbie's notices all name tasks the board's way");
        }
    }

    pub(crate) fn gathered(repo: &Path, state: &Path) -> Vec<Item> {
        gather_in(&[], Vec::new(), BTreeSet::from([repo.to_path_buf()]), Some(state.to_path_buf()), false).0
    }

    pub(crate) fn task(status: Option<&str>, report: Option<&str>, ahead: usize) -> Item {
        let mut item = Item {
            review: None, verdict: None, second: None, rules: None, permit: None, follows: false, bypass: false, profile: Some(crate::profiles::TASK.to_string()), server: false, worker: false, url: None, test_url: None, name: "billing".to_string(), title: None, place: "web".to_string(), repo: None, path: None, workspace: None,
            agent: status.map(|status| Agent { pane: "w1:p1".to_string(), status: status.to_string(), title: String::new(), context: None, answer: answer_in_space(crate::agent::Agent::Claude), kind: crate::agent::Agent::Claude }),
            git: Some(Git { upstream: "origin/main".to_string(), ahead, behind: 0, changed: 0, uncommitted: 0, approved: true, approved_by: None, head: None, error: None, uncommitted_files: Vec::new(), push_to: None, made_nothing: false }),
            report: report.map(|state| Message {
                id: "1".to_string(), at: 0, from: "billing@web".to_string(), to: LEAD_LABEL.to_string(), text: "plan written".to_string(), held: false,
                report: Some(Report { state: state.to_string(), next: "nothing".to_string(), head: None, after: Vec::new() }), ended: false, question: None, about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
            }),
            question: None,
            unanswered: false,
            asked: String::new(),
            ci: None,
            recover: None,
            routine: None,
            push_waits: None,
            out_but_for_a_check: false,
            queued: None,
            held_by_draft: None,
            held_messages: 0,
            queued_from_you: Vec::new(),
            side_answers: Vec::new(),
            unsent_start: false,
            phase: None,
            landed: None,
            ci_outside: None,
            check: None,
            ci_dismissed: Vec::new(),
            unrecorded: None,
            push_left: None,
            left_times: 0,
            push_stopped: None,
            push_spent: false,
            staged: false,
            subtasks: tasks::Subtasks::default(),
            to_accept: None,
            parked: None,
            assessment: None, assessing: false,
            recipe: None,
            project: None,
            obstacle: None,
            built: Built::default(),
            build_wait: None,
            waits_on: None,
            blocks: Vec::new(),
            mock: None,
            discussion: None,
        };
        rederive(&mut item);
        item
    }

    #[test]
    fn a_parked_task_leaves_every_group_and_says_when_it_comes_back() {
        let mut item = task(Some("blocked"), Some("needs-you"), 1);
        assert_eq!(item.group(), Group::NeedsYou);
        item.parked = Some(tasks::Parked { until: Some(1_900_000_000) });
        assert_eq!((item.group(), item.wanted("g"), item.urgency()), (Group::Parked, None, 0), "a prompt on its screen keeps it parked and asks nothing");
        assert!(!Group::ALL.contains(&Group::Parked) && Group::Parked.title() == "PARKED", "it is no group board.groups orders");
        assert_eq!(item.to_json()["parked_until"], json!(1_900_000_000));
        item.parked = Some(tasks::Parked { until: None });
        assert_eq!((item.to_json()["parked_until"].clone(), item.to_json()["group"].clone()), (json!("unparked"), json!("PARKED")));
        item.parked = None;
        assert_eq!((item.to_json()["parked_until"].clone(), item.group()), (Value::Null, Group::NeedsYou));
    }

    pub(crate) fn in_phase(item: &mut Item, phase: Phase) {
        item.phase = Some(crate::phase::Record { phase, since: 0, by: "test".to_string(), from: None });
    }

    // As migration reads a task the first time; a test that changes a signal and wants it read again says so.
    pub(crate) fn rederive(item: &mut Item) {
        let phase = item.derive_legacy();
        in_phase(item, phase);
    }

    pub(crate) fn moved(item: &mut Item, event: &crate::phase::Event) {
        if let Some(phase) = crate::phase::next(item.phase(), event) {
            in_phase(item, phase);
        }
    }

    #[test]
    fn a_repo_counts_once_whether_herdr_has_it_open_or_only_its_pool_is_on_disk() {
        let dir = std::env::temp_dir().join(format!("kebbie-known-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shop")).unwrap();
        std::fs::create_dir_all(dir.join("blog")).unwrap();
        let shop = dir.join("shop").canonicalize().unwrap();
        let workspaces = [json!({ "worktree": { "repo_root": dir.join("shop") } }), json!({ "label": "lead" })];
        let known = known_repos(&workspaces, vec![dir.join("./shop"), dir.join("blog")]);
        assert_eq!(known.into_iter().collect::<Vec<_>>(), [dir.join("blog").canonicalize().unwrap(), shop]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_task_without_its_space_or_its_claude_says_so() {
        let mut item = task(None, None, 1);
        in_phase(&mut item, Phase::Working);
        item.git.as_mut().unwrap().changed = 3;
        item.git.as_mut().unwrap().uncommitted = 2;
        assert_eq!(item.summary(), "no Space · 1 commit · 2 uncommitted files · 1 untracked file");
        item.workspace = Some("w1".to_string());
        assert_eq!(item.summary(), "no agent · 1 commit · 2 uncommitted files · 1 untracked file");
        item.agent = task(Some("idle"), None, 0).agent;
        assert_eq!(item.summary(), "1 commit · 2 uncommitted files · 1 untracked file");
        assert_eq!(task(None, None, 0).summary(), "no Space · nothing yet");
    }

    #[test]
    fn a_side_answer_waiting_to_be_brought_back_shows_on_the_row() {
        let mut item = task(Some("working"), None, 0);
        in_phase(&mut item, Phase::Working);
        let asked = |answer: Option<&str>| crate::side::Asked { id: "s".to_string(), at: 1, from: "you".to_string(), to: "billing@web".to_string(), question: "why?".to_string(), answer: answer.map(str::to_string), failed: None, brought: false, dropped: false };
        item.side_answers = vec![asked(None)];
        assert_eq!(item.summary(), "side question being answered");
        item.side_answers = vec![asked(Some("because")), asked(None)];
        assert_eq!(item.summary(), "1 side answer");
        item.side_answers = vec![asked(Some("because")), asked(Some("so"))];
        assert_eq!(item.summary(), "2 side answers");
    }

    #[test]
    fn your_queued_messages_show_on_the_row_and_are_not_counted_as_held() {
        let mut item = task(Some("working"), None, 0);
        in_phase(&mut item, Phase::Working);
        let queued = |id: &str| json!({ "id": id, "at": 1, "from": "you", "to": "billing@web", "text": "use totals", "state": "held", "kind": messages::QUEUED_KIND, "why": messages::TURN_HOLD });
        let log = messages::fold(&[queued("q1"), queued("q2"), json!({ "id": "m1", "at": 2, "from": "lead", "to": "billing@web", "text": "x", "state": "held" })].iter().map(Value::to_string).collect::<Vec<_>>().join("\n"));
        item.queued_from_you = queued_from_you(&log, "billing@web");
        assert_eq!(item.summary(), "2 queued from you");
        assert_eq!(held_messages(&log, "billing@web"), 1, "the user's own queued word is not a held message waiting behind a question");
    }

    #[test]
    fn a_task_from_before_phases_takes_once_the_phase_its_signals_showed() {
        let derived = |status, report, ahead| task(status, report, ahead).phase().cloned().unwrap();
        assert_eq!(derived(Some("idle"), Some("needs-you"), 0), Phase::NeedsYou(Why::Report));
        assert_eq!(derived(Some("idle"), Some("ready"), 0), Phase::NeedsYou(Why::NothingToPush));
        assert_eq!(derived(Some("done"), Some("ready"), 2), Phase::Ready { head: None });
        assert_eq!(derived(Some("done"), Some("working"), 0), Phase::Working);
        assert_eq!(derived(Some("idle"), Some("blocked"), 0), Phase::Idle);
        assert_eq!(derived(None, Some("needs-you"), 0), Phase::NeedsYou(Why::Report));
        assert_eq!(derived(Some("done"), None, 0), Phase::NeedsYou(Why::Unreported));
        assert_eq!(derived(Some("working"), None, 0), Phase::Working);
        assert_eq!(derived(Some("idle"), None, 1), Phase::Ready { head: None });
        assert_eq!(derived(Some("idle"), None, 0), Phase::Idle);
        let mut pushing = task(Some("idle"), Some("ready"), 1);
        pushing.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work: tasks::PushWork::Tests, at: 5, ahead: 0, after: None, held: None });
        rederive(&mut pushing);
        assert_eq!(pushing.phase(), Some(&Phase::Pushing { ahead: 0 }));
        let mut pushed = task(Some("idle"), Some("ready"), 0);
        pushed.ci = Some(watched(crate::ci::State::Running, true));
        rederive(&mut pushed);
        assert_eq!(pushed.phase(), Some(&Phase::CiRunning { sha: "abcdef0".to_string() }));
        pushed.ci = Some(watched(crate::ci::State::Failed { at: 20, what: "CI · test".to_string(), url: String::new() }, true));
        rederive(&mut pushed);
        assert_eq!(pushed.phase(), Some(&Phase::CiRed { sha: "abcdef0".to_string() }));
        pushed.report.as_mut().unwrap().at = 30;
        rederive(&mut pushed);
        assert_eq!(pushed.phase(), Some(&Phase::NeedsYou(Why::NothingToPush)), "a report after the failure decided");
        let mut stopped = task(Some("idle"), Some("working"), 0);
        stopped.recover = Some(stopped_by(crate::recover::Kind::Stuck));
        rederive(&mut stopped);
        assert_eq!(stopped.phase(), Some(&Phase::NeedsYou(Why::Stopped)));
        let mut ready = task(Some("idle"), Some("ready"), 2);
        for status in ["working", "done", "unknown"] {
            assert_eq!(at(&mut ready, Some(status)), Group::ReadyToPush, "once derived, herdr never moves it: {status}");
        }
    }

    #[test]
    fn a_ready_task_waiting_only_on_the_lead_shows_under_ready_to_push_marked() {
        let mut ready = task(Some("idle"), Some("ready"), 2);
        ready.git.as_mut().unwrap().approved = false;
        ready.rules = Some(crate::rules_check::Shown::Lead);
        assert!(ready.group() == Group::ReadyToPush, "a finished task waiting only on the lead is no question for the user");
        assert_eq!(ready.summary(), "2 commits · ready to push · lead checking project rules");
        let mut quiet = task(Some("idle"), None, 2);
        quiet.git.as_mut().unwrap().approved = false;
        rederive(&mut quiet);
        assert!(quiet.group() == Group::Idle);
        assert!(!quiet.summary().contains("rules"), "a commit form checked in code leaves nothing to say of the rules: {}", quiet.summary());
        let mut empty = task(Some("idle"), Some("ready"), 0);
        empty.report.as_mut().unwrap().report.as_mut().unwrap().next = "read the findings".to_string();
        assert!(empty.group() == Group::NeedsYou, "ready with nothing committed is no push");
        let mut working = task(Some("working"), Some("ready"), 2);
        working.git.as_mut().unwrap().approved = false;
        assert!(!working.summary().contains(CHECKING), "the lead checks only once it was asked: {}", working.summary());
        let approved = task(Some("idle"), Some("ready"), 2);
        assert!(approved.group() == Group::ReadyToPush && !approved.summary().contains("rules"));
    }

    #[test]
    fn being_behind_the_default_branch_never_keeps_a_task_out_of_ready_to_push() {
        let mut behind = task(Some("idle"), Some("ready"), 2);
        behind.git.as_mut().unwrap().behind = 3;
        assert!(behind.group() == Group::ReadyToPush, "push rebases first, so behind is information only");
        assert_eq!(behind.summary(), "2 commits · ready to push · 3 behind main");
        assert!(behind.rules_note().is_none());
        let mut quiet = task(Some("idle"), None, 2);
        quiet.git.as_mut().unwrap().behind = 3;
        assert!(quiet.group() == Group::ReadyToPush);
    }

    #[test]
    fn untracked_files_leave_a_task_ready_and_uncommitted_ones_keep_it_out_and_say_so() {
        let mut untracked = task(Some("idle"), Some("ready"), 2);
        untracked.git.as_mut().unwrap().changed = 1;
        assert!(untracked.group() == Group::ReadyToPush, "an untracked file is no unfinished commit");
        let mut dirty = task(Some("idle"), Some("ready"), 2);
        dirty.git.as_mut().unwrap().changed = 2;
        dirty.git.as_mut().unwrap().uncommitted = 2;
        assert_eq!(dirty.summary(), "2 commits · ready to push · 2 uncommitted files", "an edit after the report leaves it where it is and says what keeps it from push");
        rederive(&mut dirty);
        assert!(dirty.group() == Group::NeedsYou);
        assert!(dirty.summary().contains("2 uncommitted files") && !dirty.summary().contains("rules"), "the approval holds; the row names what keeps it from push: {}", dirty.summary());
    }

    #[test]
    fn a_ready_task_with_nothing_to_push_that_asks_nothing_never_waits_under_needs_you() {
        let mut done = task(Some("idle"), Some("ready"), 0);
        rederive(&mut done);
        assert_eq!(done.phase(), Some(&Phase::NeedsYou(Why::NothingToPush)));
        assert_ne!(done.group(), Group::NeedsYou, "nothing to push and nothing asked: kebbie closes it, the user is asked nothing");
        done.report.as_mut().unwrap().report.as_mut().unwrap().next = "Inget.".to_string();
        assert_ne!(done.group(), Group::NeedsYou, "the vault's Swedish says nothing too");
        done.waits_on = Some(tasks::WaitsOn { after: vec![("rollout@ops".to_string(), "working".to_string())], names: Vec::new(), line: "Waits for rollout".to_string() });
        assert_eq!(done.group(), Group::WaitingOn, "what is left is another task's: it waits on that task");
        done.waits_on = None;
        done.report.as_mut().unwrap().report.as_mut().unwrap().next = "läs fynden i noten".to_string();
        assert_eq!(done.group(), Group::NeedsYou, "a task that leaves the user something to do waits for them");
        done.report.as_mut().unwrap().report.as_mut().unwrap().next = "nothing".to_string();
        done.git.as_mut().unwrap().uncommitted = 1;
        assert_eq!(done.group(), Group::NeedsYou, "uncommitted files hold it for the user");
        done.git.as_mut().unwrap().uncommitted = 0;
        done.routine = Some("weekly".to_string());
        assert_eq!(done.group(), Group::NeedsYou, "a routine's findings wait for the user to read them");
    }

    #[test]
    fn a_ready_task_held_only_by_uncommitted_files_names_them_and_offers_to_push_its_commits() {
        let mut dirty = task(Some("idle"), Some("ready"), 2);
        let git = dirty.git.as_mut().unwrap();
        (git.changed, git.uncommitted, git.uncommitted_files) = (2, 2, vec!["drafts/a.md".to_string(), "drafts/b.md".to_string()]);
        rederive(&mut dirty);
        assert_eq!(dirty.phase(), Some(&Phase::NeedsYou(Why::NothingToPush)));
        let push = crate::keys::key(crate::keys::Act::Push);
        assert_eq!(dirty.wanted("enter"), Some(format!("2 uncommitted files hold it: drafts/a.md and drafts/b.md · {push} then p pushes the commits and keeps them")));
        let mut nothing = task(Some("idle"), Some("ready"), 0);
        rederive(&mut nothing);
        assert_eq!(nothing.held_by_uncommitted(), None, "no commits, nothing to push anyway");
    }

    #[test]
    fn a_task_under_needs_you_held_by_its_reviews_findings_offers_no_push_and_no_step_to_accept() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        let git = item.git.as_mut().unwrap();
        (git.changed, git.uncommitted, git.uncommitted_files) = (1, 1, vec!["drafts/a.md".to_string()]);
        rederive(&mut item);
        item.verdict = Some(in_review(false, 2, false, false));
        assert_eq!((item.group(), item.phase()), (Group::NeedsYou, Some(&Phase::NeedsYou(Why::NothingToPush))));
        assert!(item.held_by_changes() && item.held_by_uncommitted().is_some());
        assert_eq!((item.wanted("enter"), item.next_for_you()), (None, None), "the review's gate refuses the push, so the row offers none");
        item.report.as_mut().unwrap().report.as_mut().unwrap().next = "check the invoice on staging".to_string();
        assert_eq!((item.wanted("enter").as_deref(), item.next_for_you()), (Some("check the invoice on staging"), Some("check the invoice on staging")), "what the task asks of the user still shows");
        item.report.as_mut().unwrap().report.as_mut().unwrap().next = "nothing".to_string();
        item.verdict = Some(in_review(true, 0, false, false));
        assert!(item.wanted("enter").is_some_and(|wanted| wanted.ends_with("pushes the commits and keeps them")), "a passed review leaves the offer");
    }

    pub(crate) fn in_review(ok: bool, findings: usize, stale: bool, running: bool) -> crate::review::Shown {
        crate::review::Shown { verdict: Some(crate::review::Verdict { ok, sha: "abc".to_string(), findings, ..Default::default() }), stale, running, held: true, file: PathBuf::from("/state/verdicts/billing@web.md"), looped: None, at: 0 }
    }

    #[test]
    fn a_review_kebbie_stopped_sending_back_waits_under_needs_you_with_one_line() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        let looped = crate::review::Looped { rounds: 3, line: "review stopped after 3 rounds".to_string(), ways: "p pushes without a reviewer's pass".to_string(), ..Default::default() };
        item.verdict = Some(crate::review::Shown { looped: Some(looped.clone()), ..in_review(false, 3, true, false) });
        assert_eq!((item.group(), item.wanted("enter").as_deref(), item.next_for_you()), (Group::NeedsYou, Some("review stopped after 3 rounds · p pushes without a reviewer's pass"), Some("review stopped after 3 rounds")), "the board's row names its keys; the phone and kebbie status get the facts");
        item.verdict = Some(crate::review::Shown { looped: Some(looped), ..in_review(false, 3, false, true) });
        assert!(item.group() == Group::InReview, "a review the user sent again waits on the reviewer");
    }

    #[test]
    fn a_task_the_lead_hands_work_shows_under_working_until_it_reports_again() {
        let looped = crate::review::Looped { rounds: 1, line: "review stopped after 1 rounds: all 1 finding fixed".to_string(), ..Default::default() };
        for report in ["ready", "needs-you"] {
            let mut item = task(Some("idle"), Some(report), 2);
            item.verdict = Some(crate::review::Shown { looped: Some(looped.clone()), ..in_review(false, 1, true, false) });
            moved(&mut item, &Event::Reported { state: report, head: Some("abc"), committed: true, pushing: false });
            assert_eq!(item.group(), Group::NeedsYou, "{report}: the stopped review waits on you");
            moved(&mut item, &Event::TurnBegan { by_user: false });
            moved(&mut item, &Event::Resumed);
            assert_eq!(at(&mut item, Some("working")), Group::Working, "{report}: the lead passed it a second opinion's points, and it works on them");
            moved(&mut item, &Event::Reported { state: report, head: Some("abc"), committed: true, pushing: false });
            assert_eq!(item.group(), Group::NeedsYou, "{report}: its next report puts it back");
        }
    }

    #[test]
    fn in_review_holds_a_task_only_while_its_reviewer_reads_and_review_is_optional_for_ready_to_push() {
        let reviewed = |shown: crate::review::Shown| { let mut item = task(Some("idle"), Some("ready"), 2); item.verdict = Some(shown); item };
        let running = reviewed(crate::review::Shown { verdict: None, stale: false, running: true, held: true, file: PathBuf::new(), looped: None, at: 0 });
        assert!(running.group() == Group::InReview);
        assert_eq!(running.summary(), "2 commits · review running · waits on the reviewer");
        assert_eq!(Group::InReview.title(), "IN REVIEW");
        let advised = reviewed(crate::review::Shown { held: false, ..running.verdict.clone().unwrap() });
        assert!(advised.group() == Group::InReview, "a review that holds no push is still a reviewer reading");
        let again = reviewed(in_review(false, 2, false, true));
        assert!(again.group() == Group::InReview, "a reviewer reading again after findings");
        let never = task(Some("idle"), Some("ready"), 2);
        assert!(never.group() == Group::ReadyToPush && !never.awaiting_review(), "a task never sent to review is ready to push");
        let mut suggested = task(Some("idle"), Some("ready"), 2);
        suggested.assessment = Some(crate::assessment::Word::Suggested { reason: "changes rounding".to_string() });
        assert!(suggested.group() == Group::ReadyToPush, "a suggested review is optional");
        let passed = reviewed(in_review(true, 0, false, false));
        assert!(passed.group() == Group::ReadyToPush);
        assert_eq!(passed.summary(), "2 commits · ready to push · reviewed");
        let stale = reviewed(in_review(true, 0, true, false));
        assert!(stale.group() == Group::InReview && stale.summary().ends_with("review stale · read again at its next ready report"), "the gate refuses a pass on older code: {}", stale.summary());
        let mut advised_stale = stale.clone();
        advised_stale.verdict.as_mut().unwrap().held = false;
        assert!(advised_stale.group() == Group::ReadyToPush && advised_stale.summary().ends_with("review stale"), "a review that holds no push leaves it ready");
        let mut confirm = in_review(false, 1, false, false);
        confirm.verdict.as_mut().unwrap().confirm = 1;
        let confirm = reviewed(confirm);
        assert!(confirm.group() == Group::InReview && confirm.summary_on(Surface::User).ends_with("review findings being settled"), "no question reached you yet, and the gate refuses the push: {}", confirm.summary_on(Surface::User));
    }

    #[test]
    fn a_ready_task_under_either_permission_goes_out_with_the_lead_unless_a_held_review_has_not_passed() {
        for permit in [crate::permit::Permit::Task, crate::permit::Permit::Repo] {
            let mut item = task(Some("idle"), Some("ready"), 2);
            item.permit = Some(permit);
            assert!(item.group() == Group::GoingOut && item.summary().ends_with(PERMIT_PUSHES), "{permit:?}: no review needed");
            item.verdict = Some(in_review(true, 0, true, false));
            assert!(item.group() == Group::InReview, "{permit:?}: the gate refuses a held review on older code, so the lead does not push it");
            item.verdict = Some(in_review(true, 0, false, false));
            assert!(item.group() == Group::GoingOut, "{permit:?}: passed");
            item.unanswered = true;
            assert!(item.group() == Group::ReadyToPush && item.summary().ends_with(UNANSWERED), "{permit:?}: a question of its the user never answered leaves its push to the user, as kebbie refuses it, and the row says why");
        }
    }

    #[test]
    fn a_review_that_asks_for_changes_puts_the_task_under_working_until_it_reports_ready_again() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.report.as_mut().unwrap().at = 100;
        item.verdict = Some(crate::review::Shown { at: 200, ..in_review(false, 2, false, false) });
        assert!(item.group() == Group::Working);
        assert_eq!(item.summary_on(Surface::User), format!("2 commits · {FIXING_FINDINGS}"), "the phone's row says why, never the findings");
        assert!(item.summary().ends_with("review: 2 findings · withdraw with v to push without a pass"), "the lead's summary names them: {}", item.summary());
        item.report.as_mut().unwrap().at = 300;
        assert!(item.group() == Group::Working, "a held verdict keeps it under Working until new commits, since its gate refuses the push");
        assert_eq!(item.summary_on(Surface::User), format!("2 commits · {FIXING_FINDINGS}"));
        item.verdict.as_mut().unwrap().held = false;
        assert!(item.group() == Group::ReadyToPush, "an advised review's agent reported ready after the verdict");
        item.report.as_mut().unwrap().at = 100;
        assert!(item.group() == Group::Working, "an advised review's findings are work too");
        item.report.as_mut().unwrap().at = 100;
        item.verdict = Some(crate::review::Shown { at: 200, ..in_review(false, 2, true, false) });
        assert!(item.group() == Group::InReview, "findings on older commits ask nothing of this code, but the push waits for its next review");
    }

    #[test]
    fn a_task_kebbie_moved_back_under_working_says_why_for_half_an_hour() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.report.as_mut().unwrap().at = 100;
        item.verdict = Some(crate::review::Shown { at: 200, ..in_review(false, 2, false, false) });
        assert_eq!(item.back_to_work_at(200 + BACK_SHOWN_FOR - 1).as_deref(), Some("back in Working: its review asked for changes"));
        assert_eq!(item.back_to_work_at(200 + BACK_SHOWN_FOR), None, "half an hour on, the plain note stands");
        item.verdict = None;
        item.phase = Some(crate::phase::Record { phase: Phase::Pushing { ahead: 0 }, since: 100, by: "push".to_string(), from: None });
        for (work, why) in [(tasks::PushWork::Conflict, "back in Working: its rebase onto main conflicted"), (tasks::PushWork::Tests, "back in Working: main changed its files, so it runs the tests again")] {
            item.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work, at: 300, ahead: 0, after: None, held: None });
            assert_eq!(item.back_to_work_at(310).as_deref(), Some(why), "{work:?}");
        }
        item.question = Some(item.report.clone().unwrap());
        assert_eq!((item.group(), item.back_to_work_at(310)), (Group::NeedsYou, None), "a task that waits on you is not back at work");
        item.question = None;
        item.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work: tasks::PushWork::Turn, at: 300, ahead: 0, after: None, held: None });
        assert_eq!(item.back_to_work_at(310), None, "its turn in the line is no move back");
        assert_eq!(task(Some("working"), Some("working"), 2).back_to_work_at(0), None, "a task at work on its own says nothing");
    }

    #[test]
    fn a_held_review_that_gave_no_verdict_waits_on_you() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.verdict = Some(crate::review::Shown { verdict: None, stale: false, running: false, held: true, file: PathBuf::new(), looped: None, at: 0 });
        assert_eq!((item.group(), item.wanted("enter").as_deref(), item.next_for_you()), (Group::NeedsYou, Some(NO_VERDICT), Some(NO_VERDICT)));
        item.verdict.as_mut().unwrap().held = false;
        assert!(item.group() == Group::ReadyToPush, "an advised review holds nothing");
    }

    #[test]
    fn a_push_waiting_on_its_tests_or_a_conflict_is_work_and_its_turn_is_going_out() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.report.as_mut().unwrap().at = 100;
        item.phase = Some(crate::phase::Record { phase: Phase::Pushing { ahead: 0 }, since: 100, by: "push".to_string(), from: None });
        for (work, group) in [(tasks::PushWork::Tests, Group::Working), (tasks::PushWork::Conflict, Group::Working), (tasks::PushWork::Turn, Group::GoingOut)] {
            item.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work, at: 200, ahead: 0, after: None, held: None });
            assert_eq!(item.group(), group, "{work:?}");
        }
        item.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work: tasks::PushWork::Tests, at: 50, ahead: 0, after: None, held: None });
        assert!(item.group() == Group::GoingOut, "it reported ready after the push asked for the tests");
    }

    #[test]
    fn a_review_under_way_or_of_this_code_covers_the_rules_and_a_stale_one_does_not() {
        let reviewed = |shown: crate::review::Shown| { let mut item = task(Some("idle"), Some("ready"), 2); item.git.as_mut().unwrap().approved = false; item.verdict = Some(shown); item };
        let running = reviewed(crate::review::Shown { verdict: None, stale: false, running: true, held: true, file: PathBuf::new(), looped: None, at: 0 });
        assert_eq!(running.summary(), "2 commits · review running · waits on the reviewer", "the reviewer is the rules check");
        assert!(!reviewed(in_review(false, 2, false, false)).summary().contains("rules"));
    }

    #[test]
    fn a_reviewers_pass_is_the_rules_check_and_its_findings_wait_under_to_review() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.verdict = Some(in_review(true, 0, false, false));
        assert!(item.group() == Group::ReadyToPush);
        assert_eq!(item.summary(), "2 commits · ready to push · reviewed", "the pass recorded the approval, so no rules check waits");
        let mut working = task(Some("working"), Some("ready"), 2);
        working.verdict = Some(in_review(false, 1, false, false));
        assert!(working.group() == Group::Working, "its agent works on the findings");
        let mut asks = task(Some("idle"), Some("needs-you"), 2);
        asks.verdict = Some(in_review(false, 1, false, false));
        assert!(asks.group() == Group::NeedsYou);
        let mut pushed = task(Some("idle"), Some("ready"), 0);
        pushed.verdict = Some(in_review(false, 1, true, false));
        assert!(!pushed.awaiting_review(), "nothing left to push, nothing left to review");
    }

    #[test]
    fn a_ready_task_shows_the_reviewer_checking_its_rules_then_the_breaks_it_found() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.git.as_mut().unwrap().approved = false;
        item.rules = Some(crate::rules_check::Shown::Checking);
        assert!(item.group() == Group::ReadyToPush, "the check is no question for the user");
        assert_eq!(item.summary(), "2 commits · ready to push · checking project rules");
        item.rules = Some(crate::rules_check::Shown::Broken(2, Vec::new()));
        assert_eq!(item.summary(), "2 commits · ready to push · breaks 2 project rules");
        assert_eq!(item.summary_on(Surface::User), "2 commits · ready to push", "the phone has the rules check as its own field");
        item.rules = Some(crate::rules_check::Shown::Broken(1, Vec::new()));
        assert!(item.summary().ends_with("breaks 1 project rule"));
        item.rules = Some(crate::rules_check::Shown::Lead);
        assert!(item.summary().ends_with(CHECKING), "the lead asked after the reviewer gave no verdict");
        item.rules = None;
        assert_eq!(item.summary(), "2 commits · ready to push", "nothing to say until a check was asked for");
        item.git.as_mut().unwrap().approved = true;
        assert_eq!(item.summary(), "2 commits · ready to push", "a pass of the reviewer's stays quiet");
        assert_eq!(item.rules_shown(), Some(RulesShown::Ok));
        item.git.as_mut().unwrap().push_to = Some("release/3.5".to_string());
        assert_eq!(item.summary(), "2 commits · ready to push to release/3.5", "a repo with push.branch names where the push goes");
    }

    #[test]
    fn kebbie_approve_by_the_user_or_the_lead_shows_as_pushing_past_the_rules_check_with_the_breaks_that_stand() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.rules = Some(crate::rules_check::Shown::Broken(2, vec!["Subject, blank line, body".to_string()]));
        item.git.as_mut().unwrap().approved_by = Some(tasks::ApprovedBy::Lead);
        assert_eq!(item.rules_shown(), Some(RulesShown::Overridden { by: tasks::ApprovedBy::Lead, breaks: Some((2, vec!["Subject, blank line, body".to_string()])) }));
        assert_eq!(item.summary(), "2 commits · ready to push · pushed past the rules check by the lead");
        item.git.as_mut().unwrap().approved_by = Some(tasks::ApprovedBy::User);
        item.rules = None;
        assert_eq!(item.rules_shown(), Some(RulesShown::Overridden { by: tasks::ApprovedBy::User, breaks: None }));
        assert!(item.summary().ends_with("pushed past the rules check by you"));
        assert!(!item.summary().contains("approved"));
    }

    fn watched(state: crate::ci::State, close: bool) -> crate::ci::Watch {
        crate::ci::Watch {
            address: "billing@web".to_string(), repo: PathBuf::new(), slug: "acme/web".to_string(), sha: "abcdef0".to_string(),
            started_at: 10, checked_at: None, close, runs: Vec::new(), state, error: None, erring_since: None, following: None, pushed: crate::ci::Pushed::default(),
        }
    }

    fn at(item: &mut Item, status: Option<&str>) -> Group {
        item.agent = status.map(|status| Agent { pane: "w1:p1".to_string(), status: status.to_string(), title: String::new(), context: None, answer: answer_in_space(crate::agent::Agent::Claude), kind: crate::agent::Agent::Claude });
        item.group()
    }

    fn reported(item: &mut Item, state: &str, when: u64) {
        let message = item.report.get_or_insert_with(|| task(None, Some(state), 0).report.unwrap());
        message.at = when;
        message.report.as_mut().unwrap().state = state.to_string();
    }

    // herdr shows a restarting Claude as gone, then unknown, then idle; none of those is news for the user.
    const RESTARTING: [Option<&str>; 3] = [None, Some("unknown"), Some("idle")];

    #[test]
    fn a_task_started_with_a_prompt_goes_straight_to_working_and_one_without_waits_for_work() {
        let mut item = task(None, None, 0);
        moved(&mut item, &Event::Started { prompted: true });
        for status in [None, Some("unknown"), Some("idle"), Some("done"), Some("working")] {
            assert_eq!(at(&mut item, status), Group::Working, "{status:?}: never Waiting for work on the way in");
        }
        assert_eq!(at(&mut item, Some("blocked")), Group::NeedsYou, "the trust prompt is the user's");
        moved(&mut item, &Event::TurnBegan { by_user: true });
        assert_eq!(at(&mut item, Some("idle")), Group::Working, "the prompt taken up");
        assert_eq!(item.phase(), Some(&Phase::Working));
        moved(&mut item, &Event::Started { prompted: false });
        assert_eq!(at(&mut item, Some("idle")), Group::Idle, "started without a prompt, it waits for work");
        moved(&mut item, &Event::TurnBegan { by_user: false });
        assert_eq!(item.group(), Group::Idle, "a notice of kebbie's is no work");
        moved(&mut item, &Event::TurnBegan { by_user: true });
        assert_eq!(item.group(), Group::Working, "the user's prompt is");
    }

    #[test]
    fn a_task_goes_from_start_to_done_along_its_path_and_never_leaves_it() {
        let mut item = task(None, None, 0);
        item.git.as_mut().unwrap().approved = false;
        let mut seen = Vec::new();
        let mut step = |item: &mut Item, what: &str, event: Option<Event>, statuses: &[Option<&str>], expected: Group| {
            if let Some(event) = event {
                moved(item, &event);
            }
            for status in statuses {
                assert_eq!(at(item, *status), expected, "{what}, herdr {status:?}");
            }
            seen.push(expected);
        };
        step(&mut item, "start", Some(Event::Started { prompted: true }), &[None, Some("unknown"), Some("idle")], Group::Working);
        step(&mut item, "first turn", Some(Event::TurnBegan { by_user: true }), &[Some("working")], Group::Working);
        item.git.as_mut().unwrap().ahead = 2;
        reported(&mut item, "ready", 30);
        step(&mut item, "ready, the lead checking its rules", Some(Event::Reported { state: "ready", head: Some("abc"), committed: true, pushing: false }), &[Some("idle"), Some("done")], Group::ReadyToPush);
        item.git.as_mut().unwrap().approved = true;
        step(&mut item, "approved", None, &[Some("idle")], Group::ReadyToPush);
        step(&mut item, "an update notice it reads", Some(Event::TurnBegan { by_user: false }), &[Some("working"), Some("idle"), Some("done")], Group::ReadyToPush);
        item.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work: tasks::PushWork::Tests, at: 40, ahead: 0, after: None, held: None });
        step(&mut item, "push: main changed its files, so its Claude runs the tests", Some(Event::PushHanded), &[Some("idle")], Group::Working);
        step(&mut item, "the hand-over it takes up", Some(Event::TurnBegan { by_user: false }), &[Some("working")], Group::Working);
        reported(&mut item, "ready", 50);
        step(&mut item, "the tests pass", Some(Event::Reported { state: "ready", head: Some("abd"), committed: true, pushing: true }), &[Some("idle"), Some("done")], Group::GoingOut);
        item.push_waits = None;
        item.git.as_mut().unwrap().ahead = 0;
        step(&mut item, "kebbie pushes it", Some(Event::PushOut { sha: "abcdef0" }), &[Some("done"), Some("idle"), None], Group::CiRunning);
        item.ci = Some(watched(crate::ci::State::Running, true));
        step(&mut item, "the push notice it reads", Some(Event::TurnBegan { by_user: false }), &[Some("working")], Group::CiRunning);
        reported(&mut item, "ready", 60);
        step(&mut item, "the report that turn had to write", Some(Event::Reported { state: "ready", head: Some("abd"), committed: false, pushing: false }), &[Some("idle"), Some("done"), Some("unknown"), None], Group::CiRunning);
        item.ci = None;
        step(&mut item, "CI green, between the watch going and the task closing", None, &[Some("done")], Group::CiRunning);
        assert_eq!(seen.iter().filter(|group| **group == Group::NeedsYou).count(), 0, "nothing on the way asked anything of the user: {seen:?}");
        let state = crate::sh::test_dir("phase-done");
        crate::phase::record(&state, "billing@web", "ci", &Event::PushOut { sha: "abcdef0" });
        crate::phase::forget(&state, "billing@web");
        assert_eq!(crate::phase::load(&state, "billing@web"), None, "done: the phase goes with the task");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_push_never_shows_under_needs_you_on_its_way_out() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        moved(&mut item, &Event::PushOut { sha: "abcdef0" });
        item.git.as_mut().unwrap().ahead = 0;
        for status in [Some("done"), Some("idle"), Some("unknown"), None] {
            assert_eq!(at(&mut item, status), Group::CiRunning, "pushed, its ready report now has nothing committed under it and no watch is read yet, herdr {status:?}");
        }
        let mut handed = task(Some("idle"), Some("ready"), 0);
        moved(&mut handed, &Event::PushHanded);
        assert_eq!(at(&mut handed, Some("done")), Group::GoingOut, "a push its Claude works for");
    }

    #[test]
    fn green_ci_never_shows_under_needs_you() {
        let mut item = task(Some("idle"), Some("ready"), 0);
        moved(&mut item, &Event::PushOut { sha: "abcdef0" });
        item.ci = None;
        moved(&mut item, &Event::Dismissed { kept_open: false });
        for status in [Some("done"), Some("idle"), Some("working")] {
            assert_eq!(at(&mut item, status), Group::Working, "green, while kebbie closes it, herdr {status:?}");
        }
        reported(&mut item, "ready", 90);
        moved(&mut item, &Event::Reported { state: "ready", head: None, committed: false, pushing: false });
        assert_eq!(at(&mut item, Some("idle")), Group::Working, "the note written, it waits for kebbie to close it");
        assert!(item.summary().starts_with("pushed · kebbie closes it"), "{}", item.summary());
    }

    pub(crate) fn waiting_to_accept(step: usize, count: usize) -> tasks::Unaccepted {
        tasks::Unaccepted { count, number: step, subtask: Some(format!("s{step}")), sha: "abc1234".to_string(), next: format!("accept “Step {step}”") }
    }

    #[test]
    fn a_ready_task_with_a_step_to_accept_under_require_waits_on_you_and_says_which_step() {
        let mut item = task(Some("idle"), Some("ready"), 3);
        in_phase(&mut item, Phase::Ready { head: Some("abc".to_string()) });
        let before = (item.group(), item.next_for_you().map(str::to_string), item.wanted("enter"), item.summary());
        assert_eq!(before.0, Group::ReadyToPush, "without task.require_accept nothing waits on accepting");
        item.to_accept = Some(waiting_to_accept(2, 2));
        assert_eq!((item.group(), item.next_for_you(), item.urgency()), (Group::NeedsYou, Some("accept “Step 2”"), 1));
        assert_eq!(item.wanted("enter"), Some(format!("accept “Step 2” · {} review", crate::keys::key(crate::keys::Act::Review))));
        assert!(item.summary().contains("3 commits · 2 subtasks to accept"), "{}", item.summary());
        in_phase(&mut item, Phase::Pushing { ahead: 0 });
        assert_eq!((item.group(), item.next_for_you()), (Group::GoingOut, None), "a push already in line keeps its place");
        in_phase(&mut item, Phase::Working);
        assert_eq!(item.group(), Group::Working, "a working task's steps wait for it to be ready");
        item.to_accept = None;
        in_phase(&mut item, Phase::Ready { head: Some("abc".to_string()) });
        assert_eq!((item.group(), item.next_for_you().map(str::to_string), item.wanted("enter"), item.summary()), before, "every step accepted, it is ready to push as before");
    }

    #[test]
    fn a_changes_verdict_holds_the_task_without_a_line_for_the_user_and_a_confirmation_waits_under_needs_you() {
        let mut item = task(Some("idle"), Some("ready"), 1);
        in_phase(&mut item, Phase::Ready { head: Some("abc".to_string()) });
        item.to_accept = Some(waiting_to_accept(1, 1));
        let mut shown = in_review(false, 1, false, false);
        shown.verdict.as_mut().unwrap().first = Some("confirm: src/links.rs:12 — dropping the link is now the intent".to_string());
        item.verdict = Some(shown.clone());
        assert_eq!(item.group(), Group::Working, "its agent works on the findings");
        assert!(item.held_by_changes(), "the verdict, not the step to accept, holds it");
        assert_eq!((item.wanted("enter"), item.next_for_you()), (None, None), "its findings are the lead's and the task's");
        item.verdict.as_mut().unwrap().verdict.as_mut().unwrap().confirm = 1;
        item.question = Some(messages::fold(r#"{"id":"r1","at":10,"from":"kebbie","to":"you","text":"billing@web's review asks you to confirm: src/links.rs:12 — dropping the link is now the intent","state":"asked","kind":"review","about":"review:billing@web","question":{"options":[{"label":"Confirm","meaning":"one"},{"label":"Change it","meaning":"two","comment":true}],"recommend":1}}"#).remove(0));
        item.drop_settled_confirmation();
        assert_eq!(item.group(), Group::NeedsYou, "only the user can answer it");
        assert_eq!(item.wanted("enter").as_deref(), Some("confirm what its review asks · src/links.rs:12 — dropping the link is now the intent"));
        item.verdict.as_mut().unwrap().running = true;
        item.drop_settled_confirmation();
        assert!(item.question.is_none(), "a reviewer reading it again settles the question");
        assert!(!item.held_by_changes(), "a running reviewer has no verdict yet");
    }

    #[test]
    fn a_worktree_git_cannot_read_shows_its_error_on_its_own_row_and_the_rest_reads_on() {
        let dir = crate::sh::test_dir("git-unread");
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(&dir).output().unwrap().status.success(), "{args:?}");
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("y.rb"), "some content here\n").unwrap();
        git(&["add", "y.rb"]);
        git(&["commit", "-q", "-m", "y"]);
        let shas = Shas::read(&dir, "main").unwrap();
        assert_eq!(git_counts(&dir, &shas), Ok((0, 0, 0, Vec::new())));
        git(&["rm", "-q", "--cached", "y.rb"]);
        git(&["update-index", "--add", "--cacheinfo", "100644,1234567890123456789012345678901234567890,x.rb"]);
        let error = git_counts(&dir, &shas).unwrap_err();
        assert!(error.contains("unable to read"), "{error}");
        let mut broken = task(Some("idle"), Some("ready"), 0);
        broken.git.as_mut().unwrap().error = Some(error);
        in_phase(&mut broken, Phase::Ready { head: None });
        assert_eq!(broken.group(), Group::NeedsYou);
        assert!(broken.wanted("enter").unwrap().starts_with("git cannot read its worktree: "), "{:?}", broken.wanted("enter"));
        assert!(broken.summary().contains(GIT_UNREAD), "{}", broken.summary());
        let source = include_str!("status.rs");
        let loop_body = &source[source.find("for slot in pool {").unwrap()..source.find("item.drop_settled_confirmation();").unwrap()];
        assert!(!loop_body.contains(")?;"), "one worktree's git error must not end the whole board");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ready_to_push_holds_only_what_the_user_pushes_and_what_is_going_out_stands_under_going_out_with_its_place() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        in_phase(&mut item, Phase::Ready { head: Some("abc".to_string()) });
        assert_eq!((item.group(), item.summary_on(Surface::User).contains("ready to push")), (Group::ReadyToPush, true), "the user pushes it");
        for permit in [crate::permit::Permit::Repo, crate::permit::Permit::Task] {
            item.permit = Some(permit);
            assert_eq!((item.group(), item.summary_on(Surface::User)), (Group::GoingOut, format!("2 commits · {PERMIT_PUSHES}")), "{permit:?}: the lead pushes it");
        }
        item.to_accept = Some(waiting_to_accept(1, 1));
        assert_eq!(item.group(), Group::NeedsYou, "with task.require_accept accepting stays the user's, so it waits on him");
        item.to_accept = None;
        item.permit = None;
        for (by, who) in [(tasks::PushBy::Lead, "the lead"), (tasks::PushBy::User, "you")] {
            item.push_waits = Some(tasks::PendingPush { by, work: tasks::PushWork::Turn, at: 5, ahead: 2, after: None, held: None });
            in_phase(&mut item, Phase::Pushing { ahead: 2 });
            let summary = item.summary_on(Surface::User);
            assert_eq!(item.group(), Group::GoingOut, "in the push queue it is on its way out: {summary}");
            assert!(summary.starts_with(&format!("2 commits · pushing for {who} · ")) && summary.contains("in line"), "its place in the queue: {summary}");
        }
        item.push_waits = None;
        item.push_left = Some("it reported needs-you".to_string());
        let mut closing = item.clone();
        closing.permit = Some(crate::permit::Permit::Repo);
        closing.git.as_mut().unwrap().ahead = 0;
        in_phase(&mut closing, Phase::NeedsYou(Why::Failed));
        assert_eq!(closing.group(), Group::NeedsYou, "pushed, but its close failed: nothing is left for the lead to push");
        for why in [Why::LeftLine, Why::Failed] {
            in_phase(&mut item, Phase::NeedsYou(why));
            item.permit = None;
            assert_eq!(item.group(), Group::NeedsYou, "{why:?}: out of the push line, the user's push waits on him");
            item.permit = Some(crate::permit::Permit::Repo);
            let summary = item.summary_on(Surface::User);
            assert_eq!(item.group(), Group::GoingOut, "{why:?}: the lead pushes it again, so it never needs the user: {summary}");
            assert!(summary.ends_with(PERMIT_PUSHES) && (why != Why::LeftLine || summary.contains("out of the push line: it reported needs-you")), "{summary}");
        }
        for (phase, refused) in [(Phase::NeedsYou(Why::Failed), None), (Phase::NeedsYou(Why::LeftLine), None), (Phase::Ready { head: None }, Some("r1"))] {
            in_phase(&mut item, phase.clone());
            item.report.as_mut().unwrap().id = "r1".to_string();
            item.push_stopped = Some(tasks::StoppedPush::of("git refused the push", refused, false));
            assert_eq!(item.group(), Group::GoingOut, "{phase:?}: kebbie is on it");
            assert_eq!(item.summary_on(Surface::User).ends_with("not pushed under your permission yet: git refused the push"), refused.is_some(), "{phase:?}: a push the line refused never reads as on its way: {}", item.summary_on(Surface::User));
            item.push_stopped = Some(tasks::StoppedPush::of("git refused the push", refused, true));
            assert_eq!(item.group(), Group::NeedsYou, "{phase:?}: it never went out, so the user hears of it");
            assert_eq!(item.next_for_you(), Some("git refused the push"), "{phase:?}: on the phone too");
            assert!(item.wanted("enter").is_some_and(|next| next.contains("git refused the push")), "{phase:?}: with the reason: {:?}", item.wanted("enter"));
        }
        item.push_stopped = None;
        item.push_spent = true;
        assert_eq!(item.group(), Group::ReadyToPush, "taken out of the line, kebbie pushes it no more on this report");
        item.push_spent = false;
        in_phase(&mut item, Phase::NeedsYou(Why::LeftLine));
        item.left_times = tasks::REPUSHES;
        assert_eq!(item.group(), Group::GoingOut, "the third time out the lead still pushes it again");
        item.left_times = tasks::REPUSHES + 1;
        assert_eq!(item.group(), Group::NeedsYou, "after that it waits for the user");
        assert_eq!(item.wanted("enter").as_deref(), Some("out of the push line: it reported needs-you · it left 4 times, so kebbie pushes it no more"));
        item.left_times = 0;
        assert_eq!(Group::GoingOut.title(), "GOING OUT");
        assert_eq!(Group::ALL.iter().position(|group| *group == Group::GoingOut), Group::ALL.iter().position(|group| *group == Group::ReadyToPush).map(|at| at + 1), "it follows Ready to push");
    }

    #[test]
    fn a_task_on_its_own_branch_waits_under_its_group_with_where_its_commits_are() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        in_phase(&mut item, Phase::OnBranch { sha: "abc".to_string(), branch: "feature/billing".to_string() });
        assert_eq!((item.group(), item.summary(), item.next_for_you()), (Group::OnBranch, "2 commits on feature/billing · kebbie closes it once they reach main".to_string(), None));
        assert_eq!(Group::OnBranch.title(), "ON BRANCH, WAITING FOR MAIN");
        assert_eq!(Group::ALL.iter().position(|group| *group == Group::OnBranch), Group::ALL.iter().position(|group| *group == Group::CiRunning).map(|at| at + 1), "it follows CI running");
    }

    #[test]
    fn an_update_notice_never_moves_a_task() {
        for (phase, group) in [(Phase::Ready { head: Some("abc".to_string()) }, Group::ReadyToPush), (Phase::NeedsYou(Why::Report), Group::NeedsYou), (Phase::Idle, Group::Idle), (Phase::CiRunning { sha: "abc".to_string() }, Group::CiRunning), (Phase::Pushing { ahead: 0 }, Group::GoingOut)] {
            let mut item = task(Some("idle"), Some("ready"), 2);
            in_phase(&mut item, phase.clone());
            moved(&mut item, &Event::TurnBegan { by_user: false });
            assert_eq!(at(&mut item, Some("working")), group, "{phase:?}");
            assert!(item.turn_under_way(), "the turn shows on the row's icon");
        }
    }

    #[test]
    fn a_ready_task_the_lead_has_not_approved_stays_ready_through_any_turn() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.git.as_mut().unwrap().approved = false;
        item.rules = Some(crate::rules_check::Shown::Lead);
        item.git.as_mut().unwrap().head = Some("abc".to_string());
        item.report.as_mut().unwrap().report.as_mut().unwrap().head = Some("abc".to_string());
        assert_eq!(item.group(), Group::ReadyToPush);
        moved(&mut item, &Event::TurnBegan { by_user: true });
        assert_eq!(at(&mut item, Some("working")), Group::ReadyToPush, "the lead's word or the user's");
        item.git.as_mut().unwrap().head = Some("def".to_string());
        assert_eq!(item.group(), Group::ReadyToPush, "a new commit in that turn moves it only with the report that says so");
        assert!(item.summary().ends_with("ready to push · lead checking project rules · its Claude is taking a turn"), "{}", item.summary());
        reported(&mut item, "working", 70);
        moved(&mut item, &Event::Reported { state: "working", head: Some("def"), committed: true, pushing: false });
        assert_eq!(at(&mut item, Some("idle")), Group::Working);
    }

    #[test]
    fn a_pushed_task_stays_under_ci_running_across_a_turn_and_its_ready_report_and_leaves_only_on_needs_you() {
        let mut item = task(Some("idle"), Some("ready"), 0);
        item.ci = Some(watched(crate::ci::State::Running, true));
        rederive(&mut item);
        assert_eq!(at(&mut item, Some("working")), Group::CiRunning, "a notice it reads is no new work");
        reported(&mut item, "ready", 30);
        item.report.as_mut().unwrap().report.as_mut().unwrap().next = "push".to_string();
        for state in ["ready", "working"] {
            moved(&mut item, &Event::Reported { state, head: None, committed: false, pushing: false });
            for status in [Some("idle"), Some("done"), Some("working")] {
                assert_eq!(at(&mut item, status), Group::CiRunning, "the {state} report that turn had to write, {status:?}");
            }
        }
        assert_eq!(item.next_for_you(), None, "the push its report asks for is done");
        item.ci.as_mut().unwrap().error = Some("gh: not logged in".to_string());
        assert_eq!(at(&mut item, Some("idle")), Group::CiRunning, "a run gh cannot read stays where it is");
        let ready = item.clone();
        reported(&mut item, "blocked", 40);
        moved(&mut item, &Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        assert_eq!(at(&mut item, Some("idle")), Group::Idle, "the task's word that it is blocked");
        item = ready;
        reported(&mut item, "needs-you", 40);
        moved(&mut item, &Event::Reported { state: "needs-you", head: None, committed: false, pushing: false });
        assert_eq!(at(&mut item, Some("idle")), Group::NeedsYou, "the task's word that it needs the user");
        assert_eq!(at(&mut item, Some("blocked")), Group::NeedsYou);
    }

    #[test]
    fn a_draft_holding_back_only_kebbies_own_notices_is_no_reason_to_need_the_user() {
        let log = |kind: &str| crate::messages::fold(&format!(r#"{{"id":"m1","at":1,"from":"kebbie","to":"billing@web","text":"kebbie was updated","state":"held","why":"{}","kind":"{kind}"}}"#, messages::DRAFT_HOLD));
        assert_eq!(held_by_draft(&log(messages::NOTICE_KIND), "billing", "billing@web"), None);
        assert!(held_by_draft(&log(messages::HAND_KIND), "billing", "billing@web").is_some_and(|said| said.starts_with("clear the draft")));
    }

    #[test]
    fn a_restart_never_moves_a_task_to_another_group() {
        for state in ["working", "needs-you", "ready", "blocked"] {
            let mut item = task(Some("idle"), Some(state), 2);
            let before = item.group();
            for status in RESTARTING {
                assert_eq!(at(&mut item, status), before, "{state}, {status:?}");
            }
        }
        let mut pushed = task(Some("idle"), Some("ready"), 0);
        pushed.ci = Some(watched(crate::ci::State::Running, true));
        rederive(&mut pushed);
        for status in RESTARTING {
            assert_eq!(at(&mut pushed, status), Group::CiRunning, "{status:?}");
        }
    }

    #[test]
    fn a_pushed_task_waits_under_ci_running_and_a_failed_run_puts_it_under_needs_you_until_it_reports_again() {
        let mut item = task(Some("idle"), Some("ready"), 0);
        item.ci = Some(watched(crate::ci::State::Running, true));
        moved(&mut item, &Event::PushOut { sha: "abcdef0" });
        assert!(item.group() == Group::CiRunning);
        assert_eq!(item.summary(), "CI running: waiting for runs of abcdef0");
        assert_eq!(item.next_for_you(), None, "the push the old report asked for is done");
        item.verdict = Some(in_review(true, 0, true, false));
        assert_eq!(item.summary(), "CI running: waiting for runs of abcdef0", "a review of pushed code is neither current nor stale");
        assert_eq!(item.review_note(), None);
        item.verdict = None;
        item.ci = Some(watched(crate::ci::State::Failed { at: 20, what: "CI · test".to_string(), url: String::new() }, true));
        moved(&mut item, &Event::CiRed { sha: "abcdef0", pushing: false });
        assert!(item.group() == Group::NeedsYou && item.urgency() == 1);
        assert_eq!(item.summary(), "CI failed: CI · test");
        moved(&mut item, &Event::TurnBegan { by_user: false });
        item.agent.as_mut().unwrap().status = "working".to_string();
        assert!(item.group() == Group::NeedsYou, "the log kebbie hands it starts a turn, shown on its icon");
        item.agent.as_mut().unwrap().status = "idle".to_string();
        item.report.as_mut().unwrap().at = 30;
        moved(&mut item, &Event::Reported { state: "ready", head: None, committed: false, pushing: false });
        assert_eq!(item.phase(), Some(&Phase::NeedsYou(Why::NothingToPush)), "a report after the failure decides again");
        let mut red = task(Some("working"), Some("ready"), 0);
        red.ci = Some(watched(crate::ci::State::Failed { at: 20, what: "CI · test".to_string(), url: String::new() }, true));
        red.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work: tasks::PushWork::Ci, at: 20, ahead: 0, after: None, held: None });
        moved(&mut red, &Event::CiRed { sha: "abcdef0", pushing: true });
        assert_eq!((red.group(), red.summary(), red.next_for_you(), red.wanted("enter")), (Group::GoingOut, "pushing for you · its Claude fixes the red CI".to_string(), None, None), "the fix is the push still under way, not the user's to do");
        red.report.as_mut().unwrap().at = 30;
        red.report.as_mut().unwrap().report.as_mut().unwrap().state = "needs-you".to_string();
        moved(&mut red, &Event::Reported { state: "needs-you", head: None, committed: false, pushing: true });
        assert_eq!(red.group(), Group::NeedsYou, "its Claude cannot fix it, or the fix needs a decision");
        let mut partial = task(Some("idle"), Some("working"), 1);
        partial.ci = Some(watched(crate::ci::State::Running, false));
        rederive(&mut partial);
        assert!(partial.group() == Group::Working, "a partial push leaves the task where it is");
        assert!(partial.summary().starts_with("CI running"));
    }

    fn stopped_by(kind: crate::recover::Kind) -> crate::recover::Record {
        crate::recover::Record {
            address: "billing@web".to_string(), kind, reason: "overload".to_string(), text: "API Error: Repeated 529 Overloaded errors.".to_string(), error_id: "e1".to_string(), error_at: 10,
            attempts: 1, next_at: Some(4_000_000_000), reset_at: Some(4_000_000_000), sent_for: None,
        }
    }

    #[test]
    fn a_task_kebbie_resumes_stays_where_it_was_and_one_it_will_not_resume_needs_you() {
        let mut item = task(Some("idle"), Some("needs-you"), 1);
        in_phase(&mut item, Phase::Working);
        item.recover = Some(stopped_by(crate::recover::Kind::Retrying));
        assert!(item.group() == Group::Working);
        assert!(item.summary().starts_with("retrying after overload (2/4, next "), "{}", item.summary());
        assert_eq!(item.next_for_you(), None);
        item.recover = Some(stopped_by(crate::recover::Kind::Allowance));
        assert!(item.summary().starts_with("out of allowance until "), "{}", item.summary());
        item.recover = Some(stopped_by(crate::recover::Kind::Stuck));
        moved(&mut item, &Event::Stopped);
        assert!(item.group() == Group::NeedsYou && item.urgency() == 1);
        assert!(item.summary().starts_with("stopped by overload: API Error"), "{}", item.summary());
        item.report.as_mut().unwrap().at = 20;
        assert!(item.recover_note().is_none(), "a report after the error decides again");
        let mut busy = task(Some("working"), None, 0);
        busy.recover = Some(stopped_by(crate::recover::Kind::Stuck));
        moved(&mut busy, &Event::Stopped);
        moved(&mut busy, &Event::TurnBegan { by_user: true });
        assert!(busy.group() == Group::Working && busy.recover_note().is_none(), "the user's prompt is past the error");
    }

    #[test]
    fn a_prompt_on_screen_outranks_the_phase_and_a_turn_does_not() {
        assert!(task(Some("working"), Some("needs-you"), 0).group() == Group::NeedsYou);
        assert!(task(Some("blocked"), Some("working"), 0).group() == Group::NeedsYou);
        let mut asked = task(Some("idle"), Some("working"), 0);
        asked.question = Some(messages::fold(r#"{"id":"q1","at":10,"from":"billing@web","to":"you","text":"Which queue?","state":"asked","question":{"options":[{"label":"A","meaning":"one"},{"label":"B","meaning":"two"}],"recommend":1}}"#).remove(0));
        assert!(asked.group() == Group::NeedsYou, "an open question needs the user whatever the phase says");
    }

    #[test]
    fn the_next_step_is_hidden_while_a_turn_is_under_way() {
        let mut item = task(Some("idle"), Some("needs-you"), 0);
        item.report.as_mut().unwrap().report.as_mut().unwrap().next = "answer: which queue?".to_string();
        assert_eq!(item.next_for_you(), Some("answer: which queue?"));
        item.agent.as_mut().unwrap().status = "working".to_string();
        assert_eq!(item.next_for_you(), None);
        item.agent.as_mut().unwrap().status = "blocked".to_string();
        assert_eq!(item.next_for_you(), Some("answer Claude's prompt in its Space or through the lead"), "a prompt in its pane outranks the last report");
    }

    #[test]
    fn a_task_whose_messages_wait_behind_the_users_draft_needs_you_and_its_row_says_what_clears_the_way() {
        let log = messages::fold(&[
            r#"{"id":"m1","at":1,"from":"lead","to":"billing@web","text":"a","state":"held","why":"has a draft in its input box"}"#,
            r#"{"id":"m2","at":2,"from":"you","to":"billing@web","text":"b","state":"held","why":"still has earlier messages held"}"#,
            r#"{"id":"m3","at":3,"from":"lead","to":"shop@web","text":"c","state":"held","why":"is waiting for an answer"}"#,
        ].join("\n"));
        let held = held_by_draft(&log, "billing", "billing@web");
        assert_eq!(held.as_deref(), Some("clear the draft in its input box, or kebbie tell --force billing \"<text>\" (2 messages held)"));
        assert_eq!(held_by_draft(&log, "shop", "shop@web"), None, "held for another reason, the row stays as the task reported");
        let mut item = task(Some("idle"), Some("blocked"), 0);
        assert!(item.group() == Group::Idle);
        item.held_by_draft = held;
        assert!(item.group() == Group::NeedsYou && item.urgency() == 1);
        assert_eq!(item.next_for_you(), item.held_by_draft.as_deref());
        item.agent.as_mut().unwrap().status = "working".to_string();
        assert!(item.group() == Group::NeedsYou && item.next_for_you().is_none(), "the draft still holds them; the turn shows on the icon");
        let delivered = messages::fold(r#"{"id":"m1","at":1,"from":"lead","to":"billing@web","text":"a","state":"held","why":"has a draft in its input box"}
{"id":"m1","at":2,"state":"delivered"}"#);
        assert_eq!(held_by_draft(&delivered, "billing", "billing@web"), None);
    }

    #[test]
    fn a_task_whose_start_prompt_sits_typed_but_not_sent_needs_you_and_its_row_says_enter_sends_it() {
        let mut item = task(Some("idle"), None, 0);
        moved(&mut item, &Event::Started { prompted: true });
        assert_eq!(item.group(), Group::Working, "a started task reads as starting while its prompt is on its way");
        item.unsent_start = true;
        assert_eq!(item.group(), Group::NeedsYou);
        assert_eq!(item.wanted("g").as_deref(), Some("its start prompt is typed but not sent · ⏎ sends it"));
        assert!(item.next_for_you().is_some_and(|next| next.starts_with("send its start prompt")));
        item.phase = None;
        assert_eq!(item.group(), Group::NeedsYou, "with no phase kept either");
        let board = include_str!("board/mod.rs");
        let options = &board[board.find("Act::Options if self.column == Column::Work && self.selected_task().is_some_and(|item| item.unsent_start)").unwrap()..];
        assert!(options[..options.find("\n            }\n").unwrap()].contains("crate::typing::send_unsent(&address)"), "⏎ on the row sends it");
    }

    #[test]
    fn a_pushing_phase_with_no_push_left_in_the_line_reads_as_ready_again() {
        let mut item = task(Some("idle"), Some("ready"), 1);
        item.git.as_mut().unwrap().head = Some("abc".to_string());
        moved(&mut item, &Event::PushQueued { ahead: 0 });
        item.push_waits = Some(tasks::PendingPush { by: tasks::PushBy::User, work: tasks::PushWork::Turn, at: 1, ahead: 0, after: None, held: None });
        item.settle_orphaned_push();
        assert_eq!(item.phase(), Some(&Phase::Pushing { ahead: 0 }), "a push in the line stays pushing");
        item.push_waits = None;
        item.settle_orphaned_push();
        assert_eq!((item.phase(), item.group()), (Some(&Phase::Ready { head: Some("abc".to_string()) }), Group::ReadyToPush), "a crash between the line and the push leaves it pushable, not stuck");
    }

    #[test]
    fn a_push_in_line_says_its_place_by_the_title_of_the_one_in_front_and_one_that_left_says_why() {
        use tasks::{PendingPush, PushBy, PushWork};
        let mut front = task(Some("idle"), Some("ready"), 1);
        front.title = Some("Refunds on invoices".to_string());
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.name = "search".to_string();
        item.push_waits = Some(PendingPush { by: PushBy::User, work: PushWork::Turn, at: 10, ahead: 1, after: Some("billing".to_string()), held: None });
        moved(&mut item, &Event::PushQueued { ahead: 1 });
        let mut items = [front, item];
        name_push_fronts(&mut items);
        let item = &mut items[1];
        assert_eq!((item.group(), item.summary()), (Group::GoingOut, "2 commits · pushing for you · 2nd in line after Refunds on invoices".to_string()));
        assert_eq!((item.next_for_you(), item.to_json()["push_ahead"].clone()), (None, json!(1)), "nothing for the user while it waits its turn");
        item.push_waits = Some(PendingPush { by: PushBy::Lead, work: PushWork::Turn, at: 10, ahead: 0, after: None, held: None });
        assert_eq!(item.push_note().unwrap(), "pushing for the lead · kebbie pushes it now");
        item.push_waits = None;
        item.push_left = Some("its Claude did not report ready within 30 minutes, so the pushes behind it went on".to_string());
        moved(item, &Event::PushFailed);
        item.phase.as_mut().unwrap().phase = Phase::NeedsYou(Why::LeftLine);
        assert_eq!(item.group(), Group::NeedsYou);
        assert_eq!(item.wanted("g").unwrap(), "out of the push line: its Claude did not report ready within 30 minutes, so the pushes behind it went on");
    }

    #[test]
    fn a_push_held_while_ci_is_red_on_main_names_who_it_pushes_for_once() {
        use tasks::{PendingPush, PushBy, PushWork};
        let mut item = task(Some("working"), Some("ready"), 1);
        for (by, who) in [(PushBy::User, "for you"), (PushBy::Lead, "for the lead"), (PushBy::Keeper, "under your permission")] {
            item.push_waits = Some(PendingPush { by, work: PushWork::Turn, at: 10, ahead: 0, after: None, held: Some(tasks::PushHeld::Red("billing".to_string())) });
            assert_eq!(item.push_note().unwrap(), format!("pushing {who} · held while CI is red on main from billing, until main is green again"));
        }
    }

    #[test]
    fn a_push_held_until_another_task_lands_names_it_by_title_and_says_what_that_one_waits_for() {
        use tasks::{PendingPush, PushBy, PushFirst, PushHeld, PushWork};
        let first = |address: &str| PushFirst { address: address.to_string(), title: None, waits: None };
        let mut api = task(Some("idle"), Some("ready"), 0);
        (api.name, api.place, api.title, api.repo) = ("payload".to_string(), "api".to_string(), Some("New payload".to_string()), Some(PathBuf::from("/repos/api")));
        in_phase(&mut api, Phase::CiRunning { sha: "abc".to_string() });
        let mut item = task(Some("idle"), Some("ready"), 1);
        item.place = "web".to_string();
        item.repo = Some(PathBuf::from("/repos/web"));
        let held = |work: PushWork, first: Vec<PushFirst>| Some(PendingPush { by: PushBy::Keeper, work, at: 0, ahead: 0, after: None, held: Some(PushHeld::First(first)) });
        item.push_waits = held(PushWork::Turn, vec![first("payload@api")]);
        let mut behind = item.clone();
        (behind.name, behind.title) = ("search".to_string(), Some("Search".to_string()));
        behind.push_waits = held(PushWork::Turn, vec![first("billing@web"), first("gone@web")]);
        in_phase(&mut item, Phase::Pushing { ahead: 0 });
        let mut items = [api, item, behind];
        name_push_fronts(&mut items);
        assert_eq!(items[1].push_note().unwrap(), "pushing under your permission · held until New payload in api (ci running) lands");
        assert_eq!((items[1].group(), items[1].summary()), (Group::WaitingOn, format!("1 commit · {}", items[1].push_note().unwrap())), "nothing of it goes out meanwhile, so it never stands under Going out");
        assert_eq!(items[1].next_for_you(), None, "and nothing of it waits on the user");
        assert_eq!(items[2].push_note().unwrap().split(" · ").last().unwrap(), "held until billing (waits for payload@api) and gone@web land");
        let item = &mut items[1];
        item.report.as_mut().unwrap().at = 20;
        for work in [PushWork::Tests, PushWork::Conflict] {
            item.push_waits = held(work, vec![first("payload@api")]);
            for now in [20, 21 + PUSH_STALLS_AFTER] {
                assert_eq!(item.push_note_at(now).unwrap(), "pushing under your permission · held until payload@api lands", "ready again after its Claude had it, it is held all the same");
            }
            item.push_waits = Some(PendingPush { by: PushBy::User, work, at: 0, ahead: 1, after: Some("Refunds".to_string()), held: None });
            assert_eq!(item.push_note_at(20).unwrap(), "pushing for you · 2nd in line after Refunds", "behind another push, nothing pushes it now");
        }
    }

    #[test]
    fn a_push_under_way_stands_under_going_out_and_says_what_it_waits_for() {
        use tasks::{PendingPush, PushBy, PushWork};
        let mut item = task(Some("working"), Some("ready"), 1);
        item.git.as_mut().unwrap().approved = false;
        assert_eq!((item.to_json()["push_waits"].clone(), item.push_note(), item.group()), (Value::Null, None, Group::ReadyToPush));
        item.push_waits = Some(PendingPush { by: PushBy::Lead, work: PushWork::Tests, at: 10, ahead: 0, after: None, held: None });
        moved(&mut item, &Event::PushHanded);
        assert_eq!((item.to_json()["push_waits"].clone(), item.group()), (json!("lead"), Group::Working), "its Claude runs the tests the push needs");
        assert_eq!(item.summary(), "pushing for the lead · its Claude runs the tests · 1 commit");
        assert_eq!(item.next_for_you(), None, "nothing for the user to do while it runs");
        item.push_waits = Some(PendingPush { by: PushBy::User, work: PushWork::Conflict, at: 10, ahead: 0, after: None, held: None });
        assert_eq!((item.to_json()["push_waits"].clone(), item.push_note().unwrap()), (json!("user"), "pushing for you · its Claude resolves the conflict".to_string()));
        let report = |item: &mut Item, state: &str| {
            let message = item.report.as_mut().unwrap();
            message.at = 20;
            message.report.as_mut().unwrap().state = state.to_string();
            moved(item, &Event::Reported { state, head: None, committed: true, pushing: true });
        };
        item.agent.as_mut().unwrap().status = "idle".to_string();
        report(&mut item, "ready");
        item.git.as_mut().unwrap().approved = false;
        assert_eq!((item.group(), item.push_note().unwrap()), (Group::GoingOut, "pushing for you · the new commits' rules are checked".to_string()));
        assert_eq!(item.rules_note(), None, "the push note says it");
        item.git.as_mut().unwrap().approved = true;
        assert_eq!(item.push_note_at(20 + PUSH_STALLS_AFTER).unwrap(), "pushing for you · kebbie pushes it now");
        assert_eq!(item.push_note_at(21 + PUSH_STALLS_AFTER).unwrap(), "pushing for you · ready for a while, but kebbie has not seen its Claude take the request; push again", "a push that never completes says so");
        report(&mut item, "needs-you");
        assert_eq!(item.group(), Group::NeedsYou, "a red test or a choice between behaviours stops the push");
        report(&mut item, "working");
        assert_eq!(item.group(), Group::Working, "back at the conflict, it is work again");
        item.held_by_draft = Some("its box holds your draft".to_string());
        assert_eq!(item.group(), Group::NeedsYou, "a draft in the way needs the user");
        item.held_by_draft = None;
        item.agent.as_mut().unwrap().status = "blocked".to_string();
        assert_eq!(item.group(), Group::NeedsYou, "a prompt of Claude's own needs the user");
    }

    #[test]
    fn the_json_carries_the_url_only_while_the_dev_server_runs() {
        let mut item = task(Some("idle"), None, 0);
        assert_eq!((item.to_json()["server"].clone(), item.to_json()["url"].clone(), item.to_json()["worker"].clone()), (json!(false), Value::Null, json!(false)));
        item.server = true;
        item.url = Some("https://wt1.app.dev".to_string());
        item.worker = true;
        let shown = item.to_json();
        assert_eq!((shown["server"].clone(), shown["url"].clone(), shown["worker"].clone()), (json!(true), json!("https://wt1.app.dev"), json!(true)));
    }

    #[test]
    fn needs_you_puts_questions_then_asks_then_ready_first() {
        let urgency = |status, report| {
            let mut item = task(Some(status), report, 0);
            if let Some(said) = item.report.as_mut().and_then(|message| message.report.as_mut()) {
                said.next = "read the findings".to_string();
            }
            item.urgency()
        };
        assert_eq!([urgency("blocked", None), urgency("idle", Some("needs-you")), urgency("idle", Some("ready")), urgency("done", None)], [0, 1, 2, 3]);
    }

    #[test]
    fn an_agent_is_read_from_herdrs_record_with_defaults_for_what_is_missing() {
        let full = agent_from(&json!({ "pane_id": "p_1", "agent_status": "working", "display_agent": "✻ refunds", "terminal_title_stripped": "claude", "tokens": { "ctx": "41k" } }));
        assert_eq!((full.pane.as_str(), full.status.as_str(), full.title.as_str(), full.context.as_deref()), ("p_1", "working", "Refunds", Some("41k")));
        let bare = agent_from(&json!({}));
        assert_eq!((bare.pane.as_str(), bare.status.as_str(), bare.title.as_str(), bare.context), ("", "unknown", "Claude", None));
        let titled = agent_from(&json!({ "terminal_title_stripped": "wt1.app" }));
        assert_eq!(titled.title, "Wt1.app", "the board shows every title as title::clean reads it");
        let codex = agent_from(&json!({ "agent": "codex", "terminal_title_stripped": "wt1.app" }));
        assert_eq!(codex.title, "Codex", "a Codex titled with its project alone has named no thread yet");
    }

    #[test]
    fn a_codex_task_on_an_approval_waits_under_needs_you_answered_in_its_space_or_through_the_lead() {
        let mut item = task(Some("idle"), None, 0);
        let herdr = json!({ "agent": "codex", "pane_id": "w1:p1", "agent_status": "idle", "terminal_title": "[ ! ] Action Required | Fix the flaky checkout test | wt1.app", "terminal_title_stripped": "[ ! ] Action Required | Fix the flaky checkout test | wt1.app" });
        item.agent = Some(agent_from(&crate::agent::codex::with_question(herdr, || false, |_| None)));
        assert_eq!(item.group(), Group::NeedsYou, "herdr calls a Codex on its approval idle");
        assert_eq!(item.agent.as_ref().unwrap().title, "Fix the flaky checkout test");
        assert_eq!(item.next_for_you(), Some("answer Codex's prompt in its Space or through the lead"));
        assert_eq!(item.wanted("g").as_deref(), Some("answer Codex's prompt · g goes there"), "the row says it in a few words, as for Claude");
    }

    #[test]
    fn a_codex_task_on_a_start_up_question_waits_under_needs_you_with_what_codex_asks() {
        let mut item = task(Some("idle"), None, 0);
        assert_eq!(item.group(), Group::Idle, "herdr calls a Codex on its trust question idle");
        item.agent = Some(agent_from(&crate::agent::codex::with_question(json!({ "agent": "codex", "pane_id": "w1:p1", "agent_status": "idle" }), || true, |_| Some("  Trust this folder? Codex can read\n› 1. Trust and continue\n  2. Quit".to_string()))));
        assert_eq!(item.group(), Group::NeedsYou);
        assert_eq!(item.next_for_you(), Some("answer Codex in its Space: it asks whether you trust its folder"));
        assert_eq!(item.wanted("g").as_deref(), Some("answer Codex in its Space: it asks whether you trust its folder · g goes there"));
        assert_eq!((item.to_json()["group"].clone(), item.to_json()["next_for_you"].clone()), (json!("NEEDS YOU"), json!("answer Codex in its Space: it asks whether you trust its folder")), "a script that waits for a report reads what holds the task");
    }

    #[test]
    fn a_session_outside_a_task_is_listed_after_the_tasks_with_no_git_facts() {
        let mut session = task(Some("working"), None, 0);
        session.git = None;
        session.phase = None;
        assert!(!session.is_task());
        assert_eq!(session.summary(), "Claude session outside a task worktree");
        assert!(session.group() == Group::Working);
        assert_eq!(session.to_json()["kind"], "session");
        assert!(session.to_json()["git"].is_null() && session.to_json()["push_permission"].is_null() && session.to_json()["phase"].is_null());
        let checkout = Checkout { name: "app".to_string(), changed: 2, free_slots: 1, busy_slots: 3 };
        assert_eq!(checkout.to_json(), json!({ "repo": "app", "changed": 2, "free_worktrees": 1, "busy_worktrees": 3 }));
    }

    #[test]
    fn the_json_keeps_its_fields_and_adds_the_phase() {
        let item = task(Some("idle"), Some("ready"), 2);
        let shown = item.to_json();
        assert_eq!((shown["group"].clone(), shown["phase"]["name"].clone(), shown["phase"]["by"].clone()), (json!("READY TO PUSH"), json!("ready"), json!("test")));
        for field in ["name", "title", "place", "kind", "summary", "agent", "report", "ci", "push_waits", "landed", "git"] {
            assert!(shown.get(field).is_some(), "{field}");
        }
    }

    #[test]
    fn the_json_names_the_permission_and_the_question_the_user_has_to_settle() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        item.permit = Some(crate::permit::Permit::Repo);
        assert_eq!(item.to_json()["push_permission"], "repo");
        item.permit = Some(crate::permit::Permit::Task);
        assert_eq!(item.to_json()["push_permission"], "task");
        item.question = Some(Message {
            id: "q".to_string(), at: 0, from: "billing@web".to_string(), to: "you".to_string(), text: "Which?".to_string(), held: false, report: None, ended: false,
            question: Some(crate::messages::Question { options: vec![("A".to_string(), "a".to_string())], recommend: 1, plan: None, plan_at: None, comment: Vec::new(), answered: false, waits: true, relayed: None, images: Vec::new(), mock: None, open_question: None, secret: None }), about: None, kind: None, landed: None, why: None, forced: false, fyi: false,
        });
        let shown = item.to_json();
        assert_eq!(shown["question"]["kept_for_user"], true);
        assert_eq!(shown["question"]["options"][0]["label"], "A");
        assert_eq!(shown["report"]["summary"], "plan written");
    }

    fn queued(state: &Path, blocked: Option<&str>) -> Vec<Item> {
        let wait = json!({ "task": "web-billing", "repo": "/repos/web", "after": [{ "address": "billing@api", "repo": "/repos/api" }], "prompt": "Use the rounding field", "by": "lead", "at": 4_000_000_000u64, "blocked": blocked });
        crate::state::write(&state.join("after").join("web-billing@web.json"), wait.to_string()).unwrap();
        let mut billing = task(Some("idle"), Some("ready"), 0);
        billing.place = "api".to_string();
        billing.ci = Some(watched(crate::ci::State::Running, true));
        let mut items = vec![billing];
        let shown: Vec<Item> = tasks::waits_shown(state, &items).into_iter().map(|shown| Item::queued_from(shown, None)).collect();
        items.extend(shown);
        items
    }

    #[test]
    fn a_queued_task_shows_under_queued_with_what_it_waits_for() {
        let state = crate::sh::test_dir("status-queued");
        let items = queued(&state, None);
        let item = &items[1];
        assert!(item.is_task() && item.group() == Group::Queued && Group::Queued.title() == "QUEUED");
        assert!(Group::Idle < Group::Queued, "queued tasks come last among the tasks");
        assert_eq!(item.summary(), "Waits for billing in api (ci running). Starts by itself once it is pushed and CI is green.");
        assert_eq!(item.to_json()["waiting"], json!(item.summary()), "kebbie status --json says it in the same words");
        assert_eq!(item.next_for_you(), None);
        let shown = item.to_json();
        assert_eq!((shown["kind"].clone(), shown["group"].clone(), shown["after"][0]["address"].clone(), shown["after"][0]["state"].clone()), (json!("queued"), json!("QUEUED"), json!("billing@api"), json!("ci running")));
        assert!(shown["git"].is_null() && shown["path"].is_null() && shown["workspace"].is_null(), "no worktree, no Space");
        let source = include_str!("status.rs");
        let gather = &source[source.find("\nfn gather_in(").unwrap()..];
        assert!(gather[..gather.find("\n}\n").unwrap()].contains("tasks::waits_shown(state, &items)"), "kebbie status and the board list them");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_queued_task_shows_the_profile_it_will_start_with() {
        let state = crate::sh::test_dir("status-queued-profile");
        let items = queued(&state, None);
        let shown = |configured: Option<&str>| tasks::waits_shown(&state, &items[..1]).into_iter().map(|shown| Item::queued_from(shown, configured).profile).collect::<Vec<_>>();
        assert_eq!(shown(None), [Some(crate::profiles::TASK.to_string())]);
        assert_eq!(shown(Some("kube")), [Some("kube".to_string())], "a wait without --profile starts with task.profile");
        let wait = json!({ "task": "web-billing", "repo": "/repos/web", "after": [{ "address": "billing@api", "repo": "/repos/api" }], "prompt": "Use the rounding field", "profile": "designer", "by": "lead", "at": 4_000_000_000u64 });
        crate::state::write(&state.join("after").join("web-billing@web.json"), wait.to_string()).unwrap();
        assert_eq!(shown(Some("kube")), [Some("designer".to_string())], "its own --profile wins");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_task_with_an_obstacle_being_investigated_shows_it_under_working_and_one_asked_waits_with_its_question() {
        let mut item = task(Some("idle"), Some("blocked"), 1);
        moved(&mut item, &Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        assert_eq!(item.group(), Group::Idle, "a blocked report alone hides under Idle");
        item.obstacle = Some(crate::obstacle::Shown { id: "o1".to_string(), state: crate::obstacle::State::Investigating, text: "the index stores titles only".to_string() });
        assert_eq!(item.group(), Group::Working, "kebbie works on it, so the row shows");
        assert!(item.summary().starts_with("obstacle · investigating · 1 commit"), "{}", item.summary());
        assert_eq!(item.to_json()["obstacle"]["state"], json!("investigating"));
        item.obstacle = Some(crate::obstacle::Shown { state: crate::obstacle::State::Asked, ..item.obstacle.clone().unwrap() });
        assert_eq!(item.group(), Group::Idle, "an obstacle that asked you shows under Needs you once its question is on the row");
        assert!(item.summary().starts_with("obstacle · asked you"));
    }

    #[test]
    fn a_task_blocked_too_long_shows_under_needs_you_with_why_until_a_wait_or_an_obstacle_takes_it() {
        let mut item = task(Some("idle"), Some("blocked"), 1);
        reported(&mut item, "blocked", messages::now() - crate::tasks::BLOCKED_WAIT);
        in_phase(&mut item, Phase::NeedsYou(Why::Blocked));
        assert_eq!(item.group(), Group::NeedsYou, "never back under Waiting for work");
        assert_eq!(item.summary(), "blocked 30m with no wait kebbie can end · answer it or tell the lead · 1 commit");
        item.obstacle = Some(crate::obstacle::Shown { id: "o1".to_string(), state: crate::obstacle::State::Investigating, text: "the index stores titles only".to_string() });
        assert_eq!(item.group(), Group::Working, "an obstacle raised since is kebbie's to work on");
        item.obstacle = None;
        item.waits_on = Some(tasks::WaitsOn { after: vec![("deploy@gitops".to_string(), "working".to_string())], names: Vec::new(), line: "Waits for deploy".to_string() });
        assert_eq!(item.group(), Group::WaitingOn, "a wait recorded since ends by itself");
    }

    #[test]
    fn a_task_takes_up_its_decided_obstacle_under_working_and_a_notice_alone_leaves_it_waiting() {
        let mut item = task(Some("idle"), Some("blocked"), 1);
        moved(&mut item, &Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        item.obstacle = Some(crate::obstacle::Shown { id: "o1".to_string(), state: crate::obstacle::State::Investigating, text: "the index stores titles only".to_string() });
        assert_eq!(item.group(), Group::Working);
        item.obstacle = None;
        moved(&mut item, &Event::TurnBegan { by_user: false });
        assert_eq!(at(&mut item, Some("working")), Group::Idle, "a notice of kebbie's it reads is no work");
        moved(&mut item, &Event::Resumed);
        moved(&mut item, &Event::TurnBegan { by_user: false });
        for status in [Some("working"), Some("idle")] {
            assert_eq!(at(&mut item, status), Group::Working, "the decision delivered and taken up, herdr {status:?}");
        }
        moved(&mut item, &Event::Reported { state: "blocked", head: None, committed: false, pushing: false });
        assert_eq!(item.group(), Group::Idle, "its next blocked report waits again");
    }

    #[test]
    fn the_phones_line_leaves_an_obstacle_to_the_lead_and_the_leads_summary_keeps_it() {
        let mut item = task(Some("idle"), Some("blocked"), 1);
        item.obstacle = Some(crate::obstacle::Shown { id: "o1".to_string(), state: crate::obstacle::State::Investigating, text: "the index stores titles only".to_string() });
        assert!(item.summary().starts_with("obstacle · investigating"), "{}", item.summary());
        assert!(!item.summary_on(Surface::User).contains("obstacle"), "{}", item.summary_on(Surface::User));
    }

    #[test]
    fn a_blocked_wait_shows_under_needs_you_with_its_reason() {
        let state = crate::sh::test_dir("status-blocked");
        let items = queued(&state, Some("billing@api was dropped, so web-billing did not start"));
        let item = &items[1];
        assert!(item.group() == Group::NeedsYou && item.urgency() == 1);
        assert_eq!(item.summary(), "billing@api was dropped, so web-billing did not start");
        assert_eq!(item.next_for_you(), Some("start it anyway or drop the wait"));
        assert_eq!(item.to_json()["blocked"], json!("billing@api was dropped, so web-billing did not start"));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_row_says_in_a_few_words_what_the_user_is_wanted_for_and_nothing_outside_needs_you() {
        let go = "g";
        let mut asked = task(Some("idle"), Some("needs-you"), 0);
        asked.report.as_mut().unwrap().report.as_mut().unwrap().next = "answer: which queue for refund mails, Sidekiq or Solid Queue or inline?".to_string();
        asked.question = Some(messages::fold(r#"{"id":"q1","at":10,"from":"billing@web","to":"lead","text":"Which queue?","state":"asked","question":{"options":[{"label":"A","meaning":"one"},{"label":"B","meaning":"two"}],"recommend":1}}"#).remove(0));
        assert_eq!(asked.wanted(go).as_deref(), Some("answer a question · 2 options"));
        asked.held_messages = held_messages(&messages::fold(&[
            r#"{"id":"m1","at":11,"from":"shop@web","to":"billing@web","text":"a","state":"held","why":"waits for the user's answer to its question"}"#,
            r#"{"id":"m2","at":12,"from":"kebbie","to":"billing@web","text":"b","state":"held","kind":"notice"}"#,
            r#"{"id":"m3","at":13,"from":"lead","to":"shop@web","text":"c","state":"held"}"#,
        ].join("\n")), "billing@web");
        assert_eq!(asked.wanted(go).as_deref(), Some("answer a question · 2 options · held: 1 message"), "a message held behind the question shows on its row");
        asked.held_messages = 0;
        asked.question.as_mut().unwrap().question.as_mut().unwrap().plan = Some("vault:Projects/billing.md".to_string());
        assert_eq!(asked.wanted(go).as_deref(), Some("approve the plan"));
        asked.agent.as_mut().unwrap().status = "blocked".to_string();
        assert_eq!(asked.wanted(go).as_deref(), Some("answer Claude's prompt · g goes there"), "a prompt on screen outranks the question");
        let mut mock = task(Some("idle"), Some("needs-you"), 1);
        mock.report.as_mut().unwrap().report.as_mut().unwrap().next = "approve the mock".to_string();
        assert_eq!(mock.wanted(go).as_deref(), Some("approve the mock"), "the task's own words, whole");
        let mut ready = task(Some("idle"), Some("ready"), 5);
        ready.report.as_mut().unwrap().report.as_mut().unwrap().next = "review the 5 commits and the card, then push and close".to_string();
        for approved in [false, true] {
            ready.git.as_mut().unwrap().approved = approved;
            assert!(ready.group() == Group::ReadyToPush);
            assert_eq!(ready.wanted(go), None, "the group says push, the row asks nothing");
        }
        let mut held = task(Some("idle"), Some("ready"), 0);
        held.held_by_draft = Some("clear the draft in its input box".to_string());
        assert_eq!(held.wanted(go).as_deref(), Some("clear the draft in its input box"));
        let mut answered = task(Some("idle"), Some("needs-you"), 1);
        answered.report.as_mut().unwrap().report.as_mut().unwrap().next = "approve the mock".to_string();
        moved(&mut answered, &Event::TurnBegan { by_user: true });
        answered.agent.as_mut().unwrap().status = "working".to_string();
        assert_eq!(answered.wanted(go), None, "the user answered in its Space");
        let mut waiting = task(Some("idle"), Some("blocked"), 1);
        waiting.report.as_mut().unwrap().report.as_mut().unwrap().next = "nudge the other task".to_string();
        assert_eq!(waiting.wanted(go), None, "blocked on something other than the user");
    }

    #[test]
    fn a_kept_title_is_private_and_replaced_whole_so_a_reader_never_sees_it_half_written() {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        let state = crate::sh::test_dir("titles-private");
        keep_title(&state, "rows@kebbie", "Board task rows");
        let file = state.join(TITLES).join("rows@kebbie");
        let mut reading = std::fs::File::open(&file).unwrap();
        title_of(&state, "rows@kebbie", Some("Refund mails for the shop"), "kebbie", "rows", "wt4.kebbie");
        let mut old = String::new();
        reading.read_to_string(&mut old).unwrap();
        assert_eq!(old, "Board task rows", "the open reader keeps the whole old title");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Refund mails for the shop");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(state.join(TITLES)).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_task_shows_claudes_session_title_without_the_repo_word_and_keeps_it_when_claude_is_gone() {
        let state = crate::sh::test_dir("titles");
        assert_eq!(title_of(&state, "rows@kebbie", Some("Claude Code"), "kebbie", "rows", "wt4.kebbie"), None, "Claude has not named the session yet");
        assert_eq!(title_of(&state, "rows@kebbie", Some("wt4.kebbie"), "kebbie", "rows", "wt4.kebbie"), None, "the terminal's folder is no title");
        assert_eq!(title_of(&state, "rows@kebbie", Some("Kebbie board task rows"), "kebbie", "rows", "wt4.kebbie").as_deref(), Some("Board task rows"));
        assert_eq!(title_of(&state, "rows@kebbie", None, "kebbie", "rows", "wt4.kebbie").as_deref(), Some("Board task rows"), "kept for when its Claude is not running");
        assert_eq!(title_of(&state, "rows@kebbie", Some("codex -c 'model_reasoning_effort=\"medium\"' -c  -c  -c"), "kebbie", "rows", "wt4.kebbie").as_deref(), Some("Board task rows"), "the shell's title for the command it runs is no title");
        assert_eq!(title_of(&state, "rows@kebbie", Some("Codex"), "kebbie", "rows", "wt4.kebbie").as_deref(), Some("Board task rows"));
        keep_title(&state, "cmd@kebbie", "Codex -c 'model_reasoning_effort=\"medium\"' -c  -c  -c");
        assert_eq!(kept_title(&state, "cmd@kebbie"), None, "a command line an older kebbie kept shows the task's name");
        assert_eq!(named(&state, "cmd@kebbie"), "cmd@kebbie", "the start's task line too");
        keep_title(&state, "flaky@app", "Action Required | Fix the flaky checkout test | wt1.app");
        assert_eq!(kept_title(&state, "flaky@app").as_deref(), Some("Fix the flaky checkout test"), "a Codex title kept from an approval keeps its thread title alone");
        keep_title(&state, "flaky@app", "Action Required | wt1.app");
        assert_eq!(kept_title(&state, "flaky@app"), None, "an approval before Codex named its thread is no title");
        keep_title(&state, "banner@app", "Action Required banner on settings page");
        assert_eq!(kept_title(&state, "banner@app").as_deref(), Some("Action Required banner on settings page"), "a Claude title that opens with the same words stays whole");
        let asking = agent_from(&json!({ "agent": "codex", "pane_id": "w1:p1", "agent_status": "idle", "terminal_title_stripped": "[ ! ] Action Required | Fix the flaky checkout test | wt1.app" }));
        assert_eq!(title_of(&state, "flaky@app", Some(&asking.title), "app", "flaky", "wt1.app").as_deref(), Some("Fix the flaky checkout test"));
        assert_eq!(std::fs::read_to_string(state.join(TITLES).join("flaky@app")).unwrap(), "Fix the flaky checkout test", "never an Action Required title on disk");
        let mut item = task(Some("idle"), None, 0);
        assert_eq!(item.titled(), "billing");
        item.title = Some("Refund mails".to_string());
        assert_eq!((item.titled(), item.to_json()["title"].as_str(), item.to_json()["name"].as_str()), ("Refund mails".to_string(), Some("Refund mails"), Some("billing")));
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn a_staged_task_waits_under_ready_to_push_saying_it_is_on_local_main() {
        let mut item = task(Some("idle"), Some("ready"), 2);
        in_phase(&mut item, Phase::Staged { head: Some("abc".to_string()) });
        item.staged = true;
        assert_eq!(item.group(), Group::ReadyToPush);
        assert_eq!(item.summary(), "2 commits · on local main · waiting for your push");
        let shown = item.to_json();
        assert_eq!((shown["staged"].as_bool(), shown["phase"]["name"].as_str()), (Some(true), Some("staged")));
        in_phase(&mut item, Phase::Working);
        assert_eq!(item.summary(), "on local main · waiting for your push · 2 commits", "still on main while its Claude works again");
        item.staged = false;
        assert_eq!(item.to_json()["staged"].as_bool(), Some(false));
    }

    #[test]
    fn phases_are_swept_only_after_a_read_of_every_pool() {
        let state = crate::sh::test_dir("status-sweep");
        for address in ["billing@web", "gone@web"] {
            crate::phase::record(&state, address, "start", &Event::Started { prompted: false });
        }
        let mut billing = task(Some("idle"), None, 0);
        billing.repo = Some(PathBuf::from("/repos/web"));
        let began = messages::now() + 1;
        sweep_phases(&state, std::slice::from_ref(&billing), false, began);
        assert!(crate::phase::load(&state, "gone@web").is_some(), "a pool that could not be read may hold it");
        sweep_phases(&state, std::slice::from_ref(&billing), true, began);
        assert_eq!((crate::phase::load(&state, "billing@web").is_some(), crate::phase::load(&state, "gone@web")), (true, None));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_commit_whose_change_is_on_the_default_branch_stops_counting_before_its_claude_rebases() {
        use crate::tasks::test_support::*;
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let fourth = git(&slot.path, &["rev-parse", "HEAD"]).unwrap();
        commit(&slot.path, "e", "fifth");
        assert_eq!(own_commits(&slot.path, &upstream).unwrap(), 2);
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        pick(&dir, &fourth);
        git(&dir, &["push", "--quiet", "origin", "HEAD"]).unwrap();
        git(&dir, &["fetch", "--quiet", "origin"]).unwrap();
        assert_eq!((crate::repo::ahead_behind(&slot.path, &upstream).unwrap().0, own_commits(&slot.path, &upstream).unwrap()), (2, 1), "the branch still holds fourth, the row counts fifth");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_counts_only_its_own_commits_when_local_main_is_ahead_of_origin() {
        let dir = crate::sh::test_dir("own-commits");
        let commit = |message: &str| {
            std::fs::write(dir.join("file"), message).unwrap();
            git(&dir, &["add", "file"]).unwrap();
            git(&dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", message]).unwrap();
        };
        git(&dir, &["init", "--quiet", "-b", "main"]).unwrap();
        commit("pushed");
        git(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]).unwrap();
        for unpushed in ["local one", "local two", "local three"] {
            commit(unpushed);
        }
        git(&dir, &["checkout", "--quiet", "-b", "task"]).unwrap();
        commit("the task's own");
        assert_eq!(crate::repo::ahead_behind(&dir, "origin/main").unwrap().0, 4, "what a push would land");
        assert_eq!(own_commits(&dir, "origin/main").unwrap(), 1);
        assert_eq!(review_progress(&dir, &Shas::read(&dir, "origin/main").unwrap(), None).map(|(_, files)| files), Some(1));
        git(&dir, &["branch", "--quiet", "-D", "main"]).unwrap();
        assert_eq!(own_commits(&dir, "origin/main").unwrap(), 4, "without a local main the remote one is the fork point");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn refreshed(dir: &Path, state: &Path) -> (Vec<String>, Vec<Item>, Vec<Checkout>) {
        let mut read = (Vec::new(), Vec::new());
        let gits = crate::sh::spawned::gits_during(|| read = gather_in(&[], Vec::new(), BTreeSet::from([dir.to_path_buf()]), Some(state.to_path_buf()), true));
        (gits, read.0, read.1)
    }

    fn with_a_free_slot(dir: &Path) -> PathBuf {
        let free = crate::repo::slot_path(dir, 9);
        git(dir, &["worktree", "add", "--quiet", "--detach", &free.to_string_lossy(), "HEAD"]).unwrap();
        free
    }

    #[test]
    fn a_refresh_lists_each_pool_once_for_its_tasks_and_its_checkout_and_takes_each_head_from_that_list() {
        use crate::tasks::test_support::*;
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let free = with_a_free_slot(&dir);
        let state = state_of(&dir);
        let (gits, items, checkouts) = refreshed(&dir, &state);
        assert_eq!(gits.iter().filter(|run| run.starts_with("worktree list")).count(), 1, "{gits:#?}");
        assert!(!gits.iter().any(|run| run.starts_with("rev-parse")), "{gits:#?}");
        assert_eq!(checkouts.iter().map(|checkout| (checkout.free_slots, checkout.busy_slots)).collect::<Vec<_>>(), [(1, 1)]);
        let billing = items.iter().find(|item| item.name == "billing").unwrap();
        assert_eq!(billing.git.as_ref().map(|git| (git.ahead, git.head.clone())), Some((1, git(&slot.path, &["rev-parse", "HEAD"]).ok())));
        git(&dir, &["worktree", "remove", "--force", &free.to_string_lossy()]).unwrap();
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_refresh_leaves_a_tasks_index_as_it_was_so_a_rebase_there_never_meets_index_lock() {
        use crate::tasks::test_support::*;
        let (dir, origin, slot, _) = task_with_a_commit("billing");
        let state = state_of(&dir);
        std::fs::write(slot.path.join("draft"), "draft").unwrap();
        std::fs::File::options().write(true).open(slot.path.join("d")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        let index = crate::repo::git_dir_of(&slot.path).unwrap().join("index");
        let before = std::fs::read(&index).unwrap();
        let (_, items, _) = refreshed(&dir, &state);
        assert_eq!(items.iter().find(|item| item.name == "billing").and_then(|item| item.git.as_ref()).map(|git| git.changed), Some(1), "the untouched d is not counted, the draft is");
        assert!(before == std::fs::read(&index).unwrap(), "a refresh wrote the index, taking index.lock from whatever git runs in the worktree");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_refresh_reads_commits_again_only_once_head_or_the_default_branch_moves_and_the_working_tree_every_time() {
        use crate::tasks::test_support::*;
        let (dir, origin, slot, upstream) = task_with_a_commit("billing");
        let state = state_of(&dir);
        let (kept, address) = (crate::lead::state_location().unwrap(), peers::address("billing", &name_of(&dir)));
        tasks::record_approval(&kept, &address, &tasks::fingerprint_at(&slot.path, &upstream, "HEAD").unwrap(), tasks::ApprovedBy::Reviewer).unwrap();
        crate::state::write(&crate::review::verdict_file(&kept, &address), crate::review::record("verdict: ok", &git(&dir, &["rev-parse", "HEAD"]).unwrap()).unwrap()).unwrap();
        let reads_commits = |gits: &[String]| gits.iter().filter(|run| ["merge-base", "rev-list", "log", "rev-parse", "show-ref", "diff -U0"].iter().any(|commits| run.starts_with(commits))).cloned().collect::<Vec<_>>();
        let shown = |items: &[Item]| items.iter().find(|item| item.name == "billing").map(|item| (item.git.as_ref().map(|git| (git.ahead, git.behind, git.changed)), item.built.files.clone(), item.review)).unwrap();
        let (first, items, _) = refreshed(&dir, &state);
        assert!(!reads_commits(&first).is_empty());
        let billing = items.iter().find(|item| item.name == "billing").unwrap();
        assert_eq!((billing.git.as_ref().map(|git| git.approved), billing.verdict.as_ref().map(|shown| shown.stale)), (Some(true), Some(true)), "the approval and the verdict on other code are read from the commits too");
        assert_eq!(shown(&items), (Some((1, 0, 0)), vec!["d".to_string()], Some((0, 1))));
        std::fs::write(slot.path.join("draft"), "draft").unwrap();
        let (again, items, _) = refreshed(&dir, &state);
        assert_eq!(reads_commits(&again), Vec::<String>::new(), "nothing a task's commits show moved, so no git reads them again");
        assert_eq!(shown(&items), (Some((1, 0, 1)), vec!["d".to_string()], Some((0, 2))), "an untracked file is read on every refresh");
        commit(&slot.path, "e", "fifth");
        let (_, items, _) = refreshed(&dir, &state);
        assert_eq!(shown(&items), (Some((2, 0, 1)), vec!["d".to_string(), "e".to_string()], Some((0, 3))), "a new HEAD is read afresh");
        upstream_commit(&dir, "elsewhere", "x", "someone else's work");
        let (_, items, _) = refreshed(&dir, &state);
        assert_eq!(shown(&items).0, Some((2, 1, 1)), "a moved default branch is read afresh");
        cleanup(dir, origin, &slot);
    }

    #[test]
    fn what_a_task_asked_since_it_last_started_carries_its_links_answered_or_not() {
        let log = messages::fold(&[
            r#"{"id":"q1","at":1,"from":"pay@web","to":"you","text":"Old run: https://old.example/mock","state":"asked","question":{"options":[{"label":"Yes","meaning":"y","comment":false}],"recommend":1,"answered":true}}"#,
            r#"{"id":"e1","at":2,"from":"kebbie","to":"pay@web","text":"pay ended (done)","state":"ended"}"#,
            r#"{"id":"q2","at":3,"from":"pay@web","to":"you","text":"Approve the mock?\n\nMockup: https://claude.ai/artifact/abc123","state":"asked","question":{"options":[{"label":"Yes","meaning":"y","comment":false}],"recommend":1,"answered":true}}"#,
            r#"{"id":"q3","at":4,"from":"search@web","to":"you","text":"Other: https://other.example","state":"asked","question":{"options":[{"label":"Yes","meaning":"y","comment":false}],"recommend":1}}"#,
        ].join("\n"));
        assert!(include_str!("status.rs").contains(concat!("asked: asked_since_start(&log, ", "&address),")), "gather gives each task what it asked");
        assert_eq!(asked_since_start(&log, "pay@web"), "Approve the mock?\n\nMockup: https://claude.ai/artifact/abc123", "an answered question counts, one from before its last end and another task's do not");
    }

}

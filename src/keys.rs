use std::collections::HashMap;
use std::sync::OnceLock;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ctx {
    Work,
    Backlog,
    Areas,
    Routines,
    Settings,
    Card,
    Beside,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Act {
    Options,
    ItemOptions,
    Move,
    Switch,
    Subtasks,
    StepSubtask,
    WorkPage,
    BacklogPage,
    AreasPage,
    RoutinesPage,
    SettingsPage,
    Lead,
    HideChat,
    Messages,
    Hub,
    Journeys,
    Progress,
    Help,
    Inbox,
    Next,
    New,
    Go,
    Chat,
    Review,
    Card,
    Note,
    Server,
    Worker,
    SendReview,
    Permit,
    Rebase,
    Follow,
    Tidy,
    Push,
    Stage,
    Done,
    DismissCi,
    RerunCi,
    Park,
    Reset,
    Drop,
    StartAt,
    Refresh,
    Away,
    Update,
    RestartLead,
    Filter,
    AreaRefresh,
    Log,
    Edit,
    Pause,
    Delete,
    Fullscreen,
    OpenImage,
    Back,
    Close,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Default {
    Char(char),
    Fixed(&'static [KeyCode], &'static str),
    Shift(&'static [KeyCode], &'static str),
    CtrlC,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hint {
    No,
    Full,
    Both,
}

pub struct Binding {
    pub act: Act,
    pub on: &'static [Ctx],
    #[cfg_attr(not(test), allow(dead_code))]
    pub help: &'static str,
    pub hint: Hint,
}

use Ctx::{Areas, Backlog, Beside, Card, Routines, Settings, Work};

const BOARD: &[Ctx] = &[Work, Backlog];
const ALL: &[Ctx] = &[Work, Backlog, Areas, Routines];
const PAGES: &[Ctx] = &[Work, Backlog, Areas, Routines, Settings];

impl Act {
    pub const EVERY: [Act; 57] = [
        Act::Options, Act::ItemOptions, Act::Move, Act::Switch, Act::Subtasks, Act::StepSubtask, Act::WorkPage, Act::BacklogPage, Act::AreasPage, Act::RoutinesPage, Act::SettingsPage, Act::Lead, Act::HideChat, Act::Messages, Act::Hub, Act::Journeys, Act::Progress, Act::Help, Act::Inbox, Act::Next, Act::New, Act::Go, Act::Chat,
        Act::Review, Act::Card, Act::Note, Act::Server, Act::Worker, Act::SendReview, Act::Permit, Act::Rebase, Act::Follow, Act::Tidy, Act::Push, Act::Stage, Act::Done, Act::DismissCi, Act::RerunCi, Act::Park, Act::Reset, Act::Drop, Act::StartAt, Act::Refresh, Act::Away,
        Act::Update, Act::RestartLead, Act::Filter, Act::AreaRefresh, Act::Log, Act::Edit, Act::Pause, Act::Delete, Act::Fullscreen, Act::OpenImage, Act::Back, Act::Close, Act::Quit,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Act::Options => "options",
            Act::ItemOptions => "item_options",
            Act::Move => "move",
            Act::Switch => "switch",
            Act::Subtasks => "subtasks",
            Act::StepSubtask => "step_subtask",
            Act::WorkPage => "work_page",
            Act::BacklogPage => "backlog_page",
            Act::AreasPage => "areas_page",
            Act::RoutinesPage => "routines_page",
            Act::SettingsPage => "settings_page",
            Act::Lead => "lead",
            Act::HideChat => "hide_chat",
            Act::Messages => "messages",
            Act::Hub => "hub",
            Act::Journeys => "journeys",
            Act::Progress => "progress",
            Act::Help => "help",
            Act::Inbox => "inbox",
            Act::Next => "next",
            Act::New => "new",
            Act::Go => "go",
            Act::Chat => "chat",
            Act::Review => "review",
            Act::Card => "card",
            Act::Note => "note",
            Act::Server => "server",
            Act::Worker => "worker",
            Act::SendReview => "send_review",
            Act::Permit => "permit",
            Act::Rebase => "rebase",
            Act::Follow => "follow",
            Act::Tidy => "tidy",
            Act::Push => "push",
            Act::Stage => "try",
            Act::Done => "done",
            Act::DismissCi => "dismiss_ci",
            Act::RerunCi => "rerun_ci",
            Act::Park => "park",
            Act::Reset => "reset",
            Act::Drop => "drop",
            Act::StartAt => "start_at",
            Act::Refresh => "refresh",
            Act::Away => "away",
            Act::Update => "update",
            Act::RestartLead => "restart_lead",
            Act::Filter => "filter",
            Act::AreaRefresh => "area_refresh",
            Act::Log => "log",
            Act::Edit => "edit",
            Act::Pause => "pause",
            Act::Delete => "delete",
            Act::Fullscreen => "fullscreen",
            Act::OpenImage => "open_image",
            Act::Back => "back",
            Act::Close => "close",
            Act::Quit => "quit",
        }
    }

    fn default(self) -> Default {
        match self {
            Act::Options => Default::Fixed(&[KeyCode::Enter], "⏎"),
            Act::Move => Default::Fixed(&[KeyCode::Up, KeyCode::Down, KeyCode::Char('k'), KeyCode::Char('j')], "↑ ↓ j k"),
            Act::Switch => Default::Fixed(&[KeyCode::Left, KeyCode::Right], "← →"),
            Act::Subtasks => Default::Fixed(&[KeyCode::Char(' ')], "space"),
            Act::StepSubtask => Default::Shift(&[KeyCode::Up, KeyCode::Down], "shift ↑↓"),
            Act::Lead => Default::Fixed(&[KeyCode::Tab, KeyCode::BackTab], "tab"),
            Act::Back => Default::Fixed(&[KeyCode::Esc], "esc"),
            Act::Fullscreen => Default::Fixed(&[KeyCode::Char('f')], "f"),
            Act::OpenImage => Default::Fixed(&[KeyCode::Char('o')], "o"),
            Act::Quit => Default::CtrlC,
            Act::WorkPage => Default::Char('1'),
            Act::BacklogPage => Default::Char('2'),
            Act::AreasPage => Default::Char('3'),
            Act::RoutinesPage => Default::Char('4'),
            Act::SettingsPage => Default::Char(','),
            Act::HideChat => Default::Char('h'),
            Act::Messages => Default::Char('m'),
            Act::Hub => Default::Char('H'),
            Act::Journeys => Default::Char('T'),
            Act::Progress => Default::Char('P'),
            Act::Help => Default::Char('?'),
            Act::Inbox => Default::Char('i'),
            Act::Next => Default::Char('N'),
            Act::New => Default::Char('n'),
            Act::Go => Default::Char('g'),
            Act::Chat => Default::Char('c'),
            Act::Review => Default::Char('r'),
            Act::Card => Default::Char('s'),
            Act::Note => Default::Char('V'),
            Act::Server => Default::Char('w'),
            Act::Worker => Default::Char('b'),
            Act::SendReview => Default::Char('v'),
            Act::Permit => Default::Char('a'),
            Act::Rebase => Default::Char('e'),
            Act::Follow => Default::Char('u'),
            Act::Tidy => Default::Char('t'),
            Act::Push => Default::Char('p'),
            Act::Stage => Default::Char('M'),
            Act::Done => Default::Char('d'),
            Act::DismissCi => Default::Char('C'),
            Act::RerunCi => Default::Char('G'),
            Act::Park => Default::Char('Z'),
            Act::Reset => Default::Char('z'),
            Act::Drop => Default::Char('x'),
            Act::StartAt => Default::Char('l'),
            Act::Refresh => Default::Char('R'),
            Act::Away => Default::Char('A'),
            Act::Update => Default::Char('U'),
            Act::RestartLead => Default::Char('L'),
            Act::Filter => Default::Char('/'),
            Act::AreaRefresh => Default::Char('b'),
            Act::Log => Default::Char('l'),
            Act::Edit => Default::Char('e'),
            Act::Pause => Default::Char('p'),
            Act::Delete => Default::Char('D'),
            Act::Close => Default::Char('q'),
            Act::ItemOptions => Default::Char('o'),
        }
    }

    pub fn remappable(self) -> bool {
        matches!(self.default(), Default::Char(_))
    }
}

// One table for every key on the board: the handlers, the option menus, ? help, the hint line and the mouse all read it.
pub const TABLE: &[Binding] = &[
    Binding { act: Act::Options, on: &[Work], help: "options for the selected task", hint: Hint::Both },
    Binding { act: Act::Options, on: &[Backlog], help: "the selected item's card: its sections and open questions, which you answer there; an ongoing note's card; on a row kebbie keeps or a Linear issue, its options", hint: Hint::Both },
    Binding { act: Act::ItemOptions, on: &[Backlog], help: "options for the selected backlog item, each one explained", hint: Hint::No },
    Binding { act: Act::Options, on: &[Areas], help: "actions for the selected area (in the detail: run the selected action)", hint: Hint::Both },
    Binding { act: Act::Switch, on: &[Work], help: "→ hands the keys to the card beside the tasks, which ↑ ↓ pgup pgdn scroll: from a task row the task's own card, from a subtask row that subtask's card; ← or esc hand them back to the rows they came from; on a narrow board, with no card beside, → does nothing", hint: Hint::No },
    Binding { act: Act::Subtasks, on: &[Work], help: "space steps into the selected task's subtask rows: ↑ ↓ step them and the card beside the tasks is the highlighted subtask's; esc steps back out to the tasks; on a task without subtasks space does nothing", hint: Hint::No },
    Binding { act: Act::StepSubtask, on: &[Beside], help: "on a subtask's card beside the tasks: the previous or next subtask of the same task, its card from the top, with the subtask row following; nothing at the first or last, nor on a task's own card", hint: Hint::No },
    Binding { act: Act::Options, on: &[Routines], help: "options for the selected routine (on a narrow board: open it, then options)", hint: Hint::No },
    Binding { act: Act::Switch, on: &[Areas], help: "list · detail", hint: Hint::No },
    Binding { act: Act::Move, on: ALL, help: "move", hint: Hint::No },
    Binding { act: Act::Move, on: &[Card], help: "in the card window: scroll", hint: Hint::No },
    Binding { act: Act::WorkPage, on: PAGES, help: "the work page", hint: Hint::No },
    Binding { act: Act::BacklogPage, on: PAGES, help: "the backlog page: the backlog's items whole across the width, with their own keys", hint: Hint::No },
    Binding { act: Act::AreasPage, on: PAGES, help: "the areas page", hint: Hint::No },
    Binding { act: Act::RoutinesPage, on: PAGES, help: "the routines page; ⚠ on its tab counts the runs whose findings wait for you", hint: Hint::No },
    Binding { act: Act::SettingsPage, on: ALL, help: "the settings page: every key kebbie config shows, with its value, the layer it comes from and what it does, changed in place", hint: Hint::No },
    Binding { act: Act::Lead, on: ALL, help: "move focus to the lead's chat, showing it first when it is hidden", hint: Hint::Full },
    Binding { act: Act::HideChat, on: BOARD, help: "hide or show the lead's chat: hidden, it runs on and the board takes the whole width (on the board in the lead Space)", hint: Hint::Full },
    Binding { act: Act::Inbox, on: ALL, help: "inbox: the questions waiting on you, one at a time with tab to the next; ↑ ↓ j k (and ← → in a plan) pick an answer and ⏎ sends it, pgup pgdn scroll the question or the plan, or its letter (a c r x, 1-9, w) answers directly; an answer with a comment opens the comment box, esc back to the answers; o opens a plan file, g goes to the task's Space", hint: Hint::Both },
    Binding { act: Act::Next, on: BOARD, help: "next: what needs you, in the order to do it: what is stopped on you, what to push in which order, what to read; ⏎ opens or does the selected one, P pushes the push group in that order after a window that shows it, stopping at the first that fails", hint: Hint::No },
    Binding { act: Act::Messages, on: BOARD, help: "messages at the bottom: one line, then open with ↑ ↓ moving through them and ⏎ reading one (esc back to the tasks), then hidden", hint: Hint::Full },
    Binding { act: Act::Hub, on: BOARD, help: "the kebbie hub, to see this board on your phone: not connected, choose the kebbie hub or your own and connect through the browser (a link, a code to check and a QR code); connected, this machine on its hub, when the board last went out and where to sign in to see it, n to rename it, l to leave", hint: Hint::No },
    Binding { act: Act::Journeys, on: BOARD, help: "task journeys: serves a page of every task's phases over time (queue, setup, agent working, waiting on you, waiting for push, CI) at this machine's address and copies its link; open it in your browser", hint: Hint::No },
    Binding { act: Act::Progress, on: BOARD, help: "on a project's board, its progress page: serves a page of what the project's tasks built, with each landed card and its screenshots, what runs, what waits on you and its mocks, at this machine's address while the board runs, and copies its link", hint: Hint::No },
    Binding { act: Act::Filter, on: BOARD, help: "filter the selected column: type part of a name, ⏎ keeps it, esc clears it", hint: Hint::No },
    Binding { act: Act::New, on: &[Work], help: "new task", hint: Hint::No },
    Binding { act: Act::New, on: &[Backlog], help: "on the Backlog page: a new item, one line the lead writes out (a new task when no backlog takes new items)", hint: Hint::No },
    Binding { act: Act::Go, on: BOARD, help: "go to the task's Space, or start the backlog item", hint: Hint::No },
    Binding { act: Act::Chat, on: &[Work], help: "chat: message the task's Claude; while it works the message waits for its turn to end, tab steers instead (stops its turn and sends at once), and ↑ picks a queued one to change (e), steer with (S) or drop (x)", hint: Hint::No },
    Binding { act: Act::Review, on: &[Work], help: "open the task's review next to its Claude, or go to the one already open", hint: Hint::No },
    Binding { act: Act::Card, on: &[Work], help: "the task's waiting question in the questions window, else its sign-off card with its images in a window: ← → image, ↑ ↓ scroll, p goes on to push; a task with nothing to push shows its card with kebbie's offer to close it, and d closes it", hint: Hint::No },
    Binding { act: Act::Note, on: &[Work], help: "the task's vault note in a window, its markdown rendered: headings, lists, code blocks, tables, and wikilinks as their words; ↑ ↓ pgup pgdn scroll, esc back", hint: Hint::No },
    Binding { act: Act::Server, on: &[Work], help: "start or stop the task's dev server (worktree.dev_server); its address shows in the task's details (worktree.dev_url)", hint: Hint::No },
    Binding { act: Act::Worker, on: &[Work], help: "start or stop the task's worker (worktree.dev_worker)", hint: Hint::No },
    Binding { act: Act::SendReview, on: &[Work], help: "the review menu: v sends the task to its reviewer (review.profile), or withdraws it while it is in review; s and o ask for the second opinion review.second names; i reads its points", hint: Hint::No },
    Binding { act: Act::Permit, on: &[Work], help: "let kebbie push the task under your permission, or take that back", hint: Hint::No },
    Binding { act: Act::Rebase, on: &[Work], help: "rebase the task onto main now, without pushing; offered when it is behind, and a conflict goes to its Claude", hint: Hint::No },
    Binding { act: Act::Follow, on: &[Work], help: "keep the task rebased on main: the keeper rebases it when main moves, while its Claude is idle and its files are committed; or switch that off", hint: Hint::No },
    Binding { act: Act::Tidy, on: &[Work], help: "tidy commits: its Claude reshapes them by the rules skill", hint: Hint::No },
    Binding { act: Act::Push, on: &[Work, Card], help: "push: its card and commits, all or the first few; joins its repo's push line, or leaves it when already in", hint: Hint::No },
    Binding { act: Act::Stage, on: &[Work], help: "put a ready task's commits on local main, unpushed, to try them from the main checkout (repos with worktree.stage_on_main); on a staged task, take them off again", hint: Hint::No },
    Binding { act: Act::Done, on: &[Work, Card], help: "done: after you pushed elsewhere, or for a task with nothing to push; on one that built nothing it names and discards its uncommitted changes (asks first)", hint: Hint::No },
    Binding { act: Act::DismissCi, on: &[Work], help: "dismiss the red CI of a pushed task when the failure is not the code's: kept on record, and the task closes once its commits are on main (asks first)", hint: Hint::No },
    Binding { act: Act::RerunCi, on: &[Work], help: "re-run CI for a pushed task whose run failed or was cancelled: gh runs those runs again, and the task closes once they are green", hint: Hint::No },
    Binding { act: Act::Park, on: &[Work], help: "park the task until later (tomorrow, Monday, a date, or until you bring it back): it leaves its group, the lead's summaries and your notifications and keeps working; on a parked task, bring it back now", hint: Hint::No },
    Binding { act: Act::Reset, on: &[Work], help: "reset the task: its work goes, its backlog item returns (asks first)", hint: Hint::No },
    Binding { act: Act::Drop, on: &[Work], help: "drop the task (asks first)", hint: Hint::No },
    Binding { act: Act::StartAt, on: BOARD, help: "start later: a queued task or a backlog item starts at the time you type (15:00, tomorrow 09:00, fri 09:00, 24 oct 09:00, in 2h)", hint: Hint::No },
    Binding { act: Act::Refresh, on: BOARD, help: "ask the lead to refresh the backlog", hint: Hint::No },
    Binding { act: Act::Away, on: BOARD, help: "away mode on or off: the lead settles how-questions and keeps what-questions for you", hint: Hint::No },
    Binding { act: Act::Update, on: BOARD, help: "update everything to the latest (kebbie update); ↑ at the bottom shows when there is a newer version", hint: Hint::No },
    Binding { act: Act::RestartLead, on: BOARD, help: "restart the lead on the installed kebbie: offers a new conversation or resuming this one; refused while it works, asks, holds text you have not sent or has background work running", hint: Hint::No },
    Binding { act: Act::Go, on: &[Areas], help: "open the area's Space", hint: Hint::No },
    Binding { act: Act::New, on: &[Areas], help: "new task in its repo, with its notes", hint: Hint::No },
    Binding { act: Act::AreaRefresh, on: &[Areas], help: "ask the lead to refresh its backlog", hint: Hint::No },
    Binding { act: Act::Log, on: &[Areas], help: "its vault log", hint: Hint::No },
    Binding { act: Act::Permit, on: &[Areas], help: "let kebbie push the repo's ready tasks, or take that back", hint: Hint::No },
    Binding { act: Act::Push, on: &[Areas], help: "push main when it is ahead (asks first)", hint: Hint::No },
    Binding { act: Act::New, on: &[Routines], help: "new routine: five steps, then the table it adds to config.toml", hint: Hint::No },
    Binding { act: Act::Go, on: &[Routines], help: "run the routine now, unless its last run's task is still open", hint: Hint::No },
    Binding { act: Act::Edit, on: &[Routines], help: "edit the routine: the same five steps with its values, saved in the file it is in", hint: Hint::No },
    Binding { act: Act::Pause, on: &[Routines], help: "pause the routine, or resume it (enabled = false in its table)", hint: Hint::No },
    Binding { act: Act::Card, on: &[Routines], help: "the last run's report: its task's sign-off card, or its outcome and summary", hint: Hint::No },
    Binding { act: Act::Delete, on: &[Routines], help: "delete the routine's table from its file (asks first)", hint: Hint::No },
    Binding { act: Act::Fullscreen, on: &[Card], help: "in the card window and in a question with pictures: the selected image alone over the whole board, as large as it fits (← → between images; esc, q or f back)", hint: Hint::No },
    Binding { act: Act::Switch, on: &[Card], help: "in the card window and the fullscreen image: the previous or next image", hint: Hint::No },
    Binding { act: Act::OpenImage, on: &[Card], help: "in the card window and in a question with pictures: open the selected image in the system viewer (not over SSH, and on Linux only with a display)", hint: Hint::No },
    Binding { act: Act::Help, on: ALL, help: "these keys", hint: Hint::Both },
    Binding { act: Act::Back, on: &[Work, Backlog, Areas, Routines, Card], help: "one step back: close a window, a menu or the filter; at the top, close the board when it is an overlay", hint: Hint::No },
    Binding { act: Act::Close, on: &[Work, Backlog, Areas, Routines, Card], help: "close the current view like esc; at the top, close an overlay board", hint: Hint::No },
    Binding { act: Act::Quit, on: ALL, help: "twice within 2 s: quit the board", hint: Hint::No },
];

pub type Hints = Vec<(String, &'static str, KeyCode)>;

pub const LEAD_ONLY: &[Act] = &[Act::HideChat];

// Action ids kebbie no longer has: a config that still names one is read without a word, as if it did not.
const RETIRED: &[&str] = &["reports"];

pub struct Keys {
    chars: HashMap<Act, char>,
}

pub fn ctrl_c(key: &KeyEvent) -> bool {
    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
}

impl Keys {
    pub fn defaults() -> Keys {
        Keys { chars: Act::EVERY.iter().filter_map(|act| match act.default() { Default::Char(key) => Some((*act, key)), _ => None }).collect() }
    }

    pub fn with(entries: &[(String, String)]) -> (Keys, Vec<String>) {
        let mut keys = Keys::defaults();
        let mut errors = Vec::new();
        let mut wanted: Vec<(Act, char)> = Vec::new();
        for (name, value) in entries.iter().filter(|(name, _)| !RETIRED.contains(&name.as_str())) {
            let name = if name == "stage" { "try" } else { name.as_str() };
            let Some(act) = Act::EVERY.into_iter().find(|act| act.id() == name) else {
                errors.push(format!("keys.{name}: not an action; the actions are {}", Act::EVERY.iter().filter(|act| act.remappable()).map(|act| act.id()).collect::<Vec<_>>().join(", ")));
                continue;
            };
            if !act.remappable() {
                errors.push(format!("keys.{name}: {} stays on {}; only actions on a plain character move", act.id(), keys.label(act)));
                continue;
            }
            let mut characters = value.chars();
            match (characters.next(), characters.next()) {
                (Some(key), None) if !key.is_control() && !key.is_whitespace() => wanted.push((act, key)),
                _ => errors.push(format!("keys.{name}: \"{value}\" is not one plain character")),
            }
        }
        for (act, key) in &wanted {
            keys.chars.insert(*act, *key);
        }
        for (act, key) in &wanted {
            if let Some(other) = keys.taken_by(*act, *key) {
                errors.push(format!("keys.{}: {key} is taken by {}", act.id(), other.id()));
                let default = match act.default() { Default::Char(default) => default, _ => continue };
                keys.chars.insert(*act, default);
            }
        }
        let clashing: Vec<Act> = wanted.iter().map(|(act, _)| *act).filter(|act| keys.taken_by(*act, keys.char(*act)).is_some()).collect();
        for act in clashing {
            let default = match act.default() { Default::Char(default) => default, _ => continue };
            keys.chars.insert(act, default);
        }
        (keys, errors)
    }

    fn taken_by(&self, act: Act, key: char) -> Option<Act> {
        let places: Vec<Ctx> = TABLE.iter().filter(|row| row.act == act).flat_map(|row| row.on.iter().copied()).collect();
        Act::EVERY.into_iter().filter(|other| *other != act && self.codes(*other).contains(&KeyCode::Char(key)))
            .find(|other| TABLE.iter().any(|row| row.act == *other && row.on.iter().any(|ctx| places.contains(ctx))))
    }

    pub fn char(&self, act: Act) -> char {
        self.chars.get(&act).copied().unwrap_or(' ')
    }

    pub fn codes(&self, act: Act) -> Vec<KeyCode> {
        match act.default() {
            Default::Char(_) => vec![KeyCode::Char(self.char(act))],
            Default::Fixed(codes, _) | Default::Shift(codes, _) => codes.to_vec(),
            Default::CtrlC => Vec::new(),
        }
    }

    pub fn label(&self, act: Act) -> String {
        match act.default() {
            Default::Char(_) => self.char(act).to_string(),
            Default::Fixed(_, label) | Default::Shift(_, label) => label.to_string(),
            Default::CtrlC => "ctrl+c".to_string(),
        }
    }

    pub fn code(&self, act: Act) -> KeyCode {
        self.codes(act).first().copied().unwrap_or(KeyCode::Null)
    }

    // The action a key press means here; ctrl+c and the shift keys are the only ones read with their modifier.
    pub fn act(&self, ctx: Ctx, key: &KeyEvent) -> Option<Act> {
        if ctrl_c(key) {
            return Some(Act::Quit);
        }
        let shifted = key.modifiers.contains(KeyModifiers::SHIFT);
        TABLE.iter().filter(|row| row.on.contains(&ctx) && row.act != Act::Quit).map(|row| row.act)
            .find(|act| self.codes(*act).contains(&key.code) && (shifted || !matches!(act.default(), Default::Shift(..))))
    }

    #[cfg(test)]
    pub fn help(&self, page: &[Ctx], lead: bool) -> Vec<(String, &'static str)> {
        TABLE.iter().filter(|row| row.on.iter().any(|ctx| page.contains(ctx)) && (lead || !LEAD_ONLY.contains(&row.act))).map(|row| (self.label(row.act), row.help)).collect()
    }

    pub fn hints(&self, page: Ctx, lead: bool) -> (Hints, Hints) {
        let entry = |row: &Binding| {
            let key = self.label(row.act);
            (key, hint_word(row.act), self.code(row.act))
        };
        let rows: Vec<&Binding> = TABLE.iter().filter(|row| row.on.contains(&page) && row.hint != Hint::No && (lead || !LEAD_ONLY.contains(&row.act))).collect();
        (rows.iter().map(|row| entry(row)).collect(), rows.iter().filter(|row| row.hint == Hint::Both).map(|row| entry(row)).collect())
    }

    pub fn reserved(&self) -> Vec<char> {
        let mut keys: Vec<char> = TABLE.iter().filter(|row| row.on.contains(&Areas) && row.act != Act::Quit).flat_map(|row| self.codes(row.act))
            .filter_map(|code| match code { KeyCode::Char(key) => Some(key), _ => None }).collect();
        keys.sort();
        keys.dedup();
        keys
    }

    pub fn describe(&self, errors: &[String]) -> Vec<String> {
        let mut lines: Vec<String> = Act::EVERY.iter().filter(|act| act.remappable()).map(|act| {
            let default = match act.default() { Default::Char(key) => key, _ => ' ' };
            let layer = if self.char(*act) == default { "default" } else { "machine config" };
            format!("keys.{} = {:?}  ({layer})", act.id(), self.char(*act).to_string())
        }).collect();
        lines.extend(errors.iter().map(|error| format!("  ignored: {error}")));
        lines
    }
}

pub fn hint_word(act: Act) -> &'static str {
    match act {
        Act::Options => "options",
        Act::Inbox => "inbox",
        Act::Messages => "messages",
        Act::Lead => "lead",
        Act::HideChat => "chat",
        Act::Help => "keys",
        _ => act.id(),
    }
}

static MAP: OnceLock<Keys> = OnceLock::new();

// The keys in effect: the defaults with config.toml's [keys]; tests always see the defaults.
pub fn map() -> &'static Keys {
    MAP.get_or_init(|| {
        if cfg!(test) {
            return Keys::defaults();
        }
        let entries = crate::config::load_machine(&crate::config::path()).map(|machine| machine.keys).unwrap_or_default();
        Keys::with(&entries).0
    })
}

pub fn key(act: Act) -> char {
    map().char(act)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn writing_a_backlog_item_out_has_no_key() {
        let keys = Keys::defaults();
        for ctx in [Backlog, Card] {
            for letter in ['w', 'W'] {
                assert_eq!(keys.act(ctx, &KeyEvent::new(KeyCode::Char(letter), KeyModifiers::NONE)), None, "{letter} on {ctx:?}");
            }
        }
        assert!(Act::EVERY.iter().all(|act| !act.id().starts_with("write")), "no write action to bind in config");
    }

    #[test]
    fn shift_up_and_down_step_subtasks_on_the_card_beside_and_stay_moves_elsewhere() {
        let keys = Keys::defaults();
        let shift = |code| KeyEvent::new(code, KeyModifiers::SHIFT);
        assert_eq!((keys.act(Beside, &shift(KeyCode::Up)), keys.act(Beside, &shift(KeyCode::Down))), (Some(Act::StepSubtask), Some(Act::StepSubtask)));
        assert_eq!(keys.act(Beside, &KeyEvent::from(KeyCode::Up)), None, "plain ↑ is not the shift key");
        assert_eq!((keys.act(Work, &shift(KeyCode::Up)), keys.act(Card, &shift(KeyCode::Down))), (Some(Act::Move), Some(Act::Move)));
        assert!(!Act::StepSubtask.remappable() && keys.label(Act::StepSubtask) == "shift ↑↓");
    }

    #[test]
    fn the_try_action_reads_its_older_name_stage_too() {
        let (keys, errors) = Keys::with(&entries(&[("stage", "J")]));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(keys.codes(Act::Stage), vec![KeyCode::Char('J')]);
        assert_eq!(Act::Stage.id(), "try");
    }

    #[test]
    fn every_action_has_a_row_and_every_row_one_action_with_one_key_per_place() {
        for act in Act::EVERY {
            assert!(TABLE.iter().any(|row| row.act == act), "{} has no row", act.id());
        }
        let keys = Keys::defaults();
        for ctx in [Work, Backlog, Areas, Routines, Settings, Card, Beside] {
            let mut seen: Vec<(KeyCode, Act)> = Vec::new();
            for row in TABLE.iter().filter(|row| row.on.contains(&ctx)) {
                for code in keys.codes(row.act) {
                    let clash = seen.iter().find(|(other, act)| *other == code && *act != row.act && row.act != Act::Quit && *act != Act::Quit);
                    assert!(clash.is_none(), "{:?} is both {} and {} in {ctx:?}", code, row.act.id(), clash.unwrap().1.id());
                    seen.push((code, row.act));
                }
            }
        }
        let ids: Vec<&str> = Act::EVERY.iter().map(|act| act.id()).collect();
        assert_eq!(ids.len(), ids.iter().collect::<std::collections::HashSet<_>>().len());
    }

    #[test]
    fn the_new_map_puts_inbox_new_chat_push_and_filter_on_their_letters() {
        let keys = Keys::defaults();
        let at = |ctx, code| keys.act(ctx, &KeyEvent::from(code));
        assert_eq!(at(Work, KeyCode::Char('i')), Some(Act::Inbox));
        assert_eq!(at(Work, KeyCode::Char('n')), Some(Act::New));
        assert_eq!(at(Backlog, KeyCode::Char('n')), Some(Act::New));
        assert_eq!(at(Work, KeyCode::Char('c')), Some(Act::Chat));
        assert_eq!(at(Work, KeyCode::Char('p')), Some(Act::Push));
        assert_eq!(at(Work, KeyCode::Char('/')), Some(Act::Filter));
        assert_eq!(at(Work, KeyCode::Char('q')), Some(Act::Close));
        assert_eq!(at(Work, KeyCode::Esc), Some(Act::Back));
        assert_eq!(at(Work, KeyCode::Char('s')), Some(Act::Card), "s shows the card");
        assert_eq!((at(Work, KeyCode::Char('l')), at(Backlog, KeyCode::Char('l')), at(Areas, KeyCode::Char('l'))), (Some(Act::StartAt), Some(Act::StartAt), Some(Act::Log)), "l starts later on the board and is the log on the areas page");
        assert_eq!(at(Areas, KeyCode::Char('b')), Some(Act::AreaRefresh));
        assert_eq!(at(Work, KeyCode::Char('b')), Some(Act::Worker));
        assert_eq!(keys.act(Work, &KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)), Some(Act::Quit));
    }

    #[test]
    fn the_routines_page_is_4_everywhere_and_has_its_own_letters() {
        let keys = Keys::defaults();
        let at = |ctx, code| keys.act(ctx, &KeyEvent::from(code));
        for ctx in [Work, Backlog, Areas, Routines] {
            assert_eq!(at(ctx, KeyCode::Char('4')), Some(Act::RoutinesPage), "{ctx:?}");
            assert_eq!((at(ctx, KeyCode::Char('2')), at(ctx, KeyCode::Char('3'))), (Some(Act::BacklogPage), Some(Act::AreasPage)), "{ctx:?}");
        }
        assert_eq!((at(Routines, KeyCode::Char('e')), at(Routines, KeyCode::Char('p')), at(Routines, KeyCode::Char('D'))), (Some(Act::Edit), Some(Act::Pause), Some(Act::Delete)));
        assert_eq!((at(Routines, KeyCode::Char('g')), at(Routines, KeyCode::Char('s')), at(Routines, KeyCode::Char('n'))), (Some(Act::Go), Some(Act::Card), Some(Act::New)));
        assert_eq!((at(Work, KeyCode::Char('e')), at(Work, KeyCode::Char('p')), at(Areas, KeyCode::Char('D'))), (Some(Act::Rebase), Some(Act::Push), None), "edit, pause and delete live on the Routines page alone");
        assert_eq!(Keys::with(&entries(&[("pause", "P")])).0.act(Routines, &KeyEvent::from(KeyCode::Char('P'))), Some(Act::Pause));
    }

    #[test]
    fn f_and_o_act_in_the_card_window_only_next_to_its_scroll_push_and_close() {
        let keys = Keys::defaults();
        let at = |ctx, code| keys.act(ctx, &KeyEvent::from(code));
        for ctx in [Work, Backlog, Areas] {
            assert_eq!(at(ctx, KeyCode::Char('f')), None, "{ctx:?}");
        }
        assert_eq!((at(Work, KeyCode::Char('o')), at(Backlog, KeyCode::Char('o')), at(Areas, KeyCode::Char('o'))), (None, Some(Act::ItemOptions), None), "on the Backlog page o is an item's options, as ⏎ opens its card");
        assert_eq!(at(Card, KeyCode::Char('f')), Some(Act::Fullscreen));
        assert_eq!(at(Card, KeyCode::Char('o')), Some(Act::OpenImage));
        assert_eq!(at(Card, KeyCode::Char('p')), Some(Act::Push));
        assert_eq!(at(Card, KeyCode::Down), Some(Act::Move));
        assert_eq!(at(Card, KeyCode::Right), Some(Act::Switch));
        assert_eq!((at(Card, KeyCode::Esc), at(Card, KeyCode::Char('q'))), (Some(Act::Back), Some(Act::Close)));
        assert!(!Act::Fullscreen.remappable() && !Act::OpenImage.remappable(), "keys inside a window stay where they are");
    }

    #[test]
    fn b_is_no_key_any_more_and_a_config_that_still_moves_reports_is_read_without_a_word() {
        let (keys, errors) = Keys::with(&entries(&[("reports", "X"), ("inbox", "I")]));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(keys.char(Act::Inbox), 'I', "the entries around it still count");
        for ctx in [Work, Backlog] {
            assert_eq!((keys.act(ctx, &KeyEvent::from(KeyCode::Char('B'))), keys.act(ctx, &KeyEvent::from(KeyCode::Char('X')))), (None, None), "{ctx:?}");
        }
        assert!(!keys.describe(&errors).iter().any(|line| line.contains("reports")), "kebbie config lists no reports key");
    }

    #[test]
    fn a_key_moves_by_its_action_id_and_one_already_taken_is_refused_naming_the_other() {
        let (keys, errors) = Keys::with(&entries(&[("inbox", "I"), ("new", "Y")]));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!((keys.char(Act::Inbox), keys.char(Act::New)), ('I', 'Y'));
        assert_eq!(keys.act(Work, &KeyEvent::from(KeyCode::Char('I'))), Some(Act::Inbox));
        assert_eq!(keys.act(Work, &KeyEvent::from(KeyCode::Char('i'))), None);
        let (keys, errors) = Keys::with(&entries(&[("chat", "p")]));
        assert_eq!(errors, ["keys.chat: p is taken by push"]);
        assert_eq!(keys.char(Act::Chat), 'c', "a refused entry leaves the default");
        let (keys, errors) = Keys::with(&entries(&[("chat", "p"), ("push", "c")]));
        assert!(errors.is_empty(), "moving both in one table works: {errors:?}");
        assert_eq!((keys.char(Act::Chat), keys.char(Act::Push)), ('p', 'c'));
        let (_, errors) = Keys::with(&entries(&[("go", "j")]));
        assert_eq!(errors, ["keys.go: j is taken by move"]);
        let (keys, errors) = Keys::with(&entries(&[("log", "w")]));
        assert!(errors.is_empty(), "w is the worker on Work, but log acts on Areas only: {errors:?}");
        assert_eq!(keys.char(Act::Log), 'w');
    }

    #[test]
    fn only_plain_characters_move_and_fixed_keys_stay() {
        let (keys, errors) = Keys::with(&entries(&[("back", "x"), ("quit", "Q"), ("options", "o"), ("move", "h"), ("inbox", "ii"), ("new", " "), ("nothing", "z")]));
        assert_eq!(errors.len(), 7, "{errors:?}");
        assert!(errors[0].starts_with("keys.back: back stays on esc"), "{errors:?}");
        assert!(errors[1].contains("stays on ctrl+c") && errors[2].contains("stays on ⏎") && errors[3].contains("stays on ↑ ↓ j k"), "{errors:?}");
        assert!(errors[4].contains("\"ii\" is not one plain character") && errors[5].contains("not one plain character"), "{errors:?}");
        assert!(errors[6].starts_with("keys.nothing: not an action"), "{errors:?}");
        assert_eq!(keys.char(Act::Inbox), 'i');
        assert_eq!(keys.label(Act::Back), "esc");
    }

    #[test]
    fn help_and_hints_name_the_key_in_effect() {
        let (keys, _) = Keys::with(&entries(&[("inbox", "I")]));
        let help = keys.help(&[Work, Backlog], false);
        assert!(help.iter().any(|(key, text)| key == "I" && text.starts_with("inbox")), "{help:?}");
        assert!(!help.iter().any(|(key, _)| key == "i"));
        let (full, short) = keys.hints(Work, false);
        let shown: Vec<String> = full.iter().map(|(key, word, _)| format!("{key} {word}")).collect();
        assert_eq!(shown, ["⏎ options", "tab lead", "I inbox", "m messages", "? keys"]);
        assert_eq!(short.iter().map(|(key, word, _)| format!("{key} {word}")).collect::<Vec<_>>(), ["⏎ options", "I inbox", "? keys"]);
        assert!(full.iter().all(|(_, _, code)| keys.act(Work, &KeyEvent::from(*code)).is_some()), "every hint is a key the board acts on");
    }

    #[test]
    fn h_hides_the_leads_chat_on_the_work_and_backlog_columns_and_shows_only_on_the_lead_board() {
        let keys = Keys::defaults();
        let at = |ctx, code| keys.act(ctx, &KeyEvent::from(code));
        assert_eq!((at(Work, KeyCode::Char('h')), at(Backlog, KeyCode::Char('h'))), (Some(Act::HideChat), Some(Act::HideChat)));
        assert_eq!((at(Areas, KeyCode::Char('h')), at(Card, KeyCode::Char('h'))), (None, None), "the Areas page keeps h for a repo's own actions");
        assert!(!keys.reserved().contains(&'h'));
        let shown = |lead| keys.hints(Work, lead).0.iter().map(|(key, word, _)| format!("{key} {word}")).collect::<Vec<_>>();
        assert_eq!(shown(true), ["⏎ options", "tab lead", "h chat", "i inbox", "m messages", "? keys"]);
        assert!(!shown(false).contains(&"h chat".to_string()), "an overlay or a board outside the lead Space has no chat to hide");
        assert!(!keys.hints(Work, true).1.iter().any(|(_, word, _)| *word == "chat"), "the short hint line leaves it out");
        assert!(keys.help(&[Work, Backlog], true).iter().any(|(key, text)| key == "h" && text.starts_with("hide or show the lead's chat")));
        assert!(!keys.help(&[Work, Backlog], false).iter().any(|(key, _)| key == "h"));
        let (moved, errors) = Keys::with(&entries(&[("hide_chat", "J")]));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(moved.act(Work, &KeyEvent::from(KeyCode::Char('J'))), Some(Act::HideChat));
        assert_eq!(Keys::with(&entries(&[("hide_chat", "H")])).1, ["keys.hide_chat: H is taken by hub"]);
        assert_eq!(Keys::with(&entries(&[("hide_chat", "g")])).1, ["keys.hide_chat: g is taken by go"]);
    }

    #[test]
    fn a_repo_action_cannot_take_an_areas_key_and_follows_a_moved_one() {
        let keys = Keys::defaults();
        let reserved = keys.reserved();
        for key in ['g', 'n', 'a', 'b', 'l', 'p', 'i', 'q', '?', 'j', 'k', '1', '2', '3'] {
            assert!(reserved.contains(&key), "{key}: {reserved:?}");
        }
        assert!(!reserved.contains(&'s') && !reserved.contains(&'u') && !reserved.contains(&'R'), "{reserved:?}");
        let (moved, _) = Keys::with(&entries(&[("log", "L")]));
        assert!(moved.reserved().contains(&'L') && !moved.reserved().contains(&'l'));
    }
}

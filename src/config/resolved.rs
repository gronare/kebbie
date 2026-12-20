use std::path::{Path, PathBuf};

use super::{group_order, load_machine, load_repo, path, repo_file, short_hostname, AgentUpdates, AlsoNoticed, ApproveFrom, AutoApprove, BeforePush, Bump, Channel, HubCommands, HubTrust, LinkNetwork, Machine, OngoingAt, ReportText, ReviewAuto, Second, Source, read_sources, Worktree, DEFAULT_BUILD_COMMANDS, DEFAULT_BUILD_SLOTS, DEFAULT_HUB_URL, DEFAULT_IDLE_MINUTES, DEFAULT_KEEPER, DEFAULT_LEAD_CONTEXT, DEFAULT_PROPOSE_ISSUES, DEFAULT_RECOVER, NONE};
use crate::sh::Result;
use crate::status::Group;

pub const DEFAULT_SETUP_SKILL: &str = "kebbie:set-up-worktree";
pub const DEFAULT_RULES_SKILL: &str = "kebbie:work-rules";
pub const DEFAULT_DEV_URL: &str = "http://localhost:{port}";
pub const DEFAULT_SERVER_NAME: &str = "server";
pub const DEFAULT_WORKER_NAME: &str = "worker";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layer {
    Repo,
    Machine,
    Default,
}

impl Layer {
    pub fn label(self) -> &'static str {
        match self {
            Layer::Repo => "repo config",
            Layer::Machine => "machine config",
            Layer::Default => "default",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting<T> {
    pub value: T,
    pub layer: Layer,
}

impl<T> Setting<T> {
    fn map<U>(self, change: impl FnOnce(T) -> U) -> Setting<U> {
        Setting { value: change(self.value), layer: self.layer }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub sources: Setting<Vec<Source>>,
    pub groups: Setting<Vec<Group>>,
    pub ongoing: Setting<OngoingAt>,
    pub backlog_template: Setting<Option<String>>,
    pub next_question: Setting<bool>,
    pub tab_questions: Setting<bool>,
    pub setup_skill: Setting<String>,
    pub setup_command: Setting<Option<String>>,
    pub dev_server: Setting<Option<String>>,
    pub dev_worker: Setting<Option<String>>,
    pub dev_url: Setting<Option<String>>,
    pub dev_route: Setting<bool>,
    pub stage_on_main: Setting<bool>,
    pub rules_skill: Setting<String>,
    pub test_commands: Setting<Vec<String>>,
    pub also_noticed: Setting<AlsoNoticed>,
    pub permission_mode: Setting<Option<String>>,
    pub profile: Setting<Option<String>>,
    pub sandbox: Setting<bool>,
    pub steps: Setting<bool>,
    pub require_accept: Setting<bool>,
    pub review_model: Setting<Option<String>>,
    pub review_auto: Setting<ReviewAuto>,
    pub review_profile: Setting<String>,
    pub review_for_claude: Setting<Option<String>>,
    pub review_for_codex: Setting<Option<String>>,
    pub review_second: Setting<Second>,
    pub investigate_profile: Setting<String>,
    pub notify_command: Setting<Option<String>>,
    pub vault_command: Setting<Option<String>>,
    pub server_name: Setting<String>,
    pub worker_name: Setting<String>,
    pub channel: Setting<Channel>,
    pub agent_updates: Setting<AgentUpdates>,
    pub idle_minutes: Setting<u64>,
    pub auto_restart: Setting<bool>,
    pub lead_context: Setting<u64>,
    pub ci_watch: Setting<bool>,
    pub ci_deploy: Setting<Option<String>>,
    pub ci_deploy_window: Setting<Option<String>>,
    pub push_branch: Setting<Option<String>>,
    pub push_choices: Setting<Vec<String>>,
    pub push_then: Setting<Vec<String>>,
    pub push_prepare: Setting<Option<String>>,
    pub push_version_file: Setting<Option<String>>,
    pub push_version_key: Setting<Option<String>>,
    pub push_version_command: Setting<Option<String>>,
    pub push_version_bump: Setting<Bump>,
    pub tests_per_commit: Setting<bool>,
    pub tests_before_push: Setting<BeforePush>,
    pub tests_full_command: Setting<Option<String>>,
    pub tests_lint_command: Setting<Option<String>>,
    pub comments_watch: Setting<bool>,
    pub comments_days: Setting<u64>,
    pub clean_on_release: Setting<Vec<String>>,
    pub release_command: Setting<Option<String>>,
    pub docs_required: Setting<bool>,
    pub keeper: Setting<bool>,
    pub worker: Setting<bool>,
    pub link_networks: Setting<Vec<LinkNetwork>>,
    pub build_slots: Setting<u32>,
    pub build_commands: Setting<Vec<String>>,
    pub disk_trim_below: Setting<crate::disk::Limit>,
    pub disk_builds_below: Setting<crate::disk::Limit>,
    pub disk_usable: Setting<Option<u64>>,
    pub recover: Setting<bool>,
    pub machine_name: Setting<String>,
    pub hub_url: Setting<String>,
    pub hub_commands: Setting<HubCommands>,
    pub hub_trust: Setting<HubTrust>,
    pub hub_auto_approve: Setting<AutoApprove>,
    pub hub_approve_from: Setting<ApproveFrom>,
    pub report_signals: Setting<bool>,
    pub report_text: Setting<ReportText>,
    pub report_inbox: Setting<bool>,
    pub propose_issues: Setting<bool>,
    pub lead_profile: Setting<Option<String>>,
    pub writer_profile: Setting<String>,
    pub ideas_machine: Setting<Option<String>>,
}

impl Settings {
    // The review profile whose verdict holds the push of a task on this agent: review.for_<agent> when set, else review.profile.
    pub fn reviewer_for(&self, agent: crate::agent::Agent) -> &str {
        let own = match agent {
            crate::agent::Agent::Claude => &self.review_for_claude,
            crate::agent::Agent::Codex => &self.review_for_codex,
        };
        own.value.as_deref().unwrap_or(&self.review_profile.value)
    }
}

pub struct Loaded {
    pub machine: PathBuf,
    pub repo: Option<PathBuf>,
    pub settings: Settings,
}

fn pick<T: Clone>(repo: Option<&T>, machine: Option<&T>) -> Option<Setting<T>> {
    match (repo, machine) {
        (Some(value), _) => Some(Setting { value: value.clone(), layer: Layer::Repo }),
        (None, Some(value)) => Some(Setting { value: value.clone(), layer: Layer::Machine }),
        (None, None) => None,
    }
}

fn or_default<T>(setting: Option<Setting<T>>, value: T) -> Setting<T> {
    setting.unwrap_or(Setting { value, layer: Layer::Default })
}

pub fn settings(repo: &Worktree, machine: &Machine) -> Settings {
    let optional = |setting: Option<Setting<String>>| or_default(setting.map(|setting| Setting { value: Some(setting.value), layer: setting.layer }), None);
    let unset = |setting: Option<Setting<String>>| optional(setting).map(|value| value.filter(|value| !value.is_empty()));
    Settings {
        sources: or_default(pick(None, machine.sources.as_ref()).map(|setting| Setting { value: read_sources(&setting.value), layer: setting.layer }), vec![Source::Local]),
        groups: pick(None, machine.groups.as_ref()).map_or(Setting { value: Group::ALL.to_vec(), layer: Layer::Default }, |setting| Setting { value: group_order(&setting.value), layer: setting.layer }),
        ongoing: or_default(pick(None, machine.ongoing.as_ref()), OngoingAt::default()),
        backlog_template: optional(pick(None, machine.template.as_ref())),
        next_question: or_default(pick(None, machine.next_question.as_ref()), false),
        tab_questions: or_default(pick(None, machine.tab_questions.as_ref()), false),
        setup_skill: or_default(pick(repo.setup_skill.as_ref(), machine.worktree.setup_skill.as_ref()), DEFAULT_SETUP_SKILL.to_string()),
        setup_command: unset(pick(repo.setup_command.as_ref(), machine.worktree.setup_command.as_ref())),
        dev_server: unset(pick(repo.dev_server.as_ref(), machine.worktree.dev_server.as_ref())),
        dev_worker: unset(pick(repo.dev_worker.as_ref(), machine.worktree.dev_worker.as_ref())),
        dev_url: or_default(pick(repo.dev_url.as_ref(), machine.worktree.dev_url.as_ref())
            .map(|setting| Setting { value: Some(setting.value).filter(|url| !url.is_empty()), layer: setting.layer }), Some(DEFAULT_DEV_URL.to_string())),
        dev_route: or_default(pick(repo.dev_route.as_ref(), None), false),
        stage_on_main: or_default(pick(repo.stage_on_main.as_ref(), None), false),
        rules_skill: or_default(pick(repo.rules_skill.as_ref(), machine.worktree.rules_skill.as_ref()), DEFAULT_RULES_SKILL.to_string()),
        test_commands: or_default(pick(repo.test_commands.as_ref(), machine.worktree.test_commands.as_ref()), Vec::new()),
        also_noticed: or_default(pick(repo.also_noticed.as_ref(), machine.worktree.also_noticed.as_ref()), AlsoNoticed::default()),
        permission_mode: optional(pick(repo.permission_mode.as_ref(), machine.worktree.permission_mode.as_ref())),
        profile: optional(pick(repo.profile.as_ref(), machine.worktree.profile.as_ref())).map(|profile| profile.filter(|name| name != NONE)),
        sandbox: or_default(pick(repo.sandbox.as_ref(), machine.worktree.sandbox.as_ref()), true),
        steps: or_default(pick(repo.steps.as_ref(), machine.worktree.steps.as_ref()), true),
        require_accept: or_default(pick(repo.require_accept.as_ref(), machine.worktree.require_accept.as_ref()), false),
        review_model: unset(pick(repo.review_model.as_ref(), machine.worktree.review_model.as_ref())),
        review_auto: or_default(pick(repo.review_auto.as_ref(), machine.worktree.review_auto.as_ref()), ReviewAuto::default()),
        review_profile: or_default(pick(repo.review_profile.as_ref(), machine.worktree.review_profile.as_ref()), crate::profiles::REVIEWER.to_string())
            .map(|name| if name == NONE { crate::profiles::REVIEWER.to_string() } else { name }),
        review_for_claude: optional(pick(repo.review_for_claude.as_ref(), machine.worktree.review_for_claude.as_ref())).map(|name| name.filter(|name| name != NONE)),
        review_for_codex: optional(pick(repo.review_for_codex.as_ref(), machine.worktree.review_for_codex.as_ref())).map(|name| name.filter(|name| name != NONE)),
        review_second: or_default(pick(repo.review_second.as_ref(), machine.worktree.review_second.as_ref()), Second::default()),
        investigate_profile: or_default(pick(repo.investigate_profile.as_ref(), machine.worktree.investigate_profile.as_ref()), crate::obstacle::INVESTIGATOR.to_string()),
        notify_command: optional(pick(None, machine.worktree.notify_command.as_ref())),
        vault_command: optional(pick(None, machine.worktree.vault_command.as_ref())),
        server_name: or_default(pick(None, machine.worktree.server_name.as_ref()), DEFAULT_SERVER_NAME.to_string()),
        worker_name: or_default(pick(None, machine.worktree.worker_name.as_ref()), DEFAULT_WORKER_NAME.to_string()),
        channel: or_default(pick(None, machine.channel.as_ref()), Channel::default()),
        agent_updates: or_default(pick(None, machine.agent_updates.as_ref()), AgentUpdates::default()),
        idle_minutes: or_default(pick(None, machine.restart.idle_minutes.as_ref()), DEFAULT_IDLE_MINUTES),
        auto_restart: or_default(pick(None, machine.restart.auto.as_ref()), true),
        lead_context: or_default(pick(None, machine.restart.lead_context.as_ref()), DEFAULT_LEAD_CONTEXT),
        ci_watch: or_default(pick(repo.ci_watch.as_ref(), machine.worktree.ci_watch.as_ref()), true),
        ci_deploy: unset(pick(repo.ci_deploy.as_ref(), machine.worktree.ci_deploy.as_ref())),
        ci_deploy_window: optional(pick(repo.ci_deploy_window.as_ref(), None)),
        push_branch: optional(pick(repo.push_branch.as_ref(), None)),
        push_choices: or_default(pick(repo.push_choices.as_ref(), None), Vec::new()),
        push_then: or_default(pick(repo.push_then.as_ref(), None), Vec::new()),
        push_prepare: optional(pick(repo.push_prepare.as_ref(), None)),
        push_version_file: optional(pick(repo.push_version_file.as_ref(), None)),
        push_version_key: optional(pick(repo.push_version_key.as_ref(), None)),
        push_version_command: optional(pick(repo.push_version_command.as_ref(), None)),
        push_version_bump: or_default(pick(repo.push_version_bump.as_ref(), None), Bump::default()),
        tests_per_commit: or_default(pick(repo.tests_per_commit.as_ref(), machine.worktree.tests_per_commit.as_ref()), true),
        tests_before_push: or_default(pick(repo.tests_before_push.as_ref(), machine.worktree.tests_before_push.as_ref()), BeforePush::default()),
        tests_full_command: optional(pick(repo.tests_full_command.as_ref(), None)),
        tests_lint_command: optional(pick(repo.tests_lint_command.as_ref(), None)),
        comments_watch: or_default(pick(repo.comments_watch.as_ref(), machine.worktree.comments_watch.as_ref()), true),
        comments_days: or_default(pick(repo.comments_days.as_ref(), machine.worktree.comments_days.as_ref()), crate::comments::DEFAULT_DAYS),
        clean_on_release: or_default(pick(repo.clean_on_release.as_ref(), machine.worktree.clean_on_release.as_ref()), vec!["target".to_string()]),
        release_command: unset(pick(repo.release_command.as_ref(), machine.worktree.release_command.as_ref())),
        docs_required: or_default(pick(repo.docs_required.as_ref(), None), false),
        keeper: or_default(pick(None, machine.keeper.as_ref()), DEFAULT_KEEPER),
        worker: or_default(pick(None, machine.worker.as_ref()), false),
        link_networks: or_default(pick(None, machine.link_networks.as_ref()), LinkNetwork::ALL.to_vec()),
        build_slots: or_default(pick(None, machine.builds.slots.as_ref()), DEFAULT_BUILD_SLOTS),
        build_commands: or_default(pick(None, machine.builds.commands.as_ref()), DEFAULT_BUILD_COMMANDS.map(str::to_string).to_vec()),
        disk_trim_below: or_default(pick(None, machine.disk.trim_below.as_ref()), crate::disk::DEFAULT_TRIM_BELOW),
        disk_builds_below: or_default(pick(None, machine.disk.builds_below.as_ref()), crate::disk::DEFAULT_BUILDS_BELOW),
        disk_usable: or_default(pick(None, machine.disk.usable.map(Some).as_ref()), None),
        recover: or_default(pick(None, machine.recover.as_ref()), DEFAULT_RECOVER),
        machine_name: pick(None, machine.machine_name.as_ref()).unwrap_or_else(|| Setting { value: short_hostname(), layer: Layer::Default }),
        hub_url: or_default(pick(None, machine.hub_url.as_ref()), DEFAULT_HUB_URL.to_string()),
        hub_commands: or_default(pick(None, machine.hub_commands.as_ref()), HubCommands::default()),
        hub_trust: or_default(pick(None, machine.hub_trust.as_ref()), HubTrust::default()),
        hub_auto_approve: or_default(pick(None, machine.hub_auto_approve.as_ref()), AutoApprove::default()),
        hub_approve_from: or_default(pick(None, machine.hub_approve_from.as_ref()), ApproveFrom::default()),
        report_signals: or_default(pick(None, machine.report.signals.as_ref().or((machine.report.enabled == Some(false)).then_some(&false))), false),
        report_text: or_default(pick(None, machine.report.text.as_ref().or((machine.report.enabled == Some(false)).then_some(&ReportText::Never))), ReportText::Ask),
        report_inbox: or_default(pick(None, machine.report.inbox_token.as_ref().map(|_| &true)), false),
        propose_issues: or_default(pick(None, machine.propose_issues.as_ref()), DEFAULT_PROPOSE_ISSUES),
        lead_profile: optional(pick(None, machine.lead_profile.as_ref())).map(|profile| profile.filter(|name| name != NONE)),
        writer_profile: or_default(pick(None, machine.writer_profile.as_ref()), crate::backlog_writer::WRITER.to_string()),
        ideas_machine: optional(pick(None, machine.ideas_machine.as_ref())),
    }
}

// A command naming a path applies only in a repo that has that file, so one machine-wide value leaves other repos on the default setup.
pub fn setup_command_in(command: Option<String>, repo: &Path) -> Option<String> {
    command.filter(|command| {
        let program = command.split_whitespace().next().unwrap_or(command);
        !program.contains('/') || repo.join(program).exists()
    })
}

pub fn resolve(repo: Option<&Path>) -> Result<Loaded> {
    resolve_file(repo.map(repo_file))
}

pub fn resolve_file(repo: Option<PathBuf>) -> Result<Loaded> {
    resolve_at(path(), repo)
}

// What kebbie config and the settings page show: a key the commands set aside fails here and is named, since these are where you look to fix it.
pub fn resolve_checked_at(machine: PathBuf, repo: Option<PathBuf>) -> Result<Loaded> {
    super::check_machine(&machine)?;
    repo.as_deref().map(super::check_repo).transpose()?;
    resolve_at(machine, repo)
}

pub fn resolve_at(machine: PathBuf, repo: Option<PathBuf>) -> Result<Loaded> {
    let own = repo.as_deref().map(load_repo).transpose()?.unwrap_or_default();
    Ok(Loaded { settings: settings(&own, &load_machine(&machine)?), machine, repo })
}

pub fn sources() -> Result<Vec<Source>> {
    Ok(resolve(None)?.settings.sources.value)
}

pub fn board_layout() -> Result<(Vec<Group>, OngoingAt, bool, bool)> {
    let settings = resolve(None)?.settings;
    Ok((settings.groups.value, settings.ongoing.value, settings.next_question.value, settings.tab_questions.value))
}

pub fn restart_settings() -> Result<(bool, u64)> {
    let settings = resolve(None)?.settings;
    Ok((settings.auto_restart.value, settings.idle_minutes.value))
}

pub fn lead_context_limit() -> Result<u64> {
    Ok(resolve(None)?.settings.lead_context.value)
}

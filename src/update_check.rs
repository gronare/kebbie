use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::config::Channel;
use crate::sh::Result;

pub const FILE: &str = "update-check.json";
pub const EVERY: u64 = 6 * 60 * 60;
pub const PENDING_EVERY: u64 = 15 * 60;
pub const KEBBIE: &str = "kebbie";
pub const VAULT: &str = "vault";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Component {
    pub name: String,
    pub installed: Option<String>,
    pub built: Option<String>,
    pub checkout: Option<String>,
    pub latest: Option<String>,
    pub unpublished: Option<String>,
    pub error: Option<String>,
    pub new_commits: Option<u64>,
}

impl Component {
    fn new(name: &str, installed: Option<String>) -> Self {
        Self { name: name.to_string(), installed, ..Self::default() }
    }

    fn ahead_of_installed(&self, version: Option<&String>) -> bool {
        matches!((&self.installed, version), (Some(installed), Some(version)) if newer(version, installed))
    }

    // A release checkout on a tag whose binary is not published yet has nothing to rebuild from.
    pub fn rebuild(&self) -> bool {
        let beyond_published = self.unpublished.is_some() && self.checkout.as_ref().is_some_and(|checkout| self.latest.as_ref().is_none_or(|latest| newer(checkout, latest)));
        self.ahead_of_installed(self.checkout.as_ref()) && !beyond_published
    }

    // A count of commits says more than version numbers, which main does not bump per commit; without one the numbers decide.
    fn behind_latest(&self) -> bool {
        self.new_commits.map_or_else(|| self.ahead_of_installed(self.latest.as_ref()), |count| count > 0)
    }

    fn latest_ahead(&self) -> bool {
        if self.new_commits.is_some() {
            return self.behind_latest();
        }
        self.behind_latest() && !(self.rebuild() && self.checkout.as_ref().zip(self.latest.as_ref()).is_some_and(|(checkout, latest)| !newer(latest, checkout)))
    }

    pub fn newer(&self) -> bool {
        self.rebuild() || self.behind_latest()
    }

    pub fn target(&self) -> Option<&String> {
        if self.latest_ahead() { self.latest.as_ref() } else if self.rebuild() { self.checkout.as_ref() } else { None }
    }

    pub fn label(&self) -> &str {
        if self.name == VAULT { "vault plugin" } else { &self.name }
    }

    fn to_json(&self) -> Value {
        json!({ "name": self.name, "installed": self.installed, "built": self.built, "latest": self.latest, "unpublished": self.unpublished, "error": self.error, "new_commits": self.new_commits })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        Some(Self { name: text("name")?, installed: text("installed"), built: text("built"), latest: text("latest"), unpublished: text("unpublished"), error: text("error"), new_commits: value["new_commits"].as_u64(), ..Self::default() })
    }
}

pub fn newer(latest: &str, installed: &str) -> bool {
    match (crate::doctor::version(latest), crate::doctor::version(installed)) {
        (Some(latest), Some(installed)) => {
            let pad = |parts: &[u64]| (0..3.max(parts.len())).map(|index| parts.get(index).copied().unwrap_or(0)).collect::<Vec<_>>();
            pad(&latest) > pad(&installed)
        }
        _ => false,
    }
}

pub struct Places {
    pub root: Option<PathBuf>,
    pub claude_dir: PathBuf,
    pub channel: Channel,
    pub binaries: Option<crate::release::Binaries>,
    pub vault: Option<(String, String)>,
}

impl Places {
    pub fn new(root: Option<PathBuf>, claude_dir: PathBuf, channel: Channel) -> Self {
        Self { root, claude_dir, channel, binaries: None, vault: crate::vault_cli::kept_identity() }
    }

    pub fn current() -> Self {
        Self::new(install_root(), crate::agent::claude::home().unwrap_or_default(), crate::config::channel().unwrap_or_default())
    }
}

pub fn install_root() -> Option<PathBuf> {
    let list = crate::sh::run(&crate::herdr::bin(), &["plugin", "list", "--json", "--plugin", "kebbie"], None).ok();
    let from_herdr = list.and_then(|list| serde_json::from_str::<Value>(&list).ok()).and_then(|list| {
        let plugins = list["result"]["plugins"].as_array()?.clone();
        plugins.iter().find(|plugin| plugin["plugin_id"] == "kebbie").and_then(|plugin| plugin["plugin_root"].as_str()).filter(|root| !root.is_empty()).map(PathBuf::from)
    });
    from_herdr.or_else(|| {
        let current = PathBuf::from(std::env::var("HOME").ok()?).join(".local/share/kebbie/current");
        current.exists().then_some(current)
    })
}

fn plugin_version(text: &str) -> Option<String> {
    serde_json::from_str::<Value>(text).ok()?["version"].as_str().map(str::to_string)
}

fn cargo_version(text: &str) -> Option<String> {
    text.parse::<toml::Table>().ok()?.get("package")?.get("version")?.as_str().map(str::to_string)
}

fn kebbie_version(read: impl Fn(&str) -> Option<String>) -> Option<String> {
    read(".claude-plugin/plugin.json").as_deref().and_then(plugin_version).or_else(|| read("Cargo.toml").as_deref().and_then(cargo_version))
}

// The first "<package>==<version>" in the plugin's hooks: the package and version the plugin pins.
pub fn pin(hooks: &str) -> Option<(String, String)> {
    let package = |character: char| character.is_ascii_alphanumeric() || "._-".contains(character);
    hooks.match_indices("==").find_map(|(at, _)| {
        let name: String = hooks[..at].chars().rev().take_while(|character| package(*character)).collect::<Vec<_>>().into_iter().rev().collect();
        let version: String = hooks[at + 2..].chars().take_while(|character| character.is_ascii_alphanumeric() || *character == '.').collect();
        (!name.is_empty() && !version.is_empty()).then_some((name, version))
    })
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path).ok().and_then(|raw| serde_json::from_str(&raw).ok())
}

pub fn parse_binary_version(text: &str) -> Option<(String, Option<String>)> {
    let rest = text.lines().next()?.trim().strip_prefix("kebbie ")?;
    let (version, built) = rest.split_once(' ').map_or((rest, None), |(version, built)| (version, Some(built)));
    crate::doctor::version(version)?;
    let sha = built.and_then(|built| built.trim_start_matches('(').split([' ', ')']).next()).filter(|sha| !sha.is_empty() && sha.chars().all(|character| character.is_ascii_hexdigit()));
    Some((version.to_string(), sha.map(str::to_string)))
}

// The commit this kebbie was built from; a debug build and a source tree outside git name none.
pub fn own_commit() -> Option<String> {
    env!("KEBBIE_BUILT_FROM").split(' ').next().filter(|sha| !sha.is_empty()).map(str::to_string)
}

pub fn binary_version(binary: &Path) -> Option<(String, Option<String>)> {
    let output = Command::new(binary).args(crate::BUILT_VERSION).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|output| output.status.success())?;
    parse_binary_version(&String::from_utf8_lossy(&output.stdout))
}

// What runs is the binary, so a checkout moved ahead without a rebuild shows as the binary's version with the checkout's beside it.
fn installed_kebbie(root: Option<&Path>) -> Component {
    let Some(root) = root else { return Component::new(KEBBIE, None) };
    let (installed, built) = binary_version(&root.join("target/release/kebbie")).map_or((None, None), |(version, built)| (Some(version), built));
    Component { built, checkout: kebbie_version(|file| std::fs::read_to_string(root.join(file)).ok()), ..Component::new(KEBBIE, installed) }
}

pub fn installed(places: &Places) -> Vec<Component> {
    let mut components = vec![installed_kebbie(places.root.as_deref())];
    if let Some((_, version, root)) = crate::vault_cli::installed(&places.claude_dir) {
        components.push(Component::new(VAULT, Some(version)));
        let package = places.vault.clone().or_else(|| pin(&crate::vault_cli::hooks_of(&root)));
        components.extend(package.map(|(name, version)| Component::new(&name, Some(version))));
    }
    components
}

// A fetch must never wait on a password or a passphrase, as the board runs it unseen.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut command = crate::sh::git_command();
    command.args(args).current_dir(dir).stdin(Stdio::null());
    let done = match crate::git_remote::verb(args) {
        Some(verb) => crate::git_remote::output(command, Some(dir), verb, crate::git_remote::Ssh::Configured),
        None => crate::sh::whole(command),
    }.map_err(|error| format!("git: {error}"))?;
    if done.code == Some(0) {
        return Ok(done.stdout.trim().to_string());
    }
    Err(format!("git {} failed: {}", args.join(" "), done.stderr.trim().lines().last().unwrap_or_default()))
}

fn fetched_default(dir: &Path) -> Result<String> {
    git(dir, &["fetch", "--quiet", "origin"])?;
    if let Ok(head) = git(dir, &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]) {
        return Ok(head);
    }
    ["refs/remotes/origin/main", "refs/remotes/origin/master"].into_iter().find(|branch| git(dir, &["rev-parse", "--verify", "--quiet", branch]).is_ok())
        .map(str::to_string).ok_or_else(|| format!("{} has no origin default branch", dir.display()))
}

fn show(dir: &Path, reference: &str, file: &str) -> Option<String> {
    git(dir, &["show", &format!("{reference}:{file}")]).ok()
}

struct Latest {
    version: Option<String>,
    unpublished: Option<String>,
    new_commits: Option<u64>,
}

// The release channel's latest is a tag whose binary is published, so the notice names it and nothing pushed after it.
fn latest_kebbie(root: &Path, channel: Channel, binaries: Option<&crate::release::Binaries>, built: Option<&str>) -> Result<Latest> {
    if channel == Channel::Release {
        let latest = crate::release::latest_published(root, &binaries.cloned().unwrap_or_else(|| crate::release::Binaries::of(root)))?;
        return Ok(Latest { version: latest.tag, unpublished: latest.unpublished, new_commits: None });
    }
    let head = fetched_default(root)?;
    let version = kebbie_version(|file| show(root, &head, file)).ok_or_else(|| format!("no version on {head}"))?;
    let new_commits = built.and_then(|built| git(root, &["rev-list", "--count", &format!("{built}..{head}")]).ok()).and_then(|count| count.parse().ok());
    Ok(Latest { version: Some(version), unpublished: None, new_commits })
}

fn marketplace_dir(claude_dir: &Path, name: &str) -> PathBuf {
    read_json(&claude_dir.join("plugins/known_marketplaces.json"))
        .and_then(|known| known[name]["installLocation"].as_str().map(PathBuf::from))
        .unwrap_or_else(|| claude_dir.join("plugins/marketplaces").join(name))
}

// Where a marketplace entry's plugin files live: a folder of the marketplace's own repo, or a folder of a GitHub repo read over raw.githubusercontent.com.
#[derive(Debug, PartialEq)]
enum PluginSource {
    Local(String),
    GitHub { raw: String },
}

fn github_repo(url: &str) -> Option<String> {
    let repo = url.trim_end_matches('/').trim_end_matches(".git");
    let repo = repo.strip_prefix("https://github.com/").or_else(|| repo.strip_prefix("git@github.com:")).unwrap_or(repo);
    (repo.split('/').count() == 2 && !repo.contains(':')).then(|| repo.to_string())
}

fn plugin_source(entry: &Value) -> std::result::Result<PluginSource, String> {
    let source = &entry["source"];
    if let Some(path) = source.as_str() {
        return Ok(PluginSource::Local(path.trim_start_matches("./").trim_end_matches('/').to_string()));
    }
    let (repo, path) = match source["source"].as_str() {
        Some("git-subdir") => (source["url"].as_str().and_then(github_repo), source["path"].as_str().unwrap_or_default()),
        Some("github") => (source["repo"].as_str().and_then(github_repo), ""),
        Some("url") => (source["url"].as_str().and_then(github_repo), ""),
        other => return Err(format!("its source {} is not a git repo kebbie reads", other.unwrap_or("?"))),
    };
    let repo = repo.ok_or("its source is outside GitHub")?;
    let reference = source["sha"].as_str().or(source["ref"].as_str()).unwrap_or("HEAD");
    let path = path.trim_start_matches("./").trim_matches('/');
    let raw = format!("https://raw.githubusercontent.com/{repo}/{reference}/{path}");
    Ok(PluginSource::GitHub { raw: raw.trim_end_matches('/').to_string() })
}

fn fetch_text(url: &str) -> Option<String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .user_agent(format!("kebbie/{}", env!("CARGO_PKG_VERSION")))
        .build();
    ureq::Agent::new_with_config(config).get(url).call().ok()?.body_mut().read_to_string().ok()
}

fn latest_vault(claude_dir: &Path, id: &str) -> Result<(String, Option<String>)> {
    let (plugin, marketplace) = id.split_once('@').ok_or_else(|| format!("{id} names no marketplace"))?;
    let dir = marketplace_dir(claude_dir, marketplace);
    let head = fetched_default(&dir)?;
    let listing: Value = show(&dir, &head, ".claude-plugin/marketplace.json").and_then(|text| serde_json::from_str(&text).ok()).ok_or("the marketplace lists no plugins")?;
    let entry = listing["plugins"].as_array().into_iter().flatten().find(|entry| entry["name"] == plugin).ok_or_else(|| format!("the marketplace {marketplace} lists no {plugin}"))?;
    let source = plugin_source(entry).map_err(|why| format!("the marketplace {marketplace} lists {plugin}, but {why}"))?;
    let read = |file: &str| match &source {
        PluginSource::Local(path) => show(&dir, &head, format!("{path}/{file}").trim_start_matches('/')),
        PluginSource::GitHub { raw } => fetch_text(&format!("{raw}/{file}")),
    };
    let version = read(".claude-plugin/plugin.json").as_deref().and_then(plugin_version).ok_or_else(|| format!("no {plugin} version in its source"))?;
    Ok((version, read("hooks/hooks.json").as_deref().and_then(pin).map(|(_, version)| version)))
}

pub fn check(places: &Places) -> Vec<Component> {
    let mut components = installed(places);
    let kebbie = &mut components[0];
    match places.root.as_deref().ok_or_else(|| "cannot tell where kebbie is installed".to_string()).and_then(|root| latest_kebbie(root, places.channel, places.binaries.as_ref(), kebbie.built.as_deref())) {
        Ok(Latest { version: Some(latest), unpublished, new_commits }) => (kebbie.latest, kebbie.unpublished, kebbie.new_commits) = (Some(latest), unpublished, new_commits),
        Ok(Latest { version: None, unpublished, .. }) => (kebbie.error, kebbie.unpublished) = (Some(crate::release::not_published(unpublished.as_deref().unwrap_or_default())), unpublished),
        Err(error) => kebbie.error = Some(error),
    }
    if let Some((id, _, _)) = crate::vault_cli::installed(&places.claude_dir) {
        let latest = latest_vault(&places.claude_dir, &id);
        for component in components.iter_mut().filter(|component| component.name != KEBBIE) {
            match &latest {
                Ok((version, pin)) => component.latest = if component.name == VAULT { Some(version.clone()) } else { pin.clone() },
                Err(error) => component.error = Some(error.clone()),
            }
        }
    }
    components
}

pub fn render(components: &[Component], running: Option<&str>, channel: Channel) -> String {
    let width = components.iter().map(|component| component.label().len()).max().unwrap_or(0);
    let mut lines: Vec<String> = components.iter().map(|component| format!("{:<width$}  {}", component.label(), state(component, channel))).collect();
    if let Some(running) = running {
        lines.push(String::new());
        lines.push(format!("kebbie is {running}; kebbie update --stable returns to it."));
    }
    if components.iter().any(Component::newer) {
        lines.push(String::new());
        lines.push("kebbie update brings everything to the latest.".to_string());
    }
    lines.join("\n")
}

fn on_main(component: &Component, channel: Channel) -> bool {
    channel == Channel::Main && component.name == KEBBIE
}

fn main_news(component: &Component) -> String {
    match component.new_commits.filter(|count| *count > 0) {
        Some(count) => format!("main, {count} new"),
        None => "main".to_string(),
    }
}

fn state(component: &Component, channel: Channel) -> String {
    let main = on_main(component, channel);
    let installed = if main && component.installed.is_some() { "main" } else { component.installed.as_deref().unwrap_or("?") };
    let mut parts = vec![match &component.built {
        Some(built) => format!("{installed} installed ({built})"),
        None => format!("{installed} installed"),
    }];
    if component.rebuild() {
        parts.push(if main { "the checkout is newer: rebuild".to_string() } else { format!("{} in the checkout: rebuild", component.checkout.as_deref().unwrap_or_default()) });
    }
    match (&component.latest, &component.error) {
        (Some(_), _) if main && component.latest_ahead() => parts.push(match component.new_commits.filter(|count| *count > 0) {
            Some(count) => format!("{count} new on main"),
            None => "newer on main".to_string(),
        }),
        (Some(latest), _) if component.latest_ahead() => parts.push(format!("{latest} available")),
        (Some(_), _) if component.rebuild() => {}
        (Some(_), _) => parts.push("the latest".to_string()),
        (None, Some(error)) => parts.push(format!("latest unknown: {error}")),
        (None, None) => parts.push("latest unknown".to_string()),
    }
    let mut text = parts.join(", ");
    if let Some(unpublished) = component.unpublished.as_ref().filter(|unpublished| component.latest.is_some() && component.installed.as_ref().is_none_or(|installed| newer(unpublished, installed))) {
        text.push_str(&format!("; {}", crate::release::not_published(unpublished)));
    }
    text
}

pub struct Cache {
    pub checked_at: u64,
    pub channel: Option<String>,
    pub components: Vec<Component>,
}

fn cache_file(state: &Path) -> PathBuf {
    state.join(FILE)
}

pub fn read_cache(state: &Path) -> Option<Cache> {
    let value = read_json(&cache_file(state))?;
    let components = value["components"].as_array().into_iter().flatten().filter_map(Component::from_json).collect();
    Some(Cache { checked_at: value["checked_at"].as_u64()?, channel: value["channel"].as_str().map(str::to_string), components })
}

fn write_cache(state: &Path, checked_at: u64, channel: Channel, components: &[Component]) {
    let value = json!({ "checked_at": checked_at, "channel": channel.key(), "components": components.iter().map(Component::to_json).collect::<Vec<_>>() });
    let _ = crate::state::write(&cache_file(state), value.to_string());
}

pub fn forget(state: &Path) {
    let _ = std::fs::remove_file(cache_file(state));
}

// The installed side is read again each time, so an update made elsewhere clears the notice without a fetch.
fn with_installed(mut components: Vec<Component>, now: &[Component]) -> Vec<Component> {
    for component in &mut components {
        if let Some(found) = now.iter().find(|found| found.name == component.name) {
            component.installed = found.installed.clone();
            if component.built != found.built {
                component.new_commits = None;
            }
            component.built = found.built.clone();
            component.checkout = found.checkout.clone();
        }
    }
    components.retain(|component| now.iter().any(|found| found.name == component.name));
    components
}

// What the last check found, without checking: a board reads this while the keeper does the checking.
pub fn cached(state: &Path, channel: Channel, installed: &[Component]) -> Vec<Component> {
    read_cache(state).filter(|cache| cache.channel.as_deref() == Some(channel.key())).map(|cache| with_installed(cache.components, installed)).unwrap_or_default()
}

// A release that is tagged but not yet published is usually published within minutes, so it is looked for again sooner.
fn every(components: &[Component]) -> u64 {
    if components.iter().any(|component| component.unpublished.is_some()) { PENDING_EVERY } else { EVERY }
}

// The claim is written before the fetch, so other boards starting meanwhile do not fetch too.
// A check made for the other channel compared against the wrong latest, so it counts as none.
pub fn current(state: &Path, now: u64, channel: Channel, installed: Vec<Component>, fetch: impl FnOnce() -> Vec<Component>) -> Vec<Component> {
    let cache = read_cache(state).filter(|cache| cache.channel.as_deref() == Some(channel.key()));
    if let Some(cache) = cache.as_ref().filter(|cache| now.saturating_sub(cache.checked_at) < every(&cache.components)) {
        return with_installed(cache.components.clone(), &installed);
    }
    write_cache(state, now, channel, &cache.map(|cache| cache.components).unwrap_or_default());
    let fresh = fetch();
    write_cache(state, now, channel, &fresh);
    fresh
}

pub fn notice(components: &[Component], running: Option<&crate::release::Override>, channel: Channel) -> Vec<(String, String)> {
    let running = running.map(|found| ("running".to_string(), format!("{}, not the channel", found.name())));
    running.into_iter().chain(components.iter().filter(|component| [KEBBIE, VAULT].contains(&component.name.as_str()))
        .filter_map(|component| Some((component.name.clone(), if on_main(component, channel) { component.target().map(|_| main_news(component))? } else { component.target()?.clone() })))).collect()
}

pub fn doctor_line(state: &Path, channel: Channel, installed: &[Component]) -> (bool, String) {
    if let Some(running) = crate::release::read_override(state) {
        return (false, format!("kebbie is {}; kebbie update --stable returns to it", running.describe(channel)));
    }
    let Some(cache) = read_cache(state).filter(|cache| cache.channel.as_deref() == Some(channel.key())) else { return (true, format!("not checked yet on the {} channel; kebbie update --check, or kebbie checks every 6 hours", channel.key())) };
    let components = with_installed(cache.components, installed);
    let age = match crate::messages::age(cache.checked_at).as_str() {
        "now" => "just now".to_string(),
        age => format!("{age} ago"),
    };
    let newer: Vec<String> = components.iter().filter_map(|component| if on_main(component, channel) {
        component.target().map(|_| format!("{} {}", component.label(), main_news(component)))
    } else {
        Some(format!("{} {} → {}", component.label(), component.installed.as_deref()?, component.target()?))
    }).collect();
    if !newer.is_empty() {
        return (false, format!("{} (checked {age}); kebbie update", newer.join(", ")));
    }
    if components.iter().any(|component| component.latest.is_none()) {
        return (true, format!("the last check could not read every latest version (checked {age}); kebbie update --check says why"));
    }
    (true, format!("everything is the latest (checked {age})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_by_text() {
        assert!(newer("0.18.10", "0.18.9"));
        assert!(!newer("0.18.9", "0.18.10"));
        assert!(newer("0.19.0", "0.18.12"));
        assert!(newer("1.0", "0.99.99"));
        assert!(!newer("0.18.1", "0.18.1"));
        assert!(!newer("0.18", "0.18.0"));
        assert!(newer("0.18.1.1", "0.18.1"));
        assert!(!newer("garbage", "0.1.0") && !newer("0.1.0", ""));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kebbie-update-check-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run_git(cwd: &Path, args: &[&str]) -> String {
        let output = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]).args(args).current_dir(cwd).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit_all(repo: &Path, message: &str) {
        run_git(repo, &["add", "-A"]);
        run_git(repo, &["commit", "--quiet", "-m", message]);
    }

    fn hooks(pin: &str) -> String {
        format!(r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"uvx notes-vault-mcp=={pin} hook session-start"}}]}}]}}}}"#)
    }

    fn vault_release(repo: &Path, version: &str, pin: &str) {
        write(&repo.join("plugins/vault/.claude-plugin/plugin.json"), &format!(r#"{{"name":"vault","version":"{version}"}}"#));
        write(&repo.join("plugins/vault/hooks/hooks.json"), &hooks(pin));
        commit_all(repo, &format!("vault {version}"));
    }

    fn fake_binary(root: &Path, said: &str) {
        let binary = root.join("target/release/kebbie");
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        crate::executable::write(&binary, format!("#!/bin/sh\n[ \"$1 $2\" = \"version --built\" ] && echo '{said}'\n")).unwrap();
    }

    fn fake_install(dir: &Path, with_vault: bool) -> Places {
        let origin = dir.join("kebbie-origin");
        std::fs::create_dir_all(&origin).unwrap();
        run_git(&origin, &["init", "--quiet", "-b", "main"]);
        write(&origin.join(".gitignore"), "target/\n");
        write(&origin.join(".claude-plugin/plugin.json"), r#"{"name":"kebbie","version":"0.18.1"}"#);
        commit_all(&origin, "kebbie 0.18.1");
        run_git(dir, &["clone", "--quiet", origin.to_str().unwrap(), "root"]);
        fake_binary(&dir.join("root"), "kebbie 0.18.1 (abc1234 2026-10-01)");
        write(&origin.join(".claude-plugin/plugin.json"), r#"{"name":"kebbie","version":"0.18.10"}"#);
        commit_all(&origin, "kebbie 0.18.10");
        let claude_dir = dir.join("claude");
        if with_vault {
            let market = dir.join("market-origin");
            std::fs::create_dir_all(&market).unwrap();
            run_git(&market, &["init", "--quiet", "-b", "main"]);
            write(&market.join(".claude-plugin/marketplace.json"), r#"{"name":"gronare","plugins":[{"name":"vault","source":"./plugins/vault"}]}"#);
            vault_release(&market, "0.2.16", "0.6.0");
            let clone = claude_dir.join("plugins/marketplaces/gronare");
            std::fs::create_dir_all(clone.parent().unwrap()).unwrap();
            run_git(clone.parent().unwrap(), &["clone", "--quiet", market.to_str().unwrap(), "gronare"]);
            vault_release(&market, "0.2.17", "0.6.1");
            let install = claude_dir.join("plugins/cache/gronare/vault/0.2.16");
            write(&install.join("hooks/hooks.json"), &hooks("0.6.0"));
            write(&install.join(".mcp.json"), r#"{"mcpServers":{"vault":{"command":"uvx","args":["notes-vault-mcp==0.6.0"]}}}"#);
            write(&claude_dir.join("plugins/installed_plugins.json"), &json!({ "plugins": { "vault@gronare": [{ "installPath": install, "version": "0.2.16" }] } }).to_string());
            write(&claude_dir.join("plugins/known_marketplaces.json"), &json!({ "gronare": { "installLocation": clone } }).to_string());
        }
        let binaries = crate::release::Binaries { base: Some(format!("file://{}", dir.join("releases").display())), target: crate::release::target_triple(std::env::consts::OS, std::env::consts::ARCH), curl: crate::release::fake_curl(dir) };
        Places { binaries: Some(binaries), vault: None, ..Places::new(Some(dir.join("root")), claude_dir, Channel::Main) }
    }

    #[test]
    fn check_reports_installed_against_the_fetched_default_branches_and_changes_nothing() {
        let dir = scratch("check");
        let places = fake_install(&dir, true);
        let root = places.root.clone().unwrap();
        let built = run_git(&root, &["rev-parse", "--short=7", "HEAD"]);
        fake_binary(&root, &format!("kebbie 0.18.1 ({built} 2026-10-01)"));
        let market = places.claude_dir.join("plugins/marketplaces/gronare");
        let heads = (run_git(&root, &["rev-parse", "HEAD"]), run_git(&market, &["rev-parse", "HEAD"]));
        let components = check(&places);
        let shown: Vec<(&str, Option<&str>, Option<&str>)> = components.iter().map(|component| (component.name.as_str(), component.installed.as_deref(), component.latest.as_deref())).collect();
        assert_eq!(shown, [("kebbie", Some("0.18.1"), Some("0.18.10")), ("vault", Some("0.2.16"), Some("0.2.17")), ("notes-vault-mcp", Some("0.6.0"), Some("0.6.1"))]);
        assert_eq!(components[0].new_commits, Some(1), "origin's default branch carries one commit the binary was not built from");
        let text = render(&components, None, Channel::Main);
        assert!(text.contains(&format!("kebbie           main installed ({built}), 1 new on main")), "{text}");
        assert!(text.contains("vault plugin     0.2.16 installed, 0.2.17 available"), "{text}");
        assert!(text.contains("notes-vault-mcp  0.6.0 installed, 0.6.1 available"), "{text}");
        assert!(text.ends_with("kebbie update brings everything to the latest."), "{text}");
        assert_eq!((run_git(&root, &["rev-parse", "HEAD"]), run_git(&market, &["rev-parse", "HEAD"])), heads, "no merge, no checkout");
        assert!(run_git(&root, &["status", "--porcelain"]).is_empty() && run_git(&market, &["status", "--porcelain"]).is_empty());
        assert_eq!(notice(&components, None, Channel::Main), [("kebbie".to_string(), "main, 1 new".to_string()), ("vault".to_string(), "0.2.17".to_string())], "kebbie on main is a count of commits, the vault keeps its version");
        assert_eq!(notice(&components, None, Channel::Release), [("kebbie".to_string(), "0.18.10".to_string()), ("vault".to_string(), "0.2.17".to_string())]);
    }

    #[test]
    fn a_plugin_source_is_the_marketplace_folder_or_a_folder_of_a_github_repo() {
        let source = |json: &str| plugin_source(&serde_json::from_str::<Value>(json).unwrap());
        assert_eq!(source(r#"{"source":"./plugins/vault/"}"#), Ok(PluginSource::Local("plugins/vault".to_string())));
        assert_eq!(source(r#"{"source":{"source":"git-subdir","url":"gronare/mindin","path":"plugin","ref":"main"}}"#), Ok(PluginSource::GitHub { raw: "https://raw.githubusercontent.com/gronare/mindin/main/plugin".to_string() }));
        assert_eq!(source(r#"{"source":{"source":"git-subdir","url":"https://github.com/gronare/mindin.git","path":"./plugin/","ref":"main","sha":"b4a70b2"}}"#), Ok(PluginSource::GitHub { raw: "https://raw.githubusercontent.com/gronare/mindin/b4a70b2/plugin".to_string() }), "a pinned sha wins over the ref");
        assert_eq!(source(r#"{"source":{"source":"github","repo":"gronare/kebbie"}}"#), Ok(PluginSource::GitHub { raw: "https://raw.githubusercontent.com/gronare/kebbie/HEAD".to_string() }));
        assert_eq!(source(r#"{"source":{"source":"git-subdir","url":"https://gitlab.com/a/b.git","path":"p"}}"#), Err("its source is outside GitHub".to_string()));
        assert!(source(r#"{"source":{"source":"npm","package":"x"}}"#).is_err());
    }

    #[test]
    fn the_vault_package_is_named_by_what_the_vault_command_answered() {
        let dir = scratch("renamed");
        let places = Places { vault: Some(("mindin".to_string(), "0.14.0".to_string())), ..fake_install(&dir, true) };
        let components = check(&places);
        let package = components.iter().find(|component| component.name == "mindin").unwrap_or_else(|| panic!("{components:?}"));
        assert_eq!((package.installed.as_deref(), package.latest.as_deref()), (Some("0.14.0"), Some("0.6.1")));
        assert!(!components.iter().any(|component| component.name == "notes-vault-mcp"), "the plugin's pin names the package only when the vault command has not answered: {components:?}");
        assert!(render(&components, None, Channel::Release).contains("mindin  "), "{}", render(&components, None, Channel::Release));
    }

    #[test]
    fn check_without_the_vault_plugin_reports_kebbie_alone_and_a_failed_fetch_is_unknown() {
        let dir = scratch("alone");
        let places = fake_install(&dir, false);
        run_git(places.root.as_deref().unwrap(), &["pull", "--quiet", "--ff-only"]);
        let moved = check(&places);
        assert_eq!(render(&moved, None, Channel::Release), "kebbie  0.18.1 installed (abc1234), 0.18.10 in the checkout: rebuild\n\nkebbie update brings everything to the latest.", "a checkout moved ahead without a rebuild is the binary's version, not the files'");
        assert_eq!(render(&moved, None, Channel::Main), "kebbie  main installed (abc1234), the checkout is newer: rebuild\n\nkebbie update brings everything to the latest.");
        assert_eq!(notice(&moved, None, Channel::Main), [("kebbie".to_string(), "main".to_string())], "so the board offers the update that rebuilds it, without a count when the built commit is unknown to the checkout");
        fake_binary(places.root.as_deref().unwrap(), "kebbie 0.18.10 (def5678 2026-10-02)");
        let components = check(&places);
        assert_eq!(components.len(), 1);
        assert_eq!(render(&components, None, Channel::Main), "kebbie  main installed (def5678), the latest");
        run_git(places.root.as_deref().unwrap(), &["remote", "set-url", "origin", dir.join("missing").to_str().unwrap()]);
        let components = check(&places);
        assert!(components[0].latest.is_none() && components[0].error.is_some(), "{components:?}");
        assert!(notice(&components, None, Channel::Main).is_empty(), "a failed check shows nothing");
        assert!(render(&components, None, Channel::Main).starts_with("kebbie  main installed (def5678), latest unknown: git fetch"), "{}", render(&components, None, Channel::Main));
    }

    #[test]
    fn the_cache_fetches_at_most_every_six_hours_and_rereads_what_is_installed() {
        let state = scratch("cache");
        let fetched = std::cell::Cell::new(0);
        let component = |installed: &str, latest: &str| Component { name: KEBBIE.to_string(), installed: Some(installed.to_string()), latest: Some(latest.to_string()), ..Component::default() };
        let fetch = || { fetched.set(fetched.get() + 1); vec![component("0.18.1", "0.18.2")] };
        let start = 1_000_000;
        let installed = || vec![Component::new(KEBBIE, Some("0.18.1".to_string()))];
        assert!(current(&state, start, Channel::Main, installed(), fetch)[0].newer());
        assert_eq!(fetched.get(), 1);
        assert_eq!(read_cache(&state).unwrap().checked_at, start);
        assert!(current(&state, start + EVERY - 1, Channel::Main, installed(), fetch)[0].newer());
        assert_eq!(fetched.get(), 1, "a second board within 6 h reads the cache");
        let updated = current(&state, start + 60, Channel::Main, vec![Component::new(KEBBIE, Some("0.18.2".to_string()))], fetch);
        assert!(!updated[0].newer() && fetched.get() == 1, "an update made elsewhere clears the notice without a fetch");
        current(&state, start + EVERY, Channel::Main, installed(), fetch);
        assert_eq!(fetched.get(), 2, "after 6 h it fetches again");
        assert_eq!(read_cache(&state).unwrap().checked_at, start + EVERY);
        forget(&state);
        current(&state, start + EVERY + 1, Channel::Main, installed(), fetch);
        assert_eq!(fetched.get(), 3, "kebbie update forgets the cache");
        current(&state, start + EVERY + 2, Channel::Release, installed(), fetch);
        assert_eq!(fetched.get(), 4, "a check made for the other channel is no check");
        assert!(cached(&state, Channel::Release, &installed())[0].newer() && fetched.get() == 4, "the board reads what the keeper found and fetches nothing");
        assert!(cached(&state, Channel::Main, &installed()).is_empty(), "nor a check for the other channel");
    }

    #[test]
    fn the_release_channel_compares_against_the_highest_tag_and_the_notice_names_it() {
        let dir = scratch("release");
        let mut places = fake_install(&dir, false);
        places.channel = Channel::Release;
        let origin = dir.join("kebbie-origin");
        let tagged = check(&places);
        assert_eq!(tagged[0].error.as_deref(), Some("origin has no vX.Y.Z release tag yet"), "main's 0.18.10 is not a release");
        assert!(notice(&tagged, None, Channel::Release).is_empty());
        run_git(&origin, &["tag", "v0.18.2", "HEAD~1"]);
        run_git(&origin, &["tag", "v0.18.10-rc1"]);
        run_git(&origin, &["tag", "nightly"]);
        write(&origin.join(".claude-plugin/plugin.json"), r#"{"name":"kebbie","version":"0.19.0"}"#);
        commit_all(&origin, "kebbie 0.19.0 on main, not released");
        let draft = check(&places);
        assert_eq!((draft[0].latest.as_deref(), draft[0].error.as_deref()), (None, Some("kebbie 0.18.2 is not published yet; try again in a while")), "a tag whose release binary is not downloadable is never offered");
        assert!(notice(&draft, None, Channel::Release).is_empty());
        publish(&dir, "v0.18.2");
        let components = check(&places);
        assert_eq!((components[0].installed.as_deref(), components[0].latest.as_deref()), (Some("0.18.1"), Some("v0.18.2")));
        assert_eq!(notice(&components, None, Channel::Release), [("kebbie".to_string(), "v0.18.2".to_string())], "the tag, never what main carries");
        assert!(render(&components, None, Channel::Release).starts_with("kebbie  0.18.1 installed (abc1234), v0.18.2 available"), "{}", render(&components, None, Channel::Release));
        run_git(&origin, &["tag", "v0.18.3"]);
        let pending = check(&places);
        assert_eq!(notice(&pending, None, Channel::Release), [("kebbie".to_string(), "v0.18.2".to_string())], "a newer draft leaves the published release on offer");
        assert!(render(&pending, None, Channel::Release).starts_with("kebbie  0.18.1 installed (abc1234), v0.18.2 available; kebbie 0.18.3 is not published yet; try again in a while"), "{}", render(&pending, None, Channel::Release));
        places.channel = Channel::Main;
        assert_eq!(check(&places)[0].latest.as_deref(), Some("0.19.0"), "main compares against origin's default branch");
    }

    #[test]
    fn on_main_the_commit_count_decides_the_notice_and_the_update_moves_to_the_new_commits() {
        let dir = scratch("count");
        let places = fake_install(&dir, false);
        let root = places.root.clone().unwrap();
        let origin = dir.join("kebbie-origin");
        run_git(&root, &["pull", "--quiet", "--ff-only"]);
        let built = run_git(&root, &["rev-parse", "--short=7", "HEAD"]);
        fake_binary(&root, &format!("kebbie 0.18.10 ({built} 2026-10-01)"));
        assert!(notice(&check(&places), None, Channel::Main).is_empty(), "0 new on an equal version shows nothing");
        for message in ["fix one", "fix two"] {
            write(&origin.join("NOTES"), message);
            commit_all(&origin, message);
        }
        let components = check(&places);
        assert_eq!((components[0].installed.as_deref(), components[0].latest.as_deref(), components[0].new_commits), (Some("0.18.10"), Some("0.18.10"), Some(2)));
        assert_eq!(notice(&components, None, Channel::Main), [("kebbie".to_string(), "main, 2 new".to_string())], "the same version with 2 new commits is an update");
        assert_eq!(doctor_line_for(&components), "kebbie main, 2 new");
        assert!(render(&components, None, Channel::Main).starts_with(&format!("kebbie  main installed ({built}), 2 new on main")), "{}", render(&components, None, Channel::Main));
        let state = scratch("count-state");
        let pulled = match crate::release::install(&root, &state, Channel::Main, &crate::release::Request::Channel, false, places.binaries.as_ref().unwrap()).unwrap() {
            crate::release::Plan::Done(line) => line,
            crate::release::Plan::Herdr => panic!("a local install is pulled and built here"),
        };
        let head = run_git(&origin, &["rev-parse", "--short", "HEAD"]);
        assert_eq!(pulled, format!("pulled to {head}"), "kebbie update pulls the new commits whatever the version says, and builds after");
        fake_binary(&root, &format!("kebbie 0.18.10 ({head} 2026-10-02)"));
        assert!(notice(&check(&places), None, Channel::Main).is_empty(), "rebuilt on the new commits, nothing is newer");
    }

    fn doctor_line_for(components: &[Component]) -> String {
        let state = scratch("count-doctor");
        write_cache(&state, crate::messages::now(), Channel::Main, components);
        doctor_line(&state, Channel::Main, components).1.split(" (checked").next().unwrap().to_string()
    }

    fn publish(dir: &Path, tag: &str) {
        let target = crate::release::target_triple(std::env::consts::OS, std::env::consts::ARCH).unwrap();
        write(&dir.join("releases").join(tag).join(format!("kebbie-{}-{target}.tar.gz", tag.trim_start_matches('v'))), "binary");
    }

    #[test]
    fn a_release_checkout_on_an_unpublished_tag_offers_no_rebuild() {
        let on_draft = Component { name: KEBBIE.to_string(), installed: Some("0.24.0".to_string()), built: Some("e70d5d5".to_string()), checkout: Some("0.25.0".to_string()), latest: Some("v0.24.0".to_string()), unpublished: Some("v0.25.0".to_string()), error: None, new_commits: None };
        assert!(!on_draft.newer() && notice(std::slice::from_ref(&on_draft), None, Channel::Release).is_empty(), "never ↑ kebbie 0.25.0 while 0.25.0 is a draft");
        assert_eq!(render(std::slice::from_ref(&on_draft), None, Channel::Release), "kebbie  0.24.0 installed (e70d5d5), the latest; kebbie 0.25.0 is not published yet; try again in a while");
        let nothing_published = Component { latest: None, error: Some(crate::release::not_published("v0.25.0")), ..on_draft.clone() };
        assert!(notice(&[nothing_published], None, Channel::Release).is_empty());
        let main = Component { latest: Some("0.25.0".to_string()), unpublished: None, ..on_draft };
        assert_eq!(notice(std::slice::from_ref(&main), None, Channel::Main), [("kebbie".to_string(), "main".to_string())], "a main checkout ahead of its binary is rebuilt");
        let counted = Component { new_commits: Some(3), ..main };
        assert_eq!(notice(std::slice::from_ref(&counted), None, Channel::Main), [("kebbie".to_string(), "main, 3 new".to_string())]);
        assert_eq!(render(&[counted], None, Channel::Main), "kebbie  main installed (e70d5d5), the checkout is newer: rebuild, 3 new on main\n\nkebbie update brings everything to the latest.");
    }

    #[test]
    fn an_unpublished_release_is_looked_for_again_after_fifteen_minutes() {
        let state = scratch("pending");
        let fetched = std::cell::Cell::new(0);
        let pending = Component { name: KEBBIE.to_string(), latest: Some("v0.24.0".to_string()), unpublished: Some("v0.25.0".to_string()), ..Component::default() };
        let fetch = || { fetched.set(fetched.get() + 1); vec![pending.clone()] };
        current(&state, 1_000, Channel::Release, Vec::new(), fetch);
        current(&state, 1_000 + PENDING_EVERY - 1, Channel::Release, Vec::new(), fetch);
        assert_eq!(fetched.get(), 1);
        current(&state, 1_000 + PENDING_EVERY, Channel::Release, Vec::new(), fetch);
        assert_eq!(fetched.get(), 2, "not six hours while a tagged release waits to be published");
    }

    #[test]
    fn the_installed_version_is_what_the_binary_says() {
        assert_eq!(parse_binary_version("kebbie 0.24.0 (e70d5d5 2026-10-20)\n"), Some(("0.24.0".to_string(), Some("e70d5d5".to_string()))));
        assert_eq!(parse_binary_version("kebbie 0.24.0\n"), Some(("0.24.0".to_string(), None)), "a build outside git names no commit");
        assert_eq!(parse_binary_version("usage: kebbie <command>"), None);
        assert_eq!(parse_binary_version(""), None);
        let own = std::env::current_exe().unwrap();
        assert!(binary_version(&own.with_file_name("no-such-binary")).is_none());
    }

    #[test]
    fn an_override_shows_in_the_check_the_notice_and_doctor() {
        let state = scratch("override");
        std::fs::write(state.join(crate::release::OVERRIDE_FILE), r#"{"branch":"try-this","sha":"abcdef0123"}"#).unwrap();
        let running = crate::release::read_override(&state).unwrap();
        let kebbie = Component { name: KEBBIE.to_string(), installed: Some("0.20.0".to_string()), latest: Some("v0.20.0".to_string()), ..Component::default() };
        let text = render(std::slice::from_ref(&kebbie), Some(&running.describe(Channel::Release)), Channel::Release);
        assert!(text.contains("kebbie is running try-this @ abcdef0, not the release channel; kebbie update --stable returns to it."), "{text}");
        assert_eq!(notice(&[kebbie], Some(&running), Channel::Release), [("running".to_string(), "try-this, not the channel".to_string())]);
        assert_eq!(doctor_line(&state, Channel::Release, &[]), (false, "kebbie is running try-this @ abcdef0, not the release channel; kebbie update --stable returns to it".to_string()));
    }

    #[test]
    fn the_cache_claims_the_check_before_fetching() {
        let state = scratch("claim");
        current(&state, 50, Channel::Main, Vec::new(), || {
            assert_eq!(read_cache(&state).map(|cache| cache.checked_at), Some(50));
            Vec::new()
        });
    }

    #[test]
    fn doctor_reads_the_cache_and_names_what_is_newer() {
        let state = scratch("doctor");
        let installed = vec![Component::new(KEBBIE, Some("0.18.1".to_string())), Component::new(VAULT, Some("0.2.17".to_string()))];
        assert!(doctor_line(&state, Channel::Main, &installed).1.starts_with("not checked yet"));
        let latest = |name: &str, version: &str| Component { name: name.to_string(), installed: None, latest: Some(version.to_string()), ..Component::default() };
        write_cache(&state, crate::messages::now(), Channel::Main, &[latest(KEBBIE, "0.18.2"), latest(VAULT, "0.2.17")]);
        assert_eq!(doctor_line(&state, Channel::Main, &installed), (false, "kebbie main (checked just now); kebbie update".to_string()), "the main channel names no number");
        let built = |name: &str, sha: &str| Component { built: Some(sha.to_string()), ..Component::new(name, Some("0.18.1".to_string())) };
        let installed_at = vec![built(KEBBIE, "02c7fe0"), Component::new(VAULT, Some("0.2.16".to_string()))];
        write_cache(&state, crate::messages::now(), Channel::Main, &[Component { new_commits: Some(3), latest: Some("0.18.2".to_string()), ..built(KEBBIE, "02c7fe0") }, latest(VAULT, "0.2.17")]);
        assert_eq!(doctor_line(&state, Channel::Main, &installed_at), (false, "kebbie main, 3 new, vault plugin 0.2.16 → 0.2.17 (checked just now); kebbie update".to_string()));
        assert_eq!(cached(&state, Channel::Main, &installed_at)[0].new_commits, Some(3), "the board reads the count the check made");
        assert_eq!(cached(&state, Channel::Main, &[built(KEBBIE, "9cbd545")])[0].new_commits, None, "a count made against another build is no count");
        write_cache(&state, crate::messages::now(), Channel::Release, &[latest(KEBBIE, "v0.18.2")]);
        assert_eq!(doctor_line(&state, Channel::Release, &installed), (false, "kebbie 0.18.1 → v0.18.2 (checked just now); kebbie update".to_string()));
        write_cache(&state, crate::messages::now(), Channel::Main, &[latest(KEBBIE, "0.18.1"), latest(VAULT, "0.2.17")]);
        assert_eq!(doctor_line(&state, Channel::Main, &installed), (true, "everything is the latest (checked just now)".to_string()));
    }

    #[test]
    fn the_pin_is_read_from_the_hook_commands() {
        let pinned = |name: &str, version: &str| Some((name.to_string(), version.to_string()));
        assert_eq!(pin(r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"uvx notes-vault-mcp==0.6.0 hook session-start"}]}]}}"#), pinned("notes-vault-mcp", "0.6.0"));
        assert_eq!(pin("uvx mindin==0.14.0 hook stop"), pinned("mindin", "0.14.0"), "the package is whatever the hooks pin");
        assert_eq!(pin("uvx notes-vault-mcp hook"), None);
        assert_eq!(pin("notes-vault-mcp==0.6.0rc1 hook"), pinned("notes-vault-mcp", "0.6.0rc1"));
        assert_eq!(pin("notes-vault-mcp== hook"), None);
    }

    #[test]
    fn kebbies_version_is_the_plugin_manifests_and_the_cargo_manifest_stands_in() {
        let read = |files: &'static [(&'static str, &'static str)]| move |name: &str| files.iter().find(|(file, _)| *file == name).map(|(_, text)| text.to_string());
        assert_eq!(kebbie_version(read(&[(".claude-plugin/plugin.json", r#"{"version":"0.19.0"}"#), ("Cargo.toml", "[package]\nversion = \"0.18.0\"\n")])), Some("0.19.0".to_string()));
        assert_eq!(kebbie_version(read(&[("Cargo.toml", "[package]\nname = \"kebbie\"\nversion = \"0.18.0\"\n")])), Some("0.18.0".to_string()));
        assert_eq!(kebbie_version(read(&[(".claude-plugin/plugin.json", "not json")])), None);
        assert_eq!(kebbie_version(read(&[])), None);
        let manifest: toml::Table = include_str!("../Cargo.toml").parse().unwrap();
        let plugin: Value = serde_json::from_str(include_str!("../.claude-plugin/plugin.json")).unwrap();
        let herdr: toml::Table = include_str!("../herdr-plugin.toml").parse().unwrap();
        let cargo = manifest["package"]["version"].as_str().unwrap();
        assert_eq!(plugin["version"].as_str().unwrap(), cargo, "the three manifests release together");
        assert_eq!(herdr["version"].as_str().unwrap(), cargo);
    }

    #[test]
    fn a_cache_that_cannot_be_read_is_no_cache() {
        let state = scratch("broken");
        std::fs::write(cache_file(&state), "not json").unwrap();
        assert!(read_cache(&state).is_none());
        std::fs::write(cache_file(&state), r#"{"components":[{"name":"kebbie"},{"installed":"x"}]}"#).unwrap();
        assert!(read_cache(&state).is_none(), "no checked_at, no cache");
        std::fs::write(cache_file(&state), r#"{"checked_at":5,"components":[{"name":"kebbie"},{"installed":"x"}]}"#).unwrap();
        let cache = read_cache(&state).unwrap();
        assert_eq!((cache.checked_at, cache.components.len()), (5, 1), "a component without a name is dropped");
        let _ = std::fs::remove_dir_all(state);
    }
}

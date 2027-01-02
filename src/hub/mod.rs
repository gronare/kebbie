pub mod backlog;
pub mod blobs;
pub mod board;
pub mod card;
pub mod commands;
pub mod connect;
pub mod console;
pub mod devices;
pub mod http;
pub mod identity;
pub mod inbox;
pub mod lead;
pub mod notices;
pub mod pair;
pub mod qr;
pub mod relay;
pub mod report;
pub mod review;
pub mod shape;
pub mod start;
#[cfg(test)]
pub(crate) mod tests;

use std::io::Write;
use std::path::Path;

use kebbie_hub_api::{JoinRequest, Joined, MachineName};
use kebbie_hub_protocol::SecretKeys;

use crate::doctor::{Check, Level};
use crate::sh::Result;
use http::{CALL, Client, HubError};
use identity::Identity;

pub const EVERY: u64 = 15;

pub const UNREAD: &str = "no browser can read this machine's board, as it holds no account key, which only connecting from the link kebbie hub connect shows hands over";
pub const RECONNECT: &str = "kebbie hub leave, then kebbie hub connect";

pub const DEV_VAR: &str = "KEBBIE_HUB_DEV";
pub const DEV_URL_VAR: &str = "KEBBIE_HUB_DEV_URL";
pub const DEV_URL: &str = "http://localhost:8470";

pub fn dev_in(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let on = env(DEV_VAR).map(|value| value.trim().to_ascii_lowercase()).is_some_and(|value| !matches!(value.as_str(), "" | "0" | "false"));
    on.then(|| env(DEV_URL_VAR).map(|url| url.trim().trim_end_matches('/').to_string()).filter(|url| !url.is_empty()).unwrap_or_else(|| DEV_URL.to_string()))
}

#[cfg(test)]
thread_local! {
    static DEV_HERE: std::cell::RefCell<Option<Option<String>>> = const { std::cell::RefCell::new(None) };
}

// The one switch to the dev hub: the hub's address and the identity's directory both follow it, so a dev session never reads or writes the real connection.
pub fn dev() -> Option<String> {
    #[cfg(test)]
    if let Some(set) = DEV_HERE.with(|here| here.borrow().clone()) {
        return set;
    }
    dev_in(|name| std::env::var(name).ok())
}

#[cfg(test)]
pub(crate) fn on_dev_hub<T>(url: &str, run: impl FnOnce() -> T) -> T {
    DEV_HERE.with(|here| *here.borrow_mut() = Some(Some(url.to_string())));
    let done = run();
    DEV_HERE.with(|here| *here.borrow_mut() = None);
    done
}

pub fn dev_label(url: &str) -> String {
    format!("dev hub · {}", host(url))
}

pub fn configured_url(config: &Path) -> Result<Option<String>> {
    match dev() {
        Some(url) => Ok(Some(url)),
        None => Ok(crate::config::load_machine(config)?.hub_url),
    }
}

fn loopback(host: &str) -> bool {
    let name = host.rsplit_once(':').filter(|(name, port)| !name.is_empty() && port.chars().all(|character| character.is_ascii_digit())).map_or(host, |(name, _)| name);
    matches!(name, "localhost" | "127.0.0.1" | "[::1]")
}

// The token travels in every call, so plain http is for a hub on this machine only.
pub fn hub_url(url: &str) -> Result<String> {
    let url = url.trim().trim_end_matches('/');
    let host = |rest: &str| rest.split(['/', '?', '#']).next().unwrap_or_default().to_string();
    match url.split_once("://") {
        Some(("https", rest)) if !host(rest).is_empty() => Ok(url.to_string()),
        Some(("http", rest)) if loopback(&host(rest)) => Ok(url.to_string()),
        Some(("http", _)) => Err(format!("{url}: a hub on another machine takes https, since the machine's token goes with every call")),
        _ => Err(format!("{url} is not a hub address; it looks like https://hub.example.com")),
    }
}

fn already(joined: &Identity) -> String {
    format!("this machine has joined {} as {} already; kebbie hub leave first", joined.url, joined.name)
}

pub type AskName = dyn Fn(&str) -> Result<String>;

#[derive(Debug, PartialEq)]
pub enum Named {
    Configured(String),
    Chosen(String),
    Host(String),
}

impl Named {
    pub fn name(&self) -> &str {
        match self {
            Named::Configured(name) | Named::Chosen(name) | Named::Host(name) => name,
        }
    }
}

pub fn name_for_join(configured: Option<&str>, given: Option<&str>, ask: Option<&AskName>) -> Result<Named> {
    let host = crate::config::short_hostname();
    let given = given.map(str::trim).filter(|name| !name.is_empty());
    Ok(match (given, configured, ask) {
        (Some(name), Some(configured), _) if name == configured => Named::Configured(name.to_string()),
        (Some(name), _, _) => Named::Chosen(name.to_string()),
        (None, Some(configured), _) => Named::Configured(configured.to_string()),
        (None, None, Some(ask)) => Named::Chosen(Some(ask(&host)?.trim().to_string()).filter(|answer| !answer.is_empty()).unwrap_or(host)),
        (None, None, None) => Named::Host(host),
    })
}

fn ask_name(host: &str) -> Result<String> {
    print!("Name this machine (shown on your phone and to your other machines) [{host}]: ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|error| format!("reading the name: {error}"))?;
    Ok(answer)
}

// A config.toml linked in from dotfiles is shared with other machines, so the one key that must differ per machine is never written through it.
fn linked(config: &Path) -> bool {
    std::fs::symlink_metadata(config).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

pub fn checked_name(config: &Path, configured: Option<&str>, given: Option<&str>, ask: Option<&AskName>) -> Result<Named> {
    let named = name_for_join(configured, given, ask)?;
    if let Named::Chosen(name) = &named {
        crate::config::valid_machine_name(name)?;
        if !linked(config) {
            crate::routine_file::check_machine_name_in(config, name)?;
        }
    }
    Ok(named)
}

pub fn name_detail(config: &Path, named: Named, configured: Option<String>, name: &str) -> Option<(&'static str, String)> {
    let set = format!("[machine] name = {name:?}");
    match named {
        Named::Configured(_) => None,
        Named::Chosen(_) if linked(config) => {
            let after = configured.map_or(String::new(), |configured| format!("; until then the hub shows it as {configured:?} after the next post, the name that file sets"));
            Some(("not set", format!("{} is a link, so kebbie writes no per-machine key through it; set {set} there or in a config.toml of this machine's own{after}", crate::config::shown(config))))
        }
        Named::Chosen(chosen) => Some(match crate::routine_file::set_machine_name_in(config, &chosen) {
            Ok(()) => ("set", format!("{set} in {}", config.display())),
            Err(error) => ("not set", format!("{set} in {}: {error}; set it by hand so the vault and the phone use one name", config.display())),
        }),
        Named::Host(_) => Some(("named", format!("after the host; set [machine] name in {} and the hub shows the new name after the next post", config.display()))),
    }
}

pub fn join_named(state: &Path, config: &Path, url: &str, code: &str, given: Option<&str>, ask: Option<&AskName>, now: u64) -> Result<String> {
    if let Some(joined) = identity::load(state)? {
        return Err(already(&joined));
    }
    let configured = crate::config::load_machine(config)?.machine_name;
    let named = checked_name(config, configured.as_deref(), given, ask)?;
    let joined = join(state, url, code, named.name(), now)?;
    let notice = crate::notice::Notice::new(crate::notice::Tone::Done, format!("Joined {} as {}", joined.url, joined.name)).next(format!("It belongs to no account, so no browser reads its board; to see it in the browser: {RECONNECT}."));
    match name_detail(config, named, configured, &joined.name) {
        Some((label, text)) => notice.detail(label, text),
        None => notice,
    }.ok()
}

pub fn rename_machine(config: &Path, name: &str) -> Result<String> {
    let name = crate::config::valid_machine_name(name)?;
    if linked(config) {
        return Err(format!("{} is a link, so kebbie writes no per-machine key through it; set [machine] name = {name:?} there or in a config.toml of this machine's own", crate::config::shown(config)));
    }
    crate::routine_file::check_machine_name_in(config, &name)?;
    crate::routine_file::set_machine_name_in(config, &name)?;
    Ok(name)
}

// Only a name set in config.toml renames the machine on the hub; the host's name, which may drift, never does.
pub fn configured_name(config: &Path) -> Option<String> {
    crate::config::load_machine(config).ok()?.machine_name
}

pub fn sync_name(state: &Path, configured: Option<&str>) -> Result<()> {
    sync_name_at(&identity::dir(state), configured)
}

fn sync_name_at(dir: &Path, configured: Option<&str>) -> Result<()> {
    let Some(identity) = identity::load_at(dir)? else { return Ok(()) };
    let unchanged = (identity.name.clone(), None, None);
    let (name, error, stopped) = match configured.filter(|name| *name != identity.name) {
        None => unchanged,
        Some(name) if identity.rename_stopped.as_deref() == Some(name) => return Ok(()),
        Some(name) => match Client::new(&identity.url, Some(identity.token()), CALL).put::<_, MachineName>("/v1/m/name", &MachineName { name: name.to_string() }) {
            Ok(renamed) if renamed.name == name => (renamed.name, None, None),
            Ok(renamed) => (renamed.name.clone(), Some(format!("the hub took it as {:?}; kebbie tries again once [machine] name changes", renamed.name)), Some(name.to_string())),
            Err(error) if error.status() == Some(404) => (identity.name.clone(), Some("this hub cannot rename machines yet; update kebbie-hub".to_string()), None),
            Err(error) => (identity.name.clone(), Some(error.to_string()), None),
        },
    };
    if (&name, &error, &stopped) == (&identity.name, &identity.rename_error, &identity.rename_stopped) {
        return Ok(());
    }
    // A connect may have pinned the account since the load above, so only the name fields are written over a fresh load.
    let Some(mut current) = identity::load_at(dir)? else { return Ok(()) };
    current.name = name;
    current.rename_error = error;
    current.rename_stopped = stopped;
    identity::save_at(dir, &current)
}

fn rename_line(identity: &Identity, configured: Option<&str>) -> Option<String> {
    let configured = configured.filter(|name| *name != identity.name)?;
    Some(match &identity.rename_error {
        Some(error) if identity.rename_stopped.is_some() => format!("the hub shows this machine as {:?}, not {configured:?}: {error}", identity.name),
        Some(error) => format!("the hub still shows this machine as {:?}; renaming it to {configured:?} failed: {error}; kebbie tries again on the next post", identity.name),
        None => format!("the hub shows this machine as {:?} until the keeper's next post or kebbie hub status renames it to {configured:?}", identity.name),
    })
}

pub fn join(state: &Path, url: &str, code: &str, name: &str, now: u64) -> Result<Identity> {
    if let Some(joined) = identity::load(state)? {
        return Err(already(&joined));
    }
    let url = hub_url(url)?;
    let keys = SecretKeys::generate();
    let client = Client::new(&url, None, CALL);
    let joined: Joined = client.post("/v1/m/join", &JoinRequest { code: code.trim().to_string(), name: name.to_string(), keys: keys.public() }).map_err(|error| match (&error, error.status()) {
        (HubError::ProRequired { url }, _) => connect::second_machine(url.as_deref()),
        (_, Some(401)) => "the hub refused that join code: it is used, expired or mistyped; mint a new one with kebbie-hub admin join-code".to_string(),
        _ => error.to_string(),
    })?;
    let identity = Identity::new(&client.moved().unwrap_or(url), joined.machine, name, joined.token, &keys, now);
    identity::save(state, &identity)?;
    Ok(identity)
}

pub fn since(at: u64, now: u64) -> String {
    let seconds = now.saturating_sub(at);
    match seconds {
        0..60 => format!("{seconds} s ago"),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        _ => {
            let day = |at: u64| (at as i64 + crate::routines::local_offset(at)).div_euclid(86_400);
            match day(now) - day(at) {
                ..=0 => "today".to_string(),
                1 => "yesterday".to_string(),
                days => format!("{days} days ago"),
            }
        }
    }
}

fn ago(at: Option<u64>, now: u64) -> String {
    at.map_or("never".to_string(), |at| format!("{} ago", crate::keeper::span(now.saturating_sub(at))))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sent {
    Yes,
    Failed,
    NotYet,
}

// The newest of the last post and the last failure says how the board stands, so a failure fixed by a later post shows as sent.
pub fn board_line(relay: &relay::Relay, pinned: bool, now: u64) -> (Sent, String) {
    if !pinned {
        return (Sent::Failed, format!("Board not sent: {UNREAD}; {RECONNECT}"));
    }
    let failed_last = relay.error_at.is_some_and(|failed| relay.posted_at.is_none_or(|posted| failed >= posted));
    if let Some(refusal) = relay.not_enabled_error() {
        return (Sent::Failed, refusal.to_string());
    }
    match (&relay.error, relay.posted_at) {
        (Some(error), _) if failed_last => {
            let when = relay.error_at.map_or(String::new(), |at| format!(" ({})", since(at, now)));
            let reason = match error.strip_prefix("could not reach the hub: ") {
                Some(_) => "the hub can't be reached".to_string(),
                None => error.clone(),
            };
            (Sent::Failed, format!("Board not sent: {reason}{when}"))
        }
        (_, Some(_)) => (Sent::Yes, "Board is being sent".to_string()),
        (_, None) => (Sent::NotYet, "Board not sent yet; the keeper sends it within a minute".to_string()),
    }
}

pub fn host(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest)
}

pub fn status_text(state: &Path, configured: Option<&str>, now: u64) -> Result<String> {
    let dev = dev().map(|url| format!("{} ({DEV_VAR} is set; the real hub connection is left as it is)", dev_label(&url)));
    let Some(identity) = identity::load(state)? else {
        let not = "Not connected to a hub. kebbie hub connect, or H on the board, shows this machine's board on your phone.";
        return Ok(dev.map_or(not.to_string(), |dev| format!("{dev}\n{not}")));
    };
    let relay = relay::load(state);
    let mut lines: Vec<String> = dev.into_iter().collect();
    lines.extend([format!("hub:      {}", identity.url), format!("machine:  {} ({})", identity.name, identity.machine)]);
    lines.extend(rename_line(&identity, configured).map(|line| format!("name:     {line}")));
    lines.push(match &identity.account {
        Some(account) => {
            let (signing, encryption) = account.prints();
            format!("account:  {} · signing key {signing} · encryption key {encryption}", account.key.account)
        }
        None => format!("account:  none, so {UNREAD}; connect it from the link: {RECONNECT}"),
    });
    lines.push(match crate::config::hub_gates() {
        (_, Some(error)) => format!("commands: off, and devices are approved only here, until config.toml parses ({error})"),
        (gates, None) => commands_line(gates.commands),
    });
    lines.push(match relay.posted_at {
        Some(at) => format!("board:    rev {} posted {}", relay.rev, ago(Some(at), now)),
        None => "board:    not posted yet".to_string(),
    });
    lines.extend(relay.posted_at.and(shape::left_out(relay.reads)).map(|left| format!("shape:    {left}")));
    if let Some(error) = &relay.error {
        lines.push(format!("error:    {error} ({})", ago(relay.error_at, now)));
    }
    Ok(lines.join("\n"))
}

pub fn commands_line(policy: crate::config::HubCommands) -> String {
    let keys = policy.keys();
    let takes = if keys.is_empty() { "off".to_string() } else { keys.join(", ") };
    format!("commands: {takes} (hub.commands = [{}])", keys.iter().map(|key| format!("{key:?}")).collect::<Vec<_>>().join(", "))
}

// Nothing here proves the new address is the same hub, so no token goes there until the user has chosen it.
pub fn move_to(state: &Path, url: &str) -> Result<String> {
    let mut identity = identity::load(state)?.ok_or("this machine is not connected to a hub; kebbie hub connect first")?;
    let url = hub_url(url)?;
    reach(&url).map_err(|error| format!("{url} does not answer as a kebbie hub: {error}; nothing changed"))?;
    let before = std::mem::replace(&mut identity.url, url);
    identity::save(state, &identity)?;
    crate::notice::Notice::new(crate::notice::Tone::Done, format!("Moved from {before} to {}", identity.url)).next("The keeper posts the board there from now on.").ok()
}

#[derive(Debug, PartialEq)]
enum Left {
    Removed,
    Kept,
    Unsent(String),
}

// A 401 means the hub knows the token no more, which is the outcome leaving asks for.
fn tell_hub(identity: &Identity) -> Left {
    match Client::new(&identity.url, Some(identity.token()), CALL).post::<_, ()>("/v1/m/leave", &serde_json::json!({})) {
        Ok(()) => Left::Removed,
        Err(error) if error.status() == Some(401) => Left::Removed,
        Err(error) if error.status() == Some(404) => Left::Kept,
        Err(error) => Left::Unsent(error.to_string()),
    }
}

// The hub is told before the token is forgotten, since the token is what lets the machine remove itself.
pub fn leave(state: &Path) -> Result<String> {
    let Some(identity) = identity::load(state)? else { return Ok("Not connected to a hub; nothing to leave.".to_string()) };
    let left = tell_hub(&identity);
    identity::forget(state)?;
    let notice = crate::notice::Notice::new(crate::notice::Tone::Done, format!("This machine left {}", identity.url));
    let admin = format!("its admin removes it with kebbie-hub admin remove-machine {}", identity.machine);
    match left {
        Left::Removed => notice.next("The hub removed the machine and its board, and your phone no longer lists it."),
        Left::Kept => notice.next(format!("This hub cannot remove a machine that leaves, so it still lists machine {}; {admin}.", identity.machine)),
        Left::Unsent(error) => notice.next(format!("The hub could not be told ({error}), so it still lists machine {}; {admin}.", identity.machine)),
    }.ok()
}

pub fn tick() -> Result<()> {
    let (state, now) = (crate::lead::state_dir()?, crate::messages::now());
    tick_in(&state, configured_name(&crate::config::path()).as_deref(), now, || board::gather(&state, now), || lead_round(&state, now))
}

// The lead's thread read on from its transcript; what the lead took is answered to the device that sent it, and its reply to a device, or while you are away, is a notice.
fn lead_round(state: &Path, now: u64) -> Option<crate::lead_thread::Thread> {
    let answer = |dir: &Path, result| commands::answer_later(dir, result, now);
    let notify = |first: &str| notices::send(&notices::About::LeadAnswered { first: first.to_string() }, None);
    crate::lead_thread::tick(state, now, &answer, &notify)
}

// The keeper posts to the real hub and to the dev hub alike, whichever this machine is connected to, so a keeper started without KEBBIE_HUB_DEV still serves a dev connection.
pub fn tick_in(state: &Path, configured: Option<&str>, now: u64, gather: impl Fn() -> Result<(kebbie_hub_protocol::Board, Vec<blobs::Attachment>)>, lead: impl Fn() -> Option<crate::lead_thread::Thread>) -> Result<()> {
    let mut gathered = None;
    let mut failed = Vec::new();
    for dir in [identity::dir_of(state, false), identity::dir_of(state, true)] {
        let posted = (|| {
            sync_name_at(&dir, configured)?;
            let Some(identity) = identity::load_at(&dir)?.filter(|identity| identity.account.is_some()) else { return Ok(()) };
            let (board, attachments, thread) = match &gathered {
                Some(gathered) => gathered,
                None => {
                    let (board, attachments) = gather()?;
                    gathered.insert((board, attachments, lead()))
                }
            };
            let _ = devices::settle_due(&dir, devices::Policy::current(), now);
            notices::items_in(&dir, board, attachments).unwrap_or_default().iter().for_each(|about| notices::send_in(&dir, about));
            if let Err(error) = notices::questions_in(&dir, board, now) {
                crate::notify::log_error(state, &format!("hub notice: {error}"));
            }
            if let Some(account) = identity.account.as_ref() {
                let wire = notices::Wire { listed: &|| notices::listed_from(&identity), post: &|envelope| notices::post_to(&identity, envelope) };
                for problem in notices::retry_in(&dir, &identity, &account.key, devices::Policy::current(), &wire, now) {
                    crate::notify::log_error(state, &format!("hub notice: {problem}"));
                }
                if relay::retracts_at(&dir) {
                    let retracted = notices::retract_in(&dir, &identity, &account.key, devices::Policy::current(), &wire, now);
                    for problem in retracted.map_or_else(|error| vec![error], |delivered| delivered.problems) {
                        crate::notify::log_error(state, &format!("hub notice: {problem}"));
                    }
                }
            }
            let mut board = blobs::attach(&dir, board, attachments, now, blobs::put_with(&identity));
            board.lead = thread.as_ref().and_then(|thread| lead::seal(&dir, thread, now, blobs::put_with(&identity), blobs::delete_with(&identity)));
            board.devices = Some(devices::load(&dir).standings(devices::Policy::current(), now));
            relay::relay_at(&dir, &board, now).map(|_| ())
        })();
        failed.extend(posted.err());
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

pub fn interactive() -> bool {
    // SAFETY: isatty only reads the descriptor number.
    unsafe { libc::isatty(0) == 1 && libc::isatty(1) == 1 }
}

pub fn cli(action: Option<&str>, rest: &[String], name: Option<&str>) -> Result<String> {
    let state = crate::lead::state_dir()?;
    let now = crate::messages::now();
    match action {
        None | Some("status") => {
            let configured = configured_name(&crate::config::path());
            sync_name(&state, configured.as_deref())?;
            status_text(&state, configured.as_deref(), now)
        }
        Some("connect") => {
            crate::permit::user_only("connecting a hub")?;
            connect::cli(&state, &crate::config::path(), name, None, interactive(), now)
        }
        Some("join") => {
            crate::permit::user_only("joining a hub")?;
            let (Some(url), Some(code)) = (rest.first(), rest.get(1)) else { return Err("kebbie hub join needs the hub's address and a join code: kebbie hub join https://hub.example.com <join code>".to_string()) };
            let ask: Option<&AskName> = if interactive() { Some(&ask_name) } else { None };
            join_named(&state, &crate::config::path(), url, code, name, ask, now)
        }
        Some("leave") => {
            crate::permit::user_only("leaving the hub")?;
            leave(&state)
        }
        Some("move") => {
            crate::permit::user_only("moving the hub")?;
            let url = rest.first().ok_or("kebbie hub move needs the hub's new address: kebbie hub move https://hub.example.com")?;
            move_to(&state, url)
        }
        Some("devices") => devices::cli(&state, rest, now),
        Some(other) => Err(format!("kebbie hub knows connect, join, move, status, devices and leave, not {other}")),
    }
}

pub fn config_line(state: Option<&Path>) -> String {
    let value = match state.map(identity::load) {
        Some(Ok(Some(identity))) => format!("{:?}", identity.url),
        Some(Err(error)) => format!("unreadable ({error})"),
        _ => "none".to_string(),
    };
    format!("hub.connected = {value}  (kebbie hub connect)\n  The hub this machine posts its board to, sealed to the account that connected it; kebbie hub connect or join sets it, kebbie hub leave forgets it, kebbie hub move moves it. Kept in kebbie's state with the machine's keys, not in config.toml.")
}

fn check(level: Level, name: &str, fact: impl Into<String>, fix: Vec<String>) -> Check {
    Check::new(level, name, fact, fix)
}

pub fn doctor(state: &Path, configured: Option<&str>, now: u64, reach: impl FnOnce(&str) -> std::result::Result<(), String>) -> Check {
    let name = "hub";
    let identity = match identity::load(state) {
        Ok(Some(identity)) => identity,
        Ok(None) => return check(Level::Ok, name, "not connected; kebbie hub connect shows the board on your phone", Vec::new()).brief("hub not connected"),
        Err(error) => return check(Level::Fail, name, format!("this machine's hub identity is unreadable, so nothing is posted: {error}"), vec!["fix the file, or move it away and run kebbie hub connect again".to_string()]).brief("hub identity unreadable"),
    };
    let relay = relay::load(state);
    let posted = relay.posted_at.map_or("no board posted yet".to_string(), |at| format!("board rev {} posted {}", relay.rev, ago(Some(at), now)));
    let account = if identity.account.is_some() { "account key pinned" } else { "no account key" };
    let fact = format!("{} as {} · {account} · {posted}", identity.url, identity.name);
    if let Err(error) = reach(&identity.url) {
        return check(Level::Warn, name, format!("{fact}; not reachable: {error}"), vec!["check the address and your network; kebbie hub status shows the last error".to_string()]);
    }
    if identity.account.is_none() {
        return check(Level::Warn, name, format!("{fact}; {UNREAD}"), vec![format!("{RECONNECT}, and open the link it shows")]);
    }
    if let Some(refusal) = relay.not_enabled_error() {
        return check(Level::Warn, name, format!("{fact}; {refusal}"), vec!["everything on this machine keeps working; the board goes out again once the hub enables answering for your account".to_string()]);
    }
    if let Some(error) = &relay.error {
        return check(Level::Warn, name, format!("{fact}; last post failed {}: {error}", ago(relay.error_at, now)), vec!["kebbie hub status; the keeper retries by itself".to_string()]);
    }
    match (rename_line(&identity, configured), &identity.rename_error) {
        (Some(line), Some(_)) if identity.rename_stopped.is_some() => check(Level::Warn, name, format!("{fact}; {line}"), vec![format!("set [machine] name = {:?}, or a name the hub keeps as it is", identity.name)]),
        (Some(line), Some(_)) => check(Level::Warn, name, format!("{fact}; {line}"), vec!["kebbie hub status renames it now and shows the error if it fails again".to_string()]),
        (Some(line), None) => check(Level::Ok, name, format!("{fact}; {line}"), Vec::new()).brief(format!("hub {}", host(&identity.url))),
        (None, _) => check(Level::Ok, name, fact, Vec::new()).brief(format!("hub {}", host(&identity.url))),
    }
}

pub fn reach(url: &str) -> std::result::Result<(), String> {
    Client::new(url, None, std::time::Duration::from_secs(5)).reachable().map_err(|error| error.to_string())
}

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::sh::Result;

pub const LOCK: &str = "keeper.lock";
pub const STATUS: &str = "keeper.json";
pub const LOG: &str = "keeper.log";
const LOG_BYTES: u64 = 256 * 1024;
const MAX_BACKOFF: u64 = 15 * 60;
const SYNC_TIMEOUT: Duration = Duration::from_secs(10);
const SYNC_EVERY: u64 = 3;
const SLICE: Duration = Duration::from_millis(500);
pub const OFF: &str = "keeper: off ([keeper] enabled = false); an open board runs the routines";

#[derive(Default)]
pub struct Ctx {
    memory: crate::restart::Memory,
    stale: Vec<String>,
    stale_at: u64,
    notes: Vec<String>,
}

pub struct Routine {
    pub name: &'static str,
    pub every: u64,
    pub run: fn(&mut Ctx) -> Result<()>,
    pub dev: bool,
}

impl Routine {
    fn everyone(name: &'static str, every: u64, run: fn(&mut Ctx) -> Result<()>) -> Routine {
        Routine { name, every, run, dev: false }
    }

    fn dev(name: &'static str, every: u64, run: fn(&mut Ctx) -> Result<()>) -> Routine {
        Routine { name, every, run, dev: true }
    }
}

pub fn routines() -> Vec<Routine> {
    routines_for(crate::dev::on())
}

// A routine of kebbie's own development is registered only where crate::dev turns it on, so nowhere else lists it.
pub fn routines_for(dev: bool) -> Vec<Routine> {
    every_routine().into_iter().filter(|routine| dev || !routine.dev).collect()
}

// Every routine the keeper runs, each with its interval in seconds; a new routine is one more entry here.
fn every_routine() -> Vec<Routine> {
    vec![
        Routine::everyone("messages", 3, |_| crate::messages::flush().map(|_| ())),
        Routine::everyone("disk", crate::disk_trim::EVERY, |ctx| { ctx.notes.extend(crate::disk_trim::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("typed", 3, |_| { crate::typing::check(); Ok(()) }),
        Routine::everyone("restart", 60, restart),
        Routine::everyone("updates", 600, updates),
        Routine::everyone("agents", crate::agent_check::ROUTINE_EVERY, |ctx| { ctx.notes.extend(crate::agent_check::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("herdr", crate::herdr_link::EVERY, |ctx| { ctx.notes.extend(crate::herdr_link::heal()?); Ok(()) }),
        Routine::everyone("push", 15, |ctx| { let state = crate::lead::state_dir()?; ctx.notes.extend(crate::tasks::push_permitted(&state)); ctx.notes.extend(crate::tasks::complete_pushes(&state)); Ok(()) }),
        Routine::everyone("stage", 15, |ctx| { ctx.notes.extend(crate::tasks::stage_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("ci", 30, |_| { crate::ci::tick(&crate::lead::state_dir()?); Ok(()) }),
        Routine::everyone("after", crate::tasks::AFTER_EVERY, |ctx| { ctx.notes.extend(crate::tasks::after_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("promises", crate::tasks::PROMISES_EVERY, |ctx| { ctx.notes.extend(crate::tasks::promises_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("waiting", crate::tasks::AFTER_EVERY, |ctx| { ctx.notes.extend(crate::tasks::waiting_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("blocked", crate::tasks::BLOCKED_EVERY, |ctx| { ctx.notes.extend(crate::tasks::blocked_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("landed", crate::tasks::LANDED_EVERY, |ctx| { ctx.notes.extend(crate::tasks::landed_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("spaces", crate::tasks::LEFT_SPACES_EVERY, |ctx| { ctx.notes.extend(crate::tasks::left_spaces_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("programs", crate::tasks::LEFTOVERS_EVERY, |ctx| { ctx.notes.extend(crate::tasks::leftovers_tick()); Ok(()) }),
        Routine::everyone("follow", 60, |ctx| { ctx.notes.extend(crate::tasks::follow_tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("prompts", crate::menu::EVERY, |ctx| { ctx.notes.extend(crate::menu::tick(&crate::lead::state_dir()?)?); Ok(()) }),
        Routine::everyone("recover", 30, |_| { crate::recover::tick(&crate::lead::state_dir()?); Ok(()) }),
        Routine::everyone("comments", crate::comments::EVERY, |ctx| { ctx.notes.extend(crate::comments::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("mocks", crate::mock::EVERY, |ctx| { ctx.notes.extend(crate::mock::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::dev("faults", crate::faults::capture::EVERY, |ctx| { ctx.notes.extend(crate::faults::capture::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::dev("watch", crate::faults::watch::EVERY, |ctx| { ctx.notes.extend(crate::faults::watch::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("issues", crate::issue_recheck::EVERY, |ctx| { ctx.notes.extend(crate::issue_recheck::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("rules", crate::rules_check::EVERY, |ctx| { ctx.notes.extend(crate::rules_check::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("review", crate::rules_check::EVERY, |ctx| { ctx.notes.extend(crate::review::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("writer", crate::backlog_writer::EVERY, |ctx| { ctx.notes.extend(crate::backlog_writer::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("drafts", crate::vault_drafts::EVERY, |ctx| { ctx.notes.extend(crate::vault_drafts::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("start", crate::backlog_start::EVERY, |ctx| { ctx.notes.extend(crate::backlog_start::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("obstacle", crate::obstacle::EVERY, |ctx| { ctx.notes.extend(crate::obstacle::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("tests", crate::commit_tests::EVERY, |ctx| { ctx.notes.extend(crate::commit_tests::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("assess", crate::rules_check::EVERY, |ctx| { ctx.notes.extend(crate::assessment::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("verify", crate::rules_check::EVERY, |ctx| { ctx.notes.extend(crate::verify_weigh::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("routines", crate::routines::EVERY, |ctx| { ctx.notes.extend(crate::routines::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("clock", crate::clock::EVERY, |ctx| { ctx.notes.extend(crate::clock::tick(&crate::lead::state_dir()?)?); Ok(()) }),
        Routine::everyone("hub", crate::hub::EVERY, |_| crate::hub::tick()),
        Routine::everyone("reports", crate::hub::inbox::EVERY, |ctx| { ctx.notes.extend(crate::hub::inbox::tick(&crate::lead::state_dir()?)?); Ok(()) }),
        Routine::everyone("signals", crate::signals::EVERY, |ctx| { ctx.notes.extend(crate::signals::tick(&crate::lead::state_dir()?)?); Ok(()) }),
        Routine::everyone("install", crate::signals::EVERY, |_| { crate::install_signal::tick(&crate::lead::state_dir()?); Ok(()) }),
        Routine::everyone("machines", crate::vault_machines::EVERY, |ctx| { ctx.notes.extend(crate::vault_machines::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("inbox", crate::idea_mail::EVERY, |ctx| { ctx.notes.extend(crate::idea_mail::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("cards", crate::vault_card::EVERY, |ctx| { ctx.notes.extend(crate::vault_card::tick(&crate::lead::state_dir()?)); Ok(()) }),
        Routine::everyone("vault", crate::vault_snapshot::EVERY, |_| { crate::vault_snapshot::tick(&crate::lead::state_dir()?)?; crate::backlog::fetch_vault_bodies_if_listed(); Ok(()) }),
        Routine::everyone("outbox", crate::hub::report::UNASKED_EVERY, |ctx| { ctx.notes.extend(crate::hub::report::send_unasked_tick(&crate::lead::state_dir()?)?); Ok(()) }),
    ]
}

// The round is dated by its start, as a session restarted while it ran may still show stale in it.
fn restart(ctx: &mut Ctx) -> Result<()> {
    let began = crate::messages::now();
    let lines = crate::restart::run(crate::restart::Mode::Routine { min_idle: 0 }, &mut ctx.memory, None)?;
    ctx.notes.extend(lines.iter().filter(|line| line.said == "restarted" || line.said.starts_with("restart failed")).map(|line| format!("restart: {}: {}", line.label, line.said)));
    ctx.stale = stale_lines(&lines);
    ctx.stale_at = began;
    ctx.notes.extend(crate::known::announce()?.into_iter().map(|said| format!("update: {said}")));
    Ok(())
}

// herdr runs scripts/sync.sh only from an attached client's tab bar, which a client on another machine never does; its own thread, as a long routine round would outlast the tokens' 15 s ttl.
fn spawn_sync(dir: &Path) {
    let kept = dir.to_path_buf();
    let started = std::thread::Builder::new().name("sync".to_string()).spawn(move || {
        let round = || unpanicked(|| {
            let script = crate::lead::install_root()?.join("scripts/sync.sh");
            run_sync(sync_command(&script, Path::new(&crate::peers::installed_command()?)), SYNC_TIMEOUT)
        });
        sync_loop(round, stopping, pause, |line| log_line(&kept, line));
    });
    if let Err(error) = started {
        log_line(dir, &format!("sync did not start: {error}"));
    }
}

// Build turns go out every few seconds however long a round of the routines takes, as a guard that finds the keeper quiet builds without waiting.
fn spawn_builds(dir: &Path) {
    let kept = dir.to_path_buf();
    let started = std::thread::Builder::new().name("builds".to_string()).spawn(move || {
        builds_loop(|| unpanicked(crate::builds::tick_now), stopping, pause, |line| log_line(&kept, line));
    });
    if let Err(error) = started {
        log_line(dir, &format!("builds did not start: {error}"));
    }
}

pub fn builds_loop(mut round: impl FnMut() -> Result<Vec<String>>, stop: impl Fn() -> bool, mut wait: impl FnMut(u64), mut log: impl FnMut(&str)) {
    let mut last: Option<String> = None;
    while !stop() {
        let error = match round() {
            Ok(notes) => {
                notes.iter().for_each(|note| log(note));
                None
            }
            Err(error) => Some(error),
        };
        if error != last {
            log(&error.as_deref().map_or("builds: ok again".to_string(), |error| format!("builds: {error}")));
            last = error;
        }
        wait(crate::builds::EVERY);
    }
}

pub fn sync_loop(mut round: impl FnMut() -> Result<()>, stop: impl Fn() -> bool, mut wait: impl FnMut(u64), mut log: impl FnMut(&str)) {
    let mut last: Option<String> = None;
    while !stop() {
        let error = round().err();
        if error != last {
            log(&error.as_deref().map_or("sync: ok again".to_string(), |error| format!("sync: {error}")));
            last = error;
        }
        wait(SYNC_EVERY);
    }
}

pub fn sync_command(script: &Path, kebbie: &Path) -> Command {
    let mut command = Command::new("sh");
    command.arg(script).env("KEBBIE_BIN", kebbie);
    command
}

pub fn run_sync(command: Command, timeout: Duration) -> Result<()> {
    match crate::sh::output_with_timeout(command, timeout).map_err(|error| format!("sync.sh: {error}"))? {
        None => Err(format!("sync.sh: still running after {} ms", timeout.as_millis())),
        Some(done) if done.code == Some(0) => Ok(()),
        Some(done) => Err(format!("sync.sh: exit {}: {}", done.code.map_or("by signal".to_string(), |code| code.to_string()), done.stderr.trim())),
    }
}

fn updates(_: &mut Ctx) -> Result<()> {
    let places = crate::update_check::Places::current();
    let state = crate::lead::state_dir()?;
    crate::update_check::current(&state, crate::messages::now(), places.channel, crate::update_check::installed(&places), || crate::update_check::check(&places));
    Ok(())
}

// The board words the lead's line by its reasons, which ride after this mark, joined by "; ".
pub const REASONS: &str = " · as ";

pub fn stale_lines(lines: &[crate::restart::Line]) -> Vec<String> {
    lines.iter().filter(|line| line.stale).map(|line| match line.reasons.is_empty() {
        true => format!("{}: {}", line.label, line.said),
        false => format!("{}: {}{REASONS}{}", line.label, line.said, line.reasons.join("; ")),
    }).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub last: Option<u64>,
    pub failures: u32,
    pub error: Option<String>,
}

pub fn delay(every: u64, failures: u32) -> u64 {
    if failures == 0 {
        return every;
    }
    every.saturating_mul(1 << failures.min(10)).min(every.max(MAX_BACKOFF))
}

pub fn next_at(every: u64, track: &Track) -> u64 {
    track.last.map_or(0, |last| last + delay(every, track.failures))
}

pub fn due(routines: &[Routine], tracks: &[Track], now: u64) -> Vec<usize> {
    routines.iter().zip(tracks).enumerate().filter(|(_, (routine, track))| next_at(routine.every, track) <= now).map(|(index, _)| index).collect()
}

pub fn wait(routines: &[Routine], tracks: &[Track], now: u64) -> u64 {
    routines.iter().zip(tracks).map(|(routine, track)| next_at(routine.every, track).saturating_sub(now)).min().unwrap_or(60).clamp(1, 60)
}

pub fn record(track: &mut Track, now: u64, outcome: std::result::Result<(), String>) -> Option<String> {
    track.last = Some(now);
    match outcome {
        Ok(()) => {
            let recovered = track.failures > 0;
            track.failures = 0;
            track.error = None;
            recovered.then(|| "recovered".to_string())
        }
        Err(error) => {
            track.failures = track.failures.saturating_add(1);
            let changed = track.error.as_deref() != Some(error.as_str());
            track.error = Some(error.clone());
            changed.then_some(error)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Owner {
    Board,
    Keeper,
}

pub fn owner(enabled: bool) -> Owner {
    if enabled { Owner::Keeper } else { Owner::Board }
}

// A config.toml that does not parse leaves the keeper on, so a half-saved edit never hands the routines to the board and back.
pub fn enabled() -> bool {
    crate::config::keeper_enabled().unwrap_or(true)
}

pub fn current_owner() -> Owner {
    owner(enabled())
}

pub fn should_start(enabled: bool, running: bool) -> bool {
    enabled && !running
}

fn try_lock(file: &File, operation: libc::c_int) -> bool {
    // SAFETY: flock only reads the descriptor, which the File keeps open.
    unsafe { libc::flock(file.as_raw_fd(), operation | libc::LOCK_NB) == 0 }
}

// The kernel drops a flock when its holder exits, however it exits, so a lock file left by a dead keeper is free to take.
pub struct Held {
    _file: File,
    path: PathBuf,
    id: (u64, u64),
}

impl Drop for Held {
    // A child forked by another thread holds a copy of the descriptor until it execs; unlocking releases the lock for every copy at once.
    fn drop(&mut self) {
        // SAFETY: unlocks the descriptor this value owns.
        unsafe { libc::flock(self._file.as_raw_fd(), libc::LOCK_UN) };
    }
}

impl Held {
    pub fn still_ours(&self) -> bool {
        fs::metadata(&self.path).is_ok_and(|metadata| (metadata.dev(), metadata.ino()) == self.id)
    }
}

pub fn acquire(dir: &Path, exe: &Path, tries: u32) -> Result<Option<Held>> {
    crate::state::private_dir(dir)?;
    let path = dir.join(LOCK);
    for attempt in 0..tries.max(1) {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if !try_lock(&file, libc::LOCK_EX) {
            continue;
        }
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        let id = (metadata.dev(), metadata.ino());
        if !fs::metadata(&path).is_ok_and(|now| (now.dev(), now.ino()) == id) {
            continue;
        }
        file.set_permissions(fs::Permissions::from_mode(0o600)).map_err(|error| format!("{}: {error}", path.display()))?;
        let record = json!({ "pid": std::process::id(), "exe": exe.to_string_lossy(), "started": crate::messages::now(), "built": crate::update_check::own_commit() });
        file.set_len(0).and_then(|_| file.write_all(record.to_string().as_bytes())).map_err(|error| format!("{}: {error}", path.display()))?;
        return Ok(Some(Held { _file: file, path, id }));
    }
    Ok(None)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holder {
    pub pid: Option<u32>,
    pub exe: Option<String>,
    pub started: Option<u64>,
    pub built: Option<String>,
}

impl Holder {
    // The keeper's path is the current link, which names the new install while an old keeper still runs, so only the commit it recorded tells; one that recorded none is from before keepers did.
    pub fn other_than<'a>(&self, installed: Option<&'a str>) -> Option<&'a str> {
        installed.filter(|installed| self.built.as_deref() != Some(*installed))
    }

    pub fn runs(&self) -> String {
        self.built.as_deref().map_or("a kebbie that names no commit".to_string(), |built| format!("kebbie {built}"))
    }
}

pub fn installed_commit() -> Option<String> {
    crate::update_check::binary_version(Path::new(&crate::peers::installed_command().ok()?))?.1
}

pub fn holder(dir: &Path) -> Option<Holder> {
    let mut file = File::open(dir.join(LOCK)).ok()?;
    if try_lock(&file, libc::LOCK_SH) {
        // SAFETY: releases the probe's own shared lock on its own descriptor.
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        return None;
    }
    let mut text = String::new();
    let _ = file.read_to_string(&mut text);
    let record: Value = serde_json::from_str(&text).unwrap_or_default();
    Some(Holder {
        pid: record["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()),
        exe: record["exe"].as_str().map(str::to_string),
        started: record["started"].as_u64(),
        built: record["built"].as_str().map(str::to_string),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Identity {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
}

pub fn identity(path: &Path) -> Option<Identity> {
    let metadata = fs::metadata(path).ok().filter(|metadata| metadata.len() > 0)?;
    Some(Identity { dev: metadata.dev(), ino: metadata.ino(), len: metadata.len(), modified: (metadata.mtime(), metadata.mtime_nsec()) })
}

// A rebuilt or relinked binary must look the same on two checks in a row, so a half-written one is never started.
pub struct Binary {
    started: Option<Identity>,
    last: Option<Identity>,
}

impl Binary {
    pub fn new(now: Option<Identity>) -> Self {
        Self { started: now, last: now }
    }

    // Ends a round early, so a long one never keeps the old binary at work; the next rounds see whether the new one holds still.
    pub fn changed(&self, now: Option<Identity>) -> bool {
        now.is_some() && now != self.started
    }

    pub fn replaced(&mut self, now: Option<Identity>) -> bool {
        let replaced = now.is_some() && now != self.started && now == self.last;
        self.last = now;
        replaced
    }
}

struct Log(PathBuf);

impl Log {
    fn line(&self, text: &str) {
        if fs::metadata(&self.0).is_ok_and(|metadata| metadata.len() > LOG_BYTES) {
            let _ = fs::rename(&self.0, self.0.with_extension("log.1"));
        }
        if let Ok(mut file) = crate::state::append_to(&self.0) {
            let _ = writeln!(file, "{} {text}", stamp(crate::messages::now()));
        }
    }
}

pub fn log_line(state: &Path, text: &str) {
    Log(state.join(LOG)).line(text);
}

pub fn stamp(at: u64) -> String {
    let days = (at / 86_400) as i64;
    let seconds = at % 86_400;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

static STOP: AtomicBool = AtomicBool::new(false);

pub fn stopping() -> bool {
    STOP.load(Ordering::SeqCst)
}

extern "C" fn on_stop(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

// A stop waits for the routine under way, as one cut off between ending a Claude and resuming it would leave the pane without one.
fn catch_stop() {
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGTERM, on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
}

fn status_json(holder: &Holder, routines: &[Routine], tracks: &[Track], stale: &[String], stale_at: u64) -> Value {
    let rows: Vec<Value> = routines.iter().zip(tracks).map(|(routine, track)| json!({ "name": routine.name, "every": routine.every, "last": track.last, "failures": track.failures, "error": track.error })).collect();
    json!({ "pid": holder.pid, "exe": holder.exe, "started": holder.started, "routines": rows, "stale": stale, "stale_at": stale_at })
}

fn read_status(dir: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(dir.join(STATUS)).ok()?).ok()
}

// The stale sessions the running keeper last saw and when, for the board's pill; a dead keeper's leftovers count as none, seen at 0.
pub fn stale_in(dir: &Path) -> (u64, Vec<String>) {
    let Some(holder) = holder(dir) else { return (0, Vec::new()) };
    read_status(dir).filter(|status| holder.pid.is_some() && status["pid"].as_u64() == holder.pid.map(u64::from))
        .map(|status| (status["stale_at"].as_u64().unwrap_or(0), status["stale"].as_array().into_iter().flatten().filter_map(|line| line.as_str().map(str::to_string)).collect()))
        .unwrap_or_default()
}

pub fn stale() -> (u64, Vec<String>) {
    crate::lead::state_dir().map(|dir| stale_in(&dir)).unwrap_or_default()
}

pub fn span(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 if seconds % 3600 / 60 == 0 => format!("{}h", seconds / 3600),
        3600..86_400 => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{}d {}h", seconds / 86_400, seconds % 86_400 / 3600),
    }
}

pub fn render_status(enabled: bool, holder: Option<&Holder>, installed: Option<&str>, status: Option<&Value>, log: &Path, now: u64) -> String {
    let Some(holder) = holder else {
        let head = if enabled { "keeper: not running; kebbie keeper --start starts it, and so do herdr's startup and the board".to_string() } else { OFF.to_string() };
        return format!("{head}\nlog: {}", log.display());
    };
    let pid = holder.pid.map_or("?".to_string(), |pid| pid.to_string());
    let up = holder.started.map_or(String::new(), |started| format!(", up {}", span(now.saturating_sub(started))));
    let mut lines = vec![format!("keeper: running, pid {pid}{up}")];
    if !enabled {
        lines.push("  [keeper] enabled = false: it stops at its next round, and the board takes over".to_string());
    }
    lines.push(format!("binary: {}{}", holder.exe.as_deref().unwrap_or("?"), holder.built.as_deref().map_or(String::new(), |built| format!(" ({built})"))));
    if let Some(installed) = holder.other_than(installed) {
        lines.push(format!("  it still runs {}, not the installed {installed}: it moves over once the routine under way is done", holder.runs()));
    }
    lines.push(format!("log: {}", log.display()));
    let status = status.filter(|status| holder.pid.is_some() && status["pid"].as_u64() == holder.pid.map(u64::from));
    let Some(rows) = status.and_then(|status| status["routines"].as_array()) else {
        lines.push("routines: none has run yet".to_string());
        return lines.join("\n");
    };
    lines.push("routines:".to_string());
    let width = rows.iter().filter_map(|row| row["name"].as_str()).map(str::len).max().unwrap_or(0);
    for row in rows {
        let name = row["name"].as_str().unwrap_or("?");
        let every = format!("every {}", span(row["every"].as_u64().unwrap_or(0)));
        let last = row["last"].as_u64().map_or("not run yet".to_string(), |last| format!("last {} ago", span(now.saturating_sub(last))));
        let failed = match (row["failures"].as_u64().unwrap_or(0), row["error"].as_str()) {
            (0, _) | (_, None) => String::new(),
            (1, Some(error)) => format!(", failed: {error}"),
            (count, Some(error)) => format!(", failed {count} times in a row: {error}"),
        };
        lines.push(format!("  {name:<width$}  {every:<9}  {last}{failed}"));
    }
    lines.join("\n")
}

pub fn status_cli() -> Result<String> {
    let dir = crate::lead::state_dir()?;
    Ok(render_status(enabled(), holder(&dir).as_ref(), installed_commit().as_deref(), read_status(&dir).as_ref(), &dir.join(LOG), crate::messages::now()))
}

// Its own session, so a closing pane's hangup never reaches it, and its output in the log, so herdr's hook and kebbie update never wait on a pipe it holds.
// A panic in one round of a keeper thread or routine is that round's error, so the thread goes on with its next round.
pub fn unpanicked<T>(run: impl FnOnce() -> crate::sh::Result<T>) -> crate::sh::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| Err("panicked".to_string()))
}

const FROM_A_TASK: &str = "keeper: not started from a task's session, whose env blocks git push and empties the user's logins; the board starts it, or run kebbie keeper --start in your own terminal";

fn spawn(exe: &Path, dir: &Path) -> Result<std::process::Child> {
    let log = crate::state::append_to(&dir.join(LOG)).map_err(|error| format!("{}: {error}", dir.join(LOG).display()))?;
    let mut command = Command::new(exe);
    command.arg("keeper").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log)
        .env_remove("HERDR_PANE_ID").env_remove("HERDR_TAB_ID").env_remove("HERDR_WORKSPACE_ID");
    // SAFETY: setsid is async-signal-safe and touches nothing but the child.
    unsafe { command.pre_exec(|| if libc::setsid() == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    command.spawn().map_err(|error| format!("keeper: {}: {error}", exe.display()))
}

fn wait_for(mut done: impl FnMut() -> bool, timeout: Duration) -> bool {
    let started = Instant::now();
    while !done() {
        if started.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

pub fn start_in(dir: &Path, exe: &Path, enabled: bool) -> Result<String> {
    if !enabled {
        return Ok(OFF.to_string());
    }
    if let Some(running) = holder(dir) {
        return Ok(format!("keeper: already running (pid {})", running.pid.map_or("?".to_string(), |pid| pid.to_string())));
    }
    if crate::push_block::in_task_env() {
        return Err(FROM_A_TASK.to_string());
    }
    let mut child = spawn(exe, dir)?;
    let pid = child.id();
    if wait_for(|| holder(dir).is_some_and(|running| running.pid == Some(pid)) || child.try_wait().ok().flatten().is_some(), Duration::from_secs(5))
        && let Some(running) = holder(dir)
    {
        return Ok(format!("keeper: started (pid {})", running.pid.map_or("?".to_string(), |pid| pid.to_string())));
    }
    Err(format!("keeper: started pid {pid}, which holds no lock; see {}", dir.join(LOG).display()))
}

pub fn start() -> Result<String> {
    let dir = crate::lead::state_dir()?;
    start_in(&dir, &keeper_exe(&crate::peers::own_exe()?, crate::peers::kebbie_command, crate::peers::installed_command)?, enabled())
}

// A keeper of one of herdr's installs follows the current link, as an old install's own path never changes and would keep it there for good; a checkout's keeper follows its own binary.
fn keeper_exe(own: &Path, command: impl FnOnce() -> Result<String>, installed: impl FnOnce() -> Result<String>) -> Result<PathBuf> {
    if crate::installs::holds_binary(own) { installed() } else { command() }.map(PathBuf::from)
}

pub fn stop_in(dir: &Path, timeout: Duration) -> Result<String> {
    let Some(running) = holder(dir) else { return Ok("keeper: not running".to_string()) };
    let pid = running.pid.ok_or_else(|| crate::signals::internal("keeper.lock", crate::report_wire::SignalKind::CorruptState, "keeper: one runs, but its lock names no pid"))?;
    // SAFETY: a signal to the pid that holds the keeper's lock, read from that lock.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    if wait_for(|| holder(dir).is_none(), timeout) {
        Ok(format!("keeper: stopped (pid {pid})"))
    } else {
        Err(format!("keeper: pid {pid} is finishing a routine and stops once it is done"))
    }
}

pub fn stop() -> Result<String> {
    stop_in(&crate::lead::state_dir()?, Duration::from_secs(90))
}

pub fn stop_for_update(dir: &Path) -> bool {
    holder(dir).is_some() && stop_in(dir, Duration::from_secs(90)).is_ok()
}

// A routine can outlast the stop before the sessions restarted, so an old keeper still up is waited out here, or nothing would start the new one without a board.
pub fn start_after_update(dir: &Path, was_running: bool) -> String {
    let exe = match crate::peers::installed_command() {
        Ok(exe) => PathBuf::from(exe),
        Err(error) => return format!("keeper: {error}"),
    };
    if let Err(line) = stop_other(dir, installed_commit().as_deref(), Duration::from_secs(300)) {
        return line;
    }
    match start_in(dir, &exe, enabled()) {
        Ok(line) if was_running && line.starts_with("keeper: started") => line.replacen("keeper: started", "keeper: restarted on the new kebbie", 1),
        Ok(line) | Err(line) => line,
    }
}

fn stop_other(dir: &Path, installed: Option<&str>, timeout: Duration) -> Result<()> {
    match holder(dir) {
        Some(running) if running.other_than(installed).is_some() => stop_in(dir, timeout).map(|_| ()),
        _ => Ok(()),
    }
}

// The board's part: a keeper runs while it is on. The start goes through a short-lived kebbie, so the keeper is never the board's child; a board left from before an update starts the installed kebbie, never its own older binary.
pub fn ensure() {
    let Ok(dir) = crate::lead::state_dir() else { return };
    if !should_start(enabled(), holder(&dir).is_some()) {
        return;
    }
    let Ok(exe) = crate::peers::installed_command() else { return };
    if let Ok(child) = Command::new(exe).args(["keeper", "--start"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        crate::sh::reap(child);
    }
}

fn pause(seconds: u64) {
    let until = Instant::now() + Duration::from_secs(seconds);
    while !STOP.load(Ordering::SeqCst) && Instant::now() < until {
        std::thread::sleep(SLICE.min(until.saturating_duration_since(Instant::now())));
    }
}

pub fn run() -> Result<String> {
    if !enabled() {
        return Err(OFF.to_string());
    }
    if crate::push_block::in_task_env() {
        return Err(FROM_A_TASK.to_string());
    }
    let dir = crate::lead::state_dir()?;
    let own = crate::peers::own_exe()?;
    let exe = keeper_exe(&own, crate::peers::kebbie_command, crate::peers::installed_command)?;
    let Some(held) = acquire(&dir, &exe, 30)? else {
        let pid = holder(&dir).and_then(|running| running.pid).map_or("?".to_string(), |pid| pid.to_string());
        return Ok(format!("keeper: already running (pid {pid})"));
    };
    catch_stop();
    crate::login_env::import();
    let log = Log(dir.join(LOG));
    let me = Holder { pid: Some(std::process::id()), exe: Some(exe.to_string_lossy().to_string()), started: Some(crate::messages::now()), built: crate::update_check::own_commit() };
    log.line(&format!("started: pid {}, kebbie {}, {}", std::process::id(), env!("CARGO_PKG_VERSION"), exe.display()));
    crate::hub::commands::spawn(&dir);
    crate::vault_watch::spawn(&dir);
    spawn_sync(&dir);
    spawn_builds(&dir);
    if let Some(line) = crate::backlog_style::sync_here() {
        log.line(&line);
    }
    crate::jobs::spawn(&dir);
    let routines = routines();
    let mut tracks = vec![Track::default(); routines.len()];
    let mut ctx = Ctx::default();
    let mut binary = Binary::new(identity(&own));
    let reason = loop {
        if STOP.load(Ordering::SeqCst) {
            break "stopped".to_string();
        }
        if !held.still_ours() {
            break "its lock file is gone".to_string();
        }
        if !enabled() {
            break "[keeper] enabled = false".to_string();
        }
        if binary.replaced(identity(&exe)) {
            break "a new kebbie binary is in place".to_string();
        }
        let now = crate::messages::now();
        let ran = due(&routines, &tracks, now);
        for &index in &ran {
            if STOP.load(Ordering::SeqCst) || binary.changed(identity(&exe)) {
                break;
            }
            let routine = &routines[index];
            let outcome = unpanicked(|| (routine.run)(&mut ctx));
            if let Some(change) = record(&mut tracks[index], now, outcome) {
                if tracks[index].failures > 0 {
                    crate::faults::incidents::Incident::routine_failed(routine.name, &change).note();
                }
                let next = if tracks[index].failures > 0 { format!("; next try in {}", span(delay(routine.every, tracks[index].failures))) } else { String::new() };
                log.line(&format!("{}: {change}{next}", routine.name));
            }
            for note in ctx.notes.drain(..) {
                log.line(&note);
            }
        }
        if !ran.is_empty() {
            let _ = crate::state::write(&dir.join(STATUS), status_json(&me, &routines, &tracks, &ctx.stale, ctx.stale_at).to_string());
        }
        pause(wait(&routines, &tracks, crate::messages::now()));
    };
    crate::vault_watch::stop(&dir);
    let replaced = reason.starts_with("a new kebbie");
    crate::jobs::stop(replaced);
    log.line(&format!("exits: {reason}"));
    drop(held);
    if replaced {
        match spawn(&exe, &dir) {
            Ok(child) => log.line(&format!("handed over to pid {}", child.id())),
            Err(error) => log.line(&error),
        }
    }
    Ok(format!("keeper: {reason}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routine(name: &'static str, every: u64) -> Routine {
        Routine::everyone(name, every, |_| Ok(()))
    }

    #[test]
    fn the_keeper_runs_the_routine_that_moves_a_long_blocked_task_to_needs_you() {
        assert!(routines_for(false).iter().any(|routine| routine.name == "blocked" && routine.every == crate::tasks::BLOCKED_EVERY));
    }

    #[test]
    fn a_panic_in_a_round_is_its_error_and_the_hub_and_vault_threads_run_every_round_through_the_guard() {
        assert_eq!(unpanicked::<()>(|| panic!("a command broke")), Err("panicked".to_string()));
        assert_eq!(unpanicked(|| Ok(3)), Ok(3));
        let commands = include_str!("hub/commands.rs");
        assert!(commands.contains("unpanicked(|| round(") && commands.contains("unpanicked(|| released("), "a panic while a phone command is applied would end hub-commands or hub-devices for good");
        assert!(include_str!("vault_watch.rs").contains("unpanicked(|| Ok(follow("), "a panic while a vault change is applied would end the vault watch for good");
    }

    #[test]
    fn the_keeper_reports_a_running_dev_server_to_herdr_without_a_client_tab_bar() {
        let run = include_str!("keeper.rs").split("pub fn run() -> Result<String> {").nth(1).unwrap().split("let routines = routines();").next().unwrap();
        assert!(run.contains("spawn_sync(&dir);"), "with herdr attached from another machine no tab bar runs sync.sh on this one");
        let dir = crate::sh::test_dir("keeper-sync");
        let panes = r#"{"result":{"panes":[{"pane_id":"p_web","workspace_id":"w1","tab_id":"t1","agent":null}]}}"#;
        let tabs = r#"{"result":{"tabs":[{"tab_id":"t1","label":"server"}]}}"#;
        let info = r#"{"result":{"process_info":{"shell_pid":1,"foreground_processes":[{"pid":2,"name":"node","argv":["node","dev"]}]}}}"#;
        let herdr = format!(concat!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{0}/herdr.log'\ncase \"$1 $2\" in\n",
            "  'pane list') echo '{1}' ;;\n  'tab list') echo '{2}' ;;\n  'pane process-info') echo '{3}' ;;\nesac\n"), dir.display(), panes, tabs, info);
        crate::executable::write(dir.join("herdr"), herdr).unwrap();
        let mut command = sync_command(&Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/sync.sh"), Path::new("false"));
        command.env("HOME", &dir).env("HERDR_BIN_PATH", dir.join("herdr")).env("XDG_STATE_HOME", dir.join("state"));
        assert_eq!(run_sync(command, SYNC_TIMEOUT), Ok(()));
        let calls = fs::read_to_string(dir.join("herdr.log")).unwrap();
        assert!(calls.lines().any(|call| call.starts_with("workspace report-metadata w1 ") && call.contains("--token server=server")), "{calls}");
    }

    #[test]
    fn a_sync_that_fails_or_hangs_is_an_error_logged_once_until_it_runs_again() {
        let failing = sync_command(Path::new("/nonexistent/sync.sh"), Path::new("false"));
        assert!(run_sync(failing, SYNC_TIMEOUT).is_err_and(|error| error.starts_with("sync.sh: exit ")));
        let mut hanging = Command::new("sleep");
        hanging.arg("5");
        let started = Instant::now();
        assert!(run_sync(hanging, Duration::from_millis(200)).is_err_and(|error| error.contains("still running")));
        assert!(started.elapsed() < Duration::from_secs(3), "a hanging sync is stopped at its limit");
        let outcomes = std::cell::RefCell::new(vec![Ok(()), Err("x".to_string()), Err("x".to_string()), Ok(())]);
        let (rounds, mut logged, mut waits) = (std::cell::Cell::new(0), Vec::new(), Vec::new());
        sync_loop(|| { rounds.set(rounds.get() + 1); outcomes.borrow_mut().remove(0) }, || rounds.get() == 4, |seconds| waits.push(seconds), |line| logged.push(line.to_string()));
        assert_eq!(logged, ["sync: x", "sync: ok again"]);
        assert_eq!(waits, [SYNC_EVERY; 4]);
    }

    #[test]
    fn a_dead_keepers_lock_is_taken_over_and_a_live_one_is_not() {
        let dir = crate::sh::test_dir("keeper-lock");
        fs::write(dir.join(LOCK), r#"{"pid":999999,"exe":"/old/kebbie","started":1}"#).unwrap();
        assert_eq!(holder(&dir), None, "a lock file nobody holds is no keeper, whatever pid it names");
        let held = acquire(&dir, Path::new("/new/kebbie"), 1).unwrap().expect("a dead pid's lock is free");
        let running = holder(&dir).unwrap();
        assert_eq!((running.pid, running.exe.as_deref()), (Some(std::process::id()), Some("/new/kebbie")));
        assert!(acquire(&dir, Path::new("/other/kebbie"), 2).unwrap().is_none(), "a second keeper never runs beside the first");
        assert_eq!(fs::metadata(dir.join(LOCK)).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(held.still_ours());
        drop(held);
        assert_eq!(holder(&dir), None, "the lock goes with its holder");
        let again = acquire(&dir, Path::new("/new/kebbie"), 1).unwrap().unwrap();
        fs::remove_file(dir.join(LOCK)).unwrap();
        assert!(!again.still_ours(), "a removed state dir tells the keeper to go");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_scheduler_runs_what_is_due_and_backs_off_on_errors() {
        let routines = [routine("messages", 3), routine("restart", 60), routine("updates", 600)];
        let mut tracks = vec![Track::default(); 3];
        assert_eq!(due(&routines, &tracks, 1000), [0, 1, 2], "everything runs on the first round");
        for track in &mut tracks {
            record(track, 1000, Ok(()));
        }
        assert!(due(&routines, &tracks, 1002).is_empty());
        assert_eq!(due(&routines, &tracks, 1003), [0]);
        assert_eq!(due(&routines, &tracks, 1060), [0, 1]);
        assert_eq!(wait(&routines, &tracks, 1001), 2);
        assert_eq!(wait(&[routine("updates", 600)], &[Track { last: Some(1000), ..Track::default() }], 1000), 60, "never sleeps past a minute");
        assert_eq!(record(&mut tracks[1], 1060, Err("herdr agent list failed".to_string())).as_deref(), Some("herdr agent list failed"));
        assert_eq!(next_at(60, &tracks[1]), 1060 + 120);
        assert_eq!(record(&mut tracks[1], 1180, Err("herdr agent list failed".to_string())), None, "the same error is logged once");
        assert_eq!(next_at(60, &tracks[1]), 1180 + 240);
        assert_eq!(delay(60, 30), MAX_BACKOFF, "backing off stops at a quarter of an hour");
        assert_eq!(delay(3, 30), MAX_BACKOFF);
        assert_eq!(delay(3600, 5), 3600, "a routine slower than the cap keeps its own interval");
        assert_eq!(record(&mut tracks[1], 1420, Ok(())).as_deref(), Some("recovered"));
        assert_eq!((tracks[1].failures, next_at(60, &tracks[1])), (0, 1480));
    }

    #[test]
    fn the_routines_have_one_name_each_and_none_spins() {
        let routines = routines();
        let mut names: Vec<&str> = routines.iter().map(|routine| routine.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), routines.len());
        assert!(routines.iter().all(|routine| routine.every >= 3));
        assert_eq!(routines.iter().find(|routine| routine.name == "restart").map(|routine| routine.every), Some(60));
    }

    #[test]
    fn a_new_binary_is_seen_once_it_holds_still() {
        let dir = crate::sh::test_dir("keeper-binary");
        let exe = dir.join("kebbie");
        fs::write(&exe, "old").unwrap();
        let mut binary = Binary::new(identity(&exe));
        assert!(!binary.replaced(identity(&exe)));
        fs::remove_file(&exe).unwrap();
        assert!(!binary.changed(identity(&exe)) && !binary.replaced(identity(&exe)), "a binary mid-build is not started");
        fs::write(&exe, "").unwrap();
        assert!(!binary.replaced(identity(&exe)), "nor an empty one");
        fs::write(&exe, "the new one").unwrap();
        assert!(binary.changed(identity(&exe)), "the round under way ends");
        assert!(!binary.replaced(identity(&exe)), "changed, but not yet seen twice");
        assert!(binary.replaced(identity(&exe)));
        let run = include_str!("keeper.rs").split("for &index in &ran {").nth(1).unwrap().split("let routine =").next().unwrap();
        assert!(run.contains("binary.changed(identity(&exe))"), "a keeper with a round of 52 s ran its old code to the end of it after an update");
        let link = dir.join("current");
        let other = dir.join("other");
        fs::write(&other, "the new one").unwrap();
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        let mut linked = Binary::new(identity(&link));
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&other, &link).unwrap();
        assert!(!linked.replaced(identity(&link)) && linked.replaced(identity(&link)), "a link moved to another install counts too");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_status_names_the_pid_the_binary_and_each_routines_last_run() {
        let log = Path::new("/state/keeper.log");
        let me = Holder { pid: Some(4242), exe: Some("/home/u/.local/share/kebbie/current/target/release/kebbie".to_string()), started: Some(10_000), built: Some("7ac173b".to_string()) };
        let routines = [routine("messages", 3), routine("restart", 60), routine("updates", 600)];
        let tracks = [
            Track { last: Some(17_198), ..Track::default() },
            Track { last: Some(17_160), failures: 2, error: Some("herdr agent list failed".to_string()) },
            Track::default(),
        ];
        let status = status_json(&me, &routines, &tracks, &["billing: restarts when idle".to_string()], 17_160);
        assert_eq!(render_status(true, Some(&me), None, Some(&status), log, 17_200), [
            "keeper: running, pid 4242, up 2h",
            "binary: /home/u/.local/share/kebbie/current/target/release/kebbie (7ac173b)",
            "log: /state/keeper.log",
            "routines:",
            "  messages  every 3s   last 2s ago",
            "  restart   every 1m   last 40s ago, failed 2 times in a row: herdr agent list failed",
            "  updates   every 10m  not run yet",
        ].join("\n"));
        let other = Holder { pid: Some(7), ..me.clone() };
        assert!(render_status(true, Some(&other), None, Some(&status), log, 17_200).ends_with("routines: none has run yet"), "another keeper's leftovers are not this one's");
        assert_eq!(render_status(true, None, None, Some(&status), log, 17_200), "keeper: not running; kebbie keeper --start starts it, and so do herdr's startup and the board\nlog: /state/keeper.log");
        assert!(render_status(false, None, None, None, log, 0).starts_with(OFF));
        assert!(render_status(false, Some(&me), None, None, log, 17_200).contains("enabled = false: it stops at its next round"));
    }

    #[test]
    fn a_keeper_still_on_an_older_build_than_the_installed_one_is_named_though_its_path_is_the_link() {
        let dir = crate::sh::test_dir("keeper-built");
        let link = "/home/u/.local/share/kebbie/current/target/release/kebbie";
        let old = Holder { pid: Some(7), exe: Some(link.to_string()), started: Some(0), built: Some("7ac173b".to_string()) };
        let said = render_status(true, Some(&old), Some("da8e94e"), None, Path::new("/log"), 60);
        assert!(said.contains(&format!("binary: {link} (7ac173b)")) && said.contains("it still runs kebbie 7ac173b, not the installed da8e94e"), "{said}");
        assert!(!render_status(true, Some(&old), Some("7ac173b"), None, Path::new("/log"), 60).contains("still runs"));
        let silent = Holder { built: None, ..old };
        assert_eq!(silent.other_than(Some("da8e94e")), Some("da8e94e"), "a keeper from before keepers recorded their build is an old one");
        assert_eq!(silent.other_than(None), None, "an install that names no commit is compared with nothing");
        let held = acquire(&dir, Path::new(link), 1).unwrap().unwrap();
        assert_eq!(holder(&dir).unwrap().built, crate::update_check::own_commit(), "the lock says which build holds it");
        assert_eq!(stop_other(&dir, holder(&dir).unwrap().built.as_deref(), Duration::ZERO), Ok(()), "a keeper on the installed build is left alone");
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_update_waits_out_an_old_keeper_that_outlasted_the_first_stop() {
        let dir = crate::sh::test_dir("keeper-outlasts");
        let mut old = Command::new("sleep").arg("60").spawn().unwrap();
        let held = acquire(&dir, Path::new("/kebbie"), 1).unwrap().unwrap();
        fs::write(dir.join(LOCK), json!({ "pid": old.id(), "built": "7ac173b" }).to_string()).unwrap();
        let outlasts = std::thread::spawn(move || {
            let _ = old.wait();
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        assert_eq!(stop_other(&dir, Some("7ac173b"), Duration::ZERO), Ok(()));
        assert!(holder(&dir).is_some(), "the installed build's keeper runs on");
        let stopped = stop_other(&dir, Some("da8e94e"), Duration::from_secs(20));
        let gone = holder(&dir).is_none();
        outlasts.join().unwrap();
        assert_eq!((stopped, gone), (Ok(()), true));
        let after = &include_str!("keeper.rs")[include_str!("keeper.rs").find("pub fn start_after_update(").unwrap()..];
        let after = &after[..after.find("\n}\n").unwrap()];
        assert!(after.find("stop_other(dir").unwrap() < after.find("start_in(dir").unwrap(), "start_in leaves a running keeper alone, so an old one goes first");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_keeper_started_from_an_old_install_follows_the_current_link_and_leaves_that_install() {
        let root = crate::sh::test_dir("keeper-old-install");
        let binary = |id: &str| root.join("github-installations/kebbie-560bf17b269b").join(id).join("checkout/target/release/kebbie");
        for id in ["100-0", "200-0"] {
            fs::create_dir_all(binary(id).parent().unwrap()).unwrap();
            fs::write(binary(id), id).unwrap();
        }
        let link = root.join("current");
        std::os::unix::fs::symlink(root.join("github-installations/kebbie-560bf17b269b/200-0/checkout"), &link).unwrap();
        let installed = link.join("target/release/kebbie");
        let exe = |own: &Path| keeper_exe(own, || Ok(own.to_string_lossy().to_string()), || Ok(installed.to_string_lossy().to_string())).unwrap();
        assert_eq!(exe(&binary("100-0")), installed);
        let mut old = Binary::new(identity(&binary("100-0")));
        assert!(!old.replaced(identity(&installed)) && old.replaced(identity(&installed)), "it hands over to the installed kebbie at once");
        let mut current = Binary::new(identity(&binary("200-0")));
        assert!(!current.replaced(identity(&installed)) && !current.replaced(identity(&installed)), "the installed kebbie's keeper stays");
        let checkout = root.join("code/target/release/kebbie");
        fs::create_dir_all(checkout.parent().unwrap()).unwrap();
        fs::write(&checkout, "mine").unwrap();
        assert_eq!(exe(&checkout), checkout, "a checkout's keeper follows its own build");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_board_left_from_before_an_update_starts_the_installed_keeper_not_its_own_older_binary() {
        let home = crate::sh::test_dir("keeper-installed");
        let installed = home.join(".local/share/kebbie/current/target/release/kebbie");
        std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
        std::fs::write(&installed, "").unwrap();
        let old_board = || Ok("/plugins/kebbie/1877683-0/checkout/target/release/kebbie".to_string());
        assert_eq!(crate::peers::installed_command_in(&home, old_board), Ok(installed.to_string_lossy().to_string()), "the keeper ran kebbie 0.39.1 beside a 0.40.3 install");
        assert_eq!(crate::peers::installed_command_in(&home.join("nowhere"), old_board).as_deref(), Ok("/plugins/kebbie/1877683-0/checkout/target/release/kebbie"), "without an install the board starts its own binary");
        let ensure = &include_str!("keeper.rs")[include_str!("keeper.rs").find("pub fn ensure()").unwrap()..];
        assert!(ensure[..ensure.find("\n}\n").unwrap()].contains("crate::peers::installed_command()"), "the board starts the keeper from the installed kebbie");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_board_starts_a_keeper_only_when_it_is_on_and_none_runs_and_never_runs_the_routines_beside_it() {
        assert!(should_start(true, false));
        assert!(!should_start(true, true), "one keeper is enough");
        assert!(!should_start(false, false), "with the keeper off the board runs the routines itself");
        for enabled in [true, false] {
            let board_runs = owner(enabled) == Owner::Board;
            let keeper_runs = owner(enabled) == Owner::Keeper;
            assert!(board_runs != keeper_runs, "exactly one of them runs the routines, enabled = {enabled}");
        }
        assert_eq!(owner(false), Owner::Board);
    }

    #[test]
    fn the_board_shows_the_stale_sessions_only_a_running_keeper_saw() {
        let dir = crate::sh::test_dir("keeper-stale");
        let me = Holder { pid: Some(std::process::id()), exe: None, started: None, built: None };
        fs::write(dir.join(STATUS), status_json(&me, &[], &[], &["api: restarts when idle".to_string()], 500).to_string()).unwrap();
        assert_eq!(stale_in(&dir), (0, Vec::new()), "no keeper holds the lock");
        let held = acquire(&dir, Path::new("/kebbie"), 1).unwrap().unwrap();
        assert_eq!(stale_in(&dir), (500, vec!["api: restarts when idle".to_string()]), "with the round's time, so a board can tell a reading from before an update");
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn build_turns_go_out_on_a_thread_of_their_own_so_a_slow_round_never_makes_the_keeper_look_gone() {
        assert!(!routines_for(true).iter().any(|routine| routine.name == "builds"), "a round of the routines took 290 s under load, and a guard that finds the keeper quiet 60 s builds without waiting");
        let run = include_str!("keeper.rs").split("pub fn run() -> Result<String> {").nth(1).unwrap().split("let routines = routines();").next().unwrap();
        assert!(run.contains("spawn_builds(&dir);"));
        let (waited, mut said) = (std::cell::Cell::new(0), Vec::new());
        let mut results = vec![Ok(vec!["builds: told a@app".to_string()]), Err("locked".to_string()), Err("locked".to_string()), Ok(Vec::new())].into_iter();
        builds_loop(|| results.next().unwrap(), || waited.get() == 4, |seconds| { assert_eq!(seconds, crate::builds::EVERY); waited.set(waited.get() + 1) }, |line| said.push(line.to_string()));
        assert_eq!(said, ["builds: told a@app", "builds: locked", "builds: ok again"], "an error is logged once, and its end once");
    }

    #[test]
    fn stopping_without_a_keeper_says_so_and_off_starts_nothing() {
        let dir = crate::sh::test_dir("keeper-off");
        assert_eq!(stop_in(&dir, Duration::from_millis(10)).unwrap(), "keeper: not running");
        assert_eq!(start_in(&dir, Path::new("/no/such/kebbie"), false).unwrap(), OFF);
        assert!(!dir.join(LOG).exists(), "nothing was spawned");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn log_lines_carry_a_utc_time() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00Z");
        assert_eq!(stamp(1_792_497_785), "2026-10-20 12:03:05Z");
        assert_eq!(span(59), "59s");
        assert_eq!(span(3 * 3600 + 120), "3h 2m");
        assert_eq!(span(2 * 86_400 + 3600), "2d 1h");
    }
}

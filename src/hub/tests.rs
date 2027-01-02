use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use kebbie_hub::{Config, Gated, Hub, Plans, Refusal, serve};
use kebbie_hub_fakes::browser::Browser;
use kebbie_hub_protocol::{Board, Id, Kind};

use super::board::tests::asking;
use super::board::build;
use super::identity;
use super::relay::{self, HEARTBEAT};
use crate::report_wire::fake::FakeIssues;
use crate::status::tests::task;

pub(crate) const WAIT: Duration = Duration::from_secs(15);

pub(crate) struct TestHub {
    pub(crate) url: String,
    pub(crate) hub: Arc<Hub>,
    pub(crate) runtime: tokio::runtime::Runtime,
}

impl TestHub {
    fn start() -> TestHub {
        TestHub::start_with(|_| {})
    }

    pub(crate) fn start_with(configure: impl FnOnce(&mut Config)) -> TestHub {
        TestHub::start_gated(configure, None)
    }

    fn start_gated(configure: impl FnOnce(&mut Config), gate: Option<Box<dyn Plans>>) -> TestHub {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let mut config = Config::new(crate::sh::test_dir("hub-data"));
        configure(&mut config);
        let hub = Hub::open_with(config, gate).unwrap();
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        runtime.spawn(serve(listener, Arc::clone(&hub), std::future::pending()));
        TestHub { url, hub, runtime }
    }

    fn joined(&self, name: &str) -> PathBuf {
        let state = crate::sh::test_dir(&format!("hub-{name}"));
        super::join(&state, &self.url, &self.hub.mint_join_code().unwrap(), name, crate::messages::now()).unwrap();
        state
    }

    fn boards(&self, browser: &mut Browser) -> Vec<(u64, Board)> {
        self.runtime.block_on(browser.boards()).unwrap().into_iter().filter_map(|entry| Some((entry.rev?, entry.board.ok()?))).collect()
    }
}

fn now() -> u64 {
    crate::messages::now()
}

fn board_of(items: &[crate::status::Item]) -> Board {
    build(items, &[], Vec::new(), None, &super::board::Seen::default())
}

#[test]
fn a_machine_joins_and_keeps_its_keys_to_itself() {
    let hub = TestHub::start();
    let state = hub.joined("mac");
    let joined = identity::load(&state).unwrap().unwrap();
    assert_eq!((joined.url.as_str(), joined.name.as_str()), (hub.url.as_str(), "mac"));
    assert!(joined.token().starts_with("khm_"));
    let shown = super::status_text(&state, Some("mac"), now()).unwrap();
    assert!(shown.contains(&hub.url) && shown.contains("mac") && shown.contains("account:  none, so no browser can read this machine's board") && shown.contains("kebbie hub leave, then kebbie hub connect"), "{shown}");
    let (signing, encryption) = joined.secret().to_bytes();
    let file = std::fs::read_to_string(state.join("hub/identity.json")).unwrap();
    for secret in [joined.token().to_string(), format!("{:?}", kebbie_hub_api::Bytes32(signing)), format!("{:?}", kebbie_hub_api::Bytes32(encryption))] {
        assert!(file.contains(&secret), "the file keeps the secret it guards");
        assert!(!shown.contains(&secret), "status never prints a secret");
    }
    let again = super::join(&state, &hub.url, &hub.hub.mint_join_code().unwrap(), "mac", now()).err().unwrap();
    assert!(again.contains("kebbie hub leave first"), "{again}");
    let used = super::join(&crate::sh::test_dir("hub-used"), &hub.url, "AAAA-AAAA", "mac", now()).err().unwrap();
    assert!(used.contains("refused that join code"), "{used}");
}

#[test]
fn plain_http_is_for_a_hub_on_this_machine_only() {
    assert_eq!(super::hub_url("https://hub.example.com/").unwrap(), "https://hub.example.com");
    assert!(super::hub_url("http://127.0.0.1:8470").is_ok() && super::hub_url("http://localhost:8470").is_ok());
    assert!(super::hub_url("http://hub.example.com").unwrap_err().contains("takes https"));
    assert!(super::hub_url("hub.example.com").unwrap_err().contains("not a hub address"));
}

#[test]
fn a_machine_connected_from_the_link_pins_the_account_and_seals_its_board_to_it() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let pinned = identity::load(&state).unwrap().unwrap();
    let key = browser.account_key().unwrap().clone();
    let account = pinned.account.as_ref().expect("the machine pinned the account the browser handed over");
    assert_eq!((&account.key, account.fingerprints), (&key, key.fingerprints()));
    let shown = super::status_text(&state, Some("mac"), now()).unwrap();
    let (signing, encryption) = account.prints();
    assert!(shown.contains(&format!("account:  {} · signing key {signing} · encryption key {encryption}", key.account)), "{shown}");
    assert!(shown.contains("\ncommands: answer, push, prompt, idea, start, edit, review, lead, mcp (hub.commands = [\"answer\", \"push\", \"prompt\", \"idea\", \"start\", \"edit\", \"review\", \"lead\", \"mcp\"])\n"), "the default policy shows under the account: {shown}");

    let mut working = task(Some("working"), Some("working"), 1);
    working.name = "search".to_string();
    let first = board_of(&[asking("refunds", "shop"), working.clone()]);
    let at = now();
    let one = relay::relay(&state, &first, at).unwrap().unwrap();
    let read = hub.runtime.block_on(browser.boards()).unwrap();
    assert_eq!(read.len(), 1);
    let opened = read[0].board.as_ref().unwrap();
    assert_eq!((read[0].rev, &opened.items), (Some(one), &first.items), "the browser opens exactly the board the machine sealed, with the account's key");
    assert_eq!(opened.items[0].question.as_ref().unwrap().text, "Keep the old endpoint for a release?");
    let sealed = relay::seal_board(&identity::load(&state).unwrap().unwrap(), &first, one + 1, at).unwrap();
    assert_eq!(sealed.keys.keys().cloned().collect::<std::collections::BTreeSet<_>>(), [pinned.machine.clone(), key.account.clone()].into(), "sealed to the machine and the account only");

    assert_eq!(relay::relay(&state, &first, at + 1).unwrap(), None, "an unchanged board is not posted again");
    working.git.as_mut().unwrap().ahead = 2;
    let second = board_of(&[asking("refunds", "shop"), working]);
    let two = relay::relay(&state, &second, at + 2).unwrap().unwrap();
    assert!(two > one);
    let (rev, opened) = &hub.boards(&mut browser)[0];
    assert_eq!((*rev, opened.items[1].git.as_ref().unwrap().ahead), (two, 2));

    std::fs::remove_file(state.join("hub/relay.json")).unwrap();
    let three = relay::relay(&state, &second, at + 3).unwrap().unwrap();
    assert!(three > two, "a lost relay.json never rolls the revision back: {three} after {two}");
    assert_eq!(hub.boards(&mut browser)[0].0, three);
}

#[test]
fn an_unchanged_board_is_posted_again_well_within_the_day_a_board_lives() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let board = board_of(&[asking("refunds", "shop")]);
    let at = now();
    let identity = identity::load(&state).unwrap().unwrap();
    let sealed = relay::seal_board(&identity, &board, 1, at).unwrap();
    assert!(sealed.header.exp - sealed.header.at <= Kind::Board.max_ttl(), "the hub refuses a board meant to live longer than a day");
    assert!(HEARTBEAT * 60 <= Kind::Board.max_ttl(), "a sleeping-but-alive machine reposts many times within a board's day");
    let one = relay::relay(&state, &board, at).unwrap().unwrap();
    assert_eq!(relay::relay(&state, &board, at + HEARTBEAT - 1).unwrap(), None);
    let two = relay::relay(&state, &board, at + HEARTBEAT).unwrap().expect("the heartbeat posts the same board so the web app sees the machine awake");
    assert!(two > one);
    assert_eq!(hub.boards(&mut browser)[0].0, two);
}

#[test]
fn a_hub_that_names_no_board_shape_gets_a_board_its_app_reads_and_status_says_what_it_left_out() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let board = super::shape::tests::to_check();
    assert_eq!(board.items[0].group, kebbie_hub_protocol::Group::ToCheck);
    let at = now();
    let mut identity = identity::load(&state).unwrap().unwrap();
    identity.url = answering("200 OK", r#"{"signup":"invite","plans":false,"needs_setup":false}"#).0;
    identity::save(&state, &identity).unwrap();
    let _ = relay::relay(&state, &board, at);
    identity.url = hub.url.clone();
    identity::save(&state, &identity).unwrap();
    relay::relay(&state, &board, at).unwrap().unwrap();
    let (_, opened) = &hub.boards(&mut browser)[0];
    assert_eq!(opened.items[0].group, kebbie_hub_protocol::Group::NeedsYou, "the hub's app reads no To check, so the check goes out as Needs you");
    assert!(opened.items[0].kebbie_questions.as_ref().unwrap().iter().all(|question| question.check.is_none()));
    let posted = relay::load(&state);
    assert_eq!((posted.reads, posted.reads_at.is_some(), posted.error), (0, true, None));
    let shown = super::status_text(&state, Some("mac"), now()).unwrap();
    assert!(shown.contains("shape:    The hub's app reads an older board"), "{shown}");
}

#[test]
fn kebbie_sends_silent_retractions_only_to_a_hub_that_says_it_takes_them() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let dir = identity::dir(&state);
    let board = board_of(&[asking("refunds", "shop")]);
    let at = now();
    relay::relay(&state, &board, at).unwrap();
    assert!(relay::retracts_at(&dir), "this hub's /v1/hub says it retracts");
    let mut identity = identity::load(&state).unwrap().unwrap();
    identity.url = answering("200 OK", r#"{"signup":"invite","plans":false,"needs_setup":false,"board":1}"#).0;
    identity::save(&state, &identity).unwrap();
    let _ = relay::relay(&state, &board, at + relay::READS_EVERY);
    assert!(!relay::retracts_at(&dir), "a hub built before the flag says nothing, and gets none");
    identity.url = hub.url.clone();
    identity::save(&state, &identity).unwrap();
    let _ = relay::relay(&state, &board, at + 2 * relay::READS_EVERY);
    assert!(relay::retracts_at(&dir));
    identity.url = answering("503 Service Unavailable", "{}").0;
    identity::save(&state, &identity).unwrap();
    let _ = relay::relay(&state, &board, at + 3 * relay::READS_EVERY);
    assert!(!relay::retracts_at(&dir), "a hub that does not answer gets no retraction until it says so again");
}

#[test]
fn a_machine_connected_by_a_typed_code_posts_no_board_and_says_to_reconnect_from_the_link() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected(&hub, &mut browser);
    assert!(identity::load(&state).unwrap().unwrap().account.is_none());
    assert_eq!(relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap(), None, "no board nobody can read");
    let read = hub.runtime.block_on(browser.boards()).unwrap();
    assert!(read.len() == 1 && read[0].rev.is_none(), "the hub holds no board of it: {read:?}");
    let shown = super::status_text(&state, Some("mac"), now()).unwrap();
    assert!(shown.contains("account:  none, so no browser can read this machine's board") && shown.contains("connect it from the link: kebbie hub leave, then kebbie hub connect"), "{shown}");
    let (sent, said) = super::board_line(&relay::load(&state), false, now());
    assert!(sent == super::Sent::Failed && said.contains("kebbie hub leave, then kebbie hub connect"), "{said}");
    let check = super::doctor(&state, Some("mac"), now(), |_| Ok(()));
    assert!(check.level == crate::doctor::Level::Warn && check.fact.contains("no account key") && check.fix == ["kebbie hub leave, then kebbie hub connect, and open the link it shows"], "{} {:?}", check.fact, check.fix);
}

#[test]
fn an_account_key_the_browser_did_not_commit_to_with_the_machines_secret_is_refused_and_nothing_is_pinned() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = crate::sh::test_dir("hub-mismatch");
    let mut pending = super::connect::start(&hub.url, "mac").unwrap();
    let link = pending.link();
    let (before, secret) = link.split_once("#k=").unwrap();
    let swapped = if secret.starts_with('A') { "B" } else { "A" };
    let approval = hub.runtime.block_on(browser.approve_connect(&format!("{before}#k={swapped}{}", &secret[1..]), true)).unwrap();
    let answer = pending.wait(&mut |_| true).unwrap();
    let machine = std::thread::spawn(move || super::connect::finish(&state, &pending, &answer, None, || Ok(()), now()).map(|finished| (finished, state)));
    assert!(hub.runtime.block_on(browser.hand_off(approval, WAIT)).is_err(), "the browser sees the machine refuse");
    let (finished, state) = machine.join().unwrap().unwrap();
    let remark = finished.remark.unwrap();
    assert!(remark.starts_with("No board goes out: the hub handed over an account key the browser did not commit to; nothing was pinned; start again with kebbie hub leave, then kebbie hub connect"), "{remark}");
    assert!(identity::load(&state).unwrap().unwrap().account.is_none());
}

#[test]
fn leaving_removes_the_machine_from_the_hub_and_forgets_the_keys() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let token = identity::load(&state).unwrap().unwrap().token().to_string();
    relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap();
    assert_eq!(hub.boards(&mut browser).len(), 1);
    let left = super::leave(&state).unwrap();
    assert!(left.contains("This machine left") && left.contains("The hub removed the machine") && !left.contains("remove-machine"), "{left}");
    assert!(identity::load(&state).unwrap().is_none() && !state.join("hub").exists());
    assert!(hub.boards(&mut browser).is_empty(), "the hub dropped the machine's board");
    let refused = super::http::Client::new(&hub.url, Some(&token), super::http::CALL).post::<_, ()>("/v1/m/leave", &serde_json::json!({})).unwrap_err();
    assert_eq!(refused.status(), Some(401), "the token is gone from the hub");
}

#[test]
fn leaving_a_hub_that_knows_the_token_no_more_says_the_machine_is_gone() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let (url, calls) = answering("401 Unauthorized", r#"{"error":"unauthorized"}"#);
    pointed_at(&state, &url);
    let left = super::leave(&state).unwrap();
    assert!(left.contains("The hub removed the machine") && !left.contains("remove-machine"), "{left}");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(identity::load(&state).unwrap().is_none());
}

#[test]
fn leaving_an_older_hub_or_one_that_cannot_be_reached_says_how_its_admin_removes_the_machine() {
    let hub = open_hub(|_| {});
    for (status, said) in [("404 Not Found", "This hub cannot remove a machine that leaves"), ("503 Service Unavailable", "The hub could not be told (the hub answered 503")] {
        let mut browser = member(&hub);
        let state = connected_state(&hub, &mut browser);
        let machine = identity::load(&state).unwrap().unwrap().machine;
        let (url, _) = answering(status, r#"{"error":"nope"}"#);
        pointed_at(&state, &url);
        let left = super::leave(&state).unwrap();
        assert!(left.contains("This machine left") && left.contains(said) && left.contains(&format!("kebbie-hub admin remove-machine {machine}")), "{left}");
        assert!(identity::load(&state).unwrap().is_none(), "leaving forgets the keys whatever the hub answered");
    }
}

fn serving(respond: impl Fn(&str) -> String + Send + 'static) -> String {
    serving_requests(move |_, path, _| respond(path))
}

pub(crate) fn serving_requests(respond: impl Fn(&str, &str, &str) -> String + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let mut words = first.split_whitespace();
            let (method, path) = (words.next().unwrap_or("GET").to_string(), words.next().unwrap_or("/").to_string());
            let mut stream = reader.into_inner();
            let _ = write!(stream, "{}", respond(&method, &path, &String::from_utf8_lossy(&body)));
        }
    });
    url
}

#[test]
fn a_hub_that_refuses_a_second_machine_for_want_of_pro_says_so_with_its_billing_page() {
    const BILLING: &str = "https://kebbie.dev/billing";
    let reply = |status: &str, body: String| format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let refused = || serde_json::json!({ "error": "pro-required", "url": BILLING }).to_string();
    let url = serving(move |path| match path {
        "/v1/m/connect" => reply("200 OK", serde_json::json!({ "device_code": "d", "user_code": "ABCD-EFGH", "verification_uri": "https://hub/connect", "verification_uri_complete": "https://hub/connect?code=ABCD-EFGH", "interval": 1, "expires_in": 60 }).to_string()),
        _ => reply("402 Payment Required", refused()),
    });
    let said = format!("A second machine is part of Hub Pro: {BILLING}");
    let mut pending = super::connect::start(&url, "devbox").unwrap();
    assert_eq!(pending.wait(&mut |_| true).err(), Some(said.clone()), "never the hub answered 402 pro-required");
    let state = crate::sh::test_dir("hub-join-pro");
    assert_eq!(super::join(&state, &url, "code", "devbox", now()).err(), Some(said.clone()));
    let at_start = serving(move |_| reply("402 Payment Required", refused()));
    assert_eq!(super::connect::start(&at_start, "devbox").err(), Some(said));
}

fn moved_to(target: &str) -> String {
    let target = target.to_string();
    serving(move |path| format!("HTTP/1.1 308 Permanent Redirect\r\nLocation: {target}{path}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"))
}

fn answering(status: &'static str, body: &'static str) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let url = serving(move |_| {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    });
    (url, calls)
}

fn pointed_at(state: &Path, url: &str) {
    let mut identity = identity::load(state).unwrap().unwrap();
    identity.url = url.to_string();
    identity::save(state, &identity).unwrap();
}

#[test]
fn a_hub_that_moved_port_is_followed_with_the_same_method_and_body_and_kept() {
    let hub = open_hub(|_| {});
    let old = moved_to(&hub.url);
    let state = crate::sh::test_dir("hub-moved");
    let joined = super::join(&state, &old, &hub.hub.mint_join_code().unwrap(), "mac", now()).unwrap();
    assert_eq!(joined.url, hub.url, "a join posted through a 308 reached the hub with its body, and the new address is kept");

    let mut browser = member(&hub);
    let state = connected_at(&hub, &old, &mut browser);
    assert_eq!(identity::load(&state).unwrap().unwrap().url, hub.url, "connecting and pinning through the old port moves it");

    pointed_at(&state, &old);
    let rev = relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap().expect("a board PUT through a 308 is stored");
    assert_eq!(hub.boards(&mut browser)[0].0, rev);
    assert_eq!(identity::load(&state).unwrap().unwrap().url, hub.url);
}

#[test]
fn doctor_fails_naming_the_file_when_the_hub_identity_cannot_be_read() {
    let state = crate::sh::test_dir("hub-doctor-unreadable");
    let file = identity::dir(&state).join("identity.json");
    crate::state::write(&file, "{ not json").unwrap();
    let check = super::doctor(&state, Some("mac"), now(), |_| Ok(()));
    assert_eq!(check.level, crate::doctor::Level::Fail, "{}", check.fact);
    assert!(check.fact.contains("unreadable") && check.fact.contains(&file.display().to_string()) && !check.fact.contains("not connected"), "{}", check.fact);
    assert!(check.fix.iter().any(|fix| fix.contains("kebbie hub connect")), "{:?}", check.fix);
    assert!(super::config_line(Some(&state)).starts_with("hub.connected = unreadable ("), "{}", super::config_line(Some(&state)));
}

#[test]
fn doctor_says_whether_the_hub_is_joined_reachable_and_posting() {
    let hub = open_hub(|_| {});
    let alone = crate::sh::test_dir("hub-doctor-none");
    let check = super::doctor(&alone, Some("mac"), now(), |_| Ok(()));
    assert_eq!(check.level, crate::doctor::Level::Ok);
    assert!(check.fact.contains("not connected") && check.fact.contains("kebbie hub connect"), "{}", check.fact);
    let lonely = super::doctor(&hub.joined("mac"), Some("mac"), now(), super::reach);
    assert_eq!(lonely.level, crate::doctor::Level::Warn);
    assert!(lonely.fact.contains("no account key") && lonely.fact.contains("no browser can read this machine's board"), "{}", lonely.fact);
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap();
    let posting = super::doctor(&state, Some("mac"), now(), super::reach);
    assert_eq!(posting.level, crate::doctor::Level::Ok, "{}", posting.fact);
    assert!(posting.fact.contains(&hub.url) && posting.fact.contains("account key pinned") && posting.fact.contains("board rev ") && posting.fact.contains(" posted "), "{}", posting.fact);
    let down = super::doctor(&state, Some("mac"), now(), |_| Err("connection refused".to_string()));
    assert!(down.level == crate::doctor::Level::Warn && down.fact.contains("not reachable: connection refused"), "{}", down.fact);
    assert!(super::config_line(Some(&state)).starts_with(&format!("hub.connected = {:?}  (kebbie hub connect)", hub.url)));
    assert!(super::config_line(Some(&alone)).starts_with("hub.connected = none"));
}

#[test]
fn hub_url_in_config_toml_names_the_hub_to_connect_to_and_defaults_to_the_kebbie_hub() {
    let set = crate::config::parse_machine("[hub]\nurl = \"https://hub.example.com/\"\n", "config.toml").unwrap();
    assert_eq!(set.hub_url.as_deref(), Some("https://hub.example.com"));
    let unset = crate::config::settings(&crate::config::Worktree::default(), &crate::config::Machine::default()).hub_url;
    assert_eq!((unset.value.as_str(), unset.layer), (crate::config::DEFAULT_HUB_URL, crate::config::Layer::Default));
    assert!(crate::config::parse_machine("[hub]\nurl = \"http://hub.example.com\"\n", "config.toml").unwrap_err().contains("hub.url"));
    assert!(crate::config::parse_repo("[hub]\nurl = \"https://hub.example.com\"\n", "app.toml").unwrap_err().contains("set [hub] url in"));
    let (_, unknown) = crate::config::check_machine(&{ let file = crate::sh::test_dir("hub-url-keys").join("config.toml"); std::fs::write(&file, "[hub]\nurl = \"https://hub.example.com\"\nadress = \"x\"\n").unwrap(); file }).unwrap();
    assert!(unknown.len() == 1 && unknown[0].contains("hub.adress: unknown key; known keys here: url"), "{unknown:?}");
}

#[test]
fn the_keeper_posts_the_board_and_an_open_board_does_when_it_is_off() {
    assert!(crate::keeper::routines().iter().any(|routine| routine.name == "hub" && routine.every == super::EVERY));
    let threads = include_str!("../board/threads.rs");
    let runner = &threads[threads.find("pub(super) fn spawn_routine_runner(").unwrap()..];
    let runner = &runner[..runner.find("\n}\n").unwrap()];
    assert!(runner.contains("crate::keeper::Owner::Board") && runner.contains("crate::hub::tick()"), "with the keeper off the board posts it");
}

#[test]
fn a_redirect_to_another_host_is_refused_until_the_user_moves_the_hub() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let port = hub.url.rsplit(':').next().unwrap();
    let elsewhere = moved_to(&format!("http://localhost:{port}"));
    let mut kept = identity::load(&state).unwrap().unwrap();
    kept.url = elsewhere.clone();
    identity::save(&state, &kept).unwrap();
    let refused = relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap_err();
    assert!(refused.contains(&format!("the hub points to http://localhost:{port}")) && refused.contains("kebbie hub move"), "{refused}");
    assert_eq!(identity::load(&state).unwrap().unwrap().url, elsewhere, "the stored address stays");
    assert!(hub.boards(&mut browser).is_empty(), "nothing reached the hub");
    let fresh = crate::sh::test_dir("hub-elsewhere");
    let join = super::join(&fresh, &elsewhere, &hub.hub.mint_join_code().unwrap(), "mac", now()).err().unwrap();
    assert!(join.contains("the hub points to"), "the join code never follows to another host: {join}");

    assert!(super::move_to(&state, "http://127.0.0.1:9").unwrap_err().contains("does not answer as a kebbie hub"));
    assert!(super::move_to(&state, "http://hub.example.com").unwrap_err().contains("takes https"));
    assert_eq!(identity::load(&state).unwrap().unwrap().url, elsewhere);
    let moved = super::move_to(&state, &hub.url).unwrap();
    assert!(moved.contains(&format!("to {}", hub.url)), "{moved}");
    assert_eq!(identity::load(&state).unwrap().unwrap().url, hub.url);
    let rev = relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap().unwrap();
    assert_eq!(hub.boards(&mut browser)[0].0, rev);
}

fn reported_bug(state: &Path) -> String {
    let issue = crate::issues::Issue {
        id: "a1b2c3".to_string(), title: "push in shop hid git's error".to_string(), kind: "bug".to_string(), status: "open".to_string(),
        version: "0.26.0".to_string(), commit: "e58e84a".to_string(), filed: "2026-10-23".to_string(), by: "lead".to_string(),
        body: "Ran kebbie push in /Users/ada/work/shop; origin git@github.com:acme/shop.git refused and kebbie said nothing.".to_string(),
        ..Default::default()
    };
    crate::issues::save(&crate::issues::dir(state), &issue).unwrap();
    issue.id
}

#[test]
fn a_bug_the_user_sends_reaches_the_maintainers_kebbie_as_one_issue_once_its_key_is_allowed() {
    use crate::hub::{inbox, report};
    use crate::permit::Caller;
    let hub = FakeIssues::start(8);
    let user = crate::sh::test_dir("report-user");
    let id = reported_bug(&user);
    let scrub = report::Scrub::new(Some("/Users/ada".to_string()), vec!["shop".to_string()]);
    let read = report::payload(&crate::issues::find(&crate::issues::dir(&user), &id).unwrap(), &scrub).digest();
    assert!(report::send_in(&user, &Caller::Lead, &id, &hub.url, &scrub, &read, now()).unwrap_err().contains("the user's call"));
    let sent = report::send_in(&user, &Caller::User, &id, &hub.url, &scrub, &read, now()).unwrap();
    let filed = crate::issues::find(&crate::issues::dir(&user), &id).unwrap();
    let number = filed.report.clone().expect("the issue keeps the report's id");
    assert!(sent.contains(&format!("as report {number}")), "{sent}");
    assert!(report::offers(&user, true).is_empty(), "a sent report is offered no more");
    let again = report::send_in(&user, &Caller::User, &id, &hub.url, &scrub, &read, now()).unwrap_err();
    assert!(again.contains(&format!("already, as report {number}")), "{again}");

    let maintainer = crate::sh::test_dir("report-maintainer");
    let token = crate::report_wire::fake::TOKEN.to_string();
    let settings = crate::config::Report { inbox_token: Some(token.clone()), ..Default::default() };
    assert!(inbox::pull(&maintainer, &hub.url, &token, false, now()).unwrap().is_empty(), "an unknown install's report waits in quarantine");
    let check = inbox::doctor(&maintainer, &settings, now()).unwrap();
    assert!(check.level == crate::doctor::Level::Warn && check.fact.contains("1 reports wait in quarantine"), "{}", check.fact);

    let key = report::install_key(&user).unwrap().public();
    hub.allow(&key);
    let notes = inbox::pull(&maintainer, &hub.url, &token, false, now()).unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(crate::messages::load_in(&maintainer).iter().map(|line| (line.kind.as_deref(), line.text.as_str())).collect::<Vec<_>>(), [(Some(inbox::FILED_KIND), "New bug report: push in <repo> hid git's error")]);
    let arrived = crate::issues::load(&crate::issues::dir(&maintainer));
    assert_eq!(arrived.len(), 1);
    let issue = &arrived[0];
    assert_eq!((issue.title.as_str(), issue.kind.as_str(), issue.source.as_deref(), issue.version.as_str()), ("push in <repo> hid git's error", "bug", Some(format!("report {number}").as_str()), "0.26.0 (e58e84a)"));
    assert!(issue.body.starts_with("Ran kebbie push in ~/work/<repo>; origin <remote> refused") && issue.body.ends_with(&format!("OS: {}", crate::issues::os())), "{}", issue.body);
    for private in ["/Users/ada", "shop", "acme"] {
        assert!(!issue.body.contains(private) && !issue.title.contains(private), "{private} reached the maintainer: {issue:?}");
    }
    assert!(report::offers(&maintainer, true).is_empty(), "a report from elsewhere is never offered back");
    assert!(hub.unacked_allowed().is_empty(), "the routine acked it");
    assert_eq!(inbox::doctor(&maintainer, &settings, now()).unwrap().level, crate::doctor::Level::Ok);

    hub.lose_acks();
    assert!(inbox::pull(&maintainer, &hub.url, &token, false, now()).unwrap().is_empty(), "a report whose ack was lost is acked again, not filed again");
    assert_eq!(crate::issues::load(&crate::issues::dir(&maintainer)).len(), 1);
    assert!(hub.unacked_allowed().is_empty());

    hub.lose_acks();
    std::fs::remove_file(maintainer.join("report/inbox.json")).unwrap();
    inbox::pull(&maintainer, &hub.url, &token, false, now()).unwrap();
    assert_eq!(crate::issues::load(&crate::issues::dir(&maintainer)).len(), 1, "a crash before the ledger was written files the report no second time");

    hub.lose_acks();
    let own = inbox::pull(&user, &hub.url, &token, true, now()).unwrap();
    assert_eq!(own, [format!("reports: report {number} is this install's own kebbie issue {id}, so it is not filed again")]);
    assert_eq!(crate::issues::load(&crate::issues::dir(&user)).iter().map(|issue| issue.id.as_str()).collect::<Vec<_>>(), [id.as_str()], "no r-issue echoes the one this install sent");
    assert!(crate::faults::pending(&user).is_empty(), "nor does it reach the fault watcher");
    assert!(hub.unacked_allowed().is_empty(), "it is acked all the same");
    assert!(inbox::pull(&user, &hub.url, &token, true, now()).unwrap().is_empty(), "and settled once");
}

fn json_answer(status: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

#[test]
fn signals_three_installs_share_become_one_issue_that_later_days_update() {
    use crate::hub::inbox;
    let signals = Arc::new(std::sync::Mutex::new(String::new()));
    let acks = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (served, acked) = (Arc::clone(&signals), Arc::clone(&acks));
    let url = serving_requests(move |method, path, body| match (method, path) {
        ("GET", path) if path.starts_with("/v1/admin/reports?") => json_answer("200 OK", r#"{"reports":[],"quarantined":0}"#),
        ("GET", "/v1/admin/signals?after=0") => json_answer("200 OK", &served.lock().unwrap()),
        ("POST", path) if path.starts_with("/v1/admin/signals/") => {
            acked.lock().unwrap().push(format!("{path} {body}"));
            "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
        }
        _ => json_answer("404 Not Found", r#"{"error":"not-found"}"#),
    });
    let maintainer = crate::sh::test_dir("signal-maintainer");
    *signals.lock().unwrap() = r#"{"signals":[{"id":7,"version":"0.28.0","component":"board.render","kind":"panic","day":"2026-10-27","installs":3,"days":[{"day":"2026-10-27","installs":3}]}]}"#.to_string();

    let notes = inbox::pull(&maintainer, &url, "kha_token", false, now()).unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let filed = crate::issues::load(&crate::issues::dir(&maintainer));
    assert_eq!(filed.iter().map(|issue| (issue.title.as_str(), issue.kind.as_str(), issue.by.as_str())).collect::<Vec<_>>(), [("board.render: panic in 0.28.0 (3 installs on 2026-10-27)", "bug", "signals")]);
    assert_eq!(acks.lock().unwrap().as_slice(), [r#"/v1/admin/signals/7/ack {"installs":3}"#]);
    let shown = crate::messages::load_in(&maintainer);
    assert_eq!(shown.iter().map(|line| (line.to.as_str(), line.kind.as_deref(), line.text.as_str())).collect::<Vec<_>>(),
        [(crate::messages::USER_LABEL, Some(inbox::FILED_KIND), "New bug report: board.render: panic in 0.28.0 (3 installs on 2026-10-27)")], "one line on the board, for the user and not the lead");

    *signals.lock().unwrap() = r#"{"signals":[{"id":8,"version":"0.28.0","component":"board.render","kind":"panic","day":"2026-10-28","installs":4,"days":[{"day":"2026-10-27","installs":3},{"day":"2026-10-28","installs":4}]}]}"#.to_string();
    let notes = inbox::pull(&maintainer, &url, "kha_token", false, now()).unwrap();
    assert!(notes.len() == 1 && notes[0].contains("updated"), "{notes:?}");
    let filed = crate::issues::load(&crate::issues::dir(&maintainer));
    assert_eq!(filed.len(), 1, "a later day adds to the issue its first day opened");
    assert_eq!(filed[0].title, "board.render: panic in 0.28.0 (4 installs on 2026-10-28)");
    assert!(filed[0].body.ends_with("- 2026-10-27: 3 installs\n- 2026-10-28: 4 installs"), "{}", filed[0].body);
    assert_eq!(crate::messages::load_in(&maintainer).len(), 1, "an update adds no line to the board");
    assert_eq!(acks.lock().unwrap().last().unwrap(), r#"/v1/admin/signals/8/ack {"installs":4}"#);

    std::fs::remove_file(maintainer.join("report/inbox.json")).unwrap();
    assert!(inbox::pull(&maintainer, &url, "kha_token", false, now()).unwrap().is_empty(), "the same counts again, after a lost ledger, are acked and file nothing");
    assert_eq!(acks.lock().unwrap().len(), 3);
}

#[test]
fn the_reports_routine_runs_every_ten_minutes_and_doctor_says_nothing_without_a_token() {
    assert!(crate::keeper::routines().iter().any(|routine| routine.name == "reports" && routine.every == 600));
    let state = crate::sh::test_dir("report-no-token");
    assert!(crate::hub::inbox::doctor(&state, &crate::config::Report::default(), now()).is_none());
}

#[test]
fn an_endpoint_that_asks_for_more_work_than_kebbie_does_gets_nothing() {
    let hub = FakeIssues::start(crate::hub::report::MAX_WORK + 1);
    let user = crate::sh::test_dir("report-greedy");
    let id = reported_bug(&user);
    let scrub = crate::hub::report::Scrub::default();
    let read = crate::hub::report::payload(&crate::issues::find(&crate::issues::dir(&user), &id).unwrap(), &scrub).digest();
    let refused = crate::hub::report::send_in(&user, &crate::permit::Caller::User, &id, &hub.url, &scrub, &read, now()).unwrap_err();
    assert!(refused.contains("more than kebbie does") && refused.contains("nothing was sent"), "{refused}");
    assert!(crate::issues::find(&crate::issues::dir(&user), &id).unwrap().report.is_none());
}

fn join_with(hub: &TestHub, config: &Path, given: Option<&str>, ask: Option<&super::AskName>) -> (PathBuf, crate::sh::Result<String>) {
    let state = crate::sh::test_dir("hub-named");
    let shown = super::join_named(&state, config, &hub.url, &hub.hub.mint_join_code().unwrap(), given, ask, now());
    (state, shown)
}

#[test]
fn a_join_goes_by_the_configured_machine_name() {
    let hub = TestHub::start();
    let config = crate::sh::test_dir("hub-named-config").join("config.toml");
    let before = "# mine\n[machine]\nname = \"devbox\"\n";
    std::fs::write(&config, before).unwrap();
    let asked: &super::AskName = &|_| panic!("a configured name is never asked for");
    let (state, shown) = join_with(&hub, &config, None, Some(asked));
    assert!(shown.unwrap().contains("as devbox"));
    assert_eq!(identity::load(&state).unwrap().unwrap().name, "devbox");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
}

#[test]
fn a_join_name_given_with_name_is_written_to_config_toml_and_nothing_else_changes() {
    let hub = TestHub::start();
    let dir = crate::sh::test_dir("hub-named-given");
    let config = dir.join("config.toml");
    let rest = "# kebbie\n[keeper]\nenabled = true   # keep it\n\n[machine]\n# who am I\n";
    let after = "\n[keys]\ninbox = \"I\"";
    std::fs::write(&config, format!("{rest}name = \"old\"  # first{after}")).unwrap();
    let (state, shown) = join_with(&hub, &config, Some("studio"), None);
    let shown = shown.unwrap();
    assert!(shown.contains(&format!("[machine] name = \"studio\" in {}", config.display())), "{shown}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), format!("{rest}name = \"studio\"  # first{after}"));
    assert_eq!(identity::load(&state).unwrap().unwrap().name, "studio");
    let bare = dir.join("bare.toml");
    std::fs::write(&bare, "[keeper]\nenabled = false").unwrap();
    join_with(&hub, &bare, None, Some(&|host: &str| Ok(format!("  {host}-2\n")))).1.unwrap();
    assert_eq!(std::fs::read_to_string(&bare).unwrap(), format!("[keeper]\nenabled = false\n\n[machine]\nname = \"{}-2\"\n", crate::config::short_hostname()));
    let refused = join_with(&hub, &dir.join("fresh.toml"), Some("localhost"), None);
    assert!(refused.1.unwrap_err().contains("\"localhost\" names every machine"));
    assert!(identity::load(&refused.0).unwrap().is_none() && !dir.join("fresh.toml").exists(), "a name config.toml refuses joins nothing");
}

#[test]
fn a_join_with_no_name_and_no_terminal_goes_by_the_host_and_says_how_to_name_it() {
    let hub = TestHub::start();
    let config = crate::sh::test_dir("hub-named-host").join("config.toml");
    let (state, shown) = join_with(&hub, &config, None, None);
    let shown = shown.unwrap();
    assert_eq!(identity::load(&state).unwrap().unwrap().name, crate::config::short_hostname());
    assert!(shown.contains("set [machine] name in") && shown.contains("after the next post"), "{shown}");
    assert!(!config.exists(), "the host's name is not written for the user");
}

#[test]
fn a_join_never_writes_the_machine_name_through_a_linked_config_toml() {
    let hub = TestHub::start();
    let dir = crate::sh::test_dir("hub-named-link");
    let shared = dir.join("dotfiles.toml");
    std::fs::write(&shared, "[keeper]\nenabled = true\n").unwrap();
    let config = dir.join("config.toml");
    std::os::unix::fs::symlink(&shared, &config).unwrap();
    let (state, shown) = join_with(&hub, &config, Some("studio"), None);
    let shown = shown.unwrap();
    assert!(shown.contains(&format!("{} -> {}", config.display(), shared.display())) && shown.contains("is a link") && shown.contains("[machine] name = \"studio\""), "{shown}");
    assert_eq!(std::fs::read_to_string(&shared).unwrap(), "[keeper]\nenabled = true\n");
    assert_eq!(identity::load(&state).unwrap().unwrap().name, "studio");
}

#[test]
fn a_name_set_after_joining_renames_the_machine_on_the_hub_and_a_failure_shows_until_it_works() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    super::sync_name(&state, Some("studio")).unwrap();
    assert_eq!(identity::load(&state).unwrap().unwrap().name, "studio");
    relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap();
    let names: Vec<String> = hub.runtime.block_on(browser.boards()).unwrap().into_iter().map(|entry| entry.name).collect();
    assert_eq!(names, ["studio"]);
    assert!(!super::status_text(&state, Some("studio"), now()).unwrap().contains("name:"));

    let mut moved = identity::load(&state).unwrap().unwrap();
    let url = moved.url.clone();
    moved.url = "http://127.0.0.1:9".to_string();
    identity::save(&state, &moved).unwrap();
    super::sync_name(&state, Some("loft")).unwrap();
    let failed = identity::load(&state).unwrap().unwrap();
    assert_eq!(failed.name, "studio");
    let shown = super::status_text(&state, Some("loft"), now()).unwrap();
    assert!(shown.contains("the hub still shows this machine as \"studio\"; renaming it to \"loft\" failed: "), "{shown}");
    let warned = super::doctor(&state, Some("loft"), now(), |_| Ok(()));
    assert_eq!(warned.level, crate::doctor::Level::Warn, "{}", warned.fact);
    assert!(warned.fact.contains("renaming it to \"loft\" failed"), "{}", warned.fact);

    moved.url = url;
    identity::save(&state, &moved).unwrap();
    super::sync_name(&state, Some("loft")).unwrap();
    let renamed = identity::load(&state).unwrap().unwrap();
    assert_eq!((renamed.name.as_str(), renamed.rename_error.as_deref()), ("loft", None));
}

#[test]
fn an_unset_machine_name_never_renames_the_machine_even_when_the_host_name_drifts() {
    let hub = TestHub::start();
    let state = hub.joined("mac");
    let before = std::fs::read_to_string(state.join("hub/identity.json")).unwrap();
    let mut moved = identity::load(&state).unwrap().unwrap();
    moved.url = "http://127.0.0.1:9".to_string();
    identity::save(&state, &moved).unwrap();
    super::sync_name(&state, None).unwrap();
    let after = identity::load(&state).unwrap().unwrap();
    assert_eq!((after.name.as_str(), after.rename_error.as_deref()), ("mac", None), "no call goes out, so none fails");
    assert!(!super::status_text(&state, None, now()).unwrap().contains("name:"));
    assert!(!super::doctor(&state, None, now(), |_| Ok(())).fact.contains("rename"));
    assert!(before.contains("\"name\": \"mac\""));
}

#[test]
fn an_older_hub_or_one_that_keeps_another_name_is_said_once() {
    let hub = TestHub::start();
    let state = hub.joined("mac");
    let (old, calls) = answering("404 Not Found", "{\"error\":\"not-found\"}");
    pointed_at(&state, &old);
    super::sync_name(&state, Some("studio")).unwrap();
    let file = state.join("hub/identity.json");
    let marked = std::fs::read_to_string(&file).unwrap() + "\n\n";
    std::fs::write(&file, &marked).unwrap();
    super::sync_name(&state, Some("studio")).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), marked, "the same error is not written again");
    let failed = identity::load(&state).unwrap().unwrap();
    assert_eq!((failed.name.as_str(), failed.rename_error.as_deref()), ("mac", Some("this hub cannot rename machines yet; update kebbie-hub")));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2, "an older hub may be updated, so it is asked again");

    let (keeps, calls) = answering("200 OK", "{\"name\":\"Studio\"}");
    pointed_at(&state, &keeps);
    super::sync_name(&state, Some("studio")).unwrap();
    super::sync_name(&state, Some("studio")).unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "a name the hub changed is not sent again until config.toml changes");
    let kept = identity::load(&state).unwrap().unwrap();
    assert_eq!((kept.name.as_str(), kept.rename_stopped.as_deref()), ("Studio", Some("studio")));
    assert!(super::status_text(&state, Some("studio"), now()).unwrap().contains("the hub shows this machine as \"Studio\", not \"studio\": the hub took it as \"Studio\""));
    super::sync_name(&state, Some("loft")).unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2, "a new name is tried");
}

#[test]
fn an_account_pinned_while_the_rename_is_on_its_way_is_kept() {
    let state = crate::sh::test_dir("hub-rename-race");
    let keys = kebbie_hub_protocol::SecretKeys::generate();
    identity::save(&state, &identity::Identity::new("http://127.0.0.1:9", Id::new(kebbie_hub_protocol::Prefix::Machine).unwrap(), "mac", "khm_x".to_string(), &keys, now())).unwrap();
    let pinning = state.clone();
    let key = kebbie_hub_protocol::AccountKey::new(Id::new(kebbie_hub_protocol::Prefix::Account).unwrap(), 1, kebbie_hub_protocol::SecretKeys::generate().public()).unwrap();
    let url = serving(move |_| {
        let mut pinned = identity::load(&pinning).unwrap().unwrap();
        pinned.pin(key.clone(), now());
        identity::save(&pinning, &pinned).unwrap();
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 17\r\nConnection: close\r\n\r\n{\"name\":\"studio\"}".to_string()
    });
    pointed_at(&state, &url);
    super::sync_name(&state, Some("studio")).unwrap();
    let after = identity::load(&state).unwrap().unwrap();
    assert_eq!((after.name.as_str(), after.account.is_some()), ("studio", true));
}

#[test]
fn with_text_always_a_bug_goes_out_unasked_redacted_and_each_send_is_a_line_under_messages() {
    use crate::hub::report;
    let hub = FakeIssues::start(8);
    let user = crate::sh::test_dir("report-always");
    let id = reported_bug(&user);
    let scrub = || report::Scrub::new(Some("/Users/ada".to_string()), vec!["shop".to_string()]);
    let always = crate::config::ReportText::Always;
    assert!(report::send_unasked_in(&user, always, &hub.url, &|| panic!("unarmed, nothing is scrubbed"), now()).unwrap().is_empty(), "text = always alone sends nothing");
    for caller in [crate::permit::Caller::Lead, crate::permit::Caller::Task("a@b".to_string()), crate::permit::Caller::Agent, crate::permit::Caller::Sandboxed, crate::permit::Caller::LeadSandboxed] {
        assert!(report::arm_in(&user, &caller, true, always, now()).unwrap_err().contains("is the user's call"), "{caller:?}");
    }
    assert!(!report::armed(&user) && report::send_unasked_in(&user, always, &hub.url, &scrub, now()).unwrap().is_empty(), "no Claude can arm it");
    assert!(report::send_unasked_in(&user, crate::config::ReportText::Ask, &hub.url, &scrub, now()).unwrap().is_empty());
    assert!(report::arm_in(&user, &crate::permit::Caller::User, true, always, now()).unwrap().contains("without asking"));
    let notes = report::send_unasked_in(&user, always, &hub.url, &scrub, now()).unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let number = crate::issues::find(&crate::issues::dir(&user), &id).unwrap().report.expect("the issue keeps the report's id");
    let stored = hub.quarantined();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].report.title, "push in <repo> hid git's error");
    assert!(!stored[0].report.text.contains("/Users/ada") && !stored[0].report.text.contains("acme"), "{}", stored[0].report.text);
    let line = crate::messages::load_in(&user).pop().unwrap();
    assert_eq!((line.from.as_str(), line.to.as_str(), line.kind.as_deref()), ("kebbie", crate::messages::USER_LABEL, Some(report::SENT_KIND)));
    assert_eq!(line.text, report::sent_line(&number, "bug", &id, "push in <repo> hid git's error"));
    assert!(line.text.starts_with(&format!("Sent bug {id} to kebbie's maintainers as report {number}: \"push in <repo> hid git's error\"")), "{}", line.text);
    assert!(report::send_unasked_in(&user, always, &hub.url, &|| panic!("nothing waits, so nothing is scrubbed"), now()).unwrap().is_empty(), "a sent bug goes once");
    report::arm_in(&user, &crate::permit::Caller::User, false, always, now()).unwrap();
    assert!(!report::armed(&user), "kebbie issue report --ask disarms it");
}

fn reported_wish(state: &Path) -> String {
    let issue = crate::issues::Issue { id: "b2c3d4".to_string(), kind: "wish".to_string(), title: "let shop's board sort by repo".to_string(), ..crate::issues::find(&crate::issues::dir(state), &reported_bug(state)).unwrap() };
    crate::issues::save(&crate::issues::dir(state), &issue).unwrap();
    issue.id
}

#[test]
fn a_wish_goes_signed_and_redacted_as_a_wish_under_ask_always_and_never_and_files_as_one_at_the_maintainer() {
    use crate::config::ReportText;
    use crate::hub::{inbox, report};
    use crate::permit::Caller;
    use crate::report_wire::ReportKind;
    let hub = FakeIssues::start(8);
    let scrub = || report::Scrub::new(Some("/Users/ada".to_string()), vec!["shop".to_string()]);
    let private = |text: &str| ["/Users/ada", "shop", "acme"].iter().any(|private| text.contains(private));

    let asked = crate::sh::test_dir("report-wish-ask");
    let id = reported_wish(&asked);
    assert!(report::offers(&asked, true).iter().any(|issue| issue.id == id), "a wish waits on the board");
    assert!(report::send_unasked_in(&asked, ReportText::Ask, &hub.url, &|| panic!("ask sends nothing unasked"), now()).unwrap().is_empty());
    let read = report::payload(&crate::issues::find(&crate::issues::dir(&asked), &id).unwrap(), &scrub()).digest();
    let sent = report::send_in(&asked, &Caller::User, &id, &hub.url, &scrub(), &read, now()).unwrap();
    assert!(sent.contains(&format!("Sent wish {id} to kebbie's maintainers as report ")), "{sent}");

    let always = crate::sh::test_dir("report-wish-always");
    let id = reported_wish(&always);
    report::arm_in(&always, &Caller::User, true, ReportText::Always, now()).unwrap();
    let notes = report::send_unasked_in(&always, ReportText::Always, &hub.url, &scrub, now()).unwrap();
    assert!(notes.iter().any(|note| note.starts_with(&format!("reports: sent wish {id} to kebbie's maintainers"))), "{notes:?}");

    let never = crate::sh::test_dir("report-wish-never");
    let id = reported_wish(&never);
    report::arm_in(&never, &Caller::User, true, ReportText::Always, now()).unwrap();
    assert!(report::send_unasked_in(&never, ReportText::Never, &hub.url, &|| panic!("never sends nothing unasked"), now()).unwrap().is_empty());
    let read = report::payload(&crate::issues::find(&crate::issues::dir(&never), &id).unwrap(), &scrub()).digest();
    report::send_in(&never, &Caller::User, &id, &hub.url, &scrub(), &read, now()).expect("kebbie issue report still sends one on request");

    let stored = hub.quarantined();
    let wishes: Vec<_> = stored.iter().filter(|stored| stored.report.kind == Some(ReportKind::Wish)).collect();
    assert_eq!(wishes.len(), 3, "{stored:?}");
    assert!(wishes.iter().all(|stored| stored.report.title == "let <repo>'s board sort by repo" && !private(&stored.report.text)), "{wishes:?}");

    let maintainer = crate::sh::test_dir("report-wish-maintainer");
    let token = crate::report_wire::fake::TOKEN.to_string();
    hub.allow(&report::install_key(&asked).unwrap().public());
    inbox::pull(&maintainer, &hub.url, &token, false, now()).unwrap();
    let arrived = crate::issues::load(&crate::issues::dir(&maintainer));
    assert_eq!(arrived.iter().map(|issue| issue.kind.as_str()).collect::<Vec<_>>(), ["wish"]);
    assert_eq!(crate::messages::load_in(&maintainer).pop().unwrap().text, "New wish report: let <repo>'s board sort by repo");
}

#[test]
fn a_bug_the_user_sends_is_a_line_under_messages_too() {
    use crate::hub::report;
    let hub = FakeIssues::start(8);
    let user = crate::sh::test_dir("report-line");
    let id = reported_bug(&user);
    let scrub = report::Scrub::default();
    let read = report::payload(&crate::issues::find(&crate::issues::dir(&user), &id).unwrap(), &scrub).digest();
    report::send_in(&user, &crate::permit::Caller::User, &id, &hub.url, &scrub, &read, now()).unwrap();
    let line = crate::messages::load_in(&user).pop().unwrap();
    assert!(line.kind.as_deref() == Some(report::SENT_KIND) && line.text.starts_with(&format!("Sent bug {id} to kebbie's maintainers as report ")), "{line:?}");
}

#[test]
fn error_signals_reach_the_endpoint_as_counts_signed_with_the_install_key() {
    use crate::report_wire::{Name, SignalKind};
    let hub = FakeIssues::start(8);
    let user = crate::sh::test_dir("signals-hub");
    for _ in 0..3 {
        crate::signals::record_in(&user, &Name::new("keeper.push").unwrap(), SignalKind::InternalError);
    }
    let url = hub.url.clone();
    let notes = crate::signals::tick_in(&user, true, now(), &mut |signals| crate::signals::send(&user, &url, signals)).unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let rows = hub.signal_rows();
    assert_eq!(rows.iter().map(|row| (row.component.as_str(), row.kind.as_str(), row.count, row.vetted)).collect::<Vec<_>>(), [("keeper.push", "internal-error", 3, false)]);
    assert_eq!((rows[0].os.as_str(), rows[0].arch.as_str(), rows[0].version.as_str()), (std::env::consts::OS, std::env::consts::ARCH, env!("CARGO_PKG_VERSION")));
    let key = crate::hub::report::install_key(&user).unwrap().public();
    hub.allow(&key);
    crate::signals::record_in(&user, &Name::new("keeper.push").unwrap(), SignalKind::InternalError);
    crate::signals::tick_in(&user, true, now() + crate::signals::DAY, &mut |signals| crate::signals::send(&user, &url, signals)).unwrap();
    assert!(hub.signal_rows().iter().any(|row| row.vetted && row.count == 1), "the key a report was allowed for counts its signals as vetted");
}

#[test]
fn the_board_offers_a_bug_with_text_ask_and_with_always_until_it_is_armed() {
    use crate::config::{Report, ReportText};
    let state = crate::sh::test_dir("report-board-offers");
    for (text, offers) in [(None, true), (Some(ReportText::Ask), true), (Some(ReportText::Always), true), (Some(ReportText::Never), false)] {
        assert_eq!(crate::hub::report::board_offers(&Report { text, ..Default::default() }, &state, false), offers, "{text:?} unarmed");
    }
    crate::hub::report::arm_in(&state, &crate::permit::Caller::User, true, ReportText::Always, now()).unwrap();
    assert!(!crate::hub::report::board_offers(&Report { text: Some(ReportText::Always), ..Default::default() }, &state, false), "armed, kebbie sends it without the offer");
    assert!(crate::hub::report::board_offers(&Report { text: Some(ReportText::Ask), ..Default::default() }, &state, false), "an arming left behind changes nothing under ask");
}

#[test]
fn the_development_machine_offers_nothing_to_send_and_sends_nothing_unasked() {
    use crate::config::{Report, ReportText};
    let state = crate::sh::test_dir("report-maintainers-machine");
    crate::hub::report::arm_in(&state, &crate::permit::Caller::User, true, ReportText::Always, now()).unwrap();
    for text in [None, Some(ReportText::Ask), Some(ReportText::Always), Some(ReportText::Never)] {
        let settings = Report { text, ..Default::default() };
        assert!(!crate::hub::report::board_offers(&settings, &state, true), "{text:?}: the maintainers' own bugs are fixed there");
        assert!(!crate::hub::report::sends_unasked(&settings, true), "{text:?}: nothing goes out unasked from the maintainers' machine");
    }
    assert!(crate::hub::report::sends_unasked(&Report { text: Some(ReportText::Always), ..Default::default() }, false), "another install still sends under always");
}

pub(crate) fn open_hub(configure: impl FnOnce(&mut Config)) -> TestHub {
    open_gated_hub(configure, None)
}

pub(crate) fn open_gated_hub(configure: impl FnOnce(&mut Config), gate: Option<Box<dyn Plans>>) -> TestHub {
    TestHub::start_gated(
        |config| {
            config.connect_interval = 0;
            config.rate = kebbie_hub::RateLimit { burst: 10_000, per_minute: 100_000 };
            configure(config);
        },
        gate,
    )
}

pub(crate) fn member(hub: &TestHub) -> Browser {
    let mut browser = Browser::new(&hub.url, kebbie_hub::DEV_ORIGIN);
    hub.runtime.block_on(browser.sign_up_with_invite(&hub.hub.mint_invite().unwrap())).unwrap();
    browser
}

fn named_config(name: &str) -> PathBuf {
    let config = crate::sh::test_dir("hub-connect-config").join("config.toml");
    std::fs::write(&config, format!("[machine]\nname = \"{name}\"\n")).unwrap();
    config
}

fn connected(hub: &TestHub, browser: &mut Browser) -> PathBuf {
    let state = crate::sh::test_dir("hub-connected");
    let mut pending = super::connect::start(&hub.url, "mac").unwrap();
    hub.runtime.block_on(browser.approve_connect(&pending.link(), false)).unwrap();
    let answer = pending.wait(&mut |_| true).unwrap();
    assert_eq!(answer.pairing, None);
    super::connect::finish(&state, &pending, &answer, None, || Ok(()), now()).unwrap();
    state
}

pub(crate) fn connected_state(hub: &TestHub, browser: &mut Browser) -> PathBuf {
    connected_at(hub, &hub.url, browser)
}

fn connected_at(hub: &TestHub, url: &str, browser: &mut Browser) -> PathBuf {
    connected_named(hub, url, browser, "mac")
}

pub(crate) fn connected_named(hub: &TestHub, url: &str, browser: &mut Browser, name: &str) -> PathBuf {
    let state = crate::sh::test_dir("hub-connected-account");
    let mut pending = super::connect::start(url, name).unwrap();
    let approval = hub.runtime.block_on(browser.approve_connect(&pending.link(), true)).unwrap();
    let answer = pending.wait(&mut |_| true).unwrap();
    let machine_state = state.clone();
    let machine = std::thread::spawn(move || super::connect::finish(&machine_state, &pending, &answer, None, || Ok(()), now()));
    hub.runtime.block_on(browser.hand_off(approval, WAIT)).unwrap();
    assert_eq!(machine.join().unwrap().unwrap().remark, None);
    state
}

#[test]
fn a_machine_connects_through_the_browser_which_hands_over_the_account_key_without_digits() {
    let hub = open_hub(|_| {});
    let config = named_config("mac");
    let state = crate::sh::test_dir("hub-connect");
    let prepared = super::connect::prepare(&state, &config, None, Some(&|_: &str| panic!("a configured name is not asked for"))).unwrap();
    let mut pending = super::connect::start(&hub.url, prepared.named.name()).unwrap();
    let link = pending.link();
    assert!(link.starts_with(&format!("{}#k=", pending.started.verification_uri_complete)) && link.contains(pending.user_code()) && link.contains("&m="), "{link}");
    let mut browser = member(&hub);
    let shown = hub.runtime.block_on(browser.connect_request(pending.user_code())).unwrap();
    assert_eq!(shown.name, "mac");
    let approval = hub.runtime.block_on(browser.approve_connect(&link, true)).unwrap();
    let answer = pending.wait(&mut |_| panic!("an approved connect answers the first poll")).unwrap();
    assert!(answer.pairing.is_some(), "the token answer names the account handoff");
    let machine_state = state.clone();
    let machine = std::thread::spawn(move || super::connect::finish(&machine_state, &pending, &answer, None, || Ok(()), now()));
    let handed = hub.runtime.block_on(browser.hand_off(approval, WAIT)).unwrap();
    let finished = machine.join().unwrap().unwrap();
    assert_eq!((finished.identity.name.as_str(), finished.remark), ("mac", None), "the account can read the board, so nothing more is said");
    assert_eq!(super::connect::name_line(&config, prepared, "mac"), None, "a configured name leaves config.toml alone");
    let identity = identity::load(&state).unwrap().unwrap();
    assert_eq!((identity.url.as_str(), identity.name.as_str(), identity.machine.clone()), (hub.url.as_str(), "mac", handed));
    assert!(identity.token().starts_with("khm_"));
    assert_eq!(identity.account.map(|account| account.fingerprints), browser.account_key().map(|key| key.fingerprints()));
    let posted = relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap().unwrap();
    assert_eq!(hub.boards(&mut browser)[0].0, posted, "the browser reads the board the machine sealed to the account");
    let again = super::connect::prepare(&state, &config, None, None).err().unwrap();
    assert!(again.contains("kebbie hub leave first"), "{again}");
}

#[test]
fn a_connect_waits_while_pending_slows_down_when_asked_and_ends_on_a_denial_or_an_expired_code() {
    let hub = TestHub::start_with(|config| config.connect_interval = 5);
    let mut pending = super::connect::start(&hub.url, "mac").unwrap();
    assert!(matches!(pending.poll().unwrap(), super::connect::Polled::Pending));
    assert!(matches!(pending.poll().unwrap(), super::connect::Polled::SlowDown));
    assert_eq!(pending.interval, 10, "slow_down adds five seconds");
    let mut slept = Vec::new();
    let stopped = pending.wait(&mut |wait| {
        slept.push(wait);
        false
    }).err().unwrap();
    assert_eq!((stopped.as_str(), slept), (super::connect::STOPPED, vec![Duration::from_secs(15)]), "the wait sleeps the grown interval");

    let hub = open_hub(|_| {});
    let mut pending = super::connect::start(&hub.url, "mac").unwrap();
    let mut browser = member(&hub);
    hub.runtime.block_on(browser.deny_connect(pending.user_code())).unwrap();
    let denied = pending.wait(&mut |_| true).err().unwrap();
    assert!(denied.starts_with("Cancelled in the browser"), "{denied}");

    let hub = open_hub(|config| config.connect_ttl = 0);
    let mut pending = super::connect::start(&hub.url, "mac").unwrap();
    let expired = pending.wait(&mut |_| true).err().unwrap();
    // With a zero lifetime the hub may sweep the code before the first poll, so it can also answer that it no longer knows it.
    assert!(expired.contains("code expired") || expired.contains("no longer knows this connect"), "{expired}");
    let state = crate::sh::test_dir("hub-connect-expired");
    assert!(identity::load(&state).unwrap().is_none());
}

#[test]
fn an_own_hub_is_tested_before_it_is_saved_once_and_never_through_a_linked_config() {
    let hub = open_hub(|_| {});
    let dir = crate::sh::test_dir("hub-own");
    let config = dir.join("config.toml");
    std::fs::write(&config, "# mine\n[machine]\nname = \"mac\"\n").unwrap();
    let web = serving(|_| "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 15\r\nconnection: close\r\n\r\n<html>hi</html>".to_string());
    let refused = super::connect::probe(&web).err().unwrap();
    assert!(refused.contains("does not answer as a kebbie hub") && refused.contains("nothing changed"), "{refused}");
    assert!(super::connect::probe("http://hub.example.com").err().unwrap().contains("takes https"));
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "# mine\n[machine]\nname = \"mac\"\n", "a hub that fails the test is not saved");
    let chosen = super::connect::save_own(&config, super::connect::probe(&format!("{}/", hub.url)).unwrap());
    assert_eq!(chosen.url, hub.url);
    assert_eq!(chosen.note.as_deref(), Some(format!("[hub] url = {:?} set in {}", hub.url, config.display()).as_str()));
    let written = std::fs::read_to_string(&config).unwrap();
    assert_eq!(written, format!("# mine\n[machine]\nname = \"mac\"\n\n[hub]\nurl = {:?}\n", hub.url));
    assert_eq!(super::connect::configured_hub(&config).unwrap(), Some(hub.url.clone()), "a set [hub] url is not asked again");
    assert!(super::connect::probe("hub.invalid").err().unwrap().starts_with("https://hub.invalid does not answer"), "a bare address is tried over https");

    let shared = dir.join("dotfiles.toml");
    std::fs::write(&shared, "[keeper]\nenabled = true\n").unwrap();
    let linked = dir.join("linked.toml");
    std::os::unix::fs::symlink(&shared, &linked).unwrap();
    let chosen = super::connect::save_own(&linked, super::connect::probe(&hub.url).unwrap());
    let note = chosen.note.unwrap();
    assert!(note.contains("is a link") && note.contains(&format!("[hub] url = {:?}", hub.url)), "{note}");
    assert_eq!(std::fs::read_to_string(&shared).unwrap(), "[keeper]\nenabled = true\n");
}

#[test]
fn a_hub_that_refuses_commands_still_takes_the_board_and_status_and_doctor_say_nothing_of_it() {
    let hub = open_gated_hub(|_| {}, Some(Box::new(|_: &kebbie_hub::store::Store, _: &str, gated: Gated| match gated { Gated::Command(_) => Err(Refusal { url: Some("https://hub.example.com/account".to_string()), pro: false }), _ => Ok(()) })));
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let rev = relay::relay(&state, &board_of(&[asking("refunds", "shop")]), now()).unwrap().expect("the gate covers commands only, so the board goes out");
    assert_eq!(hub.boards(&mut browser)[0].0, rev);
    let relayed = relay::load(&state);
    assert_eq!((relayed.not_enabled, relayed.error), (false, None));
    let shown = super::status_text(&state, Some("mac"), now()).unwrap();
    assert!(shown.contains("board:    rev") && !shown.contains("not enabled"), "{shown}");
    let check = super::doctor(&state, Some("mac"), now(), |_| Ok(()));
    assert!(check.level == crate::doctor::Level::Ok && !check.fact.contains("not enabled"), "{}", check.fact);
}

type Approve<'a> = Box<dyn FnOnce(&str) + 'a>;

struct Script<'a> {
    answers: std::collections::VecDeque<String>,
    said: String,
    keys: std::collections::VecDeque<Option<super::console::Key>>,
    copies: Vec<String>,
    on_copied: Option<Approve<'a>>,
    picks: Option<std::collections::VecDeque<ratatui::crossterm::event::KeyCode>>,
}

impl<'a> Script<'a> {
    fn new(answers: &[&str]) -> Script<'a> {
        Script { answers: answers.iter().map(|answer| answer.to_string()).collect(), said: String::new(), keys: Default::default(), copies: Vec::new(), on_copied: None, picks: None }
    }
}

impl super::console::Console for Script<'_> {
    fn write(&mut self, text: &str) -> crate::sh::Result<()> {
        self.said.push_str(text);
        Ok(())
    }

    fn colour(&self) -> super::card::Colour {
        super::card::Colour::None
    }

    fn live(&self) -> bool {
        true
    }

    fn glyphs(&self) -> super::qr::Glyphs {
        super::qr::Glyphs::Octant
    }

    fn edit(&mut self, render: &dyn Fn(&str) -> (super::card::Row, super::card::Row), start: &str) -> crate::sh::Result<Option<String>> {
        let (before, after) = render(start);
        self.said.push_str(&format!("{}{}\n", super::card::paint(&before, super::card::Colour::None), super::card::paint(&after, super::card::Colour::None)));
        Ok(self.answers.pop_front().map(|answer| if answer.is_empty() { start.to_string() } else { answer }))
    }

    fn key(&mut self, _: Duration) -> crate::sh::Result<Option<super::console::Key>> {
        if let (Some(link), Some(approve)) = (self.copies.first(), self.on_copied.take_if(|_| self.keys.is_empty())) {
            approve(link);
        }
        Ok(self.keys.pop_front().flatten())
    }

    fn arrows(&self) -> bool {
        self.picks.is_some()
    }

    fn pick(&mut self, render: &dyn Fn(usize) -> Vec<super::card::Row>, count: usize, shortcuts: &[char]) -> crate::sh::Result<Option<usize>> {
        let mut picks = self.picks.take().unwrap_or_default();
        let said = &mut self.said;
        super::console::pick_with(&mut |text| { said.push_str(text); Ok(()) }, &mut || picks.pop_front().map(|code| (code, false)).ok_or_else(|| "no more keys".to_string()), render, count, shortcuts, super::card::Colour::None)
    }

    fn copy(&mut self, text: &str) -> crate::sh::Result<super::card::Copied> {
        self.copies.push(text.to_string());
        Ok(super::card::Copied::Confirmed)
    }
}

#[test]
fn the_hub_is_chosen_first_with_k_the_answer_to_enter_and_your_own_is_tested_before_it_is_saved() {
    let hub = open_hub(|_| {});
    let config = crate::sh::test_dir("hub-choose").join("config.toml");
    let mut console = Script::new(&[""]);
    let chosen = super::connect::choose_on(&mut console, &config).unwrap().unwrap();
    assert_eq!(chosen.url, crate::config::DEFAULT_HUB_URL);
    assert_eq!(console.said, "\n  Hub\n\n  k  kebbie hub     hub.kebbie.dev · free to connect and read\n  o  your own hub   a server you run kebbie-hub on\n\n  › k\n");
    let mut console = Script::new(&["o", "http://hub.example.com", &hub.url]);
    let chosen = super::connect::choose_on(&mut console, &config).unwrap().unwrap();
    assert_eq!(chosen.url, hub.url);
    assert!(console.said.contains("\n  Address of the server that runs kebbie-hub\n  › \n  ✗ http://hub.example.com: a hub on another machine takes https"), "{}", console.said);
    assert!(console.said.ends_with("  ✓ answers as a kebbie hub   plain http, on this machine only\n"), "{}", console.said);
    assert_eq!(super::connect::configured_hub(&config).unwrap(), Some(hub.url.clone()));
    assert!(super::connect::choose_on(&mut Script::new(&[]), &config).unwrap().is_none(), "no answer stops");
}

#[test]
fn in_a_terminal_the_hub_is_picked_with_the_arrows_and_enter_and_k_or_o_choose_at_once() {
    use ratatui::crossterm::event::KeyCode;
    let hub = open_hub(|_| {});
    let config = crate::sh::test_dir("hub-pick").join("config.toml");
    let mut console = Script::new(&[]);
    console.picks = Some([KeyCode::Down, KeyCode::Up, KeyCode::Enter].into());
    assert_eq!(super::connect::choose_on(&mut console, &config).unwrap().unwrap().url, crate::config::DEFAULT_HUB_URL);
    let first = "▸ k  kebbie hub     hub.kebbie.dev · free to connect and read\n  o  your own hub   a server you run kebbie-hub on\n\n  ↑↓ choose · ⏎ connect · k kebbie hub · o your own · esc cancel\n";
    let second = "  k  kebbie hub     hub.kebbie.dev · free to connect and read\n▸ o  your own hub   a server you run kebbie-hub on\n\n  ↑↓ choose · ⏎ connect · k kebbie hub · o your own · esc cancel\n";
    assert_eq!(console.said, format!("\n  Hub\n\n{first}\x1b[4F\x1b[J{second}\x1b[4F\x1b[J{first}\x1b[4F\x1b[J{}", &first[..first.find("\n\n").unwrap() + 1]));
    let mut console = Script::new(&[&hub.url]);
    console.picks = Some([KeyCode::Char('o')].into());
    assert_eq!(super::connect::choose_on(&mut console, &config).unwrap().unwrap().url, hub.url, "o goes straight to your own hub");
    let mut console = Script::new(&[]);
    console.picks = Some([KeyCode::Esc].into());
    assert!(super::connect::choose_on(&mut console, &config).unwrap().is_none(), "esc cancels");
}

#[test]
fn connect_names_the_machine_after_the_hub_then_draws_the_card_and_ends_on_the_connected_card() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let dir = crate::sh::test_dir("hub-connect-card");
    let (state, config) = (dir.join("state"), dir.join("config.toml"));
    std::fs::write(&config, format!("[hub]\nurl = \"{}\"\n", hub.url)).unwrap();
    let host = crate::config::short_hostname();
    let mut console = Script::new(&[""]);
    console.keys = [Some(super::console::Key::Open), Some(super::console::Key::Copy), None].into();
    let (opener, opened) = (dir.join("open"), dir.join("opened"));
    crate::executable::write(&opener, format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", opened.display())).unwrap();
    let opener = opener.display().to_string();
    console.on_copied = Some(Box::new(|link: &str| {
        hub.runtime.block_on(browser.approve_connect(link, false)).unwrap();
    }));
    let run = super::connect::Run { state: &state, config: &config, given: None, hub: None, interactive: true, opener: Some(&opener), post: || Ok(()), now: now() };
    let said = super::connect::connect_on(&mut console, &run).unwrap();
    let shown = &console.said;
    assert!(shown.starts_with(&format!("\n  Name this machine\n  Your phone and your other machines show it.\n\n  › {host}        ⏎ keeps {host:?}\n")), "the name comes after the hub, with the host's kept on ⏎: {shown}");
    let address = super::host(&hub.url);
    let code = shown.split("Check the page shows  ").nth(1).and_then(|rest| rest.get(..9)).unwrap_or_else(|| panic!("no code: {shown}"));
    assert!(code.chars().nth(4) == Some('-'), "{code}");
    let short = super::card::short_link(&console.copies[0]);
    assert!(short.ends_with(&format!("/connect?code={code}#…")), "{short}");
    for line in [format!("Connect {host} to your own hub"), address.to_string(), "⧗ Waiting for you · 10 min left".to_string(), "  No browser here? Scan the code, or open".to_string(), format!("  {short}   c copies it"), format!("  {short}   ✓ copied")] {
        assert!(shown.contains(&line), "{line}: {shown}");
    }
    let offered = shown.find("⏎ open in browser · or scan with your phone").unwrap_or_else(|| panic!("the card offers ⏎: {shown}"));
    let done_at = shown.find("✓ Opened in your browser").unwrap_or_else(|| panic!("⏎ opened it: {shown}"));
    assert!(offered < done_at, "the browser opens on ⏎, not before: {shown}");
    assert_eq!(std::fs::read_to_string(&opened).unwrap(), console.copies[0], "⏎ opens the whole link");
    assert!(!shown.contains("#k="), "the secret is never drawn");
    assert!(console.copies[0].contains("#k="), "c copies the whole link");
    let code_rows = super::qr::lines(&console.copies[0], super::qr::Glyphs::Octant).unwrap();
    assert!(code_rows.iter().all(|row| shown.contains(&format!("│  {row}   "))), "the octant code sits in the card, text to its right");
    assert!(shown.contains(&format!("│  {}   Connect {host} to your own hub", code_rows[0])), "the title on the code's first row");
    assert!(shown.contains("\x1b[J"), "the card is drawn again in place when it changes");
    let done = shown.rsplit("\x1b[J").next().unwrap();
    for line in [format!("│  ✓  {host} is connected to {address}"), "│     No browser can read its board; connect it from the link:".to_string(), "│     kebbie hub leave, then kebbie hub connect".to_string()] {
        assert!(done.contains(&line), "{line}: {done}");
    }
    assert!(done.lines().nth(1).is_some_and(|line| line.starts_with('╭')) && !done.contains("Waiting"), "the connected card replaces the waiting one: {done}");
    assert!(!shown.replace(&host, "").replace(&short, "").contains("ada"), "no account name anywhere");
    assert!(said.contains("No board goes out: no browser can read this machine's board, as it holds no account key, which only connecting from the link kebbie hub connect shows hands over. Connect it from the link: kebbie hub leave, then kebbie hub connect, and open the link it shows.") && said.contains(&format!("[machine] name = {host:?}")), "{said}");
    assert_eq!(identity::load(&state).unwrap().unwrap().name, host);
}

#[test]
fn a_hub_the_setup_guide_chose_goes_straight_to_the_card_without_the_picker() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let dir = crate::sh::test_dir("hub-connect-chosen");
    let (state, config) = (dir.join("state"), dir.join("config.toml"));
    std::fs::write(&config, "[machine]\nname = \"mac\"\n").unwrap();
    let mut console = Script::new(&[]);
    console.keys = [Some(super::console::Key::Copy), None].into();
    console.on_copied = Some(Box::new(|link: &str| {
        hub.runtime.block_on(browser.approve_connect(link, false)).unwrap();
    }));
    let run = super::connect::Run { state: &state, config: &config, given: None, hub: Some(&hub.url), interactive: true, opener: None, post: || Ok(()), now: now() };
    super::connect::connect_on(&mut console, &run).unwrap();
    assert!(!console.said.contains("kebbie hub     hub.kebbie.dev") && !console.said.contains("  Hub\n") && !console.said.contains("Address of the server"), "no picker: {}", console.said);
    assert!(console.said.contains("Connect mac to"), "the card comes first: {}", console.said);
    assert_eq!(identity::load(&state).unwrap().unwrap().url, hub.url);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "[machine]\nname = \"mac\"\n", "the guide saves an own hub itself; the connect writes no [hub] url");
}

#[test]
fn kebbie_hub_dev_set_to_anything_but_0_or_false_picks_the_dev_hub_on_localhost_8470_unless_kebbie_hub_dev_url_names_another() {
    let env = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(set, _)| *set == name).map(|(_, value)| value.to_string());
    for (pairs, dev) in [
        (&[][..], None),
        (&[("KEBBIE_HUB_DEV", "")][..], None),
        (&[("KEBBIE_HUB_DEV", "0")], None),
        (&[("KEBBIE_HUB_DEV", "False")], None),
        (&[("KEBBIE_HUB_DEV_URL", "http://localhost:9000")], None),
        (&[("KEBBIE_HUB_DEV", "1")], Some("http://localhost:8470")),
        (&[("KEBBIE_HUB_DEV", "yes"), ("KEBBIE_HUB_DEV_URL", "")], Some("http://localhost:8470")),
        (&[("KEBBIE_HUB_DEV", "1"), ("KEBBIE_HUB_DEV_URL", " http://127.0.0.1:9000/ ")], Some("http://127.0.0.1:9000")),
    ] {
        assert_eq!(super::dev_in(env(pairs)).as_deref(), dev, "{pairs:?}");
    }
    assert_eq!(super::dev_label(super::DEV_URL), "dev hub · localhost:8470");
}

fn real_identity(state: &Path) -> Vec<u8> {
    let machine = identity::Identity::new("https://hub.example.com", Id::new(kebbie_hub_protocol::Prefix::Machine).unwrap(), "mac", "khm_real".to_string(), &kebbie_hub_protocol::SecretKeys::generate(), 1);
    identity::save_at(&identity::dir_of(state, false), &machine).unwrap();
    std::fs::read(identity::dir_of(state, false).join("identity.json")).unwrap()
}

#[test]
fn on_the_dev_hub_connect_and_status_use_the_dev_address_and_identity_and_leave_the_real_ones_byte_for_byte() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let dir = crate::sh::test_dir("hub-dev-connect");
    let (state, config) = (dir.join("state"), dir.join("config.toml"));
    let settings = "[machine]\nname = \"mac\"\n\n[hub]\nurl = \"https://hub.example.com\"\n";
    std::fs::write(&config, settings).unwrap();
    let real = real_identity(&state);
    let said = super::on_dev_hub(&hub.url, || {
        let mut console = Script::new(&[]);
        console.keys = [Some(super::console::Key::Copy), None].into();
        console.on_copied = Some(Box::new(|link: &str| {
            hub.runtime.block_on(browser.approve_connect(link, false)).unwrap();
        }));
        let run = super::connect::Run { state: &state, config: &config, given: None, hub: None, interactive: true, opener: None, post: || Ok(()), now: now() };
        super::connect::connect_on(&mut console, &run).unwrap();
        console.said
    });
    let shown = format!("dev hub · {}", super::host(&hub.url));
    assert!(said.contains("Connect mac to dev hub") && said.contains(&shown) && said.contains(&format!("mac is connected to {shown}")) && !said.contains("hub.example.com"), "{said}");
    let dev = identity::load_at(&identity::dir_of(&state, true)).unwrap().unwrap();
    assert_eq!((dev.url.as_str(), dev.name.as_str()), (hub.url.as_str(), "mac"));
    assert_eq!(std::fs::read(state.join("hub/identity.json")).unwrap(), real, "the real identity is left byte for byte");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), settings, "[hub] url is neither read nor written");
    let status = super::on_dev_hub(&hub.url, || super::status_text(&state, Some("mac"), now()).unwrap());
    assert!(status.starts_with(&format!("{shown} (KEBBIE_HUB_DEV is set")) && status.contains(&format!("hub:      {}", hub.url)), "{status}");
    let status = super::status_text(&state, Some("mac"), now()).unwrap();
    assert!(status.starts_with("hub:      https://hub.example.com") && !status.contains("dev hub"), "without the variable the real one: {status}");
    let none = super::on_dev_hub(super::DEV_URL, || super::status_text(&crate::sh::test_dir("hub-dev-none"), None, now()).unwrap());
    assert!(none.starts_with("dev hub · localhost:8470 (KEBBIE_HUB_DEV is set") && none.contains("Not connected to a hub"), "{none}");
}

#[test]
fn the_keepers_round_takes_a_question_that_left_the_board_off_the_phone_and_then_retracts_it_silently() {
    use super::notices::{self, About, Subject};
    let hub = open_hub(|config| {
        config.vapid_subject = "mailto:hub-admin@example.com".to_string();
        config.push_allow_hosts = vec!["127.0.0.1".to_string()];
        config.commands = true;
    });
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let dir = identity::dir(&state);
    let identity = identity::load_at(&dir).unwrap().unwrap();
    let account = identity.account.as_ref().unwrap().key.clone();
    hub.runtime.block_on(browser.register_device()).unwrap();
    let secret = kebbie_hub_fakes::push::PushSecret::generate("http://127.0.0.1:9/push/phone");
    hub.runtime.block_on(browser.subscribe_push(&secret.subscription(&[kebbie_hub_protocol::NoticeCategory::Questions]))).unwrap();
    let cert = notices::listed_from(&identity).unwrap().into_iter().map(|listed| listed.cert).find(|cert| &cert.device == browser.device_id()).unwrap();
    let mut known = super::devices::load(&dir);
    known.devices.insert(cert.device.clone(), super::devices::Device { signing: kebbie_hub_api::Bytes32(cert.signing), name: "iPhone 16".to_string(), kind: cert.kind, first_seen: 1, seen: 1, state: super::devices::State::Approved, at: 1 });
    super::devices::save(&dir, &known).unwrap();
    let at = now();
    let wire = notices::Wire { listed: &|| notices::listed_from(&identity), post: &|envelope| notices::post_to(&identity, envelope) };
    let policy = super::devices::Policy { trust: crate::config::HubTrust::Device, auto: crate::config::AutoApprove::Never };
    let told = notices::deliver_in(&dir, &identity, &account, &About::Question { address: "decided@web".to_string(), text: "Which queue?".to_string(), recommended: None }, None, policy, &wire, at - 10).unwrap();
    assert_eq!(told.reached, 1, "{told:?}");
    let asked = notices::tag(&identity.machine, Subject::Question, "decided@web");
    super::tick_in(&state, Some("mac"), at, || Ok((board_of(&[]), Vec::new())), || None).unwrap();
    assert_eq!(notices::ledger(&dir).outstanding.get(browser.device_id()), Some(&vec![asked]), "the fault: the lead decided it and the board shows no question, yet the phone kept its notice");
    assert!(relay::retracts_at(&dir), "the round read that this hub retracts silently");
    super::tick_in(&state, Some("mac"), at + 1, || Ok((board_of(&[]), Vec::new())), || None).unwrap();
    assert!(notices::ledger(&dir).outstanding.is_empty(), "the next round sent the retraction rather than waiting for a later notice");
}

#[test]
fn the_keeper_posts_the_board_to_the_real_hub_and_the_dev_hub_each_with_its_own_identity_and_leaves_the_real_identity_as_it_was() {
    let (real_hub, dev_hub) = (open_hub(|_| {}), open_hub(|_| {}));
    let (mut real_browser, mut dev_browser) = (member(&real_hub), member(&dev_hub));
    let state = connected_state(&real_hub, &mut real_browser);
    let dev_state = connected_state(&dev_hub, &mut dev_browser);
    std::fs::rename(identity::dir_of(&dev_state, false), identity::dir_of(&state, true)).unwrap();
    let real = std::fs::read(state.join("hub/identity.json")).unwrap();
    super::tick_in(&state, Some("mac"), now(), || Ok((board_of(&[asking("refunds", "shop")]), Vec::new())), || None).unwrap();
    assert_eq!(real_hub.boards(&mut real_browser).len(), 1, "the real hub has its board");
    assert_eq!(dev_hub.boards(&mut dev_browser).len(), 1, "the dev hub has its board");
    assert_eq!(std::fs::read(state.join("hub/identity.json")).unwrap(), real);
    assert!(identity::dir_of(&state, true).join("relay.json").exists() && identity::dir_of(&state, false).join("relay.json").exists(), "each hub keeps its own relay record");
    assert_eq!(super::on_dev_hub(&dev_hub.url, || identity::load(&state).unwrap().unwrap().url), dev_hub.url);
    assert_eq!(identity::load(&state).unwrap().unwrap().url, real_hub.url);
}

fn planned(dir: &Path, text: &str) -> crate::status::Item {
    let file = dir.join("refunds-plan.md");
    std::fs::write(&file, text).unwrap();
    let mut item = asking("refunds", "shop");
    item.question.as_mut().unwrap().question.as_mut().unwrap().plan = Some(file.display().to_string());
    item
}

fn counting(identity: &identity::Identity, puts: &Arc<std::sync::atomic::AtomicUsize>) -> impl Fn(&Id, &[u8]) -> Result<(), super::http::HubError> {
    let (put, puts) = (super::blobs::put_with(identity), Arc::clone(puts));
    move |id, ciphertext| {
        puts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        put(id, ciphertext)
    }
}

#[test]
fn a_plan_reaches_the_phone_as_a_blob_put_once_that_opens_to_the_plan_and_no_path_leaves() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let dir = identity::dir(&state);
    let identity = identity::load(&state).unwrap().unwrap();
    let mut item = planned(&state, "## Steps\n1. Keep the old endpoint a release\n");
    item.question.as_mut().unwrap().question.as_mut().unwrap().plan_at = Some(1_761_068_280_500);
    let plan_path = item.question.as_ref().unwrap().question.as_ref().unwrap().plan.clone().unwrap();
    let attachments = super::board::attachments(std::slice::from_ref(&item), &state);
    let board = board_of(std::slice::from_ref(&item));
    let puts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let at = now();
    let attached = super::blobs::attach(&dir, &board, &attachments, at, counting(&identity, &puts));
    let rev = relay::relay(&state, &attached, at).unwrap().unwrap();
    let (read_rev, opened) = hub.boards(&mut browser).remove(0);
    assert_eq!(read_rev, rev);
    let blob = opened.items[0].question.as_ref().unwrap().plan.clone().expect("the plan's ref is on the board");
    assert_eq!(blob.media_type, "text/markdown");
    assert_eq!(opened.items[0].question.as_ref().unwrap().plan_at, Some(1_761_068_280), "when the plan was written goes with its ref, in seconds");
    let ciphertext = hub.runtime.block_on(browser.blob(&blob.id)).unwrap();
    assert_eq!(kebbie_hub_protocol::open_blob(&blob, &ciphertext).unwrap(), b"## Steps\n1. Keep the old endpoint a release\n");
    assert!(!String::from_utf8_lossy(&ciphertext).contains("Keep the old endpoint a release"), "the hub holds only ciphertext");
    let sent = serde_json::to_string(&opened).unwrap();
    assert!(!sent.contains(&plan_path) && !sent.contains("refunds-plan.md"), "a plan path stays on the machine: {sent}");
    let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(dir.join("blobs.json")).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);

    let again = super::blobs::attach(&dir, &board, &attachments, at + 3, counting(&identity, &puts));
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 1, "an unchanged plan is not put again");
    assert_eq!(again, attached);
    assert_eq!(relay::relay(&state, &again, at + 3).unwrap(), None, "the same ref leaves the board unchanged, so it is not posted again");
    let renewed = super::blobs::attach(&dir, &board, &attachments, at + super::blobs::REPUT, counting(&identity, &puts));
    assert_eq!((puts.load(std::sync::atomic::Ordering::SeqCst), &renewed), (2, &attached), "a day on the same blob is put again under the same id, so the hub keeps it");

    let changed = planned(&state, "## Steps\n1. Remove the old endpoint\n");
    let moved = super::blobs::attach(&dir, &board, &super::board::attachments(&[changed], &state), at + super::blobs::REPUT + 3, counting(&identity, &puts));
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 3, "a changed plan is a new blob");
    assert_ne!(moved.items[0].question.as_ref().unwrap().plan.as_ref().unwrap().id, blob.id);
}

#[test]
fn a_blob_the_hub_did_not_take_leaves_the_board_without_its_ref_until_a_later_round_puts_it() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let dir = identity::dir(&state);
    let identity = identity::load(&state).unwrap().unwrap();
    let item = planned(&state, "## Plan\n1. Refund in cents\n");
    let attachments = super::board::attachments(std::slice::from_ref(&item), &state);
    let board = board_of(&[item]);
    let at = now();
    let down = super::blobs::attach(&dir, &board, &attachments, at, |_: &Id, _: &[u8]| Err(super::http::HubError::Transport("connection refused".to_string())));
    assert_eq!(down, board, "the board goes without the plan's ref");
    let up = super::blobs::attach(&dir, &board, &attachments, at + 3, super::blobs::put_with(&identity));
    assert!(up.items[0].question.as_ref().unwrap().plan.is_some(), "the next round puts it and names it");

    let refusing = crate::sh::test_dir("hub-blob-refused");
    let refused = |_: &Id, _: &[u8]| Err(super::http::HubError::Status { status: 404, code: "not-found".to_string() });
    assert_eq!(super::blobs::attach(&refusing, &board, &attachments, at, refused), board);
    let puts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    assert_eq!(super::blobs::attach(&refusing, &board, &attachments, at + 3, counting(&identity, &puts)), board);
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 0, "a hub that refused a blob is not asked again every round");
    let later = super::blobs::attach(&refusing, &board, &attachments, at + super::blobs::REFUSED_WAIT, counting(&identity, &puts));
    assert!(puts.load(std::sync::atomic::Ordering::SeqCst) == 1 && later.items[0].question.as_ref().unwrap().plan.is_some());
}

#[test]
fn a_ready_card_reaches_the_board_as_a_blob_marked_current_while_head_is_the_cards_commit() {
    let hub = open_hub(|_| {});
    let mut browser = member(&hub);
    let state = connected_state(&hub, &mut browser);
    let identity = identity::load(&state).unwrap().unwrap();
    let (sha, later) = ("9f3c2a1e5b7d4c6a8b0e2f4d6c8a0b2e4f6d8c0a", "1111111e5b7d4c6a8b0e2f4d6c8a0b2e4f6d8c0a");
    let mut ready = task(Some("idle"), Some("ready"), 2);
    ready.name = "refunds".to_string();
    ready.place = "shop".to_string();
    ready.git.as_mut().unwrap().head = Some(sha.to_string());
    crate::report::save_card(&state, "refunds@shop", sha, "Refunds now go back in cents.\n\nCheck one on staging.").unwrap();
    let attachments = super::board::attachments(std::slice::from_ref(&ready), &state);
    let board = super::blobs::attach(&identity::dir(&state), &board_of(std::slice::from_ref(&ready)), &attachments, now(), super::blobs::put_with(&identity));
    let card = board.items[0].card.clone().expect("the card's ref is on the board");
    assert_eq!((card.sha.as_str(), card.current), (sha, true));
    let ciphertext = hub.runtime.block_on(browser.blob(&card.blob.id)).unwrap();
    assert_eq!(kebbie_hub_protocol::open_blob(&card.blob, &ciphertext).unwrap(), b"Refunds now go back in cents.\n\nCheck one on staging.");

    ready.git.as_mut().unwrap().head = Some(later.to_string());
    let moved = super::blobs::attach(&identity::dir(&state), &board_of(std::slice::from_ref(&ready)), &super::board::attachments(std::slice::from_ref(&ready), &state), now(), super::blobs::put_with(&identity));
    let card_after = moved.items[0].card.clone().unwrap();
    assert_eq!((card_after.current, &card_after.blob), (false, &card.blob), "a commit after the card marks it not current and reuses its blob");
    let mut plain = ready.clone();
    plain.name = "search".to_string();
    assert!(super::board::attachments(&[plain], &state).is_empty(), "a task without a card or plan has nothing to attach");
}

#[test]
fn the_hubs_date_measures_this_machines_clock_against_it() {
    let hub = TestHub::start();
    let offset = crate::clock::measure(&hub.url, now).unwrap();
    assert!(offset.abs() <= 2, "the same machine's clock reads in step: {offset}");
    let behind = crate::clock::measure(&hub.url, || now() - 23_316).unwrap();
    assert!((23_314..=23_318).contains(&behind), "{behind}");
}

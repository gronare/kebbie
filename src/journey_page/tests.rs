use super::*;

fn step(at: u64, phase: &str, why: Option<&str>) -> Step {
    Step { at, phase: phase.to_string(), why: why.map(str::to_string) }
}

fn journal(steps: Vec<Step>) -> Journal {
    Journal { address: "pay@web".to_string(), steps }
}

#[test]
fn a_step_after_an_end_begins_the_next_task_by_that_name() {
    let trips = trips(&journal(vec![step(10, "starting", None), step(20, "working", None), step(30, "ended", Some("done")), step(40, "queued", None), step(50, "starting", None)]));
    assert_eq!(trips.len(), 2);
    assert_eq!((trips[0].steps.len(), trips[0].ended), (2, Some(30)));
    assert_eq!((trips[1].steps.len(), trips[1].ended), (2, None));
}

#[test]
fn each_phase_lands_on_its_leg_and_rest_after_a_push_is_the_check_after_it() {
    let trip = &trips(&journal(vec![
        step(0, "queued", None), step(10, "starting", None), step(20, "working", None), step(30, "needs-you", Some("question")), step(40, "working", None),
        step(50, "idle", None), step(60, "ready", None), step(70, "pushing", None), step(80, "ci-running", None), step(90, "idle", None), step(100, "ended", Some("done")),
    ]))[0];
    let legs: Vec<(Leg, u64, u64)> = legs(trip, 1000);
    assert_eq!(legs, vec![
        (Leg::Queue, 0, 10), (Leg::Setup, 10, 20), (Leg::Agent, 20, 30), (Leg::You, 30, 40), (Leg::Agent, 40, 50),
        (Leg::Elsewhere, 50, 60), (Leg::PushWait, 60, 80), (Leg::Ci, 80, 90), (Leg::AfterPush, 90, 100),
    ], "ready and pushing join into one wait; idle before the push waits on something else, after it checks the push");
}

#[test]
fn an_open_task_counts_up_to_now() {
    let trip = &trips(&journal(vec![step(10, "starting", None), step(20, "working", None)]))[0];
    assert_eq!(legs(trip, 95).last(), Some(&(Leg::Agent, 20, 95)));
}

#[test]
fn the_page_shows_only_behind_its_token() {
    let state = crate::sh::test_dir("journey-page-token");
    let token = "0123456789abcdef0123456789abcdef";
    assert_eq!(answer("/", token, &state, 0).status, "404 Not Found");
    assert_eq!(answer("/data.json", token, &state, 0).status, "404 Not Found");
    assert_eq!(answer("/ffffffffffffffffffffffffffffffff/", token, &state, 0).status, "404 Not Found");
    assert_eq!(answer(&format!("/{token}/../etc"), token, &state, 0).status, "404 Not Found");
    let page = answer(&format!("/{token}/"), token, &state, 0);
    assert_eq!((page.status, page.kind), ("200 OK", "text/html; charset=utf-8"));
    assert!(page.text().contains("fetch('data.json'"), "the page reads its data next to itself, behind the same token");
    assert_eq!(answer(&format!("/{token}"), token, &state, 0).status, "301 Moved Permanently");
}

#[test]
fn the_data_carries_each_task_in_minutes_from_the_first_step() {
    let state = crate::sh::test_dir("journey-page-data");
    crate::journey::note(&state, "pay@web", 600, "queued", None);
    crate::journey::note(&state, "pay@web", 1200, "starting", None);
    crate::journey::note(&state, "pay@web", 1800, "ci-running", None);
    crate::journey::note(&state, "pay@web", 2400, "ended", Some("done"));
    crate::state::write(&state.join("titles").join("pay@web"), "Pay by card\n").unwrap();
    let data = data(&state, 3000);
    let task = &data["tasks"][0];
    assert_eq!(data["t0"], 600);
    assert_eq!((task["n"].as_str(), task["t"].as_str(), task["r"][0].as_str()), (Some("pay"), Some("Pay by card"), Some("web")));
    assert_eq!((task["c"].as_f64(), task["s"].as_f64(), task["p"].as_f64(), task["e"].as_f64(), task["o"].as_bool()), (Some(0.0), Some(10.0), Some(20.0), Some(30.0), Some(false)));
    assert_eq!(task["g"], json!([[0, 0.0, 10.0], [1, 10.0, 20.0], [6, 20.0, 30.0]]));
    assert_eq!(task["v"].as_array().map(Vec::len), Some(4), "each step and the end is an event");
}

#[test]
fn the_token_is_kept_so_the_link_stays_the_same() {
    let state = crate::sh::test_dir("journey-page-kept-token");
    let first = token(&state).unwrap();
    assert_eq!(first.len(), 32);
    assert_eq!(token(&state).unwrap(), first);
}

#[test]
fn a_link_names_the_host_the_port_and_the_token() {
    assert_eq!(link("192.168.10.11".parse().unwrap(), 7460, "abc"), "http://192.168.10.11:7460/abc/");
    assert_eq!(link("::1".parse().unwrap(), 7461, "abc"), "http://[::1]:7461/abc/");
}

#[test]
fn a_served_page_answers_over_http() {
    let state = crate::sh::test_dir("journey-page-served");
    let (listener, port) = bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0).unwrap();
    let port = if port == 0 { listener.local_addr().unwrap().port() } else { port };
    let token = "0123456789abcdef0123456789abcdef".to_string();
    std::thread::spawn(move || serve(listener, token, state));
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.write_all(b"GET /0123456789abcdef0123456789abcdef/data.json HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut said = String::new();
    stream.read_to_string(&mut said).unwrap();
    assert!(said.starts_with("HTTP/1.1 200 OK\r\n") && said.contains("Content-Type: application/json") && said.contains(r#""tasks":[]"#), "{said}");
}

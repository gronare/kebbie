use std::fs;

use serde_json::{Value, json};

use crate::scenarios::lab::{Lab, commit, git, stderr, stdout};

fn intent(lab: &Lab, task: &str) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(lab.state.join(format!("push-intents/{task}@app"))).ok()?).ok()
}

fn past_the_ceiling(lab: &Lab, task: &str) {
    let mut pushed = intent(lab, task).unwrap_or_else(|| panic!("{task} is in no line: {:?}", lab.to_lead()));
    for clock in ["at", "waited"] {
        if let Some(at) = pushed[clock].as_u64() {
            pushed[clock] = json!(at - 31 * 60);
        }
    }
    fs::write(lab.state.join(format!("push-intents/{task}@app")), pushed.to_string()).unwrap();
}

#[test]
fn pushes_that_wait_for_the_machine_past_the_ceiling_let_the_next_go_and_never_need_a_second_push() {
    let lab = Lab::new("push-line");
    let others = lab.root.join("others");
    git(&lab.root, &["clone", "--quiet", lab.root.join("origin.git").to_str().unwrap(), others.to_str().unwrap()]);
    for task in ["purchase", "swedish", "reports"] {
        let worktree = lab.start(task, &format!("Build {task}"), &[]);
        lab.work(&worktree, &format!("{task}.rb"), &format!("Build {task}"));
        if task != "reports" {
            fs::write(others.join(format!("{task}.rb")), "someone else's\n").unwrap();
            git(&others, &["add", "."]);
        }
    }
    commit(&others, "elsewhere.rb", "Someone else's work", "");
    git(&others, &["push", "--quiet", "origin", "main"]);
    for task in ["purchase", "swedish", "reports"] {
        let pushed = lab.run_as_user(&["-C", lab.app(), "push", task]);
        assert!(pushed.status.success(), "{}\n{}", stdout(&pushed), stderr(&pushed));
    }
    assert_eq!(intent(&lab, "purchase").unwrap()["work"], "conflict");

    lab.agent("purchase", |agent| agent["agent_status"] = json!("working"));
    past_the_ceiling(&lab, "purchase");
    lab.keeper_round();
    assert!(intent(&lab, "purchase").is_some(), "its Claude works, so its push stays in the line: {:?}", lab.to_lead());
    assert_eq!(intent(&lab, "swedish").unwrap()["work"], "conflict", "the next push got its turn: {}", lab.keeper_log());

    let blocked = lab.run_as("swedish@app", &["-C", lab.item("swedish")["path"].as_str().unwrap(), "report", "--state", "blocked", "--next", "nothing", "waits for the simulator the lead hands out"]);
    assert!(blocked.status.success(), "{}\n{}", stdout(&blocked), stderr(&blocked));
    past_the_ceiling(&lab, "swedish");
    lab.keeper_round();
    assert!(intent(&lab, "swedish").is_some(), "its Claude waits for its turn on the machine, so its push stays in the line: {:?}", lab.to_lead());
    let origin = lab.root.join("origin.git");
    assert_eq!(git(&origin, &["log", "-1", "--format=%s", "main"]), "Build reports", "the push that waited behind both went out: {}", lab.keeper_log());
    assert!(!lab.to_lead().iter().any(|text| text.contains("out of the push line")), "{:?}", lab.to_lead());
}

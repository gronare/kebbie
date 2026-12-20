use std::fs;

use crate::scenarios::lab::{Lab, git, stderr, stdout};

const ORIGIN: &str = "ssh://git.example.invalid/app.git";

#[test]
fn a_push_kebbie_runs_from_a_process_that_inherited_a_tasks_session_env_still_goes_out() {
    let lab = Lab::new("task-env-push");
    let origin = lab.root.join("origin.git");
    let gitconfig = lab.root.join("gitconfig");
    fs::write(&gitconfig, format!("{}[url \"{}\"]\n\tinsteadOf = {ORIGIN}\n", fs::read_to_string(&gitconfig).unwrap(), origin.display())).unwrap();
    git(&lab.app, &["remote", "set-url", "origin", ORIGIN]);
    let worktree = lab.start("search", "Add the search page", &[]);
    lab.work(&worktree, "search.rb", "Add the search page");
    let settings: serde_json::Value = serde_json::from_str(&fs::read_to_string(lab.state.join("roles/search@app.settings.json")).unwrap()).unwrap();
    let env: Vec<(String, String)> = settings["env"].as_object().unwrap().iter().map(|(name, value)| (name.clone(), value.as_str().unwrap().to_string())).collect();
    assert!(env.iter().any(|(_, value)| value.contains("kebbie-blocks-push")), "the task's session carries the block: {env:?}");

    let pushed = lab.run_as_user_with(&env, &["-C", lab.app(), "push", "search"]);
    assert!(pushed.status.success(), "{}\n{}", stdout(&pushed), stderr(&pushed));
    assert!(!stderr(&pushed).contains("not allowed"), "{}", stderr(&pushed));
    assert_eq!(git(&origin, &["log", "-1", "--format=%s", "main"]), "Add the search page");
}

#[test]
fn a_keeper_never_starts_with_a_tasks_session_env_and_the_board_starts_it_later() {
    let lab = Lab::new("task-env-keeper");
    let worktree = lab.start("search", "Add the search page", &[]);
    let settings: serde_json::Value = serde_json::from_str(&fs::read_to_string(lab.state.join("roles/search@app.settings.json")).unwrap()).unwrap();
    let env: Vec<(String, String)> = settings["env"].as_object().unwrap().iter().map(|(name, value)| (name.clone(), value.as_str().unwrap().to_string())).collect();
    fs::write(&lab.config, "").unwrap();
    let refused = lab.command().envs(env.iter().map(|(name, value)| (name, value))).current_dir(&worktree).args(["keeper", "--start"]).output().unwrap();
    assert!(!refused.status.success() && stderr(&refused).contains("not started from a task's session"), "{}\n{}", stdout(&refused), stderr(&refused));
    assert!(!lab.keeper_log().contains("started: pid"), "no keeper ran on the task's env: {}", lab.keeper_log());
    let started = lab.run(&["keeper", "--start"]);
    assert!(started.status.success() && stdout(&started).contains("keeper: started"), "{}\n{}", stdout(&started), stderr(&started));
    lab.ok(&["keeper", "--stop"]);
}

use std::fs;

use crate::scenarios::lab::{Lab, git, stdout, stderr};

// A done whose last step, closing the task's Space, fails: the worktree is free, but the Space and its Claude stay on it.
fn done_with_its_space_left(lab: &Lab) {
    let worktree = lab.start("search", "Add the search page", &["--recipe", "small-fix: one page"]);
    assert_eq!(worktree, lab.worktree(1));
    lab.work(&worktree, "search.rb", "Add the search page");
    git(&lab.app, &["push", "--quiet", "origin", "search:main"]);
    fs::write(lab.root.join("close.fails"), "").unwrap();
    let done = lab.run(&["-C", lab.app(), "done", "search"]);
    assert!(done.status.success(), "{}\n{}", stdout(&done), stderr(&done));
    assert!(stdout(&done).contains("could not be closed"), "{}", stdout(&done));
    fs::remove_file(lab.root.join("close.fails")).unwrap();
    assert!(lab.root.join("workspaces/search.json").exists() && lab.root.join("agents/search.json").exists(), "the Space and its Claude are left on the free worktree");
}

#[test]
fn a_new_task_takes_the_free_worktree_a_done_task_left_its_space_on_and_closes_that_space() {
    let lab = Lab::new("left-space-start");
    done_with_its_space_left(&lab);
    let worktree = lab.start("billing", "Add billing", &["--recipe", "small-fix: one page"]);
    assert_eq!(worktree, lab.worktree(1), "the free worktree is taken, not skipped for a new one");
    assert!(!lab.worktree(2).exists(), "no new worktree is made");
    assert!(lab.herdr_calls().iter().any(|call| call[..2] == ["workspace", "close"] && call[2] == "w_search"), "the done task's Space is closed");
    assert!(!lab.root.join("workspaces/search.json").exists());
}

#[test]
fn closing_a_done_task_again_closes_the_space_it_left() {
    let lab = Lab::new("left-space-done");
    done_with_its_space_left(&lab);
    let again = lab.run(&["-C", lab.app(), "done", "search"]);
    assert!(again.status.success() && stdout(&again).contains("Closed already"), "{}\n{}", stdout(&again), stderr(&again));
    assert!(!lab.root.join("workspaces/search.json").exists(), "its Space is closed: {:?}", lab.herdr_calls());
}

#[test]
fn the_keeper_closes_a_space_a_done_task_left_on_a_free_worktree() {
    let lab = Lab::new("left-space-keeper");
    done_with_its_space_left(&lab);
    lab.keeper_round();
    assert!(!lab.root.join("workspaces/search.json").exists(), "its Space is closed: {}", lab.keeper_log());
}

// What the role and skill texts tell an agent in the situations real sign-off cards showed; each test names its situation, and the texts are read as the agent gets them.
use std::fs;
use std::path::Path;

use crate::config::{AlsoNoticed, Source};
use crate::peers::{fill, noticed_section, steps_section};

fn file(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap_or_default()
}

fn task_role() -> String {
    let template = file("roles/task.md");
    let noticed = noticed_section(AlsoNoticed::Backlog, true, "/bin/kebbie");
    let steps = steps_section(true, false, "/bin/kebbie");
    fill(&template, &[("kebbie", "/bin/kebbie"), ("noticed", &noticed), ("steps", &steps)])
}

fn lead_role() -> String {
    crate::lead::role_text_with(&file("roles/lead.md"), "kebbie", &[Source::Vault], true, crate::lead::FaultRoles { propose: true, ..Default::default() }, "English")
}

fn lead_page(page: &str) -> String {
    file(&format!("skills/lead/{page}"))
}

fn playbook(page: &str) -> String {
    file(&format!("skills/playbook/{page}"))
}

fn investigator() -> String {
    file("skills/investigate/SKILL.md")
}

fn section<'a>(text: &'a str, heading: &str) -> &'a str {
    let Some(start) = text.find(heading) else { return "" };
    let rest = &text[start + heading.len()..];
    &rest[..rest.find("\n## ").unwrap_or(rest.len())]
}

fn says(text: &str, needed: &[&str], situation: &str) {
    for phrase in needed {
        assert!(text.contains(phrase), "{situation}: the text never says {phrase:?}");
    }
}

#[test]
fn a_plan_step_that_needs_what_the_code_lacks_stops_and_is_raised_as_an_obstacle_with_every_way_listed() {
    let role = task_role();
    let questions = section(&role, "## Questions");
    says(questions, &["**obstacle**", "a precondition the work needs is missing", "only by a workaround", "Stop the work it blocks", "/bin/kebbie obstacle --on \"<the work it blocks>\" \"", "each way you see, the workaround among them", "go on with work it does not touch", "`--state blocked`", "kebbie:playbook"], "a planned step reads a field the index does not store");
    says(&playbook("OBSTACLE.md"), &["Done when", "file:line", "what you read to know it", "workaround", "the decision"], "the task writes the obstacle so the investigator decides without asking back");
    let rules = section(&role, "## Rules");
    assert!(rules.contains("the decision on an obstacle you raised (`[from kebbie]`, or the lead's)"), "the decision on an obstacle is the call the task follows, not information to weigh");
    assert!(!questions.contains("tell lead \"obstacle:"), "an obstacle is raised as kebbie's state, not as a message the lead may miss");
}

#[test]
fn a_part_of_an_approved_plan_that_cannot_be_built_is_a_revision_told_with_its_reason_and_asked_before_the_build() {
    let role = task_role();
    says(section(&role, "## Questions"), &["Your plan is living", "plan, build, finding, revised plan", "/bin/kebbie tell lead \"plan: ", "because", "changes what the user gets", "before you build"], "a planned step was dropped and only confirmed on the card");
    says(&playbook("PLAN.md"), &["revision", "reason", "the lead", "kebbie ask", "make the change easy, then make the easy change"], "the plan page carries the loop");
}

#[test]
fn a_trade_off_that_is_the_users_is_asked_before_building_and_never_left_on_the_card_to_confirm() {
    let role = task_role();
    says(section(&role, "## Questions"), &["before you build the part it decides"], "decisions to confirm on a card were trade-offs settled for the user");
    let card = section(&role, "## Reports");
    let card = &card[card.find("`--card <file>`").expect("the reports name the card")..];
    let card = &card[..card.find("\n- ").unwrap_or(card.len())];
    assert!(!card.to_lowercase().contains("confirm"), "the card's description invites lines for the user to confirm: {card}");
    says(card, &["**Built**", "**Decisions**", "**Also noticed**"], "the card's sections");
}

#[test]
fn a_check_the_task_cannot_run_is_an_obstacle_and_a_check_only_the_user_can_make_is_asked_on_its_own() {
    let role = task_role();
    says(section(&role, "## Questions"), &["a check you cannot run"], "the device was locked and the check went into --next");
    says(section(&role, "## Reports"), &["A check only the user can make", "/bin/kebbie ask", "never folded into a ready report"], "--next said check this, then push");
}

#[test]
fn a_red_test_is_never_called_pre_existing_without_its_cause_found() {
    let role = task_role();
    says(section(&role, "## Reports"), &["A red test", "find its cause", "pre-existing", "an obstacle", "before you report ready"], "eight reports called a red test already there");
    says(&playbook("CARD.md"), &["the latest test run on this code is green, or its red is an obstacle you raised"], "the card is written only once nothing waits");
}

#[test]
fn something_on_the_tasks_own_path_is_an_obstacle_and_not_an_also_noticed_line() {
    let role = task_role();
    says(section(&role, "## What you notice outside your task"), &["on your own path is an obstacle"], "half the Also noticed lines lay on the task's own path");
    says(section(&role, "## Questions"), &["outside what the task delivers"], "the sorting by three questions");
}

#[test]
fn a_finding_seen_in_another_task_is_added_to_its_item_and_the_lead_raises_it_once_as_its_own_problem() {
    let role = task_role();
    says(section(&role, "## What you notice outside your task"), &["search the backlog for it first", "add this task to its Source"], "the same failing suite was filed four ways");
    says(&file("skills/write-backlog-item/SKILL.md"), &["Search first", "One item per problem"], "the backlog skill searches before it files");
    says(&lead_page("TASKS.md"), &["seen in a second task", "its own problem", "once", "found twice"], "the lead heard about it once and two tasks skipped it");
    says(section(&role, "## What you notice outside your task"), &["Found by tasks", "/bin/kebbie found", "(found:<id>)", "counts as found again"], "a repeat counts on its item instead of filing a second one");
    says(&playbook("CARD.md"), &["(found:<id>)", "kebbie found"], "the card's Also noticed lines link to their item");
    says(&investigator(), &["seen before", "root cause"], "a recurring obstacle gets a task for its cause");
}

#[test]
fn an_obstacle_goes_to_the_investigator_and_the_lead_never_picks_a_way_from_memory() {
    let tasks = lead_page("TASKS.md");
    let obstacles = section(&tasks, "## Obstacles");
    says(obstacles, &["kebbie obstacle", "obstacle · investigating", "its investigator", "investigate.profile", "not a question of method", "from memory", "kebbie obstacles decide", "kebbie recipe"], "an obstacle reached the lead as a question");
    says(&playbook("OBSTACLE.md"), &["`workaround`", "`subtask`", "`task`", "`ask`", "kebbie files the real fix", "ahead of the subtask the task's commits go to now", "queues the task", "asks the user on the board", "kebbie:investigate", "subagent", "effort", "kebbie obstacles decide"], "kebbie carries out each decision, and the lead the ones that reach it");
    says(obstacles, &["An obstacle is not a question of method"], "the method rule names its exception");
}

#[test]
fn the_investigator_decides_in_line_with_the_goal_and_the_codes_quality_with_its_sources() {
    let skill = investigator();
    assert!(skill.starts_with("---\nname: investigate\n"), "the lead's subagent runs it by name");
    says(&skill, &["the task's goal", "make the change easy, then make the easy change", "refactor", "context", "search", "official documentation", "`workaround`", "`subtask`", "`task`", "`ask`", "what will replace it", "one preparatory subtask", "sends the next commits to it until the task marks it done", "recommend", "reason:", "plan:"], "the investigator chooses among the four with its sources");
    assert!(!skill.contains("read-only") && !skill.contains("allowlist"), "the investigator has the tools every agent has");
}

#[test]
fn a_review_finding_about_scope_or_intent_is_resolved_through_the_investigator_and_only_the_uncertain_reaches_the_user() {
    says(section(&lead_page("TASKS.md"), "## Review and findings"), &["scope or intent", "`confirm:`, `scope:` and `gap:` lines", "to its investigator itself", "only the investigator's `ask` reaches the user", "Bugs, broken rules"], "a confirm finding whose answer was in the task's note went to the user");
    let review = file("skills/review/SKILL.md");
    says(&review, &["resolved", "investigat", "`scope:`", "`gap:`", "Also noticed line", "A bug or a broken rule never takes a mark"], "the reviewer marks what the task cannot settle, and checks the card's Also noticed lines");
    for finding in ["confirm: src/links.rs:12 — drops the link", "scope: src/view.rs:88 — renames the export", "**gap:** src/push.rs:40 — only a real iPhone shows it"] {
        assert!(crate::review::confirmation(finding).is_some(), "{finding} goes to the investigator");
    }
    assert!(crate::review::confirmation("src/pay.rs:41 — the refund is booked twice").is_none(), "a bug goes to the task");
}

#[test]
fn the_card_records_who_decided_and_keeps_a_reversed_decision_with_the_one_that_replaced_it() {
    let card = playbook("CARD.md");
    says(&card, &["\nBuilt:\n", "\nDecisions:\n", "\nAlso noticed:\n", "`you`", "`lead`", "`task`", "`investigator`", "replaced", "no commit or subtask counts", "outside the task", "English", "vault's language"], "a card rewritten between reports turned a decision without trace");
    assert!(!card.to_lowercase().contains("confirm:"), "a card has no confirm part");
}

#[test]
fn work_done_outside_the_repo_shows_under_built() {
    says(&playbook("CARD.md"), &["outside the repo"], "an ops task with no commits, and a site down for an hour, sat under Confirm");
}

#[test]
fn the_playbook_points_each_branch_at_its_page() {
    let skill = playbook("SKILL.md");
    let description = skill.lines().find(|line| line.starts_with("description:")).unwrap_or_default();
    says(description, &["obstacle", "plan changes", "builds a mockup", "sign-off card"], "the playbook's description triggers the task's branches");
    says(&skill, &["OBSTACLE.md", "PLAN.md", "MOCK.md", "CARD.md"], "the playbook links its pages");
}

#[test]
fn a_mock_of_six_screens_says_on_each_what_to_judge_and_its_question_names_them_in_order() {
    let situation = "a six-screen mock the user found hard to follow, not knowing what to look at on each view";
    says(&playbook("MOCK.md"), &["each screen", "guide line", "what the screen shows and what to judge there", "set apart from the mocked interface", "`<n> of <total>`", "in that order", "the context names the screens in order", "Done when every screen shows its guide line"], situation);
    let mockup = playbook("SKILL.md").lines().find(|line| line.trim_start().starts_with("1. **Mockup.**")).unwrap_or_default().to_string();
    says(&mockup, &["by [MOCK.md](MOCK.md)", "what to judge there", "its screens in order"], situation);
    says(&task_role(), &["page MOCK.md"], situation);
    says(&file("skills/write-question/SKILL.md"), &["named screen by screen in the context, in the order he steps through them"], situation);
}

#[test]
fn a_fault_the_user_points_out_gets_its_cause_taken_and_told_before_any_hand_repair() {
    let page = lead_page("KEBBIE.md");
    let first = section(&page, "## Something wrong in kebbie or another tool").trim().lines().next().unwrap_or_default().to_string();
    let (cause, stopgap) = (first.find("take the cause").unwrap_or(usize::MAX), first.find("set the one case right").unwrap_or(0));
    assert!(cause < stopgap, "the cause comes before the hand repair: {first}");
    says(&first, &["open your reply with the fix", "stopgap", crate::lead_hands::ASKED], "the user points out a fault");
}

#[test]
fn away_mode_investigates_obstacles_as_ever_and_only_a_question_waits() {
    says(section(&lead_page("KEBBIE.md"), "## Away mode"), &["obstacle", "investigat", "`ask`", "kept"], "the user away");
}

#[test]
fn the_answer_block_the_investigator_is_taught_is_the_one_kebbie_parses() {
    let skill = investigator();
    let block = &skill[skill.find("```\ndecision:").expect("the skill shows its answer block") + 4..];
    let block = &block[..block.find("```").unwrap()];
    let keys: Vec<&str> = block.lines().filter_map(|line| line.split_once(':').map(|(key, _)| key.trim())).collect();
    assert_eq!(keys, ["decision", "reason", "plan", "replaced by", "subtask", "task", "repo", "prompt", "standing", "fold", "question", "option", "recommend"], "every field kebbie reads, in the skill's order");
    let filled = "decision: task\nreason: another repo owns the index (notes/src/index.py:88)\nplan: the lint waits\ntask: index-frontmatter\nrepo: notes\nprompt: Store each note's frontmatter in the index";
    let parsed = crate::obstacle::parse(filled).expect("a filled block parses");
    assert_eq!((parsed.task.as_deref(), parsed.repo.as_deref()), (Some("index-frontmatter"), Some("notes")));
    says(&skill, &["Use when kebbie or the lead runs you", "kebbie records it as the investigator's", "kebbie obstacles <task> --json", "kebbie found", "kebbie files the real fix"], "the investigator is kebbie's own agent");
}

#[test]
fn a_decision_kebbie_sends_is_the_tasks_to_follow_and_the_same_obstacle_raised_again_is_not_investigated_twice() {
    let page = playbook("OBSTACLE.md");
    says(&page, &["comes from kebbie", "kebbie adds it, sends your next commits to it and tells you its id", "decided before is your decision", "without a second investigation", "a task's third, asks the user whether the plan holds"], "a task kept raising the same obstacle until it got the answer it wanted");
}

#[test]
fn the_cards_the_playbook_teaches_are_the_cards_kebbie_takes_and_the_confirm_parts_real_cards_carried_are_refused() {
    let page = playbook("CARD.md");
    let example = &page[page.find("```\n**").expect("the card page shows an example") + 4..];
    let example = &example[..example.find("```").unwrap()];
    let parsed = crate::card::parse(example).expect("kebbie takes the playbook's own example");
    assert_eq!((parsed.built.len(), parsed.decisions.len(), parsed.noticed.len()), (1, 2, 1));
    says(&page, &["kebbie backlog --search", "--red-cause", "A line no record backs shows as `task`", "never pasted in", "refuses a card with any part beyond the three"], "ten tasks rewrote their cards and eight went ready over a red test");
    for (card, situation) in [
        ("**Local clippy now checks with the same Rust as CI.**\n\nBuilt:\n- `rust-toolchain.toml` pins Rust 1.99.1.\n\nConfirm:\n- Upgrading Rust is now a manual one-line change.\n\nSide effect: rustup updated itself.\n", "a Confirm part under Built"),
        ("**The installed app starts without the blink.**\n\nBuilt:\n- **Now:** a new worker leaves the page alone.\n- **Please confirm:** reloading a stale app when it goes out of sight.\n", "a confirm lead-in inside a Built line"),
        ("**Ett vägrat namnserverbyte syns nu på zonsidan.**\n\nBuilt:\n- Banderollen visas.\n\n**Att bekräfta:** knappen finns kvar efter en vägran.\n", "a Swedish confirm part"),
    ] {
        assert!(crate::card::parse(card).unwrap_err().contains("asks the user to confirm"), "{situation}");
    }
    says(&task_role(), &["--red-cause", "/bin/kebbie backlog --search", "stop working around it", "as `(task)`", "never the question and its answer"], "the task role carries the card's rules");
}

#[test]
fn the_push_summary_and_the_decision_lines_are_written_for_a_reader_without_context_in_the_vaults_language() {
    let summary = file("skills/write-push-summary/SKILL.md");
    says(&summary, &["no context", "vault's language", "concrete example", "A test is not proof for him", "Leaden kallar tasks vid titeln, inte grennamnet"], "a card read \"Bevis: ett test visar en tasks meddelande nå leaden\" and left the user asking which title, where");
    let example = &summary[summary.find("```\n**").expect("the skill shows the approved card") + 4..];
    let parsed = crate::card::parse(&example[..example.find("```").unwrap()]).expect("kebbie takes the skill's example");
    assert_eq!((parsed.built.len(), parsed.decisions.len()), (1, 1));
    let decision = file("skills/write-decision-line/SKILL.md");
    says(&decision, &["would weigh", "mechanics", "the decision it settled", "never the question and his answer pasted in"], "a card listed internal mechanics and pasted the user's answer with the whole English question");
    says(&crate::peers::steps_section(true, false, "/bin/kebbie"), &["vault's language", "never by a file, a path or a word from the code", "do not repeat the title"], "subtask titles read \"Roles/lead.md task titles\"");
}

#[test]
fn a_task_builds_and_tests_in_sweeps_with_one_verifying_run_per_part() {
    let situation = "a task built once per fixed error and held the build slot while the other tasks waited";
    says(&file("skills/work-rules/SKILL.md"), &["Build and test in **sweeps**", "fix them all, then run once more to verify", "Each part's last commit gets that verifying run"], situation);
    says(&file("skills/playbook/PLAN.md"), &["in sweeps by [work-rules](../work-rules/SKILL.md) rule 5", "that verifying run on its last commit is green"], situation);
    says(&task_role(), &["Build each part in sweeps", "fix every error one run lists, then run once more to verify"], situation);
    says(section(&file("skills/work-rules/CUT.md"), "## Check the branch"), &["the sha of each part's last commit", "judged by its diff"], "the branch check asked for a green run at every commit's sha");
}

#[test]
fn a_clean_rebase_keeps_the_part_ends_runs_in_the_rules_a_task_and_its_reviewer_read() {
    let situation = "a push rebase sent every part end of a seven-part task back for an hour of test runs";
    says(&file("skills/work-rules/SKILL.md"), &["A clean rebase keeps those runs for every part end but the branch's last"], situation);
    says(section(&file("skills/work-rules/CUT.md"), "## Check the branch"), &["a clean rebase keeps for every part end but the branch's last"], situation);
}

#[test]
fn a_task_cuts_its_work_into_whole_changes_that_each_go_out_alone_and_checks_its_branch_before_ready() {
    let rules = file("skills/work-rules/SKILL.md");
    says(&rules, &["5. **Green alone.**", "6. **Safe to deploy alone.**", "7. **Easy first, risky last.**", "8. **Written for its own commit.**", "9. **Stands on its own.**", "[CUT.md](CUT.md)", "by the task itself before it reports ready", "rules 1, 2 and 5 to 9"], "a task finished as commits that only worked together");
    says(&rules, &["With subtasks off, the commits alone carry the cut"], "a repo with task.steps off");
    let cut = file("skills/work-rules/CUT.md");
    says(section(&cut, "## Plan the cut"), &["Done when", "a data migration, a merge of identities, a deletion", "expand, migrate and contract", "With subtasks on", "With them off"], "the cut is planned before the first line of code");
    says(section(&cut, "## Check the branch"), &["(rule 5)", "(rule 2)", "(rules 1 and 8)", "(rule 6)", "(rule 7)", "(rule 9)", "Done when each commit has a verdict on each question and the branch a verdict on its shape", "kebbie order move"], "the branch is judged commit by commit and as a whole");
    says(section(&cut, "## Worked example: anonymous tracking"), &["five commits", "1. **Move the tracking code**", "5. **Record anonymous page views**", "What a re-cut like this costs"], "the example shows a re-cut");
    says(section(&cut, "## Sources"), &["KentBeck/status/250733358307500032", "preparatory-refactoring-example", "ParallelChange", "DarkLaunching", "feature-toggles"], "the method is grounded");
}

#[test]
fn a_task_cuts_its_history_for_the_reader_and_never_one_commit_per_planned_step() {
    let situation = "a task wrote 13 commits for 4 Markdown files, one per planned subtask, and the rules check passed each commit alone";
    let rules = file("skills/work-rules/SKILL.md");
    says(&rules, &["Cut it for that **reader**", "The cut is a judgment, never a count", "2. **One whole change per commit.**", "touches a file again for the same purpose", "Subtasks are for planning; commits follow the change", "the plan's grain is never the history's", "list the subtasks again to match", "Size is not the measure", "earns its place when it stands on its own", "the branch's **shape**", "the commits to fold and the commit they fold into", "A split is asked only of a commit that carries two unrelated changes"], situation);
    let cut = file("skills/work-rules/CUT.md");
    says(section(&cut, "## Plan the cut"), &["never a step of building one", "a line is never cut to match a subtask"], situation);
    says(section(&cut, "## Check the branch"), &["read the branch as a whole", "several commits fragment one change", "a later commit moves, renames, fixes or undoes", "touched again and again for one purpose", "out of proportion to the change"], situation);
    says(section(&cut, "## What a whole change looks like"), &["one commit per guide", "A fix and its test: one commit."], situation);
    says(&steps_section(true, false, "/bin/kebbie"), &["Subtasks are for planning and commits follow the change", "never cut a coherent change to match the list", "list the subtasks again to match"], situation);
    for text in [&rules, &cut, &steps_section(true, false, "/bin/kebbie")] {
        for procedure in ["small increments", "one or more small commits", "Each commit is an **increment**", "One logical change per commit", "Done when each commit has a verdict on each question."] {
            assert!(!text.contains(procedure), "{situation}: the text reads as a procedure again: {procedure:?}");
        }
    }
}

#[test]
fn the_rules_check_and_the_reviewer_judge_the_branchs_shape_and_never_split_a_coherent_change() {
    let situation = "two reviews passed a guide revised in five commits and asked for a rake task to be split in five, judging each commit alone";
    says(section(&file("skills/review/SKILL.md"), "## Steps"), &["read the branch as a whole for its **shape**", "commits that fragment one change", "a later commit that moves, renames, fixes or undoes", "one file touched again and again for one purpose", "out of proportion to the change", "names the commits to fold and the commit they fold into", "how the shape hurts the reader", "Ask for a split only where one commit carries two unrelated changes", "the branch a verdict on its shape"], situation);
    says(&file("skills/review/SKILL.md"), &["fold both into a1b2c3d; rule 2 (One whole change per commit)", "and the branch's shape again, in step 5"], situation);
    let rules = crate::rules_check::brief("billing@app", Path::new("/w"), "origin/main", "abc", "", "kebbie:work-rules", Path::new("/kebbie/skills/work-rules/SKILL.md"), None, None);
    says(&rules, &["check every commit against each of its rules, then the branch as a whole for its shape", "each commit to fold and the commit they fold into", "ask for a split only where one commit carries two unrelated changes"], situation);
    says(&lead_page("TASKS.md"), &["until every commit, and the branch's shape, has a verdict"], situation);
}

#[test]
fn the_lead_files_one_item_per_finding_and_asks_the_user_only_questions_of_intent() {
    let skill = file("skills/write-backlog-item/SKILL.md");
    says(&skill, &["**One item per problem.**", "one item each", "**Open questions hold intent only.**", "A question of method", "is never one of them", "write the call with its reason into the item", "only what only the user can answer"], "the lead bundled a night's findings on one card with ten questions, half of them method");
    says(section(&skill, "## Steps"), &["a question of intent becomes an open question", "a question of method you settle"], "research turned every unknown into a question for the user");
    says(section(&skill, "## As kebbie's writer, and the lead's review"), &["settles each question of method itself", "splits a draft that holds several problems"], "the lead's review of a draft keeps method questions");
    let lead = lead_role();
    let own = lead.split("- **A finding of your own**").nth(1).and_then(|rest| rest.split("\n- **").next()).unwrap_or_default();
    says(own, &["by the skill `kebbie:write-backlog-item`", "one item per finding"], "the lead's own findings reached the user as method questions on one card");
    let noticed = section(&lead_page("TASKS.md"), "## Also noticed").to_string();
    says(&noticed, &["one item per line", "only its questions of intent"], "a not-filed line was filed with method questions");
    let intake = lead_page("BACKLOG.md");
    says(&intake, &["files one item per problem", "only questions of intent", "settle a question of method yourself"], "taking in an idea put what the lead could not settle under Open questions");
    assert!(!intake.contains("what you could not settle under its Open questions"), "the intake still sends everything unsettled to the user");
}

#[test]
fn a_task_answering_review_findings_writes_the_failing_test_and_runs_the_whole_suite_on_head() {
    says(&task_role(), &["**Answering review findings.**", "write the test that fails on the finding before the fix", "The last step before ready after findings is the whole suite on HEAD"], "a task pasted the fix a finding proposed and reported ready on the related tests alone");
}

#[test]
fn a_task_runs_a_test_command_with_no_pipe_after_it_and_echoes_its_exit() {
    says(&task_role(), &["Run a test command without a pipe after it, so its own exit ends the line", "print the exit right after it"], "a task piped its test run into tail and kebbie read the pipe's exit as the run's");
}

#[test]
fn a_task_names_its_check_after_the_push_and_the_users_with_its_ready_report() {
    says(&task_role(), &["`--after-push \"<what you verify>\"`, with `ready`", "`--verify-after-push \"<what the user checks, and where>\"`, with `ready`", "so `--next` stays \"push\""], "a task folded its check after the push into --next and the push waited on it");
}

#[test]
fn the_lead_registers_each_promise_it_makes_with_kebbie_promise() {
    says(&lead_role(), &["**Your promises**", "register it in the same turn with `kebbie promise \"<what you will do>\"`", "Never keep it only in this chat or in a running vault note"], "the lead promised to set the lint command once a task landed and forgot it after a restart");
}

#[test]
fn the_lead_queues_work_behind_another_task_with_start_after_and_a_reason() {
    says(&lead_page("TASKS.md"), &["## Work that must wait for another task", "--after <task[@repo]> --why \"<what it builds on>\"", "kebbie holds the order and never you"], "the lead held a start in its head until the task it built on landed");
}

#[test]
fn the_lead_takes_a_red_ci_a_task_inherited_and_waits_out_as_a_notice() {
    says(&lead_page("PUSH.md"), &["red CI a task inherited and waits out while the task that made it fixes it", "a red on main that no open task made"], "the lead was asked to act on every task that inherited red CI from the push that made it");
}

#[test]
fn a_probe_on_the_users_other_machine_runs_under_a_short_limit_is_cleaned_up_and_a_dead_route_becomes_an_obstacle() {
    let situation = "a task drove Safari on a simulator on the user's Mac, which hung at full CPU with nothing on screen, then tried the same route again";
    let role = task_role();
    says(&role, &["a run on another machine with `/bin/kebbie run --on`", "read the skill `kebbie:playbook`'s page PROBES.md before you run one", "a probe route that gave no measurement after one try"], situation);
    let probes = playbook("PROBES.md");
    let remote = section(&probes, "## A probe on another machine");
    says(remote, &["`kebbie run` sets no time limit", "timeout -k 20 120 kebbie run --on", "at once rather than wait out its limit", "nothing it started is still running there", "ps -Ao pid,pcpu,comm -r", "a booted simulator", "a machine the user works at", "the user's yes", "One honest try", "an obstacle", "the app installed", "the account signed in", "kebbie ask --verify", "Done when"], situation);
    assert!(playbook("SKILL.md").contains("with a probe, on this machine or another"), "{situation}: the playbook's pointer names a probe on another machine");
    says(&file("docs/how-to/run-a-command-on-another-machine.md"), &["`kebbie run` sets no time limit"], situation);
}

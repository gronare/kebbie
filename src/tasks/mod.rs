mod accept;
mod agent_worktrees;
mod after;
mod approval;
mod blocked;
mod finish;
mod follow;
mod held;
mod history;
mod intent;
mod landed;
mod left_spaces;
mod leftovers;
mod launch;
mod line;
mod order;
mod overlap;
mod park;
mod permitted;
mod plan;
mod promise;
mod pool;
mod push;
mod push_steps;
mod red_ci;
pub(crate) mod rollout;
mod stage;
mod started;
mod stopped;
pub(crate) mod unblocked;
mod lead_wait;
mod waiting;
#[cfg(test)]
pub(crate) mod test_support;

pub(crate) use accept::{Unaccepted, accept, accept_subtask_from_device, accept_required, accepted_in, unaccepted_at, last_accepted_through, listing_at as accepted_listing_at, open_commits_at, rest_base, shown as accepted_shown};
pub(crate) use overlap::names_files as prompt_names_files;
pub(crate) use after::{EVERY as AFTER_EVERY, out_but_for_a_check, Asked as QueueAsked, and_list, after as after_command, at as start_at, drop as drop_wait, now as start_now, queue_as, queued_addresses, queued_named, recipe_in as queued_recipe, refuse_queued_name, notes_line as queued_notes_line, Shown as WaitShown, shown as waits_shown, tick as after_tick};
#[cfg(test)]
pub(crate) use approval::{approval_by, approval_holds};
pub(crate) use launch::{task_tmp, task_tmp_root, tmp_export};
pub(crate) use accept::commit_codes;
#[cfg(test)]
pub(crate) use accept::open_commits;
pub(crate) use approval::{ApprovedBy, approve, approved_at, awaits_check, fingerprint_at, record_approval, rules_check, rules_check_subject, rules_check_task, same_code, same_commits};
pub(crate) use crate::agent::{Started, wait_for_prompt};
pub(crate) use finish::{FORCE, done, done_discarding, done_landed, drop, drop_routine_ok, reset};
pub(crate) use follow::{follow, follows, tick as follow_tick, toggle as toggle_follow};
pub(crate) use history::{Commit, commits, draft_squash_message, reword, squash};
pub(crate) use intent::{By as PushBy, Held as PushHeld, Pending as PendingPush, Work as PushWork, after_red_ci, left as push_left, left_count as push_left_count, REPUSHES, pending as pending_push, pending_in as pending_push_in};
pub(crate) use left_spaces::{EVERY as LEFT_SPACES_EVERY, tick as left_spaces_tick};
pub(crate) use leftovers::{EVERY as LEFTOVERS_EVERY, tick as leftovers_tick};
pub(crate) use line::{complete as complete_pushes, heads as push_heads};
pub(crate) use permitted::{spent as push_spent, tick as push_permitted};
pub(crate) use stopped::{Stopped as StoppedPush, load as push_stopped};
pub(crate) use park::{all as parked_all, Parked, UNPARKED, load as park_of, morning_in as park_morning_in, park, park_address, unpark, unpark_address, until as park_until};
pub(crate) use landed::{AfterCancel, EVERY as LANDED_EVERY, after_cancel, branch_runs, made_nothing, passed_later, Unsure as LandedUnsure, mark as landed_mark, tick as landed_tick, tick_cli as landed_tick_cli};
pub(crate) use red_ci::{dismiss as dismiss_ci, dismissed as ci_dismissed, dismissed_in as ci_dismissed_in, outside as ci_outside, outside_reason as ci_outside_reason, over as red_ci_over};
pub(crate) use launch::{Begun, Session, Start, awaits_first_prompt, begin, codex_restart_refusal, task_resume_args, bypasses, follow_clear_in, latest_transcript, mark_awaits_prompt, new_session_id, not_the_tasks_session, on_profile, own_start_mode, plan_dir, speaks_for, kebbie_prompts, profile_of, cluster_at, record_session, recorded_agent, recorded_session_id, start, task_at, task_role_now, transcript};
pub(crate) use plan::{Asked as SubtasksAsked, add_preparatory, investigator_added, noted_after as subtasks_noted_after, seen_in as subtasks_seen_in, subtasks};
#[cfg(test)]
pub(crate) use plan::{run_of, Added as SubtaskAdded, Commit as SubtaskCommit, ordered};
#[cfg(test)]
pub(crate) fn rollout_run(order: &[Placed], stages: &[kebbie_hub_protocol::Stage]) -> Option<plan::Run> {
    plan::run_in(order, stages, None)
}
pub(crate) use plan::{Placed, Subtask, Subtasks, State as SubtaskState, order_json, pushable_json, subtasks_json, tests_word, Tips as SubtaskTips, read_at as subtasks_read, shown_at as subtasks_shown_at, for_path as subtasks_for, subtasks_in, mark as subtask_mark, word as subtask_word};
#[cfg(test)]
pub(crate) use plan::{done_at as subtasks_done_at, list_at as subtasks_list_at};
pub(crate) use order::{Asked as OrderAsked, command as order};
pub(crate) use rollout::command as stages;
pub(crate) use pool::{Slot, bytes_in, clean_build_output, find_task, list, move_work, slots, task_of, task_slots};
pub(crate) use push_steps::watched as push_watched;
#[cfg(test)]
pub(crate) use push_steps::step as push_step;
pub(crate) use push::{DevicePush, after_ci, for_by as push_for, given as push_given, cancel as cancel_push, land, ordinal, place_in_line, push, push_as, push_offers, rebase, tidy};
pub(crate) use stage::{WAIT_CEILING as STAGE_WAIT, stage, staged, tick as stage_tick, unstage};
pub(crate) use started::{link, started_items, started_links};
pub(crate) use promise::{EVERY as PROMISES_EVERY, command as promise, first_prompt_line as promises_first_line, FIRST_LINE_KEEPS as PROMISES_KEEP, list as promises, overdue_line as promises_overdue_line, overdue_now as promises_overdue, tick as promises_tick};
#[cfg(test)]
pub(crate) use waiting::save_for_test as waiting_save_for_test;
pub(crate) use lead_wait::lead_knows;
pub(crate) use blocked::{EVERY as BLOCKED_EVERY, tick as blocked_tick};
#[cfg(test)]
pub(crate) use intent::First as PushFirst;
#[cfg(test)]
pub(crate) use blocked::WAIT as BLOCKED_WAIT;
pub(crate) use waiting::{WaitsOn, command as wait, mark as mark_waits, own as own_wait, kebbie_ends as kebbie_ends_wait, tick as waiting_tick};

use std::path::Path;

// The task closed as done does it, without its herdr Space, for a test with no herdr.
#[cfg(test)]
pub(crate) fn finish_for_test(repo: &Path, task: &str) -> Result<String> {
    let slot = find_task(repo, Some(task), repo)?;
    let upstream = crate::repo::default_branch(repo)?;
    finish::finish(repo, &slot, &upstream, &crate::lead::state_dir()?, None).map(|done| done.to_string())
}

use crate::repo::{git, git_writing, name_of};
use crate::sh::Result;

// The task's commits not yet on the default branch, oldest first, by sha.
pub(crate) fn open_commits_of(path: &Path, upstream: &str) -> Result<Vec<String>> {
    Ok(accept::open_commits(path, upstream)?.into_iter().map(|open| open.sha).collect())
}

// Task names are ASCII for git and herdr, so a letter with a diacritic becomes its base letter instead of a gap.
pub fn ascii_fold(text: &str) -> String {
    text.chars().map(|character| match character {
        'å' | 'ä' | 'à' | 'á' | 'â' | 'ã' => "a".to_string(),
        'Å' | 'Ä' | 'À' | 'Á' | 'Â' | 'Ã' => "A".to_string(),
        'ö' | 'ø' | 'ò' | 'ó' | 'ô' | 'õ' => "o".to_string(),
        'Ö' | 'Ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' => "O".to_string(),
        'é' | 'è' | 'ê' | 'ë' => "e".to_string(),
        'É' | 'È' | 'Ê' | 'Ë' => "E".to_string(),
        'ü' | 'ù' | 'ú' | 'û' => "u".to_string(),
        'Ü' | 'Ù' | 'Ú' | 'Û' => "U".to_string(),
        'í' | 'ì' | 'î' | 'ï' => "i".to_string(),
        'ç' => "c".to_string(),
        'ñ' => "n".to_string(),
        'æ' => "ae".to_string(),
        'Æ' => "AE".to_string(),
        'ß' => "ss".to_string(),
        other => other.to_string(),
    }).collect()
}

pub fn slug(name: &str) -> Result<String> {
    let mut slug = String::new();
    for character in ascii_fold(&name.to_lowercase()).chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.chars().take(40).collect::<String>().trim_end_matches('-').to_string();
    if !slug.starts_with(|character: char| character.is_ascii_lowercase()) {
        return Err(format!("\"{name}\" needs to start with a letter to work as a task name"));
    }
    Ok(slug)
}

fn fetch(repo: &Path) -> Result<()> {
    crate::fetch::shared(repo, || git(repo, &["fetch", "--quiet", "origin"]).map(|_| ()))
}

// Outside a push turn, main is rewritten only under the repo's turnstile; while another holds it, main is left for the next push to follow.
fn fast_forward_main(repo: &Path, upstream: &str) -> Result<String> {
    let Ok(state) = crate::lead::state_dir() else { return follow_upstream(repo, upstream, &[]) };
    let staged = stage::load(&state, repo);
    if staged.is_empty() || line::Turnstile::held_here(&state, repo) {
        return follow_upstream(repo, upstream, &staged);
    }
    match line::Turnstile::try_take(&state, repo) {
        Some(_turnstile) => follow_upstream(repo, upstream, &staged),
        None => Ok(format!("{} left as is: kebbie is pushing in it now", name_of(repo))),
    }
}

// The checkout's housekeeping after a push or a close never fails what went before it; what went wrong goes into the line it returns.
fn follow_upstream(repo: &Path, upstream: &str, staged: &[stage::Entry]) -> Result<String> {
    Ok(following(repo, upstream, staged).unwrap_or_else(|error| format!("{} left as is: {error}", name_of(repo))))
}

fn following(repo: &Path, upstream: &str, staged: &[stage::Entry]) -> Result<String> {
    let local = upstream.trim_start_matches("origin/");
    let name = name_of(repo);
    if git(repo, &["branch", "--show-current"])? != local {
        return Ok(format!("{name} left as is (not on {local})"));
    }
    if git_writing(repo, &["merge", "--quiet", "--ff-only", &crate::repo::tracking(upstream)]).is_ok() {
        return Ok(format!("{name} fast-forwarded to {local}"));
    }
    if staged.is_empty() {
        return Ok(format!("{name} could not fast-forward to {local}"));
    }
    stage::follow_staged(repo, upstream, staged)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::repo::git;

    #[test]
    fn the_board_never_waits_on_the_vault_on_its_own_thread() {
        let board: String = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/board")).unwrap().map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap()).collect();
        for call in ["tasks::done(", "tasks::done_discarding(", "tasks::reset(", "tasks::push(", "tasks::start(", "tasks::rebase("] {
            for (at, _) in board.match_indices(call) {
                let line = board[..at].rsplit('\n').next().unwrap_or_default();
                assert!(line.contains("move ||") || line.contains("sender.send(") || line.contains("Arc::new(|path, through, keep_open, to|"), "{call} runs on the board's thread: {line}");
            }
        }
        let handed: Vec<&str> = board.lines().filter(|line| line.contains("self.pusher")).collect();
        assert_eq!(handed, ["        let (into, pusher) = (step.clone(), self.pusher.clone());"], "the board's pusher runs only on the thread push_in_background spawns");
        assert!(!board.contains("vault_cli::detect") && !board.contains("vault_cli::cli()"), "the board reads the kept verdict only");
    }

    #[test]
    fn kebbie_carries_no_commit_style_rules() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let banned = [["auto", "squash"].concat(), ["co-authored", "-by"].concat(), ["fix", "up"].concat(), ["merge", " commit"].concat(), ["co", "authored"].concat(), ["attri", "bution"].concat()];
        let mut files = vec![root.join("README.md")];
        for dir in ["src", "roles", "skills", "hooks", "scripts"] {
            let mut stack = vec![root.join(dir)];
            while let Some(path) = stack.pop() {
                match std::fs::read_dir(&path) {
                    Ok(entries) => stack.extend(entries.filter_map(|entry| entry.ok()).map(|entry| entry.path())),
                    Err(_) => files.push(path),
                }
            }
        }
        assert!(files.len() > 20, "{files:?}");
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap_or_default().to_lowercase();
            for word in &banned {
                assert!(!text.contains(word.as_str()), "{} names a commit rule: {word}", file.display());
            }
        }
    }

    #[test]
    fn the_hooks_a_report_and_a_question_move_the_tasks_phase() {
        use crate::phase::{Event, Phase, Why};
        let (dir, origin, slot, _) = test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("billing", &name_of(&dir));
        let phase = || crate::phase::load(&state, &address).map(|record| record.phase);
        let prompt = |text: &str| crate::report::hook(&serde_json::json!({ "hook_event_name": "UserPromptSubmit", "cwd": slot.path, "prompt": text }).to_string());
        let stop = |active: bool| crate::report::hook(&serde_json::json!({ "hook_event_name": "Stop", "cwd": slot.path, "stop_hook_active": active }).to_string());
        crate::phase::record(&state, &address, "start", &Event::Started { prompted: true });
        prompt("Add a refund column");
        assert_eq!(phase(), Some(Phase::Working), "the prompt kebbie typed for the user is taken up");
        assert!(stop(false).contains("\"block\""), "a stop without a report is sent back once");
        assert_eq!(phase(), Some(Phase::Working));
        stop(true);
        assert_eq!(phase(), Some(Phase::NeedsYou(Why::Unreported)), "and the stop after it, still without one, waits for the user");
        prompt(&crate::messages::delivered("kebbie", "kebbie was updated"));
        assert_eq!(phase(), Some(Phase::NeedsYou(Why::Unreported)), "kebbie's notice moves nothing");
        prompt(&crate::messages::delivered("lead", "fix the second commit"));
        assert_eq!(phase(), Some(Phase::Working), "the lead's word hands it work");
        stop(false);
        stop(true);
        assert_eq!(phase(), Some(Phase::NeedsYou(Why::Unreported)));
        prompt("go on");
        assert_eq!(phase(), Some(Phase::Working), "the user's own prompt does");
        let refused = crate::report::report(&slot.path, Some("ready"), Some("push and close"), None, &[], None, None, None, None, "refunds done").unwrap_err();
        assert!(refused.contains("Not reported ready") && refused.contains("fourth: no body"), "a commit without a body is refused before kebbie hears the report: {refused}");
        assert_eq!(phase(), Some(Phase::Working), "the refused report moves nothing");
        git(&slot.path, &["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "--quiet", "--amend", "-m", "Add refunds\n\nThe billing page lists refunds now."]).unwrap();
        crate::report::report(&slot.path, Some("ready"), Some("push and close"), None, &[], None, None, None, None, "refunds done").unwrap();
        assert_eq!(crate::rules_check::shown_in(&state, &address, "abc", |_| true), None, "the ready report asks no model rules check, the form being checked in code");
        assert_eq!(crate::assessment::word_in(&state, &address), None, "nor, under review.auto suggest, an assessor");
        assert!(crate::trusted_spawn::SPAWNED.with(|spawned| spawned.borrow().is_empty()), "and starts nothing from the task's own process");
        crate::assessment::forget_in(&state, &address);
        assert_eq!(phase(), Some(Phase::Ready { head: Some(git(&slot.path, &["rev-parse", "HEAD"]).unwrap()) }));
        prompt(&crate::messages::delivered("kebbie", "kebbie was updated"));
        assert!(matches!(phase(), Some(Phase::Ready { .. })), "an update notice leaves it ready");
        crate::report::report(&slot.path, Some("working"), Some("nothing"), None, &[], None, None, None, None, "one more test").unwrap();
        assert_eq!(phase(), Some(Phase::Working));
        crate::questions::ask(&slot.path, (&["A: one", "B: two"], Some("1"), None), None, None, (&[], &slot.path), "Which queue?").unwrap();
        assert_eq!(phase(), Some(Phase::NeedsYou(Why::Question)));
        test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_key_the_user_fills_in_reaches_only_the_tasks_own_file_never_kebbies_logs() {
        let (dir, origin, slot, _) = test_support::task_with_a_commit("payments");
        let state = crate::lead::state_dir().unwrap();
        assert!(crate::questions::ask_secret(&slot.path, "stripe-key", "for the refund test").unwrap_err().contains("capitals"));
        let said = crate::questions::ask_secret(&slot.path, "STRIPE_KEY", "for the refund test").unwrap();
        assert!(said.contains("never its value"), "{said}");
        let asked = crate::questions::open_now(&crate::messages::load()).into_iter().find(|message| message.from.starts_with("payments@")).cloned().expect("the key question waits on the board");
        assert_eq!(asked.kind.as_deref(), Some(crate::secrets::KIND));
        let hub = crate::permit::Caller::Hub { account: "acc_1".to_string(), name: "phone".to_string() };
        assert!(matches!(crate::questions::answer_as(&hub, &asked.id, Some(crate::secrets::FILL_IN), "sk_live_SENTINEL"), Err(crate::questions::Unanswered::NotAllowed(_))), "the phone and the connector never fill in a key");
        assert!(crate::questions::answer(&asked.id, None, "sk_live_SENTINEL").unwrap_err().contains("Fill in or Decline"), "nor do the user's own words carry one");
        assert!(crate::questions::decide(&asked.from, "sk_live_SENTINEL").is_err(), "nor the lead's call");
        crate::questions::answer(&asked.id, Some(crate::secrets::FILL_IN), "sk_live_SENTINEL\n").unwrap();
        let file = crate::secrets::file_in(&crate::tasks::task_tmp(&slot.path).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "export STRIPE_KEY='sk_live_SENTINEL'\n");
        let leaks: Vec<String> = walk(&state).into_iter().filter(|path| std::fs::read(path).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains("SENTINEL"))).map(|path| path.display().to_string()).collect();
        assert!(leaks.is_empty(), "the key is in no file of kebbie's state: {leaks:?}");
        let told: Vec<String> = crate::messages::load().into_iter().filter(|message| message.about.as_deref() == Some(asked.id.as_str())).map(|message| message.text).collect();
        assert!(told.iter().any(|text| text.contains("STRIPE_KEY is set")), "the task hears that the key is set: {told:?}");
        assert!(crate::questions::open_now(&crate::messages::load()).iter().all(|message| message.id != asked.id), "and the question closes");
        test_support::cleanup(dir, origin, &slot);
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().flat_map(|entry| {
            let path = entry.path();
            if path.is_dir() { walk(&path) } else { vec![path] }
        }).collect()
    }

    #[test]
    fn a_question_about_a_look_keeps_a_copy_of_each_options_picture_and_refuses_one_it_cannot_show() {
        let (dir, origin, slot, _) = test_support::task_with_a_commit("bids");
        let (strip, row) = (dir.join("strip.png"), dir.join("row.png"));
        image::RgbImage::from_pixel(4, 4, image::Rgb([0, 200, 0])).save(&strip).unwrap();
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 200, 200])).save(&row).unwrap();
        let options = ["Strip: a green strip on the card", "Row: a Leading row under the price"];
        let ask = |images: &[&str]| crate::questions::ask(&slot.path, (&options, Some("1"), None), None, None, (images, &dir), "Which look marks the leading bid?");
        assert!(ask(&["3:strip.png"]).unwrap_err().contains("options 1 to 2"));
        assert!(ask(&["1:gone.png"]).unwrap_err().contains("no file at"));
        assert!(crate::questions::ask(&slot.path, (&[], None, None), None, Some("https://claude.ai/artifact/abc"), (&["strip.png"], &dir), "The bid card").unwrap_err().contains("takes no --image"));
        let own = || crate::questions::open_now(&crate::messages::load()).into_iter().filter(|message| message.from.starts_with("bids@")).cloned().collect::<Vec<_>>();
        assert!(own().is_empty(), "a refused picture asks nothing");
        let said = ask(&["1:strip.png", "2:row.png"]).unwrap();
        assert!(said.contains("Its 2 pictures show beside the options"), "{said}");
        let asked = own().remove(0);
        let images = asked.question.as_ref().unwrap().images.clone();
        assert_eq!(images.iter().map(|(option, _)| *option).collect::<Vec<_>>(), [Some(0), Some(1)]);
        std::fs::remove_file(&strip).unwrap();
        assert!(images.iter().all(|(_, path)| std::path::Path::new(path).is_file() && !path.starts_with(&dir.display().to_string())), "the board shows kebbie's own copies: {images:?}");
        assert_eq!(asked.text, "Which look marks the leading bid?", "no path lands in the question's text");
        test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_task_in_a_discussion_with_the_user_asks_no_card_and_reports_no_ready_until_it_closes() {
        let (dir, origin, slot, _) = test_support::task_with_a_commit("speech");
        let address = crate::peers::me(&slot.path).expect("the task's own address");
        let state = crate::lead::state_dir().unwrap();
        let (mut lead, mut task) = (|_: &str, _: &str| {}, |_: &str, _: &str| {});
        crate::discussion::open_in(&state, crate::discussion::Who { caller: &crate::permit::Caller::Task(address.clone()), me: Some(&address), task: None }, "Which speech-to-text supplier", 1, &|named| Ok(named.to_string()), crate::discussion::Effects { tell_lead: &mut lead, tell_task: &mut task }).unwrap();
        let card = crate::questions::ask(&slot.path, (&["Whisper: runs locally", "Deepgram: a hosted API"], Some("1"), None), None, None, (&[], &slot.path), "Which supplier?").unwrap_err();
        assert!(card.contains("in a discussion with the user on \"Which speech-to-text supplier\""), "{card}");
        let plan = crate::questions::ask(&slot.path, (&[], None, None), Some("plan.md"), None, (&[], &slot.path), "Approve the supplier plan.").unwrap_err();
        assert!(plan.contains("in a discussion"), "a plan is a card too: {plan}");
        assert!(crate::kebbie_questions::ask_from_task(&slot.path, "Open the app on your phone and record a note.").unwrap_err().contains("in a discussion"));
        let ready = crate::report::report(&slot.path, Some("ready"), Some("push"), None, &[], None, None, None, None, "supplier chosen").unwrap_err();
        assert!(ready.contains("kebbie discuss --close"), "{ready}");
        crate::report::report(&slot.path, Some("needs-you"), Some("answer in the task's Space"), None, &[], None, None, None, None, "talking it through").unwrap();
        crate::discussion::forget(&state, &address);
        assert!(crate::questions::ask(&slot.path, (&["Whisper: runs locally", "Deepgram: a hosted API"], Some("1"), None), None, None, (&[], &slot.path), "Which supplier?").is_ok(), "once it closes a card goes out again");
        test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_mock_is_asked_as_a_question_whose_one_answer_is_done_and_which_names_its_link() {
        let (dir, origin, slot, _) = test_support::task_with_a_commit("billing");
        let url = "https://claude.ai/artifact/abc";
        let refused = crate::questions::ask(&slot.path, (&["A: one", "B: two"], Some("1"), None), None, Some(url), (&[], &slot.path), "The refunds page").unwrap_err();
        assert!(refused.contains("takes no --option"), "{refused}");
        let said = crate::questions::ask(&slot.path, (&[], None, None), None, Some(url), (&[], &slot.path), "The refunds page, totals on top").unwrap();
        assert!(said.contains("Mock to review") && said.contains("read_comments") && said.contains("Stop your turn"), "{said}");
        let messages = crate::messages::load();
        let asked = crate::questions::open_now(&messages).into_iter().find(|message| message.question.as_ref().is_some_and(|question| question.mock.is_some())).expect("the mock waits as a question");
        assert_eq!((asked.text.as_str(), asked.question.as_ref().unwrap().mock.as_deref()), ("The refunds page, totals on top https://claude.ai/artifact/abc", Some(url)));
        assert_eq!(asked.question.as_ref().unwrap().options, [("Done".to_string(), crate::mock::DONE.1.to_string())]);
        let address = asked.from.clone();
        let id = asked.id.clone();
        assert_eq!(crate::questions::holding(&crate::questions::open_now(&messages), &address), None, "the keeper's threads reach the task while the mock waits on the user");
        let prompt = |text: &str| crate::report::hook(&serde_json::json!({ "hook_event_name": "UserPromptSubmit", "cwd": slot.path, "prompt": text }).to_string());
        prompt(&crate::messages::delivered("kebbie", "The user commented in your mock: 1 thread new or changed"));
        crate::report::report(&slot.path, Some("needs-you"), Some("review the mock again: the totals moved to the top"), None, &[], None, None, None, None, "mock revised").unwrap();
        let open = crate::messages::load();
        assert!(crate::questions::open_now(&open).iter().any(|question| question.id == id), "a turn on kebbie's thread that ends needs-you leaves the mock waiting, with its row");
        test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_start_that_never_reaches_its_claude_waits_for_work_and_not_under_working() {
        let (dir, origin, slot, _) = test_support::task_with_a_commit("billing");
        let state = crate::lead::state_dir().unwrap();
        let address = crate::peers::address("search", &name_of(&dir));
        let options = Start { prompt: Some("Search the invoices"), focus: false, from: None, mode: None, profile: None, backlog: None, note: false, anyway: false };
        assert!(begin(&dir, "search", &options).is_err(), "herdr is not there to open its Space");
        assert_eq!(crate::phase::load(&state, &address).map(|record| record.phase), Some(crate::phase::Phase::Idle));
        if let Some(search) = slots(&dir).unwrap().into_iter().find(|slot| slot.task.as_deref() == Some("search")) {
            git(&dir, &["worktree", "remove", "--force", &search.path.to_string_lossy()]).unwrap();
        }
        test_support::cleanup(dir, origin, &slot);
    }

    #[test]
    fn a_slug_is_lower_case_ascii_letters_digits_and_dashes_that_start_with_a_letter() {
        assert_eq!(slug("Fix Login").unwrap(), "fix-login");
        assert_eq!(slug("  --fix--login--  ").unwrap(), "fix-login");
        assert_eq!(slug("Föräldraledighet över jul").unwrap(), "foraldraledighet-over-jul");
        assert_eq!(slug("Straße/Ærø/çañon").unwrap(), "strasse-aero-canon");
        assert_eq!(slug("../../etc/passwd").unwrap(), "etc-passwd", "a path is a name: it never leaves the pool");
        assert_eq!(slug("a; rm -rf / #").unwrap(), "a-rm-rf");
        assert_eq!(slug("x$(id)`id`").unwrap(), "x-id-id");
        assert_eq!(slug(&format!("a{}", "b".repeat(100))).unwrap().len(), 40, "forty characters at most");
        assert_eq!(slug(&format!("{}-c", "a".repeat(39))).unwrap(), "a".repeat(39), "a cut never ends in a dash");
        assert_eq!(slug("-x").unwrap(), "x", "leading punctuation is dropped, not kept as a dash");
        assert_eq!(slug("@app").unwrap(), "app", "so an address-like name is its task part");
        for bad in ["", "123", "1-x", "!", "日本語", "  "] {
            assert!(slug(bad).unwrap_err().contains("needs to start with a letter"), "{bad:?}");
        }
        assert_eq!(ascii_fold("ÅÄÖ åäö ÉÈ ü ñ ß Æ"), "AAO aao EE u n ss AE");
        assert_eq!(ascii_fold("日本語"), "日本語", "other scripts are left for the slug to drop");
    }
}

mod actions;
mod advisor;
mod agent;
mod agent_check;
mod area_page;
mod areas;
mod behind;
mod builds;
mod disk;
mod disk_trim;
mod installs;
mod assessment;
mod backlog;
mod backlog_file;
mod backlog_writer;
mod backlog_kept;
mod backlog_start;
mod backlog_style;
mod card;
mod card_images;
mod changes;
mod board;
mod ci;
mod ci_skips;
mod clock;
mod comments;
mod commit_tests;
mod config;
mod config_edit;
mod decisions;
mod discussion;
mod deploy_window;
mod dev;
mod dev_server;
mod doctor;
mod doctor_view;
mod docs;
mod evidence;
#[cfg(test)]
mod executable;
mod faults;
mod fetch;
mod found;
mod git_remote;
mod required_runs;
mod helper_cost;
mod herdr;
mod herdr_link;
mod hooks;
mod hub;
mod idea_mail;
mod inbox;
mod install_signal;
mod issue_recheck;
mod issues;
mod item_template;
mod jobs;
mod journey;
mod journey_page;
mod kebbie_questions;
mod keeper;
mod keys;
mod known;
mod lead;
mod kill_targets;
mod lead_hands;
mod lead_runs;
mod lead_restart;
mod lead_thread;
mod login_env;
mod mcp;
mod menu;
mod messages;
mod mock;
mod next;
mod notice;
mod notify;
mod obstacle;
mod peers;
mod phase;
mod plan_brief;
mod permit;
#[cfg(test)]
mod procedure_scenarios;
mod profile_wizard;
mod profiles;
mod push_block;
mod push_guard;
mod push_target;
mod push_then;
mod kube_guard;
mod question_images;
mod project_questions;
mod questions;
mod project_lead;
mod project_landed;
mod project_page;
mod projects;
mod recipe;
mod recover;
mod release;
mod repo;
mod report;
mod report_wire;
mod restart;
mod review;
mod rules_check;
mod routes;
mod routine_file;
mod routine_page;
mod routine_wizard;
mod routines;
mod sandbox;
mod secrets;
mod settings_page;
mod sh;
mod state;
mod setup;
mod setup_guide;
mod setup_vault;
mod shell_write;
mod side;
mod signals;
mod status;
mod task_note;
mod task_processes;
mod tasks;
#[cfg(test)]
mod test_seal;
mod title;
mod trusted_spawn;
mod typing;
mod update;
mod update_check;
mod update_progress;
mod usage;
mod vault;
mod vault_card;
mod vault_cli;
mod vault_found;
mod vault_drafts;
mod vault_machines;
mod vault_snapshot;
mod vault_watch;
mod test_url;
mod verify_after;
mod verify_weigh;
mod when;
mod word;

use std::path::Path;
use std::process::ExitCode;

use sh::Result;

const USAGE: &str = "kebbie: herding coding agents in herdr

  kebbie start <name> [prompt]    start a task in a pooled worktree, in its own Space, with Claude
                                  (--repo <name> finds or clones that repo, repeated for a task across repos,
                                  --from <ref> branches off it
                                  instead of the default branch, --mode <mode> is Claude's permission mode,
                                  --profile <name> starts it with that profile instead of task.profile or task,
                                  it takes focus only when you start it (--focus, --no-focus decide),
                                  --no-note starts it without a vault note, --anyway
                                  starts from a vault note kebbie on
                                  another machine works on, --after <task[@repo]> (repeatable) queues it
                                  to start from the default branch once each of those tasks ended as done and,
                                  where kebbie watches CI, its CI is green; the user's or the lead's;
                                  --at <time> queues it to start at that time (15:00, tomorrow 09:00, fri 09:00,
                                  24 oct 09:00, 2026-10-24 09:00, in 2h), with --after once both hold;
                                  --why <reason> says on its Queued row why it waits;
                                  a prompt naming files or modules a running or queued task in the repo works on queues it
                                  behind that task, and says which files; --now starts it anyway;
                                  --recipe \"<recipe>: <why>\" names how it is done, from the lead's playbook, required
                                  when the lead starts a task; --project <name> starts it in that open project, in one
                                  of the project's repos)
  kebbie after [name]             the queued tasks: what each waits for, with that task's state; one blocked because
                                  a task it waited for was dropped, reset or is gone waits for you (--now starts it
                                  anyway and tells its Claude what was not done, --drop drops the wait,
                                  --at <time> sets when it starts, --note \"<text>\" adds to the prompt it starts with)
  kebbie move <name> [file ...]   move work under way in the main checkout into a task: branch <name> if it
                                  exists, else the unpushed commits, plus the given uncommitted files
                                  (--pane <id> moves that herdr pane along, --no-focus stays put)
  kebbie list [--json]            the pool's worktrees and their tasks, with each one's port and dev_url
  kebbie server [--stop]          a task's own: start its worktree's dev server (worktree.dev_server) in the server
                                  tab of its Space, with PORT set to the worktree's port, as the board's w does, and
                                  print its port and dev_url; --stop stops it
  kebbie costs [--days <n>]       what each helper step (rules check, assessor, investigator…) cost over the last n days, 7 by default
  kebbie routes [--plain-http]    print a Caddy config with a site per pooled worktree with a port, at the host its
                                  dev_url names, proxied to localhost:<port>, for the repos that turn on
                                  worktree.dev_route (opt-in per repo); --plain-http serves each as http://<host> for
                                  a proxy in front that ends TLS; writes nothing
  kebbie job run [<name>]         run the repo's job of that name ([jobs] in its repo config) on another machine of
                                  your hub account that has worker.enabled, on this worktree as it stands; prints its
                                  output and exits as the job did; no name lists the repo's jobs
  kebbie job suggest [--all]      the commands kebbie run --on ran in this repo more than once, grouped by command
                                  and --on with their runs, passes and longest run, to make jobs of; --all also once
  kebbie run --on <machine> [--send <file>]… [--fetch <path>]… [--out <dir>] [--alongside] -- <command …>
                                  run the command on that machine of your hub account (a system, macos or linux,
                                  or a machine name) over a direct link on Tailscale or WireGuard, on this worktree
                                  as it stands; streams its output and exits with its exit code; Ctrl-C reaches it;
                                  --send puts a local file in the run's folder first, --fetch copies a file or
                                  folder of it back after, into this worktree or --out; --alongside runs beside the
                                  task's run in progress there, on its folder as it is, instead of waiting for it
  kebbie status [--json]          every task and Claude session, grouped by what it needs from you
  kebbie next                     what needs you, in the order to do it: what is stopped on you, what to push in
                                  which order, what to read; the same list N shows on the board
  kebbie board [--overlay]        the board: tasks and sessions, with keys to act on them
  kebbie areas                    the vault's areas with their repo: main against origin, last release, notes, actions
  kebbie lead                     go to the lead Space (creating it), or back to where you were
                                  (--first only moves the lead Space to the top of herdr's Spaces; --restart
                                  restarts an idle lead's Claude on its current role and settings, resuming
                                  its conversation, and --anyway also while it has background work running;
                                  --restart --fresh starts it with a new conversation instead, the old one kept;
                                  --restart --handover starts it fresh on the handover it wrote, which it reads first;
                                  --toggle-chat hides the lead's chat so the board takes the whole width, or
                                  shows it again; --revive-board, run by herdr's startup, waits
                                  in the background for herdr's restore and starts the board in the lead Space's
                                  board pane when that pane sits at a shell)
  kebbie handover                 the lead saves its handover from stdin, which a lead started with
                                  --restart --handover reads first
  kebbie focus                    in the lead Space, move focus between the board and the lead's chat; from
                                  anywhere else, go to the lead's chat
  kebbie peers                    who you are and the other task sessions, with what each is doing
  kebbie tell <to> <text>         message another session: a task (every half of it), task@repo, or lead; held
                                  while it waits for an answer, and logged; from outside a task or the lead it
                                  arrives as from a Claude session in <dir> (or a Codex session, or a shell)
  kebbie tell --force <to> <text> yours or the lead's: deliver now, clearing a draft from its input box (logged word
                                  for word; Ctrl+Y in its pane brings it back), with what is held for it first
  kebbie tell --steer <to> <text> yours or the lead's: stop its turn with Esc, then deliver as tell --force does;
                                  refused while it shows a prompt of its own
  kebbie release <to>             yours or the lead's: deliver what is held for a session now, as tell --force does
  kebbie side <to> <question>     yours or the lead's: ask a session beside its turn; a copy of its conversation
                                  answers (Sonnet, reading only) and its turn goes on; bare, lists your answers
  kebbie side --bring <id>        send that answer and its question to the session as your message, which waits
                                  for its turn to end
  kebbie side --drop <id>         take that answer off your list
  kebbie report --state <state> --next <step> [--after <task[@repo]>] [--after-push <check>] [--verify-after-push <check>] [--red-cause <cause>] <summary>
                                  run by a task's Claude at the end of a turn: where it stands (needs-you, ready,
                                  working, blocked) and what you should do next, for the board and the lead;
                                  with blocked, --after names a task you wait for: only its landing tells you to go on;
                                  with ready, --card <file> is the sign-off card the push dialog shows above the commits:
                                  a headline, Built:, Decisions: and Also noticed:, refused with any other part, and kept
                                  as data with who took each decision from kebbie's own records; ready while the latest
                                  test run is red is refused unless --red-cause names the line that fails and why;
                                  ready is refused while a commit lacks a subject, a blank line and a body (with
                                  kebbie:work-rules), and the keeper then starts a read-only reviewer that checks the
                                  commits against the rules skill: a pass clears the check, a break goes to the task and a
                                  line to the lead, no verdict in 15 minutes leaves the check to the lead;
                                  with ready, --verify-after-push names what you check once the change is out: once the
                                  push, CI and its rollout are green the task tries it itself first, and kebbie asks you
                                  only when the task reports why it needs your eyes or hands; Verified closes the task
  kebbie subtasks \"<subtask>\" …   run by a task's agent in its worktree, with task.steps on: its work as
                                  titled subtasks, each holding the whole commits its part needs, reviewed and accepted on its own; a
                                  list again keeps each subtask's commits under the same title. kebbie subtasks add
                                  \"<subtask>\" --because \"<why>\" [--prepares <id>] adds one to the plan, kebbie
                                  subtasks on <id> sends the next commits to it, kebbie subtasks move <commit> <id>
                                  moves a commit to it, and kebbie subtasks done [<id>] marks
                                  one ready (by default the one commits go to). kebbie subtasks <name> … does it from
                                  elsewhere, and kebbie subtasks [name] [--json] shows each subtask's state, the push
                                  order and the pushable run: the commits from the top that you accepted, never
                                  splitting a group or passing a stage that is not met. kebbie subtasks add … --stage
                                  <stage> puts the new subtask in a stage. kebbie steps is the same command
  kebbie stages \"<title>:<requirement>\" …
                                  declares a task's stages in push order, for a change that must reach production in
                                  steps (renames and drops of tables or columns, a backfill before a constraint).
                                  Each requirement is deploy (the repo's ci.deploy workflow, else CI, green on the
                                  pushed commit), check:<what the task checks> (the task runs it once it is deployed
                                  and reports whether it held) or verified:<what you verify> (a question to you once it
                                  is deployed). Nothing in a stage is pushable until every stage before it is met; a
                                  failed one holds the rest. kebbie stages assign <stage> <subtask>… puts subtasks in a
                                  stage (a subtask no stage names goes out with the last); kebbie stages [name] [--json]
                                  shows them. The task's, the lead's and yours
  kebbie order [name] [--json]    a task's push order, top first, each commit with its subtask, acceptance, group, own
                                  test run and where it was moved from. kebbie order move <sha> --before <sha|top>
                                  --because \"<why>\" moves a commit (and its group) by replaying the branch, keeping
                                  each commit's subtask and acceptance; refused while a push of the task waits in line,
                                  with uncommitted tracked files, or when a commit does not apply in its new place (the
                                  branch stays as it was). kebbie order group <sha> <sha>… --because \"<why>\" binds
                                  commits that go out together, kebbie order ungroup <sha|group> unbinds them; the
                                  task's for its own commits, the lead's and yours for any task's
  kebbie discuss \"<topic>\"       run by a task's Claude when a choice needs talking through with you in its Space
                                  (an outside supplier, scope, design direction, cost, legal weight): until it closes,
                                  kebbie neither closes nor restarts the task, and the task asks no card and reports
                                  no ready. It closes with kebbie discuss --close \"<what you agreed>\" in a turn you
                                  began, and the line goes into the task's decisions; the lead hears it open and close.
                                  --task <task> opens or ends one from the lead on your word, or from the board
  kebbie ask --option \"<label>: <meaning>\" … --recommend <n> <question>
                                  run by a task's Claude to ask you what you want (scope, behaviour, a trade-off that is
                                  yours); a question of how goes to the lead with kebbie tell lead. The question opens
                                  with one plain sentence on what the task is doing, then asks; each of the two to four
                                  options says what you get with it; no flags, commit ids, file names or internal terms
                                  you did not use. Example: \"This task makes a waiting task easy to read on the board.
                                  Do you also want to start a task at a time you pick?\" --option \"Yes: you can say
                                  'start at 18:00' when you queue a task; this task takes longer to reach you\" --option
                                  \"Not now: a queued task starts once the tasks it waits for are done\"
                                  An option ending in \" +comment\" opens a comment field and sends only with your text.
                                  --image <n>:<path> gives option n a picture, --image <path> the question one; the
                                  questions window shows the picked option's picture beside the options, f larger
                                  --plan vault:<note> or --plan <file> asks you to approve a plan instead; its text, or
                                  stdin after -, is one line on what you approve, with no commit ids, file paths or
                                  backticks, and for a plan file a blank line and a brief under it (the skill
                                  kebbie:write-plan-brief). It waits on
                                  the board, where you answer it, the lead gets a copy, and the answer reaches the task
                                  as a message from you. A project lead asks each open question its plan leaves to
                                  you with kebbie ask --open-question <number> before its spec, which kebbie refuses
                                  until you answered them. kebbie ask --verify \"<what to check, and where>\" asks you a
                                  check only you can make (Verified, Not yet, Something is wrong): kebbie's own
                                  question, beside the task's, so the task works on while it waits
  kebbie obstacle [--on <work>] <what stands in the way>
                                  run by a task's Claude when something on its own path stops a piece of its work as
                                  planned (a missing precondition, a part of the plan that cannot be built as planned, a trap, a red
                                  test it did not cause, a check it cannot run): kebbie keeps it, the task's row shows
                                  obstacle · investigating, and the keeper starts kebbie's investigator (investigate.profile),
                                  which reads the code, the vault and the web and decides once per obstacle: workaround
                                  (with what replaces it, or kebbie files the real fix), subtask (added ahead of the work it prepares),
                                  task (queued to start now, or a running one named) or ask (a question to you); the
                                  decision reaches the task from kebbie; the same text again gets its decision, and a
                                  second obstacle on the same work (--on, by default the subtask in progress) or a task's
                                  third asks you whether the plan holds
  kebbie obstacles [name] [--json]
                                  the obstacles tasks raised, each with its state and its decision and who took it
                                  (investigator, lead or you); kebbie obstacles decide <task> [--id <id>] <decision> is the
                                  lead's or your word on its open obstacle, which goes to the task
  kebbie found [--json]           Found by tasks: what tasks listed under Also noticed on their card, filed once each with
                                  the tasks that found it and how often; the same thing from another task counts up
                                  instead of a new item, and a card line ending (found:<id>) names its item;
                                  kebbie found start <id> [name] starts a task from it, kebbie found add <id> <task>
                                  gives it to a running task, kebbie found keep <id> keeps it in the backlog, kebbie
                                  found dismiss <id> drops it; yours or the lead's, as on the board's backlog; an item a
                                  second task finds is raised once as its own obstacle, for its root cause
  kebbie answered <task>          a task's question is settled elsewhere (in its Space, dropped, or sent back to be asked again): it
                                  leaves the board, so a kebbie tell to that task is no longer held; with --asked \"<your words>\" \"<answer>\"
                                  the lead passes on what you decided in its chat, a mock or a plan you approved there too
  kebbie notify <text>            run notify.command with this text (KEBBIE_EVENT=summary): the lead's word to the user
                                  when they are away; tasks that need you or are ready, and questions, notify by themselves
  kebbie decide <task> <answer>   the lead's own answer to a task's question about how, not what, whether or not you
                                  are here; it closes the question on the board and is recorded for your return when away;
                                  refused on a plan, a mock and a project's open question, which are the user's alone
  kebbie choose <task> <n> --prompt <id>
                                  answer the prompt a task's Claude or Codex shows in its own pane (a permission or trust
                                  question, a Codex approval) with option <n> or the key it shows in brackets, as kebbie
                                  told the lead; refused when that prompt is no longer on its screen; the user's, or the
                                  lead's on the user's explicit choice
  kebbie defer <task>             the lead keeps a task's question for the user while they are away
  kebbie away [on|off]            away mode, the user's switch (also A on the board): the lead settles how-questions,
                                  keeps what-questions, and writes a summary when you are back
  kebbie hook                     the hooks kebbie gives a task's Claude (reads the hook's JSON on stdin)
  kebbie messages [--print]       the sessions' messages, live (the board shows them too); --print the last 30,
                                  --unread those the lead has not seen (its prompt hook)
  kebbie statusline               Claude Code's statusLine command: reads its JSON on stdin and keeps the plan's session
                                  and week usage for the board; prints nothing, so Claude Code shows no extra line
  kebbie backlog [save]           show the backlog the board shows; save reads the lead's JSON array on stdin
  kebbie backlog --search <words> the backlog items and Found by tasks holding every word, read-only: a task searches
                                  before it files
  kebbie backlog add [--priority <p>] [--repo <repo>] \"<Title>\" [-]
                                  add a backlog item: a short one the lead writes out, or with - the
                                  written-out item's sections on stdin
  kebbie backlog filed <kept:id> [<note>]
                                  the lead filed the item kebbie kept a row for in the note: the row gives way to it, or
                                  stays a week pointing at it when the note is older than the row (merged into it)
  kebbie backlog write <ref>      send the lead a backlog item marked to write, to write out; it shows writing… until done
  kebbie backlog template [--local|--vault] [--json]
                                  the sections a backlog item is written in, where new items go: the vault's task
                                  template, the file [board.backlog] template names, or kebbie's own
  kebbie link <name> <item>       tie a running task to a backlog item or project note, as start --backlog does:
                                  done tells the lead to close it, reset puts it back in the backlog; kebbie link alone
                                  lists each machine of your hub account and how a link reaches it, with the round trip
  kebbie land [name]              rebase a task onto the default branch without pushing; on a conflict, its Claude
                                  resolves the rebase (push rebases by itself, so land is optional)
  kebbie follow [name] [on|off]   keep a task rebased on the default branch (also u on the board), off by default: when
                                  main moves, the keeper rebases it while its Claude is idle, its tracked files are
                                  committed and no rebase, review or waiting push is under way; a conflict goes to its
                                  Claude once per new main; never pushes; without on or off, says whether it follows
  kebbie park [name] [--until <when>]
                                  set a task aside until later (also z on the board): it leaves its group, the lead's
                                  summaries and your notifications, keeps working, and comes back by itself at <when>
                                  (as start --at takes it: tomorrow 08:00, fri, 24 oct, in 3d; a day alone is its
                                  09:00), by default tomorrow at 09:00; --until unparked keeps it until you unpark it; yours, or
                                  the lead's on your word
  kebbie unpark [name]            bring a parked task back to its group now
  kebbie wait <name> --on <task[@repo]> [\"<what to do once it lands>\"]
                                  record that a running task waits for others (--on again for each): it shows under
                                  Waiting on and each one waited for shows blocks <name>; once all are pushed and CI is
                                  green, the keeper rebases it and tells its Claude what landed and what to do, and a
                                  dropped one is told to it; --off ends the wait; without --on, what it waits for, and
                                  without a name, every wait; yours, or the lead's on your word
  kebbie wait <name> --on-lead \"<what>\"
                                  record that a running task waits for the lead, such as its turn on a shared machine: it
                                  shows under Waiting on until --off, which tells it to go on, or its next report that is
                                  not blocked
  kebbie promise \"<what you will do>\" [--after <task[@repo]>] [--at <time>] [--answered <task>]
                                  the lead's promise, kept by kebbie: every condition given must hold (a task landed,
                                  CI green where kebbie watches it; a time; the user's answer to the task's open
                                  question), then the keeper reminds the lead; done <n> closes it, drop <n> \"<why>\"
                                  lets it go; the lead's or yours
  kebbie promises                 the open promises, each with what it waits for, due since when, or why it cannot hold
  kebbie project [name]           the open projects, or one project's goal, plan, repos and lead
  kebbie project start <name> [\"<goal>\"] [--from vault:<note>] --repo <repo> …
                                  start a project from its goal, or from a plan you wrote in the vault; its repos need a
                                  first commit on origin
  kebbie project open <name>      open the project lead's Space again, on a new conversation
  kebbie project close <name>     close a project once its work is done
  kebbie recipe [task] [\"<recipe>: <why>\"]
                                  the playbook's recipes; a task's recipe and why; or a new one for it, shown under its
                                  row on the board and written to its note
  kebbie tidy <name> [note]       ask the task's Claude to reshape its commits by the rules skill (task.rules_skill)
  kebbie review [name]            send the task to review: a separate, read-only Claude reviews its commits in the
                                  background, by the skill kebbie:review and the rules skill; the task waits under To
                                  review, and push with it, until a verdict ok on its current code, which clears its
                                  rules check too, so no separate rules check runs (--withdraw
                                  takes it out of review, yours only: the reviewer stops, its verdict goes, push is
                                  offered again; --confirm <name> [\"<your words>\"], yours only, passes a review whose
                                  findings only ask for your confirmation, as Confirm under Needs you does); the
                                  reviewer is the review profile review.profile names; --second
                                  adds review.second's profile as a second opinion and --second-only runs it alone,
                                  which never holds the push: its points go to the lead; --last, yours only, once
                                  kebbie stopped sending it back, checks only the last verdict's findings and
                                  gives no new ones: a pass lets it through, else it waits with what is left
  kebbie evidence [name] [--json] the test runs kebbie recorded for the task, newest first: the command, its result, the
                                  commit it ran on and whether the code changed since (task.test_commands adds commands)
  kebbie approve <name>           yours or the lead's word that a task's commits hold to the rules skill, an override of
                                  the reviewer's rules check; until a commit changes, the board shows it ready to push,
                                  pushed past the rules check by you or the lead
  kebbie accept <name> <sha>      yours alone: accept one of a task's commits, by its code, so a clean rebase or a
                                  reworded message keeps it and a changed line takes it back; --withdraw takes it back.
                                  kebbie accept <name> --subtask <id> accepts every commit of a ready subtask
  kebbie accepted [name] [--json] a task's unpushed commits and which are accepted, anyone's to read, a task's too
  kebbie push [name]              put the task in its repo's push line; at the head, fetch, rebase it onto origin's
                                  default branch and push it, then close it as done (once CI is green, when kebbie
                                  watches it; see kebbie ci); one push per repo at a time, in the order they were
                                  asked for, and a task is rebased only when its turn comes; a push runs no test:
                                  a clean rebase goes out at once and CI tests it; a conflict goes to its Claude, and
                                  kebbie pushes once it reports ready with the conflict resolved;
                                  it keeps the head while its Claude works, and leaves the line for Needs
                                  you after 30 minutes without a ready report, or new commits nobody checked
                                  (--cancel takes it out of the line, unpushed; a task that waits for another is pushed
                                  only with --anyway, ahead of what it waits for)
                                  (--through <sha> pushes its commits up to that one, rebased onto the default branch in
                                  a worktree of kebbie's own, and keeps the task open; its worktree, HEAD and uncommitted
                                  work stay as they are, and its Claude rebases onto the new default branch itself, told
                                  so after the push or before it when its tests or a conflict need it)
                                  (--to <template> in a repo with push.branch pushes to one of push.choices instead, and
                                  --to {default} to the default branch, which only the user may pick); the user's step, or the lead's for a task the
                                  user gave push permission on the board (a), or in a repo they did on the Areas page (a);
                                  the lead is told what landed
  kebbie try [name]               put a ready task's commits on the main checkout's local default branch, unpushed, to
                                  try them there (repos with worktree.stage_on_main only); several go on in the order
                                  staged, a conflict goes to its Claude and leaves main as it was; the task stays open
                                  until main is pushed and its commits are on origin, and never goes through the push
                                  line meanwhile; in kebbie's own install root on the main channel, kebbie rebuilds;
                                  the user's step, or the lead's with the permission it would push the task with
  kebbie try [name] --off         take a task's commits off local main again, keeping the others there and its branch
                                  as it is (kebbie stage and kebbie unstage still work, as the old names)
  kebbie ci [--json]              the CI watches: after a full push to a GitHub origin, with gh logged in, the task stays
                                  open under CI running until every workflow run for the pushed commit is green, then
                                  closes as done; a failed run moves it to Needs you and its Claude gets the failing
                                  job's log, a cancelled one to Needs you as CI cancelled unless a newer run on the
                                  branch follows it ([ci] watch = false turns it off); the keeper checks every 30 seconds
  kebbie ci tick                  one round of checks for every running watch, as the board does
  kebbie ci outside \"<reason>\"    run by a task's Claude: its red CI is outside the code (deploy window, infra,
                                  secrets, a flake); the row says so, nothing is waived
  kebbie ci fixer <task@repo> <fix task>
                                  run by the lead: the task it started to fix a red CI whose own task ended; while CI is
                                  red on main the push line holds every push of the repo but the fix
  kebbie ci dismiss <task> [--why <reason>]
                                  yours alone (C on the board): keep the failed run on record with the reason, drop the
                                  watch and the push waiting for a fix; the task closes once its commits are on main;
                                  also ends the hold a done or dropped task's red run left
  kebbie comments [--json]        colleagues' comments on commits kebbie pushed that wait for you, each read by a
                                  read-only Claude as holds, opinion, praise or unclear, with a reply to send; the
                                  keeper asks each such repo every 12 minutes for [comments] watch_days (7) days
                                  ([comments] watch = false turns it off); kebbie never posts a reply
  kebbie comment show <id>        one comment, its reading, the fix's commit message and the reply to send
  kebbie comment dismiss <id>     yours alone: take it off the board without a reply
  kebbie comment sent <id>        yours alone: mark its reply posted, which takes it off the board
  kebbie routines [--json]        the scheduled routines from config.toml and the repo configs ([[routines]]), each with
                                  its schedule, repo, mode, next run and last outcome (ok, findings, failed, running);
                                  the keeper starts each due one as a task (--no-focus), never while its last run's
                                  task is still open
  kebbie routines tick            one round of the routine scheduler, as the keeper runs every minute
  kebbie routine add --title <name> --repo <repo> --at <time> | --every <interval> [--mode report|plan|fix]
                  [--push] [--paused] [--id <id>] [--profile <name>] <prompt>
                                  add a routine to config.toml, as the board's Routines page does (n); the id comes
                                  from the title unless --id names one; --push lets kebbie push a fix routine's fix;
                                  --profile names the profile its task starts with
  kebbie routine run <id>         start a routine's run now, by the same rules
  kebbie routine ok <summary>     run by a routine's task when all is well: records the run as ok and closes the task,
                                  which must have no changes and no commits
  kebbie done [name]              after pushing: close the task and free its worktree; the keeper does it by itself every
                                  minute once a task's commits are on the default branch, unless its Claude is mid-turn or
                                  asking, its worktree has changes or a stash, its CI is red, or you pushed it and kept it open
  kebbie done --landed            one round of that check, as the keeper runs it every minute
  kebbie drop [name] [--force]    throw a task away; --force discards uncommitted work and unpushed commits
  kebbie reset [name]             stop a task for good: discard its work, free its worktree, close its Space, and put
                                  the backlog item it was started from back on the Backlog page
  kebbie profiles [--json]        the profiles a task can start with (kebbie start --profile, task.profile): the built-in
                                  task, reviewer and ops (ssh, scp and rsync outside the sandbox), then each file in
                                  ~/.config/kebbie/profiles, with what each is for; the board's Settings page (,) sets
                                  a profile's model, effort and role, and adds and deletes profiles
  kebbie journeys [--host <ip>] [--port <port>]
                                  serve the task journeys page until stopped: every task's phases over time, from
                                  kebbie's journal, at this machine's address (the end of your ssh connection) on port
                                  7460 or the next free one, behind a secret link it prints; the board's T serves it too
  kebbie config [--repo <path>]   the config layers found (the repo config ~/.config/kebbie/repos/<repo>.toml,
                                  config.toml, defaults; a symlink with its target) and every key with its value in
                                  effect, the layer it comes from and what it does (--get <key> prints one
                                  machine-wide value, for scripts)
  kebbie config edit [--repo <path>]
                                  the board's Settings page on its own: the same keys, edited in place in
                                  config.toml or the repo's config, keeping the file's comments and order
  kebbie docs [words ...]         where kebbie's docs are on this machine (docs/ in the install's checkout); with
                                  words, the pages whose title or headings match, each with its path and first
                                  sentence, best first; without, the docs index by section; never needs the network,
                                  and without the docs points at kebbie help and the docs online
  kebbie hub [status]             the hub this machine posts its board to, the account key it pinned with its two
                                  fingerprints, and the last post
  kebbie hub connect [--name <name>]
                                  connect this machine to a hub through your browser: [hub] url, or asks for the kebbie
                                  hub or your own (tested, then saved as [hub] url); then goes by [machine] name, which
                                  --name sets, or asks for it in a terminal; shows a card with a QR code, the code to
                                  check and the time left, ⏎ opens the browser, c copies the link, and waits for you to
                                  approve it there; the browser hands over your account's key, and the board is sealed
                                  to it, so any phone or browser you sign in on with your passkey reads it; the keeper
                                  posts it when it changes and every minute; H on the board does the same; yours only
  kebbie hub join <url> <code> [--name <name>]
                                  join a kebbie hub with a code from kebbie-hub admin join-code, for scripts: makes
                                  this machine's keys, kept in kebbie's state and never printed; it goes by [machine]
                                  name, which --name sets, or asks for it in a terminal (the short host name
                                  otherwise); yours only
  kebbie hub move <url>           the hub moved: post there once <url> answers as a hub; move only to a hub you run or trust;
                                  a redirect to another host is never followed by itself; yours only
  kebbie hub leave                leave the hub: remove this machine's keys, token and pinned account key
  kebbie hub devices [approve|deny <name>]
                                  the devices that sent this machine commands through the hub, with whether each may
                                  make changes here (hub.trust); approve lets a waiting device in and releases what it
                                  sent, deny keeps it view only; a name two devices share takes the id; approve and
                                  deny are yours only
  kebbie doctor [--all] [--plain] [--fix]
                                  check that this machine has what kebbie needs, with the fix for each gap; checks
                                  config.toml and every repo config, and whether tasks run in the sandbox
                                  (task.sandbox; on Linux it needs bubblewrap, socat and the seccomp filter), and
                                  whether open tasks' hooks run a kebbie that is there; in a terminal it shows what
                                  needs you first and one line per group, --all every check; --plain, NO_COLOR or
                                  output that is not a terminal prints one ok|skip|warn|fail line per check with its
                                  fix: lines; --fix first links kebbie in
                                  herdr again when herdr links it from a folder that is gone (then starts the board
                                  and the keeper), installs kebbie's push block again in each worktree that still
                                  has an earlier one, and offers the [vault] command line doctor suggests, written to
                                  kebbie's config.toml only on your y
  kebbie setup [--yes]            the setup guide in six steps: this machine's name; the agents it found (Claude Code,
                                  Codex), each with its version, sign-in and plugin, ticked to use; the vault, read
                                  from the vault command's own answer (or mindin's installer offered when none
                                  answers); the backlog's sources; error signals; and a review that lists every
                                  write, grouped by tool: kebbie's config.toml, each ticked agent's plugin, approval
                                  rules and vault entry, herdr's keys and the doctor warnings setup fixes itself;
                                  nothing is written before ⏎ there; ends with the doctor's count, what is left for
                                  you, and the hub as an offer (h); safe to run again, from this machine's values
                                  (--yes applies the defaults and prints each write; a run without a terminal only
                                  links kebbie onto PATH, installs or updates its plugins and names the rest)
  kebbie setup mindin             the guide at its mindin step (kebbie setup vault too); without a terminal, show the
                                  vault command found, or the line that installs mindin
  kebbie setup claude [--yes]     the guide at its Agents step; with --yes or without a terminal, install or update
                                  kebbie's Claude Code plugin (with --yes also the mindin plugin when kebbie's vault
                                  is on), naming the rest without --yes
  kebbie setup codex [--yes] [--uninstall]
                                  the guide at its Agents step; with --yes or without a terminal, install or update
                                  kebbie's plugin in Codex's plugin cache, and with --yes also the rules file that
                                  lets kebbie's own task commands through and the vault server in Codex's
                                  config.toml when kebbie's vault is on, each printed (--uninstall removes the
                                  plugin, on your y)
  kebbie restart [--all]          restart, with claude --resume or codex resume in its own pane and with its own
                                  flags, each Claude session or Codex task that runs older code than is installed
                                  (Claude Code, Codex, a plugin, MCP servers, kebbie) and is idle, not the pane you
                                  are in and without background work (that one is asked about on the board); a task
                                  gets its role written anew, and one running without it counts as stale; --all
                                  every idle one; works with [restart] auto = false
  kebbie keeper                   the keeper: one background kebbie per machine that runs the routines (stale-session
                                  restarts, the update check, held messages, delivery checks of typed prompts, the
                                  scheduled routines, rebasing the tasks that follow main, starting queued tasks) with no
                                  board open; herdr's
                                  startup, the board and kebbie update start it ([keeper] enabled = false hands them to
                                  the board) (--start starts it
                                  detached unless one runs, --status shows its pid, binary, uptime and each routine's
                                  last run, --stop stops it)
  kebbie issues [--json] [--all]  the bugs in kebbie you ran into and your wishes for it, saved on this machine (open
                                  ones; --all every status): id, kind, status, the version they were filed on, GitHub link
  kebbie issue add --kind bug|wish --title <title> [<text>|-]
                                  save one, the text from the argument or stdin: what happened, what you expected,
                                  how to reproduce; the user's or the lead's (a task tells the lead)
  kebbie issue hold <line> | --take
                                  a note of what kebbie did, held on this machine; the lead saves issues itself and
                                  holds nothing; one at a time, a new one replaces it, and it is never an issue, offered
                                  or sent; --take prints it and clears it; nothing is held with [issues] propose = false
  kebbie issue list [--json] [--all]
                                  the same as kebbie issues
  kebbie issue show|retry <id>    print one; retry marks it worth trying again
  kebbie issue close <id> fixed|wontfix|duplicate
  kebbie issue reopen <id>        open a closed one again, noted as come back on this build
  kebbie issue link <id> <number|url>
                                  tie it to its GitHub issue
  kebbie issue send <id>          optional: print the text and a prefilled new-issue URL on GitHub (shortened past GitHub's
                                  limit), and open it in the browser for you to check and submit; nothing is sent
                                  without your Submit (kebbie update looks the issues up with gh, and the keeper
                                  rechecks each open one filed on older code against the new commits and closes
                                  the ones they plainly fix)
  kebbie issue report <id>        show a bug or wish about kebbie as it would go to kebbie's maintainers (paths under
                                  your home as ~, no repo names, remote URLs or tokens) and send it on your y, signed with
                                  this install's key; the board counts each new one in its header and lists them under
                                  Work ([report] text = \"never\" hides the offer); sent once, and the issue keeps the report's id
  kebbie issue report --all       show every bug and wish waiting to go and send them all on one y, 5 at once and
                                  then 5 every 5 minutes, waiting out a busy endpoint; says which went, which had gone
                                  and which failed
  kebbie issue report --always | --ask
                                  in your own terminal: let kebbie send each bug or wish saved here without asking, redacted,
                                  each send a line under messages (with [report] text = \"always\" in config.toml);
                                  --ask asks again before every one
  kebbie update                   update everything to this machine's channel ([update] channel: release, the
                                  highest vX.Y.Z tag whose release binary is published, or main, origin's default
                                  branch): the herdr plugin (the release's binary; built from source only on main and
                                  with --from), the Claude Code plugin, the vault and Codex plugins when installed; list each
                                  version before → after, and restart each Claude session that is idle and not the
                                  pane you are in with claude --resume (the rest follow when idle; [restart] auto =
                                  false restarts none);
                                  every other running session gets a message, held while it is mid-turn, with what
                                  changed for it since it started: new or changed role text, skills and commands
                                  (--check changes nothing: fetches and shows the installed binary's version and
                                  commit against the channel's latest; the keeper checks every 6 hours and the
                                  board shows ↑ when there is a newer one, U updates;
                                  --from <branch or path> installs that branch on origin or that checkout's commits
                                  until --stable returns to the channel)

With the mindin plugin installed, enabled and configured, the vault holds each task: start opens the task's note
(or claims the vault backlog note it starts from), edits wait until the note's Problem is written (with a vault
that has note templates, the task template's required sections), push writes the repo's log line from the
commit subjects, done waits for the note's solution and decisions (or those sections) and then closes it, and
reset puts it back in the backlog. Without the plugin none of this runs.

Without a name, land, follow, park, unpark, review, evidence, push, stage, unstage, done, drop and reset act on the task whose worktree you are in.
-C <dir> runs as if started in <dir>. kebbie --version (or kebbie version) prints kebbie main on the main channel
and the version, such as kebbie 0.27.0, on the release channel.";

struct Arguments {
    positionals: Vec<String>,
    flags: Vec<String>,
    values: Vec<(String, String)>,
}

impl Arguments {
    fn parse() -> Self {
        Self::from(std::env::args().skip(1))
    }

    fn from(mut input: impl Iterator<Item = String>) -> Self {
        let mut arguments = Self { positionals: Vec::new(), flags: Vec::new(), values: Vec::new() };
        while let Some(argument) = input.next() {
            if argument == "--" {
                arguments.positionals.extend(input.by_ref());
                break;
            }
            if ["--pane", "-C", "--repo", "--from", "--mode", "--state", "--next", "--backlog", "--option", "--recommend", "--plan", "--mock", "--open-question", "--image", "--card", "--through", "--to", "--priority", "--get", "--title", "--id", "--at", "--every", "--kind", "--prompt", "--after", "--after-push", "--verify-after-push", "--test-url", "--profile", "--why", "--name", "--until", "--recipe", "--step", "--on", "--on-lead", "--task", "--id", "--subtask", "--because", "--prepares", "--before", "--verify", "--stage", "--red-cause", "--search", "--send", "--fetch", "--out", "--answered", "--note", "--project", "--host", "--port"].contains(&argument.as_str()) {
                arguments.values.push((argument, input.next().unwrap_or_default()));
            } else if argument.starts_with('-') {
                arguments.flags.push(argument);
            } else {
                arguments.positionals.push(argument);
            }
        }
        arguments
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(flag, _)| flag == name).map(|(_, value)| value.as_str())
    }

    fn values_of(&self, name: &str) -> Vec<&str> {
        self.values.iter().filter(|(flag, _)| flag == name).map(|(_, value)| value.as_str()).collect()
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|flag| flag == name)
    }

    fn positional(&self, index: usize) -> Option<&str> {
        self.positionals.get(index).map(String::as_str)
    }

    fn rest(&self, from: usize) -> &[String] {
        self.positionals.get(from..).unwrap_or_default()
    }

    // A command that takes words as text refuses a flag it does not know, so a word that starts with - is never dropped or read as a switch.
    fn only(&self, command: &str, flags: &[&str]) -> Result<()> {
        let unknown = self.flags.iter().map(String::as_str).chain(self.values.iter().map(|(flag, _)| flag.as_str()).filter(|flag| *flag != "-C")).find(|flag| !flags.contains(flag));
        match unknown {
            Some(flag) => Err(format!("kebbie {command} does not know {flag}; a word that starts with - goes after --: kebbie {command} -- \"{flag} …\"")),
            None => Ok(()),
        }
    }
}

fn table(cwd: &Path) -> Result<String> {
    let rows = tasks::list(cwd)?;
    if rows.is_empty() {
        return Ok("No pooled worktrees yet; kebbie start <name> creates the first.".to_string());
    }
    Ok(rows.iter().map(|row| {
        let slot = row["slot"].as_str().unwrap_or_default();
        let setup = row["setup"].as_str().unwrap_or("not set up");
        let setup = row["port"].as_u64().map_or(setup.to_string(), |port| format!("port {port} · {setup}"));
        if row["free"].as_bool() == Some(true) {
            return format!("{slot:<22} free  · {setup}");
        }
        let task = row["task"].as_str().unwrap_or("(not free: uncommitted changes)");
        format!("{slot:<22} {task}  {} changed  ↑{} ↓{}  · {setup}", row["changed"], row["ahead"], row["behind"])
    }).collect::<Vec<_>>().join("\n"))
}

// Only the user's own start moves them; one the lead or a task makes leaves them where they are unless it asks for --focus.
fn takes_focus(focus: bool, no_focus: bool, caller: &permit::Caller) -> bool {
    focus || (!no_focus && matches!(caller, permit::Caller::User))
}

// A file argument names a file from the folder the command was typed in, which for a task may be its temp folder, never its worktree.
fn typed_file(typed: &std::path::Path, value: Option<&str>) -> Option<String> {
    value.map(|value| if value.trim().starts_with(questions::VAULT_PLAN) { value.to_string() } else { typed.join(value.trim()).display().to_string() })
}

fn run(arguments: &Arguments) -> Result<String> {
    let typed = match arguments.value("-C") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    let cwd = peers::worktree_at(&typed);
    if arguments.flag("-h") || arguments.flag("--help") {
        return Ok(USAGE.to_string());
    }
    if let Some(command) = arguments.positional(0).filter(|command| dev::hidden(command)) {
        return Err(format!("Unknown command \"{command}\"\n\n{USAGE}"));
    }
    let name = arguments.positional(1);
    match arguments.positional(0) {
        None if arguments.flag("--version") => Ok(shown_kebbie()),
        Some("version") if arguments.flag("--built") => Ok(version(env!("KEBBIE_BUILT_FROM"))),
        Some("version") => Ok(shown_kebbie()),
        Some("start") => {
            let name = name.ok_or("kebbie start needs a task name")?;
            let mut repos = arguments.values_of("--repo").into_iter().map(repo::locate).collect::<Result<Vec<_>>>()?;
            if repos.is_empty() {
                repos.push(cwd);
            }
            let caller = permit::caller();
            let state = lead::state_dir()?;
            let addresses = tasks::slug(name).map(|task| repos.iter().map(|repo| peers::address(&task, &repo::name_of(repo))).collect::<Vec<_>>())?;
            let recipe = recipe::asked_of(&caller, arguments.value("--recipe"), addresses.iter().all(|address| recipe::load(&state, address).is_some()))?;
            projects::may_start_in(&caller, arguments.value("--project"))?;
            let project = arguments.value("--project").map(|project| projects::taking(&state, project, &addresses)).transpose()?;
            let mut prompt = arguments.rest(2).join(" ");
            if let Some((recipe, why)) = recipe.as_ref().filter(|_| !prompt.trim().is_empty()) {
                prompt = format!("{prompt}\n\n{}", recipe::prompt_line(recipe, why)).trim_start().to_string();
            }
            let prompt = (!prompt.is_empty()).then_some(prompt.as_str());
            let keep = |started: &[bool], queued: bool| {
                if caller == permit::Caller::Lead && started.iter().any(|started| *started) {
                    word::take_cause(&state, messages::now());
                }
                for error in projects::join_started(&state, &addresses, started, project.as_deref()) {
                    eprintln!("kebbie: {error}");
                }
                let Some((name, why)) = &recipe else { return };
                for (address, _) in addresses.iter().zip(started).filter(|(_, started)| **started) {
                    let kept = recipe::save(&state, address, &recipe::Recipe { name: name.clone(), why: why.clone(), by: recipe::by(&caller).to_string() });
                    if let Err(error) = kept.and_then(|_| if queued { Ok(()) } else { recipe::note_started(&state, address, messages::now()) }) {
                        eprintln!("kebbie: the recipe of {address} was not kept: {error}");
                    }
                }
            };
            let after = arguments.values_of("--after");
            let starts_at = arguments.value("--at").map(|text| crate::when::parse(text, messages::now(), &crate::recover::local_offset)).transpose().map_err(|error| format!("--at: {error}"))?;
            let overlap = !arguments.flag("--now") && arguments.value("--from").is_none() && prompt.is_some_and(tasks::prompt_names_files);
            if !after.is_empty() || starts_at.is_some() || overlap {
                if arguments.value("--from").is_some() {
                    return Err("kebbie start --after and --at start from the default branch, so they take no --from".to_string());
                }
                if let Some(queued) = tasks::queue_as(&projects::queues_as(&caller), &repos, &tasks::QueueAsked { name, prompt: prompt.unwrap_or_default(), after: &after, mode: arguments.value("--mode"), profile: arguments.value("--profile"), backlog: arguments.value("--backlog"), title: None, why: arguments.value("--why"), starts_at, overlap, after_out_of_the_way: false })? {
                    keep(&vec![true; repos.len()], true);
                    return Ok(queued);
                }
            }
            tasks::refuse_queued_name(name)?;
            let options = tasks::Start { prompt, focus: takes_focus(arguments.flag("--focus"), arguments.flag("--no-focus"), &permit::caller()), from: arguments.value("--from"), mode: arguments.value("--mode"), profile: arguments.value("--profile"), backlog: arguments.value("--backlog"), note: !arguments.flag("--no-note"), anyway: arguments.flag("--anyway") };
            // One task across repos: a half per repo, the first one focused.
            let started: Vec<Result<String>> = repos.iter().enumerate()
                .map(|(index, repo)| tasks::start(repo, name, &tasks::Start { focus: options.focus && index == 0, ..options }))
                .collect();
            keep(&started.iter().map(Result::is_ok).collect::<Vec<_>>(), false);
            let report = started.iter().map(|result| match result { Ok(text) | Err(text) => text.as_str() }).collect::<Vec<_>>().join("\n");
            if started.iter().any(Result::is_err) { Err(report) } else { Ok(report) }
        }
        Some("after") => tasks::after_command(arguments.rest(1), arguments.flag("--now"), arguments.flag("--drop"), arguments.value("--at"), arguments.value("--note")),
        Some("move") => {
            let name = name.ok_or("kebbie move needs a task name")?;
            tasks::move_work(&cwd, name, arguments.rest(2), arguments.value("--pane"), !arguments.flag("--no-focus"))
        }
        Some("list") if arguments.flag("--json") => {
            serde_json::to_string_pretty(&tasks::list(&cwd)?).map_err(|error| error.to_string())
        }
        Some("list") => table(&cwd),
        Some("status") if arguments.flag("--json") => {
            let (items, checkouts) = status::gather_with_checkouts()?;
            let items: Vec<serde_json::Value> = items.iter().map(status::Item::to_json).collect();
            let checkouts: Vec<serde_json::Value> = checkouts.iter().map(status::Checkout::to_json).collect();
            let comments: Vec<serde_json::Value> = comments::board().iter().map(comments::Comment::to_json).collect();
            serde_json::to_string_pretty(&serde_json::json!({ "away_since": permit::away_since(), "items": items, "checkouts": checkouts, "comments": comments })).map_err(|error| error.to_string())
        }
        Some("status") => status::text(),
        Some("next") => next::print(),
        Some("board") if arguments.value("--project").is_some() => board::run(false, arguments.value("--project").map(str::to_string)),
        Some("board") => setup_guide::board(arguments.flag("--overlay")),
        Some("areas") => areas::print(),
        Some("routes") => Ok(routes::print(arguments.flag("--plain-http"))),
        Some("lead") if arguments.flag("--first") => lead::keep_first(),
        Some("lead") if arguments.flag("--curtain") => lead::curtain(arguments.value("--why").unwrap_or(lead::UNNAMED_WHY)),
        Some("lead") if arguments.flag("--restart") => lead::restart(arguments.flag("--anyway"), arguments.flag("--fresh"), arguments.flag("--handover"), arguments.value("--why").unwrap_or(lead::UNNAMED_WHY)),
        Some("handover") => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("kebbie handover: stdin: {error}"))?;
            lead::save_handover(&text)
        }
        Some("lead") if arguments.flag("--renew-board") => lead::renew_board(),
        Some("lead") if arguments.flag("--revive-board") && arguments.flag("--wait") => lead::revive_board(),
        Some("lead") if arguments.flag("--revive-board") => lead::revive_board_detached(),
        Some("lead") if arguments.flag("--toggle-chat") => lead::toggle_chat(),
        Some("lead") => lead::toggle(),
        Some("focus") => lead::focus_toggle().map(|_| String::new()),
        Some("peers") => peers::peers(&cwd),
        Some("tell") => {
            // Taken as given, since a message can start with "-"; only --force or --steer right after tell is a flag.
            let after: Vec<String> = std::env::args().skip_while(|argument| argument != "tell").skip(1).collect();
            let flag = after.first().map(String::as_str).filter(|argument| matches!(*argument, "--force" | "--steer"));
            let after = &after[usize::from(flag.is_some())..];
            let to = after.first().ok_or("kebbie tell needs a recipient: a task, task@repo or lead")?;
            let text = messages::tell_text(&after[1..], &mut std::io::stdin())?;
            match flag {
                Some("--force") => messages::tell_forced(to, Some(&text)),
                Some(_) => messages::tell_steered(to, Some(&text)),
                None => messages::tell(&cwd, to, &text),
            }
        }
        Some("side") => {
            let after: Vec<String> = std::env::args().skip_while(|argument| argument != "side").skip(1).collect();
            match after.first().map(String::as_str) {
                None => Ok(side::list()),
                Some("--bring") => side::bring(after.get(1).ok_or("kebbie side --bring needs the answer's id, as kebbie side lists it")?),
                Some("--drop") => side::drop(after.get(1).ok_or("kebbie side --drop needs the answer's id, as kebbie side lists it")?).map(|_| "Dropped that answer from your list.".to_string()),
                Some(to) => side::ask(to, &messages::tell_text(&after[1..], &mut std::io::stdin())?),
            }
        }
        Some("release") => messages::tell_forced(name.ok_or("kebbie release needs the task whose held messages go through")?, None),
        Some("server") => arguments.only("server", &["--stop"]).and_then(|_| dev_server::command(&cwd, arguments.flag("--stop"))),
        Some("report") => report::report(&cwd, arguments.value("--state"), arguments.value("--next"), typed_file(&typed, arguments.value("--card")).as_deref(), &arguments.values_of("--after"), arguments.value("--after-push"), arguments.value("--verify-after-push"), arguments.value("--red-cause"), arguments.value(test_url::FLAG), &arguments.rest(1).join(" ")),
        Some("obstacle") if arguments.flag("--investigate") => obstacle::run(&cwd),
        Some("obstacle") => arguments.only("obstacle", &["--on"]).and_then(|_| obstacle::raise(&cwd, arguments.value("--on"), &arguments.rest(1).join(" "))),
        Some("obstacles") if name == Some("decide") => {
            let task = arguments.positional(2).ok_or("kebbie obstacles decide needs the task: kebbie obstacles decide <task> [--id <id>] \"<decision>\"")?;
            obstacle::decide(task, arguments.value("--id"), &arguments.rest(3).join(" "))
        }
        Some("obstacles") => obstacle::list(name, arguments.flag("--json")),
        Some("costs") => arguments.only("costs", &["--days"]).and_then(|_| arguments.value("--days").map_or(Ok(7), |days| days.parse::<u64>().map_err(|_| format!("--days takes a whole number of days, not {days}"))).and_then(helper_cost::run)),
        Some("discuss") => arguments.only("discuss", &["--close", "--task"]).and_then(|_| discussion::command(&cwd, arguments.flag("--close"), arguments.value("--task"), &arguments.rest(1).join(" "))),
        Some("found") => found::command(arguments.rest(1), arguments.flag("--json")),
        Some("ask") if arguments.value("--verify").is_some() => arguments.only("ask", &["--verify"]).and_then(|_| kebbie_questions::ask_from_task(&cwd, arguments.value("--verify").unwrap_or_default())),
        Some("ask") if arguments.value(secrets::FLAG).is_some() => arguments.only("ask", &[secrets::FLAG]).and_then(|_| questions::ask_secret(&cwd, arguments.value(secrets::FLAG).unwrap_or_default(), &arguments.rest(1).join(" "))),
        Some("ask") => {
            arguments.only("ask", &["--option", "--recommend", "--plan", "--mock", project_questions::FLAG, question_images::FLAG, "-"])?;
            let mut text = String::new();
            if arguments.flag("-") {
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("kebbie ask: stdin: {error}"))?;
            } else {
                text = arguments.rest(1).join(" ");
            }
            questions::ask(&cwd, (&arguments.values_of("--option"), arguments.value("--recommend"), arguments.value(project_questions::FLAG)), typed_file(&typed, arguments.value("--plan")).as_deref(), arguments.value("--mock"), (&arguments.values_of(question_images::FLAG), &typed), &text)
        }
        Some("notify") => {
            let text: Vec<String> = std::env::args().skip_while(|argument| argument != "notify").skip(1).collect();
            notify::notify(&cwd, &text.join(" "))
        }
        Some("answered") => {
            let to = name.ok_or("kebbie answered needs the task whose question is settled")?;
            let mut answer: Vec<String> = std::env::args().skip_while(|argument| argument != "answered").skip(2).collect();
            let asked = answer.iter().position(|argument| argument == "--asked").map(|at| answer.drain(at..(at + 2).min(answer.len())).nth(1).ok_or("kebbie answered --asked needs the user's words deciding it"));
            questions::answered(to, &answer.join(" "), asked.transpose()?.as_deref())
        }
        Some("decide") => {
            let to = name.ok_or("kebbie decide needs the task whose question you answer")?;
            let answer: Vec<String> = std::env::args().skip_while(|argument| argument != "decide").skip(2).collect();
            questions::decide(to, &answer.join(" "))
        }
        Some("choose") => menu::choose(name, arguments.positional(2), arguments.value("--prompt")),
        Some("defer") => questions::defer(name.ok_or("kebbie defer needs the task whose question waits for the user")?),
        Some("away") => permit::away(name),
        Some("hook") => {
            let mut input = String::new();
            let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
            if arguments.flag("--review") {
                return Ok(review::guard(&input));
            }
            if name == Some("evidence") {
                return Ok(arguments.positional(2).map(|address| evidence::hook(address, &input)).unwrap_or_default());
            }
            if name == Some("word") {
                return Ok(word::hook(&input));
            }
            if name == Some("lead-runs") {
                return Ok(lead_runs::hook(&input));
            }
            if name == Some("lead-memory") {
                return Ok(lead::tool_hook(&input));
            }
            if name == Some("builds") {
                return Ok(builds::hook());
            }
            if name == Some("secrets") {
                return Ok(secrets::hook(arguments.positional(2)));
            }
            if name == Some("inbox") {
                return Ok(arguments.positional(2).map(|address| inbox::hook(address, &input)).unwrap_or_default());
            }
            if name == Some("files") {
                return Ok(sandbox::file_hook(std::env::args().next().as_deref(), arguments.positional(2), arguments.positional(3), arguments.positional(4), &input));
            }
            if name == Some("gate") {
                // A task started by an older kebbie still runs this hook until its restart; every edit goes through.
                return Ok(String::new());
            }
            if name == Some("push-guard") {
                return Ok(push_guard::hook(&input, kube_guard::Cluster::flagged(arguments.flag("--kube"), arguments.flag("--own-cluster"))));
            }
            if name == Some("codex") {
                return Ok(agent::codex::hook(&input));
            }
            let _ = messages::flush();
            Ok(report::hook(&input))
        }
        Some("messages") if arguments.flag("--print") => Ok(messages::print(30)),
        Some("messages") if arguments.flag("--unread") => {
            let _ = messages::flush();
            messages::unread_for_lead()
        }
        Some("messages") => messages::run(),
        Some("backlog") if arguments.flag("--write-run") => backlog_writer::run(),
        Some("backlog") if arguments.positional(1) == Some("save") => backlog::save(),
        Some("backlog") if arguments.positional(1) == Some("filed") => backlog_file::filed(arguments.positional(2).unwrap_or_default(), arguments.positional(3)),
        Some("backlog") if arguments.positional(1) == Some("write") => backlog_file::write_out_cli(arguments.positional(2).unwrap_or_default()),
        Some("backlog") if arguments.positional(1) == Some("template") => item_template::shown(arguments.flag("--local"), arguments.flag("--vault"), arguments.flag("--json")),
        Some("backlog") if arguments.positional(1) == Some("add") => backlog_file::add(arguments.value("--priority"), arguments.value("--repo"), arguments.rest(2), arguments.flag("-")),
        Some("backlog") if arguments.value("--search").is_some() => backlog::search(arguments.value("--search")),
        Some("backlog") => backlog::show(),
        Some("land") => tasks::land(&cwd, name),
        Some("follow") => tasks::follow(&cwd, arguments.rest(1)),
        Some("park") => tasks::park(&cwd, name, arguments.value("--until")),
        Some("recipe") => arguments.only("recipe", &[]).and_then(|_| recipe::command(&cwd, arguments.rest(1))),
        Some("project") => arguments.only("project", &["--from", "--repo"]).and_then(|_| projects::command(arguments.rest(1), arguments.value("--from"), &arguments.values_of("--repo"))),
        Some("unpark") => tasks::unpark(&cwd, name),
        Some("promise") => arguments.only("promise", &["--after", "--at", "--answered"]).and_then(|_| tasks::promise(arguments.rest(1), &arguments.values_of("--after"), arguments.value("--at"), arguments.value("--answered"))),
        Some("promises") => arguments.only("promises", &[]).and_then(|_| tasks::promises()),
        Some("wait") => tasks::wait(&cwd, name, &arguments.values_of("--on"), arguments.value("--on-lead"), arguments.flag("--off"), arguments.rest(2)),
        Some("push") if arguments.flag("--cancel") => tasks::cancel_push(&cwd, name),
        Some("push") => tasks::push(&cwd, name, arguments.value("--through"), arguments.value("--through").is_some(), arguments.flag("--anyway"), arguments.value("--to")),
        Some("try") if arguments.flag("--off") => tasks::unstage(&cwd, name),
        Some("try") => tasks::stage(&cwd, name, true),
        Some(old @ ("stage" | "unstage")) => {
            eprintln!("kebbie {old} is now kebbie try{}; the old name goes in a later release.", if old == "unstage" { " --off" } else { "" });
            if old == "stage" { tasks::stage(&cwd, name, true) } else { tasks::unstage(&cwd, name) }
        }
        Some("tidy") => tasks::tidy(&cwd, Some(name.ok_or("kebbie tidy needs a task name")?), &arguments.rest(2).join(" ")),
        Some("review") if arguments.flag("--show") => arguments.only("review --show", &["--show"]).and_then(|_| review::show(&cwd, name)),
        Some("review") if arguments.flag("--run") && arguments.flag("--rules") => rules_check::run(&cwd),
        Some("review") if arguments.flag("--run") => review::run(&cwd),
        Some("review") if arguments.flag("--second-opinion") => review::run_second(&cwd),
        Some("review") if arguments.flag("--assess") => assessment::run(&cwd),
        Some("review") if arguments.flag("--weigh-verify") => verify_weigh::run(&cwd),
        Some("review") if arguments.flag("--withdraw") => review::withdraw(&cwd, name),
        Some("review") if arguments.flag("--confirm") => review::confirm(&cwd, name, &arguments.rest(2).join(" ")),
        Some("review") if arguments.flag("--view") => board::review::run(Path::new(name.ok_or("kebbie review --view needs the review's folder")?)),
        Some("review") if arguments.flag("--last") => review::request(&cwd, name, review::Request::Last),
        Some("review") if arguments.flag("--second-only") => review::request(&cwd, name, review::Request::SecondOnly),
        Some("review") if arguments.flag("--second") => review::request(&cwd, name, review::Request::WithSecond),
        Some("review") => review::request(&cwd, name, review::Request::Review),
        Some("evidence") => evidence::print(&cwd, name, arguments.flag("--json")),
        Some(command @ ("subtasks" | "steps")) => arguments.only(command, &["--json", "--because", "--prepares", "--stage"]).and_then(|_| tasks::subtasks(&cwd, arguments.rest(1), &tasks::SubtasksAsked { because: arguments.value("--because"), prepares: arguments.value("--prepares"), stage: arguments.value("--stage"), as_json: arguments.flag("--json") })),
        Some("stages") => arguments.only("stages", &["--json"]).and_then(|_| tasks::stages(&cwd, arguments.rest(1), arguments.flag("--json"))),
        Some("order") if arguments.flag("--run-tests") => commit_tests::run(&cwd),
        Some("order") => arguments.only("order", &["--json", "--before", "--because"]).and_then(|_| tasks::order(&cwd, arguments.rest(1), &tasks::OrderAsked { before: arguments.value("--before"), because: arguments.value("--because"), as_json: arguments.flag("--json") })),
        Some("accepted") => tasks::accepted_shown(&cwd, name, arguments.flag("--json")),
        Some("accept") => tasks::accept(&cwd, name, arguments.positional(2), arguments.value("--subtask").or(arguments.value("--step")), !arguments.flag("--withdraw")),
        Some("approve") => tasks::approve(&cwd, Some(name.ok_or("kebbie approve needs a task name")?)),
        Some("ci") if name == Some("tick") => ci::tick_cli(),
        Some("ci") if name == Some("dismiss") => tasks::dismiss_ci(&cwd, arguments.positional(2), arguments.value("--why")),
        Some("ci") if name == Some("outside") => tasks::ci_outside(&arguments.rest(2).join(" ")),
        Some("ci") if name == Some("fixer") => match (arguments.positional(2), arguments.positional(3)) {
            (Some(red), Some(fix)) => ci::name_fixer(red, fix),
            _ => Err("kebbie ci fixer <task@repo whose CI is red> <task that fixes it>".to_string()),
        },
        Some("ci") if name.is_some() => Err("kebbie ci knows tick, outside, dismiss and fixer: kebbie ci [--json], kebbie ci tick, kebbie ci outside \"<reason>\", kebbie ci dismiss <task> [--why <reason>] or kebbie ci fixer <task@repo whose CI is red> <task that fixes it>".to_string()),
        Some("ci") => Ok(ci::list(&lead::state_dir()?, arguments.flag("--json"))),
        Some("comments") => Ok(comments::list(&lead::state_dir()?, arguments.flag("--json"))),
        Some("comment") => comment(arguments, name),
        Some("mock") if name == Some("read") && arguments.flag("--run") => mock::run(arguments.positional(2).ok_or("kebbie mock read --run needs the question's id")?),
        Some("routines") if name == Some("tick") => routines::tick_cli(),
        Some("routines") if name.is_some() => Err("kebbie routines knows tick: kebbie routines [--json] or kebbie routines tick".to_string()),
        Some("routines") => routines::list(arguments.flag("--json")),
        Some("routine") if name == Some("run") => routines::run_now(arguments.positional(2).ok_or("kebbie routine run needs the routine's id; kebbie routines lists them")?),
        Some("routine") if name == Some("ok") => routines::ok(&cwd, &arguments.rest(2).join(" ")),
        Some("routine") if name == Some("add") => routine_file::add_cli(&routine_file::Asked {
            title: arguments.value("--title"), id: arguments.value("--id"), repo: arguments.value("--repo"), at: arguments.value("--at"), every: arguments.value("--every"),
            mode: arguments.value("--mode"), push: arguments.flag("--push"), paused: arguments.flag("--paused"), profile: arguments.value("--profile"), prompt: &arguments.rest(2).join(" "),
        }),
        Some("routine") => Err("kebbie routine knows add, run <id> and ok <summary>".to_string()),
        Some("done") if arguments.flag("--landed") => tasks::landed_tick_cli(),
        Some("done") => tasks::done(&cwd, name),
        Some("drop") => tasks::drop(&cwd, name, arguments.flag("--force")),
        Some("reset") => tasks::reset(&cwd, name),
        Some("link") if name.is_none() => jobs::link::list_cli(),
        Some("link") => {
            let name = name.ok_or("kebbie link needs a task name and the item")?;
            tasks::link(&cwd, name, &arguments.rest(2).join(" "))
        }
        Some("docs") => docs::print(arguments.rest(1)),
        Some("job") if name == Some("run") => jobs::run(&cwd, arguments.positional(2)),
        Some("job") if name == Some("suggest") => jobs::suggest(&cwd, arguments.flag("--all")),
        Some("job") => Err("kebbie job run <name> runs the repo's job of that name on another machine of your hub account; kebbie job run lists the repo's jobs; kebbie job suggest [--all] lists the commands kebbie run --on ran more than once".to_string()),
        Some("profiles") => profiles::print(arguments.flag("--json")),
        Some("journeys") => arguments.only("journeys", &["--host", "--port"]).and_then(|()| journey_page::cli(arguments.value("--host"), arguments.value("--port"))),
        Some("hub") => hub::cli(name, arguments.rest(2), arguments.value("--name")),
        Some("config") if name == Some("edit") => settings_page::edit(&cwd, arguments.value("--repo")),
        Some("config") if arguments.flag("--check") => config::check_reads(),
        Some("config") => match arguments.value("--get") {
            Some(key) => config::get(key),
            None => config::show(&cwd, arguments.value("--repo")),
        },
        Some("issues") => Ok(issues::list_watched(&issues::dir(&lead::state_dir()?), arguments.flag("--all"), arguments.flag("--json"), dev::on())),
        Some("fault") => {
            let words: Vec<String> = std::env::args().skip_while(|argument| argument != "fault").skip(1).collect();
            match words.as_slice() {
                [answer, case, said @ ..] if answer == "answer" && !said.is_empty() => faults::question::answer(case, &messages::tell_text(said, &mut std::io::stdin())?),
                [withdraw, case] if withdraw == "withdraw" => faults::withdraw(case),
                _ => faults::report(&messages::tell_text(&words, &mut std::io::stdin())?),
            }
        }
        Some("faults") if arguments.flag("--watch") => faults::watch::run(),
        Some("faults") if arguments.flag("--json") => Ok(issues::list_watched(&issues::dir(&lead::state_dir()?), arguments.flag("--all"), true, true)),
        Some("faults") => {
            let state = lead::state_dir()?;
            Ok(format!("{}\n\n{}", faults::pending_lines(&state), issues::list_watched(&issues::dir(&state), arguments.flag("--all"), false, true)))
        }
        Some("issue") => issue(arguments, name),
        Some("setup") if matches!(name, Some("mindin" | "vault")) => setup::vault(),
        Some("setup") if name == Some("codex") => setup::codex(arguments.flag("--uninstall"), arguments.flag("--yes")),
        Some("setup") if name == Some("claude") => setup::claude(arguments.flag("--yes")),
        Some("setup") if name.is_none() => setup::install(arguments.flag("--yes")),
        Some("setup") => Err("kebbie setup knows claude, codex and mindin: kebbie setup, kebbie setup claude [--yes], kebbie setup codex [--yes] [--uninstall], kebbie setup mindin".to_string()),
        Some("restart") => restart::now_cli(arguments.flag("--all")),
        Some("keeper") if arguments.flag("--status") => keeper::status_cli(),
        Some("keeper") if arguments.flag("--stop") => keeper::stop(),
        Some("keeper") if arguments.flag("--start") => keeper::start(),
        Some("keeper") => keeper::run(),
        Some("update") if arguments.flag("--check") => Ok(update::check(&doctor::Env::current().claude_dir)),
        Some("update") if arguments.flag("--finish") => update::finish(&doctor::Env::current().claude_dir, std::env::var_os(update_progress::ENV).map(std::path::PathBuf::from).as_deref()).map(|lines| lines.join("\n")),
        Some("update") => {
            let request = match (arguments.value("--from"), arguments.flag("--stable")) {
                (Some(_), true) => return Err("kebbie update takes --from <branch or path> or --stable, not both".to_string()),
                (Some(from), false) => release::Request::From(from.to_string()),
                (None, true) => release::Request::Stable,
                (None, false) => release::Request::Channel,
            };
            update::run(&doctor::Env::current().claude_dir, true, &request).map(|outcome| {
                let state = lead::state_dir().ok();
                let fixed = state.as_deref().and_then(|state| issue_recheck::for_update(state, outcome.started, &outcome.summary.head, messages::now()));
                if let (Some(state), Some(fixed)) = (state.as_deref(), fixed.as_ref()) {
                    let _ = issue_recheck::dismiss(state, fixed, messages::now());
                }
                update::text(&outcome, &fixed.map(|fixed| fixed.bugs).unwrap_or_default())
            })
        }
        None | Some("help") => Ok(USAGE.to_string()),
        Some(other) => Err(format!("Unknown command \"{other}\"\n\n{USAGE}")),
    }
}

fn comment(arguments: &Arguments, action: Option<&str>) -> Result<String> {
    let state = lead::state_dir()?;
    let id = || arguments.positional(2).ok_or_else(|| format!("kebbie comment {} needs the comment's id; kebbie comments lists them", action.unwrap_or_default()));
    if matches!(action, Some("dismiss" | "sent")) && matches!(permit::caller(), permit::Caller::Task(_) | permit::Caller::Sandboxed | permit::Caller::LeadSandboxed) {
        return Err("A task may not settle a comment on a pushed commit; the user does, on the board or with kebbie comment".to_string());
    }
    match action {
        Some("show") => comments::show(&state, id()?),
        Some("dismiss") => comments::dismiss_cli(&state, id()?),
        Some("sent") => comments::sent_cli(&state, id()?),
        Some("read") if arguments.flag("--run") => comments::read_run(id()?),
        _ => Err("kebbie comment knows show <id>, dismiss <id> and sent <id>; kebbie comments lists them".to_string()),
    }
}

fn issue(arguments: &Arguments, action: Option<&str>) -> Result<String> {
    let dir = issues::dir(&lead::state_dir()?);
    let id = || arguments.positional(2).ok_or_else(|| format!("kebbie issue {} needs the issue's id; kebbie issues lists them", action.unwrap_or_default()));
    let caller = permit::caller;
    match action {
        Some("add") => {
            let body = issues::read_body(arguments.rest(2), arguments.flag("-"));
            let added = issues::add_watched(&dir, &caller(), &issues::Filing { kind: arguments.value("--kind"), title: arguments.value("--title"), body: &body }, env!("KEBBIE_BUILT_FROM"), config::report_settings().map_or(config::ReportText::Ask, |report| report.text()), dev::on(), messages::now());
            if added.is_ok() && caller() == permit::Caller::Lead {
                word::take_cause(&lead::state_dir()?, messages::now());
            }
            added
        }
        Some("hold") if arguments.flag("--take") => issues::take_held_in(&dir, &caller()),
        Some("hold") => issues::hold_in(&dir, &caller(), &arguments.rest(2).join(" "), config::propose_issues_enabled()?),
        Some("show") => issues::show_seen_in(&lead::state_dir()?, id()?),
        Some("close") => issues::close_in(&dir, &caller(), id()?, arguments.positional(3)),
        Some("retry") => issues::retry_in(&dir, &caller(), id()?),
        Some("reopen") => issues::reopen_watched(&lead::state_dir()?, &caller(), id()?, env!("KEBBIE_BUILT_FROM"), dev::on()),
        Some("recheck") if arguments.flag("--run") => issue_recheck::run(id()?),
        Some("list") => Ok(issues::list_watched(&dir, arguments.flag("--all"), arguments.flag("--json"), dev::on())),
        Some("link") => issues::link_in(&dir, &word::caller_for(&format!("issue link {}", id()?))?, id()?, arguments.positional(3)),
        Some("send") => {
            let opener = board::images::image_viewer(std::env::consts::OS, &|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
            issues::send_in(&dir, &word::caller_for(&format!("issue send {}", id()?))?, id()?, opener, &issues::open_url, messages::now())
        }
        Some("report") if arguments.flag("--always") => hub::report::arm_cli(true),
        Some("report") if arguments.flag("--ask") => hub::report::arm_cli(false),
        Some("report") if arguments.flag("--all") => hub::report::cli_all(),
        Some("report") => hub::report::cli(id()?),
        _ => Err("kebbie issue knows add, hold <line> | --take, list, show <id>, close <id> fixed|wontfix|duplicate, reopen <id>, retry <id>, link <id> <number|url>, send <id>, report <id> | --all and report --always | --ask".to_string()),
    }
}

// kebbie's own callers compare this form through kebbie version --built, so its number and commit stay whatever the user is shown.
fn version(built: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    if built.is_empty() { format!("kebbie {version}") } else { format!("kebbie {version} ({built})") }
}

pub const BUILT_VERSION: [&str; 2] = ["version", "--built"];

pub fn shown_number(channel: config::Channel, number: &str) -> String {
    match channel {
        config::Channel::Main => "main".to_string(),
        config::Channel::Release => number.to_string(),
    }
}

pub fn shown_version(channel: config::Channel, number: &str) -> String {
    let shown = shown_number(channel, number);
    if shown.is_empty() { "kebbie".to_string() } else { format!("kebbie {shown}") }
}

pub fn shown_kebbie() -> String {
    shown_version(config::channel().unwrap_or_default(), env!("CARGO_PKG_VERSION"))
}

fn doctor(fix: bool, all: bool, plain: bool) -> ExitCode {
    config::report_unknown_keys_quietly();
    let laid_out = doctor_view::wanted(plain);
    let mut fixed = Vec::new();
    if fix {
        match lead::state_dir() {
            Ok(state) if laid_out => fixed = doctor::fix(&state),
            Ok(state) => println!("{}\n", doctor::fix(&state).join("\n")),
            Err(error) => eprintln!("kebbie doctor --fix: {error}"),
        }
    }
    let checks = doctor::checks(&doctor::Env::current());
    if laid_out {
        println!("{}", doctor_view::render(&checks, &fixed, &doctor_view::Screen::current(all)));
    } else {
        println!("{}", doctor::render(&checks));
    }
    if doctor::failed(&checks) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.len() > 2 && argv[0] == "notify" && argv[1] == notify::DELIVER {
        notify::deliver(&argv[2..]);
        return ExitCode::SUCCESS;
    }
    if argv.len() > 2 && argv[0] == "notify" && argv[1] == hub::notices::DELIVER {
        hub::notices::deliver(&argv[2..]);
        return ExitCode::SUCCESS;
    }
    if argv.first().is_some_and(|first| first == "build-guard") {
        return builds::guard(&argv[1..]);
    }
    let arguments = Arguments::parse();
    if arguments.positional(0) == Some("doctor") {
        return doctor(arguments.flag("--fix"), arguments.flag("--all"), arguments.flag("--plain"));
    }
    if arguments.positional(0) == Some("statusline") {
        let mut input = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
        usage::record(&input);
        return ExitCode::SUCCESS;
    }
    if arguments.positional(0) == Some("run") {
        if let Err(error) = arguments.only("run", &["--on", "--send", "--fetch", "--out", "--alongside"]) {
            eprintln!("{error}");
            return ExitCode::from(255);
        }
        let cwd = arguments.value("-C").map_or_else(|| std::env::current_dir().unwrap_or_default(), std::path::PathBuf::from);
        let files = jobs::link::Files { send: arguments.values_of("--send").into_iter().map(std::path::PathBuf::from).collect(), fetch: arguments.values_of("--fetch").into_iter().map(str::to_string).collect(), out: arguments.value("--out").map(std::path::PathBuf::from) };
        return jobs::link::run_cli(&cwd, arguments.value("--on"), &jobs::link::Options { files, alongside: arguments.flag("--alongside") }, arguments.rest(1));
    }
    signals::install_panic_hook();
    if matches!(arguments.positional(0), Some("board" | "start" | "after" | "land" | "push" | "done" | "move" | "update" | "ci" | "routine" | "routines")) {
        login_env::import();
    }
    match run(&arguments) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            let command = match (arguments.positional(0), arguments.positional(1)) {
                (Some("review"), _) if arguments.flag("--show") => "review --show".to_string(),
                (Some(first @ ("routine" | "backlog")), Some(second)) => format!("{first} {second}"),
                (Some(first), _) => first.to_string(),
                (None, _) => String::new(),
            };
            let error = if sandbox::TASK_COMMANDS.contains(&command.as_str()) { sandbox::ran_sandboxed(&command, &error, sandbox::confined(), std::env::var_os(agent::codex::TASK_VAR).is_some()) } else { error };
            let error = permit::with_role_hint(error, permit::lead_without_role, permit::task_without_role);
            let error = permit::with_agent_above_hint(error, permit::agent_above_role);
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_argument_is_read_from_the_folder_typed_in_and_a_vault_plan_passes_unchanged() {
        let typed = std::path::Path::new("/tmp/kebbie-501/wt1.app-a1b2c3/scratch");
        assert_eq!(super::typed_file(typed, Some("card.md")).as_deref(), Some("/tmp/kebbie-501/wt1.app-a1b2c3/scratch/card.md"));
        assert_eq!(super::typed_file(typed, Some("/src/plan.md")).as_deref(), Some("/src/plan.md"), "an absolute path stays as it is");
        assert_eq!(super::typed_file(typed, Some("vault:Projects/refunds.md")).as_deref(), Some("vault:Projects/refunds.md"), "a vault note is no file");
        assert_eq!(super::typed_file(typed, None), None);
    }

    #[test]
    fn a_run_refuses_a_dash_word_before_the_double_dash_instead_of_dropping_it() {
        let parsed = |flags: &[&str]| super::Arguments { positionals: vec!["run".to_string(), "ls".to_string()], flags: flags.iter().map(|flag| flag.to_string()).collect(), values: vec![("--on".to_string(), "studio".to_string())] };
        assert!(parsed(&["-la"]).only("run", &["--on"]).unwrap_err().contains("goes after --"));
        assert!(parsed(&[]).only("run", &["--on"]).is_ok(), "--on and -C are the run's own");
    }

    #[test]
    fn an_asks_image_is_a_value_of_its_flag_and_a_flag_ask_does_not_know_is_refused() {
        let arguments = |words: &[&str]| super::Arguments::from(words.iter().map(|word| word.to_string()));
        let asked = arguments(&["ask", "--option", "Strip: a green strip", "--image", "1:strip.png", "--recommend", "1", "Which look?"]);
        assert_eq!((asked.values_of("--image"), asked.rest(1)), (vec!["1:strip.png"], &["Which look?".to_string()][..]), "the path never joins the question's text");
        assert!(asked.only("ask", &["--option", "--recommend", "--image"]).is_ok());
        let refused = arguments(&["ask", "--picture", "strip.png", "Which look?"]).only("ask", &["--option", "--recommend", "--image"]).unwrap_err();
        assert!(refused.contains("does not know --picture"), "{refused}");
    }

    #[test]
    fn a_reports_page_to_test_is_a_value_of_its_flag_and_never_joins_the_summary() {
        let report = super::Arguments::from(["report", "--state", "ready", "--test-url", "/orders/12/refund", "refunds done"].iter().map(|word| word.to_string()));
        assert_eq!((report.value(crate::test_url::FLAG), report.rest(1)), (Some("/orders/12/refund"), &["refunds done".to_string()][..]));
    }

    #[test]
    fn only_the_users_own_start_takes_focus() {
        use crate::permit::Caller;
        assert!(super::takes_focus(false, false, &Caller::User));
        assert!(!super::takes_focus(false, true, &Caller::User));
        assert!(!super::takes_focus(false, false, &Caller::Lead), "a task the lead starts leaves the user where they are");
        assert!(!super::takes_focus(false, false, &Caller::Task("api".to_string())));
        assert!(super::takes_focus(true, false, &Caller::Lead), "--focus asks for it");
    }

    use super::*;

    #[test]
    fn the_user_sees_kebbie_main_on_the_main_channel_and_the_number_on_release() {
        assert_eq!(shown_version(config::Channel::Main, "0.27.0"), "kebbie main");
        assert_eq!(shown_version(config::Channel::Release, "0.27.0"), "kebbie 0.27.0");
        assert_eq!(shown_version(config::Channel::Release, ""), "kebbie", "an unknown number shows as kebbie alone");
        assert_eq!(shown_number(config::Channel::Main, "0.27.0"), "main", "the update window's title after kebbie");
        assert_eq!(BUILT_VERSION, ["version", "--built"], "kebbie's own callers read the number and commit through this form");
    }

    #[test]
    fn the_version_names_the_commit_and_its_date_the_binary_was_built_from() {
        let number = env!("CARGO_PKG_VERSION");
        assert_eq!(version("db8963f 2026-10-21"), format!("kebbie {number} (db8963f 2026-10-21)"));
        assert_eq!(version(""), format!("kebbie {number}"), "a build outside git still says its version");
        let built = env!("KEBBIE_BUILT_FROM");
        if cfg!(debug_assertions) {
            assert_eq!(built, "", "a debug build names no commit, so a commit does not rebuild it");
        } else if Path::new(env!("CARGO_MANIFEST_DIR")).join(".git").exists() {
            let (sha, date) = built.split_once(' ').unwrap_or_else(|| panic!("a build from git names its commit: {built:?}"));
            assert!(sha.len() >= 7 && sha.chars().all(|character| character.is_ascii_hexdigit()), "{built}");
            let parts: Vec<&str> = date.split('-').collect();
            assert!(parts.len() == 3 && [4, 2, 2] == [parts[0].len(), parts[1].len(), parts[2].len()] && date.chars().all(|character| character.is_ascii_digit() || character == '-'), "{built}");
        }
    }
}

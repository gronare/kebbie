# Changes

What each kebbie release brings, one line per change, as you would tell someone who uses kebbie. The board's update window shows the entries of the update it installed; scripts/release.sh moves the Unreleased entries under the new version.

## Unreleased

### What's new

- kebbie discuss keeps a task open while you talk it through in its Space, and what you agree becomes a line in its decisions.
- review.auto = "always" sends every ready task to review and holds its push until the reviewer passes.
- review.for_claude and review.for_codex let Codex review your Claude tasks and Claude your Codex tasks, in one repo.
- disk.usable gives the space a thinly provisioned disk can really hold, such as a virtual machine's disk on an overbooked storage pool: kebbie counts free space and its disk limits within it, so trimming and the lead's warning start before the storage runs out.
- With disk.usable set, after a trim round that freed 5 GB or more, the keeper runs fstrim on each filesystem it trimmed, so a thinly provisioned disk hands the space back to its storage pool.
- A project's board opens the project's progress page with P: every landed task's card and screenshots, kept after it closes, beside what runs, what waits on you and its mocks.
- kebbie notices when Codex has a newer model than the one your Codex profiles name, from Codex's model list and the model switches Codex offered you, and the board asks whether to move them: one ⏎ writes the new model in each profile.
- A pushed task that waits only on your check sits under To check, last on the board, instead of Needs you: the header counts it apart, its row shows why only you can make it, and it sends no notice.
- The phone shows the same To check group last, and a check's card with why it is yours.

- kebbie wait <task> --on-lead "<what>" records that a task waits for the lead, such as its turn on a shared machine, and the board shows it under Waiting on.

### Fixed

- A push that waits for another task goes out once that task is out, even while it still waits for your check.
- A push that waits for another task stands under Waiting on, and the lead hears of it after 30 minutes.
- A question notification on your phone goes once the question leaves the board, also when the lead decided it, the task went on or ended, or it was never answered.
- A question asked again in the same words, such as a plan asked again or a check replaced by the same check, no longer rings your phone again until you answered it.
- On a hub that clears notifications silently, a question that left the board leaves your phone at once instead of with the next notification.
- A push leaves a task's build output in place while the task builds, so its tests no longer die midway.
- A new task gets past Claude Code's "Trust this repository?" by itself in a repo you trust, and keeps its prompt until you answer in one you do not.
- A task whose start stops on a question kebbie does not recognise can report, and gets its prompt once you have answered.
- A Codex task in one of your own repos no longer stops on "Trust this folder?": kebbie starts it with the repo trusted, for that session alone.
- A Codex task asks you only about commands that are risky or unclear: kebbie lets through those that only look, its own task commands and the vault's notes, and refuses pushes and your own kebbie commands.
- kebbie recipe sets the recipe of a queued task too, and the task starts with it; it also takes a task as task@repo.
- kebbie start no longer queues a task behind another only because both prompts name the same vault note.
- A push you asked for goes out on its passed review when main changed the same files and the rebase had no conflict.
- kebbie doctor and kebbie keeper --status say when the keeper still runs another kebbie than the one installed.
- After an update the keeper moves to the new kebbie as soon as the routine under way is done.
- The lead gets no notice that a task is blocked when the two just wrote to each other about it.
- A push held until another task lands names that task and what it waits for, instead of saying "kebbie pushes it now".
- kebbie update no longer leaves every old install behind, some 730 MB each, until the disk fills: it keeps the one in use and the 2 newest before it, and the keeper removes the rest once nothing runs from them.
- A wrong value in config.toml no longer stops every kebbie command and the board: kebbie uses that key's default, says so on stderr and on the board, and kebbie doctor names the key. A key that holds back a push or a review still stops kebbie until it is fixed.
- An update checks that the new kebbie reads config.toml before it restarts any session or the board, and tells the lead which key to fix; a board waits to restart on a rebuilt kebbie until that kebbie reads the file.
- A board that fails to start hands the terminal back instead of filling its pane with mouse codes.
- A task that reports ready with nothing to push and nothing for you closes by itself once its turn is over, whether it built something or not, instead of waiting under Needs you with a question that only repeats its summary; one that leaves you something to do asks you to close it naming what.
- A task that waits on another task's check, named with --after on its ready or blocked report, waits under Waiting on and closes once that task is done, and a landed task whose check waits on a recorded rollout no longer shows under Needs you as landed.
- A task you saw fail that reports ready with nothing to push and no check named again closes instead of waiting for a fix that is not coming.
- kebbie no longer closes a landed task while you talk with it in its Space: one you are in, or began a turn in during the last 30 minutes, stays open as landed and closes once you have left it, after a push and green CI too.
- The lead can no longer settle a plan, a mock or a project's open question as its own call: kebbie decide refuses them, and your answer in the lead's chat closes one only when the lead quotes your words that decide it, so a question you ask about a plan mid-discussion gets an answer and leaves the plan open.
- kebbie's push under your push permission goes out again after a task ran kebbie update: the keeper no longer starts with a task's environment, where every push failed with transport 'kebbie-blocks-push' not allowed, and kebbie's own push ignores a task's push block wherever it runs.
- A plan you are asked to approve says first what situation it deals with and why it matters, then shows only the parts the plan has: no part saying just "none", a reason with each thing left out, and any open question in full with its options.
- A task no longer asks you to check a page on localhost, an IP or a .local name, which answers only while the task serves it: it tests such a page itself.
- A check after a push reaches you as the task's own plain step, with its reason under it: kebbie sends back a check or reason naming commits, file names or paths.
- A drag on the board hands the mouse to the terminal, so the next drag selects and copies any text on a card, a question or a link; any key gives the board the mouse back.
- The keeper's log says when the board took a second or more to draw and write a frame, so a board that looks frozen because its pane drains slowly names that as its cause.
- A mock or a plan you approve in the lead's chat leaves the board, even when all you write is "Approved".
- What you type into a task's pane while its question or mock waits counts as your answer, so no push waits on a question the board no longer shows.
- A mock stays under Needs you while its task revises it, until you call it done.
- On a loaded machine the board's panel shows a task's screen and its worktree details as fresh as the machine allows: a read slower than the board draws is asked once until it answers, instead of piling up reads whose answers came minutes late.
- Build turns go out every few seconds even while the keeper's other routines run long, so a build no longer finds the keeper looking gone and starts beside the builds already running.
- A saturated machine, its load at or above its cores, runs one build at a time whatever builds.slots allows, and a task whose build waits is told the load: two builds no longer slow each other and the rest of kebbie to a crawl.
- A task's probe on another machine, such as a simulator on your Mac, runs under a short time limit, checks that nothing of it is left running there, and is raised as an obstacle when its route gives no measurement, instead of being tried again on your machine; what only your own device or account holds is asked as your check.
- A task blocked while it waits for a build slot stays out of Needs you, and its lead is not asked to answer it: kebbie hands out the slot and tells the task when its turn comes.
- When you answer a task's question in the lead's chat, the lead passes it on with kebbie answered as your own answer, your words beside its reading, and the question leaves the board.
- A task that asks you something in its report's next step, in Swedish too ("Svara Ja på frågan…", "Säg till att…"), or names a question no longer on the board, is sent to kebbie ask, so its card has answers to press.
- A push, an approval or a question's answer on your word in the lead's chat goes through: the lead's hooks read the lead as an agent whenever the terminal was narrower than its start command, so your word was never recorded.
- A lead restart no longer scrolls and redraws the lead's pane over and over: while you look at the lead Space, a tab saying "kebbie is restarting the lead" and why covers the chat until the resumed Claude has drawn itself, and the old Claude is ended only once everything its successor needs is ready.
- kebbie waits for a hub slow to wake: a call to the hub gets up to 15 s to connect instead of 5, so a bug report, the phone's board and pairing go through where they timed out.
- A bug report that cannot reach the hub asks for its challenge 3 times before it gives up, and the board says whether anything went and that the report stays on this machine to send again; an upload that may have arrived is never sent twice on its own.
- When trimming leaves the disk below disk.trim_below, the lead hears it in its chat, once while the disk stays low and again below disk.builds_below, so space is freed before builds stop.
- Queued tasks and routines, fault fixes among them, do not start while trimming leaves the disk below disk.trim_below; they keep their place and start once there is room.
- Below disk.builds_below, the keeper also trims the build output of tasks waiting mid-work on an answer, a decision or another task, as their builds could not run there anyway; a task whose Claude works, or that builds, is never trimmed.
- A finished task whose close keeps failing hears it ended once, not once a minute, and the lead hears once what stops the close.
- The phone keeps a machine's whole board when kebbie updates ahead of the hub: kebbie sends the board in the shape the hub's app reads, a check after a push under Needs you until the hub serves To check, and the H window and kebbie hub status say so.
- The lead and the phone hear once of a prompt kebbie cannot read as a menu, however the task's screen scrolls above it.
- What you type into a Codex task's composer or a question's answer field is never offered to the lead as a menu's options, so kebbie choose can't submit your half-typed answer: the lead hears once that the task waits on a question answered in its Space, without your words.
- A task blocked for 30 minutes on a wait kebbie cannot end moves to Needs you, and its lead hears why.
- A restart of a long Claude session no longer stops on Claude Code's "Resume from summary / Resume full session as-is" menu: kebbie picks the full session itself, so a task restarted for a Claude Code update keeps its conversation and is ready without you.
- An investigator's decision on an obstacle names only commands the task's own hooks run: one naming a refused command goes back to the investigator once, then to the lead, never to the task. A Codex task removes a path the shell computes, since the rule guards against Claude Code's permission prompt, which Codex does not show for it.
- In a project with its own lead, the main lead no longer hears anything of the project: what kebbie says about its tasks (a dropped task, a task waiting on one, a closed note, every review or second opinion), the questions the project lead and its tasks ask you and your answers go to the project's lead alone, and the main lead's chat shows none of it.
- The main board keeps a project with its own lead on one line at the top, such as "shop · 1 needs you · 1 ready to push · 2 working · 2 questions", peach while something waits on you: its tasks, its questions and its messages leave your own groups, counts and messages panel, and stay on the project's own board, where you answer and push.
- ⏎ on a project's line, and kebbie project open, put the cursor on the project's board in its Space, where you answer its questions.
- The main lead's kebbie next shows a project with its own lead as one line, with how many of its tasks wait on you and its board, so the main lead no longer asks you about the project's tasks.
- A lead restart says why in one line in the lead's pane, whether an update, the keeper, L or you started it, and no notice is typed into the lead's prompt after the resume, so the pane no longer scrolls through a second turn.
- kebbie next lists a pushed task that waits on your check under To check, never as a push.
- A task under your push permission waits for your answer to its question, its plan above all, before kebbie or the lead pushes it.
- A task that lands while its own question waits goes to the lead to settle and close, with no card for you.
- kebbie's own questions about a task that is gone leave the inbox by themselves.
- A card line on an obstacle's decision shows on the phone as taken by whoever decided it, also when the task rewords it.
- A Codex task's test and lint runs are recorded as a Claude task's are, so its ready report and push no longer wait for a run kebbie never saw; a run is judged by its result line or its own echo of the exit, since Codex hands kebbie no exit code.
- A sandboxed Codex task deletes a branch, a tag or the cherry-pick marker a rebase left behind itself, so that marker no longer blocks it; the repo's git config, hooks and other worktrees stay out of its reach.
- The lead can end a program kebbie does not run, such as a stuck iOS simulator service, and is refused only for a process kebbie runs or a target it cannot read.
- A ready task that kebbie cannot push under your push permission says why on its row, and the lead and the task hear it once.
- A task stands under Ready to push only when its push would get past its review: while the need for one is assessed, or its review is of older code, it waits under In review.
- A push under your push permission that fails or leaves the push line is tried again by kebbie itself, and shows under Needs you with the reason when it has not gone out after 30 minutes.
- A task can write a script, a commit message or a manifest through a heredoc that mentions a push, kubectl or another command kebbie refuses: only what the shell runs is refused.

## 0.45.0

### What's new

- A check a task names for you after its push goes to the task first: it runs what it can on the live deploy and closes with what it saw, and only what needs your own eyes or hands reaches Needs you, with the task's reason.
- kebbie review --show prints a task's review findings, which a sandboxed task can now read.
- A task can ask you for a key with kebbie ask --secret: you paste it on the board behind a mask, or on your phone in a password field sealed to the machine alone, the task's commands get it as an environment variable until the task ends, and it stays out of the task's conversation, kebbie's logs, its card and the vault.
- A project's lead hears what kebbie has on its tasks as it happens, typed into its chat: reports, review verdicts, a rules check the reviewer could not give, the investigator's decisions, push and CI results; the main lead keeps one line of each.
- A lead's own open question no longer holds back what its tasks and kebbie send it; the board still shows the question open.
- A project lead closes its own question you answered in its chat by writing your answer down with kebbie answered, and that answer counts as yours.
- A rules check the reviewer could not give, after a usage limit or a failed run, waits for the task's lead when none runs, rather than being lost and leaving the task stuck before its push.
- T on the board, or kebbie journeys, serves a page in your browser that shows where each task's time went: queue, setup, the agent working, waiting on you or on something else, the push and CI, one row per task, from a journal kebbie now keeps of every task's phases.
- A message you send a working task with c on the board waits for its turn to end, and its row shows it queued, rather than landing mid-turn.
- In the c window, tab steers instead: it stops the task's turn and sends at once; ↑ picks a queued message to change, drop or steer with.
- Claude on claude.ai, Desktop and the phone asks the lead or a task beside its turn through the kebbie connector, with side, side_answers and side_bring.
- In the c window, tab a second time asks beside the task's turn: the answer shows in the window, the row says it waits, and b brings it back to the task as your message.
- Ask a working task or the lead something without stopping its turn, with kebbie side: a copy of its conversation answers on Sonnet and can only read, and kebbie side --bring sends the answer to the session as your message.
- The lead can stop a working task's turn and get your correction in at once, with kebbie tell --steer, rather than waiting for the turn to end.
- Claude on claude.ai, in Claude Desktop and in the Claude app can use kebbie as a connector through the hub: it shows status and what waits for you, answers questions and writes to the lead or a task, once you approve the connector as a device.
- From Claude you can also push a ready task and start a new one, where the machine takes pushes and starts from the hub.
- From Claude you can add an idea to the backlog: it shows on the board at once and is written out as a vault note, as an idea from n is.
- A backlog draft another Claude files straight into the vault, such as from claude.ai, is written out as an idea from n is, rather than waiting for you to ask.
- What you ask the lead in its chat, or from your phone, is your word: for the rest of that turn it may push the task you named, in a repo without push permission too, send, link or report a kebbie issue and save a memory rule, while a task's message with the same text opens nothing.
- The open task lists the programs it started that still run, with their ports, on Linux.
- The lead no longer reviews a ready task's diff and tests again before you push; it still checks tasks that depend on each other across their branches.
- The lead does what you ask in the same turn, rather than filing it or asking on the board first.
- A task's role is about a third shorter, and what you ask a task overrides its defaults.
- A task sets up its worktree only when it builds or runs code, so a research task starts on its question at once.
- A task starts its own dev server with kebbie server, as w does; a sandboxed task asks you first on its row.
- A fix task queued behind another starts once that one has pushed its whole branch, not after its CI, install and checks.
- The fault watcher's fix tasks name a check after the push only when no test reaches the fault.
- A ready task is no longer woken by kebbie's notice that it was updated or resumed; the notice goes with the next message that asks something of it.
- A card with text after its bold headline, or before its first part, is taken with that text under Built, and a long --after-push check is kept whole, where both were refused.
- A ready report starts no rules reviewer and, under review.auto suggest, no assessor: kebbie checks the commit form itself, and the lead or kebbie pushes under your permission once the form holds and the tests are green.
- A ready report is refused while a commit's subject runs to 72 characters or more, and the commit form is checked whichever rules skill a repo uses, not only kebbie:work-rules.
- kebbie costs shows what each helper step (rules check, assessor, investigator and the other readers) cost over the last days, so a step can be weighed against what it catches.
- A lead whose memory still holds rules from an earlier kebbie names them to you once as a conversation begins, so you know they are in play and can have them removed.
- A task links the page to test on its row and on the phone, named with kebbie report --test-url.
- A ready report while the task's dev server runs is refused until it names the page to test.
- Tasks under On branch, waiting for main fold into one line on the board, "2 waiting for main", as parked tasks do, since they wait only for a merge or a release.
- A task's question can show a screenshot per option, beside the options in the questions window.
- When you point out a fault, the lead starts its fix and tells you before it repairs anything by hand.

### Fixed

- The lead and a project's lead no longer run a test suite or a build in their own session, where it held every task's message and your word for minutes: kebbie refuses it and points them to the runs it recorded for the task, kebbie evidence, or to the task or an agent of theirs to run it.
- A push that lands tells only the blocked tasks that wait for it to go on: a task names what it waits for with kebbie report --state blocked --after <task[@repo]>, in any repo, and a landing it did not name no longer costs it a turn.
- A blocked report that names a task with --after records the wait, as kebbie wait does: once that task is done and its check after the push held, kebbie rebases the waiting task, tells it to go on and tells the lead. A blocked report that names nothing tells the lead once.
- A check after the push that did not hold is asked for again when another half of the same task, in another repo, lands.
- L and the keeper restart a session that waits at its prompt on herdr 0.9.5 too, which no longer says whether an agent is ready, rather than taking it for one at work and never restarting it.
- A lead whose settings lack hooks kebbie added since it started restarts onto them in the pane you are in, between turns with its input box empty, 30 minutes after kebbie first sees it so, rather than waiting for weeks until you leave its pane.
- A lead started on settings from before kebbie recorded your word in its chat is told so at the push gate and the other gates your word opens, and that it needs a restart, rather than being refused as if you had said nothing.
- A task whose change touches only files the repo's CI runs no tests for, such as docs its workflows skip with paths-ignore, can report ready after review findings without a test run.
- A test run on uncommitted changes is always recorded, also when kebbie cannot save the tree it ran on, and the task hears at once that it does not count for HEAD.
- A restarted Claude task runs its profile's model and effort again, also after a terminal restored it as a plain resume.
- Ready to push shows a task's ready subtasks as waiting on you only when task.require_accept is on.
- A task in subtasks can no longer report ready with a next step asking you to review or accept them first.
- A sandboxed task's kebbie command written as the skills write it, such as kebbie backlog template, reaches kebbie's config instead of failing with Operation not permitted.
- done, drop and reset stop the programs a task left running, such as its dev server, on Linux.
- The keeper stops programs left on a free worktree or by a task whose Space you closed, on Linux.
- A link you open from the board's menu, a vault plan or a review comment goes to your own clipboard when the board runs over ssh or on a machine without a browser, so a long address opens whole however the pane wraps it.
- A queued task starts once the task it waits for is out with green CI and waits only on your verification, after its push or of its last stage.
- A fix task that waits only on your verification no longer takes one of the two places fix tasks build in, so the next fix starts.
- L on the board resumes the lead, and a restart resumes a task, when Claude Code runs its conversation in the background: kebbie stops that background session first and keeps the conversation, where you had to run claude stop yourself and the lead started a new conversation.
- A push that rebases a task onto a newer main keeps the green test run at each part end, so the review asks for a new run only on the branch's last commit instead of at every part end.
- A task that built nothing closes with Done on the board when its setup left uncommitted files: Done names them, discards them on your yes, and closes the task's note rather than putting it back in the backlog. Drop says what it does.
- The lead and a task keep their own commands while Claude Code's background service hosts their session, where kebbie refused them as an agent; a refusal read from a process above the session names that process.
- A task that tries to type into a herdr pane is told to start its dev server with kebbie server instead.
- The lead can delete a rule left in its memory from an earlier kebbie, and take its line out of the memory index, when you tell it to; a new or changed rule is still refused.
- A message the lead took while Claude Code's background service hosted its session is no longer reported as not delivered.
- A message sent to the lead from the phone while the lead is idle or not running reads "Waiting for the lead to take it", instead of waiting for a turn the lead is not taking.
- The phone's Lead thread shows the lead working through every turn, also one begun by a pasted image, a task notification or an agent's message.
- A rebase in a task's worktree no longer stops on index.lock while the board refreshes that task.
- A task that steps its branch back with git reset --keep to test an earlier commit, and returns to the top, keeps each later commit under its own subtask, instead of the board piling them onto the first open one.
- kebbie evidence in a sandboxed task lists the task's recorded test runs, where it answered "No test run recorded"; when it cannot read kebbie's record, it says so and fails.
- A project started from a plan puts each open question the plan leaves to you, its unticked boxes, to you before its spec: kebbie refuses the project lead's spec until you answered every one, so the lead no longer settles them itself or lists its own proposal as a decision taken.
- A closed task's Space that stayed open, because closing it failed or the close was cut off, now closes: the keeper closes it within a minute, closing the task again closes it, and a new task takes that free worktree instead of making another.
- A fix task the fault watcher queues has no daily limit, so it starts once nothing ahead of it is in the way, never days later.
- A project lead's question, such as its spec to approve, reaches the phone as a row of its own under Needs you, "shop · lead", with the plan to read and its options to answer, where the phone got only the notification.
- A question no task's row carries, such as a project lead's spec on its own project's board, stands as a row of its own under Needs you, "? shop · lead  a plan to approve · ⏎ opens it", shortened to "plan · ⏎ opens it" in the narrow pane beside the project's lead, where it was counted "only in the inbox".
- A second opinion stays in the task's panel once it finishes: under the reviewer's verdict it reads "second  codex-review: no points" or "codex-review: 2 points", marked stale once the code moves on, where it vanished the moment it was done.
- The push window heads each subtask's commits with its whole title and how many commits it brings, says none of the listed commits is on the default branch yet and which subtasks are pushed already, and each key names the subtasks it pushes, such as "p push the first 1 (1 of subtask 4's 5 commits)", so you see what goes out before you press it.
- A task the lead hands work, such as a second opinion's points, or whose obstacle is decided, moves under Working until it reports again, also from Needs you and Ready to push.
- After review findings, a task in a repo that can run no test, one of skills or notes with no test command and no Cargo.toml, package.json or the like, reports ready without a test run, and the reviewer asks for none.
- A finished task whose commits were pushed by hand to another branch of origin moves under On branch, waiting for main, and closes by itself once they reach the default branch, instead of sitting under Waiting for work.
- A test run whose shell line checks out another commit and then switches back is recorded as unknown, with how to test an earlier commit, instead of as a pass on the commit the line ends on; a run on a detached HEAD counts for that commit.
- The reviewer counts kebbie's own run of each commit as that commit's test run, so it no longer asks a task to run again the tests kebbie already ran on it.
- The review split's diff header keeps the file's path whole in a narrow pane, with a gap before its file counter, instead of cutting the path and gluing the counter onto the sha range.
- The review split's bar holds only what ← and → reach: subtasks already pushed read "subtasks 1–3 on main" instead of "↑ 3 pushed", a subtask's commits are listed by subject under it, where a click or shift-→ picks one, instead of as tabs of bare shas.
- A task whose Claude runs without its role, as after herdr resumed it on its own, is told when kebbie refuses it a command such as kebbie subtasks that kebbie restart gives it its role back, instead of being sent to a terminal.
- A task that squashes its branch to one commit per subtask keeps each commit under its own subtask, instead of the board piling them onto the first ones.
- A push to a repo without GitHub Actions workflows closes as No CI ran instead of waiting under CI running for hours: a commit with no workflow file is not waited on, an empty workflow list means none, and a workflow list gh cannot read moves to Needs you after 15 minutes.
- Tasks cut their history for its reader: each commit one whole change, never one commit per planned subtask, and the rules check and the reviewer judge the branch's shape, folding commits that cut one change into pieces instead of asking to split a coherent one.
- kebbie next names every open task with its state and what it waits for, so the lead's answer to "status" leaves no running or queued task out.
- A Claude task starts, or resumes after a kebbie update, in a shell that names its own temp folder, so Claude Code no longer needs its settings to leave /tmp/claude-<uid>.
- A review that asked for test runs on the commits ending a part goes back to the reviewer once those runs pass, not only on a run at the branch's last commit.
- kebbie writes the assessor's word, the recipe and obstacle decisions into a task's vault note itself, so no task is asked to record them.
- A card's Also noticed line such as "Inget utanför tasken." files nothing under Found by tasks.
- A lead restart, after an update or by hand, ends and starts only the lead's Claude in the chat pane and never touches the board; it refuses when the lead's conversation still runs in another pane, and says so when the board or a single lead is not there after it.
- A lead restart kebbie refuses says the lead is working only when herdr reports it working; otherwise the refusal names the state herdr gave, such as idle but not ready for input.

## 0.44.0

### What's new

- The lead starts each line that needs you with 🔴, so a reply without one asks nothing of you.
- kebbie project start opens a project with its own lead and board in a Space of its own.
- The main board folds a project's tasks into one line, showing a task only while it needs you.
- A task's mockup waits as Mock to review under its row, and your comments in it reach the task.

### Fixed
- Every question the board counts shows on its task's row: a row holding more than one, or only kebbie's own check, says how many wait on you, the parked line and a project's line count theirs, and the header says how many show only in the inbox.
- A closed task's Claude left open in a reused worktree is never restarted as the task there now, and its reports are refused.
- A question shows a mockup link from its plan as a row of its own, on the board and on your phone.
- A link in a question or its answers shows once on the board, on its own row, rather than also in the text above it.
- A task's check for you reaches you only when only you can make it: one on a mockup is refused, and a read-only reader sends back a check the task can test itself or one on something that does not exist for you.
- After every reboot, kebbie restart gives each task that herdr resumed its role back, not only after the first.
- A task whose close was cut off by a restart or an update still counts as done, so a task waiting for it starts, and closing it again says it is closed already.
- kebbie done on a task that is already closed says it is closed already, rather than that there is no such task.
- A task's check after its push, or a stage's check, counts as holding only once the task has run a command since kebbie handed it the check; a report of it holding before that is refused, however often it is sent.
- A task in the sandbox can show the backlog template, mark a kept row filed and list the areas when it files a backlog item, and a backlog search shows each item's state.
- Your phone says a task is ready to push only when it waits for you under Ready to push; a task kebbie pushes under your push permission goes under Going out without that notice.

## 0.43.1

### What's new

### Fixed
- kebbie is built with curve25519-dalek 5.1.0, which fixes the security advisory RUSTSEC-2026-0620.
- A git fetch or push that hangs is stopped and shown as failed, so the pushes behind it go on.
- A push whose task is busy or waits for a shared machine stays in the push line, and the pushes behind it go first.
- A message to a task at a permission prompt of its own arrives when the prompt closes.
- kebbie subtasks, acceptances and approvals keep each commit's sha when a commit adds an image or other binary file.
- A task can drive a probe task in a scratch repo to check a kebbie command it changed.

## 0.43.0

### What's new
- A review kebbie stopped sending back says on its row how many rounds it took and what is left.
- kebbie review --last, or v then l, checks only a stopped review's earlier findings, and a pass lets the task through.
- p on a review kebbie stopped sending back asks to push it without a reviewer's pass.
- A repo's push.branch can name a release branch tasks share, such as "release/{next}", which kebbie creates with your version bump first.
- The push window names where a push goes and t picks another branch the repo offers, the default branch only when you pick it.

### Fixed
- A task that checks out an earlier commit of its branch, to test it or amend it, finds its later commits under their own subtasks once it is back on the branch.
- After kebbie update the keeper rechecks your open bugs and wishes also on an install cloned with one commit.
- The lead takes a colleague's comment on a commit to you, with who wrote it and on which commit, and changes your rules, roles or CLAUDE.md only on your word.
- A push of a ready task only rebases and pushes: it runs no test and waits on no test run, also when main moved or changed the task's files, and CI tests what lands. Only a conflict goes to the task's Claude, and the resolved commits go out without a test run.
- Test and lint runs from before a clean rebase still count for the next ready report.
- A rebase that git stops on an error rather than a conflict is tried again twice with hooks off, and the push says so in one line instead of showing git's output.

## 0.42.0

### What's new
- A repo whose push.branch names a branch per task, such as "feature/{task}", pushes each task there unrebased instead of to main; the task waits under On branch, waiting for main and closes once its commits reach main.
- kebbie subtasks move <commit> <id> puts a commit that landed under the wrong subtask under the right one.
- kebbie after <task> --note "<text>" adds to a queued task's prompt before it starts, and its Queued row shows the note.
- The lead follows each push out to main, tells a blocked task the moment what blocked it clears through the lead, names what waits for you from the board's live state and hands you no commands to run; what it learns about how kebbie or a lead works goes into kebbie, not its own memory.
- kebbie start queues a task behind a running task on the same files and names them; --now starts it anyway.
- A task that reported blocked hears from kebbie once main is green again, you dismissed its red CI, or another task's push landed in its repo, so it no longer waits idle for a fix that landed.
- The fix of a red main goes first in its repo's push line, so a push that waits for main to go green no longer holds that fix up behind it.
- kebbie pushes a ready task under your push permission itself once its rules check passed, through the same push line, so it goes out without the lead awake.
- After an answer the questions window closes back to the board on the row you answered from; board.next_question = true opens the next question instead.
- Tab stays on the question you opened in the questions window; board.tab_questions = true moves between questions as before.
- kebbie tell <to> - reads the message from stdin, as kebbie ask - does.
- The board's Going out group holds what is in the push line or the lead pushes, with its place in line.
- Tasks build and test in sweeps: one run lists every error, all get fixed, one run verifies.
- Tasks and the lead consult an advisor, the best one your account can use, or the profile's advisor.
- n asks only what you want done: Claude picks the repo, writes the card and asks its questions, then starts it or files it.
- The keeper trims build output from idle worktrees when the disk runs low, and says so under Needs you when that is not enough.
- A task's build refuses to start when the disk is nearly full, and says how much is free.
- A backlog item added on any machine is written out on the ideas machine, and the machine you added it on says where it went.
- The lead asks only on the board, answers in a few lines and starts a fix for each fault you point out.
- A repo can name its lint command (tests.lint_command): kebbie records its runs, and a task reports ready and pushes only once that lint passed on its latest code, also after the push line rebased it.
- A task asks you whether its change works only once its push is out and green, and Verified closes it.
- Backlog items whose questions wait on you show under Needs you on the Backlog page, and on Work and in Next once you asked to start them.
- Red CI on main goes only to the task whose push made it red; tasks that pushed on top wait under CI running and close once the fix is green.
- The lead keeps no memory of its own: a lesson about how kebbie or a lead works is a kebbie issue.
- The lead's promises ("once that lands I set the lint command") are kept by kebbie: it reminds the lead when one is due, a fresh lead hears of them, and the board shows one only when it is overdue.
- After review findings, a task reports ready only once a test run passed on its latest code; a reworded commit keeps that run.
- After the push line rebases a task onto a moved default branch, it pushes only once a test run and the repo's lint passed on the rebased code, even when no file overlaps.
- While CI is red on the default branch, the repo's push line holds every push but the fix, and the board says why; the lead names the fix task with kebbie ci fixer when the red CI's own task has ended.
- A task reports ready with its lint red when the error came from main and main has fixed it since.

### Fixed
- The lead files each finding it turns up as its own backlog item and asks you on it only what you want; a question of how to build it, it settles and writes into the item.
- A push held while CI is red on main reads "pushing for you" on the board, no longer "pushing for for you".
- A commit a fixup was squashed into stays under its own subtask after an autosquash rebase, instead of moving to the subtask the fixup was made under.
- The board shows a task's dev server and worker as running while they run when herdr is attached from another machine: the keeper runs the sidebar sync itself.
- A link in a task's question, such as a mock, stays among its links after you answer.
- A plan question whose plan cannot be read yet still shows its brief and its links.
- A ready task given a new subtask moves to Working at once.
- A task's note gets each decision line once, also when it reports ready again on the same commit.
- The review assessor counts tests added inside a source file's test module.
- A question a task puts to you reaches the board with answers to pick, never only its report.
- A push line's head keeps its place while its tests still run in a build slot.
- kebbie doctor and the lead suggest ci.deploy_window once a deploy is cancelled in a repo without it.
- A cancelled CI run you re-run on GitHub puts its task back under CI running.
- A pushed task that reported blocked moves to Needs you when its CI is cancelled or cannot be read.
- A plan's brief says who the change reaches once pushed, every install or only where a setting turns it on, and the lead asks you before a push that reaches further than you meant.
- A red lint run in the same background line as green tests counts as red, so it no longer opens ready and push.
- A lint command of commands joined by && can be met: each needs its own green run.
- Ready and push stay refused when kebbie cannot read the repo's config or the task's runs, and say what it could not read.
- A ready report is held by a background test that has just ended red.
- A task told its build met a disk too full is asked to free space, not to wait for a build slot.
- The lead's promise to do something now, or after a task that has already landed, is kept like any promise instead of refused, and a new conversation of the lead reads each due promise by name, so a handover no longer loses it.
- Red CI on main stops holding its repo's pushes once a later run passes over it, also after its task is done or dropped.
- kebbie ci dismiss ends the hold a done or dropped task's red CI left on its repo.
- A task whose red CI another task fixed closes once its commits are on main.
- A task blocked on main's red CI hears once that main is green again, also when kebbie retries a step.
- The reviewer counts a test run for the commit it ran on, so testing each commit in turn satisfies it.
- A build that waits for a build slot or a fuller disk says so on a line starting with error:, which an error filter keeps.
- Closing or dropping a task whose worktree moved to another branch keeps the task's branch while it has commits not on the default branch.
- A backlog item sent to another machine is kept when the vault answers a write with an error, until a read shows where it went.
- A message to the lead goes at once, mid-turn or while you talk with it, and no longer waits 3 quiet minutes or stays held after the lead went idle.
- A task the lead pushes shows no yellow read count or subtask to accept, and no task row shows its recipe or rules check.
- The head of a push line is told its real place when it joins the build queue.
- A task keeps its own name until it is released.
- A task's kebbie tell, report and ask run from its own temp folder count as the task's, never as a session in /tmp.
- A task is never restarted onto an older kebbie.
- A push whose rebase went over another task's CHANGES.md line or docs page asks no test run for them.
- A push whose rebase stops only on CHANGES.md keeps both sides' lines and goes on.
- When the machine's clock runs behind, a command from your phone says so and by how much instead of "send it again", and the board, under Needs you, and kebbie doctor warn when the clock is more than a minute off the hub's.
- The line under a task's row on the board says only what you do next, on one line; review findings, rule breaks and review suggestions go to the lead.
- The lead never compacts its conversation, so it keeps its rules: near restart.lead_context it writes a handover and starts fresh on it.
- kebbie setup run outside herdr ends with how to start herdr instead of opening the board on its error page.
- A test run followed by echo exit $? is passed or failed by the exit it prints.
- A test run that waited for a build slot counts as not run instead of failed, and is no longer recorded at all, also when its output went to a file.
- The reviewer's brief says a test run covers the reviewed code when it ran on the same code, instead of naming an older commit.
- An Also noticed line that says nothing, such as nothing or none, files no found item.
- The investigator's task decision points at a task already queued under that name instead of queueing it again.
- A test run with flag values, such as xcodebuild test -project App -scheme App, counts as the whole suite.
- A queued task starts cleanly in a worktree another task just left, with its own title and no stray Needs you.
- A repo's push permission lets the lead push a task the assessor said needs no review, once its rules check passed.
- The shared sccache server runs from kebbie's own folder under ~/.cache, so builds keep compiling when the task that started it ends, also when your own cargo wrapper is sccache; a server running under a task's temp folder, or one whose folder is gone, is restarted there.
- Done closes a task's vault note even when its claim carries the machine's former name.
- A stage that was pushed and rolled out shows as out with its check open, not failed, when only the task's check after the push did not hold; the next stage still waits for the check.
- Setup calls its vault step and plugin mindin, and kebbie setup mindin opens that step.
- A deploy cancelled outside the repo's ci.deploy_window stays under CI running and is re-run when it opens.
- A blocked task shows under Working again once its obstacle is decided or the lead answers it.
- A task leaves Needs you for Working once the lead settles its question with kebbie decide.
- The head of a push line keeps its place while its Claude works, until another push waits behind it.
- The rules check no longer reads linear history as lying on the latest default branch, so a branch that is only behind the default branch passes.
- A rebased task is checked against the rules again, rather than told breaks on commits no longer on its branch.
- The head of a push line goes before other tasks in the build queue.
- The head of a push line's 30 minutes start once its build stops waiting for a slot.
- cargo test runs in a sandboxed task, since the tests no longer write a .gitconfig into their own home.
- A task stays a task, with its questions and kebbie tell, while its worktree is on another commit or branch.
- A queued task starts once the task it waits for is done, even when that done takes minutes.
- A pushed task in a repo without workflow files closes after three minutes instead of waiting under CI running.
- The review steps subtask by subtask with ← → and commit by commit with shift+← →, and its label names what the diff shows.
- A task's options name its vault note's link Open in Obsidian, under LINKS.
- The questions window's comment field wraps long text onto new rows and grows with it.
- The n box shows each space as you type it, is larger, and takes shift+⏎ for a new line.
- Typing on in the n box after ⏎ keeps typing, and ⏎ twice files it rather than starting a task.
- A message held behind a task's question tells its sender how it goes through, and the row counts it.

## 0.41.3

### What's new
- V on a task opens its vault note in a window over the board, with its markdown rendered.
- A task whose report sends you to its vault note opens the note from ⏎ on its row and from Next.
- COMMENTS also catches comments on your own default-branch commits and mentions of your GitHub handle in your repos.
- A repo config unsets a command from config.toml, such as dev_worker, by setting it to "".
- worktree.release_command runs the repo's own cleanup command when a worktree goes back to the pool.
- kebbie records each test command in a chained line, such as bin/rspec; npm test, as a run of its own with its own result.
- A task hears at once when a test command another command launches, such as spring rspec, goes unrecorded, with the line that asks the lead to list it.
- kebbie doctor warns when a repo's own test script, such as script/test, is missing from task.test_commands.
- The work-rules skill teaches a task to cut its work into commits that each go out alone, and to check its branch commit by commit before it reports ready.
- board.next_question = false closes the questions window after each answer instead of opening the next question.
- Every agent that runs or asks for tests is told the repo's task.test_commands, so none starts its own test setup.
- kebbie wait makes a task wait for other tasks, then rebases it and tells its Claude once they land.
- kebbie push refuses a task that waits for another unless asked with --anyway, and the board's push window says what it waits for.
- A waiting task's Claude and the lead hear it when a task it waits for is dropped, reset or lands with red CI.
- kebbie peers shows each task's board title after its state, and the lead names tasks to you by those titles.
- On the board → always moves to the card beside the tasks, and space steps into a task's subtask rows.
- On a subtask's card beside the tasks, shift+↑ and shift+↓ show the previous or next subtask of the same task without leaving the card.

### Fixed
- A click in the tasks or on the card beside them moves the focus there, also on subtask rows, and opens options only on the already focused task.
- The questions window sends the selected answer on Enter, the recommended one included, once it has been open half a second; a plan's approve still waits for y.

## 0.41.2

### What's new
- kebbie job suggest lists the commands kebbie run --on ran more than once in a repo, with how many passed and the longest run, ready to become jobs.
- After a task ran the same commands on another machine, the lead offers to make them named jobs, writes them into the repo config on your yes and runs each once to check it passes.
- link.networks picks which private network kebbie run links over first, or only: Tailscale, WireGuard or both.
- kebbie run --send puts a local file in the run's folder, and --fetch copies files and folders back after the command, over a direct link or the hub.
- kebbie run --alongside runs a second command beside a long run of the same task, as a screenshot in the middle of a UI test, instead of waiting for it.
- The board pane that has the keys shows a shade lighter than the others, in the same hue, in dark and light terminals.

### Fixed
- A Mac worker on the WireGuard app links directly, and a logged-out Tailscale no longer fills the keeper log.
- s on a task with nothing to push shows its card and images beside the offer to close it.
- A sign-off card keeps its images after the task's scratchpad is cleaned away.
- The card beside the tasks lists the card's images, and s on it shows them even while a question waits.
- A task's server and worker lines show only in repos that have the dev server or worker command.
- → on the board reaches the card of a task with subtasks too, and ← or esc step back one pane at a time.
- The review split of a task without subtasks speaks of its commits: the arrows move between commits, tab goes back to the commits, and the header no longer counts commits to accept.
- The update window names the vault plugin only when it is installed; otherwise its step reads Claude Code plugin.
- After an update that herdr installed into a new folder, the update window's title names the version it installed, with that version's notes, instead of the version before.

## 0.41.1

### What's new

### Fixed
- kebbie run through the hub's relay starts in about a quarter second instead of two: it no longer waits out addresses that do not answer before asking the relay.

## 0.41.0

### What's new
- The backlog style kebbie keeps in the vault asks for items in the vault's language.
- The hub app's New starts a task now on the machine you pick, named from your first words as n on the board names one.
- kebbie run --on <machine> -- <command> runs a command on another machine of your account, live, over Tailscale, WireGuard or the hub's relay (Hub Pro on hub.kebbie.dev).
- kebbie link shows how each machine is reached and its round trip.

### Fixed
- A board left open across an update starts the newly installed keeper when the keeper stops, instead of the board's own older kebbie.
- A restarted task gets its prompt even when Claude goes busy as it resumes: kebbie sends the prompt before telling the task about its new role, and holds the prompt for the end of the turn when the input box does not show it.
- A rebuilt kebbie takes over the board only once every job's outcome has been shown, so a failure that waited for you to close a window is no longer lost.
- Two jobs or runs storing into one repo on a worker at the same moment no longer overwrite each other's bundle.
- kebbie hub connect keeps the error it got on macOS when it adds that the Local Network permission may be why.
- Closing the board in a popup while something runs behind it waits until that is done, with a line naming what still runs; esc again closes it at once.
- Squashing or rewording commits from the push window runs behind the board with the task's row saying so, and tells you how it went; esc no longer looks like it cancels a rewrite that goes on.
- kebbie setup stops mindin's install when you press e to pick another vault server, so it never signs in to the old address afterwards, and two installs never run at once.
- An action on the Areas or Routines page that crashes says it stopped without an answer, instead of vanishing.
- An Areas action still running in a repo, such as a release or a push, is refused a second start there until it is done.
- An answer you give on a backlog item's card stays on it, even when a read of the item was under way as you answered.
- The hub's connect card and kebbie setup say the browser opened only once it did.

## 0.40.3

### What's new
- kebbie setup installs mindin and signs this machine in to a vault server on its own screen, asks mindin's usage question in its Signals step, and r on the done list tries only the failed steps again.
- Releases ship prebuilt binaries for Apple silicon Macs and Linux only; an Intel Mac builds kebbie from source.

### Fixed
- kebbie hub connect names macOS's Local Network permission, and where to turn it on, when the hub is out of the terminal's reach.
- kebbie setup waits for ⏎ after a step it ran outside its screen fails, and names why it stopped.
- kebbie setup names each row by what it does, such as vault server, vault plugin and codex approvals.
- kebbie setup wraps a long row under its own column, and its done list shows at most two lines of one.
- A lead restarted before anything was said to it starts a new conversation instead of dropping to a bare shell.

## 0.40.0

### What's new
- The board stays usable while anything runs: a task's row says what runs and a toast says when it is done.
- kebbie job run builds or tests a task's worktree on another machine of your hub account, such as an Xcode build on a Mac.
- kebbie job run takes a repo too big for the hub once its branch is on origin.
- Tasks on one machine take turns to build, and cargo runs with sccache so each dependency compiles once.
- n on the board asks only what you want done, then starts it as a task or adds it to the backlog.
- ↑ ↓ move task to task, and → steps onto a task's subtask rows, each showing its first commit and how much you read.
- The card beside the tasks and the card window are one card, with your read count on its first line.
- A ready task's card opens with what changes for you when you push and what proves it.
- A ready task keeps its card in your vault's Kebbie folder, archived with the task.
- A plan to approve opens with a short brief in your vault's language.
- Backlog items follow a short style kept in your vault, which your own backlog.override.md replaces.
- A task's edits no longer wait for its vault note, and kebbie done closes the note whatever it holds.
- Settings has a Vault section showing where your vault lives, whether this machine is signed in and mindin's version, and s runs mindin setup.

### Fixed
- Dropping, resetting, restarting and rebasing a task no longer freeze the board until they finish.
- Moving between tasks and subtasks no longer stalls while a task's screen, files or plan are read.
- After kebbie update the open board and the keeper move to the new kebbie by themselves.
- In a narrow board pane the Work page shows only the tasks, and s or ⏎ opens the card.
- Answers to a backlog item's questions from your phone reach the lead together.
- Stray Enters or arrow keys in the questions window can no longer approve a plan or send an answer.
- A task's note line and the Backlog's notes stay on the board when one refresh cannot read the vault.
- kebbie setup asks where the vault lives once, and the cursor shows while mindin runs.
- kebbie setup's text fields take ← → Home and End, so a typo mid-word is fixed in place.
- kebbie setup keeps this machine's name, backlog and signals answers even when mindin's setup is stopped.
- kebbie setup files new backlog items in the vault you just chose, unless this machine already chose where they go.

## 0.39.1

### What's new

### Fixed
- A task across repos keeps its note and its @repo steady on the board, and both halves' cards show the note.
- A push whose rebase cannot be aborted says why git stopped the rebase, not only that the abort failed.
- kebbie update on the main channel moves to the kebbie herdr just installed, without a herdr restart.

## 0.39.0

### What's new
- On your phone a task's question shows its title, text, links and current plan, and the task card lists the task's links.
- lead.profile runs the lead on its own model and effort, picked on the Settings page.
- L preselects resuming the lead's conversation while work is going on, and a new one when nothing is.
- Pushing from the board runs in the background, with a line saying each step.
- The board's ↓ walks into a task's subtasks, and ⏎ opens one with its commits, files and what it built.
- The board shows each task as a block, a line apart, with the selection running down the whole block.
- The backlog has its own board page on 2, with every title whole; Areas and Routines move to 3 and 4.
- The Work page shows the selected task's card beside the tasks, and it follows the cursor.
- A vault backlog note missing a section of its template shows to write on the Backlog page.
- Write it out, on a backlog item's ⏎ options or on your phone, has the lead write out an item not filled in.
- An idea the lead merges into an older note stays on the Backlog page for a week, pointing at that note.

### Fixed
- A started task's prompt is sent once Claude's input box is drawn, and Enter is pressed again until Claude takes it.
- A start prompt Claude has not taken shows under Needs you, and ⏎ on the row sends it.
- The board draws at once after an update, without waiting for the vault's backlog texts.
- kebbie update restarts a board that runs a kebbie from another folder.
- A vault command pinned to an older mindin than the vault plugin follows the plugin after kebbie update.
- A queued task whose start fails stays under Needs you with why it did not start.
- A rewritten or merged vault note shows its current text on the board and the phone, never an old copy.
- A daily or weekly routine runs once on the night the clocks go back, and on time the day they go forward.
- A cancelled CI run shows as CI cancelled under Needs you, with G to re-run and C to dismiss, instead of CI running.
- A CI watch gh cannot read for 15 minutes ends as CI unknown instead of running forever.
- When one bug or wish waits to be sent, the board's row names it by its title instead of counting it.
- The board's "Done in kebbie" line is selected like a task, and ⏎ on it shows its list or hides it for good.
- Your phone answers kebbie's own question on a task's obstacle, and the task hears your decision.
- The investigator applies your earlier answer in a task instead of asking you the same kind of question again.
- Subtasks with commits show ready once later work moved past them, even without kebbie subtasks done.
- s on a task waiting on kebbie's own obstacle question opens that question, not the sign-off card.
- "project rules not checked" shows once, on the task's line, not on each of its ready subtasks.
- kebbie hub connect and H on the board say a second machine is part of Hub Pro, with the page to get it.
- A review leaves out points the task already decided, so the investigator decides each point once.
- A review kebbie sent back twice by itself waits under Needs you instead of starting again.
- Your phone hears a task is ready to push once per commit, and only when nothing holds the push.
- A lead you started fresh moves to the new kebbie on the next update or once idle, before you have written to it.
- The board's "Lead restarts" line goes as soon as L has restarted the lead.
- With the bugs-to-send row, the "Done in kebbie" line or a comment selected, no task on the board looks selected.
- The board's header dates the vault backlog by its last vault sync, or says live while kebbie watches the vault.
- Backlog rows from the vault show their current title, priority and age, not those of the lead's last save.
- A sandboxed task writes its worktree's setup note, and its shell's writes outside the worktree are refused.

## 0.38.0

### What's new
- The phone's new screens and notifications need a newer hub, so update the hub first, then kebbie.
- A new device's first command waits until you approve it under N or with kebbie hub devices, your phone included.
- Your phone reviews and accepts a task's subtasks, pushes the accepted run and shows its stages and obstacle.
- Your phone shows the backlog and Found by tasks, where you describe an idea, edit an item or start it.
- Your phone's Lead thread holds the whole conversation with each machine's lead, and its away switch sets away mode.
- Your phone gets notifications when a task asks or is ready to push, and answers an agent's prompt with one tap.
- Steps are now subtasks with kebbie subtasks, and p in the push window pushes the accepted ones.
- kebbie order move and kebbie order group reorder the push order and bind commits that go out together.
- A task rolls out in stages with kebbie stages, and kebbie asks you itself to verify one.
- kebbie report --after-push names a check kebbie runs once CI is green, closing the task when it holds.
- A task raises an obstacle with kebbie obstacle, and kebbie's investigator decides it once.
- Found by tasks in the backlog gathers what tasks notice outside their work, for you to start, add or dismiss.
- A sign-off card has three parts, Built, Decisions with who took each, and Also noticed.
- The board shows the rules check under a task when it finds a project rule broken.
- tests.before_push = "full" holds a ready report and every push until the full suite passes on the task's HEAD.
- The keeper tests each unpushed commit on its own in a repo with worktree setup.
- kebbie stage is now kebbie try, and kebbie try --off takes a task off local main.
- kebbie tell works from any session on the machine.
- The lead writes each short backlog item out in full, and ⏎ on an item opens its card to answer its questions.
- A backlog source is local or vault, not both, and kebbie doctor flags an older config that lists both.
- kebbie update refreshes Codex's kebbie.rules, so a Codex task runs kebbie's new commands without asking.

### Fixed
- The board and the keeper use far less CPU and git, also with a long vault backlog.
- A notification or command result the hub could not take is sent again instead of being lost.
- A config.toml that does not parse closes the hub to your devices until it parses again.
- An answer you gave on a backlog item is kept while the lead is still writing the item.
- Accepted commits and reviews match what a push sends.
- A Codex task runs git add and git commit in its worktree without asking to leave the sandbox.
- A task starts with the profile task.profile names, and "none" means kebbie's built-in task or reviewer.
- A reopened bug that went to kebbie's maintainers is sent again, and kebbie issue report says why one cannot go.

## 0.37.0

### What's new
- A profile can name a kubeconfig, so its tasks and scheduled routines manage a cluster with that login alone.
- kebbie routine add takes --profile, the profile the routine's task starts with.
- kebbie doctor warns about a profile's kubeconfig that is missing, readable by others or your default one.
- A task's shell refuses git push in every form and holds no GitHub token or git login.
- An ops task keeps your ssh agent for its ssh to other machines.
- A sandboxed task runs no kubectl or helm unless its profile names a kubeconfig.
- kebbie update and the install script check a release binary's build attestation with gh.
- Every release carries a CycloneDX SBOM next to the binaries.

### Fixed
- A sandboxed task's shell reads no cloud, cluster, Docker or agent credentials, nor kebbie's state.
- Test runs count only real tests: a heredoc line is no test run, and a run of zero tests reads unknown.
- A long test command in the background is judged on its whole line, and sends only its own task back to review.
- Test runs that end at once in parallel shells are all recorded, and a pending background run no longer slows the shell.
- A test run recorded without the sandbox reads unverified wherever it shows.
- A pushed task whose CI never starts moves to Needs you after 30 minutes instead of closing as green.
- Two tasks started at once in one repo each get a worktree of their own.
- A follow-up kebbie starts for a comment takes its mode from its own repo, never bypassPermissions.
- Queued pushes stay in line while git cannot read a worktree, instead of being dropped.
- A task kebbie pushed closes with one done line, no longer said to have landed outside kebbie.
- kebbie doctor --fix and kebbie update put the push block back in a worktree whose hooks were changed.
- A comment fix without a subject gets one written from its change.
- A sandboxed task's plan file outlives a restart of the machine.
- A Codex task starts without asking you to trust kebbie's hooks, also after an update changed kebbie's plugin.
- The lead's push waits for the task named in --after, and your own push warns that it went first.
- Done and drop name a task's halves still open in other repos.
- Rewording a commit waits for kebbie's other rebase of the worktree and gets past a held index.lock.
- The report window sends exactly the bugs you read, each once, even when two sends overlap.
- kebbie doctor names an unreadable hub identity file instead of saying not connected.
- Update restarts only real boards, never a command such as kebbie start board.
- A held message is delivered once, even when the board and the keeper both wait for the message log.
- A bug report hides the secret after Authorization: Basic and after a name such as password:.
- A commit message or routine prompt opens in your editor from a private file, never a shared temp folder.
- A question the lead marks answered stays on the board until the task moves on, so you can still answer it.
- The reviewer reads diffs without the repo's own diff drivers.
- A task's review pane opens after an edit whose text holds a newline or a tab.
- The review split refuses a base that is an option, and opens when kebbie's path holds a quote.
- The lead runs its allowed kebbie commands without a permission prompt.
- A vault log line that starts with - reaches the vault whole.
- The install script takes the highest kebbie version, also after a patch release to an older one.
- kebbie update installs a downloaded binary only when the archive holds it as a plain file.

## 0.36.0

### What's new
- kebbie issue report --all, or a in the board's bugs to send, sends every waiting bug on one yes, paced to the endpoint's 5 per 5 minutes and waiting out a busy answer.

### Fixed
- kebbie records a test run after cd x; or a separate VAR=$(…); statement, and through timeout, nice or time.
- A task hears at once when kebbie leaves a test-like command unrecorded, and why.
- A test command piped into tail or grep is judged by its result line, and recorded as unknown without one, never as passed.
- A test run that goes to the background shows as unknown until it ends, then with its real result.
- Headless Chrome and Playwright start in a task, whose temp folder now has a short path in /tmp.
- A review that only asks for your confirmation waits under Needs you with its finding, and your answer there passes it; a task held by a review's findings shows the first one on its row.
- A worktree git cannot read shows its error on its own row under Needs you, and the rest of the board shows as usual.
- A task that rewords a commit its review asked changes for goes back to the reviewer when it reports ready, instead of keeping the push refused.
- A ready task held only by uncommitted files names them on its row, and its push window opens ready to push the commits alone; approve says the same.
- A pushed task's menu no longer offers rebase, tidy, push, let the lead push or keep rebased, and G re-runs its failed or cancelled CI.
- A follow-up started for a comment runs in the permission mode of the task started last, unless a profile or config sets one.
- A prompt on a task's screen reaches the lead when its turn ends, without waiting out a conversation with you.
- A task whose work belongs in another repo asks the lead for a half there instead of making a worktree by hand that Push cannot see.
- A push's rebase that meets another git's index.lock half-way waits and goes on, instead of failing on its own rebase.
- kebbie runs one rebase at a time in a task's worktree, and leaves a rebase it did not start running instead of aborting it.
- A ready task can name a task to push before it with kebbie report --after, and Next's push group puts that one first and shows "after <task>"; a wait counts across repos.
- Update restarts every board it finds running, in any Space, and kebbie doctor names a board still on an older kebbie.

## 0.35.0

### What's new

- Error signals and the install signal are off until you say yes in kebbie setup.

### Fixed

## 0.34.2

### What's new

### Fixed
- The board's Areas page and vault backlog read mindin's index in ~/.cache/mindin on a new machine.

## 0.34.1

### What's new

### Fixed
- kebbie update --check finds the vault plugin's latest version when the plugin lives in another repo than its marketplace.

## 0.34.0

### What's new
- kebbie setup is six steps: this machine, agents, vault, backlog, error signals and one review of every write, grouped by tool; each agent found shows its version, sign-in and plugin, and every ticked agent gets kebbie's plugin and approval rules without a question
- The vault step of kebbie setup asks where the vault lives, your own server, an S3 bucket, a local folder or none, preselected from what the vault answers, and runs mindin setup for a new place as you apply, installing mindin first when no command on the machine can; the command kebbie runs is its own pick, shown once, and the vault reaches kebbie's [vault] command, the Claude vault plugin and Codex's config.toml, each listed on the review
- kebbie setup --yes applies the guide's defaults, herdr's keys and each ticked agent's plugin and rules among them, printing every write; kebbie setup codex --yes also writes Codex's rules file and vault server
- kebbie reaches the vault through its own [vault] command, the same for tasks in Claude Code, Codex or Cursor: kebbie setup finds the vault commands in the Claude vault plugin, Codex's and Cursor's MCP config and on PATH
- kebbie asks the vault command what it is with about --json and makes only the calls its stated capabilities cover; a vault without about, such as notes-vault-mcp up to 0.13, is read from its status and help as before
- kebbie doctor in a terminal shows what needs you first, each with its fix, then one line per group (kebbie, Claude Code, Codex, Vault, herdr, Tools, Files, Tasks, Signals) with what its checks found; kebbie doctor --all shows every check under its group, and --plain, NO_COLOR or output that is not a terminal keeps the ok, warn and fail lines
- kebbie doctor shows the vault command's package, version and capabilities, and says when it fails, lacks a capability or its package has a new name; kebbie doctor --fix writes the suggested [vault] command after your y
- kebbie update --check names the vault plugin's package as the plugin pins it and its command answers, and the vault plugin is known by its vault server rather than by a package name, so updates keep finding both after a rename
- A release action's bump marker can name {package}, the repo's package name from pyproject.toml, Cargo.toml or package.json, so a renamed package keeps its release action
- A Claude task is asked by the vault plugin to save what you or the lead told it once a few messages have gone without a vault write; it still skips the log check, since kebbie writes a task's log lines (needs the vault plugin release that brings this)

### Fixed
- A restarted Codex task runs with its task's profile, sandbox and permissions as kebbie starts it today, so a task an older kebbie started can write its worktree's git folder again without asking for every commit

## 0.33.0

### What's new
- The board reads the vault from a snapshot the vault server sends where the server has one, so the Areas page, the backlog and the ongoing notes work with a vault hosted on a server and no local index; the keeper fetches it every 20 seconds, or the board while the keeper is off
- A plan kept in a vault note shows on the board without a local vault index too, read through the vault server when the plan is opened

### Fixed
- Codex 0.164 and later keep trusting kebbie's hooks across kebbie updates, so a Codex task starts without Hooks need review; Codex asks to trust them once more after this update
- The Areas page shows its areas in about 0.2 s, where it took close to a second, and in 40 s or more on a machine whose vault had not named its repos' log notes yet
- After herdr restores its Spaces, as after a reboot, kebbie restarts the lead and each task that herdr resumed without kebbie's role and settings, in the same conversation, so the lead keeps its commands and tasks their hooks; until then the keeper counts such a lead as stale, and a refused command and kebbie peers tell the lead that L on the board, Resume this conversation, restores it
- A rules break holds only while the task's commits are the ones the rules check read, so splitting or rewording a commit gets a fresh check even when every file stays the same, where the old break was told again on a commit that no longer existed

## 0.32.0

### What's new
- The hub protocol signs, seals and pairs under kebbie's own domain strings, and the board sends its version as kebbie; a machine needs this release to reach hub.kebbie.dev, which speaks only this protocol
- kebbie doctor checks the task hooks: it names open sessions and the lead whose hooks run a kebbie binary that no longer exists, and tells you to run kebbie restart

### Fixed
- A Codex task with task.sandbox = false can write the package caches, ~/.npm, ~/.cache and ~/.cargo or a profile's allow_write, so npm ci in its worktree no longer stops to ask you

## 0.31.0

### What's new
- kebbie start --no-note starts a task without a vault note, for a throwaway task
- task.require_accept = true holds every push until each commit it takes is accepted: kebbie push, the board's push and push in order refuse with the first step to accept and how, and a ready task with one waits under Needs you as accept step N; off by default, and no effect with task.steps off
- v on a task opens a review menu, review · <task>, with its commits since main and the assessor's word: v sends it to the reviewer, and on a task in review v withdraws it; with review.second set, s reviews with a second opinion beside the reviewer and o runs the second opinion alone
- review.profile picks who reviews, the built-in reviewer or a review profile of yours, and its verdict holds the push; review.model is that reviewer's model; the Settings page picks it from the review profiles whose agent you set up
- review.second asks a second review profile, a Codex one for instance, for its opinion: offered with s, or "always <profile>" with every review; it never holds the push, its points show on the task's row as second opinion: 2 points · v i reads them, i in the v menu pages through them, and the lead passes them to the task as a review's findings; kebbie review --second and --second-only run it from the shell
- The new-profile steps ask What is it for? after the name: a review profile starts from a review profile, takes only an agent, model, effort and role, written as kind = "review", and is never a task's start or task.profile
- A review profile can run Codex: codex exec in Codex's read-only sandbox, without your Codex config, MCP servers, plugins or rules, started by the keeper with the codex on its own PATH
- Only the agents you chose in setup are offered where a profile's agent is picked: without Codex set up, the new-profile steps offer Claude Code alone and no Codex profile as a start or as task.profile, and a Codex profile copied from another machine shows ⚠ Codex is not set up: kebbie setup codex on the Settings page, in kebbie profiles and kebbie doctor, and kebbie start --profile refuses it with the same words
- The board's Settings page has a Profiles section: kebbie's own profiles, task, reviewer and ops, under FROM KEBBIE apart from yours under YOURS, each with its agent, model, effort and role, the agent's own default model shown dim and a ⚠ on a Codex profile whose model Codex does not offer your account, and the selected one shows its role in two layers: kebbie's role from the installed kebbie, which updates with it, then your role file read after it; m picks the model from Codex's own list for your account or Claude Code's opus, sonnet, haiku and fable, e the effort from the levels that model takes, r on one of yours its role from the role files in ~/.config/kebbie/profiles with the profiles that share each, a new empty one or a copy, and on one of kebbie's shows kebbie's role read-only or adds your lines in profiles/<name>.md, which no update writes; d goes back to the agent's defaults and ⏎ opens the file, and a pick writes only that key, a built-in profile getting a file of its own with it; the reviewer's row shows review.model when it is set, and m there writes review.model; n adds a profile in six steps and a check, as a routine is added: its name, the profile it starts from, Claude Code or Codex, its model and effort from the same lists as m and e, and its role, a new empty file, a copy of the start's or a role file other profiles share, taking the start's about, for, skills, permissions and sandbox, never kebbie's role, and y writes it once it loads; x deletes one of yours after a y / n, its role file too when no other file in the folder names it, and keeps kebbie's own, one an open task runs on, one task.profile names in any config and one a routine starts its tasks with
- Every pick on the Settings page, a config key's values, a profile's model and effort and task.profile, asks in the form of the new-routine steps: a question, what it means, the answers with the one in effect marked now, as an answer of its own when the list does not offer it, and the keys under them, titled as model · codex-build, and a click chooses or closes it as on the Routines page
- task.profile on the Settings page is a pick of the profiles there are, each with what it is for, and none (task) removes the key, where any name could be typed; kebbie doctor warns of a task.profile in config.toml or a repo config that names no profile, with the profiles there are
- A Codex profile takes Codex's own effort levels, ultra, none, minimal and persistent among them, where kebbie refused any but Claude Code's five; a Claude profile still takes low, medium, high, xhigh or max
- kebbie restarts a Codex task that runs older code, as it does a Claude one: after kebbie update, after a newer codex lands on PATH, or when it runs without kebbie's plugin, it resumes the task's conversation with codex resume once it is idle, out of focus, its composer empty and no start-up question showing, where kebbie restart left every Codex as it ran; kebbie restart lists them under Claude and Codex sessions
- kebbie profiles shows the model a Codex profile without model runs, from Codex's own config.toml, as model gpt-5.5 from Codex's config.toml, and kebbie doctor names it on a codex model line
- The lead plans each task by its playbook, the skill kebbie:playbook: nine recipes, from a small fix with its test to a feature with a mockup you approve before its plan and build, each with when it applies and where you are needed; the lead answers a question about why something was built from the task's note and the vault, archive included, not from the board's tasks
- The lead names how each task is done when it starts one, as kebbie start --recipe "small-fix: one function and its test" from nine recipes, and the board shows recipe: small fix under the task's row with its why on the open task; kebbie recipe lists the recipes, shows a task's or changes it, and the choice goes to the task's note, in the vault or in kebbie's own notes folder when the task has no vault note; the follow-up a comment's card starts carries the recipe follow-up
- On a ready report, a short read-only assessor judges whether the task's whole work, its pushed steps included, needs an independent review, by its size, its complexity, its tests, the database, business logic and security, and the task's row says why, as review suggested: changes how VAT is rounded and its tests · v or no review: wording in two templates; review.auto = "suggest" (the default) leaves the review to you and the lead, "run" starts the reviewer without holding the push, and "require" holds the push until it passes
- kebbie doctor and the setup guide's Agents step say whether Claude Code and Codex are logged in, from claude auth status and codex login status, with claude auth login or codex login as the fix; an agent that gives no answer reads as login not checked
- The setup guide gives each agent you choose its own steps after Agents: Claude Code's plugin, login, approvals, vault and updates, and Codex's plugin, approvals, vault server and updates; kebbie setup claude and kebbie setup codex open it on that agent's steps alone, Review and apply included, and nothing is written before ⏎ there
- Each setup step that writes another tool's file offers kebbie does it, I'll add it myself or Skip; what you add yourself is shown on the last screen as exactly what goes where, and printed in full when you quit, and kebbie doctor names it until it is in place, a task running either way
- Codex's Approvals step writes ~/.codex/rules/kebbie.rules, which lets the ten commands a task runs, kebbie report, tell, ask and steps among them, past Codex's approval question; kebbie push, approve and review still ask
- With kebbie's vault on, Codex gets the vault plugin's own server in its config.toml, appended with the rest of your file as it is, so a Codex task keeps its own note; the S3 keys never go in the file: Codex reads them by name from its environment, kebbie starts Codex tasks in a tab whose shell has them, never on a command line, and the task's own commands don't get them; kebbie doctor fails its codex vault line while the server is missing
- kebbie checks once a day for a newer Codex, read where Codex's own update check reads it, and in Codex's model list for a model a profile names that is gone or has a newer one in its place and for a change of Codex's default; each finding is one notice on the board and a line in kebbie doctor
- After U updates kebbie, an agent updates window offers a newer Codex beside how it is installed, and ⏎ runs Codex's own installer; update.agents = "auto" installs it with U and says so, "notify" shows only the notice, and Codex tasks restart on the new version once they are idle
- A task whose profile names a Codex model Codex no longer lists starts on the model Codex names in its place, else on Codex's default, with a notice on the board and a word to the lead; the profile file stays as you wrote it
- kebbie doctor warns of a Claude profile that names a full model id, which keeps its tasks on that model, where an alias (opus, sonnet, haiku, fable) follows Claude Code to each new one
- The lead tells you kebbie's own task commands are safe to let through when an agent asks before one, and recommends its don't-ask-again answer
- N on the board opens Next: what needs you in one numbered list, in the order to do it, under STOPPED ON YOU (the task most others wait behind first, then the one waiting longest), PUSH, IN THIS ORDER (what other tasks of its repo wait on first, two tasks in the same files in the order they were built, then the one ready first) and TO READ, with how long each has waited and a line counting what is working, queued and parked; ⏎ opens the question, the push or the card, and P pushes the push group in that order after a window that shows it, the first that is refused stopping the rest; with nothing waiting it says Nothing needs you and what is on its way in
- kebbie next prints what needs you, numbered in the order to do it, and the lead answers a question about status or what to push first with it
- The phone shows what the board shows: Next above the groups in the order N gives it, per machine; each task's title, agent and model, recipe and review assessment; a prompt on an agent's screen, Codex's approvals among them, under Questions with its command and options, counted in the badge; the task's review section with whether the push waits for the reviewer; the queued and parked tasks, routines and away mode; and a task's steps with how many wait for your accept and which is next only under task.require_accept, otherwise that push takes what is committed. Update the hub first: an older hub's web app refuses the new board

### Fixed
- A push whose rebase git stops for a reason other than a conflict, such as no user.email in git, says git's own reason and leaves the branch as it was, where it was handed to the task as a conflict with nothing to resolve
- kebbie restart no longer takes a session for one running an older Claude Code or Codex when the agent was installed in the same second the session started
- A Codex start whose trust question is drawn after herdr calls Codex ready says Codex asks whether you trust its folder and holds the prompt, where it said Codex's input box already held "1. Trust and continue"
- A Codex task commits, stashes and rebases without asking, and reaches kebbie's sandbox hosts, npm and crates.io among them, where every commit and every npm ci waited on an approval: with task.sandbox on it runs under kebbie's own Codex permission profile, which writes what a commit writes in .git but never its config, hooks or push block, and reaches only the sandbox's hosts through Codex's network proxy; with task.sandbox off, Codex's workspace-write gets the git dirs and the network
- A Codex task's row says its Codex runs the tests, resolves the conflict, fixes the red CI, is taking a turn or says the failure is outside the code, where it said its Claude, and a task whose agent is gone says no agent
- The update window scrolls a list of what's new and fixed taller than the screen with ↑ ↓, PgUp PgDn, Home End and the mouse wheel, its keys line staying at the bottom with ↓ more while there is more, where the list was cut and the wheel closed the window
- A Codex task's title on the board is the title Codex gives its conversation alone, where it read as Action Required | Fix the flaky checkout test | wt1.app, with Codex's status and the worktree's name around it; a title kebbie already kept that way shows the conversation's title
- A Codex task that stops on an approval or a choice mid-task, its terminal titled [ ! ] Action Required, waits under Needs you and the lead hears the question with its options and the keys Codex shows, where the task showed under Working · nothing yet; kebbie choose takes an option's number or its key, as kebbie choose <task> y --prompt <id>
- A kebbie command a sandboxed Codex task ran inside Codex's sandbox says to run it again asking to leave the sandbox, which you or the lead approve, where it told Codex to drop cd and pipes as a Claude task must
- A Codex task with a vault note sends the lead the note's Problem, its decisions and its solution with kebbie tell lead, and the lead writes them, kebbie's recipe and assessor lines among them, where its role sent it looking for vault tools a Codex session does not have and it stopped to ask; it puts its plan to you as a file
- An API error that stops a Codex task's turn puts the task under Needs you with the API's own message, as stopped by a model that is not available: The 'gpt-5.1-codex-max' model is not supported when using Codex with a ChatGPT account., and the lead hears it, where the task showed idle · nothing yet
- kebbie types into a Codex composer only when it shows nothing or Codex's own placeholder, and a Codex start whose composer already holds text keeps the task's prompt until it is empty, where the prompt was glued onto the text already there
- A Codex task on one of Codex's start-up questions waits under Needs you with what Codex asks, and the lead hears it, after a restart or a resume too, where it showed under Waiting for work · nothing yet; a restart reads Codex's screen for them only until its first turn, so start-up words in a later diff keep no task from restarting
- The setup guide shows Codex on, and kebbie doctor names the plugin's folder, on a machine whose kebbie Codex plugin sits under kebbie@kebbie, where they showed Codex off and the plugin not installed; kebbie setup codex or kebbie update moves it to kebbie@kebbie-tasks
- A Codex start that meets Codex's welcome and sign-in screens, its notice of a new model or its update screen types nothing into them: the start says Codex asks you to sign in, which model to use or whether to update it first, as it does for the trust and hooks questions, and kebbie types the prompt once you have answered; the Codex sessions kebbie starts skip Codex's update check, so the update screen shows only where a managed config forces it
- A Codex task shows its name on the board and in the start's task line until Codex names its conversation, where it showed the command line the shell had put in the terminal's title
- A text kebbie could not deliver to a Codex task says Codex did not take it, where it named Claude
- kebbie's Codex plugin keeps working in a repo that ships a Claude marketplace named kebbie, kebbie's own among them: its id is now kebbie@kebbie-tasks, which Codex never installs a repo's copy over, kebbie update and kebbie setup codex move the plugin to it, and kebbie doctor names a copy Codex installed in its place
- A full review gives its verdict only when your kebbie review, the lead's or the keeper started its reviewer, with the nonce the rules check already carries, and runs the claude kebbie resolved for it; a review a task asks for, with kebbie review, its report or a test run, waits for the keeper to start it from its own environment
- kebbie setup codex --yes, and kebbie setup codex without a terminal, write kebbie's Codex plugin at once and say in one line what they wrote, then list what else the guide offers
- The setup guide's Agents step shows an out-of-date or disabled kebbie plugin in Claude Code or Codex as to update, with kebbie doctor's reason, where it called the plugin in place while doctor said it was out of date
- kebbie update and kebbie setup --yes bring an installed Codex plugin up to date with the new kebbie, so an update that changes its hooks no longer stops Codex tasks until you run kebbie setup codex; a machine without the plugin gets none

## 0.30.0

### What's new
- kebbie reads the comments colleagues leave on the commits it pushed, for seven days after each push: a read-only Claude judges each one as holds, opinion, praise or a question for you, and kebbie comments and kebbie comment show list them with a reply to send; comments.watch and comments.watch_days set it, and kebbie doctor says when a repo is not watched
- The board shows those comments under READY TO PUSH as their own cards, apart from Needs you and the lead: ⏎ opens one, a comment that holds reopens its task or starts a follow-up with the proposed fix and its commit message, and once the fix is pushed the card holds the reply, which y copies for you to post
- Z parks a task until tomorrow, Monday, a date or until you bring it back: it keeps working, leaves its group for one parked line that counts its questions and red CI, and stays out of the lead's summaries and your notifications until it comes back by itself; kebbie park and kebbie unpark do the same from a terminal
- The bugs to send fold into one row under Work that you select like a task, as the parked line does: ⏎ opens it and esc folds it back, and B is no longer a key
- Installed from herdr's plugin list, the board opens the setup guide each time it starts until kebbie's Claude Code plugin is installed, then restarts the lead on it
- Tasks work in steps by default: a task lists its steps with kebbie steps before its first line of code, one commit each, and you accept and push them one at a time; task.steps = false in config.toml or a repo's own file, or space on task.steps on the board's Settings page, turns it off
- herdr's tabs carry fixed names: kebbie in the lead Space and the task's name on a task's tab, set when kebbie creates or next starts them, instead of words from Claude's own title; a tab you renamed yourself keeps your name

### Fixed
- A step with a long title keeps its state in view on the board: the title is shortened with … instead, and the rules part reads in short, as committed · rules ?, rules ✓ or rules: 1 break
- A kebbie checkout you renamed or moved no longer leaves herdr starting nothing after a restart: the keeper links kebbie in herdr again from the current checkout and says so under messages, and kebbie doctor --fix does it when no keeper runs
- An install of kebbie's default branch from herdr's plugin list moves to the latest release on its next update, where the release channel refused it as a checkout you develop in
- Installing kebbie's default branch without Rust names the latest release and the install script as the way out, where it said vX.Y.Z
- An update of kebbie linked from your own checkout says it builds that checkout and how many commits it holds ahead of its upstream

## 0.29.1

### What's new

### Fixed
- A task the lead starts no longer pulls you into its Space; only a task you start takes focus
- Setup inside herdr ends in the lead's Space with the lead on the new kebbie, instead of
  opening a second board where setup ran
- The board no longer shows old text after its pane changes size while an ssh client is
  detached, and ctrl+l redraws every cell
- A stale lead says why it is stale, and a lead a restart cannot mend no longer offers L

## 0.29.0

### What's new
- kebbie setup opens your board when it is done: any key once it has applied, or after h has connected the hub
- kebbie:work-rules cuts a branch into steps in the order they go out: preparatory commits such as a migration, an interface, a move or a rename first, the change itself last and small, each one finished and pushable on its own
- With task.steps = true, off by default, a task lists its steps with kebbie steps before its first line of code, one commit each, keeps building the next one while you accept and push the last, and lists them again when you say the split is wrong; kebbie steps shows each one as planned, in progress, committed or accepted, with the pushed ones as a count
- kebbie accept <task> <sha> marks one of a task's commits as accepted by you, whatever the setting; it holds through a clean rebase or a reworded message, a changed line takes it back, and --withdraw takes it back too
- A task in steps shows them under its row on the board, with N to accept and the pushed ones as a count; the status line counts the commits waiting for your accept, and the push window marks accepted commits and opens on the last of them, so p pushes what you accepted while the task keeps working
- kebbie hub leave, and l in the board's H window, remove the machine from the hub, so the phone no longer lists it; a hub without that call still lists it, and kebbie says how its admin removes it
- The phone shows a task's steps under its row as the board does, each with its number, title and state, the pushed ones as a count, N to accept on the row and the total to accept at the top; a hub from before steps cannot open a board that carries them, so update a hub of your own first
- kebbie push --through, and p in the push window, leave the task's worktree alone: uncommitted work no longer stops it, the commits go out rebased in a worktree of kebbie's own, and the task's Claude rebases onto the new default branch when its work is committed; a commit it makes meanwhile no longer stops the push
- kebbie accepted <task> [--json] lists which of a task's commits are accepted, and a task may run it
- kebbie steps refuses a word it would take as an option; titles that start with - go after --
- The review split is kebbie's own view beside the diff: the task's steps, or its commits, as tabs with their marks, the selected one's commit message and its files on top, and nvim below showing the file you pick at once; ← → pick a step, ↑ ↓ a file, a accepts the step and moves on to the next one waiting, r marks a file read, / filters, m hides the message, and a click picks a step or a file
- tab moves between the steps, the files and the diff, and back; a review 120 columns wide or more puts the diff beside the view instead of under it
- The review split needs only nvim, not fzf
- A task whose review asked for tests goes back to the reviewer by itself once it records a passing run on the reviewed code
- A task in review says on its row who acts next: waits on the reviewer, or withdraw with v to push without a pass when it is yours
- The board's To review group is In review; board.groups takes "in-review", and "to-review" still works
- The reviewer reads every test run on the reviewed code, one line per command, and the older ones only when none ran on it
- The reviewer tells a broken test-run hook from no test run, and hears of commands that look like test runs but are not recorded
- A task that runs a command that looks like a test run, such as script/test or make test, but is not in task.test_commands names it on its row, with the hint to add it there so its runs are recorded
- Messages to the lead, kebbie's notices and desktop notifications name a task the way the board does, by its title with its name
- kebbie tells the lead live only what asks it to act; a passed review, a task started, pushed or closed, and a rebase or red CI the task resolves itself come with your next prompt to the lead, grouped by task
- While you talk with the lead, what asks it to act waits, and goes as one message grouped by task once you have been quiet for 3 minutes and the lead is idle; a prompt on a task's screen comes first, and in away mode nothing waits
- With [report] inbox_token set, an error signal at least three installs report for the same version, component and kind on one UTC day becomes one kebbie bug, such as "board.render: panic in 0.28.0 (4 installs on 2026-10-28)"; later days update that bug, and a new version opens its own
- A bug report or signal the inbox files adds one line under messages on the board, "New bug report: <title>", and leaves the lead alone
- Once a day kebbie sends its maintainers an install signal, so they can count active installs per version and OS: a random id made for this install, kebbie's version, the OS and architecture and the update channel, and nothing else; [report] signals = false turns it off with the error signals
- kebbie.dev's docs show a new release's pages within minutes of it being published
- The board's keys window (?) says how to report a problem with kebbie: B, or ask the lead

### Fixed
- Messages from kebbie show in Claude Code as one collapsed line from @kebbie that ctrl+o expands, instead of in full with Claude Code's peer warning
- y in the review split's diff copies to the clipboard, also over SSH from a machine with no clipboard tool, through the terminal
- c in the review split's diff comments on lines selected with a drag or V
- A question answered in your own words that asks the task something gets an answer from the task, as a new question on the board, before it writes code
- prefix+space in a lead Space whose board is not running starts the board, instead of leaving the lead
- A CI run that GitHub cancelled, because a deploy window refused it or a newer push superseded it, is no failure: the task stays under CI running, says which workflow waits for the next run on main, and closes once a later run on main that holds the pushed commit passes
- A task whose hooks run a kebbie binary that is gone restarts once it is idle, with settings that run kebbie, so its test runs and its vault gate work again; kebbie restart says what it restarted each session for
- A task that follows main is not rebased while it waits on you, with an open question or under Needs you, and follows again once it moves on
- A task's git push to a local path or a file:// URL, such as a repo a test makes, goes through; every network URL stays blocked
- A task's git push to a host:path URL such as git@github.com:acme/app.git fails at once, as every other network URL does, instead of starting ssh to a host named kebbie-blocks-push; kebbie update renews the block in every pooled worktree
- A listed test command run as ./script/test is recorded like script/test, and either spelling in task.test_commands matches both
- A task under CI running shows no review state: the code it was reviewed on is pushed
- The lead works without narrating its steps and ends each turn in three short parts: done, going on per task, and what needs you last with the exact answer it wants; a turn kebbie's messages started that needs nothing from you ends on one line
- kebbie update says Updated only for a plugin it updated, and names what became of one it did not, such as a Claude Code plugin that is not installed
- A task in review shows the review's state without rules not checked: the reviewer checks the rules, so a review under way or of the current code covers them
- A task's row shows your answer to its question, with the task working on it, until the task reports again, instead of the question it asked

## 0.28.1

### What's new
- The install command says what it installs, from which tag and commit, and what it changes, then asks once, and herdr's own listing shows only when the install fails
- kebbie setup has no hub step and never touches the hub; once it is done, a machine that is not connected gets a box offering the board on your phone: h connects now, any other key closes, and kebbie hub connect or H on the board connects later
- kebbie setup fixes the kebbie doctor warnings it can as rows of its review, shown before ⏎ like every other: kebbie's statusLine in Claude Code, the keeper and kebbie's herdr plugin; it ends with the doctor's count and next steps of a command and why each, and a warning that needs your choice is one line to kebbie doctor
- kebbie setup's review says each line in a few words, such as ~/.local/bin/kebbie or prefix+f added, herdr reloaded

### Fixed
- The hub's QR code is drawn in half blocks, which every font draws, in terminals other than Ghostty, kitty and WezTerm, and in octant blocks in Ghostty over SSH too; KEBBIE_QR=halfblock or octant picks one

## 0.28.0

### What's new
- kebbie setup is a guide of eight steps, one box each with the steps on the left: this machine's name, the agents (Claude Code, and Codex on or off), herdr's keys, the backlog's sources, the vault (a folder or an S3 bucket, configured for you with nothing to paste), the hub (straight to its connect card) and error signals, then a list of everything it will write or run, applied on ⏎ line by line, and next steps: what is still yours to do, each with its command or key, such as codex login, kebbie hub connect or a kebbie doctor fix; nothing is written before that, s skips a step, ← goes back and esc quits
- Run again, kebbie setup starts from this machine's values and marks what is already in place; kebbie setup --yes takes the defaults without asking, for scripts, and kebbie setup vault and kebbie setup codex open the guide at their step
- A herdr key you already use for something else is named in the setup guide, with a free key offered for kebbie's
- The board has a Settings page, on , or with kebbie config edit: every key kebbie config prints, by section, with its value, the layer it comes from and what it does, changed in place in config.toml or the repo's config with its comments and order kept, each write checked by kebbie doctor; a key from a linked team file asks whether to change the team's file or override it here
- On the Settings page, task.rules_skill and worktree.setup_skill offer a copy of kebbie's skill in ~/.claude/skills to edit as your own
- task.rules_skill and worktree.setup_skill take a Markdown file by its absolute or ~ path as well as a skill's name: the task gets the file's text in its role, and the reviewer and the rules check in their brief
- kebbie config and the configuration reference say plainly that restart.auto restarts only the sessions running older code than is installed, after an update or a new Claude Code, and that restart.idle_minutes is how long such a session waits to be idle and out of focus first
- kebbie setup adds three herdr keys, prefix+space, prefix+f and prefix+t; updating is U on the board, so prefix+u is no longer added
- Install with one command, curl -fsSL https://kebbie.dev/install.sh | sh: it checks what kebbie needs, installs the latest release in herdr and runs setup, with no herdr restart and no path to paste
- Connecting a machine from its link hands it your account's key: the machine checks the key against the link's secret, pins it, and seals every board to your account alone, so any phone or browser you sign in on with your passkey reads it, with nothing to add on the machine; kebbie hub status shows the account and its key's two fingerprints
- A machine approved by its typed code, or joined with a join code, posts no board, and the card, the H window, kebbie hub status and kebbie doctor say to connect it from the link: kebbie hub leave, then kebbie hub connect
- The board goes out at least once a minute while nothing changes, well within the day the hub keeps it, so an idle machine stays awake on the web and one really asleep shows as asleep
- Notifications through the hub are not available in this version: the phone shows the board when you open it, and notify.command still tells you on the machine when a task needs you
- Connecting a hub opens the browser only when you press ⏎, so you can read the card first
- The hub's QR code for connecting is drawn small in the terminal's own colours, in octant blocks in Ghostty, kitty and WezTerm, which the iPhone camera reads as a code and not as text, and in braille elsewhere; KEBBIE_QR=octant or braille picks one, and in a narrow pane the code sits under the text
- KEBBIE_HUB_DEV=1 points kebbie hub, the H window and the connect card at a dev hub on localhost:8470 (KEBBIE_HUB_DEV_URL for another address), with its own identity in hub-dev/, and says dev hub wherever it shows the hub; the real hub connection stays as it is, and the keeper posts the board to both
- kebbie setup and kebbie hub connect pick the hub with ↑ ↓ and ⏎; k and o still choose at once
- The hub window shows this machine on its hub with when the board last went out and where to sign in to see it; n renames this machine and l leaves the hub
- Connecting a hub shows a card: a QR code, the code to check on the page, the time left, and c to copy the link
- kebbie setup offers the hub as an optional last step, and asks which hub before the machine's name
- Signing in on the kebbie hub no longer asks for an account name
- kebbie speaks of the bugs in kebbie you ran into, plainly, on the board and in its messages
- The update shows each step as it goes, with a bar while kebbie builds or downloads, and ends with what's new and what restarts
- The line about the lead restarting on the new kebbie is short and always fits the board
- One bar shows the whole update, from fetching to the restarts, weighed by how long each step took last time, and the summary comes once it is full
- On the main channel kebbie calls itself kebbie main, in kebbie --version, kebbie doctor and the update window, and the board's ? window ends with which kebbie runs
- On the main channel the board's update notice counts the new commits, ↑ kebbie main, 3 new, and the update window names the commits it went from and to
- L on the board asks whether to start the lead fresh, on a new conversation from its role and the vault, or resume it; kebbie lead --restart --fresh starts it fresh, and the board says when the lead's context is nearly full

### Fixed
- The hub's QR code draws its light modules and quiet zone in the text colour and leaves the dark ones to the background, so on a dark theme it reads dark on light as a QR code should
- L on the board restarts the lead whenever you press it, and its result goes by like the board's other results
- prefix+space brings the board back in the lead Space after you quit it or closed its pane, and creates the lead Space with its board when there is none, never a second board
- The lead and other sessions restart onto each new kebbie again; a restart for an earlier update no longer holds them back
- The update's summary lists what was written since the kebbie you had, names only the bugs this update fixed, keeps its restarts up to date while open, and the board restarts itself onto the new kebbie when you close it

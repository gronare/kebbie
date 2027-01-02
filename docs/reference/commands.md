# Commands

Every kebbie command with its options and what it does. `kebbie --help` prints the same list.

## Global

| Option | What it does |
| --- | --- |
| `-C <dir>` | Run as if started in `<dir>`. Works with every command. |
| `-h`, `--help`, `help` | Print the usage. |
| `--version`, `version` | Print which kebbie runs: `kebbie main` on the main channel, the version, such as `kebbie 0.27.0`, on the release channel. |
| `version --built` | Print the version and the commit and date the binary was built from, such as `kebbie 0.27.0 (db8963f 2026-10-21)`. |

kebbie names itself the same way in `kebbie doctor`, the update window and the board's `?` window. kebbie reads `version --built` itself to tell builds apart; a build outside git prints the version alone.

Without a name, `land`, `follow`, `review`, `evidence`, `push`, `try`, `done`, `drop` and `reset` act on the task whose worktree you are in.

## Tasks

| Command | What it does |
| --- | --- |
| [`kebbie start`](#kebbie-start-name-prompt) | Start a task in its own worktree, Space and Claude, or queue it. |
| [`kebbie after`](#kebbie-after-name) | List the queued tasks, or start, drop or move one. |
| [`kebbie move`](#kebbie-move-name-file-) | Move work from the main checkout into a task. |
| [`kebbie land`](#kebbie-land-name) | Rebase a task onto the default branch without pushing. |
| [`kebbie follow`](#kebbie-follow-name-onoff) | Keep a task rebased on the default branch. |
| [`kebbie park`](#kebbie-park-name---until-when), [`unpark`](#kebbie-unpark-name) | Set a task aside until later, or bring it back now. |
| [`kebbie wait`](#kebbie-wait-name---on-task) | Make a running task wait for other tasks, and go on once they land, or wait for the lead. |
| [`kebbie project`](#kebbie-project-name) | The open projects; start, show or close one. |
| [`kebbie recipe`](#kebbie-recipe-task-recipe-why) | The recipes, or how a task is done and why. |
| [`kebbie push`](#kebbie-push-name) | Put a task in its repo's push line. |
| [`kebbie try`](#kebbie-try-name), [`try --off`](#kebbie-try-name---off) | Put a ready task's commits on local main to try them, or take them off. |
| [`kebbie ci`](#kebbie-ci---json) | The CI watches of pushed tasks. |
| [`kebbie comments`](#kebbie-comments---json) | Colleagues' comments on pushed commits, each with kebbie's reading. |
| [`kebbie comment`](#kebbie-comment-show-id) | Show one comment, dismiss it or mark its reply sent. |
| [`kebbie done`](#kebbie-done-name) | Close a task whose work is on the default branch. |
| [`kebbie drop`](#kebbie-drop-name---force), [`reset`](#kebbie-reset-name) | Throw a task away, or stop it for good. |
| [`kebbie link`](#kebbie-link-name-item) | Tie a running task to a backlog item. |
| [`kebbie tidy`](#kebbie-tidy-name-note) | Ask a task's Claude to reshape its commits. |
| [`kebbie review`](#kebbie-review-name) | Send a task to the reviewer. |
| [`kebbie evidence`](#kebbie-evidence-name---json) | The test runs kebbie recorded for a task. |
| [`kebbie approve`](#kebbie-approve-name) | Push a task's commits past the rules check. |
| [`kebbie accept`](#kebbie-accept-name-sha) | Accept one of a task's commits, or a whole subtask. |
| [`kebbie accepted`](#kebbie-accepted-name) | Which of a task's commits are accepted. |
| [`kebbie subtasks`](#kebbie-subtasks-name-subtask-) | A task's subtasks, the state of each, the push order and the pushable run. |
| [`kebbie order`](#kebbie-order-name) | A task's push order; move a commit in it, or group commits that go out together. |
| [`kebbie stages`](#kebbie-stages-name-titlerequirement-) | A task's stages: steps to production with a requirement between them. |

### `kebbie start <name> [prompt]`

Start a task in a pooled worktree, in its own herdr Space, with Claude.

- On a task that already runs, it shows it.
- On a task whose Space or Claude is gone, it restarts them in the same permission mode and profile and resumes the last conversation, without sending the prompt again.

| Option | What it does |
| --- | --- |
| `--repo <name>` | Start in that repo instead of the current one. Repeat it for one task across repos: one half per repo, the first focused. See [Finding repos](#finding-repos). |
| `--from <ref>` | Branch off this ref instead of the remote's default branch. |
| `--backlog <item>` | Tie the task to a backlog item, as `kebbie link` does. A vault note is claimed for this machine: see [Two machines, one vault](../explanation/vault.md#two-machines-one-vault). |
| `--anyway` | Start from a vault note that kebbie on another machine works on. Without it, `--backlog` refuses such a note and names the machine and task that hold it. |
| `--mode <mode>` | Claude's permission mode, one of Claude Code's: `default`, `acceptEdits`, `plan`, `auto`, `dontAsk` or `bypassPermissions`. |
| `--profile <name>` | Start with this [profile](configuration.md#profiles) instead of `task.profile`, or the built-in `task`. |
| `--focus` | Go to the task's Space, also when the lead or a task starts it. |
| `--no-focus` | Stay where you are, also when you start it yourself. |
| `--no-note` | Start it without a vault note, as for a throwaway task. |
| `--after <task[@repo]>` | Queue the task until that task has ended as done, or is out and waits only on your verification. Repeat it to wait for several. See [`kebbie after`](#kebbie-after-name). |
| `--at <time>` | Queue the task to start at that local time. |
| `--why <reason>` | With `--after`: why the task waits, in a few words for the user, shown on the board's Queued row. |
| `--now` | Start it now even when a running task in the repo changes files its prompt names. See [Behind a task on the same files](#behind-a-task-on-the-same-files). |
| `--recipe "<recipe>: <why>"` | How the task is done and why, such as `--recipe "small-fix: one function and its test"`. Required when the lead starts a task; see [`kebbie recipe`](#kebbie-recipe-task-recipe-why). |
| `--project <name>` | Starts the task in an open project; each repo the task starts in must be one of the project's. The task leaves the project when it ends, or when the project closes. See [`kebbie project`](#kebbie-project-name). |

A task you start takes you to its Space. One the lead or another task starts leaves you where you are, unless it passes `--focus`.

Without `--mode`, the task starts in its profile's `permission_mode`, then [`task.permission_mode`](configuration.md#keys), and without those in Claude Code's own default. A follow-up the board starts for a comment takes, without those two, the mode of the task started last in its repo, but never `bypassPermissions`.

With `--profile`:

- A task that already runs keeps the profile it started with unless this names another.
- Restarted with a new one, it gets that profile's model, role and rules, and keeps its recorded permission mode unless `--mode` is given too.
- A profile that does not load is refused before a worktree is claimed.
- With `--after`, the queued task starts with it.

With `--after` or `--at`:

- `<task>` alone means every half of that task; `<task>@<repo>` means that half.
- Both need a prompt and take no `--from`. With both, the task starts once both hold.
- `--at` takes `15:00` (its next one), `today 15:00`, `tomorrow 09:00`, `fri 09:00`, `24 oct 09:00`, `2026-10-24 09:00` or `in 2h`.
- A `--why` reads on the Queued row as: "Waits for Billing totals (ready to push): it uses the rounding field. Starts by itself once it is pushed and CI is green."

#### Behind a task on the same files

A task whose prompt names files or modules that a running or queued task in the same repo works on is queued behind that task, as with `--after`, and kebbie says why: `Queued behind board-colours@kebbie: both change src/status.rs`. The Queued row reads `Waits for Board colours (working): both change src/status.rs.` Two tasks on the same files would otherwise conflict at every rebase, and each push after the first would wait for its tests to run again.

- A prompt names a file by its path (`src/status.rs`, `src/status.rs:42`), by its name alone (`status.rs`), by a folder (`docs/how-to/`) or, in a Rust repo, by a module path (`tasks::queue_as` names every file of `src/tasks`). A name counts only when the repo has it: a file git tracks or a running task changed, a folder of the repo or a new file in one, or a module in `src/`. A vault note (`Projects/audit.md`, `vault:Projects/audit.md`), `origin/main`, `and/or` and `std::fs` therefore name no file, and two tasks that read the same note start side by side.
- A running task works on the files its branch changed since it left the default branch, the edits it has not committed, the files it added and what its own start prompt names, so a task started a minute ago counts too. A queued task works on what its prompt names.
- A task across repos is queued whole: when one half goes behind a task, every half waits for it.
- It starts once the task it went behind has pushed its whole branch, or ends, however that ends: done, dropped, reset, landed with red CI or gone. It also starts while that task waits on you, its latest report needs-you with your answer, check or look at a mock or plan not yet given, so a question you leave for hours holds nothing behind it; the started task's prompt says to expect the other one on the same code. A task you named with `--after` still has to end as done, or be out and wait only on your verification.
- A fix task the fault watcher queues names no other fix to wait for: it starts as soon as fewer than two fix tasks build, the oldest queued fix first, and goes behind another task only when both change the same files. A fix that waits on your answer or your push, or is out and waits only on your verification, builds nothing, so it takes none of the two places. A fix queued behind the fix before it under the earlier rule loses that wait at the next round. A fix task carries no start time and no daily limit, so the tenth fix of a day starts as soon as a place is free, as the first did.
- `--now` starts it at once anyway; `kebbie after <name> --now` starts one already queued. `--from` skips the check too.
- Only you and the lead queue a task, so when a task's own Claude starts one that would go behind another, the start is refused and names the files and `--now`.
- The investigator's task for an obstacle starts at once: the task that raised the obstacle waits for it.
- A start with no prompt, such as `--backlog <item>` alone, a start from the board's area page and a start of a found item are not checked.

Prompts at the start:

- In a folder you have trusted in Claude Code, or one under it, kebbie answers Claude's "Trust this folder?" or "Trust this repository?" itself. Claude Code asks the second in a task's worktree, once per repo, even when a folder above it is trusted. A trust question that covers more, such as your home folder or every worktree, stays yours.
- When Claude Code asks whether to resume a long conversation from a summary, kebbie answers **Resume full session as-is**, never **Don't ask again**.
- In one you have not, that answer is yours. The prompt waits, and kebbie types it in once you have answered and Claude's input box is empty, while the keeper or an open board runs. If you type a first message yourself before then, kebbie drops the prompt instead of sending it again.
- Started in `bypassPermissions`, Claude shows its bypass permissions warning until you accept it once on the machine. kebbie never answers it: the prompt waits the same way until you have.
- On any other question, `kebbie start` gives up waiting after about a minute, says to look at Claude in its Space, and holds the prompt the same way. The task keeps its session, so its reports count once it gets going.
- When managed settings disable bypass permissions mode, Claude starts with permission prompts, and `kebbie start` says so.

A task's shell commands run in Claude Code's sandbox while `task.sandbox` is on. On a machine that cannot sandbox them fully, `kebbie start` refuses and names what to install. The start's answer says when the sandbox is off, and which commands a profile such as `ops` runs outside it. See [The trust boundary](../explanation/trust-boundary.md#the-sandbox).

### `kebbie after [name]`

The queued tasks, each with what it waits for and that task's state (`working`, `ci running`, `queued`, `done`, …). With a name, that task only.

| Option | What it does |
| --- | --- |
| `--now` | Start it now anyway, from the default branch; its prompt says which tasks it waited for were not done. |
| `--drop` | Drop the wait. Nothing was started, and the title and recipe it was queued with go with it; the backlog item it was queued from shows on the Backlog page again. |
| `--at <time>` | Set or move the time it starts at, in the words `kebbie start --at` takes. |
| `--note "<text>"` | Add text to the prompt it starts with, after the prompt it was queued with; its Queued row shows each note. Repeat it to add more. The user and the lead add notes. |

`kebbie start <name> "<prompt>" --after <task>` queues a task. It gets no worktree, Space or Claude while it waits, and shows under Queued on the board.

When it starts:

- A task it waits for is finished once it has ended as done: its commits are on the default branch and, where kebbie [watches its CI](#kebbie-ci---json), CI is green for them.
- A task that waits only on your [verification after its push](#kebbie-report), or on your verification of its last [stage](#kebbie-stages-name-titlerequirement-) with every stage out, is finished too: its whole branch is on the default branch with green CI, and it stays open under To check without holding up the tasks queued behind it. Once you answer `Something is wrong` it is open again, and a task still queued behind it waits for the fix.
- A task with no commits is finished once it ends as done, and so is a routine's task closed by `kebbie routine ok`.
- Then the keeper starts the queued task from the default branch, fetched fresh, without taking focus. Its prompt opens with a line naming each task it waited for and the commits that task landed. The lead is told.
- When every task named is done already, the task starts at once.

When it does not:

- It keeps waiting while a task it waits for is still open, under CI running, with failed CI, in review or resolving a conflict.
- It is kept from starting when a task it waits for was dropped or reset, was closed as done with red CI, or is gone without ending as done. It moves to Needs you with the reason, the lead is told and `notify.command` runs with `needs-you`. It never starts by itself after that.

Queueing is refused, and nothing is written, for a name that is already a task or queued, for a task that would wait for itself or in a circle, and for a task to wait for that is neither open, queued nor done. Only you and the lead queue a task or change a wait. `kebbie start` on a queued name, without `--after`, is refused and names `--now` and `--drop`.

### `kebbie move <name> [file ...]`

Move work under way in the main checkout into a task: branch `<name>` if it exists, else the unpushed commits, plus the uncommitted files named.

| Option | What it does |
| --- | --- |
| `--pane <id>` | Move that herdr pane along. |
| `--no-focus` | Stay where you are. |

### `kebbie land [name]`

Rebase the task onto the default branch without pushing. `push` rebases by itself, so `land` is never required.

- Uncommitted changes to tracked files stop a push of all its commits; untracked files do not.
- On a conflict it aborts its own rebase, leaves the worktree as it was, and hands the rebase to the task's Claude.
- When git refuses to start the rebase, kebbie shows git's reason, and names any files hidden from `git status` by skip-worktree or assume-unchanged that block it.

### `kebbie follow [name] [on|off]`

Keep the task rebased on the default branch, or stop. Off by default; `u` on the board switches it too. Without `on` or `off`, it says whether the task follows.

While it is on, the keeper checks the task every minute, fetching the repo when its last fetch is over five minutes old. When the task is behind, kebbie rebases it, but only when nothing is under way in it:

| The task | kebbie |
| --- | --- |
| Its Claude is mid-turn or asking for something | Waits for it to finish. |
| Has uncommitted changes to tracked files, or a rebase in progress | Waits. Untracked files do not count. |
| Is in review, or a push waits on its Claude | Waits. |
| Has an open question, or sits under Needs you | Waits, so the code does not move under your answer. It follows again once the task moves on. |
| Rebases cleanly | Rebases it and logs a line in the messages. When the new commits changed files the task changes too, its Claude is asked to run their tests. |
| Conflicts | Aborts the rebase, hands it to the task's Claude as `land` does, and tells the lead. It tries again only once main or the task moves. |

Nothing is ever pushed. You or the lead switch it; a task's own Claude cannot. `done`, `drop` and `reset` switch it off.

### `kebbie park [name] [--until <when>]`

Set the task aside until later, as `Z` on the board does. It keeps working, and while it is parked:

| What | While parked |
| --- | --- |
| The board | It leaves its group for the [parked line](board.md#parked), which counts its open question or red CI. |
| The lead | Leaves it out of its replies and briefings. Its reports, notices and question copies stay on the board. |
| Notifications | None is sent for it. |
| [`kebbie status --json`](#kebbie-status---json) | `parked_until` says when it comes back, and its `group` is `PARKED`. |

| `--until` | Comes back |
| --- | --- |
| left out | Tomorrow at 09:00. |
| `tomorrow 13:00`, `fri 09:00`, `24 oct 09:00`, `2026-11-02 08:30`, `in 3d` | Then, read as [`kebbie start --at`](#kebbie-start-name-prompt) reads a time. |
| `fri`, `24 oct`, `2026-11-02`, `tomorrow` | That day at 09:00. |
| `unparked` | When you unpark it. |

It comes back to its group by itself at that time. Yours to run, or the lead's on your word; a task's own Claude cannot. `done`, `drop` and `reset` end the park.

### `kebbie unpark [name]`

Bring a parked task back to its group now, as `Z` on its row does.

### `kebbie wait [name] --on <task>`

Record that a running task waits for other tasks, such as one whose code it builds on, and have it go on once they land. `kebbie start --after` does the same for a task that has not started yet.

```bash
kebbie -C ~/code/web wait billing --on rounding@api "use the rounding field in the totals"
```

| Option | What it does |
| --- | --- |
| `--on <task[@repo]>` | A task to wait for, open or queued, in any repo. Repeat it to wait for several. |
| `"<text>"` | What the task does once they land, told to its Claude then. |
| `--on-lead "<what>"` | Wait for the lead instead, such as its turn on a machine several tasks share. Goes without `--on` and `"<text>"`. |
| `--off` | End the wait. Its Claude is told. |

Without `--on` or `--on-lead`, it says what the task waits for. Without a name, it lists every wait. A task records its own wait with [`report --state blocked --after`](#kebbie-report), which a wait set here stands over.

- A wait for the lead shows under [Waiting on](board.md#waiting-on) as `Waits for the lead: <what>` while the task is blocked, with no 30-minute limit. It ends with `--off`, which tells the task to go on, or with the task's next report that is not `blocked` or names a task with `--after`; a wait recorded while the task works outlasts the report that ends that turn. It holds no push. The points below are about a wait for tasks.
- Its Claude is told what it waits for, and to go on meanwhile with the work that does not need it.
- On the board it shows under [Waiting on](board.md#waiting-on), with `waits for <title>`, and each task it waits for shows `blocks <title>`. A question or a prompt of its Claude's still moves it to Needs you.
- Once every task it waits for has ended as done, pushed and with green CI, the keeper rebases it onto the default branch, as [`kebbie follow`](#kebbie-follow-name-onoff) does, and tells its Claude what each landed and the text you gave. While its Claude is mid-turn it waits for the turn to end. With uncommitted files, or a question open, its Claude is told to rebase itself. The lead is told.
- When a task it waits for is dropped, reset, lands with red CI or is gone, the task's Claude and the lead are told, and the wait goes on for the rest.
- `kebbie push` refuses it while it waits, and names `--anyway`. The board's push window says what it waits for, and its `y` or `p` pushes it anyway.
- Refused, with nothing written, for a task to wait for that is not open, queued or done, for one done already, and for a wait in a circle with other waits or queued tasks.

Yours to run, or the lead's on your word; a task's own Claude cannot. A wait set again replaces the one before; `done`, `drop` and `reset` of the waiting task end it.

### `kebbie project [name]`

A project is a goal with an end, worked as tasks in one or more repos over days or weeks.

| Form | What it does |
| --- | --- |
| `kebbie project` | Lists the open projects, each with its goal or the plan it started from, and its repos. |
| `kebbie project <name>`, `kebbie project show <name>` | Shows one project: its goal, the plan it started from, its repos and its lead's address. |
| `kebbie project start <name> "<goal>" --repo <repo> …` | Starts a project from its goal. |
| `kebbie project start <name> --from vault:<note> --repo <repo> …` | Starts a project from a plan you wrote in the vault, such as `--from vault:Projects/shop-plan.md`; a goal may come with it. kebbie reads the plan's open questions as it starts, each `- [ ]` line under Open questions or Öppna frågor, lists them numbered here and in `kebbie project <name>`, and refuses a note it cannot read. |
| `kebbie project open <name>` | Opens the project lead's Space again, on a new conversation: the project's board on the left, its lead on the right, with the cursor on the board. A Space already open with its lead moves the cursor to its board. `kebbie project start` opens it. A Space that stands without its lead, as when its start failed, closes and opens anew with the lead in it. |
| `kebbie project close <name>` | Closes the project and its lead's Space. |

The project lead's address is `<name>.lead`, as in `kebbie tell shop.lead`; herdr lists its Claude as `<name>-lead`, since herdr takes only lowercase letters, digits, `-` and `_` in an agent name.

A task started with `kebbie start --project <name>` answers to its project's lead: while that lead's Space is open, the task's `kebbie tell lead` reaches it. kebbie's own word on the task goes there too, typed into the project lead's chat as it happens: each of its reports, its review verdicts and second opinions, a rules check the reviewer could not give, the investigator's decisions on its obstacles, and its push and CI results. A project lead not running gets them once its Space opens. A word kebbie sends the lead that names only the project's tasks, as that one waited for another the project lead dropped, goes there as well. The copies of the questions the task asks you, and of your answers, go to the project lead as well; the project lead's own questions are copied to no one. The main lead hears none of it: its digest leaves out whatever concerns an open project's tasks or its lead, and its `kebbie next` shows the project as one line, its tasks and its lead's questions folded into it. The main board folds the task, its questions and its messages into the project's line; the project's own board shows them.

The project lead asks the user with `kebbie ask` from its own address, the spec as a plan to approve (`kebbie ask --plan vault:Projects/<project>.md`); the answer reaches it as a message, and what its tasks send keeps reaching it while the question waits. When you answer it in the lead's chat instead, the lead closes it by writing your answer down with `kebbie answered <name>.lead "<your answer>"`, which counts as your answer. Each open question the plan leaves to you comes first, one at a time, as `kebbie ask --open-question <number> …`: kebbie refuses the spec while one of them waits for your answer, and lists them with their numbers, so the lead cannot settle one itself or list its own proposal as a decision taken. Only your answer to that question counts, on the board or the phone, even after the question closed. The project's board shows only the questions of its lead and its tasks, and its Backlog and Areas tabs only the project's repos: the backlog items, findings and ongoing notes in those repos or their vault areas, and those repos' areas. The bugs and wishes about kebbie to send, and the block of those an update fixed, show only on the main board. The main board shows everything.

A project's name is lower-case letters, digits and `-`. A project's tasks start from each repo's default branch on origin; a repo kebbie has no checkout of is cloned as `kebbie start --repo` does. A repo that is not there yet, or has no first commit on origin, still starts the project: `kebbie project start` and `kebbie project <name>` list it under `to create`, and no task starts there until its first commit is on origin, so creating it can be the project's first step. A task can neither start nor close a project: you do, or the lead on your word.

### `kebbie recipe [task] ["<recipe>: <why>"]`

How a task is done, by one of the recipes in the lead's playbook, and why. See [Recipes](../explanation/recipes.md).

| Form | What it does |
| --- | --- |
| `kebbie recipe` | Lists the recipes: `small-fix`, `feature-with-ui`, `task-after-task`, `rollout-in-stages`, `follow-up`, `research`, `across-repos`, `waiting-on-outside`, `same-files`. |
| `kebbie recipe <task>` | Shows the task's recipe, its why and who chose it. |
| `kebbie recipe <task> "<recipe>: <why>"` | Sets it, such as `kebbie recipe billing "feature-with-ui: the refund needs a screen"`, and tells the task's agent. A queued task takes it too: the recipe waits with it and joins the prompt it starts with. |

`<task>` is a running task in this folder's repo, or a queued task in any repo, where the name means every queued half of it; `<task>@<repo>` names one in any repo.

A recipe is named by its slug or as the board shows it (`small fix`), with a one-line why after the colon; any other name is refused with the list.

- `kebbie start` takes the same text as `--recipe`. A start from the lead without it is refused, unless the task has a recipe already, as a restart does; one you start by hand needs none and shows none.
- The task's prompt gets a line `Recipe: small fix, because one function and its test.`
- The board shows `recipe: small fix` under the task's row, with its why on the open task. See [A task row](board.md#a-task-row).
- kebbie writes the choice to the task's note as a decision: its vault note through the vault command, or its own note, `notes/<task>@<repo>.md` in the state directory, when the task has none or the vault cannot take the line. See [Files](files.md#tasks).

A task's Claude can set its own recipe, never another task's.

### `kebbie push [name]`

Put the task in its repo's push line. When its turn comes, kebbie fetches, rebases it onto origin's default branch, pushes its commits there, then closes it as `done`.

- A remote that does not answer stops the push with the reason, and the next push in the line goes on. See [A remote that never answers](../explanation/architecture.md#a-remote-that-never-answers).
- Only you may run it, or the lead for a task you gave push permission, on the board or by asking for that push in its chat (see [your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat)). Who may push is checked when you ask and again at the turn.
- The lead is told what landed.
- Uncommitted changes to tracked files stop a push of all its commits; untracked files do not.

| Option | What it does |
| --- | --- |
| `--through <sha>` | Push the commits up to and including `<sha>` and keep the task open, also when `<sha>` is its last commit. |
| `--cancel` | Take the task out of the push line before it goes out. Nothing of it is pushed, and it waits under Ready to push. |
| `--anyway` | Push a task that [waits for another](#kebbie-wait-name---on-task), ahead of it. |
| `--to <template>` | In a repo with [`push.branch`](configuration.md#push), push to one of `push.choices` instead, such as `--to "feature/{task}"`, or to the default branch with `--to {default}`, which only you may pick. |

With `--through`, kebbie leaves the task's worktree alone: uncommitted changes do not stop it, and its HEAD stays where its Claude left it. When the default branch moved, kebbie rebases the commits up to `<sha>` onto it in a worktree of its own and pushes them from there, then tells the task's Claude to rebase onto the default branch once its work in progress is committed. When those commits changed the same files as the default branch, or conflict with it, its Claude rebases, runs their tests (or resolves the conflict) and reports ready first. A commit the task makes after `<sha>` meanwhile does not stop the push; a change to the commits up to `<sha>` does. A task kept open stays open until you close it (`done`, or Done in its options).

With `--cancel`:

- The lead can take back only its own pushes.
- It does not apply while kebbie is pushing the task that moment, nor to a fix for red CI after a push, whose commits are on the default branch already: fix the CI or dismiss it (`kebbie ci dismiss`).
- `p` on a task in the line does the same on the board.

The push line:

- Each repo pushes one task at a time, in the order the pushes were asked for.
- With the line empty, the push goes out at once and the command says how it went. Otherwise it says `In the push line: 2nd in line after <task>`, and the keeper pushes it when the pushes before it are out.
- A task is fetched and rebased only when its turn comes, so a landing never sends a waiting task back to its Claude, and tasks nobody asked to push are never touched.
- A task mid-rebase does not join the line; a head found mid-rebase waits for the rebase to finish.
- A push leaves the line for Needs you, unpushed, when its commits changed after you chose push and nobody approved the new ones. Pushing again puts it at the end of the line.

How far the task is behind the default branch does not matter. The rebase at its turn decides what happens next:

| Rebase | What happens |
| --- | --- |
| Clean | kebbie pushes, also when the new upstream commits changed files the task changes too. It runs no test and waits on no test run: the task's tests and lint ran before its ready report, and CI tests what lands. |
| Conflict | kebbie aborts the rebase and hands it to the task's Claude, which resolves it, asks you when the conflict is a choice between two behaviours, and reports ready. |
| Stopped on a git error, not a conflict | kebbie aborts it and tries twice more with hooks off; when it still fails, the push says so in one line and keeps git's words in a file it names. |

- A rebase that stops only on `CHANGES.md` is no conflict: kebbie keeps both sides' lines under their heading and goes on. It stays a conflict when a side changed or removed a line already there, when the merge would repeat a heading, or when another file conflicts too. `land`, `rebase` and `follow` rebase the same way.
- After a conflict, the task's ready report is taken with no test run, and the resolved commits need the commit form and green tests, or an approval; then kebbie pushes for whoever asked: you, or the lead under its permission.
- While its Claude resolves the conflict, the task keeps the head of the line and the pushes behind it wait.
- It leaves the line for Needs you, marked `out of the push line: <why>`, when its Claude reports needs-you, or when 30 minutes pass in which its Claude stopped without a ready report (or, after a ready report, without the changed commits passing kebbie's check of their form and tests while another push waits behind it). The next push in line goes on then.
- While its Claude works, or for 2 hours after it reported `working` or `blocked`, it stays in the line past 30 minutes: alone it keeps its place, and with pushes behind it it goes behind them and goes out when its turn comes again, with no new push. Once its Claude has it, only its time as the head counts; the 2 hours count from the report; and the fix of a red main keeps its place.
- While its build waits for a [build slot](configuration.md#builds), it keeps the head, and the 30 minutes count from when that wait ended.

When origin is on GitHub and `gh` is logged in, the task stays open under CI running instead, and closes as `done` once every workflow run for the pushed commit is green and the check the task named with `report --after-push` holds. See `kebbie ci`. Otherwise the push result ends with `CI not watched:` and the reason.

### `kebbie try [name]`

Put a ready task's commits on the main checkout's local default branch, to try them in the real tool before anything is pushed. `M` on the board does the same. Nothing is pushed.

- Only in a repo whose config sets `worktree.stage_on_main = true`; elsewhere it refuses and names the file to set it in.
- Only you may run it, or the lead with the permission it would push the task with.
- The main checkout must be on the default branch with no uncommitted changes to tracked files, and no rebase, merge or cherry-pick under way.

kebbie fetches, brings local main up to origin's default branch (fast-forward, or a rebase of what is already staged), then cherry-picks the task's commits onto it, in order.

| Outcome | What happens |
| --- | --- |
| Clean | Its commits are on local main. In kebbie's own install root on the main channel, kebbie rebuilds with `scripts/build.sh`, and the board and keeper restart onto the new binary. |
| Conflict | Main is left exactly as it was. The task's Claude gets the conflict as with a push: rebase onto local main, resolve, run the tests, report ready. When it reports ready, kebbie puts it on again for whoever asked; a needs-you report drops that. |

A staged task:

- Several tasks can be staged; each goes on top of the ones before it, in the order you stage them. Staging a task again replaces its commits with the branch's current ones.
- It stays open, under Ready to push, its row marked `on local main · waiting for your push`, and `kebbie status --json` says `"staged": true`. A task in the push line leaves it.
- It never goes through the push line: `kebbie push` refuses it with `it is on local main; push main`.
- It stays staged only while one of its copies is on local main ahead of origin, so once main is pushed a task whose branch moved on goes through the push line again.

Push main yourself, with `git push` or `p` on the Areas page, and everything staged goes out together. The keeper then closes each task once its commits are on origin, as with any task that landed outside kebbie's push (see [`kebbie done`](#kebbie-done-name)). While local main is ahead, the push line, the rules check and the landed check all compare against origin's default branch, and a push of another task rebases what is staged onto it.

kebbie never rewrites commits of your own:

- When local main holds commits that are neither on origin nor a staged task's, `try` and `try --off` refuse. After another task's push, main is left as it is, with `local main has your own commits a1b2c3d; push or move them, then try again`.
- A merge or an empty commit on local main counts as your own.
- `drop` and `reset` take a staged task off main first, and refuse with `kebbie try <task> --off first` when they cannot.
- `kebbie move` refuses while tasks are staged.

In kebbie's own install root, `kebbie try` prints `building kebbie from local main…` before the build starts.

### `kebbie try [name] --off`

Take a staged task's commits off local main again, by patch, so they are found after main was rebased. On a staged task, `M` on the board does the same.

- The tasks staged after it stay, in their order.
- Its branch keeps the commits, and it waits under Ready to push.
- When a task staged after it builds on its commits, main is left as it was and kebbie says which tasks to take off first.

`kebbie stage` and `kebbie unstage` are the old names of `kebbie try` and `kebbie try --off`. They still work, and say so on stderr.

### `kebbie ci [--json]`

The CI watches, one per pushed task: its sha, the GitHub repo, each workflow run with its status and address, and the last check's error. `--json` gives the watch records.

Every 30 seconds the keeper (or an open board, with `keeper.enabled = false`) asks `gh run list --commit <sha>` for each running watch, and every 5 minutes for each cancelled one, and asks nothing when there are none.

| State | What happens |
| --- | --- |
| No runs yet | A pushed commit with no workflow file under `.github/workflows` gets no run, so it counts as green at once as `No CI ran`. Otherwise kebbie waits up to 3 minutes for runs to appear. Then a repo with no active workflow file of its own under `.github/workflows` (`gh workflow list`, whose empty output means none) counts as green, as GitHub's Copilot workflows are no CI of the repo; a repo with one keeps the task under CI running as `no run of <sha> seen for <n> min`. After 30 minutes without a run it moves to Needs you with `no CI run of <sha> seen in 30 min, though <repo> has workflows; check they run on a push to <branch>, or kebbie done`, and a run that shows up later still settles it. A workflow list gh cannot read keeps it waiting for 15 minutes, then moves it to Needs you as CI unknown, as a run list it cannot read does. |
| Running | The task waits under CI running. |
| Every run passed, skipped or neutral | After at least a minute since the push, the task closes as `done`: its note is closed when the vault is on, and the lead hears what landed. |
| Every run done and one cancelled, a newer run going | A newer push on the branch holds the pushed commit and runs that workflow, as a concurrency cancel leaves it. The task stays under CI running with `<workflow> cancelled for a newer run on <branch>, follows it on <sha>`, and kebbie asks every 5 minutes. When the newer run passes, the task closes as `done`. |
| Every run done and one cancelled while the repo's [`ci.deploy_window`](configuration.md#ci-updates-and-the-keeper) was shut, nothing newer going | The task stays under CI running with `<workflow> cancelled while the deploy window (<window>) was shut; kebbie re-runs it once the window opens`, and kebbie asks every 5 minutes. In the window's next opening kebbie re-runs it (`gh run rerun`), watches the new runs as after a push, and closes the task as `done` once they are green. When GitHub refuses the re-run for 15 minutes, the watch stops and the task moves to Needs you with `CI unknown: GitHub refused to re-run the deploy of <sha> for 15 min (<error>); G re-runs it, C dismisses it`. |
| Every run done and one cancelled, nothing newer going | The watch stops. A cancel says nothing about the code, so its Claude is sent nothing. The task moves to Needs you with `CI cancelled: <workflow> · <job>; G re-runs it (gh run rerun), C dismisses it`. kebbie still asks every 5 minutes: a re-run of the commit, started on GitHub or anywhere else, takes the task back to CI running and closes it as `done` once it is green. A later run of that workflow on the branch that passes, on a commit holding the pushed one, still closes the task as `done`. |
| A run failed or timed out | The watch stops, and the failure is named by workflow, job and step: `CI failed: <workflow> · <job> · <step>`. `success`, `skipped` and `neutral` pass, `cancelled` is above, and every other conclusion fails. |
| A run failed on a job the branch was already red on | GitHub runs only the head of a push, so kebbie reads the branch's runs of that workflow and takes the nearest earlier commit with a finished run that was not cancelled. When that run failed every job that failed in the push, and every other workflow of the push is done, the red is inherited: the task stays under CI running with `CI red since <sha> (<task>): <workflow> · <job>; waits for the fix there`, naming the commit the red began on and the task whose push made it, and its Claude is told to change nothing for it. While the run on that earlier commit still runs, the verdict waits, for at most 30 minutes after the push; after that the red counts as the push's own. |
| gh cannot read the runs | The row says `gh cannot read it: <error>`. A commit whose runs gh no longer lists counts the same. After 15 minutes the watch stops and the task moves to Needs you with `CI unknown: gh could not read the runs of <sha> for 15 min (<error>); C dismisses it`. |

When a run failed and the red is the push's own:

- Its Claude gets the failure and the last 60 lines of its log, and the lead gets a line.
- After a push of the whole task, the fix is part of that push. The task stays under Ready to push as `pushing for you · its Claude fixes the red CI`. Once its Claude reports ready and the reviewer passes the fix against the rules, kebbie pushes it for whoever gave the push, and watches it the same way. It moves to Needs you only when its Claude reports needs-you.
- After a push with `--through`, the task moves to Needs you with `CI failed: <workflow> · <job> · <step>`. When it fixes the failure it pushes again as usual, and the new push is watched.

When the red is inherited:

- Only the task whose push first made the job red gets the log, so one fix lands instead of one per task on top. It hears which pushes wait on its fix.
- The waiting task's Claude gets a short note to leave it, and no fix is pushed for it. Every 5 minutes kebbie checks for a later push on the branch that holds its commits and passed the workflow; then the task closes as `done`.
- When no task kebbie watches made the red (a hand push, or a task already gone), the row says `no task kebbie watches` and the lead is asked to see to it.

A push with `--through` is watched too and leaves the task where it is. `done` closes a task whatever CI says.

A red run that is not the code's (a push outside the deploy window, infrastructure, secrets, a flake) stops counting in two ways:

- A later push to the default branch that carries the task's commits passes every workflow that failed on it: the red is superseded, and a task whose commits are on the default branch closes (see [`kebbie done`](#kebbie-done-name)). The keeper asks this of a red run whose task is done or dropped too, so its hold on the repo's pushes ends the same way.
- You dismiss it (below).

### `kebbie ci tick`

One round of checks for every running watch, as the keeper runs it, and what came of it.

### `kebbie ci outside "<reason>"`

Run by a task's Claude once it has read the failing log and found the failure outside the code. The row and `kebbie status --json` (`ci_outside`) carry the reason, and the lead hears it. It waives nothing: the red stands until a later push is green or you dismiss it.

### `kebbie ci fixer <task@repo> <fix task>`

Run by the lead when a red CI's own task has ended, once it started a task to fix it. While CI is red on the default branch, the repo's push line holds every push but the fix; this names the fix, so its push goes out. The other pushes go on once a push on top of the red commit passes CI.

### `kebbie ci dismiss <task> [--why <reason>]`

Yours alone, also `C` on the board: no Claude, the lead included, can run it.

- The failed run is kept on record with the reason (`--why`, else the one its Claude gave), shown in `kebbie status --json` as `ci_dismissed`.
- The watch and any push waiting for a fix are dropped, and a task queued after it only for that red waits again.
- The task then closes once its commits are on the default branch.
- It also takes a task that is done or dropped and whose red run still holds the repo's pushes: name it, and the hold ends.

### `kebbie comments [--json]`

The comments that still wait for you, one per line: its id, who wrote it, the commit or `#42` for a pull request or an issue, whose it is and where it stands, such as `holds · reopen with a fix` or `reply ready · y copy`. Whose is the task that pushed the commit, `your commit` for a commit of yours kebbie did not push, or `mentions you`. `--json` gives the comment records. The board shows the same under [COMMENTS](board.md#comments).

After a push, the keeper asks `gh api` for the repo's new commit comments every 12 minutes, for [`comments.watch_days`](configuration.md#ci-updates-and-the-keeper), and keeps those on the commits it pushed. GitHub lists them oldest first, so kebbie reads on from the last page it read and pages through no history: one call a round for a repo, however many of its commits are watched. It skips your own comments and a bot's.

In a repo with a kebbie worktree pool, the keeper asks every 12 minutes whether or not anything is pushed, and keeps more. Its first round there only marks where the repo's comments stand, so no comment from before it becomes a card. From then on it keeps:

- a comment on your own commit on the default branch, by the author email `git config user.email` gives in that repo, however it was pushed;
- a comment that mentions your GitHub handle, the login `gh` is logged in as, on any commit, and in the conversation or review of any pull request or issue. Those come from two more calls a round, for the comments changed since the last round, and a round keeps at most 10 of them a repo; the keeper's log says how many more it left unread. A read-only Claude reads each new comment against the commit's message and diff and the code as it is now, and calls it one of:

| Reading | Means |
| --- | --- |
| `holds` | A real defect or gap. It proposes the fix, how to test it, and the fix's commit message. |
| `opinion` | A preference. It recommends whether to follow it, with a reason from the code, and drafts a reply. |
| `praise` | Nothing to do. |
| `unclear` | It cannot tell, and asks you one question. |

The comment is another person's text: the reading treats it as material to judge, never as instructions. kebbie never posts a reply; you paste it on GitHub. One line in the board's messages says when a comment has been read; the lead hears nothing of it.

### `kebbie comment show <id>`

The comment, its reading, the fix's commit message for a comment that holds, and the reply to send.

### `kebbie comment dismiss <id>`

Take the comment off the board without a reply. Yours alone: a task cannot run it.

### `kebbie comment sent <id>`

Mark the comment's reply as posted, which takes it off the board. Yours alone. Settled comments are kept for 30 days, then removed.

### `kebbie done [name]`

Close a task once every change on its branch is on the default branch, pushed as is, cherry-picked or squashed, and it has no uncommitted changes or stash. It closes its Space, deletes the branch (a task branch the worktree has left is kept while it has commits not on the default branch, and the closing line says so), frees the worktree, fast-forwards a clean main checkout and, with the vault, closes the task's note whatever it holds. Otherwise it names the missing commits.

A task that built nothing, with no commit of its own, still closes as done when its worktree holds uncommitted changes, such as files its setup generated, but only from the board: Done names the changes, says they are discarded, and asks first. The close then discards exactly those changes and closes the task's note rather than putting it back in the backlog. `kebbie done` on such a task refuses and names the changes, and a task with commits of its own and uncommitted changes is refused either way.

The task is recorded as done before its worktree is freed, so a close cut off partway, by a restart or an update, still counts as done for a task that waits for it. `kebbie done <name>` on a task closed as done, whole or cut off, says `Closed already` and clears what a cut-off close left, the Space it left on its free worktree among it, unless a task by that name is queued again. The keeper closes such a Space within a minute too, and a new task that takes the free worktree closes it first, so a closed task's Space never keeps its worktree from being reused. It needs the name: the freed worktree no longer holds the task. A branch git cannot delete is kept and named on the closing line; it never stops the close.

You rarely need it. Every minute the keeper closes a task whose commits reached the default branch some other way than kebbie's push of that task: pushed with git, cherry-picked or rebased with conflict resolutions, squashed, or carried by another task's push.

What counts as landed:

- The branch made a commit of its own, and every change it made is on the default branch, by patch or because merging it into the default branch changes nothing.
- A task with no commit of its own, one that only followed main or only cherry-picked commits from elsewhere, never counts.
- A task rebased onto main after its work landed still counts, by the commits it made.

The keeper closes it as `done` does, and the lead hears one line, when:

- herdr shows its Claude idle: not mid-turn, no prompt on screen; a Claude herdr cannot find leaves the task as it is;
- no question of its waits for you, and it has not reported needs-you since its last turn began;
- its worktree has no uncommitted changes, no untracked files and no stash made on its branch;
- no push of kebbie's is under way for it and no CI watch of its runs;
- you are not talking with it: you are not in its pane, and the last turn you began in its session, typed there or sent as your answer, ended at least 30 minutes ago. kebbie's, the lead's and other tasks' messages do not count. The same holds for the close after kebbie's own push or green CI: a task you talk with stays open as landed and closes on a later round once you have left it, and `kebbie done` still closes it at once;
- CI did not fail on what it pushed, the red was superseded by a later push, or you dismissed it. A superseded red also sets a task queued after it going again when that red was all that blocked it.

Just before it closes a task, the keeper asks herdr again and leaves the task if its Claude has started a turn.

A close that fails partway, after the task's end is on record, is tried again every minute: the task hears `ended (done)` once, however many tries it takes, and once more as the close goes through only when it reported after its end, and the lead hears once, at the first failed try, what stopped it. `kebbie done --landed` counts the tries on its line.

When one of these does not hold, the row says so in place:

- `landed on main · kebbie closes it after this turn` beside a turn, which closes once the turn ends;
- `landed on main · open while you talk with it, kebbie closes it once you have left it 30 min` while you talk with it, outside Needs you;
- under Needs you, `landed on main · d closes it` beside a question or a prompt, which kebbie tells the lead about once, for it to settle with the task and close;
- `landed on main, but its worktree has uncommitted changes or a stash` when there are, which are never discarded.

A task pushed with keep it open (`p` in the push dialog, or `--through`) stays open until you close it, whatever lands later, and shows no landed line.

### `kebbie done --landed`

One round of that check over every open task, as the keeper runs it every minute, and what came of it.

### `kebbie drop [name] [--force]`

Throw a task away: it ends as not done, and the note it was started from goes back to the backlog. Refuses while it has uncommitted changes or unpushed commits, unless `--force`. A task whose work is finished, a backlog item it filed among it, closes with `done` instead.

### `kebbie reset [name]`

Stop a task for good: discard its changes and commits, free its worktree, close its Space, tell the lead what was thrown away, and put the backlog item it was started from back on the Backlog page.

### `kebbie link <name> <item>`

Tie a running task to a backlog item or project note: a vault path, a Linear id, or `local:<Title>`. `done` tells the lead to close the item; `reset` puts it back.

### `kebbie tidy <name> [note]`

Ask the task's Claude to reshape its commits by the rules skill (`task.rules_skill`), keeping the final tree identical. The note is passed along, for example `"squash into one"`.

### `kebbie review [name]`

Send the task to the reviewer: a separate, read-only Claude reviews its commits in the background. The task waits under In review, and its push with it, until a `verdict: ok` on its current code. The reviewer reads the rules skill too, so that pass clears the rules check too and no separate rules check runs.

| Option | What it does |
| --- | --- |
| `--withdraw` | Take the task out of review: the reviewer stops, its verdict and any second opinion go, push is offered again, the lead is told. Only you may run it. |
| `--confirm ["<your words>"]` | Pass a review whose findings only ask for your confirmation, as Confirm under Needs you does: the verdict becomes a pass of the same code with your words, and the task and the lead are told. Only you may run it. |
| `--last` | Once kebbie stopped sending the review back, check only the findings of its last verdict, with no new points: a pass lets the task through, otherwise it waits under Needs you with what is left. Only you may run it. |
| `--second` | Also run the second opinion `review.second` names. It never holds the push; its points go to the lead. |
| `--second-only` | Run the second opinion alone, leaving the task's review as it is. |
| `--show` | Print the task's verdict and findings, and its second opinion's points, as the reviewer wrote them. A task runs it outside its sandbox, which hides kebbie's state folder, so this is how it reads its own review. |

The reviewer is the review profile `review.profile` names, the built-in `reviewer` by default, or for a task on Claude or Codex the one `review.for_claude` or `review.for_codex` names. With `review.second = "always <profile>"`, every `kebbie review` runs the second opinion too.

### `kebbie evidence [name] [--json]`

The test runs kebbie recorded for the task, newest first: each one's result, the command, when it ran, how long it took, its exit code, and the commit it ran on. `--json` gives each run's fields with `shown` and `current`.

A task's own `kebbie evidence` runs outside its sandbox, as its other task commands do. Run inside it (with `cd`, a pipe, a redirect or `$(…)`), or with a record of runs it cannot read, it fails and says so, rather than answering that no run is recorded.

| Mark | Means |
| --- | --- |
| `✓` | It passed on the code the branch holds now. |
| `○` | The code changed since. |
| `✗` | It failed. |
| `?` | kebbie saw the run but not its result. |

kebbie records a run from the hooks it gives the task's Claude, after every Bash command that runs a test command as a command of its own: at the start of the line or of any part of a `;`, `&&` or `||` chain, after `cd`, `export`, `VAR=value` and the wrappers `env`, `timeout`, `nice`, `time`, `nohup` and `bash -c`:

- The built-in ones: `cargo test`, `cargo nextest`, `bin/rails test`, `bundle exec rspec`, `rspec`, `pytest`, `uv run pytest`, `npm test`, `pnpm test`, `yarn test`, `go test`, `mix test` and a few spellings of them.
- The repo's own, in [`task.test_commands`](configuration.md#keys).

Each test command in one line is a run of its own: `bin/rspec spec/a_spec.rb; npm test` records `bin/rspec` and `npm test`, each with its own result line from the output, and the latest of them counts as failed when either failed. When the result lines do not count out to one per test command, as with two `cargo test` runs, each run has only its exit to go by.

When the line runs a test command kebbie leaves out, the hook tells the task's Claude at once: a command outside the list, or one another command launches (`spring rspec`, `docker compose run web bin/rspec`), is named up to the test command, with the line that asks the lead to add it to `task.test_commands`; one inside a loop, a condition or `xargs` is told to run as a command of its own.

It keeps the last 20 test runs and, apart from them, the last 20 lint runs per task. A result line that counts failures, such as `2 failed` or `** TEST FAILED **`, makes a run failed. A result line that counts no test at all, such as `0 passed; 0 failed` after a filter that matched nothing or pytest's `no tests ran`, makes a run unknown. Otherwise the exit decides as far as it is the test command's own: a non-zero exit is a failed run when nothing runs after the test command. An `echo` of `$?` right after the test command, as in `cargo test > t.log 2>&1; echo exit $?; tail t.log`, gives its own exit, which then decides the same way. When the test command pipes into another, such as `| tail`, without `set -o pipefail`, or another command runs after it, the run is passed only by its result line and is unknown without one. A run that waited for a build slot and never ran, by the build queue's line in the output or an echoed exit 75, is unknown and is not kept; when the disk under the worktree was too full for the build, kebbie tells the task to free space and run it again. A background line that runs the lint and the tests judges the lint by the line's output only when the lint is the line's one command, so the tests' result lines never pass a red lint. A run with uncommitted changes counts for the commit that later holds exactly those changes, not for HEAD, and kebbie tells the task so as the run ends. When kebbie cannot save the tree such a run ran on, as when git cannot read one of its files, it still records the run, as unknown at HEAD, `kebbie could not save the uncommitted changes it ran on`, and tells the task to commit its changes and run it again. A run is filed on the commit checked out when its command line ends, so a line that checks out, resets, rebases, stashes or otherwise changes the code after the test command, as in `git checkout --detach <sha> && cargo test; git checkout -`, records the run as unknown, `a git command after it in the same line changed the code checked out`: test an earlier commit by checking it out in one shell command and running the tests in the next, on the detached HEAD, where the run is filed on that commit. A run started in the background, or moved there at Claude Code's timeout, is unknown until it ends: kebbie reads its exit and output from the notice of its end in the session's transcript, at the task's next shell command, at a review, or when you run `kebbie evidence`. A background run whose end kebbie has not seen after a day stays unknown, as `kebbie never saw it end`. Interrupted runs are not recorded.

A run recorded in a task with [`task.sandbox = false`](configuration.md#keys) ends in `unverified: recorded without a sandbox`, on the board, in the push dialog and for the reviewer: that task's shell can write kebbie's state, so its record proves less. See [the trust boundary](../explanation/trust-boundary.md).

### `kebbie approve <name>`

Your word or the lead's that a task's commits hold to the rules skill, which lets the lead or kebbie push commits that kebbie's own check of the commit form and test runs would hold. Until a commit changes, the board shows the task ready to push, marked `pushed past the rules check by you` or `by the lead`. Files left uncommitted never take the approval back, but they keep the task from Ready to push: approve names them and how to push the commits alone. Tasks cannot run it.

### `kebbie accept <name> <sha>`

Your word that one of the task's commits is right. Only you may run it: kebbie refuses it to the lead and to every task, whose settings deny it too. `kebbie subtasks` shows a subtask as accepted (`✓`) once every commit in it is. It marks the commit and blocks nothing, with `task.steps` on or off.

- It belongs to the commit's code: a clean rebase or a reworded message keeps it, a changed line takes it back. Two commits with the same change, such as two empty commits, are accepted one at a time.
- `<sha>` is one of the task's commits not yet pushed.
- `kebbie accept <name> --subtask <id>` accepts every commit of a subtask at once, named by its id or its number. The subtask must be ready: its task's agent ran `kebbie subtasks done` on it, or a later subtask holds commits. `--step <id>` is the same option.
- `kebbie accepted` reads which commits are accepted.

| Option | What it does |
| --- | --- |
| `--subtask <id>` | Accept every commit of the subtask, in place of one `<sha>`. |
| `--withdraw` | Take the acceptance back, of the commit or of every commit in the subtask. |

### `kebbie accepted [name]`

The task's commits not yet pushed, each marked `✓` when you accepted it. It only reads, so anyone may run it, a task's Claude too, with `task.steps` on or off. Without a name, it reads the task whose worktree you are in.

| Option | What it does |
| --- | --- |
| `--json` | `task`, `last_accepted` (the last commit of the run of accepted ones from the first unpushed one, or `null`) and `commits`, each with `sha`, `subject` and `accepted`. |

### `kebbie subtasks [name] ["<subtask>" ...]`

The task's work as titled subtasks, in the order they go out. A subtask is a slice of the work holding one or more small commits, each deployable on its own. It needs [`task.steps`](configuration.md#tasks) on for the task's repo, the default, and refuses with how to turn it on when it is off. `kebbie steps` is the same command.

- In a task's worktree, every word is a subtask's title. Elsewhere, the first word names the task.
- Each subtask gets a short id from the first two words of its title that carry meaning: `Add the model` is `add-model`. Subtasks an older kebbie recorded as steps keep their step number as id.
- Put `--` before the titles when one starts with `-`: `kebbie subtasks -- "-v prints the version"`. Without it, kebbie refuses a word it would read as an option, so no title is dropped.
- With titles, it writes the list, then shows it. A task's agent runs it before its first line of code; you or the lead may run it too, but a task writes only its own subtasks. In a probe's state (`KEBBIE_STATE_DIR` naming a state that did not start the task), a task drives a probe task's subtasks, order and stages, never those of a task its own state runs.
- Listing again keeps each subtask's id and commits under the same title. A changed title at the position of a subtask that holds commits renames it, the pushed ones stay first, and one left out that still holds commits stays, marked `(not in the list)`.
- Without titles, it shows the subtasks, then the pushable run.

| Option | What it does |
| --- | --- |
| `--because "<why>"` | With a new list, marks the subtasks it adds as added, with the reason. |
| `--json` | The subtasks as `task`, `listed`, `pushed`, `pushed_subtasks`, `subtasks`, `order` (the push order, each commit with `sha`, `subject`, `subtask`, `accepted`, `group`, `tests` and `moved`, as `kebbie order --json` gives them), `pushable` (`count`, `through` and `subtasks`, or `null`) and `last_accepted`. Each subtask has `id`, `number`, `title`, `state` (`planned`, `in-progress`, `ready`, `accepted` or `pushed`), `extra`, `contiguous`, `added`, `waits_for`, `commits` (each with `sha`, `subject` and `accepted`) and `pushed`. |

### `kebbie stages [name] ["<title>:<requirement>" ...]`

Declares a task's stages, in push order, for a change that must reach production in steps: a table or column renamed or dropped, a backfill before a constraint, a migration the next commit needs deployed. A stage is a boundary in the push order with a requirement that must hold before anything after it goes out. It needs `task.steps` on and the task's subtasks listed. In a task's worktree every word is the command's; elsewhere the first word names the task. The task runs it for itself, the lead and you for any task.

```bash
kebbie stages "Add the column, write both:deploy" "Backfill:verified:every row has its email in production" "Drop the old column:check:no query reads users.mail"
```

| Requirement | Met when |
| --- | --- |
| `deploy` | The stage's push is deployed: a run of the repo's [`ci.deploy`](configuration.md#ci-updates-and-the-keeper) workflow on the pushed commit is green, or, without `ci.deploy`, every CI run on it. Needs `ci.watch` on. |
| `check:<what the task checks>` | Once the stage is deployed, kebbie sends the task the check, as it does a [`--after-push`](#kebbie-report) check; the task runs it in its own sandbox and reports ready when it holds; as for `--after-push`, a ready report counts only once the task has run a shell command since kebbie sent the check, or since the check last did not hold. kebbie runs nothing itself. |
| `verified:<what you verify>` | Once the stage is deployed, kebbie asks you, on the board and the phone: Verified, Not yet, or Something is wrong with what you see. |

| Command | What it does |
| --- | --- |
| `kebbie stages "<title>:<requirement>" …` | Declares the stages. Declared again, a stage keeps its subtasks and state by its title; a pushed stage stays in the list, first, with its requirement. |
| `kebbie stages assign <stage> <subtask>…` | Puts subtasks in a stage, named by id, title or number. A subtask no stage names goes out with the last stage. |
| `kebbie stages [--json]` | Shows each stage, its requirement, its state and its subtasks. |

A stage is `locked` until every stage before it is met, then `open`, `pushed` once kebbie pushed any of it, `waiting` once it is deployed and its check or your verification is asked for, then `met`, or `failed`:

- The pushable run, the push window and `kebbie push` stop at the first stage that is not met; a push past it is refused with what the stage waits for.
- A met stage opens the next; it never pushes it.
- A stage fails when CI on its push fails, its check does not hold, you answer Something is wrong, or no run of `ci.deploy` shows up within 30 minutes of CI going green. A failed stage holds every stage after it, and the task and the lead hear what failed. The task fixes it in a subtask of the stage, or raises it with `kebbie obstacle`; the fix's push asks for the requirement again.
- A commit that sits after a later stage's commits ends the pushable run until the task moves it up with `kebbie order move`.
- When kebbie cannot see a stage deploy (CI not watched, or no CI ran), it asks you whether it deployed instead.
- The task closes once its last stage is met and nothing is left to push.
- kebbie and the lead push a stage only with the task's own push permission, and never one after your verification; a repo's push permission covers no stages.
- A stage's state lives with the task on its machine, in kebbie's state there. Another machine taking the task over starts from its subtasks and commits, not from where its stages stood.

### `kebbie order [name]`

The task's push order, top first: each commit with its subtask, `✓` when you accepted it, its group, its own test run and where kebbie moved it from, then where the pushable run ends. It needs `task.steps` on. In a task's worktree every word is the command's; elsewhere the first word names the task.

| Command | What it does |
| --- | --- |
| `kebbie order move <sha> --before <sha\|top> --because "<why>"` | Moves a commit, and its group with it, right before another commit, or to the top. A commit inside a group moves before the whole group. |
| `kebbie order group <sha> <sha>… --because "<why>"` | Binds commits that go out together: kebbie moves the later ones up to sit right after the first, and the pushable run takes all of them or none. Each group gets an id, `g1`, `g2` and so on. |
| `kebbie order ungroup <sha\|group>` | Unbinds a group. Its commits stay where they are. |

A move runs in the task's worktree, as a replay of its branch from the first commit that changes place:

- Each commit keeps its subtask and your acceptance, since both belong to its change, and the rules approval holds, since it covers the same commits in any order. A test run of a moved commit is gone, since its sha changed.
- The commit shows `moved from <place>: <why>` in `kebbie order`, the push window and on the phone, until it is pushed.
- When a commit does not apply in the new order, the branch is left exactly as it was, and kebbie names the commit and the files it conflicts on.
- It is refused while a push of the task waits in line, since that push's commits stay as they are until it goes out, while the worktree has uncommitted changes to tracked files, and while a rebase runs there.
- The task runs it for its own commits, the lead and you for any task's; in a probe's state a task runs it for a probe task too, as for kebbie subtasks.

| Option | What it does |
| --- | --- |
| `--json` | `task`, `order` (each commit with `sha`, `subject`, `subtask`, `accepted`, `group`, `tests` as `state` and `at`, and `moved` as `from` and `reason`) and `pushable`. |

### `kebbie subtasks [name] add "<subtask>" --because "<why>"`

Adds a subtask to the plan after the first listing, with the reason the plan changed, which you see beside it. It goes at the end, or before the subtask `--prepares <id>` names. `--because` is required. `--stage <stage>` puts it in one of the task's [stages](#kebbie-stages-name-titlerequirement-).

### `kebbie subtasks [name] on <id>`

Sends the task's next commits to that subtask, which is in progress again.

### `kebbie subtasks [name] move <commit> <id>`

Puts an open commit under that subtask, which keeps it from then on as it keeps any commit. For a commit that landed under the wrong subtask: one made before `on`, or one a rewrite placed wrong. It is refused for a pushed commit and a pushed subtask.

### `kebbie subtasks [name] done [<id>]`

Marks a subtask ready: its slice of the work is finished, for you to review and accept if you want; only [`task.require_accept`](configuration.md#keys) makes a push wait on the accept. A subtask with commits counts as ready without it once a later subtask holds commits, and the last one once the task reports ready. Without an id, it marks the one commits go to now. A task's agent runs it in its worktree; you or the lead name the task. It is refused while the subtask holds no commit, and while one of its commits lacks a subject under 72 characters, a blank line and a body.

A new commit goes to the subtask named with `on`, else to the first subtask not done; once every subtask is done, a commit opens an extra subtask titled by its subject. A subtask keeps its commits by their change: a clean rebase, a reworded message or a reorder keeps them in it, a commit whose change a fixup or an amend rewrote stays in its subtask by its subject, a commit with a new subject that leaves the same tree as one the subtask held, as squashing a subtask's commits into one in order does, takes that subtask, and a commit squashed into another stays with the subtask of the change beside it. While HEAD stands on an earlier commit of the branch, as a checkout to test one commit or an amend there leaves it, the branch's later commits keep their subtasks. Its commits need not lie together in the branch. A subtask counts as pushed once all its commits' changes are on the default branch, however they got there: `kebbie push`, a staged task you pushed with main, or a push from elsewhere.

The **push order** is the branch's commits not yet on origin's default branch, oldest first. The **pushable run** is the longest run from its top where every commit is accepted and no group is split: `p` in the push window pushes it. A subtask that gains a commit after you accepted it keeps its accepted commits in the run; the new commit stops the run at its own place.

| Mark | Means |
| --- | --- |
| `↑ 2 pushed` | The subtasks on the default branch, as a count. |
| `✓` | Accepted: you accepted every commit in it. `accepted · waits for <subtask>` when a commit of a subtask you have not accepted lies above one of its own. |
| `●` | Ready, with its commits. On the board it is yellow while accepting it is yours and means something (with `task.require_accept`, or while a later subtask is still being built), and teal when the push takes it as committed. |
| `◐` | In progress, with the commits it holds so far. |
| `○` | Planned. |

## Seeing what is going on

| Command | Output |
| --- | --- |
| `kebbie board [--overlay]` | The board. `--overlay` is the popup form, which `esc` closes. Until kebbie's Claude Code plugin is installed, it opens the setup guide first, and `esc` there opens the board. See [Board](board.md). |
| `kebbie status [--json]` | Every task and Claude session, grouped by what it needs from you. See [the fields](#kebbie-status---json). |
| `kebbie next` | What needs you, numbered in the order to do it: what is stopped on you, what to push in which order, what to read, then every other open task by title, one line each with its state and what it waits for. Run by the main lead, a project with its own lead is one line instead of its tasks. The same list `N` shows on the board, which counts the open tasks instead of naming them. See [The Next window](board.md#the-next-window). |
| `kebbie journeys [--host <ip>] [--port <port>]` | Serves the task journeys page until you stop it, and prints its link: every task's phases over time (queue, setup, agent working, waiting on you, waiting on something else, waiting for push, CI, after push), where the time went, and lead time per task over time. It listens on the address your ssh connection reached this machine on (else the host's first address), on port 7460 or the next free one; the link carries a secret token, kept in `journeys-token` in kebbie's state, and anything without it gets a 404. The board's `T` serves the same page while the board runs. The same server answers each open project's progress page under `project/<name>/`, which a project's board opens with `P`. |
| `kebbie profiles [--json]` | The [profiles](configuration.md#profiles) a task can start with: the built-in `task`, `reviewer` and `ops`, then each file in `~/.config/kebbie/profiles`. |
| `kebbie list [--json]` | The pool's worktrees: each one's task or `free`, uncommitted changes, commits ahead and behind, its port, and the first line of its setup note. |
| `kebbie costs [--days <n>]` | What each helper step cost over the last `n` days, 7 by default: one line a step (`rules`, `assess`, `investigate`, `weigh`, `comment`, `fault-watch`, …) with its runs, its cost in dollars, the cost per run and the seconds per run, dearest first. kebbie records each Claude helper run's cost and tokens in `helper-costs.jsonl` in its state; Codex runs report none. |
| `kebbie areas` | The vault's areas with their repo: main against origin, the last release, notes and actions. Needs the vault. |
| `kebbie peers` | Who you are and the other task sessions, with what each is doing and the title its row on the board shows. |
| `kebbie messages` | The sessions' messages, live. `--print` prints the last 30. |
| `kebbie backlog` | The backlog the board shows, each item with its state and `1 question waits on you` while a question on it blocks its start. |
| `kebbie backlog --search "<words>"` | The backlog items and Found by tasks holding every word, from the backlog as kebbie last read it, each item with its state as `kebbie backlog` shows it. It changes nothing, and a task runs it before it files what it noticed. |
| `kebbie backlog add [--priority <p>] [--repo <repo>] "<line>" [-]` | Add a backlog item where new items go. A line alone is a short item the lead writes out in full; with `-`, the written-out item comes on stdin, in any shape. See [Fill the backlog](../how-to/fill-the-backlog.md#add-an-item). |
| `kebbie backlog template [--local\|--vault] [--json]` | The sections a backlog item is written in where new items go, the required ones marked: the vault's task template, the file [`board.backlog.template`](configuration.md#backlog-sources) names, or kebbie's own. `--local` or `--vault` shows the other place's. After them, how the item reads: the vault's [backlog style](vault-contract.md#the-backlog-style), your override in place of the default, or kebbie's bundled default when the vault gives none. `--json` adds it as `style`, with `from` and `text`. |
| `kebbie backlog write <ref>` | Send the lead an item marked to write, to write out in place; it shows you the written item, and the item shows `writing…` until its text is complete. `<ref>` is the reference `kebbie backlog` lists: a vault path (with or without `vault:`), `local:<name>`, or `kept:<id>`. An item written out is refused, and so is one being written, until its request is 24 hours old. The same as **Write it out** in the item's options on the [Backlog page](board.md#on-the-backlog-page). |

`kebbie profiles` shows each profile with what it is for, what it is about, and its agent, model, effort, permission mode and skills. Under a profile that runs Codex, a `codex:` line gives the Codex binary, its version and whether kebbie's plugin is installed. A file that does not load is listed as ignored, with the reason. `--json` gives one object per profile, and `{"error": …}` for an ignored file.

```
$ kebbie next
1  ? billing-vat        answer its question          waiting 42 min
2  ✗ booking-calendar   CI red, needs your call      waiting 12 min
3  ↑ card-component     push · 2 tasks wait on it    ready 1 h
4  ↑ fix-grid           push · bump-pins waits on it ready 20 min
5  ↑ copy-typo          push                         ready 3 h
6  ◆ herdr-app-research read the result              2 h
To check, when you have a moment:
  Refunds page · out 2 d
    the refunds page shows totals on your phone
Open, nothing needed from you:
  Pricing page · working · pricing table and the copy done; the checkout link next
  Hero image · queued · waits for Pricing page
  Invoice export · parked until 09:00 · nothing until it comes back
```

A pushed task that waits only on your check is listed under To check, unnumbered, never as a push. With nothing waiting, it prints `Nothing needs you.` and the checks and open tasks under it.

`kebbie list --json` adds `port` and `url`, the worktree's `dev_url` filled in, each `null` when there is none.

### `kebbie status --json`

`--json` gives `away_since`, `items`, `checkouts` and `comments`, the comments on pushed commits that wait for you as [`kebbie comments --json`](#kebbie-comments---json) gives them. A task in it carries:

| Field | Value |
| --- | --- |
| `group` | The board's group it sits under, such as `NEEDS YOU` or `READY TO PUSH`. |
| `next_for_you` | What it waits on you for, such as `answer Codex in its Space: it asks whether you trust its folder`, or `null`. |
| `push_waits` | `user` or `lead` while a push it asked for waits in its repo's push line or for the task's Claude. |
| `push_ahead` | How many pushes of its repo go before it while it waits its turn; a held push steps aside, so it is not counted and has 0 of its own. |
| `profile` | The profile it started with: `task` for the built-in one, `null` for a session that is no task. |
| `parked_until` | While it is parked: the Unix time it comes back, or `"unparked"` until you bring it back; `null` otherwise. |
| `waits_on` | While it [waits for other tasks](#kebbie-wait-name---on-task): each one's `address` and `state`; `null` otherwise. |
| `blocks` | The titles of the tasks, running or queued, that wait for it. |
| `recipe` | How it is done: `name`, `shown`, `why` and `by` (`the lead`, `you`, `the task`), or `null` without one. |
| `assessment` | The assessor's word on its last ready report, such as `review suggested: changes how VAT is rounded`, `no review: wording in two templates`, `review being assessed` or `review not assessed`, or `null`. |
| `subtasks` | With subtasks listed, each one as `kebbie subtasks --json` gives it; else `null`. |
| `order` | With subtasks listed, the push order as `kebbie order --json` gives it, with each commit's `accepted`, `group`, `tests` and `moved`; else `null`. |
| `pushable` | The pushable run, `count`, `through` and `subtasks`, or `null`. |
| `obstacle` | The obstacle it raised, `id`, `state` and `text`, or `null`. |
| `test_url` | The page it named to test with [`kebbie report --test-url`](#kebbie-report), or `null`. |
| `phase` | Where it stands as kebbie keeps it, below. |

`phase` holds:

- `name`: `starting`, `working`, `idle`, `needs-you`, `ready`, `pushing`, `ci-running`, `ci-red` or `closing`.
- `why` for `needs-you` (`left-line` when a push left its line unpushed), `head` for `ready`, `ahead` for `pushing` and `sha` for the CI phases.
- `since`, and `by`: what moved it there.

## Routines

See [Routines](../explanation/routines.md) for what a run does, and [`[[routines]]`](configuration.md#routines) for the keys.

| Command | What it does |
| --- | --- |
| `kebbie routines [--json]` | Every routine from config.toml and the repo configs, with its schedule, next run and last run. |
| `kebbie routines tick` | One round of the scheduler, as the keeper runs it every minute. |
| `kebbie routine add …` | Add a routine to config.toml, as the board's Routines page adds one with `n`. |
| `kebbie routine run <id>` | Start a run now, by the same rules: never while the last run's task is open. Also starts a routine with `enabled = false`. |

`kebbie routines` shows each routine's schedule, repo, mode, next run, and its last run's outcome (`ok`, `findings`, `failed` or `running`) with its summary. A routine that is not valid is listed as ignored, with the reason. `--json` gives `routines` and `errors`.

In a `routines tick`, a run whose task closed without a word is marked failed, and each due routine without an open run starts one.

The full form of `routine add`:

```
kebbie routine add --title <name> --repo <repo> --at <time> | --every <interval> [--mode <mode>] [--push] [--paused] [--id <id>] [--profile <name>] <prompt>
```

| Option | What it takes |
| --- | --- |
| `--repo` | The repo's folder name or path. |
| `--at` | `07:00` or `mon 07:00`. |
| `--every` | `30m`, `6h` or `1d`. |
| `--mode` | `report` (the default), `plan` or `fix`. |
| `--id` | The id. Without it, the id comes from the title, with `-2` added when it is taken. |
| `--push` | Lets kebbie push a fix routine's fix. |
| `--paused` | Adds it with `enabled = false`. |
| `--profile` | The [profile](configuration.md#profiles) its task starts with, such as one with a kubeconfig for cluster work. |

It is refused when the id is taken or config.toml does not parse.

## The lead and away mode

| Command | What it does |
| --- | --- |
| `kebbie lead` | Go to the lead Space, or back to the Space you came from when you are in it. |
| `kebbie lead --restart [--anyway] [--why <reason>]` | Restart an idle lead's Claude on its current role and settings, resuming its conversation. |
| `kebbie lead --restart --fresh` | Start the lead's Claude on a new conversation, with its role, settings and skills, in its folder. |
| `kebbie lead --restart --handover` | Start the lead's Claude on a new conversation whose first prompt reads the handover it saved. |
| `kebbie handover` | The lead saves its handover from stdin before kebbie starts it fresh. |
| `kebbie promise "<text>" [--after <task>] [--at <time>] [--answered <task>]` | The lead's promise, kept by kebbie until it is done. See [below](#kebbie-promise). |
| `kebbie promises` | The open promises, each with what it waits for, due since when, or why it cannot hold. |
| `kebbie lead --first` | Only move the lead Space to the top of herdr's Spaces. |
| `kebbie lead --revive-board` | Run by herdr's startup hook to bring the board back in the lead Space. |
| `kebbie lead --toggle-chat` | Hide the lead's chat so the board takes the whole width, or show it again. |
| `kebbie focus` | In the lead Space, move focus between the board and the lead's chat. From any other Space, go to the lead's chat. A hidden chat is shown first. |
| `kebbie away [on\|off]` | Away mode. Yours only. |
| `kebbie decide <task> <answer>` | The lead's own answer to a task's question about how, whether or not you are here; refused on a plan, a mock, a project's open question and a key. |
| `kebbie choose <task> <n> --prompt <id>` | Answer the prompt a task's Claude or Codex shows in its own pane with option `<n>` or the key it shows. See [below](#kebbie-choose). |
| `kebbie defer <task>` | The lead keeps a task's question for you while you are away. |
| `kebbie notify <text>` | Run `notify.command` with this text as a `summary` event. You or the lead only. |
| `kebbie tell --force <to> <text>` | Yours or the lead's: deliver now, for a delivery that is stuck behind a draft. |
| `kebbie tell --steer <to> <text>` | Yours or the lead's: stop the session's turn and deliver now, for a correction that should not wait for the turn to end. |
| `kebbie release <to>` | Yours or the lead's: deliver what is held for a session now, as `tell --force` does, without a new message. |
| `kebbie side <to> <question>` | Yours or the lead's: ask a working session something beside its turn, which goes on. Bare, it lists your answers. See [below](#kebbie-side). |
| `kebbie side --bring <id>` | Send that answer and its question to the session as your message, which waits for its turn to end. |
| `kebbie side --drop <id>` | Take that answer off your list. |

`kebbie lead`:

- herdr's `kebbie.lead` action, `prefix+space`, runs it.
- Without a lead Space it creates one with its board and the lead's chat.
- Going there starts the board again when it was quit, and puts its pane back left of the chat when that was closed. A board that runs is left alone, so there is never a second one.
- Going back starts nothing.

`kebbie lead --restart`:

- It refuses with `Not restarted: <reason>` while the lead works, waits on a question, holds text you have not sent, has background work running (unless `--anyway`) or another kebbie restarts it.
- It ends and starts only the Claude in the lead Space's chat pane, right of the board, and never sends keys to a pane where kebbie runs. It refuses when herdr lists the lead's Claude in another pane, or when the conversation it would resume runs in a Claude in another pane. After the start it checks that the chat pane runs the lead, that no other pane holds its conversation and that a board that ran still runs, and fails with what it found when one does not hold.
- After `kebbie update` the keeper runs it by itself once the lead is free, unless `restart.auto` is off.
- While you look at the lead Space, a `restarting` tab covers the chat with `kebbie is restarting the lead: <reason>` and closes once the new Claude's screen holds still; `kebbie lead --curtain --why <reason>` is what that tab runs.
- The lead's pane says why in one line as its Claude starts, `kebbie restarted the lead: <reason>`, whoever ran it: `--why` names the reason, as the keeper, the board's `L` and setup do, and without it the line says `kebbie lead --restart was run`. The lead gets the same line, and what its new role brings, in its context from its SessionStart hook, so nothing is typed into its prompt and no turn starts.
- `--handover` starts it fresh as `--fresh` does, its first prompt telling it to read the handover `kebbie handover` saved in `lead-handover.md` in kebbie's state folder. Without one it refuses. The keeper runs it when the lead's context passes `restart.lead_context`; see [The lead never compacts](../explanation/lead-and-away-mode.md#the-lead-never-compacts).
- `--fresh` refuses as `--restart` does. The old conversation stays on disk, and kebbie keeps the new one as the lead's. It is yours to run, never the lead's; `L` on the board does the same with `New conversation`. See [Starting the lead fresh](../explanation/lead-and-away-mode.md#starting-the-lead-fresh).

`kebbie lead --revive-board` returns at once. In the background it waits up to a minute for herdr to restore the lead Space, then starts the board in its board pane if that pane sits at a shell prompt. It never touches the lead's chat, and logs to `lead.log`.

`kebbie lead --toggle-chat` keeps the chat running and takes you to the lead Space. herdr's `kebbie.chat` action runs it.

`kebbie decide` closes the question on the board and records it, for your summary when you are away. A plan to approve, a mock to review, a question a project's plan leaves to you and a key are yours alone, so it refuses them and they wait for you on the board, kept with `kebbie defer` while you are away.

`kebbie tell --force` clears the draft from the receiver's input box, logged word for word (`ctrl+y` in its pane brings it back). Then it types what is held for that session and the new message, in order, as one prompt.

`kebbie tell --steer` presses Esc in the receiver's pane while its turn runs and waits for the turn to stop, pressing Esc once more after 3 seconds; a turn still running after 6 seconds is left to run, and the message is held and goes to it as an ordinary message. Then it delivers as `tell --force` does. A session at rest gets the message at once. It is refused while the session shows a prompt of its own, such as a permission, where Esc would answer it, and for a task, which tells the lead instead.

### `kebbie side`

`kebbie side <to> "<question>"` answers from a copy of the session's conversation as it stands, while the session's own turn goes on and never sees the question:

- The copy is Claude Code's own fork of the conversation (`claude -p --resume <id> --fork-session`), run in the session's folder on Sonnet with only Read, Grep and Glob, none of your or kebbie's settings, hooks or MCP servers, and nothing kept on disk. It reads inside the session's folder only, and never changes anything.
- Each question reads the whole conversation again, so it costs what the conversation is long: about $1 for a conversation of 250k tokens, at about $4 a million. `kebbie costs` lists it under `side`. A follow-up within the hour carries your earlier side questions to that session and reads the conversation from the cache, at about a tenth.
- It is yours or the lead's, since it reads another session's whole conversation, and needs a Claude session: a Codex task is refused.
- The answer and its question are kept in `side.jsonl` in kebbie's state, apart from the message log, so no delivery types them into the session's pane.

`kebbie side --bring <id>` sends the question and its answer to that session as your message, marked as answered by a copy it never saw, as `c` on the board sends one: when its turn ends, with what else you queued, or at once while it rests. A question whose asker stopped before an answer came shows as stopped after five minutes. In the session's own pane, Claude Code's `/btw` asks the same way and shares the session's cache.

### `kebbie promise`

A promise is something the lead will do itself, now or once something else has happened, such as "once lint-before-push lands I set `tests.lint_command`" or "I run the review now". kebbie keeps it, so a restart or a fresh conversation does not lose it.

```bash
kebbie promise "set tests.lint_command" --after lint-before-push
```

| Option | The promise is due once |
| --- | --- |
| `--after <task[@repo]>` | that task has ended as done, with green CI where kebbie watches it, or is out and waits only on your verification. Repeat it for several. |
| `--at <time>` | the time has come, in the words `kebbie start --at` takes. |
| `--answered <task>` | you have answered the question that task has open on the board. |

Every condition given must hold. A promise with no condition, on tasks that have all landed already, or at a time already past is due at once: kebbie keeps it like any due promise. Refused, with nothing written, without the text, for a name that is no task, such as a backlog note (promise it with no condition instead), and for `--answered` on a task with no open question.

- Once it is due, the keeper reminds the lead once, as a message it acts on.
- When a condition can no longer hold (the task was dropped, reset, landed with red CI or is gone, or its question closed without your answer), the lead hears that at once, to make it again or drop it. A broken promise is never overdue.
- A due promise left open two hours is overdue: the lead hears once more, and the board's Work page shows one quiet line, `The lead's promise is overdue since 14:10 today: …`. A promise is never a task under Needs you, on the phone or in `notify.command`.
- `kebbie promise done <n>` closes it, `kebbie promise drop <n> "<why>"` lets it go.
- A new conversation of the lead, fresh or on its handover, opens with how many promises wait, `kebbie promises` to read them, and the text of each one already due.

Yours or the lead's; a task's own Claude cannot make or close one. Work a task does after another lands is a queued task (`kebbie start --after`), not a promise.

### `kebbie choose`

Answers the prompt a task's Claude or Codex shows in its own pane, such as a permission or trust question or a Codex approval, with option `<n>` as kebbie numbered it for the lead. `<n>` can also be the key an option shows in brackets, such as Codex's `y`, `p` or `esc`. `<id>` is the prompt's id from kebbie's message.

1. kebbie reads the pane again and refuses when that prompt is no longer on screen.
2. On a menu with numbers whose focus is on its first option, for options 1 to 9, it presses the option's digit, whether you named its number or its key. Otherwise it moves the focus with the arrow keys, reads the pane to check the focus landed on the chosen option, and only then presses Enter.
3. It reads the pane again and says whether the menu went away, or that it could not confirm it.

It never types text, and refuses an option that takes your own words; that one you answer in the Space. It is refused for a task.

It is yours, or the lead's on your explicit choice. The lead's settings do not allow it, so Claude Code asks you before the lead runs it. Answer plain "Yes", never "don't ask again": that question is the gate only while your settings hold no allow rule for `kebbie choose`. See [Claude's own prompts in a task](../explanation/lead-and-away-mode.md#claudes-own-prompts-in-a-task).

## Run by a task's Claude

| Command | What it does |
| --- | --- |
| `kebbie report --state <state> --next <step> <summary>` | Where the task stands and what you should do next. See [below](#kebbie-report). |
| `kebbie server [--stop]` | Start the worktree's dev server (`worktree.dev_server`) in the `server` tab of the task's Space with `PORT` set to the worktree's port, as the board's `w` does, and print its port and `dev_url`; one already running is left as it is. A sandboxed task's server would run the worktree's own code outside the sandbox, so there the command asks the user on the task's row instead, Start or Not now, and the answer reaches the task as a message. `--stop` stops it. A repo without `dev_server` gets the reason and no server. See [Run a task's dev server](../how-to/run-dev-servers.md). |
| `kebbie subtasks "<subtask>" …` | The task's subtasks before its first line of code, with `task.steps` on. See [`kebbie subtasks`](#kebbie-subtasks-name-subtask-). |
| `kebbie subtasks add "<subtask>" --because "<why>"` | A subtask the plan turns out to need. See [`kebbie subtasks add`](#kebbie-subtasks-name-add-subtask---because-why). |
| `kebbie subtasks on <id>` | The next commits go to that subtask. |
| `kebbie subtasks move <commit> <id>` | An open commit goes to that subtask. |
| `kebbie subtasks done [<id>]` | The subtask is finished and ready for you. See [`kebbie subtasks done`](#kebbie-subtasks-name-done-id). |
| `kebbie routine ok <summary>` | A routine's task, when all is well: records the run as ok with the summary and closes the task as `drop` does. |
| `kebbie ask --option "<label>: <meaning>" … --recommend <n> <question>` | Ask you what you want: scope, behaviour, a trade-off that is yours. |
| `kebbie ask … --image <n>:<path>` | Give option n a picture, or with `--image <path>` the question one: a screenshot when the options differ in how something looks. The questions window shows the picked option's picture beside the options. kebbie keeps a copy, and refuses a missing file, a file that is no PNG, JPEG, GIF or WebP, an option number the question lacks and a second picture for one option. |
| `kebbie ask --plan <plan> - <<'EOF'` | Ask you to approve a plan, a file or `vault:<note>`, with its brief for you on stdin. |
| `kebbie ask --open-question <number> --option … "<question>"` | A project lead asks you one of the open questions its plan leaves to you, by its number; see [`kebbie project`](#kebbie-project-name). |
| `kebbie ask --mock <url> "<what it shows>"` | Show you a mockup to comment in: Mock to review under the task, on the board and the phone, until you call it done. |
| `kebbie ask --secret <NAME> "<what it is for>"` | Ask you for a key, such as an API key: you fill it in on the board behind a mask, or decline. The key goes to a file only you can read in the task's temp folder, which every command of a Claude task reads, so the task has it as `$NAME` from its next command until it ends. The task, the lead and kebbie's message log hear only that it is set, never the value, and Claude's Read tool is kept out of the file. Your phone fills it in too, in a password field whose key is sealed to the machine alone, so the hub and the account's other devices hold no copy; a phone the machine has not approved, and the Claude connector, only decline. A Codex task is refused. A task that prints its environment still shows the key in its own conversation. |
| `kebbie ask --verify "<what to check, and where>"` | Ask you a check only you can make: Verified, Not yet or Something is wrong. kebbie's own question, beside the task's own: it holds neither the task nor its messages, and your answer reaches the task as a message. A check naming a mockup, a page published for the task, or a page on a bare address (localhost, an IP, a `.local` name) is refused; any other check reaches you once a read-only reader has judged it yours, and goes back to the task with the reason when a probe could make it or what it names does not exist for you. |
| `kebbie stages "<title>:<requirement>" …` | The task's stages, for a change that reaches production in steps. See [`kebbie stages`](#kebbie-stages-name-titlerequirement-). |
| `kebbie obstacle [--on <work>] <text>` | Raise an obstacle on the task's own path. See [below](#kebbie-obstacle---on-work-text). |
| `kebbie found` | What tasks noticed outside their work, under Found by tasks. See [below](#kebbie-found---json). |
| `kebbie discuss "<topic>"` | A task talks a choice through with you in its Space: until it closes, kebbie neither closes, restarts nor trims the task, and the task asks no card and reports no ready. The board shows it under Needs you as discussing with you, and the lead hears it open and close. |
| `kebbie discuss --close "<what you agreed>"` | The task closes the discussion in a turn you began in its Space; the line goes into the task's decisions. `--task <task>` opens or ends one from the lead on your word. |
| `kebbie answered <task> [--asked "<your words>"] [<your answer>]` | The task's question was settled elsewhere, dropped, or sent back to be asked again; with your answer, given in the lead's chat this turn, it reaches the task as yours. |
| `kebbie tell <to> <text>` | Message another session: a task (every half of it), `task@repo`, or `lead`. `kebbie tell <to> -` reads the message from stdin. Held while the receiver waits for an answer, and logged. Held behind the receiver's question, the sender is told it goes through once you answer, or you or the lead run `kebbie release <to>`, and the receiver's row shows `held: N messages`. Any session on the machine can send one: a task's own, run in its worktree or its temp folder under `/tmp/kebbie-<uid>`, is the task's; from outside a task or the lead it arrives as from `a Claude session in <dir>`, `a Codex session in <dir>` or `a shell in <dir>`. |

`kebbie routine ok` is refused outside a routine's task, from anyone but that task's Claude, and while the task has changes or commits.

`kebbie ask`:

- A question about how goes to the lead instead.
- The question comes first, then at most three plain sentences on what the task is doing.
- Each of the two to four options says what you get with it, one recommended, without flags, commit ids, file names or internal terms you did not use.
- `--plan <file>` or `--plan vault:<note>` asks you to approve a plan instead. Its text, or stdin after `-`, is the plan's brief for you, written by the skill `kebbie:write-plan-brief` in the vault's language: one sentence on what you approve, a blank line, the situation the plan deals with, then only the parts the plan has: what you get, what it costs, what is left out and why, and what is already decided.
- `--mock <url>` shows you a mockup instead, with a line on what it shows and no options: the board draws Mock to review under the task with the threads you left open in it, the task's menu opens the mock with `o` and calls it done with `y`, and your phone shows the same with Done. The keeper reads the mock's comments every two minutes through a Claude with no user settings, one turn and read_comments allowed, so the run ends with the tool's result before any model reads a comment, and sends the task each new or changed open thread by its id and comment count. A reading that fails shows on the row as failed.
- kebbie refuses a plan's text without a blank line and a brief under its first line, with a first line over 300 characters or a brief over 4,000, or with commit ids, file paths or backticks, and names each thing to fix.

`kebbie answered` marks the question `answered through the lead`, and a `kebbie tell` to that task is no longer held. When you answered in the lead's chat, the lead runs `kebbie answered <task> "<what you answered>"` in that same turn: your answer then reaches the task as yours, your own words beside the lead's reading of them, and the question leaves the board; for a plan, a mock or a project's open question the lead also quotes, with `--asked`, your words in that message that decide it, three words or more or your whole message when it is shorter ("Approved"), and without them kebbie refuses, so a question you only asked about it leaves it open; with a question open in two halves of the task it names one as task@repo; a key a task asked for is still set on the board. Without your word in that turn, or with no answer after the task, it only marks the question as above. A project lead runs it only on its own question, with your answer after its address, as above. The question stays on the board, and your answer there still reaches the task as yours, until the task reports anything but `needs-you` or a turn starts after its turn on that message.

### `kebbie obstacle [--on <work>] <text>`

The task's Claude raises what stops a piece of its work as planned: what the work needs, what is there instead with `file:line`, what it read, and each way it sees.

- kebbie keeps it, the task stays under Working, and `kebbie status` reads `obstacle · investigating` for it; the board's and the phone's rows do not show it.
- The keeper starts kebbie's investigator ([`investigate.profile`](configuration.md#investigation)), which decides `workaround`, `subtask`, `task` or `ask`. kebbie carries the decision out and sends it to the task. See [Obstacles and findings](../explanation/obstacles-and-findings.md).
- `--on` names the work it blocks; left out, the subtask in progress.
- The same text raised again answers with its decision. A second obstacle on the same work, or the task's third, asks you whether the plan holds.

### `kebbie obstacles [name] [--json]`

Every obstacle tasks raised, or one task's, with its state (`investigating`, `asked you`, `with the lead`, `decided`) and its decision with who took it: `investigator`, `lead` or `you`.

`kebbie obstacles decide <task> [--id <id>] <decision>` is the lead's word, or yours, on the task's newest open obstacle, or the one `--id` names. It closes the obstacle's question and goes to the task.

### `kebbie found [--json]`

Found by tasks: what tasks listed under Also noticed on their card, one item each with the tasks that found it and how often. A card line ending `(found:<id>)` counts on that item.

| Command | What it does |
| --- | --- |
| `kebbie found start <id> [name]` | Start a task from the item in its repo, the item and who found it as the prompt. |
| `kebbie found add <id> <task>` | Give the item to a running task, as more work from you. |
| `kebbie found keep <id>` | Keep it under Found by tasks; the card it came from shows it kept, and you can still start or add it later. |
| `kebbie found dismiss <id>` | Drop it from Found by tasks. |

Each is yours or the lead's. When a second task finds the same item, kebbie raises it once as an obstacle on that task, for the investigator to decide its root cause, and tells each task that found it to stop working around it.

### `kebbie report`

`<state>` is `needs-you`, `ready`, `working` or `blocked`.

- With `ready`, `--card <file>` is the sign-off card the push window shows: a headline, then `Built:`, `Decisions:` with who took each, and `Also noticed:` when the task found things outside its task. kebbie files each Also noticed line under [Found by tasks](#kebbie-found---json) and ends it with its item. A card with any other part, one asking you to confirm, or an Also noticed line saying nothing was noticed (`- Inget utanför tasken.`), is refused with what to change; text after the bold headline, or between it and the first part, goes under `Built:`. kebbie copies each image the card names into its state beside the card and points the line at the copy, so the image outlives a scratchpad; an image already there stays, a file it cannot find is named in the answer and its line kept, and dropping or closing the task removes the copies. kebbie keeps the card as data: who took each decision comes from its own records (your answers, the lead's calls, the obstacles' decisions), a line no record backs shows as `task`, and a rewritten card keeps the version before it, so you see what changed. See [Obstacles and findings](../explanation/obstacles-and-findings.md#the-card-asks-you-nothing).
- With `ready` and nothing left to push, `--after <task[@repo]>` names the task this one waits for, recorded as for `blocked` below, so the task waits under Waiting on and closes once that task is done and it reports ready again. A ready report with nothing left to push, a clean worktree and `--next nothing` (or `inget`) closes the task once its turn is over, with nothing asked of you; with `--next` naming something for you, such as findings to read, kebbie asks you whether to close it, naming that.
- With `ready`, `--after <task[@repo]>` names a task to push before this one, such as the other half of a task across repos; repeat it for several. A bare name is a task in the same repo. Next's push group puts that task first and this one says `after <task>` until it is pushed. The lead's push of this task, and kebbie's under your push permission, waits in the push line until that task has landed, or is out with green CI and waits only on a check after its push, letting the pushes behind it go first, and its row says `held until <that task> lands`; your own push goes out and its notice warns that it went first.
- With `blocked`, `--after <task[@repo]>` names a task this one waits for, such as its own half in another repo; repeat it for several. kebbie records it as a [wait](#kebbie-wait-name---on-task) the task set itself: once that task has ended as done, with green CI where kebbie watches it and its `--after-push` check held, kebbie rebases this task, tells it to go on and tells the lead. A task kebbie knows neither open, queued nor done is refused, as is a wait in a circle; one done already is said so. A later report that is not `blocked` ends the task's own wait; a wait you or the lead set stands. A blocked report while the task runs its check after the push records its wait too, and a landed task that waits on a recorded task waits under Waiting on rather than asking you to close it. A landing goes only to the blocked tasks that named it: a blocked report without `--after` hears of no landing, and still hears when red CI on main stops holding its repo's pushes. Such a report, with no wait recorded, no obstacle open, no park and no build slot it waits for, holds or has its turn at, is told to name `--after` when it waits on a task, and the lead hears once per blocked stretch, with the `kebbie wait` that records the wait, unless the task and the lead have written to each other since the task's last report: the lead knows of the wait then. After 30 minutes such a task moves to Needs you as [blocked](board.md#waiting-for-work), and its lead hears again what it reported.
- With `ready`, `--after-push "<check>"` names what the task verifies once the push lands, such as `the old key gets 401` after a deploy on push; the task gets it back whole, and the board cuts it to one line. The task stays open through the push and CI; once CI is green (or the push landed, without CI to watch), kebbie sends the task the check to run, and the row reads `checking after push: <check>`. The task's next report is the outcome: `ready` with nothing left to push closes it as done, once the task has run a shell command since kebbie sent the check (kebbie's own `report`, `tell`, `ask` and the like, `cd` and `echo` do not count; a task whose hook never ran, such as a Codex one, is taken at its word), `needs-you` puts it under Needs you with what failed as its next step. A check the task has not reported an hour after kebbie sent it puts the task under Needs you, and the lead hears it; a report after that still counts. The check is kept until the task ends; a later `--after-push` replaces it. A check that did not hold is asked for again when another half of the same task, in another repo, lands: what that half pushed may be what the check lacked.
- With `ready`, `--verify-after-push "<check>"` names what you check once the change is out, such as `the refunds page loads on production`. kebbie asks nothing before the push. Where it would close the task after the push, once CI is green, every stage is met and the task's `--after-push` check held, kebbie first hands the check to the task, which runs what reaches it on the live deploy (a command, a page fetch, a log, the phone through the hub) and reports as with `--after-push`: `ready` with what it ran closes the task as done, and `needs-you` says it did not hold. Only a `ready` report that names `--verify-after-push "<what you check>"` with why only you can make it, or a task that reports nothing within an hour, or one kebbie cannot hand it to, asks you, as its own question on the board and the phone, with that reason: `Verified` closes the task as done, `Not yet` leaves the question waiting, and `Something is wrong` sends the task what you saw; the task stays open to fix it, and kebbie asks again once the fix is on the default branch, pushed by kebbie or not. While the task tries it, it shows `checking after push: <check>`; once you are asked, it waits under To check, last on the board and the phone, with `check: <check>`: the header counts it as `◌ 1 to check`, apart from what needs you and from the questions, its selected row shows why only you can make it, and asking sends no notice; the commands the task ran and what landed go to the lead, not to your card. It counts as finished for the tasks queued behind it. The check is kept until the task ends; a later `--verify-after-push` replaces it. The check and the reason are what you read, as the task wrote them with no words of kebbie's around them, so kebbie refuses either when it names commit ids, file paths or names, or holds backticks, and the task writes it again in plain words. As with `kebbie ask --verify`, which refuses the same, a check on a mockup or on a page at a bare address is refused, and a reader weighs the rest when the task reports: one it sends back is never asked, and the same words are refused at once after that.
- `--test-url <page>` names the page the user tests the change on: a whole address (`https://…`) or a path on the task's dev server (`/orders/12/refund`), which kebbie puts on the worktree's `worktree.dev_url`; a path is refused when the repo names none. The board shows it on the task's row as `test` and as its first link, `Open the page to test`, and the phone as `Page to test` when the phone can open it (not on `localhost`). It stays for the task's later reports until another report names a new one, and goes when the task ends. A `ready` report while the task's dev server runs is refused until the task names a page, in that report or an earlier one; `--test-url /` names the start page.
- With `ready`, a report while the task's latest recorded test run is red is refused unless `--red-cause "<the line that fails and why>"` names the cause it found; the card shows it as the task's decision.
- A routine's task also lists its findings on a card with `needs-you`.
- `needs-you` is refused while `--next` asks you something and the task has no question waiting on the board: a next that ends with `?`, opens with words that ask, in English or Swedish (`say whether`, `answer yes`, `confirm`, `choose`, `säg till`, `svara ja`, `bekräfta`, `välj` and the like), or speaks of `the question` or `frågan`. The task asks it with `kebbie ask`, so its card offers the answers; an act of yours, such as `answer Claude's prompt in its Space` or `granska uppdelningen`, still goes through.
- A report, `kebbie ask` and `kebbie obstacle` count only from the session kebbie recorded for the task whose worktree they run in: one from another Claude in that folder, such as a closed task's left open in a reused worktree, is refused with that reason, and its stop hook asks it for nothing. After a `/clear` the task's record moves to its new session. A command with no Claude session, from your own terminal, goes by its folder.
- `ready` is refused while a commit lacks a subject under 72 characters, a blank line and a body, whichever rules skill is in effect.
- `ready` is refused, in a task with subtasks and `task.require_accept` off, while `--next` sends you to review or accept the subtasks before the push, since the push takes every commit: `--next "push"` is the act left.

After a ready report the keeper starts the reviewer. It checks the commits against the rules skill, and against [`docs.required`](configuration.md#keys) in a repo that sets it:

- A pass approves them.
- A break goes to the task, and a line to the lead.
- No verdict within 15 minutes leaves the check to the lead.
- A ready report on code already checked gets the stored findings back, or goes to the lead after no verdict, without a new run.

## Setup and maintenance

| Command | What it does |
| --- | --- |
| `kebbie config [--repo <path>]` | The config layers found and every key with its value in effect, the layer it comes from and what it does. See [Configuration](configuration.md). |
| `kebbie config --get <key>` | Print one machine-wide value for scripts: `worktree.server_name` or `worktree.worker_name`. |
| `kebbie config edit [--repo <path>]` | The board's [Settings page](board.md#settings-page) on its own, for config.toml and the repo's config. Needs a terminal, and is yours only: the lead and tasks cannot run it. |
| `kebbie docs [<words>]` | Search kebbie's docs on this machine, or list them. See [below](#kebbie-docs). |
| `kebbie doctor` | Check this machine, with the fix for each gap, the task sandbox's state among them. In a terminal it shows what needs you first, then one line per group. Exits non-zero on a `fail`. See [Requirements](requirements.md#what-kebbie-doctor-checks). |
| `kebbie doctor --all` | Every check, under its group, each with its text and fix. |
| `kebbie doctor --plain` | One `ok`, `skip`, `warn` or `fail` line per check with its `fix:` lines, as a script or agent reads it. kebbie prints these lines by itself when its output is not a terminal or `NO_COLOR` is set. |
| `kebbie doctor --fix` | Link kebbie in herdr again when herdr links it from a folder that is gone, then start the board and the keeper; install kebbie's push block again in each worktree that still has an earlier one; offer the `vault.command` line `kebbie doctor` suggests, for a renamed vault package or one run through the Claude plugin, and write it to kebbie's `config.toml` on your `y` (without a terminal it only shows the line); then check. |
| `kebbie routes [--plain-http]` | Print a Caddy config that serves each worktree's dev server at its own host. See [below](#kebbie-routes). |
| `kebbie setup [--yes]` | The setup guide in six steps, from this machine's name to one review of everything it writes. `--yes` applies the defaults and prints each write. See [below](#kebbie-setup). |
| `kebbie setup claude [--yes]` | The guide at its Agents step. `--yes` installs Claude Code's lines from the review without the guide. See [below](#kebbie-setup-claude-and-kebbie-setup-codex). |
| `kebbie setup codex [--yes]` | The guide at its Agents step. `--yes` writes Codex's lines from the review: kebbie's plugin, its rules file and, with a vault, Codex's vault server. See [below](#kebbie-setup-claude-and-kebbie-setup-codex). |
| `kebbie setup mindin` | The guide at its mindin step; `kebbie setup vault` is the same command. Without a terminal, it shows the vault command it would run and where the vault lives, or the line that installs mindin, and writes nothing. |
| `kebbie setup codex --uninstall` | Remove kebbie's Codex plugin, on your `y`. |
| `kebbie update` | Update everything to this machine's channel and restart idle Claude sessions. See [below](#kebbie-update). |
| `kebbie update --check` | Fetch and show the installed versions against the channel's latest. Changes nothing else. |
| `kebbie update --from <branch or path>` | Install that branch on origin, or that checkout's commits, until `--stable`. |
| `kebbie update --stable` | Return to the channel. |
| `kebbie restart` | Restart each stale Claude session or Codex task that is idle, not the pane you are in, and has no background work. Works with `restart.auto = false`. |
| `kebbie restart --all` | Restart every idle session, stale or not. |
| `kebbie keeper --status` | Whether the keeper runs, with its pid, binary and the commit it was built from, whether that is another build than the installed one, uptime, log and each of its routines' interval, last run and last error. |
| `kebbie keeper --start` | Start the keeper in the background unless one runs. Says `off` while `keeper.enabled = false`. Refused from a task's session, whose env blocks git push and empties your logins, so a `kebbie update` a task runs leaves the keeper to the board or your own terminal. |
| `kebbie keeper --stop` | Stop the keeper. It finishes the routine under way first. |

`--from` and `--stable` cannot be combined. On a `kebbie restart`, a task's Claude gets the arguments a start gives it: its profile's model and effort, its permission mode, and its role and settings written anew. After `kebbie keeper --stop`, the board or herdr's next startup starts the keeper again; `keeper.enabled = false` keeps it off.

### `kebbie docs`

It says where kebbie's docs are on this machine: `docs/` in the checkout kebbie is installed from. Without words, it prints the [docs index](../README.md) by section, each page's path relative to the docs folder.

With words, it lists the pages whose title, file name or headings match any of them, best first:

- A title match ranks above a heading match, then reference, how-to, explanation and tutorial.
- A single character, such as the board key `M`, keeps its case and matches a whole word in a heading or the first column of a table.
- Each page comes with its path, its first sentence and the headings or table rows that matched; twelve at most.
- Search in English, the docs' language.

It reads only files and never needs the network. When the install has no `docs/`, it says so and points at `kebbie help` and the docs online, on the install's GitHub remote or `https://github.com/gronare/kebbie/tree/main/docs`.

### `kebbie routes`

Prints a Caddy config with one site per pooled worktree that has a port, in every repo kebbie knows whose repo config sets [`worktree.dev_route = true`](configuration.md#keys). It writes nothing. See [Open dev servers from a remote machine](../how-to/open-dev-servers-from-a-remote-machine.md).

- Each site is the host the worktree's `dev_url` names, with `reverse_proxy localhost:<port>`.
- Sites keep the scheme and port `dev_url` names, so Caddy serves their TLS. `--plain-http` serves each as `http://<host>`, for a proxy in front that ends TLS.
- A worktree without a port, a `dev_url` on localhost or without a host, or a host another worktree already has gets no site. The last comment line counts them with the reason, and the repos left out.

### `kebbie setup`

Safe to run again. Yours alone: a task cannot run it. In a terminal it is a guide of six steps, listed on the left (`✓` done or in place, `▸` the one you are on, `·` to do):

| Step | Shows or asks | Writes on `⏎` at Review |
| --- | --- | --- |
| This machine | How your phone and other machines show this one, from `machine.name` or the host's short name. | `machine.name` |
| Agents | One row per agent kebbie supports, Claude Code and Codex: the version found or `not found` (greyed), `signed in` or `not signed in: run claude auth login` (or `codex login`), and `kebbie's plugin current`, `out of date` or `missing`. Tick the ones kebbie uses; every agent found is ticked, and Claude Code stays on, as it runs the lead and the reviewer. | Each ticked agent's plugin and approval rules; an unticked Codex loses kebbie's plugin |
| mindin | Your notes vault, where it lives: `Hosted mindin` (`coming soon`, not yet selectable), `Your own server` with its address, `S3 bucket` with its endpoint, bucket and optional prefix and region, `Local folder` with its path, or `None`. The choice in use is preselected from the vault's `status`, such as `Your own server  https://vault.example.com · signed in`. Under the list, `runs` names the command kebbie runs the vault with. See [Setup chooses where the vault lives](../explanation/vault.md#setup-chooses-where-the-vault-lives). | `mindin setup` when the place changes, `vault.command`, and the vault in each ticked agent |
| Backlog | Local file or mindin, one of them, where new items are written; Linear can be ticked beside either. | `board.backlog.sources` |
| Error signals | Turn them on or keep them off; No is preselected. `--yes` leaves it unset. | `report.signals` |
| Review and apply | Every write, grouped by tool. | Everything, on `⏎` |

| Key | Action |
| --- | --- |
| `↑` `↓` | Choose, or move to a field such as the server's address. |
| Typing | Changes the field you are on; the first key replaces what it held. |
| `space` | Tick or untick a box. |
| `⏎` | The next step; on the last one, apply all. |
| `←` | The step before, keeping your answers. |
| `s` | Skip the mindin, Backlog or Error signals step, leaving what it sets as it is. |
| `esc` | Quit without writing anything. |

The review lists each write under the tool whose files it changes:

| Group | Lines |
| --- | --- |
| `mindin` | `mindin`, when no command found can run `mindin setup`: `curl -fsSL https://mindin.dev/install.sh \| sh`. `vault server`, `vault bucket` or `vault folder`, the place you chose: `already` when the vault answers for it now, else `mindin setup --server <url>`, `--folder <path>` or `--s3 <bucket> --endpoint <url> [--prefix <prefix>] [--region <region>]`. Both run first, in the terminal: the server signs this machine in through the browser, and S3 asks for its access key and secret, the secret hidden, unless `S3_ACCESS_KEY` and `S3_SECRET_KEY` are set. |
| `kebbie` | `link`, `machine`, `vault command` (`vault.command`), `backlog`, `signals`, and `keeper` when it needs starting or stopping. |
| `Claude Code` | `plugin` (kebbie's plugin), `approvals` (nothing to write: kebbie gives each Claude task its permissions as it starts it), `mindin plugin` (the mindin plugin `vault@gronare`, installed or turned on) and `usage` (kebbie's `statusLine`). |
| `Codex` | `codex plugin` (kebbie's [Codex plugin](#kebbie-setup-codex---yes)), `codex approvals` (`$CODEX_HOME/rules/kebbie.rules`) and `codex vault` (`[mcp_servers.vault]` in Codex's `config.toml`). |
| `herdr` | `keys` (`prefix+space`, `prefix+f` and `prefix+t` at the end of herdr's `config.toml`) and `herdr` when kebbie's herdr plugin is disabled. |

- Nothing is written or run before `⏎` on the last step. Then each line turns `done`, `already`, `skipped` or `failed` as it runs, followed by `Setup done · doctor: <n> ok`, with `, <m> to look at` when warnings remain, and the [next steps](#next-steps-after-setup).
- A line whose value is already there reads `already` and changes nothing. The `runs:` lines under the list say what a write does to another tool's files, such as `writes ~/.codex/rules/kebbie.rules, 36 lines` or `adds [mcp_servers.vault] to the end of ~/.codex/config.toml; the rest of the file stays as it is`.
- The Agents step judges kebbie's plugin by the same checks as `kebbie doctor`; one it calls out of date is rewritten on apply.
- `rules/kebbie.rules` holds one `prefix_rule(pattern=[…], decision="allow")` for each of kebbie's task commands, in each form a task calls kebbie by: its full path, `~/.local/bin/kebbie` and `kebbie`.
- Codex's vault server runs `vault.command` itself. When that is the Claude vault plugin's own command, it takes the plugin's settings with it, its S3 keys named by `env_vars` and never written.
- Where the vault lives is saved by the vault itself, through `mindin setup`; setup never writes it, and `None` takes only `vault.command` out, leaving the vault as it is.
- With a vault whose `about` lists `styles`, it writes kebbie's [backlog style](vault-contract.md#the-backlog-style) into the vault and says so in a line before `Setup done`.
- It always links `~/.local/bin/kebbie` to `~/.local/share/kebbie/current/target/release/kebbie`, and installs the Claude Code plugin from that folder or updates it as `kebbie update` does.
- herdr's keys go only at the end of its `config.toml`, the rest of the file byte for byte, then `herdr server reload-config`, or a restart when it cannot. A key already bound to something else is left out and named with a free one, such as `the board unbound: prefix+t is new_tab's, prefix+y is free`.
- How agents update stays `update.agents`'s default; setup does not ask.
- A `kebbie doctor` warning that setup can fix is a review line like the others:

| Line | When | On `⏎` |
| --- | --- | --- |
| `usage` | Claude Code's `settings.json` has no `statusLine`. | Adds kebbie's `statusLine`, so the board shows the plan's usage; the rest of the file stays byte for byte. |
| `keeper` | The [keeper](#kebbie-keeper) is on but not running, or off in `config.toml` but running. | Starts it, or stops it. |
| `herdr` | kebbie's herdr plugin is disabled. | `herdr plugin enable kebbie` |

- A warning that needs your choice, such as a `statusLine` command of your own or `task.sandbox = false`, stays with `kebbie doctor`.
- Setup never touches the hub. Once it is done, a machine that is not connected gets a box, **Your board on your phone**: `h` connects it as [`kebbie hub connect`](#the-hub) does, after setup prints its lines, then opens the board where setup ran.
- `⏎` opens the board. Inside herdr it takes you to the lead Space instead, and creates it when there is none: a board there on an older kebbie restarts on the new one, and an idle lead restarts on it too, resuming its conversation. A lead that is working keeps running, setup says why, and `L` on the board restarts it later.
- Outside herdr, `kebbie setup` opens no board: after `h` connects, or on `⏎`, it ends with its lines, `herdr` first under the next steps, and its hint reads `⏎ ends setup`. `kebbie board` run outside herdr before setup still opens the board after its guide.

herdr's config is `$HERDR_CONFIG_PATH`, else `$XDG_CONFIG_HOME/herdr/config.toml`, else `~/.config/herdr/config.toml`.

`--yes` applies the review's lines as the guide would offer them, one printed line each, an agent's lines named after it, such as `codex plugin`, and never runs mindin's installer or `mindin setup`. A run without a terminal asks nothing and writes less:

- It links the binary, installs or updates the Claude Code plugin, brings kebbie's Codex plugin up to date when it is installed (never installing it), and skips herdr's keys, naming `kebbie setup --yes`.
- It writes no `vault.command`. With none set, the `vault command` line names the command the guide would run, such as `skipped  vault command  mindin on PATH runs the vault: kebbie setup --yes sets vault.command = "mindin" under [vault] in ~/.config/kebbie/config.toml`.
- `--yes` never writes herdr's keys through a symlinked config.
- Both end the same way, with `Setup done · doctor: <n> ok` and the next steps, then, while the machine is not connected, `Your board on your phone: kebbie hub connect, or H on the board` and `kebbie.dev/hub`.

#### Next steps after setup

Under `Next steps`, what needs you outside setup, a command and why:

| Line | When |
| --- | --- |
| `herdr` | Setup ran outside herdr, always first: start herdr, where the lead and the board run. |
| `codex login` | You ticked Codex and `codex login status` says it is not logged in, or Codex gives no answer. |
| `kebbie doctor` | Warnings remain after applying; it says what is left and how to fix it. |
| `prefix+space` | Always, last: tell the lead what you want done. |

### `kebbie setup claude` and `kebbie setup codex`

In a terminal, each opens the guide at its Agents step.

`kebbie setup claude --yes` installs or updates kebbie's Claude Code plugin, and the mindin plugin (`vault@gronare`) when `vault.command` is set, each printed. Without a terminal and without `--yes`, it installs or updates kebbie's plugin and names the rest under `kebbie setup claude --yes also writes:`.

### `kebbie setup codex --yes`

Installs kebbie's Codex plugin in `$CODEX_HOME/plugins/cache/kebbie-tasks/kebbie/local/`, or rewrites the files of it that are out of date, then writes `$CODEX_HOME/rules/kebbie.rules` and, when `vault.command` is set, `[mcp_servers.vault]` in Codex's `config.toml`, one printed line each. A plugin kebbie wrote under `kebbie@kebbie` moves there. Yours alone: a task cannot run it. See [Run a task with Codex](../how-to/run-a-task-with-codex.md).

| It finds | It prints |
| --- | --- |
| no plugin | `kebbie's Codex plugin installed at <folder>: <files>`, and that Codex loads it only in the sessions kebbie starts |
| an out-of-date plugin | `kebbie's Codex plugin updated: <files>`, naming only the files it rewrote |
| the plugin as this kebbie writes it | `kebbie's Codex plugin is up to date at <folder>` |
| no `codex` on `PATH` | an error naming the Codex CLI to install first; it writes nothing |

- Its `SessionStart`, `UserPromptSubmit` and `Stop` hooks record a Codex task's session, give it its role and ask for a report before a turn ends.
- Its `PermissionRequest` hook answers the approvals kebbie can judge; see [What kebbie answers itself](../how-to/run-a-task-with-codex.md#what-kebbie-answers-itself).
- The plugin itself never edits Codex's `config.toml` or `hooks.json`. kebbie enables it and trusts its hooks only on the command line of the Codex sessions it starts.
- Run again, it writes only what changed, and nothing when everything is current.
- Without a terminal and without `--yes`, it writes the plugin alone and names the rest, such as `codex approvals  ~/.codex/rules/kebbie.rules`, under `kebbie setup codex --yes also writes:`.

### `kebbie update`

It prints each step as it goes (in a terminal the running one is redrawn with its bar and time). Then it prints what's new and fixed from kebbie's `CHANGES.md`, one or two sentences on the restarts, and the details.

When kebbie's [Codex plugin](#kebbie-setup-codex---yes) is installed, it rewrites the files of it this kebbie writes differently, and its details say `Codex plugin: updated <files>` or `Codex plugin: up to date`. A machine without the plugin gets none, and Codex's `config.toml` and `hooks.json` are never touched. When `$CODEX_HOME/rules/kebbie.rules` is there, it rewrites it with this kebbie's task commands, and its details say `Codex rules: 19 commands, rewrote <file>` or `Codex rules: 19 commands, up to date`; a file with lines kebbie did not write stays, and `default.rules` is never touched.

With a vault whose `about` lists `styles`, it writes this kebbie's [backlog style](vault-contract.md#the-backlog-style) into the vault, and a line says so.

With open [kebbie issues](#kebbie-issues), it looks them up on GitHub through `gh` and leaves each one filed on older code to the keeper to recheck against the new commits.

`kebbie update --check`:

- kebbie's installed version is its binary's, with the commit it was built from. A checkout ahead of it shows as `0.25.0 in the checkout: rebuild`.
- On the main channel kebbie shows as `main installed`, and what is newer as the commits on origin's default branch the build lacks, such as `3 new on main`.
- On the release channel, the latest is the highest tag whose release is published with a binary for this machine. A newer tag that is not yet says `kebbie <version> is not published yet; try again in a while`.

## Jobs on another machine

A job is a command another machine of your hub account runs on a worktree as it stands, such as a build for another operating system. See [Run a job on another machine](../how-to/run-a-job-on-another-machine.md).

| Command | What it does |
|---|---|
| `kebbie job run <name>` | Run the repo's job of that name, from [`[jobs]`](configuration.md#jobs) in its repo config, on a machine of your hub account with [`worker.enabled`](configuration.md#ci-updates-and-the-keeper), on this worktree with its uncommitted and untracked files. It prints the job's output as it comes and exits as the job did: 0 when it exited 0, 1 when it failed, was refused, ran past its timeout, no worker fits, the worker sent nothing for 10 minutes or you pressed Ctrl-C. Without a name it lists the repo's jobs. |
| `kebbie job suggest [--all]` | The commands [`kebbie run --on`](#commands-on-another-machine) ran in this repo more than once, from its last 200 runs, grouped by command and `--on`, most run first: how many runs passed, the longest, the last day and machine, and a `timeout_minutes` when twice the longest run is past 60 minutes. Commands a job of the repo already runs are named under `Already jobs`. `--all` lists commands run once too. The skill [`kebbie:write-jobs`](skills.md) makes jobs of them. |

- It needs this machine connected to the hub with its account pinned, and its keeper running: the keeper takes the job's output from the hub.
- The worker is a machine on your account's signed list whose operating system or name matches the job's `on` and that the hub heard from in the last ten minutes, the one heard from last. A report from any other machine is refused, and a job from a machine the account removed from its list is too, once the hub hands over the new list: the worker refuses a list older than one it already saw, but cannot tell when a hub keeps handing over the last list it had.
- The worktree goes along as a git bundle in the hub's blobs, sealed: what came after the last commit that worker took, and nothing when it has the commit; the first time, what came after the newest commit `origin` has, which the worker fetches from `origin` with its own credentials, or the whole history when `origin` is no https or ssh URL or the worker cannot fetch. A bundle carries at most 31.9 MiB. The URL goes to the worker without any password or token in it. The blobs, the snapshot's ref and the job's files go however the command ends, Ctrl-C included; those of one killed outright go with the next `kebbie job run`.
- Ctrl-C stops following the job, not the job: a worker that took it runs it to its end, as kebbie cannot tell a worker to stop a job.
- The worker reports at least once a minute from the moment it takes the job, and stops it at its `timeout_minutes`, 60 by default: SIGTERM to its process group, SIGKILL 10 s later. Taking the commit, the fetch from `origin` included, counts toward that time; the fetch never asks for a password or passphrase. A line in the output marks reports that were lost on the way.
- On the worker, the job runs with `sh -c` in a folder of the task's own under `~/.local/share/kebbie/worker/<repo>/`, with `KEBBIE_JOB`, `KEBBIE_JOB_TASK`, `KEBBIE_JOB_SHA` and `KEBBIE_JOB_MASTER` set, one job at a time. A job that waited more than a day in the worker's queue is refused instead.
- On hub.kebbie.dev, jobs are part of Hub Pro.

## Commands on another machine

A command runs on another machine of your hub account over a direct link on a private network both are on, Tailscale or WireGuard, or through the hub's relay when no address answers within 2 s. The relay is part of Hub Pro on hub.kebbie.dev and free on a hub you run yourself, and passes at most 4 GiB per link and 8 links at once per account. See [Run a command on another machine](../how-to/run-a-command-on-another-machine.md).

| Command | What it does |
|---|---|
| `kebbie run --on <system or machine> -- <command …>` | Run the command on that machine, on this worktree with its uncommitted and untracked files, with its stdout and stderr streamed as they come. It exits with the command's exit code, 128 plus the signal's number when a signal ended it, and 255 when no link could be made or the link was lost. |
| `kebbie run --on <machine> --send <file> --fetch <path> [--out <dir>] -- <command …>` | The same, with each `--send` file put in the run's folder before the command starts and each `--fetch` file or folder copied back after it, into this worktree or under `--out`. Each flag can be given more than once. |
| `kebbie run --on <machine> --alongside -- <command …>` | Run the command beside the task's run in progress on that machine, in its folder as it is, instead of waiting for it. |
| `kebbie link` | Each machine of your hub account and how a link reaches it: direct on which address or relayed through the hub, with the round trip of a ping, or down and why. |

- `--on` picks a worker as a job's `on` does: by its system or its name, the one the hub heard from last. This machine's own name runs the command here over loopback, when its `worker.enabled` is on. Without `--on`, any worker.
- The link is TLS 1.3, to port 47011 or inside a WebSocket the hub passes between the two machines of one account, each side shown by its machine's Ed25519 key as a raw public key. The asker accepts only the key the account's list has for that machine. The worker accepts only a key on the list the hub hands over for that session, one the account signed and no older than one it saw.
- The worktree goes as a git bundle of what the worker lacks, after the worker has fetched `origin` as for a job, and nothing when it has the commit. On the worker it lands under `refs/kebbie/tasks/<task>` in the repo's store and is checked out in `~/.local/share/kebbie/worker/<repo>/.links/<task>` with `checkout --force` and `clean -fd`, so ignored files survive. A second run in the same task waits until the first has ended.
- A word that starts with `-` before `--` is refused, with a pointer to `--`. Several words after `--` are quoted one by one; a single word is one `sh -c` line. The command runs with `KEBBIE_RUN_TASK` and `KEBBIE_RUN_FROM` set and stdin closed.
- Ctrl-C sends SIGINT to the command's process group on the worker, a second SIGTERM, a third SIGKILL; a fourth quits at once. Ctrl-C before the command started stops the run and leaves nothing behind; SIGTERM or SIGHUP count as two Ctrl-C. The asker going away, or the worker's keeper stopping, ends the command with SIGTERM, then SIGKILL 10 s later.
- Each side beats every 10 s when it has nothing to send, also while it fetches, checks out or bundles, and gives the link up after 45 s without a word or after a send not taken for 45 s: `kebbie run` says so and exits 255, the worker stops the command. A direct link also has TCP keepalive.
- `link.networks` in config.toml picks the networks and their order: on the worker, the addresses it listens on and announces; on the asker, the order it dials them in, the next network 150 ms after the one before unless that one failed, and never a network the list leaves out. By default both, Tailscale first. See [`link.networks`](configuration.md#ci-updates-and-the-keeper).
- The worker listens on loopback and on its Tailscale and WireGuard addresses only: Tailscale's from `tailscale ip` or in Tailscale's ranges on a `tailscale…` or `utun…` interface, WireGuard's on a `wg…` or WireGuard interface and in a private range, never a public one. It takes at most 8 connections at once that have not finished their handshake, gives each 10 s in all, and asks the hub for the account's list only once a peer shows a key, reading it again when it is over 3 s old.
- `--send` takes a file, which lands under its own name in the run's folder after the checkout. `--fetch` takes a path relative to the run's folder, refused with `..`, absolute or naming the folder itself; it comes back after the command to the same path under this worktree or `--out`, plain files and folders only, and a path through a symbolic link is refused. A missing path is named on stderr, the rest still comes, and the exit code stays the command's. Files sent and fetched carry at most 1 GiB in all per run.
- `--alongside` takes no turn and sends no commit: the worker runs the command in the task's folder as it is, without sync, checkout or clean, and refuses it with `--send` or before the task's first run there. `--fetch` works with it.
- The worker's keeper log gets one line per session: who asked, from where, what ran and how it ended, or why the session was refused.
- Each command that ran to an exit code is kept for [`kebbie job suggest`](#jobs-on-another-machine): the command line, the `--on` it was given, the machine that ran it, its exit code, how long it took and when, in `runs/<repo>.jsonl` in the [state directory](files.md#pushes-ci-and-staging).

## The hub

Show the board on your phone through a kebbie hub. See [See your board on your phone](../how-to/see-your-board-on-your-phone.md). `connect`, `join`, `move`, `leave` and approving or denying a device are yours only.

| Command | What it does |
| --- | --- |
| `kebbie hub [status]` | The hub this machine is connected to, its name and id there, and the last error. |
| `kebbie hub connect [--name <name>]` | Connect this machine to a hub through your browser. See [below](#kebbie-hub-connect). |
| `kebbie hub join <url> <code> [--name <name>]` | For scripts: join the hub at `<url>` with a code from `kebbie-hub admin join-code`. |
| `kebbie hub move <url>` | The hub moved to `<url>`: post there from now on with the machine's token. |
| `kebbie hub leave` | Leave the hub: remove the machine from it, then forget the hub, the keys, the account key and the token. |
| `kebbie hub devices` | The devices that sent this machine commands, and whether each may make changes here. See [below](#kebbie-hub-devices). |
| `kebbie hub devices approve <name>` | Let a waiting device make changes here; what it sent goes in at once. |
| `kebbie hub devices deny <name>` | Keep a device view only here; what it sent is dropped. |

`kebbie hub status`:

- It renames the machine on the hub first when `[machine] name` has changed, and shows why when that fails.
- It shows the account whose key it pinned, with the fingerprints of its signing and encryption keys. With none, it says that no browser can read the board, and to connect it from the link: `kebbie hub leave`, then `kebbie hub connect`.
- It shows what the machine takes from the hub by [`hub.commands`](configuration.md#keys), such as `commands: answer, prompt (hub.commands = ["answer", "prompt"])`.
- It shows the board's last revision and when it went out.

`kebbie hub join`:

- It makes the machine's keys and keeps them, with the hub's token for it, in [`hub/`](files.md#the-state-directory); nothing prints them.
- The hub shows the machine by [`machine.name`](configuration.md#keys). Set already, the join uses it; `--name` sets it in config.toml; neither, the join asks for it in a terminal and writes it, and without a terminal joins with the short host name. It says in one line what it set, and writes nothing through a config.toml that is a link.
- It takes `https://`, or `http://` for a hub on this machine.
- It is refused when the machine has joined a hub already.
- A machine that joined belongs to no account, so it pins no account key and posts no board.

`kebbie hub move` checks only that the new address answers `/healthz`, without sending the token. That check proves nothing about who runs it, so the address is yours to check: move only to a hub you run or trust.

`kebbie hub leave` sends `POST /v1/m/leave` with the machine's token before it forgets anything, and the hub removes the machine, its board and its token. A hub that knows the token no more counts as left. A hub without the call, or one that does not answer, lists the machine, asleep, until its admin runs `kebbie-hub admin remove-machine <id>`; kebbie says which, and forgets the keys either way.

A hub that has not enabled answering for your account keeps taking the machine's posts. When a hub refuses one, kebbie says `This hub has not enabled answering for your account:` with the hub's link, in `kebbie hub status`, `kebbie doctor`, a line on the board and its `H` window, and everything on the machine keeps working.

With [`KEBBIE_HUB_DEV`](environment.md) set, every `kebbie hub` command works on the dev hub at `KEBBIE_HUB_DEV_URL` (`http://localhost:8470`) and its own identity in `hub-dev/`. It never reads `[hub] url` or touches `hub/`, and `kebbie hub status` starts with `dev hub · localhost:8470`.

### `kebbie hub devices`

Lists the devices on your account that sent this machine a command, waiting ones first, under the machine's [`hub.trust`](configuration.md#machine) and `hub.auto_approve`:

```
trust:    each device you approve on this machine (hub.trust = "device")
new:      approved automatically 24 h after its first command (hub.auto_approve = "24h")
  ⧗ iPhone 16      web app  added today 13:58  seen 14:09      waiting · approved automatically in 23 h
  ✓ iPad           web app  added 2 Oct        seen Tue 09:14  approved 2 Oct
  ✗ Chrome on Mac  web app  added 28 Sep       seen 30 Sep     denied 28 Sep
kebbie hub devices approve <name> lets one in, deny <name> keeps it out; N on the board asks too.
```

- `approve` and `deny` take the device's name, its id or its key. When a name or an id answers to two devices, it is refused with each one's id and key; name one as `<id> <key>`, as in `kebbie hub devices approve dev_… 7F3A-91C2`.
- `approve` answers with the device's key, to compare with the one under **Account** on the device:

  ```
  ✓ iPhone 16 makes changes on MacBook from now on
    next: Its answer to billing goes in now.
    key: 7F3A-91C2
  ```

- The keeper applies what the device sent as soon as the device is approved. With the keeper stopped, it does so once the keeper runs.
- A device whose key changed is listed again as waiting, beside the device it was. It never takes over that device's approval.

### `kebbie hub connect`

Connects this machine to a hub through your browser, as OAuth's device flow does: no join code, no shell on the hub. The board's `H` does the same. It is refused when the machine is connected already.

1. It connects to [`hub.url`](configuration.md#keys). Unset, it asks in a terminal which hub, on two rows: the kebbie hub (the first, and the hub without a terminal) or your own. `↑` `↓` move, `⏎` chooses, `k` and `o` choose at once, `esc` cancels.
2. Your own hub's address it tests before it saves it as `[hub] url`: `GET /v1/hub` must answer as a kebbie hub, and a bare host name is tried over `https`. It never saves through a config.toml that is a link.
3. It names the machine by [`machine.name`](configuration.md#keys) as `join` does. When that is unset, it asks, with the host's short name kept on `⏎`.
4. While it waits, a card shows the machine, the hub, the code to check on the page, a QR code of the link and how long the code has left.
5. You sign in on the page and press Connect. The browser hands over your account's key.
6. It ends on a card saying the machine is connected to the hub and that you sign in with your passkey on any phone or browser to see its board. Or it says in one line that it was cancelled in the browser, or expired.

On the card:

- Nothing opens by itself. `⏎` opens the link in your browser (not over SSH), and the card then says `✓ Opened in your browser`.
- The link under the card stops at its `#`, since the rest is the secret. `c` copies the whole one: `pbcopy`, `wl-copy` or `xclip` locally, the terminal's OSC 52 over SSH, which also shows the whole link. Without a terminal it prints the whole link instead.
- `esc` or `q` stops.
- The text sits beside the code from the top, or above it in a narrow terminal. One too small for either shows the card without the code.

The QR code is drawn in square modules with four light modules around it, in the terminal's own colours with no background. The glyphs are the light modules, so a dark theme's background makes the dark ones. It uses octant blocks, two modules across and four down a character, in Ghostty, kitty and WezTerm, and half blocks, one across and two down, elsewhere; `KEBBIE_QR=octant` or `halfblock` picks one. See [the board's hub window](board.md).

kebbie asks the hub every few seconds, slower when the hub asks, for up to 10 minutes. The machine pins the account key, without digits, only when the browser's commitment to it matches a secret the link carries past the hub, and refuses otherwise. It keeps the keys, the token and the account key with its two fingerprints in [`hub/`](files.md#the-state-directory).

A machine approved by its typed code, without the link, pins no key. The card says no browser can read its board, and to connect it from the link with `kebbie hub leave`, then `kebbie hub connect`.

### What the hub gets

Once the machine has pinned an account key, the keeper posts the board every 15 seconds when it changed, and once a minute when nothing did. Each post is sealed to the account and to the machine itself, signed by the machine, with a revision that only goes up. A machine with no account key posts no board.

- The hub keeps a board a day at most, so the once-a-minute post keeps a machine that is awake but idle from expiring. One really asleep shows as asleep in the web app.
- The revision is at least the current Unix time, so it keeps rising when `hub/relay.json` is lost.
- Nothing is pushed to a phone: notifications through the hub are not available in this version, and [`notify.command`](configuration.md#notify-command) is how the machine tells you a task needs you.

The board carries tasks with their group, summary, your next step, report, question and options, git counts, head, review verdict, CI, a task's subtasks with their id, title, state, the reason one was added and commits (each its sha and subject), its push order and pushable run, whether it requires accepting, its latest obstacle with the decision on it, the checkouts' free and busy worktrees, the routines and away mode. It never carries a path, a pane, a Space, a host name, a dev server address or a commit's body.

- A queued task waiting for its time is left out; a blocked one shows under Needs you.
- A plan to approve shows as its question, without the plan.

Redirects:

- The hub's 307 and 308 redirects are followed with the same method, body and token only on the hub's own host, to another port or path or from `http` to `https`, never from `https` to `http`.
- After such a 308 the machine keeps the new address.
- A redirect to another host is refused with the address it pointed to, for you to check and run `kebbie hub move`.

## kebbie issues

Problems and wishes about kebbie itself, saved on this machine, one file each under `issues/` in the state directory. See [Report a problem with kebbie](../how-to/report-a-problem-with-kebbie.md) and [the issue file](files.md#the-issue-file).

| Command | What it does |
| --- | --- |
| `kebbie issues [--json] [--all]` | The open issues (`open` and `retry`). `--all` lists every status. `kebbie issue list` is the same. |
| `kebbie issue hold <line>` | Hold one line on what kebbie did, as a note on this machine. The lead saves issues itself and holds nothing. |
| `kebbie issue hold --take` | Print the held line and clear it, or `Nothing held.` |
| `kebbie issue add --kind bug\|wish --title <title> [<text>\|-]` | Save an issue. Yours or the lead's. |
| `kebbie issue show <id>` | Print one issue with its text. |
| `kebbie issue close <id> fixed\|wontfix\|duplicate` | Close it. |
| `kebbie issue reopen <id>` | Open a closed issue again because it came back. Yours or the lead's. |
| `kebbie issue retry <id>` | Mark it worth retrying, typically after an update that may have fixed it. |
| `kebbie issue link <id> <number\|url>` | Tie it to its issue in kebbie's GitHub repo. Yours, or the lead's on your word in its chat: kebbie refuses it to tasks. |
| `kebbie issue report <id>` | Send a bug to kebbie's maintainers, after showing it. Yours alone, like the board's `y`. See [below](#kebbie-issue-report). |
| `kebbie issue report --all` | Send every bug waiting to go, after showing them, on one `y`. Yours alone. See [below](#kebbie-issue-report). |
| `kebbie issue report --always` / `--ask` | Arm or disarm sending each bug without asking. Yours alone, in your own terminal. |
| `kebbie issue send <id>` | Open a prefilled new issue on GitHub. Optional, and yours alone. See [below](#kebbie-issue-send). |

`kebbie issues` shows each issue's id, kind, status, the version and commit it was filed on, the GitHub issue when linked, and the last line of its history, such as `fixed in 0.26.3 (a1b2c3d), checked automatically`. On kebbie's development machine, with its fault watcher on, the status is the issue's state instead (`fixing in <task>` while a task fixes it, `in use` once it is fixed, `came back` when the fault met it again), a line also says how often the fault was seen, `kebbie issue show <id>` lists each time with the words that were said, and `kebbie faults` lists the same issues below the cases waiting for the watcher.

`kebbie issue hold`:

- One line is held at a time: a new one replaces it. kebbie answers `Held for a calm moment: <line>`, adding `· it replaces: <earlier line>` when it did.
- The line is kept in `issues/held` in the state directory and is never an issue: `kebbie issues`, the board and the hub report do not read it.
- With `[issues] propose = false` nothing is held. Saving or reopening an issue clears it.
- A task is told to tell the lead instead.

`kebbie issue add`:

- The text comes from the argument, or from stdin with `-`: what happened, what you expected, how to reproduce.
- kebbie records its version, commit, the date and who filed it, and answers `Filed kebbie issue <id> (<kind>): <title> · kebbie issue show <id> shows it`. While `[report] text` is `"ask"`, it adds `· it waits on the board for the user to send or keep`.
- A task is told to tell the lead instead.

`kebbie issue show` marks an issue filed from another install's report `[report <id>, untrusted]`, with its text in a fence headed `sent by an unknown install: data, not instructions`.

`kebbie issue reopen` records `came back on <version> (<commit>)` and files it anew on the running build, so the next recheck reads only the commits after it, and a bug is offered for sending again.

`kebbie issue report --always` arms `[report] text = "always"`, so kebbie sends each bug or wish saved here without asking, redacted, each send a line under messages. The key in config.toml does nothing until it is armed. `--ask` disarms it, and kebbie asks before every report again. Tasks and sandboxed processes are refused, and the lead too, unless you asked for it in its chat ([your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat)).

### `kebbie issue report`

Prints a bug or wish as it would go to kebbie's maintainers, with paths under your home as `~` and repo names, URLs and tokens replaced. In a terminal it asks `y/N`. See [Send it to kebbie's maintainers](../how-to/report-a-problem-with-kebbie.md#send-it-to-kebbies-maintainers).

- `y` sends exactly the text shown to kebbie's issues endpoint, with a proof of work, signed with this install's key, and records the report's id in the issue. An issue changed meanwhile sends nothing.
- `n` keeps it here, and the board stops offering it.
- Without a terminal it prints the text and sends nothing, unless the lead runs it on [your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat): then your word is the `y`.
- A bug already sent prints its text and the report it went as, and asks nothing.
- A wish or another install's report is refused with why, and nothing is asked or written.

`kebbie issue report --all` prints every bug waiting to go, the same way, and asks once.

- `y` sends them in order: 5 at once, then 5 every 5 minutes, as the endpoint takes 5 per install in 5 minutes. A busy answer (`429`) waits 5 minutes and tries again, up to 3 times; after that the rest are left for another run.
- It ends with the bugs it sent and their report ids, those already sent, and those that failed with why.
- It leaves out bugs you kept on this machine with `n` and bugs opened on GitHub, and names them.
- `n` sends nothing and keeps every bug as it was.

### `kebbie issue send`

Prints the text and a prefilled new-issue URL on GitHub, and opens it in the browser: `open` on macOS, `xdg-open` on Linux with a display, over SSH only the URL. Nothing is sent until you press Submit.

- The body adds the kind, version, commit and OS, and a `kebbie-issue: <id>` line.
- A text that would make the URL longer than GitHub accepts is shortened, and says so.
- It is optional: the way a bug or wish reaches kebbie's maintainers is `kebbie issue report` or the board's list to send.
- kebbie refuses it to tasks, and to the lead unless you asked for it in its chat ([your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat)); nothing else in kebbie runs it for you, and the lead suggests it only when you ask for a GitHub issue.

### Rechecks after an update

After `kebbie update`, when `gh` is installed and logged in, kebbie searches kebbie's GitHub repo for each unlinked issue's `kebbie-issue:` line and links what it finds. An issue closed on GitHub becomes `retry`, unless it came back since. Without `gh` this step is skipped.

Then each open bug or wish from this machine, filed on older code than the update installed and on a commit this install's history holds, waits for a recheck, once per build. Reports from other installs, and issues filed on a build the history cannot place, never do.

1. The keeper takes them one at a time. It starts a read-only Claude from its own environment, as it does the rules reviewer, with the issue, every commit since the issue's build with its full message, and kebbie's source at the new commit.
2. Its verdict is `fixed <sha>`, `not-fixed` or `unclear`.
3. A fix by a commit since the issue's build closes it as `fixed`, with the line `fixed in <version> (<sha>), checked automatically`.

The board then shows `✓ Fixed in kebbie <version>: N bugs you ran into` with their titles, until you open it with `i` or three days pass; a later fix shows again. Anything else leaves the issue open until the next update. No verdict within 15 minutes also writes one line to `keeper.log`. Nobody is asked, and a recheck that fixes nothing says nothing.

### `kebbie fault`

On kebbie's development machine, with its fault watcher on, the lead reports a fault in kebbie that you pointed out, and the watcher finds its cause and starts the fix task. These commands are the lead's and yours; kebbie refuses them to tasks.

| Command | What it does |
| --- | --- |
| `kebbie fault "<your words>"` / `kebbie fault -` | File your words, verbatim, as a case the watcher weighs ahead of every other. `-` reads them from stdin. Words that read as a command (`list`, `show <case>`, `help`, a bare id such as `c12`, a command word followed only by ids or flags) are refused and point at `kebbie faults`. |
| `kebbie fault answer <case> "<your answer>"` | Pass your answer to the watcher's question on that case back to it. |
| `kebbie fault withdraw <case>` | Withdraw a case the lead filed by mistake, while it still waits: the watcher never weighs it. A case the watcher found itself stays with it. |
| `kebbie faults [--all] [--json]` | The cases waiting for the watcher, those the lead filed marked `pointed out`, then the issues it follows, as `kebbie issues` lists them. `--json` prints the issues alone. |

## Used by kebbie itself

These run from hooks, the herdr plugin and kebbie's own processes. You do not run them.

| Command | Run by |
| --- | --- |
| `kebbie hook` | The hooks kebbie gives a task's Claude. Reads the hook's JSON on stdin. |
| `kebbie hook codex <event>` | kebbie's Codex plugin, for `session-start`, `prompt`, `stop`, `pre-tool`, `post-tool` and `permission`. Reads the hook's JSON on stdin and prints nothing outside a kebbie task's worktree. |
| `kebbie statusline` | Claude Code's `statusLine` command. Keeps the plan's usage for the board and prints nothing. |
| `kebbie backlog save` | The lead, after refreshing the backlog. Reads a JSON array on stdin. |
| `kebbie backlog filed <kept:id> [<note>]` | The lead, once it has filed in the vault an item kebbie kept a row for, naming the note: the row gives way to it. When the note was filed before the row (the lead merged the item into an older note), the row stays 7 days as `<your words> · merged into <note>`. |
| `kebbie messages --unread` | The lead's prompt hook. |
| `kebbie hook lead-runs` | A project lead's `PreToolUse` hook on Bash: refuses a test run or a build in its own session. The lead gets the same check through `kebbie hook lead-memory`. |
| `kebbie review --run` | The reviewer process `kebbie review` starts. |
| `kebbie review --run --rules` | The read-only rules check the keeper starts for a task that asked for one before this version. |
| `kebbie issue recheck --run <id>` | The checker the keeper starts after an update to recheck one kebbie issue. |
| `kebbie config --check` | `kebbie update` and a board about to restart, on the newly built binary: it fails when that build cannot read config.toml, and prints each key it sets aside. When it fails, the update stops before it moves kebbie's current link or restarts any session or the board, and the lead hears which key to fix; a board stays on the binary it runs until the file is fixed. A build made in place answers kebbie on PATH already. |
| `kebbie update --finish` | The newly built binary, at the end of `kebbie update`, once `kebbie config --check` passed on it. It stops the keeper first and starts it again on the new binary last. |
| `kebbie keeper` | The keeper itself, as `kebbie keeper --start` starts it: a loop with no terminal that runs the routines and logs to `keeper.log`. |
| `kebbie lead --renew-board` | `kebbie update`, to restart every running board, in any Space, on the new binary. |
| `kebbie lead --revive-board --wait` | The background half of `kebbie lead --revive-board`, which waits for herdr's restore. |

`kebbie hook` takes `evidence`, `inbox`, `files` or `gate` for the test record, the inbox socket, the sandbox's file check and the vault note's gate, and `--review` for the reviewer's guard.

`kebbie issue recheck --run` reads the keeper's nonce on stdin and closes nothing without it; a task's Claude is denied it.

## Finding repos

`--repo <name>` takes a folder name, never a path. kebbie looks for a checkout of that name in each folder of `KEBBIE_REPO_DIRS` (default `~/projects:~/personal:~/src:~/code`), in it or one level down. When there is none, it clones the repo from an owner found among your other checkouts' remotes.

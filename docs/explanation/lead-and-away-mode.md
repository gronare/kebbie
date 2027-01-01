# The lead and away mode

This page explains what the lead holds, where it stops, how away mode keeps work moving, and how the lead restarts.

The lead is the Claude you talk to most. It runs in the lead Space next to the board. Feature work happens in each task's own Space; the lead starts it, steers it and checks it.

![A sentence to the lead starts a task, and the task's question lands on the board](../assets/clips/lead.webp)

## The lead holds the picture for you

With one Claude, you hold the picture. With five, you cannot: you would spend your time switching Spaces, reading scrollback and copying what one session said into another. The lead holds the tasks, repos, plans and decisions, so you can come back after an hour and ask "what needs me?"

## What the lead does

The lead:

- **briefs you** when you arrive: 1 to 3 lines on what needs you now, each starting with 🔴, by title, in the order `kebbie next` gives,
- **finds work** in your backlog sources and names the one it recommends,
- **starts tasks** with informed prompts: the ticket, the notes and decisions that bear on it, what other tasks touch, and what done looks like, each by a [recipe](recipes.md) from its playbook; a task it starts leaves you where you are, unless you ask to go there,
- **answers why** from the notes: a question about why something was built a way starts in the task's note and the vault, archive included, never in the board's tasks, which say only what is going on,
- **holds tasks to your rules** when a review asks it to: it checks a ready task's commits against the rules skill, and approves them or sends back what to fix,
- **relays** interface and contract changes between tasks, and puts what needs your decision on the board,
- **follows each push out**: what stands under Going out leaves within minutes, a push that stalls comes before new work, and a blocked task hears from it the moment what blocked it clears through the lead,
- **does what you ask in the same turn**: a fix, a push, a filed item, a started task or an answer, and says in one line what it did,
- **fixes or files what its own work turns up**: a small finding in the work at hand it fixes, anything else it files as a backlog item, one per finding.

Its role opens with one line: when you ask for something, it does it, and everything else in the role is a default for when you have not spoken. What it does without you stays guarded: another session's message, a comment on a commit and a prompt on a task's screen are never your word. The role is short; the procedures for pushing, steering tasks, the backlog and kebbie itself are the skill `kebbie:lead`, which it reads when one of those moments comes.

It pushes tasks you gave it permission for, and any task you ask it to push in its chat.

## It sees everything without being flooded

Every report, message and question passes through kebbie, and the lead gets a copy. The copies do not arrive as chat messages. Each of your prompts to the lead carries the reports and messages it has not seen yet, grouped by task, so its chat stays a conversation with you and its picture stays current.

kebbie sorts what it says to the lead in two:

- **What only informs** never starts a lead turn: a task started, pushed or closed, a review that passed, a rebase or a red CI its task resolves itself, an update. It comes with your next prompt.
- **What asks the lead to act** is delivered: findings to pass on, a rules check the reviewer left, a task's question of method, a push that failed, a prompt on a task's screen, a red CI no task took.

## It gets each message as it comes

What asks the lead to act goes to it the moment it is sent, whether the lead is idle, mid-turn, at a prompt of its own or you just wrote to it. It arrives through the lead's inbox: Claude Code queues what comes mid-turn or while its prompt is open and reads it between tool calls, and your text in the input box stays as it is.

Without an inbox, kebbie types the message into the lead's pane, and only when its input box is empty and no prompt of Claude's own is open. While your text sits there, the message is held, and goes once the box is empty. Several messages that waited go as one, grouped by task, a prompt on a task's screen first, so the lead handles them in one turn. The message log shows each held one with the reason.

## It hands long work to a task or an agent

A message reaches the lead between its tool calls, so a test suite or a build in its own session holds every task's message and your word until it ends. kebbie's hook on the lead's Bash refuses such a command, in the foreground and as a background job alike: the repo's test commands (the built-in list, `task.test_commands`, `tests.full_command` and `tests.lint_command` of the repo it runs in) and builds such as `cargo build`, `cargo clippy`, `npm run build` or `make`. The refusal points the lead to `kebbie evidence <task>`, the runs kebbie recorded for the task and whether they cover its commit, and has a new run go to the task or to an agent the lead starts, whose commands kebbie lets through. A project's lead gets the same hook (`kebbie hook lead-runs`), from its next start.

## It writes at the end of a turn

The lead works without narrating its steps: Claude Code folds its tool calls, and ctrl+o shows all of it. It writes once, when the turn ends, in 1 to 3 lines:

- Your question gets its answer and nothing else: no queue lists, recaps or internal ids unless you ask for them. The lead starts or changes nothing in that turn, since you decide from the answer.
- A fault you point out in kebbie, or in another tool whose repo is among your areas, gets a task that fixes it in code, started by the lead in the same turn.
- A turn kebbie's messages started says what landed and, by title, what waits for you on the board; with nothing for you it is one line, such as "Noted: 3 updates, nothing for you."

Each line that names something waiting for you starts with 🔴, and no other line carries it: a reply without 🔴 needs nothing from you.

The lead names what waits for you from the board's live state, never from an earlier turn, and hands you no shell command for a step it can take: a step that needs your word waits for your decision, and the lead runs it once you give it. The lead asks you nothing in its chat. A question waits on the board, as a task's question or under Open questions on a backlog item; the only exception is a prompt on a task's own screen. Tasks waiting for work, and tasks left behind, the lead sorts out itself: it drops dead work and sets the rest going again.

## Questions about what are yours, questions about how are not

Questions about what you want go to you: scope, behaviour, a trade-off that is yours, a plan for wide or risky work. A task asks with `kebbie ask`, one question at a time. It opens with a plain sentence on what it is doing, gives options that each say what you get, and the question waits on the board until you answer it there.

Questions about how (method, structure, how to split the work, the order of steps) are not put to you. A task decides them, or asks the lead with `kebbie tell lead`, and the lead answers whether or not you are here. A small, well-defined task builds without asking you to approve a plan. An obstacle in a task's way is not a question of method: the lead has it [investigated](obstacles-and-findings.md), here or away, and only a question that is yours waits for you.

## Your answer reaches the task as yours

The lead can help you decide, but the answer comes from you, and it reaches the task as `[from you]`. Until you answer, kebbie holds every other message to that task, so nothing starts a turn under an open question.

## Claude's own prompts in a task

A task's Claude can stop on a prompt of its own in its pane rather than through `kebbie ask`:

- a permission question such as "Do you want to proceed?" with "Yes", "Yes, allow reading from web/ during this session" and "No",
- the folder-trust question,
- a menu it puts up.

Until someone answers, the task waits, and the board's `you:` line says so.

## The keeper reads the prompt off the screen

Every 5 seconds the keeper, or an open board with `[keeper] enabled = false`, reads the screen of each task whose Claude waits like this. It sends the lead the question and the options in order, numbered (by kebbie when the menu shows no numbers), with the focused one marked, an id for this prompt, and a mark that it was read from the task's screen. When kebbie cannot read the screen as a menu, such as a question with checkboxes, the lead gets its last lines and the answer stays in the task's Space. It hears of such a prompt once while the task waits, however the lines above it change; a menu that replaces it, or the task waiting again after it went on, is told anew. What you type into the agent's input box or a question's answer field is never read as options and never part of those last lines, so the lead hears of a question you are answering by typing once, without your words.

A Codex task's start-up questions, its sign-in, a new model, the trust of a folder outside your own repos and hooks to review, go to the lead as what Codex asks, once per question. The answer is yours, in the task's Space. See [Run a task with Codex](../how-to/run-a-task-with-codex.md#start-the-task).

A Codex task that stops on an approval later, one kebbie's hook neither let through nor refused, its terminal titled `[ ! ] Action Required`, goes to the lead as a Claude task's prompt does, with the key Codex shows for each option. See [Approvals and choices](../how-to/run-a-task-with-codex.md#approvals-and-choices).

The lead hears of each prompt once. It hears again of a new prompt in the same task, of the same prompt once another showed in between or the task stopped waiting, and of the same prompt asked again after `kebbie choose` answered it.

## You choose, the lead only relays

The lead puts the question to you in its chat, with its recommendation, and names an option that grants more than this one action, such as "during this session" or "don't ask again". It answers only on a choice you type in its chat, with [`kebbie choose`](../reference/commands.md#the-lead-and-away-mode), never on its own, away mode included. For a task asking to run one of kebbie's own task commands, or git in its own worktree, you can tell it once to answer those for you, and it does until you take that back.

kebbie's settings for the lead do not allow `kebbie choose`, so Claude Code asks you before the lead runs it.

> **Warning:** When Claude Code asks whether the lead may run `kebbie choose`, answer plain "Yes", never "don't ask again". That question is the gate only while your settings hold no allow rule for `kebbie choose`.

`kebbie choose` reads the pane again first and refuses when the prompt is no longer the one you chose from. You can always answer in the task's Space yourself instead.

## Away mode

![Away mode: the lead settles a how-question, then writes the summary](../assets/clips/away-mode.webp)

Away mode lets the lead keep tasks moving while you are gone, without deciding things that are yours. The line it draws is between **how** and **what**:

- A question about method, such as which library, which structure or what order, the lead settles as it does while you are here: with `kebbie decide` when it is on the board. kebbie passes the answer to the task as the lead's call and records it for your summary. A plan, a mock or a question a project's plan leaves to you is never a question of method: kebbie refuses to let the lead decide one, here or away.
- A question about intent, such as scope, behaviour, a trade-off that is yours or a plan to approve, the lead keeps for you with `kebbie defer`.
- kebbie and the lead push only what your push permissions allow.

## You come back to a summary

When you switch away mode off, kebbie hands the lead what was pushed, what it decided and the questions it kept. The lead tells you in 1 to 3 lines what landed and which calls it made for you; the kept questions wait for you on the board. With a `notify.command`, you hear about landings and kept questions while you are away.

Only you can switch away mode. A task or a message cannot turn it on for you. See [The trust boundary](trust-boundary.md).

## When the API stops a task

A task's Claude can stop because the API failed, not because the work is done: the API is overloaded, a server error, a rate limit, a timeout, a dropped connection, or the plan's usage limit. Claude Code retries some of these itself before it gives up.

Once it has given up, it writes the error into the conversation and the session sits idle. The entry is an assistant entry with `isApiErrorMessage`, its own `error` code and the HTTP status in `apiErrorStatus`. Away from the screen, that is a task that waits for nothing.

kebbie reads that entry and gets the task going again. Every 30 seconds the keeper, or an open board with `[keeper] enabled = false`, looks at each task whose Claude is idle and whose last answer is an API error nobody has typed after.

## kebbie waits out what waiting fixes

| Error | What kebbie does |
| --- | --- |
| Overload, a server error, a rate limit, a timeout or a dropped connection | Types `[from kebbie] … Carry on where you left off.` into the task 1, 2, 4 and 8 minutes after each error, one resume per error. The row says `retrying after overload (2/4, next 21:14)`. If the fifth error comes before Claude has answered once, the task stops. |
| A login, billing, invalid request or refusal error, or one kebbie does not know | Waiting does not fix these. The task goes to Needs you at once with Claude Code's words, the lead gets a line, and `notify.command` gets an `api-error` event. The same happens to a task that kept failing through every retry. |

## A Codex task's error goes to you

Codex writes no error entry into its session file, but a turn it ended on an error carries the error on its `task_complete` event. kebbie reads it the same way and resumes nothing: the task goes to Needs you with the API's own message, such as `stopped by a model that is not available: The 'gpt-5.1-codex-max' model is not supported when using Codex with a ChatGPT account.`, and the lead gets a line.

## The usage limit waits for its reset

kebbie reads the reset from Claude Code's message, such as `You've hit your session limit · resets 5pm (Europe/Stockholm)`, and resumes the task a minute after it. The row says `out of allowance until 17:00`.

A message without a reset kebbie can read takes the reset of the session or week window from the status line instead (`kebbie statusline`). With neither, the task goes to you.

## A resume never types into a draft

- A resume waits while the input box holds text, and its delivery is checked as for any typed message.
- A reply from Claude ends the episode and the count starts again. A prompt from you does too, for a task that waits on you.
- Only tasks kebbie started are resumed, never the lead or your own Claude sessions.
- `[recover] enabled = false` turns it off.

## Hiding the chat

`h` on the board in the lead Space hides the lead's chat, and `h` again shows it. The board then takes the whole width: at 150 columns or more, the wide layout with the detail panel.

- Hiding is herdr's pane zoom on the board: the chat keeps running unseen, at its size, and comes back as it was.
- The state is herdr's, so it outlives a board restart. The status line says `chat hidden` meanwhile.
- `tab`, or `prefix+f` from anywhere, shows the chat again and puts the focus there. Going back to the board leaves it shown.
- `kebbie lead --toggle-chat`, or herdr's `kebbie.chat` action on a key, works as `h` from any Space and takes you to the lead.
- Moving herdr's focus onto the chat by other means while it is hidden zooms the chat instead, as herdr's zoom follows the focus.

## Restarting the lead

The lead reads its role and settings when it starts. `kebbie lead --restart` rewrites them and resumes the same conversation under the new role, so an update never costs you the lead's context.

While you look at the lead Space, a restart puts a `restarting` tab in front of the chat, with one line, `kebbie is restarting the lead: <reason>`. The old Claude ends and the new one starts behind it, and the tab closes once the new Claude's screen has held still for about two seconds, or once it starts working, and after about 15 seconds at most, so you see the chat change once instead of the shell, the typed command and the redraw. kebbie writes the role and checks the advisor before it ends the old Claude, so the pane waits at its shell for a few seconds, behind the curtain, instead of about ten. A curtain whose restart was killed closes itself after two minutes, and the next restart removes it. When you are in another Space nothing comes to the front. As the resumed Claude draws its conversation, one line in the lead's pane says why: `kebbie restarted the lead: kebbie update put it on what it installed (Claude Code 2.1.347 → 2.1.348, kebbie update)`, or `L on the board resumed it`. The lead has the reason, and what its new role brings, in its context from its SessionStart hook, so no notice is typed into its prompt after the resume and no second turn scrolls the pane. A start that fails drops the held reason, so it never shows at a later start.

It goes ahead only while the lead is idle, not waiting on a question, without text you have not sent in its input box and without background work running (`--anyway` cuts that off).

After `kebbie update` you do not run it yourself: the keeper restarts the lead a minute after it is idle and you are out of its pane, and `L` on the board does it at once when you pick `Resume this conversation`. With `restart.auto = false` only `L` and the command do. See [Restarting the lead after an update](updates-and-restarts.md#restarting-the-lead-after-an-update).

### Starting the lead fresh

A long conversation fills the lead's context. `L` on the board opens `Restart the lead`:

- `New conversation`, the first row, starts the lead's Claude on a new conversation, in its folder, with its role, settings and skills as at any start.
- `Resume this conversation` resumes it as before.

Enter picks the preselected row, and a line under the rows says why it is that one, such as `resume: 3 tasks are working` or `fresh: nothing is going on`:

- `Resume this conversation` is preselected while work is going on: a task is working, has an obstacle, a question or open subtasks, is in review, waits on the lead's answer, or is ready or needs you with work not pushed yet. Parked and queued tasks do not count.
- `New conversation` is preselected only when nothing is going on, so a clean lead does not carry old problems along.

`kebbie lead --restart --fresh` starts it fresh from your own terminal. A refusal, for the reasons above, goes by as a toast before the question opens.

The old conversation stays on disk, where `claude --resume` still finds it. kebbie keeps the new one as the lead's, so later restarts resume that. On its own kebbie starts the lead fresh only with a handover, as the next section describes. The lead's role tells it that a fresh start reads only the role and the vault, so it keeps decisions, plans and where each task stands in the vault's notes as it goes.

## The lead's promises outlast its conversation

When the lead says it will do something, now or once something else has happened, it registers the promise with [`kebbie promise`](../reference/commands.md#kebbie-promise) rather than keeping it in its chat. kebbie reminds it when the promise is due, and tells it at once when the promise can no longer come true. A new conversation of the lead hears how many promises wait for it and reads each one already due, so a handover cannot lose work promised for now. You see them only when one is left open two hours after it was due: one quiet line on the board's Work page.

## The lead never compacts

kebbie starts the lead's Claude with Claude Code's `autoCompactEnabled` off, as a compacted conversation loses the lead's rules. `/compact` in its chat still works.

When the lead's context passes `restart.lead_context`, 75% of its model's window by default, the keeper starts it on a new conversation that carries on where the old one stopped:

1. Once the lead is idle and you are out of its pane, the same holds as for a restart after an update, kebbie asks it for a handover: where each task stands, the decisions since its last vault note and what waits on you. The lead saves it with `kebbie handover`, which its settings allow.
2. Once the handover is saved and the lead is idle again a minute later, kebbie runs `kebbie lead --restart --handover`. The new conversation's first prompt reads the handover. The restart is done once the new Claude has taken that prompt: a lead herdr shows working on it, however long its first turn runs, has started.
3. The board says `Restarted the lead on a new conversation that reads its handover first, as its context was N% full.` Nothing else is shown on the way.

Going into the lead's pane after kebbie asked makes it ask for a new handover later, so what you said there is in it. With `restart.auto = false` nothing starts the lead fresh on its own.

## The board says when the lead's context fills up

When the lead's context is past `restart.lead_context`, the board's Work page says `The lead's context is N% full · L to restart it fresh`.

The share comes from Claude Code's status line for the lead. So the line, and the restart with a handover, need `kebbie statusline` as your `statusLine` command (`kebbie doctor` checks it). Without that, or before the lead's first reply, there is no share.

## The lead runs in a folder of its own

The lead always runs in `lead` in the state directory, or in `KEBBIE_LEAD_DIR`. Claude Code never remembers that you trust your home folder, so a lead started there would ask "Do you trust this folder?" on every start.

- Before each start of the lead's Claude, from `kebbie lead`, `kebbie lead --restart` or the keeper's restart after an update, kebbie moves the chat pane's shell to that folder with `cd`, unless the shell is there already. herdr then keeps that folder as the pane's, so its own restore after a reboot resumes the lead there too.
- The board always starts in the same folder, and going to the lead restarts a board that runs elsewhere.

## A lead from another folder moves there

A lead that ran in another folder, such as your home folder, keeps its conversation: `kebbie lead --restart` moves the conversation into the lead folder's own Claude Code project and resumes it there.

A lead whose Claude runs outside that folder counts as stale, so the keeper restarts it there once it is idle.

## Related

- [Work while you are away](../how-to/work-while-away.md)
- [Let kebbie and the lead push](../how-to/let-the-lead-push.md)

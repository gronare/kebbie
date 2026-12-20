# Skills

The skills the Claude Code plugin `kebbie@kebbie` ships, and the hooks kebbie gives a task. You run the skills marked with a slash command; kebbie or Claude runs the rest.

| Skill | Run by | What it does |
| --- | --- | --- |
| `kebbie:set-up-worktree` | A task's Claude before it builds or runs code, or `/kebbie:set-up-worktree` | Makes the worktree runnable without touching the main checkout. The default `worktree.setup_skill`. |
| `kebbie:work-rules` | A task's Claude when it commits, the reviewer, the lead, `tidy` | Commit rules. The default `task.rules_skill`. |
| `kebbie:review` | The reviewer started by `kebbie review` | Reviews a task's branch independently and gives a verdict with located findings. |
| `kebbie:keep-docs` | A task's Claude in a repo with `docs.required`, or when a review finding ends `(keep-docs)` | Updates the README and `docs/` in the same task as the change. |
| `kebbie:configure` | Claude, when you ask it to configure kebbie | Changes a setting in config.toml or a repo config, sets a machine up, or adopts a team's linked setup, and checks each change with `kebbie doctor`. |
| `kebbie:lead` | The lead, when a moment its role names arrives | The lead's procedures, a page each: pushing and following a push, steering tasks (queueing, rules checks, review findings, obstacles, leftover work), a task's own prompt, the backlog and ideas, and kebbie itself (faults, issues, routines, the phone, away mode). The role keeps who the lead is, your word and its guards, and its voice. |
| `kebbie:playbook` | The lead, when it plans or starts a task; a task's Claude, when it meets an obstacle, revises its plan or writes its card | The recipes for how a task gets done: when each applies, its phases and where you are needed. The lead names one with `kebbie start --recipe`. Its pages hold what happens on the way: [obstacles](../explanation/obstacles-and-findings.md), plan revisions, a mock and its review, probes and the dev server, and the sign-off card. |
| `kebbie:investigate` | kebbie's investigator, which the keeper starts on an obstacle or a review finding about scope or intent | Decides what happens to it in line with the task's goal: a workaround, a preparatory subtask, a task of its own first, or a question to you. |
| `kebbie:using-kebbie` | Claude, the lead and tasks, when you ask about kebbie itself | Answers a question about kebbie from kebbie's own docs first, and cites the page the answer came from. |
| `kebbie:write-backlog-item` | The lead, kebbie's writer, and a task's Claude filing what it noticed | Searches for the item first and adds to it when it is filed already; otherwise writes it out while it is filed, by the backlog style `kebbie backlog template` prints. See [Fill the backlog](../how-to/fill-the-backlog.md#what-a-written-out-item-holds). |
| `kebbie:write-question` | A task's Claude, the lead and the investigator, when they ask you something | The question first, at most three plain sentences of context, and two to four options that each say what you get. |
| `kebbie:write-push-summary` | A task's Claude, when it writes its sign-off card | The card's short headline, and a first Built line saying what changes for you when you push it and what proves it. |
| `kebbie:write-decision-line` | A task's Claude, when it writes the card's Decisions | Each decision as one line: the choice as you meet it, its reason in one clause, and who took it. |
| `kebbie:write-plan-brief` | A task's Claude, and the lead, when it asks you to approve a plan | Writes the plan's brief for you in the vault's language: one sentence on what you approve, a few on the situation the plan deals with, then only the parts the plan has: what you get, what it costs, what is left out and why, and what is already decided. `kebbie ask --plan` refuses a plan without one. |
| `kebbie:write-jobs` | The lead, once you said yes on the board to making jobs of the `kebbie run --on` commands a task ran more than once, or when you ask | Proposes the commands [`kebbie job suggest`](commands.md#jobs-on-another-machine) lists as named [jobs](configuration.md#jobs), writes them into the repo config, and runs each once with `kebbie job run`. |
| `kebbie:propose-change` | The lead, when kebbie cost something; a task's Claude, to tell the lead | Saves what kebbie cost as a [kebbie issue](commands.md#kebbie-issues), with no question to you. |
| `kebbie:review-split` | `/kebbie:review-split [base or what to review]` | Opens the [review split](review-split.md). |
| `kebbie:history-split` | `/kebbie:history-split` | Opens `tig` in a split next to the pane. |
| `kebbie:move-to-worktree` | `/kebbie:move-to-worktree <task name>` | Moves this session's work in progress out of the main checkout into its own worktree and Space, and continues there. |
| `kebbie:expose-dev-servers` | `/kebbie:expose-dev-servers` | On a remote Linux machine you reach over ssh, serves each worktree's dev server through Caddy at its own host, so it opens in your laptop's browser. |
| `kebbie:make-worktree-safe` | `/kebbie:make-worktree-safe` | Audits a repo for what breaks across worktrees and, on your yes, drafts `bin/setup-worktree` and the fixes in a worktree for you to review. |

`kebbie:set-up-worktree` sets up dependencies, the gitignored inputs the main checkout has, its own databases and a free port, then runs one check that tests run.

`kebbie:work-rules`:

- Its rules: history cut for its reader, as a judgment rather than a count: each commit one whole change (its code, test and docs) that stands on its own, green and safe to deploy alone; a preparatory commit (a move, a rename, an extraction) first only where it is worth reading apart, the change itself after it and a risky step (a data migration, a merge of identities, a deletion) last and alone; with subtasks on, subtasks plan the parts you accept and the commits follow the change; a subject and a body that says why, staging by explicit file list, the push left to you.
- Its page `CUT.md` holds a checklist for planning the cut before any code, one for judging a finished branch commit by commit and as a whole (commits that fragment one change, a later commit reworking an earlier one, one file touched again for one purpose), the techniques that keep a commit safe (preparatory refactoring, parallel change, dark launches and flags) and a worked example.
- The task checks its own branch by it before it reports ready.
- The reviewer runs it in `kebbie review`. The lead runs it when a review asks it to check the rules.


`kebbie:keep-docs` finds what a change alters for the user and places each item on its page by Diátaxis (reference, how-to, explanation, tutorial).

`kebbie:using-kebbie` answers how to set something up, what a command, key or config does, or how a feature works. It reads [`kebbie docs <words>`](commands.md#setup-and-maintenance), the pages it names and `kebbie help`.

`kebbie:propose-change`:

- Unless `[issues] propose = false` keeps the lead to your own requests, it saves what kebbie cost by itself, with a text about kebbie alone, and reopens a closed one that came back instead of filing it again.
- It asks you nothing about it: what it saved waits in the board's bugs to send.
- A fault you point out in kebbie, when kebbie's repo is among your areas, becomes a task that fixes it instead.
- It never sends one anywhere or opens a GitHub issue for it. A bug or wish reaches kebbie's maintainers through the hub report you approve (the list to send on the board, or `kebbie issue report`). `kebbie issue send` is yours to run, suggested only when you ask for a GitHub issue.

`kebbie:expose-dev-servers`:

1. Turns on `worktree.dev_route` per repo, on your yes.
2. Installs Caddy.
3. Writes `kebbie routes` to `/etc/caddy/kebbie.caddy` and reloads it.
4. Says what DNS or the proxy in front must point where.

## The review hook

The plugin's `PreToolUse` hook runs on `Edit`, `Write`, `MultiEdit` and `NotebookEdit`. It opens the review split on a task's first file edit when `auto_open` is on.

## Hooks kebbie gives a task

Each task's Claude starts with settings kebbie writes:

| Hook | Runs | For |
| --- | --- | --- |
| `SessionStart` | `kebbie hook inbox <task>` | Recording the session's inbox socket, which kebbie delivers its messages through. |
| `UserPromptSubmit`, `Stop` | `kebbie hook` | Delivering held messages and collecting the task's report at the end of a turn. |
| `PreToolUse` on `Edit`, `Write`, `MultiEdit`, `NotebookEdit` | `kebbie hook files <task> …` | With the sandbox on only: keeping Claude's file tools to the task's worktrees and temp folder. |
| `PostToolUse`, `PostToolUseFailure` on `Bash` | `kebbie hook evidence <task>` | Recording the task's test runs for [`kebbie evidence`](commands.md#kebbie-evidence-name---json). It speaks to Claude only about a test run it could not record. |

The same settings deny `git push`, every kebbie command that is yours alone or the lead's (such as `kebbie push`, `approve`, `try`, `away`, `decide` and `issue send`), and herdr's commands that type into another pane.

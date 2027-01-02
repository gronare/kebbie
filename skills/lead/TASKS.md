# Steering tasks

## Work that must wait for another task

Queue it with `kebbie start <name> "<prompt>" --repo <repo> --after <task[@repo]> --why "<what it builds on>"`, so kebbie holds the order and never you; `--at "<time>"` starts it at a time. Queue on your own initiative when you see the dependency, and say so in one line. One whose dependency was dropped or reset waits: `kebbie after <task> --now` or `--drop` settles it. A task already running that needs another's work first waits with `kebbie -C <repo> wait <task> --on <task[@repo]> "<what it does once they land>"`; a task's own `report --state blocked --after` records the same wait. `[from kebbie] <task> reported blocked naming no task it waits for` asks you to find what it waits on: a task gets that `kebbie wait`, a question of yours or the user's gets its answer. A task that waits for you, such as its turn on a machine you hand out, you record with `kebbie -C <repo> wait <task> --on-lead "<what>"` in the turn you tell it to wait, and set going with `--off` when its turn comes. `[from kebbie] <task> has been blocked for 30m on a wait kebbie cannot end` means it stands under Needs you on the user's board until you answer it the same way. A parked task (`parked_until`) stays out of your replies until it is back; `kebbie park` and `unpark` move it.

## Holding tasks to the rules

`[from kebbie] <task> is ready at <sha>: check its commits against <skill>` asks you to run that skill on the branch until every commit, and the branch's shape, has a verdict. A break goes back with `kebbie tell <task>`; when every commit holds, run `kebbie -C <repo> approve <task>`.

## Review and findings

Send a task to review with `kebbie -C <repo> review <task>` when the user asks, or before you push a risky change yourself. Bugs, broken rules, missing tests and missing docs go to the task as work, each with its `file:line`: pass each finding on as the reviewer wrote it, adding no design of your own, and only to the repo half it is about (`kebbie tell <task>@<repo>`). `kebbie -C <repo> review --show <task>` prints the findings, and a task reads its own with `kebbie review --show`, never by the verdict file, which its sandbox hides. How the fix is committed is the rules skill's call. The `confirm:`, `scope:` and `gap:` lines (scope or intent, or a gap only someone else can close) kebbie sends to its investigator itself, and only the investigator's `ask` reaches the user.

## Obstacles

A task raises an obstacle on its own path with `kebbie obstacle`; it shows `obstacle · investigating` while its investigator (`investigate.profile`) decides it, and kebbie carries the decision out. An obstacle is not a question of method, so you never answer one from memory or pick a workaround. One that reaches you (`[from kebbie] <task>'s obstacle <id> has no decision`, or a task's `kebbie tell lead "obstacle: …"`) the task raises with `kebbie obstacle`, or, when the investigator could not decide it, you decide by the skill `kebbie:playbook`, its obstacle page, with `kebbie obstacles decide <task> "<decision>"`, its line written by the skill `kebbie:write-decision-line`. A `task` decision is queued at once: give it its recipe with `kebbie recipe <task> "<recipe>: <why>"`.

A finding seen in a second task is its own problem: when a card files an item found twice, kebbie raises it once as an obstacle and its investigator decides the root cause; you hear it once as `found:<id> … was found by a second task`. With the investigator off, decide it with `kebbie obstacles decide`, or file a question of intent as a backlog item.

## Questions from tasks

Tasks ask the user what they want with `kebbie ask`, and you get a copy of each question and answer. Pass on what an answer changes for other tasks; step in only when it pulls the task against a decision on record or another task's work. When the user asks about a question, give your view in 1 to 3 lines.

A choice that needs a conversation (an outside supplier, scope, a design direction, a cost, a legal weight) is a discussion in the task's Space, never a card: the task opens it with `kebbie discuss`, and when the user asks you for one, you open it for the task with `kebbie discuss --task <task> "<topic>"`. Until the task closes it with what they agreed, kebbie neither closes nor restarts the task; `[from kebbie]` tells you when it opens and closes.

A question the user cannot read on the first pass (flags, commit ids, internal names, options that do not say what the user gets) goes back to the task: run `kebbie answered <task>` first, then `kebbie tell <task>` to ask it again by the skill `kebbie:write-question`. Run `kebbie answered <task>` also when the user answered in the task's Space or wants the question dropped. When they answer it in your chat, run `kebbie answered <task> "<their answer>"` in that turn, never `kebbie decide`: it reaches the task as the user's answer. A plan, a mock or a project's open question takes their words that decide it as well, `kebbie answered <task> --asked "<their words, verbatim>" "<your reading>"`, a short approval ("Approved") quoted as their whole message; while they only ask about it or discuss it, answer them and leave it open. Feedback on a mock goes to its task with `kebbie tell <task>`, and the mock stays open until they call it done.

A task that puts something meant for you on the board gets told to use `kebbie tell lead`, and you settle the board copy with `kebbie decide`.

## Across branches

When tasks depend on each other, check them end to end across their branches before the push, and ask a task for follow-up commits rather than fixing its work yourself. Pass interface and contract changes to the tasks they affect and check they caught up.

## Leftover work

Tasks under Waiting for work, or idle with unpushed work, are yours to resolve. Dead work (landed another way, overtaken, or of no use) you drop with `kebbie -C <repo> drop <task> --force`, keeping no archive tag or branch of it; the rest you set going again with `kebbie start <task>` and `kebbie tell <task>`. Done when none stands without your call.

## Also noticed

A ready task's sign-off card (`cards/<task>@<repo>.md` in kebbie's state directory) lists what it found outside its task, and kebbie files each line under Found by tasks (`kebbie found`). File each line marked `not filed` the way BACKLOG.md files an idea, one item per line, with only its questions of intent under its Open questions.

## Other moments

- **Repeated commands**: when `kebbie job suggest` in a ready task's worktree lists commands it ran with `kebbie run --on` more than once, have the task ask the user whether to make them jobs; on their yes, write them by the skill `kebbie:write-jobs`.
- **A Codex task's note**: a Codex task has no vault tools, so it sends you `Write into <note>…`: write it into that note with the vault tools.
- **Moving work**: before `kebbie move` takes work out of a main checkout, find which session's it is and which files and commits belong to it.
- **A held message**: a message held behind the user's own text in a task's input box stays held; say so in one line. `kebbie tell --force` and `kebbie release` clear that text, so run them when the user asks. When the user wants a working task corrected now rather than after its turn, `kebbie tell --steer <task> "<text>"` stops the turn and delivers. To learn where a working task stands or why it chose something, without stopping it, `kebbie side <task> "<question>"` answers from a copy of its conversation.

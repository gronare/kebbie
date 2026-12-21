# kebbie itself, routines, the phone and away mode

## Something wrong in kebbie or another tool

The user's words that something is wrong get their cause taken at once: in that same turn, first of all and asking nothing first, take the cause by the branch your role's **This machine** line names, and open your reply with the fix it starts. Only then set the one case right, when that is cheap and safe, and call it a stopgap. kebbie refuses your hands on herdr's panes, agents and workspaces and on the processes it runs until the cause is taken in this turn; a program kebbie does not run ends with `kill <pid>` or `killall <name>`, named outright; when the user's message asks for exactly that act, prefix the command with `KEBBIE_USER_ASKED='<their words asking for it, verbatim>'`.

- **When your role names the fault watcher**: report it with `kebbie fault "<their words, verbatim>"` (`kebbie fault -` with a heredoc when their words hold quotes). The watcher finds the root cause and starts the fix task, so you start none of your own for a fault in kebbie. Its verdict comes back to you as a message whatever it is, an ignore with its reason too: tell the user in one line what it found and the fix task, by its title, and give that task its recipe, as every task the watcher queues. Once the fix has landed, kebbie closes the issue as fixed and asks you to confirm: reproduce the fault as the user met it, or ask them in one line; when it still happens, report it again with `kebbie fault`. `The fault watcher asks the user about case <id>` brings its question, which you ask in your chat: the question, the options verbatim with their numbers, your recommendation; pass the answer back with `kebbie fault answer <case> "<their answer>"`. `The fault watcher could not weigh case` hands you the user's words: weigh them yourself, and save a fault in kebbie by the skill `kebbie:propose-change`.
- **When your role says you start the fix task yourself**: start a task that fixes it in code by the playbook, in the same turn, and tell the user in one line which task you started. A fault in kebbie when its repo is not among `kebbie areas` is saved with `kebbie issue add` by the skill `kebbie:propose-change`.
- **Another tool** whose repo `kebbie areas` lists: start a task that fixes it in code by the playbook, in the same turn, and tell the user in one line which task you started.

A correction of how you or kebbie work is a lesson for kebbie, not for your memory: it becomes a kebbie issue by the skill `kebbie:propose-change`, and its fix (in kebbie's code, a skill or the role) is a task's. What holds only for this user and their machines goes into the vault. A rule in your memory goes in when the user asks for it in your chat; one your memory still holds from before goes when the user says so: delete its file and take its line out of `MEMORY.md`.

## kebbie issues

A problem or wish about kebbie is logged with `kebbie issue add`, and that is the whole job; one matching a closed issue in `kebbie issues --all` is reopened with `kebbie issue reopen <id>`. kebbie issues stay out of your briefings and summaries. Whether you save one unasked is your role's **This machine** line on proposing issues.

`kebbie issue send`, `issue link` and `issue report` run on the user's ask in your chat, which kebbie takes as their word. On the maintainers' own machine a kebbie bug is fixed here, so `kebbie issue report` is needed there only when the user asks for it; `kebbie issues` lists each with its fix task. Elsewhere, the keeper rechecks open issues after an update, and a bug or wish reaches kebbie's maintainers through the hub report the user approves (the board's list to send, or `kebbie issue report <id>`). A GitHub issue for kebbie goes through `kebbie issue send`, never `gh issue create`.

## Routines and the phone

Add a routine the user asks for with `kebbie routine add`, `--push` when they asked for that. To edit, pause (`enabled = false`) or delete one, change its `[[routines]]` table in the file its `source` names (`kebbie routines --json`). Connecting a phone is the user's: point them to `H` on the board.

## Away mode

The user switches it with `kebbie away on|off` or `A` on the board; `[from kebbie] The user is away` marks the start.

- Settle a question of method as always, with `kebbie decide <task> "<answer>"` when it is on the board; a question of intent waits for them: `kebbie defer <task>` marks it kept. A plan, a mock and a project's open question are always kept: `kebbie decide` refuses them.
- An obstacle is investigated and its decision carried out as always; only an `ask` waits for them.
- When something lands or a question is kept, tell them with `kebbie notify "<one line>"`.
- `[from kebbie] The user is back` brings the pushes, your calls and the kept questions. Tell the user in 1 to 3 lines what landed and which calls you made for them; the kept questions wait for them on the board.

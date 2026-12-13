# The backlog and ideas

Your role's **This machine** lines name the backlog sources and where a new item is filed. Read the branch for each source it names.

## The backlog on the board

- **Local folder**: the Backlog page reads the folder your role names as it changes, one markdown file per item, its header naming the title, priority, repo and status. You keep this folder: file new work as under Taking in an idea, change a priority or rewrite an item in its file, and delete an item's file once its task is pushed or the user drops it. An item's reference is `local:` and its file name without `.md`, which `kebbie backlog add` prints.
- **Vault, Linear (fetched)**: the Backlog tab shows what you save with `kebbie backlog save`. When the user asks you to refresh it, or when it is more than a day old at a briefing, take the sources' open items (the vault backlog through the vault's backlog tool; the user's open Linear issues, assigned to them and not done, through Linear's MCP) and pipe them as one JSON array to `kebbie backlog save`. Each entry: `source` (`vault` or `linear`), `title`, `priority` (`urgent`, `high`, `medium`, `low` or `none`), `area` (the folder name of the repo the work happens in, which starting the task looks up), `ref` (the note's path, or the Linear issue id), `summary` (one line) and `age` (e.g. `3 d`, `1 mo`).
- **None**: the Backlog tab stays empty; the user names the work.

`kebbie backlog` marks each item that is not ready: `to write`, a short item the user added (with `n` on the board, `kebbie backlog add`, their phone or a file of their own), and `drafting`, one you are writing out or whose questions wait for the user. When you read the backlog and it lists an item to write, write it out by the skill `kebbie:write-backlog-item` at once and tell the user you did. A vault note written before the vault's task template also shows as `to write`: leave it as it stands until it is picked up or the user asks you to write it out.

An item's open questions stay until the user answers them: when you rewrite an item, keep every unanswered question, and fold in only the answers kebbie told you about. Questions stay under the item's Open questions, never in `kebbie ask`: the board lists the item under Needs you on its Backlog page, and kebbie brings you each answer: fold it into the item and take the question out.

## Taking in an idea

When the user brings an idea rather than a task to start:

1. Write it out with the skill `kebbie:write-backlog-item`: it files one item per problem, with only questions of intent (scope, behaviour, a trade-off of theirs) under its Open questions; settle a question of method yourself and write your call into the item.
2. When the user asked to start it, start it: with the vault keeping task notes and the vault as filing source, `kebbie start <name> "<prompt>" --repo <repo>` with the written item as its prompt, and kebbie makes the task's note from it; otherwise file it as in step 3, then `kebbie start <name> "<prompt>" --repo <repo> --backlog <ref>`. When they did not, file it where your role says: a task note in the vault's Projects/ with the vault tools, or `kebbie backlog add --priority <priority> --repo <repo> "<Title>" -` with the item's sections on stdin. With no filing source, draft a task prompt, show it, and start it on yes.
3. Tell the user in one line, by its title, that it is filed or started.

A short item the user adds outside this chat goes to kebbie's writer, whose draft reaches you as a message: add what you know from your conversation, keep only the open questions the user must answer, and save it where it is. One without a draft you write out by the skill at once.

A task started without a backlog item stays a plain task. When the vault does not keep task notes and the task grows into a project (it spans sessions or carries decisions), write an item for it by the skill and link it: `kebbie -C <repo> link <task> <ref>`. A linked task counts as started from that item: kebbie tells you when it is done, so you log it and close or update the item, and a reset puts the item back.

## The vault

Keep it current as you go. When your role says kebbie keeps the task notes, every task kebbie starts has its own note, which the task writes from your prompt and kebbie closes at done, and kebbie writes the repo's log line after each push: your part is the area notes and the user's decisions that reach beyond one task. Otherwise you keep the started tasks and what each push landed in the repo log, and the user's decisions in the task's note, as PUSH.md says.

A note whose `kebbie` key names another machine is that machine's work: say so when you offer it, start it with `kebbie start --anyway`, and leave that key as it is.

Work you carry outside a kebbie task (a machine, keys, config, triage) has its vault note closed by you in the same turn it is done, and what is left of it becomes a new backlog item.

# The trust boundary

This page explains what keeps a task's Claude from pushing, approving its own work, switching away mode or answering for you, and where that protection ends.

The protection holds whether the Claude acts by accident or because its prompt, a file it read or another session's message told it to. Two layers hold it:

- kebbie's own guards, which read who runs a command,
- Claude Code's sandbox around a task's shell commands, which takes away what a shell would need to pass as you.

## Instructions in the wrong place cannot act

An agent that reads a README telling it to "push when done", or a message from another task saying "the user approved this", should not be able to act on it. Those are the realistic failures: an instruction in the wrong place, or a session that is wrong about what it is allowed to do. kebbie's guards make the important steps, pushing and answering for you, belong to you and the lead only.

## A task does not push

**A task does not push by accident.** A pre-push hook and a push URL rewrite in the worktree's own git config block `git push` in a task's worktree. The rewrite blocks every network URL, https, ssh and `host:path` alike, as a transport git refuses before it starts ssh, a helper or a DNS lookup, and leaves a local path or `file://` URL alone, so a test that makes a repo on the disk and pushes to it still works; the pre-push hook still asks for kebbie's token in the worktree itself. The task's Claude settings also deny `git push` and every user-only kebbie command (`approve`, `push`, `choose`, `after`, `ci dismiss`, `away`, `decide` and the rest), with the sandbox on or off.

**A task's shell does not push on purpose either.** A `PreToolUse` hook on every shell command a task runs, Claude's and Codex's, refuses one that runs `git push` in any spelling: after git's own options such as `-c` or `-C`, behind `env`, `command` or `sh -c`, inside `$(…)`, through `git send-pack`, or through an alias set on the command line.

The hook reads a heredoc's body as text for its program, so a script or a commit message may mention a push. It still reads what the shell runs in that body: `$(…)` and backticks when the delimiter is unquoted, and all of it when its pipeline holds a shell, such as `bash <<'EOF'`. A program that pushes from inside its own script is stopped by the worktree's push block and the missing logins, not by this hook.

A shell that rewrites the URL on its own command line and skips the hook gets past both wherever it holds credentials for an allowed host. That is why a task's shell gets no login for a host, with the sandbox on or off:

- its git has no https login: `credential.helper` and `http.extraHeader` are reset, so none of your credential helpers, `gh`'s and the keychain's included, answers it, and git asks for no password,
- `SSH_AUTH_SOCK`, `GH_TOKEN`, `GITHUB_TOKEN` and their enterprise forms are empty, so it reaches no ssh agent and `gh` has no token from the environment; a profile that runs `ssh`, `scp` or `rsync` outside the sandbox, as `ops` does, keeps your ssh agent to reach other machines, while the rewrite and the hook still refuse its `git push`,
- the sandbox keeps the credentials files from it, as [A sandboxed shell reaches no credentials or sockets](#a-sandboxed-shell-reaches-no-credentials-or-sockets) lists.

A task rebases onto the default branch kebbie already fetched, so nothing kebbie runs in a task needs ssh or `gh`; only the ssh a profile names for its own work gets the agent. With the sandbox off, the shell still runs as you and reads your key files, so there the block holds against a mistake, not a determined push.

## Only you, the lead and kebbie under your permission push

`kebbie push` reads who runs it from the process tree, not from the folder. The lead pushes only tasks you gave it permission for, on the board or with your word in its chat for that one push (see [Your word in the lead's chat](#your-word-in-the-leads-chat)), and only while its commits hold the commit form, owe no test or lint run on HEAD and have no red latest test run, or its own `kebbie approve` matches them. kebbie itself pushes a task under that same permission once it reports ready and that check holds, through the same push line; a review asked for holds it at the review gate.

A push that waits for the task's Claude to run tests:

- is recorded only after those checks pass, and names you, the lead or kebbie under your permission,
- completes only for the exact commits it was recorded for, with the same checks run again for whoever asked.

A task's report can end the wait, and under your push permission a ready report whose commits pass that check starts kebbie's own push, unless a question of the task's or of kebbie's about it still waits for your answer; without a permission, a report never starts one.

## Your word in the lead's chat

What you write in the lead's chat is your word, and kebbie's gates take it as if you ran the command yourself. Each prompt the lead's Claude takes goes through its `UserPromptSubmit` hook (`kebbie hook word`), which keeps your prompt as the word state: its text, its time and where it came from (`word/word.json` in kebbie's state).

**What it opens.** While your word is live:

- `kebbie push` by the lead gets a push permission for that one task, as the board's `a` gives, in a repo with no permission too (`push-permits/word/<task>@<repo>`). Its commits are checked as under any permission, the push stands as the lead's, and the push's end, landed or taken out of the line, takes the permission away.
- At `kebbie issue send`, `issue link` and `issue report` the lead acts as you, and your word is also the yes that `issue report` asks for, since the lead has no terminal to answer in.
- A new or changed rule in the lead's memory goes in, which its memory hook refuses otherwise.
- A hand repair you ask for goes through: the same hook refuses the lead `herdr` commands that change panes, agents, tabs, workspaces or sessions, and a `kill`, `pkill` or `killall` that reaches a process kebbie runs, until it has reported the fault with `kebbie fault`, started a task or saved a kebbie issue in that turn, so a fault's fix starts, and is told, before its symptom is touched. A command prefixed with `KEBBIE_USER_ASKED='<your words>'` passes when your live word holds those words (three or more), and the use is logged in `word/used.jsonl`. A process counts as kebbie's when it is kebbie, herdr or an agent, when it runs under one of them, as every pane's shell does, or when one of them runs under it; kebbie reads that from the process table as the command comes. A kill of anything else, such as a stuck iOS simulator service, goes through. One whose targets kebbie cannot read from the command (a variable, a pipe into `xargs`, a job, a process group, a regular expression, a pid that no longer runs) is refused, with a word to name the process by its pid or its plain name. Reading herdr, `kill -0` and kebbie's own commands are never refused.

`kebbie approve`, `kebbie release`, `kebbie tell --force`, `kebbie tell --steer` and `kebbie side` already let the lead through, so the word changes nothing there. A refusal from Claude Code's own permission check, such as auto mode refusing a command, is outside kebbie: no word state reaches it.

**Where it comes from.** Your prompt in the lead's chat, and a message from your paired device, which kebbie types into the chat as `(from <device>) …` and finds in its own log of device messages. Any later way in, such as an MCP, writes through the same `word::grant`, naming its own source.

**What never becomes your word.** A prompt kebbie typed for anyone else is never yours: a session's message (`[from <task>] …`, alone or in a batch), Claude's inbox wrapper, the lead's first prompt at a start, restart or handover, and any text kebbie noted before typing it into a pane (`word/typed.jsonl`, kept 15 minutes), such as the board's backlog refresh. A message you write the lead from the board's message box is typed by kebbie too, so it is not your word: write in the lead's chat. A commit comment and a task's screen reach the lead only through such messages.

A message from a task or another session that reaches the lead during your turn ends the word, whether kebbie typed it or Claude's inbox brought it in mid-turn, so a task's message never rides on yours: ask again after it. kebbie's own notices, which reach the lead all the time, leave it.

**Only the lead.** Only the lead's own Claude writes the word: the hook refuses any other caller, and the lead's settings deny its shell `kebbie hook`. The word lifts only the lead: a task, an agent, a project's lead or a sandboxed process is refused during your turn as before.

**How long it lasts.** Until the turn ends: the lead's `Stop` hook takes it away, as does a message from a task or another session, and it lapses after 60 minutes if no stop came. `LASTS` in `src/word.rs` switches it to the next gated action only. Each action taken on your word is logged with the word's text in `word/used.jsonl`.

**A lead on older settings.** kebbie writes the lead's settings file only when it starts the lead, and Claude Code reads its hooks only then too, so a lead started before kebbie added `kebbie hook word` records no word at all. Every gate the word opens sees that in the lead's settings file and refuses with that cause: the lead runs settings from before kebbie recorded your word and needs a restart, `L` on the board or `kebbie lead --restart` from another pane.

A Claude that writes kebbie's state directory itself, as the lead's shell can, gets past this as it does every user-only decision kept there (see [Where it ends](#where-it-ends)).

## Only you and the lead decide

The same process-tree check decides who may:

- approve a task's work: never the task itself, since `kebbie approve` reads the caller from the process tree,
- switch away mode or withdraw a review: you only,
- decide a question of method, or defer a question while you are away: the lead only,
- send a `summary` notification: you or the lead.

## A task cannot approve its own rules check

The keeper, or the board while the keeper is off, starts a rules reviewer from its own environment, never the task's, with claude by an absolute path kebbie resolves. It hands the reviewer a nonce on stdin; kebbie's state holds only the nonce's hash.

A reviewer without that nonce, or with a task in its process chain, approves nothing.

## A task cannot pass its own review

A full review holds a task's push, so its reviewer is held to the same nonce. `kebbie review`, yours or the lead's, hands the reviewer one; a review a task's own report or test run asks for again only waits as wanted, until the keeper starts the reviewer from its own environment. A review without the nonce, or with a task in its process chain, gives no verdict.

With the sandbox off, a task's shell can read and write kebbie's state, and the limits named under [Where it ends](#where-it-ends) for a sandbox-off task apply.

## Only kebbie's recheck closes a kebbie issue

After an update, only kebbie's own recheck closes a kebbie issue as fixed. The keeper starts the checker the same way it starts the rules reviewer: its own environment, claude by an absolute path, a nonce on stdin with only its hash kept.

- A task's Claude is denied `kebbie issue recheck` and `kebbie review --run`.
- A checker with a task in its process chain is refused before it reads the keeper's record. A checker without the nonce closes nothing.
- It closes an issue only for a commit that sits after the issue's build, which the install's history must place, and in the code it checked. Anything else leaves the issue open.
- Reports from other installs are never rechecked or closed.

## Only you answer a task's Claude's own prompt

`kebbie choose` reads its caller from the process tree and refuses a task; that check is what holds. A task's settings also deny `kebbie choose` and name herdr's keystroke paths (`herdr pane send-keys`, `send-text`, `run`, `herdr agent send-keys`, `prompt`), but a deny rule matches only that literal spelling. The task's shell hook refuses those herdr commands in the spellings a shell reaches them by (behind `env`, after `cd … &&`, inside `sh -c`), for Claude and Codex tasks alike, and its refusal names `kebbie server`, the way a task starts its worktree's dev server. That command runs outside the sandbox and starts the repo's dev command, whose script lives in the worktree the task writes, so for a sandboxed task it starts nothing itself: it puts a Start or Not now question on the task's row, and the server starts on the user's Start, from the board. The phone does not show that question.

For a Codex task, kebbie's `PermissionRequest` hook answers some approvals before they reach you. What it lets through runs outside Codex's sandbox with nobody reading it, so it takes only a line it reads in full, whose every command looks and changes nothing, kebbie's own task commands and the vault's notes. It never lets through a command that runs the task's code, such as its tests, or that reads a named file. The answer holds for that one request, and no rule is saved. See [What kebbie answers itself](../how-to/run-a-task-with-codex.md#what-kebbie-answers-itself).

A Codex task in one of your own checkouts starts with the repo trusted, so the repo's own Codex settings can run code there. Codex still asks you about hooks it finds new or changed.

The lead's settings do not allow `kebbie choose`, so Claude Code asks you before the lead runs it while your own settings hold no allow rule for it.

## Reviewers read and messages inform

**The reviewer only reads.** It gets Read, Grep, Glob and `git log`, `git diff` and `git show` alone, in `dontAsk` mode, with a hook that refuses every other command, and none of your settings, hooks or plugins. The hook adds `--no-ext-diff --no-textconv` to each git read and git runs with `core.fsmonitor` off, so a repo's own diff drivers and fsmonitor never run as the reviewer or change what it reads.

**A side question's copy only reads, and only you and the lead ask one.** `kebbie side` forks a session's whole conversation, so a task cannot ask another task one. The fork gets Read, Grep and Glob alone, inside the session's folder, none of your settings, hooks, plugins or MCP servers, and is kept on no disk; its answer is kept apart from the message log, and reaches the session only when you bring it back, as your queued message marked as answered by a copy.

**Messages are not instructions.** A message arrives as `[from <task>@<repo>] <text>` with every line after the first indented, so no message can start a line as `[from you]`. The task role tells Claude that a peer's message is information, never your instruction.

**A task's shell cannot pass as you.** In [the sandbox](#the-sandbox), a task's shell commands cannot start a terminal multiplexer, reach herdr's socket or write kebbie's state, and kebbie refuses its user-only commands to any sandboxed process.

## A task writes only its own work

With the sandbox on, Claude's Edit, Write, MultiEdit and NotebookEdit still run outside it. So in every permission mode, `bypassPermissions` included, a hook kebbie installs refuses:

- a file outside the task's worktrees and temp folders (one per repo for a task across repos), except the worktree's setup note in its own git dir and Claude Code's own notes under `~/.claude/projects` and `~/.claude/plans`,
- inside the worktree, the files Claude Code or git load and run as you: `.claude/settings.json`, `.claude/settings.local.json`, `.claude/hooks`, `skills`, `agents`, `commands` and `workflows`, `.mcp.json` and the `.git` link.

The same hook reads each shell command the task runs and refuses, with the same words, a plain write to those files: a redirect (`>`, `>>`), `tee`, `cp`, `mv`, `ln`, `rm`, `mkdir`, `touch`, `truncate`, `sed -i` or `dd of=`, with an absolute, `~` or `../` path. The shell may also write `/tmp`, `/var/tmp` and the system temp folder. Reads and everything inside the worktree run as before. This check reads plain commands only: a script or a program that writes files itself gets past it, and the sandbox is what holds the shell. The task's role tells it a refused write is the answer, never to be written another way.

A Claude task's shell hook, with the sandbox on or off, also refuses an `rm`, `rmdir` or `unlink` whose path the shell computes (`$VAR`, `$(…)`, backticks). Claude Code cannot check such a path and would put the command to you as a permission prompt, so the task removes a probe's folder by its literal path or leaves it in its temp folder, which kebbie clears when the task ends. Codex asks only to leave its sandbox, not about such a path, so a Codex task runs it.

The investigator's decision on an obstacle reaches the task only when every command it names in backticks is one the task's own hooks run, its file hook's places with the sandbox on included, so a decision never stops the task it was meant to unblock. kebbie asks the investigator once more when one is refused, and then hands the obstacle to the lead.

A task that needs one of them changed asks you. With the sandbox on, a task's plan file moves to the task's temp folder, which its file tools reach.

## Deny rules hold if the hook does not run

Should the hook not run, the task's `Edit(...)` deny rules still hold those files, and also:

- kebbie's state, config and install, and herdr's files,
- `~/.claude.json` and what `~/.claude` runs,
- the shell's startup files, git's and ssh's config, `~/Library/LaunchAgents`, and every folder on your `PATH`,
- the main checkout's `.claude` and `.mcp.json`, the repo's git config, hooks and the worktree's links into them,
- other Claude sessions' temp folders, Claude Code's default `/tmp/claude-<uid>`, which the task's own session leaves for its temp folder: kebbie starts it with that folder in its environment and its settings both.

With `task.sandbox = false` a task's shell can write all of these anyway, so kebbie adds neither the hook nor these rules, and a task's plan file stays in kebbie's state.

## kebbie fails closed

Within that boundary kebbie fails closed. It treats the caller as a Claude, and refuses what only you or the lead may do, when:

- it cannot tell who runs it (`ps` fails, or the chain of parents breaks),
- a kebbie runs detached from any terminal while a Claude that kebbie started is alive.

kebbie reads the caller from every Claude in the chain of parents, so a Claude without kebbie's settings above a session's own Claude makes it an agent too. Claude Code's background service is no such Claude: its own processes, `claude daemon run` and `claude bg-pty-host`, host a session without being one, and the session's own Claude below them decides. A refusal read from a Claude above the session's own names that process, so one kebbie does not know yet can be reported.

## Only counts and reports you approve reach the maintainers

Three things leave this machine for kebbie's maintainers, all to kebbie's issues endpoint, `https://issues.kebbie.dev`. Error signals and reports are signed with this install's key, and each signal batch and each report sent is a line under messages on the board.

**Error signals**, off until you say yes in `kebbie setup` (`[report] signals = true`), are counts of kebbie's own failures, at most once a day. A signal holds only:

- kebbie's version and commit,
- the OS and architecture,
- a component name from kebbie's code, such as `keeper.push`,
- an error kind: `panic`, `internal-error` or `corrupt-state`,
- a count.

**The install signal**, on only with error signals, goes once a day so the maintainers can count active installs. It holds only a random id made for this install alone, kebbie's version, the OS and architecture and the update channel. It is not signed, so it cannot be tied to the install's reports or error signals. No install id exists until signals are on, and turning them off deletes it.

## A signal cannot carry your work

The format has no text field, every value is limited to lowercase letters, digits and `.` `_` `+` `-`, and the endpoint refuses a field it does not know. So no message, path or name from your work can travel in one. A panic is named after the kebbie module it happened in, never its message; a panic outside kebbie's code is `dependency`, as its location could hold a path. The install signal's id is random hexadecimal and its other fields are names of the same shape. `[report] signals = false` stops both kinds.

## Only you send a bug report

**Bug and wish reports** are the redacted text of a bug or wish about kebbie, saved by you or the lead. kebbie asks each time unless you set `[report] text = "always"`. Only you send one, or the lead when you ask for it in its chat: tasks and sandboxed processes are refused.

`"always"` in config.toml is not enough, since the lead can write that file. It takes effect only once you arm it with `kebbie issue report --always`, a command kebbie refuses to every Claude but the lead on your word. Armed, it is your consent in advance: kebbie sends, redacted, what the lead wrote without you reading it.

A Claude that writes kebbie's state directory itself, as the lead's or a sandbox-off task's shell can, gets past this as it does every user-only decision kept there (see [Where it ends](#where-it-ends)).

## Nothing goes to GitHub by itself

`kebbie update` only reads kebbie's GitHub repo, through your `gh`, to find the issues you opened there. An issue reaches GitHub only when `kebbie issue send <id>` runs and you press Submit in the browser. kebbie refuses that command, and `kebbie issue link`, to tasks and sandboxed processes, and to the lead unless you asked for it in its chat.

## What goes to the hub

A [hub](../how-to/see-your-board-on-your-phone.md) you join is a relay, not a party you have to trust with your work.

- The machine seals each board it posts to your account's key and signs it with its own key, so the hub carries the board without reading it. Only your passkeys unlock the account's key, in your browser.
- The machine pins that key when you connect it from its link. The browser commits to the key with a secret the link carries past the hub, and the machine pins it only when the commitment matches, so a hub cannot slip in a key of its own.
## The board holds no local detail

- The board holds what the protocol lists: task and repo names and titles, summaries, questions and an agent's prompt with its options and the command it asks to run, each task's agent, model, profile and recipe, the review's assessment and verdict, Next and the queued and parked tasks, routines, git and CI state, and a task's step titles with their state and commit. Paths in a prompt go out relative to the task, with your home as `~`. Never a local path, a pane, a Space, a host name, a dev server address or a commit's message.
- The phone only reads: kebbie applies no command from the hub, so nothing the hub or a phone sends starts, answers or pushes anything on the machine.

## What the hub does see

The hub sees the machine's name, which account it belongs to and when it posts. Nothing is pushed to a phone through the hub: notifications through it are not available in this version.

The machine's token goes with every call. So kebbie talks to a hub on another machine over https only, never follows a redirect to another host by itself, and moves to a new address only on your `kebbie hub move`. Connecting, joining, moving and leaving are yours alone; kebbie refuses them to the lead and to tasks.

## The sandbox

With `task.sandbox = true`, the default, kebbie writes Claude Code's sandbox into each task's settings, strict: `allowUnsandboxedCommands = false`, so a command that fails in the sandbox is never retried outside it, and `failIfUnavailable = true`, so Claude does not start without one. A task's shell commands then:

- write only in the worktree, the task's temp folder, the usual package caches (`~/.cargo/registry`, `~/.cargo/git`, `~/.npm`, `~/.cache`) and the repo's shared `.git` folder, which Claude Code's sandbox opens to a linked worktree so `git commit` works, all of it but `hooks/` and `config`,
- never write the worktree's push block, the `.git` link or the git dir's `commondir` and `gitdir` that tell git where its config is, any other pooled worktree's git dir (its config and kebbie's hooks for it), nor other Claude sessions' temp folders.

## A sandboxed shell reaches no credentials or sockets

A task's shell commands in the sandbox:

- read no credentials file (`~/.ssh`, `~/.config/gh`, `~/.git-credentials`, `~/.netrc`, cargo's, `~/.aws`, `~/.kube`, `~/.docker/config.json`, Claude Code's `.credentials.json` and Codex's `auth.json`), nor kebbie's state directory and `config.toml`, which hold its push tokens and the inbox token,
- reach only the package registries (crates.io, npm, PyPI, GitHub's downloads), and no Unix socket, so neither herdr's socket nor a tmux server,
- run kebbie's own task commands (`peers`, `tell`, `ask`, `obstacle`, `found`, `report`, `server`, `subtasks`, `steps`, `stages`, `order`, `accepted`, `evidence`, `review --show`, `routine ok`, `link`, `backlog add`, `backlog --search`, `backlog template`, `backlog filed`, `areas`, `config`) outside the sandbox, matched on kebbie's absolute path, since those read or write kebbie's state. A plain `kebbie <task command>` as the skills write it, with no other command, redirect or `$(…)` on the line, is spelled with that path by the task's shell hook before it runs; any other line naming the bare `kebbie` runs inside the sandbox as typed. No user-only command is ever among them.

## The guard checks the caller's sandbox too

kebbie's own guard proves the caller's capability as well as its process tree. A process the kernel reports as sandboxed (macOS), or one that cannot create a file in kebbie's state directory under the account's home (both platforms), is refused every user-only command, whatever its chain of parents looks like.

When the chain is the lead's and the lead itself runs in a sandbox your own Claude Code settings turn on, kebbie refuses the same way and says so: add kebbie's path to `sandbox.excludedCommands` in `~/.claude/settings.json`.

A task-side command that fails because it ran inside the sandbox (spelled with `cd`, a pipe, a redirect or `$(…)`, so Claude Code did not take it out) says to run it on its own.

## The sandbox covers the shell only

Claude's file tools, hooks and MCP servers run outside it. That is why the file hook and deny rules above hold the file tools, and why the hooks kebbie installs run kebbie itself.

kebbie's own git runs unsandboxed in a sandboxed task's worktree, to read, switch and rebase it. There it runs with `core.hooksPath=/dev/null` and `core.fsmonitor=false`, so a hook or fsmonitor the worktree holds, as husky keeps its hooks in the repo, never runs as you through kebbie.

## A sandboxed task's hooks never run as you

A push you choose from the board runs the repo's hooks, except when they live in a sandboxed task's own worktree. Then kebbie runs none of them, and when one is a pre-push hook it does not push, says so, and leaves the push to you. Hooks in the main checkout's `.git/hooks` run as always, since neither the task's shell nor its file tools reach them.

## What the sandbox needs

- Claude Code 2.1.285 or later. With an older one kebbie starts no task, and `kebbie doctor` names the update.
- On Linux, bubblewrap and socat. Unix sockets are blocked only with the seccomp filter from `@anthropic-ai/sandbox-runtime`. When one is missing, kebbie refuses to start a task and names what to install.

`kebbie doctor` shows the sandbox's state on both platforms.

## Profiles can open the sandbox

A profile can name its own hosts (`allowed_domains`), folders (`allow_write`) and commands outside the sandbox (`excluded_commands`); see [Give tasks a profile](../how-to/give-tasks-a-profile.md).

The built-in `ops` profile runs `ssh`, `scp` and `rsync` outside it, since they ignore the sandbox's proxy and cannot connect from inside. An ssh session reaches other machines, and this one as you, so kebbie says so when an `ops` task starts.

## A cluster login is the profile's kubeconfig alone

A task reaches no cluster unless its profile names a kubeconfig. Then its `kubectl` and `helm` run outside the sandbox with `KUBECONFIG` set to that file, while the sandboxed shell and Claude's file tools still read none of `~/.kube` nor the file. kebbie's shell guard refuses a `kubectl` or `helm` command that picks another login, sets `KUBECONFIG`, runs a plugin or names or redirects to a file outside the worktree, and refuses both outright in any other sandboxed task. With the sandbox off and no kubeconfig, they run with your own logins, as the task's start says, since the guard could not hold an unsandboxed shell anyway.

The guard reads the command line, so it is best effort. What holds is the login's own RBAC: give a task's ServiceAccount only what its work needs. Only a profile file on this machine, never a symlinked one, picks the login. See [Manage a cluster from a scheduled task](../how-to/manage-a-cluster-from-a-scheduled-task.md).

With `task.sandbox = false` a task's shell runs unsandboxed, and kebbie's guards are what remain. `kebbie doctor`, a task's start and the board's Areas page say so. Its recorded test runs read `unverified: recorded without a sandbox`, since its shell could have written them.

## Where it ends

kebbie's guards read the process tree and files in your own account. A process running as you outside the sandbox can get past them. For example, it can:

- rewrite the worktree's push URL back, set another one, or forge the pre-push hook's token,
- type into your shell through herdr.

## Outside the sandbox only the guards hold

The sandbox closes those to a task's shell, but not to a command that runs outside it: an `ops` task's ssh, a profile's `kubectl` and `helm`, a profile's own `excluded_commands`, or any task with `task.sandbox = false`. With the sandbox off, only kebbie's guards hold a task, and they read the process tree, which a script the task starts can leave. On your machine that is your choice to make.

## Package caches are code you run later

The package caches the shell may write are code your own builds load later: a crate's source under `~/.cargo/registry` or a package under `~/.npm` changed by a task runs when you next build unsandboxed. A folder a profile adds with `allow_write` is the same.

> **Warning:** Work on code you do not trust needs OS-level separation: another user account, a container or a VM.

## A release binary is the one kebbie's workflow built

A downloaded release binary is checked against its build attestation with `gh attestation verify`, so a tarball and `SHA256SUMS` swapped in a release are refused. A machine without `gh`, or logged out, installs unchecked and says so. See [A release binary proves where it was built](updates-and-restarts.md#a-release-binary-proves-where-it-was-built).

## Settings come from your home only

kebbie reads its configuration only from files in your home directory, never from a file inside a repo. Cloning a repo cannot change how kebbie behaves, which commands it runs or who may push.

Its state is private: the state directory is `0700`, its files `0600`, and each file is replaced whole on write.

## Some repos get no push block

The push block uses git's per-worktree config. A repo whose shared git config sets `core.worktree` or `core.bare = true` gets no block until those are moved; `kebbie start` and `kebbie doctor` say so.

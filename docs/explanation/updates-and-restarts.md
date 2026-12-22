# Updates and stale sessions

This page explains how one command updates kebbie, its Claude Code plugin, the vault plugin and its Codex plugin, and how the running Claude sessions and Codex tasks move onto the new code without losing their conversations.

![U on the board: kebbie downloads the release, shows what's new and restarts the idle Claude sessions](../assets/clips/update-and-restarts.webp)

## Every part moves through one link

herdr installs kebbie into a folder of its choosing, and herdr's startup links `~/.local/share/kebbie/current` to it. The binary on your `PATH`, the Claude Code plugin's marketplace and the hooks all point through that link. When `kebbie update` checks out new code there and installs its binary, every part moves together.

herdr installs each update from GitHub into a new folder under its `plugins/github-installations/kebbie-*/` and leaves the one before, a full checkout with its build of some 730 MB. `kebbie update` moves the link to the new folder and then removes the old ones: it keeps the folder in use, the one the link names, the 2 newest before them for a rollback, and any folder a running program was started from or works in, such as a keeper or board still on the old binary, or that a running session's command line, role or settings file names. The keeper's disk round removes those that are left once they go out of use. On macOS, where kebbie cannot see which programs run, it removes none.

## Prebuilt binaries

herdr's install and `kebbie update` both put the binary in place with `scripts/build.sh`, in this order:

1. A `target/release/kebbie` that is newer than every source file is kept.
2. When the checkout is exactly at the `vX.Y.Z` tag of its version and the machine is not on the `main` channel, the script downloads `kebbie-<version>-<target>.tar.gz` from that tag's published GitHub Release, checks it against the release's `SHA256SUMS` and its build attestation, and renames it into place. Releases are built for macOS on Apple silicon and for Linux on x86_64 and arm64 (glibc); an Intel Mac builds kebbie from source, which needs Rust.
3. Otherwise it runs `cargo build --release`.

`kebbie doctor` shows on its `plugin binary` line whether the binary was downloaded, and for which tag, or built. Its `cargo` line says whether this machine needs Rust.

## A release binary proves where it was built

`SHA256SUMS` sits in the same GitHub Release as the tarball, so it proves the download is whole, not that kebbie built it. Each tarball also carries a build attestation: a signature GitHub's release workflow makes for that tarball at that tag, kept in GitHub's attestation store and Sigstore's public log rather than in the release.

With `gh` installed and logged in, the script runs `gh attestation verify` on the tarball after the checksum, pinned to `gronare/kebbie`'s `.github/workflows/release.yml` at the version's tag. A check that fails refuses the binary, builds nothing in its place and says `the release binary of kebbie <version> was not installed because its provenance check failed`, with gh's reason on the line before.

Without `gh`, with a `gh` that has no `attestation` command, or logged out, the binary installs with one warning that its origin was not verified. `kebbie update`, the install script and the `plugin binary` line in `kebbie doctor` say so too. Releases before 0.37.0 have no attestations and install as before.

## A release tag is never built from source

When a release tag's download fails, the script stops with `kebbie <version> is not published yet; try again in a while` and leaves the binary it has, whether `kebbie update` or herdr's own install (`herdr plugin install --ref vX.Y.Z`) ran it. The next run tries the download again.

A release tag with no binary to fetch, on another platform, from an origin that is not on GitHub or without `curl`, stops too and says why. On the release channel `kebbie update` builds nothing at all. Only the `main` channel, `kebbie update --from` and a checkout that is not at a release tag build from source.

## herdr's install reads the channel from the machine config

herdr's install runs the script without kebbie's channel, so the script reads it from the `[update]` table of the machine config: `channel = "main"` on its own line. A dotted `update.channel` key or an inline table is not read there.

## A build checks the Rust toolchain first

With rustup, the first `cargo` installs the version `rust-toolchain.toml` pins.

Without rustup, a `rustc` older than the `rust-version` in `Cargo.toml` stops the build before `cargo` starts, with `Rust 1.89 is too old to build kebbie (it needs 1.90): install rustup, or switch to the release channel`.

## Each machine follows one channel

| Channel | Installs |
| --- | --- |
| `release`, the default | The highest `vX.Y.Z` tag on origin whose GitHub Release is published with a binary for this machine. The install root is checked out detached at that tag. |
| `main` | Origin's default branch, as it is pushed. |

On the release channel, a tag whose release is still a draft, or whose binary GitHub does not serve yet, is never offered: `kebbie update` stays on the published release and says `kebbie <version> is not published yet; try again in a while`. Only tags of exactly `v` and three numbers count, so `v1.4` and `v1.4.0-rc1` are never offered.

## Develop in another checkout

The release channel checks out tags in the install root, so it refuses to touch an install root with uncommitted changes or one that sits on a branch. Develop in another checkout and try its commits with `kebbie update --from <path>`.

herdr's own install of the default branch, `herdr plugin install gronare/kebbie` without `--ref`, sits detached on a commit past the last tag. Its next `kebbie update` on the release channel checks out the latest release, so it rides main only until the next release is out.

## The board says when there is something newer

The keeper checks for updates every 6 hours, and the board shows a notice beside `U updates` when the channel has something newer.

- On a release machine it names the new tag, `↑ kebbie v0.28.0 · U updates`, never what main carries.
- On the main channel it counts the commits on origin's default branch the installed build lacks, `↑ kebbie main, 3 new · U updates`, or says `↑ kebbie main · U updates` when the count cannot be read. `kebbie update --check` says `3 new on main`, and `kebbie doctor` `kebbie main, 3 new`.

## The binary says which version is installed

The installed version is the one the binary itself reports, with the commit it was built from, not the version in the checkout's files. A checkout that moved ahead without a rebuild shows as `0.24.0 installed (e70d5d5), 0.25.0 in the checkout: rebuild`, or on the main channel `main installed (e70d5d5), the checkout is newer: rebuild`. The board offers the update, and `U` rebuilds it.

## An override holds until you leave it

`kebbie update --from <branch or path>` installs a branch on origin or another checkout's commits, and holds it: a plain `kebbie update` fetches the same branch or checkout again. `kebbie update --check`, `kebbie doctor` and the board say `running <branch or path> @ <sha>, not the channel` until `kebbie update --stable` returns you to the channel.

Only commits are installed, so a checkout with uncommitted changes is refused.

## The Claude Code plugin follows the install root

Claude Code runs a cached copy of each plugin. When the kebbie marketplace was added from `~/.local/share/kebbie/current`, `kebbie update` refreshes that copy from whatever it just checked out.

A marketplace added from GitHub follows GitHub's default branch instead. `kebbie update` updates it only on the `main` channel without an override; otherwise it leaves it and prints the commands that move it to the install root. `kebbie doctor` warns about it too.

## The Codex plugin follows kebbie

kebbie starts a Codex task only on a plugin exactly as it writes it, so an update that changes the hooks would otherwise stop every Codex task. `kebbie update` rewrites kebbie's own plugin folder in Codex's cache when the plugin is installed, and installs nothing for a machine that never turned Codex on. It rewrites `~/.codex/rules/kebbie.rules` the same way, so a task's new kebbie commands, such as `kebbie obstacle`, run without Codex asking; Codex reads the file when a session starts, so the restart below brings it to each Codex task. See [`kebbie update`](../reference/commands.md#kebbie-update).

## Codex itself

Claude Code updates itself; Codex does not while kebbie runs it. So kebbie checks once a day for a newer Codex, and `update.agents` decides what happens: a window after `U` offers it (`"ask"`, the default), `U` installs it (`"auto"`), or a notice on the board says so and you update it yourself (`"notify"`). kebbie installs it with Codex's own installer, and the restart below moves each Codex task onto it. See [Codex updates](../how-to/run-a-task-with-codex.md#codex-updates).

## A stale session runs older code

A running Claude session keeps the code it started with. kebbie calls it stale when it runs older code than it would load if it started now:

- a newer `claude` binary is on `PATH` than the one it started with,
- a plugin was updated after it started,
- your MCP server config changed after it started,
- `kebbie update` ran after it started, or
- it is a task's Claude running without the role and settings kebbie gives a task, or its role file is gone. Such a session has none of kebbie's hooks and never reports, so the board would keep it under Needs you. kebbie takes it for an agent and refuses it the task's own commands, such as `kebbie subtasks`, and the refusal tells it that `kebbie restart` run outside its pane gives it its role back, or
- it is the lead's Claude running without the lead's role and settings. kebbie then takes it for an agent and refuses it the lead's commands, such as `kebbie approve` and `kebbie issue add`, or
- it is the lead's Claude on a settings file that lacks a hook kebbie writes into the lead's settings now. Claude Code reads a session's hooks only when it starts, so only a restart brings them.

A Codex task keeps the role and hooks it started with too. It is stale when:

- a newer `codex` is on `PATH` than the one its process runs. Codex never updates a running session, and its standalone installer keeps the old release beside the new one, so the process runs on until it restarts,
- `kebbie update` ran after it started, or
- it runs without kebbie's plugin enabled and its hooks trusted, as a Codex started on `kebbie@kebbie`, an id a repo's marketplace named kebbie replaces.

kebbie restarts a Codex only in a task: the lead is Claude, and your own Codex sessions are left as they run.

## A restart keeps the conversation

A restart is `claude --resume <session id>` in the same pane. A task's Claude gets the arguments a start of the task gets today, as a Codex task does below, so flags added to its process by hand, such as `--add-dir`, are not kept. The conversation stays, and the new process loads the new Claude Code, plugins, MCP servers and hooks. When Claude Code's background service still runs that conversation, as `claude agents` lists it, kebbie stops it with `claude stop` first, which keeps the conversation, since Claude Code will not resume a session it runs in the background. One still working on a turn there is not stopped: the restart fails with that reason, and the next one goes ahead once the turn ends.

A long conversation makes Claude Code ask, as it resumes, whether to resume from a summary or the full session as-is. kebbie answers it on every resume it starts, the lead's included, with **Resume full session as-is**, so the conversation stays as it was and no restart waits on you. It never picks **Don't ask again**, which changes your own Claude Code setting. The full session costs more of your usage limit on its next turn than a summary would.

kebbie ends the old process with escape and ctrl-c, then watches the pane for up to a minute, sending nothing more, until the shell is back, and resumes the moment it is. A Claude that takes many seconds to save and run its exit hooks is resumed all the same; one still running after that minute fails the restart, and the board says so.

A Codex task restarts with `codex resume <session id>` in its pane, with the arguments a start of the task gets today: its profile's model and effort, its permission mode, kebbie's sandbox and permissions, and kebbie's plugin enabled and trusted with the update check off. The flags its old process ran with are not kept, so a task an older kebbie started picks up kebbie's current sandbox on its restart. Its role is written anew, and its `SessionStart` hook gives it to the resumed session.

A task's Claude restarts with the arguments `kebbie start` gives it, from the profile it started with: its model and effort, its permission mode, and its role and settings written anew. The flags its old process ran with are not kept, so a task that herdr or a terminal restored as a bare `claude --resume` gets its profile's model back on its restart. When that profile no longer loads, the task restarts as the built-in `task`, and the lead is told which file failed and why. The lead is restarted through `kebbie lead --restart`, which also rewrites its role.

## An older kebbie resumes the newest conversation

Going back to an older kebbie, it reads a task's session record, now JSON, as its session id. It finds no conversation by it and resumes the task's newest one, and the task loses its recorded mode and profile until its next start.

## What an update shows

`U` on the board opens the update's window, and `kebbie update` in a terminal prints the same steps:

```
╭ Updating kebbie ───────────────────────────────────────────╮
│ ████████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░  31%  │
│                                                            │
│ ✓ Fetched main (3 new commits)                             │
│ ▸ Building kebbie  ████████████░░░░░░░░  212/348 crates 1:42│
│   Claude Code and vault plugins                            │
│   Restart sessions                                         │
│                                                            │
│ esc hides this; the update keeps going                     │
╰────────────────────────────────────────────────────────────╯
```

The update runs on in the background. `esc` hides the window, the status line shows `⇣ updating kebbie · U` meanwhile, and `U` opens the window again. The board does not restart on a new binary while its update runs. Every other board kebbie finds running, in any Space, restarts on the new binary, and `kebbie doctor` names a board that still runs an older one. In a terminal the bar and the steps are redrawn in place; piped, each step prints one plain line. The summary shows once the bar is full.

With kebbie linked from your own checkout through `herdr plugin link`, the update builds that checkout, so the fetch step says so and counts the commits it holds beyond its upstream, such as `Fetched main (no new commits); building your local checkout, 38 commits ahead`. With none ahead it ends on `building your local checkout`.

## The bar measures the whole update

The bar on top covers fetching, getting the binary, the plugins and the restarts of the sessions that can restart now. It reaches the end only once those restarts are done; a session that restarts when it is idle does not hold it.

- Each step weighs what it took on this machine's channel the last time, kept in `update-durations.json` in the state directory and moved halfway to each new measure. A first update guesses that a `main` build takes most of the time, and that on the release channel the plugins and restarts do.
- Within a step the bar follows the crates built, the megabytes downloaded, the plugins updated and the sessions gone through.
- The bar starts slow and speeds up towards the end, as people feel such a bar is the shortest wait (Harrison et al., "Rethinking the progress bar", 2007). It never moves back.

## Each step shows its own progress

The step running shows how long it has run. While kebbie builds, the bar counts the crates cargo has finished against the crates the build needs, read from `cargo metadata`; until it has that count it names the crate compiling. On the release channel it counts the megabytes of the release binary downloaded.

## The summary says what the update brought

When it is done, the window's title names what the update brought: on the main channel the commits it went from and to, such as `kebbie main · 02c7fe0 → 9cbd545`, and on the release channel the new version, such as `kebbie 0.27.0`. The details behind `d` say `kebbie main rebuilt, 02c7fe0 → 9cbd545` on main.

```
╭ kebbie 0.27.0 ─────────────────────────────────────────────╮
│ ✓ Updated                                                  │
│                                                            │
│ What's new                                                 │
│  • The hub window shows when the board last went out       │
│ Fixed                                                      │
│  • A bug you ran into: update stopped on a newer config key│
│                                                            │
│ Restarting                                                 │
│  ✓ The lead and 3 sessions are on the new kebbie           │
│  1 session restarts when it's idle                         │
│                                                            │
│ d details · any other key closes                           │
╰────────────────────────────────────────────────────────────╯
```

An update that stops names the step it stopped at and why.

## What's new comes from the release notes

**What's new** and **Fixed** are the handwritten notes in kebbie's `CHANGES.md`:

- on the release channel, the sections of the versions after the one you had, up to the one installed,
- on the `main` channel, the entries added since the commit you had. That commit is the one your kebbie binary was built from, so a checkout that already held the new commits before the update still shows what they wrote.

With nothing written it says `No notes for this update`; it never lists commits. **Fixed** also names the bugs in kebbie you ran into that the recheck closed on the build this update installed, as they come in. One an earlier update closed, or one already shown, stays out.

## Restarting follows the sessions

**Restarting** sums the sessions up and follows them while the window is open, so a session that restarts when it's idle moves to `on the new kebbie` once it has.

The board's window names no board: the board restarts itself onto the new kebbie when you close the summary. `kebbie update` in a terminal says on one line that open boards restart on the new kebbie when you next open them.

`d` shows the details: each component's version before and after with its commit, the lead's kebbie, each session's line, the plugins, the board and the keeper.

## When restarts happen

With `restart.auto` on, the default:

- `kebbie update` restarts idle sessions at once,
- the keeper restarts each other stale session once it has been idle and out of focus for `restart.idle_minutes`; the lead waits one minute instead,
- the keeper starts the lead on a new conversation with its handover once its context passes `restart.lead_context`, under the same holds; see [The lead never compacts](lead-and-away-mode.md#the-lead-never-compacts),
- with `[keeper] enabled = false`, the full board does this every minute; the `prefix+t` popup does not.

`kebbie setup` inside herdr ends in the lead Space: it restarts an idle lead on the new kebbie and a board there on an older one, whatever `restart.auto` says.

The status line shows `↻ N stale` while sessions wait. With `restart.auto = false`, nothing restarts on its own: `kebbie restart`, `kebbie lead --restart` and the board's `L` do it when you choose.

## A restart on its own never interrupts work

- A session mid-turn, or the pane you are in, is never restarted on its own, as what you type would land in a pane being ended. One exception bounds the wait: a lead whose settings lack hooks kebbie writes now restarts in the pane you are in once it has been so for 30 minutes, between turns, after it has waited a minute and with its input box empty.
- A session with background work running, such as a background shell, an agent or a monitor, is not cut off. The board asks you once, as a question, which stays only while that session runs: once it ends, is restarted another way or its task closes, the question leaves the board and `kebbie next`. kebbie reads this from Claude's transcript, so it does not apply to a Codex task.
- A Codex task on one of Codex's start-up questions, such as its trust or hooks question, or on a view titled Action Required, such as an approval, waits until you have answered it, even for `kebbie restart`.
- A session with text in its input box that you have not sent, or whose box kebbie cannot read, waits until the box is empty, so a restart never loses a draft. A restart you ask for refuses typed text too, but goes ahead when the box cannot be read.

## Sessions kebbie cannot restart safely are skipped

In the lead Space only the Claude in the chat pane is the lead: a Claude herdr lists in the board's pane, as while the board runs a side fork on the lead's conversation, is skipped and never sent keys.

A session kebbie cannot restart safely is skipped with the reason: one whose session id herdr and the task's record do not know, one in a task's worktree that is not the session kebbie recorded for that task (a closed task's Claude left open in a worktree another task now holds is never resumed with that task's role), a lead whose command line cannot be read or has an option kebbie does not know, a Claude task whose profile runs Codex now, a Claude that runs in another folder than its pane, or whose conversation file or Codex rollout is missing. A Codex task whose profile no longer loads, or no longer runs Codex, is skipped with the profile and its error, since a Claude task falls back to the built-in task's role and a Codex session must not.

## The update names only what needs you

`kebbie update` sums the sessions up in a line or two, such as `✓ The lead and 3 sessions are on the new kebbie` and `1 session restarts when it's idle`. It names only what needs you: a session waiting for your answer, one a restart did not move, or a restart that failed.

Its details list one line per session:

- `restarted`
- `restarts when idle`
- `you are in it: restarts when you leave it`
- `its input box holds text or cannot be read: restarts once it is empty`
- `waiting for your answer: background work running`
- `skipped: <reason>`

## Restarting the lead after an update

The lead is usually the session you are talking to, so an update often lands while it works or while you are in its pane. kebbie records which kebbie the lead started on. While the lead counts as stale, the Work page shows one line under the status line, such as `↻ The lead restarts on the new kebbie when it's idle · L restarts it now`, or `when you leave it` while you are in its pane. It is never cut: on a narrow board it reads `↻ Lead restarts when idle · L now`.

Which kebbie the lead runs and which is installed, with their commits and dates, are in the update's details (`d` in its window).

## The keeper restarts the lead a minute after it is idle

With `restart.auto` on, the keeper restarts the lead the same way it restarts any session, but a minute after it is idle and you are out of its pane, such as on the board beside it, rather than after `restart.idle_minutes`. A lead whose settings lack hooks kebbie writes now does not wait for you to leave: 30 minutes after the keeper first sees it so, it restarts in your pane too, once a turn has ended, it has waited a minute and its input box is empty, and the line says `↻ The lead restarts with kebbie's current hooks when you leave it, or in your pane after 30 min · L restarts it now` meanwhile. Until then a gate your word opens tells the lead that its settings cannot record your word. The restart is `kebbie lead --restart`, so the conversation is resumed under the new role, and the lead says in one line that it will be restarted; you never need another pane for it. Once it is back, one line in its pane says why, such as `kebbie restarted the lead: it ran older code (Claude Code 2.1.347 → 2.1.348) and was idle`.

With `restart.auto = false` the line says `↻ The lead runs the old kebbie until you restart it · L restarts it`, and the lead says so too.

## The line names why the lead is stale

A lead goes stale for more than a kebbie update: a newer Claude Code, an updated plugin, changed MCP servers. The line names the reason, such as `↻ The lead runs MCP servers from before they changed until you restart it · L restarts it`, and says `the old kebbie` only when kebbie itself was updated. With several reasons, a kebbie update comes first. Every wording is in the [board reference](../reference/board.md#layout).

## A restart that cannot mend it offers no L

Some staleness survives a restart. When the lead's shell starts the same older Claude Code again, or its hooks still run a kebbie that is gone, the keeper holds the lead rather than restart it in a loop. The line then says what mends it instead of offering `L`, such as `↻ The lead's shell starts the same older Claude Code, so a restart cannot update it · put the new one first on that shell's PATH`.

## L restarts the lead now

`L` on the board, or a click on the line, opens `Restart the lead`. `Resume this conversation` restarts the lead at once on the same conversation, and `New conversation` starts it fresh, also while you are in its pane. Resuming is preselected while work is going on, a new conversation only when nothing is.

- It is refused with the plain reason while the lead works, waits on a question, holds text you have not sent or has background work running. You can press it again later.
- The keeper and `L` never restart the lead together: each takes the lead's lock first, and the second is refused.
- A refusal costs nothing: the line stays as it is, and the keeper tries again on its next round, a minute later.

Once the lead runs the installed kebbie, the line goes.

## A failed restart waits 30 minutes

A restart that fails after it ended or started the lead's Claude is told in the messages, and the line says `↻ The lead's restart on the new kebbie failed · L tries again`. The keeper waits 30 minutes before it tries again; `L` does not wait.

## Bugs you ran into in kebbie

An update can fix the bugs in kebbie you ran into and the wishes you saved for it. After `kebbie update`, the keeper rechecks in the background each open one ([kebbie issue](../how-to/report-a-problem-with-kebbie.md#after-an-update)) filed on older code. A read-only Claude reads the issue, the commits since and the new source, and kebbie closes the issues a commit plainly fixes.

You are not asked anything. The board shows one line naming what the update fixed, such as `✓ Fixed in kebbie 0.27.0: 1 bug you ran into`.

## The keeper

The keeper is the background `kebbie keeper` process that runs the restarts, the update check, the delivery of held messages and typed prompts, and the relay of a task's Claude's own prompts to the lead while no board is open. See [How kebbie fits together](architecture.md#the-keeper).

Each of these starts it, only when none runs:

- herdr's startup hook, when the herdr server starts,
- each board, when it opens and every minute after,
- `kebbie update`, at its end.
- `kebbie doctor --fix`, after it links kebbie in herdr again.

`kebbie keeper --status` shows whether one runs, its pid, binary and uptime, and each routine's last run. `kebbie keeper --stop` stops it after the routine under way.

An update puts the new kebbie in place before the old keeper has stopped, as the keeper finishes the routine under way first. Until then `kebbie keeper --status` and `kebbie doctor` say that it runs another kebbie than the installed one. The keeper moves over by itself once that routine is done, also when it was started from an older install's folder, and `kebbie update` waits up to 5 minutes for it at its end.

## The keeper links kebbie in herdr again

herdr runs kebbie's startup from the folder it linked kebbie from with `herdr plugin link`. When that folder is renamed or removed, herdr's next start runs nothing there, so neither the board nor the keeper starts.

The keeper runs from the `current` link, so it checks herdr's link when it starts and once an hour. When the linked folder is gone and `current` holds a kebbie checkout, it runs `herdr plugin unlink kebbie` and `herdr plugin link` on that checkout, revives the board and adds a line under messages on the board, such as `herdr linked kebbie from ~/code/kebbie-old, which is gone; linked it again from ~/code/kebbie`.

- It skips a round while herdr's server does not answer, and tries again later.
- A kebbie installed from GitHub, or linked from another checkout that exists, is left as it is.
- After a restart with the link already gone, no keeper runs, so `kebbie doctor --fix` does the same.

## The keeper moves to new code by itself

`kebbie update` stops the keeper before it restarts sessions, so the two never restart one together, and starts a keeper on the new binary once it is done.

A keeper also watches its own binary. Once the file it runs from is replaced and holds still for two checks, as after a rebuild or when the `current` link moves to a new install, it exits and starts the new binary in its place.

## herdr restores the Claudes after a restart

herdr saves its Spaces and panes and restores them when its server starts again. A pane that ran Claude comes back with that conversation resumed, unless herdr's `[session] resume_agents_on_restore` is off, so tasks and the lead keep their Space and their Claude. herdr resumes each Claude once a client is attached to show it, so a task can show `no Claude` for a moment after the restart.

## kebbie revives the board

Any other program comes back as a bare shell, the board in the lead Space too. So herdr's startup hook runs `kebbie lead --revive-board`. It returns at once and leaves a background kebbie to wait for the lead Space, looking every 2 seconds for up to a minute.

- When the lead Space's board pane sits at a shell prompt, it starts the board there.
- A board already running, or a program of your own in that pane, is left alone.
- Without a lead Space it does nothing.

herdr resumes each Claude as a plain `claude --resume <session id>`, without the role, settings and profile flags kebbie started it with. So once the lead's Claude is back, the same background kebbie restarts the lead and every task that herdr resumed that way, resuming the same conversation with its role, settings and its profile's model and effort. It does this at once, with `restart.auto` off or you in the pane, but never mid-turn or over an input box that holds text or cannot be read. A session it leaves, or one herdr resumes later, is restarted by the keeper as any stale session is.

kebbie holds back a session that a restart left without its role, rather than restart it in a loop, but only the Claude that restart started. After the next reboot or herdr restart, herdr's plain resume is a new Claude, and kebbie gives it its role again.

It runs whether or not the keeper is enabled, and only when the herdr server starts, never when the keeper restarts itself after an update. So a board you quit on purpose stays quit until herdr starts again or you go to the lead. What it did is in `lead.log` in the state directory.

## Related

- [Switch update channel](../how-to/switch-update-channel.md)
- [Try unreleased code](../how-to/try-unreleased-code.md)
- [Turn off automatic restarts](../how-to/turn-off-automatic-restarts.md)

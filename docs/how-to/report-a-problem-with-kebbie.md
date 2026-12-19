# Report a problem with kebbie

Keep what kebbie got wrong, or could not do, on your machine, and send it to kebbie's maintainers when you choose.

- What you save stays on your machine. After an update, kebbie shows which of it may be fixed.
- A bug or wish goes to kebbie's issues endpoint, from the board's list to send or `kebbie issue report`.
- A GitHub issue is optional, and only ever one you open yourself.
- Separately, once you say yes in `kebbie setup`, kebbie counts its own crashes and internal errors and sends the maintainers those counts, with no text at all.
- With the same yes, kebbie sends an install signal once a day so the maintainers can count active installs, with no text and nothing about your work.

## The commands

| Command | What it does |
| --- | --- |
| `kebbie issue add --kind bug\|wish --title <title> [<text>\|-]` | Saves a bug or a wish on this machine. |
| `kebbie issues [--all]` | Lists the open ones, or every status. |
| `kebbie issue show <id>` | Prints one. |
| `kebbie issue report <id>` | Shows a bug or wish as it would go to kebbie's maintainers and sends it on your `y`. |
| `kebbie issue report --all` | Shows every bug and wish waiting to go and sends them all on one `y`. |
| `kebbie issue report --always` \| `--ask` | Sends each saved bug and wish without asking, or asks again. |
| `kebbie issue reopen <id>` | Opens a closed one again, noted as come back on this build. |
| `kebbie issue retry <id>` | Marks one worth trying again. |
| `kebbie issue close <id> fixed\|wontfix\|duplicate` | Closes one. |
| `kebbie issue send <id>` | Opens a prefilled GitHub issue in your browser. |
| `kebbie issue link <id> <number\|url>` | Ties a saved issue to its GitHub issue. |

On the board, the bugs and wishes to send wait under Work in one row; `⏎` on it shows them. See [`kebbie issues`](../reference/commands.md#kebbie-issues) for every option.

## Save it

When kebbie costs something in a session (an error, a workaround, a missing capability), the lead saves it as an issue with a text about kebbie alone, asks you nothing about it, and carries on with your work. It waits in the board's bugs to send until you send it.

A task tells the lead instead of asking you. Once saved, an issue is the keeper's to look after: the lead leaves kebbie issues out of its briefings and of what it asks you to decide, and takes up closing or retrying one when you ask about it.

### Stop the lead saving them

Set this in config.toml. It takes effect when the lead next restarts (`L` on the board), and the lead then saves one only when you ask it to.

```toml
[issues]
propose = false
```

### Save one yourself

```bash
kebbie issue add --kind bug --title "push hides git's error when the rebase fails" - <<'EOF'
What happened: kebbie push stopped and printed nothing.
What I expected: git's error message.
How to reproduce: 1. Start a task. 2. Make the rebase conflict. 3. Push.
EOF
```

`--kind wish` is for something kebbie lacks. kebbie records its version, commit and the date.

## See what you saved

```bash
kebbie issues          # open ones
kebbie issues --all    # every status
kebbie issue show <id>
```

## After an update

You do nothing. After `kebbie update`, the keeper rechecks each open bug and wish that was filed on older code, one at a time in the background.

Older code means a commit the new build descends from. An install cloned with only its newest commit, as herdr installs kebbie, first fetches its history back to a month before the oldest open issue was filed, so each one can be placed. An issue filed on a build the history still cannot place, such as one built outside git, is not rechecked, and you close it yourself.

A read-only Claude reads the issue, every commit since the build it was filed on with its full message, and kebbie's source as it is now. It answers fixed, not fixed or unclear, and answers fixed only when a commit plainly addresses the issue and the code shows it.

| Answer | What happens |
| --- | --- |
| Fixed | kebbie closes the issue as `fixed` and records `fixed in <version> (<sha>), checked automatically` in it. |
| Not fixed or unclear | The issue stays open, and is not checked again until the next update. |
| No answer (Claude failed, or gave none within 15 minutes) | The issue stays open, with one line in `keeper.log` in the state directory, also when an open board runs the routines with `[keeper] enabled = false`. |

### See what got fixed

Nobody asks you anything. The board shows one line under Work as soon as the first recheck closes an issue, such as `✓ Fixed in kebbie 0.26.3: 2 bugs you ran into`, with the titles below it. It adds to the line as the other rechecks finish, and a fixed wish counts as `1 wish you made`.

- `i` shows the list and clears the line, once any questions are answered. A fix that lands later shows again.
- `↓` selects the line like a task, and `⏎` on it offers **Show the list** or **Hide this**, which clears it without opening the list.
- The line also goes by itself three days after the last fix, and an issue you reopen leaves it.
- `kebbie issues --all` shows every closed issue with its last recorded line.

### When a fixed issue comes back

Reopen it rather than filing a new one; the lead reopens it itself when what kebbie cost matches a closed issue. A reopened issue is offered for sending again, even one sent or kept here before.

```bash
kebbie issue reopen <id>         # records "came back on <version>"
```

The manual steps still work:

```bash
kebbie issue retry <id>          # worth trying again
kebbie issue close <id> fixed    # or wontfix, duplicate
```

With `gh` installed and logged in, the update also finds the issues you sent on GitHub, links them, and marks one `retry` once it is closed there, unless the issue came back after that.

## Send it to kebbie's maintainers

When you or the lead saves a bug or a wish about kebbie, the board's header counts it, such as `! 2 bugs and 1 wish to send`, and the list waits under Work, below the tasks, folded into one row: `! 2 bugs and 1 wish to send · ⏎ shows them`. A wish goes the same way as a bug, marked as a wish.

On the maintainers' own machine, the one with `report.inbox_token` set or kebbie's fault watcher on, kebbie's bugs are fixed where they are found: the board offers none to send, and `report.text = "always"` sends none. There nothing is rechecked after an update: an issue closes as fixed once the task that fixes it lands with green CI, and it opens again when the fault comes back. `kebbie issue report <id>` in your own terminal still sends one. A report this machine sent itself, with its own install key, is acked and never filed back as an `r<N>` issue.

1. Select the row with `↓` from the last task, or a click, and press `⏎`. The list opens under **Send to kebbie's maintainers?**, with the first one selected.
2. Pick one with `↑` `↓` or a click.
3. Press `⏎`, or click it again. kebbie shows the report exactly as it would go out and asks `y / n`.
4. Read it to its end. A long one scrolls with `↓` and `pgdn`, and `y` counts only once you have read to its end.
5. Answer:

   | Key | What it does |
   | --- | --- |
   | `y` | Sends it, as long as the issue is unchanged since you read it; an edit in between sends nothing and asks you to read it again. kebbie answers the reports endpoint's proof-of-work challenge (about a second), signs the report with this install's key and records the report's id in the issue, so it is never sent twice. |
   | `n` | Keeps it on this machine only, and the board stops offering it. `n` in the list does the same for the selected one without opening it. |
   | `esc` | Decides later. |

Every report sent, from the board, from `kebbie issue report` or unasked, adds a line under messages on the board: `Sent bug <id> to kebbie's maintainers as report <report>: "<title>", redacted; kebbie issue report <id> shows the text that went.`, or `Sent wish <id> …` for a wish.

A hub slow to wake gets up to 15 s to connect. When kebbie still cannot reach it, it asks for the challenge 3 times before it gives up; nothing has gone then, and the window says the bug stays on this machine and is offered again, to send later. When the hub stops answering while the report goes up, kebbie does not send it again on its own, since it may have arrived: the window says so, and the bug stays offered as unsent. In a batch, the ones after an unreached hub are not tried.

- If you want back to the tasks, press `esc` in the list to fold it into its row, then `esc` or `↑` again. The board remembers whether the list shows.
- If you work in a terminal, run `kebbie issue report <id>`. It prints the same text and asks `y/N`.

### Send them all at once

The endpoint takes 5 reports from one install in 5 minutes. kebbie paces a batch to that, so you answer once:

1. Open the list and press `a`, or run `kebbie issue report --all` in your own terminal.
2. Read the reports to their end. kebbie shows each one exactly as it would go out, and `y` sends those; one saved while the window is open waits for the next batch.
3. Press `y`. The first 5 go at once, then 5 more every 5 minutes. If the endpoint still answers that it is busy, kebbie waits 5 minutes and carries on.

On the board the batch goes in the background, each send a line under messages. When it ends, kebbie names the ones it sent, those already sent, and any that failed with why. Run it again for the ones left; none goes twice, even when two batches or the board and a terminal send at once. While a batch goes, `a` on the board says so and starts no second one. `--all` leaves out one you kept on this machine or opened on GitHub; `kebbie issue report <id>` sends one of those.

### What the report holds

The report holds whether it is a bug or a wish, the title, the text, kebbie's version and commit, and the OS and architecture. No environment, file or repo content is added. Before you see it, kebbie replaces:

| In the text | Becomes |
| --- | --- |
| Paths under any home (`/Users`, `/home`, `/var/home`) | `~` |
| Your user name in any other path | `<user>` |
| The names of the repos it works in, also inside names like `<repo>-api` | `<repo>` |
| Remote and other URLs | `<remote>` or `<url>` |
| Email addresses, host names and IP addresses | `<email>`, `<host>` and `<ip>` |
| Branch names such as `feature/…` | `<branch>` |
| Anything shaped like a token, a key id, a long hex string that is not one of kebbie's own commits, or a secret assignment, and the word after `Bearer`, `Authorization: Basic` or a secret's name ending in `:` or `=` | `<token>` or `<redacted>` |
| Terminal escapes and control characters | removed |

> **Warning:** Read it anyway: the text is what the lead or you wrote.

### Who sends and what is offered

- Only you can send, or the lead when you ask it to in its chat ([your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat)): kebbie refuses it, and the board's `y`, to tasks and sandboxed processes.
- A bug or wish already sent with `kebbie issue send`, linked to a GitHub issue, closed or kept here is not offered either, until it is reopened.
- The install key is made on the first report and kept in `report/install-key.json` in the state directory, readable by you alone. The project's maintainers see that key as the report's sender. A key they have not seen before waits until they let it through, so the first report from a new install may take a while to be read.

### Choose how bugs and wishes go out

`[report] text` in config.toml decides:

| Value | What happens |
| --- | --- |
| `"ask"` (default) | As above, every time. |
| `"always"` | kebbie sends each bug or wish you or the lead saves within a minute, redacted the same way, without asking. Each send is a line under messages, so you still see what went. |
| `"never"` | The board never offers one; `kebbie issue report <id>` still sends one when you ask. |

> **Note:** The `"always"` key alone does nothing. Run `kebbie issue report --always` in your own terminal to arm it, and `kebbie issue report --ask` to go back to being asked. The lead can write config.toml but cannot arm it; `kebbie doctor` says when the key is set and not armed.

## Error signals

When kebbie itself fails, it counts it: a panic anywhere in kebbie, and some internal errors, where a check in kebbie's code that should never fail did or one of its own state files does not read back. Your errors are not counted: a bad config, the network being down or `gh` missing stay on your screen.

Once a day at most, the keeper sends the counts since the last send. Each signal holds exactly:

- kebbie's version and commit,
- the OS and CPU architecture, such as `macos aarch64`,
- the component: a fixed name from kebbie's own code, such as `keeper.push` or `board.draw`; a panic outside kebbie's code is `dependency`,
- the error kind: `panic`, `internal-error` or `corrupt-state`,
- how many times it happened.

Never an error message, a path, a repo, task, branch or host name, or anything from your work: the format has no field for text, and the endpoint refuses one that carries any. It is signed with the same install key as reports.

Each send adds a line under messages on the board, such as `Sent kebbie's maintainers an error signal, a count of kebbie's own failures: keeper.push internal-error (×3); with kebbie 0.26.3 (16983b9) on macos aarch64 and nothing else. [report] signals = false in config.toml turns these off.`

Signals are off until you say yes. The Error signals step of `kebbie setup` asks, with No preselected, and writes your answer when you apply; `kebbie setup --yes` leaves the question open. You can also write the answer in config.toml:

```toml
[report]
signals = true    # sends error signals and the install signal; false sends neither and drops what was counted
```

Until `report.signals` is set, nothing is counted or sent and no install id exists, and `kebbie doctor`'s `maintainers` line reads `error signals: not asked`. That line shows both choices, and `kebbie config` lists `report.signals` and `report.text`. A config with the older `[report] enabled = false` keeps both off.

### The install signal

With `[report] signals = true`, so the maintainers can count how many installs are active, per version and OS, the keeper sends one install signal a day, at most once per UTC day. It holds exactly:

- a random id made for this install alone, 32 hexadecimal characters, made on its first send and kept in `report/install-id` in the state directory; it is not derived from your machine, your user or anything else,
- kebbie's version,
- the OS and CPU architecture, such as `macos aarch64`,
- the update channel, `release` or `main`.

Nothing else: no repo, task, branch, path or host name, and no count of anything you do. It is not signed with the install key, so it cannot be tied to your reports or error signals. A send that fails is dropped, not tried again that day, and it never holds up anything else. It adds no line under messages; `kebbie doctor`'s `maintainers` line names it.

Without `signals = true` it is not sent and no install id is made. `[report] signals = false`, or the key left unset, turns it off along with the error signals and deletes the install id, so turning signals on again makes a new one.

## Or open a GitHub issue yourself

The report above is how a bug or wish reaches kebbie's maintainers. A GitHub issue is an optional alternative, and nothing in kebbie opens one for you: not the keeper, not an update, not the lead or a task.

kebbie refuses `kebbie issue send` and `kebbie issue link` to tasks and sandboxed processes, and to the lead unless you asked for it in its chat ([your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat)). The lead never suggests a GitHub issue unless you ask for one; then it runs this on your word.

1. Open the issue:

   ```bash
   kebbie issue send <id>
   ```

   kebbie prints the text and opens a prefilled issue in kebbie's GitHub repo in your browser.

2. Read the text for project names, paths and anything private: kebbie's repo is public.
3. Press Submit. Nothing is sent until you do.

- If the text is too long for the URL, kebbie shortens it and says so; paste the rest from `kebbie issue show <id>`.
- If the browser does not open (over SSH, or on Linux without a display), open the printed URL yourself.
- If you want to tie the saved issue to its GitHub issue right away, run `kebbie issue link <id> <number>`.

See also: [`kebbie issues`](../reference/commands.md#kebbie-issues), [The issue file](../reference/files.md#the-issue-file).

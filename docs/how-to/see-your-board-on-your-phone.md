# See your board on your phone

Follow your tasks from your phone through a [kebbie hub](https://github.com/gronare/kebbie-hub): every task grouped as on the board (what the board shows under Going out stands under Working, with its place in the push line), a task's steps under its row, and the questions waiting for you with their options.

It works on any phone or browser you sign in on with your passkey. Every device reads, the backlog included; one where you allow changes also answers questions, chooses on an agent's prompt, pushes, adds ideas and starts backlog items.

![H connects this machine to a hub: the card with the code to check on the page and the link to open](../assets/clips/hub-connect.webp)

## What the hub sees

Every board the machine sends is end-to-end encrypted to your account's key and signed by the machine. Only your passkeys unlock that key, so the hub relays the board without being able to read it.

The hub cannot act on the machine by itself: the machine takes an answer, a prompt choice, a push, an idea or a start only from a device your account's key signed and the machine approved, and only the kinds [`hub.commands`](../reference/configuration.md#keys) allows. The board carries task names, repo names, summaries and questions, never a local path, a host name or a dev server address.

## What you need

- A browser where you can sign in to the hub with a passkey, or make an account there.
- The keeper running on the machine (`kebbie doctor` says so); it posts the board. With `[keeper] enabled = false`, an open board posts it once a minute instead.

## Connect the machine

1. On the board, press `H`. Or, in your own terminal, run:

   ```bash
   kebbie hub connect
   ```

2. Choose the hub:

   - `k`: the kebbie hub, at `hub.kebbie.dev`, which is free to connect and read.
   - `o`: your own, a server you run kebbie-hub on. Give its address. kebbie checks that it answers as a kebbie hub over `https` (`http` only for a hub on this machine), says `✓ answers as a kebbie hub`, then saves it as [`[hub] url`](../reference/configuration.md#keys).

   In a terminal `↑` `↓` move the highlight and Enter chooses, `k` and `o` choose at once and `esc` cancels. Without a terminal kebbie asks for `k` or `o`, with `k` the answer to Enter. With `[hub] url` set, kebbie connects there without asking.

3. Name the machine, once. The phone shows it by its one name, [`[machine] name`](../reference/configuration.md#keys), the same name your other machines on the vault see it by.

   Set already, kebbie uses it; `--name <name>` sets it; otherwise kebbie asks, and Enter keeps the host's short name. kebbie writes the name to config.toml once the hub took it.

4. Open the link. kebbie shows a card with a QR code of the link, the machine and the hub, a code such as `Z78K-XF53` and how long the code has left. Nothing opens by itself:

   - press Enter to open the link in your browser (not over SSH), and the card's `⏎ open in browser · or scan with your phone` becomes `✓ Opened in your browser`;
   - or scan the QR code with your phone.

5. On the page, check that it shows the same code.
6. Sign in with your passkey, or make an account.
7. Press Connect.

kebbie waits up to 10 minutes and ends on a card saying the machine is connected to the hub and that you sign in with your passkey on any phone or browser to see its board. Or it ends in one line: cancelled in the browser, or the code expired. `kebbie hub status` shows the account's id and the fingerprints of the two keys the machine pinned.

- If the QR code does not fit, make the pane larger: in terminals other than Ghostty, kitty and WezTerm it is drawn twice as wide and tall. `KEBBIE_QR=octant` draws it small when your terminal draws octant blocks well.
- If kebbie runs without a terminal, it prints the whole link and opens nothing.
- If this machine has no browser, `c` copies the link to paste elsewhere. The link shown under the card stops at its `#`, since what follows is the secret that ties your browser to this machine.
- If config.toml is a link, say into a dotfiles repo shared by several machines, kebbie never writes it: it says which line to set there or in a config.toml of this machine's own.

### How the QR code is drawn

It is drawn in the terminal's own colours, the text colour making the light modules and the background the dark ones, so it reads dark on light in a dark theme. In Ghostty, kitty and WezTerm it is in octant blocks; in other terminals it is drawn in half blocks, which every font draws.

### How the key reaches the machine

When you press Connect, the browser hands the machine your account's key, with no digits to compare. The link carries a secret that never reaches the hub, and the machine pins the key only when the browser's commitment to it matches that secret. From then on the machine seals every board to your account.

The machine's keys and the hub's token for it stay in `hub/` in kebbie's state directory, readable by you alone. Nothing prints them.

> **Warning:** A machine approved by typing its code on the page, without the link, holds no account key, so no browser can read its board and kebbie posts none. kebbie says so on the card, in the board's `H` window, in `kebbie hub status` and in `kebbie doctor`. Connect it from the link: `kebbie hub leave`, then `kebbie hub connect`, and open the link it shows.

### Rename the machine

Change `[machine] name`, or press `n` in the board's `H` window. The keeper renames it on the hub with its next post, and `kebbie hub status` does it at once. Your phone shows the new name when it next reads the board.

- If the hub is unreachable, `kebbie hub status` and `kebbie doctor` show the name the hub still has and why the rename failed.
- If `[machine] name` is unset, the hub keeps the name the machine connected with, even when the host is renamed.

## See the board on your phone

1. Open the hub in the phone's browser, `hub.kebbie.dev` or your own.
2. Sign in with your passkey.

The phone shows the board of every machine your account connected. Nothing is added on the machine: any phone or browser you sign in on reads the boards.

Above the groups, Next lists what needs you in the order `N` on the board and `kebbie next` give it, one list per machine, with how long each has waited and a line counting what is working, queued and parked; with nothing waiting it says Nothing needs you. Each task shows its title, a dim line with its repo, agent and where it stands, and how far its subtasks got; only what you do next stands out, and a task kebbie pushes under your permission asks nothing of you unless `task.require_accept` leaves accepting to you. A line says when a machine is in away mode. The last group, To check, in grey, holds the pushed tasks that wait only on your check: the header counts them apart, and a check's card shows the task's check in its own words and why only you can make it, above Verified, Not yet and Something is wrong. Below the groups, Queued and Parked list the tasks set aside, a parked one with whether a question waits on it, and Routines list each routine's next run and last outcome.

A prompt on a task's agent's screen, such as Codex asking to run a command, shows under Questions and counts in its badge: the question, the command apart from it, and each option with the key it takes. With changes allowed on the device, you choose a plain option there; an option that takes your own words is answered at the machine.

A project lead's question, such as its spec to approve, stands under Needs you as a row of its own, `shop · lead`, with its plan to read and its options, as a task's question does.

The open task shows its agent with the model its profile names, its recipe and the review assessment, its subtasks, its latest obstacle with the decision on it, its rules check as on the board, and a review section: the assessment, the reviewer's verdict, whether the push waits for it, and a second opinion's points, which never hold the push.

A task that works in [subtasks](work-in-steps.md) lists them under its row as on the board: the pushed ones as a count, then each subtask with its number, title, state (planned, in progress, ready, accepted or pushed), the reason one was added and its commits. The task also shows its push order and how far the pushable run reaches. With [`task.require_accept`](work-in-steps.md#require-every-subtask-accepted) on, the row says how many subtasks wait for your accept and which one is next, and the top of the board counts them across tasks as `◆ N to accept`; without it, the phone says accepting each subtask is optional and push takes what is committed. You accept a subtask on the machine, with `kebbie accept` or in the review split, or in its review on the phone.

kebbie sends only a board the hub's web app reads. Every 10 minutes it asks the hub which board shape its app reads, and a hub that names none reads the shape from before To check: a check after a push then goes out under Needs you, without why only you can make it, and the `H` window and `kebbie hub status` say so in a line. Once the hub updates, the next post carries the whole board. An older kebbie keeps working with a newer hub, without Next and the rest.

Reading needs a passkey that can unlock the account's key, such as one in iCloud Keychain, Google Password Manager or 1Password. A passkey that cannot signs in, and the page says it can't unlock the boards.

To keep the hub on the phone's home screen:

- iPhone: in Safari, tap Share, then **Add to Home Screen**.
- Android: in Chrome, open the menu and tap **Add to Home screen** (or **Install app**).

## Answer and push from your phone

Each device starts view only. Allow changes on the ones you use to answer and push:

1. Open **Account** on the device.
2. Under **This device**, turn on **Allow changes from this device**. It says `Changes go to each machine that takes them.`
3. Open a task that asks a question or is ready to push, and answer or push from it.

The task shows the answer as sent, then the machine's own reply once it applied it. A device left view only shows `View only on this device. Allow changes in Account` on a task instead of the buttons.

What reaches a machine is its own choice, set by [`hub.commands`](../reference/configuration.md#keys) in its config.toml. **Machines** says it under each one: `takes answers and pushes`, `takes answers, not pushes` or `takes nothing from the hub`.

- If a machine takes answers but not pushes, its task says `Not pushed: workstation takes no pushes from the hub. Push at the machine, or allow pushes in its kebbie settings.`
- Push on a whole task works as [`kebbie push`](../reference/commands.md#kebbie-push-name) does: kebbie rebases it on the default branch and pushes every commit it holds then, also one its Claude made after your phone last showed the task.
- A task in [subtasks](work-in-steps.md) pushes its accepted run, the commits from the top whose subtasks you accepted, as `p` in the board's push window does, and the rest stays in the task. If the run changed since your phone showed it, a rebase included, the push is refused with `Not pushed: what can go out changed since you saw it`; a run on the default branch already says there is nothing to push.
- If you turn the switch off, the device sends nothing; the setting stays in that browser alone.
- If the hub has not enabled answering for your account, the task says so instead.

### Work the backlog from your phone

**Backlog** lists each machine's backlog as its board's Backlog page shows it, with whether an item is to write, drafting or ready and how many of its questions wait on you. Open an item to read it in full. A device that makes changes also:

- **Starts a task.** Tap **New**, say what you want done and tap **Start now**. It starts in the first repo on the chosen machine's board, or the one you pick, under a name from your first words, as `n` names one. A machine whose [`hub.commands`](../reference/configuration.md#machine) leaves out `"start"` offers only the backlog.
- **Adds an idea.** Tap **New** and describe what you want. It waits in the backlog under its first words until the lead writes it out and gives it a title, your description kept as its source.
- **Answers its open questions.** Write your answers on the item's questions and send them together. They wait with the lead until it folds them into the item, on the phone and on the board's card alike.
- **Starts the item.** The machine starts it as `g` on the board does: the item is the task's prompt, and the lead picks how the task goes.
- **Edits the item.** Tap **Edit** on its title or on a section, change it and save. The machine writes it into the item's file or vault note.
- **Settles what tasks found.** What tasks noticed outside their work shows in the backlog as rows marked found by tasks, with the tasks that found it. Start one as a task, add it to a running task, keep it in the backlog, or dismiss it, as [`kebbie found`](../reference/commands.md#kebbie-found---json) does.
- **Reads the sign-off card.** A ready task's card shows what was built, each decision with who took it, and what changed since its last version. Each Also noticed line offers Add as a subtask, New task and Keep in backlog, and shows the choice once made.
- **Sends a task to review.** When the assessor recommends a full review, the task shows why with Send to review, which starts the review as `v` on the board does, for the subtask you are reading or the whole task.

The phone picks the machine for a new task or idea and for what you do to a backlog item: the one machine whose board has the item's repo, else the machine [`hub.ideas_machine`](../reference/configuration.md#machine) names, and an awake machine while that one sleeps. The line under the action says why, such as `only devbox has webapp`, `ideas machine` or `devbox is asleep, sent to MacBook`. An idea from **New** names no repo, so it goes to the ideas machine. With more than one account signed in, you pick the account, and the rule picks the machine within it.

- If questions still wait on you, the start is refused and says how many; start it again to start it anyway.
- The phone hears `Starting <task>` while the machine starts it. If the start fails, the device that asked gets a `Not started` notification that says why, and the item stays in the backlog.
- The machine keeps every answer of one send with the item and tells the lead once, so the lead folds them in together. Sending the same answers again tells the lead once; if the lead did not hear them the first time, sending again tells it.
- If the lead reworded or took out a question before your answer arrived, the answer is still kept and reaches the lead with the words you answered. Only an item that left the backlog turns answers away.
- A machine on an older kebbie takes the answers one at a time; the phone sends them that way to it.
- If the item is already running as a task, or left the backlog, the machine says so.
- A note in a vault two machines share is the same item on both; start it from one.
- If the section changed on the machine since you opened it, the edit is refused; read it again and edit what it says now. A required section cannot be saved empty.
- An edit to a vault note needs a vault command that states the `write` capability, see [The vault contract](../reference/vault-contract.md#capabilities).

### Review a subtask from your phone

A task whose subtask waits for your acceptance offers a review on its row, and any ready or accepted subtask opens from its subtasks. The review shows the subtask's commits, each with its message and its own diff, and every file the whole subtask changes, in the order the review split shows them. A device that makes changes also:

- **Comments on a line.** Write a comment under any line, then **Send**. Every waiting comment is typed into the task's Claude as one message, each line shaped `path:line — text` as the review split sends them.
- **Marks a file read.** The read box in a file's header sets the same read mark the review split shows, in the whole subtask or in one commit, until the file changes.
- **Accepts the subtask.** **Accept** at the end accepts every commit of the subtask as `kebbie accept --subtask` does, and the board shows it accepted.

- A binary file, or one too large to send, shows as left out; review it at the machine.
- If the task's branch moved since you opened it, a read mark or an accept is refused; open the review again.
- If its Claude has text in its input box, the comments are not sent; send them again once it is clear.

### Talk to the lead from your phone

**Lead** holds one thread per machine: the whole conversation with its lead, what you wrote at the computer, what you wrote on a device and the lead's replies to you, without its tool calls. A device that makes changes also:

1. Pick the machine at the top of **Lead**.
2. Write your message and tap **Send**.
3. Read the line under it: `Waiting for the lead to finish its turn` while the lead works, `Waiting for the lead to take it` while the lead is idle or not running, `Waiting: a draft is in the lead's input` while your own text is in its box, then `delivered` once the lead has it. The thread shows the lead working for as long as it works, whatever began its turn.

The lead gets it as your own word, typed into its chat as `(from iPhone) <your message>` once its input box is empty, mid-turn too: Claude Code queues it and the lead reads it between tool calls. The machine answers the device only when the lead's conversation shows the message, and the lead's reply comes as a `Lead · MacBook` notification with its first line.

- If the lead is not running, the message waits on the machine and goes in once the lead runs again; after a week it expires.
- If no lead has run on the machine yet, the message is refused.
- The away switch in **Lead** turns [away mode](work-while-away.md) on or off as `kebbie away` does, and the lead answers it in the thread. Of two switches sent from two devices, the one sent last decides.
- While you are away, every reply of the lead shows in the thread and comes as a notification.
- Messages to the lead and the away switch reach a machine whose [`hub.commands`](../reference/configuration.md#keys) holds `"lead"`.

### Use kebbie from Claude

Claude on claude.ai, in Claude Desktop and in the Claude app reaches your machines through the hub as a custom connector, with no ssh.

1. In Claude, add a custom connector with your hub's address followed by `/mcp`: `https://hub.kebbie.dev/mcp` on the hosted hub.
2. Sign in to the hub when Claude asks, and unlock your account with your passkey. The connector becomes a device of your account, named after the client, such as `claude.ai`.
3. Ask Claude what kebbie is doing. The first call waits on the machine until you approve the connector as you approve a new device, below; ask again once you have.

Claude then has eight tools on the machine:

| Tool | What it does |
| --- | --- |
| `status` | Every task with its state, what it reports and what it waits for from you, as `kebbie status` shows it. |
| `next` | What waits for you, in order, as `kebbie next` shows it. |
| `questions` | The questions open for you, each with its id and options. |
| `answer` | Answers a question by its id, with an option's number and your comment, as you would on the board. |
| `tell` | Writes to the lead, typed into its chat as your own word like a message from your phone, or to a task, where it arrives from you. A working session gets it when its turn ends, as a message from `c` on the board does; with steer it stops the turn and goes in at once. |
| `push` | Pushes a task's branch, through the same checks as a push from the board; name it `task@repo`, or by its name when one repo has it. |
| `start` | Starts a new task in a repo with what you want done, as `n` does, named from your words unless you give a name. |
| `backlog_add` | Adds an idea to the backlog, as `n` does: its row shows on the board at once and the writer writes it out as a vault note and picks its repo, unless you give one. |

- `side` asks the lead or a working task something beside its turn, as [`kebbie side`](../reference/commands.md#kebbie-side) does, and `side_bring` sends an answer back to the session. An answer that takes longer than the call waits still lands, and `side_answers` lists it.
- Unlike the board, what passes through the connector is readable by the hub: it opens each answer with the connector's key to hand it to Claude. Everything else stays sealed to your account.
- A call waits at most 25 seconds. When the machine is asleep or kebbie's keeper is not running, Claude gets an error saying so.
- The connector reaches a machine whose [`hub.commands`](../reference/configuration.md#keys) holds `"mcp"`, and each tool that changes something needs its own kind there too, as on your phone: `answer`, and `tell` and `side` to a task, need `"answer"`, as `side_bring` does; `tell` and `side` to the lead need `"lead"`, `push` needs `"push"`, `start` needs `"start"` and `backlog_add` needs `"idea"`. A tool the machine leaves out is not offered. Deny or remove the connector as any device, under `N` or with `kebbie hub devices deny`.

### Approve a new device on the machine

Each machine decides which of your devices may change things on it, by [`hub.trust`](../reference/configuration.md#machine). A new device's first command waits on the machine until you let the device in.

1. Answer or push from the new device. The task shows that it waits for the machine.
2. On the machine, press `N` on the board. The device stands first, under `APPROVE OR DENY`.
3. Press `⏎` to see what it sent and its key. Check that the key matches the one under **Account** on the device.
4. Press `a` to approve. Or, in your own terminal, run:

   ```bash
   kebbie hub devices approve "iPhone 16"
   ```

What it sent goes in at once, and the device makes changes on this machine from then on. `kebbie hub devices` lists every device with whether it waits, is approved or is denied.

- If you leave it, `hub.auto_approve = "24h"` approves the device 24 hours after its first command; a command waits at most its hour, so send it again then.
- If you press `x` or run `kebbie hub devices deny`, the device stays view only on this machine.
- If you set `hub.trust = "account"`, every device signed in to your account makes changes at once. Switching back to `"device"` puts each one you never approved yourself under the approval rules again: it waits for you, or for `hub.auto_approve` counted from when it first sent a command.

### Approve a new device from another device

A device you already approved on the machine can approve or deny a new one too, with [`hub.approve_from`](../reference/configuration.md#machine) at its default `"devices"`.

1. The approved device gets the notification `iPhone 16 wants to make changes on MacBook`, or opens the waiting device on the board.
2. Check that the key it shows matches the one under **Account** on the new device.
3. Tap to approve, or deny it.

The machine takes the decision only when the id and the key match a device that still waits, and lets in what that device held. A waiting device never decides on another. With `hub.approve_from = "machine"`, only `N` on the board and `kebbie hub devices` decide.

## Notifications

Each machine sends your devices a notification through the hub when something needs you or moves, sealed to each device so the hub cannot read it. Turn notifications on for the device in the hub's web app and pick which kinds you hear; update the hub first.

| Kind | Title | Text |
| --- | --- | --- |
| A task's question | `checkout · shop` | `Retry a declined card once or not at all? The lead recommends once: after a minute, then give up.` |
| An agent's prompt | `wt3 · kebbie` | `Claude asks to run cargo test --workspace. Yes or No.` |
| The lead's questions on an idea | the item's title | its first question that waits on you, with `(1 of 3)` when there are more |
| A new device | `iPhone 16 wants to make changes on MacBook` | `Added 14:02. Approve or deny it in kebbie: N on the board.` |
| Ready to push, once per commit, only when no assessment, review or obstacle holds it and only when you push it: a task kebbie pushes under your push permission goes under Going out and sends none | `cache · api is ready to push` | what the change does, its commits and the review's word |
| CI failed | `CI failed on web · app` | the failed job and step, and what kebbie did about it |
| Started, off unless you turn it on | `Started: Retry flaky red runs` | `On MacBook as retry, recipe feature.` |
| A start you asked for that failed, under Started | `Not started: Retry flaky red runs` | why, and that it stays in the backlog |
| The lead answered a message from a device, or replied while you are away | `Lead · MacBook` | the first line of its reply |

Tapping a notification opens the task, the item, the device or the lead's thread it is about.

- A device hears only what a machine approved it for: under `hub.trust = "device"`, once it is approved there.
- A newer notification about the same task, item or device replaces the older one, and one about something settled elsewhere, a question answered, a task pushed, CI green again, a device decided, an item started, goes with the next notification that device gets.
- A question or prompt notification goes once its task no longer asks on the board, however the question left: answered, decided by the lead, closed by a later report or turn, or the task ended. The keeper checks on each of its rounds, and on a hub that says it clears notifications silently it takes the notification off the phone at once, showing nothing; on an older hub it goes with the next notification.
- A question or prompt asked again in the same words does not ring again until you answered it; new words are a new question.
- A device never hears of what it did itself, such as an item it started.
- A notification the hub cannot take at that moment is sent again on the keeper's next rounds, for up to an hour.
- If nothing arrives, `notify.log` in the state directory says why.

To hear on the machine itself, or through a service of your own, set a [notify command](get-notifications.md).

## Check that it works

```bash
kebbie hub status
```

It shows the hub, the machine's name, the account whose key the machine pinned with the key's two fingerprints, and when the board last went out.

- The board's `H` window shows the machine on its hub with a dot: green with when the board last went out, red with the reason when it does not.
- `kebbie doctor` has a `hub` line: connected, reachable, and the last post. A hub identity file it cannot read fails that line with the file's path.

The keeper posts the board when it changes and once a minute while nothing does, so the phone can tell that the machine is awake. A machine not heard from for three minutes shows as asleep. The hub keeps a board a day at most, so the once-a-minute post keeps an awake machine's board fresh, and a machine that has slept longer shows as asleep with when it was last seen.

## When the hub has not enabled answering

A hub can leave answering off for an account. It still takes the machine's board, so the phone keeps showing it.

A hub that refuses the board answers so, and kebbie then says `This hub has not enabled answering for your account:` with the hub's link: in a line on the board, in the `H` window, in `kebbie hub status` and in `kebbie doctor`. Everything on the machine keeps working, and the board goes out again with the next post once the hub enables answering for the account.

## When the machine's clock is wrong

Every command from your phone carries the time it was sent and how long it holds, so a machine whose clock runs hours behind reads it as sent from the future and refuses it as expired. The phone then says how far behind, as in `Not done: the machine's clock runs 6h 28m behind, so this looked expired. Set its clock, for example with sudo chronyc makestep, then send it again.`

The keeper compares the machine's clock with the time the hub answers with every five minutes. When they are more than a minute apart, the board shows a line under Needs you, `! Clock: this machine runs 6h 28m behind the hub, so the phone's commands are refused as expired; set the clock, for example with sudo chronyc makestep`, and `kebbie doctor` warns on its `clock` line. A clock less than 5 minutes behind still takes the phone's commands, and the line says they are refused once it drifts that far; a clock ahead says how much earlier they expire. Set the clock (`sudo chronyc makestep` on Linux, `sudo sntp -sS time.apple.com` on macOS); the line goes with the keeper's next comparison.

The usual cause is chrony: past its first updates after a start it only slews the clock, a little at a time, so a clock that drifted hours off stays wrong for days until `makestep` steps it.

## Scripts: join with a code

For a setup without a browser, a hub you run yourself mints a join code for a machine with `kebbie-hub admin join-code`. Then, on the machine:

```bash
kebbie hub join https://hub.example.com <join code>
```

It names the machine as `kebbie hub connect` does, and a join code works once. A machine that joined this way belongs to no account, so it holds no account key and no browser reads its board.

## When the hub moves

kebbie follows the hub to another port or path on its own host. When it moves to another address, kebbie refuses to follow by itself, and `kebbie hub status` shows where the hub points.

1. Check that address.
2. Move to it:

   ```bash
   kebbie hub move https://hub.example.net
   ```

kebbie checks only that the address answers as a hub, then sends the machine's token there with every post.

> **Warning:** Whether it is your hub is yours to check: move only to a hub you run or trust.

## Leave the hub

```bash
kebbie hub leave
```

Or press `l` in the board's `H` window, then `y`. It tells the hub, which removes the machine and its board, so your phone no longer lists it. Then it forgets the keys, the token and the account key, and posts no more boards.

A hub too old to remove a machine that leaves, or one kebbie can't reach, keeps a row for the machine, shown as asleep. kebbie says so, and the hub's admin removes it with `kebbie-hub admin remove-machine <id>`.

Every command: [The hub](../reference/commands.md#the-hub).

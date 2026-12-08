# Review split

A herdr split next to Claude for reading the work under review: kebbie's own view on top, with the task's subtasks, the selected subtask's commits or the selected commit's message, its files, and the selected file's diff in `nvim` below. It opens with `r` on the board or `/kebbie:review-split [base or what to review]` in Claude.

## Scope and base

| Item | Value |
| --- | --- |
| Files listed | The work under review, in the order of Claude's numbered review guide. Other changes follow, marked `other`. |
| Base inside a worktree | Where the branch left the remote's default branch, so the split shows that task's work, committed or not. |
| Base elsewhere | The argument to `/kebbie:review-split`, when given: a commit, branch or tag. One that starts with `-` or names no commit is refused, and no split opens. |

Claude takes the files it changed in this session. For work from elsewhere, it takes what the unpushed commits, uncommitted changes and project notes say belongs to it, and asks when that is unclear. Asking for everything lists every change against the base.

## Layout

| Review width | Panes |
| --- | --- |
| Under 120 columns | The view on top, nvim below it. |
| 120 columns or more | The view on the left, nvim on the right. |

The width is the view's and nvim's together. Resizing the split, or the window, moves nvim to the other side when it crosses 120 columns; nvim keeps running, with its diff, cursor and comments. Zooming one of the two panes fills the tab with that pane alone, so a zoomed view moves nothing.

The view, top to bottom:

| Part | Shows |
| --- | --- |
| Header | `review <task> · since <default branch>`, then, with `task.steps` on, `N accepted` in green and `N to accept` in yellow for the task's subtasks. |
| Tabs | `all`, then each subtask with `task.steps` on, or each unpushed commit without, numbered, with its mark. Every tab is one that `←` `→` reach; a subtask without a commit is drawn muted beside them, with no tab. Subtasks already pushed stand after `all` as plain text, by number and branch: `subtasks 1–3 on main`. A subtask of several commits is named `subtask 3 · 2 commits`, one of its commits `subtask 3 · commit 1/2`, in the files panel and above the diff, where the short shas follow: `abc1234..def5678` for the subtask, `abc1234` for the commit. |
| Message | On a subtask of several commits, its title and its commits, one row each by short sha and subject; a click on a row, or `shift-→`, picks that commit, marked `▸`, and its body follows the list. On a subtask of one commit, or a commit without `task.steps`, its message: subject and short sha, then the body. On `all`, which subtasks or commits the diff covers. `m` hides it. |
| Files | `+N -N path` for the selected subtask, from its first commit's parent to its last commit, for the selected commit alone, or for the whole branch on `all`. `✓ read` marks a read file. |
| Keys | The keys for the panel in focus, or the result of the last action. |

| Mark | Subtask or commit |
| --- | --- |
| `○` | Planned, muted. It has no commit to select. |
| `◐` | In progress, with the commits it holds so far; without one, muted and not selectable. |
| `●` | Ready, waiting for your accept. |
| `✓` | Accepted: every commit in it. |

The panel in focus has a blue border. `tab` moves the focus from the tabs to the files to the diff and back to the tabs; `shift-tab` goes the other way. Going to the diff or back focuses the other herdr pane.

## Keys

| Where | Key | Action |
| --- | --- | --- |
| view | `←` `→`, `h` `l` | The previous or next subtask, all its commits as one diff. Subtasks without a commit are skipped; before the first is `all`. |
| view | `shift-←` `shift-→`, `H` `L` | The previous or next commit alone, on into the next subtask's commits; a subtask selected whole stands before its first commit. |
| view | `↑` `↓`, `j` `k` | The previous or next file. nvim shows it at once. |
| view | click | A tab selects that subtask, a file shows that file. The wheel scrolls the files. |
| view | `a` | Accept the selected subtask, every commit in it, or the selected commit, then go to the next subtask waiting; on an accepted one, withdraw the acceptance. |
| view | `r` | Mark the file read, or unread, and go to the next file. |
| view | `/` | Filter the files: words to keep, `!word` to hide. `Enter` keeps the filter, `Esc` clears it. |
| view | `m` | Hide or show the commit message, leaving the tabs. The review remembers it until it closes. |
| view | `Enter` | Go to the diff. |
| view | `tab`, `shift-tab` | The next or previous panel. |
| view | `?` | Show every key. |
| view | `q` | Close the review: the view and nvim. |
| diff | drag, `V` | Select lines. |
| diff | `c` | Comment on the line, or on the selection. |
| diff | `y` | Copy the selection to the clipboard; `yy` copies the line. |
| diff | `o` | Open the real file over the diff, at that line. |
| diff | `-` | Open the file's folder over the diff: neo-tree when installed, else netrw. |
| diff | `u` | Reload the diff after the file changed. |
| diff | `w` | Toggle line wrap. Wrap is on when the diff opens. |
| diff | `tab`, `shift-tab` | Back to the tabs, or to the files. |
| diff | `q` | Close the review. |
| opened file | `leader m` | Comment on the line or visual selection. |
| opened file | `ctrl-q` | Back to the diff. |

## Commits

| Selection | Files and diff |
| --- | --- |
| `all` | Every change since the base, uncommitted ones included. |
| One subtask | The subtask's files, and one diff from its first commit's parent to its last commit, while no other subtask's commit lies between them. A subtask whose commits lie apart in the branch is read one commit at a time. |
| One commit | Only that commit's files, and its own diff against its parent (`sha^..sha`). |

`a` on a subtask runs `kebbie accept <task> --subtask <id>`, on a commit `kebbie accept <task> <sha>`, each with `--withdraw` when it is accepted already. Accepting is yours alone: kebbie accepts it from the review pane because the pane runs under your own shell, and refuses it to a Claude. The marks are kebbie's own, the same as `kebbie subtasks --json` with subtasks and `kebbie accepted <task> --json` without. The view checks every two seconds and reads them again, with the files, once HEAD, the default branch, `git status`, a changed file or kebbie's marks moved, so an acceptance given or withdrawn elsewhere shows here too. Outside a task, the tabs are the unpushed commits and `a` accepts nothing.

## Behaviour

| Event | Result |
| --- | --- |
| The review opens | On the first subtask waiting for your accept, else on `all`. |
| A comment | Typed into Claude's input box as `path:line — text`, not submitted. Several pile up until you press Enter there. In a subtask's or a commit's diff, the line is that version's: `path:line in abc1234 — text`, or `in abc1234..def5678` for a subtask, the line as its last commit has it. |
| Saving a file opened with `o` or `-` | Reported to Claude as `path:lines — edited by me during the review` when you go back to the diff. Unsaved edits ask to be saved or discarded first. |
| Files change on disk | The view's list follows within two seconds. An open diff of the whole branch marks itself `changed on disk`; `u` reloads it. |
| A read file changes | It loses its `✓ read`. |
| A file read in one commit or subtask | Read there, and in later subtasks and `all` while no later change touched it. |
| A selected subtask or commit is rebased or amended away | The view goes back to `all`. |
| A copy over SSH | With no clipboard tool where nvim runs, `y` copies through OSC 52: herdr passes it to the terminal it runs in, which puts it on that machine's clipboard. Your terminal must allow OSC 52 writes; Ghostty does by default. |
| The view's pane closes from herdr | nvim closes with it. |
| Claude's pane closes | The review's state goes when the next review opens. |

## Opening automatically

With the plugin option `auto_open` on, the first file edit by a task's Claude in a session opens the split next to it without taking focus. Sessions in a main checkout never open one on their own. Closing the pane keeps it closed for that session. See [Configuration](configuration.md#claude-code-plugin-option).

## History split

`/kebbie:history-split` opens `tig` in a split next to the pane, for the branch's history.

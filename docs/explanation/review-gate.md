# The review gate

This page explains the commit form kebbie checks on every ready task, the assessment of whether its work needs a review, the reviewer gate, and what keeps a pass.

kebbie has two kinds of review, and they answer different questions. The review split is you reading the change. The reviewer gate is a second Claude reading it, with a verdict that holds the push until it passes.

## kebbie checks the commit form itself

kebbie checks each commit's form in code, whichever rules skill is in effect: a ready report is refused while a commit lacks a subject under 72 characters, a blank line and a body, and so is marking a subtask done. A ready report starts no Claude of its own, except the reviewer under `review.auto = "always"`: the rest of your rules skill is read in a full review, when you, the lead or [`review.auto`](#you-choose-what-a-suggestion-does) send the task to one.

The lead and kebbie itself push a task under your push permission once its commits hold that form, no test or lint run is owed on HEAD and its latest test run is not red, or once `kebbie approve` covers its commits.

## The reviewer gate holds the push until the code is right

A task in review, sent by you (`v` on the board, or `kebbie review`), by the lead, or by kebbie under [`review.auto`](#an-assessor-judges-whether-the-work-needs-a-review), waits under In review until a separate Claude has read it and given `verdict: ok` on the code its HEAD makes. Until then the board offers no push for it. The board, the phone's ready notice and the push itself ask one rule what holds a task, so a task under Ready to push is never refused for its review.

A full review reads the rules too. A task in review shows under Ready to push once the reviewer has passed its current code.

## A separate Claude reads it like a colleague

The task's own Claude has written the change and believes in it. The lead has the whole picture but also a stake in moving work along. A reviewer that starts fresh, with no part in writing the code, reads it the way a colleague would.

So the reviewer gets what a colleague would want and nothing more:

- the [`kebbie:review`](../../skills/review/SKILL.md) skill as its instructions,
- the commits against the default branch,
- the task's prompt and later messages, so it knows what was asked,
- your rules skill,
- the repo's `task.also_noticed`, which draws the task's scope: under `"backlog"` and `"ask"` a change the task did not need is a finding, and under `"fix"` a small fix in a commit of its own is not.

It runs with none of your own settings, hooks or plugins.

## The reviewer checks the docs too

In a repo with `docs.required`, the reviewer also reads the commits for what a user sees or does, and fails a branch that changes it without a word in the README or `docs/`.

kebbie hands it the docs the commits change, so it judges whether they describe the change rather than whether some doc moved. The reviewer, not a list of paths, judges what counts as user-visible, since a flag, a notice text or a config key can live in any file.

## The reviewer only reads

A reviewer that can edit will fix what it finds, and then nobody has reviewed the fix. A Claude reviewer gets Read, Grep, Glob and the shell for `git log`, `git diff` and `git show` alone, in `dontAsk` mode, with a hook that refuses every other command. Each git read runs with `--no-ext-diff --no-textconv` and `core.fsmonitor` off, so the repo's config cannot change the diff it reads.

A review profile that runs Codex runs `codex exec` in Codex's read-only sandbox: its commands can read but neither write nor reach the network, and it loads none of your Codex config, its MCP servers, plugins and rules included, and keeps no session file. The keeper starts it as it starts a Claude reviewer, from its own environment and with the `codex` on its own PATH.

Its findings go to the lead, which passes the ones that matter back to the task. The task fixes them and reports ready again, and kebbie starts the reviewer on the changed code.

## You choose the reviewer, and a second opinion holds nothing

The reviewer is a profile: `review.profile` names it, the built-in `reviewer` unless you pick a review profile of your own. A review profile takes only what a reader needs, its agent, model, effort and role, so no profile can hand a reviewer write access or permission rules. Its verdict is the one the push waits on. `review.for_claude` and `review.for_codex` name a reviewer for the tasks of one agent in its place, so a repo whose tasks run on both can have each reviewed by the other model; kebbie reads the agent from the task's own session record.

A second reviewer, on another model or another agent, often catches what the first misses. But two verdicts that both hold the push would make every task wait on the slower one, and a disagreement between them would have no owner. So `review.second` names a second opinion that never holds the push: its points go to the lead, which weighs them and passes on the ones that matter, as it does with a review's findings. You ask for it per task with `s` or `o` in the `v` menu, or have it run with every review.

The assessor, the rules check and the comment reader keep running the built-in `reviewer`, whichever profile `review.profile` names.

## A pass belongs to the code

A pass belongs to the code, not to the commits. A clean rebase, a reworded message or a squash keep the pass, because the code is the same. That holds also when the rebase changes the diff, as when main made one of the same edits, took in one of the commits or renamed a file: kebbie asks git whether the branch is exactly what a clean merge of the reviewed commits gives. A changed line does not keep the pass, nor does a resolved conflict: the row shows `review stale`, and the reviewer runs again when the task next reports ready.

So you can tidy history in the push window without paying for a second review.

Findings belong to the commits instead, since a reworded message can be what they asked for. Any change to the commits, a reword included, makes them stale, and the reviewer reads the branch again when the task next reports ready, also while its CI runs.

A review read again is a re-review, not a fresh read. Its brief quotes the reviewer's earlier verdict and the delta from the sha it read to the sha now: the git range-diff, which pairs the commits across an amend or a rebase, then the code diff between the two when the branch was not rebased, since after a rebase that diff would carry what landed on the default branch. A review read again on the same code, after the tests it asked for, gets its earlier verdict too, with no delta. The reviewer first checks each earlier finding at its line, then reads the delta and the callers of every function it changes in full. Code the delta leaves alone keeps the reading it had, so the same code does not come back with new findings each round. A first review tries every changed function against its edge cases before its verdict, so nothing is left for a later round.

kebbie sends a review back by itself twice in a row when each verdict finds something new: a finding at a `file:line` no verdict in the count named before, or a finding with no place at all. A verdict that only names the same places again goes back without counting, up to four automatic reruns in all. When a third verdict with new findings, or a fifth verdict of any kind, is stale too, it stops: the task waits under Needs you, and the push no longer waits on that review. Its row says how far it got and the ways on, such as "review stopped after 3 rounds: all 4 findings fixed, 37 lines changed since the last review · p pushes without a reviewer's pass, v then l sends it to a last review". The findings count as fixed once commits changed after the verdict that named them; on the same code the row says they are still open. The lines changed are counted from the sha the last review read, and left out after a rebase, whose diff would carry what landed on the default branch. Sending it to review again, by you with `v` or `kebbie review` or by the lead, or a pass starts the count over.

A last review is the third way on, yours alone: `v` then `l`, Last review, or `kebbie review --last`. The reviewer gets its last verdict and the delta since, and checks only whether each of those findings is fixed. It gives no new points, and kebbie leaves out any finding at a place the last verdict did not name. A pass lets the task through as any pass does. A verdict with findings that still stand keeps it under Needs you with what is left, such as "last review: 2 findings still open, first src/pay.rs:41 — books twice.", and kebbie sends it back no more: you push it without a pass, or send it to a last or a full review again.

## Test runs are recorded, not repeated

A task's Claude runs the tests related to its change before it reports ready; the full suite is CI's job after the push. A repo whose suite runs in minutes can ask for the full suite on HEAD before every ready report instead, with [`tests.before_push`](../reference/configuration.md#ci-updates-and-the-keeper). kebbie records each of those runs from the task's hooks, with its command, its result and the commit it ran on, so nobody has to run them again to know they passed.

The reviewer gets every run on the code under review in its brief, one line per command and test command in it, with how many runs passed and failed and the newest result. Only when none ran on that code does it get the newest older ones instead. It treats a failed run, or no passing run on the reviewed code, as a finding. A run whose result kebbie could not see counts as no run.

A branch of several commits also gets one line per commit, with the newest result of each command that ran on that commit's own code, so a task that tested each commit in turn (each checked out with `git checkout --detach` or `git reset --keep` in a shell command of its own, the tests in the next) shows a run on each. A test run followed in its own line by a command that checks out other code is recorded as unknown, never as a run on the commit the line ends on. A run counts for every commit with the same tree, so a reworded commit keeps its run. After a rebase onto the default branch, such as the one a push makes, a run also counts for each commit before the branch's last whose own change and every change before it on the branch are the ones the run held: a clean rebase keeps the part ends' runs, while the branch's last, which holds what the rebase put together, needs a run of its own. Where kebbie tests each commit itself ([`tests.per_commit`](../reference/configuration.md#ci-updates-and-the-keeper)), its result for a commit shows on that line too, and a pass there covers the commit as a passing run of the task's does. The line marks each commit that ends a part, the last of its subtask's commits and the branch's last: a missing passing run there is a finding, and a commit inside a part needs none. Commits bound with `kebbie order group` go out together, so the line names each commit's group, and a subtask's last commit that a later commit of its group follows ends no part, since a push cannot stop there.

The brief also tells a missing record from a missing run. When the task's hooks run a kebbie that is no longer installed, or the hook that records runs never ran in the task, the reviewer is told the record is missing, so it does not take that as proof that no test ran. A command that looks like a test run but is not in [`task.test_commands`](../reference/configuration.md#keys) is named too. When the repo lists its test commands there, the brief names them, so a finding that asks for a test run asks for it through them.

A review that asked for tests does not wait for a code change. When the task records a passing run after the verdict on any commit under review, the branch's last or a commit that ends a part, it goes back to the reviewer by itself, and the lead hears the new verdict.

## The row shows the latest run

The board's task row and the push window show the latest run:

- green when it passed on the code the branch holds now,
- yellow once a commit changed the code after it,
- red when it failed,
- peach with `?` when kebbie saw the run but not its result.

Like a pass, a run belongs to the code, so a clean rebase or a squash keeps it current. See [`kebbie evidence`](../reference/commands.md#kebbie-evidence-name---json).

## An assessor judges whether the work needs a review

A full review costs a Claude run and some waiting, so not every task gets one. Whether one pays is a judgement of the work, not of its file names, so under `review.auto` `"run"` or `"require"` a short, read-only assessor makes it on a ready report. Under `"suggest"`, the default, no assessor runs: a review waits for you or the lead to ask for one. Under `"always"` no assessor runs either, because every ready task gets the review. It is a fresh Claude, started by the keeper from its own environment, that never wrote the code.

It reads the task's whole work since it started, the subtasks already pushed included, with what kebbie measured: the files and lines changed, the test files, migration and schema files, and the number of commits. Its instructions, `roles/review-assess.md`, name what makes work worth a second reading: its size, its complexity, many tests changed, the database, business logic such as money or permissions, security, and agent instructions.

Its answer is one line in your terms, such as `review suggested: changes how VAT is rounded and its tests` or `no review: wording in two templates`. A suggestion reaches the lead as a message, never the task's row on the board; only an assessment that holds the push shows there, as `review being assessed`, while it runs. An assessor that gives no answer leaves `review not assessed`, which counts as a suggestion, never as no review.

## A reader weighs every check a task asks of you

A task asks you to check something with `kebbie ask --verify`, `kebbie report --verify-after-push` or a stage's `:verified:`. Before it reaches you, a second short, read-only Claude, started by the keeper like the assessor, weighs it by `roles/verify-weigh.md`: a check is yours only when only you can see it, in your own work as it runs. One a probe could make, or one on something you would first have to create, goes back to the task with the reason, and the same words are refused at once from then on. A check naming a mockup or a page published for the task, or a page on a bare address (localhost, an IP, a `.local` name), which answers only while the task serves it, is refused without a reader. A reader that gives no word lets the check through.

## You choose what a suggestion does

[`review.auto`](../reference/configuration.md#review-and-docs) decides what kebbie does with work the assessor says needs a review:

- `"suggest"`, the default, assesses nothing and starts nothing: you or the lead send a task to review with `v`.
- `"run"` starts the reviewer by itself and lets the push go meanwhile.
- `"require"` holds the push from the ready report on, through the assessment and the review, until the assessor says it needs none or the reviewer passes. The task waits under In review meanwhile.
- `"always"` asks no assessor: every ready report sends the task to review and holds the push until the reviewer passes, so nothing reaches Ready to push without the green check. Withdrawing it with `v`, or a review kebbie stopped sending back, lets the push go as under `"require"`.

## A finding only you can settle

Sometimes the code is right if you meant it, and the reviewer cannot tell from the conversation whether you did. The reviewer marks such a finding `confirm:`, a hunk outside the task `scope:`, and a test or docs gap the task cannot close `gap:`. kebbie's investigator reads each first; with it off (`investigate.profile = "none"`), or when it cannot decide, a verdict whose every finding is marked comes to you under Needs you:

- Confirm passes the review on the code it read, with your words kept in the verdict. The task hears them and changes nothing.
- Change it sends your comment to the task, which reworks it and goes back to the reviewer.

`kebbie review --confirm <task> "<your words>"` does the same as Confirm from your terminal. The lead cannot answer it for you: it has the finding [investigated](obstacles-and-findings.md#review-findings-are-resolved-not-passed-along) and brings you what it found, such as your own words on it in the task's note, beside the question.

## Only you take a task out of review

You can take a task back out with `v` and then `v`, Withdraw from review, or `kebbie review --withdraw`. A review kebbie stopped sending back needs no withdrawing: `p` asks "Push without a reviewer's pass?" and opens the push window on `y`. Only you can withdraw: neither the lead nor a task can talk its way past the gate. The assessor leaves a task you withdrew out until you send it again.

The gate also carries push permission. On the Areas page, `a` lets kebbie push every ready task in a repo, reviewed or not; a review you asked for holds its task until it passes. See [Let kebbie and the lead push](../how-to/let-the-lead-push.md).

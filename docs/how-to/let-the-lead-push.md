# Let kebbie and the lead push

Let kebbie push your ready tasks without you, and the lead too, under a permission you can take back at any time.

## On your word

Ask the lead in its chat, or from your paired device: "push billing". kebbie gives the lead a permission for that one push, in a repo with no permission too, and takes it back when the push lands or leaves the line. Its commits are checked as below. See [Your word in the lead's chat](../explanation/trust-boundary.md#your-word-in-the-leads-chat).

## One task

1. Select the task on the board.
2. Press `a`.

kebbie now pushes the task itself once it reports ready with its commits in the commit form, no test or lint run owed and its latest test run green, and through any review the task is in.

- If you want the permission back, press `a` again. `done`, `drop` and `reset` take it back too.
- If a fix routine has `push = true`, each of its runs' tasks gets this permission when the run starts. See [Routines](../explanation/routines.md#the-push-exception).

## Every ready task in a repo

1. Press `3` on the board for the Areas page.
2. Select the repo's area.
3. Press `a`.

kebbie now pushes any ready task in that repo itself, reviewed or not: a review is optional. A task you send to review with `v` waits for its pass first.

- If you want the permission back, press `a` on the area again.
- If you run without the vault, there is no Areas page: it needs the vault.

## What still holds

- kebbie's own check of the commit form and the test runs, or the lead's `kebbie approve`, must hold for the commits kebbie pushes; the lead may still push such a task itself, and reads the diff before it does.
- kebbie pushes a task under a permission itself as soon as it reports ready and its commits pass that check: it joins its repo's push line, which rebases and pushes it with no test run, holds it behind the other half its ready report names, and watches CI. The lead hears what went out and need not be awake.
- A ready task kebbie cannot put in the line says why on its row, `not pushed under your permission yet: <why>`, such as the lint run it owes on HEAD, and the keeper's log holds the same line. kebbie tells the lead and the task each such reason once, and puts the task in the line itself as soon as the reason is gone. A reason that only waits, such as a stage held until the one before it is met, stands on the row and in the log alone; a task in review or with a question to you keeps the row it has for that.
- A push of kebbie's that fails or leaves the line is kebbie's to get going again, and it reaches you under Needs you with the reason after 30 minutes. See [The line waits for its head](../explanation/trunk-based.md#the-line-waits-for-its-head-up-to-a-point).
- A task whose question to you waits for your answer is pushed by you alone: it cannot report ready while the question is open on the board, nor while a question a later report or turn took off the board unanswered still holds its push: kebbie tells it to ask that question again, so it waits on the board where you can answer it. If such a question remains from before the task last reported ready, or kebbie's own question about it is open, it waits for you under Ready to push, marked `a question of its waits for your answer, so only you push it`. A question the lead settled with `kebbie decide` or marked answered counts as answered.
- A ready task without a permission waits for you under Ready to push. One under a permission stands under Going out, marked `kebbie pushes it under your permission`, with no read count, subtask to accept or yellow under its row: accepting is the lead's and pushing kebbie's there, unless [`task.require_accept`](../reference/configuration.md) is on, which leaves accepting to you. Your phone hears `is ready to push` only of a task that waits for you.
- After every push the lead is told which commits landed.
- The same permission lets the lead [stage](try-a-task-before-pushing.md) a task on local main in a repo that turns on `worktree.stage_on_main`.
- Tasks never push, whatever the permission.

See also: [The trust boundary](../explanation/trust-boundary.md).

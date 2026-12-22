# Send a task to review

Hold a task's push until an independent, read-only reviewer has passed its code, and ask a second reviewer for its opinion when you want one.

Under `review.auto` `"run"` or `"require"`, an assessor judges on a ready report whether the work needs a review, and the lead hears `review suggested: <why>` when it does; under `"require"` the task waits under In review until the assessor has answered. See [An assessor judges whether the work needs a review](../explanation/review-gate.md#an-assessor-judges-whether-the-work-needs-a-review).

1. Select the task on the board and press `v`. A menu opens:

   ```
   ╭ review · billing-vat ──────────────────────────────────────────────╮
   │ 3 commits since main · assessor: review suggested, touches money   │
   │                                                                    │
   │ ▸ Review                                                         v │
   │   reviewer · claude · opus · max                                   │
   │ ↑ ↓ choose · ⏎ run · esc close                                     │
   ╰────────────────────────────────────────────────────────────────────╯
   ```

   Press `v` again, or run:

   ```bash
   kebbie review billing
   ```

   The task moves to In review. Its push waits.

2. Wait for the verdict. The row shows `reviewed` on a pass or `review: N findings`.

   On findings, the lead passes the ones that matter to the task, which fixes them and reports ready. kebbie then reviews the changed code again.

3. Press `p` once the task shows under Ready to push.

## Choose who reviews

The reviewer is the review profile `review.profile` names, the built-in `reviewer` unless you pick another. Its verdict is the one the push waits on. To have each task checked by the other model, pick `review.for_claude` and `review.for_codex` too: a Claude task then waits on the reviewer `review.for_claude` names, a Codex task on `review.for_codex`'s.

1. Add a review profile: on the Settings page (`,`), go to Profiles, press `n`, and answer Review to "What is it for?". See [Add a review profile](give-tasks-a-profile.md#add-a-review-profile).
2. On the Settings page, select `review.profile` under Review & docs and press `⏎`. The pick lists review profiles only.

Or set it by hand:

```toml
[review]
profile = "careful-review"
```

## Pick the reviewer's model

`review.model` sets the model of the reviewer `review.profile` names, ahead of the model in its profile:

```toml
[review]
model = "opus"
```

`m` on that profile's row on the Settings page writes it.

## Ask for a second opinion

A second opinion is another review profile reading the same commits, for example one that runs Codex. It never holds the push: its points go to the lead, which passes them to the task as it does a review's findings.

1. On the Settings page, select `review.second` and press `⏎`. Pick a review profile, or Always to run it with every review.

   ```toml
   [review]
   second = "codex-review"
   ```

   `"always codex-review"` runs it with every review.

2. Press `v` on a task. The menu now offers:

   - `s` Review with a second opinion: the reviewer, and the second opinion beside it.
   - `o` Second opinion only: the push still waits on the reviewer when the task is in review.

   Or run `kebbie review --second billing`, or `kebbie review --second-only billing`.

3. Read the points. The task's panel shows `second  codex-review reading…` under its review line while it reads, then what it found, such as `second  codex-review: no points` or `codex-review: 2 points`, marked `(stale)` once the task's code moves on. The points go to the lead, which passes the ones that matter to the task. Press `v`, then `i`, to page through them yourself.

The points are `second-opinions/<task>@<repo>.md` in the state directory, in the same shape as a verdict.

## Hold changes that leave the docs behind

In a repo with `docs.required`, the reviewer also checks the docs. When the commits change what a user sees or does and touch no README or `docs/` file, the verdict is `changes` with a finding such as:

```
- src/peers.rs:88 — documents nothing for the new `--json` option of `kebbie peers`; update docs/reference/commands.md (keep-docs).
```

See [Keep docs in step with changes](keep-docs-in-step.md).

## Read the verdict

Run `kebbie review --show <task>`. It prints `ok` or `changes`, the sha the reviewer read, and the findings with `file:line`, bugs first, then the second opinion's points when one ran. The task reads its own with `kebbie review --show` from its worktree, outside its sandbox; the file itself, `verdicts/<task>@<repo>.md` in the state directory, is hidden from a sandboxed task.

## Take it back out

Press `v`. On a task in review the menu's first answer is Withdraw from review, so `v` again takes it out. Or run:

```bash
kebbie review --withdraw billing
```

The reviewer stops, its verdict goes, a second opinion with it, and push is offered again. Only you can withdraw, and the assessor leaves a task you withdrew out until you send it again.

## When kebbie stops sending it back

After two rounds in a row with new findings, kebbie stops sending a review back by itself, and the task waits under Needs you with a row such as `review stopped after 3 rounds: all 4 findings fixed, 37 lines changed since the last review`. From there:

- `p` asks "Push without a reviewer's pass?" and opens the push window on `y`.
- `v` then `l`, Last review, or `kebbie review --last billing`, has the reviewer check only the findings of its last verdict. A pass lets the task through; findings that stand keep it under Needs you, marked `last review: 1 finding still open, first <the finding>`.

## Let kebbie start or require the review

To have the reviewer start by itself on work the assessor says needs one, set in `~/.config/kebbie/config.toml` or a repo's own file:

```toml
[review]
auto = "run"
```

`"require"` also holds the push until the reviewer passes. `"suggest"`, the default, leaves the sending to you.

See also: [The review gate](../explanation/review-gate.md).

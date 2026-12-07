# Recipes

This page explains why the lead names a recipe for every task it starts, and where the choice is kept.

A recipe is the shape of a task: what it does first and where it stops for you. The lead picks one from its playbook, the skill [`kebbie:playbook`](../../skills/playbook/SKILL.md), before it starts a task.

## Nine shapes cover the work

| Recipe | When |
| --- | --- |
| `small-fix` | The prompt settles the change: one subtask, the fix with the test that goes red without it, no mockup and no plan. |
| `feature-with-ui` | A screen to design: a mockup shown to you first, each screen saying what it shows and what to judge there, which you comment in until you call it done, then the task's own plan from your reactions, then the build in subtasks of small commits. |
| `task-after-task` | It builds on another task's change, so it is queued until that one is on main. |
| `rollout-in-stages` | It must reach production in stages, such as an expand and contract rename: one task with [stages](../how-to/roll-out-in-stages.md), a push per stage once the stage before it is met. |
| `follow-up` | A comment on a pushed commit, or red CI after a push. |
| `research` | A question to settle before anything is built: a task of its own that ends with your choice. |
| `across-repos` | One change in several repos, as one task with a half per repo or tasks that wait for each other. |
| `waiting-on-outside` | The next step waits on a deploy, a release, a date or a person, so the task is parked or starts later. |
| `same-files` | It would change files a running task changes, so it waits for that task or joins it. |

Your yes is the gate on what is built, and your push is the gate on what goes out. A recipe never adds a gate of its own.

## Naming it is required, so it is never skipped

A choice the lead makes in its head leaves nothing to look at when the task goes the wrong way. So [`kebbie start`](../reference/commands.md#kebbie-recipe-task-recipe-why) refuses the lead a task without `--recipe "<recipe>: <why>"`, and lists the recipes when it does. A reminder in the lead's role can be overlooked on a busy turn; a refused start cannot.

You start a task by hand without one, and it shows no recipe.

## The board shows the shape, the note keeps the why

The recipe is the lead's, so the line under the task's row leaves it out: the task's panel shows `small fix` with the lead's why, and `kebbie status` names it for the lead. The board shows only how things stand now.

The why is history, and history lives once, in the task's note: the vault note when the task has one, else kebbie's own `notes/<task>@<repo>.md` in its state. kebbie writes the recipe, the assessor's word on the review and each obstacle's decision into the note's Decisions section itself, through the vault command for a vault note, and never asks the task to: a task's agent asked to record that its own work needs no review is refused by Claude's auto-mode check. When the vault cannot take a line, kebbie's own note keeps it and `vault.log` says why. The task writes its own decisions beside them as it goes: the mockup you approved, its plan's subtasks and why they changed. A Codex session has no vault tools, so for a Codex task the lead writes those.

## A correction has something to correct

When you tell the lead a task was done the wrong way, its recipe and why are on record: the signal it saw, and what it made of it. That is what the lead learns from. It does not rewrite its own rules; you change the playbook when the shapes themselves are wrong.

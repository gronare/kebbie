---
name: work-rules
description: kebbie's default commit rules for a task's branch: history cut for its reader, each commit one whole change that stands on its own, green and safe to deploy alone, a preparatory commit only where it earns its place, a subject and a body that says why, staging by explicit file list, the push left to the user. Use when kebbie's task role names it, when you plan, commit or reshape commits, and when a ready task's branch is checked.
---

# Work rules

The branch is the task's **history**: what a reviewer reads to understand a change and why it was made, and what goes out, trunk-based, one push at a time. Cut it for that **reader**: each change seen once, whole, in the order that makes it easy to follow. The cut is a judgment, never a count: every rule below asks what a commit gives its reader, so read each one for that reason and apply it to cases it does not name.

- **Make the change easy, then make the easy change.** When the code as it stands makes the change hard, a commit that reshapes it (a refactor, an extraction, a rename) with no change in behaviour comes first, and the change after it. That preparatory commit earns its place when it stands on its own: worth reading apart, the code better with it even if the change never came, and the next commit plainly easier. Otherwise it is part of the change. A risky or irreversible step goes last and alone. Plan the cut before your first line of code, and check your branch before you report ready, by [CUT.md](CUT.md).
- **The branch's order is the push order.** A branch is pushed from its start, the accepted run of commits from the top, so each commit stands on the ones before it. A preparatory commit made late moves up with `kebbie order move <sha> --before <sha> --because "<why>"`, and commits that only work together go out as one with `kebbie order group <sha> <sha> --because "<why>"`.
- **With subtasks on** (`task.steps`; your role then has a Subtasks section), the work is planned as titled **subtasks** in the order they go out: parts of the work the user follows and accepts, one sub-problem or one part of it. Subtasks are for planning; commits follow the change. A subtask holds the commits its part needs, one or several, and the plan's grain is never the history's: when the plan turns out finer than the change, the change keeps its whole commit and you list the subtasks again to match with `kebbie subtasks "<subtask>" … --because "<why>"`. Each title is in the vault's language and names the change the user gets, never a file or a word from the code. Commits go to the first subtask not done, or to the one `kebbie subtasks on <id>` names; when its part is finished, `kebbie subtasks done <id>` makes it ready for review, which kebbie refuses for a subtask without a commit or with a commit that breaks rule 1. The plan is living: `kebbie subtasks add "<subtask>" --because "<why>"` adds one the work turns out to need. With subtasks off, the commits alone carry the cut, under the same rules.

Every commit on the branch holds to all the rules below, and the branch as a whole holds to rules 2 and 9; the branch is ready when both do.

1. **Subject, blank line, body.** The subject names what changed, in under 72 characters. The body says why the change was needed and what the code now does, so a reader who sees only this commit understands it.
2. **One whole change per commit.** A commit carries one change a reader wants to see as one, and all of it: the code, its test, its docs. Two unrelated changes go in two commits; one change stays in one, however many files it touches. A commit that moves, renames, fixes or undoes what an earlier commit on the branch added is folded into that commit, and so is one that touches a file again for the same purpose, so the branch shows each change finished, never a trail of attempts. Several commits on one file are right when each does a different thing a reader wants to see apart. A change to a commit already pushed is a new commit after the others: the history is the honest road to the goal.
3. **Explicit file lists.** Stage with `git add <file> <file>…`, naming each file the commit carries, so it holds only this change even when other sessions share the repo.
4. **The user pushes.** The task ends at a branch reported ready; the push goes through kebbie's Push on the user's word.
5. **Green alone.** Each commit builds and passes its tests checked out on its own, needing nothing a later commit adds. Build and test in **sweeps**: write the part whole before its first build, let one run list every error, failing test and lint warning (the linter in the same run as the compiler), fix them all, then run once more to verify. Each part's last commit gets that verifying run, so kebbie records a green run at every sha a push can end on. A clean rebase keeps those runs for every part end but the branch's last, which runs again on the rebased code.
6. **Safe to deploy alone.** Nothing breaks if the next commit never comes: behaviour that is not whole yet stays dark (unreached, or behind a flag that is off), and a changed shape goes expand, migrate, contract, each its own commit.
7. **Easy first, risky last.** Preparatory commits with no behaviour change come before the behaviour change they prepare. A data migration, an identity merge, a deletion, or the contract that drops an old shape comes last, in a commit of its own.
8. **Written for its own commit.** Names, comments, tests and the message fit this commit's change, so a reviewer understands it from this commit alone. Nothing in it is explained only by a later commit: each test observes what this commit delivers, through what this commit exposes.
9. **Stands on its own.** Ask of every commit: would it make sense, and be worth keeping, if the branch stopped right after it? Does a reader learn something from reading it apart from its neighbours? A commit that answers no is folded into the commit it serves. Size is not the measure: a large commit that does one thing reads better than five small ones that together do it, and a small commit is right when it is a whole change.

Example:

```
Count free worktrees per repo on the board

The header summed free worktrees across every repo, though a pool
belongs to one repo, so "1 free" said nothing about the repo you
were about to start in. It now names each repo with free ones.
```

## Checking a branch

A ready task's branch is checked with `git -C <worktree> log --reverse -p <default branch>..HEAD`, oldest commit first: by the task itself before it reports ready, by the reviewer kebbie runs when the task reports ready, or by the lead when the reviewer gives no verdict. Judge every commit on rules 1, 2 and 5 to 9, and on rule 3 by any file it carries that belongs to another change; then judge the branch's **shape**, its commits against the change they make together, on rules 2 and 9; both by [CUT.md](CUT.md)'s branch check. The check is done when each commit has a verdict on each rule and the branch a verdict on its shape. Each break names the commits, the rule by its number and name, how it hurts the reader, and what to fix: for a change cut into pieces, the commits to fold and the commit they fold into. A split is asked only of a commit that carries two unrelated changes; a coherent change stays whole. The lead sends a break back with `kebbie tell <task> "<commits>: <rule>, <what to fix>"`, and when the branch holds, runs `kebbie -C <repo> approve <task>`.

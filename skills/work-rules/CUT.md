# Cutting the work into commits

"For each desired change, make the change easy (warning: this may be hard), then make the easy change" (Kent Beck). The hard part is the cut: which commits, in which order, each one a whole change its reader sees once and each one deployable alone. Plan it before the first line of code, and check the branch against it before you report ready.

## Plan the cut

1. **The deliverable.** Say in one sentence what the user gets when the last commit is out. Done when the sentence names a behaviour, not a file.
2. **What makes it hard.** Find the code that has to change shape before the change is small: a function in the wrong place, a name that will mislead, an interface the change cannot reach through, a table without the column. Each becomes a preparatory commit with no behaviour change when it stands on its own (rule 9); one that would only make sense beside the change is part of the change. Done when the behaviour change, written on top of them, would be a few lines and their tests.
3. **The risky steps.** Find what a revert cannot take back: a data migration, a merge of identities, a deletion, the contract that drops an old shape. Done when each is a commit of its own, placed last.
4. **Dark until whole.** A change too large or too risky to go out at once goes in parts; for each part, decide how it stays safe if the next one never comes: unreached until a later commit wires it in, behind a flag that is off, or a shape change split into expand, migrate and contract. A part with no reason to go out apart belongs with what uses it. Done when every commit answers "what does a user meet if only this much is deployed?" with "nothing broken".
5. **The list.** Write the changes in push order, one line each: the change and the test that shows it. A line is a change its reader sees whole, never a step of building one: a guide revised, a class built up, a fix and its test are each one line. With subtasks on, list the parts the user follows with `kebbie subtasks`: a subtask holds one line or several, and a line is never cut to match a subtask. With them off, the list is your plan, told to the lead. Done when every line would pass the branch check below.

## Check the branch

Read every commit, oldest first, and give each a verdict on each question. A commit that fails one breaks the rule in brackets.

- **Green alone** (rule 5): a green run is recorded at the sha of each part's last commit (`kebbie evidence`), or the review brief's line for the commit shows a passing run, which a clean rebase keeps for every part end but the branch's last, or `kebbie order` marks the commit `tests ✓` where kebbie tests each commit; a commit before a part's last is judged by its diff. Reading the diff, it calls nothing, and its tests expect nothing, that only a later commit adds.
- **One whole change** (rule 2): its subject names one change, every hunk serves it, and the change's code, test and docs are all in it.
- **Self-explanatory** (rules 1 and 8): the message, names, comments and tests make sense with only this commit and the ones before it in view; no name, parameter or test is there for a later commit.
- **Safe to deploy alone** (rule 6): with only the commits up to this one deployed, a user meets no broken path, and stored data stays readable by the code before it.
- **Ordered** (rule 7): a commit with no behaviour change sits before the behaviour change it prepares; a risky or irreversible commit sits last and carries nothing else.
- **Stands on its own** (rule 9): it would make sense, and be worth keeping, if the branch stopped right after it, and a reader learns something from it apart from its neighbours.

Then read the branch as a whole, its commits against the change they make together, for its **shape** (rules 2 and 9). The shape breaks when:

- several commits fragment one change, none of the early ones standing on its own;
- a later commit moves, renames, fixes or undoes what an earlier one on the branch added;
- one file is touched again and again for one purpose, such as a guide revised in five commits or a class built up step by step;
- the commit count is out of proportion to the change, such as thirteen commits for four Markdown files.

Done when each commit has a verdict on each question and the branch a verdict on its shape. Fix a break before you report ready: fold the commits that make one change into one, move a preparatory one up with `kebbie order move`, bind commits that only work together with `kebbie order group`, or split a commit that holds two unrelated changes by building its first half again from the commit before it. With subtasks on, list the subtasks again when the folded history no longer matches them.

## What a whole change looks like

- A docs audit fixing four guides: one commit per guide, each body listing what was wrong in it.
- A feature that needs a method extracted first: the extraction alone when it reads well and helps elsewhere, then the feature; never extraction, feature, then the method moved again.
- A rename the change needs across many files: a commit of its own, since a reviewer wants to skip it, then the change.
- A fix and its test: one commit.

## Ways to keep a change safe

- **Preparatory refactoring** (Martin Fowler): restructure until the change fits, as commits of their own with no behaviour change.
- **Tidy first** (Kent Beck): structure changes and behaviour changes go in separate commits, the tidying first when it makes the change cheaper.
- **Parallel change** (Danilo Sato): expand the interface to take both the old and the new shape, migrate the callers, then contract by dropping the old; three commits, the contract last.
- **Dark launch and feature flags** (Martin Fowler, Pete Hodgson): the new path runs, or sits ready, unseen by users until a later commit or a flag turns it on.

## Worked example: anonymous tracking

A task adds tracking of visitors who have not logged in. Cut so that each commit is a whole change that goes out alone, it takes five commits, in push order:

1. **Move the tracking code** to where both logged-in and anonymous requests reach it. A refactor: no behaviour change, the existing specs pass untouched.
2. **Attribute experiments before login**: an experiment assignment made before login is kept with the visitor. Its specs observe the assignment the server stores, which this commit exposes.
3. **Rotate the device id.** Standalone and server-side, so its specs read the id the server issues.
4. **Record anonymous interactions**: the page hands the client its device id and the client records what the visitor does, the first behaviour the user's analytics show. The handover is in this commit, since nothing else reads it.
5. **Record anonymous page views**, the same path for page views.

What a re-cut like this costs: each moved commit is built again from the commit before its new place, and specs written against the finished feature are rewritten so that each observes what its own commit exposes, as in 2 and 3, rather than behaviour that only 4 makes visible. The order holds when step 2 of the plan found every preparatory change; a preparatory change found during 4 moves up with `kebbie order move`.

## Sources

- Kent Beck, 25 September 2012: https://x.com/KentBeck/status/250733358307500032
- Kent Beck, *Tidy First?*, O'Reilly, 2023.
- Martin Fowler, An example of preparatory refactoring, 2015: https://martinfowler.com/articles/preparatory-refactoring-example.html
- Danilo Sato, ParallelChange, 2014: https://martinfowler.com/bliki/ParallelChange.html
- Martin Fowler, DarkLaunching, 2020: https://martinfowler.com/bliki/DarkLaunching.html
- Pete Hodgson, Feature Toggles, 2017: https://martinfowler.com/articles/feature-toggles.html

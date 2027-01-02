---
name: write-question
description: Write a question to the user, a choice or a check only he can make, so he can answer it on the first read. Use when you run `kebbie ask` or `kebbie ask --verify`, or name a check with `kebbie report --verify-after-push`, when the investigator writes an `ask`, and when the lead sends a question back to be asked again.
---

# Write a question

A **question** is read cold on the board or the phone, between other tasks, and answered from what it says alone. It asks him what is his (what he wants, a trade-off, a check only he can make) and gives him what he needs to answer, no more. Every word follows [the words the user reads](../playbook/WORDS.md).

## The shape

kebbie keeps a question's text as one line and shows it whole as the question's title when it fits in 300 characters, so the text reads as a title followed by a few sentences:

1. **The question first**, one short sentence ending in `?`: what he chooses, in his words.
2. **Context**, at most three plain sentences: what he needs to choose, said as what he sees or gets. What the task has built or tested so far stays out.
3. **A link**, when one helps him answer (a mock, a page): its address once, after the last sentence. A mock of several screens is named screen by screen in the context, in the order he steps through them, by the names on their guide lines (the skill `kebbie:playbook`, page MOCK.md).

Keep the text under 300 characters where you can; the phone then shows it whole at the top.

**Pictures**, whenever the options differ in what he sees (a look, a layout, a colour): one screenshot per option, `--image <n>:<path>` for option n, or `--image <path>` for one picture of the question. The board's question window shows the picked option's picture beside the options. A screenshot costs a minute; a look described in words makes him imagine it. The phone shows no pictures yet, so each option still says in words what he sees.

**Options**, two to four, each `<label>: <what he gets>`, for a clear-cut choice whose every way you can name. A choice that needs talking through (an outside supplier, the scope, a design direction, a cost, a legal weight) is no question: open a discussion with him in your Space, as your role says.

- The label is one to three words in the vault's language, a choice he would say ("Separate task", "In this task").
- What he gets is one sentence: what he will see or be able to do with that choice, and what it costs him, such as a later delivery.
- `--recommend` names the option you would pick; its reason is the option's own sentence, so the context needs none.

**A check** (`kebbie ask --verify`, `kebbie report --verify-after-push`) is one he alone can make, in his own work as it runs: his phone on a real page, his account. After a push, kebbie hands a `--verify-after-push` check to the task first, which runs what reaches the live deploy itself and asks him only what it cannot see. kebbie's reader sends back a check a probe could make, or one on something he would first have to create. It is one sentence: what to check and where, as a step he can follow ("Open the board on your phone and pull to refresh: the note line stays."), with the page's address after it. kebbie shows it as the whole question, with no words of its own around it. The reason you give with `--verify-after-push` sits under it on his card: one or two plain sentences on why only his eyes or hands can make it ("The board is encrypted all the way to your phone, so only your phone can show it."). kebbie sends back a check or reason that names commit ids or file paths and names, or holds backticks; what you ran stays in your report to the lead.

An example, in an English vault:

`kebbie ask --option "Yes: you can say 'start at 18:00' when you queue a task; this task reaches you later" --option "Not now: a queued task starts once the tasks before it are done" --recommend 2 "Start a task at a time you pick? This task makes a waiting task easy to read on the board."`

## Steps

1. **Name the choice.** Say in one sentence what he chooses and why it is his: it changes what he gets, what it costs or how long it takes. Done when the choice is his and not a question of method, which goes to the lead.
2. **Write** the question, the context and the options. Done when each option says what he gets, and the text follows the order above.
3. **Check** it against the words the user reads. Done when the question is the first sentence, the context is at most three sentences and names the task by its title, and no sha, path, flag, branch or kebbie term is left.

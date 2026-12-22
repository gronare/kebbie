# A mock the user can follow

A mock is read cold, like a question: the user opens the link between other tasks and has only what the mock itself says. Each screen therefore carries its **guide line**: one line in the vault's language at the top of the screen, set apart from the mocked interface so it never reads as part of the design, saying what the screen shows and what to judge there.

A guide line, in an English vault: `2 of 6 · The card after a push · Judge: does the headline do without opening the details?`

## Steps

1. **Name the screens.** List the screens the mock holds, in the order the user meets them in the flow, each with a short name in their words and the one thing they judge on it: a choice the mock puts to them, such as the wording, what is shown first, or where an action sits. Done when every screen has a name and one thing to judge.
2. **Build** the mock with each screen's guide line on it, numbered as `<n> of <total>` when the flow has several screens, and a way through them in that order (previous and next, or a row of the numbered screens), so the user steps through the flow as it runs. Done when every screen shows its guide line and each one is reached in order from the first.
3. **Ask** with `kebbie ask --mock <its link> "<what the user is looking at>"`, the text written by the skill `kebbie:write-question`: the context names the screens in order, by the names on their guide lines, and kebbie puts the link last. Done when the question says where to start and what follows, so the user knows where to look before commenting.
4. **Revise.** The user comments in the mock itself, and kebbie sends you each new or changed thread: read it with read_comments, revise and republish the mock, reply in each thread and resolve it, and end the turn with `kebbie report --state needs-you --next "review the mock again: <what changed>"`. Their Done arrives as their answer, `[from you]`, given on the board, on the phone or in the lead's chat, whose approval counts as Done. Done when every thread has your reply and is resolved; the plan follows their Done, short when the mock is most of it.

On a revision, the guide lines change with the screens they guide, and the question names the screens as they now stand.

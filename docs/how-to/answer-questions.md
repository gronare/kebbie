# Answer a task's questions

Answer the questions your tasks ask through the board, each with options and a recommendation, all in one window.

![Answering a task's question in the inbox; the task lists its steps, builds them and the reviewer passes them](../assets/clips/answer-questions.webp)

1. Press `i` on the board. The inbox opens with the waiting questions on the left and the selected question's detail or plan in the middle.

2. Pick an option with `↑` `↓` or `j` `k`. In a plan, `←` `→` pick too. The cursor starts on the recommended one, marked `recommended`, so `⏎` alone sends it once the window has been open half a second.

3. To add a comment, start typing, or press `tab` to reach the comment field.

4. Press `⏎`. The answer reaches the task as `[from you] <answer>`, and the lead gets a copy.

If the options differ in how something looks, the task can give each its screenshot: the picked option's picture shows beside the options, and `f` shows it over the whole board.

If no option fits, select "In my own words" and write the answer as the comment. The task follows words that tell it what to do. When your words ask it something, it answers with a new question on the board before it writes code.

If a task asks for a key, such as an API key, the question reads `Fill in <NAME>: <what it is for>`. Choose Fill in, paste the key into the field, which shows only dots, and press `⏎`; or choose Decline. The key reaches the task's commands as `$NAME`, and the task hears only that it is set. On your phone, Fill in opens a one-line password field and a Set button: the key is sealed to the machine alone, and neither the hub nor your other devices keep it. A key over several lines, such as a PEM key, goes in on the board. A phone the machine has not approved yet offers only Decline.

If it is a plan, its text is the task's brief for you, in your vault's language: one sentence on what you approve, then what you get, what it costs, what is left out and what is already decided. The whole plan is below it on the board, and behind Read the whole plan on your phone. Each web address the question, its answers or its plan names, such as the link to a mockup you are asked to approve, gets a row of its own under the question, mocks first, so you click it without searching the plan; a link with its row is left out of the question's text and its answers, so you meet it once; your phone shows them as links on the question. The options are approve, approve with a comment, ask for changes, and reject with a comment. Approve then asks once more: press `y` to send it, or any other key to go back.

If a task shows you a mockup, it waits as **Mock to review** under the task's row rather than as a question, with the threads you left open in it. Press `⏎` on the task and `o` to open the mock, then comment in the mock itself: the task gets each new thread from kebbie, revises the mock and answers you in the thread. The mock stays there while the task revises it, through the threads kebbie sends and the lead's messages. When the mock is what you want, press `y` in the same menu, or Done on your phone, or tell the lead so in its chat ("Approved" is enough), and the task writes its plan from it.

If a plan, or a question taller than its window, does not fit, `PageUp` and `PageDown` scroll it, in every question window.

If you want the asking task's Space, press `g`. What you type into the task's pane while its question or mock waits is your answer: kebbie keeps your words as it, the question leaves the board, the lead gets a copy, and no push waits on the question any longer. When you settle the question in some other way, close it on the board with:

```bash
kebbie answered billing
```

The question then shows `answered through the lead` and stays on the board until the task moves on, so if the task waits for your own word after all, your answer on the board still reaches it as yours.

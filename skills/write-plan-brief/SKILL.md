---
name: write-plan-brief
description: The decision brief a plan's approval question carries, written for the user in the vault's language: one line on what they approve, the situation the plan deals with, then only the parts this plan has (what they get, what it costs, what is left out and why, what is already decided). Use when you ask the user to approve a plan with `kebbie ask --plan`, and when kebbie refuses a plan question.
---

# Write a plan's brief

The user approves a plan from its **brief**: the text of the `kebbie ask --plan` question, which the board shows above the four answers, with the whole plan behind a Read the whole plan link. They read it cold, often on the phone, between other tasks, and decide from it alone. The plan is written for the work; the brief is written for the decision.

`kebbie` is the absolute path your role names for it.

## The shape

```
<One sentence: what the user approves.>

<Two or three plain sentences: the situation the plan deals with, and why it matters.>

**<What you get>**
- <one fact>

**<A part this plan has>**
- <one fact>
```

- **The first line** is the question's title: one sentence of about 15 words saying what the user says yes to, as an outcome.
- **The situation** comes next, in a paragraph of its own with no heading: what happens today that the plan deals with, as the user meets it, and why it matters to them. The user reads the brief between other tasks and has forgotten the context; without this paragraph they cannot tell what the plan is about.
- **The parts** follow, each a bold heading on its own line with one to four bullets under it. What you get is always there; the others appear when the plan has something for them. A part the plan has nothing for is left out, heading and all.
  1. What you get: what the user can see or do once it is built, and **who it reaches** once pushed: everyone who runs the code (every install of a tool, every user of an app), or only the machines or accounts whose setting turns it on. Work this plan builds later goes here too, with when it comes.
  2. What it costs: risks, behaviour that changes or slows, and everything the user must do himself (a setting, a credential, a check on a device).
  3. What is left out: what the user might expect from this plan that it leaves out for good, or to another plan, each with why it is left out.
  4. Decisions already taken: each choice already made that the user may want to overturn, with its reason in a few words: the user's own answers, and calls on questions nobody left to the user. A limit the user set on who the change is for (only this machine, only behind a setting) is one of them, said with how the plan keeps it.
- **Open questions.** A question left open for the user goes to them with `kebbie ask` before the brief, and lands under Decisions already taken as their answer. A question the brief still names is said in full, with its options, so the user can answer it from the brief alone.
- **The language** is the vault's, which your role names: the headings and every line. English for an English vault or none. The interface's own English words (Approve, Read the whole plan) appear only quoted, as what the user sees.

| Language | The headings |
| --- | --- |
| Swedish | Vad du får · Vad det kostar · Vad som inte ingår · Beslut som redan är tagna |
| English | What you get · What it costs · What is left out · Decisions already taken |

Another language takes the same headings, translated.

## Steps

1. **Read the plan as the user.** List each thing they will notice: what they see, do, wait for or must do themselves, and who else gets the change once it is pushed. A push to the repo of a tool others install, kebbie's own among them, reaches every install on its next update, on by default unless a setting holds it back. Done when every part of the plan the user notices is on the list, who the change reaches is on it, and work they never notice (a refactor, a move, test setup, how the commits are split) is off it.
2. **Name the situation.** Write what the user meets today that the plan changes, in their words: what goes wrong, what they cannot do, or what they asked for and why. Done when someone who never saw the task can tell from it alone what the plan is about and why it matters.
3. **Sort** the list into the parts. Done when What you get has one to four bullets, every other part shown has one to four, each exclusion says why it is out, and a part with nothing in it is gone.
4. **Write** in the vault's language, in **plain** sentences of about 15 words, one fact per bullet, naming things in the user's words. Done when the whole brief is under 200 words and every line holds:
   - the user's words for things, never an internal name (a function, flag, table, module, recipe or subtask) they did not use;
   - no commit id, sha, branch name, file path, command, code or date: those live in the plan;
   - no status report of what is committed or tested, and no count of commits or subtasks.
5. **Ask.** With the plan written where your role says, put the brief on stdin:

   ```sh
   kebbie ask --plan vault:Projects/<note>.md - <<'EOF'
   <the brief>
   EOF
   ```

   `--plan <file>` in place of `vault:<note>` for a plan file. Done when kebbie answers that it asked the user. A refusal names each thing to fix: fix those in the brief and ask again.

## Example

Not this, one paragraph written for the agent:

> Plan: add plan_brief::check to questions::parse on f33621d, refuse --plan text without a title/body split, update roles/task.md and the plan_step in src/peers.rs, then a CHANGES.md line. Approve?

This, for a Swedish vault:

```
Godkänn att en plan bara kan läggas fram med en kort beslutsbrief överst.

I dag ser du en plan som ett långt stycke skrivet för agenten, fullt av filnamn och commits. Du måste läsa hela planen för att veta vad du säger ja till.

**Vad du får**
- Varje plan börjar med en mening om vad du säger ja till.
- Under den står vad planen gäller och sedan bara de delar planen har.
- Det gäller varje installation av kebbie från nästa uppdatering.

**Vad det kostar**
- En uppgift som skriver en lång eller teknisk fråga får skriva om den.

**Vad som inte ingår**
- Planerna i valvet skrivs inte om, eftersom de finns kvar bakom länken till hela planen.

**Beslut som redan är tagna**
- Kebbie granskar formen men inte språket, så att granskningen alltid ger samma svar.
```

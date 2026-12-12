# Use your own commit rules

Make tasks commit the way your team does. kebbie leaves commit style to a skill: the task follows it, the reviewer checks a ready task against it, and `tidy` reshapes commits by it.

1. Write your rules: as a Claude Code skill, a plugin's or one in `~/.claude/skills` or the repo's `.claude/skills`, or as a Markdown file anywhere on disk. kebbie's default, [`kebbie:work-rules`](../../skills/work-rules/SKILL.md), is a starting point.

2. Name it in `~/.config/kebbie/config.toml` for every repo, or in a repo config such as `~/.config/kebbie/repos/app.toml` for one repo:

   ```toml
   [task]
   rules_skill = "my-rules"
   ```

   A file goes by its absolute or `~` path, such as `rules_skill = "~/code/team/RULES.md"`. The task gets its text in its role, and the reviewer in its brief.

3. Start a task, or restart a running one. New tasks follow the skill from their start, and a running task once it restarts. The reviewer checks by it from the next ready report.

- If the reviewer gives no verdict, kebbie asks the lead to check by the same skill.
- kebbie checks each commit's form itself whichever skill you use: a subject under 72 characters, a blank line and a body. The reviewer checks the rest of what your rules ask for.

## Reshape a task's commits

1. Press `t` on the board, or run:

   ```bash
   kebbie tidy billing "squash into one"
   ```

   The task's Claude reshapes its commits by the rules skill, keeping the final tree identical.

# Probes

A **probe** is a throwaway run that tests your change from outside: a scratch repo, a headless agent run, a fake task reporting to kebbie. Run one for what a test inside the repo cannot show, before you ask the user to check it.

Everything a probe writes stays in its own temp directory under `$TMPDIR`:

- `KEBBIE_STATE_DIR=<temp>/kebbie` for kebbie's state;
- its package locations there: `GEM_HOME` and `BUNDLE_PATH` for Ruby, `NPM_CONFIG_PREFIX` for Node, a virtualenv for Python;
- `HERDR_BIN_PATH=false` with `HERDR_SOCKET_PATH=<temp>/herdr.sock`, so no Space, pane or message reaches the user, the lead or another task.

A probe task is a worktree `wt1.<repo>` on a branch of a scratch repo there, with an origin cloned from the repo in your temp folder too; its origin takes a plain `git push` from the probe.

Done when the probe has run and the user's machine-wide state is as it was before it ran. kebbie clears your temp folder when the task ends; to remove a probe's folder sooner, name the literal path it printed, as on Claude kebbie refuses an `rm` on a path the shell computes (`$VAR`, `$(…)`, backticks).

## A dev server

Your worktree's dev server, for work you check in a browser, is `kebbie server` (`kebbie server --stop` stops it): it runs in the server tab of your Space on your worktree's port and prints the address, as herdr's pane commands are the user's and kebbie's. In a sandboxed task it puts the start to the user on your row; work on meanwhile.

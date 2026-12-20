# Probes

A **probe** is a throwaway run that tests your change from outside: a scratch repo, a headless agent run, a fake task reporting to kebbie. Run one for what a test inside the repo cannot show, before you ask the user to check it.

Everything a probe writes stays in its own temp directory under `$TMPDIR`:

- `KEBBIE_STATE_DIR=<temp>/kebbie` for kebbie's state;
- its package locations there: `GEM_HOME` and `BUNDLE_PATH` for Ruby, `NPM_CONFIG_PREFIX` for Node, a virtualenv for Python;
- `HERDR_BIN_PATH=false` with `HERDR_SOCKET_PATH=<temp>/herdr.sock`, so no Space, pane or message reaches the user, the lead or another task.

A probe task is a worktree `wt1.<repo>` on a branch of a scratch repo there, with an origin cloned from the repo in your temp folder too; its origin takes a plain `git push` from the probe.

Done when the probe has run and the user's machine-wide state is as it was before it ran. kebbie clears your temp folder when the task ends; to remove a probe's folder sooner, name the literal path it printed, as on Claude kebbie refuses an `rm` on a path the shell computes (`$VAR`, `$(…)`, backticks).

## A probe on another machine

A probe on another machine (`kebbie run --on`, a simulator, a browser or device driver) runs on a machine the user may be working at, and nothing of it stays in your temp folder. Before its first run:

- Read how the repo and the user's skills reach that device: the repo's docs and any skill named for the device, the browser or the platform. Its route is the one to take.
- Check the target holds what the measurement needs: the app installed, the account signed in, the data loaded. What only the user's own device or account holds is their check, asked with `kebbie ask --verify`, never a stand-in such as a fresh simulator.
- A probe that loads a machine the user works at (a simulator, a browser driver, a long build on their laptop) runs on the user's yes, asked once for the task with `kebbie ask`.

Each run:

- `kebbie run` sets no time limit, so give each run its own from your side: `timeout -k 20 120 kebbie run --on <machine> -- <command>`. The limit's SIGTERM reaches the command there as two Ctrl-C; `-k` ends `kebbie run` 20 s later, and the worker then stops the command once the link is gone.
- Stop a run that hangs, or shows nothing on the screen it drives, at once rather than wait out its limit.
- After each run, and before you go on or report, check that nothing it started is still running there: `kebbie run --on <machine> -- 'pgrep -fl "<what it started>"; ps -Ao pid,pcpu,comm -r | head'`, and stop what is left. kebbie stops what the command left in its own process group; a booted simulator, a driver or an app the system launched for it outlives that, and is yours to stop (`xcrun simctl shutdown <udid>`, `pkill -f <driver>`).
- One honest try per route: a route that gave no measurement is an obstacle, raised with what it printed and what you read, never a second run on the user's machine.

Done when the probe has measured or its route is raised as an obstacle, and every machine it ran on is as it was before, with nothing of it still running.

## A dev server

Your worktree's dev server, for work you check in a browser, is `kebbie server` (`kebbie server --stop` stops it): it runs in the server tab of your Space on your worktree's port and prints the address, as herdr's pane commands are the user's and kebbie's. In a sandboxed task it puts the start to the user on your row; work on meanwhile.

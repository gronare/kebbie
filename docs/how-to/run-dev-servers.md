# Run a task's dev server

Start a task's dev server and worker from the board, each on the worktree's own port, and open it from a link.

1. Set the commands in the repo config:

   ```toml
   # ~/.config/kebbie/repos/app.toml
   [worktree]
   dev_server = "bin/dev"
   dev_worker = "bin/jobs"
   ```

2. Give each worktree a port: `PORT=` in its `.env`, or a port in its setup note. The setup skill picks a free one.
3. Select the task on the board.
4. Press `w`.

The server starts in a `server` tab of the task's Space with `PORT` set, and a `web` line under the task links to it. The page the task names to test, with `kebbie report --test-url /orders/12/refund`, gets a `test` line of its own and is the task's first link.

- If you want to stop it, press `w` again.
- If a task needs its server to check its work in a browser, it starts it itself with `kebbie server`, in the same `server` tab on the same port; `kebbie server --stop` stops it. A sandboxed task's request comes to you as a question on its row instead: Start starts the server, Not now tells the task no.
- If you want the worker, press `b`. It starts and stops the same way.
- When the task is done, dropped or reset, kebbie stops its server and whatever else the task left running, such as a test preloader; on Linux the open task lists them under `runs` meanwhile.
- If a worktree has neither a `PORT=` nor a port in its setup note, no `PORT` is set.
- If you set the commands in `config.toml` for every repo, a command naming a path, such as `bin/dev`, applies only in a repo that has the file; elsewhere the task shows no server or worker line.
- If kebbie runs on a remote machine and your browser is on your laptop, see [Open dev servers from a remote machine](open-dev-servers-from-a-remote-machine.md).

## Change the link

The default link is `http://localhost:{port}`. Behind a proxy that serves each checkout by folder name:

```toml
# ~/.config/kebbie/config.toml
[worktree]
dev_url = "https://{worktree}.test"
```

`""` turns the link off. See [URL placeholders](../reference/configuration.md#url-placeholders).

## Rename the tabs

```toml
# ~/.config/kebbie/config.toml
[worktree]
server_name = "web"
worker_name = "jobs"
```

The names are also the Space's tags in herdr's sidebar while each runs.

The task's own tab carries the task's name, and the lead Space's tab is `kebbie`. kebbie names a tab only while it has herdr's number or a name kebbie's sidebar sync gave it, so a tab you renamed in herdr keeps your name.

# Parallel agent worktrees

Use one worktree per branch. Each worktree has its own Cargo target directory.
The [build and test instructions](../AGENTS.md#parallel-agent-worktrees)
apply to existing worktrees too.

## Check a branch

Run the check from the worktree you are handing back.

```sh
scripts/agents.py check --path .
```

The check compares commits since the common ancestor with local `main` and
includes staged, unstaged and untracked files. It rejects changes to protected
files and warns about new integration test binaries. It runs no test suites.

Use `--base REV` for work based on another revision. To include commits you
have made directly on `main` since the last push, compare with the remote
tracking branch after fetching.

```sh
git fetch origin main
scripts/agents.py check --path . --base origin/main
```

## Reuse a build on the shared host

The optional [worktree helper](../scripts/agents.py) keeps a warm build under
`OFFSCRIPT_AGENT_ROOT` (default `/data/ferro-agents`). Its copy-on-write
clones require a filesystem with reflink support. The integrator refreshes
the shared build with `scripts/agents.py golden`, which defaults to `main`.

```sh
scripts/agents.py create my-task
scripts/agents.py list
```

`create` starts the new branch at the commit used for the shared build.
Pass `--base main` to start at the current tip if the build is older.
`list` shows how many commits each managed worktree has ahead of local
`main`.

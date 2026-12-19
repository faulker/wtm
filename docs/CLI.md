# wtm CLI Reference

Every wtm subcommand, with JSON output for agents.

[Back to README](../README.md)

## CLI

Worktrees are addressed by branch name (or directory name when detached). Every command accepts `--json` for machine-readable output. Errors go to stderr as `{"error": "..."}` with a non-zero exit code.

```sh
wtm init [--force]                    # guided setup, writes .wtm.toml
wtm create <branch> [--from <base>]   # new worktree; creates the branch if needed, runs setup
wtm list                              # all worktrees with change/line counts and ahead/behind
wtm remove <name> [--force] [--delete-branch]
wtm rename <name> <new-name>          # rename a worktree: renames its branch and moves the folder
wtm status <name>                     # changed files in a worktree
wtm diff <name>                       # unified diff of uncommitted changes
wtm path <name>                       # prints the path, e.g. cd $(wtm path feature-x)
wtm config [show|get|set|unset|path]  # view and change settings
wtm upgrade [--check]                 # update wtm itself to the latest release
wtm mcp                               # MCP server over stdio
```

`wtm create` also pulls down remote branches: when the branch only exists on a remote, it creates a local tracking branch from it instead of branching off HEAD.

Everyday git, addressed by worktree name:

```sh
wtm commit <name> -m <msg> [-b <body>] [--paths a,b]   # stage (everything, or just --paths) and commit
wtm stash push <name> [-m <msg>]           # stash changes, untracked files included
wtm stash list|pop|apply|drop <name> [--index N]
wtm move-changes <from> <to>               # move uncommitted changes into another worktree (destination must be clean)
wtm pull <name> [--rebase]                 # fast-forward only unless --rebase
wtm push <name> [--force-with-lease]       # publishes with -u origin when no upstream yet
wtm switch <name> <branch> [--create]      # check a different branch out in the worktree; a remote-only
                                           # branch becomes a local branch tracking the remote.
                                           # --create makes a new branch off HEAD when it doesn't exist
wtm log <name> [-n <count>]                # recent commits (default 20)
wtm fetch                                  # fetch all remotes, prune deleted branches
```

Branches (repo-wide, not tied to one worktree):

```sh
wtm branch list                            # branches with checkout, tracking, last commit
wtm branch create <name> [--from <ref>]    # branch without a worktree
wtm branch delete <name> [--force]         # local only by default; refuses if checked out in a worktree
                                           # --remote also deletes it on the remote, --remote-only just there
wtm branch archive <name> [--undo]         # hide it from wtm's listings without deleting it
wtm branch rename <old> <new>
wtm branch upstream <name> <origin/ref>    # change which remote branch it tracks (--unset to stop tracking)
wtm branch log <name> [-n <count>]         # a branch's commits without checking it out
wtm cherry-pick --into <name> <commit>...  # apply commits into a worktree (--no-commit to load only)
```

Merging, rebasing, updating, and resolving conflicts:

```sh
wtm merge <source> --into <name> [--no-ff] # merge a branch into a worktree's branch
wtm rebase <name> --onto <branch>          # replay a worktree's commits on top of a branch
wtm rebase <name> --continue               # finish the rebase once conflicts are resolved
wtm rebase <name> --skip                   # drop the commit it stopped on and carry on
wtm rebase <name> --abort                  # abandon the rebase, restore the worktree
wtm update <name> [--autostash]            # refresh default from upstream, then merge it in
                                           #   (fast-forwards in place when already on default;
                                           #   --autostash stashes local edits first, reapplies after)
wtm conflicts <name>                       # list conflicted files in the worktree
wtm conflicts <name> <file>                # inspect one file's conflict hunks (ours/theirs, --json)
wtm resolve <name> <file> --ours           # take our side of the whole file
wtm resolve <name> <file> --theirs         # take their side
wtm resolve <name> <file> --both           # keep both, ours then theirs on separate lines
wtm resolve <name> <file> --both-reversed  # keep both, theirs then ours
wtm merge --into <name> --continue [-m ..] # finish the resolved merge, rebase, or cherry-pick
wtm merge --into <name> --abort            # abandon it, restoring the worktree
```

The same conflict flow covers five sources: `merge`, `rebase`, `update`, `cherry-pick`, and `stash pop` each report `conflicted` with the file list and leave the tree in place to resolve. `resolve` each file (or hand-edit it and `git add`), then finish: `merge --continue` completes a merge, rebase, or cherry-pick (it auto-detects which), while a resolved stash pop finishes with `wtm stash drop <name>` (the conflicting pop keeps the stash). `wtm list` reports `conflicted` and `in_progress` for a worktree stopped mid-operation. Every command takes `--json`, so an agent can drive the whole loop.

> **Mid-rebase, git swaps the two sides.** Rebasing replays *your* commits on top of another branch, so during a rebase `--ours` is the branch you are rebasing onto and `--theirs` is your own commit being replayed. This is the opposite of a merge, and it catches people out. The TUI's resolver labels both sides explicitly and flags the swap.


<div align="center">

# wtm

**A friendly git worktree manager, built for running AI agents on several branches at once.**

[![Release](https://img.shields.io/github/v/release/faulker/wtm?style=flat-square)](https://github.com/faulker/wtm/releases)
![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey?style=flat-square)
![Built with](https://img.shields.io/badge/built%20with-Rust-orange?style=flat-square)

<img src="docs/images/tui-worktrees.png" alt="wtm Worktrees tab" width="720">

</div>

## What it does

Git only lets you have one branch checked out per folder. A worktree is a second folder for the same repo, on another branch. wtm makes those folders, copies in files git ignores (like `.env`), runs setup (like `npm install`), and lets you commit, pull, push, and merge by worktree name instead of paths and flags.

Use it three ways: the TUI (`wtm`), a scriptable CLI with `--json`, or an MCP server (`wtm mcp`) for agents.

## Why use it

- 🎯 **Names, not paths.** Say `feature/login`, not a folder and a pile of flags.
- 🧩 **Setup is automatic.** Ignored files get copied and install commands run in every new worktree.
- ⌨️ **Made for agents.** Every command has `--json`, and the same operations are available as MCP tools.
- 🖥️ **One screen for it all.** Worktrees, changes, branches, stashes, and conflicts in a single TUI.

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/faulker/wtm/main/install.sh | bash
```

This installs `wtm` to `~/.local/bin`, checking the download against its SHA-256 checksum. It needs `git` on your PATH.

<details>
<summary>Other install options</summary>

- Set `WTM_INSTALL_DIR` to install somewhere else.
- Releases cover macOS Apple Silicon and Linux (x86_64 and ARM64). Grab a tarball from the [releases page](https://github.com/faulker/wtm/releases).
- Build from source (Rust, 2024 edition):

```bash
git clone https://github.com/faulker/wtm.git
cd wtm
cargo build --release
cp target/release/wtm ~/.local/bin/
```

</details>

## Quick start

1. Run `wtm` inside a git repo. A setup wizard runs the first time.
2. Press `n` to make a new worktree, `c` to commit, `o` to open it in your editor.
3. Press `?` for help on any screen, and `q` to quit.

<img src="docs/images/demo.gif" alt="wtm demo" width="720">

More: [User guide](docs/GUIDE.md) · [CLI reference](docs/CLI.md)

## Development

```bash
cargo build --release
cargo test
```

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for project layout and releases.

---

<div align="center">
<sub>Made by <a href="https://github.com/faulker">Winter Faulk</a> · <a href="https://github.com/faulker?tab=repositories">More projects</a></sub>
</div>

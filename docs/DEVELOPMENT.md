# wtm Development

Build, test, project layout, and releasing.

[Back to README](../README.md)

## Build and test

```sh
cargo build            # debug build
cargo test             # unit + integration tests (temp git repos, MCP stdio session)
cargo build --release  # optimized binary at target/release/wtm
```

## Project layout

```
src/git.rs      thin wrapper around the git binary (worktree/status/diff parsing)
src/config.rs   layered config: global file + repo .wtm.toml, location rules
src/settings.rs wtm config and wtm init commands
src/ops.rs      core operations shared by CLI, TUI, and MCP
src/conflict.rs conflict-marker parsing and hunk resolution (ours/theirs/both)
src/update.rs   GitHub release check and self-update
src/platform.rs opening files in the OS default app, system clipboard
src/cli.rs      clap definitions
src/output.rs   human vs JSON rendering
src/tui/        ratatui app (state, rendering, event loop)
src/mcp.rs      MCP stdio server (rmcp)
tests/          end-to-end tests against throwaway git repos
```

## Releasing

Pushing a `v*` tag (or running the Release workflow with a bump type) builds,
tests, and publishes all four binaries with a SHA-256 checksum file.

The macOS binaries are codesigned, and notarized, when the Apple secrets are
configured on the repository; without them the release still goes out, just
unsigned. See [macos-signing.md](macos-signing.md) for which
certificate to get and which secrets to set.

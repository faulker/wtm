# Sourced (hidden) by demo.tape. Builds a throwaway git repo with fake data and a
# `wtm` shell function that runs the built binary there, showing the temp dir as `~`.
DEMO_ROOT=$(cd "$(mktemp -d)" && pwd -P)
BIN="$PWD/target/release/wtm"
export GIT_AUTHOR_NAME=Demo GIT_AUTHOR_EMAIL=demo@example.com GIT_COMMITTER_NAME=Demo GIT_COMMITTER_EMAIL=demo@example.com
export GIT_CONFIG_GLOBAL=/dev/null XDG_CONFIG_HOME="$DEMO_ROOT/cfg" HOME="$DEMO_ROOT"
mkdir -p "$DEMO_ROOT/shop" && cd "$DEMO_ROOT/shop"
git init -q -b main . && echo "# shop" > README.md && echo "SECRET=demo" > .env && echo ".env" > .gitignore

printf 'worktree_dir = "sibling"\n\n[setup]\ncopy = [".env"]\n' > .wtm.toml
git add . && git commit -qm "Initial commit"
wtm() { "$BIN" "$@" 2>/dev/null | sed "s#$DEMO_ROOT#~#g"; }

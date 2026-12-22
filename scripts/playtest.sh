#!/usr/bin/env bash
# Play a frozen copy of a commit (default: the newest playtest-N tag, else main), so agent work in the repo never reaches the game:
# no shader hot reload from the repo, no rebuilt binary underneath it. Sessions and captures go to
# the copy, ~/linger-play/<commit>/. The windowed game takes the player's port, 127.0.0.1:47800.
#
#   scripts/playtest.sh [REV] [-- game args]
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
rev=$(git tag --list 'playtest-*' --sort=-v:refname | head -1)
rev=${rev:-main}
if [[ $# -gt 0 && $1 != -- ]]; then rev=$1; shift; fi
[[ ${1:-} == -- ]] && shift
sha=$(git rev-parse --short "$rev^{commit}")
play="$HOME/linger-play"
dest="$play/$sha"
if [[ ! -x $dest/linger ]]; then
  src=$(mktemp -d)
  trap 'git worktree remove --force "$src" >/dev/null 2>&1 || true' EXIT
  git worktree add -q --detach "$src" "$sha"
  # One target dir for every played commit, so building the next one is incremental.
  build="cd '$src' && CARGO_TARGET_DIR='$play/target' cargo build --release -p linger -p lingerctl"
  if ! pkg-config --exists alsa 2>/dev/null && toolbox list -c 2>/dev/null | grep -qw linger-build; then
    # This host has no alsa-lib-devel; the toolbox has what the build needs, and its binary runs here.
    toolbox run -c linger-build bash -lc "$build"
  else
    bash -c "$build"
  fi
  mkdir -p "$dest/scripts"
  cp "$play/target/release/linger" "$play/target/release/lingerctl" "$dest/"
  cp -r "$src/shaders" "$dest/"
  cp -r "$src/scripts/luau" "$dest/scripts/"
  # The exec below replaces this shell, so the trap would never run.
  git worktree remove --force "$src" >/dev/null 2>&1 || true
  trap - EXIT
fi
echo "playing $sha from $dest"
cd "$dest"
exec ./linger "$@"

#!/usr/bin/env bash
# Build everything: the game, lingerctl, relief and planet-hash, into target/<profile>/.
# Formats first: the baked planet is keyed by its sources' text, so formatting after a bake bakes again.
#   scripts/build.sh [profile]     (default: fast; release for timings)
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all
exec scripts/in-build.sh cargo build --profile "${1:-fast}" --workspace

#!/usr/bin/env bash
# Run a command where the game can be built: on the host if it has alsa-lib-devel, else in the toolbox
# `linger-build`, whose binaries run on the host.
#   scripts/in-build.sh cargo test --release -p linger-planet
set -euo pipefail
if [[ -z ${TOOLBOX_PATH:-} ]] && ! pkg-config --exists alsa 2>/dev/null \
  && toolbox list -c 2>/dev/null | grep -qw linger-build; then
  exec toolbox run -c linger-build "$@"
fi
exec "$@"

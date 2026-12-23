#!/usr/bin/env bash
# The gate every commit must pass: formatting, lints as errors, unit tests. About two minutes.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
scripts/in-build.sh cargo clippy --workspace --all-targets -- -D warnings
scripts/in-build.sh cargo test --workspace --quiet

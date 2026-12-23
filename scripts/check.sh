#!/usr/bin/env bash
# The gate every merge must pass: formatting, lints as errors, unit tests, with the test programs side by side.
# Code that has passed once is not checked again (only *.md may differ): --force checks it anyway.
set -euo pipefail
cd "$(dirname "$0")/.."
sources() {
  git ls-files -z --cached --others --exclude-standard -- ':!*.md' | sort -zu \
    | xargs -0 sh -c 'for f; do [ -f "$f" ] && sha256sum "$f"; done; true' sh | sha256sum
}
key=$(sources)
passed=target/check.passed
if [[ ${1:-} != --force && -f $passed && $(<"$passed") == "$key" ]]; then
  echo "check: this code has already passed"
  exit 0
fi
cargo fmt --all --check
scripts/in-build.sh cargo clippy --workspace --all-targets -- -D warnings
scripts/in-build.sh python3 scripts/run_tests.py
# Files that changed meanwhile were not what was checked.
[[ $(sources) != "$key" ]] || echo "$key" > "$passed"

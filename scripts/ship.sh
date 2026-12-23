#!/usr/bin/env bash
# Finish a piece of work: format, check, commit, merge to main, push. With --playtest also tag the next
# playtest-N, push the tag, and get Jeremy's copy built and its planet baked, so his first start is quick.
#   scripts/ship.sh -F MESSAGE_FILE [--playtest]     (-F may be left out if everything is committed)
# A minute or two, more with --playtest, less when this code has passed check.sh already: run it in the background. It stops at the first thing that is
# wrong, before anything is committed or pushed. New files must be `git add`ed first: it lists any it finds.
set -euo pipefail
cd "$(dirname "$0")/.."
stop() { echo "ship: $*" >&2; exit 1; }

msg='' playtest=''
while [[ $# -gt 0 ]]; do
  case $1 in
    -F) msg=${2:?-F needs a file}; shift 2 ;;
    --playtest) playtest=1; shift ;;
    *) stop "unknown option $1" ;;
  esac
done
branch=$(git branch --show-current)
[[ $branch == claude/* ]] || stop "on '$branch'; work on a claude/<topic> branch"
untracked=$(git ls-files --others --exclude-standard)
[[ -z $untracked ]] || stop "untracked files; git add or remove them first:"$'\n'"$untracked"
cargo fmt --all
if ! git diff --quiet HEAD; then
  [[ -n $msg ]] || stop "there are changes to commit; give the message with -F FILE"
  [[ -s $msg ]] || stop "the message file $msg is empty or missing"
fi
git fetch -q origin
git merge-base --is-ancestor origin/main HEAD || stop "origin/main has commits this branch lacks; merge it in first"
git merge-base --is-ancestor main HEAD || stop "main has commits this branch lacks; merge it in first"
if [[ -n $playtest ]] && git diff --quiet origin/main -- STATUS.md; then
  stop "STATUS.md is the same as on main; say what the playtest shows and what is next"
fi

before=$(git diff HEAD | sha256sum)
scripts/check.sh
[[ $before == "$(git diff HEAD | sha256sum)" ]] || stop "files changed while the checks ran; run it again"

git diff --quiet HEAD || git commit -q -a -F "$msg"
git push -q -u origin "$branch"
# main moves without being checked out, so no source file is touched and nothing builds or bakes again.
git push -q origin HEAD:main
git branch -f main HEAD
echo "ship: $(git log --oneline -1) is on main"

if [[ -n $playtest ]]; then
  last=$(git tag --list 'playtest-*' --sort=-v:refname | head -1)
  tag=playtest-$((${last#playtest-} + 1))
  git tag -a "$tag" -m "$(git log -1 --format=%B)"
  git push -q origin "$tag"
  echo "ship: tagged $tag; building Jeremy's copy and baking its planet"
  scripts/playtest.sh "$tag" -- --fly --headless --frames 2 --no-link --no-log >/dev/null
  echo "ship: $tag is ready: git pull --tags && scripts/playtest.sh"
fi

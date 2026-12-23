#!/usr/bin/env bash
# Finish a piece of work: format, check, commit, merge to main, push. With --playtest also tag the next
# playtest-N, push the tag, and get Jeremy's copy built and its planet baked, so his first start is quick.
#   scripts/ship.sh -F MESSAGE_FILE [--playtest --view 'GAME ARGS' --shows 'ONE LINE']
# (-F may be left out if everything is committed.) A playtest opens on what it is meant to show: --view is the
# game's arguments for that, such as '--fly --at site,40000,90,-30' or '--walk --yaw 200' (linger --help), and
# --shows is one line on what Jeremy will see there. Both are kept in the tag, and scripts/playtest.sh starts the
# game with them. Take the view with scripts/look.py first, so you know it shows the work.
# A minute or two, more with --playtest, less when this code has passed check.sh already: run it in the background. It stops at the first thing that is
# wrong, before anything is committed or pushed. New files must be `git add`ed first: it lists any it finds.
set -euo pipefail
cd "$(dirname "$0")/.."
stop() { echo "ship: $*" >&2; exit 1; }

msg='' playtest='' view='' shows=''
while [[ $# -gt 0 ]]; do
  case $1 in
    -F) msg=${2:?-F needs a file}; shift 2 ;;
    --playtest) playtest=1; shift ;;
    --view) view=${2:?--view needs game arguments}; shift 2 ;;
    --shows) shows=${2:?--shows needs a line of text}; shift 2 ;;
    *) stop "unknown option $1" ;;
  esac
done
if [[ -n $playtest ]]; then
  [[ -n $view && -n $shows ]] || stop "a playtest needs --view 'GAME ARGS' and --shows 'ONE LINE': where it opens and what is to be seen there"
  [[ $view == *--fly* || $view == *--walk* || $view == *--map* ]] || stop "--view must name the program: --fly, --walk or --map"
  [[ $view != *$'\n'* && $shows != *$'\n'* ]] || stop "--view and --shows are one line each"
elif [[ -n $view$shows ]]; then
  stop "--view and --shows go with --playtest"
fi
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
  git tag -a "$tag" -m "$(git log -1 --format=%B)"$'\n\n'"Shows: $shows"$'\n'"View: $view"
  echo "ship: tagged $tag; building Jeremy's copy and baking its planet"
  # The copy opens on the view, headless, before the tag leaves this machine: a view the game refuses is found here.
  if ! scripts/playtest.sh "$tag" -- $view --headless --frames 2 --no-link --no-log >/dev/null; then
    git tag -d "$tag" >/dev/null
    stop "the game did not start with the view '$view'; the tag is not made (the commit is on main)"
  fi
  git push -q origin "$tag"
  echo "ship: $tag is ready: git pull --tags && scripts/playtest.sh"
  echo "ship: it opens with '$view' and shows: $shows"
fi

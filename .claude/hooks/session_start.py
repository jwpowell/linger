#!/usr/bin/env python3
"""SessionStart (a new session or /clear): where the work stands, so Claude need not look it up.
Kept under 10,000 characters, past which the harness shows only a preview."""
import os
import pathlib
import subprocess

root = pathlib.Path(os.environ.get("CLAUDE_PROJECT_DIR") or pathlib.Path(__file__).resolve().parents[2])


def run(*cmd):
    try:
        return subprocess.run(cmd, cwd=root, capture_output=True, text=True, timeout=5).stdout.rstrip()
    except Exception:
        return ""


def git(*a):
    return run("git", *a)


branch = git("branch", "--show-current") or "(detached)"
ahead, behind = (git("rev-list", "--left-right", "--count", "HEAD...main").split() + ["?", "?"])[:2]
tag = (git("tag", "--list", "playtest-*", "--sort=-v:refname").splitlines() or ["none"])[0]
since = git("rev-list", "--count", f"{tag}..HEAD") if tag != "none" else "?"
dirty = git("status", "--short").splitlines()
planets = pathlib.Path.home() / ".cache/linger/planets"
baked = sorted(planets.glob("*.planet"), key=lambda p: -p.stat().st_mtime) if planets.is_dir() else []
games = run("pgrep", "-af", "linger .*--headless").splitlines()

print("Where the work stands (from .claude/hooks/session_start.py; no need to look these up again).")
print(f"Branch {branch}: {ahead} commits ahead of main, {behind} behind. Newest tag {tag}, {since} commits back.")
print(f"Uncommitted: {len(dirty)} files" if dirty else "Nothing uncommitted.")
for line in dirty[:15]:
    print("  " + line)
print("Baked planets, newest first: " + (", ".join(p.stem for p in baked) or "none"))
if games:
    print("Headless games running (another session's, unless you started them):")
    for line in games[:5]:
        print("  " + line[:150])
print("Recent commits:\n" + git("log", "--oneline", "-8"))
path = root / "STATUS.md"
status = path.read_text() if path.exists() else "(no STATUS.md)"
if len(status) > 7800:
    status = status[:7800] + "\n[Cut here: STATUS.md is too long for this hook. Read the rest, and shorten it.]"
print("\nSTATUS.md:\n\n" + status)

#!/usr/bin/env python3
"""What bash_guard.py lets through, refuses and moves to the background."""
import json
import pathlib
import subprocess
import sys

GUARD = pathlib.Path(__file__).with_name("bash_guard.py")
CASES = [
    # (what, input, expected)
    ("a short sleep", {"command": "sleep 20; cat x"}, "pass"),
    ("one long sleep", {"command": "sleep 45; cat x"}, "deny"),
    ("chained sleeps", {"command": "sleep 29; sleep 29; cat x"}, "deny"),
    ("a minute", {"command": "sleep 1m"}, "deny"),
    ("a counted loop", {"command": "for k in $(seq 30); do sleep 3; ping; done"}, "deny"),
    ("a loop that breaks when ready", {"command": "for k in $(seq 30); do sleep 1; ping && break; done"}, "pass"),
    ("a wait loop", {"command": "until ping; do\n  sleep 1\ndone"}, "deny"),
    ("a script being written", {"command": "cat > a.sh <<'EOF'\nwhile true; do sleep 60; done\nEOF\nls"}, "pass"),
    ("a sleep after a script is written", {"command": "cat > a.sh <<'EOF'\nls\nEOF\nsleep 40"}, "deny"),
    ("words in a message", {"command": "git commit -m 'a while ago the guard let a sleep by'"}, "pass"),
    ("a wait in the background", {"command": "sleep 300", "run_in_background": True}, "pass"),
    ("a long timeout", {"command": "make", "timeout": 300000, "description": "d"}, "move"),
    ("a long timeout in the background", {"command": "make", "timeout": 300000, "run_in_background": True}, "pass"),
    ("pkill -f", {"command": "ls; pkill -f linger"}, "deny"),
]
bad = 0
for what, inp, want in CASES:
    r = subprocess.run([sys.executable, GUARD], input=json.dumps({"tool_input": inp}), capture_output=True, text=True)
    got = {0: "move" if r.stdout.strip() else "pass", 2: "deny"}.get(r.returncode, "crash")
    if got == "move":
        new = json.loads(r.stdout)["hookSpecificOutput"]["updatedInput"]
        if new != {"command": "make", "description": "d", "run_in_background": True}:
            got = f"move, but to {new}"
    bad += got != want
    print(f"{'ok  ' if got == want else 'FAIL'} {what}: {got}" + ("" if got == want else f", wanted {want}"))
sys.exit(bool(bad))

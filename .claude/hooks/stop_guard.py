#!/usr/bin/env python3
"""Stop guard: don't end a turn idle while WORKLIST.md has open items ("- [ ]"). A line starting
"WAITING:" (for a playtest, or for something only Jeremy can do, or because he asked to stop)
lets the turn end."""
import json
import os
import sys

d = json.load(sys.stdin)
if d.get("stop_hook_active"):
    sys.exit(0)
root = d.get("cwd") or os.getcwd()
path = os.path.join(root, "WORKLIST.md")
if not os.path.exists(path):
    sys.exit(0)
lines = open(path).read().splitlines()
if any(l.startswith("WAITING:") for l in lines):
    sys.exit(0)
open_items = [l for l in lines if l.lstrip().startswith("- [ ]")]
if open_items:
    print(json.dumps({"decision": "block", "reason": "WORKLIST.md still has open items, so keep working: "
                      + open_items[0].strip() + " (add a WAITING: line if you are truly blocked on Jeremy)"}))

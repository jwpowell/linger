#!/usr/bin/env python3
"""PreToolUse guard for Bash: long jobs and waits go to the background, where the harness wakes
Claude when they end, instead of holding the turn so the person's messages queue behind them."""
import json
import re
import sys

d = json.load(sys.stdin)
inp = d.get("tool_input", {})
cmd = inp.get("command", "")
bg = inp.get("run_in_background", False)


def deny(msg):
    print(msg, file=sys.stderr)
    sys.exit(2)


# Only a real invocation (start of the command, or after ; & | ( or a newline), not text in a message.
if re.search(r"(^|[;&|(\n])\s*(sudo\s+)?pkill\s+(-\S+\s+)*-f\b", cmd):
    deny("pkill -f matches this shell's own command line and kills it. Kill by PID (ps, then kill PID).")
if not bg:
    if re.search(r"\b(while|until)\b[^\n]*\bsleep\b", cmd, re.S):
        deny("Wait loops hold the turn. Run the wait with run_in_background: true; you are woken when it exits.")
    m = re.search(r"\bsleep\s+(\d+)", cmd)
    if m and int(m.group(1)) > 30:
        deny("A sleep over 30 s holds the turn. Run it with run_in_background: true.")
    if (inp.get("timeout") or 0) > 150000:
        deny("Foreground commands are capped at about 2 minutes. Run this with run_in_background: true.")

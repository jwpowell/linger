#!/usr/bin/env python3
"""PreToolUse guard for Bash: long jobs and waits go to the background, where the harness wakes
Claude when they end, instead of holding the turn so the person's messages queue behind them.
A command with a long timeout is moved to the background as it is. A wait is refused, since the
job it waits for wakes Claude by itself. Try it: .claude/hooks/test_bash_guard.py"""
import json
import re
import sys

LIMIT_S = 30
LIMIT_MS = 150000


def deny(msg):
    print(msg, file=sys.stderr)
    sys.exit(2)


def without_heredocs(s):
    """The command without the text it feeds to files and programs: a script being written may sleep."""
    return re.sub(r"<<-?\s*(['\"]?)(\w+)\1([^\n]*)\n.*?^\s*\2[ \t]*$", r"\3", s, flags=re.S | re.M)


def slept(s):
    """Seconds of sleep in the command as written, `for _ in $(seq N)` loops multiplied out."""
    unit = {"": 1, "s": 1, "m": 60, "h": 3600}
    loops = [(m.start(), m.end(), int(m.group(1)))
             for m in re.finditer(r"\bfor\s+\w+\s+in\s+\$\(seq\s+(?:\d+\s+)?(\d+)\).*?\bdone\b", s, re.S)]
    total = 0.0
    for m in re.finditer(r"\bsleep\s+(\d+(?:\.\d+)?)([smh]?)\b", s):
        times = 1
        # A loop that breaks out waits for something that is usually quick; count one pass of it.
        for a, b, n in loops:
            if a < m.start() < b and "break" not in s[a:b]:
                times *= n
        total += float(m.group(1)) * unit[m.group(2)] * times
    return total


def main():
    inp = json.load(sys.stdin).get("tool_input", {})
    cmd = inp.get("command", "")
    # Only a real invocation (start of the command, or after ; & | ( or a newline), not text in a message.
    if re.search(r"(^|[;&|(\n])\s*(sudo\s+)?pkill\s+(-\S+\s+)*-f\b", cmd):
        deny("pkill -f matches this shell's own command line and kills it. Kill by PID (ps, then kill PID).")
    if inp.get("run_in_background"):
        return
    bare = without_heredocs(cmd)
    if re.search(r"\b(while|until)\b[^\n]*\bdo\b.*?\bsleep\b", bare, re.S) or slept(bare) > LIMIT_S:
        deny(f"This waits more than {LIMIT_S} s in all and holds the turn (chained sleeps are added up). If it waits "
             "for a background job, don't wait: do other work or end the turn, and you are woken when the job exits. "
             "To wait for something else, run it with run_in_background: true.")
    if (inp.get("timeout") or 0) > LIMIT_MS:
        # updatedInput replaces the whole input. No permissionDecision, so the changed call still goes
        # through the usual permission check.
        new = {k: v for k, v in inp.items() if k != "timeout"} | {"run_in_background": True}
        print(json.dumps({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "updatedInput": new,
            "additionalContext": "bash_guard moved this command to the background because its timeout was over "
                                 "2.5 minutes. You are woken when it exits; its output is not in this result.",
        }}))


main()

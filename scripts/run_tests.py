#!/usr/bin/env python3
"""Every test of the workspace, as `cargo test --workspace`, but with the test programs side by side: cargo runs
them one after another, and the slowest takes most of the time. scripts/check.sh runs it where the game builds."""
import json, os, subprocess, sys, tempfile, time

b = subprocess.run(["cargo", "test", "--workspace", "--no-run", "--message-format=json-render-diagnostics"],
                   stdout=subprocess.PIPE, text=True)
if b.returncode:
    sys.exit(b.returncode)
jobs = [("doc tests", ["cargo", "test", "--workspace", "--doc", "--quiet"], os.getcwd())]
for line in b.stdout.splitlines():
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m["profile"]["test"] and m.get("executable"):
        t = m["target"]
        jobs.append((f"{t['kind'][0]} {t['name']}", [m["executable"], "--quiet"], os.path.dirname(m["manifest_path"])))
if len(jobs) < 2:
    sys.exit("run_tests: cargo named no test programs")
running = []
for name, cmd, cwd in jobs:
    out = tempfile.TemporaryFile("w+")
    running.append((name, out, time.time(),
                    subprocess.Popen(cmd, cwd=cwd, stdout=out, stderr=subprocess.STDOUT,
                                     env=dict(os.environ, CARGO_MANIFEST_DIR=cwd))))
failed = []
while running:
    for r in [r for r in running if r[3].poll() is not None]:
        running.remove(r)
        name, out, t0, p = r
        print(f"{'ok  ' if p.returncode == 0 else 'FAIL'} {name} ({time.time() - t0:.0f} s)", flush=True)
        if p.returncode:
            out.seek(0)
            print(out.read())
            failed.append(name)
    time.sleep(0.05)
if failed:
    sys.exit("failed: " + ", ".join(failed))

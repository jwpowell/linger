#!/usr/bin/env bash
# M1 check, worst case for tile latency: jump the headless map to places it has never drawn, at
# scales from the whole planet (25,000 km across) to 10 m, and report for every jump how long its slowest tile took to reach
# the screen (the time until the view is sharp) and whether any frame showed a hole.
# Usage: scripts/map_jumps.sh [count]   (needs a running `linger --map --headless`)
# Prints one JSON object: {"jumps": [{span_m, tiles, sharp_ms, wait_ms, build_ms, frames, hole_frames}]}.
set -euo pipefail
C="${LINGERCTL:-target/fast/lingerctl} --timeout 180"
for _ in $(seq 30); do $C ping >/dev/null 2>&1 && break; sleep 1; done
python3 - "${1:-20}" <<'PY' | while read -r lat lon span; do
import random, sys
r = random.Random(7)
spans = [2.5e7, 2e6, 2e5, 2e4, 2e3, 200, 20, 10]
for k in range(int(sys.argv[1])):
    print(f"{r.uniform(-89, 89):.5f} {r.uniform(-180, 180):.5f} {spans[k % len(spans)]}")
PY
  $C map.stats reset=true >/dev/null
  $C map.view lat="$lat" lon="$lon" span_m="$span" >/dev/null
  echo "$span $($C map.settle | tr -d '\n')"
done | python3 -c '
import json, sys
out = []
for line in sys.stdin:
    span, s = line.split(" ", 1)
    s = json.loads(s)
    out.append({"span_m": float(span), "tiles": s["tiles_arrived"], "sharp_ms": s["latency_ms"]["max"],
                "wait_ms": s["wait_ms"]["max"], "build_ms": s["build_ms"]["max"], "frames": s["frames"],
                "hole_frames": s["hole_frames"]})
print(json.dumps({"jumps": out}))
'

#!/usr/bin/env bash
# M1 check, worst case for tile latency: jump the headless map to places it has never drawn, at
# scales from 2,000 km to 10 m, and report the latency of every tile asked for.
# Usage: scripts/map_jumps.sh [count]   (needs a running `linger --map --headless`)
set -euo pipefail
C="${LINGERCTL:-target/fast/lingerctl} --timeout 180"
for _ in $(seq 30); do $C ping >/dev/null 2>&1 && break; sleep 1; done
$C map.stats reset=true >/dev/null
python3 - "${1:-20}" <<'PY' | while read -r lat lon span; do
import random, sys
r = random.Random(7)
spans = [2e6, 2e5, 2e4, 2e3, 200, 20, 10]
for k in range(int(sys.argv[1])):
    print(f"{r.uniform(-89, 89):.5f} {r.uniform(-180, 180):.5f} {spans[k % len(spans)]}")
PY
  $C map.view lat="$lat" lon="$lon" span_m="$span" >/dev/null
  $C map.settle >/dev/null
done
$C map.stats

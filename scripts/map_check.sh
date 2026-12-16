#!/usr/bin/env bash
# M1 done-when: "A tile is on screen within 100 ms of being asked for, and the view never shows a
# hole (the parent is shown until the child arrives). Regenerating the planet takes under 5 s."
# Starts a headless 1440p map, flies it from planet scale to 10 m, jumps it to 28 unseen places at
# 2,000 km to 10 m, regenerates at a 10 m view, and fails on any tile over 100 ms, any frame with a
# hole, or a regeneration over 5 s. Usage: scripts/map_check.sh [profile]   (default: fast)
set -euo pipefail
cd "$(dirname "$0")/.."
profile="${1:-fast}"
cargo build -q --profile "$profile" -p linger -p lingerctl
dir=target/$profile
[ "$profile" = dev ] && dir=target/debug
export LINGERCTL="$dir/lingerctl"
rm -f sessions/agent.addr
"$dir/linger" --map --headless --size 2560x1440 >/dev/null 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null || true' EXIT
for _ in $(seq 60); do [ -f sessions/agent.addr ] && "$LINGERCTL" ping >/dev/null 2>&1 && break; sleep 0.5; done
C="$LINGERCTL --timeout 180"
tour=$(scripts/map_tour.sh 20 3 1)
jumps=$(scripts/map_jumps.sh 28)
$C map.view lat=16.46272 lon=171.06814 span_m=10 >/dev/null
$C map.settle >/dev/null
$C map.seed seed=2 >/dev/null
regen=$($C map.settle)
$C quit >/dev/null || true
python3 - "$tour" "$jumps" "$regen" <<'PY'
import json, sys
tour, jumps, regen = (json.loads(a) for a in sys.argv[1:])
fail = []
for name, s in (("flight", tour), ("jumps", jumps)):
    l = s["latency_ms"]
    print(f"{name}: {s['tiles_arrived']} tiles, latency p50 {l['p50']} p95 {l['p95']} max {l['max']} ms; "
          f"frames {s['frames']}, with a hole {s['hole_frames']}; frame p99 {s['frame_ms']['p99']} ms")
    print(f"  queue wait p50 {s['wait_ms']['p50']} p95 {s['wait_ms']['p95']} max {s['wait_ms']['max']} ms; "
          f"build p50 {s['build_ms']['p50']} max {s['build_ms']['max']} ms")
    if l["max"] >= 100: fail.append(f"{name}: a tile took {l['max']} ms")
    if s["hole_frames"]: fail.append(f"{name}: {s['hole_frames']} frames showed a hole")
print(f"regenerate at a 10 m view: global pass {regen['generate_ms']} ms, every wanted tile in {regen['regen_ms']} ms")
if regen["regen_ms"] is None or regen["regen_ms"] >= 5000: fail.append(f"regeneration took {regen['regen_ms']} ms")
print("FAIL: " + "; ".join(fail) if fail else "PASS")
sys.exit(1 if fail else 0)
PY

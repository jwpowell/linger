#!/usr/bin/env bash
# M1 done-when: "On a baked planet, panning and zooming feel smooth, and the view never shows a
# hole (the parent is shown until the child arrives). A new seed bakes in a minute or two and is
# then kept on disk." (docs/Linger.md, as changed 2026-12-22.)
# Starts a headless 1440p map, flies it from planet scale to 10 m, jumps it to 32 unseen places from
# the whole planet to 10 m, then opens seed 2 at a 10 m view. Fails on any frame with a hole or a
# new planet that takes over three minutes; tile and jump times are printed, not judged.
# Usage: scripts/map_check.sh [profile]   (default: fast)
set -euo pipefail
cd "$(dirname "$0")/.."
profile="${1:-fast}"
scripts/in-build.sh cargo build -q --profile "$profile" -p linger -p lingerctl
dir=target/$profile
[ "$profile" = dev ] && dir=target/debug
export LINGERCTL="$dir/lingerctl"
rm -f sessions/agent.addr
"$dir/linger" --map --headless --size 2560x1440 >/dev/null 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null || true' EXIT
for _ in $(seq 60); do [ -f sessions/agent.addr ] && "$LINGERCTL" ping >/dev/null 2>&1 && break; sleep 0.5; done
C="$LINGERCTL --timeout 400"
tour=$(scripts/map_tour.sh 20 3 1)
jumps=$(scripts/map_jumps.sh 32)
$C map.view lat=16.46272 lon=171.06814 span_m=10 >/dev/null
$C map.settle >/dev/null
$C map.seed seed=2 >/dev/null
regen=$($C map.settle)
$C quit >/dev/null || true
python3 - "$tour" "$jumps" "$regen" <<'PY'
import json, sys
tour, jumps, regen = (json.loads(a) for a in sys.argv[1:])
fail = []
l = tour["latency_ms"]
print(f"flight: {tour['tiles_arrived']} tiles, latency p50 {l['p50']} p95 {l['p95']} max {l['max']} ms; "
      f"frames {tour['frames']}, with a hole {tour['hole_frames']}; frame p99 {tour['frame_ms']['p99']} ms")
print(f"  queue wait p50 {tour['wait_ms']['p50']} p95 {tour['wait_ms']['p95']} max {tour['wait_ms']['max']} ms; "
      f"build p50 {tour['build_ms']['p50']} max {tour['build_ms']['max']} ms")
if tour["hole_frames"]: fail.append(f"flight: {tour['hole_frames']} frames showed a hole")
by = {}
for j in jumps["jumps"]:
    by.setdefault(j["span_m"], []).append(j)
print(f"jumps: {len(jumps['jumps'])}, time until sharp (slowest tile) by width of view:")
for span in sorted(by, reverse=True):
    js = by[span]
    worst = max(j["sharp_ms"] for j in js)
    holes = sum(j["hole_frames"] for j in js)
    print(f"  {span:>9,.0f} m: {len(js)} jumps, {sum(j['tiles'] for j in js)} tiles, worst {worst} ms, "
          f"queue wait up to {max(j['wait_ms'] for j in js)} ms, frames with a hole {holes}")
    if holes: fail.append(f"jump at {span:,.0f} m: {holes} frames showed a hole")
print(f"a new seed at a 10 m view: planet opened (baked if new) in {regen['generate_ms']} ms, every wanted tile in {regen['regen_ms']} ms")
if regen["regen_ms"] is None or regen["regen_ms"] >= 180000: fail.append(f"a new planet took {regen['regen_ms']} ms")
print("FAIL: " + "; ".join(fail) if fail else "PASS")
sys.exit(1 if fail else 0)
PY

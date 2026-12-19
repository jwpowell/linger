#!/usr/bin/env bash
# Re-capture the map frames used in the 2026-12-19 local-model tests (seed 7, 1600x900).
# Run from the repo root with a built `linger`/`lingerctl` (fast profile); writes into $1 (a work folder).
# Then, from that work folder: python3 mkdefects.py; python3 mkhard.py; python3 mkclips.py.
set -euo pipefail
W=${1:?work folder}; mkdir -p "$W/frames" "$W/clips" "$W/eval" "$W/hard" "$W/ladder"
rm -f sessions/agent.addr
target/fast/linger --map --headless --size 1600x900 >/dev/null 2>&1 & pid=$!
trap 'target/fast/lingerctl quit >/dev/null 2>&1 || kill $pid' EXIT
for _ in $(seq 60); do [ -f sessions/agent.addr ] && target/fast/lingerctl ping >/dev/null 2>&1 && break; sleep 0.5; done
C="target/fast/lingerctl --timeout 60"
shoot(){ out=$1; shift; $C map.view "$@" >/dev/null; $C map.settle >/dev/null; $C map.frame path="$out" >/dev/null; }
$C map.seed seed=7 >/dev/null; $C map.settle >/dev/null
shoot "$W/frames/planet.png" lat=10 lon=0 span_m=30000000
shoot "$W/frames/clean_d.png" lat=50 lon=10 span_m=2000000
i=0
for spec in "15 -5 4000000" "18 -12 1500000" "12 0 800000" "20 -8 300000" "14 -15 120000" "10 -3 40000" \
            "16 -10 10000" "22 -2 2000" "8 -6 600000" "17 -4 250000" "11 -9 5000000" "19 -14 90000"; do
  set -- $spec; shoot "$W/frames/land_$i.png" lat=$1 lon=$2 span_m=$3; i=$((i+1)); done
$C map.layer name=biomes >/dev/null
shoot "$W/frames/biomes_wide.png" lat=10 lon=0 span_m=12000000
$C map.layer name=relief >/dev/null
k=0
for spec in "15 -5" "18 -12" "12 0" "20 -8" "14 -15" "8 -6"; do set -- $spec; f=0
  for span in 2000000 1400000 1000000 700000; do shoot "$W/clips/c${k}_$f.png" lat=$1 lon=$2 span_m=$span; f=$((f+1)); done
  k=$((k+1)); done

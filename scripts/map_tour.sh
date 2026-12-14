#!/usr/bin/env bash
# M1 check: fly a headless map from planet scale to 10 m and report tile latency, holes and frame
# times (done-when: a tile on screen within 100 ms of being asked for, never a hole).
# Usage: scripts/map_tour.sh [seconds] [pan_x] [pan_y]   (needs a running `linger --map --headless`)
set -euo pipefail
C="${LINGERCTL:-target/fast/lingerctl} --timeout 180"
for _ in $(seq 30); do $C ping >/dev/null 2>&1 && break; sleep 1; done
$C map.view lat=20 lon=0 span_m=25000000 >/dev/null
$C map.settle >/dev/null
$C map.tour seconds="${1:-20}" span_m=10 pan_x="${2:-3}" pan_y="${3:-1}"

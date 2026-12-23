#!/usr/bin/env bash
# Live checks for the tooling milestones T1, T2 and T3. Needs the reference GPU.
# Starts a headless 1440p dev build, measures the done-when lines through lingerctl,
# replays the session, and writes a JSON report to captures/checks/.
#
#   T1: a parameter, scene or shader change shows within 2 s (B14); a logged session replays to the same frame.
#   T2: idle live-link overhead under 0.5 ms per frame (B13); a clip request returns without breaking B1
#       (no frame over 50 ms, at least 40 fps).
#   T3: the starter probes run live: shimmer, shadow grain, ΔE against a supersampled reference, darkness audit.
#       Their pass/fail is the renderer's state (PG1 entry), not T3's; T3 only needs them to run and report.
#   T4: notes taken in the game turn into a batch (scripts/luau/playtest_dry_run.luau is the full dry run).
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/in-build.sh cargo build --release --quiet --workspace
BIN=./target/release/linger
CTL=./target/release/lingerctl
PORT=${LINGER_CHECK_PORT:-47811}
export LINGER_LINK=127.0.0.1:$PORT
OUT=captures/checks
mkdir -p "$OUT"
LOG=$(mktemp)

"$BIN" --headless --size 2560x1440 --link "$LINGER_LINK" >"$LOG" 2>&1 &
GAME=$!
trap 'kill $GAME 2>/dev/null || true' EXIT
$CTL wait 30 >/dev/null

j() { python3 -c "import json,sys; d=json.load(sys.stdin); print($1)"; }

# Let the eye settle and the frame times fill the window.
sleep 6

# --- T2: idle overhead (no requests for 10 s) ---
F0=$($CTL ping | j 'd["frame"]')
sleep 10
IDLE=$($CTL timings since_frame="$F0")

# --- T1: change latency ---
P=$($CTL set eye.exposure_bias_ev 0.5)
D=$($CTL scene.place kind=rock scale=1.2)
L=$($CTL scene.light lumens=600)
T=$($CTL env.time hour=18.5)
$CTL view.save name=check >/dev/null
# Shader: append a comment to post.comp and time until the new pipeline is on screen.
BEFORE=$($CTL shader.status | j 'd.get("last_reload") and d["last_reload"]["shown_frame"]')
cp shaders/post.comp "$OUT/post.comp.bak"
T_SH0=$(date +%s.%N)
echo "// check-live $(date +%s%N)" >> shaders/post.comp
SH_MS=""
for _ in $(seq 1 100); do
  NOW=$($CTL shader.status | j 'd.get("last_reload") and d["last_reload"]["shown_frame"]')
  if [ "$NOW" != "$BEFORE" ] && [ "$NOW" != "None" ]; then
    SH_MS=$(python3 -c "print(round(($(date +%s.%N) - $T_SH0) * 1000, 1))"); break
  fi
  sleep 0.02
done
cp "$OUT/post.comp.bak" shaders/post.comp && rm "$OUT/post.comp.bak"

# --- T2: frames from every buffer, probes, hashes ---
$CTL frame source=final scale=0.5 path="$PWD/$OUT/final.png" >/dev/null
$CTL frame source=radiance scale=0.25 path="$PWD/$OUT/radiance.pfm" >/dev/null
$CTL frame source=depth scale=0.25 path="$PWD/$OUT/depth.pfm" >/dev/null
$CTL frame source=normal scale=0.25 path="$PWD/$OUT/normal.png" >/dev/null
PROBE=$($CTL probe.light 'points=[[0,1,3]]')
PIX=$($CTL probe.pixel x=1280 y=1300)

# --- T2: a clip at full resolution must not break B1 ---
CLIP=$($CTL --timeout 120 clip frames=120 every=1 scale=1 | j 'json.dumps(d["timings_during_clip"])')

# --- T3: starter probes, with the camera still ---
REF=$($CTL --timeout 120 reference.build frames=128)
PR_DARK=$($CTL probe.run name=darkness)
PR_GRAIN=$($CTL probe.run name=grain)
PR_SHIM=$($CTL probe.run name=shimmer)
PR_DE=$($CTL probe.run name=delta_e)
$CTL frame source=kernel scale=0.25 path="$PWD/$OUT/delta_e.pfm" >/dev/null
PR_T=$($CTL timings frames=60)

# --- T4: two notes, batched after the game closes ---
$CTL note.add text="check note: sand looks right #light" >/dev/null
$CTL camera.set pos='[40,0,30]' >/dev/null
$CTL note.add text="check note far away" >/dev/null
sleep 4

# --- Scripted changes, then quit ---
$CTL script scripts/luau/dusk_lamp.luau --wait >/dev/null
$CTL view.goto name=check >/dev/null
$CTL quit >/dev/null || true
wait $GAME || true
trap - EXIT
SESSION=$(python3 -c "import json,re,sys; t=open('$LOG').read(); print(json.loads(t[t.index('{'):])['session'])")

# --- T1: replay ---
REPLAY=$("$BIN" --replay "$SESSION" 2>/dev/null || true)
NB=$($CTL notes "$SESSION")

python3 - "$OUT/report.json" <<EOF
import json, sys
idle = json.loads('''$IDLE''')
clip = json.loads('''$CLIP''')
rep = json.loads('''$REPLAY''')
probes = {k: json.loads(v) for k, v in [("darkness", '''$PR_DARK'''), ("grain", '''$PR_GRAIN'''), ("shimmer", '''$PR_SHIM'''), ("delta_e", '''$PR_DE''')]}
ref = json.loads('''$REF''')
nb = json.loads('''$NB''')
import os
notes = [json.loads(l) for l in open("$SESSION/notes.jsonl")]
lat = {k: json.loads(v)["latency_ms"] for k, v in [("param", '''$P'''), ("scene_place", '''$D'''), ("light", '''$L'''), ("env_time", '''$T''')]}
sh = float("$SH_MS") if "$SH_MS" else None
checks = {
  "T1 param/scene change shown within 2 s (B14)": max(lat.values()) < 2000,
  "T1 shader change shown within 2 s (B14)": sh is not None and sh < 2000,
  "T1 replay reproduces every capture": rep["captures_checked"] > 0 and not rep["mismatched"] and rep["captures_matched"] == rep["captures_checked"],
  "T1 replay reproduces every state checkpoint": rep["states_checked"] > 0 and rep["states_matched"] == rep["states_checked"],
  "T2 idle S14 overhead p99 < 0.5 ms (B13)": idle["cpu_ms"]["s14"]["p99"] < 0.5,
  "T2 clip keeps every frame under 50 ms (B1)": clip["frames_over_50ms"] == 0,
  "T2 clip keeps at least 40 fps (B1)": clip["fps"] >= 40,
  "T3 reference builds and the camera stayed still": ref["frames"] == 128 and not ref["camera_moved_while_building"],
  "T3 every starter probe runs live and reports": all(v.get("frames", 0) > 0 and "pass" in v for v in probes.values()),
  "T4 notes carry a still and a clip, and batch by place": nb["notes"] == 2 and nb["places"] == 2 and os.path.exists(nb["batch_html"])
      and all(os.path.exists(os.path.join("$SESSION", n["still"])) and all(os.path.exists(os.path.join("$SESSION", c)) for c in n["clip"]) for n in notes),
}
keep = {"darkness": ("violations", "checked", "p99_ratio_to_bound"), "grain": ("rms", "samples"),
        "shimmer": ("mean", "p95", "p99", "valid_fraction"), "delta_e": ("mean", "p95", "fraction_over_2", "luminance_ratio")}
report = {
  "checks": checks,
  "latency_ms": dict(lat, shader_write_to_screen=sh),
  "idle": {"frames": idle["frames"], "fps": idle["fps"], "s14_ms": idle["cpu_ms"]["s14"], "frame_cpu_ms": idle["cpu_ms"]["frame"],
           "gpu_total_ms": idle["gpu_ms"]["total"] if idle["gpu_ms"] else None, "frames_over_50ms": idle["frames_over_50ms"]},
  "clip_120_frames_1440p": {"fps": clip["fps"], "frames_over_50ms": clip["frames_over_50ms"], "interval_ms": clip["frame_interval_ms"],
                            "s14_ms": clip["cpu_ms"]["s14"]},
  "probe": json.loads('''$PROBE''')["readings"][0], "pixel": json.loads('''$PIX''')["luminance_cd_m2"],
  "probes": {k: dict({f: probes[k].get(f) for f in keep[k]}, frames=probes[k]["frames"], pass_threshold=probes[k]["pass"]) for k in keep},
  "replay": {k: rep[k] for k in ("frames", "captures_checked", "captures_matched", "states_checked", "states_matched", "mismatched")},
  "session": "$SESSION",
}
json.dump(report, open(sys.argv[1], "w"), indent=2)
print(json.dumps(report, indent=2))
ok = all(checks.values())
print("ALL CHECKS PASS" if ok else "SOME CHECKS FAILED")
sys.exit(0 if ok else 1)
EOF

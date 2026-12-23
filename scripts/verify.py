#!/usr/bin/env python3
"""F2 verification harness: the appearance, determinism, darkness and budget suites, run without a
person on the reference machine. Starts a headless 1440p build, drives it over the live link,
replays the session it wrote, and records the results:

  captures/verify/<stamp>/report.json and report.md   this run
  captures/verify/history.jsonl                        one line per run, for trends

Suites (requirement ids from the spec):
  budget       B1: at every view and time, at least 40 fps and no frame over 50 ms; GPU p99 recorded
  darkness     I5: the darkness audit finds no pixel brighter than its sources allow, day to night
  appearance   B11: ΔE and luminance against a supersampled reference per view; shimmer and grain
               (the PG1 entry probes) are recorded with their pass lines
  determinism  P4/I1: the replay reproduces every capture and state checkpoint, and a second replay
               ends in the same state; base-world generation is pinned by unit tests in check.sh
  planet       M2: scripted descents at -30 over hills, coast and plain land, with no drawn tile over one
               pixel from its finest version, no non-finite pixel, 60 fps and no frame over 50 ms; the image change of a
               detail level (every tile one level coarser) under the ΔE line; the planet session replays

Exit code 0 when every suite that gates passes. Appearance probes that are known to fail before R1/R2
are reported as "tracked" and do not fail the run (see TRACKED below); everything else gates.

Not a merge gate. The default is a short run of a few minutes: three views timed for a second each, one compared
with its reference, one descent, one replay of each session. --full is every view and hour, three descents and a
second replay (about 20 minutes): only when Jeremy asks.

Usage: scripts/verify.py [--full] [--port N] [--suite planet]   (--suite runs that suite alone)
"""
import atexit
import json
import signal
import os
import socket
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
QUICK = "--full" not in sys.argv
PORT = int(sys.argv[sys.argv.index("--port") + 1]) if "--port" in sys.argv else 47813
ADDR = ("127.0.0.1", PORT)
ONLY = sys.argv[sys.argv.index("--suite") + 1] if "--suite" in sys.argv else None

# M2: descents from orbit at -30 degrees over three kinds of ground on seed 1 (lat, lon).
DESCENTS = [("hills", 16, 172), ("coast", 20, 30), ("plain", 0, -60)]
DELTA_E_MEAN_MAX = 2.0  # probes.rs, the engine's line for a detail level (R3, B11)

# Probe pass lines that are expected to fail until the named milestone lands. They are measured and
# reported every run but do not fail it. Remove an entry when its milestone claims the pass line.
TRACKED = {"grain": "shade filter, late dusk", "delta_e": "R3"}

# Fixed views, as offsets from the spawn point (x, z) with yaw and pitch in degrees, and times of day.
VIEWS = [
    ("spawn", (0.0, 0.0), 0.0, -5.0),
    ("shrubs", (6.0, 8.0), 75.0, -12.0),
    ("across the wash", (20.0, 12.0), 200.0, -3.0),
]
TIMES = [("noon", 12.0), ("afternoon", 16.5), ("dusk", 19.3), ("night", 22.0)]
if QUICK:
    TIMES = TIMES[:1]


class Link:
    def __init__(self, addr, wait_s=60):
        t0 = time.time()
        while True:
            try:
                self.s = socket.create_connection(addr, timeout=5)
                break
            except OSError:
                if time.time() - t0 > wait_s:
                    raise
                time.sleep(0.2)
        self.s.settimeout(600)
        self.buf = b""
        self.n = 0

    def call(self, method, **params):
        self.n += 1
        self.s.sendall((json.dumps({"id": self.n, "method": method, "params": params}) + "\n").encode())
        while b"\n" not in self.buf:
            chunk = self.s.recv(1 << 20)
            if not chunk:
                raise RuntimeError("link closed")
            self.buf += chunk
        line, self.buf = self.buf.split(b"\n", 1)
        r = json.loads(line)
        if r.get("error"):
            raise RuntimeError(f"{method}: {r['error']}")
        return r["result"]


def build():
    subprocess.run(["scripts/in-build.sh", "cargo", "build", "--release", "--quiet", "--workspace"], cwd=ROOT, check=True)


def audio_suite(L, out):
    """A1: propagation separates open ground from a slot canyon, footsteps differ by material, and
    walking makes footsteps."""
    cases = []
    open_ = L.call("audio.ir", bench="open", path=os.path.join(out, "ir-open.wav"))
    slot = L.call("audio.ir", bench="slot", path=os.path.join(out, "ir-slot.wav"))
    o, s = open_["traced"], slot["traced"]
    cases.append({"case": "slot canyon rings, open ground does not",
                  "open": {"rt60_s": o["rt60_s"], "late_db": o["late_db_re_direct_1m"], "rendered_rt60_s": open_["rendered_rt60_s"]},
                  "slot": {"rt60_s": s["rt60_s"], "late_db": s["late_db_re_direct_1m"], "rendered_rt60_s": slot["rendered_rt60_s"]},
                  "pass": s["rt60_s"][0] > 0.5 and s["late_db_re_direct_1m"][0] - o["late_db_re_direct_1m"][0] > 20
                          and slot["rendered_rt60_s"] > 0.3})
    # Footsteps alone: still air, one step per material.
    L.call("env.weather", wind_speed=0)
    time.sleep(0.5)
    steps = {}
    for m in ("sand", "gravel", "basalt"):
        import threading
        res = {}
        th = threading.Thread(target=lambda: res.update(Link(ADDR).call("audio.clip", seconds=1.0, path=os.path.join(out, f"step-{m}.wav"))))
        th.start()
        time.sleep(0.05)
        L.call("audio.step", material=m)
        th.join()
        steps[m] = {"rms_db_spl": res["rms_db_spl"], "centroid_hz": res["centroid_hz"]}
    cases.append({"case": "footsteps differ by material", "steps": steps,
                  "pass": steps["gravel"]["rms_db_spl"] > steps["sand"]["rms_db_spl"] + 6
                          and steps["basalt"]["centroid_hz"] < steps["gravel"]["centroid_hz"]})
    # Walking makes footsteps.
    L.call("player.input", keys=["forward"])
    time.sleep(1.5)
    st = L.call("audio.state")["levels_db_spl"]["steps"]
    L.call("player.input", keys=[])
    cases.append({"case": "walking is heard", "steps_db_spl": st, "pass": st > 20})
    return cases


def planet_suite(bin_, out):
    """M2 done-when lines, in the planet game: one-pixel check and frame times on descents, the
    image change a detail level makes, and a replay of the session that ends in the same state. Returns the cases
    and what replays the session, for the caller to run beside the other replays: it times nothing."""
    addr = (ADDR[0], ADDR[1] + 1)
    log = open(os.path.join(out, "planet.log"), "w")
    game = spawn([bin_, "--fly", "--headless", "--size", "2560x1440", "--link", f"{addr[0]}:{addr[1]}"],
                 cwd=ROOT, stdout=subprocess.PIPE, stderr=log, text=True)
    cases = []
    L = Link(addr)
    time.sleep(3)
    for name, lat, lon in (DESCENTS[:1] if QUICK else DESCENTS):
        r = L.call("script.run", path="scripts/luau/descent.luau", wait=True,
                   args={"lat": lat, "lon": lon, "pitch": -30})["result"]
        c, t = r["check"], r["timings"]
        gpu = t["gpu_ms"]["total"]
        cases.append({"case": f"descent over {name}", "landed": r["landed"], "seconds": r["seconds"],
                      "samples": c["samples"], "over_one_px": c["over_one_px"], "max_px": c["max_px"],
                      "fps": t["fps"], "frames_over_50ms": t["frames_over_50ms"], "gpu_max_ms": gpu["max"],
                      "starved": r["most"]["starved"], "nan_pixels": r["nan_pixels"],
                      "pass": r["landed"] and c["samples"] > 1000 and c["over_one_px"] == 0 and r["nan_pixels"] == 0
                              and t["fps"] >= 59 and t["frames_over_50ms"] == 0})
    rows = L.call("script.run", path="scripts/luau/planet_lod_ab.luau", wait=True,
                  args={"alts": [3.0e5, 3.0e3, 30] if QUICK else [3.0e6, 3.0e5, 3.0e4, 3.0e3, 300, 30, 1.65],
                        "pitches": [-89, -20]})["result"]
    worst = max(r["coarser"]["mean"] for r in rows)
    cases.append({"case": "a detail level's image change", "views": len(rows), "worst_mean_delta_e": worst,
                  "worst_floor": max(r["floor"]["mean"] for r in rows), "pass": worst <= DELTA_E_MEAN_MAX})
    L.call("quit")
    end = json.loads(game.communicate(timeout=60)[0])

    def replayed():
        r = replay(bin_, end["session"])
        return {"case": "the planet session replays", "states": [r.get("states_matched"), r.get("states_checked")],
                "end": [end["state_hash"]["total"], r.get("state_hash", {}).get("total")],
                "pass": not r.get("mismatched") and r.get("states_matched") == r.get("states_checked")
                        and r.get("state_hash", {}).get("total") == end["state_hash"]["total"]}

    return cases, replayed


def replay(bin_, session):
    rp = spawn([bin_, "--replay", session], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    o, e = rp.communicate()
    return json.loads(o) if o.strip().startswith("{") else {"error": e[-2000:]}


# Every game this script starts runs in its own process group, killed however the script ends
# (exception, Ctrl-C, SIGTERM from a timeout), so no headless game is ever left behind.
CHILDREN = []


def spawn(args, **kw):
    p = subprocess.Popen(args, start_new_session=True, **kw)
    CHILDREN.append(p)
    return p


def kill_children(*_):
    for p in CHILDREN:
        if p.poll() is None:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass


def on_signal(sig, _frame):
    kill_children()
    raise SystemExit(f"verify: stopped by signal {sig}")


def main():
    atexit.register(kill_children)
    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGINT, on_signal)
    signal.signal(signal.SIGHUP, on_signal)
    build()
    stamp = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H-%M-%SZ")
    out = os.path.join(ROOT, "captures", "verify", stamp)
    os.makedirs(out, exist_ok=True)
    commit = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
    dirty = bool(subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, capture_output=True, text=True).stdout.strip())
    bin_ = os.path.join(ROOT, "target", "release", "linger")
    if ONLY == "planet":
        cases, replayed = planet_suite(bin_, out)
        cases.append(replayed())
        json.dump({"stamp": stamp, "commit": commit, "dirty": dirty, "planet": cases},
                  open(os.path.join(out, "report.json"), "w"), indent=2)
        print(json.dumps(cases, indent=2))
        sys.exit(0 if all(c["pass"] for c in cases) else 1)
    log = open(os.path.join(out, "game.log"), "w")
    game = spawn([bin_, "--headless", "--size", "2560x1440", "--link", f"{ADDR[0]}:{ADDR[1]}"],
                            cwd=ROOT, stdout=subprocess.PIPE, stderr=log, text=True)
    results = {"budget": [], "darkness": [], "appearance": [], "determinism": {}, "audio": [], "planet": []}
    try:
        L = Link(ADDR)
        time.sleep(3)
        start = L.call("camera.get")["pos"]
        lamp = None
        for tname, hour in TIMES:
            L.call("env.time", hour=hour)
            if tname == "night" and lamp is None:
                # The carried lamp, so night has a source to audit.
                lamp = L.call("player.lamp", on=True)
            for vname, (dx, dz), yaw, pitch in VIEWS:
                L.call("camera.set", pos=[start[0] + dx, start[1], start[2] + dz], yaw_deg=yaw, pitch_deg=pitch)
                # Adapt the eye to this view so readings don't depend on the previous one.
                L.call("eye.settle")
                time.sleep(0.5)
                tag = f"{vname} @ {tname}"
                f0 = L.call("ping")["frame"]
                time.sleep(1 if QUICK else 3)
                t = L.call("timings", since_frame=f0)
                gpu = t["gpu_ms"]["total"] if t.get("gpu_ms") else None
                results["budget"].append({
                    "case": tag, "fps": t["fps"], "frames_over_50ms": t["frames_over_50ms"],
                    "interval_max_ms": t["frame_interval_ms"]["max"], "gpu_p99_ms": gpu and gpu["p99"],
                    "pass": t["fps"] >= 40 and t["frames_over_50ms"] == 0 and (gpu is None or gpu["p99"] < 25.0),
                })
                d = L.call("probe.run", name="darkness")
                results["darkness"].append({"case": tag, "violations": d["violations"], "max_ratio": d["max_ratio_over_bound"],
                                            "p99_ratio": d["p99_ratio_to_bound"], "pass": d["pass"]})
                if tname in ("noon", "dusk") and not (QUICK and vname != "spawn"):
                    # Still air while comparing with the reference: a swaying shrub is motion, not
                    # noise. The shrubs settle within a couple of seconds (damping 0.15 at ~1.4 Hz).
                    wind = L.call("scene.list")["weather"]["wind_speed"]
                    L.call("env.weather", wind_speed=0.0)
                    time.sleep(4)
                    L.call("reference.build", frames=1024)  # long, so its own noise stays under the grain threshold
                    # Restart the frame's history so it shares no samples with the reference, then
                    # let it converge: otherwise the comparison flatters the frame.
                    L.call("eye.settle")
                    time.sleep(6)
                    de = L.call("probe.run", name="delta_e")
                    sh = L.call("probe.run", name="shimmer")
                    gr = L.call("probe.run", name="grain")
                    L.call("env.weather", wind_speed=wind)
                    L.call("frame", source="final", scale=0.25,
                           path=os.path.join(out, f"{vname}-{tname}.png".replace(" ", "_")))
                    results["appearance"].append({
                        "case": tag,
                        "delta_e": {"mean": de["mean"], "p95": de["p95"], "luminance_ratio": de["luminance_ratio"], "pass": de["pass"]},
                        "shimmer": {"p95": sh["p95"], "mean": sh["mean"], "pass": sh["pass"]},
                        "grain": {"sigma": gr["sigma"], "rms": gr["rms"], "pass": gr["pass"]},
                    })
        results["audio"] = audio_suite(L, out)
        L.call("quit")
        results["planet"], planet_replayed = planet_suite(bin_, out)
    except Exception as e:
        game.kill()
        raise SystemExit(f"verify: {e}")
    end = json.loads(game.communicate(timeout=60)[0])
    session = end["session"]

    # Determinism: every replay must reproduce everything and end in the same state. Nothing is timed any more, so
    # the replays run two at a time.
    with ThreadPoolExecutor(2) as pool:
        planet = pool.submit(planet_replayed)
        reps = list(pool.map(lambda _: replay(bin_, session), range(1 if QUICK else 2)))
        results["planet"].append(planet.result())
    r0, r1 = reps[0], reps[-1]
    results["determinism"] = {
        "frames": r0.get("frames"), "captures": [r0.get("captures_matched"), r0.get("captures_checked")],
        "states": [r0.get("states_matched"), r0.get("states_checked")],
        "live_end_state": end["state_hash"]["total"], "replay_end_states": [r0.get("state_hash", {}).get("total"), r1.get("state_hash", {}).get("total")],
        "pass": all(not r.get("mismatched") and r.get("captures_matched") == r.get("captures_checked") and r.get("states_matched") == r.get("states_checked") for r in reps)
                and r0.get("state_hash") == r1.get("state_hash") and r0.get("state_hash", {}).get("total") == end["state_hash"]["total"],
    }

    def suite_pass(name):
        if name == "determinism":
            return results[name]["pass"]
        if name == "appearance":
            ok = True
            for a in results[name]:
                for probe in ("delta_e", "shimmer", "grain"):
                    if not a[probe]["pass"] and probe not in TRACKED:
                        ok = False
            return ok
        return all(c["pass"] for c in results[name])

    suites = {s: suite_pass(s) for s in ("budget", "darkness", "appearance", "determinism", "audio", "planet")}
    tracked = {p: {"milestone": m, "failing_cases": [a["case"] for a in results["appearance"] if not a[p]["pass"]]} for p, m in TRACKED.items()}
    report = {"stamp": stamp, "commit": commit, "dirty": dirty, "quick": QUICK, "suites": suites, "tracked": tracked,
              "results": results, "session": session}
    json.dump(report, open(os.path.join(out, "report.json"), "w"), indent=2)

    md = [f"# Verification {stamp}", "", f"Commit {commit}{' (uncommitted changes)' if dirty else ''}{' · quick' if QUICK else ''}.", ""]
    md += ["| Suite | Result |", "| --- | --- |"] + [f"| {s} | {'pass' if ok else 'FAIL'} |" for s, ok in suites.items()] + [""]
    md += ["## Budget (B1)", "", "| Case | fps | over 50 ms | GPU p99 ms |", "| --- | --- | --- | --- |"]
    md += [f"| {c['case']} | {c['fps']} | {c['frames_over_50ms']} | {c['gpu_p99_ms']} |" for c in results["budget"]]
    md += ["", "## Darkness (I5)", "", "| Case | violations | p99 L/bound |", "| --- | --- | --- |"]
    md += [f"| {c['case']} | {int(c['violations'])} | {c['p99_ratio']} |" for c in results["darkness"]]
    md += ["", "## Appearance", "", "| Case | ΔE mean | ΔE p95 | lum ratio | shimmer p95 | grain σ | grain rms (1,2,4 px) |", "| --- | --- | --- | --- | --- | --- | --- |"]
    md += [f"| {a['case']} | {a['delta_e']['mean']} | {a['delta_e']['p95']} | {a['delta_e']['luminance_ratio']} | {a['shimmer']['p95']} | {a['grain']['sigma']} | {a['grain']['rms']} |" for a in results["appearance"]]
    md += ["", "Tracked (measured, not gating yet): " + ", ".join(f"{p} until {m['milestone']}" for p, m in tracked.items()), ""]
    md += ["## Planet (M2)", "", "| Case | Result | Numbers |", "| --- | --- | --- |"]
    md += [f"| {c['case']} | {'pass' if c['pass'] else 'FAIL'} | {json.dumps({k: v for k, v in c.items() if k not in ('case', 'pass')})} |"
           for c in results["planet"]] + [""]
    d = results["determinism"]
    md += ["## Determinism", "", f"Replay: {d['captures'][0]}/{d['captures'][1]} captures, {d['states'][0]}/{d['states'][1]} states over {d['frames']} frames; "
           f"end state live {d['live_end_state']}, replays {d['replay_end_states'][0]} and {d['replay_end_states'][1]}.", ""]
    open(os.path.join(out, "report.md"), "w").write("\n".join(md))

    hist = {"stamp": stamp, "commit": commit, "dirty": dirty, "quick": QUICK, "suites": suites,
            "worst": {
                "gpu_p99_ms": max((c["gpu_p99_ms"] or 0) for c in results["budget"]),
                "darkness_violations": sum(c["violations"] for c in results["darkness"]),
                "delta_e_mean": max(a["delta_e"]["mean"] for a in results["appearance"]),
                "shimmer_p95": max(a["shimmer"]["p95"] or 0 for a in results["appearance"]),
                "grain_sigma": max(a["grain"]["sigma"] or 0.0 for a in results["appearance"]),
            }}
    with open(os.path.join(ROOT, "captures", "verify", "history.jsonl"), "a") as f:
        f.write(json.dumps(hist) + "\n")
    print("\n".join(md))
    print(json.dumps(hist))
    sys.exit(0 if all(suites.values()) else 1)


if __name__ == "__main__":
    main()

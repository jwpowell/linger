#!/usr/bin/env python3
"""R1 / C22: measure the eye model's dark adaptation curve in real time and compare it with
published human data.

Starts its own headless game on port 47801 (so a dev session can keep 47800), settles the eye on
noon sand for two minutes, jumps to a moonless night without settling, and samples the eye every
10 s for 40 minutes at 1:1 time (I7: time is never sped up, so this takes 42 minutes).

Threshold now = min(cone, rod) in photopic-equivalent cd/m², the same rule post uses
(shaders/eye.glsl). Checked against the classic curve after a strong bleach (Hecht, Haig and
Chase 1937; Pirenne 1962): cones reach their plateau within about 5 to 8 min, the rod-cone break
falls between 7 and 15 min, and the threshold is within 0.5 log units of its final value by 30 to
40 min, about 3 to 4.5 log units below the first-minute value.

Writes captures/checks/eye-curve-<stamp>/{eye.jsonl,report.md}.
"""
import datetime, importlib.util, json, math, os, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
spec = importlib.util.spec_from_file_location("verify", os.path.join(ROOT, "scripts", "verify.py"))
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)

SP_WHITE = 2.57


def tvi_cone(la):
    l = math.log10(max(la, 1e-12))
    t = -0.72 if l <= -2.6 else (l - 1.255 if l >= 1.9 else (0.249 * l + 0.65) ** 2.7 - 0.72)
    return 10 ** t


def tvi_rod(la):
    l = math.log10(max(la, 1e-12))
    t = -2.86 if l <= -3.94 else (l - 0.395 if l >= -1.44 else (0.405 * l + 1.6) ** 2.18 - 2.86)
    return 10 ** t


def thresholds(e):
    tc = tvi_cone(e["adapted_cd_m2"]) * 10 ** e["cone_elevation_log10"]
    tr = tvi_rod(e["rod_adapted_scot_cd_m2"]) * 10 ** e["rod_elevation_log10"] / SP_WHITE
    return tc, tr


def analyse(rows):
    pts = []
    for e in rows:
        tc, tr = thresholds(e)
        pts.append((e["t_s"], math.log10(tc), math.log10(tr), math.log10(min(tc, tr))))
    after = [p for p in pts if p[0] >= 60]
    first = after[0][3]
    final = pts[-1][3]
    brk = next((p[0] for p in pts if p[2] < p[1]), None)
    within = next((p[0] for p in pts if p[3] - final < 0.5), None)
    # Cone plateau: first time the cone threshold is within 0.1 log of its last value.
    cone_final = pts[-1][1]
    plateau = next((p[0] for p in pts if p[1] - cone_final < 0.1), None)
    m = lambda s: None if s is None else round(s / 60, 1)
    res = {
        "cone_plateau_min": m(plateau),
        "rod_cone_break_min": m(brk),
        "within_half_log_of_final_min": m(within),
        "total_drop_log10": round(first - final, 2),
    }
    res["pass"] = bool(
        res["cone_plateau_min"] is not None and res["cone_plateau_min"] <= 8
        and res["rod_cone_break_min"] is not None and 7 <= res["rod_cone_break_min"] <= 15
        and res["within_half_log_of_final_min"] is not None and res["within_half_log_of_final_min"] <= 40
        and 3.0 <= res["total_drop_log10"] <= 4.5
    )
    return res, pts


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--analyse":
        rows = [json.loads(l) for l in open(sys.argv[2])]
        print(json.dumps(analyse(rows)[0], indent=1))
        return
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H-%M-%SZ")
    out = os.path.join(ROOT, "captures", "checks", f"eye-curve-{stamp}")
    os.makedirs(out, exist_ok=True)
    game = subprocess.Popen(
        [os.path.join(ROOT, "target/release/linger"), "--headless", "--frames", "100000000",
         "--link", "127.0.0.1:47801", "--size", "1280x720", "--no-log"],
        cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        L = verify.Link(("127.0.0.1", 47801))
        L.call("camera.set", pitch_deg=-10)
        L.call("env.time", hour=12.5)
        time.sleep(120)
        L.call("env.time", hour=22, settle=False)
        t0 = time.time()
        rows = []
        with open(os.path.join(out, "eye.jsonl"), "w") as f:
            while time.time() - t0 < 2400:
                e = L.call("probe.eye")
                e["t_s"] = round(time.time() - t0, 1)
                rows.append(e)
                f.write(json.dumps(e) + "\n")
                f.flush()
                time.sleep(10)
        L.call("quit")
    finally:
        game.wait(timeout=30) if game.poll() is None else None
    res, pts = analyse(rows)
    with open(os.path.join(out, "report.md"), "w") as f:
        f.write("# Dark adaptation curve (R1, C22)\n\n")
        f.write("\n".join(f"- {k}: {v}" for k, v in res.items()) + "\n\n")
        f.write("| t (min) | log cone | log rod | log threshold |\n| --- | --- | --- | --- |\n")
        for p in pts[::6]:
            f.write(f"| {p[0] / 60:.1f} | {p[1]:.2f} | {p[2]:.2f} | {p[3]:.2f} |\n")
    print(json.dumps(res, indent=1))
    print(out)
    sys.exit(0 if res["pass"] else 1)


if __name__ == "__main__":
    main()

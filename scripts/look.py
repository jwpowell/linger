#!/usr/bin/env python3
"""Pictures of a place, from a headless game this starts and closes itself.

  scripts/look.py fly LAT,LON [ALT_M:PITCH[:HEADING] ...]   the planet game (default: 300 km down to 2.5 km)
  scripts/look.py map LAT,LON [SPAN_M ...]                  the map (default: 1,200 km down to 20 km across)
  scripts/look.py walk [YAW ...]                            the walking game at the site, at eye height

Options: --out DIR (default captures/look/<mode>), --hour H (default 8.5, morning light at the place),
--seed N, --profile P (default fast; build it first with scripts/build.sh).

Each picture is taken once every wanted tile is in, not after a fixed wait. They are 1200 px wide; DIR/sheet.jpg
holds them all with their names, 1200 px at most, to read in one go. A new build bakes the planet first
(minutes), so run it in the background.
"""
import argparse, json, os, pathlib, subprocess, sys, time

from PIL import Image, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parent.parent
ADDR = ROOT / "sessions/agent.addr"


class Game:
    def __init__(self, profile, args, log):
        self.bin = ROOT / "target" / ("debug" if profile == "dev" else profile)
        ADDR.unlink(missing_ok=True)
        self.log = open(log, "w")
        self.proc = subprocess.Popen([self.bin / "linger", "--headless", *args], cwd=ROOT,
                                     stdout=self.log, stderr=subprocess.STDOUT)
        self.env = dict(os.environ)
        end = time.time() + 600
        while time.time() < end:
            if self.proc.poll() is not None:
                sys.exit(f"the game stopped while starting; see {log}")
            if ADDR.exists() and ADDR.read_text().strip():
                # Its own address from here on, so another agent's game cannot be driven by mistake.
                self.env["LINGER_LINK"] = ADDR.read_text().strip()
                if self.call("ping", ok=True) is not None:
                    return
            time.sleep(0.5)
        self.close()
        sys.exit(f"the game did not answer in ten minutes; see {log}")

    def call(self, method, ok=False, **params):
        r = subprocess.run([self.bin / "lingerctl", "--timeout", "180", method, json.dumps(params)],
                           cwd=ROOT, env=self.env, capture_output=True, text=True)
        if r.returncode:
            if ok:
                return None
            raise RuntimeError(f"{method}: {r.stderr.strip()}")
        return json.loads(r.stdout) if r.stdout.strip() else {}

    def close(self):
        if self.proc.poll() is None and "LINGER_LINK" in self.env:
            self.call("quit", ok=True)
        try:
            self.proc.wait(10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        self.log.close()


def settle_fly(g):
    """Every wanted tile built and faded in, three looks in a row."""
    calm, end = 0, time.time() + 120
    while calm < 3:
        t = g.call("fly.state")["tiles"]
        calm = calm + 1 if t["queued"] == 0 and t["fading"] == 0 else 0
        if time.time() > end:
            print(f"  not settled after two minutes: {t['queued']} queued, {t['fading']} fading")
            return
        time.sleep(0.3)


def sheet(shots, path):
    cols = 1 if len(shots) == 1 else 2
    w = 1200 // cols
    h = w * 9 // 16
    rows = -(-len(shots) // cols)
    s = Image.new("RGB", (w * cols, h * rows))
    for k, (name, p) in enumerate(shots):
        im = Image.open(p).convert("RGB")
        im.thumbnail((w, h))
        x, y = k % cols * w, k // cols * h
        s.paste(im, (x, y))
        d = ImageDraw.Draw(s)
        d.rectangle((x, y, x + 8 + 7 * len(name), y + 16), fill=(0, 0, 0))
        d.text((x + 4, y + 2), name, fill=(255, 255, 255))
    s.thumbnail((1200, 1200))
    s.save(path, quality=90)


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("mode", choices=["fly", "map", "walk"])
    a.add_argument("rest", nargs="*")
    a.add_argument("--out")
    a.add_argument("--hour", type=float, default=8.5)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--profile", default="fast")
    # Negative latitudes and yaws look like options to argparse.
    argv = [" " + x if x[0] == "-" and x[1:2].isdigit() else x for x in sys.argv[1:]]
    a = a.parse_args(argv)
    rest = [x.strip() for x in a.rest]
    if a.mode != "walk":
        if not rest:
            sys.exit(f"{a.mode} needs LAT,LON (target/fast/relief site prints the site)")
        lat, lon = map(float, rest.pop(0).split(",")[:2])
    out = pathlib.Path(a.out or f"captures/look/{a.mode}")
    out = out if out.is_absolute() else ROOT / out
    out.mkdir(parents=True, exist_ok=True)

    start = {"fly": ["--fly", "--at", f"{lat},{lon}"] if a.mode == "fly" else [],
             "map": ["--map", "--size", "1200x675"], "walk": []}[a.mode]
    g = Game(a.profile, ["--seed", str(a.seed), *start], out / "game.log")
    shots = []
    try:
        if a.mode == "fly":
            for v in rest or ["300000:-89", "60000:-55", "12000:-25", "2500:-12"]:
                alt, pitch, heading = (v.split(":") + ["-20", "0"][len(v.split(":")) - 1:])[:3]
                g.call("fly.goto", lat=lat, lon=lon, alt_m=float(alt), pitch_deg=float(pitch),
                       heading_deg=float(heading))
                g.call("env.time", hour=a.hour, settle=True)
                settle_fly(g)
                name = f"{float(alt):.0f}m_p{float(pitch):g}_h{float(heading):g}"
                g.call("frame", path=str(out / f"{name}.png"), width=1200, height=675)
                shots.append((name, out / f"{name}.png"))
        elif a.mode == "map":
            for v in rest or ["1200000", "300000", "80000", "20000"]:
                g.call("map.view", lat=lat, lon=lon, span_m=float(v))
                g.call("map.settle", timeout_s=120)
                name = f"span_{float(v):.0f}m"
                g.call("map.frame", path=str(out / f"{name}.png"))
                shots.append((name, out / f"{name}.png"))
        else:
            g.call("env.time", hour=a.hour, settle=True)
            for v in rest or ["0", "90", "180", "270"]:
                g.call("camera.set", yaw_deg=float(v), pitch_deg=-5)
                g.call("eye.settle")
                # The image builds up over frames.
                ready = g.call("ping")["frame"] + 150
                while g.call("ping")["frame"] < ready:
                    time.sleep(0.1)
                name = f"yaw{float(v):g}"
                g.call("frame", path=str(out / f"{name}.png"), width=1200, height=675)
                shots.append((name, out / f"{name}.png"))
    finally:
        g.close()
    sheet(shots, out / "sheet.jpg")
    for _, p in shots:
        print(p)
    print(f"all of them: {out / 'sheet.jpg'}")


main()

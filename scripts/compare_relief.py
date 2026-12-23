#!/usr/bin/env python3
"""Our solved land beside a real place, at the same widths and in the same shading.

  scripts/compare_relief.py region [LAT,LON]    the nest around a place (default: the site), about 40 s
  scripts/compare_relief.py erode [LAT,LON]     the planet's solve alone (default: the highest land), 1.5 min;
                                                ERODE_LEVEL=5 for a quarter of the time

Options: --real NAME (default toiyabe; .dem-cache holds the choices), --seed N, --profile P (default fast; build it
first with scripts/build.sh), --out DIR (default captures/compare/<mode>).

DIR/sheet.jpg has ours on the left and the real place on the right, a row for each width (400, 90 and 30 km).
DIR/blind/ has the same pictures as pairs N_a.jpg and N_b.jpg in random order, for the ground-critic agent;
which is which is in DIR/key.txt. Run it in the background: a new build bakes the planet first.
"""
import argparse, os, pathlib, random, re, subprocess, sys

from PIL import Image, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parent.parent
# Width of the real view (m) and the zoom of the elevation tiles that hold it.
WIDTHS = {"region": [(400_000, "_z8"), (90_000, "_z10"), (30_000, "")],
          "erode": [(1_600_000, "_z6"), (400_000, "_z8"), (90_000, "_z10")]}
PX = 590


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode", choices=list(WIDTHS))
    p.add_argument("at", nargs="?")
    p.add_argument("--real", default="toiyabe")
    p.add_argument("--seed", default="1")
    p.add_argument("--profile", default="fast")
    p.add_argument("--out")
    # A southern latitude looks like an option to argparse.
    a = p.parse_args([" " + x if x[0] == "-" and x[1:2].isdigit() else x for x in sys.argv[1:]])
    out = ROOT / (a.out or f"captures/compare/{a.mode}")
    (out / "blind").mkdir(parents=True, exist_ok=True)
    relief = ROOT / "target" / a.profile / "relief"

    def run(*args, **env):
        r = subprocess.run([relief, *args], cwd=ROOT, env=os.environ | env, capture_output=True, text=True)
        if r.returncode or "panicked" in r.stderr:
            sys.exit(f"relief {' '.join(args)}:\n{r.stdout[-1500:]}{r.stderr[-1500:]}")
        return r.stdout

    for _, z in WIDTHS[a.mode]:
        if not (ROOT / f".dem-cache/{a.real}{z}.json").exists():
            sys.exit(f"no .dem-cache/{a.real}{z}: fetch it with scripts/dem_fetch.py {z[1:]}")
    key = "REGION_OUT" if a.mode == "region" else "ERODE_OUT"
    log = run(a.mode, a.seed, *([a.at.strip()] if a.at else []), **{key: str(out / "ours")})
    (out / "relief.log").write_text(log)

    if a.mode == "region":
        # Each picture is 1024 cells of one level; take the width we want out of the finest that holds it.
        cell = {int(m[1]): float(m[2]) for m in re.finditer(r"level +(\d+): +\d+ km of +([\d.]+) m cells", log)}
        if not cell:
            sys.exit("could not read the cell sizes in relief's output; see " + str(out / "relief.log"))

    rows, keys = [], []
    for k, (width, z) in enumerate(WIDTHS[a.mode], 1):
        if a.mode == "region":
            level = max((l for l, c in cell.items() if c * 1024 >= width), default=min(cell))
            ours = Image.open(out / f"ours_l{level}.ppm")
            side = min(1024, round(width / cell[level]))
            o = (1024 - side) // 2
            ours = ours.crop((o, o, o + side, o + side))
        else:
            ours = Image.open(out / f"ours_{width // 1000}km.ppm")
        run("shade", a.real + z, str(width), str(min(ours.width, 1024)), str(out / "real.ppm"))
        real = Image.open(out / "real.ppm")
        pair = [im.convert("RGB").resize((PX, PX), Image.LANCZOS) for im in (ours, real)]
        rows.append((width, pair))
        flip = random.random() < 0.5
        for name, im in zip("ab", reversed(pair) if flip else pair):
            im.save(out / "blind" / f"{k}_{name}.jpg", quality=92)
        keys.append(f"{k}: {width // 1000} km across, real is {'a' if flip else 'b'}")
    (out / "key.txt").write_text("\n".join(keys) + "\n")
    (out / "real.ppm").unlink()

    sheet = Image.new("RGB", (2 * PX + 10, len(rows) * (PX + 10)), (0, 0, 0))
    d = ImageDraw.Draw(sheet)
    for r, (width, pair) in enumerate(rows):
        for c, im in enumerate(pair):
            x, y = c * (PX + 10), r * (PX + 10)
            sheet.paste(im, (x, y))
            text = f"{'ours' if c == 0 else a.real}, {width // 1000} km"
            d.rectangle((x, y, x + 8 + 7 * len(text), y + 16), fill=(0, 0, 0))
            d.text((x + 4, y + 2), text, fill=(255, 255, 255))
    sheet.thumbnail((1200, 1200))
    sheet.save(out / "sheet.jpg", quality=92)
    print("\n".join(log.splitlines()[:2]))
    print(f"side by side: {out / 'sheet.jpg'}\nblind pairs:  {out / 'blind'}")


main()

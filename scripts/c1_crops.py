#!/usr/bin/env python3
"""C1 blind test on near-field ground: build A/B pairs of ground crops, one from the game and one
from a reference photo (docs/references/desert-wash.md), in random order, with the key kept apart.

  scripts/c1_crops.py game1.png:x,y,w game2.png:x,y,w ... --photos o41.jpg:x,y,w ... --out DIR

Each crop is a square (x, y, side) in source pixels. Both sides are resized to 512 px and saved as
JPEG at the same quality, so file format and size give nothing away. The pairs go to DIR/pairs/,
the key to DIR/key.json (not to be shown to the judge).
"""
import argparse
import json
import os
import random

from PIL import Image


def crop(spec, size=512):
    path, box = spec.rsplit(":", 1)
    x, y, w = (int(v) for v in box.split(","))
    return Image.open(path).convert("RGB").crop((x, y, x + w, y + w)).resize((size, size), Image.Resampling.LANCZOS)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("game", nargs="+")
    ap.add_argument("--photos", nargs="+", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", type=int, default=13)
    a = ap.parse_args()
    n = min(len(a.game), len(a.photos))
    rng = random.Random(a.seed)
    os.makedirs(os.path.join(a.out, "pairs"), exist_ok=True)
    key = []
    for i in range(n):
        g, p = crop(a.game[i]), crop(a.photos[i])
        game_side = rng.choice("AB")
        left, right = (g, p) if game_side == "A" else (p, g)
        pair = Image.new("RGB", (1024 + 16, 512), (255, 255, 255))
        pair.paste(left, (0, 0))
        pair.paste(right, (512 + 16, 0))
        name = f"pair{i + 1}.jpg"
        pair.save(os.path.join(a.out, "pairs", name), quality=88)
        key.append({"pair": i + 1, "game": game_side, "game_src": a.game[i], "photo_src": a.photos[i]})
    with open(os.path.join(a.out, "key.json"), "w") as f:
        json.dump(key, f, indent=1)
    print(f"{n} pairs in {a.out}/pairs")


if __name__ == "__main__":
    main()

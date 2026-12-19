# Build a labelled frame set: clean map frames, real faults, and synthetic tile faults.
import json, random
from PIL import Image, ImageDraw, ImageFilter
rng = random.Random(5)
F = "frames/"; O = "eval/"
clean = ["land_2","land_3","land_6","land_7","land_9","land_8","clean_d","land_4","land_5","land_11"]
real = {"land_0":"straight_lines","land_1":"straight_lines","land_10":"straight_lines","biomes_wide":"straight_lines"}
items = []
def save(im, name, label):
    im.convert("RGB").resize((1200, 675), Image.Resampling.LANCZOS).save(O + name + ".png")
    items.append({"name": name, "label": label})
def tile(im):
    s = rng.choice([128, 160, 200]); x = rng.randrange(100, im.width - s - 100); y = rng.randrange(80, im.height - s - 80)
    return x, y, s
for n in clean: save(Image.open(F + n + ".png"), n, "clean")
for n, l in real.items(): save(Image.open(F + n + ".png"), n, l)
kinds = ["hole", "coarse_tile", "seam", "grid", "tint_tile"]
for i, n in enumerate(clean[:8]):
    for k in (kinds[i % 5], kinds[(i + 2) % 5]):
        im = Image.open(F + n + ".png").convert("RGB")
        x, y, s = tile(im)
        if k == "hole":
            ImageDraw.Draw(im).rectangle((x, y, x + s, y + s), fill=(0, 0, 0))
        elif k == "coarse_tile":
            t = im.crop((x, y, x + s, y + s)); t = t.resize((s // 16, s // 16), Image.Resampling.BOX).resize((s, s), Image.Resampling.NEAREST); im.paste(t, (x, y))
        elif k == "seam":
            t = im.crop((x, y, x + 2 * s, y + 2 * s)).transpose(Image.Transpose.FLIP_LEFT_RIGHT); im.paste(t, (x, y))
        elif k == "grid":
            d = ImageDraw.Draw(im)
            for gx in range(0, im.width, 200): d.line((gx, 0, gx, im.height), fill=tuple(int(c * 0.85) for c in im.getpixel((gx, 10))), width=2)
            for gy in range(0, im.height, 200): d.line((0, gy, im.width, gy), fill=tuple(int(c * 0.85) for c in im.getpixel((10, gy))), width=2)
        elif k == "tint_tile":
            t = im.crop((x, y, x + s, y + s)).point(lambda v: min(255, int(v * 1.12))); im.paste(t, (x, y))
        save(im, f"{n}__{k}", k)
json.dump(items, open(O + "labels.json", "w"), indent=1)
from collections import Counter; print(len(items), Counter(i["label"] for i in items))

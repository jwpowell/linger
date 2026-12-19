import json, random
from PIL import Image, ImageDraw, ImageFilter, ImageEnhance
rng = random.Random(11); F = "frames/"
clean = ["land_2","land_3","land_6","land_7","land_9","land_8","clean_d","land_4","land_5","land_11"]
items = []
def save(im, name, label, d="hard/"):
    im.convert("RGB").resize((1200, 675), Image.Resampling.LANCZOS).save(d + name + ".png"); items.append({"name": name, "label": label})
for n in clean: save(Image.open(F + n + ".png"), n, "clean")
for n in ["land_0","land_1","land_10","biomes_wide"]: save(Image.open(F + n + ".png"), n, "straight_lines")
def box(im): s = rng.choice([160, 220]); return rng.randrange(150, im.width - s - 150), rng.randrange(100, im.height - s - 100), s
for i, n in enumerate(clean):
    for k in (["tint_tile", "coarse_tile", "seam", "grid"][i % 4], ["tint_tile", "coarse_tile", "seam", "grid"][(i + 1) % 4]):
        im = Image.open(F + n + ".png").convert("RGB"); x, y, s = box(im)
        if k == "tint_tile": im.paste(im.crop((x, y, x + s, y + s)).point(lambda v: min(255, int(v * 1.05))), (x, y))
        elif k == "coarse_tile": t = im.crop((x, y, x + s, y + s)); im.paste(t.resize((s // 5, s // 5), Image.Resampling.BOX).resize((s, s), Image.Resampling.BILINEAR), (x, y))
        elif k == "seam": im.paste(im.crop((x + 24, y + 12, x + s + 24, y + s + 12)), (x, y))
        elif k == "grid":
            dr = ImageDraw.Draw(im)
            for gx in range(100, im.width, 256): dr.line((gx, 0, gx, im.height), fill=tuple(int(c * 0.93) for c in im.getpixel((gx, 10))), width=1)
            for gy in range(100, im.height, 256): dr.line((0, gy, im.width, gy), fill=tuple(int(c * 0.93) for c in im.getpixel((10, gy))), width=1)
        save(im, f"{n}__{k}", k)
json.dump(items, open("hard/labels.json", "w"), indent=1)
# Photo ladder: original vs altered copy of the same real photo, three strengths per alteration.
import os
P = "/home/jeremy/projects/linger/captures/c1/photos/"; photos = sorted(os.listdir(P))[:12]; lad = []
def alter(im, kind, lvl):
    if kind == "repeat":   # texture repetition: the image rebuilt from copies of one patch
        p = {1: 256, 2: 170, 3: 128}[lvl]; t = im.crop((64, 64, 64 + p, 64 + p)); out = im.copy()
        for yy in range(0, 512, p):
            for xx in range(0, 512, p): out.paste(t, (xx, yy))
        return out
    if kind == "smooth": return im.filter(ImageFilter.GaussianBlur({1: 2.0, 2: 1.2, 3: 0.7}[lvl]))
    if kind == "flat":   return ImageEnhance.Contrast(im).enhance({1: 0.55, 2: 0.7, 3: 0.82}[lvl])
for i, f in enumerate(photos):
    im = Image.open(P + f).convert("RGB"); s = min(im.size); im = im.crop((0, 0, s, s)).resize((512, 512), Image.Resampling.LANCZOS)
    kind = ["repeat", "smooth", "flat"][i % 3]
    for lvl in (1, 2, 3):
        alt = alter(im, kind, lvl); side = rng.choice("AB")
        pair = Image.new("RGB", (1040, 512), "white"); a, b = (alt, im) if side == "A" else (im, alt)
        pair.paste(a, (0, 0)); pair.paste(b, (528, 0)); name = f"{i:02d}_{kind}_{lvl}"
        pair.save(f"ladder/{name}.jpg", quality=90); lad.append({"name": name, "kind": kind, "level": lvl, "altered": side})
json.dump(lad, open("ladder/labels.json", "w"), indent=1)
print(len(items), "hard frames,", len(lad), "ladder pairs")

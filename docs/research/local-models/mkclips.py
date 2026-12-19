import json, random
from PIL import Image, ImageDraw
rng = random.Random(3); lab = []
for k in range(6):
    frames = [Image.open(f"clips/c{k}_{f}.png").convert("RGB").resize((560, 315)) for f in range(4)]
    kind = ["clean", "pop_coarse", "clean", "pop_hole", "pop_coarse", "clean"][k]
    if kind != "clean":
        i = rng.choice([1, 2]); im = frames[i]; s = 70; x = rng.randrange(60, 430); y = rng.randrange(40, 200)
        if kind == "pop_hole": ImageDraw.Draw(im).rectangle((x, y, x + s, y + s), fill=(0, 0, 0))
        else:
            t = im.crop((x, y, x + s, y + s)).resize((5, 5), Image.Resampling.BOX).resize((s, s), Image.Resampling.NEAREST); im.paste(t, (x, y))
    strip = Image.new("RGB", (1130, 640), "white")
    for i, im in enumerate(frames):
        strip.paste(im, ((i % 2) * 570, (i // 2) * 325)); ImageDraw.Draw(strip).text(((i % 2) * 570 + 6, (i // 2) * 325 + 4), str(i + 1), fill=(255, 0, 0))
    strip.save(f"clips/strip{k}.png"); lab.append({"strip": k, "label": kind})
json.dump(lab, open("clips/labels.json", "w")); print(lab)

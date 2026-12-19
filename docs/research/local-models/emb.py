# Embedding models as a numeric guard rail: game crops vs real photos, by C1 round.
import json, os, re, sys
import numpy as np, torch
from PIL import Image
from transformers import AutoModel, AutoImageProcessor
from sklearn.linear_model import LogisticRegression
C1 = "/home/jeremy/projects/linger/captures/c1/"; name = sys.argv[1]
proc = AutoImageProcessor.from_pretrained(name); model = AutoModel.from_pretrained(name).eval()
def emb(ims):
    with torch.no_grad():
        x = proc(images=ims, return_tensors="pt")
        if "siglip" in name:
            f = model.get_image_features(**x); f = getattr(f, "pooler_output", f)
        else: f = model(**x).pooler_output
    f = f.numpy(); return f / np.linalg.norm(f, axis=1, keepdims=True)
crops = []   # (round, is_game, image)
for r in ["", "r2", "r3", "r4", "r5", "r6", "r7"]:
    for pd, kf in (("pairs", "key.json"), ("wpairs", "wkey.json")):
        d = os.path.join(C1, r, pd)
        if not os.path.isdir(d): continue
        for k in json.load(open(os.path.join(C1, r, kf))):
            f = [x for x in os.listdir(d) if re.fullmatch(rf"w?pair{k['pair']}\.\w+", x)]
            if not f: continue
            im = Image.open(os.path.join(d, f[0])).convert("RGB"); w = im.width; h = im.height
            A = im.crop((0, 0, h, h)); B = im.crop((w - h, 0, w, h))
            crops += [(r or "r1", k["game"] == "A", A), (r or "r1", k["game"] == "B", B)]
E = emb([c[2] for c in crops]); y = np.array([c[1] for c in crops]); rounds = [c[0] for c in crops]
acc = []
for r in sorted(set(rounds)):   # train on the other rounds, test on this one
    te = np.array([x == r for x in rounds]); clf = LogisticRegression(max_iter=2000, C=1.0).fit(E[~te], y[~te])
    acc.append(clf.score(E[te], y[te]))
photos = E[~y]
print(f"{name}: held-out-round game/photo accuracy {np.mean(acc):.2f} (per round {', '.join(f'{a:.2f}' for a in acc)})")
print("  per round, game crops' mean cosine distance to nearest real photo:",
      ", ".join(f"{r} {np.mean([1 - max(photos @ E[i]) for i in range(len(crops)) if rounds[i] == r and y[i]]):.3f}" for r in sorted(set(rounds))))
U = [photos[0]]
for p in photos:
    if max(np.array(U) @ p) < 0.995: U.append(p)
U = np.array(U)
print(f"  distinct photos {len(U)}; photo-to-nearest-other-photo baseline: {np.mean([1 - np.sort(U @ p)[-2] for p in U]):.3f}")
lad = json.load(open("ladder/labels.json")); dist = {}
for l in lad:
    im = Image.open(f"ladder/{l['name']}.jpg").convert("RGB"); a, b = emb([im.crop((0, 0, 512, 512)), im.crop((528, 0, 1040, 512))])
    dist.setdefault((l["kind"], l["level"]), []).append(1 - float(a @ b))
print("  ladder, distance original-to-altered (strong/medium/subtle):", "  ".join(f"{k} " + "/".join(f"{np.mean(dist[(k, v)]):.3f}" for v in (1, 2, 3)) for k in ("repeat", "smooth", "flat")))

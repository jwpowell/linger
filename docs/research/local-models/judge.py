# Score a local VLM on labelled map frames: defect / clean, and which kind.
import base64, json, sys, time, urllib.request, re
URL = "http://127.0.0.1:13305/api/v1/chat/completions"
model = sys.argv[1]; think = len(sys.argv) > 2 and sys.argv[2] == "think"; D = (sys.argv[3] if len(sys.argv) > 3 else "eval") + "/"
PROMPT = """This is a frame from a procedurally generated terrain map (shaded relief, sea in blue). Real land has no straight lines, squares or tile edges. Inspect it for rendering or generation defects:
- hole: a missing/black rectangular tile
- coarse_tile: a square region much blurrier or blockier (pixelated) than its surroundings
- seam: a straight discontinuity where terrain does not continue across a tile edge
- grid: regular straight lines forming a grid
- tint_tile: a square region slightly brighter or darker than its surroundings
- straight_lines: land features (coasts, valleys, colour boundaries) running along perfectly straight horizontal or vertical lines
Answer with JSON only: {"defect": true|false, "kinds": [...], "where": "short description"}"""
def ask(path):
    b64 = base64.b64encode(open(path, "rb").read()).decode()
    body = {"model": model, "temperature": 0, "max_tokens": 4000 if think else 300,
            "messages": [{"role": "user", "content": [{"type": "text", "text": PROMPT},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64," + b64}}]}],
            "chat_template_kwargs": {"enable_thinking": think}}
    t = time.time()
    r = json.load(urllib.request.urlopen(urllib.request.Request(URL, json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=600))
    txt = r["choices"][0]["message"]["content"] or ""
    return txt, time.time() - t, r.get("usage", {})
items = json.load(open(D + "labels.json"))
res = []; tp = fp = tn = fn = kind_ok = 0
for it in items:
    txt, dt, u = ask(D + it["name"] + ".png")
    m = re.search(r"\{.*\}", txt, re.S)
    try: j = json.loads(m.group(0))
    except Exception: j = {"defect": None, "kinds": [], "raw": txt[:200]}
    truth = it["label"] != "clean"; said = bool(j.get("defect"))
    tp += truth and said; fn += truth and not said; fp += said and not truth; tn += not truth and not said
    if truth and it["label"] in (j.get("kinds") or []): kind_ok += 1
    res.append({**it, "said": j, "s": round(dt, 1), "usage": u})
    print(f"{it['name']:28s} truth={it['label']:14s} said={str(j.get('defect')):5s} {j.get('kinds')} {dt:5.1f}s", flush=True)
n_bad = tp + fn
print(f"\n{model} think={think}: detect {tp}/{n_bad} faulty, false alarms {fp}/{fp+tn} clean, right kind {kind_ok}/{n_bad}; "
      f"mean {sum(r['s'] for r in res)/len(res):.1f} s/frame")
json.dump(res, open(f"res_{D[:-1]}_{model}_{'think' if think else 'fast'}.json", "w"), indent=1)

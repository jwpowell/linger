# C1 blind pairs: can the local VLM tell the game render from the photograph?
import base64, json, sys, time, urllib.request, re, os
URL = "http://127.0.0.1:13305/api/v1/chat/completions"
model = sys.argv[1]; C1 = "/home/jeremy/projects/linger/captures/c1/"
PROMPT = ("Two square crops of desert ground side by side: left is A, right is B. One is a real photograph, the other is a "
          "computer render. Which one is the render? Answer JSON only: {\"render\": \"A\"|\"B\", \"confidence\": 0-100, \"giveaway\": \"few words\"}")
jobs = []
for r in ["", "r2", "r3", "r4", "r5", "r6", "r7"]:
    for pd, kf in (("pairs", "key.json"), ("wpairs", "wkey.json")):
        d = os.path.join(C1, r, pd)
        if not os.path.isdir(d): continue
        for k in json.load(open(os.path.join(C1, r, kf))):
            f = [x for x in os.listdir(d) if re.fullmatch(rf"w?pair{k['pair']}\.\w+", x)]
            if f: jobs.append((f"{r or 'r1'}/{pd}/{f[0]}", os.path.join(d, f[0]), k["game"]))
ok = 0; t0 = time.time(); out = []
for name, path, truth in jobs:
    b64 = base64.b64encode(open(path, "rb").read()).decode()
    mime = "png" if path.endswith("png") else "jpeg"
    body = {"model": model, "temperature": 0, "max_tokens": 200, "chat_template_kwargs": {"enable_thinking": False},
            "messages": [{"role": "user", "content": [{"type": "text", "text": PROMPT},
                {"type": "image_url", "image_url": {"url": f"data:image/{mime};base64," + b64}}]}]}
    txt = json.load(urllib.request.urlopen(urllib.request.Request(URL, json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=600))["choices"][0]["message"]["content"]
    m = re.search(r"\{.*\}", txt or "", re.S)
    try: j = json.loads(m.group(0))
    except Exception: j = {}
    hit = j.get("render") == truth; ok += hit
    out.append({"pair": name, "truth": truth, **j}); print(f"{name:22s} truth={truth} said={j.get('render')} {j.get('confidence')} {j.get('giveaway')}", flush=True)
print(f"\n{model}: picked the render {ok}/{len(jobs)} ({100*ok/len(jobs):.0f}%), {(time.time()-t0)/len(jobs):.1f} s/pair")
json.dump(out, open(f"pairs_{model}.json", "w"), indent=1)

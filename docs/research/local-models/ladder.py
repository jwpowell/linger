# Judge sharpness: real photo vs the same photo altered, three strengths. Which side is altered?
import base64, json, sys, time, urllib.request, re
URL = "http://127.0.0.1:13305/api/v1/chat/completions"; model = sys.argv[1]
P = ("Two square images of natural ground side by side: left is A, right is B. One is an untouched real photograph. The other is "
     "a computer render or a digitally altered copy (for example repeated texture tiles, lost fine detail, or flattened shading). "
     "Which one is not the untouched photograph? Answer JSON only: {\"fake\": \"A\"|\"B\", \"why\": \"few words\"}")
lab = json.load(open("ladder/labels.json")); score = {}; t0 = time.time()
for l in lab:
    b64 = base64.b64encode(open(f"ladder/{l['name']}.jpg", "rb").read()).decode()
    body = {"model": model, "temperature": 0, "max_tokens": 200, "chat_template_kwargs": {"enable_thinking": False},
            "messages": [{"role": "user", "content": [{"type": "text", "text": P}, {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64," + b64}}]}]}
    txt = json.load(urllib.request.urlopen(urllib.request.Request(URL, json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=900))["choices"][0]["message"]["content"] or ""
    m = re.search(r"\{.*\}", txt, re.S)
    try: j = json.loads(m.group(0))
    except Exception: j = {}
    k = (l["kind"], l["level"]); s = score.setdefault(k, [0, 0]); s[1] += 1; s[0] += j.get("fake") == l["altered"]
print(f"{model} ladder (strong/medium/subtle):", "  ".join(f"{kind} " + " ".join(f"{score[(kind,v)][0]}/{score[(kind,v)][1]}" for v in (1,2,3)) for kind in ("repeat","smooth","flat")),
      f"total {sum(s[0] for s in score.values())}/{len(lab)}, {(time.time()-t0)/len(lab):.1f} s/pair")

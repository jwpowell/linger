import base64, json, sys, time, urllib.request, re
URL = "http://127.0.0.1:13305/api/v1/chat/completions"; model = sys.argv[1]
P = ("Four consecutive frames (numbered 1-4, left to right then top to bottom) of a terrain map zooming in steadily. "
     "Terrain must stay consistent: nothing may appear, vanish, turn blocky or go black in one frame only. "
     "Is there a frame where some square region pops (is missing, black, or much blockier than in the frames around it)? "
     "Answer JSON only: {\"pop\": true|false, \"frame\": 0-4, \"where\": \"few words\"}")
lab = json.load(open("clips/labels.json")); ok = 0
for l in lab:
    b64 = base64.b64encode(open(f"clips/strip{l['strip']}.png", "rb").read()).decode(); t = time.time()
    body = {"model": model, "temperature": 0, "max_tokens": 200, "chat_template_kwargs": {"enable_thinking": False},
            "messages": [{"role": "user", "content": [{"type": "text", "text": P}, {"type": "image_url", "image_url": {"url": "data:image/png;base64," + b64}}]}]}
    txt = json.load(urllib.request.urlopen(urllib.request.Request(URL, json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=600))["choices"][0]["message"]["content"] or ""
    m = re.search(r"\{.*\}", txt, re.S); j = json.loads(m.group(0)) if m else {}
    hit = bool(j.get("pop")) == (l["label"] != "clean"); ok += hit
    print(f"strip{l['strip']} {l['label']:11s} said {j} {time.time()-t:.1f}s", flush=True)
print(f"{model}: clips right {ok}/{len(lab)}")

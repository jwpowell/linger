import base64, json, sys, time, urllib.request, re
URL = "http://127.0.0.1:13305/api/v1/chat/completions"
model = sys.argv[1]; think = sys.argv[2] == "think"
P = ("Shaded-relief map of generated terrain. Natural land never follows the image axes. Look carefully: is there any "
     "valley, lowland band, coastline, water body or colour boundary that runs along a perfectly straight horizontal or vertical line "
     "(for example a straight cross or plus shape)? Answer JSON only: {\"straight\": true|false, \"where\": \"few words\"}")
names = ["land_0","land_1","land_10","biomes_wide","land_2","land_3","land_6","land_7","land_9","land_8","clean_d","land_4","land_5","land_11"]
for n in names:
    b64 = base64.b64encode(open(f"eval/{n}.png","rb").read()).decode(); t=time.time()
    body = {"model": model, "temperature": 0, "max_tokens": 6000 if think else 200, "chat_template_kwargs": {"enable_thinking": think},
            "messages": [{"role": "user", "content": [{"type": "text", "text": P}, {"type": "image_url", "image_url": {"url": "data:image/png;base64," + b64}}]}]}
    txt = json.load(urllib.request.urlopen(urllib.request.Request(URL, json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=900))["choices"][0]["message"]["content"] or ""
    m = re.search(r"\{.*\}", txt, re.S)
    print(f"{n:12s} {re.sub(r"\s+", " ", m.group(0) if m else txt[-120:]):90.90s} {time.time()-t:5.1f}s", flush=True)

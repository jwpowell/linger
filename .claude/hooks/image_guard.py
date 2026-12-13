#!/usr/bin/env python3
"""PreToolUse guard for Read: images over 1200 px fill the context (a 2560x1440 frame costs as much
as a long file). Downscale or crop first, e.g. magick IN -resize 1200x1200 OUT.jpg."""
import json
import sys

path = json.load(sys.stdin).get("tool_input", {}).get("file_path", "")
if path.lower().endswith((".png", ".jpg", ".jpeg", ".webp")):
    try:
        from PIL import Image

        w, h = Image.open(path).size
    except Exception:
        sys.exit(0)
    if max(w, h) > 1200:
        print(f"{path} is {w}x{h}. Downscale or crop to 1200 px or less before reading "
              "(magick IN -resize 1200x1200 OUT.jpg), or measure it with a probe instead.", file=sys.stderr)
        sys.exit(2)

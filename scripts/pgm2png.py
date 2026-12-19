#!/usr/bin/env python3
"""Convert an 8-bit binary PGM to PNG with the standard library: scripts/pgm2png.py in.pgm out.png [scale]"""
import struct, sys, zlib
data = open(sys.argv[1], "rb").read()
parts = data.split(maxsplit=4)
w, h = int(parts[1]), int(parts[2])
px = parts[4][: w * h] if len(parts[4]) >= w * h else data[-w * h :]
px = data[-w * h :]
step = int(sys.argv[3]) if len(sys.argv) > 3 else 1
rows = [bytes(px[y * w : (y + 1) * w : step]) for y in range(0, h, step)]
ow, oh = len(rows[0]), len(rows)
raw = b"".join(b"\x00" + r for r in rows)
def chunk(t, b):
    return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b) & 0xFFFFFFFF)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", ow, oh, 8, 0, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
open(sys.argv[2], "wb").write(png)

#!/usr/bin/env python3
"""Fetch real elevation for the reference regions (M1: "slope and drainage statistics of a generated
region sit within the range of real elevation data for the same kind of terrain").

Source: AWS Terrain Tiles (Mapzen terrarium encoding), https://registry.opendata.aws/terrain-tiles/,
built mostly from SRTM 1 arc-second over these regions (public domain, NASA/USGS; the tile set asks
for attribution, see docs/references/dem.md). Zoom 12: about 38 m per pixel at the equator, 30 m at
37 degrees.

Each region is a 4x4 block of tiles (1024 x 1024 pixels, about 30 to 35 km) written to
.dem-cache/<name>.f32 (little-endian float32 metres, row-major, north row first) with
.dem-cache/<name>.json giving the size and the pixel spacing in metres (Web Mercator, so
spacing = 156543.03 cos(lat) / 2^z, the same in x and y). Uses only the standard library.

Usage: scripts/dem_fetch.py            (skips regions already cached)
       scripts/dem_fetch.py coarse     zoom 7, 2x2 tiles (512 px, about 0.85 to 1.2 km, 450 to 600 km)
                                       to <name>_z7, for the 1.2 km level the erosion solver makes (0026)
       scripts/dem_fetch.py zN         zoom N, 4x4 tiles (1024 px) to <name>_zN: z8 about 480 m and 490 km,
                                       z10 about 120 m and 120 km, for map views of ranges (M2.5 rung 3)
"""
import json
import math
import os
import struct
import sys
import urllib.request
import zlib

Z = 12
N = 4  # tiles per side
URL = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"

# name: (kind, lat, lon, note). Kinds match the generator's terrain classes in planet::relief.
REGIONS = {
    "annapurna": ("young_range", 28.45, 83.95, "Himalaya, Annapurna south face"),
    "southern_alps": ("young_range", -43.55, 170.25, "New Zealand, Alpine Fault front"),
    "taiwan": ("young_range", 23.55, 121.15, "Taiwan Central Range, east flank"),
    "bernese_alps": ("young_range", 46.55, 7.95, "Switzerland, Bernese Oberland"),
    "sierra_front": ("basin_range", 36.6, -118.2, "Sierra Nevada east front, Owens Valley"),
    "toiyabe": ("basin_range", 39.25, -117.15, "Nevada, Toiyabe Range and Big Smoky Valley"),
    "panamint": ("basin_range", 36.15, -117.05, "Panamint Range and Death Valley"),
    "smokies": ("old_range", 35.6, -83.5, "Great Smoky Mountains"),
    "allegheny": ("old_range", 38.2, -80.2, "West Virginia, Allegheny Mountains"),
    "kansas": ("plains", 38.6, -98.6, "Kansas, Smoky Hills"),
}


def tile_xy(lat, lon, z):
    n = 2**z
    x = (lon + 180.0) / 360.0 * n
    r = math.radians(lat)
    y = (1.0 - math.asinh(math.tan(r)) / math.pi) / 2.0 * n
    return x, y


def decode_png_rgb(data):
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos, idat, w, h = 8, b"", 0, 0
    while pos < len(data):
        (ln,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + ln]
        if kind == b"IHDR":
            w, h, depth, ctype, _, _, inter = struct.unpack(">IIBBBBB", body)
            assert depth == 8 and ctype == 2 and inter == 0, (depth, ctype, inter)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + ln
    raw = zlib.decompress(idat)
    bpp, stride = 3, w * 3
    out = bytearray(h * stride)
    prev = bytearray(stride)
    p = 0
    for row in range(h):
        f = raw[p]
        line = bytearray(raw[p + 1 : p + 1 + stride])
        p += 1 + stride
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if f == 1:
                line[i] = (line[i] + a) & 255
            elif f == 2:
                line[i] = (line[i] + b) & 255
            elif f == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif f == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 255
        out[row * stride : (row + 1) * stride] = line
        prev = line
    return w, h, out


def fetch(name, lat, lon, cache, Z=Z, N=N):
    x, y = tile_xy(lat, lon, Z)
    x0, y0 = int(x) - N // 2, int(y) - N // 2
    size = 256 * N
    grid = [0.0] * (size * size)
    for ty in range(N):
        for tx in range(N):
            url = URL.format(z=Z, x=x0 + tx, y=y0 + ty)
            data = urllib.request.urlopen(url, timeout=60).read()
            w, h, px = decode_png_rgb(data)
            assert w == 256 and h == 256
            for r in range(256):
                for c in range(256):
                    k = (r * 256 + c) * 3
                    e = px[k] * 256 + px[k + 1] + px[k + 2] / 256.0 - 32768.0
                    grid[(ty * 256 + r) * size + tx * 256 + c] = e
    # Pixel spacing at the block's centre latitude.
    n = 2**Z
    yc = y0 + N / 2
    lat_c = math.degrees(math.atan(math.sinh(math.pi * (1 - 2 * yc / n))))
    spacing = 156543.03392 * math.cos(math.radians(lat_c)) / n
    with open(os.path.join(cache, name + ".f32"), "wb") as f:
        f.write(struct.pack("<%df" % len(grid), *grid))
    return {"size": size, "spacing_m": spacing, "lat": lat_c, "lon": lon, "z": Z, "x0": x0, "y0": y0}


def main():
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
    cache = os.path.join(root, ".dem-cache")
    os.makedirs(cache, exist_ok=True)
    coarse = sys.argv[1:] == ["coarse"]
    zoom = int(sys.argv[1][1:]) if len(sys.argv) > 1 and sys.argv[1][:1] == "z" else None
    for name, (kind, lat, lon, note) in REGIONS.items():
        if coarse:
            name += "_z7"
        elif zoom is not None:
            name += "_z%d" % zoom
        meta_path = os.path.join(cache, name + ".json")
        if os.path.exists(meta_path):
            continue
        print("fetching", name, file=sys.stderr)
        if coarse:
            meta = fetch(name, lat, lon, cache, 7, 2)
        elif zoom is not None:
            meta = fetch(name, lat, lon, cache, zoom, 4)
        else:
            meta = fetch(name, lat, lon, cache)
        meta.update({"name": name, "kind": kind, "note": note})
        with open(meta_path, "w") as f:
            json.dump(meta, f, indent=1)


if __name__ == "__main__":
    main()

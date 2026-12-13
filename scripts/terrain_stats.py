#!/usr/bin/env python3
"""Terrain shape statistics for W6's check against real land: the same numbers for a lidar DEM
and for a generated region, at the same grid spacing.

  terrain_stats.py DEM.tif --cell 60            # a GeoTIFF (3DEP 1 m), block-averaged to 60 m
  terrain_stats.py region.f32 --n 512 --cell 60  # raw little-endian f32 heights from region_solve
  terrain_stats.py patch.ppm.f32 --n 1024 --raw-cell 2 --cell 4  # a band C patch, averaged to 4 m

Prints JSON: slope percentiles (rise over run, steepest descent), the share of ground steeper than
0.5 and 0.7, the slope-area relation along channels (log-binned medians and the fitted exponent,
the concavity), and drainage density with mean channel spacing for a channel-head area threshold.
Needs numpy (and tifffile for GeoTIFFs); run it from a venv, not the system python.
"""
import argparse
import json
import sys

import numpy as np


def load(args):
    if args.path.endswith(".tif"):
        import tifffile
        z = tifffile.imread(args.path).astype(np.float64)
        z[z < -1000] = np.nan
        src = args.src_cell
    else:
        z = np.fromfile(args.path, dtype="<f4").astype(np.float64).reshape(args.n, args.n)
        src = args.raw_cell or args.cell
    k = max(1, int(round(args.cell / src)))
    if k > 1:
        h, w = (z.shape[0] // k) * k, (z.shape[1] // k) * k
        z = np.nanmean(z[:h, :w].reshape(h // k, k, w // k, k), axis=(1, 3))
    return z, src * k


def d8(z, cell):
    """Receiver offsets and slope by steepest descent; flat or pit cells get slope 0."""
    h, w = z.shape
    best = np.zeros_like(z)
    rec = np.full(z.shape, -1, dtype=np.int64)
    idx = np.arange(h * w).reshape(h, w)
    zp = np.pad(z, 1, constant_values=np.inf)
    ip = np.pad(idx, 1, constant_values=-1)
    for di in (-1, 0, 1):
        for dj in (-1, 0, 1):
            if di == 0 and dj == 0:
                continue
            d = cell * (2 ** 0.5 if di and dj else 1.0)
            zn = zp[1 + di:1 + di + h, 1 + dj:1 + dj + w]
            s = (z - zn) / d
            better = np.nan_to_num(s, nan=-1) > best
            best = np.where(better, s, best)
            rec = np.where(better, ip[1 + di:1 + di + h, 1 + dj:1 + dj + w], rec)
    return best, rec


def accumulate(z, rec, cell):
    """Contributing area by D8, highest cells first."""
    flat = z.ravel()
    order = np.argsort(-np.nan_to_num(flat, nan=-1e9), kind="stable")
    area = np.full(flat.shape, cell * cell)
    r = rec.ravel()
    for k in order:
        if r[k] >= 0:
            area[r[k]] += area[k]
    return area.reshape(z.shape)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("path")
    ap.add_argument("--cell", type=float, default=60.0, help="analysis grid spacing (m)")
    ap.add_argument("--src-cell", type=float, default=1.0, help="GeoTIFF pixel size (m)")
    ap.add_argument("--n", type=int, default=512, help="raw grid size")
    ap.add_argument("--raw-cell", type=float, default=None, help="raw grid spacing (m), if not --cell")
    ap.add_argument("--head", type=float, default=2e4, help="channel-head contributing area (m²)")
    args = ap.parse_args()
    z, cell = load(args)
    s, rec = d8(z, cell)
    ok = np.isfinite(z) & (rec >= 0)
    sv = s[ok]
    a = accumulate(z, rec, cell)
    av = a[ok]
    ch = av >= args.head
    bins = np.logspace(np.log10(args.head), np.log10(max(av.max(), args.head * 10)), 12)
    sa = []
    for lo, hi in zip(bins[:-1], bins[1:]):
        m = (av >= lo) & (av < hi) & (sv > 1e-4)
        if m.sum() >= 20:
            sa.append([float(np.sqrt(lo * hi)), float(np.median(sv[m])), int(m.sum())])
    if len(sa) >= 3:
        x, y = np.log10([p[0] for p in sa]), np.log10([p[1] for p in sa])
        theta = float(-np.polyfit(x, y, 1)[0])
    else:
        theta = None
    # Drainage density: channel cells times their length per unit area (D8 length ~ 1.1 cells).
    area_km2 = ok.sum() * cell * cell / 1e6
    length_km = ch.sum() * cell * 1.1 / 1000.0
    dd = length_km / area_km2
    out = {
        "cell_m": cell,
        "cells": int(ok.sum()),
        "slope_p10_p50_p90_p99": [float(np.percentile(sv, q)) for q in (10, 50, 90, 99)],
        "share_steeper_0.5": float((sv > 0.5).mean()),
        "share_steeper_0.7": float((sv > 0.7).mean()),
        "slope_area": sa,
        "concavity": theta,
        "drainage_density_km_per_km2": dd,
        "channel_spacing_m": 1000.0 / (2 * dd) if dd > 0 else None,
    }
    json.dump(out, sys.stdout, indent=1)
    print()


if __name__ == "__main__":
    main()

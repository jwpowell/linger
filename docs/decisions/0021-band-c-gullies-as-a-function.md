# 0021: Band C cuts gullies and ledges as a pure function of the point

Date: 2026-12-13. Status: accepted for the first proof (W6); revisit at PG-G.

## Context

The generator plan asks band C to refine band B's 60 m fields to about 1 m with "a short fixed
stream-power and diffusion solve at 3 m and again at 1 m" per 96 m block. A first version solved
overlapping 256 m windows at 2 m: route water over the window, build the steady-state profile
ks / sqrt(A) up each flow path from band B's own steepness index, keep what lies below band B's
scale, and blend four windows with a partition of unity.

On a hillshade it failed in three ways, all inherent to the method rather than its tuning:

- On a smooth slope D8 routing sends every cell the same way, so the integrated profile drew long
  parallel straight lines at 45 and 90 degrees. Jittered receivers moved them but did not remove them.
- Integrating a profile from the window edge makes neighbouring windows disagree by metres; the
  blend turned that into soft scarps along window rows.
- The box blur that separated the detail from band B's scale printed its kernel.

## Decision

Band C is a pure function of the point over band B's fields, with no per-block solve:

- **Band B's surface** is a cubic B-spline (C2, approximating), so a one-cell channel running
  diagonally does not bead as it did under Catmull-Rom.
- **Gullies:** five octaves (128 m down to 8 m) of stripes running down the local slope, each
  blended from 6 x 6 jittered lattice points with an elongated bell, each steered by the slope the
  coarser octaves left so small gullies feed larger ones. The cut is the cube of (1 - h) / 2: narrow
  floors, broad rounded spurs. An octave of wavelength L cuts at most L Sc / pi (its side stands at
  the bed's critical slope), scaled by how steep the ground is, a third on loose cover, none on a
  playa or where band B's own channel runs. Every control is blended bilinearly from band B's cells.
- **Ledges:** in bare, bedded rock that stands steep, depth below the dipping top of the column is
  remapped per bed package (about 15 joint spacings, uneven), so hard packages form a bench over a
  cliff and soft ones stay as slopes.
- **Band B** spreads water over loose ground by the square of each drop (multiple flow directions)
  and widens receiver jitter to 30%, so fans carry wandering threads, not parallel D8 channels.

Seams cannot exist: every value depends only on the point and the region, so shared edges and repeat
windows are bit-identical by construction (P4 arithmetic only).

## Numbers

At 4 m, three 2 km range sites against the 3DEP 1 m tile x52y402 (Black Mountains), same script
(`scripts/terrain_stats.py`, channel head 2000 m²):

| | Lidar | Generated (3 sites) |
|---|---|---|
| Drainage density (km/km²) | 16.2 | 14.4 to 16.4 |
| Channel spacing (m) | 31 | 31 to 35 |
| Concavity | 0.27 | 0.09 to 0.21 (low) |
| Slope p50 | 0.46 | 0.37 to 0.54 |
| Slope p90 | 0.92 | 0.75 to 1.15 |
| Slope p99 (cliffs) | 2.08 | 1.51 to 2.14 |
| Share steeper than 0.5 | 0.45 | 0.26 to 0.55 |

Cost: about 3 µs a sample, 0.75 s for a 512² ring of 2 m tiles on one thread.

## What it gives up

The fine network is not routed: a gully does not know its own contributing area, so slope-area
along fine channels is only as right as the octave amplitudes make it, and water routed later over
the 2 m surface may take paths the stripes did not intend. The planned per-block solve can come back
on top of this surface (as a short relaxation, not a profile integration) if PG-G or the W6
slope-area check shows the need.

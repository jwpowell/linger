# 0026 Uplift and river erosion shape the coarse levels

Date: 2026-12-17. Status: accepted (Jeremy's direction, 2026-12-17: "mountains are formed by compression and
shear; is that a viable generation path?"). Not built. Replaces step 3 of 0025 at levels 1 to 6; 0025's network,
curves (steps 1 and 2) and fine-level carving stay.

Serves the M1 done-when line: "Mountain fronts are as steep as real ones (50 to 70% slopes where ranges are young),
and slope and drainage statistics of a generated region sit within the range of real elevation data for the same
kind of terrain." Also "Jeremy pans around for ten minutes and does not find a place that looks like noise".

## The problem (from 0025, measured)

Young ranges have 10 to 20% of their land in closed hollows (real: 0.5 to 1.7%) and a 30 m slope median of 0.06
(real: 0.49 to 0.66). The hollows are dug by isotropic detail noise at levels 1 to 4 (cells 5 to 40 km): with that
noise removed, pits fall to 0.000. Every fine-level carve failed because a 40 m valley cannot drain a 20 km bowl.
Relief at the coarse levels is shaped directly (noise plus carving); nothing below level 0 comes from geology.

## Decision

Real ranges are a balance: tectonics lifts rock, rivers cut it down. Generate the coarse levels that way.

1. **Tectonics sets uplift with structure.** Level 0 already has convergence uplift per cell. Carry down with it
   the convergence direction and the shear (strike-slip) component of the boundary. Below level 0, uplift gains
   structure from them instead of isotropic noise: fold and thrust ridges running across the push (wavelengths
   5 to 20 km, phase hashed), and along shear boundaries long straight offsets. Uplift rate, not height, is the
   field.
2. **Stream-power erosion against that uplift, run to steady state.** The implicit O(n) solver of Braun and
   Willett (FastScape, 2013), as used for terrain by Cordonnier et al. (2016): per step, route flow to the steepest
   receiver, accumulate drainage area, solve dh = U dt - K A^m S^n dt implicitly from outlets upstream, plus hillslope
   diffusion. At steady state every cell drains (no closed hollows by construction), and slope follows from U/K and
   drainage area: fast uplift on hard rock gives steep young fronts, slow uplift gives worn old ranges. Rainfall
   (already carried) scales the discharge.
3. **Where it runs.** One window per level-0 cell, solved at level 6 (about 1.2 km, 64×64 per cell) over the cell
   plus a ring of neighbours (192×192). Inputs are only cascade data of those level-0 cells and the seed, so the
   result is a pure function of the seed whatever order tiles are asked for (I1). Fixed step count and fixed
   iteration order, f64 on the CPU, no threads deciding content (P4). Cached per level-0 cell. Levels 1 to 5 are
   box averages of the level-6 result; level 0's mean is kept by the existing smooth mean correction (I3, I4).
4. **Boundaries come from the carried network.** The window's outlets are the level-0 cell's exit crossings at
   their floors (0025 step 2), and water entering from upstream cells enters at their crossings with their
   discharge. Neighbouring windows therefore agree on where the big valleys cross the edge; hillslopes between
   them may not, which the seam measure checks.
5. **Below level 6 nothing changes in kind.** 0025's curves follow the eroded surface's drainage, and the
   fine-level carve and gullies add valleys below 1 km. The earlier tries showed those reach real slopes once the
   coarse ground drains.

## Why this and not the alternatives

- **Coarse levels follow the network by hand (the plan in report 3f349b67):** shapes relief to imitate drainage;
  slope and concavity have to be tuned in. Erosion gets them from one physical rule and two rates per region.
- **0025 ruled out "an erosion simulation per tile"** because a tile would depend on its surroundings. That holds
  for tiles. A fixed window per level-0 cell, from cascade data only, does not have that problem: its inputs are
  fixed by the lattice, not by what was computed before.
- **Global erosion at level 0 only:** leaves every finer scale without a network (0025).
- **Full tectonic simulation (crust thickening, folding in 3D):** far more than the map needs; uplift rate with
  oriented structure gives the same visible grain.

## Known limits

- **Closed desert basins do not come out on their own.** Standard stream power fills every sink, so everything
  drains. Real closed basins (Great Basin, Death Valley) need an extra rule: where rain over a basin evaporates
  before the lake reaches its spill point, it stays closed. That belongs to M3's basin and range (report question
  3f349b67#q1), not here.
- Glacial U valleys and canyons in layered rock are later forms, as in 0025.
- A 192² solve per level-0 cell has to fit the jump budget (sharp within 1 s). If it does not, solve in two
  stages (level 0 to 3, then 3 to 6 per level-3 window) before cutting resolution.

## How it is proved

- The 0025 done-when test, unchanged: young ranges' 30 m slope median within the real range widened by 15%, 1 km
  front p90 at least 0.5, pits at most twice the real maximum, concavity 0.2 to 0.6, Hack 0.4 to 0.6, axis bias
  and seams at most 1.15. Old ranges and plains against their references.
- Existing tests stay: exact parent means, rivers keep their course, face edges, tiles pinned in any order.
- Cost: window solve time and tile latency for jumps, measured in release.

## Order of work, first visible result early

1. Solver on one window (`relief erode SEED CELL`): uplift with folds, stream power to steady state, hillshade
   with hollows in orange next to the Bernese Alps. Visible result: the orange gone, ridges across the push.
   Numbers: pits and slope median at 1.2 km against the real pyramid at the same spacing.
2. Into the cascade: levels 1 to 6 from the cached window, mean correction, seams across level-0 edges and face
   edges. Map shows it at every zoom.
3. Fine levels on top (0025 curves and carve); the relief table at 30 m.
4. Tune U, K and diffusion per terrain kind against the references; the done-when test; STATUS; playtest.

## Step 1 done (2026-12-17)

`crates/planet/src/erode.rs`, `relief erode [seed [cell]]`. Real references are now also fetched at zoom 7
(`scripts/dem_fetch.py coarse`, about 1 km) and resampled to the window's spacing, so the comparison is like for
like at 1.2 to 1.5 km. Parameters: K 5e-5, m 0.45, 1 mm/yr per 1000 m of global uplift, folds ±60% across the
push, hillslope limit 0.7, 120 steps of 100 kyr. Seed 1, the four young-range cells:

| | s50 | s90 | front p90 | relief 5 km p50 | pits | θ | Hack | axis | seam |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| cascade today (4 cells) | 0.022 to 0.024 | 0.042 to 0.046 | 0.039 to 0.043 | 132 to 162 m | 0.176 to 0.215 | 0.15 to 0.16 | 0.55 to 0.58 | 1.03 to 1.09 | 1.45 to 1.57 |
| eroded (4 cells) | 0.040 to 0.202 | 0.063 to 0.316 | 0.059 to 0.300 | 226 to 1069 m | 0.000 | 0.43 to 0.45 | 0.57 to 0.60 | 1.04 to 1.12 | 1.00 to 1.04 |
| real Annapurna | 0.148 | 0.339 | 0.318 | 893 m | 0.061 | 0.26 | 0.57 | 1.04 | 1.04 |
| real Bernese, Southern Alps, Taiwan | 0.007 to 0.022 | 0.11 to 0.21 | 0.10 to 0.20 | 56 to 152 m | 0.05 to 0.12 | 0.11 to 0.32 | 0.52 to 0.56 | 0.94 to 1.06 | 1.00 to 1.19 |

(At this window size, about 250 km, the Bernese, Southern Alps and Taiwan windows are half lowland or sea, so
their medians are low; Annapurna is the all-mountain comparison.)

Found on the way: from a smooth start, the network drains in parallel lines along the lattice axes and
diagonals. A 40 m hashed roughness on the starting surface makes it branch (axis bias 1.04 to 1.12).

Cost: 360 to 380 ms a window (fast profile, one thread). Open: the eroded centre-cell means run 0.9 to 2.6 times
the level-0 elevation (edges held at the smooth level-0 surface); step 2's mean correction has to absorb that
or the solve has to be scaled to the parent. Fold structure is weak in the image: ridges follow drainage more
than the push.

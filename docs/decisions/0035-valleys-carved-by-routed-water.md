# 0035 Valleys carved by routed water at every level, under a relief budget

Date: 2026-12-21. Status: built on `claude/ranges` (generator 21). Sections 1 to 5 are the design as drafted with
a throwaway prototype (Fable, `claude/ranges-design`); its numbers are the prototype's unless marked. Section 6
says what the build changed and why, section 7 how the carve was brought under the promise (Fable, second round).
Keeps 0034 (the level-3
solve is the root) and 0032 (subdivision, direct octaves, smooth mean correction); replaces the gullies at
levels 5 to 9.

Serves M2.5 rung 3: "Ranges read as ranges: crest lines, valleys between them, and a front where a range meets
lowland." Judged at the 400 km and 90 km views. Steepness at 20 km and below is rung 4; this design must not rule
it out and says how it follows.

## Problem

Below the root nothing can be steeper than the 10 km field. Every detail term is a share of the parent's slope,
and a 10 km cell's slope in a range is 0.03 to 0.05. Real ranges have that slope at 8 km too, then steepen at
every halving of the cell. New probe `relief scales` (640-cell windows; real ground from `.dem-cache/*_z10`,
about 120 m; ours at level 9, about 150 m; seed 1's four young-range places):

| 90 km view | slope p50 at 120 m / 250 m / 500 m / 1 km / 2 km | relief in 5 km, p50 | valleys 100 m deep, apart | 300 m deep |
| --- | --- | --- | --- | --- |
| Taiwan, Bernese Alps, Annapurna | 0.39-0.53 / 0.35-0.47 / 0.26-0.38 / 0.18-0.29 / 0.12-0.19 | 1250-1750 m | 4.0-5.0 km | 7.4-9.1 km |
| Sierra Nevada east front | 0.28 / 0.25 / 0.20 / 0.15 / 0.11 | 1050 m | 5.3 km | 12.5 km |
| Smokies, Allegheny (old) | 0.12-0.18 / 0.09-0.14 / 0.05-0.08 / 0.04-0.05 / 0.02-0.03 | 360-400 m | 4.8-8.0 km | 34-44 km |
| ours today, young | 0.03-0.05 at every size | 160-320 m | 80-120 km | 115-190 km |

The gap is all in levels 4 to 9, and it is structure, not grain: valleys 4 to 5 km apart and 1 to 1.5 km deep.
Raising the gully gain (the dial tried on `claude/ranges`) puts steepness at the finest cells, runs away, and
leaves hollows of 13 to 33 %. Reading the gully code explains why: each parent's stripe phase is its lattice
position times its own direction, so neighbours with slightly different directions disagree by many turns. The
"valleys" are oriented blobs one or two cells long. No valley continues, none joins another.

## What the prototype measured

Seeds 1 and 7, `fast` profile, this machine. "Before" is `claude/ranges` at 9a6cfbf.

| | before | prototype | real |
| --- | --- | --- | --- |
| Young ranges, 90 km view, seed 1: slope p50 at 100-180 m | 0.03-0.05 | 0.33-0.45 | 0.39-0.53 (Sierra 0.28) |
| the same at 2 km cells (the shape of the curve) | 0.03-0.05 | 0.09-0.15 | 0.12-0.19 (Sierra 0.11) |
| relief in 5 km, p50 | 160-320 m | 1010-1260 m | 1250-1750 m (Sierra 1050) |
| valleys 100 m deep / 300 m deep, apart | 80-120 / 115-190 km | 3.1-4.5 / 8.0-10.6 km | 4.0-5.0 / 7.4-9.1 km |
| Young ranges, seed 7 (three places; the fourth is lowland) | 0.02-0.03, 90-180 m | 0.17-0.36, 490-1025 m, 4.0-7.1 km | as above |
| Old ranges, seed 1: slope / relief / valleys | 0.02 / 85-125 m / 100-640 km | 0.15-0.20 / 470-630 m / 6-9 km | 0.12-0.18 / 360-400 m / 5-8 km |
| Plains, seed 1: slope / relief | 0.000-0.001 / 0-7 m | 0.009-0.011 / 27-34 m | Kansas 0.017 / 52 m |
| 400 km view (level 7), young: slope at 400-700 m / relief | 0.02-0.04 / 110-220 m | 0.11-0.21 / 550-835 m | 0.08-0.21 / 330-800 m |
| `relief gen 1` at 30 m, young: s50 / s90 / rel50 / pits | 0.03-0.07 / 0.06-0.14 / 145-377 m / 0.000 | 0.36-0.50 / 0.63-0.87 / 1100-1290 m / 0.029-0.048 | 0.49-0.66 / 1.0-1.25 / 1650-1780 m / 0.005-0.017 |
| `relief gen 1`, old: s50 / rel50 / pits | 0.02 / 90-140 m / 0.000 | 0.18-0.27 / 515-755 m / 0.028-0.037 | 0.26-0.44 / 460-800 m / 0.002-0.013 |
| `relief gen 7`, young (three places): s50 / rel50 / pits | 0.02-0.04 / 90-240 m / 0.000 | 0.20-0.38 / 500-1010 m / 0.027-0.048 | as seed 1 |
| `relief drain` (deeper than 1 % of the cell), levels 4 to 10, median place | 0.0-0.1 % | 1.6-2.6 % (seed 7: 1.6-2.8 %) | 1.3 % |
| the same, worst place | 0.0-1.6 % | 4.0-15 % (seed 7: 3.2-19 %) | |
| `relief grid 1`: mean seam by block size, levels 4 to 14 (line 1.05) | 0.96-1.04 | 0.98-1.03 | 0.99-1.00 |
| `relief grid`: levels failed, seed 1 / seed 7 | 0 1 2 13 14 / 1 2 9 11 18 | 2 13 16 / 0 1 16 18 | |
| One tile, one thread (`relief tiletime`, worst level, three places) | 15-16 ms | 24 ms | |
| Slowest tile and regeneration, `scripts/map_check.sh release` | 125 ms, 2.75 s (carve switched off in the prototype tree, two runs) | 158 ms, 3.0 s (two runs) | accepted 108 ms, 5 s |
| `cargo test -p linger-planet` | 31 pass | 28 pass, 3 fail (below) | |

Pictures, all shaded as the map shades (`captures/proto/` in the worktree): `sheet_400.jpg`, `sheet_90.jpg`,
`sheet_20.jpg` (Sierra front, Taiwan, ours before, ours after, seed 1 at 31.39 S 41.94 E); `final_400.png`,
`final_90.png`, `final_20.png`; `front.png` (a range edge at 400 and 90 km, 31.39 S 44 E); `final_h90.png`
(hollows in orange). At 400 km the
range has a crest, ribs and valleys between them down to lowland. At 90 km it is a dendritic network: trunk
valleys, side valleys that join them, sharp ridges between. The tint of the pictures is lowered by 1,500 m
because the prototype did not retune the solve's gain after lifting the root.

The three failing tests:
- `root_rivers_fall_to_the_sea...` and `a_river_is_the_same_river_at_every_level`: by design until rivers are
  wired in (section 4). The prototype lets river cells take the carved ground.
- `every_layer_at_every_level_averages_to_its_parent`: the worst cell is 3.2 pixels off at level 5 (2.1 at
  level 4 before depth was read by cell size; line 2.0). Not looked into. Windows agree, a cell from either
  side of a face edge, and the parent-mean tests pass.

Four things tried and dropped on the way:
- Carve growing with the logarithm of the cells upstream, at full depth above the chain length: every thalweg
  that loses a tributary from its horizon is dammed. Hollows 15 to 28 %.
- The parent's flow direction added to the heights as a tilt: 2 to 11 % of cells got a receiver that is not
  lower, and the carve dug pits there.
- No lift, carve around the parent's mean (reasoned, not measured apart): valley floors end 1 km under the
  solved rivers inside a range and level with them outside it, so every river leaving a range runs uphill.
- The lift given at level 4 by the mean correction: a seam on the root's cell lines (1.068; in the root's own
  ground, smoothed twice: 1.015).

## Decision

### 1. The solved heights are thalwegs; the root holds means

The stream-power solve gives channel heights. A 10 km cell of a range is mostly ridge, so its mean stands above
its channel by the relief the levels below will cut.

- **Budget** B (m), one smooth field at the root, carried and subdivided as roughness is today (no relaxing, no
  noise): the solve's local step (0034's roughness) smoothed over about 40 km (16 more passes in the prototype;
  the build computes it at level 1 and splines it). In steady state channel steepness follows uplift over
  erodibility, so B is high where the plates push and low on old ground: young 405 to 515 m, old 195 to 270 m,
  plains 40 to 57 m at seed 1's probe places.
- **Front** f(B): 0.2 below 140 m, 1 above 150 m, smooth between. Lowland keeps a fifth of its budget (low
  hills, not a pool table). The line where f turns is a contour of a field smooth over 30 km, so it is a long
  curve at no lattice's angle, and it is as sharp at 100 m as at 10 km because every level reads it again.
- **Root ground** = solved height + lift, lift = (1 - φ) Σ w_L B f(B) (section 2), smoothed twice. Levels 0 to
  2 are its means as now. The solve's gain is retuned so mean land stays near 800 m.

### 2. The carve, levels 4 to 9 (4.9 km to 150 m)

In `refine`, between the detail and the mean correction, in place of the gullies at these levels:

1. **Route.** Over the children as they stand (subdivision plus noise), each land child sends its water to one
   of eight neighbours: a lower one within a quarter turn of the way water ran at its parent (cosine at least
   -0.25), drawn with odds by the square of the fall and a lean toward the parent's way; the draw is a hash of
   seed, level and cell (0034's rule, which has no axis bias). With no lower neighbour the water goes on over
   the least climb. The child hands down its own way blended with a third of its parent's. At the root the way is the
   solve's own exit. This is the fixed principle as code: a valley is decided at the coarsest level that sees
   it, and finer levels may bend it a quarter turn per level, not reverse it. It is also what keeps a valley
   whole: no path can turn back, so none ends.
2. **Gather.** Seven rounds of passing counts to receivers: each child knows the cells within seven steps
   upstream, A.
3. **Cut.** Depth D = w B f(B), with w = 2.55, 2.19, 1.5, 0.9, 0.6, 0.39 for cells of 3.2 km down to 100 m
   (sum 8.1; set from the real slope-by-size curve above) and read by the cell's true size, not its level: the
   cube's cells shrink to 0.44 of their length toward a face corner, and with w by level the same range came out
   half as steep at a face centre as near a corner (slope times cell size was 42 to 53 m at all four places). The child is lowered by D min(1, (A - 1) / 7) and raised by φ D,
   φ = 0.4 (the cut's measured mean is 0.43 to 0.44 of D), so the carve keeps the mean by itself and the smooth
   correction has little left to do. Full depth at eight cells is the chain length plus one, which makes the
   cut never shallower downstream (a receiver counts at least one more than its donor until both are full): a
   cell that had a way down keeps it. The cut is smoothed once ([1 2 1] / 4 per axis; a one-cell slot steps at
   block edges a level later, as rung 1 found).
4. **Grade.** Four passes: where a receiver is not below its donor it is lowered to just under it (the beads
   subdivision leaves on a valley floor, and the climbs of step 1).
5. The smooth mean correction, unchanged.

Later levels cut the walls earlier ones made, and re-cut the floors, so a valley born at level 5 has side
valleys from levels 6 to 9: the network branches without any tree being stored. All of it is a pure function
of seed and address on a fixed ring: 1 + 7 + 1 + 4 children for routing, gathering, smoothing and grading,
seven parent rings more at carving levels (the prototype has six, one child short on paper; the window test
passes). No threads, and no float decides more than a height (P4, I1).

Old and young ranges differ through B alone. Plains get a fifth of a small budget. Detail noise stays as it is
(it now only seeds where routes converge; at carving levels it can be dropped where f is 1, see cost).

### 3. The front

A range meets lowland where B crosses 140 to 150 m. In the prototype this reads at 400 km: dissected range
against low ground along a clean curve, with outlying massifs. At 90 km the relief fades over about 5 km instead
of ending at a slope break, and the lowland keeps the solve's broad swells. That is half of a front. The other
half is not in this design: a sharp step in uplift in the solve's inputs (a fault-bounded block), and a
lowland floor made by deposition (flat against the range). See "Could not make work".

### 4. Rivers (not prototyped)

- A river cell's bed is its height less the relief still to be cut below its level, (1 - φ) Σ_{l > L} w_l B f(B):
  computed, not stored. The band rule of 0023 runs on beds, so beds fall at every level as now, and from level
  9 down the bed is the ground.
- River children are routed along the river's carried route and count as full, so the carve's trunk is the
  river's own course.
- Changed with the design (0028: a changed requirement): "never uphill" is asserted on beds. Cell means may
  rise along a gorge from level 3 to 8, as 0034 already allowed at levels 0 to 2.

### 5. How rung 4 follows

The same carve run on to level 11 or 12 with the same budget curve, plus a critical slope: any cell more than
about 0.8 above its lowest neighbour per metre is lowered to it (lowering never removes a way down). That is the
threshold hillslope: straight walls at the critical slope, relief set by valley spacing. The prototype already
reads s50 0.36 to 0.50 at 30 m with the carve stopped at 150 m and today's gullies below it; s90 is 0.63 to
0.87 against real 1.0 to 1.25, which is what the finer carve and the slope cap are for.

### 6. As built: what changed from the prototype

- **Front at 170 to 180 m**, not 140 to 150. With the prototype's line half of all land was range; real
  continents carry about a quarter to a third. 170 m is the land budget's 70th percentile: range is 27 to 34 % of
  land on seeds 1, 2, 7 (`relief heights`).
- **Thalwegs scaled by 0.4, the budget not** (`THALWEG_SCALE`, generator 22). At the solve's own gain young ranges
  stood on valley floors of 3 km and more (the 90 km window at the young-range place 3.3 to 7.4 km high, Taiwan 0
  to 3.9), land's mean was 1.1 to 1.4 km, and the map tinted whole ranges grey-white. The design's "retune the gain"
  would lower the relief too, since the budget is the solve's roughness; so the budget is read from the solve and
  only the thalwegs are scaled: land mean 0.82 / 0.69 km, median 0.48 / 0.42 km on seeds 1 / 7 (Earth about 0.84 /
  0.45), the window 2.0 to 4.6 km. The price is water: hollows at levels 4 to 7 rose from 1.0 to 1.7 % to 2.0 to 3.0
  % (0.6 gives 1.6 to 2.5 %), because the carve's drainage leaned on the solve's steep thalwegs. A trade put to
  Jeremy (report of 2026-12-21); the fix is grading that drains whatever the slope beneath, which costs rings.
- **The root cuts its rivers through the lift.** Donors before receivers by solved height, a receiver lowered to
  just under its donor: hollows at level 3 went from 3.4 % to 0. Lift is blurred twice (`LIFT_BLUR`), budget 16
  times (`BUDGET_BLUR`). Roughness carries down unrelaxed as the budget (`ROUGH_RELAX` removed).
- **Rivers on beds, stored** (section 4 computed them). `Grid.bed`: at the root the ground before the lift, below
  it the band rule's own bed (0023 runs on parent beds). A river cell is drawn at its bed plus the lift the levels
  below it still cut, (1 - φ) Σ_{l > L} w_l B f(B). The river tests assert never-uphill on beds, as 0034 did at
  levels 0 to 2.
- **The final ground is graded again after the correction** (`CARVE_GRADE` passes along the carve's receivers,
  `FIN_RING` parent rings beyond the window), and noise is quieted on channel floors by the share cut. `relief
  drain 1` median hollows at levels 4 to 9: 1.7, 1.6, 1.1, 1.0, 0.7, 0.7 % (prototype 1.6 to 2.8; line 1.3; levels
  4 and 5 still over). Levels 0 to 2 read 3.3 to 4.6 %, as before the carve.
- Gullies are off at levels 4 to 9 and stay from 10 (rung 4). The prototype's `XP_` switches are constants.

### 7. The carve under the promise

With the carve built, the promise test failed: levels 4 to 9 read worst 1.4 to 6.75 px on 24-cell windows, 7 to
68 of 12,960 blocks over a pixel (line 2.0 and 0.2 %, 0028). Every offending block has a locally flat parent, a
wide cut floor or an uncut top, where the pixel is the shade step (5 to 33 m) and the carve 400 to 700 m deep. The
smooth correction puts back only the smooth part of a block's residual (a block's own weight in the blur is 14 %),
so what stays on a flat block is mostly its neighbours' residual; and the final grading, which only lowers, biased a
few blocks more. Tried before this and failed: no lift blur, wider front bands (150 to 200 m: level 4 passes, level
5 2.16 px), correction blur 1 (worst 5 px) and 0 (passes nearly, but `relief grid` reads an inverted grid: seam 0.89
to 0.94 by block size).

Three parts in `cascade::refine`, local to a block or a pass that already exists:

1. **The pixel where the ground is made.** Per parent cell from land heights, floored at the map's shade step
   (`seen_step`): the smaller step along each axis, the larger axis (what any crop reads, so a floor under a wall
   is not given the wall's step); and the second steepest of the four.
2. **The correction is clipped to it.** What the smooth part would leave on a block is held to `CARVE_LEFT` = 1
   pixel; the rest joins the smooth target. Where the parent has relief the correction is as smooth as before; on
   flat parents it is exact to a pixel. Levels 10 to 13 get the same hold at `GULLY_LEFT` = 1.5.
3. **The final grading may take a block at most `CARVE_UNDER` = 1.5 pixels under its parent**; the excess goes
   back onto the block's higher cells, so the graded line stays.

And rings (I1): with `CARVE_RING` 6 and `FIN_RING` 3, one cell in 17,000 at level 9 differed in its last bits
between overlapping windows. Counted: 16 parent rings, so `CARVE_RING` 9, `FIN_RING` 2; test
`windows_agree_at_carving_levels`.

| worst px / blocks over, of 12,960 | L4 | L5 | L6 | L7 | L8 | L9 |
|---|---|---|---|---|---|---|
| seed 1 before | 2.32 / 21 | 1.49 / 7 | 2.46 / 31 | 5.56 / 17 | 1.43 / 7 | 1.55 / 11 |
| seed 1 after | 1.68 / 18 | 1.09 / 1 | 1.11 / 7 | 1.42 / 4 | 1.41 / 3 | 1.04 / 6 |
| seed 2 before | 3.60 / 60 | 5.73 / 68 | 3.25 / 65 | 6.75 / 46 | 3.10 / 45 | 1.62 / 25 |
| seed 2 after | 1.25 / 17 | 1.16 / 6 | 1.19 / 12 | 1.36 / 11 | 1.16 / 13 | 1.43 / 10 |

Levels 10 to 13 after: at most 1.50 px, one block over. `relief grid 1` fails at levels 0, 1, 5, 18 before and
after; mean seam by block size at levels 4 to 9 0.981 to 1.020, all under 1.05 (clipping under about 0.6 pixel
inverts it). The price: relief in 5 km at the young range 1,174 to 1,087 m (7 % less), median slope 0.451 to 0.428,
the part of each level's carve its parent cannot show; the 90 and 400 km views read the same by eye. Tile cost
1.3 times, all of it the ring fix.

Rejected in this round: the exact fold (each level holds the mean of its children's valleys: about 1.5 times the
tile cost and a global level-4 carve at the root; the fallback if the 7 % is missed at rung 4); predicting the fold
from the parent's cut share (worst 4.8 to 7.2 px); capping carve depth on flat parents (passes only by flattening
the range, slope 0.22); a per-cell grade cap (hollows 2 to 3 %); Chebyshev Richardson steps (no gain).

Left: at level 4, 8 to 18 root river blocks per window set sit 1.0 to 1.7 px above their children (river children
are drawn at bed plus rest lift while the root holds the mean): inside both lines; the fix is in the root.

## Cost

- Tile: 24 ms against 15 to 16 ms on one thread, 1.5 times (prototype code: f64 tables, a hash and eight
  reads per cell, noise still evaluated under the carve). With no noise at carving levels, six rounds, three
  grading passes and five rings: 20 ms, 1.27 times (measured; its pictures and hollows were not checked).
  `scripts/map_check.sh release`: slowest tile in the flight 158 ms against 125 ms with the carve switched off
  in the same tree the same hour (1.27 times; tile build p50 28.4 against 21.5 ms; the slowest jump sharp in
  673 against 456 ms, line 1 s). The switched-off tree reads 125 where `claude/ranges` is accepted at 108 (it
  carries the prototype's extra layer), so on the accepted scale the prototype is about 137 ms and the leaner
  setting about 120 to 125 ms (estimate). That is over the ceiling: a trade for Jeremy unless the build finds
  the rest.
- Generation: 2.7 to 2.9 s against 2.66 s (budget smoothing at level 3; less when smoothed at level 1).
- Memory: one direction per cell in `Grid` (two f32). Nothing kept per planet beyond B.
- Descent: tiles at flight speed carry the same 1.3 to 1.5 times; to be measured with the descent script.

Measured after the build (cost round, bit-identical: drainage blocks only where read, per-level constants hoisted,
tables by index): `relief tiletime 1 -31.39 41.94` worst level 39 to 27 ms (main 15); the 4K descent over seed 1's
hills 59.6 fps, no frame over 50 ms, longest 40 ms (main 16.7, the unchanged build 3 frames over, 54 ms);
`scripts/map_check.sh release` flight slowest tile 212 to 220 ms against the accepted 108 (main 108), p95 127.
The 16 parent rings at carving levels keep every ancestor window at 74 cells or more whatever the tile; a tile built
from nothing costs 1.7 times main's, and the flight builds nearly every tile from nothing (a cache of refined
windows between tiles helped p95, 141 to 93 ms, and not the slowest). The ceiling against the carve is Jeremy's.

## Could not make work

- **A sharp front at 90 km.** A threshold on the budget gives a line, not a slope break, and no flat floor.
  Thresholding the unsmoothed roughness gave blobs with soft halos (it is low on crests and floors inside a
  range too).
- **Hollows at rung 2's line.** Median 1.6 to 2.8 % against real 1.3 %, worst places 4 to 19 %, and 2.9 to
  4.8 % at 30 m (deeper than 2 m) against real 0.5 to 1.7 %. They are thin strips along trunk floors
  (`final_h90.png`), where the fall per cell is smallest and the correction's slope or a bend undoes it. The
  root itself now has hollows (0.8 %): cell means rising along a gorge. More grading passes cost rings.
- **Seed 7's young ranges** come out between old and young (490 to 1025 m): the budget follows the solve's
  steepness, and on seed 7 the places of highest uplift are not its steepest. Uplift may need to enter B
  directly.
- **The promise test's worst cell** (above), and **`relief grid` at 1 m cells**: the worst place's axis reading
  is 1.4 to 1.8 (line 1.49). A 190 m window on
  real relief is one hillside; the line was read from 6 km windows. The probe, not the ground, I think: not
  checked.
- Rivers and cube face edges (hash and direction by canonical address) are designed, not built.

- **Walls on the lattice's axes.** At 90 km some valley walls run exactly north-south or east-west for a few
  kilometres. `relief grid` reads single cells and passes; `relief walls` reads the heights smoothed over 1 to 8
  cells: real ranges 0.90 to 1.07 at the median (1.0 unbiased), ours 1.03 to 1.34, highest at levels 5 to 7
  smoothed over 4 to 8 cells (1.13 to 1.26). The eight-neighbour routing leaves its axes in the walls. Not fixed.

## Proof

- New, rung 3 as numbers (`relief scales`, seeds 1, 7, 77, young-range places): slope p50 at 120 m at least
  0.3, relief in 5 km at least 1,000 m, valleys 100 m deep 3 to 6 km apart; old ranges under two thirds of
  young; plains under 0.02. Guard rails; the sheets beside real ground and Jeremy's eye are the bar.
- Kept: `relief grid` (mean seam under 1.05 at every block size and level), `relief drain` at rung 2's line
  (median at most 1.3 %), windows agree, a cell from either side of a face edge, tile order, the promise test
  with its lines unchanged.
- Changed with the design: river tests on beds (section 4). New: a valley crosses a cube face edge without a
  step; a root river's bed at level 9 is within 20 m of the solved height.

## Order of work

1. `relief scales` and `relief view` committed (the measure first). Budget, front and lift in `coarse.rs`,
   gain retuned; carve at levels 4 to 6. First visible result: the 400 km map view of a range with its front.
2. Levels 7 to 9, grading; `relief drain` to rung 2's line, `relief grid`; the 90 km sheet beside real ground,
   judge subagent.
3. Rivers on beds; face edges; river and promise tests to the new rule; hashes re-pinned.
4. Cost: rings by level, f32, noise dropped under the carve; `scripts/map_check.sh release`, a descent. The
   trade to Jeremy if it stays over 108 ms.
5. Front and budget on seeds 1, 7, 77; playtest-14.

Deleted when it lands: gullies at levels 5 to 9 (they stay from 10 until rung 4), the prototype's `XP_`
switches.

## Alternatives rejected

- **Gully gain or noise cap** (the dial): measured on `claude/ranges`; no structure, hollows 13 to 33 %.
- **Threshold hillslopes rising from the carried drainage tree:** the tree nests in cells, so its divides lie on
  cell lines (0033: seam 1.10 to 1.54). Routing on the ground itself has no lattice to show.
- **A finer global solve:** level 4 is 4.5 s, level 5 17.6 s and 11 GB, and the 90 km view needs valleys 4 km
  apart, which is level 6.
- **A per-tile stream-power solve:** windows solved apart draw their own lattice (0026). The carve is the
  fixed-ring part of such a solve: seven steps of area, one cut.

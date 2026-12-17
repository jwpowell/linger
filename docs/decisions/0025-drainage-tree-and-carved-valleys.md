# 0025 Valleys follow a drainage tree carried down the levels

Date: 2026-12-14. Status: accepted (Jeremy said start, 2026-12-14). Step 1 built: `river::drain_block`, map layer `channels`, Hack 0.46 to 0.63 (`relief chan`). Step 2 built
(2026-12-14): `channel.rs`, generator 15; see "Step 2 as built" below. Step 3 tried 2026-12-16, not
built: see "Step 3 tried". Levels 1 to 6 superseded by 0026 (uplift and erosion), 2026-12-17.

Serves the M1 done-when line: "Mountain fronts are as steep as real ones (50 to 70% slopes where ranges are young),
and slope and drainage statistics of a generated region sit within the range of real elevation data for the same
kind of terrain." It also serves "Jeremy pans around for ten minutes and does not find a place that looks like
noise", since what reads as noise today is relief with no drainage behind it.

## Where things stand

Measured with `relief gen` against ten real regions (docs/references/dem.md), 30 m cells:

| | 30 m slope median | pits (area share) | concavity θ | Hack h | seam |
| --- | --- | --- | --- | --- | --- |
| Real young ranges | 0.49 to 0.66 | 0.005 to 0.017 | 0.20 to 0.44 | 0.41 to 0.50 | 1.00 to 1.02 |
| main | 0.055 | 0.12 to 0.29 | 0.02 to 0.04 | 0.33 to 0.51 | 2.65 |
| Try 1: channels per 2x2 block | 0.26 to 0.39 | 0.03 to 0.05 | 0.27 to 0.41 | 0.57 | 4.5 to 5.1 |
| Try 2: gullies scaled by setting | 0.46 to 0.54 | 0.15 to 0.29 | 0.05 to 0.08 | 0.28 to 0.44 | 1.6 |

The smooth mean correction (commit 89216a0) is in: the cascade no longer steps each block to keep its mean.

The two tries fail in opposite ways, and together they show what is needed:

- **Try 1 had the right network and the wrong geometry.** Carrying a drainage direction for every land cell down the
  levels gave real concavity and Hack's law and few pits. But it set whole children to channel or bank values, so
  channels ran along the lattice and every block showed: the hillshade was a quadtree.
- **Try 2 had the right geometry and no network.** Valleys laid as continuous stripes across the local downhill
  direction are smooth and steep enough. But each level sees only one ring of parent cells, so no valley knows
  where the next one goes. They never join, the ground is full of closed hollows, and it reads as combed noise.

Integrated drainage is a non-local result: a valley exists because of the whole catchment above it. A cascade that
looks one ring around can only produce it if the network itself is carried down the levels as data, the way rivers
already are (decision 0023). The relief then has to be drawn from that network as a smooth field, not by assigning
values to whole cells.

## Decision

### 1. Every land cell carries its drainage, at every level

Rivers today (0023) are extended to all land:

- Level 0: every land cell has an outlet direction and the directions water enters by (from the global priority
  flood), and its discharge. The river bit stays as it is: discharge at least `RIVER_MIN_DISCHARGE`.
- A cell's four children carry its channel from where the main inflow enters to where it leaves, as rivers do now.
  Tributaries join it, and the other children drain to it.
- A cell with no inflow is a head. Its channel starts in the exit child, so the other three are slopes that start
  new channels one level down. Branching comes from this rule: every level starts new heads between the existing
  channels, at the spacing of that level.
- A child is a river where the discharge it carries passes the river threshold, which can only happen inside a
  level-0 river cell. Same course, same direction (0023 holds by construction).

This was try 1's topology, and its measures (concavity, Hack, few pits) say it is right.

### 2. Channels are curves, not cell paths

Cells say which way water goes. Where it actually runs is a curve:

- Where a channel crosses an edge between two cells, it crosses at a point along that edge. The point is a hash of
  the two cells' global indices, kept inside the middle 60% of the edge. Both sides compute the same point, across
  face edges too, as `edge_offset` does now.
- Inside a cell, the channel is a quadratic curve from the crossing it enters by to the crossing it leaves by, bowed
  through a control point that is hashed and kept within the cell. Tributaries are curves from their own crossing
  to the nearest point of the main curve.
- One level down, the children's crossings are where the parent's curve crosses the child edges, moved a little
  (by at most a quarter of a child cell, hashed per crossing) so the course gains detail at each scale. It never
  leaves its cells.

The lattice decides topology. The curves decide geometry, so no channel runs along a grid line.

### 3. Each channel has a floor that falls

- Each draining cell carries a floor: the height of its channel bed (0 at sea). Where water crosses from cell A to
  cell B, the floor at the crossing is the mean of their floors. Both cells compute the same value, and it falls
  strictly along the flow whenever the parents' floors do. That holds at level 0 (the global pass already makes
  every land cell stand at least 0.5 m above the one it drains to) and so at every level, by construction.
- Along a curve inside a cell, the floor runs from the entry crossing to the exit crossing in proportion to the
  distance travelled.

Try 1 proved this rule (falls by construction) but used it on whole cells.

### 4. Valleys are carved as a smooth field

For each child the cascade forms its candidate value as now (smooth subdivision plus detail), then carves:

  e = min(candidate, floor at the nearest channel point + g · distance to that channel)

That is, the ground can be no higher than a V of side gradient g around each channel near it (the channels of the
parent cell and its neighbours, all inside the parent ring the cascade already reads). Here g is the setting's
side gradient (steep under young uplift, gentle on plains: try 2's functions, tuned against the references), and
the V widens to a flat floor for large discharge. The carve is continuous, because distances and floors are, and
its sharp edges are where valleys meet.

The smooth mean correction then puts each block's mean back. It would also lift the channels. So the correction
is weighted by distance from the channel: about 0.2 on a channel line, 1 a quarter valley away. The weighted
version is solved the same way (Richardson iterations of the weighted operator). Mass taken out of valleys goes
back onto the slopes and ridges between them, which is where ridges come from.

### 5. Rivers keep their exact rule

The level-0 rivers' "never uphill at any level" test is exact, and the weighted correction can move a channel cell
by a fraction of a metre. River children keep today's band rule (0023): after the correction, river cells are set
inside their band and the block's other children carry the difference. Small channels rely on the weighting, and
the done-when test bounds the pits that remain.

## Step 2 as built

- Each draining cell stores one crossing, for its out edge: position along the edge and lean (sine of the
  angle from the edge normal, at most 0.6). Only the upstream cell stores it; the downstream cell reads it in
  its own frame. Stored canonically: inside a face `s` runs the face's way; on a face edge it runs the way
  x + y + z grows along that cube edge, which both faces agree on. A test checks that both sides put the
  crossing on the same point of the sphere, across face edges and at a cube corner.
- The child topology follows the parent's curve, not the other way round: the children a stem passes
  through, in order, are the channel's children (loops cut). Rivers take the river part of the same route, so
  rivers and drainage can never disagree.
- Child crossings: the exit child's comes from the parent's, moved by at most a quarter of a child; internal
  ones are where the parent curve crosses the half line; a side child that starts a new channel leans
  downstream (tributaries join at acute angles, not as combs). Crossings placed by hash avoid the middle
  of an edge (0.42 to 0.58), where a straight stem would run along the line between the children.
- Measure (`no_channel_runs_on_a_grid_line`): share of channel length within 0.05 cell of a cell or child
  line and within 20 degrees of it. A channel with no grid preference scores 9%. Levels 0 to 14: 2.4 to 5.3%.
- Differs from the plan above: curves are cubics tangent to the flow at both crossings (the plan said
  quadratics through a hashed control point), so courses are smooth through every crossing.

## Step 3 tried (2026-12-16): what works and what is actually wrong

Not built. The try is saved locally as `sessions/0025-step3-carve-try.patch` (relief worktree,
generator 16 base). Measured with `relief gen 1`, young ranges, level 11 (1024² cells, about 40 m):

| | slope median | pits | concavity θ | seam |
| --- | --- | --- | --- | --- |
| Real young ranges | 0.49 to 0.66 | 0.005 to 0.017 | 0.20 to 0.44 | 1.00 to 1.02 |
| Generator 16, no carve | 0.055 to 0.061 | 0.09 to 0.23 | 0.05 to 0.09 | 2.1 |
| Carve to the floors as planned | 0.89 to 1.11 (p99 12 to 16) | 0.26 to 0.30 | 0.16 to 0.39 | 1.8 |
| Carve a level's depth at a time, correction weight 0.2 | 0.44 to 0.50 | 0.28 to 0.38 | -0.06 to 0.09 | 2.4 to 2.5 |
| Same, even correction | 0.31 to 0.38 | 0.26 to 0.32 | 0.02 to 0.09 | 1.8 to 2.0 |
| Same, plus the river band rule on every draining block | 0.012 to 0.015 | 0.10 to 0.16 | 0.00 to 0.09 | 10 to 14 |

What works. The carve, `e = min(candidate, floor + g · distance to the curves)` over the channels
of the 3x3 parents, makes relief: the slope median goes from 0.06 to 0.3 to 0.5, and the hillshade
shows ridges and a long valley. Two corrections to the plan were needed:

- A level resolves valleys only about its own cell deep. Carving to a floor set at level 0 took
  kilometres out of whole swaths at fine levels (p99 slope 12 to 16). The carve floor has to be
  `max(stored floor, ground − gap(cell))` at each level, so valleys deepen a level at a time.
- A correction weighted per child (0.2 on the channels) turns the residual into speckle, because
  the weight changes from one child to the next. It has to be even.

What is actually wrong. Nothing makes a channel's ground fall along its flow at fine levels. The
carve's floor follows each parent's mean, and those means rise and fall along a channel, so the
beds do too: a quarter of the area sits in closed hollows, and concavity stays near zero.
Forcing the fall per block (the river band rule given to all drainage) puts the children in
order, but the block then has to absorb the difference to keep its mean, which leaves a step on
every block edge: try 1's failure again. Exact block means, falling channels and smooth relief
can only hold together if the fall is part of the smooth correction itself, not a fix-up per
block after it.

Proposal, not tried: projected iterations. After each Richardson iteration of the correction,
project the channel children into their bands (no higher than the child upstream, no lower than
the child downstream); the next iteration spreads what the projection moved smoothly over the
neighbourhood. That stays local with a fixed ring, so it is window independent (I1). Unknown:
whether four iterations leave a per-block remainder small enough not to step. Also open in the
try: channels of parents across a face edge are skipped (the face-edge test fails); their curves
need mapping into this face's frame.

### Projected iterations tried (2026-12-16, same day): not built

Saved as `sessions/0025-step3-projected-try.patch`. Each pass of the correction lowered every
child to below the lowest child draining to it, then let a Richardson iteration spread the mass.

| | slope median | pits | θ | axis | seam |
| --- | --- | --- | --- | --- | --- |
| Even correction, no projection (above) | 0.31 to 0.38 | 0.26 to 0.32 | 0.02 to 0.09 | | 1.8 to 2.0 |
| Projected, one child per lowering | 0.38 to 0.50 | 0.14 to 0.15 | -0.07 to 0.08 | 1.47 | 3.3 to 3.5 |
| Same, plus 4 plain iterations after | same | 0.14 to 0.15 | same | 1.47 | 3.3 to 3.5 |
| Projected, a trough three children wide | 0.36 to 0.44 | 0.19 to 0.25 | -0.01 to 0.07 | 1.45 | 2.7 to 3.1 |

The hillshades show long straight trenches along the grid: try 1's quadtree again. What is wrong:
the only drainage the cells carry is one step to one of four neighbours, so any rule that makes
heights fall along it draws the lattice. The curves are off the lattice, but heights are per cell.
Two tries on the lattice without gain: stopped. Next is a fresh look at the design (a constraint on
per-cell heights versus geometry carried as curves), not a third variant of the projection.

### Where the pits come from (2026-12-16, measured)

An architecture review (design A: bed heights carried on the crossings, ground as a V envelope
around them) and its prototypes (`relief proto`; the level-by-level version is
`sessions/0025-designA-proto-levels.patch`) did not lower pits either. The network itself is not
biased (curve headings: axis 0.92 to 0.96 at levels 5 to 14). In the prototype every cell at every
level carries a channel, so beds sit kilometres below the means each level must keep, and the
correction that puts it back makes the hatching. Carving only channels above a start discharge
(0.3 to 30 hm³/yr) loses the slope and leaves pits at 0.11 to 0.20.

Then the cause, on generator 16 (gullies, no carve), young ranges, seed 1:

| Detail noise removed from level | pits | slope median |
| --- | --- | --- |
| none (as built) | 0.10 to 0.20 | 0.055 to 0.061 |
| 6 (and gullies off) | 0.03 to 0.14 | 0.026 to 0.029 |
| 5 | 0.02 to 0.12 | 0.027 to 0.029 |
| 3 | 0.00 to 0.14 | 0.010 to 0.022 |
| 1 | 0.000 | 0.001 to 0.003 |

The closed hollows are made at levels 1 to 4: isotropic detail noise on cells 5 to 40 km across
digs basins that size. A valley cut at 40 m cannot drain a 5 km basin, which is why every fine
level try failed. The pyramid of real DEMs keeps exact means and few pits at every level
(Annapurna 0.017 at 30 m, 0.013 at 240 m), so the fix belongs at the coarse levels: their detail
has to drain (relief that follows the carried network) instead of being noise. Next: make levels
1 to 6 refine along the drainage (try 1's topology worked there; its quadtree look came from the
fine levels), then lay the carve on top.

## How it is proved

- **The done-when line as a test** (`relief` tests, seeds 1 and 2, four windows of each kind). For young ranges:
  30 m slope median within the real range widened by 15% either side, 1 km front p90 at least 0.5, pits at most
  twice the real maximum, concavity 0.2 to 0.6, Hack 0.4 to 0.6. Old ranges and plains get the same treatment
  against their references. Axis bias and seams at most 1.15 everywhere.
- Existing tests stay: exact parent means at every level, rivers keep their course, face edges, tiles in any order.
- By eye: hillshades of each kind next to the real ones, with a judge subagent comparing photo sheets.

## Order of work, first visible result early

1. Drainage everywhere and a **channels layer on the map**: the network drawn at every zoom. Check Hack's law.
   (Mostly from try 1, without its elevation part.)
2. Curves with shared crossings, drawn on the map. Check by eye that no channel runs on a grid line.
3. Floors, the carve and the weighted correction. Run the relief table and hillshades.
4. Tune the setting functions against the references, write the done-when test, then STATUS and a playtest.

## Cost

Per child, distances to the curves of up to nine parent cells (a few quadratic segments each), plus one more
weighted solve. Tiles take 2 to 11 ms today; expect two to three times that, inside the 100 ms budget. Measured
after step 3.

## Ruled out

- **Channels set per block (try 1):** lattice geometry and block steps.
- **Valleys from local direction alone (try 2):** no network, closed hollows.
- **An erosion simulation per tile:** it depends on the whole catchment, so a tile would depend on what was
  computed around it (breaks I1) or need the whole planet at every level.
- **A stored high-resolution planet:** about 10^15 cells at 1 m.
- **Global erosion at level 0 only:** keeps 78 km valleys and leaves every finer scale without a network.

## Limits, known

- Valleys are V or flat-floored by discharge. Glacial U valleys, canyons in layered rock and fault scarps (the
  basin-and-range front) need their own forms later. The scarp is M3's business.
- Lakes in real closed basins (Death Valley, the Great Basin) are not modelled. The level-0 priority flood fills
  them, and the carve keeps them drained.
- It is a heightfield, as M1 to M3 require. Nothing here rules out overhangs later: the carve acts on heights only.

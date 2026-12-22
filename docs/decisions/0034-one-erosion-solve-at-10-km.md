# 0034 One erosion solve at 10 km defines the coarse levels

Date: 2026-12-20. Status: accepted (Claude; M2.5 rung 2; Jeremy's direction 2026-12-19, 6183b601#q1 (a)). Design by
a Fable architecture review with a throwaway prototype (not committed); numbers below are the prototype's unless
marked "estimate". Not built. Replaces 0033 and the windows of 0026; 0025's tree, curves and river rule stay.

Changed 2026-12-22 (no new record; see `STATUS.md` and the commits on `claude/bake`): the planet may bake, so the
same solve now ends at level 6 (1.2 km) and is kept on disk, and the cascade roots there. The solver's law and
routing below are as built; its tables are lean, its erodibility is fixed across levels, and lowland and range
lift differently. The 5 s line, the level-3 root and the exact means of the smooth layers are gone.

Serves M2.5 rung 2: "Water makes sense. Valleys join and lead downhill to the sea, and there are no fields of
closed hollows. Valleys come from a real erosion pass on a finer starting grid (about 10 km cells), not from cuts
inside each level's detail; closed hollows at about the real share (1 to 2 % of land), not none."

## Problem

Below 78 km the ground has no water in it. 0026 showed windows solved apart draw their own lattice and that "the
coarse levels need one solve that agrees with itself everywhere and that defines level 0". 0033 showed a level may
cut only about a pixel of the view above, so valleys must already be in the ground the detail starts from.

## What the prototype measured

One global stream-power solve on the cube, levels 0 to 3 in turn (level 3: 6 x 1024² = 6.29 M cells, 9.8 km).
Release, this machine, seeds 1 / 7 / 77 (land 41 / 26 / 17 %), solver on one thread except the per-cell maps.

| | measured |
| --- | --- |
| Erosion, levels 0 to 3, with the hand-off | 1.82 / 1.29 / 1.02 s (2.96 s for a test planet 68 % land) |
| Level 3, seed 1: one flood, then each step | 255 ms; 133 ms (receivers 31 on 32 threads, stack 45, discharge 15, solve 42) |
| Levels 0 to 2 together, seed 1 | 0.47 s |
| Receivers changing per step at level 3 | 16, 7.6, 4.6, 3.1, 2.4 % (steps 2 to 6); heights still moving 1.3 % |
| Land cells not above their receiver, any level | 0 |
| Valley headings within 11° of an axis / a diagonal (0.25 each with no bias) | 0.26 / 0.26; steepest descent 0.30 / 0.25 |
| Same solve on four neighbours | 0.40 / 0.17, and the trunk rivers draw a square grid |
| Hollows at levels 4 to 6 from plain subdivision of level 3 | deeper than 1 % of the cell 0.0 to 0.3 % of land; deeper than 2 m 0.6 to 1.1 %, on valley floors: 59 to 85 % of land drains into one |
| Peak memory at level 3 (wasteful tables) | 0.74 GB |
| One level finer (level 4, 4.9 km), seed 7 | 4.5 s in all; level 5 (2.4 km): 17.6 s, 11 GB |

Pictures (shaded as the map shades): at 400 km across, level 3 alone shows valleys that branch and join (41 cells
across). At 90 km it shows two broad swells (9 cells). A level-5 solve shows a network at 90 km (37 cells). A view
needs about 40 solved cells across to read as a network.

Two faults seen and designed out: a base read from today's level-0 elevation carried its level-0 river cuts into
straight ridges 1,000 km long (a base from uplift alone, or smooth noise: none); and rain as it stands made dry
ranges 12 to 17 km high (rain floored at 300 mm/yr: highest 3.1 to 3.3 km at the same gain).

## Decision

### 1. Where the ground lives

- **Level 3 is the root.** `Global` holds the solved level-3 arrays: elevation, discharge, drainage flags, and the
  smooth layers (uplift, rain, sea-level temperature, roughness, plate).
- **Levels 0 to 2 are averages of level 3**, stored at generation: elevation and smooth layers as 2x2 box means
  (the promise holds exactly there); plate by plurality; biome and temperature derived per cell as now.
- **Level 0 keeps plates, uplift and climate** (the global pass as it is, about 110 ms). Its drainage, its eight
  erosion rounds, the strict-fall pass and `bed` go. `Global.elevation`, `river`, `drain`, `discharge`, `flow_to`
  stay as level-0 summaries, so `site`, `wash` and `relief` keep reading them.
- **The drainage tree comes from level 3.** Below it, `drain_block`, crossings and rivers carry it down as now
  (0025, 0023), with `crossing0`'s rule at level 3. Above it, a cell is a summary: it drains (and is a river) if a
  child does; its way out is the edge its largest stream leaves by; its entries are the edges a stream crosses in;
  its discharge is that stream's; its crossing is where that stream crosses, read on the coarse edge.
- The fixed principle "decided at the coarsest level that can see them" is kept by the solve running coarse to
  fine; every coarser view is the average of what the solve ended with, so no finer level contradicts it.

### 2. The solver (`erode.rs`, rewritten)

- **Inputs at level 3**, pure per-cell maps: base B = cubic B-spline of the level-0 crust and uplift plus the
  relief noise at the cell's own direction (no level-0 routing in it); ocean = B < 0 in a body of 12,800 cells or
  more (today's rule); rain and uplift by the same B-spline. Sea cells keep B and never move.
- **Law.** Steady state of dh/dt = U - K Q^m S, m 0.45, n 1, by the implicit scheme of Braun and Willett (2013).
  U is proportional to max(B, 30 m): rock the plates hold high rises fastest, so ranges stay where they are. Q is
  rain (at least 300 mm/yr) times true cell area, summed downstream. A step relaxes a headwater cell three
  response times (f = 3 at the face-centre cell under 1 m/yr), so trunks reach steady state each step. One
  constant sets heights: the step of a headwater cell above its receiver as a share of B, set in step 1 so mean
  land height is about 800 m on seeds 1, 7, 77. No diffusion, no slope limit: neither binds at 10 km.
- **Routing.** Eight neighbours by `cube::wrap`, true centre distances from a per-face table (cells shrink to
  0.47 of their length at cube corners). The receiver is drawn among lower neighbours with odds in proportion to
  slope; the draw is a hash of seed, level and cell, fixed across steps. Steepest descent and four neighbours
  both draw the lattice (table above). At a cube corner the diagonal may repeat a neighbour; a receiver only has
  to be lower.
- **Coarse to fine.** Levels 0, 1, 2, 3 with 20, 16, 10, 6 steps. A coarse cell is land if any level-3 cell in it
  is; its inputs are means over its land. Each level starts from the quartic subdivision of the one above (sea
  read as 0).
- **Pits.** One priority flood per level, after the subdivision. Then none: the sweep sets every cell at least
  1 cm above its receiver (h = max(implicit value, receiver + 1 cm)), so every cell keeps a lower neighbour and
  the next routing cannot make a pit. Where a range rises across a small stream the clamp is the lake filling;
  a trunk river cuts through in the same sweep. No basin graph is needed.
- **Hand-off to four neighbours** (the carried tree crosses edges, not corners). Only where a cell has no lower
  edge neighbour, the lower side cell of its diagonal link drops to the mean of the cell and its receiver (that
  side cell is an edge neighbour of both); a four-neighbour flood stands by for cube corners. Receivers become
  the steepest edge neighbour; heights are not solved again. (Step 1 changed this: carving every diagonal link
  and sweeping twice on the edge tree drew streaks along the lattice in the 400 km sheet.) Measured: 10 % of
  land cells lowered, 9 to 11 m on average, headings unchanged, 53 to 98 ms.
- **Result.** Level 3 has no closed hollow at all and every channel falls. The 1 to 2 % comes from the detail
  below (section 3), where real ground has it.

### 3. Below level 3

Refinement stays as rung 1 left it: quartic subdivision, two direct octaves (from level 4), the smooth mean
correction. Four changes, each a constant or an existing rule:

1. **Valley channels keep their bed.** The river band rule (0023: a channel child lies between the midpoints to
   the parents upstream and downstream, so it falls at every level) applies to every level-3 channel with 16 or
   more cells upstream (18 % of land cells) and to its stem at each finer level, carried as rivers are. It is one
   cell wide at each level, so its share of cells halves per level. This answers the 59 to 85 % above. Rivers of
   800 m³/s stay a separate flag for the map.
2. **Noise limited by slope** (`NOISE_SLOPE_K`, built in 0033): floors and plains go quiet, walls keep texture.
   It is the dial for the hollow share: start 0.25, raise until `relief drain` reads 1 to 2 %.
3. **Gullies from level 5** (today 7), unchanged in kind: they follow the parent's slope, so on solved ground they
   run down valley walls into the valleys. They are the side valleys under 20 km spacing.
4. **Roughness at level 3** from the solved relief: 40 m plus twice the mean step to the four edge neighbours,
   blurred twice.

The mean correction is untouched. Subdivision lifts a one-cell valley floor by 0.38 of its wall step (a ridge
falls as much); the sharp part is not put back, the band puts channel children back at the floor: about 0.2 pixel.
No ground is drawn from the nested tree except those one-cell beds, so 0027's straight ridges do not return.

## Cost, memory, threads

- Regenerating: 0.17 s today, 1.2 to 2.0 s (estimate: the measured solve plus 0.15 s for level-3 inputs and
  averages); about 3.5 s for a planet two-thirds land. Inside M1's 5 s. No trade, no disk cache.
- Tiles: three fewer levels to refine; tiles at levels 0 to 3 are copies. Expect faster, not slower.
- Memory: about 0.25 GB kept per planet (level 3: elevation and discharge f64, smooth layers f32, flags; plus
  the averages); under 0.75 GB while solving. `worldgen::world` leaks one planet per seed asked for.
- Tests build about 40 planets: one shared planet per seed per test process, and `opt-level = 3` for the planet
  crate in the dev profile. `Map::regenerate` blocks its frame for the solve; move it to a worker if it shows.
- P4: threads run only pure per-cell maps (inputs, receivers); flood, stack, discharge and sweeps are one thread
  in fixed order. If time is needed later, basins solve in parallel (independent trees, fixed order inside).

## Proof

- New: every level-3 land cell above its receiver; `Global::hash` equal on 1 and 32 threads; land mean height
  700 to 900 m and highest point under 9 km on seeds 1, 7, 77.
- Kept as they are: windows agree; a cell from either side of a face edge; `face_edges_leave_no_step` (level 3 is
  now the solver's); `every_layer_at_every_level_averages_to_its_parent` and its lines (0.2 % of cells over a
  pixel, worst 2.0), exact at levels 1 to 3; tile order; `no_channel_runs_on_a_grid_line`; the map and descent
  checks; `relief grid` (seam under 1.05 at every block size and level).
- Changed with the design (0028: a changed requirement, not a weakened test): the river tests take level 3 as
  the planet-scale river. From level 3 to 13: same course through the level-3 cells, never uphill, as now. At
  levels 0 to 2: every cell of the course lies in a river cell whose way out is the way its largest river
  leaves. Cell means there may rise along a river (a gorge through a range); beds are drawn from level 3 down.
  `check_drainage`'s nesting rules hold from level 3; levels 1 and 2 get the summary's rules.
- Pinned hashes re-pinned, generator 19.
- Rung 2: `relief drain`, seeds 1 and 7, levels 3 to 13: hollows deeper than 1 % of the cell, median 0.5 to 2 %
  (real 1.3 %), worst place under real p99; 95 % of valley-channel cells fall to their receiver. `relief cross`
  near 1 on the lines of levels 0 to 2. Map pictures at 400 and 90 km (seed 7 at 28.7 N 73.9 E, seed 1's site)
  beside real relief at the same scale, read by a judge subagent, then Jeremy.

## Order of work

1. The solver alone, not wired (game and hashes unchanged). `relief erode SEED`: stage times, convergence,
   headings, heights, a whole-face hillshade and 400 km sheets. First visible result: the sheet.
2. Root at level 3 behind a switch `ERODED` (off: output as main). Levels 0 to 2 from the arrays, summaries.
   First result on the map: 400 and 90 km views; `relief drain` and `relief grid` by level.
3. The four changes of section 3; tune `NOISE_SLOPE_K` and the 16-cell line against drain, grid and promise.
   Decide the 90 km question below.
4. Tests to the new origin; switch on; delete (below); version 19; STATUS; `docs/Linger.md` "the design today".
5. `scripts/map_check.sh`, a descent, playtest-13.

Deleted when it lands: 0033's `VALLEYS` code (`Lines`, beds, un-nesting, the grandparent grids, `Global::bed`,
`valley_cut`); the level-0 erosion rounds; `erode.rs` windows, blends and folds; `valley.rs`; `relief valley`,
`relief proto` and the two-stage `relief erode`. `relief drain`, `cross` and `grid` stay.

## Known limits

- **90 km.** The solve puts nine cells across that view. Side valleys there are gullies on solved slopes, not
  solved water. If step 3's picture does not read as joined valleys, the lever is the solve level, and it is a
  product trade for Jeremy: level 4 about 4.5 to 6.5 s (over the 5 s line), level 5 about 18 to 28 s on one
  thread and several GB, which would need basins in parallel and a cache on disk per seed (about 0.5 GB).
- Steady state: ridge and valley everywhere; no plateaus, old surfaces or structural grain (rung 3), no closed
  basins (M3). Uplift is smooth at 78 km; a plate boundary shows as a long gentle arc.
- Land stands about 10 % higher toward face edges than at face centres (0.39 to 0.44 of base in a uniform
  test): smaller cells resolve more relief. Smooth, no line; watch it from orbit.
- Climate is computed before the solve, at 78 km. Rain does not see the new valleys.
- Under 10 km, catchments nest in level-3 cells. Nothing draws them but rivers.
- The planet's heights change everywhere; seed 1's site moves.

## Alternatives rejected

- **Level 3 solved, then corrected to today's level-0 means:** the correction dams the valleys (0026).
- **A solve whose children drain inside their parent:** divides on coarse cell lines (0027, 0033).
- **Four neighbours in the solve:** a square grid of rivers. **Steepest descent:** axis bias 0.30.
- **Flood every step (255 ms each) or a basin graph (Cordonnier 2019):** not needed with the clamp.
- **Erosion for a set time from today's surface:** leaves filled flats and needs a clock to tune.
- **Level 2:** 0.3 s, valleys 40 km apart. **Level 4 or 5 now:** over the line; see 90 km above.
- **Fold structure in uplift (0026), disk cache, bed lines cut along curves (0033):** not in this rung.

## Step 1 done (2026-12-20)

`erode::solve` and `relief erode SEED [lat,lon]` (stage times, convergence, headings, heights, a face picture
with valleys of 64+ cells in blue, 400 and 90 km sheets in `captures/erode/`). Old `erode.rs` windows,
`valley.rs` and `relief proto`, `erode` (0026) and `valley` deleted. Game and hashes unchanged. GAIN 0.55.

| seed | erosion | land | mean / max height | not above receiver | headings axis / diagonal |
| --- | --- | --- | --- | --- | --- |
| 1 | 1.71 s | 0.411 | 851 / 6024 m | 0 | 0.221 / 0.279 |
| 7 | 1.22 s | 0.258 | 712 / 4461 m | 0 | 0.225 / 0.273 |
| 77 | 0.98 s | 0.170 | 770 / 6282 m | 0 | 0.227 / 0.274 |

The face picture shows the network rung 2 asks for: valleys branch, join and reach the sea on every coast. The
400 km sheet by plain subdivision is crumpled ridge and valley without lattice streaks once the hand-off was
narrowed; subdivision leaves small hollows on one-cell valley floors, as measured in the prototype (section 3,
change 1 is for them). The 90 km sheet is two broad swells, as predicted.

## Steps 2 to 4 done (2026-12-20)

**Step 2.** `coarse.rs` holds levels 0 to 3: level 3 from the solve (f32), levels 0 to 2 exact means (f64, so
the averaging test holds to 1e-12), plate by plurality. Drainage above level 3 is a summary: a cell's way out
is the largest stream leaving it (an exit across an edge, or a mouth into the sea), so discharge only grows
along a coarse chain and the tree has no loops. The cascade roots at level 3; `Global`'s level-0 fields are
level 0 of `coarse`, and the level-0 drainage, erosion rounds and beds are gone.

**Step 3, chosen after five runs** (seed 7, `relief drain`, median hollow share of land at levels 4, 5, 6, 7,
9, 11, and the map at 400 and 90 km):

| setting | hollows | 400 km |
| --- | --- | --- |
| as designed (noise 1.0, slope limit 0.25, gullies from 5 at 0.4) | 0.2 / 0.9 / 1.9 / 3.1 / 1.7 / 0.1 % | even crumple, network hidden |
| noise 0.5, limit 0.1 | at most 0.6 % | network visible |
| noise 0.3, limit 0.05, gullies 0.8 | at most 0.6 % | network visible, furry |
| **valley channels as rivers, noise 0.6, limit 0.15, gullies 0.8** | 0.0 / 0.0 / 0.0 / 0.1 / 0.0 / 0.0 % (worst 0.8 %) | **network clear** |
| same, noise 1.0, limit 0.25 | 0.2 to 2.0 % | crumplier |

So: detail noise below the root at 0.6 of the fractal amplitude (`DETAIL_GAIN`), slope limit 0.15, gullies from
level 5 at 0.8. Valley channels were carried as rivers at first (24 m³/s and up, so the river rule kept their
beds falling); step 4 took that back (below). Closed hollows end under the real share (1 to 2 %) at the median
and reach it only at the worst places; M3's desert basins are where real closed ground comes back. The 90 km
view did not gain in two tries (still two broad swells): that is the solve's spacing, a product trade for
Jeremy (level 4, about 5 s; level 5, 20 to 30 s and a disk cache).

**Step 4.** The switch and the 0033 code are gone (`VALLEYS`, `Lines`, un-nesting, carried beds, `UN_RING`,
`Global::bed`). River tests anchor at level 3: a root river is the same river with the same fall down to level
13; at levels 0 to 2 every cell of a root river lies in a river cell or the sea; discharge is checked to carry
its inflow only from the root down. `Global::hash` covers the solved level 3. Generator version 19.

**Rung 1 held again.** `relief grid` then failed rung 1: a seam on the solve's 10 km cell lines at every level
below it (seed 1, mean seam by block size at level 4 1.148 against real ground's 1.05; 1.04 to 1.06 on the same
lines down to level 8). Two causes, measured apart. Subdividing ground that changes sharply from one cell to the
next leaves a larger step between two blocks than inside one, and the solve's valleys are one cell wide (main
never subdivided such ground: everything at a cell's own size was noise, evaluated again at each child). And
valley channels laid as river beds follow paths from cell edge to cell edge. A round blur of the root gave 1.10
and 1.07 (one and two passes); one separable [1 2 1]/4 pass per axis 1.06, a second none; the river beds alone
1.11. Together, one separable pass and valley channels as plain drainage (only rivers of 800 m³/s and up keep
their beds): level 4 1.028, every level's mean and median inside real ground's on seeds 1 and 7 (`root_ground`
in `coarse.rs`, which raises cells again where needed so each land cell is above its receiver). Hollows on seed 7
at levels 4, 5, 6, 7, 9, 11: median 0.0 / 0.0 / 0.1 / 0.0 / 0.0 / 0.0 %, worst 0.0 / 0.3 / 0.5 / 1.9 / 2.4 / 0.0 %.

Still over the probe's lines: axis bias at levels 0 to 2 (seed 1: 1.20, 1.17, 1.17; seed 7: 1.09, 1.15, 1.14;
real ground's median line 1.141; main's level 0 read 1.148 and was accepted at rung 1), and on seed 7 one place
each at levels 9 (seam 1.149, line 1.136) and 18 (axis 1.69, line 1.489). The coarse axis bias most likely comes
from the tensor-product spline that spreads the 78 km crust and uplift fields over the solve's input; not
pursued in this rung.

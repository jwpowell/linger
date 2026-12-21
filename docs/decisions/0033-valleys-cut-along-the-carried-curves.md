# 0033 Valleys cut along the carried curves, on beds that only fall

Date: 2026-12-19. Status: accepted (Claude; M2.5 rung 2). Design by a Fable architecture review the same day,
from the measurements below. Being built in steps; this record is updated as each step lands.

Serves M2.5 rung 2: "Water makes sense. Valleys join and lead downhill to the sea, and there are no fields of
closed hollows. (Closed desert basins arrive in M3.)"

## Problem

Measured with `relief drain` (seed 7, 16 land places, 192-cell windows a level; hollows deeper than 1% of the
cell, the depth a hillshade shows):

| cells | ours, area in closed hollows | real ground, 30 m DEMs averaged to the same size (p50 / p90) |
| --- | --- | --- |
| 600 m (level 7) | 8.7% (seed 1: 11.3%) | 1.2% / 1.5% |
| 300 m (level 8) | 9.1% | 1.3% / 1.4% |
| 150 m (level 9) | 7.3% | 0.8% / 2.1% |
| 76 m (level 10) | 3.8% | 0.3% / 1.8% |
| 38 m (level 11) | 0.9% | 0.1% / 1.5% |

The map at 90 km across (seed 7, 28.7 N 73.9 E) is crumpled even texture with no valley network.

Below level 0 the ground and the water are two unrelated objects. `refine` builds elevation from subdivision and
isotropic noise; `drain_block` builds the drainage tree (0025) from level-0 directions and hashes and never reads a
height. The tree is a convincing dendritic network on the map's channel layer at 90 km, but nothing draws it into
the ground, and the noise digs the hollows (detail off: 1.7 to 2.4%; gullies add none).

Two local tries failed to show valleys: noise limited to 0.25 x slope x wavelength clears the hollows (0.1 to 0.8%)
but leaves smooth plains with crumpled patches; gullies from level 2 at twice the depth change nothing visible. A
valley that joins others and deepens downstream needs to know the water from upstream, which one ring of parents
does not hold. The tree does.

The earlier attempts to draw the tree (0025 step 3, 0026, 0027) failed on two rules this design drops:

- Children drain inside their parent, so divides sit on cell lines at every level (0027, "Shared heights").
- The ground must follow every channel, so block means dam valleys (0025 step 3, 0026). Exact means are gone
  since 0028.

## Decision

On land, at levels 2 to 15, valleys are cut along the channel curves of the level two above (a valley is first
drawn four cells wide), in place of the gullies.

- **Beds that only fall.** One new carried value per cell: the channel's height where it leaves the cell, never
  corrected once set. Level 0: elevation less a cut, falling along `flow_to`. A channel child takes the parent's
  bed line along the parent's curve, lowered where a lower tributary joins. A side child (a new head) takes the
  ground where it leaves less this level's cut, at least a step above the bed it flows into.
- **Ground** = the lower of the land surface (subdivision, slope-limited noise, the smooth mean lift) and each
  nearby valley surface (bed plus a flat floor of 0.75 cell, then walls). A channel the ground contradicts cuts
  nothing. The minimum of surfaces that each drain also drains.
- **Depth** about twice the level's detail amplitude, capped near three promise pixels. Not tied to slope, so
  plains get valleys. Older channels keep their beds while later levels lift the land around them, so they end
  deeper and wider.
- **Un-nested tree.** A side child drains to its lowest neighbour nearer a channel, whichever parent it belongs to
  (rank by steps to a channel or the sea, so no loops). Channel children keep the rivers of 0023.
- **Coast from the ground.** A child is sea where it is below 0 next to sea; land children of sea parents become
  heads draining to the nearest sea child.
- **Noise** on land limited to 0.25 x slope x wavelength (each octave), the measured safe setting.

Window independence: every value is a fixed-ring function of parent and grandparent cells; `window` passes the
grandparent grid to `refine`.

## Alternatives

- **A cached erosion solve per region.** Regions solved apart disagree at their borders and draw their own lattice
  (0026, four ways of combining tried). One global solve fine enough to matter costs seconds and leaves ten levels
  below it with the same problem.
- **Local detail only** (the two tries above): no valleys join.

## Proof

Rung 2 passes when, on seeds 1 and 7 at levels 3 to 13: `relief drain` hollow area median at most real's median
(1.3%) and the worst place at most real's p99 on the same windows; every channel cell with 64 or more cells
upstream (95% at least) has ground falling to its receiver; no channel on sea and no land without a receiver;
`relief grid` unchanged; map tiles at most 108 ms; and Jeremy sees valleys that join on the map and in a descent.

## Risks

- Un-nesting may leave crests ragged but still straight on coarse cell lines. Probe: the share of each level-k
  cell edge crossed by finer channels against lines offset half a cell; near 1 means the lattice is out of the tree.
- The promise pixel caps valley depth, so plains may get faint valleys. If so, that is a question for Jeremy about
  the tolerance, not a tuning problem.

## Steps

1. Day 1 picture: V valleys along the grandparent curves at levels 5 to 10, no beds, noise limited.
2. Beds and the minimum; then un-nesting; then the coast.
3. Pass lines in `relief drain`, map and descent checks, playtest.

## Day 1 (2026-12-19)

V valleys along the grandparent curves at levels 5 to 10, cut after the mean lift, no beds. At twice the level's
detail amplitude the network is too faint to see; at six times it reads at 90 km across: valleys branch and
join (seed 7, 28.7 N 73.9 E). Cut before the lift, the smooth correction fills them back. At 400 km the tree's own
coast shows as a straight edge: a strip that is land in the relief and sea in the tree gets no channels.

## Step 2a as built (2026-12-19)

Carried `bed` per cell (level 0 in `Global::beds`, falling along `flow_to`; each level's cells from the parent's
bed line or, for a new head, the ground less the cut). Ground = the lower of the land surface and each valley of
the level two above (floor 0.75 cell on the bed, walls rising one cut per half cell, fading back to the land
between half and all of a grandparent cell). Gullies off where valleys are drawn. VALLEY_K 2.

What it took to drain:
- A stem's bed falls through knots at its junctions, never above the tributary arriving there; a straight line
  from entry to exit dammed every tributary that came in lower than the stem's entry.
- The level's noise fades on land where the land comes within two cuts of a bed (each curve's height divided by
  its fade weight, so it is continuous where curves come into reach). Without this a dip of noise sinks below a
  bed and the valley floor downstream rims it: with no noise at all the valleys leave no hollows.

`relief drain` (seed 7, hollows deeper than 1% of the cell): median 0.0 / 0.5 / 0.6 / 0.0% at levels 5 / 7 / 9 /
11, against 0.4 to 9.3% before and real 1.3%.

What fails: `relief grid`, seam 1.3 to 1.5 at the largest block sizes, every level (rung 1 line 1.05). Not depth
(VALLEY_K 1: 1.43) and not the noise fade. The largest steps (relief `dbgstep`, a debug tool not committed) are
ordinary valley walls lying along coarse cell lines: inside a level-0 cell every channel keeps off the cell's
edge, so the edge is a divide with valleys running beside it. This is the design's first risk, met at once; the
picture at level 9 shows boxes and crosses, one per grandparent cell. Un-nesting (step 2b) is next, with the
crossing probe first.

## Un-nesting (step 2b, 2026-12-19)

A child off its parent's channel drains to the lowest channel child beside it, in any block (two rings of blocks
around a window are built for it). `relief cross` (water crossing the lines of level L-m against lines offset half
a cell): 0.34 nested, 0.67 (m=1) to 0.90 (m=4) un-nested. Grid seam 1.30-1.54 to 1.10-1.20; hollows still pass.

## Outcome: switched off (2026-12-19)

| seed 7 | hollows, level 7 median | seam, worst level | look at 90 and 20 km |
| --- | --- | --- | --- |
| main | 8.7% | under 1.05 | rough everywhere, no valleys |
| VALLEY_K 2 | 0.5% | 1.20 | smooth plains with blotches, no network |
| VALLEY_K 6 | 2.5% | 1.24 | land sinks under the sea in patches, no network; promise test fails |
| real ground | 1.3% | | |

The hollows go, but nothing a player would call a valley appears, the land loses its texture, and coarse cell
lines still show. The reason is the one this record named as its question for Jeremy: each level may only
lower its ground by about a pixel of the view above, which is far too shallow for valleys anyone would see.
Real valleys a few kilometres apart are hundreds of metres deep: they have to be in the coarse ground the cascade
starts from, and that ground (level 0, 78 km cells) is too coarse to hold them. This is the second design to
fail rung 2 (the first: limiting the noise, then gullies), so no third one is started before Jeremy has seen
it. The code stays behind `VALLEYS` (off; output identical to main) with `relief drain` and `relief cross`.

Jeremy, 2026-12-19 (6183b601#q1): valleys come from a real erosion pass on a finer starting grid, about 10 km
cells, and closed hollows are held at about the real share rather than none. That is a new decision record.

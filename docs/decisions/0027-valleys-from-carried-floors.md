# 0027 Valleys from carried floors

Date: 2026-12-19. Status: prototype built (`crates/planet/src/valley.rs`, `relief valley`), not adopted; the line
it served left M1 the same day (decision 0028), and the work waits for M2.5. The
drainage half works; the ridges between catchments do not, and "Shared heights tried" at the end says why they
cannot on the drainage tree of 0025. This record says what was built, what it showed and
what the next design has to add. It replaces the "one global coarse solve" named as next in 0026.

Serves the M1 done-when line: "Mountain fronts are as steep as real ones (50 to 70% slopes where ranges are young),
and slope and drainage statistics of a generated region sit within the range of real elevation data for the same
kind of terrain." Also "Jeremy pans around for ten minutes and does not find a place that looks like noise".

## The problem (from 0025 and 0026)

Every way of putting valleys into the ground so far failed the same way. A valley floor sits far below the mean of
the cell it runs through. The rule that children average to their parent (I3) was enforced by shifting ground back
up after carving, and the shift dams the valley: closed hollows return. 0025 step 3 hit this three ways, the windows
of 0026 a fourth.

## What was built

Carry two heights down the levels instead of one.

- **Mean**: what the map shows, the thing I3 constrains.
- **Bed**: the height of the cell's channel where it leaves the cell. Beds fall along the flow by construction (a
  child on its parent's channel takes the parent's bed there; every other bed is set above the bed it drains to)
  and are never corrected afterwards.

The ground at a point is the beds of the channel curves near it (0025 step 2), blended by inverse distance, plus a
side gradient times the distance to the nearest curve. The mean is then met by solving, not by shifting: per block
of four children, first how deep that level's new channels are cut into the valley side they start on, then a scale
on the block's side gradients for the remainder. Level 0 gets floors from the global pass: mean less three times
roughness (at most 75% of the mean), kept falling along the level-0 flow.

## What it showed

Seed 1, young range cell 20415, level 11 (43 m cells), 512 x 512 window, 13.5 s unoptimised.

| | slope p50 | front p90 | relief 5 km | hollows | concavity | Hack | axis | seam |
|---|---|---|---|---|---|---|---|---|
| cascade today | 0.052 | 0.053 | 168 m | 0.118 | -0.01 | 0.50 | 1.03 | 1.63 |
| carried floors | 0.331 | 0.301 | 802 m | 0.009 | 0.30 | 0.51 | 1.26 | 6.04 |
| real young ranges | 0.49 to 0.66 | 0.59 to 0.84 | 1650 to 2479 m | 0.005 to 0.017 | 0.20 to 0.44 | 0.41 to 0.50 | 0.95 to 1.04 | 1.00 to 1.02 |

- Holds: hollows, concavity and Hack inside the real range; block means exact at every level (error under 1e-12 m);
  slopes six times today's. Blocks that needed a shift of the whole block: 0 to 1.3% a level (5% at level 1).
- Fails: axis and seam, and the picture. The hillshade shows dark lines along cell lines at every scale.

## Why it fails

In the carried drainage tree (0025) the children of a cell drain inside the cell. So two catchments part along a
cell line of the level where they split, and the divide between them stays on that straight line at every finer
level. Each side is built from its own block: its beds climb from its own exit, its rise is what its own mean
allows. Nothing makes the two sides arrive at the line at the same height.

Measured (same window), the step between neighbouring 43 m cells, by the coarsest cell line between them:

| line of level | joined by flow, p50 / p90 | on a divide, p50 / p90 |
|---|---|---|
| 1 (39 km cells) | none | 296 / 799 m |
| 4 | 2 / 5 m | 50 / 180 m |
| 7 | 4 / 11 m | 20 / 68 m |
| 9 | 5 / 16 m | 12 / 40 m |
| 11 | 9 / 23 m | 8 / 24 m |

Along the flow the ground is continuous at every level. Across a divide the step grows with the size of the cells
that part there, because the two sides' means differ by more. Four changes to how the ground is blended inside
blocks (continuous side height, continuous floor for new beds, drawing beds down instead of shifting, a wider
blend) moved the picture nothing, which fits: the fault is not inside the blocks.

## What the next design adds

A third carried quantity: **a height on every cell line, shared by the two cells it parts**, canonical the same way
the channel crossings of 0025 are (a function of data both sides hold). The ground inside a cell then runs from the
beds of its channels up to the shared heights on its lines, and the mean is met by the shape of that rise (hollow
or bulging profile, one control per block) instead of by a gradient that ends wherever it ends. Both sides of every
divide meet by construction. A low cell beside a high one gets a steep head wall up to the shared line, which is
what a mountain front is.

The shared height need not be a crest. Where one side is much higher, its ground may keep rising past the line and
shed water across it; the carried tree then misattributes a strip of rain, which nobody sees. That lets the visible
ridge leave the grid line, which the straight divides would otherwise show at map scale.

Kept from this prototype: beds carried and never corrected, level-0 floors, means met by solving.

## Alternatives weighed

- **One global erosion solve defining level 0 (0026's next).** Not needed for drainage any more: carried floors
  need only a level 0 whose means fall along its flow, which the global pass already gives. And it would not help
  here: the steps appear at every level below the solve.
- **Smooth the finished ground across divides.** A 300 m step over 43 m needs kilometres of smoothing, which fills
  the valleys beside it; the same damming as before, moved.
- **Let divides wander by re-routing fine cells across coarse lines.** Breaks the exact discharge budget of 0025
  and still leaves each side to end at its own height.

## Known limits of the prototype

One window inside one face, built top down with a ten-cell margin per level: not window independent, no face
edges, no coast (blocks touching sea or coast keep the cascade's value), no river bands. Cost about 50 µs a cell
at level 11 with nothing cached; the tile budget needs about 2 µs.

## Shared heights tried (2026-12-19, same day): the lines are the tree's, not the ground's

Built as proposed above and now what `valley.rs` holds (the first prototype is commit 6970a37). Every lattice
point carries a height shared by the cells around it, fixed once set. An edge's height is the line between its two
points, notched to the bed where a channel crosses, so both cells agree on it exactly. Inside a cell the ground is
the inverse-distance mean of the nearest points of its own channel curves (at their beds) and its four edges (at
their heights). One weight per block, edges against channels, is solved for the parent's mean; it changes nothing
on the block's boundary. Level-0 points stand at mean + fill of the highest cell around; a block's centre point
takes the parent's ground raised by a share of its height above the parent's channels.

Same patch (seed 1, cell 20415, level 11, 512 x 512, now 0.7 s):

| | slope p50 | hollows | axis | seam | step across the level-1 line, p50 |
|---|---|---|---|---|---|
| carried floors (above) | 0.331 | 0.009 | 1.26 | 6.04 | 296 m |
| shared heights, weights 1/d | 0.060 | 0.001 | 1.40 | 9.45 | 132 m |
| same, 1/d² | 0.016 | 0.007 | 1.72 | 12.4 | 34 m |
| same, 1/d³ | 0.016 | 0.044 | 1.79 | 24.7 | 363 m |
| real young ranges | 0.49 to 0.66 | 0.005 to 0.017 | 0.95 to 1.04 | 1.00 to 1.02 | |

The picture is flat floors ringed by straight walls on cell lines of every size. Fill (mean less own bed) falls
from 489 m at level 1 to 1 m at level 11, and 10 to 24% of blocks sit at the weight's low bound from level 5 down.
A first run raised edge midpoints as well as centres at every level, which made the rims grow without limit
(hollows 0.082); fixed before the numbers above.

Two things are wrong, and only the first is the build's.

- **The mass budget.** A lattice point takes the height of the highest cell around it, so a lower cell has to
  climb to rims it cannot afford and the solve answers with thin walls over a floor. Once a cell's mean sits near
  its floor, its children have nothing to build relief from, and the state is absorbing. A rule for point heights
  that every neighbour can afford does not exist in general: too low and the high cell cannot reach its mean
  below its own rims.
- **The tree.** Take a cell line no channel crosses. Every channel on either side, at every finer level, flows
  away from it, because the children of a cell drain inside the cell. Ground on which those channels fall along
  their flow therefore falls away from the line on both sides at every scale: the line is a crest, whatever draws
  the ground. Shared heights turn the cliff into a ridge and cannot move it. The same holds for the blends of the
  first prototype and for the carve of 0025 step 3, which is why three unlike builds drew the same lines.

So relief that follows the tree of 0025 exactly has straight ridges on cell lines. The ways out change what the
ground must follow, not how it is drawn:

- **Divides that wander:** let children drain across their parent's lines (captures). Reopens 0025: blocks with
  more than one exit, beds that depend on a neighbouring block, the discharge budget no longer exact.
- **A bent lattice:** a fixed warp between lattice and sphere, so lines are curves on the ground. Nothing in the
  generator changes and parent means stay exact in the lattice. The ridges still enclose four-sided cells of one
  size per level, and a warp that does not fold is limited to small wiggles at each scale.
- **Ground that follows only what cuts into it:** channels carve the parent's ground where their beds lie below
  it and are ignored where they do not. Frees hillsides that cross a line; does not free a line whose two sides
  are level, where every channel is consistent and the crest stays on the line.

None is started. Jeremy decided the done-when line on 2026-12-19 (decision 0028): the rule became a tolerance,
the line became rungs in M2.5 after M2, and the design choice is made when M2.5 starts.

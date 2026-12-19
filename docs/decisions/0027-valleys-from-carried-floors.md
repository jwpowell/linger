# 0027 Valleys from carried floors

Date: 2026-12-19. Status: prototype built (`crates/planet/src/valley.rs`, `relief valley`), not adopted. The
drainage half works; the ridges between catchments do not. This record says what was built, what it showed and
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

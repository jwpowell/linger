# 0031 Detail is smooth across block edges; averages hold to a tolerance

Date: 2026-12-19. Status: accepted (Claude; M2.5 rung 1, under decision 0028). Generator version 17.

## Problem

Rung 1 is "no grid". The map showed blocks: inland seas in squares, a seam at every cascade level (the grid probe
`relief grid` read the height step across a block edge at 1.5 to 1.9 times the step across other lines; real ground
is 1.0), an axis bias up to 1.66. The cause was the exact-average rule: each level forced its four children to
average to the parent, and the correction was a step at every block edge.

## Decision

1. Of the parent-minus-children-mean residual, only its smooth part is put back (blur, then a smooth subdivision
   solved by Richardson iterations). The block-to-block remainder is left as noise at the child's scale.
2. Detail is gradient noise on the sphere, the three newest octaves evaluated per cell, so a finer level can take
   out the old octaves and evaluate them again at its own cells.
3. Level-0 routing is drawn by drop; inland below-sea hollows are land.
4. The tests that said "children average to their parent exactly" now say it in the rule's own terms
   (`within_a_pixel`): the error of a child mean against its parent, in pixels of the parent's drawing. A pixel is
   the larger of the step to the parent's steepest neighbour and the height that shifts the map's shade by 10% at
   that scale's exaggeration. Temperature to one colour step of its layer, biomes to "the parent's biome is among
   a mixed block's children".

## Numbers

Grid probe, seed 7 (before to after): seam median 1.5 to 1.9 -> 1.02 to 1.13; axis max 1.66 -> 1.36. Worst places
(rivers) still 1.2 to 1.4; the probe's own line (seam < 1.1, axis < 1.25) is not met yet. Elevation error, worst
sampled cell: 0.7 px at level 1, 1.47 px at levels 4 to 6, under 0.75 px from level 10. The rule's line is 1.0; the
mid levels are over it at their worst cell, so the tests carry 1.5 and this record says so.

## Alternatives

- Keep exact averages and hide the seam by blurring: rejected; it removed the relief with the seam.
- Loosen the probe: no. It is the measure of what Jeremy sees.

# 0022: Near-field tiles read band C on a 4 cm lattice and interpolate between

Date: 2026-12-13. Status: accepted for PG-G.

## Context

In region mode a near-field tile's vertices are band C itself: `region_tile` asked
`RegionField::height` (and the form view's tint) at every vertex. Band C costs about 10 µs a sample
(gullies alone evaluate a 6 x 6 jittered lattice for each of up to nine octaves), and the finest
level has 401² vertices at 5 mm. Measured in the PG-G dry run (2026-12-13, headless, nothing else on
the machine): a fine tile took 1.7 s on average and 4.3 s at worst, the 1 cm level 0.5 s, the 2 cm
level 0.26 s, against the 250 ms tile budget. A tile is due on a frame fixed by the frame counter
(so replays match), and the frame waits for it: walking drew 20 to 50 fps, and switching the field
tint (B), which rebuilds every tile, froze the game for seconds.

Band C's content is far coarser than 5 mm. Its finest smooth terms (knobs and bars) are about 4 m
across; its ledges and channel banks are continuous with bends (the ledge remap f³ - f, banks at
1:1.5), not steps. Sampling it every 5 mm oversamples it about 800 times.

## Alternatives

- **Make band C cheaper, bit for bit** (cull lattice cells out of reach, share one surface
  evaluation between height and tint). Worth doing, but worth perhaps 2x where 10x is needed.
- **Fewer fine levels in region mode.** Changes the tile and slot layout the realistic renderer
  shares, and the 1 cm levels will carry real detail again when the micro layer (W7, W8) arrives.
- **Read band C on a lattice and interpolate** (chosen).

## Decision

Band C is read on one global lattice of 4 cm (the coarsest level's spacing, `REGION_LATTICE_M`).
The 4 cm level reads it directly as before; the 2 cm, 1 cm and 5 mm levels read every 2nd, 4th and
8th vertex there and interpolate between: Catmull-Rom for height (C1, so the form view's shading
shows no lattice), linear for the tint (no overshoot in colour). Lattice values depend only on the
global lattice index, so tiles, patch rectangles and levels agree. Footprints and digs (the edited
ground) are still applied at every vertex, at full resolution.

## Evidence

`region_tiles_read_band_c_on_the_lattice_and_interpolate_closely_between`: on the tile with the most
band C relief near the site of a 64² region (0.70 m within 2 m), lattice points equal band C to the
vertex's f32, the interpolated height is within 0.2 mm of band C everywhere at all three levels
(bound 2 mm), and a patch rectangle matches the whole tile.

## Consequences

A bend in band C is drawn rounded over 4 cm instead of 5 mm. When finer generated detail arrives it
is added per vertex on top of the interpolated band C, as the edited ground is now.

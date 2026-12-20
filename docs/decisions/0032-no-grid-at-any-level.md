# 0032 No grid at any level: quartic subdivision, gradient noise and warped plates

Date: 2026-12-19. Status: accepted (Claude; M2.5 rung 1, after decision 0031). Generator version 18.
Jeremy, playtest-12 (report 6da4a07b): "looks good"; the smoother ground low down (q1) and the slowest map tile
at 108 ms against M1's 100 ms (q2) accepted, rung 1 closed (q3).

## Problem

After 0031 the grid probe still failed. Two things were wrong with it and three with the generator.

The probe. Its pass line (worst of 16 places under 1.10) had been set against real elevation in
1,024-cell windows; on the probe's own 192-cell windows real ground reads up to 1.14 by chance, so
the line failed real ground. It also read "seams" at block sizes wider than any block at that
level (at level 2 there is no line every 16 cells), which is noise.

The generator, as the seam at each block size showed (real ground 0.99 to 1.00 at every size):

1. The seam grew with block size at fine levels (level 14: 1.03 at 2 cells, 1.10 at 32): creases
   made around levels 7 to 11 and carried down. Gullies were most of it (off, 1.02): their depth
   was blended bilinearly between parent centres, a kink along every parent line, and they came
   one per parent cell, a pattern two child cells across, the lattice's own limit.
2. Underneath, Chaikin subdivision itself: its quadratic mask lets a twentieth to a tenth of any
   pattern a few cells across alias into steps at block edges, so whatever a level adds at its
   own scale shows as a faint grid a level later.
3. At planet scale, a 1,500 km dead-straight ridge (seed 7, 20.7 N 136 E): uplift along a plate
   boundary, and plate boundaries were almost great-circle arcs. The global relief, rainfall and
   plate warp were 3D value noise, whose lattice is axis-aligned.

## Decision

1. The subdivided base uses the dual quartic B-spline (mask 1 5 10 10 5 1 / 16 per axis; a child
   reads the 3 x 3 parents around it). Aliasing into block steps drops to about 1%.
2. Gullies blend their parents with quadratic B-spline weights over 3 x 3 parents, one valley per
   two parent cells.
3. River banks are not raised by block to make up for the bed (a step at every block edge along
   every river). The bed is at most a share of the drop to the next river cell, within a pixel.
4. The global pass uses gradient noise on the sphere with a turned lattice per octave
   (`det::fbm_sphere`, scaled to fbm3's spread), and warps each direction before it finds its
   plate (PLATE_WARP 0.25, five octaves from about 3,000 km), so boundaries bend at every scale.
5. The probe's lines are real ground's own readings on its window size (`relief grid real`):
   seam median under real p90 (1.064), worst under real p99 (1.136), axis 1.141 and 1.489, and the
   seam at each real block size, averaged over places, under 1.05.
6. Two detail octaves are evaluated where each child lies (the cell's level and the one before),
   not three: under the quartic mask the seam stays 1.00 to 1.03 by block size (one octave: up to
   1.06), and each octave is a third of the noise cost.
7. Speed, bit for bit where marked: gully phasors per parent (centre and offsets, multiplied per
   child) instead of a sine and cosine per child and parent; `FbmSphere` keeps its octave
   rotations; the subdivision runs separably. Not bit for bit: `grad3` hashes each corner with one
   mix of the three coordinates and picks its gradient by multiply-shift, and floors without a
   library call.
8. The promise measure (`within_a_pixel`) reads the sea floor as the map draws it: shaded over a
   fifth of the range instead of 0.65, so a pixel's height is 3.25 times larger there. The test
   holds the share of cells over the rule's 1.0 line (0.2%) and the worst cell (2.0), at face
   edges and corners as everywhere.

## Numbers

Seed 7, 16 places a level. Seam by block size, worst level: 1.10 before, 1.04 after (real 0.99
to 1.00). Probe: every median passes at levels 1 to 18; level 0's axis bias is 1.148 against
1.141 (1.17 before the noise change). Single worst windows exceed real ground's worst at levels
4 to 6 (a coast at 28.7 N 73.9 E, seam 1.23), 16 and 18 (smooth slopes, axis 1.5 to 2.0); the map
shows no line at any of them at 470 km, 120 km, 2 km or 60 m across, nor from orbit, and the
straight ridge is gone.

Cost. Map tiles build in 19 ms (median; main 10); in the map flight a tile is on screen within
61 ms at p95 (main 28) and 108 ms at worst (main 62, M1's line 100), most of it waiting in the
queue. Jumps sharpen within 424 ms (line 1 s). Global pass 169 ms (main 144). The first version of
this change built tiles in 33 ms and took 225 ms at worst; the speed items above bought it back.
The descent at 3840 x 2060 holds 60 fps (frame max 18 ms, promise max 0.34 px). Relief at 38 m
cells is smoother on old ranges and plains than main's (slope median 0.054 to 0.068 against 0.068
to 0.101): main's roughness there was partly the block steps themselves. Elevation against parent, seed 2: 7 of 45,360 cells over a pixel, worst
1.96 (sea floor), 1.2 on land; it was 1.47 with exact-tolerance cells at levels 4 to 6 before.

## Alternatives

- Keep Chaikin and tune each source (gully period, V softening): tried; the period helped, the
  softening did nothing, and any new detail would bring the grid back.
- Restore the whole block residual: exact means again, and the steps with them (0031).
- Add noise back to make up the roughness the steps gave: not done; the steps were the fault, and
  roughness is rung 3's subject (ranges and their texture).
- Stronger plate warp than 0.12: no visible gain at 0.25 over 0.12 on long coasts, which read as
  geography rather than lattice; kept at 0.25 and stopped there.

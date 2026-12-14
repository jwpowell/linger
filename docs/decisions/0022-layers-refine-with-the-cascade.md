# 0022 Every layer refines with the cascade

Date: 2026-12-14. Status: accepted.

Serves the M1 done-when line: "Any layer at any level, averaged up one level, equals its parent (elevation exactly;
other layers within a stated tolerance)." Until now only elevation (and roughness) was refined; plates, climate and
biomes existed only on the 78 km global lattice.

## Decision

- **Smooth fields are refined like elevation.** Uplift, temperature reduced to sea level and rainfall get the same
  Chaikin subdivision as elevation, then each 2x2 block is corrected to its parent's mean. Uplift and temperature
  are corrected by adding the difference; rainfall by scaling, so it stays positive. Rainfall adds no detail of
  its own (see Ruled out).
- **Surface temperature and biome are derived, not refined.** Temperature is the refined sea-level value less
  6.5 °C per km of the refined elevation, and biome is the global pass's own rule applied to the refined climate.
  A 10 m valley is warmer than its rim, and a biome edge follows the terrain rather than the 78 km grid. The global
  pass uses the same functions, so level 0 matches it bit for bit and its pinned hash did not change.
- **Plates are classes with ragged boundaries.** A child cell joins the plate that holds most of its Chaikin
  stencil weight, plus noise for each child and plate, so a boundary wanders about a cell at every level.
- **Tolerances** (`cascade::layer_tests`): elevation, uplift, sea-level temperature and rainfall within 1e-12 of
  the parent (rounding only); surface temperature within 2 °C worst and 0.05 °C mean (the lapse rate applies over
  land only, so a block straddling a coast departs); the parent's plate is the most common of its four children in
  at least 98% of mixed blocks, its biome in at least 90% at each level and 95% over all levels. The test runs every
  level from 1 to 21 on windows centred on coasts, plate boundaries, biome edges, face edges and face corners.
- **One pass computes each child's values once** (subdivision, detail noise, gully depth, smooth layers) over the
  tile grown to whole blocks; a child and its block mean read the same table. Elevation is bit-identical to before.
- **The map packs the other layers in two words a sample** (half floats for uplift, temperature and rainfall; a
  byte each for plate and biome), 285 MB beside the 143 MB elevation atlas, so switching layers needs no rebuild.

## Why

- Deriving temperature and biome keeps them physically tied to the relief they sit on; refining them as
  independent fields would satisfy the averaging test but let a biome ignore a mountain made at a finer level.
- Additive correction on rainfall can go negative beside a steep rainfall gradient; scaling cannot.

## Measured (2026-12-14, 9950X3D, release)

- Worst kept-field error over levels 1 to 21, seeds 1 and 2: 4.3e-14 relative. Surface temperature: worst 1.5 °C
  at level 1, under 0.15 °C from level 7. Plate plurality 1,000 of 1,003 mixed blocks; biome 92 to 99% at levels 1
  to 6, 98 to 100% finer.
- Tile build per level: 1.0 ms (levels 1 to 6), 2.4 to 3.0 ms (gully levels 7 to 13), 1.1 ms (14 to 21); before
  the layers it was 1.2, 2.4 to 3.0 and 1.3 ms.

## Ruled out

- **Storing a refined biome or temperature field.** Satisfies the test, breaks the tie to refined relief.
- **Rainfall patchiness from noise** (12% at level 1, shrinking per level): on the map it read as speckle and
  dithered biome edges into salt and pepper. Fine rainfall structure should come from refined relief.
- **Rebuilding tiles on a layer switch.** Cheap per tile, but every switch would show coarse ancestors for a moment.

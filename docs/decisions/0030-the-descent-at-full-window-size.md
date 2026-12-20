# 0030 The descent at full window size: two bounce rays, meshes by distance

Date: 2026-12-19. Status: accepted (Claude). Serves M2, `docs/Linger.md`: "60 frames a second with no frame over
50 ms for the whole descent" and "no drawn tile is more than one pixel away from its finest version".

## What was wrong

At Jeremy's window size (3840 x 2060) the scripted descent over hills (16 N 172 E, seed 1) ran at 50.7 fps
headless, GPU p99 24.8 ms. New pass timers split the frame: the traced frame took 17.7 ms at 100 m, accumulation
2.2 ms, the sky 0.1 ms. Flying low over the same hills at that size, the one-pixel check failed: 20 samples in
11,000 over the line, worst 4.3 px. The tile pool (2,560) was full, and the caps on fine meshes (320 full, 768
half) held most tiles coarser than any rule: a level-16 tile 50 m away was drawn over every fourth vertex.

## The choices

Frame time. Rule I7 says cut spatial work under load, never time.

- A. A render scale that drops under GPU load, with the accumulation upsampling. General, but it touches every
  image, probe and capture, and a load-driven scale needs its own entry in the session log to replay exactly.
- B. Fewer bounce rays in the planet view. Chosen: one. Over hills four rays to two saved 6 ms at 100 m; over
  the coast two still cost 4 ms more than one (long rays over flat ground cross many thin tile boxes). Flying at
  20 m, shimmer p95 went from 0.0025 (four) to 0.0045 over hills and 0.0065 over the coast (line 0.02); still
  views converge as before. The history (4 to 12 frames in motion) and the publish filter carry the rest. The
  walking game keeps four (`render.sky_samples`); the planet view has its own `render.planet_sky_samples`.
  Times under about 14 ms are not costs: with time to spare the GPU lowers its clock.
- With it: the publish filter reads its 12 x 12 neighbourhood into shared memory once per group (75 image reads a
  pixel to 7; accumulation 2.2 to 1.4 ms), and aerial perspective skips moonlight under 1e-4 of the sun, as the
  sky march already did.

Meshes.

- A. Larger caps alone. The rule "the coarsest mesh within half a pixel at the nearest the tile can be drawn"
  asks, at this size over hills, for full meshes on far more tiles than memory allows (4 GB and more).
- B. Meshes follow distance. Chosen. `globe::remesh_drawn` gives each drawn tile the coarsest mesh within half a
  pixel of its samples from where the camera is or will be in half a second, nearest first, and takes fine meshes
  back from tiles far enough for a coarser one (with hysteresis), from tiles that are split (their parent role
  needs none until a merge, when the same pass refines them in that frame), and from tiles left behind. Only the
  structure is rebuilt; the vertices stay in their slot. Uploads and remeshes together stay within the 16
  structures one frame builds. Frames run on the GPU in order (3b0f4df), so a structure still read by the last
  frame is rebuilt only after it.
- With it: the pool is 4,096 tiles (2,900 resident over these hills at 4K), and the caps 512 full and 1,536 half
  (demand measured: 352 and 1,069).

## Measured

`globe::tests::meshes_follow_the_camera_within_half_a_pixel` (fails with the old caps). Low flight over the hills
at 3840 x 2060 (60, 8 and 3 m): worst 0.45, 0.31 and 0.35 px, none over one. Descents: see STATUS.md.

# 0018: The near field draws the channel cut itself; the coarse mesh drops under it

Date: 2026-12-13. Status: accepted.

## Context

The wash's outer banks drop a metre or more across less than a metre. The dressed ground is
sampled every 0.5 m. Everything near the player was built on those samples' planar triangles: the
fine tiles, the layered ground, and the seats of stones. A steep face between samples therefore
became a sawtooth of big facets. The strata on the face, picked from the nearest sample's depth,
stepped in the same teeth. This was seen at G1 and is in STATUS. A rule from the tiles had to hold
too: the coarse mesh must never show through the fine ground.

## Decision

- **The carve is a function.** `wash::Carve` holds the channel's parameters, and
  `Carve::at(x, z, fan)` gives the cut anywhere. The generator samples the same function, so the
  dressed samples and the base-world hash of the patch are unchanged.
- **`nearfield::base_height` is the generated ground the near field draws.**
  - Away from the channel it is the fan between samples, as the coarse mesh's triangles.
  - In the quads the cut touches (any carved corner, grown by one quad), it is the lower of that
    fan and the cut, evaluated where it is drawn.
  - The tiles, the layered ground's columns, the slope test for bank faces, stone seats and the
    live link's `generated_m` all use it.
- **The coarse mesh's vertices drop under the cut.** In those quads each vertex is lowered to 2 cm
  under the lowest of 5 × 5 samples of `base_height` in its four quads. A planar triangle whose
  corners lie under a surface stays under it, up to what the samples miss. The 2 cm covers that
  for these banks.
- **Strata follow the interpolated depth below the fan**, so they lie in level bands on the face.
- **The coarse mesh splits each quad along the diagonal whose ends are nearer in height.** That
  is along the contour, and it helps wherever the coarse mesh still shows.

## Alternatives

- **Smooth interpolation (bicubic) of the samples.** It overshoots at a step. It also cannot
  restore an edge the samples never held.
- **A finer generated grid.** Four times the samples for the whole patch, to fix a few hundred
  metres of bank.
- **Hiding the coarse mesh from rays inside the near field.** Rays cannot select geometry by
  distance without a candidate loop, which costs every ray.

## Consequences

- The coarse mesh sits up to a bank's height low at bank lips. It only shows past 40 m, and in the
  last level's 8 m fade band there.
- (Deleted 2026-12-14 with the other pre-replan near-field tests.) The test `a_bank_runs_straight_and_the_coarse_mesh_stays_under_it` checked three things: the
  drawn ground matches the samples to 2.1 cm, the half-height line of the steepest banks near the
  site zigzags 2 cm against the triangles' 8 cm, and the coarse mesh stays under the cut.
- Base objects are reseated on `base_height`, so the pinned base-world hash changed.

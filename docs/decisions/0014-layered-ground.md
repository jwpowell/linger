# 0014: Layered ground columns with slope relaxation (G1)

Date: 2026-12-13

## Context

PG2 asks for ground the player can dig, where the change persists and costs effort (C7, C8,
I8). The ground has to answer three questions: what lies under the surface, how a cut face stands
or slumps, and how long a cut takes a person. It must also stay deterministic (P1, P4) and cheap
when nobody touches it.

## Decision

- **Columns on 2 cm cells.** Each touched cell holds a column of layers (material, thickness,
  moisture) over a datum 1.2 m below the generated surface. Untouched cells are never stored. They
  are generated on demand from the wash strata that W2 already places, so the base world stays a
  pure function of the seed (I1). Bed sand is dry for 15 cm and damp below it. Bars are gravel
  over sand. The fan is the pavement lag over the Av silt, caliche and older beds. A bank shows the
  strata at its depth. 2 cm is the fine end of the spec's Z1 range (2 to 5 cm), so a spade's cut
  stays sharp.
- **Slumping by relaxation.** Each tick, a bounded number of sweeps (4) visits the cells near a
  change (I7). A step steeper than the top material's angle of repose sheds half of its largest
  excess to its lower neighbours, split in proportion. A cohesive material stands steeper than its
  repose angle if the whole over-steep face is within its critical height,
  H = 4c/γ · tan(45° + φ/2) (Culmann). The check covers the whole face height, not each 2 cm step.
  So damp sand holds a spade-deep wall, and dry sand runs back to about 33°.
- **Effort from work.** A cut's time is the energy to lift its mass about 0.6 m, plus the energy
  to work the material, divided by 60 W of sustained useful power. The working energy is the
  inverse of a handbook hand-excavation rate (m³/h). One spadeful of sand is 3 L and takes about
  5 s. Caliche costs over 30 times as much as sand.
- **Material values** are typical textbook figures:
  - densities 1500 to 2100 kg/m³;
  - repose angles 30° to 40°;
  - apparent cohesion from water bridges, about 1.5 kPa for damp sand;
  - silt crusts at 8 to 12 kPa;
  - cemented caliche at hundreds of kPa;
  - hand-digging rates from 1.8 m³/h for loose sand down to 0.03 m³/h for caliche.

  They will be refined against observation when water arrives (G2).
- **Rendering.** The near-field tiles take the disturbed cells as a shared map and are rebuilt in
  place, in the same slot, so a change never fades in as a new tile. The coarse 0.5 m mesh is
  lowered under dug cells, so it never lids a hole.

## Alternatives

- A voxel volume (heightfield-free) was rejected for now. Overhangs and tunnels in loose desert
  ground are rare and short-lived, a voxel field would cost far more memory per square metre, and
  a column model can grow overhangs later as a second surface per column.
- Particle (DEM) granular simulation was rejected for the ground itself. It is accurate, but a
  spadeful has millions of grains. Particles may still come back for what the spade throws, as a
  visual effect over the relaxation result.
- A fixed slope limit with no cohesion was rejected, because damp sand standing in a vertical cut
  is one of the most recognisable things about digging in a wash (C7).

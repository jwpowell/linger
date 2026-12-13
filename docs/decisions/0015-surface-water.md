# 0015: Surface water as virtual pipes on 5 cm cells, drawn from the grid (G2)

Date: 2026-12-13

## Context

G2's done-when: rain pools in a dug hole and soaks in, a trench diverts a trickle, and a dammed
stream backs up, breaches and cuts a gully (C12, C13). Water has to act on the same edited
ground the spade changes (I4, I8). It has to replay exactly (P1), and it has to fit the frame
budget while rain falls on the whole near field (I7, B1).

## Decision

- **Shallow water by virtual pipes** (O'Brien and Hodgins 1995; Mei, Decaudin and Hu 2007), with
  implicit Manning friction (n 0.03, Chow 1959).
  - A 24 m window of 5 cm cells (480 × 480) sits around the spawn point. 5 cm is the coarse end of
    the spec's Z1 range.
  - Each cell's outflow to its four neighbours is accelerated by the water-surface drop and scaled
    so a cell never sends more than it holds. Mass is conserved to rounding (tested).
  - It steps at 30 Hz. That is stable for depths under about 0.9 m.
  - Blocks of 16 × 16 cells with no water, no wet surface and no rain are skipped.
  - The full window under rain costs 1.65 ms per step on one core.
  - Every update reads only the previous state in a fixed order, so it is deterministic.
- **Green-Ampt infiltration** by surface material. The rate is Ks (1 + ψΔθ / F), with texture
  values after Rawls, Brakensiek and Miller (1983):

  | Surface | Ks (mm/h) |
  | --- | --- |
  | Gravel | 250 |
  | Bed sand | 120 |
  | Sheetflood beds | 40 |
  | Debris-flow beds | 10 |
  | Pavement (vesicular Av crust, after Young et al. 2004) | 4 |
  | Silt | 2 |
  | Caliche | 0.2 |

  So a storm soaks into the bed sand with no runoff and sheets off the fan pavement into the wash,
  as desert washes behave. Soaked water is tracked per cell. The surface wetness it gives dries over
  about an hour once no water stands.
- **The bed follows the ground.** The bed is the dug ground where there is some, and the generated
  surface elsewhere. It is re-read wherever the ground changes, so a hole or trench changes the
  flow at once.
- **Drawn from the grid, not from a mesh.**
  - The renderer gets the grid each step: depth and wetness per cell.
  - A primary ray that meets the ground under water steps back to the water surface (depth above
    the bed). There it takes Fresnel reflection (F0 0.02) of what the mirror direction meets, plus
    the sun glint.
  - Below the surface, the bed is dimmed and veiled by suspended silt (beam attenuation 25/m, silt
    colour), lit by the same sources as the bed (I5).
  - Wet ground has half its dry albedo (Lekner and Dorf 1988).
  - Raindrop rings disturb the surface normal while it rains.
  - With no mesh there is no acceleration-structure rebuild as water moves, and shadow rays pass
    through water.

## Alternatives

- A water mesh in the ray-tracing scene was rejected for this slice. It would refract and occlude
  exactly, but the mesh and its BLAS would be rebuilt 30 times a second over up to 230,000 cells,
  for little gain on water a few centimetres deep.
- Smoothed-particle hydrodynamics was rejected. It splashes better, but conserving a pond's level
  and running a storm over a 24 m window need far more particles than the budget allows.
  Particles may come back for splashes and pouring, on top of the grid.
- GPU simulation was rejected for now. It is faster, but bit-exact replay across driver versions is
  not guaranteed (P4 applies to content).

## Still to do

- Sediment carried and dropped by the flow, so a breach cuts a gully.
- An inflow from the catchment for a running stream.
- Moving the window with the player.
- Coupling soaked water to the ground's moisture and cohesion, so wet walls hold and then slump.

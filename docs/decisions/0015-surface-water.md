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

- **Sediment rides the flow and the flow cuts the ground.**
  - Each cell carries sand and silt in suspension, as the thickness they would settle to. Loads
    move with the pipe fluxes (upwind, so they are conserved) and settle at their fall speeds
    (sand 0.05 m/s, silt 0.3 mm/s), implicitly.
  - Bed shear from Manning, τ = ρ g n² u² / d^(1/3). Above a surface's critical shear the bed
    lowers at rate × (τ/τc − 1)^1.5 (an erosion-deposition model in the manner of Hairsine and
    Rose 1992). τc from the Shields curve for sand (0.3 Pa) and gravel (6 Pa), and from flume
    tests on cohesive desert soils for the silts and crusts (1.5 to 8 Pa, Knapen et al. 2007).
    Dug or thrown ground has a third of the critical stress and three times the rate.
  - At most 2 mm a step, no deeper than a repose slope below the lowest neighbour, and never at
    the window's edge cells (they hold the base level; without that a cut runs back up the window
    without end, which the first dam test did: 8 m deep).
  - Raindrops splash fines into the film on silty ground, a I² (Meyer 1981), which is what makes
    a puddle on the pavement muddy.
  - The load is capped at 10 cm of settled thickness a cell (a hyperconcentrated flow's limit),
    and grains picked up again keep the mix they were laid with.
  - Bed creep (a diffusion of 1e-4 m²/s, none on caliche) rounds the sharp scour a pipe model
    cuts at a jet; without it the inlet dug a 47 cm pit.
  - Cut and laid ground goes to the layered ground (I8) every two seconds, for cells whose net
    change has reached 1 cm: cut off the top, laid as loose saturated sand and silt. Handing over
    gross changes or every few millimetres stalled frames on relaxation and tile rebuilds. The ground then slumps the gully walls by its own rules,
    and the water reads its bed back, keeping what it has not handed over yet.
  - The renderer's turbidity is the carried silt: beam attenuation 0.1/m plus 0.3/m per mg/L of
    suspended solids.
- **A stream down the wash.** The tail of a flood from a storm upstream enters at the most
  up-fan point of the channel's centreline inside the window, spread over the lowest cells within
  a metre and 8 cm of the lowest bed, and recedes by e every half hour. Flood water is never
  clear: it arrives carrying 4 cm of sand and 1 cm of silt a cell, so it does not scour a pit at
  the inlet, and the inlet's 7 by 7 apron does not erode. 30 L/s by the playtest key. The window is
  centred between the spawn and the channel, so it holds both.
- **Flowing water roughens.** Wavelets a few centimetres long ride the simulated current, their
  slopes growing with the speed; still water stays a mirror.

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

- Moving the window with the player.
- Coupling soaked water to the ground's moisture and cohesion, so wet walls hold and then slump.

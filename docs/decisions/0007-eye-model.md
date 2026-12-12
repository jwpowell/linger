# 0007: Human eye model (S10, R1)

Date: 2026-12-12. Status: accepted.

## Context

With the physical sky (0006) the scene spans about 120,000 lux at noon to under 0.001 lux on a
moonless night. S10 is the only stage between physical radiance and the display (I6) and must
follow the human eye: dark and light adaptation with human time constants, rod and cone blending,
colour loss and blue shift in low light, low-light noise and glare, and never brighten the scene
beyond what an adapted eye would see.

## Decision

- **Threshold matching (Ferwerda et al. 1996).** Cone and rod threshold-versus-intensity curves;
  one display gain maps the eye's current threshold, set by whichever system is more sensitive, to
  the display's threshold at half of display white (`eye.display_white_cd_m2`, 250).
  Ferwerda's original uses separate gains for cones and rods. Tried first, it made rods outshine
  cones eightfold on lamplit sand at 0.2 cd/m², so lamplight read blue-white. With one gain, a
  white surface reads the same to either system, and lamplight stays warm as it does to a person.
- **Mesopic blend by local luminance.** Rod vision (colourless, blue-shifted toward x = y = 0.25 by
  `eye.rod_tint`) is mixed in over the CIE 191 mesopic range, 0.005 to 5 cd/m², using the brighter
  of the pixel and the adaptation level, because rods saturate locally. The rod share is also scaled
  by how much rods contribute to sensitivity at the moment, so bleached rods contribute nothing.
- **Time course (after Pattanaik et al. 2000).** A fast neural level per receptor class
  (`eye.tau_light_s` 0.4 s, `eye.tau_dark_s` 2 s), plus pigment bleaching and regeneration
  (Rushton kinetics, half-bleach 10^4.3 td, cones 120 s, rods 400 s). Bleaching beyond the
  steady state for the current light raises thresholds by 3 log units per unit for cones and 20 for
  rods. This gives the classic dark adaptation curve without being fitted to it.
  Pupil diameter follows Moon and Spencer (1944).
- **Low-light noise** is photon shot noise on the rod signal, scaled by retinal illuminance
  (`eye.noise_photons_per_td`).
- **Glare** is the CIE 146 general disability glare equation (age 25) applied to every registered
  bright source visible from the eye: sun, moon, lamps. It is added in the eye, not the world, so
  probes and the darkness audit never see it. Veiling glare at the centre of view counts toward
  adaptation.
- **Dev time jumps settle the eye.** `env.time` adapts the eye to the new view at once (unless
  `settle: false`), and so does the first frame of a session. Without this, a jump from day to
  night stays black for half an hour, which is honest but useless for checks. `eye.settle` does
  the same on demand. Both are logged as `Change::EyeSettle`, so replays match.
- **Carried lamp.** A kerosene hurricane lantern, 120 lm at 1,950 K, hanging from the right hand
  (L key, `player.lamp`, logged as `Change::Lamp`).

## Consequences

- `scripts/eye_curve.py` measures the curve in real time (42 minutes, because time is never sped
  up) and checks it against Hecht, Haig and Chase (1937).
- A bare lantern flame at hand height gives real veiling glare that washes out the night sky.
  That is honest, and it raises a PG1 question about the lamp's design (hood, reflector, how it is
  carried), not about the eye.
- Without a moon, the sand at night is only just above threshold. PG1 question 2 ("can honest
  darkness stay playable?") gets a real test.

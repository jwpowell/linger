# 0006: Sky and atmosphere (W5 sky part)

Date: 2026-12-12. Status: accepted.

## Context

PG1 runs planet time from late afternoon through dusk into night at 1:1, so the sky has to be right
across eight orders of magnitude of light (about 120,000 lux at noon down to about 0.001 lux on a
moonless night) with nothing faked (I5, I6). The placeholder had a two-colour gradient sky and a
hand-picked latitude.

## Decision

- **Positions come from the save.** `env::Orbit` reads S1's astronomy and the site's direction:
  Kepler orbit for the sun, an inclined circular orbit for the moon, sidereal rotation for the stars.
  Sessions start one hour before sunset near the northern summer solstice (`Orbit::default_start`).
  Sky positions are rendering inputs, not base-world content, so library trigonometry is allowed (P4).
- **Light above the air in lux.** The sun's top-of-atmosphere illuminance from the star's luminosity
  and distance, the moon's from the sun, its albedo, size, distance and a Lambert phase law (full moon
  about 0.27 lux), 9,000 seeded stars down to magnitude 6.5 with the real magnitude distribution.
- **Atmosphere after Hillaire (2020).** Rayleigh, Mie and ozone with Earth's coefficients, a
  transmittance LUT, a multiple-scattering LUT and a per-frame sky-view LUT lit by both the sun and
  the moon, plus the distant ground beyond the patch at albedo 0.3. Airglow and unresolved
  starlight are a thin emitting shell at 90 km (`env.airglow_cd_m2`, default 2e-4 cd/m²).
  Alternatives considered: Bruneton's precomputed 4D scattering (more memory, harder to hot reload,
  no gain at our scale), Preetham/Hosek analytic skies (daytime only, no twilight or night).
- **All three LUTs are rebuilt every frame.** They cost a fraction of a millisecond and stay in step
  with hot-reloaded constants, so there is no cache to invalidate.
- **Stars are point sources** spread over a Gaussian of 0.7 pixel so they neither flicker nor alias,
  found through a 6x16x16 cube-map bucket table in the celestial frame.
- **The darkness audit** bounds pixels by the top-of-atmosphere sun and moon, the brightest sky-view
  texel (recorded by the sky pass), airglow at its horizon peak, starlight, and every lamp.

## Consequences

- Probes now report sun, sky, lamps and moon separately; total is their sum.
- The grain metric now sees pixels whose sky samples were all blocked (lit only by starlight), so
  its shadow rms is much higher than before. That is real sampling noise; R2's denoiser addresses it.
- The eye model (S10, R1) has to cope with the real dynamic range: a jump from day to night now goes
  to near-black until the eye adapts.

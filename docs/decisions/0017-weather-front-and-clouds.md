# 0017: A weather front as a moving profile, its cloud deck marched per pixel (W5)

Date: 2026-12-13. Status: accepted.

## Context

W5 asks for weather that arrives from somewhere: a front seen on the upwind horizon well before
it reaches the player, then wind, rain and clearing in order. Until now rain and cloud cover were
numbers that switched on in place; nothing was drawn in the sky and the ground stayed sunlit.
Light must come only from the sun and moon (I5, I6), the clock never slows (I7), and only the
weather system changes the weather (I8). The frame budget is already mostly spent on the near field.

## Decision

- **A front is four numbers**: when it was set, how far upwind it was, the bearing it comes from
  and its speed (`weather::Front`, logged as a dev change so replays match). Everything else follows from one
  distance, `s`: the front line's distance upwind of a point. A single profile of `s` gives cover,
  cloud base and top, rain rate, gust and the wind shift (`weather::profile`). The shader has a copy
  of that profile (`clouds.glsl front_profile`, kept in step by hand), so the line on the horizon is
  the one that arrives at the site.
  - Ahead of the line: a broken sky that thickens and lowers, with gaps so the line can be seen.
    At about 2 km, a low shelf and the gust; at the line, towers to about 10 km; then 30 mm/h of
    rain under the line, a light tail, and clearing 10 to 30 km behind.
- **The deck is a slab of extinction 25/km** (about 150 m visibility inside stratiform cloud) whose
  horizontal cover is noise thresholded by the profile's cover. Its texture drifts with the front.
- **Light in the cloud**:
  - single scattering of the sun and moon, with a two-lobe Henyey-Greenstein phase;
  - multiple scattering as four octaves of shallower extinction and softer phase (Wrenninge
    2013);
  - plus the two-stream diffuse transmission 1 / (1 + 0.75 (1 − g) τ) for the depths where the
    octaves die out. Without that term the base of a thick deck went black and the air in front of
    it showed as clear blue sky.
  - The air under the deck is in its shadow, so its glow is dimmed by the same transmission.
- **Two places draw the deck.**
  - The sky-view LUT (256×128) marches cloud and rain with the air. Surfaces are lit from that
    LUT, so sky light under overcast is grey and dim. The LUT also stores the same view without
    the deck, in rows 128 to 255.
  - Sky pixels march the slab themselves, 40 steps jittered each frame, and composite over the
    clear-air rows. The LUT is too coarse for cloud edges: at 1.4° a texel, cloud cells became
    haze. Measured cost: 59.3 to 59.9 fps in the storm scenario at 1080p, with no frame over 50 ms.
- **What the deck hides:** the sun and moon discs, the stars, and their veiling glare in the eye
  model are multiplied by the deck's transmittance. Direct light on surfaces is multiplied by
  `cloud_shadow`, the transmittance toward the light from that surface point.
- **Rain haze**: extinction 0.25 R^0.63 /km for rain rate R in mm/h (Atlas 1953, visible). It
  dims terrain and sky beyond the eye toward the light low on the horizon, through at most 15 km
  of rain under the base.

## Alternatives

- **Per-pixel clouds only, no LUT term.** Surfaces would then be lit by a clear sky under
  overcast. Rejected.
- **A volumetric cloud texture (3D noise baked to a grid) like production cloud renderers.** It
  gives finer and faster detail, but needs new images, uploads and the determinism story for baked
  content. Deferred until stratiform decks are judged against photos at a playtest.
- **A weather state machine (clear, cloudy, raining).** Rejected: it switches in place, which is
  what W5 exists to remove.

## Consequences

- The CPU's `sun_lux` still uses a rough cover factor. The shaders do the real shadowing.
- No lightning, no rain streaks or splashes near the eye, no wet darkening driven by the front
  beyond what the water model's rain already does. Those are later slices.
- The profile lives in two places, Rust and GLSL. The Rust tests pin its shape. A change to one
  must change the other.

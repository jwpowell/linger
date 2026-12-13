# 0011: A basic horizon for PG1 (first slice of R4)

Date: 2026-12-13. Status: accepted.

## Context

C1 ranked "no distance" as the second gap: the ground ended in a flat edge at 128 m under an
empty sky, while every reference photo has terrain to the horizon. R4 (far field and atmosphere)
belongs to PG3, but a frame with no horizon cannot pass a whole-frame blind test, so a first slice
moves forward. Streaming (W3) and approach checks (C3) stay in R4.

## Decisions

**Two static rings from the same cascade.** `mesh::far` samples the planet at 50 m out to 6 km and
at 400 m out to 51 km, curvature included (patch heights are in the site's local frame). Each ring
sits slightly under the one inside it where they overlap, and leaves out the quads the inner one
fully covers, so the finer surface is the one a ray meets. It is ray traced like the rest of the
scene, so it casts and receives shadows and bounce light with no special case. Rejected: a
horizon billboard or skybox (fake light and fake parallax, against I5 and C3), and streaming tiles
now (W3's job; a static 51 km ring costs about 0.5 ms of GPU time).

**Aerial perspective from the sky model.** `aerial()` in `sky.glsl` integrates the same Rayleigh,
Mie and ozone medium as the sky-view LUT along the view ray, cut at the surface: eight steps for
long paths, one for short. Distant terrain then fades into the sky behind it by the same physics.
Rejected: a froxel LUT (Hillaire 2020); worth it when the per-pixel march shows up in the timings,
which it does not yet.

**Far albedo from slope and distance.** The far rings have no surface map until W3, so colour
comes from slope (bare rock from about 8 degrees, fully from 22) and from distance. Near the patch,
shrubs are real geometry, so the fan starts at the patch's own ground colour; by 1 km it reaches
the distant shrub-covered value read off the photos (o13: distant fan at about 0.68 of the near
ground's linear level, and warmer).

**Valleys cut in proportion to slope (generator v5).** The cascade's relief below 1 km was smooth
noise, so distant hills read as dunes. Levels 7 to 13 (about 600 m to 10 m cells) now add V-shaped
valleys running downhill, one per parent cell, with relief 0.4 times the drop across that width,
after Phacelle noise (Runevision 2025): stripes oriented by the parent's downhill direction,
blended as phasors so neighbours never cancel. Each level cuts the walls the last one made, which
branches them. Stream power grows with slope, so fans stay smooth and hillsides are dissected. The
four children still average to their parent exactly (I3, I4), and windows still agree (the parent
window has one more ring). `det::cos_turn` gives the cosine from exactly rounded operations (P4).
The steepest 1% of slopes within 10 km went from 20% to 26%.

Tried and reverted: an average-preserving refinement rule in place of B-spline subdivision plus a
per-block correction. Block steps in the terrain decay more slowly under it, not faster.

## Results and open gaps

Quick verify: GPU p99 13.9 ms, 0 darkness violations, shimmer p95 0.011 at dusk, replay exact.

Against the photos the horizon now has terrain, haze and roughly the right height (2 to 4 degrees,
as in o13), but the ranges are rolling hills, not crisp, steep, gullied mountains. Real desert
ranges have slopes of 50 to 70%; the cascade's relief comes from roughness-scaled noise on 78 km
global cells, with no mountain-building structure at 1 to 20 km. That is generator work for R4
and W3, to be weighed before PG3.

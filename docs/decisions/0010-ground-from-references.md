# 0010: Ground matched to reference photographs

Date: 2026-12-13. Status: accepted.

## Context

The first C1 blind test (docs/references/desert-wash.md) put the game next to nine photographs of
Mojave washes and desert pavement, and a judge picked the photo every time. Ranked gaps: plants,
horizon, ground material, plant spread, sky. Plants are deferred (product call), so the ground came
first. Side by side with the photos the ground had four problems: flat contrast, one grey colour
for every stone, round blob stones, and texture that stopped at 6 m with a smooth mesh beyond.

## Decisions

**Display the adapted level at middle grey.** Radiance already had the right contrast (sunlit
stone to silt about 4 to 5x), but `eye.glsl` mapped the adapted level to half of display white,
which put sunlit ground in the curve's shoulder: it showed 1.7x. A photograph exposes the scene's
average at about 18% grey, so the eye now does too (`tvi_cone(white * 0.18)`). Display levels of
sunlit ground then matched the photos within a few percent (game about [0.33, 0.23, 0.15] linear
against [0.31, 0.25, 0.17] in o13). Rejected: a contrast curve on top of ACES (a look, not a
physical change, and it would also act in shade, where the photos show no such lift).

**Per-stone colour drawn from the photos.** Each clast takes a colour from a palette sampled from
the reference photos (pavement: varnished dark, grey, light grey, brown varnish, light, pink; bars:
pink, tan, grey, basalt, white), with per-stone lightness 0.8 to 1.25 and a warm/cool tint. The
matrix between stones varies per vertex, with a few dark grains. Colour is packed per vertex in
`pos.w` (sqrt-coded 8-bit RGB, negative to mark it), so the ground needs no texture and no material
table growth. Rejected: a texture atlas (would need a UV parameterisation of procedural tiles and
would blur under the 5 mm grid anyway).

**Angular stones in several sizes.** `planet::micro::clasts` now packs three populations per surface
(pavement 8, 3.5 and 1.5 cm; bars coarser), with outlines from a turned, bent and stretched
hexagon instead of a circle, and a flattened dome. Pavement stones now stand up to about 1.5 cm
proud, as in the pavement photo, so the relief test bound moved from 1.0 to 1.6 cm. This is a
design change to match the reference, not a loosened test. Generator version 4.

**Sharp stone outlines from an edge field.** At 5 mm a vertex colour blurs a 1 cm stone's edge
across two triangles. Each vertex also stores its signed distance to the nearest clast outline (in
`nrm.w`); where the corners of a triangle disagree in sign, `trace_surface` interpolates the
distance and takes the colour of the side the hit lands on. Outlines stay sharp at any zoom for one
float per vertex.

**Three tile levels.** 5 mm out to 6 m, 2 cm out to 16 m, 8 cm out to 40 m, all on the same 2 m
tile keys; the finest ready tile per key is drawn, so a coarser tile fills in while a finer one is
built. The per-frame upload budget is in vertices (161k), which keeps the walk-in cost flat. Levels
beyond 40 m are the horizon work. The coarse levels darken their colour by `MICRO_SHADOW` = 0.87,
the self-shadowing the 5 mm relief shows at 10:00 that a coarser mesh cannot cast, so there is no
brightness step at a ring edge.

## Results

Quick verify on the change: GPU p99 13.4 ms at noon, 0 darkness violations, replay exact. Dusk
shimmer p95 rose from about 0.003 to 0.018 against a 0.02 gate: higher-contrast stones in low
light. Watched; if it crosses, the publish filter's edge stop is the first lever.

Open gaps against the photos: stones a little light and grey, little texture inside a stone, and
the wash sand is a smooth patch.

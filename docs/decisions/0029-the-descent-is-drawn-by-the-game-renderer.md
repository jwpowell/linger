# 0029 The descent is drawn by the game renderer, from the map's tiles

Date: 2026-12-19. Status: accepted (Claude). Serves M2, `docs/Linger.md`: "Fly from orbit to the ground in 3D".

## The choice

The planet in 3D could be drawn three ways.

- A. A ray march over the map's height atlas in one compute shader, as the map's relief shading already does.
  Least new code. Rejected: a grazing ray near the ground needs hundreds of steps, positions need more than single
  precision in the shader, and shadows would be a second path beside the ray-traced one the ground game uses.
- B. A separate lean program beside the map and the walking game. Rejected: it would copy the live link, probes,
  captures, session log and replay, which the descent's own done-when lines are measured with.
- C. Meshes of the map's tiles inside the existing game renderer (hardware ray tracing, physical light, the eye
  model, probes, replay). Chosen. The sky, the sun's shadows and the measuring tools are the ones M3 will stand in.

## How it is built

- `globe.rs`: a tile (`planet::tile`, decision 0021) becomes a 130 x 130 grid of vertices over its cell centres,
  one ring into its neighbours, plus a skirt. Tiles split where their cells pass `K_PX` (3) pixels at their nearest
  point; the parent is drawn until all four children are in, then the two cross-fade over 16 frames through the
  renderer's ray masks. Tiles are asked for by where the player will be in half a second, taken in a fixed number
  of frames after they are asked for, in the order asked (deterministic, as the near field's are).
- Rays meet a mesh over every vertex, or every second, fourth or eighth: the coarsest within half a pixel of the
  tile's own samples while the tile is drawn. What a ray hits is shaded from the whole grid, so the light keeps the
  tile's detail whatever its mesh. Measured over mountains from 300 km: 546 tiles in 174 MB of structures, against
  2 GB with every tile at full detail.
- `flight.rs`: the player's position is planet-centred in f64, with a tangent frame carried along (no special
  place at the poles). Each frame is rendered in the local frame at the player (x east, y up, z south), so the
  shaders' sky keeps its "up is +y" everywhere. Speed is at most the altitude per second, eased over 0.25 s.
- Shaders: rays reach across the planet in the planet view; the sun's light is reckoned at each surface point (the
  terminator); the sky is marched per pixel from high up and from space; far ground is lit by a sky as bright as
  its own sun makes it (`sky_irradiance.comp`); a ray leaves a tile half a cell off it, clear of an overlapping
  neighbour; the air's light is reckoned to the ground's own height, not to a coarse facet.

## What it costs, and what is left open

- Tiles are chosen all around the player, not only in view: turning the head must not show coarse ground. At
  2560 x 1440 that is about 1200 tiles on the ground. 2560 slots hold 1.4 GB of vertices; packing the shading
  grid (normal and height in 8 bytes) apart from the positions would cut that by more than half if it matters.
- The eye adapts to the centre of view in the planet game (`adapt.comp`), else the black of space sets the level
  and the planet washes out. The walking game's adaptation is unchanged.
- The sea is drawn level at height 0 and can be stood on. Water is not part of this milestone.
- Nothing here rules out arches or caves later: tiles are ordinary triangle meshes in a ray-traced scene.

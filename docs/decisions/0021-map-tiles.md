# 0021 Map tiles: a quadtree over the cube, built on demand and drawn from the finest one present

Date: 2026-12-14. Status: accepted.

Serves the M1 done-when line: "A tile is on screen within 100 ms of being asked for, and the view never shows a
hole (the parent is shown until the child arrives). Regenerating the planet takes under 5 s."

## Decision

- **Tile = 128 x 128 cells of one face at one level** (`planet::tile`), plus a 2-cell border of the neighbours'
  cells, across face edges where it touches one. 128 is `cube::BASE`, so level 0 is one tile per face and every
  tile has exactly four children: a quadtree over the cube, addressed by (face, level, x, y). A tile is
  `cascade::window` over its cells, so its content depends only on the seed and the address (I1).
- **Built on worker threads, cached on the GPU.** Threads only decide when a tile is built, never what it holds.
  2,048 atlas slots (143 MB of f32 heights relative to a per-tile base), least recently used out, roots pinned.
- **Every pixel picks its own level and falls back up the tree.** The shader (`shaders/map.comp`) works in
  doubles (a 1 cm cell is 1.6e-9 of the radius), finds the level whose cells are about one pixel, and walks up to
  the finest resident ancestor through a hash table. The six roots are built before the first frame, so there is
  always an ancestor: no holes by construction, and a per-frame pixel count checks it.
- **Orthographic view about a centre direction**, with screen axes carried along by every pan. The whole planet is
  a globe; zoomed in it is a map with no special place, poles and face corners included.
- **Prefetch behind what is wanted:** a 256 px margin for panning and, while zooming in, the view at half a level
  closer. Wanted tiles always go first, coarsest and most central first.
- The map is a mode of the `linger` binary (`--map`), not a view inside the game: it shares the Vulkan context,
  shader compiler and live link but none of the game's world state, so nothing in it goes through the session log.

## Why

- A fixed quadtree makes "the parent is shown until the child arrives" a lookup rather than a policy, and it is
  the same addressing M2's descent will stream.
- Per-pixel level choice keeps cells near one pixel everywhere, including near face corners, where cells are a
  third smaller than at the centre.
- Rebuilding a tile's ancestor chain costs about a third more than the tile itself; caching parents would save
  that but complicates crossing face edges. Not worth it at the measured latencies.

## Measured (2026-12-14, RX 9070 XT, 9950X3D, 30 workers, 2560x1440)

- Tile build: 0.1 ms (level 0), 1.2 ms (levels 1 to 6), 2.4 to 3.0 ms (gully levels 7 to 13, down from 10 to
  14 ms after computing each cell's gully once), 1.3 ms (levels 14 to 21).
- See `scripts/map_check.sh` and STATUS.md for latency, hole and regeneration numbers.

## Ruled out

- **Asking for tiles per frame without prefetch.** Crossing a level during a zoom asks for a whole screen at once
  (100 to 450 tiles); the flight's worst tile took 122 ms.
- **Single-precision positions with a per-tile affine map.** Works zoomed in but not across face edges or at
  globe scale; doubles in the shader are simpler and fast enough on the reference GPU.
- **An unfolded cube or equirectangular map.** Both tear or stretch somewhere; the promise is about the sphere.

# Linger

Linger is a procedurally generated, true-size planet that a player explores. It is the first planet of what
could become a generated universe.

## The promise

**The ground you land on is the ground you saw from orbit.**

A mountain range seen from space is the same range when you stand at its foot. A river seen on the map is in the
same place, flowing the same way, when you walk its bank. Nothing pops in, and nothing is swapped for something
else as you get closer.

Everything else in this doc either serves that promise or waits behind it.

## How the promise is kept

One rule: **every level of detail is a refinement of the level above it and may never contradict it.**

- The planet is generated once per seed at coarse scale (about 78 km cells): plates, uplift, climate, drainage,
  erosion, biomes.
- Each finer level halves the cell size and adds only what the coarser level could not show. Averaged back up, a
  finer level gives exactly its parent.
- The orbital view, the map and the ground under the player's feet all read the same data at different levels.
- Features that span scales are decided at the coarsest level that can see them, and only sharpened below. A river
  is placed when its catchment is visible. Finer levels cut its channel; they do not move it or invent a new one.
- Detail comes from processes (uplift, flowing water, slope failure, wind, ice), not from noise alone. Where noise
  is used, a process sets where it goes and how strong it is.

## Goals

1. One Earth-size planet (radius 6,371 km), deterministic from a seed, generated on demand from 78 km cells down
   to about 1 m, anywhere on the surface.
2. Continuous descent from orbit to standing on the ground, with no visible pop or swap.
3. A sense of place at eye level: landforms, drainage and scattered material that read as the result of natural
   forces. A field of stones is the fingerprint of a flood, a rock slide or a glacier, never an even scatter.
4. Rendering that is honest about shape. The default is a plain clay look that respects realism without chasing
   photo-realism (a less cartoonish Mars First Logistics).
5. A technical showcase for procedural planets.

## Non-goals

- The player shaping the world. No digging, building or terraforming. Footprints and similar small, contained
  marks are allowed.
- Survival, health, damage or stamina.
- Combat.
- Multiplayer (not ruled out later).
- Explanations of any kind. The player never sees labels, tints or readouts saying what a landform is or why it
  is there. The world only has to look as if it had a reason, so the player can imagine the river cutting its own
  valley. Views of the generator's data (plates, rainfall, catchments) are development tools, not part of the game.

## Player objective

Explore. Other objectives may come later.

## Milestones

Each one ends in a playtest. The numbers are proposals and are open to change.

### M1: Map

A 2D map of the whole planet that zooms from planet scale to 10 m. It is a development tool for building and
judging the generator. If the game later has a player's map, it shows only what an eye would see from above.

**Success looks like:** The developer starts the application and sees a map of the planet. They can zoom smoothly
from the whole planet to a 10 m by 10 m view and pan at any zoom, and the generator keeps up. They can switch the
layer shown: relief, plates and uplift, temperature, rainfall, rivers and catchments, biomes. They can enter a
new seed or change generation parameters and regenerate. At every zoom the map looks like a map of a real place.

**Done when:**

- Any layer at any level, averaged up one level, equals its parent (elevation exactly; other layers within a
  stated tolerance). This is the promise as a test.
- A river traced at planet scale is the same river at 10 m: same course, same direction, never uphill.
- While panning or zooming, a tile is on screen within 100 ms of being asked for. After a jump to a new place, the
  view shows the right ground at once at a coarser level and is sharp within 1 s; jumps between places seen from
  high altitude show no visible delay. The view never shows a hole (the parent is shown until the child arrives).
  Regenerating the planet takes under 5 s.
- The same seed gives the same planet bit for bit on two identical machines, or one machine at different times,
  whatever order tiles were asked for.
- Tiles work everywhere, including across the edges of the cube faces.
- Mountain fronts are as steep as real ones (50 to 70% slopes where ranges are young), and slope and drainage
  statistics of a generated region sit within the range of real elevation data for the same kind of terrain.
  Jeremy, cfa42a6a#q1, 2026-12-19: one more design step for this line (ridge lines shared by both sides of a
  divide, decision 0027). If its first picture still shows grid lines, stop and bring him a choice about relaxing
  the line. He agreed reluctantly: he feels this requirement is getting too far into the weeds and may be
  over-optimised. Visible grid lines are never acceptable; they fail the most basic look.
- Jeremy pans around for ten minutes and does not find a place that looks like noise.

### M2: Descent

Fly from orbit to the ground in 3D.

**Success looks like:** The player picks a point on the map, or starts in orbit with the whole planet in view.
They fly down. The planet becomes a horizon, the horizon becomes ranges and basins, and they land and walk. The
look is clay with sun, sky and shadows. Nothing they saw on the way down changes shape or place.

**Done when:**

- During a scripted descent from orbit to eye height, no drawn tile is more than one pixel away from its finest
  version, and the measured image change between detail levels stays under the threshold the engine already uses.
- 60 frames a second with no frame over 50 ms for the whole descent.
- Flight speed is limited by height above ground (proposed: no faster than your own altitude per second), and
  that limit is enough for the generator to keep up.
- The terrain matches the map: the same point shows the same relief and rivers in both.
- Terrain is a heightfield down to 1 m. Arches, overhangs and caves are not in this milestone, and nothing in it
  may rule them out.

### M3: Stand there

One kind of region made believable at eye level: desert basin and range.

**Success looks like:** The player lands in a desert basin. They see the mountain front, a wash running out of it,
the fan it built and the stones it carried. Rocks, sand and shrubs sit where water, slope and wind would have put
them. They walk for an hour and it holds together at every distance.

**Done when:**

- Ground detail continues from 1 m down to 1 cm near the player under the same rule as every level above.
- Stones, sand and plants show a spread of sizes and uneven cover that follow the landform. Even spreads and
  single size classes count as failures.
- A blind judge comparing clay renders of our ground with clay-shaded scans of real ground cannot pick the real
  one more than 60% of the time.
- Jeremy plays it and says it feels like a place.
- Dry regions keep some closed basins that drain nowhere, with dry lake beds at their low points, as in Death
  Valley and the Great Basin. Until M3 the generator drains every hollow, and M1's "almost no hollows" target
  stands (Jeremy, 3f349b67#q1, 2026-12-19).

### Later, in no fixed order

- More region types: coast, forest, alpine, ice, rivers that run all year.
- Weather and water that move: storms that arrive from a distance, rain that pools and runs, fog, wind in plants.
- Arches, overhangs and caves.
- A realistic renderer behind a toggle.
- More planets and travel between them.
- A web workbench for development tools: plant editor, sound editor, performance and engine dashboards, a live
  map of the running game, playtest notes with annotated images.

## Where it could end up

Not requirements. Listed so that choices do not rule them out by accident.

- A generated universe with space flight and new worlds to visit.
- A base jumping simulation.
- A walking simulator in which a mystery, perhaps archaeological, is slowly uncovered.
- A world generator toolset instead of a game.
- A robotics simulation playground.
- A shared world where players leave messages for each other but never meet.

## What carries over from the repo

| Kept as the base | Kept for later | Shelved |
| --- | --- | --- |
| `planet` crate: cube-sphere addressing, global pass, refinement cascade with exact parent averages, bit-exact determinism | Wash, fan and stone generators, shrubs (M3) | Spade and layered-ground digging |
| Session log and replay, live link, `lingerctl`, measurement probes, verify harness | Weather front, surface water, wind, sound (Later) | Lifting and carrying stones |
| Sky, sun, moon, stars, atmosphere | Eye model, bounce light, 5 mm ground tiles (realistic renderer) | |
| Playtest process and tags | Footprints | |

What the generator does not do yet, and M1 has to add:

- It refines one window around one chosen site. M1 needs any tile, anywhere, across face edges.
- Between 78 km and about 600 m it adds fractal detail and slope-following gullies. Ranges come out as rolling
  hills. This is the band where mountain building and river networks have to become real processes.
- Only elevation is held to its parent. Rivers, climate and biomes need the same rule.

## Decisions

Settled with Jeremy on 2026-12-13.

1. Terrain is a heightfield through M3. Arches, overhangs and caves come later.
2. M3 takes one region type, desert basin and range, to full depth. The rest of the planet stays at map quality
   until then.
3. This doc replaces the earlier requirements, architecture and POC plan docs as the statement of what Linger is.
   Their engineering rules (determinism, one clock, light in physical units, the session log) still apply and are
   listed in `CLAUDE.md`.

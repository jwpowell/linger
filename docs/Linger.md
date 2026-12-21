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

One rule: **every level of detail is a refinement of the level above it and may never visibly contradict it.**

Visibly means what a player could see. Drawn at the size at which the coarser level is shown, the finer level
differs from it by less than a pixel. A river stays in the valley the coarser level showed and flows the same way.
The rule is a tolerance, not an equality (Jeremy, 2026-12-19, decision 0028).

What stays fixed:

- The orbital view, the map and the ground under the player's feet all read the same data at different levels.
- Features that span scales are decided at the coarsest level that can see them, and only sharpened below. A river
  is placed when its catchment is visible. Finer levels cut its channel; they do not move it out of its valley or
  invent a new one. Where a ridge runs between two valleys is detail the finer levels add.
- Detail comes from processes (uplift, flowing water, slope failure, wind, ice), not from noise alone. Where noise
  is used, a process sets where it goes and how strong it is.

How the generator meets the rule is a design, and it is Claude's to change by decision record
(`docs/decisions/`). The design today:

- The planet is generated once per seed at coarse scale (about 78 km cells): plates, uplift, climate, drainage,
  erosion, biomes.
- Each finer level halves the cell size and adds only what the coarser level could not show. Averaged back up, a
  finer level gives exactly its parent, and a cell's water stays inside the cell until it leaves by one exit.
  Both are stricter than the rule needs.

## Goals

1. One Earth-size planet (radius 6,371 km), deterministic from a seed, detailed on demand down to about 1 m,
   anywhere on the surface.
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
new seed or change generation parameters and regenerate. At every zoom the map looks like a map of a real place
(for mountain ranges, from M2.5 on).

**Done when:**

- Any layer at any level, averaged up one level, differs from its parent by less than a pixel at the size the
  parent is drawn. This is the promise as a test. (Met more strictly today: elevation exactly, other layers
  within a stated tolerance.)
- A river traced at planet scale is the same river at 10 m: inside the same valley, same direction, never uphill.
- While panning or zooming, a tile is on screen within 100 ms of being asked for. After a jump to a new place, the
  view shows the right ground at once at a coarser level and is sharp within 1 s; jumps between places seen from
  high altitude show no visible delay. The view never shows a hole (the parent is shown until the child arrives).
  Regenerating the planet takes under 5 s.
- The same seed gives the same planet bit for bit on two identical machines, or one machine at different times,
  whatever order tiles were asked for.
- Tiles work everywhere, including across the edges of the cube faces.
- It closes with a playtest of the map as it is. Ranges are soft rolling hills at this point; making them read
  as real land is M2.5.

The mountains line and "Jeremy pans around for ten minutes" left M1 on 2026-12-19 (decision 0028): the first
became rungs in M2.5 with its statistics in M3, the second moved to M2.5.

### M2: Descent

Fly from orbit to the ground in 3D.

Flown on the terrain as it stands at the end of M1. Ranges are still soft hills; the descent is what M2.5 will
be judged in.

**Success looks like:** The player picks a point on the map, or starts in orbit with the whole planet in view.
They fly down. The planet becomes a horizon, the horizon becomes ranges and basins, and they land and walk. The
look is clay with sun, sky and shadows. Nothing they saw on the way down changes shape or place.

**Done when:**

- During a scripted descent from orbit to eye height, no drawn tile is more than one pixel away from its finest
  version, and the measured image change between detail levels stays under the threshold the engine already uses.
- 60 frames a second with no frame over 50 ms for the whole descent.
- Flight speed is limited by height above ground: no faster than your own altitude per second (Jeremy,
  2026-12-19, report b57e6cc0#q1: orbit to the ground in about 16 s), and that limit is enough for the generator
  to keep up.
- The terrain matches the map: the same point shows the same relief and rivers in both.
- Terrain is a heightfield down to 1.2 m cells, the detail level nearest 1 m (Jeremy, 2026-12-19, b57e6cc0#q3).
  Arches, overhangs and caves are not in this milestone, and nothing in it may rule them out.
- The sea is a level surface the player can land and walk on; water is not in this milestone (Jeremy,
  2026-12-19, b57e6cc0#q2).

### M2.5: Ranges

Mountain ranges and river valleys that read as real land, on the map and from the air. It comes after M2 so that
it is judged in the descent as well as on the map, and so that its speed budget is the one flight needs.

**Success looks like:** Jeremy looks at the map, then flies down over a range. Valleys join into rivers that reach
the sea. Ridges run between them. A range has a crest and a front where it meets the lowland. Nothing is square.

**Done when**, in this order. Each rung is merged and shown to Jeremy on the map and in a descent before the next
one starts:

1. No grid. No straight line, square or block edge shows in the relief at any zoom or altitude. Visible grid
   lines are never acceptable, at this rung or any later one.
2. Water makes sense. Valleys join and lead downhill to the sea, and there are no fields of closed hollows.
   (Closed desert basins arrive in M3.) Valleys come from a real erosion pass on a finer starting grid (about
   10 km cells), not from cuts inside each level's detail; closed hollows at about the real share (1 to 2 % of
   land), not none (Jeremy, 2026-12-19, 6183b601#q1).
3. Ranges read as ranges: crest lines, valleys between them, and a front where a range meets lowland.
4. Mountains up close. Flying low, and at the map's closest zoom, a range looks as steep as it did from orbit.
5. Jeremy pans the map for ten minutes and flies three descents and does not find a place that looks like noise.

Held throughout:

- The promise rule: M1's and M2's tests keep passing, in their tolerance form.
- Jeremy's eye is the bar. Statistics against real elevation data are Claude's guard rails here, not a done-when
  line.
- M1's time budgets (regenerate under 5 s, sharp within 1 s of a jump) may be traded for better ranges. Claude
  states the trade in plain terms and Jeremy decides.
  Traded so far: the slowest map tile 108 ms against M1's 100 ms line (Jeremy, 2026-12-19, 6da4a07b#q2).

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
- The mountain front of this region is as steep as real ones (50 to 70% slopes where the range is young), and the
  region's slope and drainage statistics sit within the range of real elevation data for desert basin and range.
  (From M1, 2026-12-19: the statistics bar applies to the one region taken to full depth, not to the planet.)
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

What the generator does not do yet (M2.5): between 78 km and about 600 m it adds fractal detail and
slope-following gullies, so ranges come out as rolling hills. This is the band where mountain building and river
networks have to become real processes. What M1 added: any tile anywhere, across face edges, and every layer held
to its parent.

## Decisions

Settled with Jeremy on 2026-12-13.

1. Terrain is a heightfield through M3. Arches, overhangs and caves come later.
2. M3 takes one region type, desert basin and range, to full depth. The rest of the planet stays at map quality
   until then.
3. This doc replaces the earlier requirements, architecture and POC plan docs as the statement of what Linger is.
   Their engineering rules (determinism, one clock, light in physical units, the session log) still apply and are
   listed in `CLAUDE.md`.

Settled with Jeremy on 2026-12-19, after a project review (decision 0028; this answers report question
58457b7c#q1).

4. The promise rule is a tolerance: a finer level may not visibly contradict a coarser one. Exact averages and
   strictly nested drainage are the design of the day, not requirements.
5. M1 closes as the tool it is, with a playtest of the map. M2 comes next on today's terrain. Mountains are their
   own milestone, M2.5, with rungs Jeremy can see. Statistics against real data move to M3, for one region.
6. A done-when line is not written as "indistinguishable from real data" for the whole planet again. It is
   written as rungs, the plainest visible fault first.

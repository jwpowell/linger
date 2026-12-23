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
- Land that depends on far-away land comes from processes. A valley exists because of the whole catchment above
  it, so ranges and drainage are solved (uplift against flowing water), not imitated tile by tile. Below about
  1 km, cheap local rules that follow the solved land are enough; they need not be real processes.

How the generator meets the rule is a design, and it is Claude's to change. The design as of 2026-12-22:

- **The planet is baked once per seed and kept on disk.** Plates, uplift, climate, then one erosion solve over
  the whole planet, as fine as a bake of a minute or two allows. Coarser levels are averages of that one dataset,
  so they cannot contradict it.
- **A region taken to full depth gets its own finer solve**, started from the baked planet and baked when first
  needed (M3's desert region is the first). It is the planet's solve carried on level by level to about 10 m cells,
  with what 1.2 km cells never meet: hillsides that stand on their channels at the slope rock holds. Each level is
  solved in a window half as wide as the one above it, about one centre (a nest), so the land either side of any
  window's edge differs by one octave of detail and no window shows as a patch. Each window's ground fades into the
  land around it over a tenth of its width.
- **Basin and range is decided in the bake**, where orbit can see it. In some provinces (dry land is likelier to
  be one) the crust is broken into long blocks some 30 km apart: the ones that rise are ranges, the ones that sink
  are basin floors, which are sediment and stand on their washes as smooth aprons. A hollow of the crust that is
  deep and dry keeps a dry lake bed at its lowest ground: a level bed that drains nowhere, which everything
  around it is graded to as other land is graded to the sea. The region's nest sharpens all of it.
- **The foot of a range is laid on the solved ground**, not solved: a cone for every canyon, sized by the range
  ground that feeds it, with its top up the canyon where the canyon's floor is as high as the cone, and washes
  cut where water runs on the alluvium. In the bake for the cones its cells can hold, and again at each level of
  the region. In the region a range's rock also stands less steeply toward its foot, so spurs come down to the
  floor as noses.
- **Below what the solves reach, detail is added on demand** by local rules, each level adding only what the
  level above could not show.

## Goals

1. One Earth-size planet (radius 6,371 km) from a seed: the same seed on the same build gives the same planet.
   Baked once, then detailed down to about 1 m anywhere on the surface. (If baking an Earth-size planet proves
   too heavy, a smaller planet is the fallback, and that is Jeremy's call.)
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

The numbers are proposals and are open to change. Nothing waits on a playtest: Claude says when there is
something worth looking at, Jeremy looks when he feels like it, and the work goes on meanwhile.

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
- On a baked planet, panning and zooming feel smooth, and the view never shows a hole (the parent is shown until
  the child arrives). A new seed bakes in a minute or two and is then kept on disk. (Changed 2026-12-22: the old
  lines were a tile from nothing within 100 ms and the planet regenerated in under 5 s. They are gone.)
- The same seed on the same build gives the same baked planet. Tiles built in any order agree to within a
  millimetre. (Changed 2026-12-22: was bit for bit.)
- Tiles work everywhere, including across the edges of the cube faces.
- It closed with a playtest of the map as it was. Ranges are soft rolling hills at this point; making them read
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

**Done when**, in this order:

1. No grid. No straight line, square or block edge shows in the relief at any zoom or altitude. (Done.)
2. Water makes sense. Valleys join and lead downhill to the sea, and there are no fields of closed hollows.
   (Done. Closed desert basins arrive in M3.)
3. Ranges read as ranges: crest lines, valleys between them, and a front where a range meets lowland. This now
   comes from the baked erosion solve reaching fine enough cells (about 1 km) that a 90 km view shows a valley
   network, not from valleys imitated tile by tile.

That is the whole bar for the planet at large. Changed 2026-12-22: "mountains up close" moved into M3, for its
one region; "Jeremy pans for ten minutes and finds nothing that looks like noise" is dropped, because a bar on
every place of a whole planet has no end.

Held throughout:

- The promise rule, in its tolerance form.
- Jeremy's eye is the bar. Statistics against real elevation data are guard rails, not done-when lines.

### M3: Stand there

One kind of region made believable at eye level: desert basin and range.

**Success looks like:** The player lands in a desert basin. They see the mountain front, a wash running out of it,
the fan it built and the stones it carried. Rocks, sand and shrubs sit where water, slope and wind would have put
them. They walk for an hour and it holds together at every distance.

**Done when:**

- The region has its own erosion solve, finer than the planet's (about 30 m cells), started from the baked planet
  and agreeing with it under the promise rule.
- Mountains up close: flying low over the region's range, it looks as steep as it did from orbit.
- Ground detail continues from 1 m down to 1 cm near the player under the same rule as every level above.
- Stones, sand and plants show a spread of sizes and uneven cover that follow the landform. Even spreads and
  single size classes count as failures.
- Jeremy plays it and says it feels like a place. (Until 2026-12-22 a blind judge also had to be unable to pick
  the real ground. Dropped, Jeremy: a critic is there to say what looks uncanny or wrong, not to be fooled.)
- The mountain front of this region is as steep as real ones (50 to 70% slopes where the range is young), and the
  region's slope and drainage statistics sit within the range of real elevation data for desert basin and range.
  (From M1, 2026-12-19: the statistics bar applies to the one region taken to full depth, not to the planet.)
- Dry regions keep some closed basins that drain nowhere, with dry lake beds at their low points, as in Death
  Valley and the Great Basin. Until M3 the generator drains every hollow, and M1's "almost no hollows" target
  stands (Jeremy, 3f349b67#q1, 2026-12-19).

### Later, in no fixed order

- More region types: coast, forest, alpine, ice, rivers that run all year.
- The nest of solved windows following the player, solved ahead as they travel, so anywhere on the planet is as
  sharp as the site.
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
| `planet` crate: cube-sphere addressing, global pass, refinement cascade, determinism | Wash, fan and stone generators, shrubs (M3) | Spade and layered-ground digging |
| Session log and replay, live link, `lingerctl`, measurement probes, verify harness | Weather front, surface water, wind, sound (Later) | Lifting and carrying stones |
| Sky, sun, moon, stars, atmosphere | Eye model, bounce light, 5 mm ground tiles (realistic renderer) | |
| Playtest process and tags | Footprints | |

Where the generator stands (2026-12-22, after the bake landed): one erosion solve at 1.2 km cells over the whole
planet roots everything, baked once for a new seed and kept on disk. Finer levels add local detail (noise held by
slope, gullies down the solved slopes), from 600 m cells down. One region around the site is solved again, level by
level in a nest of windows down to about 10 m cells, and read through the same levels (sizes and times are in
`STATUS.md`). Since 2026-12-22 the bake has basin and range provinces and dry lake beds, and the site is a desert
basin floor under a range front.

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

Settled with Jeremy on 2026-12-22, after a second project review. The trouble was one contradiction: valleys
depend on far-away land, while every tile had to be built from its near neighbours, at once, bit for bit.

7. The planet may bake. A new seed takes a minute or two and is kept on disk. The 5 s regeneration line and the
   100 ms tile-from-nothing line are gone.
8. Determinism is a tolerance too: same seed and build, same baked planet; tiles agree to a millimetre, not to
   the last bit.
9. "Looks real to Jeremy" is asked of one region (M3), not of the whole planet. The planet at large has to show
   no grid, sensible water and ranges that read as ranges.
10. Real processes are required only where land depends on far-away land (drainage, ranges). Below about 1 km,
    local rules are fine.
11. Less ceremony. Jeremy is messing around with a hobby project. No playtest gates, no required reports or
    decision records; see `CLAUDE.md`.

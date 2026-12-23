# Status

Updated 2026-12-22.

## Where it stands

The planet bakes: one erosion solve over the whole planet, kept in `~/.cache/linger/planets/`. M2.5 rung 3 was
built that way and is on `main` (`playtest-15`).

M3 is under way, tagged `playtest-21`. Five things carry it:

**The nest** (`playtest-17`). The planet has one region taken to full depth around the site: every level below
the bake is solved in its own window about the site, each half as wide as the one above. No window shows as a
patch; each fades into the land around it.

**Basin and range** (`playtest-18`). It starts in the bake, where orbit can see it:

- In provinces (dry land is likelier to be one) the crust is broken into blocks about 30 km apart. The blocks
  that rise are ranges: lumps three or four times as long as wide that end, fork and run together. The ones that
  sink are basin floors: smooth aprons of sediment that fall away from the ranges, cut only by the larger washes.
- A hollow that is deep and dry keeps a dry lake bed at its lowest ground: level, draining nowhere, with the
  land around graded to it. Seed 1 has about 20,000 of them, 0.6 % of the land.
- The site is basin floor under a range front, in a desert cell that is part floor, part range and holds a
  dry lake bed (`relief site 1` prints where).

**Fans and ragged fronts** (`playtest-19`, `crates/planet/src/fan.rs`). Each canyon builds a cone where it leaves
its range, sized by the ground that feeds it: it buries the foot of the front, fills the canyon's mouth with a flat
floor, reaches toward the middle of the basin and merges with its neighbours into a skirt. The bake lays the fans
its cells can hold and each level of the region lays them again on its own solve. A range's outline has spurs and
bays at 1 to 3 km. At the site you stand on open fan, with the front close to the west.

**The range from the ground** (`playtest-20`). The walking game stands on the planet's own tiles (`globe.rs`,
`Around` in `engine.rs`) in place of a coarse static mesh, so its mountains are the ones the planet game shows. The nest
goes two levels further, to 10 m cells: gullies start high on the walls, join and run to the foot. Below that, crags
stand on the ribs (`ROCK_CRAG` in `cascade.rs`).

**Gullies that gather** (`playtest-21`). At every level of the nest a range's walls are laid low, made uneven and
drained again before the solve (`lay_low` in `region.rs`), and a channel runs gentler with all the ground it
gathers. So gullies join into side canyons and those into canyons; how finely a wall is cut varies by patch of rock.

The pictures to hold it against: `relief shade toiyabe_z8 400000 1000 out.ppm` (the Great Basin, 400 km) and
`relief shade panamint 30000 1024 out.ppm`. From 12 km up in the planet game the site looks like its kind of
place: island ranges standing out of flat floors to the horizon.

## Next

1. Jeremy's look at `playtest-21`, when he feels like it.
2. The plan of a range (ground-critic): one central crest with canyons straight off both sides, like a feather. Real
   ranges have a few large canyons that reach deep, bend and run partly along the range. This is decided in the bake.
3. Rock up close: between the gullies a face is an even, soft dimple. It wants ledges, joints and broken crests, and
   scree with a visible foot.
4. The foot of the front: steep rock meets the plain along a clean line, with no small fans or fallen blocks at the
   gullies' mouths. The far bank of the wash is a smooth kerb of one height.
5. Lowland outside the provinces is still the fine crinkle everywhere. The apron rule that smooths basin floors
   (a least catchment before a channel is cut) may be the cure there too.

## Sizes and times

The one place these are written down; `relief region 1` prints the region's.

- **The bake:** 1.2 km cells, about a minute and a half, 8 GB a planet. Any change to the sources
  `crates/planet/build.rs` lists bakes it again.
- **The region:** windows of 4096 cells a side, from 2,655 km of 648 m cells down to about 41 km of 10 m
  cells at seed 1's site (cell size varies a little over the planet). About 55 s, 2.2 GB beside the bake. A change to `region.rs`,
  `cascade.rs` or `site.rs` solves it again.

The game builds in a toolbox because the host has no `alsa-lib-devel` (see `CLAUDE.md`). Installing it on the host
would make the toolbox unnecessary; that is Jeremy's call.

## What works

- **Map (M1):** the whole planet, zoom to 10 m, layers, any tile anywhere. Jeremy: "i like it".
- **Descent (M2):** orbit to standing in 3D, clay look. Jeremy: "really nice playtest".
- **No grid (M2.5 rung 1)** and **water makes sense (rung 2):** both Jeremy's OK, on the old 10 km solve. On the
  bake, `relief grid` and `relief drain` read about as before (block seams under 1.05; hollows 1 to 3 % of land).
- **Ranges read as ranges (rung 3):** built on the bake, not yet looked at by Jeremy.
- Sky, sun, moon, stars, atmosphere; session log and replay; live link and `lingerctl`; measurement probes.
- From before the 2026-12-13 replan, kept for M3 or later: wash, fan and stone generators, shrubs, footprints,
  weather front, surface water, wind, sound, eye model. Digging and stone lifting are shelved.

## Known to be wrong

- Away from the nest the planet is as soft as before below 1.2 km, and the nest does not follow the player: fly
  1,500 km from the site and the land is the cascade's. Each window's edge is one octave of detail, which a
  careful eye might still find on the map at that window's own zoom.
- A nest window stays inside one cube face, so a site near a face edge would get windows that end at the edge.
  Seed 1's site is clear of it.
- In the region: seen from 1 to 3 km up, the smallest gullies along a straight valley still meet it in chevrons, and
  every valley is a sharp V with no floor; a few ridge lines run straight
  along the lattice's diagonals; the walking game's site, wash runs straight down its fan by its own rule and
  is not the region's wash.
- Basin and range: a few smooth lens-shaped mounds still stand on the floors (rock that rises too little to be
  gullied). Some ranges are thin walls of one width, or two ridges joined like a ladder round
  closed hollows. Where fans from both sides meet they can dam a basin into flat steps. A dry lake bed is a few km
  across at most and shows only as flat ground (the clay look has no pale salt). A bed outside the nest keeps a
  soft edge, since the cascade rounds its cells. Provinces do not follow plate boundaries; their two strike
  directions are the same over the whole planet.
- At 400 km across, the high land beside the site is a carpet of equal-sized bumps with no trunk valleys or main
  divides, and the ranges curl into hooks and arcs where real ones are chunky and mostly straight (ground-critic,
  against the Toiyabe sheet of `scripts/compare_relief.py region`).
- Coasts are smooth arcs hundreds of km long (the sea is where a smooth base passes zero).
- From about 12 km up over the region the cascade's noise below its finest cells shows as ribs on the steep walls,
  and it starts along tile edges where the finer tiles begin (it did in `playtest-16` too).
- A river on the map at the levels that show averages is drawn from that level's own solve, so it can sit a cell
  off the valley floor drawn under it.
- Opening a new seed in the map freezes the window for the minute the bake takes (no progress shown).
- Lowland outside the provinces is one of two things: the same fine ridge-and-valley crinkle everywhere, or
  (where the plates leave the land lowest, e.g. seed 1 at 45.93,-83.05) a plain some hundreds of km across with
  nothing on it at all on the map. No plateaus.
- Some valley directions lean to the grid axes at the coarsest levels (axis bias 1.16 to 1.22 at levels 0 to 2).
- Tests and tools still build small planets in memory at 10 km cells (`Global::generate`), with no region and
  no fault blocks (10 km cells cannot hold them), though with dry lake beds; only the game, the map and `relief`
  open the baked one. The pinned hashes pin the small planets.
- The walking game misses its frame budget: 30 to 53 fps at 2560 x 1440 for the first seconds at a view, some frames over
  50 ms (`scripts/verify.py`, budget). `playtest-19` was no better (21 to 35 at the same views). Most of the frame
  thread's time is in the `build` scope; the cause is not known.
- In the walking game the player's own ground ends 128 m from the site: past it the land is drawn but not stood on.
  Rock and shrub shapes are stand-ins.
- `claude/ranges` (decision 0035, `playtest-14`) is the tile-by-tile carve the bake replaced. Not merged; leave it.

Older history: `git log -p STATUS.md`.

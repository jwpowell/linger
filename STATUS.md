# Status

Updated 2026-12-22.

## Where it stands

The planet bakes: one erosion solve at 1.2 km cells over the whole planet (about a minute and a half, kept in
`~/.cache/linger/planets/`, 8 GB a planet). M2.5 rung 3 was built that way and is on `main` (`playtest-15`).

M3 is under way, tagged `playtest-18`. Two things carry it:

**The nest** (`playtest-17`). The planet has one region taken to full depth around the site: every level below
the bake is solved in its own window about the site, 4096 cells a side, each half as wide as the one above
(3,000 km of 740 m cells down to 190 km of 46 m cells). 28 s the first time, 1.6 GB beside the bake. No window
shows as a patch; each fades into the land around it.

**Basin and range** (`playtest-18`). It starts in the bake, where orbit can see it:

- In provinces (dry land is likelier to be one) the crust is broken into blocks about 30 km apart. The blocks
  that rise are ranges: lumps three or four times as long as wide that end, fork and run together. The ones that
  sink are basin floors: smooth aprons of sediment that fall away from the ranges, cut only by the larger washes.
- A hollow that is deep and dry keeps a dry lake bed at its lowest ground: level, draining nowhere, with the
  land around graded to it. Seed 1 has about 20,000 of them, 0.6 % of the land.
- The site is now basin floor under a range front, in a desert cell that is part floor, part range and holds a
  dry lake bed: seed 1, 12.19 N 157.17 W (`relief site 1` prints it).

The pictures to hold it against: `relief shade toiyabe_z8 400000 1000 out.ppm` (the Great Basin, 400 km) and
`relief shade panamint 30000 1024 out.ppm`. From 12 km up in the planet game the site looks like its kind of
place: island ranges standing out of flat floors to the horizon.

## Next

1. Jeremy's look at `playtest-18`, when he feels like it.
2. Fans. A canyon's wash leaves the range and crosses the floor in a gentle V; nothing builds a cone at the
   canyon's mouth yet. The walking game's own fan and wash generators have not been looked at on the new ground.
3. Below 38 m the region is smooth planes with the cascade's noise on them: its gullies are held back there and
   nothing replaces them yet (M3's "1 m down to 1 cm").
4. Lowland outside the provinces is still the fine crinkle everywhere. The apron rule that smooths basin floors
   (a least catchment before a channel is cut) may be the cure there too.

## Building on this machine

The host has no `alsa-lib-devel`, so the game (and `scripts/check.sh`, which lints it) does not build on the host.
Claude builds in the toolbox `linger-build` (`toolbox run -c linger-build cargo build ...`); the binaries run on the
host. `scripts/playtest.sh` uses the same toolbox when the host lacks the package. Installing `alsa-lib-devel` on
the host would make the toolbox unnecessary; that is Jeremy's call.

Any change to the sources `crates/planet/build.rs` lists bakes the planet again (a minute and a half); a change
to `region.rs`, `cascade.rs` or `site.rs` solves the region again (28 s). Even `cargo fmt` moving a line does.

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
- In the region: hillsides are exact planes, so close up they look cut from card; a few ridge lines run straight
  along the lattice's diagonals; the walking game's site, wash and stones have not been looked at on the new
  ground, only started.
- Basin and range: a few smooth lens-shaped mounds still stand on the floors (rock that rises too little to be
  gullied). A range's outline against its floor is one sharp line all the way round, with no fans, no
  alluvium reaching up its canyons and no low hills standing out of the floor. A dry lake bed is a few km
  across at most and shows only as flat ground (the clay look has no pale salt). A bed outside the nest keeps a
  soft edge, since the cascade rounds its cells. Provinces do not follow plate boundaries; their two strike
  directions are the same over the whole planet.
- Coasts are smooth arcs hundreds of km long (the sea is where a smooth base passes zero).
- From about 12 km up over the region the cascade's noise below 38 m shows as ribs on the steep walls, and it
  starts along tile edges where the finer tiles begin (it did in `playtest-16` too).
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
- Far terrain in the walking game is a static 51 km ring; rock and shrub shapes are stand-ins.
- `claude/ranges` (decision 0035, `playtest-14`) is the tile-by-tile carve the bake replaced. Not merged; leave it.

Older history: `git log -p STATUS.md`.

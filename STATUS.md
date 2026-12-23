# Status

Updated 2026-12-22.

## Where it stands

The planet bakes: one erosion solve over the whole planet, kept in `~/.cache/linger/planets/`. M2.5 rung 3 was
built that way and is on `main` (`playtest-15`).

M3 is under way, tagged `playtest-23` (`playtest-22`'s land, opened over the site). What carries it, oldest first:

- **The nest** (`playtest-17`, `region.rs`). One region is taken to full depth around the site: every level below
  the bake is solved in its own window, each half as wide as the one above, down to 10 m cells. No window shows as
  a patch.
- **Basin and range** (`playtest-18`, `Blocks` in `global.rs`). In provinces (dry land is likelier to be one) the
  crust is broken into blocks about 30 km apart. The ones that rise are ranges; the ones that sink are basin
  floors, smooth aprons of sediment cut only by the larger washes. A deep, dry hollow keeps a dry lake bed. The
  site is basin floor under a range front (`relief site 1` prints where).
- **Fans** (`playtest-19`, `fan.rs`). Each canyon builds a cone where it leaves its range, in the bake and again
  at each level of the region.
- **The range from the ground** (`playtest-20`). The walking game stands on the planet's own tiles, so its
  mountains are the ones the planet game shows. Crags stand on the ribs below the nest (`ROCK_CRAG`).
- **Gullies that gather** (`playtest-21`, `lay_low` in `region.rs`). At every level a range's walls are laid low
  and drained again, so gullies join into side canyons and those into canyons.
- **Ranges that are blocks** (`playtest-22`). A range is a tilted block: it rises most along a crest near its front
  and falls away down a back slope, in knots and saddles, so the crest wanders and a few canyons outgrow their
  neighbours. Ranges are solid lumps of differing bulk that strike nearly straight, end, fork and run together,
  with bays and spurs in their outlines and no splinters or knobs beside them. (Before, a range was a thin curling
  streak with a straight crest and canyons of one size off both sides, like a feather.) The planet changed, so the
  site moved.

The pictures to hold it against: `scripts/compare_relief.py region` (ours beside the Toiyabe Range at 400, 90 and
30 km), and `relief shade panamint 30000 1024 out.ppm`. `relief erode` also draws what the solve worked against
(`_rise.ppm`: the rise in grey, basin floor in blue), which is the quick way to see a change to the blocks
(`ERODE_LEVEL=5`, 25 s).

A playtest opens on what it is meant to show: its tag carries the view (`ship.sh --playtest --view ... --shows
...`) and `scripts/playtest.sh` starts the game there. `playtest-22` opened in orbit over 0°E, half a planet from
the site, and Jeremy saw only soft land through haze.

## Next

1. Jeremy's look at `playtest-23`, when he feels like it.
2. The foot of the front (ground-critic's worst, every round): sharp gullied rock meets a blurred, empty plain
   along a clean line, so ranges look pasted on. Canyon mouths should open through the front, fans should start
   there as cones (they read as smooth domes or folded cloth), and washes should carry on across the floor.
3. Slopes are combed (the critic's second): gullies of one width and spacing run side by side from crest to foot.
   Real ones start below the crest, gather into fewer and larger, and leave some faces plain.
4. Rock up close: between the gullies a face is an even, soft dimple. It wants ledges, joints and broken crests, and
   scree with a visible foot.
5. Lowland outside the provinces is still the fine crinkle everywhere. The apron rule that smooths basin floors
   (a least catchment before a channel is cut) may be the cure there too.

## Sizes and times

The one place these are written down; `relief region 1` prints the region's.

- **The bake:** 1.2 km cells, about two minutes, 8 GB a planet. Any change to the sources
  `crates/planet/build.rs` lists bakes it again.
- **The region:** windows of 4096 cells a side, from 2,655 km of 648 m cells down to about 41 km of 10 m
  cells at seed 1's site (cell size varies a little over the planet). About 55 s, 2.2 GB beside the bake. A change
  to `region.rs`, `cascade.rs` or `site.rs` solves it again.

The game builds in a toolbox because the host has no `alsa-lib-devel` (see `CLAUDE.md`). Installing it on the host
would make the toolbox unnecessary; that is Jeremy's call.

## What works

- **Map (M1):** the whole planet, zoom to 10 m, layers, any tile anywhere. Jeremy: "i like it".
- **Descent (M2):** orbit to standing in 3D, clay look. Jeremy: "really nice playtest".
- **No grid (M2.5 rung 1)** and **water makes sense (rung 2):** both Jeremy's OK, on the old 10 km solve.
- **Ranges read as ranges (rung 3):** built on the bake, not yet looked at by Jeremy.
- Sky, sun, moon, stars, atmosphere; session log and replay; live link and `lingerctl`; measurement probes.
- From before the 2026-12-13 replan, kept for M3 or later: wash, fan and stone generators, shrubs, footprints,
  weather front, surface water, wind, sound, eye model. Digging and stone lifting are shelved.

## Known to be wrong

- Basin and range: some ranges are still thin ribbons of one width and height that join end to end, fork or close
  round a basin like cords. A range's outline is a little too clean, with few outlying hills. The odd small hill
  stands on a floor as a disc. Where fans from both sides meet they can dam a basin into flat steps. A dry lake bed
  is a few km across at most and shows only as flat ground. Provinces do not follow plate boundaries; their two
  strike directions are the same over the whole planet, and a province ends against other high land along a line.
- High land outside the provinces is a carpet of equal-sized bumps at 400 km, with no trunk valleys or main
  divides. Lowland there is the same fine crinkle everywhere, or (where the land is lowest, e.g. seed 1 at
  45.93,-83.05) an empty plain hundreds of km across. No plateaus.
- In the region: the smallest gullies meet a straight valley in chevrons; every valley is a sharp V with no floor;
  a few ridge lines run straight along the lattice's diagonals; small flat patches lie among the ridges with no
  way out; a faint ruler-straight line shows here and there on a basin floor at 30 km (seen twice, not run down).
  The walking game's wash runs down its fan by its own rule and is not the region's wash.
- Away from the nest the planet is as soft as before below 1.2 km, and the nest does not follow the player. A nest
  window stays inside one cube face (seed 1's site is clear of the edges).
- From about 12 km up over the region the cascade's noise below its finest cells shows as ribs and ladder stripes
  on the steep walls.
- From above about 100 km the land is hazy and nearly blank in the clay look, over the site as anywhere, so
  "the ground you saw from orbit" is hard to see from orbit. Not looked into: haze, the light, or relief too faint.
- The first picture of a `scripts/look.py walk` run is taken before the near-field stones are all in.
- Coasts are smooth arcs hundreds of km long (the sea is where a smooth base passes zero).
- A river on the map at the levels that show averages can sit a cell off the valley floor drawn under it.
- Opening a new seed in the map freezes the window for the two minutes the bake takes (no progress shown).
- Some valley directions lean to the grid axes at the coarsest levels (axis bias 1.16 to 1.22 at levels 0 to 2).
- Tests and tools build small planets in memory at 10 km cells (`Global::generate`), with no region and no fault
  blocks; only the game, the map and `relief` open the baked one. The pinned hashes pin the small planets.
- The walking game misses its frame budget: 30 to 53 fps at 2560 x 1440 for the first seconds at a view, some
  frames over 50 ms (`scripts/verify.py`). Most of the frame thread's time is in the `build` scope; the cause is
  not known.
- In the walking game the player's own ground ends 128 m from the site: past it the land is drawn but not stood on.
  Rock and shrub shapes are stand-ins.
- `claude/ranges` (decision 0035, `playtest-14`) is the tile-by-tile carve the bake replaced. Not merged; leave it.

Older history: `git log -p STATUS.md`.

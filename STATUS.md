# Status

Updated 2026-12-22.

## Where it stands

The planet bakes: one erosion solve at 1.2 km cells over the whole planet (about a minute, kept in
`~/.cache/linger/planets/`, 8 GB a planet). M2.5 rung 3 was built that way and is on `main` (`playtest-15`).

M3 is under way, tagged `playtest-17`. The planet has one region taken to full depth around the site (seed 1:
12.99 N 170.17 E), and it is now a nest: every level below the bake is solved in its own window about the site,
4096 cells a side, each half as wide as the one above. At the site that is 3,000 km of 740 m cells down to 190 km
of 46 m cells. A level's solve starts from the solve above it. Building the nest takes 22 s the first time and
1.6 GB beside the bake. The map, the planet game and the walking game all read it through the cascade.

What it gives (seed 1): from 12 km up and from 60 km on the map the range looks like a range. Valley walls are
planes near 38 degrees, gullies cut into them, ridges are where two walls meet. The picture to hold it against is
`relief shade panamint 30000 1024 out.ppm`.

The patch is gone. `playtest-16` had one window of 38 m cells in land the cascade made from 1.2 km cells, and from
far up it showed as a patch of sharper land. With the nest, the land either side of any window's edge differs by
one octave of detail. On the map at 150 km to 1,200 km across the site, and with a window's edge put mid-screen
at its own zoom, I cannot find an edge; nor from 100 km and 250 km up in the planet game.

How it meets the planet: no step anywhere. Each window's ground fades into the land around it over a tenth of
its width along an outline that wanders, and stays the cascade's own beside the sea. Every level's averages over
the bake's 1.2 km cells sit within a pixel of the bake for about 95 % of cells. Where a finer window lies, a level
shows the averages of the finer ground, so the descent's one-pixel check holds as before.

## Next

1. Jeremy's look at `playtest-17`, when he feels like it.
2. Basin and range. The site is a high range falling to lowland, not a basin between ranges. Flat basin floors,
   fans at canyon mouths and closed basins with dry lake beds have to be decided where orbit can see them, so they
   start in the bake (blocks of crust that rise and sink some 30 km apart, and sediment that fills what sinks),
   and the nest then sharpens them.
3. Below 38 m the region is smooth planes with the cascade's noise on them: its gullies are held back there and
   nothing replaces them yet (M3's "1 m down to 1 cm").

## Building on this machine

The host has no `alsa-lib-devel`, so the game (and `scripts/check.sh`, which lints it) does not build on the host.
Claude builds in the toolbox `linger-build` (`toolbox run -c linger-build cargo build ...`); the binaries run on the
host. `scripts/playtest.sh` uses the same toolbox when the host lacks the package. Installing `alsa-lib-devel` on
the host would make the toolbox unnecessary; that is Jeremy's call.

Any change to the sources `crates/planet/build.rs` lists bakes the planet again (a minute); a change to
`region.rs`, `cascade.rs` or `site.rs` solves the region again (22 s).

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
- From about 12 km up over the region the cascade's noise below 38 m shows as ribs on the steep walls, and it
  starts along tile edges where the finer tiles begin (it did in `playtest-16` too).
- A river on the map at the levels that show averages is drawn from that level's own solve, so it can sit a cell
  off the valley floor drawn under it.
- Opening a new seed in the map freezes the window for the minute the bake takes (no progress shown).
- Lowland is one of two things: the same fine ridge-and-valley crinkle everywhere, or (where the plates leave
  the land lowest, e.g. seed 1 at 45.93,-83.05) a plain some hundreds of km across with nothing on it at all on
  the map. No plateaus or closed basins (steady-state erosion fills none).
- Some valley directions lean to the grid axes at the coarsest levels (axis bias 1.16 to 1.22 at levels 0 to 2).
- Tests and tools still build small planets in memory at 10 km cells (`Global::generate`), with no region; only
  the game, the map and `relief` open the baked one. The pinned hashes pin the small planets.
- Far terrain in the walking game is a static 51 km ring; rock and shrub shapes are stand-ins.
- `claude/ranges` (decision 0035, `playtest-14`) is the tile-by-tile carve the bake replaced. Not merged; leave it.

Older history: `git log -p STATUS.md`.

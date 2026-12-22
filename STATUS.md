# Status

Updated 2026-12-22.

## Where it stands

The planet bakes: one erosion solve at 1.2 km cells over the whole planet (about a minute, kept in
`~/.cache/linger/planets/`, 8 GB a planet). M2.5 rung 3 was built that way and is on `main` (`playtest-15`).

M3 has begun on `claude/region`, tagged `playtest-16`. The planet now has one region taken to full depth: 157 km
a side around the site (seed 1: 12.99 N 170.17 E), solved at 38 m cells (46 m there) starting from the baked
planet. It takes 13 s the first time and is kept beside the bake (400 MB). The map, the planet game and the
walking game all read it through the cascade; nothing else changed for them.

What the regional solve gives (seed 1): from 12 km up and from 60 km on the map the range looks like a range.
Valley walls are planes near 38 degrees, gullies cut into them, ridges are where two walls meet. The picture to
hold it against is `relief shade panamint 30000 1024 out.ppm`.

How it meets the planet: no step anywhere. The region's ground fades into the cascade's over about 15 km along an
outline that wanders, and its averages over the bake's 1.2 km cells sit within a pixel of the bake for 94 % of
cells (99th percentile 1.6 pixels).

## Next

1. Jeremy's look at `playtest-16`, when he feels like it.
2. The patch. From far up the region shows as a patch of sharper land, because the land around it is softer than
   solved land (the bake's 1.2 km valleys, subdivided, are round; the region's are cut). That is one try at the
   seam. The next try is on the outside, not the edge: give the cascade's levels below the bake the same cut
   valleys along the channels it already carries, or solve wider. If that fails too, say so plainly.
3. Basin and range. The site is a high range falling to lowland, not a basin between ranges. Flat basin floors,
   fans at canyon mouths and closed basins with dry lake beds have to be decided where orbit can see them, so they
   start in the bake (blocks of crust that rise and sink some 30 km apart, and sediment that fills what sinks),
   and the regional solve then sharpens them.
4. Below 38 m the region is smooth planes: the cascade's gullies and noise are held back there and nothing
   replaces them yet (M3's "1 m down to 1 cm").

## Building on this machine

The host has no `alsa-lib-devel`, so the game (and `scripts/check.sh`, which lints it) does not build on the host.
Claude builds in the toolbox `linger-build` (`toolbox run -c linger-build cargo build ...`); the binaries run on the
host. `scripts/playtest.sh` uses the same toolbox when the host lacks the package. Installing `alsa-lib-devel` on
the host would make the toolbox unnecessary; that is Jeremy's call.

Any change to the sources `crates/planet/build.rs` lists bakes the planet again (a minute); a change to
`region.rs`, `cascade.rs` or `site.rs` solves the region again (13 s).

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

- The region is a visible patch from far up (Next, 2).
- In the region: hillsides are exact planes, so close up they look cut from card; a few ridge lines run straight
  along the lattice's diagonals; the walking game's site, wash and stones have not been looked at on the new
  ground, only started.
- The regional solve's hillside pass runs on one thread (most of its 13 s).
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

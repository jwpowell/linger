# Status

Updated 2026-12-22.

## Where it stands

The planet bakes. A seed's erosion is solved once over the whole planet at 1.2 km cells (level 6, 400 million
cells: about a minute and 10 GB while it runs), written to `~/.cache/linger/planets/` (8 GB a planet, the newest
six kept) and mapped from disk after that. The first start of a new build or a new seed says "baking planet" and
takes that minute; later starts are immediate. The detail levels below 1.2 km are as they were (noise held by
slope, gullies), now starting at 600 m instead of 5 km.

M2.5 rung 3, "ranges read as ranges", is built this way on `claude/bake` and tagged `playtest-15`. Jeremy has not
looked yet; nothing waits on that.

What the solve gives (seed 1): ranges with a crest line, valleys running off both sides and joining, and a slope
break where the range meets lowland; a valley network in a 90 km view (about 75 solved cells across); green river
valleys across the lowland from orbit. Land median 440 m, highest 8.3 km.

## Next

1. Jeremy's look at `playtest-15`, when he feels like it.
2. M3's regional solve: one region (desert basin and range) solved at about 30 m cells, started from the baked
   planet. The risk named on 2026-12-22 still stands: where the regional solve meets the baked planet. If two
   tries at that seam fail, say so plainly.
3. On the way, as they come up: the coast is too smooth (it is the zero line of smooth fields); the land between
   1.2 km and 100 m is noise and gullies, which reads furry at a 20 km view.

## Building on this machine

The host has no `alsa-lib-devel`, so the game (and `scripts/check.sh`, which lints it) does not build on the host.
Claude builds in the toolbox `linger-build` (`toolbox run -c linger-build cargo build ...`); the binaries run on the
host. `scripts/playtest.sh` uses the same toolbox when the host lacks the package. Installing `alsa-lib-devel` on
the host would make the toolbox unnecessary; that is Jeremy's call.

## What works

- **Map (M1):** the whole planet, zoom to 10 m, layers, any tile anywhere. Jeremy: "i like it".
- **Descent (M2):** orbit to standing in 3D, clay look. Jeremy: "really nice playtest".
- **No grid (M2.5 rung 1)** and **water makes sense (rung 2):** both Jeremy's OK, on the old 10 km solve. On the
  bake, `relief grid` and `relief drain` read about as before (block seams under 1.05; hollows 1 to 3 % of land).
- Sky, sun, moon, stars, atmosphere; session log and replay; live link and `lingerctl`; measurement probes.
- From before the 2026-12-13 replan, kept for M3 or later: wash, fan and stone generators, shrubs, footprints,
  weather front, surface water, wind, sound, eye model. Digging and stone lifting are shelved.

## Known to be wrong

- Opening a new seed in the map freezes the window for the minute the bake takes (no progress shown).
- Lowland is one of two things: the same fine ridge-and-valley crinkle everywhere, or (where the plates leave
  the land lowest, e.g. seed 1 at 45.93,-83.05) a plain some hundreds of km across with nothing on it at all on
  the map. No plateaus or closed basins (steady-state erosion fills none). Closed desert basins are M3's.
- Some valley directions lean to the grid axes at the coarsest levels (axis bias 1.16 to 1.22 at levels 0 to 2).
- Tests and tools still build small planets in memory at 10 km cells (`Global::generate`); only the game, the map
  and `relief` open the baked one. The pinned hashes pin the small planets.
- Far terrain in the walking game is a static 51 km ring; rock and shrub shapes are stand-ins.
- `claude/ranges` (decision 0035, `playtest-14`) is the tile-by-tile carve the bake replaced. Not merged; leave it.

Older history: `git log -p STATUS.md`.

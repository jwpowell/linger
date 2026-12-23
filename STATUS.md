# Status

Updated 2026-12-22.

## Where it stands

The planet bakes: one erosion solve over the whole planet, kept in `~/.cache/linger/planets/`. M1, M2 and the three
rungs of M2.5 are built; Jeremy has seen and liked the map and the descent, and has not yet looked at the ranges on
the bake.

M3 (one desert basin and range region, believable at eye level) is under way. What carries it:

- **The nest** (`region.rs`). Around the site every level below the bake is solved in its own window, each half as
  wide as the one above, down to 10 m cells. No window shows as a patch.
- **Basin and range** (`Blocks` in `global.rs`). In provinces the crust is broken into blocks about 30 km apart:
  tilted ranges with a crest near the front, knots and saddles, and sunken floors that are smooth aprons of sediment
  with dry lake beds in the deep, dry ones. The site is basin floor under a range front (`relief site 1`).
- **Gullies that gather** (`lay_low` in `region.rs`). At every level a range's walls are laid low and drained again,
  so gullies join into side canyons and those into canyons.
- **The foot of a range** (`piedmont.rs`, and the foot rules in `region.rs`). Toward its foot a range's rock stands
  less steeply and its gullies run less steeply with it, so spurs come down to the floor as noses instead of ending
  in a wall on one line. Each canyon and chute builds a cone, sized by the ground that feeds it and no steeper than
  its own canyon. The cone's top is up the canyon, where the canyon's floor is as high as the cone, so it comes
  down between the walls and spreads at the mouth (a top lifted over the mouth needs fill behind it, and every
  rule for that fill made cliffs, pits or drowned spurs). Washes are cut wherever enough water runs on alluvium:
  down the cones and on across the basin. The bake lays its fans by the same code (the old `fan.rs` is gone; it built cones up to 480 m high at the
  mouths of big gentle valleys, which were the "smooth domes").
- **The range from the ground.** The walking game stands on the planet's own tiles, so its mountains are the ones
  the planet game shows.

The pictures to hold it against: `scripts/compare_relief.py region` (ours beside the Toiyabe Range at 400, 90 and
30 km), and `relief shade toiyabe 11000 1024 out.ppm` for a real front close up. `relief erode` also draws what the
solve worked against (`_rise.ppm`), the quick way to see a change to the blocks (`ERODE_LEVEL=5`, 25 s). Low sun
shows the land far better than morning light from behind: `scripts/look.py fly ... --hour 16`.

A playtest opens on what it is meant to show: its tag carries the view (`ship.sh --playtest --view ... --shows ...`).

## Next

1. Jeremy's look at the newest playtest, when he feels like it.
2. Let the solve draw the front. A design call, not more tuning (five rules for the foot were tried here): the
   floor should be where sediment comes to rest, so that canyon floors fill back into the range, spurs between
   them stand out, and the line is ragged because the drainage is. The usual way is a deposition term in the
   stream-power solve (a channel on alluvium keeps a least slope for its catchment), with the block field
   giving only the base level of each basin.
3. Slopes are combed: gullies of one width and spacing run side by side from crest to foot. Real ones start below
   the crest, gather into fewer and larger, and leave some faces plain.
4. Rock up close: between the gullies a face is an even, soft dimple. It wants ledges, joints and broken crests, and
   scree with a visible foot.
5. Lowland outside the provinces is still the fine crinkle everywhere. The apron rule that smooths basin floors
   (a least catchment before a channel is cut) may be the cure there too.
6. The walking game's own wash and fan should be the region's (see below).

## Sizes and times

The one place these are written down; `relief region 1` prints the region's.

- **The bake:** 1.2 km cells, about two minutes, 8 GB a planet. Any change to the sources
  `crates/planet/build.rs` lists bakes it again (`piedmont.rs` is one: tune it with care).
- **The region:** windows of 4096 cells a side, from 2,930 km of 715 m cells down to 46 km of 11 m cells at seed
  1's site. About 58 s, 2.2 GB beside the bake. A change to `region.rs`, `cascade.rs` or `site.rs` solves it again.

The game builds in a toolbox because the host has no `alsa-lib-devel` (see `CLAUDE.md`). Installing it on the host
would make the toolbox unnecessary; that is Jeremy's call.

## Known to be wrong

- **The front is still a trimmed edge** (ground-critic's worst again, after this round): every spur stops on one
  smooth line, a soft ramp with a straight lower edge lies along the foot, and no canyon mouth is notched into the
  front with its fan rising to it. The cause is not the fans: the line between rock that is cut and floor that
  is not is a contour of a smooth field (`Block::floor`), and cones, washes and the foot's taper all hang on that
  line. See Next 2.
- On the floors: washes are single thin grooves of one width that read as cracks or vehicle tracks, some
  starting beside a spur's tip; cones are too faint to read as fans from above 5 km; a few straight tone edges and
  polygon panels remain; floors are empty between the washes.
- Basin and range: some ranges are still thin ribbons that join end to end, fork or close round a basin like cords.
  Few outlying hills; the odd one stands on a floor as a disc. Where fans from both sides meet they can dam a basin
  into flat steps. A dry lake bed is a few km across at most. Provinces do not follow plate boundaries, their two
  strike directions are the same over the whole planet, and a province ends against other high land along a line.
- High land outside the provinces is a carpet of equal-sized bumps at 400 km, with no trunk valleys or main
  divides. Lowland there is the same fine crinkle everywhere, or an empty plain hundreds of km across. No plateaus.
- In the region: the smallest gullies meet a straight valley in chevrons; valleys in rock are sharp Vs; a few ridge
  lines run straight along the lattice's diagonals; small flat patches lie among the ridges with no way out.
- Away from the nest the planet is as soft as before below 1.2 km, and the nest does not follow the player. A nest
  window stays inside one cube face (seed 1's site is clear of the edges).
- From about 12 km up over the region the cascade's noise below its finest cells shows as ribs and ladder stripes
  on the steep walls. From above about 100 km the land is hazy and nearly blank in the clay look.
- The walking game's wash runs down its fan by its own rule and is not the region's wash. Its own ground ends 128 m
  from the site: past it the land is drawn but not stood on. Rock and shrub shapes are stand-ins. The first picture
  of a `look.py walk` run is taken before the near-field stones are all in.
- The walking game misses its frame budget: 30 to 53 fps at 2560 x 1440 for the first seconds at a view
  (`scripts/verify.py`); most of the frame thread's time is in the `build` scope, cause not known.
- Coasts are smooth arcs hundreds of km long. A river on the map can sit a cell off the valley floor drawn under
  it. Opening a new seed in the map freezes the window for the two minutes the bake takes.
- Tests and tools build small planets in memory at 10 km cells (`Global::generate`), with no region and no fault
  blocks; only the game, the map and `relief` open the baked one. The pinned hashes pin the small planets.
- `claude/ranges` (decision 0035, `playtest-14`) is the tile-by-tile carve the bake replaced. Not merged; leave it.

Older history: `git log -p STATUS.md`.

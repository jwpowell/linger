# Status

Updated 2026-12-22.

## Read this first: the requirements changed on 2026-12-22

Jeremy asked for a review because the project felt hung up on requirements that were too hard. It was. The
changes below are his decision ("make all changes"), written into `docs/Linger.md` (decisions 7 to 11) and
`CLAUDE.md`. If anything here disagrees with an older decision record, test or comment, this wins.

The trouble was one contradiction. A valley exists because of the whole catchment above it, yet every tile had to
be built from a few neighbouring cells, in about 100 ms, bit for bit in any order, on a planet regenerated in
under 5 s. The one thing that plainly worked was the global erosion solve at 10 km cells (decision 0034), because
it is global. It stopped at 10 km only because of the 5 s line. Everything finer (0025, 0026, 0027, 0033, 0035)
was a local imitation of erosion, and each one paid in tile cost, closed hollows or grid lines.

What changed:

1. **The planet may bake.** A new seed may take a minute or two and is kept on disk. The 5 s regeneration line and
   the 100 ms tile-from-nothing line are gone.
2. **Determinism is a tolerance.** Same seed and build, same baked planet; tiles agree to a millimetre. Bit-for-bit
   agreement between overlapping windows is no longer required (it was the whole 1.3x tile cost in 0035).
3. **"Looks real to Jeremy" is asked of one region (M3), not the planet.** M2.5 ends at rung 3. "Mountains up
   close" moved into M3; the ten-minute pan is dropped.
4. **Real processes only where land depends on far-away land.** Below about 1 km, local rules are fine.
5. **Less process.** No playtest gates, no required reports, decision records or worklist, no verify gate. Claude
   merges to main itself when `scripts/check.sh` passes. The worklist Stop hook and `docs/JEREMY.md` are removed.

## Next

M2.5 rung 3, "ranges read as ranges", by the new route: make the erosion solve finer instead of carving
valleys tile by tile. A suggested plan; the design is Claude's:

1. Branch `claude/bake` from main. Run the 0034 solve finer than level 3 and write the result to disk, keyed by
   seed and generator version. 0034 measured level 5 (2.4 km cells) at 17.6 s and 11 GB with wasteful tables; a
   90 km view needs about 1.2 km cells (level 6) to show a valley network. Aim there, leaner tables or land only.
2. First thing to show: seed 1's young range at 90 km and 400 km from the solve alone, next to the Taiwan sheet.
3. Root the cascade at the baked level. Below it keep the plain local detail; no carve at levels the bake covers.
4. Bring tests into line with `docs/Linger.md`: determinism to a millimetre, no 100 ms or 5 s lines. Delete what
   only guarded the dropped requirements, including ring padding kept for last-bit agreement.
5. Tag a playtest when the ranges are worth a look, tell Jeremy, and go on to M3's regional solve.

`claude/ranges` (decision 0035, tag `playtest-14`, unmerged) is the tile-by-tile carve. Jeremy has not judged it
and nothing waits on that. Don't merge it as it stands: it doubles the slowest map tile and brings hollows back.
Take from it what still helps (the reference sheets, `relief scales`, real land heights, the range front) and
leave the carve at any level the bake reaches.

Risk to watch: where M3's regional solve meets the baked planet. Windows solved apart drew their own lattice
before (0026), under stricter rules than today's. If two tries at that fail, say so plainly.

If baking an Earth-size planet at 1.2 km turns out too heavy for this machine (60 GB RAM), say so; a coarser bake
or a smaller planet is Jeremy's call.

## What works (on main)

- **Map (M1):** the whole planet, zoom to 10 m, layers, any tile anywhere. Jeremy: "i like it".
- **Descent (M2):** orbit to standing in 3D, clay look, 60 fps at 3840x2060. Jeremy: "really nice playtest".
- **No grid (M2.5 rung 1):** Jeremy: "looks good".
- **Water makes sense (M2.5 rung 2):** global erosion solve at 10 km, rivers reach the sea. Jeremy: rivers "look
  good".
- Sky, sun, moon, stars, atmosphere; session log and replay; live link and `lingerctl`; measurement probes.
- From before the 2026-12-13 replan, kept for M3 or later: wash, fan and stone generators, shrubs, footprints,
  weather front, surface water, wind, sound, eye model. Digging and stone lifting are shelved.

## Known to be wrong

- Ranges are soft below 10 km on main (the point of the next step).
- Some valley directions lean to the grid axes at the coarsest levels (axis bias 1.14 to 1.20).
- Far terrain in the walking game is a static 51 km ring; rock and shrub shapes are stand-ins.

Older history: `git log -p STATUS.md`.

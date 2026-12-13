# Status

Updated 2026-12-13 (late night).

## Now

PG-G played 2026-12-13 (playtest-5). Jeremy: the 1 km scale looks great. He wants the place to feel like it came
from a natural process, not to show its reasons (a 2D map can serve for examining the generator). Rough edges:
ghosting on movement, occlusion artifacts, and stones evenly spread in one size on steep slopes. Answered on
`claude/generator`:
- Stones (decision 0023, docs/references/desert-slope.md, 14 CC0 slope photos): seven size classes from 3 cm to
  3.8 m on a fragmentation law, coarse lag on rill floors, blocks near the critical slope, downslope patches with
  fine-soil pockets, coloured by their source bed; bare rock keeps 35 to 65% cover. Test on the three steepest bare
  slopes: about 7,500 small to 120 to 260 large stones each, 0.5 m pockets 17%, bare metres 1 to 2%, large-stone
  4 m variance over mean 2.8 to 3.3, coarser on hollow floors. In game: 41k stones near the start and stops (was
  22k), 60 fps.
- Black arc (note 1): the far mesh, at band B's height, floated over band C's gullies and its underside showed
  from gully floors. It now lies under the lowest of nine band C samples. The 2 m near ring follows the player
  (it was fixed around the start, 8 km from note 1).
- Spade (note 2): the near ring lidded holes past 15 cm (now lowered under dug ground), and every region cell
  had the wash's strata (caliche at 6 to 10 cm, minutes a bite). Region cells now take their column from the
  fields: playa silt, thread sand, bar gravel over sand, or stony colluvium (5 to 80 cm by steepness) over rock.
  Long bites toast their time.
- Ghosting: the form view lights its sky with 4 rays a frame and clamps history tighter (1.25 to 1.5 sd).
  Headless camera moves showed only small effects (27 to 48% fewer pixels off by more than 4% mid-turn); not
  reproduced as strongly as Jeremy saw it. Dark blotches that faded within about 10 s of arriving at a stop
  were seen once and not pinned down.
- B (field tints) and I (why) are off the help; they remain as dev keys.
- PG-G dry run (headless release, all six stops by their keys): 53.6 fps over 4,459 frames, frame interval p50
  16.7 ms, p95 18.4, p99 23.7; 16 frames over 50 ms, all at stop jumps waiting for tiles (worst 2.7 s, known);
  GPU p99 17.8 ms. Not driven windowed with real input (no input tool installed). Tagged playtest-6.
- Ghosting on rocks while walking (Jeremy, after playtest-6's report): every camera.set drops the history,
  so motion_smear never saw a real walk's history. New probe scripts/luau/walk_ghost.luau walks as the
  player (tick-timed, pose error 0). History cap while moving 12-to-4 frames became 4-to-2: pixels over
  ΔE 2 just after stopping 3.3% -> 1.8% (fresh 4-frame noise 1.8%), at 0.25 s 1.2% -> 0.6%. Tagged playtest-7.
- Ideas, only if needed: a 2D map of the region for examining the generator (Jeremy: don't stray).

PG-G dry runs, 2026-12-13 night (`scripts/luau/pgg_dry_run.luau`, all six stops by their keys, headless, uncontended).
- A ground runaway on generated slopes OOMed the machine (19.6 s ticks, 400k cells, 1,100 stones). Fixed: the ground
  moves only in an 8 m square around the player (I7), with exact catch-up when the player arrives; stones keep their
  seats (seated at the hull's widest point, socket cells released one by one, gather only around moving stones,
  undermining only where ground was lost, friction 0.85).
- Region tiles read band C on a 4 cm lattice, Catmull-Rom between (decision 0022; error p99 0.16 mm, max 0.2 mm), and
  disturbed cells carry their rise: fine tiles 1.7 s mean to under 250 ms, 0 slow tiles.
- Stones: the heightfield is rewritten in place for changed cells (128 rebuilds a run down to 15); at most 24 stones are
  simulated (I7, `MAX_BODIES`); resting stones go back to scenery one by one.
- Last run: 51 fps over 4,248 frames, frame interval p50 16.7 ms, p95 16.7, p99 20.5; sim p99 5.8 ms.
- Known: walking into the stony ground at stop 1 still costs one frame of about 1.1 s; each stop jump waits 2 to 3 s for
  its tiles (frames wait for their tile so replays stay exact). Not chased further: PG-G judges the land, not the hitch.

Generator first proof (W6) on `claude/generator`, 2026-12-13 evening. The region is generated from a hand-set input
file (`regions/mojave-block.json`; a second, `regions/granite-horst.json`, gives a different region with no code change).
- T6 form view: V switches to clay under a white sun with shadows and strata tints (the bed actually cut at each point).
- Band B: implicit stream power with erosion-deposition (Yuan 2019), arid closed basins filling to a playa, layered
  rock rising with the blocks, multiple-flow water on loose ground. 512² at 60 m in 24 s, cached in `cache/`.
- Band C: a pure function of the point (decision 0021): gullies as downslope stripes steered octave by octave, cliff
  bands in hard beds, wash threads on alluvium. About 3 µs a sample. Bit-identical across tiles by construction.
- Shape against 3DEP 1 m lidar (tile x52y402, Black Mountains) at 4 m, three 2 km range sites: drainage density 14.4 to
  16.4 km/km² (lidar 16.2), channel spacing 31 to 35 m (31), slope p50 0.37 to 0.54 (0.46), p90 0.75 to 1.15 (0.92),
  p99 1.51 to 2.14 (2.08). Concavity 0.09 to 0.21 is low (0.27).
- Checks (`crates/planet/tests/region.rs`, at 128² and 256²): drainage connected in both regions; repeats bit for bit;
  tiles agree on shared edges; second region differs (no playa on the horst); pins; one stone rule from fields: fan head
  D50 0.72 m against toe 0.04 m, wash floors 0.16 m against 0.08 m between threads, no stones on the playa.
- Stops found by rules on the fields (`stops.rs`): crest, canyon floor, fan head, mid-fan wash, playa edge; on keys 2 to 6
  in a generated region.
- Not yet: `place.why` provenance, field tints for water frequency and surface age, grain fractions as materials,
  range-front slope check, band B at 30 m (1024² took over 5 min).

2026-12-13, after PG2: direction changed. Near-field polish (desert floor, scrub, rain) stops. The next work is the
generator: process-based, hydrology-first, handing state down from 10 km to 1 m with no site-specific code, judged in a
plain clay form view (design: https://claude.ai/artifact/4jX3NLcbtWrXpHkSUsuTot, being revised; the source docs follow
it). Existing water and dig code gets no protection where it conflicts with generation. `claude/water` (playtest-4 and
the post-PG2 work below) merged to main at 0b551f7 without verify, on Jeremy's word. Claude's plan for the first proof
is `docs/plans/generator-first-proof.md`; work starts when the docs are final.

What landed after PG2, before the stop: the pool seam grid and the rain-haze streaks fixed; footprints patch the fine
tile on the main thread (visible 4 frames after the step, sim max 17 ms); the fan floor of young gravel and old
pavement with gravel thinning into the bed sand (generator 10, decision 0019); creosote and bursage from stems and real
leaves (13.5 ms GPU at 60 fps, decision 0020); rain drawn as physical streaks near the eye; open ground wets under rain.
Open bug: after about 3.5 minutes of real-time 50 mm/h rain on scenario 2 the ground settle grows without bound
(settle ticks of seconds) and the game reaches its 12 GB cap. Water work waking bank cells is the suspect;
`ground.state` now reports touched and awake cells, and /tmp lua `rainground` traces it. Not pursued, since the ground
will be regenerated from the new fields.

PG2 played 2026-12-13 (playtest-4). Touching the place works (rendering, water reworking sand, a flooded footprint
praised). Jeremy's direction: PG3 walking and streaming waits until the 10 m radius is truly believable. Order: PG2
bugs (seam grid on water, blue streaks in the rain haze, footprints appearing late), colour passes as needed, then
(1) the desert floor: organic mix of rocks, pebbles, sand and dirt instead of uniform pavement, believable transitions
to wash sand and gully edges; (2) flora: believable scrub, the way toward many moving leaves shadowing each other;
(3) rain. Then richer water dynamics, a moonlit night, a moonless night with the Milky Way. Stone controls later.


The tooling for PG1 (T1 to T4) is done and verified. F2 (verification harness), W1 (generator slice), the sky part of W5, R1 (eye model and lantern) and a first W2 (wash dressing) are done too. G4 (wind, sway, blowing sand) has a first slice, and A1 (sound) is done. R2 has its first slice: one bounce of indirect light, temporal accumulation with jitter, and 1 cm ground tiles around the player. Shimmer is now far under threshold and gated.
Next: a blind test scored on near-field ground crops with the whole-frame score next to it, then the PG1 entry checks. Deferred with Jeremy's agreement: shadow grain at late dusk (0.031 to 0.047 at 19:18 against 0.02; noon passes), to be closed with a wider shade filter pass. Plant shape is not a PG1 priority (Jeremy).

PG1 played 2026-12-13. Jeremy's feedback is answered on `claude/process-rules` (awaiting his OK to merge):
- Process: agent games on their own port (`sessions/agent.addr`), Jeremy plays a frozen copy via `scripts/playtest.sh`,
  hooks for foreground waits, image size and the worklist; sccache + mold, `fast` profile (0.4 to 0.8 s rebuilds);
  verify only as the gate for a merge to main.
- Movement smear: history capped by camera motion, not jittered motion vectors. walk_smear.luau (ΔE mean against a
  256-sample reference after a 2 s walk) at 0 / 0.25 / 1 / 3 s: 9.57 / 8.90 / 7.36 / 4.63 before, 2.82 / 1.47 / 0.83 /
  0.54 now (still floor 0.44).
- In-game controls: [ and ] step time (Shift: 5 min), T cycles named times, 1 to 6 scenarios, H help, on-screen HUD
  with time, notes and toasts; click captures the mouse for first-person look, Esc frees it.
- Stones placed by processes (generator 8): coppice mounds under shrubs, dead-shrub scars, relict bar-and-swale
  bands and sheetflow threads on pavement; sand streaks, imbrication and sand shadows on bars. Tested: cover under a
  shrub 1% against 40% away; coarse-cover correlation at 0.6 m four times longer down the fan than across. Tile build
  175 ms (was 271). Gaps: mounds and scars stop at the 6 m tile edge (the coarse ground has no such pattern); the
  sand-to-gravel boundary still follows the 0.5 m dressing grid in steps.
- Not driven with real mouse input yet: no input tool is installed (ydotool would need a system package).

R3 first slice 2026-12-13 on `claude/detail-levels` (tag playtest-2): near-field levels 5 mm to 6 m, 1 cm to 12 m,
2 cm to 20 m, 4 cm to 40 m, each the fine surface box-filtered to its spacing with the lost stone shade given back
(0.98, 0.95, 0.91; coarse ground MICRO_SHADOW 0.79), cross-faded per pixel over 2, 3, 4 and 8 m bands, new tiles
fading in over 30 frames. lod_ab.luau (ΔE between a level and the next where they meet, noon, three views):
1.1 to 2.5 against a 0.6 to 1.0 floor; point sampling was 2.6 to 4.9. Jumps at 1440p: worst frame 17.9 ms, GPU
p99 14.3 to 15.3 ms. Not yet tested at dusk or low sun (the shade factors are noon values). lod_pop and lod_seam
did not separate pops and seams from scene content; lod_ab is the measure.

G1 first slice 2026-12-13 on `claude/detail-levels` (tag playtest-3): layered ground on 2 cm columns over the wash
strata, slumping by relaxation with Culmann critical height for cohesive faces, dug and slumped ground loose (a
tenth of its cohesion), effort from lift plus handbook digging rates at 60 W (docs/decisions/0014). The spade: F or
a click while looking; a bite when empty, a throw when full. Tiles rebuild in place, the coarse mesh drops under
holes, the player stands on dug ground. dig.luau in bed sand: 6.2 to 6.8 s and about 3 L (5 kg) a bite, hole 30 cm
after six bites; worst frame 5.4 ms CPU, none over 50 ms. dig_walk.luau windowed: scenario 7 by its key, eye height
held at 1.65 m walking through the hole, worst frame interval 18.2 ms. Pavement over the Av silt hits caliche at
about 10 cm, which takes minutes a bite (true to life). Seen and fixed on the way: ripple crests curling into rings
far from the origin (generator 9). Seen, not yet fixed: bank faces render as a sawtooth of big facets (0.5 m mesh);
no ripples or stones on dug ground (correct for fresh spoil, but nothing yet rebuilds them).

G2 first slice 2026-12-13 on `claude/water`: shallow water on 5 cm cells over a 24 m window at 30 Hz, with
Manning friction, Green-Ampt infiltration, sediment carried and settled, excess-shear erosion handed to the layered
ground (docs/decisions/0015). Rain pools in dug holes. Key G (scenario 8) starts the tail of a flood down the wash,
30 L/s receding over half an hour; the water is drawn muddy from its carried silt and roughens with its speed. Test:
a dammed stream backs up 11 cm, overtops, lowers the crest 13 to 34 cm and cuts below. Stream run, headless 1080p:
60 fps, no frame over 50 ms, sim p99 14.1 ms, GPU p99 14.8 ms, deepest water 18 cm, deepest cut 25 cm. Not yet
done: the window following the player, soaked water feeding the ground's cohesion, dug ground rebuilding its dressing.

G3 first slice 2026-12-13 on `claude/water`: stones are Rapier rigid bodies (enhanced determinism), promoted from
scenery when the hands touch them, the ground goes from under them, a moving stone reaches them or the live link
places one, and demoted back to scenery when all rest (docs/decisions/0016). A promoted stone cuts its socket into
the layered ground; lifted out, it leaves the hollow. Key E: lift a stone of 25 kg or less, carry it, E again sets it
down where you look; heavier stones get a 90 N s shove. Tests: a dropped stone rests on the ground and demotes; a
cobble set on a slab stays, set overhanging it topples; hands lift a 2 kg cobble and set it down within 15 cm, a
shove leaves a tonne in place; digging under a stone brings it down; replays give identical poses. In game: a 1.8 kg
basalt cobble lifted, carried 3.5 m at walking pace and set on a boulder (rolled off its dome, rest in 1.3 s); the
323 kg boulder moves 1.5 cm under a shove; 60 fps, no frame over 50 ms. Fixed on the way: a quarter of the scenery
rocks were drawn buried (placement heights off the wash's generation grid, up to 1.8 m under the drawn ground), and
cobbles showed only a sliver (sunk to a fifth of their size; now a twentieth, about 40% of the height buried).
Not yet: stone sounds, stones in water, the player's body against stones.

G5 first slice 2026-12-13 on `claude/water`: footprints are ground state. Every footfall (moved from the sound code
into the simulation tick) presses a 27 by 10 cm sole into the layered ground, deeper at heel and ball, by what is
underfoot: dry sand 2 cm with half the volume pushed into a rim, damp sand 6 mm and crisp, wet sand or silt soft,
pavement 2 mm with its dressing kept, caliche nothing; fresh spoil 2.5 times deeper. The ground's relaxation then
softens a dry print to repose and leaves a damp one sharp. Test: dry print 1.5 to 3 cm with a rim, walls at or under
33° after settling; damp print 3 to 8 mm, unchanged by settling; caliche none, silt crust under 4 mm. In game: 4 s
walk along bed sand, prints 30 cm long, 13 to 18 mm deep, 6 mm rims, 0.72 m stride alternating; they read as
footprints at 17:30; 60 fps, no frame over 50 ms. Not yet: flattened plants, turned pebbles on pavement.

W5 front 2026-12-13 on `claude/water`: weather arrives from upwind (docs/decisions/0017). A front is set at a
distance and bearing and moves at 12 m/s; one profile of its distance gives cover, cloud base and top, rain, gust and
the wind's shift, mirrored in the shader so the line on the horizon is the one that arrives. The deck is drawn per
sky pixel (40 jittered steps over the clear-air LUT) and in the sky-view LUT that lights the ground; sun and moon
discs, stars and their glare go behind it; direct light takes its shadow; rain haze (0.25 R^0.63 /km) dims terrain
and sky. Key C brings a front 20 km out; scenario 9 faces one 9 km out at 15:00. Tests: profile order (seen, gust,
rain, clearing), wind from the front behind the line. In game, scenario 9: broken deck at 9 km (sun 85.8 klx), rain
core 31.6 mm/h with horizon lost in haze and the ground grey and shadowless; 59.3 to 59.8 fps at 1080p, no frame
over 50 ms. Gaps: deck base reads flat and smooth from below, no towers visible from under the deck, no rain streaks
near the eye, CPU sun_lux uses a rough cover factor.

Banks and walking 2026-12-13 on `claude/water` (docs/decisions/0018): the near field draws the channel cut itself
(`wash::Carve`, sampled on a 5 cm lattice per tile) instead of the 0.5 m samples' triangles, so cut banks run straight
and their strata lie in level bands; the coarse mesh sits 5 cm under the samples and lower in the cut. Test: the
half-height line of the steepest banks zigzags 2 cm against the triangles' 8 cm, and the coarse mesh stays under the
cut. Found on the way: a footprint beside a bank woke the generated bank to slump cell by cell (the game reached
49 GB and the kernel killed it); generated steps now stand and only what a change adds can slump (test: a print at
the foot of a 1 m sand step stays in its own cells). Each footprint also rebuilt the coarse mesh BLAS (60 to 120 ms);
now only moved vertices are sent. Bank walk, 20 s headless 1080p: 59.8 fps, no frame over 50 ms, 434 MB.

playtest-4 (PG2) tagged 2026-12-13 on 2f4cfab. pg2_dry_run.luau in the windowed game by its keys: stream (8, G),
a 10 cm spade bite (7, F), a cobble lifted and set down (E), a walk, the front from 9 km to the rain core
(9, Shift+] three times, 32 mm/h) and cleared (C); 59.9 fps, no frame over 50 ms, worst 39 ms.

PG1 called 2026-12-13 on 4d7a9c4. Full verify passes: GPU p99 14.1 ms, 0 darkness violations, shimmer p95 0.0145,
ΔE mean ≤ 0.59, replay 6/6 captures and 45/45 states. C1 still fails, with the judge at 9/9. The playtest goes ahead
anyway, as agreed. In progress on `claude/sparse-angular-stones`: rare large slabs, sparser angular stones, and
about half cover.

## Look against real photos (C1), first score 2026-12-13

A blind judge (a separate model run, told nothing about the game) picked the real photo in 6 of 6 pairs at 99%
confidence against Mojave wash and shrubland photos (docs/references/desert-wash.md). C1 wants 60% or less. The gaps,
biggest first, and what each means:

1. Plants. Stick-and-cube stand-ins against creosote and bursage: dense fine twigs, small leaves, grey-olive and
   straw colours, dead litter. New work (procedural shrubs), not rework; the wind sway (G4) carries over.
2. No distance. Real views have a mountain range on the horizon; ours ends in flat ground at 128 m under an empty
   sky. Terrain extent and far-field (R4, W3), planned but not started; it also changes how the sky meets the ground.
3. Ground material. Real ground is grey, dark-varnished and pink clasts packed in pale silt, each stone shaded and
   varied; ours is a two-tone beige speckle from per-vertex material, too warm and too uniform, with bright white
   sand patches. The micro-relief and tiles stay; clast colour, shape and shading need redoing (per-stone albedo,
   a rougher BRDF). The coarse ground's palette needs retuning against the photos. Moderate rework.
4. Plant density and size spread are too even; real flats have many small plants among few big ones. Generator tuning.
5. Sky looks paler and hazier toward the horizon than the deep blue in the photos. Check aerosol and display mapping
   against a photo's measured colours. Small.

Progress since (each checked side by side with the photos):

- Ground (gap 3), 2026-12-13, decision 0010: the display shows the adapted level at middle grey, which restored the
  photos' stone-to-silt contrast; per-stone colours sampled from the photos; angular stones in three sizes standing
  up to 1.5 cm proud, with sharp outlines from an edge field; textured ground out to 40 m in three tile levels
  (5 mm, 2 cm, 8 cm). Still off: stones a little light and soft, weak cast shadows and glints, the open ground too
  evenly mixed (the photos have gravel bands and sand runs).
- Distance (gap 2), 2026-12-13, decision 0011: far terrain from the same cascade out to 51 km, aerial perspective
  from the sky's own medium, far colour from slope and distance matched to the photos, and slope-driven valleys in
  the generator (v5). Still off: the ranges are rolling hills (steepest slopes about 26%) where real ranges are
  steep, gullied and grey (50 to 70%). Mountain-building at 1 to 20 km is R4/W3 work, before PG3.
- Sky and colour (gap 5), 2026-12-13, decision 0012: the sky's radiance matched measured clear-sky colour
  temperatures; the eye model gained chromatic adaptation to daylight, the Hunt effect and meter exposure (12.7%).
  The pavement close-up now matches o41's mean colour and brightness; the sky is deeper blue. Pavement stones are
  darker and greyer, about three quarters cover, with bare patches and stony bands (generator v6). Still off:
  less contrast than o41 (grey spread 0.18 against 0.27: its stones are bigger with deeper shadows).
- Rounds 3 and 4, 2026-12-13 (generator v7, decision 0013): stones got faceted, tilted tops standing up to 4 cm
  proud with a soft shoulder, the sky got desert aerosol (AOD 0.08), the display toe keeps hue so shadows are no
  longer navy, and the palette is warmer. The judge still picked the photo 9 of 9 (6 ground, 3 whole) both rounds.
  Colour and shading are no longer its main cues. What it names now is structure. Stones are one size and rounded,
  where real ones are angular with a few big slabs. Stones carpet the ground, where o41 and o42 show a continuous
  sand matrix with stones scattered in it. And plants and hills, as before. Next for the ground: angular fractured
  clast outlines, a long-tailed size distribution with sparse large slabs, and much lower cover (about 40%).
- Rounds 5 to 7, 2026-12-13: pavement is now angular stones scattered in silt, with a long-tailed size spread
  (rare slabs to 15 cm, cover about 0.6), convex tops inside fractured outlines, mottled faces, varied silt and a
  pale grit palette. The judge is still 6/6, with confidence down from 97 to 99% to 90 to 96%. Its cues now sit
  below the 5 mm vertex grid. The stones read as flat cut-outs with no surface texture, and the matrix lacks sand
  grain. Next (branch `claude/surface-detail`, untested) is sub-vertex surface detail in the shader: sand grains
  and pitted stone faces as a band-limited normal and albedo perturbation (decision 0014, to write once measured).
  Round 7 also said real o41 pavement packs denser than ours, so cover may go back up toward 0.7.
- Verify is stopped at Jeremy's request (2026-12-13). Don't restart it until he says so.
- Performance: frame stalls after camera jumps fixed (tile workers serialised on a lock); jumps hold 60 fps.
- Plants (gaps 1, 4): left as stand-ins. o13 shows creosote about as dense as ours, so no thinning.

Light, shadows, the eye, sound and the measurement tools are physics-checked and should stand.

## Milestones

| ID | Milestone | State | Evidence |
| --- | --- | --- | --- |
| T1 | Live link and change log | done 2026-12-12 | `scripts/check-live.sh` at 2560x1440 on the RX 9070 XT. Param, scene, light and time changes were on screen in 15 to 16 ms, and a shader file edit in 282 ms (B14: under 2 s). Replay matched 126 of 126 captured frames and 6 of 6 state checkpoints bit for bit, across a shader hot reload and a Luau script. |
| T2 | Telemetry | done 2026-12-12 | Idle live-link cost was 0.015 ms p99 and 0.039 ms max per frame (B13: under 0.5 ms). A 120-frame full-resolution clip held 60 fps, with a 16.7 ms maximum frame interval and no frame over 50 ms (B1). Frames and clips work from the final, radiance, depth and normal buffers; light probes, pixel probes, CPU and GPU timings and state hashes also work. |
| T3 | Hot shaders and compute on frames | done 2026-12-12 | `scripts/check-live.sh`: all four starter probes run live at 1440p and report (`probe.run name=shimmer|grain|delta_e|darkness`). Readings at dusk with a lamp: darkness audit clean (0 of 3.7 M pixels over bound); shimmer p95 0.33; grain rms 0.21 to 0.22 in all bands; ΔE mean 1.10, p95 3.6, luminance ratio 0.999 against a 128-frame reference. Motion vectors verified: with sky noise off, shimmer p95 stays at 0.0005 while turning and walking. Replay still matches 126/126 captures and 7/7 states, including a reference build. Thresholds and design in docs/decisions/0003. |
| T4 | Playtest kit | done 2026-12-12 | Dry run `scripts/luau/playtest_dry_run.luau`: a 78 m walk with 8 notes, a time change and a lamp. `lingerctl notes` built `batch.html` and `batch.md` with a path map, 2 places and 8 themes; every note has its view, planet time, sun, eye state, a half-resolution still and a 3 s clip. `check-live.sh` repeats it with two notes, and replay verified the note captures with the rest (188/188 captures, 8/8 states). Notes: N in the window, type, Enter; `#word` adds a tag; or `note.add` on the link. Voice notes wait for audio input (A1). |
| T5 | Workbench framework | not started | |
| F2 | Verification harness core | done 2026-12-12 | `scripts/verify.py`: 3 views x 4 times of day at 1440p. Budget: 60 fps in all 12 cases, no frame over 50 ms, GPU p99 2.4 to 3.8 ms (B1). Darkness: 0 violations in all 12, night with a lamp included (I5). Determinism: two replays reproduced 6/6 captures and 19/19 states over 5360 frames and ended in the live state; base world pinned in `check.sh`. Appearance at noon and dusk, tracked until R2/R3: ΔE mean 0.90 to 2.13, shimmer p95 0.15 to 0.24, grain rms 0.10 to 0.60. Runs after every merge to main; a nightly timer waits for Jeremy's go-ahead (docs/decisions/0004). |
| W1 | Deterministic generator slice | done 2026-12-12 | `crates/planet`: global pass on 98,304 cells in about 150 ms (plates, uplift, climate, drainage, erosion, biomes, astronomy) and a refinement cascade from 78 km to about 1 cm with exact parent constraint. Seed 1 puts the site in hot desert at 16.5° N, at the foot of a 950 m mountain front. Digests of every layer are pinned for two seeds and match in debug, release and native-CPU builds; CI checks them on x86-64 and aarch64. A clippy ban keeps libm out of generation. The game's ground now comes from the generator (docs/decisions/0005). |
| W5 (sky) | Sun, moon, stars and atmosphere | done 2026-12-12 | Sun, moon and stars from the save's astronomy; Hillaire atmosphere (Rayleigh, Mie, ozone, multiple scattering) lit by sun and moon; airglow; 9,000 seeded stars. Measured at seed 1 on flat ground: noon 121,000 lux (sun 113,000, sky 8,100), an hour before sunset 23,700, sunset 2,060, civil dusk 76, 19:00 1.35, 19:30 0.0043, moonless night 0.00045 lux before the airglow default rose to 2e-4. Darkness audit clean at noon, dusk and night; 60 fps, GPU p99 3.4 ms at 1440p. The weather front is still to do (docs/decisions/0006). |
| R1 | Light in physical units and the human eye | done 2026-12-12 | Eye model (S10) after Ferwerda 1996 and Pattanaik 2000: cone and rod thresholds, pigment bleaching with Rushton time constants, pupil, mesopic blend, blue shift, photon noise, CIE 146 glare (docs/decisions/0007). Carried kerosene lantern, 120 lm at 1,950 K (L key, `player.lamp`). Darkness audit clean in all 12 verify cases, night with the lantern included; 60 fps, GPU p99 5.4 ms. Dark adaptation measured over 40 real minutes with `scripts/eye_curve.py` (noon on sunlit sand, then a moonless night): cone plateau at 5.8 min, rod-cone break at 12.4 min, within half a log unit of the final threshold at 22.7 min, total drop 3.6 log units. That matches the classic Hecht and Hsia curves (break near 7 to 15 min, 3 to 4.5 log units) and passes. The "dark gully" check waits for a real gully (the seed 1 wash is 0.7 m deep). |
| W2 | Process-driven dressing | first slice 2026-12-12 | `crates/planet/src/wash.rs`: catchment by priority-flood routing on a 39 km cascade window (seed 1: 1.6 km², 13 m³/s design flood), hydraulic geometry (11 m wide, 0.7 m deep), a bending channel with braid bars, cut banks and point bars, bank strata (Av silt, caliche, debris-flow and sheetflood beds), Shields-limited clasts (≤ 0.22 m) coarser on bars, slumped boulders under cut banks, a varnished boulder lag on the fan, a drift line at the last flood's stage, and about 1,250 shrubs densest on the channel margins. Every placement has a label; `place.why` shows surface, strata and labels at any point. Pinned for seeds 1 and 77 (generator version 2). Still to do: a review by someone who knows geology (C17), and finer ground so banks and gravel read up close (R2). |
| G1 | Layered ground and digging | first slice 2026-12-13 | See Now. Tests: dry sand 33°, damp sand holds a wall, thrown damp spoil slumps under 45°, effort doubles with volume, caliche over 30x sand, deterministic. |
| G4 | Wind, vegetation sway, blowing sand | first slice 2026-12-12 | `crates/engine/src/wind.rs`: diurnal regional wind from the WSW with synoptic noise, terrain exposure (Winstral shelter plus ridge speed-up on a 4 m grid), log-law profile (z0 2 mm), frozen-turbulence gusts. Each shrub is a damped oscillator (about 1.4 Hz, lean about 10° at 10 m/s). Saltation flux in Owen and Kawamura form above u*t 0.26 m/s feeds a near-ground sand medium in the renderer (scattering and extinction, counted in the darkness bound). Late-afternoon default 4.7 m/s moves shrubs, not sand; 12 m/s gives u* 0.59 and 70 g/m/s. Sim CPU p99 0.31 ms. Still to do: ripples and moved sand that persists (S5), wind on dust and lamp flame, |
| A1 | Physically based sound | done 2026-12-12 | Synthesis chosen over samples (docs/decisions/0008). Every source is driven by the simulation: footsteps from walked distance, speed and the S2 material underfoot (sand, silt, gravel, pavement, caliche, rock, snapping drift); wind at the ear; rustle and Aeolian tones from the 8 nearest shrubs' crown wind; saltation hiss from the sand flux; Minnaert-bubble water (workbench only until PG2 water). Propagation is ray traced on the world's geometry and materials with ISO 9613-1 air absorption (matches the standard's table), feeding early reflections and an 8-line FDN. Slot canyon bench: RT60 1.1 s at 500 Hz, late field −6 dB; open sand: no late field (−62 dB); the seed-1 wash is open (−53 dB). Steps at the ear: gravel 51 dB, sand 37 dB, basalt thud near 250 Hz. Everything is carried in pascals; `audio.full_scale_pa` (2 Pa) is the playback calibration. Live link: `audio.state`, `audio.clip` (WAV plus octave bands), `audio.ir`, `audio.step`, `audio.water`, `player.input`; param `audio.bench` swaps in the slot canyon or open plain. Verify has an audio suite. Sim CPU p99 0.33 ms. Not yet heard by a person: the footstep tuning session (T5) settles the material table. |
| R2 | Near-field light and ground | first slice 2026-12-12 | One traced bounce of indirect light; Halton jitter with temporal accumulation (up to 256 samples; history kept by distance range and a noise-aware clamp); 1 cm ground tiles within 6 m from `planet::micro` (wind ripples, packed clasts, desert pavement; generator version 3, pinned), made visible on frame-counter-decided frames so replays match; coarse pavement and gravel take the tiles' mean albedo (docs/decisions/0009). verify --quick at 1440p: 60 fps, GPU p99 10.5 ms, darkness 0 violations, shimmer p95 0.0015 noon and 0.0025 dusk (gated now), ΔE mean 0.14 to 0.7, replay 2/2. Grain rescored (robust spread against a 1024-frame reference, still air, shaded interiors): 0.015 noon, 0.017 at 18:36, 0.047 at 19:18 with sky light only (tracked). Frame jitter is a non-repeating R2 sequence and the published image gets one edge-aware, albedo-divided filter pass. Still to do: a wider shade filter for late dusk; texture contrast still changes at the 6 m tile edge (R3); per-clast colour and a better BRDF. |
| F1 | Engine skeleton | mostly done | Frame loop, camera-relative f64 positions, ray query on the reference GPU, live link attached, and the stack written up in docs/decisions/0001. |

## What exists

- Playtest notes (N key or `note.add`) with still, clip and context; the session log also records the path once a second and every live request; `lingerctl notes` builds the batch view.
- Measurement kernels in `shaders/probes/` (hot reloaded; a new file is a new probe), a supersampled reference (`reference.build`), and motion, history and kernel-output buffers that `frame` can capture.
- A live link with 43 methods (`lingerctl help`): params, scene directives (rocks, boxes, shrubs, lights, time, weather), views, overlay management, shader status and reload, frames, clips, timings, probes, hashes, Luau scripts, and quit.
- A session log in `sessions/<time>/`. It holds every change with its frame and tick, the frame schedule, the SPIR-V of each pipeline swap, script sources, capture hashes, and state checkpoints every 300 frames. `linger --replay` verifies all of them.
- A renderer that ray-traces visibility, sun shadows, sky light, one bounce of indirect light and point lamps, in lux and cd/m², accumulated over jittered frames. S10 maps it to the display like a human eye.

## Known gaps

- Rock and shrub shapes are stand-ins. Far terrain is a static 51 km ring with no streaming, and the generated ranges are too gentle (R4, W3).
- Player and materials are placeholders (player.rs, scene.rs). S8 and S2 replace them. The stars are uniform (no galactic band yet).
- A bare lantern flame at hand height gives strong veiling glare that washes out the night sky. That is honest, and it is a PG1 question about the lamp.
- At late dusk (sky light only) shade carries fine grain, 0.047 against 0.02; tracked, not gated, until a wider shade filter pass (deferred with Jeremy's agreement).
- Textured ground ends at 40 m; from there to 128 m the 0.5 m mesh has the tiles' mean colour but no texture (C2, R3).
- Notes are text only. Voice needs audio input, which comes with A1.
- Dev time jumps settle the eye at once (`env.time`, `settle: false` to keep the eye's state); real play never jumps.
- GitHub CI is disabled (manual runs only) at Jeremy's request, 2026-12-13. `scripts/check.sh` and `scripts/verify.py` run locally before every merge; the CI job also needs `libasound2-dev` if it is turned back on.

# Status

Updated 2026-12-12.

## Now

The tooling for PG1 (T1 to T4) is done and verified. F2 (verification harness), W1 (generator slice) and the sky part of W5 are done too. Next are the tracks that lead to PG1: R1, W2, G4, A1 and R2.
The T3 probes already show the renderer's main gap for PG1: sky light at 4 rays per pixel with no temporal accumulation shimmers (p95 0.33 against a 0.02 threshold) and is grainy in shadow (rms 0.22 against 0.02). R1 and R2 must fix that.

## Milestones

| ID | Milestone | State | Evidence |
| --- | --- | --- | --- |
| T1 | Live link and change log | done 2026-12-12 | `scripts/check-live.sh` at 2560x1440 on the RX 9070 XT. Param, scene, light and time changes were on screen in 15 to 16 ms, and a shader file edit in 282 ms (B14: under 2 s). Replay matched 126 of 126 captured frames and 6 of 6 state checkpoints bit for bit, across a shader hot reload and a Luau script. |
| T2 | Telemetry | done 2026-12-12 | Idle live-link cost was 0.015 ms p99 and 0.039 ms max per frame (B13: under 0.5 ms). A 120-frame full-resolution clip held 60 fps, with a 16.7 ms maximum frame interval and no frame over 50 ms (B1). Frames and clips work from the final, radiance, depth and normal buffers; light probes, pixel probes, CPU and GPU timings and state hashes also work. |
| T3 | Hot shaders and compute on frames | done 2026-12-12 | `scripts/check-live.sh`: all four starter probes run live at 1440p and report (`probe.run name=shimmer|grain|delta_e|darkness`). Readings at dusk with a lamp: darkness audit clean (0 of 3.7 M pixels over bound); shimmer p95 0.33; grain rms 0.21 to 0.22 in all bands; ΔE mean 1.10, p95 3.6, luminance ratio 0.999 against a 128-frame reference. Motion vectors verified: with sky noise off, shimmer p95 stays at 0.0005 while turning and walking. Replay still matches 126/126 captures and 7/7 states, including a reference build. Thresholds and design in docs/decisions/0003. |
| T4 | Playtest kit | done 2026-12-12 | Dry run `scripts/luau/playtest_dry_run.luau`: a 78 m walk with 8 notes, a time change and a lamp. `lingerctl notes` built `batch.html` and `batch.md` with a path map, 2 places and 8 themes; every note has its view, planet time, sun, eye state, a half-resolution still and a 3 s clip. `check-live.sh` repeats it with two notes, and replay verified the note captures with the rest (188/188 captures, 8/8 states). Notes: N in the window, type, Enter; `#word` adds a tag; or `note.add` on the link. Voice notes wait for audio input (A1). |
| T5 | Workbench framework | not started | |
| F2 | Verification harness core | done 2026-12-12 | `scripts/verify.py`: 3 views x 4 times of day at 1440p. Budget: 60 fps in all 12 cases, no frame over 50 ms, GPU p99 2.4 to 3.8 ms (B1). Darkness: 0 violations in all 12, night with a lamp included (I5). Determinism: two replays reproduced 6/6 captures and 19/19 states over 5360 frames and ended in the live state; base world pinned in `check.sh`. Appearance at noon and dusk, tracked until R2/R3: ΔE mean 0.90 to 2.13, shimmer p95 0.15 to 0.24, grain rms 0.10 to 0.60. Runs after every merge to main; a nightly timer waits for Jeremy's go-ahead (docs/decisions/0004). |
| W1 | Deterministic generator slice | done 2026-12-12 (CI pending) | `crates/planet`: global pass on 98,304 cells in about 150 ms (plates, uplift, climate, drainage, erosion, biomes, astronomy) and a refinement cascade from 78 km to about 1 cm with exact parent constraint. Seed 1 puts the site in hot desert at 16.5° N, at the foot of a 950 m mountain front. Digests of every layer are pinned for two seeds and match in debug, release and native-CPU builds; CI checks them on x86-64 and aarch64. A clippy ban keeps libm out of generation. The game's ground now comes from the generator (docs/decisions/0005). |
| W5 (sky) | Sun, moon, stars and atmosphere | done 2026-12-12 | Sun, moon and stars from the save's astronomy; Hillaire atmosphere (Rayleigh, Mie, ozone, multiple scattering) lit by sun and moon; airglow; 9,000 seeded stars. Measured at seed 1 on flat ground: noon 121,000 lux (sun 113,000, sky 8,100), an hour before sunset 23,700, sunset 2,060, civil dusk 76, 19:00 1.35, 19:30 0.0043, moonless night 0.00045 lux before the airglow default rose to 2e-4. Darkness audit clean at noon, dusk and night; 60 fps, GPU p99 3.4 ms at 1440p. The weather front is still to do (docs/decisions/0006). |
| F1 | Engine skeleton | mostly done | Frame loop, camera-relative f64 positions, ray query on the reference GPU, live link attached, and the stack written up in docs/decisions/0001. |

## What exists

- Playtest notes (N key or `note.add`) with still, clip and context; the session log also records the path once a second and every live request; `lingerctl notes` builds the batch view.
- Measurement kernels in `shaders/probes/` (hot reloaded; a new file is a new probe), a supersampled reference (`reference.build`), and motion, history and kernel-output buffers that `frame` can capture.
- A live link with 43 methods (`lingerctl help`): params, scene directives (rocks, boxes, shrubs, lights, time, weather), views, overlay management, shader status and reload, frames, clips, timings, probes, hashes, Luau scripts, and quit.
- A session log in `sessions/<time>/`. It holds every change with its frame and tick, the frame schedule, the SPIR-V of each pipeline swap, script sources, capture hashes, and state checkpoints every 300 frames. `linger --replay` verifies all of them.
- A renderer that ray-traces visibility, sun shadows, sky light (noisy, with no denoiser yet) and point lamps, in lux and cd/m². It has a placeholder eye adaptation and display mapping.

## Known gaps

- The ground is generated, but the near field is a smooth alluvial plain: the wash and the rocky slope are not in the 256 m patch yet (W2). Rocks and shrubs are still scattered stand-ins, and the ground ends at 128 m from the site (R4, W3).
- Player and materials are placeholders (player.rs, scene.rs). S8 and S2 replace them. The stars are uniform (no galactic band yet) and the eye model is still the placeholder, so a jump to night is black until it adapts (R1).
- Shadow grain now counts pixels lit only by starlight when all sky samples are blocked; it is tracked, not gated, until R2.
- Sky lighting is 4 rays per pixel with no denoiser, so it is grainy. R1 and R2 will address it.
- Probe readings are luminance-weighted illuminance only. There are no spectral or scotopic values yet (S10).
- Notes are text only. Voice needs audio input, which comes with A1.
- The dry run found that a jump to dusk leaves the screen black for minutes, because the eye is still adapted to daylight (tau_dark 90 s). That is right for a real time skip, but R1 should decide how dev time jumps reset the eye.
- No CI yet. GitHub runners have no RDNA GPU, so CI could only run `scripts/check.sh`.

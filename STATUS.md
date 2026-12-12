# Status

Updated 2026-12-12.

## Now

T1 and T2 are done and verified. The next tooling milestones are T3 (hot shaders and compute on frames: probe kernels) and T4 (playtest kit).
F1 (engine choice write-up, ray-traced pass on the reference GPU) is mostly in place as T1 scaffolding.

## Milestones

| ID | Milestone | State | Evidence |
| --- | --- | --- | --- |
| T1 | Live link and change log | done 2026-12-12 | `scripts/check-live.sh` at 2560x1440 on the RX 9070 XT. Param, scene, light and time changes were on screen in 15 to 16 ms, and a shader file edit in 282 ms (B14: under 2 s). Replay matched 126 of 126 captured frames and 6 of 6 state checkpoints bit for bit, across a shader hot reload and a Luau script. |
| T2 | Telemetry | done 2026-12-12 | Idle live-link cost was 0.015 ms p99 and 0.039 ms max per frame (B13: under 0.5 ms). A 120-frame full-resolution clip held 60 fps, with a 16.7 ms maximum frame interval and no frame over 50 ms (B1). Frames and clips work from the final, radiance, depth and normal buffers; light probes, pixel probes, CPU and GPU timings and state hashes also work. |
| T3 | Hot shaders and compute on frames | partly done | Shader hot reload is done. Still to do: loading arbitrary probe kernels, plus the shimmer, shadow-grain, ΔE and darkness-audit probes. |
| T4 | Playtest kit | not started | |
| T5 | Workbench framework | not started | |
| F1 | Engine skeleton | mostly done | Frame loop, camera-relative f64 positions, ray query on the reference GPU, live link attached, and the stack written up in docs/decisions/0001. |

## What exists

- A live link with 38 methods (`lingerctl help`): params, scene directives (rocks, boxes, shrubs, lights, time, weather), views, overlay management, shader status and reload, frames, clips, timings, probes, hashes, Luau scripts, and quit.
- A session log in `sessions/<time>/`. It holds every change with its frame and tick, the frame schedule, the SPIR-V of each pipeline swap, script sources, capture hashes, and state checkpoints every 300 frames. `linger --replay` verifies all of them.
- A renderer that ray-traces visibility, sun shadows, sky light (noisy, with no denoiser yet) and point lamps, in lux and cd/m². It has a placeholder eye adaptation and display mapping.

## Known gaps

- World, sky, player and materials are placeholders (worldgen.rs, env.rs, player.rs, scene.rs). W1, W5, S8 and S2 replace them. Rocks are small and partly buried, and the ground patch ends at 120 m.
- Sky lighting is 4 rays per pixel with no denoiser, so it is grainy. R1 and R2 will address it.
- Probe readings are luminance-weighted illuminance only. There are no spectral or scotopic values yet (S10).
- No CI yet. GitHub runners have no RDNA GPU, so CI could only run `scripts/check.sh`.

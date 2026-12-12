# Status

Updated 2026-12-12.

## Now

Tooling track, T1 and T2 (live development link and telemetry). These come before any game POC. The work is on branch `claude/t1-live-link`.

- Stack chosen. See docs/decisions/0001-stack.md and 0002-live-link.md.
- Being built: Vulkan context, ray-query renderer (sun, sky and lamps in physical units), shader hot reload, parameter registry,
  scene directives with the dev overlay, Luau scripting, session log and replay, and telemetry (frames, clips, timings, light probes, state hashes).

## Milestones

| ID | Milestone | State | Evidence |
| --- | --- | --- | --- |
| T1 | Live link and change log | in progress | not yet run |
| T2 | Telemetry | in progress | not yet run |
| T3 | Hot shaders and compute on frames | not started | |
| T4 | Playtest kit | not started | |
| T5 | Workbench framework | not started | |
| F1 | Engine skeleton | partly done as T1 scaffolding (frame loop, camera-relative f64 positions, ray query) | |

## Known gaps

- World, sky, player and materials are placeholders (gen.rs, env.rs, player.rs, scene.rs). W1, W5, S8 and S2 replace them.
- No CI yet. GitHub runners have no RDNA GPU, so CI can only run the CPU checks.

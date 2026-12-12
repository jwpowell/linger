# 0002 Live link (S14, IF11)

Date: 2026-12-12. Status: accepted.

## Decision

- **Transport:** newline-delimited JSON requests and replies over TCP. The default is 127.0.0.1:47800, and `--link` binds another address for LAN playtests.
  Connection threads parse requests. The frame loop drains them with a non-blocking `try_recv`, so the idle cost is close to zero (B13).
- **Client:** `lingerctl`, a CLI that Claude runs from the shell. Images are written to files, and replies carry the numbers.
- **Changes:** typed, ranged parameters registered by each owner. Scene directives are applied by the owner into a tagged,
  removable dev overlay (I8, I17). Every change is logged with the frame it took effect on, and the tick for script changes.
- **Replay:** the log also stores the tick of every rendered frame, the SPIR-V of every pipeline swap, and the hash of every capture.
  A replay applies changes on the same frames and ticks, renders the same schedule, and checks the capture hashes. Temporal effects (eye adaptation) therefore match.
- **Scripting:** Luau, embedded through `mlua`. Scripts are coroutines that wait on frames or ticks and call the same methods as the CLI.
  Their changes are logged like any other change, so replays never re-run scripts. Luau has no file or network access,
  and `require` is removed. A per-resume time budget stops runaway scripts.
- **Telemetry:** pulled on request only. Captures are cropped and box-filtered on the GPU before readback, then encoded off the frame thread.
  PNG is used for display images and PFM for radiance and depth.

## Why Luau over Rhai

Coroutines are built in, which makes step-by-step experiments easy to write. It is fast, and it builds from source with cargo.
Rhai is pure Rust but has no coroutines, so every multi-step script would need a hand-written state machine.

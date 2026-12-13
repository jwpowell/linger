# Linger

Linger is a game about being in a natural place. It renders the few metres around the player as close to
real as possible, and pays for that with restrictions: walking speed only, small hand tools, and physics
and light that are never faked. Claude owns this repo and its technical decisions. Jeremy owns the product.

## Source of truth

Read the relevant sections before starting a milestone. They live in Claude Docs, so use the Claude Docs
connector to read them, not web fetch:

- Requirements (E, N, C ids): https://claude.ai/artifact/2wcJNGpbso4AMwTprxDFTX
- Architecture spec (S, IF, I, B, P ids): https://claude.ai/artifact/D5XpkSDsur1qkQYHbLsfzh
- POC milestone plan (T, F, R, G, W, A ids; playtest gates PG1 to PG3): https://claude.ai/artifact/HcX9zwPHxHaejQpXaaggxe

`STATUS.md` says where the work stands. `docs/decisions/` holds the technical decisions and why each was made.

## Commands

```sh
cargo build --release                  # first build compiles shaderc and Luau from source (~1 min)
scripts/check.sh                       # the gate: fmt, clippy -D warnings, unit tests. Must pass before every commit
scripts/check-live.sh                  # GPU checks for the T1 to T4 done-when lines; report in captures/checks/
scripts/verify.py [--quick]            # F2 suites (budget, darkness, appearance, determinism); merge gate only, see below
cargo run --release -p linger          # windowed dev build; live link on 127.0.0.1:47800
cargo run --release -p linger -- --headless --frames 600   # offscreen, no window
cargo run --release -p linger -- --replay sessions/<dir>   # replay a session log and verify capture hashes
cargo run --release -p lingerctl -- help                   # drive the running game (params, scene, frames, timings, scripts)
lingerctl script scripts/luau/dusk_lamp.luau --wait        # run a Luau experiment inside the game loop
lingerctl probe.run name=shimmer                           # T3 measurement kernel (shaders/probes/*.comp)
lingerctl notes [sessions/<dir>]                          # T4 playtest notes batch (batch.html, batch.md)
```

Sessions are written to `sessions/` and captures to `captures/`. Both are gitignored.

## Layout

- `crates/link`: IF11 transport (newline-delimited JSON over TCP) and its client. Has no engine dependencies.
- `crates/engine` (`linger` binary): the game. `gfx/` holds Vulkan, the renderer and shader hot reload. `devlink.rs` is S14.
  `worldgen.rs`, `scene.rs`, `env.rs` and `player.rs` are placeholders until the real S1, S5, S7 and S8 work replaces them.
- `crates/ctl` (`lingerctl`): command-line client for the live link.
- `shaders/`: GLSL compute shaders, compiled at runtime and hot reloaded. `common.glsl` holds the shared bindings.
- `scripts/`: the gate and live checks; `scripts/luau/` holds example in-game experiments.

## Rules the spec forces

These come from the architecture spec. Cite the id in a code comment where a rule shapes the code.

- Deterministic: the frame, simulation and generation paths are native code with no GC (P1). Base-world
  generation is a pure function of the seed (I1) and never uses wall-clock time, threads, or GPU floats to decide content (P4).
- One clock: planet time advances in fixed 1/60 s ticks, 1:1 with real time. Under load, cut spatial work. Never slow time (I7).
- Light comes only from registered sources, in physical units: lux, cd/m², lumens. No ambient fill (I5, I6).
- Only simulation changes the world (I8). Live-link directives go through the owning subsystem into the dev overlay (I17).
- Dev tooling stays behind the `dev` cargo feature and never ships (I16). Its idle cost stays under 0.5 ms per frame (B13).
- Every live change goes through the session log, so replays are exact. If you add a new kind of change, add it to `session::Change` and to replay.
- Logged floats must round-trip exactly (serde_json `float_roundtrip` is on). Never log a value you can't parse back bit for bit.

## How Claude works here

- Work in short-lived branches (`claude/<topic>`). Merge to `main` only with Jeremy's OK (see verify rule below), after `scripts/check.sh`
  passes and the milestone's done-when checks have been run and recorded. Push `main` and branches to `origin` freely.
- Make small, focused commits with imperative subjects (`Add clip capture to the live link`). Say why in the body when it isn't obvious.
- Prove a milestone with its done-when line from the plan. Turn that line into a test or a `scripts/` check,
  and record the measured numbers in STATUS.md. Never weaken or delete a test to make it pass.
- Reference first (Jeremy's rule). Before building or polishing anything visible, gather real photographs of the
  thing (licensed, listed in `docs/references/`), put the current frame next to them, and write down the gaps that
  matter most. Keep doing that side-by-side as the work goes, so a look problem surfaces in days, not after a
  milestone. Physics checks (lux, darkness, grain) do not replace looking at the real place.
- Checkpoints are status, never a stop (Jeremy's rule). Post a checkpoint or answer a side question, then keep
  working in the same turn. Only stop for the playtest itself or for something only Jeremy can do. While a long
  check runs (verify), do work that doesn't touch the binary or shaders it is using.
- Verify and main (Jeremy, 2026-12-13, replaces earlier cadence rules): never run `scripts/verify.py` while
  iterating. Quick checks (`scripts/check.sh`, a targeted probe) on commits, pushes and milestones are fine. The full
  verify runs only as the gate for a merge to `main`, and nothing merges to `main` without Jeremy's explicit OK,
  which he usually gives only at the end of a working session. Work lands on `claude/<topic>` branches until then.
- While Jeremy has the game open, leave `shaders/` and the built binary in this folder alone: the game hot-reloads
  shaders from here, so an edit lands in his session (2026-12-13). Keep that work on a branch (a worktree under
  `.verify/` if he agrees) and resume in this folder when his game closes.
  Before any GPU run or `lingerctl` call, check `ps` for a `target/release/linger` without `--headless`. If a
  headless launch fails with "Address already in use", his game holds port 47800: send it nothing.
- Measure with in-game kernels, not images (Jeremy, 2026-12-13): checks like smear, ghosting, shimmer and darkness
  are compute probes (`shaders/probes/`) that return numbers over the live link. Pull frames back to the model
  only where judgment needs eyes, such as side-by-side photo comparisons, and keep those small and few.
- Check visual changes yourself through the live link (frames, probes, timings) before asking Jeremy to look.
  Jeremy wants a few large playtests, not many small checks.
- Write the decision record in `docs/decisions/NNNN-title.md` when you choose between real alternatives.
  If a decision changes the architecture, propose the change to the spec as well.
- Update STATUS.md at the end of each work session: what's done, what's next, and anything unresolved.
- Ask Jeremy before installing system packages or using sudo. Download crates and tools into the project or ~/.cargo.
- Model choice (Jeremy's rule): Fable for architecture, Opus for principal development, Sonnet for well-scoped
  tasks such as doc edits or lookups. Pick the subagent model the same way.
- IMPORTANT: never use or copy code from ~/projects/place. Linger restarted from scratch on purpose.

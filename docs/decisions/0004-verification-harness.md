# 0004 Verification harness (F2)

Date: 2026-12-12. Status: accepted.

## Context

F2 asks whether the measurable requirements can be checked every night without a person:
appearance, determinism, darkness and budget suites that run on every build and post results.
GitHub runners have no RDNA GPU, so the GPU suites can only run on the reference machine.

## Decision

- `scripts/verify.py` runs the four suites on a headless 2560x1440 build over the live link, then
  replays the session it wrote twice. It writes `captures/verify/<stamp>/report.{json,md}` and appends
  one line per run to `captures/verify/history.jsonl` for trends. `--quick` runs one view at two times.
- Cases are fixed views (offsets from spawn) crossed with times of day (noon, afternoon, dusk, night
  with a 300 lm lamp). Before each case the eye is briefly given a fast dark-adaptation constant so
  readings don't depend on the previous case.
- Suites:
  - **budget (B1)**: at least 40 fps, no frame over 50 ms, GPU p99 under 25 ms in every case.
  - **darkness (I5)**: the T3 darkness audit finds no violations in any case.
  - **appearance**: ΔE and luminance against a 256-frame reference, shimmer and grain, at noon and dusk.
  - **determinism (P4, I1)**: both replays reproduce every capture and state checkpoint and end in the
    live run's final state; `check.sh` also pins the base world's hash for a fixed seed bit for bit.
- **Tracked, not gating**: a probe whose pass line belongs to a later milestone is measured and reported
  every run but does not fail it until that milestone claims it: shimmer (R2), grain (R1/R2), ΔE (R3,
  whose pass line is B11 at all sun angles). The list lives in `TRACKED` in the script; a milestone
  removes its entry when it lands, and from then on a regression fails the run.
- **When it runs**: Claude runs the full suite after every merge to `main` that touches the engine or
  shaders and records the result in STATUS.md, which covers "every build" for an agent-driven repo.
  An unattended nightly timer (a systemd user timer on the reference machine) is ready to add, but it
  needs Jeremy's go-ahead because it uses his GPU unattended; until then the suite is run on merge.

## Alternatives considered

- Rust test harness (`cargo test` with a GPU feature): keeps everything in Rust, but the suites drive a
  running game through the same link a playtester's requests use, which a script does more simply,
  and it keeps `check.sh` fast and GPU-free.
- Comparing frames against stored golden images: brittle under any intentional rendering change.
  Replay-based determinism and physical probes test the properties that matter instead.

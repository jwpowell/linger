# 0024: Determinism means the same build on identical machines

Date: 2026-12-14. Supersedes the cross-architecture parts of 0005 and 0016.

## Decision

Determinism (I1, P1, P4) means that the same build, run on this machine or an identical one at any later time,
reproduces the same planet and the same simulation bit for bit, whatever order tiles are asked for and on whatever
thread. Matching results across CPU architectures or C libraries is not a goal.

## Consequences

- The planet crate's clippy ban on libm and fused multiply-add is gone; so is Rapier's `enhanced-determinism`
  feature, which bought cross-platform bits with scalar maths.
- The aarch64 CI job is gone, and with it all CI (Jeremy, 2026-12-14). `scripts/check.sh` is the gate.
- The pinned digests (`crates/planet/tests/pinned.rs`) and the order test (`tile_order.rs`) are the check. The
  existing deterministic helpers (`det::cos_turn` and the rest) stay because replacing them would change the planet.

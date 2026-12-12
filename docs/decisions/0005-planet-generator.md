# 0005 Planet generator: crate, arithmetic, addressing and the cascade (W1)

Date: 2026-12-12. Status: accepted.

## Context

W1 asks whether one planet can generate bit-identically from kilometres down to centimetres:
a global pass at low resolution plus a refinement cascade for one region, with matching hashes on
two machines (I1, P4). The spec allows integer or fixed-point arithmetic, or strictly controlled
floating point on the CPU, and forbids GPU floats from deciding content.

## Decision

- **Its own crate**, `crates/planet` (`linger-planet`), with no engine, GPU or time dependencies.
- **Strictly controlled f64**, not fixed point. IEEE 754 add, subtract, multiply, divide and sqrt
  are exactly rounded on every target Rust supports, Rust never contracts to fused multiply-add on
  its own, and floor and integer conversions are exact. Library transcendentals (sin, exp, powf...)
  and `mul_add` are not portable, so `crates/planet/clippy.toml` bans them and the gate fails on
  any use. Latitude-dependent climate uses sin(latitude) = the y component directly; random
  directions use rejection sampling; the fractal falloff is a repeated multiply by a literal.
  Fixed point would give the same guarantee at much higher cost in clarity.
- **Addressing**: a cube-sphere with gnomonic projection. Level 0 has 128 cells per face edge
  (about 78 km); level k has 128·2^k, so every cell contains exactly four children. Level 19 is
  about 0.3 m at the site and level 21 about 1 cm.
- **Global pass** on level 0 (98,304 cells, about 150 ms): 12 to 20 plates by noisy nearest seed;
  uplift from boundary convergence by crust type; elevation from crust, uplift and noise;
  prevailing winds by latitude band carrying moisture inland with rain-out on rising ground;
  latitude-band rainfall; priority-flood drainage and discharge; eight rounds of stream-power
  erosion; temperature by latitude and lapse rate; a Whittaker-style biome table. Astronomy is
  drawn from narrow ranges around Earth's.
- **Refinement cascade**: each level is the quadratic B-spline (Chaikin) subdivision of the level
  above, plus Gaussian detail scaled by roughness and by 2^(-0.75·k), then corrected so every 2x2
  block averages exactly to its parent. A cell's value depends only on its address and the seed,
  never on the window requested, which the tests check. Below level 6 the inherited relief relaxes
  toward a bare-ground roughness; W2 replaces that with roughness from process and material.
- **Site**: the search prefers a hot-desert cell on a mountain front, away from face edges, then
  the foot of the steepest slope inside it at about 600 m. The engine samples a 256 m patch at
  0.5 m in the site's local east-up-south frame.
- **Proof**: `crates/planet/tests/pinned.rs` pins digests of every layer for two seeds. CI runs it
  on x86-64 and aarch64 runners; passing on both is the W1 done-when. Locally it also passes in
  debug, release and `-C target-cpu=native` builds.

## Consequences

- Any intended change to generated content bumps `GENERATOR_VERSION` and repins in the same commit.
- Cascade windows at level 1 and finer may not cross a face edge yet; the site search avoids edges.
  Streaming (W3) needs the cross-face stencil.
- The 256 m patch shows a smooth alluvial plain; the rocky slope is kilometres away. W2 must put a
  wash and its slope inside the near field by process, and R4 must show the far terrain.

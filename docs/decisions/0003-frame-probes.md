# 0003 Measurement kernels on frames (T3)

Date: 2026-12-12. Status: accepted.

## Context

T3 asks for compute kernels that read the final image, radiance, depth, motion and history buffers
and return numbers or images, with four starter probes: temporal shimmer, shadow grain spectrum,
luminance and ΔE against a supersampled reference, and a darkness audit. PG1's entry checks use
the shimmer, grain and darkness probes, and R2 and R3 track their numbers.

## Decision

- **A kernel is one GLSL file**, `shaders/probes/<name>.comp`, compiled and hot reloaded by the same
  watcher as the render shaders and swapped in as pipeline `kernel:<name>`. It shares the renderer's
  descriptor set, so it can read every buffer. A new file is a new probe with no Rust change:
  `probe.run name=<file>` returns its raw partial sums and histogram.
- **Output is fixed and small**: a 4096-bin u32 histogram plus two vec4 partial sums per 8x8
  workgroup, read back with the frame's other results and summed on the CPU in f64, plus a free
  rgba32f kernel image that `frame source=kernel` captures. Sums in a fixed order keep results
  deterministic (no float atomics).
- **History costs nothing when idle**: last frame's radiance is copied only while a run needs it.
  Motion vectors (camera only; objects don't move yet) are written by the render pass every frame.
- **The reference** is accumulated over N frames with Halton(2,3) sub-pixel jitter of the primary ray,
  plus the renderer's own per-frame sky sampling. Building it changes rendered frames, so it is a
  logged change (`Change::Reference`) and replays exactly. Kernel runs change nothing but the kernel
  image, so they are not logged and kernel captures are left out of replay verification.
- **ΔE** compares the frame and the reference after the same display mapping (this frame's exposure
  and filmic curve), in CIELAB D65, with CIEDE2000. The formula was checked against Sharma, Wu and
  Dalal's test pairs in a port of the shader code.
- **The darkness audit** bounds each pixel by its sources, not by the renderer's own integration: a
  surface's radiance in any channel is at most max-albedo/π times the full sun, π times the brightest
  sky radiance, and every lamp's unoccluded inverse-square illuminance. The normal image's w channel
  carries max albedo (−1 for sky) for this and for the grain probe.
- **Grain** measures noise in irradiance (L·π/albedo), which should be smooth across a surface:
  log E at a pixel minus the mean of its four neighbours 1, 2, 4 and 8 px away, using neighbours on the
  same surface only, in shadow only (E below a quarter of the sun's illuminance).

## Provisional thresholds

These are starting points; PG1 tuning may move them, and any move is recorded here.

| Probe | Pass when | Why |
| --- | --- | --- |
| shimmer | p95 of frame-to-frame change in log luminance ≤ 0.02 | about 2%, near the luminance discrimination threshold; pixels 100x darker than adaptation are clamped |
| grain | rms ≤ 0.02 in every band | the same 2% on shadowed irradiance |
| delta_e | mean CIEDE2000 ≤ 2 and luminance ratio within 5% | B11 |
| darkness | no violations (0.1% tolerance) | I5 |

## Alternatives considered

- Kernels written in Rust on CPU readbacks: simple, but a 1440p float readback per frame breaks B1
  during a run, and kernels could not be hot reloaded.
- A separate descriptor layout for kernels: cleaner isolation, but kernels need every buffer the
  renderer has, so sharing the layout costs nothing and keeps one binding table in common.glsl.

# 0001 Language, graphics API and shaders

Date: 2026-12-12. Status: accepted.

## Decision

- **Rust** for the game and tools, as a cargo workspace.
- **Vulkan 1.3** through `ash`, using `VK_KHR_ray_query` and `VK_KHR_acceleration_structure` for hardware ray tracing.
  Windowing uses `winit`, and memory uses `gpu-allocator`.
- **GLSL compute shaders**, compiled at runtime by the `shaderc` crate. It is built from source, so no system package is needed.

## Why

- P1 asks for native code with deterministic memory management. Rust meets that, keeps a large, long-running
  simulation memory-safe, and makes determinism easier to audit (no hidden global state, explicit floats).
- P2 asks for an explicit API with hardware RT and compute on RDNA 4. Vulkan is that API on Linux, where development happens,
  and on Windows, where the game targets. RADV on the reference RX 9070 XT exposes ray query.
- P8 asks for runtime shader compilation in dev builds. shaderc gives the same compiler in the game as at build time,
  so a hot-reloaded shader is exactly the shipping one.
- Every render pass is a compute shader, for now, using ray query. That keeps hot reload and frame capture uniform.
  A raster or RT-pipeline pass can be added later behind the same bindings if profiling calls for it.

## Ruled out

- A licensed engine (Unreal, Godot). P5 expects terrain, streaming, persistence and lighting to be custom anyway,
  and live overlay and determinism control are harder inside an engine.
- C++. It is equally capable, but costlier to keep safe in a codebase written mostly by an agent.
- wgpu. It has no hardware ray tracing on stable, and it hides the control we need for timestamps, capture and RT.
- Slang. It is a strong option for later, but it needs an SDK download. GLSL with ray query covers T1 to R2. Revisit at R1 or R2.

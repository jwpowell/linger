# 0009: Near-field light and ground (R2, first slice)

Date: 2026-12-12. Status: accepted.

## Context

After R1 the renderer traced 4 sky rays per pixel with no history. T3's probes put shimmer at
p95 0.33 and shadow grain at 0.22 against 0.02 thresholds, there was no indirect light at all, and
the ground was a 0.5 m mesh with per-vertex materials. R2 asks for a near field that reads as real
up close, at 60 fps, without breaking the darkness audit (I5) or replay (I1, P4).

## Decisions

**One bounce of indirect light, traced.** `indirect_illuminance` in `common.glsl` sends cosine
rays from the shaded point, finds the next surface with `trace_surface` and lights it with the same
sources as the primary hit (sun, moon, sky, stars, lamps). One bounce carries most of the energy on
dry ground (albedo 0.2 to 0.5); a second would cost a full frame of rays for a few percent. Rejected:
screen-space GI (misses everything off screen, which on open ground is most of it), irradiance
probes (would blur the 1 cm ground and leak light into shade).

**Temporal accumulation with sub-pixel jitter.** Each frame samples a Halton (2, 3) position in the
pixel; `accumulate.comp` blends it into a reprojected history, up to 256 samples. Three choices
matter:

- Motion vectors are for the pixel centre with the jitter taken out, so a still view reprojects onto
  itself instead of resampling (and blurring) its history every frame.
- A history pixel keeps the range of view distances its samples have hit, and a history is kept when
  that range overlaps the distances this frame's 3x3 samples hit. Testing one distance (the first
  version) reset every silhouette pixel each frame, because jittered samples of a stem against the
  sky or ground alternate between surfaces; those pixels never converged and read as aliased,
  flickering edges and as grain.
- The neighbourhood clamp is widened by the history's own sample spread (a second moment kept per
  pixel). In deep shade a whole 3x3 block of single samples can read zero, and a clamp from it alone
  wiped the history. Real light changes still move the samples by more than their spread.

Rejected: a learned or vendor denoiser (not deterministic across drivers, P4 for captures; opaque).

The publish of the accumulated result into `img_radiance` is a second dispatch: writing it in the
first raced with neighbourhood reads and broke replay.

**1 cm ground tiles around the player.** `nearfield.rs` keeps up to 64 tiles of 2 m at 200 x 200
quads within 6 m, built on two worker threads from `planet::micro` (ripples, packed clasts, desert
pavement), and makes each visible on a frame decided by the frame counter (request frame + 20, one
upload per frame) so replays match. Tiles sit 4 mm above the coarse mesh and never dip under it.
Micro-relief is part of the base world (generator version 3, pinned).

**Coarse ground keeps the tiles' average colour.** Pavement and gravel on the coarse mesh take the
area-weighted albedo of the clasts and matrix that the tiles show (`aggregate_albedo`), so the tile
edge at 6 m does not change brightness (C2). Texture contrast still changes there; that is R3.

## Probe changes

- **Darkness bound.** Jitter and reprojection put a neighbour's light into a pixel, and bounce light
  can exceed direct light by 1 / (1 - albedo). The bound now uses the 3x3 maximum albedo and divides
  irradiance by (1 - the scene's highest albedo).
- **Grain.** The old metric compared each pixel with its neighbours; on a near-converged image it
  still read 0.05 to 0.16, because it was counting real texture. It now compares with the
  supersampled reference, in shade, away from silhouettes, chooses shade pixels by the reference's
  irradiance (so noise doesn't pick them) and subtracts the reference's own sampling variance (its
  second moment is now stored). `verify.py` restarts the frame's history after the reference build
  and lets it converge for 6 s, since a frame that shares samples with the reference looks better
  than it is.

## Results (verify --quick, 1440p, RX 9070 XT)

GPU p99 10.5 ms at noon (was 5.5 before R2), 60 fps, no frame over 50 ms. Darkness 0 violations.
Shimmer p95 0.0015 noon, 0.0025 dusk (was 0.0185 and 0.0385 with the first accumulation, 0.33 before
R2): now gated. ΔE mean against the reference 0.14 noon, 0.5 to 0.7 dusk. Replay 2/2 captures.

## Open

Shadow grain is still above threshold: 1 px rms 0.07 to 0.08 at noon and 0.02 to 0.03 at dusk, with
the 2 and 4 px bands at 0.02 and 0.007. It is white, per-pixel noise from the single bounce ray in
sunlit-ground shade. Next: filter the indirect term spatially, guided by depth, normal and albedo,
before it is accumulated. Grain stays tracked until then.

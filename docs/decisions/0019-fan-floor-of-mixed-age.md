# 0019: The fan floor is a patchwork of young gravel and old pavement; edges blend by distance and slope

Date: 2026-12-13. Status: accepted.

## Context

After PG2 Jeremy asked for "less pavement and more rocks, sand, pebbles, dirt organically making up
the desert floor". He also asked for better transitions from pavement to wash sand and to the edge of
the gully. The fan outside the channel was one surface, desert pavement: dark varnished chips set
flush in pale silt, at the same density everywhere. Next to ground-level photos
(docs/references/desert-floor.md: f02, f04 to f06), it read as a mosaic of decals.

Two kinds of edge looked wrong:

- Gravel stopped at the wash sand along the line between 0.5 m samples.
- Gentle inner banks, 3 to 4 m wide, showed as a flat band of exposed stratum. Its edges were
  sawtoothed, because the near field took "bank" from the nearest sample.

## Decision

- **Fan surfaces have an age.** `Micro` reads a "young" field (0 to 1) on the pavement:
  - The field is lobes tens of metres long down the fan and 5 to 15 m across. Swales are always
    younger than the bars between them. Most of the floor comes out young or middling.
  - Each clast belongs to the young or the mature population by the field at its centre, so where
    lobes meet the two populations interleave stone by stone.
  - **Young stones** are rounder, rise above the sand (buried by a tenth of their height) and take
    a mixed palette of tan, grey, white, rust and a few dark. Young ground has no slabs, and its
    cobbles crowd the bar crests.
  - **Mature stones** are the old pavement: varnished, flat and set in by a quarter.
  - The fines between stones blend from silt to sand with the same field.
- **Distance to the bed sand.**
  - `wash::SandEdge` is a signed chamfer distance to the edge of the bed sand, on the patch grid.
  - Within about a metre of the sand, plus a ragged 0.35 m of noise, gravel thins and sand fills
    between the stones.
  - Pebbles lie out on the sand: up to 60% of cells near the edge, and about 1% further in.
- **Strata show only on steep faces.** A face steeper than about 31° (with a little noise) shows
  its strata, whatever the sample said. A gentler "bank" sample is mantled ground: it takes the fan
  surface and blends into the sand by distance. The boundary follows a contour of the analytic
  cut, so it is smooth.
- **Filtering.** The far tile level filters each vertex with 3 × 3 samples, up from 2 × 2. Paler
  stones among dark ones raised its aliasing error to 0.63 of the filtered ground's spread, and R3's
  test allows 0.5.

GENERATOR_VERSION goes to 10, and the micro hashes are re-pinned. Base-world generation (the
layered ground's pin) is unchanged.

## Alternatives

- **Blend whole surfaces with a noise mask at the edges.** This draws blobs of one surface inside
  another. Real edges thin stone by stone.
- **Keep one surface and tune pavement density.** This cannot give both the varnished patches and
  the loose sandy gravel the photos show on the same fan.
- **Overhanging, undercut banks (f07).** These need geometry that is not a heightfield, so they
  are left for later.

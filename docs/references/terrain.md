# Terrain reference: real land the region is measured against (W6)

The generated region's shape is checked against public 1 m lidar, as the photo sheets check materials.
`scripts/terrain_stats.py` computes the same numbers for a GeoTIFF and for a region solve
(`RAW=out.f32 cargo run --release -p linger-planet --example region_solve -- regions/mojave-block.json 512`),
on the same grid spacing. Lidar tiles live in `captures/lidar/` (gitignored); 3DEP data is public domain.

## Sources

| Tile | What it holds | Source |
|---|---|---|
| x52y402 | Black Mountains front above Badwater, Death Valley: a fault-bounded range front, fans and the salt pan (UTM 11N, 520–530 km E, 4010–4020 km N) | USGS 3DEP 1 m, project CA_FEMAR9Southeast_D24, found with the TNM Access API (`tnmaccess.nationalmap.gov/api/v1/products`, dataset "Digital Elevation Model (DEM) 1 meter") |

More tiles (a back-tilted slope, a range with a bajada on both sides) are to be added before the numbers below are
treated as ranges rather than one sample.

## Numbers at 60 m (band B's spacing)

Slope is rise over run by steepest descent. Slope–area: median slope of cells in log bins of contributing area from
2×10⁴ m². Drainage density counts cells above that area as channel.

| Measure | x52y402 (real) | Region, 2026-12-13 | Target |
|---|---|---|---|
| Slope p10 / p50 / p90 / p99 | 0.07 / 0.32 / 0.72 / 1.04 | 0.01 / 0.28 / 0.97 / 1.05 | within 0.1 of real at p50, p90, p99 |
| Share steeper than 0.5 / 0.7 | 0.29 / 0.11 | 0.34 / — | within 0.05 |
| Slope at 2.8×10⁴ / 5.4×10⁴ / 1.1×10⁵ m² | 0.28 / 0.20 / 0.15 | 0.34 / 0.11 / 0.08 | within 30% |
| Concavity (slope–area exponent) | 0.32 | 0.30 | 0.3 to 0.6 (the real tile mixes fan and range) |
| Drainage density (km/km²) | 5.9 | 5.0 | within 25% |
| Channel spacing (m) | 85 | 99 | within 25% |

Read: the region's slope spread is right at the top end (critical slopes now 0.6 to 1.05 by rock) but too wide at
the bottom (too much near-flat ground: the playa and the low-gradient bajada take more of the region than of this
tile) and too steep at p90 (scarp faces). Mid-size channels are about half as steep as real ones: the solver drops
from hillslope to channel too abruptly. Next: compare at 10 m and 1 m once band C exists, and add tiles.

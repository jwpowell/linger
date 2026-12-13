//! Near-field micro-relief (R2): the centimetre-scale shape of each surface the wash dressing
//! chose: wind ripples on loose sand, packed clasts on gravel bars and desert pavement, and crumbly
//! silt on bank faces. Like the rest of generation it is a pure function of the seed and position,
//! built from exact IEEE operations only (P4, I1): no transcendental functions.

use crate::det;
use crate::wash::Surface;

const T_RIPPLE: u64 = 0x5249_5050;
const T_RIPPLE_WARP: u64 = 0x5249_5057;
const T_RIPPLE_FADE: u64 = 0x5249_5046;
const T_CLAST: u64 = 0x434c_4153;
const T_FINE: u64 = 0x4649_4e45;
const T_SILT: u64 = 0x5349_4c54;
const T_PATCH: u64 = 0x5041_5443;

/// What the micro-relief puts at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MicroSample {
    /// Height above the dressed ground (m); may be slightly negative in ripple troughs.
    pub dh: f64,
    /// A clast (pebble or cobble) surface rather than the sand or silt between clasts.
    pub clast: bool,
    /// Identity of the clast, for its lithology and colour (0 when not a clast).
    pub clast_id: u64,
    /// Signed distance to the nearest clast outline (m): negative inside a clast. Lets a renderer
    /// draw outlines sharper than its vertex spacing. 1.0 where there are no clasts.
    pub edge: f64,
}

/// The micro-relief generator for one site.
pub struct Micro {
    pub seed: u64,
    /// Unit vector the prevailing (sand-moving) wind blows toward, in (x, z).
    pub toward: [f64; 2],
    /// Largest clast the bankfull flood can move (m), from the wash's Shields estimate.
    pub max_grain_m: f64,
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One clast population: cell size (m), clast radius as a fraction of the cell, flattening, the
/// share of cells left empty, and a hash tag.
#[derive(Clone, Copy)]
struct Pack {
    cell: f64,
    fill: f64,
    flat: f64,
    empty: f64,
    tag: u64,
}

/// How much the share of empty cells swings from patch to patch (about 1.5 m across): bare silt
/// openings and denser stony bands, as both the pavement and the wash photos show, instead of an
/// even mix everywhere.
const PATCHINESS: f64 = 0.15;

/// Unit normals of a regular hexagon; each clast turns and bends them into its own outline.
const HEX: [[f64; 2]; 6] = [
    [1.0, 0.0],
    [0.5, 0.866_025_403_784_438_6],
    [-0.5, 0.866_025_403_784_438_6],
    [-1.0, 0.0],
    [-0.5, -0.866_025_403_784_438_6],
    [0.5, -0.866_025_403_784_438_6],
];

impl Micro {
    pub fn sample(&self, surface: Surface, x: f64, z: f64) -> MicroSample {
        match surface {
            Surface::BedSand => MicroSample { dh: self.ripples(x, z), clast: false, clast_id: 0, edge: 1.0 },
            Surface::BarGravel => {
                // Bars: clasts up to about a third of the floodable size, over pebbles and granules,
                // with sand showing between (the bar-gravel photos in docs/references).
                let coarse = (self.max_grain_m * 0.3).clamp(0.03, 0.15);
                self.clasts(
                    x,
                    z,
                    &[
                        Pack { cell: coarse, fill: 0.55, flat: 0.55, empty: 0.45, tag: T_CLAST },
                        Pack { cell: 0.03, fill: 0.5, flat: 0.55, empty: 0.25, tag: T_CLAST ^ 0x31 },
                        Pack { cell: 0.012, fill: 0.5, flat: 0.5, empty: 0.3, tag: T_FINE },
                    ],
                )
            }
            Surface::Pavement => {
                // Pavement: one layer of flat-lying angular stones in pale silt that shows between
                // them (o41, o42 in docs/references). A long-tailed size spread: rare flat slabs up
                // to about 15 cm, a scatter of 5 to 8 cm stones, most 1 to 3 cm, about half cover.
                self.clasts(
                    x,
                    z,
                    &[
                        Pack { cell: 0.26, fill: 0.55, flat: 0.3, empty: 0.85, tag: T_CLAST ^ 0x52 },
                        Pack { cell: 0.11, fill: 0.6, flat: 0.6, empty: 0.6, tag: T_CLAST ^ 0x50 },
                        Pack { cell: 0.035, fill: 0.6, flat: 1.0, empty: 0.6, tag: T_CLAST ^ 0x51 },
                        Pack { cell: 0.015, fill: 0.55, flat: 1.0, empty: 0.7, tag: T_FINE ^ 0x50 },
                    ],
                )
            }
            Surface::Bank => {
                let n = det::fbm3(self.seed, T_SILT, [x * 25.0, z * 25.0, 0.5], 1.0, 3);
                MicroSample { dh: 0.003 * n, clast: false, clast_id: 0, edge: 1.0 }
            }
        }
    }

    /// Impact ripples. Wavelength near 8.5 cm (set by the saltation hop length), height index about
    /// 18, crests across the wind with a gentle stoss and a steeper lee. Crests wander, fork and
    /// fade out, as ripples on a real bed do.
    fn ripples(&self, x: f64, z: f64) -> f64 {
        let [tx, tz] = self.toward;
        let along = x * tx + z * tz;
        let across = -x * tz + z * tx;
        let lam = 0.085 * (1.0 + 0.12 * det::value3(self.seed, T_RIPPLE, [across * 1.5, along * 1.5, 0.0]));
        let warp = 0.9 * det::fbm3(self.seed, T_RIPPLE_WARP, [across * 2.5, along * 0.8, 0.0], 1.0, 2);
        let phase = along / lam + warp;
        let f = phase - phase.floor();
        let s = if f < 0.7 { f / 0.7 } else { (1.0 - f) / 0.3 };
        let s = s * s * (3.0 - 2.0 * s);
        let fade = smoothstep(-0.4, 0.2, det::fbm3(self.seed, T_RIPPLE_FADE, [x * 0.8, z * 0.8, 0.0], 1.0, 2));
        (s - 0.5) * (lam / 18.0) * fade
    }

    /// Packed clasts from several populations, the highest surface winning. Each clast is an
    /// angular outline (a hexagon turned, bent and stretched its own way) whose faces rise steeply
    /// to a tilted top, set into the matrix by a quarter of its height, so its facets catch the light.
    fn clasts(&self, x: f64, z: f64, packs: &[Pack]) -> MicroSample {
        let mut best = MicroSample { dh: 0.0, clast: false, clast_id: 0, edge: 1.0 };
        // Outside every clast: how far to the nearest one's outline.
        let mut gap: f64 = 1.0;
        for p in packs {
            let (cx, cz) = ((x / p.cell).floor() as i64, (z / p.cell).floor() as i64);
            for j in -1..=1 {
                for i in -1..=1 {
                    let h = det::hash(self.seed, p.tag, cx + i, cz + j, 0, 0);
                    // Patchiness, read at the cell's centre so a clast is wholly there or not.
                    let (ccx, ccz) = (((cx + i) as f64 + 0.5) * p.cell, ((cz + j) as f64 + 0.5) * p.cell);
                    let patch = det::value3(self.seed, T_PATCH, [ccx * 0.7, ccz * 0.7, 0.0]);
                    if det::unit(det::mix(h ^ 7)) < p.empty + PATCHINESS * patch {
                        continue;
                    }
                    let px = ((cx + i) as f64 + 0.2 + 0.6 * det::unit(h)) * p.cell;
                    let pz = ((cz + j) as f64 + 0.2 + 0.6 * det::unit(det::mix(h ^ 1))) * p.cell;
                    let r = p.cell * p.fill * (0.55 + 0.45 * det::unit(det::mix(h ^ 2)));
                    // Long axis direction (a, b) and elongation.
                    let (ua, ub) = (det::unit(det::mix(h ^ 3)) * 2.0 - 1.0, det::unit(det::mix(h ^ 5)) * 2.0 - 1.0);
                    let len = (ua * ua + ub * ub).sqrt().max(1e-6);
                    let (a, b) = (ua / len, ub / len);
                    let e = 1.0 + 0.6 * det::unit(det::mix(h ^ 4));
                    let (dx, dz) = (x - px, z - pz);
                    if dx * dx + dz * dz >= r * r * e * e * 1.6 {
                        continue;
                    }
                    let (l1, l2) = ((dx * a + dz * b) / e, -dx * b + dz * a);
                    // Outline: the farthest of six bent faces.
                    let mut m: f64 = 0.0;
                    for (k, n) in HEX.iter().enumerate() {
                        let bend = det::unit(det::mix(h ^ (16 + k as u64))) - 0.5;
                        // Fractured, not worn: faces bent far and set at very different reaches,
                        // so outlines have sharp corners and uneven sides (blind test round 4: "blobby").
                        let (nx, nz) = (n[0] - bend * n[1], n[1] + bend * n[0]);
                        let nl = (nx * nx + nz * nz).sqrt();
                        let reach = 0.6 + 0.8 * det::unit(det::mix(h ^ (32 + k as u64)));
                        m = m.max((l1 * nx + l2 * nz) / (nl * reach));
                    }
                    if m >= r {
                        gap = gap.min(m - r);
                        continue;
                    }
                    // A convex top inside an angular outline: o41's stones are fractured in plan
                    // but weathered round on top, so light rolls across each one from a lit
                    // shoulder to a shaded side. Flat facets read as pasted chips (blind test
                    // round 5); a crease shimmers (verify, dusk 0.0205). A small tilt stays.
                    let q = m / r;
                    let (tx, tz) = (det::unit(det::mix(h ^ 8)) - 0.5, det::unit(det::mix(h ^ 9)) - 0.5);
                    let tilt = 0.3 * (l1 * tx + l2 * tz) / r;
                    let knee = (1.0 - q * q).max(0.0).sqrt();
                    let top = r * p.flat * ((knee + tilt).max(0.0) - 0.25);
                    if top > best.dh {
                        // Bit 1 marks grit (the sub-centimetre population), which takes its own palette.
                        let grit = if p.cell < 0.02 { 2 } else { 0 };
                        best = MicroSample { dh: top, clast: true, clast_id: (h & !3) | grit | 1, edge: m - r };
                    }
                }
            }
        }
        if !best.clast {
            best.edge = gap;
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Micro {
        Micro { seed: 1, toward: [0.94, 0.34], max_grain_m: 0.22 }
    }

    #[test]
    fn ripples_have_the_right_size_and_run_across_the_wind() {
        let g = m();
        // Along the wind the relief cycles about every 8.5 cm; across it, it changes slowly.
        let (mut along, mut across) = (0.0, 0.0);
        for k in 0..400 {
            let s = k as f64 * 0.005;
            let a0 = g.sample(Surface::BedSand, s * 0.94, s * 0.34).dh;
            let a1 = g.sample(Surface::BedSand, (s + 0.005) * 0.94, (s + 0.005) * 0.34).dh;
            let c0 = g.sample(Surface::BedSand, -s * 0.34, s * 0.94).dh;
            let c1 = g.sample(Surface::BedSand, -(s + 0.005) * 0.34, (s + 0.005) * 0.94).dh;
            along += (a1 - a0).abs();
            across += (c1 - c0).abs();
        }
        assert!(along > 3.0 * across, "along {along} across {across}");
        let max = (0..2000).map(|k| g.sample(Surface::BedSand, k as f64 * 0.003, 0.0).dh.abs()).fold(0.0, f64::max);
        assert!(max > 0.0015 && max < 0.004, "ripple half-height {max}");
    }

    #[test]
    fn gravel_is_mostly_clasts_and_pavement_is_flat() {
        let g = m();
        let n = 2500;
        let mut on = 0;
        let mut pave_max: f64 = 0.0;
        for k in 0..n {
            let (x, z) = ((k % 50) as f64 * 0.007, (k / 50) as f64 * 0.007);
            if g.sample(Surface::BarGravel, x, z).clast {
                on += 1;
            }
            pave_max = pave_max.max(g.sample(Surface::Pavement, x, z).dh);
        }
        assert!(on as f64 / n as f64 > 0.5, "clast cover {on}/{n}");
        // Pavement stones lie flat but stand proud of the silt: the largest, about 11 cm across,
        // up to about 4 cm (pavement photo o41, docs/references).
        assert!(pave_max < 0.04, "pavement relief {pave_max}");
    }

    #[test]
    fn micro_relief_is_a_pure_function_of_position() {
        let g = m();
        let a = g.sample(Surface::BarGravel, 1.234, -5.678);
        let b = g.sample(Surface::BarGravel, 1.234, -5.678);
        assert_eq!(a.dh.to_bits(), b.dh.to_bits());
        assert_eq!(a.clast_id, b.clast_id);
    }
}

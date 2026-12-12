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

/// What the micro-relief puts at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MicroSample {
    /// Height above the dressed ground (m); may be slightly negative in ripple troughs.
    pub dh: f64,
    /// A clast (pebble or cobble) surface rather than the sand or silt between clasts.
    pub clast: bool,
    /// Identity of the clast, for its lithology and colour (0 when not a clast).
    pub clast_id: u64,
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

/// One clast population: cell size (m), clast radius as a fraction of the cell, flattening, hash tag.
#[derive(Clone, Copy)]
struct Pack {
    cell: f64,
    fill: f64,
    flat: f64,
    tag: u64,
}

impl Micro {
    pub fn sample(&self, surface: Surface, x: f64, z: f64) -> MicroSample {
        match surface {
            Surface::BedSand => MicroSample { dh: self.ripples(x, z), clast: false, clast_id: 0 },
            Surface::BarGravel => {
                // Bars: clasts up to about a third of the floodable size, with fine pebbles between.
                let coarse = (self.max_grain_m * 0.3).clamp(0.03, 0.15);
                self.clasts(x, z, Pack { cell: coarse, fill: 0.55, flat: 0.55, tag: T_CLAST }, Some((0.012, 0.5)))
            }
            Surface::Pavement => {
                // Pavement: a single layer of flat pebbles (1.5 to 4 cm), tightly fitted, on silt.
                self.clasts(x, z, Pack { cell: 0.035, fill: 0.62, flat: 0.4, tag: T_CLAST ^ 0x50 }, Some((0.014, 0.5)))
            }
            Surface::Bank => {
                let n = det::fbm3(self.seed, T_SILT, [x * 25.0, z * 25.0, 0.5], 1.0, 3);
                MicroSample { dh: 0.003 * n, clast: false, clast_id: 0 }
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

    /// Packed clasts: one per cell of size `cell`, radius `fill` of the cell, flattened to `flat`
    /// of a sphere and set into the matrix by a third of their height. An optional finer
    /// population fills the gaps.
    fn clasts(&self, x: f64, z: f64, p: Pack, fine: Option<(f64, f64)>) -> MicroSample {
        let Pack { cell, fill, flat, tag } = p;
        let mut best = MicroSample { dh: 0.0, clast: false, clast_id: 0 };
        let mut consider = |cell: f64, fill: f64, flat: f64, tag: u64| {
            let (cx, cz) = ((x / cell).floor() as i64, (z / cell).floor() as i64);
            for j in -1..=1 {
                for i in -1..=1 {
                    let h = det::hash(self.seed, tag, cx + i, cz + j, 0, 0);
                    // Some cells hold no clast: the matrix shows through.
                    if det::unit(det::mix(h ^ 7)) < 0.15 {
                        continue;
                    }
                    let px = ((cx + i) as f64 + 0.2 + 0.6 * det::unit(h)) * cell;
                    let pz = ((cz + j) as f64 + 0.2 + 0.6 * det::unit(det::mix(h ^ 1))) * cell;
                    let u = det::unit(det::mix(h ^ 2));
                    let r = cell * fill * (0.55 + 0.45 * u);
                    // Elongated clasts with a random long axis.
                    let a = det::unit(det::mix(h ^ 3)) * 2.0 - 1.0;
                    let b = (1.0 - a * a).sqrt();
                    let (dx, dz) = (x - px, z - pz);
                    let (l1, l2) = (dx * a + dz * b, -dx * b + dz * a);
                    let e = 1.0 + 0.5 * det::unit(det::mix(h ^ 4));
                    let d2 = l1 * l1 / (e * e) + l2 * l2;
                    if d2 >= r * r {
                        continue;
                    }
                    let dome = (r * r - d2).sqrt() * flat;
                    let top = dome - r * flat / 3.0;
                    if top > best.dh {
                        best = MicroSample { dh: top, clast: true, clast_id: h | 1 };
                    }
                }
            }
        };
        consider(cell, fill, flat, tag);
        if let Some((c2, f2)) = fine {
            consider(c2, f2, flat, T_FINE ^ tag);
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
        assert!(pave_max < 0.01, "pavement relief {pave_max}");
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

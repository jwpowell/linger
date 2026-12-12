//! Sound propagation on world geometry (S11): stochastic ray tracing with diffuse rain gives an energy
//! response at the listener, from which the mixer takes early reflections and the late decay. Open
//! wash and slot canyon differ only because their geometry and materials differ.

use glam::DVec3;

use super::materials::{self, Acoustic};
use crate::worldgen;

/// Frequency bands the tracer carries: 500 Hz and 4 kHz.
pub const BANDS: [f32; 2] = [500.0, 4000.0];
const BIN_S: f64 = 0.0025;
const BINS: usize = 1200;
pub const EARLY_S: f64 = 0.08;
pub const TAPS: usize = 12;
/// Receiver sphere radius for diffuse rain (m).
const RECEIVER_M: f64 = 0.5;
/// Fraction of reflected energy scattered diffusely: rough natural surfaces (Vorländer, 0.3 to 0.8).
const SCATTER: f64 = 0.6;

pub struct Hit {
    pub t: f64,
    pub n: DVec3,
    pub alpha: [f32; 2],
}

pub trait Geometry: Send + Sync {
    fn trace(&self, o: DVec3, d: DVec3, tmax: f64) -> Option<Hit>;
}

/// The generated ground and the rocks on it.
pub struct Terrain {
    pub seed: u64,
    pub rocks: Vec<(DVec3, f64, [f32; 2])>,
    h_max: f64,
    half: f64,
}

impl Terrain {
    pub fn new(seed: u64, rocks: Vec<(DVec3, f64, [f32; 2])>) -> Terrain {
        let g = &worldgen::world(seed).ground;
        let h_max = g.heights.iter().fold(f64::MIN, |a, &b| a.max(b));
        Terrain { seed, rocks, h_max, half: g.half_extent() }
    }
    fn ground(&self, x: f64, z: f64) -> f64 {
        worldgen::ground_height(self.seed, x, z)
    }
}

impl Geometry for Terrain {
    fn trace(&self, o: DVec3, d: DVec3, tmax: f64) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        // Rocks as spheres.
        for &(c, r, alpha) in &self.rocks {
            let oc = o - c;
            let b = oc.dot(d);
            let q = oc.length_squared() - r * r;
            let disc = b * b - q;
            if disc < 0.0 {
                continue;
            }
            let t = -b - disc.sqrt();
            if t > 1e-4 && t < tmax && best.as_ref().is_none_or(|h| t < h.t) {
                best = Some(Hit { t, n: (o + d * t - c) / r, alpha });
            }
        }
        // Height field: march with steps that shrink near the ground, then bisect.
        let limit = best.as_ref().map_or(tmax, |h| h.t);
        let mut t = 1e-3;
        let mut prev = t;
        while t < limit {
            let p = o + d * t;
            if p.x.abs() > self.half || p.z.abs() > self.half || (p.y > self.h_max + 0.5 && d.y >= 0.0) {
                break;
            }
            let h = self.ground(p.x, p.z);
            if p.y <= h {
                let (mut a, mut b) = (prev, t);
                for _ in 0..12 {
                    let m = 0.5 * (a + b);
                    let q = o + d * m;
                    if q.y <= self.ground(q.x, q.z) { b = m } else { a = m }
                }
                let q = o + d * b;
                let e = 0.25;
                let n = DVec3::new(
                    self.ground(q.x - e, q.z) - self.ground(q.x + e, q.z),
                    2.0 * e,
                    self.ground(q.x, q.z - e) - self.ground(q.x, q.z + e),
                )
                .normalize();
                let m = worldgen::ground_material(self.seed, worldgen::surface_index(self.seed, q.x, q.z));
                return Some(Hit { t: b, n, alpha: materials::acoustic(m).alpha });
            }
            prev = t;
            t += ((p.y - h) * 0.6).clamp(0.15, 6.0);
        }
        best
    }
}

/// A slot canyon for the listening comparison: two sandstone walls `width` apart and `height`
/// tall along z, a sand floor, open to the sky. The listener stands at x = 0.
pub struct Slot {
    pub width: f64,
    pub height: f64,
}

/// Open flat sand to the horizon.
pub struct Plain;

fn sand() -> &'static Acoustic {
    materials::by_name("sand").unwrap()
}
fn sandstone() -> &'static Acoustic {
    materials::by_name("sandstone").unwrap()
}

fn floor(o: DVec3, d: DVec3, tmax: f64) -> Option<Hit> {
    if d.y < 0.0 {
        let t = -o.y / d.y;
        if t > 1e-6 && t < tmax {
            return Some(Hit { t, n: DVec3::Y, alpha: sand().alpha });
        }
    }
    None
}

impl Geometry for Plain {
    fn trace(&self, o: DVec3, d: DVec3, tmax: f64) -> Option<Hit> {
        floor(o, d, tmax.min(2000.0))
    }
}

impl Geometry for Slot {
    fn trace(&self, o: DVec3, d: DVec3, tmax: f64) -> Option<Hit> {
        let mut best = floor(o, d, tmax.min(400.0));
        let w = self.width / 2.0;
        for (x, nx) in [(w, -1.0), (-w, 1.0)] {
            if d.x.abs() < 1e-12 {
                continue;
            }
            let t = (x - o.x) / d.x;
            if t > 1e-6 && t < best.as_ref().map_or(tmax, |h| h.t) {
                let p = o + d * t;
                if p.y >= 0.0 && p.y <= self.height && p.z.abs() < 200.0 {
                    best = Some(Hit { t, n: DVec3::new(nx, 0.0, 0.0), alpha: sandstone().alpha });
                }
            }
        }
        best
    }
}

/// What the mixer needs from the propagation, plus numbers for the live link.
#[derive(Clone, Copy, Debug, Default)]
pub struct Acoustics {
    /// Decay time (RT60, s) at 500 Hz and 4 kHz from the energy response.
    pub rt60: [f32; 2],
    /// Late (after 80 ms) energy relative to the direct sound at 1 m, per band.
    pub late: [f32; 2],
    /// Early reflections: delay (s), pressure gain per band relative to 1 m direct, azimuth (rad, world).
    pub taps: [(f32, [f32; 2], f32); TAPS],
    pub n_taps: usize,
    /// Mean free path (m) of rays that hit something; mean FDN line delay follows it.
    pub mean_free_path: f32,
    /// Fraction of the energy that leaves to the sky on the first flight.
    pub open_sky: f32,
    /// Clarity C50 (dB) at 500 Hz of the reflected field; tracking only.
    pub c50: f32,
    pub ms: f32,
}

/// Air absorption (dB/m) after ISO 9613-1, for temperature (°C), relative humidity (%) and pressure (kPa).
pub fn air_db_per_m(f: f64, t_c: f64, rh: f64, pa: f64) -> f64 {
    let t = 273.15 + t_c;
    let (t0, t01, pr) = (293.15, 273.16, 101.325);
    let c = -6.8346 * (t01 / t).powf(1.261) + 4.6151;
    let h = rh * 10f64.powf(c) * (pr / pa);
    let fro = (pa / pr) * (24.0 + 4.04e4 * h * (0.02 + h) / (0.391 + h));
    let frn = (pa / pr) * (t / t0).powf(-0.5) * (9.0 + 280.0 * h * (-4.170 * ((t / t0).powf(-1.0 / 3.0) - 1.0)).exp());
    let f2 = f * f;
    8.686
        * f2
        * (1.84e-11 * (pr / pa) * (t / t0).sqrt()
            + (t / t0).powf(-2.5)
                * (0.01275 * (-2239.1 / t).exp() / (fro + f2 / fro) + 0.1068 * (-3352.0 / t).exp() / (frn + f2 / frn)))
}

pub fn sound_speed(t_c: f64) -> f64 {
    331.3 * (1.0 + t_c / 273.15).sqrt()
}

/// Air for this site: temperature, humidity and pressure. A desert late afternoon until S7 has weather.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    pub t_c: f64,
    pub rh: f64,
    pub pa_kpa: f64,
}

impl Air {
    pub fn at_elevation(m: f64) -> Air {
        Air { t_c: 25.0, rh: 20.0, pa_kpa: 101.325 * (-m / 8434.0).exp() }
    }
    pub fn db_per_m(&self) -> [f64; 2] {
        BANDS.map(|f| air_db_per_m(f as f64, self.t_c, self.rh, self.pa_kpa))
    }
    pub fn c(&self) -> f64 {
        sound_speed(self.t_c)
    }
}

struct Lcg(u64);
impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn cosine_dir(n: DVec3, rng: &mut Lcg) -> DVec3 {
    let (u, v) = (rng.unit(), rng.unit());
    let r = u.sqrt();
    let phi = std::f64::consts::TAU * v;
    let t = if n.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
    let a = n.cross(t).normalize();
    let b = n.cross(a);
    (a * (r * phi.cos()) + b * (r * phi.sin()) + n * (1.0 - u).sqrt()).normalize()
}

/// Trace `rays` rays from a source at `src` (feet height) and collect the energy that reaches a
/// receiver sphere at the head, `rcv`.
pub fn compute(geom: &dyn Geometry, src: DVec3, rcv: DVec3, rays: usize, air: Air) -> Acoustics {
    let t0 = std::time::Instant::now();
    let c = air.c();
    let att = air.db_per_m().map(|a| 10f64.powf(-a / 10.0));
    let mut hist = [[0.0f64; BINS]; 2];
    let mut dir = vec![DVec3::ZERO; (EARLY_S / BIN_S) as usize + 1];
    let mut escaped = 0.0;
    let (mut free_sum, mut free_n) = (0.0, 0.0);
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    let mut rng = Lcg(0x5eed_a0d1);
    for i in 0..rays {
        let y = 1.0 - 2.0 * (i as f64 + 0.5) / rays as f64;
        let r = (1.0 - y * y).sqrt();
        let th = golden * i as f64;
        let mut d = DVec3::new(r * th.cos(), y, r * th.sin());
        let mut p = src;
        let mut e = [1.0 / rays as f64; 2];
        let mut path = 0.0;
        for bounce in 0..60 {
            let Some(h) = geom.trace(p, d, 3000.0) else {
                if bounce == 0 {
                    escaped += 1.0 / rays as f64;
                }
                break;
            };
            if bounce == 0 {
                free_sum += h.t;
                free_n += 1.0;
            }
            path += h.t;
            let q = p + d * h.t;
            for b in 0..2 {
                e[b] *= (1.0 - h.alpha[b] as f64) * att[b].powf(h.t);
            }
            // Diffuse rain toward the receiver.
            let to = rcv - q;
            let dist = to.length();
            let cos = h.n.dot(to) / dist;
            if cos > 0.0 && dist > 1e-3 {
                let v = to / dist;
                let o = q + h.n * 1e-3;
                if geom.trace(o, v, dist - RECEIVER_M).is_none() {
                    let frac = SCATTER * cos * (RECEIVER_M * RECEIVER_M / (dist * dist)).min(1.0);
                    let bin = ((path + dist) / c / BIN_S) as usize;
                    if bin < BINS {
                        for b in 0..2 {
                            hist[b][bin] += e[b] * frac * att[b].powf(dist);
                        }
                        if let Some(slot) = dir.get_mut(bin) {
                            *slot += -v * (e[0] + e[1]) * frac;
                        }
                    }
                }
            }
            if path / c > BINS as f64 * BIN_S || e[0].max(e[1]) < 1e-9 / rays as f64 {
                break;
            }
            d = if rng.unit() < SCATTER { cosine_dir(h.n, &mut rng) } else { d - h.n * (2.0 * d.dot(h.n)) };
            p = q + h.n * 1e-3;
        }
    }
    // Energy relative to the direct sound at 1 m from an isotropic source: R²/4 of the emitted power.
    let norm = 1.0 / (RECEIVER_M * RECEIVER_M / 4.0);
    for band in hist.iter_mut() {
        for v in band.iter_mut() {
            *v *= norm;
        }
    }
    let early_bins = (EARLY_S / BIN_S) as usize;
    let rt60 = [0, 1].map(|b| schroeder_rt60(&hist[b], BIN_S) as f32);
    let late = [0, 1].map(|b| hist[b][early_bins..].iter().sum::<f64>() as f32);
    // Early taps: the strongest early bins.
    let mut idx: Vec<usize> = (1..early_bins).collect();
    idx.sort_by(|&a, &b| (hist[0][b] + hist[1][b]).total_cmp(&(hist[0][a] + hist[1][a])));
    let mut taps = [(0.0f32, [0.0f32; 2], 0.0f32); TAPS];
    let mut n_taps = 0;
    for &i in idx.iter().take(TAPS) {
        if hist[0][i] + hist[1][i] <= 0.0 {
            break;
        }
        let v = dir[i];
        taps[n_taps] = (
            ((i as f64 + 0.5) * BIN_S) as f32,
            [hist[0][i].sqrt() as f32, hist[1][i].sqrt() as f32],
            v.x.atan2(-v.z) as f32,
        );
        n_taps += 1;
    }
    let e50: f64 = hist[0][..20].iter().sum();
    let rest: f64 = hist[0][20..].iter().sum();
    Acoustics {
        rt60,
        late,
        taps,
        n_taps,
        mean_free_path: if free_n > 0.0 { (free_sum / free_n) as f32 } else { 1000.0 },
        open_sky: escaped as f32,
        c50: (10.0 * (e50.max(1e-30) / rest.max(1e-30)).log10()) as f32,
        ms: t0.elapsed().as_secs_f32() * 1e3,
    }
}

/// Decay time from an energy histogram: Schroeder backward integration, then a line through the
/// -5 dB to -25 dB part (T20), or as much of it as the response has.
pub fn schroeder_rt60(h: &[f64], dt: f64) -> f64 {
    // Ignore what lies 70 dB under the strongest bin: numerical dust, not decay.
    let peak = h.iter().fold(0.0f64, |a, &b| a.max(b));
    let end = h.iter().rposition(|&v| v > peak * 1e-7).map_or(0, |i| i + 1);
    let h = &h[..end];
    let total: f64 = h.iter().sum();
    if total <= 0.0 {
        return 0.0;
    }
    let mut acc = total;
    let mut pts = Vec::new();
    for (i, v) in h.iter().enumerate() {
        let db = 10.0 * (acc / total).log10();
        if (-25.0..=-5.0).contains(&db) {
            pts.push((i as f64 * dt, db));
        }
        acc -= v;
        if acc <= 0.0 {
            break;
        }
    }
    if pts.len() < 3 {
        // Too little decay to fit: the response is a few reflections; report its length.
        let first = h.iter().position(|&v| v > 0.0).unwrap_or(0);
        let last = h.iter().rposition(|&v| v > 0.0).unwrap_or(0);
        return (last - first) as f64 * dt;
    }
    let n = pts.len() as f64;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (mx, my) = (sx / n, sy / n);
    let (num, den) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + (p.0 - mx) * (p.1 - my), a.1 + (p.0 - mx) * (p.0 - mx)));
    let slope = num / den;
    if slope >= 0.0 { 0.0 } else { -60.0 / slope }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_9613_matches_its_table() {
        // ISO 9613-2 Table 2 (computed from 9613-1): 20 °C, 70 % RH: 4 kHz 22.9 dB/km, 500 Hz 2.8 dB/km.
        let a4 = air_db_per_m(4000.0, 20.0, 70.0, 101.325) * 1e3;
        let a05 = air_db_per_m(500.0, 20.0, 70.0, 101.325) * 1e3;
        assert!((a4 - 22.9).abs() < 0.5, "4 kHz {a4}");
        assert!((a05 - 2.8).abs() < 0.2, "500 Hz {a05}");
    }

    #[test]
    fn a_slot_canyon_rings_longer_than_open_ground() {
        let air = Air::at_elevation(0.0);
        let (src, rcv) = (DVec3::new(0.0, 0.1, 0.0), DVec3::new(0.0, 1.6, 0.0));
        let open = compute(&Plain, src, rcv, 512, air);
        let slot = compute(&Slot { width: 1.5, height: 25.0 }, src, rcv, 512, air);
        assert!(slot.rt60[0] > 0.5, "slot rt60 {:?}", slot.rt60);
        assert!(slot.late[0] > 20.0 * open.late[0].max(1e-6), "late {:?} vs {:?}", slot.late, open.late);
        assert!(open.open_sky > 0.45 && slot.open_sky < open.open_sky);
    }

    #[test]
    fn schroeder_recovers_a_known_decay() {
        let dt = 0.0025;
        let h: Vec<f64> = (0..1200).map(|i| (-13.8155 * i as f64 * dt / 1.2).exp()).collect();
        assert!((schroeder_rt60(&h, dt) - 1.2).abs() < 0.02);
    }
}

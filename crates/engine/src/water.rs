//! Shallow surface water on the ground near the player (G2, S5): rain, infiltration, runoff and
//! pooling, on the same edited ground the spade changes (I4, I8). Virtual-pipe shallow water on a
//! square grid with Manning friction, and Green-Ampt infiltration into the surface material.
//! Every update reads only the previous state, cell by cell in a fixed order, so it is
//! deterministic (P1) and replays exactly. Sources are in docs/decisions/0015-surface-water.md.

/// Water cell size (m): the spec's Z1 range is 2 to 5 cm; 5 cm keeps a 24 m window affordable.
pub const CELL: f64 = 0.05;
const G: f64 = 9.81;
/// Manning roughness of a sandy or gravelly bed (s/m^(1/3)), Chow 1959.
const MANNING_N: f64 = 0.03;
/// Depth below which a cell counts as dry (m): a film thinner than this only wets the grains.
pub const WET_M: f32 = 1e-4;
/// Seconds for a wet surface to dry once no water stands on it.
const DRY_S: f32 = 3600.0;
/// Cells per side of an activity block: blocks with no water and no rain are skipped.
const BLOCK: usize = 16;

/// How fast a surface material takes water in (Green-Ampt): saturated conductivity Ks (m/s), the
/// wetting-front suction head ψ (m), and the fillable pore fraction Δθ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Soak {
    pub ks: f32,
    pub psi: f32,
    pub dtheta: f32,
}

impl Soak {
    /// Rawls, Brakensiek and Miller (1983) by texture, with desert surfaces adjusted: a pavement's
    /// vesicular Av crust takes in a few mm/h (Young et al. 2004), caliche next to nothing.
    pub fn of(m: crate::ground::Mat) -> Soak {
        use crate::ground::Mat;
        let (ks_mm_h, psi, dtheta) = match m {
            Mat::Sand => (120.0, 0.05, 0.35),
            Mat::Gravel => (250.0, 0.04, 0.30),
            Mat::Sheetflood => (40.0, 0.09, 0.30),
            Mat::Pavement => (4.0, 0.17, 0.25),
            Mat::Silt => (2.0, 0.20, 0.25),
            Mat::DebrisFlow => (10.0, 0.15, 0.20),
            Mat::Caliche => (0.2, 0.25, 0.05),
        };
        Soak { ks: ks_mm_h / 3.6e6, psi, dtheta }
    }
}

/// What the water stands on at a cell: bed height (m) and how its surface soaks.
pub trait Bed {
    fn bed(&self, i: i32, j: i32) -> (f32, Soak);
}

/// A square window of water cells with its south-west corner cell at `origin` (cell indices).
pub struct Water {
    pub n: usize,
    pub origin: (i32, i32),
    bed: Vec<f32>,
    soak: Vec<Soak>,
    /// Depth of standing or moving water (m).
    pub depth: Vec<f32>,
    /// Outflow to the east, north, west and south neighbours (m³/s).
    flux: Vec<[f32; 4]>,
    /// Water taken in by the ground since the start (m of depth).
    pub soaked: Vec<f32>,
    /// How wet the surface grains are (0 dry to 1 soaked): rises as water soaks in, falls as the
    /// top millimetres dry. Darkens the ground (renderer).
    pub wet: Vec<f32>,
    /// Rain rate (m/s) over the whole window.
    pub rain: f32,
    /// Point inflows: (cell, m³/s).
    pub inflows: Vec<((i32, i32), f32)>,
    active: Vec<bool>,
    /// Water that left over the window's edge (m³), for the mass balance.
    pub lost_m3: f64,
}

const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

impl Water {
    pub fn new(n: usize, origin: (i32, i32), bed: &impl Bed) -> Water {
        let mut w = Water {
            n,
            origin,
            bed: vec![0.0; n * n],
            soak: vec![Soak { ks: 0.0, psi: 0.0, dtheta: 0.0 }; n * n],
            depth: vec![0.0; n * n],
            flux: vec![[0.0; 4]; n * n],
            soaked: vec![0.0; n * n],
            wet: vec![0.0; n * n],
            rain: 0.0,
            inflows: Vec::new(),
            active: vec![false; n.div_ceil(BLOCK) * n.div_ceil(BLOCK)],
            lost_m3: 0.0,
        };
        w.refresh_bed(bed, (0, 0), (n as i32, n as i32));
        w
    }

    pub fn cell_at(x: f64, z: f64) -> (i32, i32) {
        ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
    }

    fn idx(&self, c: (i32, i32)) -> Option<usize> {
        let (i, j) = (c.0 - self.origin.0, c.1 - self.origin.1);
        (i >= 0 && j >= 0 && (i as usize) < self.n && (j as usize) < self.n).then(|| j as usize * self.n + i as usize)
    }

    /// Re-read the bed in window-local cells [lo, hi) (after the ground changed there).
    pub fn refresh_bed(&mut self, bed: &impl Bed, lo: (i32, i32), hi: (i32, i32)) {
        let n = self.n as i32;
        for j in lo.1.max(0)..hi.1.min(n) {
            for i in lo.0.max(0)..hi.0.min(n) {
                let k = j as usize * self.n + i as usize;
                let (b, s) = bed.bed(self.origin.0 + i, self.origin.1 + j);
                self.bed[k] = b;
                self.soak[k] = s;
            }
        }
    }

    /// Bed heights, row by row.
    pub fn bed(&self) -> &[f32] {
        &self.bed
    }

    pub fn depth_at(&self, c: (i32, i32)) -> f32 {
        self.idx(c).map(|k| self.depth[k]).unwrap_or(0.0)
    }

    #[cfg(test)]
    pub fn add(&mut self, c: (i32, i32), depth: f32) {
        if let Some(k) = self.idx(c) {
            self.depth[k] += depth;
        }
    }

    /// Volume of surface water (m³).
    pub fn volume(&self) -> f64 {
        self.depth.iter().map(|&d| d as f64).sum::<f64>() * CELL * CELL
    }

    /// Volume taken in by the ground (m³).
    pub fn soaked_volume(&self) -> f64 {
        self.soaked.iter().map(|&d| d as f64).sum::<f64>() * CELL * CELL
    }

    /// One step of `dt` seconds: sources, infiltration, pipe fluxes, then depths.
    pub fn step(&mut self, dt: f64) {
        let n = self.n;
        let nb = n.div_ceil(BLOCK);
        let area = CELL * CELL;
        // Activity: a block runs if it or a neighbour holds water, or it rains.
        let raining = self.rain > 0.0 || !self.inflows.is_empty();
        let mut wet = vec![false; nb * nb];
        if !raining {
            for (k, (&d, &w)) in self.depth.iter().zip(&self.wet).enumerate() {
                if d > 0.0 || w > 0.0 {
                    wet[(k / n / BLOCK) * nb + (k % n) / BLOCK] = true;
                }
            }
        }
        for bj in 0..nb {
            for bi in 0..nb {
                let mut a = raining;
                for (di, dj) in [(0i32, 0i32), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (x, y) = (bi as i32 + di, bj as i32 + dj);
                    if x >= 0 && y >= 0 && (x as usize) < nb && (y as usize) < nb {
                        a |= wet[y as usize * nb + x as usize];
                    }
                }
                self.active[bj * nb + bi] = a;
            }
        }
        let active = |i: usize, j: usize, a: &[bool]| a[(j / BLOCK) * nb + i / BLOCK];

        // Rain, inflows and infiltration.
        let rain = self.rain * dt as f32;
        for (c, q) in self.inflows.clone() {
            if let Some(k) = self.idx(c) {
                self.depth[k] += (q as f64 * dt / area) as f32;
            }
        }
        for j in 0..n {
            for i in 0..n {
                if !active(i, j, &self.active) {
                    continue;
                }
                let k = j * n + i;
                let d = self.depth[k] + rain;
                let s = self.soak[k];
                // Green-Ampt capacity: Ks (1 + ψΔθ/F), F the depth already taken in.
                let f = s.ks * (1.0 + s.psi * s.dtheta / self.soaked[k].max(1e-3));
                let take = (f * dt as f32).min(d);
                self.depth[k] = d - take;
                self.soaked[k] += take;
                // Two millimetres soaked in wet the surface through; with no water left on it the
                // top dries in about an hour of desert air.
                self.wet[k] = if take > 0.0 || self.depth[k] > WET_M {
                    (self.wet[k] + take / 0.002).min(1.0)
                } else {
                    (self.wet[k] - dt as f32 / DRY_S).max(0.0)
                };
            }
        }

        // Pipe fluxes: accelerated by the water-surface drop, slowed by bed friction, and scaled
        // so no cell sends more than it holds.
        let l = CELL;
        let a_pipe = CELL * CELL; // pipe cross-section, per Mei et al. 2007 (unit width × cell)
        let mut flux = self.flux.clone();
        for j in 0..n {
            for i in 0..n {
                if !active(i, j, &self.active) {
                    continue;
                }
                let k = j * n + i;
                let d = self.depth[k] as f64;
                let h = self.bed[k] as f64 + d;
                let mut out = [0.0f64; 4];
                for (q, (di, dj)) in DIRS.iter().enumerate() {
                    let (x, y) = (i as i32 + di, j as i32 + dj);
                    let hn = if x >= 0 && y >= 0 && (x as usize) < n && (y as usize) < n {
                        let m = y as usize * n + x as usize;
                        self.bed[m] as f64 + self.depth[m] as f64
                    } else {
                        // Open edge: water leaves at the bed's own level, as if it ran on.
                        self.bed[k] as f64
                    };
                    let f = (self.flux[k][q] as f64 + dt * a_pipe * G * (h - hn) / l).max(0.0);
                    out[q] = f;
                }
                // Manning friction on the outflow velocity: implicit, so it never reverses flow.
                if d > WET_M as f64 {
                    let v = out.iter().sum::<f64>() / (CELL * d);
                    let k_f = G * MANNING_N * MANNING_N * v / d.powf(4.0 / 3.0);
                    for o in &mut out {
                        *o /= 1.0 + dt * k_f;
                    }
                } else {
                    out = [0.0; 4];
                }
                let total = out.iter().sum::<f64>() * dt;
                let have = d * area;
                if total > have && total > 0.0 {
                    let s = have / total;
                    for o in &mut out {
                        *o *= s;
                    }
                }
                flux[k] = out.map(|o| o as f32);
            }
        }
        self.flux = flux;

        // Depths from the net flux; what crosses the window edge is counted as lost.
        for j in 0..n {
            for i in 0..n {
                if !active(i, j, &self.active) {
                    continue;
                }
                let k = j * n + i;
                let mut net = -(self.flux[k].iter().map(|&f| f as f64).sum::<f64>());
                for (q, (di, dj)) in DIRS.iter().enumerate() {
                    let (x, y) = (i as i32 + di, j as i32 + dj);
                    if x >= 0 && y >= 0 && (x as usize) < n && (y as usize) < n {
                        let m = y as usize * n + x as usize;
                        net += self.flux[m][(q + 2) % 4] as f64;
                    } else {
                        self.lost_m3 += self.flux[k][q] as f64 * dt;
                    }
                }
                self.depth[k] = (self.depth[k] as f64 + net * dt / area).max(0.0) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground::Mat;

    /// A plane tilted by `slope` toward +x, of one material, with an optional rectangular hole
    /// or trench: window cells [i0, i1) × [j0, j1), `depth` deep at j0 and deeper by `fall` per
    /// metre toward +z.
    type Cut = (i32, i32, i32, i32, f32, f32);
    struct Plane {
        slope: f32,
        mat: Mat,
        cut: Option<Cut>,
    }

    impl Bed for Plane {
        fn bed(&self, i: i32, j: i32) -> (f32, Soak) {
            let mut h = -self.slope * i as f32 * CELL as f32;
            if let Some((i0, i1, j0, j1, d, fall)) = self.cut
                && i >= i0
                && i < i1
                && j >= j0
                && j < j1
            {
                h -= d + fall * (j - j0) as f32 * CELL as f32;
            }
            (h, Soak::of(self.mat))
        }
    }

    #[test]
    fn rain_pools_in_a_hole_on_crusted_ground_then_soaks_in() {
        // G2 done-when, first part: a 30 cm hole in pavement silt under a 15-minute 50 mm/h
        // thunderstorm holds water; once the rain stops it soaks away, slowly.
        let bed = Plane { slope: 0.0, mat: Mat::Silt, cut: Some((18, 26, 18, 26, 0.3, 0.0)) };
        let mut w = Water::new(44, (0, 0), &bed);
        w.rain = 0.05 / 3600.0;
        let dt = 1.0 / 30.0;
        for _ in 0..(15 * 60 * 30) {
            w.step(dt);
        }
        let hole = w.depth_at((22, 22));
        let flat = w.depth_at((5, 5));
        assert!(hole > 0.005, "hole holds {hole} m");
        assert!(hole > 3.0 * flat, "hole {hole} m, flat ground {flat} m");
        w.rain = 0.0;
        for _ in 0..(3 * 3600 * 30 / 10) {
            w.step(dt * 10.0);
        }
        let later = w.depth_at((22, 22));
        assert!(later < hole * 0.7, "after 3 h: {later} m (was {hole} m)");
    }

    #[test]
    fn sand_takes_a_storm_without_runoff() {
        // Bed sand takes in more than a hard desert storm brings (Ks about 120 mm/h).
        let bed = Plane { slope: 0.03, mat: Mat::Sand, cut: None };
        let mut w = Water::new(32, (0, 0), &bed);
        w.rain = 0.05 / 3600.0;
        for _ in 0..(10 * 60 * 30) {
            w.step(1.0 / 30.0);
        }
        let max = w.depth.iter().cloned().fold(0.0f32, f32::max);
        assert!(max < 1e-4, "standing water {max} m on sand");
        assert!(w.lost_m3 < 1e-6, "runoff {} m³", w.lost_m3);
    }

    #[test]
    fn a_trench_diverts_a_trickle() {
        // G2 done-when, second part. A trickle runs down a 3% slope of hard ground toward +x
        // along z = 1 m. A trench cut across its path, falling 4% toward +z, carries it off to
        // the side; without the trench it runs straight on.
        let run = |cut: Option<Cut>| {
            let bed = Plane { slope: 0.03, mat: Mat::Caliche, cut };
            let mut w = Water::new(60, (0, 0), &bed);
            w.inflows.push(((2, 20), 0.0005));
            for _ in 0..(4 * 60 * 30) {
                w.step(1.0 / 30.0);
            }
            // Water standing in the band past the trench along the trench (z ≥ 1.75 m), against
            // the straight path below it (x ≥ 1.5 m, z 0.75 to 1.3 m).
            let side: f64 = (0..60).flat_map(|i| (35..60).map(move |j| (i, j))).map(|c| w.depth_at(c) as f64).sum();
            let path: f64 = (30..60).flat_map(|i| (15..26).map(move |j| (i, j))).map(|c| w.depth_at(c) as f64).sum();
            (side, path)
        };
        let (side0, path0) = run(None);
        // 10 cm deep, 15 cm wide (x 0.5 to 0.65 m), from z 0.7 m to the window edge.
        let (side1, path1) = run(Some((10, 13, 14, 60, 0.1, 0.04)));
        assert!(side0 < 0.1 * path0, "without a trench: side {side0}, path {path0}");
        assert!(side1 > 5.0 * path1, "with a trench: side {side1}, path {path1}");
    }

    #[test]
    fn water_is_conserved() {
        let bed = Plane { slope: 0.02, mat: Mat::Caliche, cut: Some((10, 20, 10, 20, 0.1, 0.0)) };
        let mut w = Water::new(40, (0, 0), &bed);
        for c in [(5, 5), (15, 15), (30, 8)] {
            w.add(c, 0.2);
        }
        let v0 = w.volume();
        for _ in 0..3000 {
            w.step(1.0 / 30.0);
        }
        let total = w.volume() + w.soaked_volume() + w.lost_m3;
        assert!((total - v0).abs() < v0 * 1e-4, "{v0} -> {total}");
    }

    #[test]
    fn water_comes_to_rest_level() {
        // A pond in a closed basin settles flat: no wobble left after a minute.
        let bed = Plane { slope: 0.0, mat: Mat::Caliche, cut: Some((5, 35, 5, 35, 0.2, 0.0)) };
        let mut w = Water::new(40, (0, 0), &bed);
        w.add((8, 8), 20.0);
        for _ in 0..(120 * 30) {
            w.step(1.0 / 30.0);
        }
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for j in 6..34 {
            for i in 6..34 {
                let d = w.depth_at((i, j));
                lo = lo.min(d);
                hi = hi.max(d);
            }
        }
        assert!(hi - lo < 0.002, "surface varies by {} m", hi - lo);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    struct Flat;
    impl Bed for Flat {
        fn bed(&self, i: i32, j: i32) -> (f32, Soak) {
            (((i * 7 + j * 13) % 11) as f32 * 0.002, Soak::of(crate::ground::Mat::Silt))
        }
    }

    /// Step cost of the full 24 m window under rain (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn step_cost() {
        let mut w = Water::new(480, (0, 0), &Flat);
        w.rain = 0.05 / 3600.0;
        for _ in 0..30 {
            w.step(1.0 / 30.0);
        }
        let t = std::time::Instant::now();
        for _ in 0..60 {
            w.step(1.0 / 30.0);
        }
        eprintln!("STEP {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 60.0);
    }
}

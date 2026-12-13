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
pub const DRY_S: f32 = 3600.0;
/// Wetness of open ground (0 to 1) after `dt` seconds of rain at `rain` (m/s), from `wet`: the
/// cells' law where all the rain soaks in (dry desert soil takes these rates), so the ground
/// outside the window darkens as the ground inside it does.
pub fn open_wetness(wet: f32, rain: f32, dt: f32) -> f32 {
    if rain > 0.0 { (wet + rain * dt / 0.002).min(1.0) } else { (wet - dt / DRY_S).max(0.0) }
}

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
            Mat::Colluvium => (8.0, 0.15, 0.20),
            // Jointed rock takes water only along its joints.
            Mat::Rock => (0.5, 0.25, 0.03),
        };
        Soak { ks: ks_mm_h / 3.6e6, psi, dtheta }
    }
}

/// How a surface gives up grains to flowing water, as an excess-shear law: below the critical
/// shear stress `tau_c` (Pa) nothing moves; above it the bed lowers at `rate` (m/s) times
/// (τ/τc − 1)^1.5. `fine` is the share of what comes off that is silt and clay (it stays in
/// suspension and clouds the water); the rest is sand and gravel (it drops again within metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Erode {
    pub tau_c: f32,
    pub rate: f32,
    pub fine: f32,
}

impl Erode {
    /// Critical stresses from the Shields curve for the grain size (sand 0.5 mm, gravel 10 mm,
    /// θc 0.035 to 0.05) and from flume tests on cohesive desert soils for the silts and crusts
    /// (1 to 3 Pa, Knapen et al. 2007). Rates are the order of erodibility measured in those
    /// tests. Dug or slumped ground has lost its fabric: a third of the stress moves it, three
    /// times faster (Knapen et al.: tilled soil against crusted).
    pub fn of(m: crate::ground::Mat, loose: bool) -> Erode {
        use crate::ground::Mat;
        let (tau_c, rate, fine) = match m {
            Mat::Sand => (0.3, 2e-4, 0.03),
            Mat::Gravel => (6.0, 5e-5, 0.05),
            Mat::Silt => (1.5, 2e-5, 0.9),
            Mat::Pavement => (8.0, 1e-5, 0.5),
            Mat::Sheetflood => (2.0, 3e-5, 0.5),
            Mat::DebrisFlow => (6.0, 1e-5, 0.4),
            Mat::Caliche => (50.0, 1e-7, 0.8),
            Mat::Colluvium => (6.0, 1e-5, 0.4),
            Mat::Rock => (200.0, 1e-8, 0.5),
        };
        if loose && m != Mat::Caliche && m != Mat::Rock {
            Erode { tau_c: tau_c / 3.0, rate: rate * 3.0, fine }
        } else {
            Erode { tau_c, rate, fine }
        }
    }
}

/// What the water stands on at a cell: bed height (m), its top material, and whether that is
/// loose (dug, thrown or slumped).
pub trait Bed {
    fn bed(&self, i: i32, j: i32) -> (f32, crate::ground::Mat, bool);
}

/// Settling speeds (m/s): medium sand (0.5 mm) and silt (20 µm), from Stokes and Ferguson and
/// Church 2004.
const SETTLE: [f32; 2] = [0.05, 3e-4];
const RHO_W: f64 = 1000.0;
/// Net bed change (m of ground) that a cell gathers before it is handed to the ground.
const PUSH_M: f32 = 0.01;
/// Most sediment a stream carries, as a volume fraction of settled grains in the water; past
/// about this, flow becomes a hyperconcentrated slurry (Pierson 2005).
const MAX_LOAD: f32 = 0.1;
/// Load a stream brings down a sand channel (sand, silt as volume fractions of its water): a
/// flood's tail on a sand bed runs near capacity, a few percent sand by volume, with silt
/// clouding it.
pub const STREAM_LOAD: [f32; 2] = [0.04, 0.01];
/// Bed diffusivity of downslope creep under water (m²/s).
const BED_CREEP: f64 = 1e-4;
/// Drop over one cell at the angle of repose of wet sand (about 33°).
const REPOSE_DROP: f32 = 0.65 * CELL as f32;

/// A change the water made to the bed of one cell, for the ground to take up (I8): `cut` metres
/// taken off the top, then `sand` and `silt` metres laid down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BedChange {
    pub cell: (i32, i32),
    pub cut: f32,
    pub sand: f32,
    pub silt: f32,
}

/// A square window of water cells with its south-west corner cell at `origin` (cell indices).
pub struct Water {
    pub n: usize,
    pub origin: (i32, i32),
    bed: Vec<f32>,
    soak: Vec<Soak>,
    erode: Vec<Erode>,
    /// Sediment carried in the water, as the thickness it would settle to (m): sand, silt.
    pub sed: Vec<[f32; 2]>,
    /// Bed changes not yet handed to the ground: cut, sand laid, silt laid (m).
    pending: Vec<[f32; 3]>,
    /// Bed cut and laid by the water since the window opened (m, + laid); slumps the ground
    /// brings in between are not counted, so on an eroding bank it runs past the real change.
    pub worked: Vec<f32>,
    /// The bed as the window opened, to measure what has changed.
    pub bed0: Vec<f32>,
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
    /// Sediment the inflows carry in (sand, silt as volume fractions of their water).
    pub inflow_load: [f32; 2],
    active: Vec<bool>,
    /// Water that left over the window's edge (m³), for the mass balance.
    pub lost_m3: f64,
    /// Sediment that left over the window's edge (m³ of settled grains).
    pub sed_lost_m3: f64,
}

const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

impl Water {
    pub fn new(n: usize, origin: (i32, i32), bed: &impl Bed) -> Water {
        let mut w = Water {
            n,
            origin,
            bed: vec![0.0; n * n],
            soak: vec![Soak { ks: 0.0, psi: 0.0, dtheta: 0.0 }; n * n],
            erode: vec![Erode { tau_c: f32::MAX, rate: 0.0, fine: 0.0 }; n * n],
            sed: vec![[0.0; 2]; n * n],
            pending: vec![[0.0; 3]; n * n],
            worked: vec![0.0; n * n],
            bed0: Vec::new(),
            depth: vec![0.0; n * n],
            flux: vec![[0.0; 4]; n * n],
            soaked: vec![0.0; n * n],
            wet: vec![0.0; n * n],
            rain: 0.0,
            inflows: Vec::new(),
            inflow_load: [0.0; 2],
            active: vec![false; n.div_ceil(BLOCK) * n.div_ceil(BLOCK)],
            lost_m3: 0.0,
            sed_lost_m3: 0.0,
        };
        w.refresh_bed(bed, (0, 0), (n as i32, n as i32));
        w.bed0 = w.bed.clone();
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
                let (b, m, loose) = bed.bed(self.origin.0 + i, self.origin.1 + j);
                // What the ground has not taken up yet stays on top of what it reports.
                let p = self.pending[k];
                self.bed[k] = b - p[0] + p[1] + p[2];
                self.soak[k] = Soak::of(m);
                self.erode[k] = Erode::of(m, loose);
            }
        }
    }

    /// Bed heights, row by row.
    pub fn bed(&self) -> &[f32] {
        &self.bed
    }

    pub fn bed_at(&self, c: (i32, i32)) -> Option<f32> {
        self.idx(c).map(|k| self.bed[k])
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
        let raining = self.rain > 0.0;
        let mut wet = vec![false; nb * nb];
        if !raining {
            for (k, (&d, &w)) in self.depth.iter().zip(&self.wet).enumerate() {
                if d > 0.0 || w > 0.0 {
                    wet[(k / n / BLOCK) * nb + (k % n) / BLOCK] = true;
                }
            }
            for &(c, _) in &self.inflows {
                if let Some(k) = self.idx(c) {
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
                let dh = (q as f64 * dt / area) as f32;
                self.depth[k] += dh;
                // Water arriving down a sand channel carries what it picked up on the way: clear
                // water let into a sand bed would scour a pit under the inlet (hungry water).
                self.sed[k][0] += dh * self.inflow_load[0];
                self.sed[k][1] += dh * self.inflow_load[1];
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

        // Sediment rides with the water: each pipe carries the share of the cell's load that its
        // flow takes of the cell's water this step (upwind, so the load is conserved).
        let mut sed = self.sed.clone();
        for j in 0..n {
            for i in 0..n {
                if !active(i, j, &self.active) {
                    continue;
                }
                let k = j * n + i;
                let s0 = self.sed[k];
                if s0 == [0.0; 2] {
                    continue;
                }
                let have = self.depth[k] as f64 * area;
                for (q, (di, dj)) in DIRS.iter().enumerate() {
                    let share = if have > 0.0 { (self.flux[k][q] as f64 * dt / have).min(1.0) as f32 } else { 0.0 };
                    if share <= 0.0 {
                        continue;
                    }
                    let mv = [s0[0] * share, s0[1] * share];
                    sed[k][0] -= mv[0];
                    sed[k][1] -= mv[1];
                    let (x, y) = (i as i32 + di, j as i32 + dj);
                    if x >= 0 && y >= 0 && (x as usize) < n && (y as usize) < n {
                        let m = y as usize * n + x as usize;
                        sed[m][0] += mv[0];
                        sed[m][1] += mv[1];
                    } else {
                        self.sed_lost_m3 += (mv[0] + mv[1]) as f64 * area;
                    }
                }
            }
        }
        for s in &mut sed {
            s[0] = s[0].max(0.0);
            s[1] = s[1].max(0.0);
        }
        self.sed = sed;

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
        self.erode_and_settle(dt);
        self.creep(dt);
    }

    /// Flowing water picks grains off the bed where its shear passes the bed's critical stress,
    /// and grains settle out of it at their fall speed (an erosion-deposition model in the
    /// manner of Hairsine and Rose 1992). Bed shear from Manning: τ = ρ g n² u² / d^(1/3).
    fn erode_and_settle(&mut self, dt: f64) {
        let n = self.n;
        let nb = n.div_ceil(BLOCK);
        let dtf = dt as f32;
        // Where a stream comes in stands for the channel upstream: it holds its bed, as the
        // window's edge does, or the inflow would scour a pit under itself.
        let mut fixed = vec![false; n * n];
        for &(c, _) in &self.inflows {
            // An apron of a few cells around each inflow cell: the water arrives moving.
            for dj in -3..=3 {
                for di in -3..=3 {
                    if let Some(k) = self.idx((c.0 + di, c.1 + dj)) {
                        fixed[k] = true;
                    }
                }
            }
        }
        for j in 0..n {
            for i in 0..n {
                if !self.active[(j / BLOCK) * nb + i / BLOCK] {
                    continue;
                }
                let k = j * n + i;
                let d = self.depth[k];
                let s = self.sed[k];
                if d <= WET_M {
                    // The water has gone: what it carried is left on the ground.
                    if s != [0.0; 2] {
                        self.lay(k, s);
                        self.sed[k] = [0.0; 2];
                    }
                    continue;
                }
                let (qx, qz) = self.discharge(i, j);
                let u2 = (qx * qx + qz * qz) / (d as f64 * d as f64);
                let tau = (RHO_W * G * MANNING_N * MANNING_N * u2 / (d as f64).cbrt()) as f32;
                let e = self.erode[k];
                let mut cut = 0.0f32;
                // The window's edge cells stand for ground that runs on beyond it: they hold the
                // base level, or a cut there would run back up the window without end.
                let edge = i == 0 || j == 0 || i + 1 == n || j + 1 == n || fixed[k];
                // A loaded flow picks up less: pickup falls to nothing as the load nears the
                // most a stream carries before it turns into a debris slurry.
                let load = ((s[0] + s[1]) / d / MAX_LOAD).min(1.0);
                if tau > e.tau_c && !edge && load < 1.0 {
                    let x = tau / e.tau_c - 1.0;
                    // At most 2 mm a step: the ground's own slumping keeps up with that. And no
                    // deeper than a repose slope below the lowest neighbour: flow can't scour a pit
                    // its own grains would slide back into.
                    let b = &self.bed;
                    let low = b[k - 1].min(b[k + 1]).min(b[k - n]).min(b[k + n]);
                    let room = (self.bed[k] - (low - REPOSE_DROP)).max(0.0);
                    cut = (e.rate * x * x.sqrt() * (1.0 - load) * dtf).min(0.002).min(room);
                }
                // Raindrops splash fines off bare ground into the film over it: detachment
                // a I² (I in mm/h, a about 1e-4 kg/m²/h per (mm/h)², Meyer 1981), as settled
                // grains at 1600 kg/m³. This is what makes a puddle on silt muddy.
                let mut splash = 0.0f32;
                if self.rain > 0.0 && e.fine > 0.3 && !edge {
                    let i_mm_h = self.rain * 3.6e6;
                    splash = 1e-4 * i_mm_h * i_mm_h / 3600.0 / 1600.0 * e.fine * dtf;
                }
                // Settling out of a column of depth d: implicit, so it never overshoots.
                let mut sn = [0.0f32; 2];
                let mut lay = [0.0f32; 2];
                for c in 0..2 {
                    sn[c] = s[c] / (1.0 + SETTLE[c] * dtf / d);
                    lay[c] = s[c] - sn[c];
                }
                if cut > 0.0 {
                    let got = self.cut(k, cut, e.fine);
                    sn[0] += got[0];
                    sn[1] += got[1];
                }
                if splash > 0.0 {
                    let got = self.cut(k, splash, 1.0);
                    sn[1] += got[0] + got[1];
                }
                self.sed[k] = sn;
                self.lay(k, lay);
            }
        }
    }

    /// Grains on a sloping wetted bed creep downslope under gravity as well as with the flow
    /// (the slope term of bedload transport, as in Bagnold 1966 and Ikeda 1982): a diffusion of
    /// the bed where water stands on both sides of a face. It keeps the flow from drilling
    /// single-cell pits, which the cut alone cannot see. Conservative: what leaves one cell lands
    /// in the other.
    fn creep(&mut self, dt: f64) {
        let n = self.n;
        let nb = n.div_ceil(BLOCK);
        let k_dt = (BED_CREEP * dt / (CELL * CELL)) as f32;
        let mut moves: Vec<(usize, usize, f32)> = Vec::new();
        for j in 0..n {
            for i in 0..n {
                if !self.active[(j / BLOCK) * nb + i / BLOCK] {
                    continue;
                }
                let k = j * n + i;
                if self.depth[k] <= WET_M {
                    continue;
                }
                for m in [if i + 1 < n { Some(k + 1) } else { None }, if j + 1 < n { Some(k + n) } else { None }]
                    .into_iter()
                    .flatten()
                {
                    if self.depth[m] <= WET_M {
                        continue;
                    }
                    let dh = self.bed[k] - self.bed[m];
                    // Only past a gentle slope, so a flat bed and its ripples are left alone.
                    let over = dh.abs() - 0.1 * CELL as f32;
                    if over > 0.0 {
                        let amt = (k_dt * over).min(0.25 * over);
                        let (from, to) = if dh > 0.0 { (k, m) } else { (m, k) };
                        // Rock and cemented ground don't creep.
                        if self.erode[from].tau_c < 20.0 {
                            moves.push((from, to, amt));
                        }
                    }
                }
            }
        }
        for (from, to, amt) in moves {
            let fine = self.erode[from].fine;
            let got = self.cut(from, amt, fine);
            self.lay(to, got);
        }
    }

    /// Unit discharge through cell (i, j) from its faces' fluxes, east and north (m²/s).
    fn discharge(&self, i: usize, j: usize) -> (f64, f64) {
        let (n, k, f) = (self.n, j * self.n + i, &self.flux);
        let east_in = if i > 0 { f[k - 1][0] } else { 0.0 };
        let west_in = if i + 1 < n { f[k + 1][2] } else { 0.0 };
        let north_in = if j > 0 { f[k - n][1] } else { 0.0 };
        let south_in = if j + 1 < n { f[k + n][3] } else { 0.0 };
        let qx = 0.5 * ((f[k][0] - f[k][2]) + (east_in - west_in)) as f64 / CELL;
        let qz = 0.5 * ((f[k][1] - f[k][3]) + (north_in - south_in)) as f64 / CELL;
        (qx, qz)
    }

    /// Depth-mean flow velocity at cell index k (m/s, east and north); zero where dry.
    pub fn velocity(&self, k: usize) -> (f32, f32) {
        let d = self.depth[k];
        if d <= WET_M {
            return (0.0, 0.0);
        }
        let (qx, qz) = self.discharge(k % self.n, k / self.n);
        ((qx / d as f64) as f32, (qz / d as f64) as f32)
    }

    /// Lay grains on a cell's bed. Pending changes are kept net: what was cut and not yet handed
    /// to the ground is filled first, so grains that are picked up and dropped again in place
    /// (most of them, in a loaded flow) never reach the ground.
    fn lay(&mut self, k: usize, s: [f32; 2]) {
        self.bed[k] += s[0] + s[1];
        self.worked[k] += s[0] + s[1];
        let p = &mut self.pending[k];
        let total = s[0] + s[1];
        let fill = total.min(p[0]);
        p[0] -= fill;
        if total > 0.0 {
            let rest = (total - fill) / total;
            p[1] += s[0] * rest;
            p[2] += s[1] * rest;
        }
    }

    /// Take `h` off a cell's bed: from grains laid and not yet handed over first (they come up
    /// as they went down), then from the bed itself, `fine` of it silt. Returns sand, silt.
    fn cut(&mut self, k: usize, h: f32, fine: f32) -> [f32; 2] {
        self.bed[k] -= h;
        self.worked[k] -= h;
        let p = &mut self.pending[k];
        let laid = p[1] + p[2];
        let take = h.min(laid);
        let mut got = [0.0f32; 2];
        if laid > 0.0 {
            let f = take / laid;
            got = [p[1] * f, p[2] * f];
            p[1] -= got[0];
            p[2] -= got[1];
        }
        let rest = h - take;
        p[0] += rest;
        [got[0] + rest * (1.0 - fine), got[1] + rest * fine]
    }

    /// Net bed changes past a few millimetres, handed over and cleared (the ground takes them
    /// up; refresh_bed then reads the bed back from it).
    pub fn take_bed_changes(&mut self) -> Vec<BedChange> {
        let mut out = Vec::new();
        for (k, p) in self.pending.iter_mut().enumerate() {
            if p[0].max(p[1] + p[2]) >= PUSH_M {
                let (i, j) = ((k % self.n) as i32, (k / self.n) as i32);
                out.push(BedChange { cell: (self.origin.0 + i, self.origin.1 + j), cut: p[0], sand: p[1], silt: p[2] });
                *p = [0.0; 3];
            }
        }
        out
    }

    /// Sediment in the water (m³ of settled grains).
    pub fn sed_volume(&self) -> f64 {
        self.sed.iter().map(|s| (s[0] + s[1]) as f64).sum::<f64>() * CELL * CELL
    }

    /// Silt carried at a cell as a volume concentration (m³ of grains per m³ of water).
    pub fn silt_concentration(&self, k: usize) -> f32 {
        if self.depth[k] > WET_M { self.sed[k][1] / self.depth[k] } else { 0.0 }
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
        fn bed(&self, i: i32, j: i32) -> (f32, Mat, bool) {
            let mut h = -self.slope * i as f32 * CELL as f32;
            if let Some((i0, i1, j0, j1, d, fall)) = self.cut
                && i >= i0
                && i < i1
                && j >= j0
                && j < j1
            {
                h -= d + fall * (j - j0) as f32 * CELL as f32;
            }
            (h, self.mat, false)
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

    /// A flume 6 m long falling 5% toward +x: a channel 1 m wide and 10 cm deep down its middle
    /// in bed sand, crusted silt banks, and across it all, halfway down, a dam of thrown (loose)
    /// sand 20 cm thick and `dam` metres over the channel bed.
    struct Flume {
        dam: f32,
    }

    const FLUME_N: usize = 120;
    const FLUME_SLOPE: f32 = 0.05;

    impl Bed for Flume {
        fn bed(&self, i: i32, j: i32) -> (f32, Mat, bool) {
            let mut h = -FLUME_SLOPE * i as f32 * CELL as f32;
            let channel = (50..70).contains(&j);
            if channel {
                h -= 0.1;
            }
            if (60..64).contains(&i) {
                let top = -FLUME_SLOPE * 60.0 * CELL as f32 - 0.1 + self.dam;
                if top > h {
                    return (top, Mat::Sand, true);
                }
            }
            (h, if channel { Mat::Sand } else { Mat::Silt }, false)
        }
    }

    #[test]
    fn a_dammed_stream_backs_up_breaches_and_cuts_a_gully() {
        // G2 done-when, third part (C12, C13): a 2 L/s trickle fills the pond behind the dam,
        // spills over its lowest point and cuts it down, and the outburst cuts the channel below.
        let n = FLUME_N;
        let mut w = Water::new(n, (0, 0), &Flume { dam: 0.12 });
        let crest_at = |w: &Water| {
            (0..n).map(|j| (60..64).map(|i| w.bed[j * n + i]).fold(f32::MIN, f32::max)).fold(f32::MAX, f32::min)
        };
        let crest0 = crest_at(&w);
        let bed0: Vec<f32> = w.bed.clone();
        w.inflows.push(((4, 60), 0.002));
        let dt = 1.0 / 30.0;
        let mut pond_max = 0.0f32;
        for _ in 0..(15 * 60 * 30) {
            w.step(dt);
            pond_max = pond_max.max(w.depth_at((57, 60)));
        }
        let crest = crest_at(&w);
        let below = |sign: f32| {
            (66..n - 2)
                .flat_map(|i| (0..n).map(move |j| j * n + i))
                .map(|k| sign * (bed0[k] - w.bed[k]))
                .fold(0.0f32, f32::max)
        };
        let (cut, laid) = (below(1.0), below(-1.0));
        eprintln!("pond max {pond_max} m, crest {crest0} -> {crest} m, deepest cut below {cut} m, most laid {laid} m");
        for i in (56..n).step_by(8) {
            let row: Vec<String> =
                (44..76).step_by(4).map(|j| format!("{:+.3}", w.bed[j * n + i] - bed0[j * n + i])).collect();
            eprintln!("x {:.2} m: {}", i as f64 * CELL, row.join(" "));
        }
        assert!(cut < 0.5, "runaway cut {cut} m");
        assert!(pond_max > 0.08, "the pond only reached {pond_max} m");
        assert!(crest0 - crest > 0.06, "the breach lowered the crest by {} m", crest0 - crest);
        assert!(cut > 0.02, "deepest cut below the dam {cut} m");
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
        fn bed(&self, i: i32, j: i32) -> (f32, crate::ground::Mat, bool) {
            (((i * 7 + j * 13) % 11) as f32 * 0.002, crate::ground::Mat::Silt, false)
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

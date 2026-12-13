//! Band C (W6): the region from tens of metres down to a couple of metres, made from band B's
//! solved fields with no site of its own (I18).
//!
//! Band B's surface is a smooth cubic B-spline on its grid. On it, band C cuts the
//! gullies and spurs that band B's 60 m cells cannot hold, as a pure function of the point: a few
//! octaves of stripes running down the local slope (each blended from the jittered points of a
//! lattice, so they wander, join and end), each octave steered by the slope the coarser ones left,
//! so small gullies feed larger ones. A gully's side stands at most at the bed's critical slope:
//! an octave of wavelength L cuts at most L Sc / pi, scaled by how steep the ground already is
//! (flat ground is not dissected), less on loose cover and none on a playa. Neighbouring tiles agree
//! bit for bit because nothing depends on where a query comes from.
//!
//! Plan (docs/plans/generator-first-proof.md) asks for a short stream-power solve per block; a
//! first try with 2 m windows routed over the steady-state profile drew D8's straight parallel
//! lines and window seams (decision 0013 records the change).

use crate::band_b::Region;
use crate::det;
use crate::region::RegionInput;

/// Gully octaves: wavelength (m) and share of the critical-slope cut it may take.
const OCTAVES: [(f64, f64); 5] = [(128.0, 0.6), (64.0, 0.45), (32.0, 0.25), (16.0, 0.12), (8.0, 0.06)];

/// Contributing area (m²) where band B's network becomes an active channel with banks.
const CHANNEL_AREA: f64 = 2.0e5;

/// Wash threads on loose ground: wavelength (m) and depth (m).
const WASH: [(f64, f64); 3] = [(90.0, 1.2), (30.0, 0.5), (11.0, 0.2)];

/// What band C knows at a point.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    /// Height added to band B's surface (m).
    pub detail: f64,
    /// How much of the ground is alluvium (0 bare rock, 1 loose cover).
    pub wash: f64,
    /// On the floor of an active wash thread (1) or between threads (0).
    pub thread: f64,
    /// Slope after band C, and band B's own.
    pub slope: f64,
    pub coarse_slope: f64,
    /// Critical slope of what is at the surface.
    pub critical_slope: f64,
    /// On the floor of a small gully or rill (1) or on the ground between (0): where overland flow
    /// gathers on a slope and carries the fines away.
    pub hollow: f64,
    /// Unit vector down the slope (x, z), after band C's gullies.
    pub down: [f64; 2],
}

/// Loose grains at a point.
#[derive(Clone, Copy, Debug)]
pub struct Grain {
    /// Median grain diameter (m).
    pub d50_m: f64,
    /// Share of the ground stones cover.
    pub cover: f64,
}

/// A stone on the ground (region metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stone {
    pub x: f64,
    pub z: f64,
    pub radius: f64,
    /// The bed it broke from (index into the rock column; `layers.len()` is the basement).
    pub layer: u16,
}

/// Spacing of the lattice the stone rule reads the ground on (m).
const NODE: f64 = 1.0;

/// Stone size classes, radius from and to (m): doublings from 3 cm.
const CLASSES: [(f64, f64); 7] =
    [(0.03, 0.06), (0.06, 0.12), (0.12, 0.24), (0.24, 0.48), (0.48, 0.96), (0.96, 1.92), (1.92, 3.84)];

/// Each class's share of the stone cover before the largest piece cuts it: 2^(-0.3 c), the cover
/// per doubling of a fragmentation law with N(>D) going as D^-2.3.
const CLASS_SHARE: [f64; 7] = [1.0, 0.812252, 0.659754, 0.535887, 0.435275, 0.353553, 0.287175];

/// What lies loose at a point, with the parts of the point the stones need.
struct Ground {
    grain: Grain,
    surface: Surface,
    alluvium: f64,
    talus: f64,
    layer: usize,
}

/// The clast fields at a lattice node, blended bilinearly between nodes.
#[derive(Clone, Copy)]
struct ClastNode {
    r_max: f64,
    cover: f64,
    hollow: f64,
    talus: f64,
    down: [f64; 2],
    alluvium: f64,
    layer: f64,
}

impl ClastNode {
    fn bilerp(n: [&ClastNode; 4], u: f64, v: f64) -> ClastNode {
        let w = [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v];
        let f = |g: fn(&ClastNode) -> f64| (0..4).map(|k| w[k] * g(n[k])).sum::<f64>();
        let (dx, dz) = (f(|c| c.down[0]), f(|c| c.down[1]));
        let dl = (dx * dx + dz * dz).sqrt();
        ClastNode {
            r_max: f(|c| c.r_max),
            cover: f(|c| c.cover),
            hollow: f(|c| c.hollow),
            talus: f(|c| c.talus),
            down: if dl > 1e-9 { [dx / dl, dz / dl] } else { [1.0, 0.0] },
            alluvium: f(|c| c.alluvium),
            // The nearest node's bed: a bed index does not blend.
            layer: n[[0, 1, 2, 3][(u >= 0.5) as usize + 2 * (v >= 0.5) as usize]].layer,
        }
    }
}

/// A point's handed-down state.
#[derive(Clone, Copy, Debug)]
pub struct Fields {
    /// Surface elevation (m).
    pub height: f64,
    /// Loose cover over the rock (m).
    pub loose: f64,
    /// Bed under the cover (index into the rock column; `layers.len()` is the basement).
    pub layer: usize,
    /// Contributing area (m²) of the nearest cell: where water gathers.
    pub area: f64,
    /// On an arid basin's flat floor.
    pub playa: bool,
}

/// Band B's solve with what band C reads from it.
pub struct RegionField {
    pub input: RegionInput,
    pub region: Region,
    /// Distance to the nearest bare rock per band B cell (m): how far a grain has travelled, and
    /// so how much it has worn and sorted (downstream fining).
    from_rock: Vec<f64>,
    /// `input.hash()`, kept: band C seeds every sample with it, and hashing the whole input file
    /// per sample was 3% of the game's CPU (PG-G profile, 2026-12-13).
    seed: u64,
}

/// Uniform cubic B-spline weights for a fraction t in [0, 1): C2 and approximating, so a channel
/// one band B cell wide does not bead where it runs diagonally.
fn cr(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    let t2 = t * t;
    let t3 = t2 * t;
    [s * s * s / 6.0, (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0, (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0, t3 / 6.0]
}

/// B-spline weight derivatives (per unit t).
fn dcr(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    let t2 = t * t;
    [-0.5 * s * s, (9.0 * t2 - 12.0 * t) / 6.0, (-9.0 * t2 + 6.0 * t + 3.0) / 6.0, 0.5 * t2]
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl RegionField {
    pub fn new(input: RegionInput, region: Region) -> Self {
        // Distance to the nearest risen bare rock (a chamfer transform, two passes): the run a grain
        // has had since it left the range, measured as fans are, from the rock's edge. Smooth
        // between cells, unlike a distance along one flow path.
        let n = region.n;
        // Sources are bare rock that has risen (the ranges that shed the load), not the low
        // bare patches a basin's floor or an open edge leaves.
        let mut from_rock: Vec<f64> =
            (0..n * n).map(|k| if region.loose[k] < 0.5 && region.risen[k] > 50.0 { 0.0 } else { 20_000.0 }).collect();
        let (c, dg) = (region.cell, region.cell * std::f64::consts::SQRT_2);
        for pass in 0..2 {
            for t in 0..n * n {
                let k = if pass == 0 { t } else { n * n - 1 - t };
                let (i, j) = ((k % n) as i64, (k / n) as i64);
                let s = if pass == 0 { -1 } else { 1 };
                for (di, dj, d) in [(s, 0, c), (0, s, c), (s, s, dg), (-s, s, dg)] {
                    let (p, q) = (i + di, j + dj);
                    if p < 0 || q < 0 || p >= n as i64 || q >= n as i64 {
                        continue;
                    }
                    let v = from_rock[q as usize * n + p as usize] + d;
                    if v < from_rock[k] {
                        from_rock[k] = v;
                    }
                }
            }
        }
        RegionField { seed: input.hash(), input, region, from_rock }
    }

    /// Band B's own surface at (x, z), without band C's detail.
    pub fn coarse_height(&self, x: f64, z: f64) -> f64 {
        self.height_b(x, z)
    }

    /// Surface elevation at region point (x, z) (m): band B's surface and band C's detail.
    pub fn height(&self, x: f64, z: f64) -> f64 {
        self.height_b(x, z) + self.detail(x, z)
    }

    /// Band C's detail at (x, z) (m, at most zero: gullies cut, spurs stay).
    pub fn detail(&self, x: f64, z: f64) -> f64 {
        self.surface(x, z).detail
    }

    /// Band C at (x, z): the detail and what it knows about the point.
    pub fn surface(&self, x: f64, z: f64) -> Surface {
        let mut s = self.surface_base(x, z);
        let (cut, bed) = self.channel(x, z);
        s.detail -= cut;
        s.thread = s.thread.max(bed);
        s.detail += self.microrelief(x, z, &s);
        s
    }

    /// The active channel along band B's network (the spine): where band B carries more than
    /// CHANNEL_AREA, a bed of width 3 sqrt(A / 1 km²) m (hydraulic geometry: width with the
    /// square root of discharge), cut about 0.25 width^0.6 deep below the valley floor with banks at
    /// 1:1.5, along the segments between band B's cell centres and their receivers, the query
    /// point warped by up to 30 m so the line wanders as a wash does. Returns the depth cut and how
    /// much of the point is on the bed (1 on it, 0 off).
    fn channel(&self, x: f64, z: f64) -> (f64, f64) {
        let r = &self.region;
        let n = r.n as i64;
        let seed = self.seed;
        let wx = x + 30.0 * det::fbm3(seed, 0x4348_4e58, [x, 0.0, z], 1.0 / 260.0, 3);
        let wz = z + 30.0 * det::fbm3(seed, 0x4348_4e5a, [x, 0.0, z], 1.0 / 260.0, 3);
        let (ci, cj) = ((wx / r.cell).floor() as i64, (wz / r.cell).floor() as i64);
        let centre = |k: usize| (((k as i64 % n) as f64 + 0.5) * r.cell, ((k as i64 / n) as f64 + 0.5) * r.cell);
        let (mut cut, mut bed) = (0.0f64, 0.0f64);
        for j in cj - 2..=cj + 2 {
            for i in ci - 2..=ci + 2 {
                if i < 0 || j < 0 || i >= n || j >= n {
                    continue;
                }
                let k = (j * n + i) as usize;
                let rk = r.receiver[k] as usize;
                if rk == k || r.area[k] < CHANNEL_AREA || r.playa[k] || r.playa[rk] {
                    continue;
                }
                let ((ax, az), (bx, bz)) = (centre(k), centre(rk));
                let (dx, dz) = (bx - ax, bz - az);
                let t = (((wx - ax) * dx + (wz - az) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
                let (px, pz) = (ax + dx * t - wx, az + dz * t - wz);
                let dist = (px * px + pz * pz).sqrt();
                let area = r.area[k] + (r.area[rk] - r.area[k]) * t;
                let width = 3.0 * (area / 1.0e6).sqrt();
                // About 0.25 width^0.6 (sqrt only, P4), at most 4 m.
                let depth = (0.25 * width.sqrt() * (1.0 + 0.1 * width.sqrt().sqrt())).min(4.0);
                // Fade in over the first doubling of area, so the channel head is not a step.
                let head = smoothstep(CHANNEL_AREA, 2.0 * CHANNEL_AREA, area);
                let half = 0.5 * width;
                let bank = 1.5 * depth;
                let on = 1.0 - smoothstep(half, half + bank, dist);
                let c = depth * head * on;
                if c > cut {
                    cut = c;
                }
                bed = bed.max(head * (1.0 - smoothstep(half * 0.8, half, dist)));
            }
        }
        (cut, bed)
    }

    /// Relief under band C's gullies, a few metres across: on alluvium, bars and swales stretched
    /// down the slope (up to 0.4 m, finer and lower on old ground between threads); on rock,
    /// knobs and hollows (up to 1.2 m) that roughen the slope the way joints and weathering do.
    /// None on a playa (its floor is flat by how it forms).
    fn microrelief(&self, x: f64, z: f64, s: &Surface) -> f64 {
        let r = &self.region;
        let n = r.n as i64;
        let k = |a: i64, b: i64| (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
        let [playa, _, _] = self.spline(self.grid(x, z), |a, b| [if r.playa[k(a, b)] { 1.0 } else { 0.0 }, 0.0, 0.0]);
        let open = 1.0 - smoothstep(0.2, 0.6, playa);
        if open <= 0.0 {
            return 0.0;
        }
        let seed = self.seed;
        let (gx, gz) = self.gradient_b(x, z);
        let g = (gx * gx + gz * gz).sqrt();
        // Bars: low stripes running down the slope (blended from lattice points, so the frame
        // turns with the slope without shearing far-off coordinates), broken by plain noise.
        let (ux, uz) = if g > 1e-6 { (gx / g, gz / g) } else { (1.0, 0.0) };
        let stripes = gullies(seed, 32, x, z, 14.0, ux, uz).0;
        let bars = 0.6 * stripes + 0.4 * det::fbm3(seed, 0x4241_5253, [x, 0.0, z], 1.0 / 10.0, 2);
        let bar_amp = 0.4 * (0.5 + 0.5 * s.thread);
        let knobs = det::fbm3(seed, 0x4b4e_4f42, [x, 0.0, z], 1.0 / 16.0, 3);
        let rock = 1.2 * smoothstep(0.15, 0.6, s.slope);
        open * (s.wash * bar_amp * bars + (1.0 - s.wash) * rock * knobs)
    }

    /// Band C before the channel and the microrelief: gullies, wash threads and ledges.
    fn surface_base(&self, x: f64, z: f64) -> Surface {
        // Per-cell controls, blended by the B-spline so no cell edge or corner shows: the critical slope of what
        // is at the surface, how much of the full cut it allows (loose cover takes shallow rills,
        // bare rock the full gullies, a playa or a channel floor none).
        let (i, j, u, v) = self.grid(x, z);
        let r = &self.region;
        let n = r.n as i64;
        let cut = |a: i64, b: i64| -> (f64, f64, f64) {
            let k = (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
            if r.playa[k] {
                return (self.input.sediment.critical_slope, 0.0, 0.0);
            }
            let loose = r.loose[k];
            let sc = if loose > 1.0 {
                self.input.sediment.critical_slope
            } else {
                self.input.layer(r.layer[k] as usize).critical_slope
            };
            let cover = 1.0 - 0.7 * smoothstep(0.5, 3.0, loose);
            // A floor where band B's own channel runs: from 30 cells of area, gone by 300.
            let floor = 1.0 - smoothstep(30.0, 300.0, r.area[k] / (r.cell * r.cell));
            (sc, cover * floor, smoothstep(0.5, 3.0, loose))
        };
        let [sc, cover, wash] = self.spline((i, j, u, v), |a, b| {
            let c = cut(a, b);
            [c.0, c.1, c.2]
        });
        let (mut gx, mut gz) = self.gradient_b(x, z);
        let coarse_slope = (gx * gx + gz * gz).sqrt();
        let mut out = Surface {
            detail: 0.0,
            wash,
            thread: 0.0,
            slope: coarse_slope,
            coarse_slope,
            critical_slope: sc,
            hollow: 0.0,
            down: if coarse_slope > 1e-9 { [-gx / coarse_slope, -gz / coarse_slope] } else { [1.0, 0.0] },
        };
        if cover <= 0.0 && wash <= 0.0 {
            return out;
        }
        let seed = self.seed;
        let mut d = 0.0;
        // Alluvium: shallow threads with flat floors and low steep banks, running down the fan or
        // the valley floor and splitting and rejoining as the lattice points hand over. A floor
        // takes the inner fifth of each stripe's width.
        if wash > 0.0 {
            let s = (gx * gx + gz * gz).sqrt();
            if s > 0.002 {
                for (o, &(len, depth)) in WASH.iter().enumerate() {
                    let (h, _, _) = gullies(seed, 16 + o as u64, x, z, len, gx / s, gz / s);
                    let floor = smoothstep(0.4, 0.8, 0.5 * (1.0 - h));
                    d -= depth * wash * floor;
                    out.thread = out.thread.max(floor * smoothstep(0.0, 0.5, wash));
                }
            }
        }
        for (o, &(len, share)) in OCTAVES.iter().enumerate() {
            let s = (gx * gx + gz * gz).sqrt();
            // Steeper ground is cut deeper; under a tenth of the critical slope, not at all.
            let steep = smoothstep(0.1 * sc, 0.8 * sc, s);
            if steep <= 0.0 {
                continue;
            }
            let amp = len * sc / core::f64::consts::PI * share * steep * cover;
            let (h, dhx, dhz) = gullies(seed, o as u64, x, z, len, gx / s, gz / s);
            // h in [-1, 1]. The cut is the cube of (1 - h) / 2, so gully floors are narrow and the
            // ground between stays broad and rounded, as on real dissected slopes: 0 on a spur,
            // -amp on a floor.
            let q = 0.5 * (1.0 - h);
            d -= amp * q * q * q;
            if len <= 32.0 {
                out.hollow = out.hollow.max(smoothstep(0.6, 0.95, q) * steep * cover);
            }
            let k = amp * 1.5 * q * q;
            gx += k * dhx;
            gz += k * dhz;
        }
        out.slope = (gx * gx + gz * gz).sqrt();
        if out.slope > 1e-9 {
            out.down = [-gx / out.slope, -gz / out.slope];
        }
        out.detail = d + self.ledges(x, z, self.height_b(x, z) + d, out.slope, (i, j, u, v));
        out
    }

    /// The loose grains at the surface at (x, z), from the fields alone (W6's sufficient-state
    /// check: one rule, no sites).
    /// - Alluvium: the source rock's blocks, worn and sorted as they travel (downstream fining,
    ///   Sternberg's law in a rational form): D50 = D0 / (1 + x / 1.5 km)², with D0 half the
    ///   source's joint spacing and x the run over loose ground since the rock, so a fan's head holds
    ///   cobbles and boulders and its toe sand. Wash floors and bars carry the coarse load (1.4
    ///   times that at most); the ground between threads keeps the finer (six tenths).
    /// - Bare rock: blocks the size of its joints and their fragments, a blanket of them on any
    ///   slope, thickest where the slope stands near the bed's critical slope (talus).
    /// - A playa: clay, no stones.
    pub fn grain(&self, x: f64, z: f64) -> Grain {
        self.ground(x, z).grain
    }

    /// What lies loose at (x, z), with the parts of the point the stones need.
    fn ground(&self, x: f64, z: f64) -> Ground {
        let s = self.surface(x, z);
        let r = &self.region;
        let n = r.n as i64;
        let k = |a: i64, b: i64| (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
        let g = self.grid(x, z);
        let [risen, playa, loose] =
            self.spline(g, |a, b| [r.risen[k(a, b)], if r.playa[k(a, b)] { 1.0 } else { 0.0 }, r.loose[k(a, b)]]);
        // Alluvium by its depth (the playa's floor counts: it is the finest of it), each cell's
        // share blended as band C's surface blends it: the spline of the depth itself carries a
        // valley's tens of metres of fill up the slopes beside it.
        let _ = loose;
        let alluvium = s.wash;
        let h = self.height_b(x, z) + s.detail;
        let layer = self.input.layer_at(x, z, h, risen);
        let block = 0.5 * self.input.layer(layer).joint_spacing_m;
        let [x_run, _, _] = self.spline(g, |a, b| [self.from_rock[k(a, b)], 0.0, 0.0]);
        let worn = 1.0 + x_run.max(0.0) / 1500.0;
        let source = 0.5 * self.input.rock.basement.joint_spacing_m.max(self.input.layer(layer).joint_spacing_m);
        let fan = (source / (worn * worn)).max(0.0005) * (0.6 + 0.8 * s.thread);
        let d50 = block + (fan - block) * alluvium;
        let talus = smoothstep(0.5, 0.9, s.slope / s.critical_slope);
        // Weathered rock keeps a blanket of its own pieces: a third of the ground on gentle rock,
        // two thirds near the critical slope (desert-slope.md: a continuous cover of 2 to 30 cm
        // fragments on slopes, thinner on crests).
        let cover = (0.35 + 0.3 * talus) * (1.0 - alluvium) + 0.35 * alluvium;
        let dry_lake = smoothstep(0.3, 0.6, playa);
        Ground { grain: Grain { d50_m: d50, cover: cover * (1.0 - dry_lake) }, surface: s, alluvium, talus, layer }
    }

    /// The clast fields at a node of the 1 m stone lattice (a pure function of the node).
    fn clast_node(&self, i: i64, j: i64) -> ClastNode {
        let (x, z) = (i as f64 * NODE, j as f64 * NODE);
        let g = self.ground(x, z);
        let s = &g.surface;
        // The largest piece the ground holds: a joint block on rock (a block breaks out whole,
        // up to the joint spacing, twice the median), on alluvium three times the median the
        // fan's sorting leaves.
        let rock_max = 2.0 * g.grain.d50_m;
        let fan_max = 3.0 * g.grain.d50_m;
        let d_max = rock_max + (fan_max - rock_max) * g.alluvium;
        // Gully and rill floors on bare slopes hold the coarse lag; on a slope near its critical
        // slope the blocks that roll gather (talus).
        ClastNode {
            r_max: 0.5 * d_max,
            cover: g.grain.cover,
            hollow: s.hollow * (1.0 - g.alluvium),
            talus: g.talus * (1.0 - g.alluvium),
            down: s.down,
            alluvium: g.alluvium,
            layer: g.layer as f64,
        }
    }

    /// The stones of radius 3 cm and up in the box [x0, x1) x [z0, z1) (region metres).
    ///
    /// Sizes follow a fragmentation law: in each doubling of radius from 3 cm to the largest
    /// piece the ground holds, the stones cover a share of the ground that falls as r^-0.3
    /// (number of stones larger than D going as D^-2.3, as measured on talus and colluvium), so
    /// gravel outnumbers cobbles and a boulder is rare. Where they lie follows the slope's
    /// processes: overland flow strips fines from rills and gully floors and leaves the coarse
    /// pieces there, blocks gather where the slope stands near its critical slope, and the cover
    /// comes in patches stretched down the slope (stone stripes, wash lines) with patches of
    /// bare fine soil between, the larger sizes more clumped than the small. A class's patches
    /// share part of their pattern with every other class's, so stony ground is stony at every
    /// size. Each class has its own lattice (cell twice its largest radius) with at most one
    /// stone a cell; a stone that would sit inside a larger one is left out. A pure function of
    /// the region and the cell, so overlapping queries agree (decision 0023).
    pub fn stones(&self, x0: f64, z0: f64, x1: f64, z1: f64) -> Vec<Stone> {
        // Larger stones reach into the box from outside it; the smaller ones they exclude depend
        // on them, so the lattice of nodes and the larger classes cover the box and a margin.
        let margin = 2.0 * CLASSES.last().unwrap().1 + 1.0;
        let (ni0, nj0) = (((x0 - margin) / NODE).floor() as i64, ((z0 - margin) / NODE).floor() as i64);
        let (ni1, nj1) = (((x1 + margin) / NODE).ceil() as i64 + 1, ((z1 + margin) / NODE).ceil() as i64 + 1);
        let w = (ni1 - ni0 + 1) as usize;
        let nodes: Vec<ClastNode> =
            (nj0..=nj1).flat_map(|j| (ni0..=ni1).map(move |i| (i, j))).map(|(i, j)| self.clast_node(i, j)).collect();
        let node_at = |x: f64, z: f64| -> ClastNode {
            let (gx, gz) = (x / NODE, z / NODE);
            let (i, j) = (gx.floor() as i64, gz.floor() as i64);
            let (u, v) = (gx - i as f64, gz - j as f64);
            let at = |a: i64, b: i64| &nodes[(b - nj0) as usize * w + (a - ni0) as usize];
            ClastNode::bilerp([at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)], u, v)
        };
        let seed = self.seed;
        let total: f64 = CLASS_SHARE.iter().sum();
        // Accepted stones of larger classes, bucketed on a 1 m grid for the overlap test.
        let mut placed: std::collections::HashMap<(i64, i64), Vec<Stone>> = std::collections::HashMap::new();
        let mut out = Vec::new();
        for c in (0..CLASSES.len()).rev() {
            let (r_lo, r_hi) = CLASSES[c];
            let cell = 2.0 * r_hi;
            let reach = if c + 1 == CLASSES.len() { 0.0 } else { margin - 1.0 - r_hi };
            let (bx0, bz0, bx1, bz1) = (x0 - reach, z0 - reach, x1 + reach, z1 + reach);
            let r_mid = (r_lo * r_hi).sqrt();
            let big = smoothstep(0.04, 0.3, r_mid);
            // Patch scale grows with the stones: a few metres for gravel, ten for boulders.
            let patch = (16.0 * r_hi).clamp(2.5, 12.0);
            let sigma = 0.8 + 0.6 * big;
            let tag = 0x434c_5300 + c as u64;
            let mut fresh = Vec::new();
            for j in (bz0 / cell).floor() as i64..(bz1 / cell).ceil() as i64 {
                for i in (bx0 / cell).floor() as i64..(bx1 / cell).ceil() as i64 {
                    let hh = det::hash(seed, tag, i, j, 0, 0);
                    let x = (i as f64 + det::unit(hh)) * cell;
                    let z = (j as f64 + det::unit(det::mix(hh))) * cell;
                    if x < bx0 || x >= bx1 || z < bz0 || z >= bz1 {
                        continue;
                    }
                    let nd = node_at(x, z);
                    if nd.cover <= 0.0 || nd.r_max < r_lo {
                        continue;
                    }
                    // Radius drawn across the class, no larger than the ground's largest piece;
                    // the chance below goes as 1 / r^2, so small ones outnumber large inside it too.
                    let top = r_hi.min(nd.r_max);
                    let u = det::unit(det::mix(hh ^ 0x9e37));
                    let radius = r_lo + (top - r_lo) * u;
                    // The class's share, cut where the largest piece ends inside it.
                    let span = ((top - r_lo) / (r_hi - r_lo)).clamp(0.0, 1.0);
                    let share = CLASS_SHARE[c] / total * span;
                    // Coarse lag on rill and gully floors, where the flow took the small pieces; blocks
                    // gathered near the critical slope; fewer boulders on the open slope between.
                    let process =
                        (1.0 + big * (3.0 * nd.hollow + 1.2 * nd.talus - 0.4) - 0.8 * (1.0 - big) * nd.hollow).max(0.1);
                    let (shared, own) = self.clast_patches(x, z, nd.down, patch, tag);
                    // Pockets of fine soil tens of centimetres across between the stones (about one
                    // ground in eight), larger where the shared field is low; never a bare metre on
                    // a stony slope (desert-slope.md).
                    let fines = det::fbm3(seed, 0x4649_4e45, [x, 0.0, z], 1.0 / 0.8, 2) / 0.3 + 0.4 * shared;
                    let soil = smoothstep(-1.4, -0.8, fines) * (1.0 - nd.alluvium) + nd.alluvium;
                    let n = 0.7 * shared + 0.7 * own;
                    let clump = det::exp(sigma * n - 0.5 * sigma * sigma);
                    let cover = nd.cover * share * process * clump * soil;
                    let chance = cover * cell * cell / (core::f64::consts::PI * radius * radius);
                    if det::unit(det::mix(hh ^ 0x7f4a)) >= chance {
                        continue;
                    }
                    // Not inside a larger stone (a little overlap reads as stones touching).
                    let inside = (-1..=1).any(|dj| {
                        (-1..=1).any(|di| {
                            placed.get(&((x.floor() as i64) + di, (z.floor() as i64) + dj)).is_some_and(|v| {
                                v.iter().any(|s| {
                                    let (dx, dz) = (s.x - x, s.z - z);
                                    let lim = 0.85 * (s.radius + radius);
                                    dx * dx + dz * dz < lim * lim
                                })
                            })
                        })
                    }) || self.near_big(&placed, x, z, radius);
                    if inside {
                        continue;
                    }
                    let lh = det::mix(hh ^ 0x4c49);
                    let layer = self.stone_layer(nd.layer, nd.alluvium, lh);
                    fresh.push(Stone { x, z, radius, layer });
                }
            }
            for st in fresh {
                if st.x >= x0 && st.x < x1 && st.z >= z0 && st.z < z1 {
                    out.push(st);
                }
                placed.entry((st.x.floor() as i64, st.z.floor() as i64)).or_default().push(st);
            }
        }
        out
    }

    /// A stone of radius over 1.4 m reaches past the 3 x 3 buckets the overlap test reads; look
    /// for those within their own reach.
    fn near_big(&self, placed: &std::collections::HashMap<(i64, i64), Vec<Stone>>, x: f64, z: f64, r: f64) -> bool {
        let reach = (2.0 * CLASSES.last().unwrap().1).ceil() as i64;
        let (ci, cj) = (x.floor() as i64, z.floor() as i64);
        for dj in -reach..=reach {
            for di in -reach..=reach {
                if di.abs() <= 1 && dj.abs() <= 1 {
                    continue;
                }
                if let Some(v) = placed.get(&(ci + di, cj + dj)) {
                    for s in v {
                        if s.radius < 1.0 {
                            continue;
                        }
                        let (dx, dz) = (s.x - x, s.z - z);
                        let lim = 0.85 * (s.radius + r);
                        if dx * dx + dz * dz < lim * lim {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Patch fields at (x, z), each of about unit spread: one shared by every size (stony
    /// ground against fine soil) and one of the class's own. Each is part stripes running down
    /// the slope (from the same jittered lattice the gullies use, so the frame turns with the
    /// slope without shearing far coordinates) and part plain noise, so a stripe breaks up.
    fn clast_patches(&self, x: f64, z: f64, down: [f64; 2], patch: f64, tag: u64) -> (f64, f64) {
        let seed = self.seed;
        let shared_stripes = gullies(seed, 40, x, z, 7.0, down[0], down[1]).0;
        let shared_noise = det::fbm3(seed, 0x534f_494c, [x, 0.0, z], 1.0 / 6.0, 3);
        let own_stripes = gullies(seed, tag, x, z, patch, down[0], down[1]).0;
        let own_noise = det::fbm3(seed, tag ^ 0x5041_5443, [x, 0.0, z], 1.0 / patch, 2);
        // Each part has a spread (standard deviation) of about 0.3 (measured over 40,000 points);
        // scaled to unit spread and summed, each field has unit spread.
        let unit = |stripes: f64, noise: f64| (stripes / 0.29 + noise / 0.31) * core::f64::consts::FRAC_1_SQRT_2;
        (unit(shared_stripes, shared_noise), unit(own_stripes, own_noise))
    }

    /// The bed a stone came from: on rock the bed it lies on, mostly (a few have come down from
    /// the beds above); on alluvium any bed of the range, the basement among them.
    fn stone_layer(&self, here: f64, alluvium: f64, h: u64) -> u16 {
        let beds = self.input.rock.layers.len() + 1;
        let local = (here.round() as usize).min(beds - 1);
        let mixed = det::unit(h) < 0.15 + 0.7 * alluvium;
        let l = if mixed { (det::mix(h) % beds as u64) as usize } else { local };
        l as u16
    }

    /// Bedded rock that stands steep breaks into benches and cliffs along its beds: in depth below
    /// the dipping top of the column, bed packages about 15 joint spacings thick (uneven) are
    /// remapped by the cube of their fraction, so a hard package's top is a bench and its base a
    /// cliff up to three times steeper than the slope; soft packages stay as slopes. Only on bare rock, on slopes past a third of the bed's critical slope, and only
    /// in beds strong enough to stand (critical slope over 0.7). Returns the change in height.
    fn ledges(&self, x: f64, z: f64, h: f64, slope: f64, (i, j, u, v): (i64, i64, f64, f64)) -> f64 {
        let r = &self.region;
        let [loose, risen, _] =
            self.spline((i, j, u, v), |a, b| [self.at(&r.loose, a, b), self.at(&r.risen, a, b), 0.0]);
        let bare = 1.0 - smoothstep(0.3, 1.5, loose);
        if bare <= 0.0 {
            return 0.0;
        }
        let rock = &self.input.rock;
        if self.input.layer_at(x, z, h, risen) >= rock.layers.len() {
            return 0.0; // the basement is massive
        }
        let layer = self.input.layer(self.input.layer_at(x, z, h, risen));
        let strength = bare
            * smoothstep(0.7, 1.0, layer.critical_slope)
            * smoothstep(0.3 * layer.critical_slope, 0.6 * layer.critical_slope, slope);
        if strength <= 0.0 {
            return 0.0;
        }
        let top = rock.top_m - rock.dip_slope * (x * rock.dip_toward[0] + z * rock.dip_toward[1]) + risen;
        let depth = top - h;
        let period = 15.0 * layer.joint_spacing_m;
        // Bed packages of uneven thickness: a monotone warp of depth (its slope stays above 0.3).
        let t0 = depth / period;
        let t = t0 + 0.12 * det::sin_turn(0.37 * t0) + 0.08 * det::sin_turn(0.83 * t0 + 0.3);
        let bed = t.floor();
        // Three packages in five are hard enough to stand as a cliff, each to its own degree.
        let hb = det::hash(self.seed, 0x4c45_4447, bed as i64, 0, 0, 0);
        let hard = det::unit(hb);
        if hard < 0.4 {
            return 0.0;
        }
        let f = t - bed;
        // The remap in warped units, back to metres through the warp's local slope.
        let dt = 1.0
            + 0.12 * 0.37 * core::f64::consts::TAU * det::cos_turn(0.37 * t0)
            + 0.08 * 0.83 * core::f64::consts::TAU * det::cos_turn(0.83 * t0 + 0.3);
        let shift = (f * f * f - f) * period / dt;
        // Deeper in the column is lower ground.
        // A bed's ledge comes and goes along the slope (it thins, is buried by its own talus,
        // or is cut out by a gully), on a pattern of its own a few hundred metres across.
        let along = smoothstep(-0.15, 0.35, det::fbm3(hb, 0x4c41_5445, [x, 0.0, z], 1.0 / 260.0, 3));
        -shift * strength * along * ((hard - 0.4) / 0.6).sqrt()
    }

    pub fn size_m(&self) -> f64 {
        self.region.n as f64 * self.region.cell
    }

    /// Grid position of region point (x, z): the cell below-left of it and the fractions.
    fn grid(&self, x: f64, z: f64) -> (i64, i64, f64, f64) {
        let r = &self.region;
        let gx = (x / r.cell - 0.5).clamp(0.0, (r.n - 1) as f64);
        let gz = (z / r.cell - 0.5).clamp(0.0, (r.n - 1) as f64);
        let (i, j) = (gx.floor() as i64, gz.floor() as i64);
        (i, j, gx - i as f64, gz - j as f64)
    }

    fn at(&self, v: &[f64], i: i64, j: i64) -> f64 {
        let n = self.region.n as i64;
        v[(j.clamp(0, n - 1) * n + i.clamp(0, n - 1)) as usize]
    }

    /// Band B's surface at region point (x, z) (m), smooth (C2) through its cells.
    fn height_b(&self, x: f64, z: f64) -> f64 {
        let (i, j, u, v) = self.grid(x, z);
        let (wu, wv) = (cr(u), cr(v));
        let mut h = 0.0;
        for (b, wb) in wv.iter().enumerate() {
            let mut row = 0.0;
            for (a, wa) in wu.iter().enumerate() {
                row += wa * self.at(&self.region.z, i - 1 + a as i64, j - 1 + b as i64);
            }
            h += wb * row;
        }
        h
    }

    /// Three per-cell values at a grid position, blended by the cubic B-spline over the 4 x 4
    /// cells around it: smooth (C2) everywhere, so no cell's edge shows in what they control.
    fn spline(&self, (i, j, u, v): (i64, i64, f64, f64), f: impl Fn(i64, i64) -> [f64; 3]) -> [f64; 3] {
        let (wu, wv) = (cr(u), cr(v));
        let mut o = [0.0; 3];
        for (b, wb) in wv.iter().enumerate() {
            for (a, wa) in wu.iter().enumerate() {
                let c = f(i - 1 + a as i64, j - 1 + b as i64);
                let w = wa * wb;
                o[0] += w * c[0];
                o[1] += w * c[1];
                o[2] += w * c[2];
            }
        }
        o
    }

    /// Band B's surface gradient at (x, z) (dh/dx, dh/dz), from the B-spline weights.
    fn gradient_b(&self, x: f64, z: f64) -> (f64, f64) {
        let (i, j, u, v) = self.grid(x, z);
        let (wu, wv, du, dv) = (cr(u), cr(v), dcr(u), dcr(v));
        let (mut hx, mut hz) = (0.0, 0.0);
        for b in 0..4 {
            for a in 0..4 {
                let h = self.at(&self.region.z, i - 1 + a as i64, j - 1 + b as i64);
                hx += du[a] * wv[b] * h;
                hz += wu[a] * dv[b] * h;
            }
        }
        (hx / self.region.cell, hz / self.region.cell)
    }

    /// The handed-down state at region point (x, z).
    pub fn fields(&self, x: f64, z: f64) -> Fields {
        Fields { height: self.height(x, z), ..self.fields_b(x, z) }
    }

    /// Band B's fields at (x, z), with its own surface height.
    fn fields_b(&self, x: f64, z: f64) -> Fields {
        let (i, j, u, v) = self.grid(x, z);
        let bil = |f: &[f64]| {
            let a = self.at(f, i, j) + (self.at(f, i + 1, j) - self.at(f, i, j)) * u;
            let b = self.at(f, i, j + 1) + (self.at(f, i + 1, j + 1) - self.at(f, i, j + 1)) * u;
            a + (b - a) * v
        };
        let r = &self.region;
        let n = r.n as i64;
        let (ni, nj) = ((i + (u >= 0.5) as i64).clamp(0, n - 1), (j + (v >= 0.5) as i64).clamp(0, n - 1));
        let k = (nj * n + ni) as usize;
        Fields {
            height: self.height_b(x, z),
            loose: bil(&r.loose),
            layer: r.layer[k] as usize,
            area: r.area[k],
            playa: r.playa[k],
        }
    }

    /// The form view's tint at (x, z), on ground at height h: the bed actually cut there (so
    /// contacts follow the ground, as strata do), under loose cover as it thickens, and the playa,
    /// each blended across band B's cells so no cell edge shows.
    pub fn tint_at(&self, x: f64, z: f64, h: f64) -> [f64; 3] {
        let r = &self.region;
        let n = r.n as i64;
        let k = |a: i64, b: i64| (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
        let [loose, risen, playa] = self.spline(self.grid(x, z), |a, b| {
            [r.loose[k(a, b)], r.risen[k(a, b)], if r.playa[k(a, b)] { 1.0 } else { 0.0 }]
        });
        let rock = self.input.layer(self.input.layer_at(x, z, h, risen)).tint;
        let alluvium = [0.72, 0.64, 0.5];
        let t = smoothstep(0.5, 3.0, loose);
        let lake = [0.78, 0.76, 0.7];
        [0, 1, 2].map(|c| {
            let g = rock[c] + (alluvium[c] - rock[c]) * t;
            g + (lake[c] - g) * playa
        })
    }

    /// The form view's tint for one handed-down field (T6), on ground at height h: 0 the rock
    /// and its cover (tint_at), 1 loose cover depth (0 to 30 m), 2 grain size (D50, 1 mm to 1 m),
    /// 3 where water runs (band B's contributing area, the active channel's bed, the playa),
    /// 4 surface age (young in the active wash, older on the ground between threads and on
    /// flatter fan surfaces; rock is not dated), 5 slope (flat to 1.2).
    pub fn field_tint(&self, field: u32, x: f64, z: f64, h: f64) -> [f64; 3] {
        let r = &self.region;
        let n = r.n as i64;
        let k = |a: i64, b: i64| (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
        let g = self.grid(x, z);
        let unit = |v: f64| v.clamp(0.0, 1.0);
        match field {
            1 => {
                let [loose, _, _] = self.spline(g, |a, b| [r.loose[k(a, b)], 0.0, 0.0]);
                ramp(unit(loose.max(0.0).sqrt() / 30f64.sqrt()))
            }
            2 => {
                let d = self.grain(x, z).d50_m;
                // Fourth root spreads sand, gravel, cobbles and boulders over the ramp.
                let q = |v: f64| v.sqrt().sqrt();
                ramp(unit((q(d) - q(0.001)) / (q(1.0) - q(0.001))))
            }
            3 => {
                let [area, playa, _] = self.spline(g, |a, b| {
                    [r.area[k(a, b)] / (r.cell * r.cell), if r.playa[k(a, b)] { 1.0 } else { 0.0 }, 0.0]
                });
                let (_, bed) = self.channel(x, z);
                let wet = unit(area.max(0.0).sqrt().sqrt() / 1000f64.sqrt().sqrt());
                let base = [0.85 - 0.6 * wet, 0.85 - 0.4 * wet, 0.85 - 0.05 * wet];
                let lake = [0.62, 0.74, 0.86];
                let chan = [0.1, 0.25, 0.75];
                [0, 1, 2].map(|c| {
                    let v = base[c] + (lake[c] - base[c]) * playa;
                    v + (chan[c] - v) * bed
                })
            }
            4 => {
                let s = self.surface(x, z);
                let [loose, _, _] = self.spline(g, |a, b| [r.loose[k(a, b)], 0.0, 0.0]);
                let alluvium = smoothstep(0.5, 3.0, loose);
                let age = (1.0 - s.thread) * (0.4 + 0.6 * (1.0 - smoothstep(0.0, 0.08, s.coarse_slope)));
                let grey = [0.55, 0.55, 0.55];
                let c = ramp(unit(age));
                [0, 1, 2].map(|q| grey[q] + (c[q] - grey[q]) * alluvium)
            }
            5 => ramp(unit(self.surface(x, z).slope / 1.2)),
            _ => self.tint_at(x, z, h),
        }
    }

    /// Why the ground at (x, z) is as it is, in a few plain lines read off the fields that made
    /// it: what it is made of and how it got there, where its water goes, and its stones. The
    /// form view's "why is this here" readout.
    pub fn why(&self, x: f64, z: f64) -> Vec<String> {
        let r = &self.region;
        let n = r.n as i64;
        let k = |a: i64, b: i64| (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
        let g = self.grid(x, z);
        let [loose, risen, playa] =
            self.spline(g, |a, b| [r.loose[k(a, b)], r.risen[k(a, b)], if r.playa[k(a, b)] { 1.0 } else { 0.0 }]);
        let [from_rock, area, _] = self.spline(g, |a, b| [self.from_rock[k(a, b)], r.area[k(a, b)], 0.0]);
        let s = self.surface(x, z);
        let h = self.height(x, z);
        let bed = self.input.layer(self.input.layer_at(x, z, h, risen));
        let (_, on_bed) = self.channel(x, z);
        let grain = self.grain(x, z);
        let mut out = Vec::new();
        let km = |m: f64| if m >= 1000.0 { format!("{:.1} km", m / 1000.0) } else { format!("{:.0} m", m) };
        // Ground.
        if playa > 0.5 {
            out.push(format!(
                "Dry lake floor: the basin has no way out, so silt and clay settle flat when rain ponds and dries ({:.0} m deep).",
                loose
            ));
        } else if loose > 3.0 {
            out.push(format!(
                "Alluvium {:.0} m deep over {}: gravel and sand the washes carried down from the ranges.",
                loose, bed.name
            ));
        } else if loose > 0.5 {
            out.push(format!("A thin skin of loose gravel ({:.1} m) over {}.", loose, bed.name));
        } else {
            let lift = if risen > 50.0 {
                format!(", raised {:.0} m by the fault and cut down by water", risen)
            } else {
                String::new()
            };
            out.push(format!("Bare {}{}.", bed.name, lift));
        }
        // Water.
        let area_km2 = area / 1.0e6;
        if playa > 0.5 {
            out.push("Every wash in the basin ends here; the water leaves only by drying.".into());
        } else if on_bed > 0.5 {
            out.push(format!(
                "On the bed of the active channel: rain on {:.1} km² upslope runs through here, about {:.0} m wide.",
                area_km2,
                3.0 * area_km2.sqrt()
            ));
        } else if s.thread > 0.5 {
            out.push(format!("In a wash thread: a recent flow path, draining {:.2} km².", area_km2));
        } else if area < 2.0 * r.cell * r.cell {
            out.push("Near a divide: little water gathers here, so the ground stays as it weathers.".into());
        } else if loose > 0.5 {
            out.push(format!(
                "Between washes: older ground that floods rarely (water from {:.2} km² passes nearby).",
                area_km2
            ));
        } else {
            out.push(format!("Water from {:.2} km² gathers and cuts down here.", area_km2));
        }
        // Slope.
        let ratio = s.slope / s.critical_slope.max(1e-6);
        if ratio > 0.8 {
            out.push(format!("Steep ({:.0}°): near the angle at which this ground can stand.", deg(s.slope)));
        } else if s.slope > 0.02 {
            out.push(format!("Slope {:.0}°.", deg(s.slope)));
        } else {
            out.push("Nearly flat.".into());
        }
        // Stones.
        if grain.cover < 0.01 {
            out.push("No stones: nothing coarse reaches this far.".into());
        } else if loose > 0.5 {
            out.push(format!(
                "Stones about {:.0} cm: {} downstream of the nearest risen rock, rounded and broken on the way{}.",
                100.0 * grain.d50_m,
                km(from_rock.max(0.0)),
                if s.thread > 0.5 { "; coarser on the thread floor" } else { "" }
            ));
        } else {
            out.push(format!(
                "Blocks about {:.0} cm: {} breaks along joints {:.1} m apart.",
                100.0 * grain.d50_m,
                bed.name,
                bed.joint_spacing_m
            ));
        }
        out
    }

    /// A plain tint for the form view from one cell's fields: playa, loose cover, or the bed's own.
    pub fn tint(&self, f: &Fields) -> [f64; 3] {
        if f.playa {
            [0.78, 0.76, 0.7]
        } else if f.loose > 1.0 {
            let t = ((f.loose - 1.0) / 3.0).min(1.0);
            let rock = self.input.layer(f.layer).tint;
            let alluvium = [0.72, 0.64, 0.5];
            [0, 1, 2].map(|c| rock[c] + (alluvium[c] - rock[c]) * t)
        } else {
            self.input.layer(f.layer).tint
        }
    }
}

/// A perceptual-ish ramp for field tints, dark blue through teal and green to yellow.
fn ramp(t: f64) -> [f64; 3] {
    const STOPS: [[f64; 3]; 5] =
        [[0.10, 0.08, 0.35], [0.12, 0.35, 0.55], [0.15, 0.6, 0.5], [0.55, 0.8, 0.3], [0.95, 0.9, 0.2]];
    let f = t.clamp(0.0, 1.0) * 4.0;
    let i = (f.floor() as usize).min(3);
    let u = f - i as f64;
    [0, 1, 2].map(|c| STOPS[i][c] + (STOPS[i + 1][c] - STOPS[i][c]) * u)
}

/// One octave of downslope stripes of wavelength `len` at (x, z), for the slope direction (ux, uz):
/// cos of the cross-slope distance from each of the 6 x 6 jittered lattice points near the point,
/// weighted by a bell on distance and normalised. Returns the value in [-1, 1] and its gradient
/// (holding the direction fixed).
fn gullies(seed: u64, octave: u64, x: f64, z: f64, len: f64, ux: f64, uz: f64) -> (f64, f64, f64) {
    let (px, pz) = (x / len, z / len);
    let (ci, cj) = (px.floor() as i64, pz.floor() as i64);
    // Across the slope.
    let (vx, vz) = (-uz, ux);
    let (mut sw, mut sh, mut sx, mut sz) = (0.0, 0.0, 0.0, 0.0);
    for j in cj - 2..=cj + 3 {
        for i in ci - 2..=ci + 3 {
            let hsh = det::hash(seed, 0x4743_0000 + octave, i, j, 0, 0);
            let cx = i as f64 + 0.15 + 0.7 * det::unit(hsh);
            let cz = j as f64 + 0.15 + 0.7 * det::unit(det::mix(hsh));
            let (dx, dz) = (px - cx, pz - cz);
            // Elongated down the slope, so a stripe runs on as a gully rather than a stroke.
            let (along, across) = (dx * ux + dz * uz, dx * vx + dz * vz);
            // Reach 1.5 across, 2.12 along: every point that can reach is in the 6 x 6 cells searched
            // (jitter keeps a point 0.15 inside its cell).
            let r2 = (0.5 * along * along + across * across) / 2.25;
            if r2 >= 1.0 {
                continue;
            }
            let b = (1.0 - r2) * (1.0 - r2) * (1.0 - r2);
            let t = across;
            let c = det::cos_turn(t);
            let sn = det::sin_turn(t);
            sw += b;
            sh += b * c;
            // d/dx cos(2 pi t) with t in lattice units: -2 pi sin * v / len.
            let k = -core::f64::consts::TAU / len * sn * b;
            sx += k * vx;
            sz += k * vz;
        }
    }
    if sw <= 0.0 {
        return (1.0, 0.0, 0.0);
    }
    (sh / sw, sx / sw, sz / sw)
}

/// Degrees from a slope (rise over run), by a rational fit of the arctangent (exactly rounded
/// arithmetic only, P4; within 0.3° up to 60°: only for display).
fn deg(slope: f64) -> f64 {
    let t = slope.abs();
    let (a, inv) = if t > 1.0 { (1.0 / t, true) } else { (t, false) };
    let r = a * (std::f64::consts::FRAC_PI_4 + 0.273 * (1.0 - a)) * (180.0 / std::f64::consts::PI);
    if inv { 90.0 - r } else { r }
}

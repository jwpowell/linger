//! Process-driven dressing of the near field (W2, S1): the desert wash at the site.
//!
//! The site sits on an alluvial fan at the foot of a mountain front. Floods from the catchment above
//! cut an ephemeral channel across the fan, so the dressing follows that process:
//!
//! 1. **Flow.** The design flood comes from the catchment the global drainage gives this cell
//!    (discharge / precipitation = area), with an arid-region peak-flow scaling. Bankfull width and
//!    depth follow downstream hydraulic geometry for sand-bed ephemeral channels (wide and shallow).
//! 2. **Channel.** A centreline runs down the fan slope with gentle, noise-driven bends. The bed is
//!    flat with braid bars; outer bends have steep cut banks, inner bends gentle point bars.
//! 3. **Strata.** The banks expose the fan's deposits: a pavement and silty Av horizon on top, a
//!    carbonate (Bk, caliche) horizon where the climate is dry enough, then alternating debris-flow
//!    gravels and sheetflood sands.
//! 4. **Debris.** Grains on the bed are no larger than the bankfull flow can move (Shields), coarser
//!    on bar heads; boulders lie at the toes of cut banks where the bank slumped; the fan surface
//!    carries a sparse lag of older debris-flow boulders.
//! 5. **Flood line.** Drift (twigs, dry stems) lies along the bank at the stage of the last flood
//!    that overtopped the bars.
//! 6. **Shrubs.** Densest along the channel margins where water soaks in after floods, sparse on the
//!    fan, none on the active bed.
//!
//! Every placement carries a label saying what process put it there (S1: "with labels of what it
//! placed and why"). Everything is a pure function of the seed using exactly rounded arithmetic (P4).

use crate::det;
use crate::global::Global;
use crate::site::Site;

const T_BEND: u64 = 0x5741_5348_0001;
const T_BAR: u64 = 0x5741_5348_0002;
const T_STRATA: u64 = 0x5741_5348_0003;
const T_DEBRIS: u64 = 0x5741_5348_0004;
const T_SHRUB: u64 = 0x5741_5348_0005;
const T_DRIFT: u64 = 0x5741_5348_0006;
const T_FAN: u64 = 0x5741_5348_0007;

/// Surface material at a ground sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Surface {
    /// Desert pavement: a lag of varnished pebbles on the old fan surface.
    Pavement = 0,
    /// Loose sand on the active bed.
    BedSand = 1,
    /// Gravel on bars.
    BarGravel = 2,
    /// A bank face exposing stratum `Wash::strata[..]` (see `Wash::bank_layer`).
    Bank = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Deposit {
    /// Surface lag and vesicular silt (Av horizon).
    AvHorizon,
    /// Pedogenic carbonate (Bk horizon, caliche): white, hard, forms in dry climates.
    Caliche,
    /// Matrix-supported gravel and boulders from a debris flow.
    DebrisFlow,
    /// Laminated sand and fine gravel from a sheetflood.
    Sheetflood,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Layer {
    /// Depth of the layer's top below the fan surface (m).
    pub top: f64,
    pub thickness: f64,
    pub deposit: Deposit,
    pub why: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Item {
    Cobble,
    Boulder,
    Drift,
    Shrub,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    pub item: Item,
    /// Local position (x east, y up, z south), on the dressed ground (m).
    pub pos: [f64; 3],
    /// Characteristic size (m): grain diameter, drift length, shrub height.
    pub size: f64,
    /// Orientation in [0, 1) of a turn.
    pub turn: f64,
    /// Which deposit a clast came from (cobbles and boulders).
    pub from: Option<Deposit>,
    /// What process placed it here.
    pub why: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Flow {
    pub catchment_km2: f64,
    /// Design (bankfull) flood peak (m³/s).
    pub peak_m3s: f64,
    pub width_m: f64,
    pub depth_m: f64,
    /// Down-fan slope (m/m) and direction (unit, x east and z south).
    pub slope: f64,
    pub downslope: [f64; 2],
    /// Largest grain the bankfull flow can move on the bed (m), from the Shields criterion.
    pub max_grain_m: f64,
    /// Stage of the last flood line above the bed (m).
    pub flood_stage_m: f64,
}

/// Signed distance to the edge of the wash's bed sand (m) on the patch grid: positive outside
/// the sand, negative inside. Lets the near field thin gravel into sand over a metre instead of
/// switching at a sample's edge (post-PG2: "the transitions between materials on the ground").
#[derive(Clone, Debug)]
pub struct SandEdge {
    n: usize,
    spacing: f64,
    half: f64,
    d: std::sync::Arc<Vec<f32>>,
}

impl SandEdge {
    /// Chamfer distance (3-4 weights, within 8% of Euclidean) from each sample to the nearest
    /// sample on the other side of the sand's edge, less half a spacing so the edge falls between.
    fn new(surface: &[Surface], n: usize, spacing: f64) -> SandEdge {
        let half = (n - 1) as f64 * spacing * 0.5;
        let sand = |i: usize| surface[i] == Surface::BedSand;
        let far = u32::MAX / 2;
        let pass = |inside: bool| -> Vec<u32> {
            let mut d: Vec<u32> = (0..n * n).map(|i| if sand(i) != inside { 0 } else { far }).collect();
            for j in 0..n {
                for i in 0..n {
                    let k = j * n + i;
                    let mut v = d[k];
                    if i > 0 {
                        v = v.min(d[k - 1] + 3);
                    }
                    if j > 0 {
                        v = v.min(d[k - n] + 3);
                        if i > 0 {
                            v = v.min(d[k - n - 1] + 4);
                        }
                        if i + 1 < n {
                            v = v.min(d[k - n + 1] + 4);
                        }
                    }
                    d[k] = v;
                }
            }
            for j in (0..n).rev() {
                for i in (0..n).rev() {
                    let k = j * n + i;
                    let mut v = d[k];
                    if i + 1 < n {
                        v = v.min(d[k + 1] + 3);
                    }
                    if j + 1 < n {
                        v = v.min(d[k + n] + 3);
                        if i + 1 < n {
                            v = v.min(d[k + n + 1] + 4);
                        }
                        if i > 0 {
                            v = v.min(d[k + n - 1] + 4);
                        }
                    }
                    d[k] = v;
                }
            }
            d
        };
        let (out, inn) = (pass(false), pass(true));
        let d = (0..n * n)
            .map(|k| {
                let m = |c: u32| (c.min(far) as f64 / 3.0 - 0.5) * spacing;
                (if sand(k) { -m(inn[k]) } else { m(out[k]) }) as f32
            })
            .collect();
        SandEdge { n, spacing, half, d: std::sync::Arc::new(d) }
    }

    /// The distance at (x, z), bilinear between samples.
    pub fn at(&self, x: f64, z: f64) -> f64 {
        let m = (self.n - 1) as f64;
        let fx = ((x + self.half) / self.spacing).clamp(0.0, m - 1e-9);
        let fz = ((z + self.half) / self.spacing).clamp(0.0, m - 1e-9);
        let (i, j) = (fx.floor() as usize, fz.floor() as usize);
        let (u, v) = (fx - i as f64, fz - j as f64);
        let k = j * self.n + i;
        let d = |k: usize| self.d[k] as f64;
        (d(k) * (1.0 - u) + d(k + 1) * u) * (1.0 - v) + (d(k + self.n) * (1.0 - u) + d(k + self.n + 1) * u) * v
    }
}

#[derive(Clone, Debug)]
pub struct Wash {
    pub flow: Flow,
    /// Dressed heights on the patch grid.
    pub heights: Vec<f64>,
    pub surface: Vec<Surface>,
    /// Depth below the fan surface of each sample (m); for banks it selects the stratum.
    pub depth: Vec<f64>,
    pub strata: Vec<Layer>,
    pub placements: Vec<Placement>,
    /// Centreline samples (x, z), every `spacing` metres down the fan.
    pub centreline: Vec<[f64; 2]>,
    /// The channel's shape, to evaluate the cut between samples.
    pub carve: Carve,
    pub sand_edge: SandEdge,
}

/// What bites into the lip of a bank.
const T_BITE: u64 = 0x4249_5445;

/// The channel cut as a function of position: the dressed heights are this, sampled. Banks are
/// steeper than the 0.5 m grid can hold, so the near field evaluates it where it draws.
#[derive(Clone, Debug)]
pub struct Carve {
    seed: u64,
    plane: [f64; 3],
    down: [f64; 2],
    across: [f64; 2],
    offset: f64,
    amp: f64,
    wavelength: f64,
    width: f64,
    depth: f64,
    /// The bend noise at the origin, which anchors the centreline beside the site.
    bend0: f64,
}

/// Where a point lies in the cut: height, bank fraction (0 on the bed, 1 on the fan) and bar relief.
pub struct Cut {
    pub h: f64,
    pub t: f64,
    pub relief: f64,
}

impl Carve {
    fn lat(&self, s: f64) -> f64 {
        self.offset + self.amp * (noise1(self.seed, T_BEND, s / self.wavelength, 3) - self.bend0)
    }

    /// Curvature sign (positive bends toward +across) from the second difference of the offset.
    fn curvature(&self, s: f64) -> f64 {
        self.curvature_at(s, self.lat(s))
    }

    fn curvature_at(&self, s: f64, lat: f64) -> f64 {
        let e = self.width;
        (self.lat(s + e) - 2.0 * lat + self.lat(s - e)) / (e * e)
    }

    /// The cut at (x, z) on a fan surface of height `fan` there.
    pub fn at(&self, x: f64, z: f64, fan: f64) -> Cut {
        let s = x * self.down[0] + z * self.down[1];
        let a = x * self.across[0] + z * self.across[1];
        let lat = self.lat(s);
        let nrm = a - lat; // signed distance across the channel (approximate)
        let curv = self.curvature_at(s, lat);
        // Outer bank is on the side the channel bends away from. A bank goes from steep to gentle
        // over the stretch where the bend turns: a switch there stood as a wall across it.
        let outer = smoothstep(-0.15, 0.15, -nrm.signum() * curv * self.width);
        let depth = self.depth;
        let bank_w = (3.0 * depth + 1.0) + (0.4 * depth + 0.3 - 3.0 * depth - 1.0) * outer;
        // Slumps and small bites: no bank is ruled along its lip.
        let bite = det::fbm3(self.seed, T_BITE, [s / 3.0, nrm / 3.0, 0.0], 1.0, 3);
        let edge = self.width * 0.5 + (0.6 * depth + 0.2) * bite;
        let bed_ref = self.plane[0] + self.plane[1] * x + self.plane[2] * z - depth;
        // Bars: braided relief on the bed, elongated down-flow.
        let bars = det::fbm3(self.seed, T_BAR, [s / (2.5 * self.width), nrm / (0.6 * self.width), 0.0], 1.0, 3);
        let relief = (bars * 0.5 + 0.5) * 0.45 * depth;
        let bed = bed_ref + relief;
        let t = smoothstep(edge, edge + bank_w, nrm.abs());
        Cut { h: bed + (fan - bed) * t, t, relief }
    }
}

fn unit(seed: u64, tag: u64, a: i64, b: i64) -> f64 {
    det::unit(det::hash(seed, tag, a, b, 0, 0))
}

fn noise1(seed: u64, tag: u64, s: f64, octaves: u32) -> f64 {
    det::fbm3(seed, tag, [s, 0.37, 0.71], 1.0, octaves)
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// x^p for 0 <= p < 1 without powf (P4): the product of x^(2^-k) over the binary digits of p,
/// using only square roots and multiplication, exact to about 2^-24 in the exponent.
pub fn pow_frac(x: f64, p: f64) -> f64 {
    let (mut res, mut f, mut w, mut root) = (1.0, p, 0.5, x.sqrt());
    for _ in 0..24 {
        if f >= w {
            res *= root;
            f -= w;
        }
        w *= 0.5;
        root = root.sqrt();
    }
    res
}

/// Area draining to the site through the range front (km²): priority-flood routing on a cascade
/// window about 39 km across at level 8 (cells about 300 m), seeded from the window's edge. The
/// largest catchment within one cell of the site is the wash that crosses the near field.
pub fn local_catchment_km2(g: &Global, site: &Site) -> f64 {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    const LEVEL: u8 = 8;
    const W: usize = 128;
    let n = crate::cube::cells_per_edge(LEVEL) as i64;
    let ci = ((site.u + 1.0) * 0.5 * n as f64).floor() as i64;
    let cj = ((site.v + 1.0) * 0.5 * n as f64).floor() as i64;
    let (i0, j0) = ((ci - W as i64 / 2).clamp(0, n - W as i64), (cj - W as i64 / 2).clamp(0, n - W as i64));
    let grid = crate::cascade::window(g, site.face, LEVEL, i0, j0, W, W);
    let elev: Vec<f64> = grid.elev.clone();
    #[derive(PartialEq)]
    struct Key(f64);
    impl PartialOrd for Key {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Eq for Key {}
    impl Ord for Key {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            self.0.total_cmp(&o.0)
        }
    }
    let mut heap = BinaryHeap::new();
    let mut done = vec![false; W * W];
    let mut order = Vec::with_capacity(W * W);
    let mut parent = vec![usize::MAX; W * W];
    for k in 0..W * W {
        let (x, y) = (k % W, k / W);
        if x == 0 || y == 0 || x == W - 1 || y == W - 1 {
            heap.push(Reverse((Key(elev[k]), k)));
            done[k] = true;
        }
    }
    let mut filled = elev.clone();
    while let Some(Reverse((Key(e), k))) = heap.pop() {
        order.push(k);
        let (x, y) = ((k % W) as i64, (k / W) as i64);
        for (ddx, ddy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let (nx, ny) = (x + ddx, y + ddy);
            if nx < 0 || ny < 0 || nx >= W as i64 || ny >= W as i64 {
                continue;
            }
            let m = ny as usize * W + nx as usize;
            if done[m] {
                continue;
            }
            done[m] = true;
            parent[m] = k;
            filled[m] = filled[m].max(e);
            heap.push(Reverse((Key(filled[m]), m)));
        }
    }
    let edge_m = std::f64::consts::FRAC_PI_2 * g.radius_m / n as f64;
    let cell_km2 = edge_m * edge_m * 1e-6;
    let mut acc = vec![cell_km2; W * W];
    for &k in order.iter().rev() {
        if parent[k] != usize::MAX {
            acc[parent[k]] += acc[k];
        }
    }
    let (sx, sy) = ((ci - i0) as usize, (cj - j0) as usize);
    let mut best: f64 = cell_km2;
    for y in sy.saturating_sub(1)..=(sy + 1).min(W - 1) {
        for x in sx.saturating_sub(1)..=(sx + 1).min(W - 1) {
            best = best.max(acc[y * W + x]);
        }
    }
    best
}

impl Wash {
    /// Dress the patch (`heights`, `n` x `n` samples `spacing` apart, centred on the site).
    pub fn generate(seed: u64, g: &Global, site: &Site, n: usize, spacing: f64, heights: &[f64]) -> Wash {
        let half = (n - 1) as f64 * spacing * 0.5;
        let at = |ix: usize, iz: usize| heights[iz * n + ix];
        let pos = |i: usize| -half + i as f64 * spacing;

        // Fan surface: a least-squares plane gives the down-fan direction and slope.
        let (mut sxx, mut szz, mut sxz, mut sxh, mut szh, mut sh) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for iz in 0..n {
            for ix in 0..n {
                let (x, z, h) = (pos(ix), pos(iz), at(ix, iz));
                sxx += x * x;
                szz += z * z;
                sxz += x * z;
                sxh += x * h;
                szh += z * h;
                sh += h;
            }
        }
        let det2 = sxx * szz - sxz * sxz;
        let gx = (sxh * szz - szh * sxz) / det2;
        let gz = (szh * sxx - sxh * sxz) / det2;
        let h0 = sh / (n * n) as f64;
        let glen = (gx * gx + gz * gz).sqrt();
        // A fan always slopes away from the mountain front; if the patch is flat, use the global
        // flow direction's sense of "away from higher ground", which here is any fixed direction.
        let (dx, dz) = if glen > 1e-6 { (-gx / glen, -gz / glen) } else { (0.0, 1.0) };
        let slope = glen.clamp(0.005, 0.08);
        let plane = |x: f64, z: f64| h0 + gx * x + gz * z;

        // Flow from the catchment.
        let c = g.index_of(site.dir);
        let catchment_km2 = local_catchment_km2(g, site).clamp(0.5, 500.0);
        // Arid peak-flow envelope: Q ≈ 10 A^0.6 (m³/s, A in km²).
        let peak = 10.0 * pow_frac(catchment_km2, 0.6);
        let width = (3.0 * peak.sqrt()).clamp(6.0, 40.0);
        let depth = (0.25 * pow_frac(peak, 0.4)).clamp(0.6, 2.5);
        // Shields: d = tau / ((rho_s - rho) g theta_c), tau = rho g R S, R ≈ depth.
        let max_grain = (depth * slope / (1.65 * 0.045)).clamp(0.02, 1.2);
        let flood_stage = depth * (0.45 + 0.3 * unit(seed, T_DRIFT, 0, 0));

        // Centreline: straight down the fan through a point beside the origin, bent by smooth noise.
        // The site (where the player starts) lands on the fan surface just above a bank.
        let (px, pz) = (dz, -dx); // across-fan unit vector
        let side = if unit(seed, T_BEND, 0, 0) < 0.5 { -1.0 } else { 1.0 };
        let offset = side * (width * 0.5 + 5.0);
        let wavelength = 11.0 * width;
        let amp = 1.2 * width;
        let ncl = ((2.0 * half * 1.5) / spacing) as i64;
        let mut centreline = Vec::with_capacity(ncl as usize);
        for k in 0..ncl {
            let s = -half * 1.5 + k as f64 * spacing;
            let bend = amp * noise1(seed, T_BEND, s / wavelength, 3);
            // Anchor the bend to zero near the origin so the site keeps its view of the channel.
            let lat = offset + bend - amp * noise1(seed, T_BEND, 0.0, 3);
            centreline.push([dx * s + px * lat, dz * s + pz * lat]);
        }
        let carve = Carve {
            seed,
            plane: [h0, gx, gz],
            down: [dx, dz],
            across: [px, pz],
            offset,
            amp,
            wavelength,
            width,
            depth,
            bend0: noise1(seed, T_BEND, 0.0, 3),
        };
        let cl_lat = |s: f64| carve.lat(s);
        let curvature = |s: f64| carve.curvature(s);

        // Strata exposed in the banks.
        let mut strata = Vec::new();
        let mut d = 0.0;
        let av = 0.08 + 0.1 * unit(seed, T_STRATA, 0, 0);
        strata.push(Layer {
            top: 0.0,
            thickness: av,
            deposit: Deposit::AvHorizon,
            why: "vesicular silt under the pavement: dust trapped between surface pebbles over thousands of years"
                .into(),
        });
        d += av;
        let dry = g.precipitation[c] < 300.0;
        let mut k = 1;
        while d < depth * 2.0 + 1.0 {
            let u = unit(seed, T_STRATA, k, 0);
            let (dep, th, why) = if dry && k == 1 {
                (
                    Deposit::Caliche,
                    0.2 + 0.35 * u,
                    "carbonate horizon: rain soaks in only this far, evaporates and leaves calcite behind (dry climate)",
                )
            } else if u < 0.45 {
                (
                    Deposit::DebrisFlow,
                    0.35 + 0.9 * unit(seed, T_STRATA, k, 1),
                    "debris flow: a slurry of mud and boulders off the mountain front, dropped as one unsorted bed",
                )
            } else {
                (
                    Deposit::Sheetflood,
                    0.05 + 0.3 * unit(seed, T_STRATA, k, 1),
                    "sheetflood: shallow fast water spread across the fan, laying down sorted sand in thin beds",
                )
            };
            strata.push(Layer { top: d, thickness: th, deposit: dep, why: why.into() });
            d += th;
            k += 1;
        }

        // Carve.
        let mut out = heights.to_vec();
        let mut surface = vec![Surface::Pavement; n * n];
        let mut depth_of = vec![0.0; n * n];
        let mut bar_relief = vec![0.0; n * n];
        for iz in 0..n {
            for ix in 0..n {
                let (x, z) = (pos(ix), pos(iz));
                let fan = at(ix, iz);
                let Cut { h, t, relief } = carve.at(x, z, fan);
                let i = iz * n + ix;
                if h < fan - 0.02 {
                    out[i] = h;
                    depth_of[i] = fan - h;
                    bar_relief[i] = relief;
                    surface[i] = if t > 0.02 {
                        Surface::Bank
                    } else if relief > 0.25 * depth {
                        Surface::BarGravel
                    } else {
                        Surface::BedSand
                    };
                }
            }
        }

        let sample = |x: f64, z: f64| -> (usize, f64) {
            let fx = ((x + half) / spacing).clamp(0.0, (n - 1) as f64);
            let fz = ((z + half) / spacing).clamp(0.0, (n - 1) as f64);
            let (ix, iz) = (fx.floor() as usize, fz.floor() as usize);
            let i = iz.min(n - 1) * n + ix.min(n - 1);
            (i, out[i])
        };

        let mut placements = Vec::new();
        let inside = |x: f64, z: f64| x.abs() < half - 1.0 && z.abs() < half - 1.0;

        // Bed clasts: Shields-limited sizes, coarser on bar heads.
        for k in 0..40000i64 {
            let x = (unit(seed, T_DEBRIS, k, 0) * 2.0 - 1.0) * half;
            let z = (unit(seed, T_DEBRIS, k, 1) * 2.0 - 1.0) * half;
            if !inside(x, z) {
                continue;
            }
            let (i, h) = sample(x, z);
            let on_bar = surface[i] == Surface::BarGravel;
            let on_bed = surface[i] == Surface::BedSand;
            if !(on_bar || on_bed) {
                continue;
            }
            let keep = if on_bar { 1.0 } else { 0.1 };
            if unit(seed, T_DEBRIS, k, 2) > keep {
                continue;
            }
            let u = unit(seed, T_DEBRIS, k, 3);
            let size = max_grain * (0.15 + 0.85 * u * u * u) * if on_bar { 1.0 } else { 0.5 };
            let why = if on_bar {
                format!(
                    "clast on a bar, left where a flood slowed and dropped its coarse load; the bankfull flow here can move grains up to {:.2} m",
                    max_grain
                )
            } else {
                "small clast on the sandy bed, moved and dropped by the last flow".to_string()
            };
            placements.push(Placement {
                item: Item::Cobble,
                pos: [x, h, z],
                size,
                turn: unit(seed, T_DEBRIS, k, 4),
                from: Some(Deposit::DebrisFlow),
                why,
            });
        }
        // Boulders at the toe of cut banks: slumped from debris-flow beds in the bank.
        for k in 0..4000i64 {
            let x = (unit(seed, T_DEBRIS, k, 10) * 2.0 - 1.0) * half;
            let z = (unit(seed, T_DEBRIS, k, 11) * 2.0 - 1.0) * half;
            if !inside(x, z) {
                continue;
            }
            let (i, h) = sample(x, z);
            if surface[i] != Surface::Bank || depth_of[i] < 0.5 * depth {
                continue;
            }
            let s = x * dx + z * dz;
            let nrm = x * px + z * pz - cl_lat(s);
            if nrm * curvature(s) >= 0.0 || unit(seed, T_DEBRIS, k, 12) > 0.25 {
                continue;
            }
            let u = unit(seed, T_DEBRIS, k, 13);
            placements.push(Placement {
                item: Item::Boulder,
                pos: [x, h, z],
                size: 0.25 + 0.8 * u * u,
                turn: unit(seed, T_DEBRIS, k, 14),
                from: Some(Deposit::DebrisFlow),
                why: "boulder fallen from a debris-flow bed when the flood undercut this outer bank".into(),
            });
        }
        // Fan-surface lag: old debris-flow boulders, varnished.
        for k in 0..400i64 {
            let x = (unit(seed, T_FAN, k, 0) * 2.0 - 1.0) * half;
            let z = (unit(seed, T_FAN, k, 1) * 2.0 - 1.0) * half;
            if !inside(x, z) {
                continue;
            }
            let (i, h) = sample(x, z);
            if surface[i] != Surface::Pavement || unit(seed, T_FAN, k, 2) > 0.35 {
                continue;
            }
            let u = unit(seed, T_FAN, k, 3);
            placements.push(Placement {
                item: Item::Boulder,
                pos: [x, h, z],
                size: 0.2 + 0.7 * u * u * u,
                turn: unit(seed, T_FAN, k, 4),
                from: Some(Deposit::DebrisFlow),
                why: "boulder on the old fan surface: left by a debris flow long ago, too big for later sheetfloods to move"
                    .into(),
            });
        }
        // Flood line: drift strung along the banks at the last flood's stage.
        for k in 0..ncl {
            let s = -half + unit(seed, T_DRIFT, k, 0) * 2.0 * half;
            let side = if unit(seed, T_DRIFT, k, 1) < 0.5 { -1.0 } else { 1.0 };
            // Find where the bank reaches the flood stage: walk out from the edge.
            let lat0 = cl_lat(s);
            let bed_ref = plane(dx * s + px * lat0, dz * s + pz * lat0) - depth;
            let mut a = width * 0.5;
            let mut found = None;
            while a < width * 0.5 + 3.0 * depth + 2.0 {
                let (x, z) = (dx * s + px * (lat0 + side * a), dz * s + pz * (lat0 + side * a));
                if !inside(x, z) {
                    break;
                }
                let (_, h) = sample(x, z);
                if h >= bed_ref + flood_stage {
                    found = Some((x, z, h));
                    break;
                }
                a += spacing * 0.5;
            }
            let Some((x, z, h)) = found else { continue };
            if unit(seed, T_DRIFT, k, 2) > 0.35 {
                continue;
            }
            placements.push(Placement {
                item: Item::Drift,
                pos: [x, h, z],
                size: 0.1 + 0.4 * unit(seed, T_DRIFT, k, 3),
                turn: unit(seed, T_DRIFT, k, 4),
                from: None,
                why: format!(
                    "drift line: twigs and dry stems stranded at the high-water mark of the last flood, {:.2} m above the bed",
                    flood_stage
                ),
            });
        }
        // Shrubs: margins of the channel get the soaked-in floodwater; the fan is sparse.
        for k in 0..30000i64 {
            let x = (unit(seed, T_SHRUB, k, 0) * 2.0 - 1.0) * half;
            let z = (unit(seed, T_SHRUB, k, 1) * 2.0 - 1.0) * half;
            if !inside(x, z) {
                continue;
            }
            let (i, h) = sample(x, z);
            let s = x * dx + z * dz;
            let across = (x * px + z * pz - cl_lat(s)).abs() - width * 0.5;
            let (p, why) = match surface[i] {
                Surface::Pavement if across < 3.0 * depth + 6.0 => {
                    (0.12, "shrub on the channel margin, where floodwater soaks into the bank and lasts longest")
                }
                Surface::Pavement => (0.04, "widely spaced shrub on the fan: roots compete for scarce water"),
                Surface::BarGravel if bar_relief[i] > 0.38 * depth => {
                    (0.05, "shrub on a high bar that small floods no longer cover")
                }
                _ => (0.0, ""),
            };
            if unit(seed, T_SHRUB, k, 2) > p {
                continue;
            }
            placements.push(Placement {
                item: Item::Shrub,
                pos: [x, h, z],
                size: 0.5 + 1.1 * unit(seed, T_SHRUB, k, 3),
                turn: unit(seed, T_SHRUB, k, 4),
                from: None,
                why: why.into(),
            });
        }

        let sand_edge = SandEdge::new(&surface, n, spacing);
        Wash {
            flow: Flow {
                catchment_km2,
                peak_m3s: peak,
                width_m: width,
                depth_m: depth,
                slope,
                downslope: [dx, dz],
                max_grain_m: max_grain,
                flood_stage_m: flood_stage,
            },
            heights: out,
            surface,
            depth: depth_of,
            strata,
            placements,
            centreline,
            carve,
            sand_edge,
        }
    }

    /// The stratum exposed at a given depth below the fan surface.
    pub fn layer_at(&self, depth: f64) -> &Layer {
        self.strata.iter().rev().find(|l| l.top <= depth).unwrap_or(&self.strata[0])
    }

    pub fn hash(&self) -> String {
        let mut h = det::Hasher::default();
        h.f64s(&self.heights);
        for s in &self.surface {
            h.u64(*s as u64);
        }
        for p in &self.placements {
            h.u64(p.item as u64);
            h.f64s(&p.pos);
            h.f64(p.size);
            h.f64(p.turn);
        }
        for l in &self.strata {
            h.f64(l.top);
            h.f64(l.thickness);
        }
        h.hex()
    }
}

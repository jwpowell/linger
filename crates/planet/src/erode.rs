//! One erosion solve over the whole planet defines the ground the cascade starts from (decision
//! 0034; since 2026-12-22 the planet may bake, so the solve runs as fine as a bake of a minute or
//! two allows): tectonics lifts the base, rivers cut it down, and the steady state of the two is
//! the planet's valley network, solved once over the whole cube so it agrees with itself
//! everywhere.
//!
//! Stream power dh/dt = U - K Q^m S with n = 1, by the implicit O(n) scheme of Braun and Willett
//! (2013), coarse to fine from level 0 to the level asked for. Water routes over eight neighbours,
//! the receiver drawn among the lower ones with odds in proportion to slope (four neighbours or
//! steepest descent draw the lattice). One priority flood per level, then every cell is held at
//! least EPS above its receiver, so the surface stays drained. At the end the tree is handed to
//! four neighbours, the links the cascade carries across cell edges (decision 0025).
//!
//! The tables are lean so that 1.2 km cells (level 6, 400 million of them) fit in about 10 GB:
//! neighbours, lengths and areas are computed from the cell index, heights and discharge are f32,
//! and the tree is one byte a cell (which neighbour it drains to).
//!
//! A pure function of the seed. Threads never decide a value: per-cell maps are split among them,
//! and the tree passes run layer by layer (no cell of a layer drains to another of it), so each
//! cell's value is the same however the layer is split.

use std::time::Instant;

use crate::cube;
use crate::det;
use crate::global::{self, Global};
use crate::piedmont;

/// The level the solve ends at by default: the root of the cascade (decision 0034).
pub const LEVEL: u8 = 3;
/// The finest level `solve_to` takes (cell indices are u32: level 7 has 1.6 billion cells).
pub const MAX_LEVEL: u8 = 7;
/// Area exponent m (n = 1): concavity m/n, 0.4 to 0.6 in real channels.
pub(crate) const M: f64 = 0.45;
/// Least height of a land cell above its receiver (m).
pub const EPS: f64 = 0.01;
/// Least base a land cell is lifted from (m): lowland still rises a little. (At 30 m the lowest
/// plains, 300 km across, came out without a feature: a flat disc on the map.)
const BMIN: f64 = 100.0;
/// Least rain (mm/yr) in the discharge: without it dry ranges stood 12 to 17 km high.
const RAIN_MIN: f64 = 300.0;
/// Fixed steps by level.
const STEPS: [usize; MAX_LEVEL as usize + 1] = [20, 16, 10, 6, 6, 6, 6, 6];
/// A headwater cell of 9.8 km under 1 m/yr of rain relaxes by this many response times a step,
/// so trunks reach steady state every step. With the cell size it fixes the erodibility, which is
/// the same at every level: a finer solve refines the same land instead of raising it.
pub(crate) const F1: f64 = 3.0;
/// The rise a step gives a cell, as a share of its base, and of its base above FRONT: with F1,
/// what sets heights. Lowland rises slowly and a range fast, with a break of slope between them
/// where the base passes FRONT: the range's front. (One share for all land, 0.55, stood half of
/// all land above 970 m at 1.2 km cells; Earth's median is about 450 m.)
const GAIN: f64 = 0.25;
const GAIN_RANGE: f64 = 0.5;
/// The base (m) a range begins at: about the upper quarter of land.
const FRONT: f64 = 700.0;
/// Below sea level and connected to at least this many level-0 cells' worth of sea is ocean.
const OCEAN_CELLS: usize = global::MIN_OCEAN_CELLS;
/// Width of a bucket of the flood's queue (m).
const FLOOD_STEP: f32 = 0.25;
/// Basin and range (`global::Blocks`). Inside a province the rise a step gives depends on the
/// block alone, not on how high the province stands: BLOCK_LIFT.1 over a range (m), and on a
/// basin's floor from BLOCK_LIFT.0 at the foot of the ranges down to BLOCK_FLOOR_LOW of that in
/// the middle of a wide basin. A floor is sediment: only a wash that gathers APRON_AREA (m²)
/// cuts a channel in it, and the rest stands on the washes as an apron at the slope that area
/// gives, about 3 in 100 under a range and well under 1 far from one. So a floor falls away from
/// its ranges to the middle of its basin, as the sediment came. (With one rise for all of a
/// floor its washes ran anywhere, some along the foot of a range, and the apron fell toward the
/// range there: a moat.)
const BLOCK_LIFT: (f64, f64) = (300.0, 500.0);
const BLOCK_FLOOR_LOW: f64 = 0.2;
pub const APRON_AREA: f64 = 3.0e7;
/// Blocks are in the ground at a level only if a range and a basin together span this many of
/// its cells, and in full from a half more: coarser cells cannot hold them.
const BLOCK_CELLS: f64 = 4.0;
/// Dry lake beds. A hollow of the tectonic surface (the base) whose own water would stand
/// SINK_DEPTH deep (m) before it spilled, under less than SINK_RAIN (mm/yr), does not fill and
/// spill to the sea: its water dries up at its lowest ground, which is a level bed that drains
/// nowhere and that everything around it is graded to. The bed is the hollow's ground within
/// SINK_BED (m of base) of its lowest, the lowest SINK_AREA (m²) of it at most. It lies SINK_DROP
/// of the hollow's depth, and no less and no more than the two heights after (m), below where a
/// river through the hollow to the sea would run; where that would be under SINK_FLOOR (m) the
/// hollow is too near the sea's level to be closed, and drains. Decided once, at SINK_LEVEL or
/// the solve's own level if that is coarser; finer levels keep the bed's cells and its height.
const SINK_LEVEL: u8 = 5;
const SINK_DEPTH: f32 = 200.0;
const SINK_RAIN: f64 = 350.0;
const SINK_BED: f32 = 40.0;
const SINK_AREA: f64 = 4.0e8;
/// The most ground (m²) a hollow's water is followed over to find where it spills.
const SINK_REACH: f64 = 1.0e11;
const SINK_DROP: (f32, f32, f32) = (0.4, 80.0, 400.0);
const SINK_FLOOR: f32 = 30.0;
/// How far below a bed the ground beside it may lie (m) before the bed is given up (`perched`).
const PERCHED: f32 = 1.0;
const T_FLOOD: u64 = 701;
pub(crate) const T_ROUTE: u64 = 702;

/// Eight neighbours: the four edges (+u, -u, +v, -v, as `cube::neighbours4`), then the corners.
pub const D8: [(i64, i64); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];
/// No receiver (sea).
pub const NONE: u8 = u8::MAX;
/// A layer of the tree smaller than this is swept on one thread.
const PAR_LAYER: usize = 1 << 16;

/// The solved ground at one level.
pub struct Eroded {
    pub lat: Lattice,
    /// Land that drains: not the ocean, and not a dry lake bed (`sink`). Small bodies below sea
    /// level are land that drains.
    pub land: Vec<bool>,
    /// Height (m): solved on land, always above 0 and above the receiver; a dry lake bed's own
    /// level, above 0; the base at sea.
    pub h: Vec<f32>,
    /// Which edge neighbour a land cell drains to (0 to 3, as `cube::neighbours4`), NONE at sea.
    pub dir: Vec<u8>,
    /// Discharge (m³/yr): the real rain times area, summed downstream; 0 at sea. (The solve cuts
    /// with rain floored at RAIN_MIN, so deserts still erode; what flows is the real rain, or a
    /// desert's channels would carry several times their water: the stripe of the dry belt in
    /// playtest-13.)
    pub q: Vec<f32>,
    /// The base the solve lifted (m).
    pub base: Vec<f32>,
    /// Rain (mm/yr) as it falls.
    pub rain: Vec<f32>,
    /// Land cells, donors before receivers, in layers no cell of which drains to another. The
    /// place of a cell inside its layer is not fixed (`order`), so nothing may depend on it.
    pub order: Vec<u32>,
    /// What the solve did, for the tools.
    pub log: Log,
}

impl Eroded {
    /// The cell a land cell drains to.
    pub fn recv(&self, c: usize) -> usize {
        self.lat.nbr(c, self.dir[c] as usize)
    }

    /// The height water leaves cell `c` at: its own on land and on a dry lake bed, sea level at
    /// sea.
    pub fn level_of(&self, c: usize) -> f64 {
        self.h[c].max(0.0) as f64
    }

    /// Whether cell `c` is dry lake bed: ground above the sea that drains nowhere.
    pub fn sink(&self, c: usize) -> bool {
        !self.land[c] && self.h[c] > 0.0
    }
}

#[derive(Default, Debug, Clone)]
pub struct Log {
    pub levels: Vec<LevelLog>,
    /// Land cells lowered by the hand-off to four neighbours, their mean lowering (m), cells with no
    /// lower edge neighbour after it (flooded again), and its time (ms).
    pub handoff: (usize, f64, usize, f64),
    /// Alluvial fans laid on the ground (`piedmont`).
    pub fans: usize,
    pub total_ms: f64,
}

#[derive(Default, Debug, Clone)]
pub struct LevelLog {
    pub level: u8,
    pub land: usize,
    pub raised: usize,
    /// Share of land cells whose receiver changed, and mean relative height change, per step.
    pub steps: Vec<(f64, f64)>,
    /// Cells that became dry lake bed at this level, and the beds they make.
    pub sinks: (usize, usize),
    /// Inputs, subdivision, flood, steps (ms).
    pub ms: [f64; 4],
    /// Within the steps: routing, ordering, discharge, sweep (ms).
    pub phase: [f64; 4],
}

/// The lattice of one level: neighbours, lengths and areas from the cell index alone. Either the
/// whole cube, or a window: one square of a face (`region`), whose cells are numbered as one
/// face's and whose edge has nothing beyond it.
#[derive(Clone, Copy, Debug)]
pub struct Lattice {
    pub level: u8,
    /// Cells per edge of a face or of the window (a power of two), per face, and in all.
    pub ne: usize,
    pub nf: usize,
    pub n: usize,
    sh: u32,
    d: f64,
    radius: f64,
    /// A window's face and the face lattice point of its first cell.
    win: Option<(u8, i64, i64)>,
}

impl Lattice {
    pub fn new(level: u8, radius: f64) -> Lattice {
        let ne = cube::cells_per_edge(level) as usize;
        assert!(ne.is_power_of_two() && 6 * ne * ne <= u32::MAX as usize);
        Lattice {
            level,
            ne,
            nf: ne * ne,
            n: 6 * ne * ne,
            sh: ne.trailing_zeros(),
            d: 2.0 / ne as f64,
            radius,
            win: None,
        }
    }

    /// The window of `ne` x `ne` cells of `face` at `level` whose first cell is (i0, j0); it lies
    /// inside the face. A point past its edge reads the nearest cell of the edge, so the cells
    /// of the outermost ring must not be solved (`region` holds them fixed).
    pub fn window(level: u8, radius: f64, face: u8, i0: i64, j0: i64, ne: usize) -> Lattice {
        let full = cube::cells_per_edge(level) as i64;
        assert!(ne.is_power_of_two() && ne * ne <= u32::MAX as usize);
        assert!(i0 >= 0 && j0 >= 0 && i0 + ne as i64 <= full && j0 + ne as i64 <= full, "window off its face");
        Lattice {
            level,
            ne,
            nf: ne * ne,
            n: ne * ne,
            sh: ne.trailing_zeros(),
            d: 2.0 / full as f64,
            radius,
            win: Some((face, i0, j0)),
        }
    }

    /// The cube cell of cell `c`.
    pub fn cell(&self, c: usize) -> cube::Cell {
        match self.win {
            None => cube::cell_at(self.level, c),
            Some((face, i0, j0)) => {
                let (_, i, j) = self.split(c);
                cube::Cell { face, level: self.level, i: (i0 + i as i64) as u32, j: (j0 + j as i64) as u32 }
            }
        }
    }

    /// Face lattice point of the first cell: (0, 0) but for a window.
    #[inline]
    fn origin(&self) -> (f64, f64) {
        self.win.map_or((0.0, 0.0), |(_, i0, j0)| (i0 as f64, j0 as f64))
    }

    /// Face, column and row of a cell.
    #[inline]
    pub fn split(&self, c: usize) -> (usize, usize, usize) {
        let r = c & (self.nf - 1);
        (c >> (2 * self.sh), r & (self.ne - 1), r >> self.sh)
    }

    /// The cell at lattice point (i, j) of `face`, which may lie past the face's edges.
    #[inline]
    pub fn at(&self, face: usize, i: i64, j: i64) -> usize {
        let ne = self.ne as i64;
        if i >= 0 && i < ne && j >= 0 && j < ne {
            (face << (2 * self.sh)) + ((j as usize) << self.sh) + i as usize
        } else if self.win.is_some() {
            ((j.clamp(0, ne - 1) as usize) << self.sh) + i.clamp(0, ne - 1) as usize
        } else {
            cube::index(cube::wrap(face as u8, self.level, i, j))
        }
    }

    /// Neighbour `d` (as D8) of cell `c`.
    #[inline]
    pub fn nbr(&self, c: usize, d: usize) -> usize {
        let (f, i, j) = self.split(c);
        self.at(f, i as i64 + D8[d].0, j as i64 + D8[d].1)
    }

    /// All eight neighbours. At a cube corner a diagonal repeats an edge neighbour.
    #[inline]
    pub fn nbr8(&self, c: usize) -> [usize; 8] {
        let (f, i, j) = self.split(c);
        if i > 0 && i + 1 < self.ne && j > 0 && j + 1 < self.ne {
            let ne = self.ne;
            [c + 1, c - 1, c + ne, c - ne, c + ne + 1, c + ne - 1, c - ne + 1, c - ne - 1]
        } else {
            D8.map(|(di, dj)| self.at(f, i as i64 + di, j as i64 + dj))
        }
    }

    /// Centre distance from cell `c` to its neighbour `d` (m): inside a face the gnomonic metric
    /// at the midpoint of the step (cells shrink to 0.47 of their length at cube corners).
    #[inline]
    pub fn len(&self, c: usize, d: usize) -> f64 {
        let (f, i, j) = self.split(c);
        let (ni, nj, ne) = (i as i64 + D8[d].0, j as i64 + D8[d].1, self.ne as i64);
        if self.win.is_none() && (ni < 0 || ni >= ne || nj < 0 || nj >= ne) {
            // Across a face edge the neighbour's centre is not where this face's plane puts it
            // (up to 13 % nearer, toward a corner): the chord between the two centres.
            let at = |k: usize| cube::cell_at(self.level, k).dir();
            let e = det::sub(at(c), at(self.at(f, ni, nj)));
            return det::dot(e, e).sqrt() * self.radius;
        }
        let (di, dj) = (D8[d].0 as f64, D8[d].1 as f64);
        let (oi, oj) = self.origin();
        let u = -1.0 + (oi + i as f64 + 0.5 + 0.5 * di) * self.d;
        let v = -1.0 + (oj + j as f64 + 0.5 + 0.5 * dj) * self.d;
        let s = 1.0 + u * u + v * v;
        self.radius * self.d * (di * di * (1.0 + v * v) + dj * dj * (1.0 + u * u) - 2.0 * di * dj * u * v).sqrt() / s
    }

    /// Cell area (m²).
    #[inline]
    pub fn area(&self, c: usize) -> f64 {
        let (_, i, j) = self.split(c);
        let (oi, oj) = self.origin();
        let (u, v) = (-1.0 + (oi + i as f64 + 0.5) * self.d, -1.0 + (oj + j as f64 + 0.5) * self.d);
        let s = 1.0 + u * u + v * v;
        self.radius * self.radius * self.d * self.d / (s * s.sqrt())
    }

    /// The four children of a cell, as indices of the next level's lattice.
    #[inline]
    pub fn children(&self, c: usize) -> [usize; 4] {
        let (f, i, j) = self.split(c);
        let sh = self.sh + 1;
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (f << (2 * sh)) + ((2 * j + b) << sh) + 2 * i + a)
    }
}

/// One level of the solve: its lattice and inputs.
pub struct Level {
    pub lat: Lattice,
    /// Land that drains. The rest is fixed, at the heights the solve's `h` holds: the sea at 0,
    /// a dry lake bed at its level, a window's rim.
    pub land: Vec<bool>,
    /// The tectonic surface (m).
    pub base: Vec<f32>,
    /// The rise a step gives a land cell (m).
    pub lift: Vec<f32>,
    /// How much of a cell is basin floor, in 255ths: that share of APRON_AREA is the least
    /// catchment it is cut with (`apron_q`).
    pub apron: Vec<u8>,
    /// Rain (mm/yr): as it falls at the finest level; above it the mean over a cell's land of the
    /// rain the solve cuts with.
    pub rain: Vec<f32>,
    /// Water entering a cell from outside the lattice (m³/yr): a window's rivers from upstream.
    /// Empty on the whole cube.
    pub inflow: Vec<f32>,
}

impl Level {
    /// The rain the solve cuts with (mm/yr).
    #[inline]
    pub(crate) fn cut_rain(&self, c: usize) -> f64 {
        (self.rain[c] as f64).max(RAIN_MIN)
    }

    /// The least discharge a basin floor's cell is cut with (m³/yr): 0 off the floors.
    #[inline]
    pub(crate) fn apron_q(&self, c: usize) -> f64 {
        self.cut_rain(c) * 1e-3 * APRON_AREA * self.apron[c] as f64 / 255.0
    }
}

/// `out[k] = f(k)` on `threads` threads. Each value depends only on k, so the split cannot
/// change the result.
pub fn par_fill<T: Send, F: Fn(usize) -> T + Sync>(out: &mut [T], threads: usize, f: F) {
    par_update(out, threads, |k, v| *v = f(k));
}

/// `f(k, &mut out[k])` on `threads` threads, as `par_fill`.
pub fn par_update<T: Send, F: Fn(usize, &mut T) + Sync>(out: &mut [T], threads: usize, f: F) {
    let n = out.len();
    let ch = n.div_ceil(threads.max(1)).max(1);
    if threads <= 1 || n < 4096 {
        for (k, v) in out.iter_mut().enumerate() {
            f(k, v);
        }
        return;
    }
    std::thread::scope(|s| {
        for (ci, chunk) in out.chunks_mut(ch).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (o, v) in chunk.iter_mut().enumerate() {
                    f(ci * ch + o, v);
                }
            });
        }
    });
}

/// What a step lifts a land cell of base `b` by (m).
#[inline]
fn lift(b: f64) -> f64 {
    GAIN * b.max(BMIN) + GAIN_RANGE * (b - FRONT).max(0.0)
}

/// The tectonics the solve works against, under any cell of any level: the smooth level-0 crust
/// and uplift plus the relief noise at the cell's own direction (no level-0 routing in it, which
/// drew straight ridges 1,000 km long), and the fault blocks of basin and range.
pub struct Tectonics<'a> {
    g: &'a Global,
    noise: det::FbmSphere,
}

impl<'a> Tectonics<'a> {
    pub fn new(g: &'a Global) -> Self {
        Tectonics { g, noise: global::relief_noise(g.seed) }
    }

    /// The tectonic surface (m), the rise a step gives (m) and the share of basin floor
    /// (`Level::apron`) at the centre of `cell`.
    pub fn at(&self, cell: cube::Cell) -> (f32, f32, u8) {
        let g = self.g;
        let n = (1u64 << cell.level) as f64;
        let (x, y) = ((cell.i as f64 + 0.5) / n, (cell.j as f64 + 0.5) / n);
        let d = cell.dir();
        let regional = smooth0(cell.face, x, y, &g.base_smooth) + global::RELIEF_NOISE_M * self.noise.at(d);
        let step = |x: f64| {
            let t = x.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        // Blocks fade out toward low coasts: their floors would be arms of the sea.
        let high = step((regional - 50.0) / 350.0);
        let cells = global::BLOCK_SPACING_M * cube::cells_per_edge(cell.level) as f64
            / (std::f64::consts::FRAC_PI_2 * g.radius_m);
        let seen = step((cells - BLOCK_CELLS) * 2.0);
        if high <= 0.0 || seen <= 0.0 {
            return (regional as f32, lift(regional) as f32, 0);
        }
        let b = g.blocks.at(d, smooth0(cell.face, x, y, &g.precipitation), g.radius_m);
        let p = b.strength * high * seen;
        if p <= 0.0 {
            return (regional as f32, lift(regional) as f32, 0);
        }
        let base = regional + p * global::BLOCK_THROW_M * (0.25 + 0.75 * b.s);
        let floor = BLOCK_LIFT.0 * (BLOCK_FLOOR_LOW + (1.0 - BLOCK_FLOOR_LOW) * b.supply);
        let (plain, block) = (lift(regional), floor + (BLOCK_LIFT.0 + BLOCK_LIFT.1 - floor) * b.rise);
        (base as f32, (plain + p * (block - plain)) as f32, (255.0 * p * b.floor + 0.5) as u8)
    }
}

/// A slice written from several threads at once, each element by one thread at most.
pub(crate) struct Scattered<T>(*mut T, usize);

// SAFETY: callers write each element from one thread only and read no element another thread
// writes (see `sweep` and `discharge`: a layer's cells never drain to each other).
unsafe impl<T: Send> Sync for Scattered<T> {}

impl<T: Copy> Scattered<T> {
    pub(crate) fn new(v: &mut [T]) -> Self {
        Scattered(v.as_mut_ptr(), v.len())
    }

    /// SAFETY: no other thread writes element `k` during the call.
    #[inline]
    pub(crate) unsafe fn get(&self, k: usize) -> T {
        assert!(k < self.1);
        unsafe { *self.0.add(k) }
    }

    /// SAFETY: no other thread reads or writes element `k` during the call.
    #[inline]
    pub(crate) unsafe fn set(&self, k: usize, v: T) {
        assert!(k < self.1);
        unsafe { *self.0.add(k) = v }
    }
}

/// `f(x)` for every x of `items`, on `threads` threads when there are enough of them.
pub(crate) fn par_each<T: Sync, F: Fn(&T) + Sync>(items: &[T], threads: usize, f: F) {
    if threads <= 1 || items.len() < PAR_LAYER {
        items.iter().for_each(f);
        return;
    }
    let ch = items.len().div_ceil(threads);
    std::thread::scope(|s| {
        for chunk in items.chunks(ch) {
            let f = &f;
            s.spawn(move || chunk.iter().for_each(f));
        }
    });
}

/// A level-0 field at a point as a uniform cubic B-spline over the 4 x 4 nearest cell centres:
/// smooth to the second derivative, so a field that drives erosion leaves no straight lineaments
/// along level-0 cell rows (0026). `x`, `y` in level-0 lattice units of `face`.
pub fn smooth0(face: u8, x: f64, y: f64, f: &[f64]) -> f64 {
    let (fx, fy) = (x - 0.5, y - 0.5);
    let (qx, qy) = (fx.floor(), fy.floor());
    let b = |t: f64| {
        let s = 1.0 - t;
        [
            s * s * s / 6.0,
            (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
            (-3.0 * t * t * t + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
            t * t * t / 6.0,
        ]
    };
    let (wx, wy) = (b(fx - qx), b(fy - qy));
    let mut v = 0.0;
    for (dj, wj) in wy.iter().enumerate() {
        for (di, wi) in wx.iter().enumerate() {
            let c = cube::index(cube::wrap(face, 0, qx as i64 + di as i64 - 1, qy as i64 + dj as i64 - 1));
            v += wi * wj * f[c];
        }
    }
    v
}

/// A level-0 field at the centre of cell `k` of `level` (`smooth0`).
pub fn smooth_at(level: u8, k: usize, f: &[f64]) -> f64 {
    let c = cube::cell_at(level, k);
    let s = (1u64 << level) as f64;
    smooth0(c.face, (c.i as f64 + 0.5) / s, (c.j as f64 + 0.5) / s, f)
}

/// Land: everything but the ocean, which is the cells below sea level in a connected body of at
/// least `min_cells` cells (the level-0 rule; smaller bodies are land that drains).
fn land_mask(lat: &Lattice, base: &[f32], min_cells: usize) -> Vec<bool> {
    const SEEN: u8 = 1;
    const OCEAN: u8 = 2;
    const SMALL: u8 = 3;
    let mut state = vec![0u8; lat.n];
    let mut queue = std::collections::VecDeque::new();
    let mut body: Vec<u32> = Vec::new();
    let mut any = false;
    for s in 0..lat.n {
        if state[s] != 0 || base[s] >= 0.0 {
            continue;
        }
        // Breadth first; the body is listed only until it is large enough to be ocean.
        body.clear();
        let mut mark = SEEN;
        state[s] = mark;
        queue.push_back(s as u32);
        body.push(s as u32);
        while let Some(c) = queue.pop_front() {
            for d in 0..4 {
                let k = lat.nbr(c as usize, d);
                if state[k] == 0 && base[k] < 0.0 {
                    state[k] = mark;
                    queue.push_back(k as u32);
                    if mark == SEEN {
                        body.push(k as u32);
                        if body.len() >= min_cells {
                            mark = OCEAN;
                            for &b in &body {
                                state[b as usize] = OCEAN;
                            }
                        }
                    }
                }
            }
        }
        if mark == SEEN {
            for &b in &body {
                state[b as usize] = SMALL;
            }
        }
        any |= mark == OCEAN;
    }
    if !any {
        // No ocean: drain to the lowest cell.
        let c = (0..lat.n).min_by(|&a, &b| base[a].total_cmp(&base[b]).then(a.cmp(&b))).unwrap();
        state[c] = OCEAN;
    }
    state.iter().map(|&s| s != OCEAN).collect()
}

/// Inputs at the finest level: the tectonics (`Tectonics`), rain by the spline it reads the
/// level-0 fields with, ocean by the level-0 rule.
fn inputs(g: &Global, lat: Lattice, threads: usize) -> Level {
    let tect = Tectonics::new(g);
    let level = lat.level;
    let mut all = vec![(0f32, 0f32, 0u8); lat.n];
    par_fill(&mut all, threads, |k| tect.at(cube::cell_at(level, k)));
    let base: Vec<f32> = all.iter().map(|b| b.0).collect();
    let lift: Vec<f32> = all.iter().map(|b| b.1).collect();
    let apron: Vec<u8> = all.iter().map(|b| b.2).collect();
    drop(all);
    let mut rain = vec![0f32; lat.n];
    par_fill(&mut rain, threads, |k| smooth_at(level, k, &g.precipitation) as f32);
    let land = land_mask(&lat, &base, OCEAN_CELLS << (2 * level));
    Level { lat, land, base, lift, apron, rain, inflow: Vec::new() }
}

/// A coarser level's inputs from the finer one: land if any child is; base, lift, basin floor
/// and rain the means over land children (over all children at sea).
fn coarsen(fine: &Level, lat: Lattice, threads: usize) -> Level {
    let mut out = vec![(false, 0f32, 0f32, 0u8, 0f32); lat.n];
    par_fill(&mut out, threads, |k| {
        let kids = lat.children(k);
        let land = kids.iter().any(|&c| fine.land[c]);
        let (mut b, mut u, mut a, mut r, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for &c in kids.iter().filter(|&&c| fine.land[c] == land) {
            b += fine.base[c] as f64;
            u += fine.lift[c] as f64;
            a += fine.apron[c] as f64;
            r += if land { fine.cut_rain(c) } else { fine.rain[c] as f64 };
            n += 1.0;
        }
        (land, (b / n) as f32, (u / n) as f32, (a / n + 0.5) as u8, (r / n) as f32)
    });
    Level {
        lat,
        land: out.iter().map(|o| o.0).collect(),
        base: out.iter().map(|o| o.1).collect(),
        lift: out.iter().map(|o| o.2).collect(),
        apron: out.iter().map(|o| o.3).collect(),
        rain: out.iter().map(|o| o.4).collect(),
        inflow: Vec::new(),
    }
}

/// Chooses the dry lake beds (SINK_DEPTH and the constants after it) on the level's lattice, the
/// whole cube: takes their cells out of `lv.land` and sets them level in `h`, which comes in as
/// the ground drained to the sea. Returns the cells taken and the beds they make.
fn sinks(g: &Global, lv: &mut Level, h: &mut [f32], threads: usize) -> (usize, usize) {
    let lat = lv.lat;
    // The hollows of the tectonic surface: how far a flood from the sea raises it.
    let mut filled: Vec<f32> = (0..lat.n).map(|c| if lv.land[c] { lv.base[c] } else { 0.0 }).collect();
    flood(lv, &mut filled, g.seed, 8, threads);
    let depth = |c: usize| filled[c] - lv.base[c];
    let lower = |a: usize, b: usize| (lv.base[a], a) < (lv.base[b], b);
    // Low points of hollows that are dry enough.
    let mut pits: Vec<u32> = par_ranges(lat.n, threads, |lo, hi, out| {
        for c in lo..hi {
            if !lv.land[c] || depth(c) < SINK_DEPTH {
                continue;
            }
            let nb = lat.nbr8(c);
            if nb.iter().all(|&k| lv.land[k] && (k == c || lower(c, k)))
                && smooth_at(lat.level, c, &g.precipitation) < SINK_RAIN
            {
                out.push(c as u32);
            }
        }
    })
    .concat();
    pits.sort_unstable();
    // A low point holds a bed if its own hollow is deep enough: water rising from it (lowest
    // ground first) stands SINK_DEPTH deep before it finds lower ground to spill to. A hollow
    // too wide to follow that far is judged by the flood from the sea. The bed is the first of
    // the ground the water covers.
    let cell = lat.area(lat.nf / 2 + lat.ne / 2);
    let (most, far) = (((SINK_AREA / cell) as usize).max(1), ((SINK_REACH / cell) as usize).max(1));
    let mut bed = vec![false; lat.n];
    let mut met = vec![0u32; lat.n];
    let mut front = std::collections::BinaryHeap::new();
    let mut cells: Vec<usize> = Vec::new();
    let key = |c: usize| std::cmp::Reverse(((lv.base[c] as f64 * 64.0).round() as i64, c));
    for (id, &p) in pits.iter().enumerate() {
        let (p, id) = (p as usize, id as u32 + 1);
        if bed[p] {
            continue;
        }
        front.clear();
        cells.clear();
        front.push(key(p));
        met[p] = id;
        let (mut top, mut covered) = (lv.base[p], 0usize);
        let holds = loop {
            let Some(std::cmp::Reverse((_, c))) = front.pop() else { break true };
            if lower(c, p) {
                break false;
            }
            top = top.max(lv.base[c]);
            covered += 1;
            if top - lv.base[p] >= SINK_DEPTH || covered > far {
                break true;
            }
            if lv.base[c] <= lv.base[p] + SINK_BED && cells.len() < most {
                cells.push(c);
            }
            // The sea beside the water is lower ground.
            let nb = lat.nbr8(c);
            if nb.iter().any(|&k| !lv.land[k]) {
                break false;
            }
            for k in nb {
                if met[k] != id {
                    met[k] = id;
                    front.push(key(k));
                }
            }
        };
        if holds {
            cells.iter().for_each(|&c| bed[c] = true);
        }
    }
    drop(met);
    // Beds that touch are one bed. Each is level, below the lowest of the drained ground over it.
    let (mut cells, mut beds) = (0, 0);
    let mut seen = vec![false; lat.n];
    let mut body = Vec::new();
    for &p in &pits {
        let p = p as usize;
        if seen[p] || !bed[p] {
            continue;
        }
        body.clear();
        body.push(p);
        seen[p] = true;
        let mut i = 0;
        while i < body.len() {
            for k in lat.nbr8(body[i]) {
                if bed[k] && !seen[k] {
                    seen[k] = true;
                    body.push(k);
                }
            }
            i += 1;
        }
        let low = body.iter().map(|&c| h[c]).fold(f32::MAX, f32::min);
        let deep = body.iter().map(|&c| depth(c)).fold(0.0, f32::max);
        let level = low - (SINK_DROP.0 * deep).clamp(SINK_DROP.1, SINK_DROP.2);
        if level < SINK_FLOOR {
            continue;
        }
        for &c in &body {
            h[c] = level;
            lv.land[c] = false;
        }
        cells += body.len();
        beds += 1;
    }
    (cells, beds)
}

/// Gives back to the land the dry lake beds that ground beside them has been cut below since their
/// level was set: water no longer comes to them, and they stood on their floors as small tables.
/// Their cells drop to that ground. Returns the beds given back.
fn perched(lv: &mut Level, h: &mut [f32], threads: usize) -> usize {
    let lat = lv.lat;
    // The sea is held at 0, a bed at SINK_FLOOR at least.
    let beds = par_ranges(lat.n, threads, |lo, hi, out| {
        out.extend((lo..hi).filter(|&c| !lv.land[c] && h[c] > 0.0).map(|c| c as u32));
    })
    .concat();
    let mut seen = std::collections::HashSet::new();
    let mut given = 0;
    for p in beds {
        if !seen.insert(p) {
            continue;
        }
        let mut body = vec![p as usize];
        let (level, mut beside) = (h[p as usize], f32::MAX);
        let mut i = 0;
        while i < body.len() {
            for k in lat.nbr8(body[i]) {
                if lv.land[k] {
                    beside = beside.min(h[k]);
                } else if h[k] > 0.0 && seen.insert(k as u32) {
                    body.push(k);
                }
            }
            i += 1;
        }
        if beside < level - PERCHED {
            for c in body {
                lv.land[c] = true;
                h[c] = beside;
            }
            given += 1;
        }
    }
    given
}

/// Priority flood over land from the coast over the first `nn` neighbours: every land cell ends
/// at least about EPS above the cell it was reached from. The cells that are not land are the
/// sea, at 0, or a window's fixed rim at its own heights (`h` holds them): the coast starts above
/// the lowest of them it touches. The queue is buckets of FLOOD_STEP of
/// height, first in first out inside one: a hollow may be filled that much higher than it needs,
/// which the steps after it wear away, and the flood is several times faster than with a heap
/// (40 s of a 100 s bake at 1.2 km cells). Returns cells raised.
pub(crate) fn flood(lv: &Level, h: &mut [f32], seed: u64, nn: usize, threads: usize) -> usize {
    let lat = &lv.lat;
    let up = |k: usize| (EPS * (0.5 + det::unit(det::hash(seed, T_FLOOD, lat.level as i64, k as i64, 0, 0)))) as f32;
    // Settled: the sea, and to start with the land cells on the coast.
    let mut done = vec![false; lat.n];
    par_fill(&mut done, threads, |c| !lv.land[c] || lat.nbr8(c)[..nn].iter().any(|&k| !lv.land[k]));
    let top = (0..lat.n).filter(|&c| lv.land[c]).map(|c| h[c]).fold(0.0, f32::max);
    let nb = (top / FLOOD_STEP) as usize + 2;
    let slot = |h: f32| ((h.max(0.0) / FLOOD_STEP) as usize).min(nb - 1);
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); nb];
    let mut raised = 0;
    for c in 0..lat.n {
        if lv.land[c] && done[c] {
            let out = lat.nbr8(c)[..nn].iter().filter(|&&k| !lv.land[k]).map(|&k| h[k]).fold(f32::MAX, f32::min);
            let floor = out + up(c);
            if h[c] < floor {
                h[c] = floor;
                raised += 1;
            }
            buckets[slot(h[c])].push(c as u32);
        }
    }
    for b in 0..nb {
        // Cells join this bucket while it empties.
        let mut i = 0;
        while i < buckets[b].len() {
            let c = buckets[b][i] as usize;
            i += 1;
            let hc = h[c];
            for &k in &lat.nbr8(c)[..nn] {
                if done[k] {
                    continue;
                }
                done[k] = true;
                let floor = hc + up(k);
                if h[k] < floor {
                    h[k] = floor;
                    raised += 1;
                }
                buckets[slot(h[k]).max(b)].push(k as u32);
            }
        }
        buckets[b] = Vec::new();
    }
    raised
}

/// The tree and its scratch space.
pub(crate) struct Work {
    /// Which neighbour each land cell drains to, NONE at sea.
    pub(crate) dir: Vec<u8>,
    /// Scratch for the next `dir`; then the donors not yet ordered.
    pub(crate) tmp: Vec<u8>,
    /// Discharge (m³/yr), then the implicit scheme's factor.
    pub(crate) q: Vec<f32>,
    /// Land cells, donors before receivers, in layers: no cell of a layer drains to another.
    pub(crate) order: Vec<u32>,
    /// Where each layer starts in `order`, and the end.
    pub(crate) layers: Vec<usize>,
}

impl Work {
    pub(crate) fn new(n: usize, land: usize) -> Work {
        Work {
            dir: vec![NONE; n],
            tmp: vec![NONE; n],
            q: vec![0.0; n],
            order: Vec::with_capacity(land),
            layers: Vec::new(),
        }
    }
}

/// Receivers among the first `nn` neighbours: drawn among the lower ones with odds in proportion
/// to slope by a fixed hash of seed, level and cell (`steepest`: the steepest). Returns the
/// number of land cells whose receiver changed.
pub(crate) fn route(
    lv: &Level,
    h: &[f32],
    w: &mut Work,
    seed: u64,
    nn: usize,
    steepest: bool,
    threads: usize,
) -> usize {
    let lat = &lv.lat;
    par_fill(&mut w.tmp, threads, |c| {
        if !lv.land[c] {
            return NONE;
        }
        let nb = lat.nbr8(c);
        let hc = h[c] as f64;
        let mut sl = [0.0f64; 8];
        for d in 0..nn {
            // The sea is held at 0 and a window's rim at its own heights.
            let hk = h[nb[d]] as f64;
            if hk < hc {
                sl[d] = (hc - hk) / lat.len(c, d);
            }
        }
        let mut pick = 0;
        if steepest {
            let mut best = -1.0;
            for (d, &s) in sl.iter().enumerate().take(nn) {
                if s > best {
                    best = s;
                    pick = d;
                }
            }
        } else {
            let total: f64 = sl.iter().sum();
            let mut r = det::unit(det::hash(seed, T_ROUTE, lat.level as i64, c as i64, 0, 0)) * total;
            for (d, &s) in sl.iter().enumerate().take(nn) {
                if s > 0.0 {
                    pick = d;
                    if r < s {
                        break;
                    }
                    r -= s;
                }
            }
        }
        pick as u8
    });
    let changed = (0..lat.n).filter(|&c| w.dir[c] != w.tmp[c]).count();
    std::mem::swap(&mut w.dir, &mut w.tmp);
    changed
}

/// `f(lo, hi, &mut out)` over the ranges `0..n` is split into, on `threads` threads; the outputs
/// in range order.
fn par_ranges<F: Fn(usize, usize, &mut Vec<u32>) + Sync>(n: usize, threads: usize, f: F) -> Vec<Vec<u32>> {
    let parts = if n < PAR_LAYER { 1 } else { threads.max(1) };
    let ch = n.div_ceil(parts).max(1);
    let mut outs: Vec<Vec<u32>> = (0..parts).map(|_| Vec::new()).collect();
    if parts == 1 {
        f(0, n, &mut outs[0]);
        return outs;
    }
    std::thread::scope(|s| {
        for (p, out) in outs.iter_mut().enumerate() {
            let f = &f;
            s.spawn(move || f((p * ch).min(n), ((p + 1) * ch).min(n), out));
        }
    });
    outs
}

/// The order of the tree as it is: land cells, donors before receivers, in layers (Kahn's
/// algorithm from the headwaters). Which layer a cell is in is fixed by the tree; its place
/// inside the layer is not (threads race to finish a cell's donors), and nothing may depend on
/// it. Returns the land cells left out, which is none on drained ground.
pub(crate) fn order(lv: &Level, w: &mut Work, threads: usize) -> usize {
    use std::sync::atomic::{AtomicU8, Ordering};
    let lat = &lv.lat;
    let Work { dir, tmp: left, order, layers, .. } = w;
    // Donors of each cell: the neighbours that drain to it (a repeated neighbour counted once).
    par_fill(left, threads, |r| {
        if !lv.land[r] {
            return 0;
        }
        let nb = lat.nbr8(r);
        let mut n = 0u8;
        for d in 0..8 {
            let k = nb[d];
            if lv.land[k] && !nb[..d].contains(&k) && lat.nbr(k, dir[k] as usize) == r {
                n += 1;
            }
        }
        n
    });
    // SAFETY: AtomicU8 has the layout of u8, and `left` is not touched except through this view
    // for as long as it lives.
    let left: &[AtomicU8] = unsafe { &*(left.as_mut_slice() as *mut [u8] as *const [AtomicU8]) };
    order.clear();
    layers.clear();
    layers.push(0);
    let heads = par_ranges(lat.n, threads, |lo, hi, out| {
        out.extend((lo..hi).filter(|&c| lv.land[c] && left[c].load(Ordering::Relaxed) == 0).map(|c| c as u32));
    });
    heads.iter().for_each(|h| order.extend(h));
    let mut start = 0;
    while start < order.len() {
        let end = order.len();
        layers.push(end);
        let layer = &order[start..end];
        let next = par_ranges(layer.len(), threads, |lo, hi, out| {
            for &c in &layer[lo..hi] {
                let r = lat.nbr(c as usize, dir[c as usize] as usize);
                if lv.land[r] && left[r].fetch_sub(1, Ordering::Relaxed) == 1 {
                    out.push(r as u32);
                }
            }
        });
        next.iter().for_each(|h| order.extend(h));
        start = end;
    }
    lv.land.iter().filter(|&&l| l).count() - order.len()
}

/// Discharge down the ordered tree: each cell's rain (`cut`: floored, as the solve cuts) times
/// its area and what enters it from outside, plus what its donors carry.
pub(crate) fn discharge(lv: &Level, w: &mut Work, cut: bool, threads: usize) {
    let lat = &lv.lat;
    let Work { dir, q, order, layers, .. } = w;
    par_fill(q, threads, |c| {
        if !lv.land[c] {
            return 0.0;
        }
        let rain = if cut { lv.cut_rain(c) } else { lv.rain[c] as f64 };
        (rain * 1e-3 * lat.area(c)) as f32 + lv.inflow.get(c).copied().unwrap_or(0.0)
    });
    // Headwaters have no donors; from the second layer on a cell gathers from its donors, which
    // lie in earlier layers.
    let qs = Scattered::new(q);
    for l in 1..layers.len().saturating_sub(1) {
        par_each(&order[layers[l]..layers[l + 1]], threads, |&r| {
            let r = r as usize;
            let nb = lat.nbr8(r);
            // SAFETY: r is written by this call alone; its donors are in finished layers.
            let mut sum = unsafe { qs.get(r) };
            for d in 0..8 {
                let k = nb[d];
                if lv.land[k] && !nb[..d].contains(&k) && lat.nbr(k, dir[k] as usize) == r {
                    sum += unsafe { qs.get(k) };
                }
            }
            unsafe { qs.set(r, sum) };
        });
    }
}

/// The erodibility times the step: a 9.8 km headwater cell under 1 m/yr relaxes by F1.
pub(crate) fn kdt(lat: &Lattice) -> f64 {
    let l3 = lat.radius * 2.0 / cube::cells_per_edge(3) as f64;
    F1 * l3 / (l3 * l3).powf(M)
}

/// The slope a basin floor's apron stands at under `rain` mm/yr (as the solve cuts with), where
/// `supply` of its ranges' sediment reaches (`Block::supply`).
pub(crate) fn apron_slope(lat: &Lattice, rain: f64, supply: f64) -> f64 {
    let lift = BLOCK_LIFT.0 * (BLOCK_FLOOR_LOW + (1.0 - BLOCK_FLOOR_LOW) * supply);
    lift / (kdt(lat) * (rain * 1e-3 * APRON_AREA).powf(M))
}

/// One implicit step on the ordered tree, receivers first. Leaves the scheme's factors in `w.q`.
/// Returns the mean relative height change.
pub(crate) fn sweep(lv: &Level, h: &mut [f32], w: &mut Work, threads: usize) -> f64 {
    let lat = &lv.lat;
    let Work { dir, q, order, layers, .. } = w;
    let kdt = kdt(lat);
    par_update(q, threads, |c, q| {
        if lv.land[c] {
            *q = (kdt * (*q as f64).max(lv.apron_q(c)).powf(M) / lat.len(c, dir[c] as usize)) as f32;
        }
    });
    let q = &*q;
    let hs = Scattered::new(h);
    let moved = std::sync::Mutex::new(0.0f64);
    for l in (0..layers.len().saturating_sub(1)).rev() {
        par_each(&order[layers[l]..layers[l + 1]], threads, |&c| {
            let c = c as usize;
            let r = lat.nbr(c, dir[c] as usize);
            // SAFETY: c is written by this call alone; its receiver lies in a finished layer.
            let (hc, hr) = unsafe { (hs.get(c) as f64, hs.get(r) as f64) };
            let f = q[c] as f64;
            let hu = hc + lv.lift[c] as f64;
            let new = ((hu + f * hr) / (1.0 + f)).max(hr + EPS);
            unsafe { hs.set(c, new as f32) };
            if c & 63 == 0 {
                *moved.lock().unwrap() += (new - hc).abs() / new.max(1.0);
            }
        });
    }
    moved.into_inner().unwrap() * 64.0 / order.len().max(1) as f64
}

/// The child level's start: the quartic B-spline subdivision of the parent (the cascade's), sea
/// read as 0, land at least EPS. Dry lake beds come after (`beds_down`).
pub(crate) fn prolong(parent: &Level, hp: &[f32], child: &Level, threads: usize) -> Vec<f32> {
    let (pl, cl) = (&parent.lat, &child.lat);
    let mut h = vec![0.0f32; cl.n];
    par_fill(&mut h, threads, |k| {
        if !child.land[k] {
            return 0.0;
        }
        let (f, i, j) = cl.split(k);
        let (pi, pj) = ((i >> 1) as i64, (j >> 1) as i64);
        let q = |odd: bool| {
            if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] }
        };
        let (wx, wy) = (q(i & 1 == 1), q(j & 1 == 1));
        let mut v = 0.0;
        for (dj, wj) in wy.iter().enumerate() {
            for (di, wi) in wx.iter().enumerate() {
                let p = pl.at(f, pi + di as i64 - 1, pj + dj as i64 - 1);
                v += wi * wj * hp[p] as f64;
            }
        }
        v.max(EPS) as f32
    });
    h
}

/// Whether a cell lies on a dry lake bed of the level above, and the bed's level if it does. The
/// cell is at an odd or even place along each axis (`odd`), and `at` tells of the cell above it
/// and that cell's neighbours, by their steps from it, whether each is bed and at what level.
/// A cell is bed if the solve's subdivision of "is bed" gives it a half or more, so with every
/// level a bed's outline is rounder than the blocks of the level it was chosen at.
pub(crate) fn bed_under(odd: (bool, bool), at: impl Fn(i64, i64) -> (bool, f32)) -> Option<f32> {
    let q = |odd: bool| {
        if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] }
    };
    let (wx, wy) = (q(odd.0), q(odd.1));
    let (mut sum, mut most) = (0.0, (0.0, 0.0f32));
    for (dj, wj) in wy.iter().enumerate() {
        for (di, wi) in wx.iter().enumerate() {
            let (bed, level) = at(di as i64 - 1, dj as i64 - 1);
            if bed {
                sum += wi * wj;
                if wi * wj > most.0 {
                    most = (wi * wj, level);
                }
            }
        }
    }
    (sum >= 0.5).then_some(most.1)
}

/// Carries the parent level's dry lake beds down to the child (`bed_under`): takes their cells
/// out of the child's land and sets them level in `h`, the child's start.
fn beds_down(parent: &Level, hp: &[f32], child: &mut Level, h: &mut [f32], threads: usize) {
    let (pl, cl) = (parent.lat, child.lat);
    let mut level = vec![f32::NAN; cl.n];
    let land = &child.land;
    par_fill(&mut level, threads, |k| {
        if !land[k] {
            return f32::NAN;
        }
        let (f, i, j) = cl.split(k);
        let (pi, pj) = ((i >> 1) as i64, (j >> 1) as i64);
        bed_under((i & 1 == 1, j & 1 == 1), |di, dj| {
            let p = pl.at(f, pi + di, pj + dj);
            (!parent.land[p] && hp[p] > 0.0, hp[p])
        })
        .unwrap_or(f32::NAN)
    });
    par_update(&mut child.land, threads, |k, land| *land &= level[k].is_nan());
    par_update(h, threads, |k, v| {
        if !level[k].is_nan() {
            *v = level[k];
        }
    });
}

/// Hand-off to the four-neighbour tree the cascade carries (decision 0025). Only where a cell
/// has no lower edge neighbour, the lower side cell of its diagonal link drops to the mean of
/// the cell and its receiver; that side cell is an edge neighbour of both, so both then drain
/// along edges. Carving every diagonal link, and solving again on the edge tree, wrote the
/// staircase of each link into the ground as streaks along the lattice (0034, step 1). Leaves the
/// edge tree in `w.dir`. Returns the cells lowered, the sum of their lowering (m) and the cells
/// with no lower edge neighbour after it, which are flooded again.
pub(crate) fn handoff(lv: &Level, h: &mut [f32], w: &mut Work, seed: u64, threads: usize) -> (usize, f64, usize) {
    let lat = &lv.lat;
    let (mut carved, mut lowered) = (0usize, 0.0f64);
    for c in 0..lat.n {
        if !lv.land[c] || w.dir[c] < 4 {
            continue;
        }
        let nb = lat.nbr8(c);
        if nb[..4].iter().any(|&k| h[k] < h[c]) {
            continue;
        }
        let (s1, s2) = match w.dir[c] {
            4 => (nb[0], nb[2]),
            5 => (nb[1], nb[2]),
            6 => (nb[0], nb[3]),
            _ => (nb[1], nb[3]),
        };
        let s = if (h[s1], s1) <= (h[s2], s2) { s1 } else { s2 };
        if !lv.land[s] {
            continue;
        }
        let mid = 0.5 * (h[c] + h[nb[w.dir[c] as usize]]);
        carved += 1;
        lowered += (h[s] - mid) as f64;
        h[s] = mid;
    }
    route(lv, h, w, seed, 4, true, threads);
    let stuck = (0..lat.n).filter(|&c| lv.land[c] && h[c] <= h[lat.nbr(c, w.dir[c] as usize)]).count();
    if stuck > 0 {
        flood(lv, h, seed, 4, threads);
        route(lv, h, w, seed, 4, true, threads);
    }
    (carved, lowered, stuck)
}

/// The solve at the default level.
pub fn solve(g: &Global, threads: usize) -> Eroded {
    solve_to(g, LEVEL, threads)
}

/// The whole solve: levels 0 to `level`, then the hand-off to four neighbours.
pub fn solve_to(g: &Global, level: u8, threads: usize) -> Eroded {
    assert!(level <= MAX_LEVEL);
    let t_all = Instant::now();
    let seed = g.seed;
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    // Inputs at the finest level, then up.
    let t0 = Instant::now();
    let mut lvs = vec![inputs(g, Lattice::new(level, g.radius_m), threads)];
    for l in (0..level).rev() {
        let coarse = coarsen(lvs.last().unwrap(), Lattice::new(l, g.radius_m), threads);
        lvs.push(coarse);
    }
    lvs.reverse();
    let t_inputs = ms(t0);
    let mut log = Log::default();
    let mut h: Vec<f32> = Vec::new();
    let mut w = Work::new(0, 0);
    let sink_level = level.min(SINK_LEVEL) as usize;
    for l in 0..=level as usize {
        let mut ll = LevelLog { level: l as u8, ..Default::default() };
        let t0 = Instant::now();
        h = if l == 0 {
            (0..lvs[0].lat.n).map(|c| if lvs[0].land[c] { lvs[0].base[c].max(1.0) } else { 0.0 }).collect()
        } else {
            let mut start = prolong(&lvs[l - 1], &h, &lvs[l], threads);
            if l > sink_level {
                let (up, down) = lvs.split_at_mut(l);
                beds_down(&up[l - 1], &h, &mut down[0], &mut start, threads);
                perched(&mut down[0], &mut start, threads);
            }
            start
        };
        if l == sink_level {
            ll.sinks = sinks(g, &mut lvs[l], &mut h, threads);
        }
        let lv = &lvs[l];
        ll.ms[1] = ms(t0);
        let t0 = Instant::now();
        ll.raised = flood(lv, &mut h, seed, 8, threads);
        ll.ms[2] = ms(t0);
        ll.land = lv.land.iter().filter(|&&x| x).count();
        let t0 = Instant::now();
        drop(w);
        w = Work::new(lv.lat.n, ll.land);
        for _ in 0..STEPS[l] {
            let mut t = Instant::now();
            let mut lap = |k: usize| {
                ll.phase[k] += ms(t);
                t = Instant::now();
            };
            let ch = route(lv, &h, &mut w, seed, 8, false, threads);
            lap(0);
            let left = order(lv, &mut w, threads);
            debug_assert_eq!(left, 0, "level {l}: land outside the tree");
            lap(1);
            discharge(lv, &mut w, true, threads);
            lap(2);
            let mv = sweep(lv, &mut h, &mut w, threads);
            lap(3);
            ll.steps.push((ch as f64 / ll.land.max(1) as f64, mv));
        }
        ll.ms[3] = ms(t0);
        log.levels.push(ll);
    }
    log.levels[0].ms[0] = t_inputs;
    let mut lv = lvs.pop().unwrap();
    drop(lvs);
    let lat = lv.lat;
    let t0 = Instant::now();
    if perched(&mut lv, &mut h, threads) > 0 {
        flood(&lv, &mut h, seed, 8, threads);
        route(&lv, &h, &mut w, seed, 8, false, threads);
    }
    let land_n = lv.land.iter().filter(|&&x| x).count();
    // The sweep leaves its own factors where the discharge was.
    order(&lv, &mut w, threads);
    discharge(&lv, &mut w, true, threads);
    log.fans = piedmont::lay(&lv, &mut h, &w, seed, threads).cones();
    if log.fans > 0 {
        flood(&lv, &mut h, seed, 8, threads);
        route(&lv, &h, &mut w, seed, 8, false, threads);
    }
    let (carved, lowered, stuck) = handoff(&lv, &mut h, &mut w, seed, threads);
    // What flows: the real rain, summed down the edge tree; heights stay.
    let left = order(&lv, &mut w, threads);
    assert_eq!(left, 0, "land outside the drainage tree");
    discharge(&lv, &mut w, false, threads);
    log.handoff = (carved, lowered / land_n.max(1) as f64, stuck, ms(t0));
    let Work { dir, mut q, order, .. } = w;
    for c in 0..lat.n {
        if !lv.land[c] {
            q[c] = 0.0;
            // The sea was held at 0; a dry lake bed keeps its level.
            if h[c] <= 0.0 {
                h[c] = lv.base[c].min(0.0);
            }
        }
    }
    log.total_ms = ms(t_all);
    Eroded { lat, land: lv.land, h, dir, q, base: lv.base, rain: lv.rain, order, log }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every land cell stands above its receiver, its receiver is an edge neighbour, and the
    /// result does not depend on the number of threads.
    #[test]
    fn solved_ground_drains_and_threads_do_not_decide() {
        let g = Global::generate(7);
        let a = solve(&g, 1);
        let b = solve(&g, 8);
        assert!(a.h.iter().zip(&b.h).all(|(x, y)| x.to_bits() == y.to_bits()));
        assert!(a.q.iter().zip(&b.q).all(|(x, y)| x.to_bits() == y.to_bits()));
        assert_eq!(a.dir, b.dir);
        for c in 0..a.lat.n {
            if !a.land[c] {
                continue;
            }
            assert!(a.dir[c] < 4, "receiver not an edge neighbour at {c}");
            let hr = a.level_of(a.recv(c));
            assert!(a.h[c] as f64 > hr, "cell {c} at {} not above its receiver at {hr}", a.h[c]);
        }
    }

    /// M3: dry regions keep closed basins. A dry lake bed is ground above the sea that drains
    /// nowhere; it is level, and land drains into it.
    #[test]
    fn dry_lake_beds_are_level_and_take_water() {
        let g = Global::generate(7);
        let e = solve(&g, 8);
        let beds: Vec<usize> = (0..e.lat.n).filter(|&c| e.sink(c)).collect();
        assert!(!beds.is_empty(), "seed 7 has no dry lake bed");
        for &c in &beds {
            assert!(e.dir[c] == NONE && e.q[c] == 0.0, "bed cell {c} drains");
            for k in e.lat.nbr8(c) {
                assert!(e.land[k] || (e.sink(k) && e.h[k] == e.h[c]), "bed cell {c} is not level with {k}");
            }
        }
        let fed = (0..e.lat.n).filter(|&c| e.land[c] && e.sink(e.recv(c))).count();
        assert!(fed >= beds.len(), "{fed} cells drain into {} bed cells", beds.len());
    }

    /// The lattice from the index alone agrees with the cube: neighbours are mutual (so a cell's
    /// donors are among its neighbours), and lengths and areas are the sphere's.
    #[test]
    fn the_lattice_is_the_cubes() {
        let r = 6_371_000.0;
        for level in [0u8, 2] {
            let lat = Lattice::new(level, r);
            let mut area = 0.0;
            for c in 0..lat.n {
                let cell = cube::cell_at(level, c);
                assert_eq!(lat.split(c), (cell.face as usize, cell.i as usize, cell.j as usize));
                let nb = lat.nbr8(c);
                for (d, &k) in nb.iter().enumerate() {
                    assert_eq!(k, lat.nbr(c, d));
                    assert!(lat.nbr8(k).contains(&c), "level {level}: {c} and its neighbour {d} are not mutual");
                }
                for (d, &k) in nb.iter().enumerate().take(4) {
                    assert_eq!(k, cube::index(cube::neighbours4(cell)[d]));
                    let e = det::sub(cell.dir(), cube::cell_at(level, k).dir());
                    let chord = det::dot(e, e).sqrt() * r;
                    assert!((lat.len(c, d) / chord - 1.0).abs() < 2e-3, "length {} against {chord}", lat.len(c, d));
                }
                area += lat.area(c);
            }
            let sphere = 4.0 * std::f64::consts::PI * r * r;
            assert!((area / sphere - 1.0).abs() < 1e-3, "level {level}: area {area} against {sphere}");
        }
    }
}

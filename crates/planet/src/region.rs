//! A region taken to full depth (M3): its own erosion solve, finer than the planet's, started from
//! the baked planet. The solve is the planet's own (`erode`), carried on from the bake's root
//! level by level inside one square window of a face: the same uplift, rain and erodibility, so
//! the land it makes is the baked land with the valleys the bake's cells were too coarse to hold.
//!
//! What the planet's 1.2 km cells never meet is added, or cells of 38 m would stand as a field of
//! spikes (stream power alone steepens without limit as the area upstream shrinks):
//!
//! - A cell with less than a least catchment is hillside, not channel. The least catchment is
//!   small where the land rises fast (a range is cut by gullies down to a few cells) and the
//!   planet's own cell where it hardly rises (lowland stays as smooth as the bake left it, with
//!   the bake's valleys in it).
//! - A hillside is not cut by its own water. It stands on the channels around it at one slope
//!   (`hillsides`): the slope of the smallest channel, and no steeper than rock stands, which
//!   varies from place to place. So a range's valley walls are planes near 38 degrees and its
//!   ridges are where two walls meet; lowland between its valleys is a gentle plane.
//! - No channel is steeper than CHANNEL_MAX, less than a wall, so a gully is cut into its wall.
//!
//! The window's outermost ring of cells is not solved. It is held at the baked ground (subdivided
//! smoothly), water leaves across it wherever the ground falls to it, and the rivers the bake
//! brings in from upstream enter beside it with the discharge the bake gave them.

use crate::cube;
use crate::det;
use crate::erode::{self, Lattice, Level, Work};
use crate::global::{self, Global};
use crate::river;

/// The level a region is solved to: 38 m cells.
pub const LEVEL: u8 = 11;
/// Steps of the solve at each level, as the planet's fine levels.
const STEPS: usize = 6;
/// The catchment a channel begins at (m²): in a range, and in lowland (the planet's cell at its
/// default bake, 1.2 km). Less is hillside.
const AREA_RANGE: f64 = 1.0e4;
const AREA_LOW: f64 = 1.5e6;
/// The slope of a headwater cell of the planet's bake (the lift against the erodibility at
/// AREA_LOW) below which land is lowland, and above which it is range.
const LOW_SLOPE: f64 = 0.06;
const RANGE_SLOPE: f64 = 0.2;
/// The steepest a channel runs: 29 degrees, a debris chute.
const CHANNEL_MAX: f64 = 0.55;
/// The slope rock walls stand at, and how far it varies by place (a share, either way).
const ROCK_SLOPE: f64 = 0.8;
const ROCK_VARY: f64 = 0.3;
/// The widest scale of that variation as a frequency on the unit sphere: about 3 km.
const ROCK_FREQ: f64 = 2000.0;
/// Rounds of four sweeps the hillsides are settled by.
const HILL_ROUNDS: usize = 2;
const T_ROCK: u64 = 801;

/// A square window of one face, in cells of the planet's root level.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub face: u8,
    pub i0: i64,
    pub j0: i64,
    /// Cells per side at the root level, a power of two.
    pub ne: usize,
}

impl Window {
    /// The window of `ne` root cells a side centred on direction `d`, moved to lie inside its face.
    pub fn around(g: &Global, d: [f64; 3], ne: usize) -> Window {
        let root = g.coarse.root;
        let c = cube::cell_of(d, root);
        let full = cube::cells_per_edge(root) as i64;
        let fit = |x: u32| (x as i64 - ne as i64 / 2).clamp(0, full - ne as i64);
        Window { face: c.face, i0: fit(c.i), j0: fit(c.j), ne }
    }

    /// The window's lattice at `level`, the root or finer.
    pub fn lattice(&self, g: &Global, level: u8) -> Lattice {
        let s = level - g.coarse.root;
        Lattice::window(level, g.radius_m, self.face, self.i0 << s, self.j0 << s, self.ne << s)
    }
}

/// The solved ground of a window at one level.
pub struct Solved {
    pub lat: Lattice,
    /// Solved cells: not the rim, not the sea.
    pub land: Vec<bool>,
    /// Height (m); the rim at its fixed heights, the sea at 0.
    pub h: Vec<f32>,
    /// Which edge neighbour a land cell drains to (0 to 3), `erode::NONE` elsewhere.
    pub dir: Vec<u8>,
    /// Discharge (m³/yr) with the real rain and the rivers from upstream.
    pub q: Vec<f32>,
    /// The baked ground the solve started from, subdivided smoothly to this level.
    pub start: Vec<f32>,
    /// Seconds the solve took.
    pub secs: f64,
}

/// The quartic B-spline subdivision (the cascade's and the solve's) of every cell of a window.
fn subdivide(pl: &Lattice, hp: &[f32], cl: &Lattice, threads: usize) -> Vec<f32> {
    let mut h = vec![0.0f32; cl.n];
    erode::par_fill(&mut h, threads, |k| {
        let (f, i, j) = cl.split(k);
        let (pi, pj) = ((i >> 1) as i64, (j >> 1) as i64);
        let q = |odd: bool| {
            if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] }
        };
        let (wx, wy) = (q(i & 1 == 1), q(j & 1 == 1));
        let mut v = 0.0;
        for (dj, wj) in wy.iter().enumerate() {
            for (di, wi) in wx.iter().enumerate() {
                v += wi * wj * hp[pl.at(f, pi + di as i64 - 1, pj + dj as i64 - 1)] as f64;
            }
        }
        v as f32
    });
    h
}

/// Whether cell `c` is on the outermost ring of its window.
fn on_rim(lat: &Lattice, c: usize) -> bool {
    let (_, i, j) = lat.split(c);
    i == 0 || j == 0 || i + 1 == lat.ne || j + 1 == lat.ne
}

/// The baked root over the window: height with the sea at 0, sea, and for each rim cell the bake
/// drains into the window, the discharge it brings.
fn baked(g: &Global, win: &Window) -> (Lattice, Vec<f32>, Vec<bool>, Vec<f32>) {
    let root = g.coarse.root;
    let lat = win.lattice(g, root);
    let flat = &g.coarse.levels[root as usize];
    let at = |c: usize| cube::index(lat.cell(c));
    let sea: Vec<bool> = (0..lat.n).map(|c| flat.elev[at(c)] < 0.0).collect();
    let h: Vec<f32> = (0..lat.n).map(|c| flat.elev[at(c)].max(0.0)).collect();
    let mut inflow = vec![0f32; lat.n];
    for c in (0..lat.n).filter(|&c| on_rim(&lat, c)) {
        let d = flat.drain[at(c)];
        if river::drains(d) {
            let r = lat.nbr(c, river::out_dir(d));
            if !on_rim(&lat, r) && !sea[r] {
                inflow[c] = flat.q[at(c)];
            }
        }
    }
    (lat, h, sea, inflow)
}

/// Solves `win` from the baked root down to `level`.
pub fn solve(g: &Global, win: &Window, level: u8, threads: usize) -> Solved {
    let t = std::time::Instant::now();
    let root = g.coarse.root;
    assert!(level > root && level <= erode::MAX_LEVEL + 8);
    let seed = g.seed;
    let noise = global::relief_noise(seed);
    let rock = det::FbmSphere::new(seed, T_ROCK, ROCK_FREQ, 4);
    let (mut plat, mut hp, sea0, inflow0) = baked(g, win);
    let baked_h = hp.clone();
    let mut start = hp.clone();
    let mut out = None;
    for l in root + 1..=level {
        let lat = win.lattice(g, l);
        let sh = (l - root) as usize;
        // The root cell a cell lies in.
        let anc = |c: usize| {
            let (_, i, j) = lat.split(c);
            (j >> sh) * win.ne + (i >> sh)
        };
        let mut land = vec![false; lat.n];
        erode::par_fill(&mut land, threads, |c| !on_rim(&lat, c) && !sea0[anc(c)]);
        // Base and rain as the planet's solve reads them, at the cell.
        let scale = (1u64 << l) as f64;
        let mut base = vec![0f32; lat.n];
        erode::par_fill(&mut base, threads, |c| {
            let cell = lat.cell(c);
            let (x, y) = ((cell.i as f64 + 0.5) / scale, (cell.j as f64 + 0.5) / scale);
            (erode::smooth0(cell.face, x, y, &g.base_smooth) + global::RELIEF_NOISE_M * noise.at(cell.dir())) as f32
        });
        let mut rain = vec![0f32; lat.n];
        erode::par_fill(&mut rain, threads, |c| {
            let cell = lat.cell(c);
            erode::smooth0(cell.face, (cell.i as f64 + 0.5) / scale, (cell.j as f64 + 0.5) / scale, &g.precipitation)
                as f32
        });
        // The start: the level above, subdivided; the sea at 0.
        let mut h = subdivide(&plat, &hp, &lat, threads);
        start = subdivide(&plat, &start, &lat, threads);
        for c in 0..lat.n {
            if sea0[anc(c)] {
                h[c] = 0.0;
            } else if on_rim(&lat, c) {
                h[c] = start[c];
            } else {
                h[c] = h[c].max(erode::EPS as f32);
            }
        }
        // Rivers from upstream enter at the lowest solved cell beside the rim in their root cell.
        let mut inflow = vec![0f32; lat.n];
        let side = 1usize << sh;
        for (a, &q) in inflow0.iter().enumerate().filter(|(_, q)| **q > 0.0) {
            let (ai, aj) = (a % win.ne, a / win.ne);
            let mut best: Option<usize> = None;
            for j in aj * side..(aj + 1) * side {
                for i in ai * side..(ai + 1) * side {
                    let c = j * lat.ne + i;
                    if land[c] && lat.nbr8(c)[..4].iter().any(|&k| on_rim(&lat, k)) && best.is_none_or(|b| h[c] < h[b])
                    {
                        best = Some(c);
                    }
                }
            }
            if let Some(c) = best {
                inflow[c] += q;
            }
        }
        let lv = Level { lat, land, base, rain, inflow };
        erode::flood(&lv, &mut h, seed, 8, threads);
        let land_n = lv.land.iter().filter(|&&x| x).count();
        let mut w = Work::new(lat.n, land_n);
        // The least discharge a cell is cut with (m³/yr), its rain over the least catchment,
        // and the rise of a hillside across one cell (m): the slope of a channel of the least
        // catchment, no steeper than the rock there stands.
        let kdt = erode::kdt(&lat);
        let mut hill = vec![(0f32, 0f32); lat.n];
        erode::par_fill(&mut hill, threads, |c| {
            if !lv.land[c] {
                return (0.0, 0.0);
            }
            let rain = lv.cut_rain(c) * 1e-3;
            let lift = erode::lift(lv.base[c] as f64);
            let slope = lift / (kdt * (rain * AREA_LOW).powf(erode::M));
            let t = ((slope.ln() - LOW_SLOPE.ln()) / (RANGE_SLOPE.ln() - LOW_SLOPE.ln())).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            let qmin = rain * (AREA_LOW.ln() + t * (AREA_RANGE.ln() - AREA_LOW.ln())).exp();
            let stands = ROCK_SLOPE * (1.0 + ROCK_VARY * (2.0 * rock.at(lat.cell(c).dir())).clamp(-1.0, 1.0));
            let s = (lift / (kdt * qmin.powf(erode::M))).min(stands);
            (qmin as f32, (s * 0.5 * (lat.len(c, 0) + lat.len(c, 2))) as f32)
        });
        let qmin: Vec<f32> = hill.iter().map(|x| x.0).collect();
        let rise: Vec<f32> = hill.iter().map(|x| x.1).collect();
        drop(hill);
        for _ in 0..STEPS {
            erode::route(&lv, &h, &mut w, seed, 8, false, threads);
            let left = erode::order(&lv, &mut w, threads);
            debug_assert_eq!(left, 0, "level {l}: land outside the tree");
            erode::discharge(&lv, &mut w, true, threads);
            sweep(&lv, &mut h, &mut w, &qmin, threads);
            hillsides(&lv, &mut h, &w.q, &qmin, &rise);
        }
        if l == level {
            // Hillsides stand on the channels, so the land is higher than the bake, whose cells
            // are channels: by 280 m at the median in a high range. The rise of each of the
            // bake's cells, subdivided smoothly, comes out again. The ground keeps its shape and
            // its means over the bake's cells stay near the bake (the promise; seed 1's site:
            // 94 % of cells within a pixel, the 99th percentile 1.6. Smoothing the rise first
            // left 18 % over a pixel and looked the same).
            let side = 1usize << sh;
            let rl = win.lattice(g, root);
            let mut drift = vec![0f32; rl.n];
            erode::par_fill(&mut drift, threads, |a| {
                if sea0[a] {
                    return 0.0;
                }
                let (ai, aj) = (a % win.ne, a / win.ne);
                let mut m = 0.0f64;
                for j in aj * side..(aj + 1) * side {
                    for i in ai * side..(ai + 1) * side {
                        m += h[j * lat.ne + i] as f64;
                    }
                }
                (m / (side * side) as f64 - baked_h[a] as f64) as f32
            });
            let mut dl = rl;
            for k in root + 1..=level {
                let next = win.lattice(g, k);
                drift = subdivide(&dl, &drift, &next, threads);
                dl = next;
            }
            for c in 0..lat.n {
                if lv.land[c] {
                    h[c] = (h[c] - drift[c]).max(erode::EPS as f32);
                }
            }
            drop(drift);
            erode::flood(&lv, &mut h, seed, 8, threads);
            erode::route(&lv, &h, &mut w, seed, 8, false, threads);
            erode::handoff(&lv, &mut h, &mut w, seed, threads);
            let left = erode::order(&lv, &mut w, threads);
            assert_eq!(left, 0, "land outside the drainage tree");
            erode::discharge(&lv, &mut w, false, threads);
            let Work { dir, mut q, .. } = w;
            for c in 0..lat.n {
                if !lv.land[c] {
                    q[c] = 0.0;
                }
            }
            out = Some((lv.land, dir, q));
        }
        plat = lat;
        hp = h;
    }
    let (land, dir, q) = out.unwrap();
    Solved { lat: plat, land, h: hp, dir, q, start, secs: t.elapsed().as_secs_f64() }
}

/// One implicit step on the ordered tree, receivers first, as the planet's, with the hillside
/// rule and the steepest channel (module comment). A hillside cell's height here is a stand-in:
/// `hillsides` sets it.
fn sweep(lv: &Level, h: &mut [f32], w: &mut Work, qmin: &[f32], threads: usize) {
    let lat = &lv.lat;
    let Work { dir, q, order, layers, .. } = w;
    let kdt = erode::kdt(lat);
    let q = &*q;
    let hs = erode::Scattered::new(h);
    for l in (0..layers.len().saturating_sub(1)).rev() {
        erode::par_each(&order[layers[l]..layers[l + 1]], threads, |&c| {
            let c = c as usize;
            let d = dir[c] as usize;
            let r = lat.nbr(c, d);
            let len = lat.len(c, d);
            // SAFETY: c is written by this call alone; its receiver lies in a finished layer.
            let (hc, hr) = unsafe { (hs.get(c) as f64, hs.get(r) as f64) };
            let f = kdt * (q[c].max(qmin[c]) as f64).powf(erode::M) / len;
            let hu = hc + erode::lift(lv.base[c] as f64);
            let new = ((hu + f * hr) / (1.0 + f)).min(hr + CHANNEL_MAX * len).max(hr + erode::EPS);
            unsafe { hs.set(c, new as f32) };
        });
    }
}

/// Stands the hillsides on the channels: every cell with less than its least discharge `qmin`
/// rises from its lower neighbours by `rise` across a cell, whichever way they lie (the eikonal
/// equation, slope = rise, by fast sweeping: Zhao 2005), and no channel stands higher above its
/// neighbours than a hillside would. The rim and the sea stay as they are. One thread, in a fixed
/// order, so the result does not depend on the machine.
fn hillsides(lv: &Level, h: &mut [f32], q: &[f32], qmin: &[f32], rise: &[f32]) {
    let n = lv.lat.ne;
    for c in 0..lv.lat.n {
        if lv.land[c] && q[c] < qmin[c] {
            h[c] = f32::MAX;
        }
    }
    // Land cells are inside the rim, so their four neighbours are in the window.
    let mut relax = |c: usize| {
        if !lv.land[c] {
            return;
        }
        let (a, b) = (h[c - 1].min(h[c + 1]), h[c - n].min(h[c + n]));
        let (lo, hi, s) = (a.min(b), a.max(b), rise[c]);
        let v = if hi - lo >= s { lo + s } else { 0.5 * (lo + hi + (2.0 * s * s - (hi - lo) * (hi - lo)).sqrt()) };
        if v < h[c] {
            h[c] = v;
        }
    };
    for _ in 0..HILL_ROUNDS {
        for sweep in 0..4 {
            for jj in 1..n - 1 {
                let j = if sweep & 2 == 0 { jj } else { n - 1 - jj };
                for ii in 1..n - 1 {
                    let i = if sweep & 1 == 0 { ii } else { n - 1 - ii };
                    relax(j * n + i);
                }
            }
        }
    }
}

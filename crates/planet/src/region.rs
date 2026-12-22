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
//!
//! Where the region meets the planet (`Region`): the cascade refines the bake everywhere, and at
//! the region's level the cells the region holds are replaced by `cascade + w (solved - cascade)`.
//! The weight w is 0 near the window's edge, where the ground is the cascade's own to the bit,
//! and rises smoothly to 1 over some 15 km along an outline that wanders (`Region::weight`): there
//! is no line where one becomes the other, and from orbit no square. Levels between the bake's
//! and the region's are means of the region's, so they cannot contradict it; finer levels refine
//! it as they refine the bake anywhere.
//!
//! A region is kept on disk beside its planet's bake and mapped from there (`open`).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cascade::{self, Grid};
use crate::channel::{self, Crossing};
use crate::coarse::Buf;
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

/// Root cells a side of the game's region: 157 km at the default bake.
pub const SIDE: usize = 128;
/// The blend (module comment), in root cells in from the window's outline: where it starts and
/// ends, and how far noise moves the outline either way. EDGE_OUT - EDGE_WANDER of them at the
/// window's edge are always the cascade's.
const EDGE_OUT: f64 = 8.0;
const EDGE_IN: f64 = 20.0;
const EDGE_WANDER: f64 = 6.0;
/// The scale of the outline's wandering as a frequency on the unit sphere: about 40 km.
const EDGE_FREQ: f64 = 160.0;
const T_EDGE: u64 = 802;
/// The cascade is asked for in squares of this many cells.
const TILE: usize = 256;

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

/// Solves `win` from the baked root down to `level`. `inflow`, if given, is the water entering
/// each cell of the last level from outside the window, in place of the bake's rivers.
pub fn solve(g: &Global, win: &Window, level: u8, inflow_last: Option<Vec<f32>>, threads: usize) -> Solved {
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
        let inflow = match &inflow_last {
            Some(v) if l == level => v.clone(),
            _ => inflow,
        };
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

/// One level of a region: the window's cells at that level, row by row.
pub struct Sheet {
    pub level: u8,
    /// Face lattice point of the first cell, and cells a side.
    pub i0: i64,
    pub j0: i64,
    pub ne: usize,
    /// Elevation (m). NaN where the region does not hold the cell (its rim, the sea): there the
    /// cascade's own values stand.
    pub elev: Buf<f32>,
    /// Drainage and river flags (`river`), and the discharge carried out (m³/yr).
    pub drain: Buf<u8>,
    pub river: Buf<u8>,
    pub q: Buf<f32>,
    /// Where the cell's channel leaves it: canonical position along the edge, then lean, a pair
    /// a cell.
    pub cross: Buf<f32>,
}

/// A solved region, ready for the cascade.
pub struct Region {
    pub win: Window,
    pub root: u8,
    /// The level it is solved at.
    pub level: u8,
    /// Levels root + 1 to `level`.
    pub sheets: Vec<Sheet>,
    /// What moves the blend's outline.
    edge: det::FbmSphere,
}

/// The blend weight at point (x, y) of the window, in root cells from its first corner: 0 outside
/// an outline and 1 well inside it. The outline is the window's square with its corners rounded,
/// moved in and out by `edge` noise.
fn blend(g: &Global, win: &Window, edge: &det::FbmSphere, x: f64, y: f64) -> f64 {
    let half = win.ne as f64 / 2.0;
    let (u, v) = ((x / half - 1.0).abs(), (y / half - 1.0).abs());
    // Root cells in from a rounded square: at the middle of a side, the distance to the side.
    let t = half * (1.0 - (u.powi(4) + v.powi(4)).powf(0.25));
    if t <= EDGE_OUT - EDGE_WANDER {
        return 0.0;
    }
    if t >= EDGE_IN + EDGE_WANDER {
        return 1.0;
    }
    let full = cube::cells_per_edge(g.coarse.root) as f64;
    let d = cube::dir_of(win.face, -1.0 + (win.i0 as f64 + x) * 2.0 / full, -1.0 + (win.j0 as f64 + y) * 2.0 / full);
    let t = t + EDGE_WANDER * (2.0 * edge.at(d)).clamp(-1.0, 1.0);
    let s = ((t - EDGE_OUT) / (EDGE_IN - EDGE_OUT)).clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

impl Region {
    /// How much of the ground at cell (i, j) of `level` on the region's face is the region's: 0
    /// outside it and near its edge, 1 in its middle.
    pub fn weight(&self, g: &Global, level: u8, i: i64, j: i64) -> f64 {
        let s = (1u64 << (level - self.root)) as f64;
        let (x, y) = ((i as f64 + 0.5) / s - self.win.i0 as f64, (j as f64 + 0.5) / s - self.win.j0 as f64);
        blend(g, &self.win, &self.edge, x, y)
    }

    /// Solves the region of `g` in `win` at `level`.
    pub fn build(g: &Global, win: Window, level: u8, threads: usize) -> Region {
        let root = g.coarse.root;
        let lat = win.lattice(g, level);
        let n = lat.ne;
        let c0 = lat.cell(0);
        let (i0, j0) = (c0.i as i64, c0.j as i64);
        let sh = (level - root) as usize;
        let edge = det::FbmSphere::new(g.seed, T_EDGE, EDGE_FREQ, 3);
        let weight = |c: usize| {
            let s = (1u64 << sh) as f64;
            blend(g, &win, &edge, ((c % n) as f64 + 0.5) / s, ((c / n) as f64 + 0.5) / s)
        };
        // The cascade's own ground, which shows through wherever w < 1, and its drainage on the
        // rim.
        let tiles: Vec<(usize, usize)> = (0..n / TILE).flat_map(|tj| (0..n / TILE).map(move |ti| (ti, tj))).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let grids: Vec<(usize, usize, Grid)> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..threads.max(1))
                .map(|_| {
                    sc.spawn(|| {
                        let mut out = Vec::new();
                        loop {
                            let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(ti, tj)) = tiles.get(k) else { break };
                            let (a, b) = (i0 + (ti * TILE) as i64, j0 + (tj * TILE) as i64);
                            out.push((ti, tj, cascade::window(g, win.face, level, a, b, TILE, TILE)));
                        }
                        out
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        let mut casc = vec![f32::NAN; lat.n];
        let mut rim_drain = vec![0u8; lat.n];
        let mut rim_river = vec![0u8; lat.n];
        let mut rim_q = vec![0f32; lat.n];
        for (ti, tj, gr) in &grids {
            for y in 0..TILE {
                for x in 0..TILE {
                    let c = (tj * TILE + y) * n + ti * TILE + x;
                    let k = y * TILE + x;
                    casc[c] = gr.elev[k] as f32;
                    if on_rim(&lat, c) {
                        rim_drain[c] = gr.drain[k];
                        rim_river[c] = gr.river[k];
                        rim_q[c] = gr.q[k] as f32;
                    }
                }
            }
        }
        drop(grids);
        // The cell a rim cell's water enters, if it enters the window.
        let enters = |k: usize| {
            let d = rim_drain[k];
            if !river::drains(d) {
                return None;
            }
            let r = lat.nbr(k, river::out_dir(d));
            (r != k && !on_rim(&lat, r)).then_some(r)
        };
        let mut inflow = vec![0f32; lat.n];
        for k in (0..lat.n).filter(|&k| on_rim(&lat, k)) {
            if let Some(r) = enters(k) {
                inflow[r] += rim_q[k];
            }
        }
        let s = solve(g, &win, level, Some(inflow), threads);
        // --- The region's level ---
        let mut elev = vec![f32::NAN; lat.n];
        erode::par_fill(&mut elev, threads, |c| {
            if !s.land[c] {
                return f32::NAN;
            }
            let w = weight(c) as f32;
            if w >= 1.0 { s.h[c] } else { casc[c] + w * (s.h[c] - casc[c]) }
        });
        drop(casc);
        let recv = |c: usize| lat.nbr(c, s.dir[c] as usize);
        let is_river = |c: usize| s.land[c] && s.q[c] as f64 >= river::RIVER_MIN_DISCHARGE;
        let mut flags = vec![(0u8, 0u8); lat.n];
        erode::par_fill(&mut flags, threads, |c| {
            if !s.land[c] {
                return (0, 0);
            }
            let (mut din, mut rin) = (0u8, 0u8);
            for (d, &k) in lat.nbr8(c)[..4].iter().enumerate() {
                if s.land[k] && recv(k) == c {
                    din |= 1 << d;
                    rin |= (is_river(k) as u8) << d;
                } else if on_rim(&lat, k) && enters(k) == Some(c) {
                    din |= 1 << d;
                    rin |= (river::is_river(rim_river[k]) as u8) << d;
                }
            }
            let out = s.dir[c] as usize;
            (river::drain_flags(out, din), if is_river(c) { river::flags(out, rin) } else { 0 })
        });
        let drain: Vec<u8> = flags.iter().map(|f| f.0).collect();
        let rflags: Vec<u8> = flags.iter().map(|f| f.1).collect();
        drop(flags);
        // Crossings as the cascade places them at its root, from the region's own tree.
        let full = cube::cells_per_edge(level) as usize;
        let local = |k: usize| {
            let cell = cube::cell_at(level, k);
            let (i, j) = (cell.i as i64 - i0, cell.j as i64 - j0);
            (cell.face == win.face && i >= 0 && j >= 0 && i < n as i64 && j < n as i64)
                .then(|| j as usize * n + i as usize)
        };
        let dense = |c: usize| (win.face as usize * full + (j0 as usize + c / n)) * full + i0 as usize + c % n;
        let nbr = |k: usize| cube::neighbours4(cube::cell_at(level, k)).map(cube::index);
        let dr = |k: usize| local(k).map_or(0, |c| drain[c]);
        let rv = |k: usize| local(k).map_or(0, |c| rflags[c]);
        let qq = |k: usize| local(k).map_or(0.0, |c| s.q[c] as f64);
        let mut cross = vec![[0f32; 2]; lat.n];
        erode::par_fill(&mut cross, threads, |c| {
            if !s.land[c] {
                return [0.0; 2];
            }
            let x = river::crossing_at(g.seed, level, dense(c), &nbr, &dr, &rv, &qq);
            [x.s as f32, x.lean as f32]
        });
        let own = |v: Vec<f32>| Buf::Owned(v);
        let mut sheets = vec![Sheet {
            level,
            i0,
            j0,
            ne: n,
            elev: own(elev),
            drain: Buf::Owned(drain),
            river: Buf::Owned(rflags),
            q: own(s.q.clone()),
            cross: own(cross.into_iter().flatten().collect()),
        }];
        // --- The levels between: means, and the largest stream leaving each cell ---
        for l in (root + 1..level).rev() {
            let fine = sheets.last().unwrap();
            let ll = win.lattice(g, l);
            let m = ll.ne;
            let side = n / m;
            let mut cells = vec![(f32::NAN, 0u8, 0f32, 0f32); ll.n];
            erode::par_fill(&mut cells, threads, |a| {
                let (ai, aj) = (a % m, a / m);
                let kids = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| fine.elev[(2 * aj + y) * 2 * m + 2 * ai + x]);
                if kids.iter().any(|e| e.is_nan()) {
                    return (f32::NAN, 0, 0.0, 0.0);
                }
                // The largest link leaving the block: its edge and where along it.
                let mut best = (-1.0f32, 0u8, 0f32);
                for jj in 0..side {
                    for ii in 0..side {
                        let c = (aj * side + jj) * n + ai * side + ii;
                        if !s.land[c] || s.q[c] <= best.0 {
                            continue;
                        }
                        let d = s.dir[c] as usize;
                        let r = recv(c);
                        if (r % n) / side != ai || (r / n) / side != aj {
                            let off = if d < 2 { jj } else { ii };
                            best = (s.q[c], d as u8, (off as f32 + 0.5) / side as f32);
                        }
                    }
                }
                if best.0 < 0.0 {
                    return (f32::NAN, 0, 0.0, 0.0);
                }
                (kids.iter().sum::<f32>() * 0.25, best.1, best.0, best.2)
            });
            let held = |a: usize| !cells[a].0.is_nan();
            let out = |a: usize| cells[a].1 as usize;
            let big = |a: usize| cells[a].2 as f64 >= river::RIVER_MIN_DISCHARGE;
            let mut fl = vec![(0u8, 0u8, [0f32; 2]); ll.n];
            erode::par_fill(&mut fl, threads, |a| {
                if !held(a) {
                    return (0, 0, [0.0; 2]);
                }
                let (mut din, mut rin) = (0u8, 0u8);
                for (d, &b) in ll.nbr8(a)[..4].iter().enumerate() {
                    if b != a && held(b) && ll.nbr(b, out(b)) == a {
                        din |= 1 << d;
                        rin |= (big(b) as u8) << d;
                    }
                }
                let cell = ll.cell(a);
                let canon = channel::canonical(cell.face, l, cell.i as i64, cell.j as i64, out(a));
                let sx = cells[a].3 as f64;
                let x = Crossing::clamped(if canon { sx } else { 1.0 - sx }, 0.0);
                (river::drain_flags(out(a), din), if big(a) { river::flags(out(a), rin) } else { 0 }, [x.s as f32, 0.0])
            });
            let c0 = ll.cell(0);
            sheets.push(Sheet {
                level: l,
                i0: c0.i as i64,
                j0: c0.j as i64,
                ne: m,
                elev: own(cells.iter().map(|c| c.0).collect()),
                drain: Buf::Owned(fl.iter().map(|f| f.0).collect()),
                river: Buf::Owned(fl.iter().map(|f| f.1).collect()),
                q: own(cells.iter().map(|c| c.2).collect()),
                cross: own(fl.iter().flat_map(|f| f.2).collect()),
            });
        }
        sheets.reverse();
        Region { win, root, level, sheets, edge }
    }

    /// Puts the region's cells into `grid`, a window of the cascade's own values at one of the
    /// region's levels on any face.
    pub fn patch(&self, g: &Global, grid: &mut Grid) {
        if grid.face != self.win.face || grid.level <= self.root || grid.level > self.level {
            return;
        }
        let sh = &self.sheets[(grid.level - self.root - 1) as usize];
        let (a0, a1) = (grid.i0.max(sh.i0), (grid.i0 + grid.w as i64).min(sh.i0 + sh.ne as i64));
        let (b0, b1) = (grid.j0.max(sh.j0), (grid.j0 + grid.h as i64).min(sh.j0 + sh.ne as i64));
        for j in b0..b1 {
            for i in a0..a1 {
                let c = (j - sh.j0) as usize * sh.ne + (i - sh.i0) as usize;
                if sh.elev[c].is_nan() {
                    continue;
                }
                let k = grid.index(i, j);
                grid.elev[k] = sh.elev[c] as f64;
                grid.drain[k] = sh.drain[c];
                grid.q[k] = sh.q[c] as f64;
                grid.river[k] = sh.river[c];
                grid.flow[k] = if sh.river[c] != 0 { sh.q[c] as f64 } else { 0.0 };
                grid.cross[k] = Crossing { s: sh.cross[2 * c] as f64, lean: sh.cross[2 * c + 1] as f64 };
                // The cascade's newest octaves are in the ground only as far as the cascade is.
                if grid.level == self.level {
                    let keep = 1.0 - self.weight(g, grid.level, i, j);
                    grid.oct[k] = grid.oct[k].map(|o| o * keep);
                }
            }
        }
    }
}

// --- On disk ---

const MAGIC: &[u8; 16] = b"linger region 01";
const FINGERPRINT: &str = env!("LINGER_REGION_FINGERPRINT");
/// Arrays start on page boundaries, so a mapped f32 array is aligned.
const ALIGN: usize = 4096;
/// Arrays of a sheet, in file order: elevation, drainage, rivers, discharge, crossings.
const ARRAYS: usize = 5;
/// Regions kept on disk (about 400 MB each).
const KEEP: usize = 4;

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: an f32 is four bytes with no padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn arrays(s: &Sheet) -> [&[u8]; ARRAYS] {
    [bytes(&s.elev), &s.drain, &s.river, bytes(&s.q), bytes(&s.cross)]
}

impl Region {
    fn head(seed: u64, root: u8, level: u8, win: &Window) -> Vec<u8> {
        let mut head = MAGIC.to_vec();
        for v in [seed, root as u64, level as u64, win.face as u64, win.i0 as u64, win.j0 as u64, win.ne as u64] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        head
    }

    /// Writes the region of planet `seed` to `path`, whole or not at all.
    fn save(&self, seed: u64, path: &Path) -> io::Result<()> {
        if let Some(d) = path.parent() {
            fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        let write = || -> io::Result<()> {
            let mut f = File::create(&tmp)?;
            let mut head = Region::head(seed, self.root, self.level, &self.win);
            let mut at = ALIGN;
            for sheet in &self.sheets {
                for a in arrays(sheet) {
                    head.extend_from_slice(&(at as u64).to_le_bytes());
                    at = (at + a.len()).next_multiple_of(ALIGN);
                }
            }
            assert!(head.len() <= ALIGN);
            head.resize(ALIGN, 0);
            f.write_all(&head)?;
            let pad = [0u8; ALIGN];
            for sheet in &self.sheets {
                for a in arrays(sheet) {
                    f.write_all(a)?;
                    f.write_all(&pad[..a.len().next_multiple_of(ALIGN) - a.len()])?;
                }
            }
            f.sync_all()?;
            fs::rename(&tmp, path)
        };
        write().inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    /// Maps the region of `g` in `win` at `level` from `path`.
    fn load(g: &Global, win: Window, level: u8, path: &Path) -> io::Result<Region> {
        let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_string());
        let file = File::open(path)?;
        // SAFETY: regions are written whole under another name and renamed into place, and never
        // written again, so the mapped bytes do not change under us.
        let map = Arc::new(unsafe { memmap2::Mmap::map(&file)? });
        let root = g.coarse.root;
        let head = Region::head(g.seed, root, level, &win);
        if map.get(..head.len()) != Some(&head[..]) {
            return Err(bad("not this region"));
        }
        let mut sheets = Vec::new();
        for (k, l) in (root + 1..=level).enumerate() {
            let lat = win.lattice(g, l);
            let c0 = lat.cell(0);
            let entry = |a: usize, len: usize| -> io::Result<usize> {
                let at = head.len() + (k * ARRAYS + a) * 8;
                let off = map.get(at..at + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())) as usize;
                if off == 0 || !off.is_multiple_of(ALIGN) || off.checked_add(len).is_none_or(|end| end > map.len()) {
                    return Err(bad("a sheet of the region is cut short"));
                }
                Ok(off)
            };
            let f32s = |a: usize, len: usize| -> io::Result<Buf<f32>> {
                Ok(Buf::Mapped { map: map.clone(), offset: entry(a, 4 * len)?, len })
            };
            let u8s = |a: usize| -> io::Result<Buf<u8>> {
                Ok(Buf::Mapped { map: map.clone(), offset: entry(a, lat.n)?, len: lat.n })
            };
            sheets.push(Sheet {
                level: l,
                i0: c0.i as i64,
                j0: c0.j as i64,
                ne: lat.ne,
                elev: f32s(0, lat.n)?,
                drain: u8s(1)?,
                river: u8s(2)?,
                q: f32s(3, lat.n)?,
                cross: f32s(4, 2 * lat.n)?,
            });
        }
        Ok(Region { win, root, level, sheets, edge: det::FbmSphere::new(g.seed, T_EDGE, EDGE_FREQ, 3) })
    }
}

/// The region of `g` in `win` at `level`: from disk if this build solved it before; otherwise
/// solved now, which takes some seconds, and kept beside the planet's bakes.
pub fn open(g: &Global, win: Window, level: u8, threads: usize) -> Region {
    let name = format!(
        "s{}-l{}-r{level}-{}x{}x{}x{}-{FINGERPRINT}.region",
        g.seed, g.coarse.root, win.face, win.i0, win.j0, win.ne
    );
    let path: PathBuf = crate::bake::dir().join(name);
    if let Ok(r) = Region::load(g, win, level, &path) {
        let _ = File::options().append(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        return r;
    }
    eprintln!("linger: solving the region of planet {}, once (some seconds)...", g.seed);
    let t = std::time::Instant::now();
    let r = Region::build(g, win, level, threads);
    match r.save(g.seed, &path).and_then(|()| Region::load(g, win, level, &path)) {
        Ok(mapped) => {
            // Keep the most recently used few.
            let mut all: Vec<_> = fs::read_dir(crate::bake::dir())
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "region") && e.path() != path)
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect();
            all.sort();
            all.reverse();
            for (_, p) in all.into_iter().skip(KEEP - 1) {
                let _ = fs::remove_file(p);
            }
            eprintln!("linger: region solved in {:.0} s, kept as {}", t.elapsed().as_secs_f64(), path.display());
            mapped
        }
        Err(err) => {
            eprintln!("linger: the region could not be kept in {} ({err}); holding it in memory", path.display());
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small planet with a region of 32 root cells a side around its site, three levels down.
    fn planet() -> (Global, Window, u8) {
        let g = Global::generate_at(5, 2);
        let win = Window::around(&g, crate::site::choose(&g).dir, 32);
        let level = g.coarse.root + 3;
        (g, win, level)
    }

    /// M3: the region agrees with the planet around it. Near the window's edge, and outside it,
    /// the ground is the cascade's own to the bit at the region's level and below it, so there
    /// is nowhere for a step; inside, the region's ground is in the cascade and differs from it.
    #[test]
    fn a_region_meets_the_cascade_without_a_step() {
        let (mut g, win, level) = planet();
        let lat = win.lattice(&g, level);
        let c0 = lat.cell(0);
        let (i0, j0, n) = (c0.i as i64, c0.j as i64, lat.ne as i64);
        // A strip across the window's first edge, from outside it to its middle.
        let strip = |g: &Global, l: u8| {
            let s = 1i64 << (l - level);
            cascade::window(g, win.face, l, (i0 - 8) * s, (j0 + n / 2) * s, ((n / 2 + 8) * s) as usize, 8)
        };
        let bare = [strip(&g, level), strip(&g, level + 2)];
        g.region = Some(Region::build(&g, win, level, 4));
        let with = [strip(&g, level), strip(&g, level + 2)];
        let reg = g.region.as_ref().unwrap();
        for (a, b) in bare.iter().zip(&with) {
            let s = 1i64 << (a.level - level);
            let mut changed = 0;
            for j in a.j0..a.j0 + a.h as i64 {
                for i in a.i0..a.i0 + a.w as i64 {
                    let same = a.at(i, j).0.to_bits() == b.at(i, j).0.to_bits();
                    // One root cell in from the edge (and all the way out) nothing has changed.
                    if i < (i0 + 8) * s {
                        assert!(same, "level {}: cell {i},{j} at the region's edge is not the cascade's", a.level);
                    }
                    // Below the region's level a change spreads as far as the cascade reads around
                    // a cell, a few cells.
                    if a.level == level {
                        assert!(same || reg.weight(&g, level, i, j) > 0.0, "ground changed where the weight is 0");
                    }
                    changed += !same as usize;
                }
            }
            assert!(changed > a.w * a.h / 8, "level {}: the region is not in the cascade", a.level);
        }
    }

    /// With a region the cascade is still a function of the cell alone, and each of the region's
    /// levels is the mean of the one below it.
    #[test]
    fn a_region_keeps_the_cascades_rules() {
        let (mut g, win, level) = planet();
        g.region = Some(Region::build(&g, win, level, 4));
        let reg = g.region.as_ref().unwrap();
        let fine = &reg.sheets[reg.sheets.len() - 1];
        let (ci, cj) = (2 * (fine.i0 + fine.ne as i64 / 2), 2 * (fine.j0 + fine.ne as i64 / 2));
        let a = cascade::window(&g, win.face, level + 1, ci - 20, cj - 20, 24, 24);
        let b = cascade::window(&g, win.face, level + 1, ci - 8, cj - 12, 30, 30);
        for j in cj - 12..cj + 4 {
            for i in ci - 8..ci + 4 {
                assert_eq!(a.at(i, j).0.to_bits(), b.at(i, j).0.to_bits());
            }
        }
        for w in reg.sheets.windows(2) {
            let (up, down) = (&w[0], &w[1]);
            for c in (0..up.ne * up.ne).filter(|&c| !up.elev[c].is_nan()) {
                let (i, j) = (c % up.ne, c / up.ne);
                let m: f32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .iter()
                    .map(|(x, y)| down.elev[(2 * j + y) * down.ne + 2 * i + x])
                    .sum();
                assert!((up.elev[c] - m * 0.25).abs() < 1e-2, "level {} is not the mean of the next", up.level);
            }
        }
    }

    /// A region read back from disk is the region that was written.
    #[test]
    fn a_region_reads_back_as_it_was_written() {
        let (g, win, level) = planet();
        let r = Region::build(&g, win, level, 4);
        let dir = std::env::temp_dir().join(format!("linger-region-test-{}", std::process::id()));
        let path = dir.join("region");
        r.save(g.seed, &path).unwrap();
        let back = Region::load(&g, win, level, &path).unwrap();
        assert_eq!(back.sheets.len(), r.sheets.len());
        for (a, b) in r.sheets.iter().zip(&back.sheets) {
            assert_eq!(arrays(a), arrays(b));
        }
        assert!(Region::load(&g, Window { i0: win.i0 + 1, ..win }, level, &path).is_err(), "another window's region");
        fs::remove_dir_all(&dir).unwrap();
    }
}

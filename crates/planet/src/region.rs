//! A region taken to full depth (M3): its own erosion solve, finer than the planet's, started from
//! the baked planet. The solve is the planet's own (`erode`), carried on from the bake's root
//! level by level: the same uplift, rain and erodibility, so the land it makes is the baked land
//! with the valleys the bake's cells were too coarse to hold.
//!
//! The region is a nest of windows about one centre, one for each level below the bake, every one
//! the same number of cells a side, so each is half as wide as the one above it (`relief region`
//! prints the sizes). A level's solve starts from the solve of the level above, inside it. So wherever a window's edge can be in view, the land
//! either side of it differs by one octave of detail and no more. (One window alone, at 38 m in
//! land the cascade had made from 1.2 km cells, showed from far up as a patch of sharper land.)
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
//! - No channel is as steep as CHANNEL_MAX, less than a wall, and the more ground it gathers the
//!   gentler it runs, so a gully is cut into its wall and a large one deeper than a small one.
//!
//! A window's outermost ring of cells is not solved. It is held at the ground of the level above
//! (subdivided smoothly), water leaves across it wherever the ground falls to it, and the rivers
//! that come in from upstream enter beside it with the discharge the cascade gives them there.
//!
//! Where a window meets the planet (`Sheet`): the cascade refines the level above everywhere, and
//! the cells a sheet holds are replaced by `cascade + w (solved - cascade)`. The weight w
//! (`Edge`) is 0 near the window's edge, where the ground is the cascade's own to the bit, and
//! rises smoothly to 1 over a tenth of the window along an outline that wanders: there is no line
//! where one becomes the other, and from orbit no square. It is 0 beside the sea too, so the
//! coast stays the cascade's. Every solve holds the means of the bake's cells (the promise).
//! Where a finer window lies inside a sheet, the sheet shows the means of the finer ground
//! (`Region::show`), so a level cannot contradict the one below it; the finer solve itself starts
//! from the sheet's own ground. Levels finer than the nest refine its last sheet as they refine
//! the bake anywhere.
//!
//! A region is kept on disk beside its planet's bake and mapped from there (`open`).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::alluvium;
use crate::cascade::{self, Grid};
use crate::channel::Crossing;
use crate::coarse::Buf;
use crate::cube;
use crate::det;
use crate::erode::{self, Lattice, Level, Work};
use crate::global::Global;
use crate::piedmont;
use crate::river;

/// The level a region is solved to: 10 m cells, which hold the gullies of a range front.
pub const LEVEL: u8 = 13;
/// Cells a side of the game's region at LEVEL, and so of every window of its nest: 39 km at 10 m.
pub const CELLS: usize = 4096;
/// Steps of the solve at each level, as the planet's fine levels.
const STEPS: usize = 6;
/// The catchment a channel begins at (m²): in a range, and in lowland (the planet's cell at its
/// default bake, 1.2 km). Less is hillside.
const AREA_RANGE: f64 = 1.0e4;
/// Below the level of 38 m cells a range's channels begin higher up, each level at this share of
/// the catchment of the one above: gullies on the walls that level left plane.
const GULLY_LEVEL: u8 = 11;
const GULLY_SHARE: f64 = 0.4;
/// How much more or less ground a gully needs from one patch of rock to the next, as a factor either
/// way, and the size of the widest patches (m): smooth faces stand beside walls cut to pieces. (With
/// one rock everywhere the smallest gullies were all one length and met in chevrons.)
const GULLY_VARY: f64 = 8.0;
const GULLY_PATCH_M: f64 = 1200.0;
const T_GULLY: u64 = 804;
/// A level starts from walls that are planes, and down a steep plane water runs side by side and
/// never gathers: each level combed its walls with gullies of one size. So a range's ground is laid
/// low before it is solved (`lay_low`): what stands above the channels that gather LOW_CELLS cells
/// keeps LOW_KEEP of its height over them, and is made uneven by LOW_UNEVEN of a cell's length over
/// LOW_WAVE cells and less. Water gathers on that as it does on young ground, and the solve stands
/// the walls up again around the valleys it finds.
const LOW_CELLS: f64 = 64.0;
const LOW_KEEP: f64 = 0.03;
const LOW_UNEVEN: f64 = 1.0;
const LOW_WAVE: f64 = 16.0;
const T_LOW: u64 = 803;
const AREA_LOW: f64 = 1.5e6;
/// The slope of a headwater cell of the planet's bake (the lift against the erodibility at
/// AREA_LOW) below which land is lowland, and above which it is range.
const LOW_SLOPE: f64 = 0.06;
const RANGE_SLOPE: f64 = 0.2;
/// The slope a channel nears at its head, where it is a debris chute. It eases off from there with
/// every bit of ground it gathers, S = 1 / (1 / CHANNEL_MAX + 1 / what the stream cuts), as chutes
/// do (Stock and Dietrich 2003). (Cut off at 0.55 instead, every gully under 5 ha ran equally
/// steep: large ones lay no lower than small ones, and a wall was a plane with a comb of them.)
const CHANNEL_MAX: f64 = 0.75;
/// The slope rock walls stand at, and how far it varies by place (a share, either way).
const ROCK_SLOPE: f64 = 0.8;
const ROCK_VARY: f64 = 0.3;
/// The widest scale of that variation as a frequency on the unit sphere: about 3 km.
const ROCK_FREQ: f64 = 2000.0;
/// Rounds of four sweeps the hillsides are settled by, and the rows of a band: bands are swept
/// side by side, each reading its neighbours as they stood before the sweep. The band is fixed,
/// so the ground does not depend on the machine's threads.
const HILL_ROUNDS: usize = 4;
const HILL_BAND: usize = 128;
/// The most rounds more, and the move of a cell (m) under which the ground counts as settled.
const HILL_MORE: usize = 40;
const HILL_SETTLED: f32 = 0.02;
const T_ROCK: u64 = 801;
/// The foot of a range: where its block rises by the first of these (`Block::rise`, the edge of
/// the floor) rock stands at FOOT_SLOPE of its slope, and at all of it from the second on. (At one
/// slope everywhere, every spur of a range ended in a wall on one smooth line, the edge of the
/// floor, and the range looked cut out and pasted on its basin.)
const FOOT_RISE: (f64, f64) = (0.07, 0.25);
const FOOT_SLOPE: f64 = 0.2;
/// The fill against a range's foot (`alluvium`): how much steeper than the floor's apron sediment
/// lies under a front, as a share; the power of the floor's supply that eases with out on the
/// floor; and the rise of the block (`Block::rise`) from which it eases into the range and at
/// which the fill ends.
const FILL_STEEPER: f64 = 1.0;
const FILL_POW: f64 = 4.0;
const FILL_RISE: (f64, f64) = (0.1, 0.5);

/// The blend (module comment), in 128ths of a window's side in from its outline: where it starts
/// and ends, and how far noise moves the outline either way. EDGE_OUT - EDGE_WANDER of them at
/// the window's edge are always the cascade's.
const EDGE_OUT: f64 = 8.0;
const EDGE_IN: f64 = 20.0;
const EDGE_WANDER: f64 = 6.0;
/// Waves of that wandering along a window's side.
const EDGE_WAVES: f64 = 4.0;
const T_EDGE: u64 = 802;
/// Root cells from the sea at which a sheet's ground starts to be the region's, and at which it
/// is all the region's.
const SHORE_OUT: f64 = 1.5;
const SHORE_IN: f64 = 4.5;
/// How far the bake's washes are sunk into its basin floors before the first level's solve (m).
const WASH_SUNK: f32 = 60.0;
/// The cascade is asked for in squares of this many cells.
const TILE: usize = 256;

/// A square window of one face, in cells of the planet's root level.
#[derive(Clone, Copy, Debug, PartialEq)]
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

    /// The window `k` times doubled about the same centre, no wider than its face and moved to
    /// lie inside it. It holds every window doubled less.
    pub fn grown(&self, g: &Global, k: u8) -> Window {
        let full = cube::cells_per_edge(g.coarse.root) as i64;
        let ne = ((self.ne as i64) << k).min(full);
        let fit = |x: i64| (x + self.ne as i64 / 2 - ne / 2).clamp(0, full - ne);
        Window { face: self.face, i0: fit(self.i0), j0: fit(self.j0), ne: ne as usize }
    }

    /// The window's lattice at `level`, the root or finer.
    pub fn lattice(&self, g: &Global, level: u8) -> Lattice {
        let s = level - g.coarse.root;
        Lattice::window(level, g.radius_m, self.face, self.i0 << s, self.j0 << s, self.ne << s)
    }
}

/// The quartic B-spline subdivision (the cascade's and the solve's) of window `pl` at one level
/// onto the cells of window `cl` at the next, which lies inside it.
fn subdivide(pl: &Lattice, hp: &[f32], cl: &Lattice, threads: usize) -> Vec<f32> {
    let (p0, c0) = (pl.cell(0), cl.cell(0));
    let mut h = vec![0.0f32; cl.n];
    erode::par_fill(&mut h, threads, |k| {
        let (f, i, j) = cl.split(k);
        let (gi, gj) = (c0.i as i64 + i as i64, c0.j as i64 + j as i64);
        let (pi, pj) = ((gi >> 1) - p0.i as i64, (gj >> 1) - p0.j as i64);
        let q = |odd: bool| {
            if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] }
        };
        let (wx, wy) = (q(gi & 1 == 1), q(gj & 1 == 1));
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

/// The cascade's own ground over a window at one level, and its drainage on the window's rim.
struct Own {
    elev: Vec<f32>,
    drain: Vec<u8>,
    river: Vec<u8>,
    q: Vec<f32>,
}

/// The cascade over `lat`, refined from the sheets `reg` already has.
fn cascade_over(g: &Global, reg: &Region, lat: &Lattice, threads: usize) -> Own {
    let n = lat.ne;
    let tile = TILE.min(n);
    let c0 = lat.cell(0);
    let (i0, j0) = (c0.i as i64, c0.j as i64);
    let tiles: Vec<(usize, usize)> = (0..n / tile).flat_map(|tj| (0..n / tile).map(move |ti| (ti, tj))).collect();
    let next = AtomicUsize::new(0);
    type Rim = Vec<(usize, u8, u8, f32)>;
    let done: Vec<(usize, usize, Vec<f32>, Rim)> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads.max(1))
            .map(|_| {
                sc.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(ti, tj)) = tiles.get(k) else { break };
                        let (a, b) = (i0 + (ti * tile) as i64, j0 + (tj * tile) as i64);
                        let gr = cascade::window_with(g, Some(reg), c0.face, lat.level, a, b, tile, tile);
                        let mut rim = Vec::new();
                        for y in 0..tile {
                            for x in 0..tile {
                                let c = (tj * tile + y) * n + ti * tile + x;
                                if on_rim(lat, c) {
                                    let k = y * tile + x;
                                    rim.push((c, gr.drain[k], gr.river[k], gr.q[k] as f32));
                                }
                            }
                        }
                        out.push((ti, tj, gr.elev.iter().map(|&e| e as f32).collect(), rim));
                    }
                    out
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let mut own =
        Own { elev: vec![f32::NAN; lat.n], drain: vec![0; lat.n], river: vec![0; lat.n], q: vec![0.0; lat.n] };
    for (ti, tj, elev, rim) in done {
        for y in 0..tile {
            let c = (tj * tile + y) * n + ti * tile;
            own.elev[c..c + tile].copy_from_slice(&elev[y * tile..(y + 1) * tile]);
        }
        for (c, d, r, q) in rim {
            (own.drain[c], own.river[c], own.q[c]) = (d, r, q);
        }
    }
    own
}

/// One implicit step on the ordered tree, receivers first, as the planet's, with the hillside
/// rule and the steepest channel (module comment). A hillside cell's height here is a stand-in:
/// `hillsides` sets it.
fn sweep(lv: &Level, h: &mut [f32], w: &mut Work, qmin: &[f32], chute: &[f32], threads: usize) {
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
            let lift = lv.lift[c] as f64;
            let most = chute[c] as f64;
            let f = kdt * (q[c].max(qmin[c]) as f64).powf(erode::M) / len + lift / (most * len);
            let hu = hc + lift;
            let new = ((hu + f * hr) / (1.0 + f)).min(hr + most * len).max(hr + erode::EPS);
            unsafe { hs.set(c, new as f32) };
        });
    }
}

/// How much of a range the land at a cell is, by how steep the bake's headwaters are there: 0 in
/// lowland, 1 in a range.
fn range_share(lv: &Level, kdt: f64, c: usize) -> f64 {
    let slope = lv.lift[c] as f64 / (kdt * (lv.cut_rain(c) * 1e-3 * AREA_LOW).powf(erode::M));
    let t = ((slope.ln() - LOW_SLOPE.ln()) / (RANGE_SLOPE.ln() - LOW_SLOPE.ln())).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Lays a range's ground low between the channels it already has (LOW_CELLS), and floods it again.
/// `steep` is how much of a wall a cell is, which counts as range on a basin's floor too.
fn lay_low(g: &Global, lv: &Level, h: &mut [f32], w: &mut Work, steep: &[f32], threads: usize) {
    let seed = g.seed;
    let lat = &lv.lat;
    erode::route(lv, h, w, seed, 8, false, threads);
    erode::order(lv, w, threads);
    erode::discharge(lv, w, true, threads);
    // The height of the channel each cell's water comes to, receivers first.
    let mut foot = h.to_vec();
    let fs = erode::Scattered::new(&mut foot);
    let Work { dir, q, order, layers, .. } = &*w;
    for l in (0..layers.len().saturating_sub(1)).rev() {
        erode::par_each(&order[layers[l]..layers[l + 1]], threads, |&c| {
            let c = c as usize;
            if (q[c] as f64) < lv.cut_rain(c) * 1e-3 * LOW_CELLS * lat.area(c) {
                // SAFETY: c is written by this call alone; its receiver lies in a finished layer.
                unsafe { fs.set(c, fs.get(lat.nbr(c, dir[c] as usize))) };
            }
        });
    }
    let kdt = erode::kdt(lat);
    let cell_m = lat.len(lat.n / 2 + lat.ne / 2, 0);
    let noise = det::FbmSphere::new(seed, T_LOW + 16 * lat.level as u64, g.radius_m / (LOW_WAVE * cell_m), 3);
    erode::par_update(h, threads, |c, v| {
        // A channel stays where it is.
        if !lv.land[c] || *v <= foot[c] {
            return;
        }
        let floor = lv.apron[c] as f64 / 255.0;
        let share = (range_share(lv, kdt, c) * (1.0 - floor)).max(steep[c] as f64);
        if share > 0.0 {
            let over = (*v - foot[c]) as f64;
            let low = LOW_KEEP * over + LOW_UNEVEN * cell_m * (1.0 + noise.at(lat.cell(c).dir()));
            *v = (foot[c] as f64 + over + share * (low - over)) as f32;
        }
    });
    erode::flood(lv, h, seed, 8, threads);
}

/// Stands the hillsides on the channels: every cell with less than its least discharge `qmin`
/// rises from its lower neighbours by `rise` across a cell, whichever way they lie (the eikonal
/// equation, slope = rise, by fast sweeping: Zhao 2005), and no channel stands higher above its
/// neighbours than a hillside would. The rim and the sea stay as they are. Bands of HILL_BAND
/// rows are swept side by side, each reading the rows beside it as they stood before the sweep.
fn hillsides(lv: &Level, h: &mut [f32], q: &[f32], qmin: &[f32], rise: &[f32], settle: bool, threads: usize) {
    let n = lv.lat.ne;
    erode::par_update(h, threads, |c, v| {
        if lv.land[c] && q[c] < qmin[c] {
            *v = f32::MAX;
        }
    });
    let bands = n.div_ceil(HILL_BAND);
    // For each band, the row above it and the row below it.
    let mut beside = vec![0f32; 2 * bands * n];
    let moved = AtomicBool::new(false);
    let pass = |h: &mut [f32], beside: &mut [f32], sweep: usize| {
        for b in 0..bands {
            let (j0, j1) = (b * HILL_BAND, ((b + 1) * HILL_BAND).min(n));
            if j0 > 0 {
                beside[2 * b * n..(2 * b + 1) * n].copy_from_slice(&h[(j0 - 1) * n..j0 * n]);
            }
            if j1 < n {
                beside[(2 * b + 1) * n..(2 * b + 2) * n].copy_from_slice(&h[j1 * n..(j1 + 1) * n]);
            }
        }
        let beside = &*beside;
        let work = Mutex::new(h.chunks_mut(HILL_BAND * n).enumerate());
        std::thread::scope(|sc| {
            for _ in 0..threads.clamp(1, bands) {
                sc.spawn(|| {
                    loop {
                        let Some((b, rows)) = work.lock().unwrap().next() else { break };
                        let (above, below) = (&beside[2 * b * n..(2 * b + 1) * n], &beside[(2 * b + 1) * n..]);
                        let m = rows.len() / n;
                        for jj in 0..m {
                            let lj = if sweep & 2 == 0 { jj } else { m - 1 - jj };
                            let j = b * HILL_BAND + lj;
                            if j == 0 || j + 1 == n {
                                continue;
                            }
                            for ii in 1..n - 1 {
                                let i = if sweep & 1 == 0 { ii } else { n - 1 - ii };
                                // Land cells are inside the rim, so their four neighbours are in
                                // the window.
                                if !lv.land[j * n + i] {
                                    continue;
                                }
                                let k = lj * n + i;
                                let up = if lj > 0 { rows[k - n] } else { above[i] };
                                let down = if lj + 1 < m { rows[k + n] } else { below[i] };
                                let (a, b) = (rows[k - 1].min(rows[k + 1]), up.min(down));
                                let (lo, hi, s) = (a.min(b), a.max(b), rise[j * n + i]);
                                let v = if hi - lo >= s {
                                    lo + s
                                } else {
                                    0.5 * (lo + hi + (2.0 * s * s - (hi - lo) * (hi - lo)).sqrt())
                                };
                                if v < rows[k] {
                                    if rows[k] - v > HILL_SETTLED {
                                        moved.store(true, Ordering::Relaxed);
                                    }
                                    rows[k] = v;
                                }
                            }
                        }
                    }
                });
            }
        });
    };
    for _ in 0..HILL_ROUNDS {
        for sweep in 0..4 {
            pass(h, &mut beside, sweep);
        }
    }
    // A hillside longer than the sweeps carried: more rounds until every cell stands, and on the
    // ground that is kept until none moves. (A band's cells hear of the next band's only between
    // sweeps: left unsettled, a basin's floor kept a ruler-straight step along every band.)
    for _ in 0..HILL_MORE {
        let unset = (0..lv.lat.n).any(|c| lv.land[c] && h[c] == f32::MAX);
        if !unset && !(settle && moved.swap(false, Ordering::Relaxed)) {
            break;
        }
        for sweep in 0..4 {
            pass(h, &mut beside, sweep);
        }
    }
}

/// Where a sheet's ground is the region's and where the cascade's (module comment).
struct Edge {
    win: Window,
    /// Root cells along a face's edge.
    full: f64,
    /// What moves the blend's outline.
    noise: det::FbmSphere,
    /// For each root cell of the window, how much of its ground may be the region's: 0 beside
    /// the sea, 1 away from it.
    shore: Buf<f32>,
    /// No sea in the window.
    dry: bool,
}

impl Edge {
    fn new(g: &Global, win: Window, level: u8, shore: Buf<f32>) -> Edge {
        let full = cube::cells_per_edge(g.coarse.root) as f64;
        // The window's side as an arc, and EDGE_WAVES waves of noise along it.
        let side = std::f64::consts::FRAC_PI_2 * win.ne as f64 / full;
        let noise = det::FbmSphere::new(g.seed, T_EDGE + level as u64 * 16, EDGE_WAVES / side, 3);
        let dry = shore.iter().all(|&s| s >= 1.0);
        Edge { win, full, noise, shore, dry }
    }

    /// The share of the region's ground at point (x, y) of the window, in root cells from its
    /// first corner: 0 outside an outline and beside the sea, 1 well inside. The outline is the
    /// window's square with its corners rounded, moved in and out by noise.
    fn weight(&self, x: f64, y: f64) -> f64 {
        let half = self.win.ne as f64 / 2.0;
        let (u, v) = ((x / half - 1.0).abs(), (y / half - 1.0).abs());
        // 128ths of the side in from a rounded square: at the middle of a side, from the side.
        let t = 64.0 * (1.0 - (u.powi(4) + v.powi(4)).powf(0.25));
        if t <= EDGE_OUT - EDGE_WANDER {
            return 0.0;
        }
        let mut w = 1.0;
        if t < EDGE_IN + EDGE_WANDER {
            let (fu, fv) =
                (-1.0 + (self.win.i0 as f64 + x) * 2.0 / self.full, -1.0 + (self.win.j0 as f64 + y) * 2.0 / self.full);
            let t = t + EDGE_WANDER * (2.0 * self.noise.at(cube::dir_of(self.win.face, fu, fv))).clamp(-1.0, 1.0);
            let s = ((t - EDGE_OUT) / (EDGE_IN - EDGE_OUT)).clamp(0.0, 1.0);
            w = s * s * (3.0 - 2.0 * s);
        }
        if w > 0.0 && !self.dry {
            // Between the centres of the root cells around the point.
            let n = self.win.ne;
            let (fx, fy) = ((x - 0.5).clamp(0.0, n as f64 - 1.0), (y - 0.5).clamp(0.0, n as f64 - 1.0));
            let (ix, iy) = ((fx as usize).min(n - 2), (fy as usize).min(n - 2));
            let (tx, ty) = (fx - ix as f64, fy - iy as f64);
            let s = |a: usize, b: usize| self.shore[b * n + a] as f64;
            let top = s(ix, iy) + (s(ix + 1, iy) - s(ix, iy)) * tx;
            let bot = s(ix, iy + 1) + (s(ix + 1, iy + 1) - s(ix, iy + 1)) * tx;
            w *= top + (bot - top) * ty;
        }
        w
    }
}

/// How much of each root cell's ground may be the region's, by its distance from the sea (root
/// cells; a diagonal step counts 1.4): none within SHORE_OUT, all from SHORE_IN.
fn shore(sea: &[bool], ne: usize) -> Vec<f32> {
    let far = (2 * ne) as f32;
    let mut d: Vec<f32> = sea.iter().map(|&s| if s { 0.0 } else { far }).collect();
    let diag = std::f32::consts::SQRT_2;
    let at = |d: &[f32], i: i64, j: i64| {
        if i < 0 || j < 0 || i >= ne as i64 || j >= ne as i64 { far } else { d[j as usize * ne + i as usize] }
    };
    for back in [false, true] {
        for jj in 0..ne as i64 {
            for ii in 0..ne as i64 {
                let (i, j, s) = if back { (ne as i64 - 1 - ii, ne as i64 - 1 - jj, 1) } else { (ii, jj, -1) };
                let v = (at(&d, i + s, j) + 1.0)
                    .min(at(&d, i, j + s) + 1.0)
                    .min(at(&d, i + s, j + s) + diag)
                    .min(at(&d, i - s, j + s) + diag);
                let k = j as usize * ne + i as usize;
                d[k] = d[k].min(v);
            }
        }
    }
    d.iter()
        .map(|&d| {
            let s = ((d as f64 - SHORE_OUT) / (SHORE_IN - SHORE_OUT)).clamp(0.0, 1.0);
            (s * s * (3.0 - 2.0 * s)) as f32
        })
        .collect()
}

/// One level of a region: its window's cells at that level, row by row.
pub struct Sheet {
    pub level: u8,
    /// The window, in root cells.
    pub win: Window,
    /// Face lattice point of the first cell, and cells a side.
    pub i0: i64,
    pub j0: i64,
    pub ne: usize,
    /// Elevation (m). NaN where the region does not hold the cell (the sea, and wherever the
    /// sheet's weight is 0: the window's edge, the shore): there the cascade's own values stand.
    pub elev: Buf<f32>,
    /// Drainage and river flags (`river`), and the discharge carried out (m³/yr).
    pub drain: Buf<u8>,
    pub river: Buf<u8>,
    pub q: Buf<f32>,
    /// Where the cell's channel leaves it: canonical position along the edge, then lean, a pair
    /// a cell.
    pub cross: Buf<f32>,
    /// What the level shows where the next level's window lies: the means of that level's ground
    /// as it shows it, over the middle `ne / 2` cells a side; NaN where the next level does not
    /// hold all four cells. Empty on the last level.
    pub mean: Buf<f32>,
    /// The first cell of `mean` in the sheet, and its cells a side.
    mean_at: (usize, usize, usize),
    edge: Edge,
}

impl Sheet {
    /// How much of the ground at cell (i, j) of `level` on the sheet's face is the sheet's: 0
    /// outside its window, near its edge and beside the sea, 1 in its middle.
    pub fn weight(&self, level: u8, i: i64, j: i64) -> f64 {
        // Cells of `level` along a root cell.
        let s = (self.ne / self.win.ne) as f64 * 2f64.powi(level as i32 - self.level as i32);
        self.edge.weight((i as f64 + 0.5) / s - self.win.i0 as f64, (j as f64 + 0.5) / s - self.win.j0 as f64)
    }
}

/// A solved region, ready for the cascade.
pub struct Region {
    /// The window of the finest level; the levels above have it doubled (`Window::grown`).
    pub win: Window,
    pub root: u8,
    /// The level it is solved to.
    pub level: u8,
    /// Levels root + 1 to `level`, as far as they are built.
    pub sheets: Vec<Sheet>,
    /// Seconds each level took to build; empty for a region read from disk.
    pub secs: Vec<f64>,
}

/// The raw ground of a level's solve over its window, before its means are set back to the
/// bake's: what the next level starts from.
struct Raw {
    lat: Lattice,
    h: Vec<f32>,
    /// The cells that are dry lake bed.
    bed: Vec<bool>,
}

impl Region {
    /// The sheet of `level`, if the region has one.
    pub fn sheet(&self, level: u8) -> Option<&Sheet> {
        level.checked_sub(self.root + 1).and_then(|k| self.sheets.get(k as usize))
    }

    /// At cell (i, j) of `level`, below the region's first level, on its face: how much of the
    /// cascade's own gullies and newest octave is in the ground before that level's sheet goes
    /// in, and how much of the octave of the level above after its sheet went in. The cascade's
    /// detail fades out as the region's ground fades in.
    pub fn shares(&self, level: u8, i: i64, j: i64) -> (f64, f64) {
        let pre = 1.0 - self.sheets[0].weight(level, i, j);
        let prev = match self.sheet(level - 1) {
            Some(s) if s.level > self.root + 1 && pre > 0.0 => pre * (1.0 - s.weight(level, i, j)),
            _ => pre,
        };
        (pre, prev)
    }

    /// Solves the region of `g` whose finest window is `win`, to `level`.
    pub fn build(g: &Global, win: Window, level: u8, threads: usize) -> Region {
        let root = g.coarse.root;
        assert!(level > root && level <= erode::MAX_LEVEL + 8);
        let mut reg = Region { win, root, level, sheets: Vec::new(), secs: Vec::new() };
        // The bake over the widest window, the sea at 0.
        let wide = win.grown(g, level - root - 1);
        let lat = wide.lattice(g, root);
        let flat = &g.coarse.levels[root as usize];
        // The bake's fans hide the V each wash ran in, and the solve's first step would send the
        // washes down them any way at all: the bake's own washes are sunk into its floors first.
        let tect = erode::Tectonics::new(g);
        let mut h = vec![0f32; lat.n];
        erode::par_fill(&mut h, threads, |c| {
            let cell = lat.cell(c);
            let k = cube::index(cell);
            let e = flat.elev[k].max(0.0);
            let n = (1u64 << root) as f64;
            let (x, y) = ((cell.i as f64 + 0.5) / n, (cell.j as f64 + 0.5) / n);
            // A wash is what cuts a channel into a floor.
            let wash = || {
                let rain = erode::smooth0(cell.face, x, y, &g.precipitation) * 1e-3;
                flat.q[k] as f64 >= rain * erode::APRON_AREA && tect.at(cell).2 >= 128
            };
            if e > 0.0 && wash() { (e - WASH_SUNK).max(e.min(erode::EPS as f32)) } else { e }
        });
        // The bake's dry lake beds: ground above the sea that drains nowhere.
        let bed = (0..lat.n)
            .map(|c| {
                let k = cube::index(lat.cell(c));
                flat.elev[k] >= 0.0 && !river::drains(flat.drain[k])
            })
            .collect();
        let mut above = Raw { lat, h, bed };
        for l in root + 1..=level {
            let t = std::time::Instant::now();
            let (sheet, raw) = solve_level(g, &reg, win.grown(g, level - l), l, &above, threads);
            reg.sheets.push(sheet);
            reg.secs.push(t.elapsed().as_secs_f64());
            above = raw;
        }
        // What each level shows where the next one lies, from the finest up.
        for k in (0..reg.sheets.len() - 1).rev() {
            let (up, down) = (&reg.sheets[k], &reg.sheets[k + 1]);
            // The next window's first cell in the cells of this sheet's level.
            let (oi, oj, m) = (down.i0 / 2 - up.i0, down.j0 / 2 - up.j0, down.ne / 2);
            let shown = |i: usize, j: usize| {
                let (di, dj, dm) = down.mean_at;
                let v = if i >= di && j >= dj && i < di + dm && j < dj + dm {
                    down.mean[(j - dj) * dm + i - di]
                } else {
                    f32::NAN
                };
                if v.is_nan() { down.elev[j * down.ne + i] } else { v }
            };
            let mut mean = vec![f32::NAN; m * m];
            erode::par_fill(&mut mean, threads, |a| {
                let (i, j) = (2 * (a % m), 2 * (a / m));
                (shown(i, j) + shown(i + 1, j) + shown(i, j + 1) + shown(i + 1, j + 1)) * 0.25
            });
            // The next window lies in the middle of this one, or is this one moved to a face's edge.
            assert!(oi >= 0 && oj >= 0 && (oi as usize + m) <= up.ne && (oj as usize + m) <= up.ne);
            reg.sheets[k].mean = Buf::Owned(mean);
            reg.sheets[k].mean_at = (oi as usize, oj as usize, m);
        }
        reg
    }

    /// Puts into `grid`, a window of the cascade at one of the region's levels that nothing is
    /// refined from, what that level shows where the next level lies: the means of its ground.
    pub fn show(&self, grid: &mut Grid) {
        let Some(sh) = self.sheet(grid.level).filter(|s| grid.face == self.win.face && !s.mean.is_empty()) else {
            return;
        };
        let (oi, oj, m) = sh.mean_at;
        let (fi, fj) = (sh.i0 + oi as i64, sh.j0 + oj as i64);
        let (a0, a1) = (grid.i0.max(fi), (grid.i0 + grid.w as i64).min(fi + m as i64));
        let (b0, b1) = (grid.j0.max(fj), (grid.j0 + grid.h as i64).min(fj + m as i64));
        for j in b0..b1 {
            for i in a0..a1 {
                let v = sh.mean[(j - fj) as usize * m + (i - fi) as usize];
                if !v.is_nan() {
                    let k = grid.index(i, j);
                    grid.elev[k] = v as f64;
                }
            }
        }
    }

    /// Puts the region's cells into `grid`, a window of the cascade's own values at one of the
    /// region's levels on any face.
    pub fn patch(&self, grid: &mut Grid) {
        let Some(sh) = self.sheet(grid.level).filter(|_| grid.face == self.win.face) else { return };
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
                let keep = 1.0 - sh.weight(grid.level, i, j);
                grid.oct[k] = grid.oct[k].map(|o| o * keep);
            }
        }
    }
}

/// Solves window `win` at level `l` from the raw ground of the level above, and blends it into
/// the cascade as `reg` has it so far. Returns the level's sheet and its own raw ground.
fn solve_level(g: &Global, reg: &Region, win: Window, l: u8, above: &Raw, threads: usize) -> (Sheet, Raw) {
    let (seed, root) = (g.seed, g.coarse.root);
    let lat = win.lattice(g, l);
    let n = lat.ne;
    let sh = (l - root) as usize;
    let side = 1usize << sh;
    let c0 = lat.cell(0);
    let (i0, j0) = (c0.i as i64, c0.j as i64);
    // The bake under the window: its sea, and its heights with the sea at 0.
    let rl = win.lattice(g, root);
    let flat = &g.coarse.levels[root as usize];
    let sea0: Vec<bool> = (0..rl.n).map(|a| flat.elev[cube::index(rl.cell(a))] < 0.0).collect();
    let baked: Vec<f32> = (0..rl.n).map(|a| flat.elev[cube::index(rl.cell(a))].max(0.0)).collect();
    // The bake's dry lake beds: ground that drains nowhere. They stay level, at the bake's
    // height, and the land around them is graded to them as the land by the sea is to the sea.
    // Their outlines grow rounder level by level (`erode::bed_under`).
    let bed0: Vec<bool> = (0..rl.n)
        .map(|a| {
            let k = cube::index(rl.cell(a));
            flat.elev[k] >= 0.0 && !river::drains(flat.drain[k])
        })
        .collect();
    let p0 = above.lat.cell(0);
    let mut bed_level = vec![f32::NAN; lat.n];
    erode::par_fill(&mut bed_level, threads, |c| {
        let (f, i, j) = lat.split(c);
        let (gi, gj) = (i0 + i as i64, j0 + j as i64);
        let (pi, pj) = ((gi >> 1) - p0.i as i64, (gj >> 1) - p0.j as i64);
        erode::bed_under((gi & 1 == 1, gj & 1 == 1), |di, dj| {
            let p = above.lat.at(f, pi + di, pj + dj);
            (above.bed[p], above.h[p])
        })
        .unwrap_or(f32::NAN)
    });
    let bed = |c: usize| !bed_level[c].is_nan();
    let edge = Edge::new(g, win, l, Buf::Owned(shore(&sea0, win.ne)));
    // The root cell a cell lies in.
    let anc = |c: usize| {
        let (_, i, j) = lat.split(c);
        (j >> sh) * win.ne + (i >> sh)
    };
    // The cascade's own ground, which shows through wherever the weight is under 1, and its
    // drainage on the rim: the cell a rim cell's water enters, if it enters the window.
    let own = cascade_over(g, reg, &lat, threads);
    let enters = |k: usize| {
        let d = own.drain[k];
        if !river::drains(d) {
            return None;
        }
        let r = lat.nbr(k, river::out_dir(d));
        (r != k && !on_rim(&lat, r)).then_some(r)
    };
    let mut inflow = vec![0f32; lat.n];
    for k in (0..lat.n).filter(|&k| on_rim(&lat, k)) {
        if let Some(r) = enters(k) {
            inflow[r] += own.q[k];
        }
    }
    let mut land = vec![false; lat.n];
    erode::par_fill(&mut land, threads, |c| !on_rim(&lat, c) && !sea0[anc(c)] && !bed(c));
    // Tectonics and rain as the planet's solve reads them, at the cell.
    let tect = erode::Tectonics::new(g);
    let scale = (1u64 << l) as f64;
    let mut all = vec![(0f32, 0f32, 0u8); lat.n];
    erode::par_fill(&mut all, threads, |c| tect.at(lat.cell(c)));
    let base: Vec<f32> = all.iter().map(|b| b.0).collect();
    let lift: Vec<f32> = all.iter().map(|b| b.1).collect();
    let apron: Vec<u8> = all.iter().map(|b| b.2).collect();
    drop(all);
    let mut rain = vec![0f32; lat.n];
    erode::par_fill(&mut rain, threads, |c| {
        let cell = lat.cell(c);
        erode::smooth0(cell.face, (cell.i as f64 + 0.5) / scale, (cell.j as f64 + 0.5) / scale, &g.precipitation) as f32
    });
    // The start: the level above, subdivided; the sea at 0. The rim stays as it starts.
    let mut h = subdivide(&above.lat, &above.h, &lat, threads);
    // How steep the ground is on the levels that cut gullies: 0 to 1, and 0 on every level above.
    let mut steep = vec![0f32; lat.n];
    if l > GULLY_LEVEL {
        erode::par_fill(&mut steep, threads, |c| {
            if !land[c] {
                return 0.0;
            }
            let k = |d: usize| h[lat.nbr(c, d)] as f64;
            let slope = (k(0) - k(1)).hypot(k(2) - k(3)) / (2.0 * lat.len(c, 0));
            ((slope - 0.25) / 0.2).clamp(0.0, 1.0) as f32
        });
    }
    erode::par_update(&mut h, threads, |c, v| {
        if sea0[anc(c)] {
            *v = 0.0;
        } else if bed(c) {
            *v = bed_level[c];
        } else if land[c] {
            *v = v.max(erode::EPS as f32);
        }
    });
    let lv = Level { lat, land, base, lift, apron, rain, inflow };
    erode::flood(&lv, &mut h, seed, 8, threads);
    let land_n = lv.land.iter().filter(|&&x| x).count();
    let mut w = Work::new(lat.n, land_n);
    lay_low(g, &lv, &mut h, &mut w, &steep, threads);
    // The least discharge a cell is cut with (m³/yr), its rain over the least catchment, and the
    // rise of a hillside across one cell (m): the slope of a channel of the least catchment, no
    // steeper than the rock there stands.
    let rock = det::FbmSphere::new(seed, T_ROCK, ROCK_FREQ, 4);
    let kdt = erode::kdt(&lat);
    let head = AREA_RANGE * GULLY_SHARE.powi(l.saturating_sub(GULLY_LEVEL) as i32);
    let patch = det::FbmSphere::new(seed, T_GULLY, g.radius_m / GULLY_PATCH_M, 3);
    let mut hill = vec![(0f32, 0f32, 0f32, 0f32); lat.n];
    erode::par_fill(&mut hill, threads, |c| {
        if !lv.land[c] {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let rain = lv.cut_rain(c) * 1e-3;
        let lift = lv.lift[c] as f64;
        let t = range_share(&lv, kdt, c);
        let head = head * GULLY_VARY.powf((2.5 * patch.at(lat.cell(c).dir())).clamp(-1.0, 1.0));
        // A basin's floor is cut only by the washes the planet's solve cut it with. Ground that its
        // block makes less than half floor is rock: the low edge of a range, which rises little and
        // is cut by gullies as the range is, so its spurs run down to the floor as foothills.
        // (Counted as floor by its share, it was a smooth ramp 300 m wide round every range, and
        // the range's rock ended along its top on one clean line.)
        let dir = lat.cell(c).dir();
        let b = g.blocks.at(dir, lv.rain[c] as f64, g.radius_m);
        let floor = if b.floor >= 0.5 { lv.apron_q(c) } else { 0.0 };
        let qmin = (rain * (AREA_LOW.ln() + t * (head.ln() - AREA_LOW.ln())).exp()).max(floor);
        // But a range's front, where range turns to floor, is a wall however much of it counts as
        // floor: left to the floor's rule it was one smooth plane, the very face seen from the site.
        let qmin = (qmin.ln() + steep[c] as f64 * ((rain * head).ln() - qmin.ln())).exp();
        let stands = ROCK_SLOPE * (1.0 + ROCK_VARY * (2.0 * rock.at(dir)).clamp(-1.0, 1.0));
        // Toward the foot of a range the rock stands less and less steeply, and its gullies run
        // less steeply with it, so a spur comes down to the floor as a nose with the range's
        // relief on it in small, and the fill laps onto it: far up the canyons, a little way up
        // the spurs. Where the block rises fast from its foot the taper is narrow: a steep front.
        // (With the walls alone eased, the gullies were as steep as the walls and cut nothing:
        // the foot of every range was a smooth ramp.)
        let foot = ((b.rise - FOOT_RISE.0) / (FOOT_RISE.1 - FOOT_RISE.0)).clamp(0.0, 1.0);
        let foot = 1.0 - b.strength * (1.0 - FOOT_SLOPE) * (1.0 - foot);
        let stands = stands * foot;
        let s = (lift / (kdt * qmin.powf(erode::M))).min(stands);
        // What sediment lies at here, heaped against the range from its basin.
        let inward = ((b.rise - FILL_RISE.0) / (FILL_RISE.1 - FILL_RISE.0)).clamp(0.0, 1.0);
        let belt = b.strength * b.supply.powf(FILL_POW);
        let lies = if belt > 0.01 {
            erode::apron_slope(&lat, lv.cut_rain(c), b.supply)
                * (1.0 + FILL_STEEPER * belt)
                * (1.0 - inward * inward * (3.0 - 2.0 * inward))
        } else {
            0.0
        };
        (qmin as f32, (s * 0.5 * (lat.len(c, 0) + lat.len(c, 2))) as f32, (CHANNEL_MAX * foot) as f32, lies as f32)
    });
    let qmin: Vec<f32> = hill.iter().map(|x| x.0).collect();
    let rise: Vec<f32> = hill.iter().map(|x| x.1).collect();
    let chute: Vec<f32> = hill.iter().map(|x| x.2).collect();
    let mut lies: Vec<f32> = hill.iter().map(|x| x.3).collect();
    drop(hill);
    for step in 0..STEPS {
        erode::route(&lv, &h, &mut w, seed, 8, false, threads);
        let left = erode::order(&lv, &mut w, threads);
        debug_assert_eq!(left, 0, "level {l}: land outside the tree");
        erode::discharge(&lv, &mut w, true, threads);
        sweep(&lv, &mut h, &mut w, &qmin, &chute, threads);
        hillsides(&lv, &mut h, &w.q, &qmin, &rise, step + 1 == STEPS, threads);
    }
    drop((qmin, rise, chute, steep));
    let raw = Raw { lat, h: h.clone(), bed: (0..lat.n).map(bed).collect() };
    // The fill against the foot of a range lies on the solved ground and is no part of it: the
    // next level's solve starts without it and lays its own.
    // A floor's washes are what its apron stands on, and the fill with it: they stay as they are.
    // (Filled as the rest, a wash rose along its whole length at the fill's slope, a hundred km
    // of it through a narrow basin, and stood a km over its own bed.)
    erode::par_update(&mut lies, threads, |c, v| {
        if w.q[c] as f64 >= lv.cut_rain(c) * 1e-3 * erode::APRON_AREA {
            *v = 0.0;
        }
    });
    let covered = alluvium::fill(&lv, &mut h, &lies);
    if std::env::var_os("LINGER_FILL_LOG").is_some() {
        let mut deep: Vec<f32> = (0..lat.n).filter(|&c| covered[c]).map(|c| h[c] - raw.h[c]).collect();
        deep.sort_by(f32::total_cmp);
        let at = |f: f64| deep.get(((deep.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
        let most = lies.iter().cloned().fold(0.0, f32::max);
        eprintln!(
            "level {l}: fill covers {:.1}% of the window, deep p50 {:.1} p90 {:.1} p99 {:.1} max {:.1} m; steepest it lies {most:.3}",
            100.0 * deep.len() as f64 / lat.n as f64,
            at(0.5),
            at(0.9),
            at(0.99),
            at(1.0)
        );
    }
    let laid = piedmont::Laid::alluvium(&lv, covered);
    drop(lies);
    // Hillsides stand on the channels, so the land is higher than the bake, whose cells are
    // channels: by 280 m at the median in a high range at 38 m cells. The rise of each of the
    // bake's cells, subdivided smoothly, comes out again. The ground keeps its shape and its
    // means over the bake's cells stay near the bake (the promise). The next level starts from
    // the ground as it stood before this.
    // Beside a dry lake bed the ground stays as the solve graded it to the bed: the bake's cell
    // there is a point of that grade, not its mean, and taking the difference out left a step
    // around the bed.
    let calm = shore(&bed0, win.ne);
    let mut drift = vec![0f32; rl.n];
    erode::par_fill(&mut drift, threads, |a| {
        if sea0[a] || calm[a] <= 0.0 {
            return 0.0;
        }
        let (ai, aj) = (a % win.ne, a / win.ne);
        let mut m = 0.0f64;
        for j in aj * side..(aj + 1) * side {
            for i in ai * side..(ai + 1) * side {
                m += h[j * n + i] as f64;
            }
        }
        (m / (side * side) as f64 - baked[a] as f64) as f32 * calm[a]
    });
    let mut dl = rl;
    for k in root + 1..=l {
        let next = win.lattice(g, k);
        drift = subdivide(&dl, &drift, &next, threads);
        dl = next;
    }
    erode::par_update(&mut h, threads, |c, v| {
        if lv.land[c] {
            *v = (*v - drift[c]).max(erode::EPS as f32);
        }
    });
    drop(drift);
    erode::flood(&lv, &mut h, seed, 8, threads);
    erode::route(&lv, &h, &mut w, seed, 8, false, threads);
    // The washes, where the water runs over the ground as it now lies.
    erode::order(&lv, &mut w, threads);
    erode::discharge(&lv, &mut w, true, threads);
    piedmont::washes(&lv, &mut h, &w, &laid, threads);
    drop(laid);
    erode::handoff(&lv, &mut h, &mut w, seed, threads);
    let left = erode::order(&lv, &mut w, threads);
    assert_eq!(left, 0, "land outside the drainage tree");
    erode::discharge(&lv, &mut w, false, threads);
    let Work { dir, mut q, .. } = w;
    erode::par_update(&mut q, threads, |c, v| {
        if !lv.land[c] {
            *v = 0.0;
        }
    });
    let land = &lv.land;
    // --- The sheet ---
    let mut elev = vec![f32::NAN; lat.n];
    erode::par_fill(&mut elev, threads, |c| {
        // The region holds its land and the dry lake beds inside its rim.
        if !land[c] && (on_rim(&lat, c) || !bed(c)) {
            return f32::NAN;
        }
        let s = side as f64;
        let w = edge.weight(((c % n) as f64 + 0.5) / s, ((c / n) as f64 + 0.5) / s) as f32;
        if w <= 0.0 {
            f32::NAN
        } else if w >= 1.0 {
            h[c]
        } else {
            own.elev[c] + w * (h[c] - own.elev[c])
        }
    });
    drop(h);
    let recv = |c: usize| lat.nbr(c, dir[c] as usize);
    let is_river = |c: usize| land[c] && q[c] as f64 >= river::RIVER_MIN_DISCHARGE;
    let mut flags = vec![(0u8, 0u8); lat.n];
    erode::par_fill(&mut flags, threads, |c| {
        if !land[c] {
            return (0, 0);
        }
        let (mut din, mut rin) = (0u8, 0u8);
        for (d, &k) in lat.nbr8(c)[..4].iter().enumerate() {
            if land[k] && recv(k) == c {
                din |= 1 << d;
                rin |= (is_river(k) as u8) << d;
            } else if on_rim(&lat, k) && enters(k) == Some(c) {
                din |= 1 << d;
                rin |= (river::is_river(own.river[k]) as u8) << d;
            }
        }
        let out = dir[c] as usize;
        (river::drain_flags(out, din), if is_river(c) { river::flags(out, rin) } else { 0 })
    });
    let drain: Vec<u8> = flags.iter().map(|f| f.0).collect();
    let rflags: Vec<u8> = flags.iter().map(|f| f.1).collect();
    drop(flags);
    // Crossings as the cascade places them at its root, from the region's own tree.
    let full = cube::cells_per_edge(l) as usize;
    let local = |k: usize| {
        let cell = cube::cell_at(l, k);
        let (i, j) = (cell.i as i64 - i0, cell.j as i64 - j0);
        (cell.face == win.face && i >= 0 && j >= 0 && i < n as i64 && j < n as i64).then(|| j as usize * n + i as usize)
    };
    let dense = |c: usize| (win.face as usize * full + (j0 as usize + c / n)) * full + i0 as usize + c % n;
    let nbr = |k: usize| cube::neighbours4(cube::cell_at(l, k)).map(cube::index);
    let dr = |k: usize| local(k).map_or(0, |c| drain[c]);
    let rv = |k: usize| local(k).map_or(0, |c| rflags[c]);
    let qq = |k: usize| local(k).map_or(0.0, |c| q[c] as f64);
    let mut cross = vec![[0f32; 2]; lat.n];
    erode::par_fill(&mut cross, threads, |c| {
        if !land[c] {
            return [0.0; 2];
        }
        let x = river::crossing_at(seed, l, dense(c), &nbr, &dr, &rv, &qq);
        [x.s as f32, x.lean as f32]
    });
    let sheet = Sheet {
        level: l,
        win,
        i0,
        j0,
        ne: n,
        elev: Buf::Owned(elev),
        drain: Buf::Owned(drain),
        river: Buf::Owned(rflags),
        q: Buf::Owned(q),
        cross: Buf::Owned(cross.into_iter().flatten().collect()),
        mean: Buf::default(),
        mean_at: (0, 0, 0),
        edge,
    };
    (sheet, raw)
}

// --- On disk ---

const MAGIC: &[u8; 16] = b"linger region 02";
const FINGERPRINT: &str = env!("LINGER_REGION_FINGERPRINT");
/// Arrays start on page boundaries, so a mapped f32 array is aligned.
const ALIGN: usize = 4096;
/// Arrays of a sheet, in file order: elevation, drainage, rivers, discharge, crossings, shore,
/// means.
const ARRAYS: usize = 7;
/// Regions kept on disk (about 1.6 GB each).
const KEEP: usize = 2;

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: an f32 is four bytes with no padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn arrays(s: &Sheet) -> [&[u8]; ARRAYS] {
    [bytes(&s.elev), &s.drain, &s.river, bytes(&s.q), bytes(&s.cross), bytes(&s.edge.shore), bytes(&s.mean)]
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

    /// Maps the region of `g` whose finest window is `win`, solved to `level`, from `path`.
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
            let w = win.grown(g, level - l);
            let lat = w.lattice(g, l);
            let c0 = lat.cell(0);
            // The next level's window, in this level's cells: where the means lie.
            let (mi, mj, m) = if l < level {
                let c1 = win.grown(g, level - l - 1).lattice(g, l + 1).cell(0);
                ((c1.i / 2 - c0.i) as usize, (c1.j / 2 - c0.j) as usize, lat.ne / 2)
            } else {
                (0, 0, 0)
            };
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
                win: w,
                i0: c0.i as i64,
                j0: c0.j as i64,
                ne: lat.ne,
                elev: f32s(0, lat.n)?,
                drain: u8s(1)?,
                river: u8s(2)?,
                q: f32s(3, lat.n)?,
                cross: f32s(4, 2 * lat.n)?,
                mean: f32s(6, m * m)?,
                mean_at: (mi, mj, m),
                edge: Edge::new(g, w, l, f32s(5, w.ne * w.ne)?),
            });
        }
        Ok(Region { win, root, level, sheets, secs: Vec::new() })
    }
}

/// The region of `g` whose finest window is `win`, solved to `level`: from disk if this build
/// solved it before; otherwise solved now, which takes some seconds, and kept beside the planet's
/// bakes.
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

/// The game's region of `g`: CELLS cells a side at LEVEL around the site.
pub fn open_site(g: &Global, threads: usize) -> Region {
    let level = LEVEL.max(g.coarse.root + 1);
    let ne = (CELLS >> (level - g.coarse.root)).max(8);
    open(g, Window::around(g, crate::site::choose(g).dir, ne), level, threads)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small planet with a region of three levels around its site, 256 cells a side.
    fn planet() -> (Global, Window, u8) {
        let g = Global::generate_at(5, 2);
        let win = Window::around(&g, crate::site::choose(&g).dir, 32);
        let level = g.coarse.root + 3;
        (g, win, level)
    }

    /// The cells of sheet `l` of the region along a strip from outside its window to its middle.
    fn strip(g: &Global, reg: Option<&Region>, win: Window, l: u8, level: u8) -> Grid {
        let lat = win.lattice(g, l);
        let c0 = lat.cell(0);
        let (i0, j0, n) = (c0.i as i64, c0.j as i64, lat.ne as i64);
        let s = 1i64 << (level - l);
        cascade::window_with(g, reg, win.face, level, (i0 - 8) * s, (j0 + n / 2) * s, ((n / 2 + 8) * s) as usize, 8)
    }

    /// M3: every window of the nest agrees with the land around it. Near a window's edge, and
    /// outside it, the ground is the cascade's own to the bit (as refined from the sheets above),
    /// and it changes only where the sheet's weight is over 0, which rises smoothly: there is
    /// nowhere for a step. Inside, the window's ground is in the cascade, at its level and below.
    #[test]
    fn a_region_meets_the_cascade_without_a_step() {
        let (g, win, level) = planet();
        let root = g.coarse.root;
        let full = Region::build(&g, win, level, 4);
        for l in root + 1..=level {
            // The region as it was before sheet `l` went in, and with it.
            let cut = |n: u8| Region {
                win,
                root,
                level,
                secs: Vec::new(),
                sheets: full.sheets.iter().take(n as usize).map(|s| copy(&g, s)).collect(),
            };
            let (before, with) = (cut(l - root - 1), cut(l - root));
            let w = win.grown(&g, level - l);
            let lat = w.lattice(&g, l);
            let first = lat.cell(0).i as i64;
            let sheet = with.sheet(l).unwrap();
            // Cells of the strip the sheet holds.
            let mut whole = 0;
            for fine in [l, l + 2] {
                let (a, b) = (strip(&g, Some(&before), w, l, fine), strip(&g, Some(&with), w, l, fine));
                let mut changed = 0;
                for j in a.j0..a.j0 + a.h as i64 {
                    for i in a.i0..a.i0 + a.w as i64 {
                        let same = a.at(i, j).0.to_bits() == b.at(i, j).0.to_bits();
                        if fine == l {
                            // A 128th of the window in from the edge (and all the way out)
                            // nothing has changed.
                            assert!(same || i >= first + lat.ne as i64 / 128, "level {l}: cell {i},{j} at the edge");
                            let wt = sheet.weight(l, i, j);
                            assert!(same || wt > 0.0, "level {l}: {i},{j} changed where the weight is 0");
                            let (x, y) = (i - sheet.i0, j - sheet.j0);
                            if x >= 0 && !sheet.elev[y as usize * sheet.ne + x as usize].is_nan() {
                                assert!(!same, "level {l}: {i},{j} is not the sheet's");
                                whole += 1;
                            }
                        }
                        changed += !same as usize;
                    }
                }
                assert!(changed >= whole, "level {l} at {fine}: the sheet is not in the cascade");
            }
            // Some of the finest window's strip is land away from the sea.
            assert!(l < level || whole >= 64, "level {l}: {whole} cells of the strip are the sheet's");
        }
    }

    /// A sheet with its arrays copied.
    fn copy(g: &Global, s: &Sheet) -> Sheet {
        Sheet {
            level: s.level,
            win: s.win,
            i0: s.i0,
            j0: s.j0,
            ne: s.ne,
            elev: Buf::Owned(s.elev.to_vec()),
            drain: Buf::Owned(s.drain.to_vec()),
            river: Buf::Owned(s.river.to_vec()),
            q: Buf::Owned(s.q.to_vec()),
            cross: Buf::Owned(s.cross.to_vec()),
            mean: Buf::default(),
            mean_at: (0, 0, 0),
            edge: Edge::new(g, s.win, s.level, Buf::Owned(s.edge.shore.to_vec())),
        }
    }

    /// With a region the cascade is still a function of the cell alone, and each level of the
    /// nest shows the means of the level below it wherever that level holds the ground.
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
        // Where a level holds four cells of a cell above it, that cell shows their mean.
        for (up, down) in reg.sheets.iter().zip(&reg.sheets[1..]) {
            let (pi, pj) = (down.i0 / 2 + down.ne as i64 / 8, down.j0 / 2 + down.ne as i64 / 8);
            let side = down.ne / 4;
            let parent = cascade::window(&g, win.face, up.level, pi, pj, side, side);
            let child = cascade::window(&g, win.face, down.level, 2 * pi, 2 * pj, 2 * side, 2 * side);
            let mut held = 0;
            for j in pj..pj + side as i64 {
                for i in pi..pi + side as i64 {
                    let kids = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| (2 * i + x, 2 * j + y));
                    if kids
                        .iter()
                        .any(|&(x, y)| down.elev[(y - down.j0) as usize * down.ne + (x - down.i0) as usize].is_nan())
                    {
                        continue;
                    }
                    let m = kids.iter().map(|&(x, y)| child.at(x, y).0).sum::<f64>() * 0.25;
                    assert!((parent.at(i, j).0 - m).abs() < 1e-2, "level {} is not the mean of the next", up.level);
                    held += 1;
                }
            }
            assert!(held > 0, "level {}: the next level holds none of its middle", up.level);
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
            assert_eq!((a.win, a.i0, a.j0, a.ne, a.mean_at), (b.win, b.i0, b.j0, b.ne, b.mean_at));
        }
        assert!(Region::load(&g, Window { i0: win.i0 + 1, ..win }, level, &path).is_err(), "another window's region");
        fs::remove_dir_all(&dir).unwrap();
    }
}

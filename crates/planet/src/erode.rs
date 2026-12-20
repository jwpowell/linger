//! One erosion solve at level 3 (about 9.8 km cells) defines the coarse ground (decision 0034,
//! M2.5 rung 2): tectonics lifts the base, rivers cut it down, and the steady state of the two is
//! the planet's valley network, solved once over the whole cube so it agrees with itself
//! everywhere.
//!
//! Stream power dh/dt = U - K Q^m S with n = 1, by the implicit O(n) scheme of Braun and Willett
//! (2013), coarse to fine over levels 0 to 3. Water routes over eight neighbours, the receiver
//! drawn among the lower ones with odds in proportion to slope (four neighbours or steepest
//! descent draw the lattice). One priority flood per level, then every cell is held at least
//! EPS above its receiver, so the surface stays drained. At the end the tree is handed to four
//! neighbours, the links the cascade carries across cell edges (decision 0025).
//!
//! Pure function of the seed (I1). Threads run only per-cell maps whose result does not depend on
//! how cells are split among them; the flood, stack, discharge and sweeps run on one thread in a
//! fixed order (P4).

use std::time::Instant;

use crate::cube;
use crate::det;
use crate::global::{self, Global};

/// The level the solve ends at: the root of the cascade (decision 0034).
pub const LEVEL: u8 = 3;
/// Area exponent m (n = 1): concavity m/n, 0.4 to 0.6 in real channels.
const M: f64 = 0.45;
/// Least height of a land cell above its receiver (m).
pub const EPS: f64 = 0.01;
/// Least base a land cell is lifted from (m): lowland still rises a little.
const BMIN: f64 = 30.0;
/// Least rain (mm/yr) in the discharge: without it dry ranges stood 12 to 17 km high.
const RAIN_MIN: f64 = 300.0;
/// Fixed steps at levels 0 to 3.
const STEPS: [usize; 4] = [20, 16, 10, 6];
/// A headwater cell at the face centre under 1 m/yr of rain relaxes by this many response times
/// a step, so trunks reach steady state every step.
const F1: f64 = 3.0;
/// The rise a step gives a cell, as a share of its base: with F1, the one constant that sets
/// heights (land mean about 800 m on seeds 1, 7 and 77).
const GAIN: f64 = 0.55;
/// Below sea level and connected to at least this many level-3 cells is ocean (the level-0 rule).
const OCEAN_CELLS: usize = global::MIN_OCEAN_CELLS << (2 * LEVEL);
const T_FLOOD: u64 = 701;
const T_ROUTE: u64 = 702;

/// Eight neighbours: the four edges (+u, -u, +v, -v, as `cube::neighbours4`), then the corners.
pub const D8: [(i64, i64); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];
const NONE: u32 = u32::MAX;

/// The solved level-3 ground.
pub struct Eroded {
    /// Cells per face edge.
    pub ne: usize,
    /// Land (not ocean); small bodies below sea level are land that drains.
    pub land: Vec<bool>,
    /// Height (m): solved on land, always above 0 and above the receiver; the base at sea.
    pub h: Vec<f64>,
    /// Receiver over the four edge neighbours (index), NONE at sea.
    pub recv: Vec<u32>,
    /// Which edge neighbour the receiver is (0 to 3, as `cube::neighbours4`).
    pub dir: Vec<u8>,
    /// Discharge (m³/yr): the real rain times area, summed downstream; 0 at sea. (The solve cuts
    /// with rain floored at RAIN_MIN, so deserts still erode; what flows is the real rain, or a
    /// desert's channels would carry several times their water: the stripe of the dry belt in
    /// playtest-13.)
    pub q: Vec<f64>,
    /// The base the solve lifted (m).
    pub base: Vec<f32>,
    /// Rain (mm/yr), floored at RAIN_MIN on land.
    pub rain: Vec<f32>,
    /// What the solve did, for the tools.
    pub log: Log,
}

#[derive(Default, Debug, Clone)]
pub struct Log {
    pub levels: Vec<LevelLog>,
    /// Land cells lowered by the hand-off to four neighbours, their mean lowering (m), cells with no
    /// lower edge neighbour after it (flooded again), and its time (ms).
    pub handoff: (usize, f64, usize, f64),
    pub total_ms: f64,
}

#[derive(Default, Debug, Clone)]
pub struct LevelLog {
    pub level: u8,
    pub land: usize,
    pub raised: usize,
    /// Share of land cells whose receiver changed, and mean relative height change, per step.
    pub steps: Vec<(f64, f64)>,
    /// Inputs, subdivision, flood, steps (ms).
    pub ms: [f64; 4],
}

/// One level of the solve: lattice, geometry and inputs.
pub struct Level {
    pub level: u8,
    pub ne: usize,
    pub n: usize,
    pub nbr: Vec<[u32; 8]>,
    /// Centre distance to each of the eight neighbours (m), the same on every face.
    pub len8: Vec<[f32; 8]>,
    /// Cell area (m²), the same on every face.
    pub area: Vec<f32>,
    pub land: Vec<bool>,
    pub base: Vec<f32>,
    pub rain: Vec<f32>,
    /// Rain before the floor (mm/yr), at the finest level only.
    pub wet: Vec<f32>,
}

/// `out[k] = f(k)` on `threads` threads. Each value depends only on k, so the split cannot
/// change the result (P4).
pub fn par_fill<T: Send, F: Fn(usize) -> T + Sync>(out: &mut [T], threads: usize, f: F) {
    let n = out.len();
    let ch = n.div_ceil(threads.max(1)).max(1);
    if threads <= 1 {
        for (k, v) in out.iter_mut().enumerate() {
            *v = f(k);
        }
        return;
    }
    std::thread::scope(|s| {
        for (ci, chunk) in out.chunks_mut(ch).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (o, v) in chunk.iter_mut().enumerate() {
                    *v = f(ci * ch + o);
                }
            });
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

impl Level {
    /// Lattice and geometry of `level`, inputs empty.
    fn lattice(level: u8, radius: f64, threads: usize) -> Level {
        let ne = cube::cells_per_edge(level) as usize;
        let n = 6 * ne * ne;
        let mut nbr = vec![[0u32; 8]; n];
        par_fill(&mut nbr, threads, |k| {
            let c = cube::cell_at(level, k);
            D8.map(|(di, dj)| cube::index(cube::wrap(c.face, level, c.i as i64 + di, c.j as i64 + dj)) as u32)
        });
        let d = 2.0 / ne as f64;
        let mut len8 = vec![[0f32; 8]; ne * ne];
        par_fill(&mut len8, threads, |k| {
            let (i, j) = ((k % ne) as f64, (k / ne) as f64);
            let at = |a: f64, b: f64| cube::dir_of(0, -1.0 + (a + 0.5) * d, -1.0 + (b + 0.5) * d);
            let p = at(i, j);
            D8.map(|(di, dj)| {
                let e = det::sub(p, at(i + di as f64, j + dj as f64));
                (det::dot(e, e).sqrt() * radius) as f32
            })
        });
        let mut area = vec![0f32; ne * ne];
        par_fill(&mut area, threads, |k| {
            let (u, v) = (-1.0 + ((k % ne) as f64 + 0.5) * d, -1.0 + ((k / ne) as f64 + 0.5) * d);
            let s = 1.0 + u * u + v * v;
            (radius * radius * d * d / (s * s.sqrt())) as f32
        });
        Level { level, ne, n, nbr, len8, area, land: Vec::new(), base: Vec::new(), rain: Vec::new(), wet: Vec::new() }
    }

    /// The edge (four-neighbour) table, as `cube::neighbours4`.
    pub fn nbr4(&self) -> Vec<[u32; 4]> {
        self.nbr.iter().map(|a| [a[0], a[1], a[2], a[3]]).collect()
    }
}

/// Level-3 inputs: base from the smooth level-0 crust and uplift plus the relief noise at the
/// cell's own direction (no level-0 routing in it, which drew straight ridges 1,000 km long),
/// rain by the same spline, ocean by the level-0 rule.
fn inputs(g: &Global, lv: &mut Level, threads: usize) {
    let noise = global::relief_noise(g.seed);
    let s = (1u64 << lv.level) as f64;
    let mut base = vec![0f64; lv.n];
    let mut rain = vec![0f32; lv.n];
    let level = lv.level;
    par_fill(&mut base, threads, |k| {
        let c = cube::cell_at(level, k);
        let (x, y) = ((c.i as f64 + 0.5) / s, (c.j as f64 + 0.5) / s);
        smooth0(c.face, x, y, &g.base_smooth) + global::RELIEF_NOISE_M * noise.at(c.dir())
    });
    par_fill(&mut rain, threads, |k| {
        let c = cube::cell_at(level, k);
        let (x, y) = ((c.i as f64 + 0.5) / s, (c.j as f64 + 0.5) / s);
        smooth0(c.face, x, y, &g.precipitation) as f32
    });
    let ocean = global::ocean_bodies(&base, &lv.nbr4(), OCEAN_CELLS);
    lv.land = ocean.iter().map(|&o| !o).collect();
    lv.wet = rain.clone();
    for k in 0..lv.n {
        if lv.land[k] {
            rain[k] = rain[k].max(RAIN_MIN as f32);
        }
    }
    lv.base = base.iter().map(|&b| b as f32).collect();
    lv.rain = rain;
}

/// A coarser level's inputs from the finer one: land if any child is; base and rain the means
/// over land children (over all children at sea).
fn coarsen(fine: &Level, lv: &mut Level, threads: usize) {
    let (ne, nf) = (lv.ne, fine.ne);
    let mut out = vec![(false, 0f32, 0f32); lv.n];
    par_fill(&mut out, threads, |k| {
        let (f, r) = (k / (ne * ne), k % (ne * ne));
        let (i, j) = (r % ne, r / ne);
        let kids = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| f * nf * nf + (2 * j + b) * nf + 2 * i + a);
        let land = kids.iter().any(|&c| fine.land[c]);
        let pick: Vec<usize> = kids.iter().copied().filter(|&c| fine.land[c] == land).collect();
        let m = |v: &[f32]| pick.iter().map(|&c| v[c] as f64).sum::<f64>() / pick.len() as f64;
        (land, m(&fine.base) as f32, m(&fine.rain) as f32)
    });
    lv.land = out.iter().map(|o| o.0).collect();
    lv.base = out.iter().map(|o| o.1).collect();
    lv.rain = out.iter().map(|o| o.2).collect();
}

fn key(e: f64) -> u64 {
    let b = e.to_bits();
    if b >> 63 == 1 { !b } else { b | (1 << 63) }
}

/// Priority flood over land from the coast over the first `nn` neighbours: every land cell ends
/// at least about EPS above the cell it was reached from. Returns cells raised.
fn flood(lv: &Level, h: &mut [f64], seed: u64, nn: usize) -> usize {
    use std::cmp::Reverse;
    let mut done: Vec<bool> = lv.land.iter().map(|&l| !l).collect();
    let mut heap = std::collections::BinaryHeap::new();
    for c in 0..lv.n {
        if !lv.land[c] && lv.nbr[c][..nn].iter().any(|&k| lv.land[k as usize]) {
            heap.push(Reverse((key(0.0), c as u32)));
        }
    }
    let mut raised = 0;
    while let Some(Reverse((_, c))) = heap.pop() {
        let hc = if lv.land[c as usize] { h[c as usize] } else { 0.0 };
        for &k in &lv.nbr[c as usize][..nn] {
            let k = k as usize;
            if done[k] {
                continue;
            }
            done[k] = true;
            let up = EPS * (0.5 + det::unit(det::hash(seed, T_FLOOD, lv.level as i64, k as i64, 0, 0)));
            if h[k] < hc + up {
                h[k] = hc + up;
                raised += 1;
            }
            heap.push(Reverse((key(h[k]), k as u32)));
        }
    }
    raised
}

/// The tree and its scratch space.
struct Work {
    recv: Vec<u32>,
    dir: Vec<u8>,
    len: Vec<f32>,
    q: Vec<f64>,
    stack: Vec<u32>,
    off: Vec<u32>,
    don: Vec<u32>,
    cnt: Vec<u32>,
    out: Vec<(u32, f32, u8)>,
}

impl Work {
    fn new(n: usize) -> Work {
        Work {
            recv: vec![NONE; n],
            dir: vec![0; n],
            len: vec![0.0; n],
            q: vec![0.0; n],
            stack: Vec::with_capacity(n),
            off: vec![0; n + 1],
            don: vec![0; n],
            cnt: vec![0; n],
            out: vec![(NONE, 0.0, 0); n],
        }
    }
}

/// Receivers among the first `nn` neighbours: drawn among the lower ones with odds in proportion
/// to slope by a fixed hash of seed, level and cell (`steepest`: the steepest). Returns the
/// number of land cells whose receiver changed.
fn route(lv: &Level, h: &[f64], w: &mut Work, seed: u64, nn: usize, steepest: bool, threads: usize) -> usize {
    let nf = lv.ne * lv.ne;
    par_fill(&mut w.out, threads, |c| {
        if !lv.land[c] {
            return (NONE, 0.0, 0);
        }
        let hb = |k: u32| if lv.land[k as usize] { h[k as usize] } else { 0.0 };
        let nb = lv.nbr[c];
        let ls = lv.len8[c % nf];
        let mut sl = [0.0f64; 8];
        for d in 0..nn {
            sl[d] = ((h[c] - hb(nb[d])) / ls[d] as f64).max(0.0);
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
            let mut r = det::unit(det::hash(seed, T_ROUTE, lv.level as i64, c as i64, 0, 0)) * total;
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
        (nb[pick], ls[pick], pick as u8)
    });
    let mut changed = 0usize;
    for c in 0..lv.n {
        let o = w.out[c];
        changed += (lv.land[c] && w.recv[c] != o.0) as usize;
        (w.recv[c], w.len[c], w.dir[c]) = o;
    }
    changed
}

/// Donor lists, the stack (receivers before donors), discharge, and `sweeps` implicit sweeps on
/// the tree as it is. Returns the mean relative height change of the last sweep.
fn sweep(lv: &Level, h: &mut [f64], w: &mut Work, sweeps: usize) -> f64 {
    let n = lv.n;
    let nf = lv.ne * lv.ne;
    let inner = |c: usize, w: &Work| lv.land[c] && lv.land[w.recv[c] as usize];
    w.cnt.fill(0);
    for c in 0..n {
        if inner(c, w) {
            w.cnt[w.recv[c] as usize] += 1;
        }
    }
    w.off[0] = 0;
    for c in 0..n {
        w.off[c + 1] = w.off[c] + w.cnt[c];
    }
    w.cnt.fill(0);
    for c in 0..n {
        if inner(c, w) {
            let r = w.recv[c] as usize;
            w.don[(w.off[r] + w.cnt[r]) as usize] = c as u32;
            w.cnt[r] += 1;
        }
    }
    w.stack.clear();
    let mut st: Vec<u32> = Vec::new();
    for b in 0..n {
        if lv.land[b] && !lv.land[w.recv[b] as usize] {
            st.push(b as u32);
            while let Some(c) = st.pop() {
                w.stack.push(c);
                let c = c as usize;
                for i in w.off[c]..w.off[c + 1] {
                    st.push(w.don[i as usize]);
                }
            }
        }
    }
    for c in 0..n {
        w.q[c] = if lv.land[c] { lv.rain[c] as f64 * 1e-3 * lv.area[c % nf] as f64 } else { 0.0 };
    }
    for &c in w.stack.iter().rev() {
        let r = w.recv[c as usize] as usize;
        if lv.land[r] {
            w.q[r] += w.q[c as usize];
        }
    }
    // The reference cell: the face centre under 1 m/yr relaxes by F1 a step.
    let mid = (lv.ne / 2) * lv.ne + lv.ne / 2;
    let kappa = F1 * lv.len8[mid][0] as f64 / (lv.area[mid] as f64).powf(M);
    let g0 = GAIN;
    let mut moved = 0.0;
    for _ in 0..sweeps {
        moved = 0.0;
        for &c in &w.stack {
            let c = c as usize;
            let r = w.recv[c] as usize;
            let hr = if lv.land[r] { h[r] } else { 0.0 };
            let f = kappa * w.q[c].powf(M) / w.len[c] as f64;
            let hu = h[c] + g0 * (lv.base[c] as f64).max(BMIN);
            let new = ((hu + f * hr) / (1.0 + f)).max(hr + EPS);
            moved += (new - h[c]).abs() / new.max(1.0);
            h[c] = new;
        }
    }
    moved / w.stack.len().max(1) as f64
}

/// The child level's start: the quadratic B-spline subdivision of the parent (the cascade's),
/// sea read as 0, land at least EPS.
fn prolong(parent: &Level, hp: &[f64], child: &Level, threads: usize) -> Vec<f64> {
    let mut h = vec![0.0; child.n];
    par_fill(&mut h, threads, |k| {
        if !child.land[k] {
            return 0.0;
        }
        let c = cube::cell_at(child.level, k);
        let (pi, pj) = ((c.i >> 1) as i64, (c.j >> 1) as i64);
        let q = |odd: bool| {
            if odd { [1.0 / 16.0, 10.0 / 16.0, 5.0 / 16.0] } else { [5.0 / 16.0, 10.0 / 16.0, 1.0 / 16.0] }
        };
        let (wx, wy) = (q(c.i & 1 == 1), q(c.j & 1 == 1));
        let mut v = 0.0;
        for (dj, wj) in wy.iter().enumerate() {
            for (di, wi) in wx.iter().enumerate() {
                let p = cube::index(cube::wrap(c.face, parent.level, pi + di as i64 - 1, pj + dj as i64 - 1));
                v += wi * wj * if parent.land[p] { hp[p] } else { 0.0 };
            }
        }
        v.max(EPS)
    });
    h
}

/// The whole solve: levels 0 to LEVEL, then the hand-off to four neighbours.
pub fn solve(g: &Global, threads: usize) -> Eroded {
    let t_all = Instant::now();
    let seed = g.seed;
    // Inputs at the finest level, then up.
    let t0 = Instant::now();
    let mut lvs: Vec<Level> = (0..=LEVEL).map(|l| Level::lattice(l, g.radius_m, threads)).collect();
    inputs(g, &mut lvs[LEVEL as usize], threads);
    for l in (0..LEVEL as usize).rev() {
        let (a, b) = lvs.split_at_mut(l + 1);
        coarsen(&b[0], &mut a[l], threads);
    }
    let t_inputs = t0.elapsed().as_secs_f64() * 1e3;
    let mut log = Log::default();
    let mut h: Vec<f64> = Vec::new();
    let mut w = Work::new(0);
    for l in 0..=LEVEL as usize {
        let lv = &lvs[l];
        let mut ll = LevelLog { level: l as u8, ..Default::default() };
        let t0 = Instant::now();
        h = if l == 0 {
            (0..lv.n).map(|c| if lv.land[c] { (lv.base[c] as f64).max(1.0) } else { 0.0 }).collect()
        } else {
            prolong(&lvs[l - 1], &h, lv, threads)
        };
        ll.ms[1] = t0.elapsed().as_secs_f64() * 1e3;
        let t0 = Instant::now();
        ll.raised = flood(lv, &mut h, seed, 8);
        ll.ms[2] = t0.elapsed().as_secs_f64() * 1e3;
        ll.land = lv.land.iter().filter(|&&x| x).count();
        let t0 = Instant::now();
        w = Work::new(lv.n);
        for _ in 0..STEPS[l] {
            let ch = route(lv, &h, &mut w, seed, 8, false, threads);
            let mv = sweep(lv, &mut h, &mut w, 1);
            ll.steps.push((ch as f64 / ll.land.max(1) as f64, mv));
        }
        ll.ms[3] = t0.elapsed().as_secs_f64() * 1e3;
        log.levels.push(ll);
    }
    log.levels[0].ms[0] = t_inputs;
    let lv = &lvs[LEVEL as usize];
    // Hand-off to the four-neighbour tree the cascade carries (decision 0025). Only where a cell
    // has no lower edge neighbour, the lower side cell of its diagonal link drops to the mean of
    // the cell and its receiver; that side cell is an edge neighbour of both, so both then drain
    // along edges. Carving every diagonal link, and solving again on the edge tree, wrote the
    // staircase of each link into the ground as streaks along the lattice (0034, step 1).
    let t0 = Instant::now();
    let land_n = lv.land.iter().filter(|&&x| x).count();
    let (mut carved, mut lowered) = (0usize, 0.0f64);
    let hb = |h: &[f64], k: u32| if lv.land[k as usize] { h[k as usize] } else { 0.0 };
    for i in 0..w.stack.len() {
        let c = w.stack[i] as usize;
        let nb = lv.nbr[c];
        if w.dir[c] < 4 || nb[..4].iter().any(|&k| hb(&h, k) < h[c]) {
            continue;
        }
        let (s1, s2) = match w.dir[c] {
            4 => (nb[0], nb[2]),
            5 => (nb[1], nb[2]),
            6 => (nb[0], nb[3]),
            _ => (nb[1], nb[3]),
        };
        let s = if (hb(&h, s1), s1) <= (hb(&h, s2), s2) { s1 } else { s2 } as usize;
        let mid = 0.5 * (h[c] + hb(&h, w.recv[c]));
        carved += 1;
        lowered += h[s] - mid;
        h[s] = mid;
    }
    route(lv, &h, &mut w, seed, 4, true, threads);
    let stuck = (0..lv.n).filter(|&c| lv.land[c] && h[c] <= hb(&h, w.recv[c])).count();
    if stuck > 0 {
        flood(lv, &mut h, seed, 4);
        route(lv, &h, &mut w, seed, 4, true, threads);
    }
    // The stack and discharge on the edge tree; heights stay.
    sweep(lv, &mut h, &mut w, 0);
    log.handoff = (carved, lowered / land_n.max(1) as f64, stuck, t0.elapsed().as_secs_f64() * 1e3);
    // What flows: the real rain, summed down the same tree.
    let nf = lv.ne * lv.ne;
    let mut q: Vec<f64> =
        (0..lv.n).map(|c| if lv.land[c] { lv.wet[c] as f64 * 1e-3 * lv.area[c % nf] as f64 } else { 0.0 }).collect();
    for &c in w.stack.iter().rev() {
        let r = w.recv[c as usize] as usize;
        if lv.land[r] {
            q[r] += q[c as usize];
        }
    }
    let mut recv = w.recv;
    for c in 0..lv.n {
        if !lv.land[c] {
            recv[c] = NONE;
            q[c] = 0.0;
            h[c] = lv.base[c] as f64;
        }
    }
    log.total_ms = t_all.elapsed().as_secs_f64() * 1e3;
    let lv = lvs.pop().unwrap();
    Eroded { ne: lv.ne, land: lv.land, h, recv, dir: w.dir, q, base: lv.base, rain: lv.rain, log }
}

/// The level-3 lattice and geometry alone (for tools reading an `Eroded`).
pub fn lattice(radius: f64, threads: usize) -> Level {
    Level::lattice(LEVEL, radius, threads)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every land cell stands above its receiver, its receiver is an edge neighbour, and the
    /// result does not depend on the number of threads (P4).
    #[test]
    fn solved_ground_drains_and_threads_do_not_decide() {
        let g = Global::generate(7);
        let a = solve(&g, 1);
        let b = solve(&g, 8);
        assert!(a.h.iter().zip(&b.h).all(|(x, y)| x.to_bits() == y.to_bits()));
        assert_eq!(a.recv, b.recv);
        let lv = lattice(g.radius_m, 8);
        for c in 0..lv.n {
            if !a.land[c] {
                continue;
            }
            let r = a.recv[c] as usize;
            assert!(lv.nbr[c][..4].contains(&(r as u32)), "receiver not an edge neighbour at {c}");
            let hr = if a.land[r] { a.h[r] } else { 0.0 };
            assert!(a.h[c] > hr, "cell {c} at {} not above its receiver at {hr}", a.h[c]);
        }
    }
}

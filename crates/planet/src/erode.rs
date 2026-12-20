//! Uplift against river erosion on one window of the regional level (decision 0026): the relief
//! of levels 1 to 6 comes from the balance real ranges strike, tectonics lifting rock and rivers
//! cutting it, instead of isotropic noise.
//!
//! A window is the 3x3 block of level-0 cells around one cell, at level 6 (64 cells a side per
//! level-0 cell, about 1.2 km), 192 x 192. Its inputs are only global-pass values of level-0 cells
//! and the seed, so the result is a pure function of the seed whatever order it is asked for (I1).
//! The solver is the implicit O(n) stream-power scheme of Braun and Willett (2013) with n = 1, run
//! a fixed number of steps in a fixed order, f64 on one thread (P4).
//!
//! Step 1 of 0026: the window alone, edges held at the smooth level-0 elevation. Step 2 ties the
//! edges to the carried drainage network and feeds the result to the cascade.

use crate::cube;
use crate::det::{self, dot, scale, sub};
use crate::global::Global;

/// Level the window is solved at.
pub const LEVEL: u8 = 6;
/// Window side in cells: the cell and one ring of level-0 neighbours.
pub const SIDE: usize = 3 << LEVEL;

const T_FOLD: u64 = 601;
const T_FOLD_WARP: u64 = 602;
const T_FOLD_STRIKE: u64 = 603;
const T_JITTER: u64 = 604;
/// Roughness of the starting surface (m): without it a smooth start drains in parallel lines
/// along the lattice axes; with it the network branches.
const JITTER_M: f64 = 40.0;

#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Erodibility K in dh/dt = U - K (Q/q0)^m S, with Q discharge as rain-weighted area (m²).
    pub k: f64,
    /// Area exponent m (n = 1): concavity m/n, 0.4 to 0.6 in real channels.
    pub m: f64,
    /// Uplift rate per metre of global-pass convergence uplift (1/yr): 5000 m gives 5 mm/yr.
    pub u_per_m: f64,
    /// Fold-and-thrust structure: uplift varies by this fraction across the push.
    pub fold: f64,
    /// Steepest slope hillslopes hold at this spacing (mass wasting), rise over run.
    pub smax: f64,
    pub dt: f64,
    pub steps: u32,
}

impl Default for Params {
    fn default() -> Self {
        Params { k: 5.0e-5, m: 0.45, u_per_m: 1.0e-6, fold: 0.6, smax: 0.7, dt: 1.0e5, steps: 120 }
    }
}

pub struct Window {
    pub face: u8,
    /// Level-6 lattice coordinates of the window's first cell.
    pub i0: i64,
    pub j0: i64,
    /// Cell spacing at the window centre (m).
    pub dx: f64,
    pub elev: Vec<f64>,
    /// Smooth level-0 elevation the solve starts from and holds at the edges.
    pub base: Vec<f64>,
    /// Uplift rate (m/yr).
    pub uplift: Vec<f64>,
    /// Discharge as rain-weighted drainage area (m²) of the last step.
    pub area: Vec<f64>,
}

/// Level-0 values around a point, bilinear between cell centres. `x`, `y` in level-0 lattice
/// units of `face` (cell centres at integer + 0.5); returns the four cells and weights.
fn corners(face: u8, x: f64, y: f64) -> [(usize, f64); 4] {
    let (fx, fy) = (x - 0.5, y - 0.5);
    let (qx, qy) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - qx, fy - qy);
    let (qi, qj) = (qx as i64, qy as i64);
    let k = |di: i64, dj: i64| cube::index(cube::wrap(face, 0, qi + di, qj + dj));
    [(k(0, 0), (1.0 - tx) * (1.0 - ty)), (k(1, 0), tx * (1.0 - ty)), (k(0, 1), (1.0 - tx) * ty), (k(1, 1), tx * ty)]
}

/// A level-0 field at a point as a uniform cubic B-spline over the 4 x 4 nearest cell centres:
/// smooth to the second derivative, so a field that drives erosion leaves no straight lineaments
/// along level-0 cell rows, which bilinear weights do (0026 step 2). `x`, `y` as in `corners`.
fn smooth0(face: u8, x: f64, y: f64, f: &dyn Fn(usize) -> f64) -> f64 {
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
            v += wi * wj * f(c);
        }
    }
    v
}

/// Direction of steepest uplift increase at a level-0 cell (a tangent vector, metres of uplift
/// per radian), from its four neighbours: the push across a convergent boundary.
fn uplift_gradient(g: &Global, c: usize) -> [f64; 3] {
    let mut v = [0.0; 3];
    for &k in &g.nbr[c] {
        let d = sub(g.dir[k as usize], g.dir[c]);
        let l2 = dot(d, d);
        let s = (g.uplift[k as usize] - g.uplift[c]) / l2;
        v = [v[0] + d[0] * s, v[1] + d[1] * s, v[2] + d[2] * s];
    }
    scale(v, 0.5)
}

/// Uplift rate (m/yr) at direction `p`, with fold-and-thrust ridges running across the push.
/// Each of the four nearest level-0 cells sets a wave train across its own push direction, with
/// a hashed wavelength and phase; the trains are blended as phasors, so where neighbours disagree
/// the ridges fade out instead of breaking (after the gullies in `cascade`). Depends only on the
/// seed and `p`, so neighbouring windows agree.
fn uplift_at(g: &Global, pr: &Params, cs: &[(usize, f64); 4], u0: f64, p: [f64; 3]) -> f64 {
    let seed = g.seed;
    let r = g.radius_m;
    let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
    for &(c, w) in cs {
        let grad = uplift_gradient(g, c);
        let gl = dot(grad, grad).sqrt();
        if gl <= 0.0 {
            continue;
        }
        let n = scale(grad, 1.0 / gl);
        // Push strength: 2000 m of uplift change across a level-0 cell (0.0123 rad) is a full fold.
        let strength = (gl * 0.0123 / 2000.0).min(1.0);
        let lambda = 6000.0 + 10000.0 * det::unit(det::hash(seed, T_FOLD, c as i64, 0, 0, 0));
        let phase0 = det::unit(det::hash(seed, T_FOLD, c as i64, 1, 0, 0));
        let warp = 0.6 * det::fbm3(seed, T_FOLD_WARP, scale(p, r / 25_000.0), 1.0, 2);
        let t = dot(sub(p, g.dir[c]), n) * r / lambda + phase0 + warp;
        re += w * strength * det::cos_turn(t);
        im += w * strength * det::sin_turn(t);
        wsum += w;
    }
    if wsum <= 0.0 {
        return u0 * pr.u_per_m;
    }
    // Ridges end along strike: a slow modulation of the fold amplitude.
    let strike = 0.5 + 0.5 * det::fbm3(seed, T_FOLD_STRIKE, scale(p, r / 60_000.0), 1.0, 2);
    let m = (re * re + im * im).sqrt() / wsum;
    let wave = if m > 1e-12 { re / (m * wsum) } else { 0.0 };
    u0 * pr.u_per_m * (1.0 + pr.fold * m * strike * wave).max(0.0)
}

/// Order-preserving key for f64 heights in a heap.
fn key(e: f64) -> u64 {
    let b = e.to_bits();
    if b >> 63 == 1 { !b } else { b | (1 << 63) }
}

const D8: [(i64, i64); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];

/// Solve the window around level-0 cell `c` at level 6, from the smooth level-0 surface.
pub fn solve(g: &Global, c: usize, pr: &Params) -> Window {
    let cell = cube::cell_at(0, c);
    solve_at(g, pr, cell.face, 0, cell.i as i64, cell.j as i64, LEVEL, pr.steps, false, &|face, i, j| {
        let s = (1i64 << LEVEL) as f64;
        corners(face, (i as f64 + 0.5) / s, (j as f64 + 0.5) / s).iter().map(|&(q, w)| w * g.elevation[q]).sum()
    })
}

/// Solve the window of parent cell (`pi`, `pj`) at `parent` level and its ring of neighbours, at
/// level `parent + k` (3 * 2^k cells a side). `init(face, i, j)` gives the starting height of a
/// cell at the solve level (face-frame lattice coordinates); the window's edge and the sea stay
/// at it. With `cut` the surface never rises above its start: uplift holds the range up against
/// the finer rivers, which only cut (stage B of 0026 step 2), so overlapping windows can be
/// combined by `combine_min`.
#[allow(clippy::too_many_arguments)]
pub fn solve_at(
    g: &Global,
    pr: &Params,
    face: u8,
    parent: u8,
    pi: i64,
    pj: i64,
    k: u8,
    steps: u32,
    cut: bool,
    init: &dyn Fn(u8, i64, i64) -> f64,
) -> Window {
    let level = parent + k;
    let per = 1i64 << k;
    let side = 3 * per as usize;
    let (i0, j0) = ((pi - 1) * per, (pj - 1) * per);
    let n = side * side;
    let dir = |i: i64, j: i64| cube::wrap(face, level, i, j).dir();
    let mid = (i0 + side as i64 / 2, j0 + side as i64 / 2);
    let dx = dot(dir(mid.0, mid.1), dir(mid.0 + 1, mid.1)).clamp(-1.0, 1.0).acos() * g.radius_m;
    let cell_area = dx * dx;
    let l0 = (1i64 << level) as f64;

    let mut base = vec![0.0; n];
    let mut uplift = vec![0.0; n];
    let mut rain = vec![0.0; n];
    for jj in 0..side {
        for ii in 0..side {
            let (i, j) = (i0 + ii as i64, j0 + jj as i64);
            let cs = corners(face, (i as f64 + 0.5) / l0, (j as f64 + 0.5) / l0);
            let q = jj * side + ii;
            base[q] = init(face, i, j);
            let (x, y) = ((i as f64 + 0.5) / l0, (j as f64 + 0.5) / l0);
            rain[q] = smooth0(face, x, y, &|c| g.precipitation[c]) / 1000.0;
            let u0 = smooth0(face, x, y, &|c| g.uplift[c].max(0.0));
            uplift[q] = uplift_at(g, pr, &cs, u0, dir(i, j));
        }
    }
    // Fixed cells: the sea, and outlets on the window's edge. A window that builds (stage A)
    // drains out of its whole edge. A cut-only window (stage B) drains only where the start's
    // valleys leave it, the edge cells lower than both neighbours along the edge ring (and the
    // lowest edge cell, so there is always one); its other edge cells are cut like any other,
    // so a window's own edge does not shape its valleys (0026 point 4).
    let ring: Vec<usize> = (0..side - 1)
        .chain((0..side - 1).map(|t| (t * side) + side - 1))
        .chain((0..side - 1).map(|t| (side - 1) * side + side - 1 - t))
        .chain((0..side - 1).map(|t| (side - 1 - t) * side))
        .collect();
    let mut fixed: Vec<bool> = base.iter().map(|&b| b < 0.0).collect();
    if cut {
        let rl = ring.len();
        let low = |a: usize, b: usize| (base[a], a) < (base[b], b);
        let mut lowest = ring[0];
        for (t, &q) in ring.iter().enumerate() {
            if low(q, lowest) {
                lowest = q;
            }
            if low(q, ring[(t + 1) % rl]) && low(q, ring[(t + rl - 1) % rl]) {
                fixed[q] = true;
            }
        }
        fixed[lowest] = true;
    } else {
        for &q in &ring {
            fixed[q] = true;
        }
    }
    let mut h: Vec<f64> = (0..n)
        .map(|q| {
            let (i, j) = (i0 + (q % side) as i64, j0 + (q / side) as i64);
            let c = cube::wrap(face, level, i, j);
            let r = det::unit(det::hash(g.seed, T_JITTER, c.face as i64, c.level as i64, c.i as i64, c.j as i64));
            if fixed[q] { base[q] } else { base[q] + JITTER_M * r }
        })
        .collect();
    let cap = if cut { Some(&base[..]) } else { None };
    let area = run(&mut h, side, dx, cell_area, &fixed, &uplift, &rain, cap, pr, steps);
    Window { face, i0, j0, dx, elev: h, base, uplift, area }
}

/// `steps` steps of uplift and implicit stream power on a side x side grid; returns the last
/// step's discharge.
#[allow(clippy::too_many_arguments)]
fn run(
    h: &mut [f64],
    side: usize,
    dx: f64,
    cell_area: f64,
    fixed: &[bool],
    uplift: &[f64],
    rain: &[f64],
    cap: Option<&[f64]>,
    pr: &Params,
    steps: u32,
) -> Vec<f64> {
    let n = side * side;
    let mut recv = vec![usize::MAX; n];
    let mut stack = Vec::with_capacity(n);
    let mut area = vec![0.0; n];
    let mut done = vec![false; n];
    let mut heap = std::collections::BinaryHeap::new();
    let dd = dx * std::f64::consts::SQRT_2;
    let lens = [dx, dx, dx, dx, dd, dd, dd, dd];
    let mut lens_of = vec![dx; n];
    for _ in 0..steps {
        // Fill closed hollows (sediment settles in lakes) by priority flood from the fixed cells.
        // Cells are reached in rising order, so `stack` lists every receiver before its donors.
        done.fill(false);
        stack.clear();
        recv.fill(usize::MAX);
        for k in 0..n {
            if fixed[k] {
                done[k] = true;
                heap.push(std::cmp::Reverse((key(h[k]), k)));
            }
        }
        while let Some(std::cmp::Reverse((_, c))) = heap.pop() {
            stack.push(c);
            let (ci, cj) = ((c % side) as i64, (c / side) as i64);
            for &(di, dj) in &D8 {
                let (ni, nj) = (ci + di, cj + dj);
                if ni < 0 || nj < 0 || ni >= side as i64 || nj >= side as i64 {
                    continue;
                }
                let k = nj as usize * side + ni as usize;
                if done[k] {
                    continue;
                }
                done[k] = true;
                h[k] = h[k].max(h[c] + 1e-3);
                heap.push(std::cmp::Reverse((key(h[k]), k)));
            }
        }
        // Steepest descent among lower neighbours (every non-fixed cell has one after the fill).
        for &c in &stack {
            if fixed[c] {
                continue;
            }
            let (ci, cj) = ((c % side) as i64, (c / side) as i64);
            let mut best = (0.0, usize::MAX, 0usize);
            for (d, &(di, dj)) in D8.iter().enumerate() {
                let (ni, nj) = (ci + di, cj + dj);
                if ni < 0 || nj < 0 || ni >= side as i64 || nj >= side as i64 {
                    continue;
                }
                let k = nj as usize * side + ni as usize;
                let s = (h[c] - h[k]) / lens[d];
                if s > best.0 {
                    best = (s, k, d);
                }
            }
            recv[c] = best.1;
            lens_of[c] = lens[best.2];
        }
        // Rain-weighted area, donors first.
        for k in 0..n {
            area[k] = rain[k] * cell_area;
        }
        for &c in stack.iter().rev() {
            if recv[c] != usize::MAX {
                area[recv[c]] += area[c];
            }
        }
        // Implicit stream power, receivers first (Braun and Willett 2013, n = 1), then the
        // hillslope limit.
        for &c in &stack {
            if fixed[c] {
                continue;
            }
            let r = recv[c];
            let l = lens_of[c];
            let f = pr.k * pr.dt * area[c].powf(pr.m) / l;
            let hu = h[c] + uplift[c] * pr.dt;
            h[c] = ((hu + f * h[r]) / (1.0 + f)).min(h[r] + pr.smax * l);
            if let Some(cap) = cap {
                h[c] = h[c].min(cap[c]);
            }
        }
    }
    area
}

/// `h` (side x side) with closed hollows filled by priority flood from its edge, each filled cell
/// a millimetre above the one it spills to, so every cell drains off the grid.
pub fn fill(h: &[f64], side: usize) -> Vec<f64> {
    let n = side * side;
    let mut out = h.to_vec();
    let mut done = vec![false; n];
    let mut heap = std::collections::BinaryHeap::new();
    for k in 0..n {
        let (i, j) = (k % side, k / side);
        if i == 0 || j == 0 || i == side - 1 || j == side - 1 {
            done[k] = true;
            heap.push(std::cmp::Reverse((key(out[k]), k)));
        }
    }
    while let Some(std::cmp::Reverse((_, c))) = heap.pop() {
        let (ci, cj) = ((c % side) as i64, (c / side) as i64);
        for &(di, dj) in &D8 {
            let (ni, nj) = (ci + di, cj + dj);
            if ni < 0 || nj < 0 || ni >= side as i64 || nj >= side as i64 {
                continue;
            }
            let k = nj as usize * side + ni as usize;
            if !done[k] {
                done[k] = true;
                out[k] = out[k].max(out[c] + 1e-3);
                heap.push(std::cmp::Reverse((key(out[k]), k)));
            }
        }
    }
    out
}

/// Weight of the window of the parent cell whose centre lies `d` parent cells away, along one
/// axis: 1 inside its own cell, 0 past it, a smoothstep over BLEND either side of the edge. The
/// weights of neighbouring windows sum to 1.
const BLEND: f64 = 0.25;
fn weight(d: f64) -> f64 {
    let t = ((0.5 + BLEND - d.abs()) / (2.0 * BLEND)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The blended field over [i0, i0+w) x [j0, j0+h) at the solve level of windows of `parent`-level
/// cells, `k` levels finer: each cell is the weighted sum of the windows of the parent cells
/// around it (`get(pi, pj)`).
pub fn blend(
    k: u8,
    i0: i64,
    j0: i64,
    w: usize,
    h: usize,
    get: &mut dyn FnMut(i64, i64) -> std::rc::Rc<Window>,
) -> Vec<f64> {
    let per = 1i64 << k;
    let mut out = Vec::with_capacity(w * h);
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let (x, y) = ((i as f64 + 0.5) / per as f64, (j as f64 + 0.5) / per as f64);
            let (pi, pj) = (i.div_euclid(per), j.div_euclid(per));
            let mut v = 0.0;
            for qj in pj - 1..=pj + 1 {
                let wy = weight(y - (qj as f64 + 0.5));
                if wy == 0.0 {
                    continue;
                }
                for qi in pi - 1..=pi + 1 {
                    let wx = weight(x - (qi as f64 + 0.5));
                    if wx == 0.0 {
                        continue;
                    }
                    let win = get(qi, qj);
                    let side = 3 * per as usize;
                    v += wx * wy * win.elev[(j - win.j0) as usize * side + (i - win.i0) as usize];
                }
            }
            out.push(v);
        }
    }
    out
}

/// Share of a cut-only window's cut kept at a point `d` parent cells from the window's centre
/// along one axis: all of it over its own parent cell, none at its edge (held at the start), a
/// smoothstep between.
fn taper(d: f64) -> f64 {
    let t = ((1.5 - d.abs()) / 1.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The cut-only windows of `parent`-level cells, `k` levels finer, combined over
/// [i0, i0+w) x [j0, j0+h) at the solve level: each cell is its start less the deepest of the
/// nine windows' cuts there, each cut tapered to nothing toward its window's edge (0026 step 2).
/// Without the taper a window's valley would end in a cliff one cell inside its edge, which a
/// plain minimum keeps until the window stops covering the cell: a step along the lattice. Where
/// windows agree on a valley the deepest cut follows it through; averaging them instead would dam
/// it wherever one window has a ridge.
pub fn combine_min(
    k: u8,
    i0: i64,
    j0: i64,
    w: usize,
    h: usize,
    get: &mut dyn FnMut(i64, i64) -> std::rc::Rc<Window>,
) -> Vec<f64> {
    let per = 1i64 << k;
    let side = 3 * per as usize;
    let mut out = Vec::with_capacity(w * h);
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let (x, y) = ((i as f64 + 0.5) / per as f64, (j as f64 + 0.5) / per as f64);
            let (pi, pj) = (i.div_euclid(per), j.div_euclid(per));
            let (mut start, mut cut) = (0.0, 0.0f64);
            for qj in pj - 1..=pj + 1 {
                let ty = taper(y - (qj as f64 + 0.5));
                for qi in pi - 1..=pi + 1 {
                    let win = get(qi, qj);
                    let q = (j - win.j0) as usize * side + (i - win.i0) as usize;
                    start = win.base[q];
                    let tx = taper(x - (qi as f64 + 0.5));
                    cut = cut.max(tx * ty * (win.base[q] - win.elev[q]));
                }
            }
            out.push(start - cut);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0026 step 1: an eroded window drains everywhere (no closed hollows, where the cascade's
    /// noise left 18 to 22% of young ranges in them) and is the same bits on a second solve (I1).
    #[test]
    fn eroded_window_drains_and_repeats() {
        let g = Global::generate(1);
        // A young range of seed 1: the land cell raised most by its plates.
        let c =
            (0..g.n).filter(|&c| g.elevation[c] > 0.0).max_by(|&a, &b| g.uplift[a].total_cmp(&g.uplift[b])).unwrap();
        let pr = Params { steps: 40, ..Params::default() };
        let a = solve(&g, c, &pr);
        let b = solve(&g, c, &pr);
        assert!(a.elev.iter().zip(&b.elev).all(|(x, y)| x.to_bits() == y.to_bits()));
        let hol = crate::relief::hollows(&a.elev, SIDE, SIDE, 2.0);
        let share = hol.iter().filter(|&&x| x).count() as f64 / hol.len() as f64;
        assert!(share < 0.005, "hollows {share}");
        let s = crate::relief::measure(&a.elev, SIDE, SIDE, a.dx, a.dx);
        assert!(s.slope_p50 > 0.05, "slope median {}", s.slope_p50);
    }
}

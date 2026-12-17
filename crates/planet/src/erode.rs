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

/// Level the window is solved at, and level-6 cells per level-0 cell edge.
pub const LEVEL: u8 = 6;
const PER: i64 = 1 << LEVEL;
/// Window side in cells: the cell and one ring of level-0 neighbours.
pub const SIDE: usize = 3 * PER as usize;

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
fn uplift_at(g: &Global, pr: &Params, cs: &[(usize, f64); 4], p: [f64; 3]) -> f64 {
    let seed = g.seed;
    let r = g.radius_m;
    let mut u0 = 0.0;
    let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
    for &(c, w) in cs {
        u0 += w * g.uplift[c].max(0.0);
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

/// Solve the window around level-0 cell `c`.
pub fn solve(g: &Global, c: usize, pr: &Params) -> Window {
    let cell = cube::cell_at(0, c);
    let face = cell.face;
    let (i0, j0) = ((cell.i as i64 - 1) * PER, (cell.j as i64 - 1) * PER);
    let n = SIDE * SIDE;
    let dir6 = |i: i64, j: i64| cube::wrap(face, LEVEL, i, j).dir();
    let mid = (i0 + SIDE as i64 / 2, j0 + SIDE as i64 / 2);
    let dx = dot(dir6(mid.0, mid.1), dir6(mid.0 + 1, mid.1)).clamp(-1.0, 1.0).acos() * g.radius_m;
    let cell_area = dx * dx;

    let mut base = vec![0.0; n];
    let mut uplift = vec![0.0; n];
    let mut rain = vec![0.0; n];
    for jj in 0..SIDE {
        for ii in 0..SIDE {
            let (i, j) = (i0 + ii as i64, j0 + jj as i64);
            let (x, y) = ((i as f64 + 0.5) / PER as f64, (j as f64 + 0.5) / PER as f64);
            let cs = corners(face, x, y);
            let k = jj * SIDE + ii;
            base[k] = cs.iter().map(|&(q, w)| w * g.elevation[q]).sum();
            rain[k] = cs.iter().map(|&(q, w)| w * g.precipitation[q]).sum::<f64>() / 1000.0;
            uplift[k] = uplift_at(g, pr, &cs, dir6(i, j));
        }
    }
    // Fixed cells: the window's edge and the sea.
    let fixed: Vec<bool> = (0..n)
        .map(|k| {
            let (i, j) = (k % SIDE, k / SIDE);
            i == 0 || j == 0 || i == SIDE - 1 || j == SIDE - 1 || base[k] < 0.0
        })
        .collect();

    let mut h: Vec<f64> = (0..n)
        .map(|k| {
            let (i, j) = (i0 + (k % SIDE) as i64, j0 + (k / SIDE) as i64);
            let c = cube::wrap(face, LEVEL, i, j);
            let r = det::unit(det::hash(g.seed, T_JITTER, c.face as i64, c.i as i64, c.j as i64, 0));
            if fixed[k] { base[k] } else { base[k] + JITTER_M * r }
        })
        .collect();
    let mut recv = vec![usize::MAX; n];
    let mut stack = Vec::with_capacity(n);
    let mut area = vec![0.0; n];
    let mut done = vec![false; n];
    let mut heap = std::collections::BinaryHeap::new();
    let dd = dx * std::f64::consts::SQRT_2;
    let lens = [dx, dx, dx, dx, dd, dd, dd, dd];
    let mut lens_of = vec![dx; n];
    for _ in 0..pr.steps {
        // Fill closed hollows (sediment settles in lakes) by priority flood from the fixed cells,
        // each cell's receiver the neighbour it was reached from: a tree that drains everywhere.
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
            let (ci, cj) = ((c % SIDE) as i64, (c / SIDE) as i64);
            for &(di, dj) in &D8 {
                let (ni, nj) = (ci + di, cj + dj);
                if ni < 0 || nj < 0 || ni >= SIDE as i64 || nj >= SIDE as i64 {
                    continue;
                }
                let k = nj as usize * SIDE + ni as usize;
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
            let (ci, cj) = ((c % SIDE) as i64, (c / SIDE) as i64);
            let mut best = (0.0, usize::MAX, 0usize);
            for (d, &(di, dj)) in D8.iter().enumerate() {
                let k = (cj + dj) as usize * SIDE + (ci + di) as usize;
                let s = (h[c] - h[k]) / lens[d];
                if s > best.0 {
                    best = (s, k, d);
                }
            }
            recv[c] = best.1;
            lens_of[c] = lens[best.2];
        }
        // Accumulate rain-weighted area, donors first. The flood reached cells in rising height
        // and a receiver is lower than its donor, so the stack lists receivers first.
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
            let mut e = (hu + f * h[r]) / (1.0 + f);
            e = e.min(h[r] + pr.smax * l);
            h[c] = e;
        }
    }
    Window { face, i0, j0, dx, elev: h, base, uplift, area }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0026 step 1: an eroded window drains everywhere (no closed hollows, where the cascade's
    /// noise left 18 to 22% of young ranges in them) and is the same bits on a second solve (I1).
    #[test]
    fn eroded_window_drains_and_repeats() {
        let g = Global::generate(1);
        let c = 20415; // a young range of seed 1 (relief erode)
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

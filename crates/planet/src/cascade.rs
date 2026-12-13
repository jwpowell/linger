//! The refinement cascade (S1): from the global pass down to centimetres. Level k of a face has
//! `BASE << k` cells per edge. A cell's elevation is the smooth (quadratic B-spline) subdivision of
//! its parent level plus band-limited detail, then corrected so the mean of every 2x2 block of
//! children equals the parent cell exactly: each level is constrained by the one above (I3, I4).
//! Detail amplitude follows the terrain's roughness and the cell size (a fractal with Hurst
//! exponent 0.75). Every value depends only on the seed and the cell's address, never on which
//! window was asked for, so any tile at any level regenerates bit for bit (I1, P4).

use crate::cube::{self, BASE, cells_per_edge};
use crate::det;
use crate::global::Global;

/// Finest level: about 1.2 cm cells at the centre of a face for an Earth-sized planet.
pub const MAX_LEVEL: u8 = 21;
/// 2^-0.75: detail amplitude shrinks by this per level (Hurst exponent 0.75).
const AMP_STEP: f64 = 0.594_603_557_501_360_5;
/// Detail at level 1 as a fraction of the global roughness.
const AMP_1: f64 = 0.35;

/// Below the regional scale (finer than level 6, about 1.2 km) relief inherited from the global
/// pass stops being a good guide to surface roughness: it relaxes by this factor per level toward
/// SURFACE_ROUGHNESS_M, a bare-ground value. W2 replaces this with roughness set by process and material.
const ROUGH_RELAX: f64 = 0.8;
const ROUGH_RELAX_FROM: u8 = 6;
const SURFACE_ROUGHNESS_M: f64 = 2.0;

/// Gullies (levels GULLY_FROM to GULLY_TO, about 600 m down to 10 m cells): water cuts slopes
/// into valleys that run downhill, deeper where the slope is steeper (stream power grows with
/// slope). Each level adds V-shaped valleys across the parent's downhill direction, one per
/// parent cell, with relief GULLY_K times the drop across that width. Later levels cut the walls
/// the earlier ones made, which branches the valleys. After Phacelle noise (Runevision, 2025):
/// stripes oriented by a smooth direction field, blended as phasors so neighbours never cancel.
const GULLY_FROM: u8 = 7;
const GULLY_TO: u8 = 13;
const GULLY_K: f64 = 0.4;

const T_DETAIL: u64 = 101;
const T_ROUGH: u64 = 102;

/// A rectangular window of one face at one level.
#[derive(Clone, Debug)]
pub struct Grid {
    pub face: u8,
    pub level: u8,
    pub i0: i64,
    pub j0: i64,
    pub w: usize,
    pub h: usize,
    pub elev: Vec<f64>,
    pub rough: Vec<f64>,
}

impl Grid {
    pub fn at(&self, i: i64, j: i64) -> (f64, f64) {
        let k = (j - self.j0) as usize * self.w + (i - self.i0) as usize;
        (self.elev[k], self.rough[k])
    }

    pub fn hash(&self) -> String {
        let mut h = det::Hasher::default();
        for v in [self.face as u64, self.level as u64, self.i0 as u64, self.j0 as u64, self.w as u64, self.h as u64] {
            h.u64(v);
        }
        h.f64s(&self.elev);
        h.f64s(&self.rough);
        h.hex()
    }

    /// Bilinear elevation at fractional lattice coordinates (cell centres at integers).
    pub fn sample(&self, fi: f64, fj: f64) -> f64 {
        let (x, y) = (fi - self.i0 as f64, fj - self.j0 as f64);
        let (xf, yf) = (x.floor(), y.floor());
        let (ix, iy) =
            ((xf as i64).clamp(0, self.w as i64 - 2) as usize, (yf as i64).clamp(0, self.h as i64 - 2) as usize);
        let (tx, ty) = ((x - ix as f64).clamp(0.0, 1.0), (y - iy as f64).clamp(0.0, 1.0));
        let e = |a: usize, b: usize| self.elev[b * self.w + a];
        let top = e(ix, iy) + (e(ix + 1, iy) - e(ix, iy)) * tx;
        let bot = e(ix, iy + 1) + (e(ix + 1, iy + 1) - e(ix, iy + 1)) * tx;
        top + (bot - top) * ty
    }
}

/// Amplitude multiplier for detail added at `level` (level >= 1).
pub fn amplitude(level: u8) -> f64 {
    let mut a = AMP_1;
    for _ in 1..level {
        a *= AMP_STEP;
    }
    a
}

/// Values of the level-0 lattice around a face window, crossing face edges through the sphere.
fn root(g: &Global, face: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
    let n = BASE as i64;
    let mut elev = Vec::with_capacity(w * h);
    let mut rough = Vec::with_capacity(w * h);
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let k = if (0..n).contains(&i) && (0..n).contains(&j) {
                cube::index(cube::Cell { face, level: 0, i: i as u32, j: j as u32 })
            } else {
                let u = -1.0 + (i as f64 + 0.5) * 2.0 / n as f64;
                let v = -1.0 + (j as f64 + 0.5) * 2.0 / n as f64;
                cube::index(cube::cell_of(cube::dir_of(face, u, v), 0))
            };
            elev.push(g.elevation[k]);
            rough.push(g.roughness[k]);
        }
    }
    Grid { face, level: 0, i0, j0, w, h, elev, rough }
}

/// The window [i0, i0+w) x [j0, j0+h) of `face` at `level`. Windows at level 1 and finer must lie
/// inside the face (the site is chosen away from face edges); level 0 may cross them.
pub fn window(g: &Global, face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
    if level == 0 {
        return root(g, face, i0, j0, w, h);
    }
    let n = cells_per_edge(level) as i64;
    assert!(i0 >= 0 && j0 >= 0 && i0 + w as i64 <= n && j0 + h as i64 <= n, "window crosses a face edge");
    // Parent cells needed: every parent of a child, plus two rings: one for the subdivision
    // stencil and one more for the slope at the neighbouring parents (gullies).
    let (pi0, pj0) = ((i0 >> 1) - 2, (j0 >> 1) - 2);
    let (pi1, pj1) = (((i0 + w as i64 - 1) >> 1) + 2, ((j0 + h as i64 - 1) >> 1) + 2);
    let pw = (pi1 - pi0 + 1) as usize;
    let ph = (pj1 - pj0 + 1) as usize;
    let parent = if level == 1 {
        root(g, face, pi0, pj0, pw, ph)
    } else {
        let pn = cells_per_edge(level - 1) as i64;
        // Clamp the parent window to the face; the stencil clamps at face edges too.
        let (ci0, cj0) = (pi0.max(0), pj0.max(0));
        let (ci1, cj1) = (pi1.min(pn - 1), pj1.min(pn - 1));
        window(g, face, level - 1, ci0, cj0, (ci1 - ci0 + 1) as usize, (cj1 - cj0 + 1) as usize)
    };
    let amp = amplitude(level);
    let seed = g.seed;
    let p = |i: i64, j: i64| {
        let i = i.clamp(parent.i0, parent.i0 + parent.w as i64 - 1);
        let j = j.clamp(parent.j0, parent.j0 + parent.h as i64 - 1);
        parent.at(i, j)
    };
    // Quadratic B-spline subdivision (Chaikin): weights 3/4 near, 1/4 far, per axis.
    let subdiv = |ci: i64, cj: i64| {
        let (pi, pj) = (ci >> 1, cj >> 1);
        let ni = if ci & 1 == 0 { pi - 1 } else { pi + 1 };
        let nj = if cj & 1 == 0 { pj - 1 } else { pj + 1 };
        let (a, ra) = p(pi, pj);
        let (b, rb) = p(ni, pj);
        let (c, rc) = p(pi, nj);
        let (d, rd) = p(ni, nj);
        (0.5625 * a + 0.1875 * b + 0.1875 * c + 0.0625 * d, 0.5625 * ra + 0.1875 * rb + 0.1875 * rc + 0.0625 * rd)
    };
    let noise = |tag: u64, ci: i64, cj: i64| det::gauss(det::hash(seed, tag, face as i64, level as i64, ci, cj));
    let gullies = (GULLY_FROM..=GULLY_TO).contains(&level);
    // Valley depth at child cell (ci, cj), before the block mean is taken out.
    let gully = |ci: i64, cj: i64| {
        // Child centre in parent lattice units, and the four parent centres around it.
        let (x, y) = ((ci as f64 + 0.5) * 0.5 - 0.5, (cj as f64 + 0.5) * 0.5 - 0.5);
        let (qx, qy) = (x.floor(), y.floor());
        let (tx, ty) = (x - qx, y - qy);
        let (mut re, mut im, mut amp_sum) = (0.0, 0.0, 0.0);
        for (dx, dy, wq) in
            [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)]
        {
            let (qi, qj) = (qx as i64 + dx, qy as i64 + dy);
            // Downhill gradient at the parent, metres per parent cell.
            let gx = (p(qi + 1, qj).0 - p(qi - 1, qj).0) * 0.5;
            let gy = (p(qi, qj + 1).0 - p(qi, qj - 1).0) * 0.5;
            let g = (gx * gx + gy * gy).sqrt();
            if g <= 0.0 {
                continue;
            }
            // Across-slope coordinate in parent cells; one valley per parent cell.
            let across = (x * -gy + y * gx) / g;
            re += wq * det::cos_turn(across);
            im += wq * det::sin_turn(across);
            amp_sum += wq * GULLY_K * g;
        }
        let m = (re * re + im * im).sqrt();
        if m <= 1e-12 {
            return 0.0;
        }
        // A V valley where the blended phase is zero: |sin(θ/2)| = sqrt((1 - cos θ) / 2), in
        // [0, 1]. Where directions disagree the phasors partly cancel (m < 1) and the valleys fade.
        let v = ((1.0 - re / m) * 0.5).max(0.0).sqrt();
        amp_sum * m * v
    };
    let mut elev = Vec::with_capacity(w * h);
    let mut rough = Vec::with_capacity(w * h);
    for cj in j0..j0 + h as i64 {
        for ci in i0..i0 + w as i64 {
            let (bi, bj) = (ci & !1, cj & !1);
            let sibs = [(bi, bj), (bi + 1, bj), (bi, bj + 1), (bi + 1, bj + 1)];
            let (pe, _) = p(ci >> 1, cj >> 1);
            let sub_mean = sibs.iter().map(|&(x, y)| subdiv(x, y).0).sum::<f64>() * 0.25;
            let noise_mean = sibs.iter().map(|&(x, y)| noise(T_DETAIL, x, y)).sum::<f64>() * 0.25;
            let (s, r) = subdiv(ci, cj);
            // Roughness itself varies a little from cell to cell (patchy terrain), never below zero.
            let mut r = (r * (1.0 + 0.12 * noise(T_ROUGH, ci, cj))).max(0.0);
            if level > ROUGH_RELAX_FROM {
                r = SURFACE_ROUGHNESS_M + (r - SURFACE_ROUGHNESS_M) * ROUGH_RELAX;
            }
            let (_, pr) = p(ci >> 1, cj >> 1);
            let mut e = s + (pe - sub_mean) + amp * pr * (noise(T_DETAIL, ci, cj) - noise_mean);
            if gullies {
                let gully_mean = sibs.iter().map(|&(x, y)| gully(x, y)).sum::<f64>() * 0.25;
                e += gully(ci, cj) - gully_mean;
            }
            elev.push(e);
            rough.push(r);
        }
    }
    Grid { face, level, i0, j0, w, h, elev, rough }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_agree_wherever_they_overlap() {
        let g = Global::generate(3);
        let a = window(&g, 4, 6, 4000, 4100, 24, 20);
        let b = window(&g, 4, 6, 4010, 4105, 30, 30);
        for j in 4105..4120 {
            for i in 4010..4024 {
                assert_eq!(a.at(i, j).0.to_bits(), b.at(i, j).0.to_bits());
            }
        }
    }

    #[test]
    fn children_average_to_their_parent() {
        let g = Global::generate(3);
        let parent = window(&g, 2, 7, 9000, 9000, 8, 8);
        let child = window(&g, 2, 8, 18000, 18000, 16, 16);
        for j in 9000..9008 {
            for i in 9000..9008 {
                let m = (child.at(2 * i, 2 * j).0
                    + child.at(2 * i + 1, 2 * j).0
                    + child.at(2 * i, 2 * j + 1).0
                    + child.at(2 * i + 1, 2 * j + 1).0)
                    * 0.25;
                assert!((m - parent.at(i, j).0).abs() < 1e-9, "{m} vs {}", parent.at(i, j).0);
            }
        }
    }
}

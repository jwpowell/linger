//! The refinement cascade (S1): from the global pass down to centimetres. Level k of a face has
//! `BASE << k` cells per edge. A cell's elevation is the smooth (quadratic B-spline) subdivision of
//! its parent level plus band-limited detail, then corrected so the mean of every 2x2 block of
//! children equals the parent cell exactly: each level is constrained by the one above (I3, I4).
//! Detail amplitude follows the terrain's roughness and the cell size (a fractal with Hurst
//! exponent 0.75). Every value depends only on the seed and the cell's address, never on which
//! window was asked for, so any tile at any level regenerates bit for bit (I1, P4).

use crate::cube;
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

/// A rectangle of one face's lattice: [i0, i1] x [j0, j1], inclusive.
#[derive(Clone, Copy, Debug)]
struct Rect {
    i0: i64,
    j0: i64,
    i1: i64,
    j1: i64,
}

impl Rect {
    fn add(r: &mut Option<Rect>, i: i64, j: i64) {
        *r = Some(match *r {
            None => Rect { i0: i, j0: j, i1: i, j1: j },
            Some(q) => Rect { i0: q.i0.min(i), j0: q.j0.min(j), i1: q.i1.max(i), j1: q.j1.max(j) },
        });
    }
}

/// The face-frame window [i0, i0+w) x [j0, j0+h) at `level`, gathered from per-face grids:
/// lattice points past a face edge read the cell they name on the neighbouring face.
fn gather(grids: &[Option<Grid>; 6], face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
    let mut elev = Vec::with_capacity(w * h);
    let mut rough = Vec::with_capacity(w * h);
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let c = cube::wrap(face, level, i, j);
            let (e, r) = grids[c.face as usize].as_ref().expect("planned grid").at(c.i as i64, c.j as i64);
            elev.push(e);
            rough.push(r);
        }
    }
    Grid { face, level, i0, j0, w, h, elev, rough }
}

/// Parent cells a child window needs: every parent of a child, plus two rings: one for the
/// subdivision stencil and one more for the slope at the neighbouring parents (gullies).
fn parent_span(i0: i64, j0: i64, w: usize, h: usize) -> (i64, i64, usize, usize) {
    let (pi0, pj0) = ((i0 >> 1) - 2, (j0 >> 1) - 2);
    let (pi1, pj1) = (((i0 + w as i64 - 1) >> 1) + 2, ((j0 + h as i64 - 1) >> 1) + 2);
    (pi0, pj0, (pi1 - pi0 + 1) as usize, (pj1 - pj0 + 1) as usize)
}

/// The window [i0, i0+w) x [j0, j0+h) of `face` at `level`. It may cross face edges and corners
/// (by less than a face): points past an edge are the cells of the neighbouring face, so tiles
/// work anywhere on the sphere. Every cell is computed in its own face's frame from its own
/// parents, so a cell has the same value whichever window asks for it (I1).
pub fn window(g: &Global, face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
    // Plan top-down: the rectangle each face needs at each level. Requests on one face at one
    // level merge into one rectangle, so the work never fans out across levels.
    let mut need: Vec<[Option<Rect>; 6]> = vec![[None; 6]; level as usize + 1];
    for j in j0..j0 + h as i64 {
        for i in i0..i0 + w as i64 {
            let c = cube::wrap(face, level, i, j);
            Rect::add(&mut need[level as usize][c.face as usize], c.i as i64, c.j as i64);
        }
    }
    for l in (1..=level as usize).rev() {
        for f in 0..6u8 {
            let Some(r) = need[l][f as usize] else { continue };
            let (pi0, pj0, pw, ph) = parent_span(r.i0, r.j0, (r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
            for pj in pj0..pj0 + ph as i64 {
                for pi in pi0..pi0 + pw as i64 {
                    let c = cube::wrap(f, l as u8 - 1, pi, pj);
                    Rect::add(&mut need[l - 1][c.face as usize], c.i as i64, c.j as i64);
                }
            }
        }
    }
    // Build bottom-up.
    let mut grids: [Option<Grid>; 6] = Default::default();
    for f in 0..6u8 {
        if let Some(r) = need[0][f as usize] {
            grids[f as usize] = Some(root(g, f, r));
        }
    }
    for l in 1..=level {
        let mut next: [Option<Grid>; 6] = Default::default();
        for f in 0..6u8 {
            let Some(r) = need[l as usize][f as usize] else { continue };
            let (w, h) = ((r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
            let (pi0, pj0, pw, ph) = parent_span(r.i0, r.j0, w, h);
            let parent = gather(&grids, f, l - 1, pi0, pj0, pw, ph);
            next[f as usize] = Some(refine(g, &parent, f, l, r.i0, r.j0, w, h));
        }
        grids = next;
    }
    gather(&grids, face, level, i0, j0, w, h)
}

/// Level-0 values of a rectangle inside one face.
fn root(g: &Global, face: u8, r: Rect) -> Grid {
    let (w, h) = ((r.i1 - r.i0 + 1) as usize, (r.j1 - r.j0 + 1) as usize);
    let mut elev = Vec::with_capacity(w * h);
    let mut rough = Vec::with_capacity(w * h);
    for j in r.j0..=r.j1 {
        for i in r.i0..=r.i1 {
            let k = cube::index(cube::Cell { face, level: 0, i: i as u32, j: j as u32 });
            elev.push(g.elevation[k]);
            rough.push(g.roughness[k]);
        }
    }
    Grid { face, level: 0, i0: r.i0, j0: r.j0, w, h, elev, rough }
}

/// One level of refinement for a rectangle inside one face, from its parent cells in the same
/// face frame (`parent` covers `parent_span`, unfolded across face edges where it crosses them).
#[allow(clippy::too_many_arguments)]
fn refine(g: &Global, parent: &Grid, face: u8, level: u8, i0: i64, j0: i64, w: usize, h: usize) -> Grid {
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
    // Valley depths over the rectangle grown to whole 2x2 blocks, each computed once: a child's
    // value and its block mean read the same table, so the bits match computing them in place.
    let (gi0, gj0) = (i0 & !1, j0 & !1);
    let gw = (((i0 + w as i64 - 1) | 1) - gi0 + 1) as usize;
    let gh = (((j0 + h as i64 - 1) | 1) - gj0 + 1) as usize;
    let gtab: Vec<f64> = if gullies {
        let mut t = Vec::with_capacity(gw * gh);
        for cj in gj0..gj0 + gh as i64 {
            for ci in gi0..gi0 + gw as i64 {
                t.push(gully(ci, cj));
            }
        }
        t
    } else {
        Vec::new()
    };
    let gully_at = |ci: i64, cj: i64| gtab[(cj - gj0) as usize * gw + (ci - gi0) as usize];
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
                let gully_mean = sibs.iter().map(|&(x, y)| gully_at(x, y)).sum::<f64>() * 0.25;
                e += gully_at(ci, cj) - gully_mean;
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

    /// (face, start i, start j, step along the edge, step out of the face).
    type Edge = (u8, i64, i64, (i64, i64), (i64, i64));

    /// Every face edge, from each side.
    fn edges(level: u8, len: i64) -> Vec<Edge> {
        let n = cube::cells_per_edge(level) as i64;
        let m = n / 2 - len / 2;
        let mut v = Vec::new();
        for f in 0..6u8 {
            v.push((f, n - 1, m, (0, 1), (1, 0)));
            v.push((f, 0, m, (0, 1), (-1, 0)));
            v.push((f, m, n - 1, (1, 0), (0, 1)));
            v.push((f, m, 0, (1, 0), (0, -1)));
        }
        v
    }

    // M1 done-when: "Tiles work everywhere, including across the edges of the cube faces."
    #[test]
    fn a_cell_is_the_same_from_either_side_of_a_face_edge() {
        let g = Global::generate(3);
        for level in [1u8, 7, 15] {
            let n = cube::cells_per_edge(level) as i64;
            for f in 0..6u8 {
                // A window over the +u edge (and the corner at the far end), seen from this face.
                let a = window(&g, f, level, n - 4, n - 6, 8, 10);
                for j in n - 6..n + 4 {
                    for i in n - 4..n + 4 {
                        let c = cube::wrap(f, level, i, j);
                        let b = window(&g, c.face, level, c.i as i64 - 1, c.j as i64 - 1, 3, 3);
                        assert_eq!(a.at(i, j).0.to_bits(), b.at(c.i as i64, c.j as i64).0.to_bits(), "{f} {i} {j}");
                    }
                }
            }
        }
    }

    #[test]
    fn children_average_to_their_parent_at_edges_and_corners() {
        let g = Global::generate(5);
        for level in [1u8, 9, 16] {
            let n = cube::cells_per_edge(level) as i64;
            for f in 0..6u8 {
                for (ci, cj) in [(0, 0), (n - 3, 0), (0, n - 3), (n - 3, n - 3)] {
                    let parent = window(&g, f, level, ci, cj, 3, 3);
                    let child = window(&g, f, level + 1, 2 * ci, 2 * cj, 6, 6);
                    for j in cj..cj + 3 {
                        for i in ci..ci + 3 {
                            let m = (child.at(2 * i, 2 * j).0
                                + child.at(2 * i + 1, 2 * j).0
                                + child.at(2 * i, 2 * j + 1).0
                                + child.at(2 * i + 1, 2 * j + 1).0)
                                * 0.25;
                            let p = parent.at(i, j).0;
                            assert!((m - p).abs() <= 1e-9 * p.abs().max(1.0), "{f} {level} {i} {j}: {m} vs {p}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn face_edges_leave_no_step() {
        // The height step across a face edge against the step across the face's centre line.
        // Both are block boundaries at every level (power-of-two lines), which step more than
        // other lines anywhere in the cascade, so the centre line is the fair control. Each step
        // is taken relative to the steps over the eight lines around it, since cells near an edge
        // are smaller than at the centre. A seam would show as a larger relative step at the edge.
        let g = Global::generate(7);
        let len = 128i64;
        for level in [3u8, 6, 12, 18] {
            let n = cube::cells_per_edge(level) as i64;
            let relative = |si: i64, f: u8, ai: (i64, i64), oi: (i64, i64), sj: i64| {
                let (mut at, mut around) = (0.0, 0.0);
                let pts: Vec<(i64, i64)> = (0..len)
                    .flat_map(|k| (-4..6).map(move |d| (si + ai.0 * k + oi.0 * d, sj + ai.1 * k + oi.1 * d)))
                    .collect();
                let (i0, i1) = (pts.iter().map(|p| p.0).min().unwrap(), pts.iter().map(|p| p.0).max().unwrap());
                let (j0, j1) = (pts.iter().map(|p| p.1).min().unwrap(), pts.iter().map(|p| p.1).max().unwrap());
                let win = window(&g, f, level, i0, j0, (i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize);
                for k in 0..len {
                    let e = |d: i64| win.at(si + ai.0 * k + oi.0 * d, sj + ai.1 * k + oi.1 * d).0;
                    for d in -4..5 {
                        let step = (e(d + 1) - e(d)).abs();
                        if d == 0 { at += step } else { around += step / 8.0 }
                    }
                }
                at / around
            };
            let (mut edge, mut centre) = (0.0, 0.0);
            for (f, si, sj, a, o) in edges(level, len) {
                edge += relative(si, f, a, o, sj);
                // The centre line parallel to this edge, stepping the same way.
                let (ci, cj) = if a.0 == 0 { (n / 2 - 1, sj) } else { (si, n / 2 - 1) };
                let (ci, cj) = if o.0 < 0 || o.1 < 0 { (ci + o.0.abs(), cj + o.1.abs()) } else { (ci, cj) };
                centre += relative(ci, f, a, o, cj);
            }
            let ratio = edge / centre;
            assert!((0.8..1.25).contains(&ratio), "level {level}: edge/centre relative step {ratio}");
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

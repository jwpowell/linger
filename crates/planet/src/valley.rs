//! Valleys from carried floors (decision 0027, prototype, not adopted): relief drawn from the
//! drainage network so that it drains by construction and still keeps every parent's mean.
//!
//! Two heights go down the levels instead of one. A cell's mean is what the map shows and what
//! the promise constrains (I3). Its bed is the height of its channel where the channel leaves
//! the cell; beds fall along the flow by construction and are never corrected. The ground is
//! drawn from the beds: at a point it is the beds of the channel curves near it (`channel`),
//! blended by inverse distance, plus a side gradient times the distance to the nearest curve.
//! Per level two things are solved so that the four children of every cell average to the
//! cell: how deep that level's new channels are cut into the valley sides they start on (one
//! control per block, subdivided smoothly), then a scale on the block's side gradients for what
//! is left. Channels that exist keep their beds, so restoring the mean cannot dam a valley
//! (what every try of 0025 step 3 and the windows of 0026 ran into).
//!
//! What it shows (seed 1, cell 20415, level 11, 512 x 512 cells of 43 m): closed hollows fall
//! from 11.8% of the ground to 0.9% (real young ranges 0.5 to 1.7%) with block means exact.
//! What it does not do: the two sides of a divide are built each from its own block and
//! nothing makes them meet. Every divide lies on a cell line of the level where its two
//! catchments part, so the ground steps along those lines: a median 296 m between
//! neighbouring 43 m cells across a level-1 line, against 2 to 9 m between cells joined by
//! flow (`relief valley` prints the table). 0027 says what the next design needs.
//!
//! This module is the prototype: one window inside one face, built top-down with margins, not
//! the cascade's window independent form.

use crate::cascade::{self, Grid};
use crate::channel::{self, Cubic, P2};
use crate::cube;
use crate::global::Global;
use crate::river::{self, STEP};

#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Share of a cell's rise (its mean above the floors of its channels) that its children
    /// keep as the rise of their own sides; the rest goes into the beds of the new channels. A
    /// half keeps the side gradient the same at every level; 0.64 steepens it by 1.28 a level
    /// (real ranges: 0.15 at 1.2 km, 0.64 at 30 m), up to `max_grad`.
    pub share: f64,
    /// Steepest side gradient (a hillslope's).
    pub max_grad: f64,
    /// Level-0 fill (mean above the valley floor) as a multiple of the global pass's roughness,
    /// and its largest share of the mean (the Alps stand about 60% of their mean height above
    /// their main valley floors).
    pub fill0: f64,
    pub fill_max: f64,
    /// Where a level-0 channel crosses into the next cell, its bed stands this share of the way
    /// up from that cell's valley floor to its own: rivers leave a range at the level of the
    /// plain, through valleys cut into the range's edge.
    pub exit0: f64,
    /// Least fall along a channel (rise over run).
    pub min_slope: f64,
    /// Half width of a valley floor in metres per (discharge in m³/yr)^0.5: big rivers get flat
    /// floors.
    pub floor_k: f64,
    /// Solve passes for the incision (each one evaluation of the level).
    pub passes: usize,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            share: 0.64,
            max_grad: 0.9,
            fill0: 3.0,
            fill_max: 0.75,
            exit0: 0.25,
            min_slope: 1.0e-4,
            floor_k: 0.0,
            passes: 4,
        }
    }
}

/// A cell's curves and what its bed profile needs, fixed by the drainage.
#[derive(Clone, Copy)]
struct Geo {
    stem: Cubic,
    /// Direction the main inflow enters by; None for a head.
    main: Option<usize>,
    /// Tributaries in order along the stem: curve, direction it enters by, where it joins.
    tribs: [(Cubic, usize, f64); 3],
    n_tribs: usize,
}

/// A cell's curves with their bed heights.
#[derive(Clone, Copy)]
struct Prof {
    /// Stem bed control points (t, bed), falling.
    pts: [(f64, f64); 5],
    n: usize,
    /// Tributary beds: where it enters, where it joins the stem.
    tribs: [(f64, f64); 3],
}

impl Prof {
    fn stem_bed(&self, t: f64) -> f64 {
        for w in self.pts[..self.n].windows(2) {
            let ((t0, b0), (t1, b1)) = (w[0], w[1]);
            if t <= t1 {
                return if t1 > t0 { b0 + (b1 - b0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { b1 };
            }
        }
        self.pts[self.n - 1].1
    }
}

/// Curves further than this (cells) do not shape a point: every point reads the 3 x 3 cells
/// around it, which hold every curve within one cell.
const REACH: f64 = 1.0;

struct Blend {
    w: f64,
    wb: f64,
    dmin: f64,
    near: f64,
}

impl Blend {
    /// Inverse distance, tapered to nothing at REACH so a curve leaving the cells read around a
    /// point leaves no step.
    fn take(&mut self, bed: f64, d: f64) {
        if d < self.dmin {
            self.dmin = d;
            self.near = bed;
        }
        if d < REACH {
            let t = 1.0 - (d / REACH) * (d / REACH);
            let w = t * t / (d * d + 1e-6);
            self.w += w;
            self.wb += w * bed;
        }
    }
}

/// One level of the window.
pub struct Level {
    pub level: u8,
    pub grid: Grid,
    /// Cell size (m).
    pub cell_m: f64,
    /// Mean height (m): the map's elevation.
    pub mean: Vec<f64>,
    /// Bed height where the cell's channel leaves it (m); NaN off the drainage.
    pub bed: Vec<f64>,
    /// Side gradient (rise over run).
    pub grad: Vec<f64>,
    /// Mean less the blended floor over the cell (m), not below zero: the height of its sides.
    pub rise: Vec<f64>,
    /// Mean distance to the nearest channel over the cell (cells).
    pub dist: Vec<f64>,
    geo: Vec<Option<Geo>>,
    prof: Vec<Option<Prof>>,
}

impl Level {
    fn idx(&self, i: i64, j: i64) -> Option<usize> {
        let (x, y) = (i - self.grid.i0, j - self.grid.j0);
        (x >= 0 && y >= 0 && x < self.grid.w as i64 && y < self.grid.h as i64)
            .then(|| y as usize * self.grid.w + x as usize)
    }

    /// The ground at `x` (this level's lattice units) as (floor, distance): the beds of the
    /// channels around, blended by inverse distance, and the distance (cells) to the nearest.
    /// The ground stands at floor + side gradient x distance. Every channel lies on it at its
    /// own bed, whatever its neighbours' beds: a plain minimum of V sides instead buries a high
    /// channel under the side of a low one nearby, and the means then contradict the beds.
    fn eval(&self, x: P2, floor_k: f64) -> Option<(f64, f64)> {
        let (ci, cj) = (x[0].floor() as i64, x[1].floor() as i64);
        let mut acc = Blend { w: 0.0, wb: 0.0, dmin: f64::INFINITY, near: 0.0 };
        for j in cj - 1..=cj + 1 {
            for i in ci - 1..=ci + 1 {
                let Some(k) = self.idx(i, j) else { continue };
                let (Some(g), Some(p)) = (&self.geo[k], &self.prof[k]) else { continue };
                let hf = (floor_k * self.grid.q[k].max(0.0).sqrt() / self.cell_m).min(0.35);
                let q = [x[0] - i as f64, x[1] - j as f64];
                let (t, d) = g.stem.nearest(q);
                acc.take(p.stem_bed(t), (d - hf).max(0.0));
                for n in 0..g.n_tribs {
                    let (t, d) = g.tribs[n].0.nearest(q);
                    let (b0, b1) = p.tribs[n];
                    acc.take(b0 + (b1 - b0) * t, (d - hf).max(0.0));
                }
            }
        }
        if !acc.dmin.is_finite() {
            return None;
        }
        Some((if acc.w > 0.0 { acc.wb / acc.w } else { acc.near }, acc.dmin))
    }

    /// The nearest of cell `k`'s own channels to `x` (lattice units): its bed there and the
    /// distance (cells).
    fn own(&self, k: usize, x: P2) -> Option<(f64, f64)> {
        let (g, p) = (self.geo[k].as_ref()?, self.prof[k].as_ref()?);
        let q = [
            x[0] - (self.grid.i0 + (k % self.grid.w) as i64) as f64,
            x[1] - (self.grid.j0 + (k / self.grid.w) as i64) as f64,
        ];
        let (t, d) = g.stem.nearest(q);
        let mut best = (p.stem_bed(t), d);
        for n in 0..g.n_tribs {
            let (t, d) = g.tribs[n].0.nearest(q);
            if d < best.1 {
                let (b0, b1) = p.tribs[n];
                best = (b0 + (b1 - b0) * t, d);
            }
        }
        Some(best)
    }

    /// The side gradient at `x` (lattice units), bilinear between cell centres, so what is built
    /// on it does not step at cell edges.
    fn grad_at(&self, x: P2) -> f64 {
        let (fx, fy) = (x[0] - 0.5 - self.grid.i0 as f64, x[1] - 0.5 - self.grid.j0 as f64);
        let (w, h) = (self.grid.w as i64, self.grid.h as i64);
        let (qx, qy) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - qx, fy - qy);
        let v = |i: i64, j: i64| self.grad[(j.clamp(0, h - 1) * w + i.clamp(0, w - 1)) as usize];
        let (i, j) = (qx as i64, qy as i64);
        (v(i, j) * (1.0 - tx) + v(i + 1, j) * tx) * (1.0 - ty) + (v(i, j + 1) * (1.0 - tx) + v(i + 1, j + 1) * tx) * ty
    }

    /// The curves of every draining cell whose neighbours are in the grid. Returns each head
    /// cell's head point (lattice units).
    fn curves(&mut self, seed: u64) -> Vec<Option<P2>> {
        let (w, h) = (self.grid.w as i64, self.grid.h as i64);
        let mut heads = vec![None; self.geo.len()];
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let k = (y * w + x) as usize;
                if !river::drains(self.grid.drain[k]) {
                    continue;
                }
                let (i, j) = (self.grid.i0 + x, self.grid.j0 + y);
                let Some(cin) = self.grid.cell_in(seed, i, j) else { continue };
                let cv = cin.curves();
                let mut tribs = [(cv.stem, 0usize, 0.0); 3];
                for n in 0..cv.n_tribs {
                    let (d, c) = cv.tribs[n];
                    tribs[n] = (c, d, cv.stem.nearest(c.p[3]).0);
                }
                tribs[..cv.n_tribs].sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.cmp(&b.1)));
                if cin.main.is_none() {
                    heads[k] = Some([i as f64 + cin.head[0], j as f64 + cin.head[1]]);
                }
                self.geo[k] = Some(Geo { stem: cv.stem, main: cin.main.map(|m| m.0), tribs, n_tribs: cv.n_tribs });
            }
        }
        heads
    }

    /// Bed profiles from the beds: a stem runs from where its main inflow enters (the upstream
    /// cell's bed) or its head (`head_bed`) to its own bed, and passes each junction no higher
    /// than the tributary arrives. Returns the entries found no higher than the cell they enter.
    fn profiles(&mut self, eps: f64, head_bed: &[f64]) -> usize {
        let w = self.grid.w as i64;
        let mut flat = 0;
        for k in 0..self.geo.len() {
            let Some(g) = self.geo[k] else { continue };
            let b_out = self.bed[k];
            if b_out.is_nan() {
                self.prof[k] = None;
                continue;
            }
            let mut nb = |d: usize| {
                let b = self.bed[(k as i64 + STEP[d].1 * w + STEP[d].0) as usize];
                if b.is_nan() || b < b_out + eps {
                    flat += 1;
                    b_out + eps
                } else {
                    b
                }
            };
            let b_in = match g.main {
                Some(d) => nb(d),
                None => head_bed[k].max(b_out + eps),
            };
            let mut p = Prof { pts: [(0.0, b_in); 5], n: 1, tribs: [(0.0, 0.0); 3] };
            let mut run = b_in;
            for n in 0..g.n_tribs {
                let (_, d, tj) = g.tribs[n];
                let bt = nb(d);
                run = run.min(b_in + (b_out - b_in) * tj).min(bt);
                p.pts[p.n] = (tj, run);
                p.n += 1;
                p.tribs[n] = (bt, run);
            }
            p.pts[p.n] = (1.0, b_out);
            p.n += 1;
            self.prof[k] = Some(p);
        }
        flat
    }
}

/// What a level's build reports.
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    pub level: u8,
    /// Median side gradient, fill (mean less own bed, m) and incision share over land.
    pub grad_p50: f64,
    pub fill_p50: f64,
    pub eta_p50: f64,
    /// Share of blocks whose control hit a bound (-1 or 1).
    pub clamped: f64,
    /// Share of blocks whose floors stand above the parent's mean even with every bed drawn
    /// down, which takes a shift of the whole block, and the largest shift (m).
    pub lifted: f64,
    pub lift_max: f64,
    /// Share of draining cells no higher than the cell they drain to.
    pub not_above: f64,
    /// Entries found no higher than the cell they enter (flattened), share of draining cells.
    pub flat: f64,
    /// Largest error of a block's mean against its parent (m).
    pub mean_err: f64,
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Level-0 beds for the whole planet, at each land cell's exit crossing. A cell's valley floor is
/// its mean less its fill, never below the floor of the cell it drains to, nor below the sea.
/// The bed where its channel crosses into the next cell is a little above that cell's floor
/// (`exit0`), and sea level where it reaches the sea. So beds fall along the flow, and a cell's
/// channel runs at least its fill below its mean. Returns (floors, beds).
pub fn floors0(g: &Global, pr: &Params) -> (Vec<f64>, Vec<f64>) {
    let cell_m = (4.0 * std::f64::consts::PI * g.radius_m * g.radius_m / g.n as f64).sqrt();
    let mut order: Vec<usize> = (0..g.n).filter(|&c| river::drains(g.drain[c])).collect();
    // Means fall along the flow (the global pass), so rising order visits receivers first.
    order.sort_by(|&a, &b| g.elevation[a].total_cmp(&g.elevation[b]).then(a.cmp(&b)));
    let mut floor = vec![f64::NAN; g.n];
    let mut bed = vec![f64::NAN; g.n];
    for c in order {
        let r = g.flow_to[c] as usize;
        let down = if floor[r].is_nan() { 0.0 } else { floor[r] + pr.min_slope * cell_m };
        let want = g.elevation[c] - (pr.fill0 * g.roughness[c]).min(pr.fill_max * g.elevation[c]);
        floor[c] = want.max(down).max(0.0).min(g.elevation[c]);
        bed[c] = if floor[r].is_nan() { 0.0 } else { floor[r] + pr.exit0 * (floor[c] - floor[r]) };
    }
    (floor, bed)
}

/// The window [i0, i0+side) x [j0, j0+side) of `face` at level `to`, built top-down from level
/// 0. Returns every level (the last holds the window) and a report per level. The window must
/// keep `MARGIN` cells of every level inside the face.
pub fn build(g: &Global, pr: &Params, face: u8, to: u8, i0: i64, j0: i64, side: usize) -> (Vec<Level>, Vec<Report>) {
    const MARGIN: i64 = 10;
    let span = |l: u8| {
        let sh = to - l;
        let (a, b) = ((i0 >> sh) - MARGIN, (j0 >> sh) - MARGIN);
        let w = (((i0 + side as i64 - 1) >> sh) + MARGIN - a + 1) as usize;
        let h = (((j0 + side as i64 - 1) >> sh) + MARGIN - b + 1) as usize;
        (a, b, w, h)
    };
    let cell_m = |l: u8| {
        let (a, b, w, h) = span(l);
        let (ci, cj) = (a + w as i64 / 2, b + h as i64 / 2);
        let d = |i: i64, j: i64| cube::Cell { face, level: l, i: i as u32, j: j as u32 }.dir();
        crate::det::dot(d(ci, cj), d(ci + 1, cj)).clamp(-1.0, 1.0).acos() * g.radius_m
    };
    let seed = g.seed;

    // Level 0.
    let (_, bed0) = floors0(g, pr);
    let (a, b, w, h) = span(0);
    let grid = cascade::window(g, face, 0, a, b, w, h);
    let n = w * h;
    let k0 = |k: usize| cube::index(cube::wrap(face, 0, a + (k % w) as i64, b + (k / w) as i64));
    let s0 = cell_m(0);
    let mean: Vec<f64> = grid.elev.clone();
    let bed: Vec<f64> = (0..n).map(|k| bed0[k0(k)]).collect();
    let mut lv = Level {
        level: 0,
        grid,
        cell_m: s0,
        mean,
        bed,
        grad: vec![0.0; n],
        rise: vec![0.0; n],
        dist: vec![0.3; n],
        geo: vec![None; n],
        prof: vec![None; n],
    };
    lv.curves(seed);
    // A level-0 head starts half way up from its bed to its mean.
    let head0: Vec<f64> = (0..n).map(|k| 0.5 * (lv.bed[k] + lv.mean[k])).collect();
    lv.profiles(pr.min_slope * s0, &head0);
    // A level-0 cell's rise: its mean above the floors of its channels, at its quarter points.
    for k in 0..n {
        let (mut fl, mut dd, mut ok) = (0.0, 0.0, true);
        for q in 0..4 {
            let x = [
                a as f64 + (k % w) as f64 + 0.25 + 0.5 * (q & 1) as f64,
                b as f64 + (k / w) as f64 + 0.25 + 0.5 * (q >> 1) as f64,
            ];
            match lv.eval(x, pr.floor_k) {
                Some((f, d)) => (fl, dd) = (fl + 0.25 * f, dd + 0.25 * d),
                None => ok = false,
            }
        }
        if ok {
            lv.rise[k] = (lv.mean[k] - fl).max(0.0);
            lv.dist[k] = dd;
            lv.grad[k] = lv.rise[k] / (dd.max(0.05) * s0);
        }
    }
    let mut levels = vec![lv];
    let mut reports = Vec::new();

    for l in 1..=to {
        let par = levels.last().unwrap();
        let (a, b, w, h) = span(l);
        let grid = cascade::window(g, face, l, a, b, w, h);
        let n = w * h;
        let s = cell_m(l);
        let eps = pr.min_slope * s;
        let at = |i: i64, j: i64| -> Option<usize> {
            let (x, y) = (i - a, j - b);
            (x >= 0 && y >= 0 && x < w as i64 && y < h as i64).then(|| y as usize * w + x as usize)
        };
        let (pw, ph) = (par.grid.w as i64, par.grid.h as i64);
        let np = (pw * ph) as usize;
        let mut lv = Level {
            level: l,
            grid,
            cell_m: s,
            mean: vec![0.0; n],
            bed: vec![f64::NAN; n],
            grad: vec![0.0; n],
            rise: vec![0.0; n],
            dist: vec![0.3; n],
            geo: vec![None; n],
            prof: vec![None; n],
        };
        let heads = lv.curves(seed);

        let pclamp = |i: i64, j: i64| {
            let (x, y) = ((i - par.grid.i0).clamp(0, pw - 1), (j - par.grid.j0).clamp(0, ph - 1));
            (y * pw + x) as usize
        };
        // Blocks: the four children of each draining parent, their receivers inside the block
        // (None for the child the block leaves by) in order of steps to the exit.
        struct Block {
            pk: usize,
            kids: [usize; 4],
            recv: [Option<usize>; 4],
            order: [usize; 4],
        }
        let mut blocks = Vec::new();
        for py in 0..ph {
            for px in 0..pw {
                let pk = (py * pw + px) as usize;
                if !river::drains(par.grid.drain[pk]) || par.bed[pk].is_nan() {
                    continue;
                }
                let (pi, pj) = (par.grid.i0 + px, par.grid.j0 + py);
                let kids: [Option<usize>; 4] =
                    std::array::from_fn(|q| at(2 * pi + (q & 1) as i64, 2 * pj + (q >> 1) as i64));
                if kids.iter().any(|k| k.is_none_or(|k| !river::drains(lv.grid.drain[k]))) {
                    continue;
                }
                let kids = kids.map(|k| k.unwrap());
                let recv: [Option<usize>; 4] = std::array::from_fn(|q| {
                    let (di, dj) = STEP[river::out_dir(lv.grid.drain[kids[q]])];
                    let (x, y) = ((q & 1) as i64 + di, (q >> 1) as i64 + dj);
                    ((0..2).contains(&x) && (0..2).contains(&y)).then(|| (y * 2 + x) as usize)
                });
                let depth = |mut q: usize| {
                    let mut d = 0;
                    while let Some(r) = recv[q] {
                        (q, d) = (r, d + 1);
                        if d > 4 {
                            break;
                        }
                    }
                    d
                };
                let mut order = [0, 1, 2, 3];
                order.sort_by_key(|&q| (depth(q), q));
                blocks.push(Block { pk, kids, recv, order });
            }
        }

        // What a new channel is cut into: at a point of the parent's ground, the floor there and
        // the height of the valley side above it, both continuous across the parents' edges (a
        // bed taken from the block's own channel instead would leave a cliff wherever two
        // parents' channels run at different heights). A new bed stands at floor + eta x
        // height: on the floor at eta 0, on the parent's ground at eta 1. A child on the
        // parent's own channel (within 0.08 of it) takes that channel's bed there exactly, so
        // beds keep falling along it; the two rules meet smoothly by 0.16.
        let side_at = |x: P2, pk: usize| -> Option<(f64, f64)> {
            let xp = [x[0] * 0.5, x[1] * 0.5];
            let (fl, d) = par.eval(xp, pr.floor_k)?;
            let hgt = par.grad_at(xp) * par.cell_m * d;
            Some(match par.own(pk, xp) {
                Some((bd, od)) if od < 0.16 => {
                    let t = ((0.16 - od) / 0.08).clamp(0.0, 1.0);
                    (fl + (bd - fl) * t, hgt * (1.0 - t))
                }
                _ => (fl, hgt),
            })
        };
        let mut exit_at: Vec<Option<(f64, f64)>> = vec![None; n];
        let mut head_at: Vec<Option<(f64, f64)>> = vec![None; n];
        for bl in &blocks {
            for q in 0..4 {
                let k = bl.kids[q];
                if bl.recv[q].is_some() {
                    let (i, j) = (a + (k % w) as i64, b + (k / w) as i64);
                    let out = river::out_dir(lv.grid.drain[k]);
                    let canon = channel::canonical(face, l, i, j, out);
                    let e = channel::edge_point(out, lv.grid.cross[k].flip(canon).s);
                    exit_at[k] = side_at([i as f64 + e[0], j as f64 + e[1]], bl.pk);
                }
                if let Some(x) = heads[k] {
                    head_at[k] = side_at(x, bl.pk);
                }
            }
        }

        // Each cell's mean distance to its nearest channel does not depend on the beds.
        let quarter = |k: usize, q: usize| {
            [
                a as f64 + (k % w) as f64 + 0.25 + 0.5 * (q & 1) as f64,
                b as f64 + (k / w) as f64 + 0.25 + 0.5 * (q >> 1) as f64,
            ]
        };

        // The side gradient: each block's children share out `share` of the parent's rise over
        // their own mean distance to a channel (which does not depend on the beds); the blocks'
        // gradients are subdivided smoothly, and capped.
        lv.bed.fill(0.0);
        lv.profiles(eps, &vec![0.0; n]);
        for k in 0..n {
            let (mut dd, mut ok) = (0.0, true);
            for q in 0..4 {
                match lv.eval(quarter(k, q), pr.floor_k) {
                    Some((_, d)) => dd += 0.25 * d,
                    None => ok = false,
                }
            }
            if ok {
                lv.dist[k] = dd;
            }
        }
        lv.bed.fill(f64::NAN);
        let mut y = vec![0.0; np];
        for bl in &blocks {
            let dm: f64 = bl.kids.iter().map(|&k| lv.dist[k]).sum::<f64>() * 0.25;
            y[bl.pk] = (pr.share * par.rise[bl.pk] / (dm.max(0.05) * s)).min(pr.max_grad);
        }
        let smooth = |y: &[f64], k: usize| {
            let (ci, cj) = (a + (k % w) as i64, b + (k / w) as i64);
            let (pi, pj) = (ci >> 1, cj >> 1);
            let ni = if ci & 1 == 0 { pi - 1 } else { pi + 1 };
            let nj = if cj & 1 == 0 { pj - 1 } else { pj + 1 };
            0.5625 * y[pclamp(pi, pj)]
                + 0.1875 * y[pclamp(ni, pj)]
                + 0.1875 * y[pclamp(pi, nj)]
                + 0.0625 * y[pclamp(ni, nj)]
        };
        lv.grad = (0..n).map(|k| smooth(&y, k)).collect();

        // Beds and profiles for an incision share per parent, then every block's mean floor and
        // mean rise (side gradient x distance) over its children's quarter points.
        let mut head_bed = vec![0.0; n];
        let mut flat = 0;
        let mut lay = |lv: &mut Level, eta: &[f64]| -> Vec<Option<(f64, f64)>> {
            for bl in &blocks {
                let exit_bed = par.bed[bl.pk];
                for &q in &bl.order {
                    let k = bl.kids[q];
                    // One control per block, subdivided smoothly: above zero it is the incision
                    // share of the new channels; below zero the new channels start level with
                    // what they join and every bed in the block is drawn toward the bed the
                    // block leaves by (its channels fall early and run low).
                    let u = smooth(eta, k);
                    let (e, keep) = (u.max(0.0), 1.0 - (-u).clamp(0.0, 1.0));
                    let place = |(f, hgt): (f64, f64)| exit_bed + keep * (f + e * hgt - exit_bed);
                    lv.bed[k] = match bl.recv[q] {
                        None => exit_bed,
                        Some(r) => {
                            let below = lv.bed[bl.kids[r]] + eps;
                            exit_at[k].map_or(below, place).max(below)
                        }
                    };
                    head_bed[k] = head_at[k].map_or(lv.bed[k] + eps, place);
                }
            }
            flat = lv.profiles(eps, &head_bed);
            blocks
                .iter()
                .map(|bl| {
                    let (mut fl, mut rise) = (0.0, 0.0);
                    for &k in &bl.kids {
                        for q in 0..4 {
                            let (f, d) = lv.eval(quarter(k, q), pr.floor_k)?;
                            fl += f / 16.0;
                            rise += lv.grad[k] * s * d / 16.0;
                        }
                    }
                    Some((fl, rise))
                })
                .collect()
        };

        // Solve the incision per block by the secant rule: the block's mean floor rises with it.
        let (ea, eb) = (0.1, 0.5);
        let ma = lay(&mut lv, &vec![ea; np]);
        let mb = lay(&mut lv, &vec![eb; np]);
        let mut eta = vec![ea; np];
        let mut prev: Vec<(f64, f64)> = vec![(0.0, 0.0); blocks.len()];
        for (n, bl) in blocks.iter().enumerate() {
            let (Some((fa, rise)), Some((fb, _))) = (ma[n], mb[n]) else { continue };
            let want = par.mean[bl.pk] - rise;
            let slope = (fb - fa) / (eb - ea);
            eta[bl.pk] = if slope > 1e-9 { (ea + (want - fa) / slope).clamp(-1.0, 1.0) } else { ea };
            prev[n] = (eb, fb);
        }
        for pass in 0..pr.passes.max(1) {
            let cur = lay(&mut lv, &eta);
            if pass + 1 == pr.passes.max(1) {
                break;
            }
            for (n, bl) in blocks.iter().enumerate() {
                let Some((f, rise)) = cur[n] else { continue };
                let want = par.mean[bl.pk] - rise;
                let (e0, f0) = prev[n];
                let e1 = eta[bl.pk];
                prev[n] = (e1, f);
                let slope = (f - f0) / (e1 - e0);
                if (e1 - e0).abs() > 1e-9 && slope > 1e-9 {
                    eta[bl.pk] = (e1 + (want - f) / slope).clamp(-1.0, 1.0);
                }
            }
        }

        // The means: floor + side gradient x distance, the block's gradients scaled by what the
        // solve left so the block has its parent's mean exactly. The scaled gradient is the
        // block's own from here on (its children share out the rise it gives), so nothing is
        // handed down as a mismatch. Only a block whose floors stand above its parent's mean
        // even with every bed drawn down cannot be met by a gradient; its remainder lifts it.
        let mut floor_k = vec![0.0; n];
        let mut solved = vec![false; n];
        let mut lifts = Vec::new();
        let mut clamped = 0usize;
        for bl in &blocks {
            let mut ok = true;
            for &k in &bl.kids {
                let mut fl = 0.0;
                for q in 0..4 {
                    match lv.eval(quarter(k, q), pr.floor_k) {
                        Some((f, _)) => fl += 0.25 * f,
                        None => ok = false,
                    }
                }
                floor_k[k] = fl;
            }
            if !ok {
                continue;
            }
            if eta[bl.pk] <= -1.0 || eta[bl.pk] >= 1.0 {
                clamped += 1;
            }
            let want = par.mean[bl.pk] - bl.kids.iter().map(|&k| floor_k[k]).sum::<f64>() * 0.25;
            let rise = bl.kids.iter().map(|&k| lv.grad[k] * lv.dist[k] * s).sum::<f64>() * 0.25;
            let dm = bl.kids.iter().map(|&k| lv.dist[k] * s).sum::<f64>() * 0.25;
            // Scale the gradients; where there is none to scale, add one.
            let (scale, add) = if want <= 0.0 {
                (0.0, 0.0)
            } else if rise > 1e-9 {
                (want / rise, 0.0)
            } else {
                (0.0, want / dm.max(1e-9))
            };
            let lift = want.min(0.0);
            lifts.push(lift.abs());
            for &k in &bl.kids {
                lv.grad[k] = lv.grad[k] * scale + add;
                lv.mean[k] = floor_k[k] + lv.grad[k] * s * lv.dist[k] + lift;
                lv.rise[k] = (lv.mean[k] - floor_k[k]).max(0.0);
                solved[k] = true;
            }
        }
        // Cells outside the solve (sea, coast, window edge): the cascade's value.
        for k in 0..n {
            if !solved[k] {
                lv.mean[k] = lv.grid.elev[k];
            }
        }

        // Report.
        let mut rep = Report { level: l, ..Default::default() };
        let (mut grads, mut fills) = (Vec::new(), Vec::new());
        let (mut drains, mut bad) = (0usize, 0usize);
        for k in 0..n {
            if !solved[k] {
                continue;
            }
            grads.push(lv.grad[k]);
            fills.push(lv.mean[k] - lv.bed[k]);
            let (di, dj) = STEP[river::out_dir(lv.grid.drain[k])];
            if let Some(r) = at(a + (k % w) as i64 + di, b + (k / w) as i64 + dj)
                && solved[r]
            {
                drains += 1;
                if lv.mean[k] <= lv.mean[r] {
                    bad += 1;
                }
            }
        }
        for bl in &blocks {
            if bl.kids.iter().all(|&k| solved[k]) {
                let m: f64 = bl.kids.iter().map(|&k| lv.mean[k]).sum::<f64>() * 0.25;
                rep.mean_err = rep.mean_err.max((m - par.mean[bl.pk]).abs());
            }
        }
        rep.grad_p50 = median(grads);
        rep.fill_p50 = median(fills);
        rep.eta_p50 = median(blocks.iter().map(|bl| eta[bl.pk]).collect());
        rep.clamped = clamped as f64 / lifts.len().max(1) as f64;
        rep.lifted = lifts.iter().filter(|&&x| x > 0.0).count() as f64 / lifts.len().max(1) as f64;
        rep.lift_max = lifts.iter().copied().fold(0.0, f64::max);
        rep.not_above = bad as f64 / drains.max(1) as f64;
        rep.flat = flat as f64 / drains.max(1) as f64;
        reports.push(rep);
        levels.push(lv);
    }
    (levels, reports)
}

/// The window's heights from the last level of `build`.
pub fn window_of(lv: &Level, i0: i64, j0: i64, side: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(side * side);
    for j in j0..j0 + side as i64 {
        for i in i0..i0 + side as i64 {
            out.push(lv.mean[lv.idx(i, j).expect("inside the built window")]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relief;

    /// What the prototype holds: every block keeps its parent's mean (I3), and the ground
    /// drains (closed hollows well under the cascade's on the same window).
    #[test]
    fn means_hold_and_the_ground_drains() {
        let g = Global::generate(1);
        let (level, side) = (7u8, 128usize);
        let cell = cube::cell_at(0, 20415);
        let s = 1i64 << level;
        let (i0, j0) = (cell.i as i64 * s + s / 2 - side as i64 / 2, cell.j as i64 * s + s / 2 - side as i64 / 2);
        let (levels, reports) = build(&g, &Params::default(), cell.face, level, i0, j0, side);
        for r in &reports {
            assert!(r.mean_err < 1e-6, "level {}: a block is {} m off its parent's mean", r.level, r.mean_err);
        }
        let h = window_of(levels.last().unwrap(), i0, j0, side);
        let share = |h: &[f64]| {
            relief::hollows(h, side, side, 2.0).iter().filter(|&&b| b).count() as f64 / (side * side) as f64
        };
        let before = cascade::window(&g, cell.face, level, i0, j0, side, side);
        let (ours, theirs) = (share(&h), share(&before.elev));
        assert!(ours < 0.03, "hollows cover {ours:.3} of the ground");
        assert!(ours < 0.5 * theirs, "hollows {ours:.3} against the cascade's {theirs:.3}");
    }
}

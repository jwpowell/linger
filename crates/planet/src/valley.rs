//! Valleys from carried floors and shared heights (decision 0027, prototype, not adopted):
//! relief drawn from the drainage network so that it drains by construction, keeps every
//! parent's mean, and meets across every cell line.
//!
//! Three things go down the levels. A cell's mean is what the map shows and what the promise
//! constrains (I3). Its bed is the height of its channel where the channel leaves the cell; beds
//! fall along the flow by construction and are never corrected. And every lattice point carries
//! a height shared by the cells around it, which never changes once set.
//!
//! The ground inside a cell runs between what it is given on its boundary and its own channels.
//! Along each edge the height is a line between the two corner heights, notched down to the bed
//! where a channel crosses: both cells of the edge hold the same corners and the same bed, so
//! they agree on it exactly. Inside, the ground is the inverse-distance mean of the nearest
//! points of the cell's channel curves (at their beds) and of its four edges (at their
//! heights). One number per block of four children, the weight of the edges against the
//! channels, is solved so the children average to their parent: a low weight gives wide floors
//! under thin walls, a high one a plateau cut by gorges. It changes nothing on the block's
//! boundary, which is why two blocks solved apart still meet.
//!
//! New lattice points take the parent's ground there, raised by a share of its height above the
//! parent's channels (new channels cut below the parent's ground, so what stands between them
//! must stand above it). New channels start cut into the parent's ground by a share of the same
//! height.
//!
//! The first prototype (commit 6970a37) had no shared heights: each side of a divide was built
//! from its own block and they did not meet (a median 296 m step across a level-1 line).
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
    /// A new lattice point stands above the parent's ground there by this share of the ground's
    /// height above the parent's channels.
    pub raise: f64,
    /// A new channel's bed stands this share of the way up from the parent's channels to the
    /// parent's ground.
    pub cut: f64,
    /// Level-0 fill (mean above the valley floor) as a multiple of the global pass's roughness,
    /// and its largest share of the mean (the Alps stand about 60% of their mean height above
    /// their main valley floors).
    pub fill0: f64,
    pub fill_max: f64,
    /// Where a level-0 channel crosses into the next cell, its bed stands this share of the way
    /// up from that cell's valley floor to its own.
    pub exit0: f64,
    /// A level-0 lattice point stands this multiple of a cell's fill above the cell's mean, for
    /// the highest of the cells around it.
    pub top0: f64,
    /// Least fall along a channel (rise over run).
    pub min_slope: f64,
    /// Exponent of the inverse-distance weights: 1 gives straight slopes between a channel and a
    /// crest, more gives flat floors and round crests.
    pub power: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            raise: 1.0,
            cut: 0.5,
            fill0: 3.0,
            fill_max: 0.75,
            exit0: 0.25,
            top0: 1.0,
            min_slope: 1.0e-4,
            power: 1.0,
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
    /// Where a channel crosses each edge (along the edge, 0 to 1), by direction.
    xs: [Option<f64>; 4],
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

/// Bounds of the edge weight.
const LAM_MIN: f64 = 1.0e-3;
const LAM_MAX: f64 = 1.0e3;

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
    /// Shared heights at lattice points, (w + 1) x (h + 1): point (x, y) is the low corner of
    /// cell (x, y).
    pub top: Vec<f64>,
    /// The weight of a cell's edges against its channels (its block's).
    pub lam: Vec<f64>,
    /// The bed at each edge's crossing, by direction; NaN where nothing crosses.
    notch: Vec<[f64; 4]>,
    geo: Vec<Option<Geo>>,
    prof: Vec<Option<Prof>>,
}

impl Level {
    fn new(level: u8, grid: Grid, cell_m: f64) -> Level {
        let (n, nv) = (grid.w * grid.h, (grid.w + 1) * (grid.h + 1));
        Level {
            level,
            grid,
            cell_m,
            mean: vec![0.0; n],
            bed: vec![f64::NAN; n],
            top: vec![f64::NAN; nv],
            lam: vec![1.0; n],
            notch: vec![[f64::NAN; 4]; n],
            geo: vec![None; n],
            prof: vec![None; n],
        }
    }

    fn idx(&self, i: i64, j: i64) -> Option<usize> {
        let (x, y) = (i - self.grid.i0, j - self.grid.j0);
        (x >= 0 && y >= 0 && x < self.grid.w as i64 && y < self.grid.h as i64)
            .then(|| y as usize * self.grid.w + x as usize)
    }

    fn vtx(&self, x: usize, y: usize) -> usize {
        y * (self.grid.w + 1) + x
    }

    /// The two lattice points of edge `d` of cell `k`, in the order `s` runs along it.
    fn ends(&self, k: usize, d: usize) -> (usize, usize) {
        let (x, y) = (k % self.grid.w, k / self.grid.w);
        match d {
            0 => (self.vtx(x + 1, y), self.vtx(x + 1, y + 1)),
            1 => (self.vtx(x, y), self.vtx(x, y + 1)),
            2 => (self.vtx(x, y + 1), self.vtx(x + 1, y + 1)),
            _ => (self.vtx(x, y), self.vtx(x + 1, y)),
        }
    }

    /// The height at `s` along edge `d` of cell `k`: a line between its two lattice points,
    /// through the bed at the crossing if a channel crosses. The cell across the edge gets the
    /// same.
    fn edge_h(&self, k: usize, d: usize, s: f64) -> f64 {
        let (v0, v1) = self.ends(k, d);
        let (t0, t1) = (self.top[v0], self.top[v1]);
        let b = self.notch[k][d];
        match self.geo[k].and_then(|g| g.xs[d]) {
            Some(sc) if !b.is_nan() => {
                if s <= sc {
                    t0 + (b - t0) * (s / sc)
                } else {
                    b + (t1 - b) * ((s - sc) / (1.0 - sc))
                }
            }
            _ => t0 + (t1 - t0) * s,
        }
    }

    /// At `q` (cell `k`'s unit square): the summed weights and weighted heights of its channels,
    /// then of its edges. The ground is (wcv + lam x wev) / (wc + lam x we).
    fn parts(&self, k: usize, q: P2, power: f64) -> Option<[f64; 4]> {
        let (g, p) = (self.geo[k].as_ref()?, self.prof[k].as_ref()?);
        let wt = |d: f64| 1.0 / (d.max(0.0).powf(power) + 1e-9);
        let (t, d) = g.stem.nearest(q);
        let w = wt(d);
        let (mut wc, mut wcv) = (w, w * p.stem_bed(t));
        for n in 0..g.n_tribs {
            let (t, d) = g.tribs[n].0.nearest(q);
            let (b0, b1) = p.tribs[n];
            let w = wt(d);
            wc += w;
            wcv += w * (b0 + (b1 - b0) * t);
        }
        let (mut we, mut wev) = (0.0, 0.0);
        for d in 0..4 {
            let (dist, s) = match d {
                0 => (1.0 - q[0], q[1]),
                1 => (q[0], q[1]),
                2 => (1.0 - q[1], q[0]),
                _ => (q[1], q[0]),
            };
            let w = wt(dist);
            we += w;
            wev += w * self.edge_h(k, d, s.clamp(0.0, 1.0));
        }
        Some([wc, wcv, we, wev])
    }

    /// At `q` of cell `k`: the height of its channels alone (their inverse-distance mean), and
    /// the ground.
    fn ground(&self, k: usize, q: P2, power: f64) -> Option<(f64, f64)> {
        let [wc, wcv, we, wev] = self.parts(k, q, power)?;
        let l = self.lam[k];
        Some((wcv / wc, (wcv + l * wev) / (wc + l * we)))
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
                let mut xs: [Option<f64>; 4] = std::array::from_fn(|d| cin.entries[d].map(|e| e.s));
                xs[cin.out] = Some(cin.exit.s);
                self.geo[k] = Some(Geo { stem: cv.stem, main: cin.main.map(|m| m.0), tribs, n_tribs: cv.n_tribs, xs });
            }
        }
        heads
    }

    /// Bed profiles and edge notches from the beds: a stem runs from where its main inflow
    /// enters (the upstream cell's bed) or its head (`head_bed`) to its own bed, and passes each
    /// junction no higher than the tributary arrives. Then every lattice point is kept no lower
    /// than the beds crossing the edges that meet at it, so no channel crosses an edge over a
    /// hump. Returns the entries found no higher than the cell they enter.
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
            let mut notch = [f64::NAN; 4];
            notch[river::out_dir(self.grid.drain[k])] = b_out;
            let mut nb = |d: usize| {
                let b = self.bed[(k as i64 + STEP[d].1 * w + STEP[d].0) as usize];
                notch[d] = b;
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
            self.notch[k] = notch;
        }
        for k in 0..self.geo.len() {
            if self.prof[k].is_none() {
                continue;
            }
            for d in 0..4 {
                let b = self.notch[k][d];
                if b.is_nan() {
                    continue;
                }
                let (v0, v1) = self.ends(k, d);
                self.top[v0] = self.top[v0].max(b);
                self.top[v1] = self.top[v1].max(b);
            }
        }
        flat
    }
}

/// The edge weight and the shift left over, so that the mean over `pts` (as `Level::parts`) of
/// the ground is `want`. The mean rises with the weight wherever edges stand above channels;
/// outside what the bounds reach, the remainder is a shift of the whole block.
fn solve(pts: &[[f64; 4]], want: f64) -> (f64, f64) {
    let mean = |l: f64| pts.iter().map(|p| (p[1] + l * p[3]) / (p[0] + l * p[2])).sum::<f64>() / pts.len() as f64;
    let (lo, hi) = (mean(LAM_MIN), mean(LAM_MAX));
    if lo >= hi || lo.is_nan() || hi.is_nan() {
        return (1.0, want - mean(1.0));
    }
    if want <= lo {
        return (LAM_MIN, want - lo);
    }
    if want >= hi {
        return (LAM_MAX, want - hi);
    }
    let (mut a, mut b) = (LAM_MIN.ln(), LAM_MAX.ln());
    for _ in 0..48 {
        let m = 0.5 * (a + b);
        if mean(m.exp()) < want {
            a = m;
        } else {
            b = m;
        }
    }
    let l = (0.5 * (a + b)).exp();
    (l, want - mean(l))
}

/// What a level's build reports.
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    pub level: u8,
    /// Median edge weight and fill (mean less own bed, m) over solved land.
    pub lam_p50: f64,
    pub fill_p50: f64,
    /// Share of blocks whose weight hit its low and its high bound.
    pub at_min: f64,
    pub at_max: f64,
    /// Share of blocks shifted by more than a metre to meet the mean, and the largest shift (m).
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
    let pw = pr.power;
    // The sixteen points a block's mean is taken over: the quarter points of its four children,
    // child by child.
    let quarter = |q: usize| [0.25 + 0.5 * (q & 1) as f64, 0.25 + 0.5 * (q >> 1) as f64];

    // Level 0.
    let (floor0, bed0) = floors0(g, pr);
    let (a, b, w, h) = span(0);
    let grid = cascade::window(g, face, 0, a, b, w, h);
    let n = w * h;
    let k0 = |k: usize| cube::index(cube::wrap(face, 0, a + (k % w) as i64, b + (k / w) as i64));
    let s0 = cell_m(0);
    let mut lv = Level::new(0, grid, s0);
    lv.mean = lv.grid.elev.clone();
    lv.bed = (0..n).map(|k| bed0[k0(k)]).collect();
    // A level-0 lattice point stands above the highest of the cells around it.
    for y in 0..=h {
        for x in 0..=w {
            let mut t = f64::NEG_INFINITY;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                if x < dx || y < dy || x - dx >= w || y - dy >= h {
                    continue;
                }
                let k = (y - dy) * w + x - dx;
                let (m, f) = (lv.mean[k].max(0.0), floor0[k0(k)]);
                t = t.max(if f.is_nan() { m } else { m + pr.top0 * (m - f).max(0.0) });
            }
            let v = lv.vtx(x, y);
            lv.top[v] = t;
        }
    }
    lv.curves(seed);
    // A level-0 head starts half way up from its bed to its mean.
    let head0: Vec<f64> = (0..n).map(|k| 0.5 * (lv.bed[k] + lv.mean[k])).collect();
    lv.profiles(pr.min_slope * s0, &head0);
    for k in 0..n {
        let pts: Option<Vec<[f64; 4]>> = (0..16)
            .map(|q| {
                let (c, p) = (quarter(q / 4), quarter(q % 4));
                lv.parts(k, [c[0] - 0.25 + 0.5 * p[0], c[1] - 0.25 + 0.5 * p[1]], pw)
            })
            .collect();
        if let Some(pts) = pts {
            lv.lam[k] = solve(&pts, lv.mean[k]).0;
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
        let (pw_, ph) = (par.grid.w as i64, par.grid.h as i64);
        let mut lv = Level::new(l, grid, s);
        let heads = lv.curves(seed);

        // Lattice points. One the parent has keeps its height. A new one takes the parent's
        // ground there (on a parent's edge that is the edge's height, the same from both
        // cells), raised by a share of its height above the parent's channels.
        let pcell = |i: i64, j: i64| par.idx(i, j).filter(|&k| par.geo[k].is_some() && par.prof[k].is_some());
        for y in 0..=h {
            for x in 0..=w {
                let (vx, vy) = (a + x as i64, b + y as i64);
                let v = lv.vtx(x, y);
                if vx & 1 == 0 && vy & 1 == 0 {
                    lv.top[v] = par.top[par.vtx((vx / 2 - par.grid.i0) as usize, (vy / 2 - par.grid.j0) as usize)];
                    continue;
                }
                let around: [Option<(i64, i64, P2)>; 2] = if vx & 1 == 1 && vy & 1 == 1 {
                    [Some((vx >> 1, vy >> 1, [0.5, 0.5])), None]
                } else if vx & 1 == 1 {
                    [Some((vx >> 1, vy / 2 - 1, [0.5, 1.0])), Some((vx >> 1, vy / 2, [0.5, 0.0]))]
                } else {
                    [Some((vx / 2 - 1, vy >> 1, [1.0, 0.5])), Some((vx / 2, vy >> 1, [0.0, 0.5]))]
                };
                let (mut ground, mut rise, mut nr, mut fall, mut nf) = (None, 0.0, 0, 0.0, 0);
                for (i, j, q) in around.into_iter().flatten() {
                    if let Some(k) = pcell(i, j) {
                        let (f, gr) = par.ground(k, q, pw).unwrap();
                        ground.get_or_insert(gr);
                        rise += (gr - f).max(0.0);
                        nr += 1;
                    } else if let Some(k) = par.idx(i, j) {
                        fall += par.mean[k];
                        nf += 1;
                    }
                }
                // Only a block's centre is raised: a point on a parent's edge is on a line both
                // cells already agree on.
                let centre = vx & 1 == 1 && vy & 1 == 1;
                lv.top[v] = match ground {
                    Some(gr) if centre => gr + pr.raise * rise / nr as f64,
                    Some(gr) => gr,
                    None => fall / nf.max(1) as f64,
                };
            }
        }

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
            for px in 0..pw_ {
                let pk = (py * pw_ + px) as usize;
                if !river::drains(par.grid.drain[pk]) || par.bed[pk].is_nan() || par.prof[pk].is_none() {
                    continue;
                }
                let (pi, pj) = (par.grid.i0 + px, par.grid.j0 + py);
                let kids: [Option<usize>; 4] =
                    std::array::from_fn(|q| at(2 * pi + (q & 1) as i64, 2 * pj + (q >> 1) as i64));
                if kids.iter().any(|k| k.is_none_or(|k| !river::drains(lv.grid.drain[k]) || lv.geo[k].is_none())) {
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

        // Beds. The child a block leaves by keeps the parent's bed. Every other child's channel
        // is cut into the parent's ground where it leaves the child: on the parent's own channel
        // that is the channel's bed there, so beds keep falling along it; off it, a new channel
        // starts part of the way up the valley side. Heads start the same way.
        let mut head_bed = vec![0.0; n];
        for bl in &blocks {
            let (pi, pj) = (par.grid.i0 + (bl.pk as i64 % pw_), par.grid.j0 + (bl.pk as i64 / pw_));
            let cut_at = |x: P2| -> Option<f64> {
                let q = [(x[0] * 0.5 - pi as f64).clamp(0.0, 1.0), (x[1] * 0.5 - pj as f64).clamp(0.0, 1.0)];
                let (f, gr) = par.ground(bl.pk, q, pw)?;
                Some(f + pr.cut * (gr - f))
            };
            for &q in &bl.order {
                let k = bl.kids[q];
                lv.bed[k] = match bl.recv[q] {
                    None => par.bed[bl.pk],
                    Some(r) => {
                        let below = lv.bed[bl.kids[r]] + eps;
                        let (i, j) = (a + (k % w) as i64, b + (k / w) as i64);
                        let out = river::out_dir(lv.grid.drain[k]);
                        let canon = channel::canonical(face, l, i, j, out);
                        let e = channel::edge_point(out, lv.grid.cross[k].flip(canon).s);
                        cut_at([i as f64 + e[0], j as f64 + e[1]]).map_or(below, |x| x.max(below))
                    }
                };
                head_bed[k] = heads[k].and_then(cut_at).map_or(lv.bed[k] + eps, |x| x.max(lv.bed[k] + eps));
            }
        }
        let flat = lv.profiles(eps, &head_bed);

        // The means: one edge weight per block so its children average to the parent.
        let mut solved = vec![false; n];
        let mut lifts = Vec::new();
        let (mut at_min, mut at_max) = (0usize, 0usize);
        for bl in &blocks {
            let pts: Option<Vec<[f64; 4]>> = (0..16).map(|q| lv.parts(bl.kids[q / 4], quarter(q % 4), pw)).collect();
            let Some(pts) = pts else { continue };
            let (lam, lift) = solve(&pts, par.mean[bl.pk]);
            at_min += usize::from(lam <= LAM_MIN);
            at_max += usize::from(lam >= LAM_MAX);
            lifts.push(lift.abs());
            for (c, &k) in bl.kids.iter().enumerate() {
                let m: f64 =
                    pts[c * 4..c * 4 + 4].iter().map(|p| (p[1] + lam * p[3]) / (p[0] + lam * p[2])).sum::<f64>() * 0.25;
                lv.mean[k] = m + lift;
                lv.lam[k] = lam;
                solved[k] = true;
            }
        }
        // Cells outside the solve (sea, coast, window edge): the cascade's value.
        for k in 0..n {
            if !solved[k] {
                lv.mean[k] = lv.grid.elev[k];
                lv.bed[k] = f64::NAN;
                lv.prof[k] = None;
            }
        }

        // Report.
        let mut rep = Report { level: l, ..Default::default() };
        let (mut lams, mut fills) = (Vec::new(), Vec::new());
        let (mut drains, mut bad) = (0usize, 0usize);
        for k in 0..n {
            if !solved[k] {
                continue;
            }
            lams.push(lv.lam[k]);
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
        let nb = lifts.len().max(1) as f64;
        rep.lam_p50 = median(lams);
        rep.fill_p50 = median(fills);
        rep.at_min = at_min as f64 / nb;
        rep.at_max = at_max as f64 / nb;
        rep.lifted = lifts.iter().filter(|&&x| x > 1.0).count() as f64 / nb;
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

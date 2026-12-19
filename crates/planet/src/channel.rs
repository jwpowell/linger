//! Channel geometry (decision 0025, step 2): where water runs inside a cell, as a curve.
//!
//! Cells say which way water goes (`river` drainage flags); the curves say where it runs, so no
//! channel follows a grid line. Every draining cell carries one crossing: the point on its out
//! edge where its channel leaves (`s`, 0 to 1 along the edge) and the channel's lean there (the
//! sine of its angle from the edge normal). Inside a cell the channel is a cubic from the
//! crossing it enters by (or a head point) to the one it leaves by, tangent to the flow at both;
//! tributaries are cubics from their crossing to the nearest point of the main curve.
//!
//! Crossings are stored canonically, so a cell reads its neighbour's crossing in its own frame
//! across face edges as well: along an edge inside one face, `s` runs the face's way; along a face
//! edge it runs the way of increasing x + y + z along that cube edge, which both faces agree on.
//!
//! Local coordinates: the cell is the unit square, x along the face's i, y along j. Children are
//! the quadrants, numbered y * 2 + x as in `river`.

use crate::cube;
use crate::river::STEP;

pub type P2 = [f64; 2];

/// Crossings stay this far from a cell's corners (fraction of the edge).
pub const S_MIN: f64 = 0.15;
pub const S_MAX: f64 = 0.85;
/// Largest lean (sine of the angle from the edge normal), so a channel never runs along an edge.
pub const LEAN_MAX: f64 = 0.6;
/// Tangent length of the cubics as a fraction of their chord.
const TENSION: f64 = 1.0;

/// A crossing: position along an edge and lean, in a cell's local frame or canonical.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Crossing {
    pub s: f64,
    pub lean: f64,
}

impl Crossing {
    /// Clamp into the allowed range. A canonical `s` of exactly one half would put the crossing
    /// on the child boundary, where the two sides of a flipped edge could pick different
    /// children; it moves off by one ulp (1 - s is exact near a half, so both sides agree).
    pub fn clamped(s: f64, lean: f64) -> Crossing {
        let mut s = s.clamp(S_MIN, S_MAX);
        if s == 0.5 {
            s = 0.5 + f64::EPSILON;
        }
        Crossing { s, lean: lean.clamp(-LEAN_MAX, LEAN_MAX) }
    }

    /// From canonical to local or back. Only stored canonical values are flipped, once; the
    /// child a crossing lies in always swaps, so both sides of a flipped edge agree (`clamped`).
    pub fn flip(self, canonical: bool) -> Crossing {
        if canonical { self } else { Crossing { s: 1.0 - self.s, lean: -self.lean } }
    }

    /// The child (0 or 1 along the edge) this crossing lies in, from a local `s`.
    pub fn half(self) -> usize {
        (self.s >= 0.5) as usize
    }
}

/// A crossing position placed by hash (`u` uniform in [0, 1)): in [0.2, 0.42] or [0.58, 0.8],
/// never near the middle, where a channel crossing straight through would run along the line
/// between the children.
pub fn hashed_s(u: f64) -> f64 {
    if u < 0.5 { 0.2 + 0.44 * u } else { 0.58 + 0.44 * (u - 0.5) }
}

/// Whether local `s` along edge `d` of cell (i, j) of `face` at `level` runs canonically. The cell
/// must be on `face` (0 <= i, j < cells per edge).
pub fn canonical(face: u8, level: u8, i: i64, j: i64, d: usize) -> bool {
    let n = cube::cells_per_edge(level) as i64;
    let (ni, nj) = (i + STEP[d].0, j + STEP[d].1);
    if (0..n).contains(&ni) && (0..n).contains(&nj) {
        return true;
    }
    cube::along_positive(face, d)
}

fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(a: P2, k: f64) -> P2 {
    [a[0] * k, a[1] * k]
}
pub fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
pub fn len(a: P2) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P2) -> P2 {
    let l = len(a);
    if l > 0.0 { mul(a, 1.0 / l) } else { [0.0, 0.0] }
}

/// The point at `s` along edge `d` of the unit cell.
pub fn edge_point(d: usize, s: f64) -> P2 {
    match d {
        0 => [1.0, s],
        1 => [0.0, s],
        2 => [s, 1.0],
        _ => [s, 0.0],
    }
}

/// Outward normal of edge `d`.
pub fn outward(d: usize) -> P2 {
    [STEP[d].0 as f64, STEP[d].1 as f64]
}

/// The direction `s` grows along edge `d`.
pub fn along(d: usize) -> P2 {
    if d < 2 { [0.0, 1.0] } else { [1.0, 0.0] }
}

/// Flow direction at a crossing of edge `d` with `lean`: out of the cell if `leaving`, else in.
pub fn flow_dir(d: usize, lean: f64, leaving: bool) -> P2 {
    let n = if leaving { outward(d) } else { mul(outward(d), -1.0) };
    add(mul(n, (1.0 - lean * lean).max(0.0).sqrt()), mul(along(d), lean))
}

/// A cubic Bézier.
#[derive(Clone, Copy, Debug)]
pub struct Cubic {
    pub p: [P2; 4],
}

impl Cubic {
    /// From `a` leaving along unit `ta` to `b` arriving along unit `tb`.
    pub fn hermite(a: P2, ta: P2, b: P2, tb: P2) -> Cubic {
        let k = len(sub(b, a)) * TENSION / 3.0;
        Cubic { p: [a, add(a, mul(ta, k)), sub(b, mul(tb, k)), b] }
    }

    pub fn at(&self, t: f64) -> P2 {
        let u = 1.0 - t;
        let [a, b, c, d] = self.p;
        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        [w[0] * a[0] + w[1] * b[0] + w[2] * c[0] + w[3] * d[0], w[0] * a[1] + w[1] * b[1] + w[2] * c[1] + w[3] * d[1]]
    }

    /// Derivative.
    pub fn d(&self, t: f64) -> P2 {
        let u = 1.0 - t;
        let [a, b, c, d] = self.p;
        let w = [3.0 * u * u, 6.0 * u * t, 3.0 * t * t];
        let (e, f, g) = (sub(b, a), sub(c, b), sub(d, c));
        [w[0] * e[0] + w[1] * f[0] + w[2] * g[0], w[0] * e[1] + w[1] * f[1] + w[2] * g[1]]
    }

    /// Unit tangent, falling back to the chord where the derivative vanishes.
    pub fn tangent(&self, t: f64) -> P2 {
        let d = self.d(t);
        if len(d) > 1e-12 { unit(d) } else { unit(sub(self.p[3], self.p[0])) }
    }

    /// Power-basis coefficients of one coordinate: c(t) = ((a t + b) t + c) t + d.
    pub fn poly(&self, axis: usize) -> [f64; 4] {
        let [p0, p1, p2, p3] = self.p.map(|p| p[axis]);
        [p3 - p0 + 3.0 * (p1 - p2), 3.0 * (p0 - 2.0 * p1 + p2), 3.0 * (p1 - p0), p0]
    }

    /// The parameter of the nearest point to `q` and the distance to it: the best of NEAR_SAMPLES
    /// samples, then Newton steps on (B - q) · B' = 0 kept inside the bracketing samples.
    pub fn nearest(&self, q: P2) -> (f64, f64) {
        let (px, py) = (self.poly(0), self.poly(1));
        let pos = |t: f64| [cubic_at(&px, t), cubic_at(&py, t)];
        let d2 = |t: f64| {
            let p = pos(t);
            (p[0] - q[0]) * (p[0] - q[0]) + (p[1] - q[1]) * (p[1] - q[1])
        };
        let mut best = (0.0, f64::INFINITY);
        for k in 0..=NEAR_SAMPLES {
            let t = k as f64 / NEAR_SAMPLES as f64;
            let dd = d2(t);
            if dd < best.1 {
                best = (t, dd);
            }
        }
        let h = 1.0 / NEAR_SAMPLES as f64;
        let (lo, hi) = ((best.0 - h).max(0.0), (best.0 + h).min(1.0));
        let mut t = best.0;
        for _ in 0..4 {
            let p = pos(t);
            let (e, d1, dd1) = (sub(p, q), [cubic_d(&px, t), cubic_d(&py, t)], [cubic_dd(&px, t), cubic_dd(&py, t)]);
            let f = dot(e, d1);
            let fp = dot(d1, d1) + dot(e, dd1);
            if fp <= 0.0 {
                break;
            }
            t = (t - f / fp).clamp(lo, hi);
        }
        let dt = d2(t);
        if dt < best.1 { (t, dt.sqrt()) } else { (best.0, best.1.sqrt()) }
    }
}

/// Samples for the nearest-point search.
const NEAR_SAMPLES: usize = 16;

fn cubic_at(c: &[f64; 4], t: f64) -> f64 {
    ((c[0] * t + c[1]) * t + c[2]) * t + c[3]
}
fn cubic_d(c: &[f64; 4], t: f64) -> f64 {
    (3.0 * c[0] * t + 2.0 * c[1]) * t + c[2]
}
fn cubic_dd(c: &[f64; 4], t: f64) -> f64 {
    6.0 * c[0] * t + 2.0 * c[1]
}

/// Every t in [0, 1] where the cubic `c` (power basis) crosses `v`, in order: [0, 1] is cut at the
/// turning points into monotone pieces, and each piece whose ends straddle `v` is solved by
/// bisection to a 2^-12 bracket finished with one secant step. A touch without a crossing is
/// not a crossing. Pure f64 arithmetic in a fixed order, so the same on every run (P4).
fn crossings(c: &[f64; 4], end: f64, v: f64, out: &mut [f64; 3]) -> usize {
    // Turning points: roots of 3a t² + 2b t + c in (0, 1).
    let (qa, qb, qc) = (3.0 * c[0], 2.0 * c[1], c[2]);
    let mut cuts = [0.0, 1.0, 1.0, 1.0];
    let mut nc = 1;
    let mut add = |t: f64, cuts: &mut [f64; 4]| {
        if t > 0.0 && t < 1.0 {
            cuts[nc] = t;
            nc += 1;
        }
    };
    if qa.abs() > 1e-12 {
        let disc = qb * qb - 4.0 * qa * qc;
        if disc > 0.0 {
            let s = disc.sqrt();
            // The numerically stable pair of roots.
            let k = -0.5 * (qb + if qb >= 0.0 { s } else { -s });
            let (r0, r1) = (k / qa, if k != 0.0 { qc / k } else { k / qa });
            let (r0, r1) = if r0 <= r1 { (r0, r1) } else { (r1, r0) };
            add(r0, &mut cuts);
            add(r1, &mut cuts);
        }
    } else if qb.abs() > 1e-12 {
        add(-qc / qb, &mut cuts);
    }
    cuts[nc] = 1.0;
    // The ends exactly as the control points have them (the power basis rounds at t = 1).
    let f = |t: f64| {
        if t == 0.0 {
            c[3] - v
        } else if t == 1.0 {
            end - v
        } else {
            cubic_at(c, t) - v
        }
    };
    let mut n = 0;
    for w in 0..nc {
        let (mut a, mut b) = (cuts[w], cuts[w + 1]);
        let (mut fa, fb) = (f(a), f(b));
        if (fa >= 0.0) == (fb >= 0.0) {
            continue;
        }
        let sa = fa >= 0.0;
        let mut fb = fb;
        while b - a > 1.0 / 4096.0 {
            let m = 0.5 * (a + b);
            let fm = f(m);
            if (fm >= 0.0) == sa {
                (a, fa) = (m, fm);
            } else {
                (b, fb) = (m, fm);
            }
        }
        let t = if fb != fa { a - fa * (b - a) / (fb - fa) } else { 0.5 * (a + b) };
        out[n] = t.clamp(a, b);
        n += 1;
    }
    n
}

/// The quadrant (child) holding a point.
pub fn quadrant(p: P2) -> usize {
    (p[0] >= 0.5) as usize | ((p[1] >= 0.5) as usize) << 1
}

/// Where a curve passes from one quadrant to the next: the quadrants, the point and unit tangent.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub from: usize,
    pub to: usize,
    pub at: P2,
    pub dir: P2,
}

/// The quadrant the curve starts in and every step from quadrant to quadrant along it: where each
/// coordinate crosses one half, solved on the cubic itself (`crossings`), in order along the
/// curve (x first where both cross at once).
pub fn walk(c: &Cubic) -> (usize, Vec<Step>) {
    let start = quadrant(c.at(0.0));
    let (mut tx, mut ty) = ([0.0; 3], [0.0; 3]);
    let nx = crossings(&c.poly(0), c.p[3][0], 0.5, &mut tx);
    let ny = crossings(&c.poly(1), c.p[3][1], 0.5, &mut ty);
    let mut steps = Vec::with_capacity(nx + ny);
    let (mut a, mut b, mut q) = (0, 0, start);
    while a < nx || b < ny {
        let use_x = b >= ny || (a < nx && tx[a] <= ty[b]);
        let (t, axis) = if use_x {
            a += 1;
            (tx[a - 1], 0)
        } else {
            b += 1;
            (ty[b - 1], 1)
        };
        let to = q ^ (1 << axis);
        let mut at = c.at(t);
        // Exactly on the half line it crossed.
        at[axis] = 0.5;
        steps.push(Step { from: q, to, at, dir: c.tangent(t) });
        q = to;
    }
    (start, steps)
}

/// A path of quadrants through a block, each quadrant once, with the step leaving each quadrant
/// but the last (None where no curve gives it).
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub cells: Vec<usize>,
    pub steps: Vec<Option<Step>>,
}

impl Path {
    /// The walk of a curve as a path without loops: returning to a quadrant cuts the loop. Stops
    /// at the first quadrant `stop` accepts (after the start, unless the start is accepted too).
    pub fn of(c: &Cubic, stop: impl Fn(usize) -> bool) -> Path {
        let (start, steps) = walk(c);
        let mut p = Path { cells: vec![start], steps: Vec::new() };
        if stop(start) {
            return p;
        }
        for s in steps {
            debug_assert_eq!(*p.cells.last().unwrap(), s.from);
            if let Some(m) = p.cells.iter().position(|&q| q == s.to) {
                p.cells.truncate(m + 1);
                p.steps.truncate(m);
            } else {
                p.cells.push(s.to);
                p.steps.push(Some(s));
            }
            if stop(s.to) {
                break;
            }
        }
        p
    }

    pub fn last(&self) -> usize {
        *self.cells.last().unwrap()
    }

    /// Extend by one step to an adjacent quadrant, with no curve step.
    pub fn push(&mut self, q: usize) {
        self.cells.push(q);
        self.steps.push(None);
    }
}

/// A step's crossing as seen by the child it leaves: local position along that child's edge and
/// lean, clamped (internal edges lie inside one face, so local is canonical).
pub fn child_crossing(s: &Step) -> Crossing {
    let (fx, fy) = ((s.from & 1) as f64, (s.from >> 1) as f64);
    let d = dir_between(s.from, s.to);
    let local = [(s.at[0] - 0.5 * fx) * 2.0, (s.at[1] - 0.5 * fy) * 2.0];
    let pos = if d < 2 { local[1] } else { local[0] };
    Crossing::clamped(pos, dot(s.dir, along(d)))
}

/// The direction from quadrant `a` to adjacent quadrant `b`.
pub fn dir_between(a: usize, b: usize) -> usize {
    let (ax, ay) = ((a & 1) as i64, (a >> 1) as i64);
    let (bx, by) = ((b & 1) as i64, (b >> 1) as i64);
    match (bx - ax, by - ay) {
        (1, 0) => 0,
        (-1, 0) => 1,
        (0, 1) => 2,
        _ => 3,
    }
}

/// The curves of one draining cell, in its local frame.
#[derive(Clone, Copy, Debug)]
pub struct Curves {
    /// From the main entry crossing (or the head point) to the exit crossing.
    pub stem: Cubic,
    /// Tributaries: entry direction and curve to the stem.
    pub tribs: [(usize, Cubic); 3],
    pub n_tribs: usize,
}

/// A cell's channel inputs in its local frame.
pub struct CellIn {
    pub out: usize,
    pub exit: Crossing,
    /// Main entry: direction and crossing (local). None for a head.
    pub main: Option<(usize, Crossing)>,
    /// Where a head's channel starts.
    pub head: P2,
    /// Every entry's crossing (local), by direction.
    pub entries: [Option<Crossing>; 4],
}

impl CellIn {
    /// The stem and every tributary.
    pub fn curves(&self) -> Curves {
        let stem = stem(self);
        let mut c = Curves { stem, tribs: [(0, stem); 3], n_tribs: 0 };
        for d in 0..4 {
            if let Some(e) = self.entries[d]
                && self.main.map(|m| m.0) != Some(d)
            {
                c.tribs[c.n_tribs] = (d, tributary(&stem, d, e));
                c.n_tribs += 1;
            }
        }
        c
    }
}

pub fn stem(c: &CellIn) -> Cubic {
    let x = edge_point(c.out, c.exit.s);
    let tx = flow_dir(c.out, c.exit.lean, true);
    match c.main {
        Some((d, e)) => Cubic::hermite(edge_point(d, e.s), flow_dir(d, e.lean, false), x, tx),
        None => Cubic::hermite(c.head, unit(sub(x, c.head)), x, tx),
    }
}

/// A tributary entering by edge `d` at crossing `e` (local), joining `stem` at its nearest point.
pub fn tributary(stem: &Cubic, d: usize, e: Crossing) -> Cubic {
    let a = edge_point(d, e.s);
    let (t, _) = stem.nearest(a);
    Cubic::hermite(a, flow_dir(d, e.lean, false), stem.at(t), stem.tangent(t))
}

/// Distance from `q` to the curve (sampled as a polyline).
pub fn distance(c: &Cubic, q: P2) -> f64 {
    c.nearest(q).1
}

/// The stem's head point for a head cell: inside the exit child, away from its edges.
pub fn head_point(exit_child: usize, u: f64, v: f64) -> P2 {
    let (x, y) = ((exit_child & 1) as f64, (exit_child >> 1) as f64);
    [0.5 * x + 0.5 * (0.25 + 0.5 * u), 0.5 * y + 0.5 * (0.25 + 0.5 * v)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flipped_crossing_lies_in_the_other_child() {
        let below = f64::from_bits(0.5f64.to_bits() - 1);
        for s in [0.15, 0.3, 0.5, below, 0.4999, 0.85] {
            let c = Crossing::clamped(s, 0.2);
            assert_ne!(c.half(), c.flip(false).half(), "{s}");
        }
    }

    #[test]
    fn a_straight_stem_walks_two_quadrants() {
        let c = Cubic::hermite([0.0, 0.3], [1.0, 0.0], [1.0, 0.3], [1.0, 0.0]);
        let p = Path::of(&c, |_| false);
        assert_eq!(p.cells, vec![0, 1]);
        let x = child_crossing(p.steps[0].as_ref().unwrap());
        assert!((x.s - 0.6).abs() < 1e-9 && x.lean.abs() < 1e-9, "{x:?}");
    }

    /// The solved walk visits the quadrants a dense sampling of the curve visits, and its nearest
    /// point is no farther than the densely sampled one.
    #[test]
    fn solved_walk_and_nearest_match_dense_sampling() {
        let mut agree = 0;
        let n = 2000;
        for k in 0..n {
            let u = |m: u64| crate::det::unit(crate::det::hash(9, 0xC0, k, m as i64, 0, 0));
            let a = [u(0), u(1)];
            let b = [u(2), u(3)];
            let ang = |x: f64| [(x * std::f64::consts::TAU).cos(), (x * std::f64::consts::TAU).sin()];
            let c = Cubic::hermite(a, ang(u(4)), b, ang(u(5)));
            let (start, steps) = walk(&c);
            let mut seq = vec![start];
            seq.extend(steps.iter().map(|s| s.to));
            let mut dense = vec![quadrant(c.at(0.0))];
            for i in 1..=20000 {
                let q = quadrant(c.at(i as f64 / 20000.0));
                if q != *dense.last().unwrap() {
                    // A diagonal hop between samples: either order is fine, take the solved one.
                    if (q ^ dense.last().unwrap()).count_ones() == 2 {
                        dense.push(seq.get(dense.len()).copied().unwrap_or(q));
                    }
                    dense.push(q);
                }
            }
            agree += (seq == dense) as usize;
            assert_eq!(*seq.last().unwrap(), quadrant(c.p[3]), "walk ends where the curve does");
            let q = [u(6) * 1.4 - 0.2, u(7) * 1.4 - 0.2];
            let (_, d) = c.nearest(q);
            let dense_d = (0..=20000).map(|i| len(sub(c.at(i as f64 / 20000.0), q))).fold(f64::INFINITY, f64::min);
            assert!(d <= dense_d + 1e-6, "{k}: nearest {d} vs dense {dense_d}");
        }
        // Only touches finer than the dense step may differ.
        assert!(agree as f64 >= 0.995 * n as f64, "{agree} of {n} agree");
    }

    #[test]
    fn a_turn_crosses_by_adjacent_quadrants() {
        // In by the left edge high up, out by the bottom edge on the right: a diagonal journey.
        let c = Cubic::hermite([0.0, 0.8], [1.0, 0.0], [0.8, 0.0], [0.0, -1.0]);
        let p = Path::of(&c, |_| false);
        assert_eq!(*p.cells.first().unwrap(), 2);
        assert_eq!(p.last(), 1);
        for w in p.cells.windows(2) {
            assert_eq!((w[0] ^ w[1]).count_ones(), 1, "adjacent steps: {:?}", p.cells);
        }
    }
}

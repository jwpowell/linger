//! Rivers (M1: "A river traced at planet scale is the same river at 10 m: same course, same
//! direction, never uphill"). A river is decided where its catchment is visible, on the global
//! pass's 78 km lattice, and each finer level only sharpens it (docs/decisions/0023):
//!
//! - Every river cell carries flags: which of its four edge neighbours it flows into, and which
//!   flow into it. Level 0 takes them from the global drainage (cells whose discharge passes
//!   RIVER_MIN_DISCHARGE).
//! - A river cell's four children carry the river on a path from the child at the edge it enters
//!   by to the child at the edge it leaves by. Which child of the two along a shared edge is
//!   decided by the edge itself (a hash of the two cells' global indices), so both sides agree,
//!   across face edges too. A finer river never leaves its parent's cells: same course, same
//!   direction, by construction.
//! - Beds descend: each river child is set inside a band below its parent's elevation, ordered by
//!   its distance to the block's exit, and the block's other children are raised so the four still
//!   average to the parent exactly (I3). The band lies strictly between the midpoints to the
//!   upstream and downstream parents, so the bed falls across block boundaries as well as within
//!   them: never uphill, at any level.
//!
//! Directions are the face-frame steps of `cube::neighbours4`: 0 +i, 1 -i, 2 +j, 3 -j. Flags are
//! always in the cell's own face frame; a block only reads its own parent's flags (same face),
//! never a neighbour's, so no flag is ever read in another face's frame.

use crate::cube;
use crate::det;

/// A cell on a river.
pub const RIVER: u8 = 0x80;
/// A land cell with a drainage direction: every land cell at every level (decision 0025).
pub const DRAIN: u8 = 0x40;
/// Bits 0-1: the direction the water leaves by.
pub const OUT_MASK: u8 = 0x03;
/// Bits 2-5: directions water enters by (bit 2 + d).
pub const IN_SHIFT: u8 = 2;

/// Discharge (m³/yr of precipitation over the catchment) from which a cell carries a river:
/// about 800 m³/s, a large river. Decided at level 0; a finer cell is a river where the flow it
/// carries passes this, which only happens inside a level-0 river cell.
pub const RIVER_MIN_DISCHARGE: f64 = 2.5e10;

pub const STEP: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

const T_EDGE: u64 = 201;
const T_BEND: u64 = 203;

pub fn is_river(f: u8) -> bool {
    f & RIVER != 0
}

pub fn drains(f: u8) -> bool {
    f & DRAIN != 0
}

pub fn out_dir(f: u8) -> usize {
    (f & OUT_MASK) as usize
}

pub fn enters_from(f: u8, d: usize) -> bool {
    f & (1 << (IN_SHIFT + d as u8)) != 0
}

pub fn flags(out: usize, in_mask: u8, river: bool) -> u8 {
    DRAIN | if river { RIVER } else { 0 } | out as u8 | in_mask << IN_SHIFT
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Valley side gradient a setting calls for: steep where convergence uplift is young, moderate on
/// high old ground, gentle on low plains (tuned against docs/references/dem-stats.json).
pub fn side_gradient(uplift: f64, elev: f64) -> f64 {
    0.02 + 0.4 * smoothstep(100.0, 1200.0, uplift) + 0.12 * smoothstep(300.0, 1500.0, elev)
}

/// Relief a setting reaches however wide the view: valleys no deeper than this below the ridges.
pub fn relief_limit(uplift: f64, elev: f64) -> f64 {
    60.0 + 3000.0 * smoothstep(100.0, 1200.0, uplift) + 600.0 * smoothstep(300.0, 1500.0, elev)
}

/// The gap a cell `cell_m` wide wants: a V valley with side gradient g centred in the cell holds
/// g c / 4 of mean height above its floor, up to half the setting's relief, and never more than
/// half the cell's height above the sea.
pub fn want_gap(uplift: f64, elev: f64, cell_m: f64) -> f64 {
    (0.25 * side_gradient(uplift, elev) * cell_m).min(0.5 * relief_limit(uplift, elev)).min(0.5 * elev.max(0.0))
}

/// The opposite direction.
pub fn back(d: usize) -> usize {
    d ^ 1
}

/// Local child (x, y in {0, 1}) at a block's edge in direction `d`, at offset `r` along it.
fn edge_local(d: usize, r: usize) -> (usize, usize) {
    match d {
        0 => (1, r),
        1 => (0, r),
        2 => (r, 1),
        _ => (r, 0),
    }
}

/// Which of the two children along the edge of parent (pi, pj) in direction `d` the water crosses
/// at, for children at `level`. Decided by the pair of parent cells and the pair of child pairs
/// by global index, so the cell on the other side (on another face too) makes the same choice.
fn edge_offset(seed: u64, face: u8, level: u8, pi: i64, pj: i64, d: usize) -> usize {
    let (di, dj) = STEP[d];
    let key = |r: usize| {
        let (x, y) = edge_local(d, r);
        let (ci, cj) = (2 * pi + x as i64, 2 * pj + y as i64);
        let a = cube::index(cube::wrap(face, level, ci, cj));
        let b = cube::index(cube::wrap(face, level, ci + di, cj + dj));
        a.min(b)
    };
    let gp = cube::index(cube::wrap(face, level - 1, pi, pj)) as i64;
    let gq = cube::index(cube::wrap(face, level - 1, pi + di, pj + dj)) as i64;
    let bit = det::hash(seed, T_EDGE, level as i64, gp.min(gq), gp.max(gq), 0) & 1;
    if (key(0) < key(1)) == (bit == 0) { 0 } else { 1 }
}

/// The drainage through one parent cell's four children.
#[derive(Clone, Copy, Debug, Default)]
pub struct Block {
    /// Child flags, indexed y * 2 + x.
    pub flags: [u8; 4],
    /// Discharge each child carries out (m³/yr).
    pub flow: [f64; 4],
    /// On the parent's channel (the path from where water enters to where it leaves).
    pub on: [bool; 4],
    /// The child each child drains to inside the block; None for the exit child.
    pub recv: [Option<usize>; 4],
    /// Channel floor and gap (cell mean less floor) of every child; for children off the
    /// channel only once `finish` has run.
    pub floor: [f64; 4],
    pub gap: [f64; 4],
    /// Elevation of the children on the channel (floor plus gap).
    pub elev: [f64; 4],
}

/// Parent-level facts a block needs: its own elevation, gap, flags and discharge, and the same
/// of the parent's four neighbours (face frame, `STEP` order).
pub struct Parent {
    pub elev: f64,
    pub gap: f64,
    pub flags: u8,
    pub flow: f64,
    pub nbr_elev: [f64; 4],
    pub nbr_gap: [f64; 4],
    pub nbr_flow: [f64; 4],
    /// Whether the cell the water leaves to drains on (land), else the water meets the sea.
    pub out_drains: bool,
}

fn dir_between(a: (usize, usize), b: (usize, usize)) -> usize {
    match (b.0 as i64 - a.0 as i64, b.1 as i64 - a.1 as i64) {
        (1, 0) => 0,
        (-1, 0) => 1,
        (0, 1) => 2,
        _ => 3,
    }
}

fn idx(c: (usize, usize)) -> usize {
    c.1 * 2 + c.0
}

fn xy(k: usize) -> (usize, usize) {
    (k & 1, k >> 1)
}

/// Paths through a block's children while they are laid.
#[derive(Default)]
struct Paths {
    /// The child each child flows to inside the block.
    next: [Option<usize>; 4],
    on: [bool; 4],
    in_mask: [u8; 4],
}

impl Paths {
    /// Lay the channel from child `from` to child `to` (adjacent, equal, or round a corner chosen
    /// by `bend`).
    fn route(&mut self, from: (usize, usize), to: (usize, usize), exit: usize, bend: bool) {
        let mut cells = [from; 3];
        let mut n = 1;
        if from != to {
            if from.0 != to.0 && from.1 != to.1 {
                cells[n] = if bend { (from.0, to.1) } else { (to.0, from.1) };
                n += 1;
            }
            cells[n] = to;
            n += 1;
        }
        for w in cells[..n].windows(2) {
            let (a, c) = (idx(w[0]), idx(w[1]));
            if self.next[a].is_none() && a != exit {
                self.next[a] = Some(c);
                self.in_mask[c] |= 1 << dir_between(w[1], w[0]);
            }
        }
        for &c in &cells[..n] {
            self.on[idx(c)] = true;
        }
    }

    /// Steps from child `k` to the block's exit.
    fn dist(&self, mut k: usize) -> usize {
        let mut s = 0;
        while let Some(c) = self.next[k] {
            (k, s) = (c, s + 1);
        }
        s
    }
}

/// The channel floor where water crosses from parent A into parent B, shared by both blocks: the
/// mean of their floors (floor = elevation less gap). Floors fall strictly along the flow at the
/// parent level, so the crossing into a cell lies above the crossing out of it (I3).
fn crossing_floor(ea: f64, ga: f64, eb: f64, gb: f64) -> f64 {
    0.5 * ((ea - ga) + (eb - gb))
}

/// The gap of a child on the channel at a crossing: half the parents' mean gap, since a cell
/// half as wide holds half the valley side above its floor. Gaps never grow downstream.
fn crossing_gap(ga: f64, gb: f64) -> f64 {
    0.25 * (ga + gb)
}

/// Refine one draining cell (pi, pj) of `face` at level `level - 1` into its children at
/// `level`: the channel through it, where every other child drains, the discharge of each, and
/// the floor, gap and elevation of the children on the channel. Children off the channel get
/// their gap and floor from `finish` once their elevations are known.
///
/// `smooth` is each child's elevation from subdivision and detail alone: a channel child keeps it
/// where it falls inside the child's share of the floor band, so the channel follows the surface
/// wherever the surface already drains.
pub fn refine_block(seed: u64, face: u8, level: u8, pi: i64, pj: i64, p: &Parent, smooth: &[f64; 4]) -> Block {
    let mut b = Block::default();
    let out = out_dir(p.flags);
    let exit = edge_local(out, edge_offset(seed, face, level, pi, pj, out));
    // Entries, largest discharge first (the main stem), ties by direction.
    let mut entries = [0usize; 4];
    let mut ne = 0;
    for d in 0..4 {
        if enters_from(p.flags, d) {
            entries[ne] = d;
            ne += 1;
        }
    }
    let entries = &mut entries[..ne];
    entries.sort_by(|&a, &c| p.nbr_flow[c].total_cmp(&p.nbr_flow[a]).then(a.cmp(&c)));
    let at_edge = |d: usize| edge_local(d, edge_offset(seed, face, level, pi, pj, d));
    let bend = |salt: i64| det::hash(seed, T_BEND, face as i64, level as i64, pi, pj ^ (salt << 40)) & 1 == 0;
    let mut s = Paths::default();
    let start = match entries.first() {
        Some(&d) => at_edge(d),
        // A head: the channel begins in the exit child, so the other three stand as banks.
        None => exit,
    };
    // Round a corner on the side where a tributary enters, if one does, so the channel takes in
    // its entry child and leaves a child free to stand as a bank.
    let mut main_bend = bend(0);
    if start.0 != exit.0 && start.1 != exit.1 {
        let corner = |bd: bool| if bd { (start.0, exit.1) } else { (exit.0, start.1) };
        for &d in entries.iter().skip(1) {
            let e = at_edge(d);
            if e == corner(!main_bend) {
                main_bend = !main_bend;
                break;
            } else if e == corner(main_bend) {
                break;
            }
        }
    }
    s.route(start, exit, idx(exit), main_bend);
    for (n, &d) in entries.iter().enumerate() {
        let e = at_edge(d);
        s.in_mask[idx(e)] |= 1 << d;
        if s.on[idx(e)] {
            continue;
        }
        // Join an adjacent channel child, the most upstream one; else go round a corner.
        let mut best: Option<(usize, usize)> = None;
        for k in 0..4 {
            if s.on[k] {
                let key = (std::cmp::Reverse(s.dist(k)), k);
                let adj = (xy(k).0 == e.0) != (xy(k).1 == e.1);
                let rank = (!adj as usize, key);
                if best.is_none_or(|(bk, _)| {
                    let bkey = (std::cmp::Reverse(s.dist(bk)), bk);
                    let badj = (xy(bk).0 == e.0) != (xy(bk).1 == e.1);
                    rank < (!badj as usize, bkey)
                }) {
                    best = Some((k, 0));
                }
            }
        }
        let to = xy(best.expect("the channel has a child").0);
        s.route(e, to, idx(exit), bend(1 + n as i64));
    }
    b.on = s.on;
    let dist: [usize; 4] = std::array::from_fn(|k| s.dist(k));
    let mut in_mask = s.in_mask;
    for k in 0..4 {
        b.recv[k] = s.next[k];
    }

    // Floors and gaps along the channel: strictly between the crossing below and the lowest
    // crossing above, ordered by steps to the exit, so the floor falls across block boundaries
    // as well as within them, and gaps never grow downstream (decision 0025).
    let fp = p.elev - p.gap;
    let (fx_out, gx_out) = if p.out_drains {
        (crossing_floor(p.elev, p.gap, p.nbr_elev[out], p.nbr_gap[out]), crossing_gap(p.gap, p.nbr_gap[out]))
    } else {
        // A mouth: the sea beyond may refine to any height near the coast. The floor falls
        // half way to sea level, and at least a little, by halves per level.
        let mut drop = 1.0;
        for _ in 0..level {
            drop *= 0.5;
        }
        ((0.5 * (fp + p.nbr_elev[out].max(-1.0))).min(fp - drop), 0.5 * crossing_gap(p.gap, 0.0))
    };
    // Each channel child stays below every crossing whose water passes through it (a head's
    // children below the parent's own floor and half gap).
    let mut fx_in = [fp; 4];
    let mut gx_in = [0.5 * p.gap; 4];
    if !entries.is_empty() {
        fx_in = [f64::INFINITY; 4];
        gx_in = [f64::INFINITY; 4];
        for &d in entries.iter() {
            let (f, g) =
                (crossing_floor(p.nbr_elev[d], p.nbr_gap[d], p.elev, p.gap), crossing_gap(p.nbr_gap[d], p.gap));
            let mut k = idx(at_edge(d));
            loop {
                fx_in[k] = fx_in[k].min(f);
                gx_in[k] = gx_in[k].min(g);
                match s.next[k] {
                    Some(c) => k = c,
                    None => break,
                }
            }
        }
    }
    let dmax = (0..4).filter(|&k| b.on[k]).map(|k| dist[k]).max().unwrap_or(0);
    for k in 0..4 {
        if b.on[k] {
            // The child's share of the band, by steps to the exit, with a margin so neighbours
            // in the band stay strictly ordered.
            let n = dmax as f64 + 1.0;
            let (lo, hi) = ((dist[k] as f64 + 0.05) / n, (dist[k] as f64 + 0.95) / n);
            let t = (dist[k] as f64 + 0.5) / n;
            b.gap[k] = gx_out + (gx_in[k] - gx_out).max(0.0) * t;
            let (flo, fhi) = (fx_out + (fx_in[k] - fx_out) * lo, fx_out + (fx_in[k] - fx_out) * hi);
            let f = smooth[k] - b.gap[k];
            b.floor[k] = if flo < fhi { f.clamp(flo, fhi) } else { fx_out + (fx_in[k] - fx_out) * t };
            b.elev[k] = b.floor[k] + b.gap[k];
        }
    }

    // Children off the channel drain to an adjacent channel child (the lower one), or else to
    // the adjacent child that does.
    for k in 0..4 {
        if b.on[k] {
            continue;
        }
        let (a, c) = (k ^ 1, k ^ 2);
        b.recv[k] = Some(match (b.on[a], b.on[c]) {
            (true, true) => {
                if b.elev[a] <= b.elev[c] {
                    a
                } else {
                    c
                }
            }
            (true, false) => a,
            (false, true) => c,
            (false, false) => usize::MAX,
        });
    }
    for k in 0..4 {
        if b.recv[k] == Some(usize::MAX) {
            // Diagonal to the only channel child: through the lower-indexed adjacent bank.
            b.recv[k] = Some((k ^ 1).min(k ^ 2));
        }
    }
    for k in 0..4 {
        if !b.on[k] {
            let r = b.recv[k].unwrap();
            in_mask[r] |= 1 << dir_between(xy(r), xy(k));
        }
    }

    // Discharge: each child's share of the parent's own rain, plus what enters it, accumulated
    // down the block; the exit carries exactly the parent's discharge.
    let inflow: f64 = entries.iter().map(|&d| p.nbr_flow[d]).sum();
    let local = (p.flow - inflow).max(0.0) * 0.25;
    let mut q = [local; 4];
    for &d in entries.iter() {
        q[idx(at_edge(d))] += p.nbr_flow[d];
    }
    // Steps to the exit through receivers: at most three.
    let depth = |mut k: usize| {
        let mut n = 0;
        while let Some(r) = b.recv[k] {
            (k, n) = (r, n + 1);
        }
        n
    };
    let dep: [usize; 4] = std::array::from_fn(depth);
    for d in (1..4).rev() {
        for k in 0..4 {
            if dep[k] == d {
                let r = b.recv[k].unwrap();
                q[r] += q[k];
            }
        }
    }
    q[idx(exit)] = p.flow;
    b.flow = q;
    for k in 0..4 {
        let o = match b.recv[k] {
            None => out,
            Some(r) => dir_between(xy(k), xy(r)),
        };
        b.flags[k] = flags(o, in_mask[k], q[k] >= RIVER_MIN_DISCHARGE);
    }
    b
}

/// Complete a block once the elevations of its children off the channel are known: each takes a
/// gap toward `want` (the valley depth its size and setting call for), held between its
/// receiver's gap and its receiver's gap plus half its height above the receiver, so its floor
/// stays above the receiver's. `elev` holds every child's elevation. Returns the children whose
/// elevation is not above their receiver's (pits at this level).
pub fn finish(b: &mut Block, elev: &[f64; 4], want: &[f64; 4]) -> usize {
    let mut pits = 0;
    // Banks draining to a channel child first, then a bank draining to a bank.
    for pass in 0..2 {
        for k in 0..4 {
            if b.on[k] {
                continue;
            }
            let r = b.recv[k].unwrap();
            if b.on[r] != (pass == 0) {
                continue;
            }
            let (gr, er) = (b.gap[r], elev[r]);
            let rise = elev[k] - er;
            let g = if rise > 0.0 {
                want[k].clamp(gr, gr + 0.5 * rise)
            } else {
                pits += 1;
                gr
            };
            b.gap[k] = g;
            b.floor[k] = elev[k] - g;
        }
    }
    pits
}

/// M1 done-when: "A river traced at planet scale is the same river at 10 m: same course, same
/// direction, never uphill."
#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::cascade::{self, Grid};
    use crate::cube::Cell;
    use crate::global::Global;

    /// The level-0 river from `head` to its mouth (the last river cell before the sea).
    pub fn trace0(g: &Global, head: usize) -> Vec<usize> {
        let mut v = vec![head];
        loop {
            let c = *v.last().unwrap();
            let k = g.nbr[c][out_dir(g.river[c])] as usize;
            if !is_river(g.river[k]) {
                return v;
            }
            v.push(k);
            assert!(v.len() < g.n, "river loops");
        }
    }

    pub fn heads(g: &Global) -> Vec<usize> {
        (0..g.n).filter(|&c| is_river(g.river[c]) && g.river[c] >> IN_SHIFT & 0xf == 0).collect()
    }

    /// The direction from `c` that reaches `to`, in c's frame.
    fn dir_to(c: Cell, to: Cell) -> Option<usize> {
        (0..4).find(|&d| cube::wrap(c.face, c.level, c.i as i64 + STEP[d].0, c.j as i64 + STEP[d].1) == to)
    }

    /// Windows of one level, rebuilt around the cell asked for whenever it leaves the current one.
    struct Reader<'a> {
        g: &'a Global,
        level: u8,
        side: i64,
        w: Option<Grid>,
        pub windows: usize,
    }

    impl Reader<'_> {
        fn get(&mut self, c: Cell) -> (u8, f64) {
            let inside = self.w.as_ref().is_some_and(|w| {
                w.face == c.face
                    && (w.i0..w.i0 + w.w as i64).contains(&(c.i as i64))
                    && (w.j0..w.j0 + w.h as i64).contains(&(c.j as i64))
            });
            if !inside {
                let h = self.side / 2;
                self.w = Some(cascade::window(
                    self.g,
                    c.face,
                    self.level,
                    c.i as i64 - h,
                    c.j as i64 - h,
                    self.side as usize,
                    self.side as usize,
                ));
                self.windows += 1;
            }
            let w = self.w.as_ref().unwrap();
            let k = w.index(c.i as i64, c.j as i64);
            (w.river[k], w.elev[k])
        }
    }

    pub struct Trace {
        /// Level-0 ancestors visited, in order, each once.
        pub course: Vec<usize>,
        pub steps: usize,
        /// Smallest fall from one river cell to the next (m); positive means never uphill.
        pub min_fall: f64,
        pub windows: usize,
    }

    /// Follow the river from the head of level-0 cell `head` at `level`, until it has crossed
    /// `cells0` level-0 cells or reached the sea. Checks every step's links on the way.
    pub fn trace(g: &Global, head: usize, level: u8, cells0: usize) -> Trace {
        let h0 = cube::cell_at(0, head);
        // The head's source at `level`: the river child with nothing flowing in, level by level.
        let mut s = h0;
        for l in 1..=level {
            let w = cascade::window(g, s.face, l, 2 * s.i as i64, 2 * s.j as i64, 2, 2);
            let src: Vec<Cell> = (0..4)
                .map(|k| Cell { face: s.face, level: l, i: 2 * s.i + (k & 1), j: 2 * s.j + (k >> 1) })
                .filter(|c| {
                    let f = w.river[w.index(c.i as i64, c.j as i64)];
                    is_river(f) && f >> IN_SHIFT & 0xf == 0
                })
                .collect();
            assert_eq!(src.len(), 1, "one source in the head's children at level {l}");
            s = src[0];
        }
        let mut r = Reader { g, level, side: 64, w: None, windows: 0 };
        let anc = |c: Cell| cube::index(Cell { face: c.face, level: 0, i: c.i >> level, j: c.j >> level });
        let mut t = Trace { course: vec![anc(s)], steps: 0, min_fall: f64::INFINITY, windows: 0 };
        let (mut c, (mut f, mut e)) = (s, r.get(s));
        loop {
            assert!(is_river(f), "{c:?} is on the river");
            let d = out_dir(f);
            let n = cube::wrap(c.face, level, c.i as i64 + STEP[d].0, c.j as i64 + STEP[d].1);
            let a = anc(n);
            if !is_river(g.river[a]) {
                break; // into the sea
            }
            let (nf, ne) = r.get(n);
            let back = dir_to(n, c).expect("neighbours are mutual");
            assert!(is_river(nf) && enters_from(nf, back), "{n:?} takes the river from {c:?}");
            t.min_fall = t.min_fall.min(e - ne);
            t.steps += 1;
            if a != *t.course.last().unwrap() {
                if t.course.len() == cells0 {
                    break;
                }
                t.course.push(a);
            }
            (c, f, e) = (n, nf, ne);
        }
        t.windows = r.windows;
        t
    }

    #[test]
    fn level_0_rivers_fall_to_the_sea() {
        let g = Global::generate(2);
        let rivers: Vec<usize> = (0..g.n).filter(|&c| is_river(g.river[c])).collect();
        assert!(rivers.len() > 200, "{} river cells", rivers.len());
        for &c in &rivers {
            let k = g.nbr[c][out_dir(g.river[c])] as usize;
            assert!(g.elevation[k] < g.elevation[c], "river at {c} runs uphill");
            if is_river(g.river[k]) {
                let back = (0..4).find(|&d| g.nbr[k][d] as usize == c).unwrap();
                assert!(enters_from(g.river[k], back));
            } else {
                assert!(g.elevation[k] < 0.0, "a river ends only at the sea");
            }
        }
    }

    /// The longest river, and the longest that crosses a face edge.
    fn test_rivers(g: &Global) -> Vec<Vec<usize>> {
        let all: Vec<Vec<usize>> = heads(g).into_iter().map(|h| trace0(g, h)).collect();
        let longest = all.iter().max_by_key(|v| v.len()).unwrap().clone();
        let face = |c: usize| cube::cell_at(0, c).face;
        let crossing = all
            .iter()
            .filter(|v| v.windows(2).any(|w| face(w[0]) != face(w[1])))
            .max_by_key(|v| v.len())
            .expect("a river crosses a face edge")
            .clone();
        vec![longest, crossing]
    }

    #[test]
    fn a_river_is_the_same_river_at_every_level() {
        let g = Global::generate(2);
        for course in test_rivers(&g) {
            for (level, cells0) in
                [(1u8, usize::MAX), (2, usize::MAX), (3, usize::MAX), (4, usize::MAX), (7, 12), (10, 4), (13, 2)]
            {
                let t = trace(&g, course[0], level, cells0);
                let n = t.course.len();
                assert_eq!(t.course[..], course[..n], "level {level}: same course");
                assert!(n == course.len() || n == cells0, "level {level}: reached the sea or the stretch's end");
                assert!(t.min_fall > 0.0, "level {level}: never uphill (fall {})", t.min_fall);
            }
        }
    }

    /// Numbers for STATUS.md (cargo test --release -p linger-planet -- --ignored --nocapture river_report).
    #[test]
    #[ignore]
    fn river_report() {
        for seed in [1u64, 2] {
            let g = Global::generate(seed);
            let n = g.river.iter().filter(|&&f| is_river(f)).count();
            println!("seed {seed}: {n} river cells, {} heads", heads(&g).len());
            for course in test_rivers(&g) {
                println!("  river of {} cells from {}", course.len(), course[0]);
                for level in [1u8, 4, 7, 10, 13, 16] {
                    let cells0 = if level <= 10 { usize::MAX } else { 3 };
                    let t0 = std::time::Instant::now();
                    let t = trace(&g, course[0], level, cells0);
                    println!(
                        "    level {level:2}: {} cells0 of {}, same course {}, {} steps, min fall {:.3e} m, {} windows, {:.1} s",
                        t.course.len(),
                        course.len(),
                        t.course[..] == course[..t.course.len()],
                        t.steps,
                        t.min_fall,
                        t.windows,
                        t0.elapsed().as_secs_f64()
                    );
                }
            }
        }
    }
}

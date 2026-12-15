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
/// Bits 0-1: the direction the river leaves by.
pub const OUT_MASK: u8 = 0x03;
/// Bits 2-5: directions rivers enter by (bit 2 + d).
pub const IN_SHIFT: u8 = 2;

/// Discharge (m³/yr of precipitation over the catchment) from which a level-0 cell carries a
/// river: about 800 m³/s, a large river. Smaller streams are finer levels' business.
pub const RIVER_MIN_DISCHARGE: f64 = 2.5e10;

pub const STEP: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

const T_EDGE: u64 = 201;
const T_HEAD: u64 = 202;
const T_BEND: u64 = 203;
const T_BANK: u64 = 204;

/// A land cell in the drainage layer (decision 0025): every land cell at every level drains by one
/// direction out, with the same bit layout as river flags.
pub const DRAIN: u8 = 0x80;

pub fn drains(f: u8) -> bool {
    f & DRAIN != 0
}

pub fn drain_flags(out: usize, in_mask: u8) -> u8 {
    DRAIN | out as u8 | in_mask << IN_SHIFT
}

pub fn is_river(f: u8) -> bool {
    f & RIVER != 0
}

pub fn out_dir(f: u8) -> usize {
    (f & OUT_MASK) as usize
}

pub fn enters_from(f: u8, d: usize) -> bool {
    f & (1 << (IN_SHIFT + d as u8)) != 0
}

pub fn flags(out: usize, in_mask: u8) -> u8 {
    RIVER | out as u8 | in_mask << IN_SHIFT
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

/// Which of the two children along the edge of parent (pi, pj) in direction `d` the river crosses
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

/// The river through one parent cell's four children.
#[derive(Clone, Copy, Debug, Default)]
pub struct Block {
    /// Child flags (0 for no river), indexed y * 2 + x.
    pub flags: [u8; 4],
    /// Child discharge (m³/yr), 0 off the river.
    pub flow: [f64; 4],
    /// Bed elevation of river children (m).
    pub bed: [f64; 4],
}

impl Block {
    pub fn rivers(&self) -> usize {
        self.flags.iter().filter(|&&f| is_river(f)).count()
    }
}

/// Parent-level facts a block needs: its own elevation, flags and discharge, and the elevation
/// and discharge of the parent's four neighbours (face frame, `STEP` order).
pub struct Parent {
    pub elev: f64,
    pub flags: u8,
    pub flow: f64,
    pub nbr_elev: [f64; 4],
    pub nbr_flow: [f64; 4],
    /// Whether the cell the river leaves to is a river cell (else the river meets the sea).
    pub out_is_river: bool,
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

/// Paths through a block's children while they are laid.
#[derive(Default)]
struct Paths {
    /// The child each child flows to inside the block.
    next: [Option<usize>; 4],
    on: [bool; 4],
    in_mask: [u8; 4],
    flow: [f64; 4],
}

impl Paths {
    /// Lay the river from child `from` to child `to` (adjacent, equal, or round a corner chosen by
    /// `bend`); new children carry `flow`.
    fn route(&mut self, from: (usize, usize), to: (usize, usize), exit: usize, flow: f64, bend: bool) {
        let mut cells = vec![from];
        if from != to {
            if from.0 != to.0 && from.1 != to.1 {
                cells.push(if bend { (from.0, to.1) } else { (to.0, from.1) });
            }
            cells.push(to);
        }
        for w in cells.windows(2) {
            let (a, c) = (idx(w[0]), idx(w[1]));
            if self.next[a].is_none() && a != exit {
                self.next[a] = Some(c);
                self.in_mask[c] |= 1 << dir_between(w[1], w[0]);
            }
        }
        for &c in &cells {
            let k = idx(c);
            if !self.on[k] {
                self.on[k] = true;
                self.flow[k] = flow;
            }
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

/// Entries of `flags` (directions water enters by), largest `flow` first (the main stem), ties by
/// direction.
fn sorted_entries(flags: u8, flow: &[f64; 4], skip: u8) -> ([usize; 4], usize) {
    let mut e = [0usize; 4];
    let mut n = 0;
    for d in 0..4 {
        if enters_from(flags, d) && !enters_from(skip, d) {
            e[n] = d;
            n += 1;
        }
    }
    e[..n].sort_by(|&a, &c| flow[c].total_cmp(&flow[a]).then(a.cmp(&c)));
    (e, n)
}

/// Join each entry (in order) to the channel already laid in `s`: at an adjacent channel child,
/// the most upstream one, else round a corner. Bends are salted from `salt0`.
fn join(
    s: &mut Paths,
    entries: &[usize],
    flow: &[f64; 4],
    at: impl Fn(usize) -> (usize, usize),
    exit: usize,
    bend: impl Fn(i64) -> bool,
    salt0: i64,
) {
    for (n, &d) in entries.iter().enumerate() {
        let e = at(d);
        s.in_mask[idx(e)] |= 1 << d;
        if s.on[idx(e)] {
            continue;
        }
        let mut order = [0usize; 4];
        let mut m = 0;
        for k in 0..4 {
            if s.on[k] {
                order[m] = k;
                m += 1;
            }
        }
        let order = &mut order[..m];
        order.sort_by_key(|&k| (std::cmp::Reverse(s.dist(k)), k));
        let adj = order.iter().map(|&k| (k & 1, k >> 1)).find(|c| (c.0 == e.0) != (c.1 == e.1));
        let to = adj.unwrap_or((order[0] & 1, order[0] >> 1));
        s.route(e, to, exit, flow[d], bend(salt0 + n as i64));
    }
}

/// The child a river with no river entering starts in.
fn head_child(seed: u64, face: u8, level: u8, pi: i64, pj: i64) -> (usize, usize) {
    let k = (det::hash(seed, T_HEAD, face as i64, level as i64, pi, pj) % 4) as usize;
    (k & 1, k >> 1)
}

fn bend_of(seed: u64, face: u8, level: u8, pi: i64, pj: i64) -> impl Fn(i64) -> bool {
    move |salt: i64| det::hash(seed, T_BEND, face as i64, level as i64, pi, pj ^ (salt << 40)) & 1 == 0
}

/// Refine one river cell (pi, pj) of `face` at level `level - 1` into its children at `level`.
pub fn refine_block(seed: u64, face: u8, level: u8, pi: i64, pj: i64, p: &Parent) -> Block {
    let mut b = Block::default();
    let out = out_dir(p.flags);
    let at = |d: usize| edge_local(d, edge_offset(seed, face, level, pi, pj, d));
    let exit = at(out);
    let (e, ne) = sorted_entries(p.flags, &p.nbr_flow, 0);
    let entries = &e[..ne];
    let bend = bend_of(seed, face, level, pi, pj);
    let mut s = Paths::default();
    let start = match entries.first() {
        Some(&d) => at(d),
        None => head_child(seed, face, level, pi, pj),
    };
    s.route(start, exit, idx(exit), p.flow, bend(0));
    join(&mut s, entries, &p.nbr_flow, at, idx(exit), &bend, 1);
    let (next, on, in_mask) = (s.next, s.on, s.in_mask);
    b.flow = s.flow;
    // Distance to the exit along the river, and the bed band.
    let dist: [usize; 4] = std::array::from_fn(|k| s.dist(k));
    let dmax = (0..4).filter(|&k| on[k]).map(|k| dist[k]).max().unwrap_or(0);
    // The bed stays strictly between the midpoints to the upstream and downstream parents. At a
    // mouth the downstream parent is sea floor: the bed only needs to reach sea level.
    let mut lo = 0.5 * (p.elev + p.nbr_elev[out]);
    if !p.out_is_river {
        // A mouth: the sea beyond may refine to any height near the coast. The bed falls a little
        // toward the sea, by halves per level so it never digs more than a metre in all.
        let mut drop = 1.0;
        for _ in 0..level {
            drop *= 0.5;
        }
        lo = (0.5 * (p.elev + p.nbr_elev[out].max(-1.0))).min(p.elev - drop);
    }
    let mut h = p.elev - lo;
    for &d in entries {
        h = h.min(0.5 * (p.nbr_elev[d] - p.elev));
    }
    let rank = |k: usize| (dist[k] as f64 + 0.5) / (dmax as f64 + 1.0);
    let all = on.iter().all(|&x| x);
    let mean_rank = (0..4).map(rank).sum::<f64>() * 0.25;
    for k in 0..4 {
        if !on[k] {
            continue;
        }
        let o = if k == idx(exit) {
            out
        } else {
            dir_between((k & 1, k >> 1), (next[k].unwrap() & 1, next[k].unwrap() >> 1))
        };
        b.flags[k] = flags(o, in_mask[k]);
        // Below the parent (the river cuts its valley) where siblings can carry the difference;
        // centred on it where the river fills the block.
        b.bed[k] = if all { p.elev + 0.5 * h * (rank(k) - mean_rank) } else { p.elev + h * (1.5 * rank(k) - 1.0) };
    }
    b
}

/// Parent facts a drainage block needs (decision 0025).
pub struct DrainParent {
    /// The parent's drainage flags.
    pub flags: u8,
    /// Its river flags (0 off the rivers).
    pub river: u8,
    /// Discharge it carries out (m³/yr).
    pub q: f64,
    /// Discharge of the four neighbours (face frame, `STEP` order).
    pub nbr_q: [f64; 4],
    /// River discharge of the four neighbours as `Parent::nbr_flow` has it (0 off the rivers).
    pub nbr_rflow: [f64; 4],
}

/// The drainage through one parent cell's four children.
#[derive(Clone, Copy, Debug, Default)]
pub struct DrainBlock {
    /// Child drainage flags, indexed y * 2 + x.
    pub flags: [u8; 4],
    /// Discharge each child carries out (m³/yr).
    pub q: [f64; 4],
    /// Children on the parent's channel (where water enters to where it leaves).
    pub on: [bool; 4],
}

/// Refine one draining cell's drainage into its four children (decision 0025, step 1).
///
/// The channel through the block is laid the way rivers are: from where the main inflow enters
/// to where the water leaves, crossing each edge where `edge_offset` says, so both sides of an
/// edge agree, across face edges too. In a river cell the rivers are laid first with exactly
/// `refine_block`'s choices, so a river child drains where the river flows. The other inflows
/// join as tributaries. A cell nothing flows into is a head: its channel starts in the exit
/// child and the other three drain to it, and become heads one level down. That is where
/// branching comes from: every level starts new channels between the ones above.
pub fn drain_block(seed: u64, face: u8, level: u8, pi: i64, pj: i64, p: &DrainParent) -> DrainBlock {
    let out = out_dir(p.flags);
    // Edge crossings, once per edge the water uses (each is a few cube::wrap calls).
    let used = p.flags >> IN_SHIFT & 0xf | 1 << out_dir(p.flags);
    let cross: [(usize, usize); 4] = std::array::from_fn(|d| {
        if used >> d & 1 != 0 { edge_local(d, edge_offset(seed, face, level, pi, pj, d)) } else { (0, 0) }
    });
    let at = |d: usize| cross[d];
    let exit = at(out);
    let bend = bend_of(seed, face, level, pi, pj);
    let mut s = Paths::default();
    let mut salt = 1;
    let river = is_river(p.river);
    if river {
        let (e, ne) = sorted_entries(p.river, &p.nbr_rflow, 0);
        let start = match e[..ne].first() {
            Some(&d) => at(d),
            None => head_child(seed, face, level, pi, pj),
        };
        s.route(start, exit, idx(exit), 0.0, bend(0));
        join(&mut s, &e[..ne], &p.nbr_rflow, at, idx(exit), &bend, salt);
        salt += ne as i64;
    }
    let (e, ne) = sorted_entries(p.flags, &p.nbr_q, if river { p.river } else { 0 });
    let others = &e[..ne];
    if !river {
        let start = others.first().map_or(exit, |&d| at(d));
        s.route(start, exit, idx(exit), 0.0, bend(0));
    }
    join(&mut s, others, &p.nbr_q, at, idx(exit), &bend, salt);

    // Every other child drains to an adjacent channel child (of two, chosen by hash), or through
    // an adjacent child to the only one, diagonal to it.
    let mut recv = s.next;
    let mut in_mask = s.in_mask;
    let pick = det::hash(seed, T_BANK, face as i64, level as i64, pi, pj);
    for k in 0..4 {
        if s.on[k] {
            continue;
        }
        let (a, c) = (k ^ 1, k ^ 2);
        let r = match (s.on[a], s.on[c]) {
            (true, true) => {
                if pick >> k & 1 == 0 {
                    a
                } else {
                    c
                }
            }
            (true, false) => a,
            (false, true) => c,
            (false, false) => {
                if pick >> (4 + k) & 1 == 0 {
                    a
                } else {
                    c
                }
            }
        };
        recv[k] = Some(r);
        in_mask[r] |= 1 << dir_between(xy(r), xy(k));
    }

    // Discharge: each child's share of the parent's own rain plus what enters it, passed down to
    // the exit, which carries exactly the parent's discharge.
    let inflow: f64 = (0..4).filter(|&d| enters_from(p.flags, d)).map(|d| p.nbr_q[d]).sum();
    let local = (p.q - inflow).max(0.0) * 0.25;
    let mut q = [local; 4];
    for d in (0..4).filter(|&d| enters_from(p.flags, d)) {
        q[idx(at(d))] += p.nbr_q[d];
    }
    let depth = |mut k: usize| {
        let mut n = 0;
        while let Some(r) = recv[k] {
            (k, n) = (r, n + 1);
            assert!(n < 4, "drainage in a block loops");
        }
        n
    };
    let dep: [usize; 4] = std::array::from_fn(depth);
    for d in (1..4).rev() {
        for k in 0..4 {
            if dep[k] == d {
                q[recv[k].unwrap()] += q[k];
            }
        }
    }
    q[idx(exit)] = p.q;
    let flags = std::array::from_fn(|k| {
        let o = match recv[k] {
            None => out,
            Some(r) => dir_between(xy(k), xy(r)),
        };
        drain_flags(o, in_mask[k])
    });
    DrainBlock { flags, q, on: s.on }
}

fn xy(k: usize) -> (usize, usize) {
    (k & 1, k >> 1)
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

    /// Decision 0025, step 1: in a window at `level`, every draining cell's link agrees with its
    /// neighbour's (across face edges too), discharge never falls downstream and a cell carries at
    /// least what enters it, and every river cell drains the way its river flows.
    fn check_drainage(g: &Global, face: u8, level: u8, i0: i64, j0: i64, side: usize) -> (usize, usize) {
        let w = cascade::window(g, face, level, i0, j0, side, side);
        let cell = |i: i64, j: i64| cube::wrap(face, level, i0 + i, j0 + j);
        let at = |i: i64, j: i64| w.index(w.i0 + i, w.j0 + j);
        let (mut cells, mut heads) = (0, 0);
        for j in 1..side as i64 - 1 {
            for i in 1..side as i64 - 1 {
                let k = at(i, j);
                let f = w.drain[k];
                if !drains(f) {
                    assert_eq!(w.river[k], 0, "a river cell drains");
                    continue;
                }
                cells += 1;
                heads += (f >> IN_SHIFT & 0xf == 0) as usize;
                let c = cell(i, j);
                if is_river(w.river[k]) {
                    assert_eq!(out_dir(w.river[k]), out_dir(f), "{c:?}: the river drains its own way");
                }
                // Neighbours by the cell's own frame: the window holds them at (i, j) + step in the
                // window's frame, which is the same cell when c is on the window's face.
                let nb = |d: usize| -> Option<(Cell, usize)> {
                    let n = cube::wrap(c.face, level, c.i as i64 + STEP[d].0, c.j as i64 + STEP[d].1);
                    (0..4)
                        .map(|e| (i + STEP[e].0, j + STEP[e].1))
                        .find(|&(a, b)| cell(a, b) == n)
                        .map(|(a, b)| (n, at(a, b)))
                };
                let mut inflow = 0.0;
                for d in 0..4 {
                    let Some((n, kn)) = nb(d) else { continue };
                    let back = dir_to(n, c).expect("neighbours are mutual");
                    let fd = w.drain[kn];
                    if d == out_dir(f) && drains(fd) {
                        assert!(enters_from(fd, back), "{n:?} takes the water of {c:?}");
                        assert!(w.q[kn] >= w.q[k], "discharge falls from {c:?} to {n:?}");
                    }
                    if enters_from(f, d) {
                        assert!(drains(fd) && out_dir(fd) == back, "{n:?} drains into {c:?} as it says");
                        inflow += w.q[kn];
                    } else if drains(fd) {
                        assert!(out_dir(fd) != back, "{n:?} drains into {c:?} unannounced");
                    }
                }
                assert!(w.q[k] >= inflow * (1.0 - 1e-12), "{c:?} carries what enters it");
            }
        }
        (cells, heads)
    }

    #[test]
    fn every_land_cell_drains_and_links_agree() {
        let g = Global::generate(2);
        let course = &test_rivers(&g)[1]; // crosses a face edge
        let face = |c: usize| cube::cell_at(0, c).face;
        let w = course.windows(2).find(|w| face(w[0]) != face(w[1])).unwrap();
        let mut total = 0;
        for level in [1u8, 2, 4, 7, 10, 13] {
            // Around the river where it crosses the face edge, and on a cube corner.
            let a = cube::cell_at(0, w[0]);
            let s = 1i64 << level;
            let (ci, cj) = (a.i as i64 * s + s / 2, a.j as i64 * s + s / 2);
            let (cells, heads) = check_drainage(&g, a.face, level, ci - 24, cj - 24, 48);
            assert!(cells > 0 && heads > 0, "level {level}: {cells} cells, {heads} heads");
            let n = (cube::BASE as i64) << level;
            let (cells, _) = check_drainage(&g, 0, level, n - 20, n - 20, 40);
            total += cells;
        }
        assert!(total > 0);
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

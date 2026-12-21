//! Rivers (M1: "A river traced at planet scale is the same river at 10 m: same course, same
//! direction, never uphill"). A river is decided where its catchment is visible, on the global
//! pass's 78 km lattice, and each finer level only sharpens it (docs/decisions/0023):
//!
//! - Every river cell carries flags: which of its four edge neighbours it flows into, and which
//!   flow into it. Level 0 takes them from the global drainage (cells whose discharge passes
//!   RIVER_MIN_DISCHARGE).
//! - A river cell's four children carry the river on a path from the child at the edge it enters
//!   by to the child at the edge it leaves by: the children its channel curve passes through
//!   (`channel`, decision 0025). Where the river crosses a shared edge is stored once, with the
//!   upstream cell, and read by both sides in their own frames, across face edges too. A finer
//!   river never leaves its parent's cells: same course, same direction, by construction.
//! - Beds descend: each river child is set inside a band below its parent's elevation, ordered by
//!   its distance to the block's exit, and the block's other children are raised so the four still
//!   average to the parent exactly (I3). The band lies strictly between the midpoints to the
//!   upstream and downstream parents, so the bed falls across block boundaries as well as within
//!   them: never uphill, at any level.
//!
//! Directions are the face-frame steps of `cube::neighbours4`: 0 +i, 1 -i, 2 +j, 3 -j. Flags are
//! always in the cell's own face frame; a block only reads its own parent's flags (same face),
//! never a neighbour's, so no flag is ever read in another face's frame.

use crate::channel::{self, Crossing, Path};
use crate::cube;
use crate::det;
use crate::global::Global;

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

const T_HEAD: u64 = 202;
const T_BANK: u64 = 204;
const T_CROSS: u64 = 205;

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

/// Paths through a block's children while they are laid.
#[derive(Default)]
struct Paths {
    /// The child each child flows to inside the block.
    next: [Option<usize>; 4],
    on: [bool; 4],
    in_mask: [u8; 4],
    flow: [f64; 4],
    /// Where the curve leaves each child for the next, if a curve gives it.
    xing: [Option<channel::Step>; 4],
}

impl Paths {
    /// Lay a path ending at the block's `exit` or at a child already laid; new children carry
    /// `flow`.
    fn lay(&mut self, p: &Path, exit: usize, flow: f64) {
        for (k, w) in p.cells.windows(2).enumerate() {
            let (a, c) = (w[0], w[1]);
            if self.next[a].is_none() && a != exit {
                self.next[a] = Some(c);
                self.in_mask[c] |= 1 << channel::dir_between(c, a);
                self.xing[a] = p.steps[k];
            }
        }
        for &c in &p.cells {
            if !self.on[c] {
                self.on[c] = true;
                self.flow[c] = flow;
            }
        }
    }
}

/// Make a tributary's path end on a child already laid: the walk of its curve can miss when the
/// stem's own walk cut a loop. Steps to an adjacent laid child, else round a corner.
fn connect(p: &mut Path, on: &[bool; 4]) {
    let l = p.last();
    if on[l] {
        return;
    }
    if let Some(t) = (0..4).find(|&t| on[t] && (t ^ l).count_ones() == 1) {
        p.push(t);
        return;
    }
    let corner = l ^ 1;
    match p.cells.iter().position(|&q| q == corner) {
        Some(m) => {
            p.cells.truncate(m + 1);
            p.steps.truncate(m);
        }
        None => p.push(corner),
    }
    p.push(l ^ 3);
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

/// The entry a cell's main channel comes in by: in a river cell the largest river entering,
/// else the entry carrying the most water. None for a head.
pub fn main_entry(flags: u8, river: u8, nbr_q: &[f64; 4], nbr_rflow: &[f64; 4]) -> Option<usize> {
    if is_river(river) {
        let (e, n) = sorted_entries(river, nbr_rflow, 0);
        if n > 0 {
            return Some(e[0]);
        }
    }
    let (e, n) = sorted_entries(flags, nbr_q, 0);
    (n > 0).then(|| e[0])
}

/// Refine one river cell into its children at `level`, along the river route its drainage block
/// laid (`DrainBlock::river`).
pub fn refine_block(level: u8, p: &Parent, r: &RiverRoute) -> Block {
    let mut b = Block::default();
    let out = out_dir(p.flags);
    let (e, ne) = sorted_entries(p.flags, &p.nbr_flow, 0);
    let entries = &e[..ne];
    let (next, on, in_mask, exit) = (r.next, r.on, r.in_mask, r.exit);
    b.flow = r.flow;
    let dist_of = |mut k: usize| {
        let mut s = 0;
        while let Some(c) = next[k] {
            (k, s) = (c, s + 1);
        }
        s
    };
    // Distance to the exit along the river, and the bed band.
    let dist: [usize; 4] = std::array::from_fn(dist_of);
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
        let o = if k == exit { out } else { channel::dir_between(k, next[k].unwrap()) };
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
    /// Its river discharge (0 off the rivers).
    pub rflow: f64,
    /// Discharge of the four neighbours (face frame, `STEP` order).
    pub nbr_q: [f64; 4],
    /// River discharge of the four neighbours as `Parent::nbr_flow` has it (0 off the rivers).
    pub nbr_rflow: [f64; 4],
    /// Its out crossing, canonical (`channel`).
    pub cross: Crossing,
    /// The neighbours' out crossings, canonical; read where they drain into this cell.
    pub nbr_cross: [Crossing; 4],
}

/// The river children of a river cell's block, as the drainage route laid them.
#[derive(Clone, Copy, Debug, Default)]
pub struct RiverRoute {
    pub on: [bool; 4],
    pub next: [Option<usize>; 4],
    /// Directions rivers enter each river child by.
    pub in_mask: [u8; 4],
    pub flow: [f64; 4],
    /// The child the water leaves the block by.
    pub exit: usize,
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
    /// Each child's out crossing, canonical.
    pub cross: [Crossing; 4],
    /// In a river cell, the river's children.
    pub river: RiverRoute,
}

/// Refine one draining cell's drainage into its four children (decision 0025, steps 1 and 2).
///
/// The parent's channel is a curve (`channel::stem`) from where its main inflow enters to where
/// the water leaves; tributaries are curves to it. The children it passes through, in order, are
/// the channel's children, so the lattice topology follows the curve and never the other way.
/// Each child on it crosses to the next where the curve does, and the exit child leaves where the
/// parent does, moved by at most a quarter of a child. Both sides of an edge read the upstream
/// cell's stored crossing, so they agree across face edges too. In a river cell the river is the
/// stem plus the river tributaries, laid first. A cell nothing flows into is a head: its channel
/// starts inside the exit child and the other three drain to it, and become heads one level
/// down. That is where branching comes from: every level starts new channels between the ones
/// above.
pub fn drain_block(seed: u64, face: u8, level: u8, pi: i64, pj: i64, p: &DrainParent) -> DrainBlock {
    let out = out_dir(p.flags);
    let cin = cell_in(seed, face, level - 1, pi, pj, p);
    let entry = |d: usize| cin.entries[d].expect("an entry");
    let exit = channel::quadrant(channel::edge_point(out, cin.exit.s));
    let at = |d: usize| channel::quadrant(channel::edge_point(d, entry(d).s));
    let river = is_river(p.river);
    let main = cin.main.map(|m| m.0);
    let stem = channel::stem(&cin);
    let stem_path = Path::of(&stem, |q| q == exit);
    debug_assert_eq!(stem_path.last(), exit);
    let mut s = Paths::default();
    let trib = |s: &mut Paths, d: usize, flow: f64| {
        s.in_mask[at(d)] |= 1 << d;
        if Some(d) == main {
            return;
        }
        let c = channel::tributary(&stem, d, entry(d));
        let mut path = Path::of(&c, |q| s.on[q]);
        connect(&mut path, &s.on);
        s.lay(&path, exit, flow);
    };
    let mut rr = RiverRoute { exit, ..Default::default() };
    if river {
        s.lay(&stem_path, exit, p.rflow);
        let (e, ne) = sorted_entries(p.river, &p.nbr_rflow, 0);
        for &d in &e[..ne] {
            trib(&mut s, d, p.nbr_rflow[d]);
        }
        rr = RiverRoute { on: s.on, next: s.next, in_mask: s.in_mask, flow: s.flow, exit };
    } else {
        s.lay(&stem_path, exit, 0.0);
    }
    let (e, ne) = sorted_entries(p.flags, &p.nbr_q, if river { p.river } else { 0 });
    for &d in &e[..ne] {
        trib(&mut s, d, 0.0);
    }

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
        in_mask[r] |= 1 << channel::dir_between(r, k);
    }

    // Crossings: the exit child's from the parent's (canonical: the child edge lies on the parent
    // edge, so it is oriented the same way), the others where the curve crosses, or placed by
    // hash where no curve passes (a child draining to its neighbour starts a new channel).
    let cross = std::array::from_fn(|k| {
        let h = det::hash(seed, T_CROSS, face as i64, level as i64, 2 * pi + (k & 1) as i64, 2 * pj + (k >> 1) as i64);
        let (u, v) = (det::unit(h), det::unit(det::mix(h)));
        if k == exit {
            let c = p.cross;
            Crossing::clamped(2.0 * c.s - c.half() as f64 + 0.5 * (u - 0.5), c.lean + 0.3 * (v - 0.5))
        } else if let Some(st) = s.xing[k] {
            channel::child_crossing(&st)
        } else {
            // A side child joins its neighbour's channel at an acute angle, leaning the way that
            // channel flows (tributaries point downstream).
            let r = recv[k].expect("a side child drains to a neighbour");
            let flow = match recv[r] {
                Some(n) => channel::outward(channel::dir_between(r, n)),
                None => channel::outward(out),
            };
            let lean = 0.5 * channel::dot(flow, channel::along(channel::dir_between(k, r)));
            Crossing::clamped(channel::hashed_s(u), lean + 0.3 * (v - 0.5))
        }
    });

    // Discharge: each child's share of the parent's own rain plus what enters it, passed down to
    // the exit, which carries exactly the parent's discharge.
    let inflow: f64 = (0..4).filter(|&d| enters_from(p.flags, d)).map(|d| p.nbr_q[d]).sum();
    let local = (p.q - inflow).max(0.0) * 0.25;
    let mut q = [local; 4];
    for d in (0..4).filter(|&d| enters_from(p.flags, d)) {
        q[at(d)] += p.nbr_q[d];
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
    q[exit] = p.q;
    let flags = std::array::from_fn(|k| {
        let o = match recv[k] {
            None => out,
            Some(r) => channel::dir_between(k, r),
        };
        drain_flags(o, in_mask[k])
    });
    DrainBlock { flags, q, on: s.on, cross, river: rr }
}

/// A draining cell's channel inputs in its own local frame: cell (i, j) of `face` at `level`
/// (on the face). The curves `drain_block` lays through its children are these cells' curves.
pub fn cell_in(seed: u64, face: u8, level: u8, i: i64, j: i64, p: &DrainParent) -> channel::CellIn {
    let canon = |d: usize| channel::canonical(face, level, i, j, d);
    let out = out_dir(p.flags);
    let exit = p.cross.flip(canon(out));
    let entries = std::array::from_fn(|d| enters_from(p.flags, d).then(|| p.nbr_cross[d].flip(canon(d))));
    let main = main_entry(p.flags, p.river, &p.nbr_q, &p.nbr_rflow).map(|d| (d, p.nbr_cross[d].flip(canon(d))));
    let hh = det::hash(seed, T_HEAD, face as i64, level as i64 + 1, i, j);
    let exit_child = channel::quadrant(channel::edge_point(out, exit.s));
    let head = channel::head_point(exit_child, det::unit(hh), det::unit(det::mix(hh)));
    channel::CellIn { out, exit, main, head, entries }
}

/// The out crossing of level-0 cell `c` (draining), canonical. Its position is placed by hash;
/// its lean follows the line from where the cell's channel enters to where the next cell's
/// leaves, so a course that steps across the lattice runs straight through it (within a face;
/// across a face edge, or into the sea, it leaves square).
pub fn crossing0(g: &Global, c: usize) -> Crossing {
    let nbr = |k: usize| g.nbr[k].map(|x| x as usize);
    let q = |k: usize| g.discharge[k];
    crossing_at(g.seed, 0, c, &nbr, &|k| g.drain[k], &|k| g.river[k], &q)
}

/// The out crossing of draining cell `c` (dense index) of a whole level held in arrays, as
/// `crossing0` (decision 0034: level 3 is the root). `nbr` gives a cell's four edge neighbours
/// (`cube::neighbours4` order), `q` its discharge.
pub fn crossing_at(
    seed: u64,
    level: u8,
    c: usize,
    nbr: &dyn Fn(usize) -> [usize; 4],
    drain: &dyn Fn(usize) -> u8,
    river: &dyn Fn(usize) -> u8,
    q: &dyn Fn(usize) -> f64,
) -> Crossing {
    let s_of = |k: usize| {
        Crossing::clamped(channel::hashed_s(det::unit(det::hash(seed, T_CROSS, level as i64, k as i64, 0, 0))), 0.0)
    };
    let cell = cube::cell_at(level, c);
    let canon = |x: cube::Cell, d: usize| channel::canonical(x.face, level, x.i as i64, x.j as i64, d);
    let out = out_dir(drain(c));
    let sc = s_of(c);
    let x = channel::edge_point(out, sc.flip(canon(cell, out)).s);
    let qd = |k: usize| if drains(drain(k)) { q(k) } else { 0.0 };
    let rf = |k: usize| if is_river(river(k)) { q(k) } else { 0.0 };
    let nb = nbr(c);
    let e = match main_entry(drain(c), river(c), &nb.map(qd), &nb.map(rf)) {
        Some(m) => channel::edge_point(m, s_of(nb[m]).flip(canon(cell, m)).s),
        None => [0.5, 0.5],
    };
    let dn = nb[out];
    let dc = cube::cell_at(level, dn);
    let o = channel::outward(out);
    let xd = if drains(drain(dn)) && dc.face == cell.face {
        let od = out_dir(drain(dn));
        let p = channel::edge_point(od, s_of(dn).flip(canon(dc, od)).s);
        [o[0] + p[0], o[1] + p[1]]
    } else {
        [x[0] + 0.5 * o[0], x[1] + 0.5 * o[1]]
    };
    let t = [xd[0] - e[0], xd[1] - e[1]];
    let lean = if channel::dot(t, o) > 0.0 { channel::dot(t, channel::along(out)) / channel::len(t) } else { 0.0 };
    Crossing::clamped(sc.s, if canon(cell, out) { lean } else { -lean })
}

/// M1 done-when: "A river traced at planet scale is the same river at 10 m: same course, same
/// direction, never uphill." Since decision 0034 the planet-scale river is the root's (level 3,
/// the erosion solve): from it down to 10 m the course and the fall are as before; at levels 0 to 2
/// a river is a summary (the largest stream leaving each cell), and every cell of a root river
/// lies in a river cell there or in the sea (a changed requirement under decision 0028: block
/// means may rise along a gorge, so never-uphill is not asserted on them). Since decision 0035 a
/// river cell is drawn at its bed plus the relief the levels below will still cut, so from the
/// root down never-uphill is asserted on the bed, the river itself (a changed requirement under
/// 0028, as above); from level 10 on, past the carve, bed and cell are the same.
#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::cascade::{self, Grid, ROOT};
    use crate::coarse::Flat;
    use crate::cube::Cell;
    use crate::global::Global;

    fn root(g: &Global) -> &Flat {
        &g.coarse.levels[ROOT as usize]
    }

    fn nbr_root(c: usize) -> [usize; 4] {
        cube::neighbours4(cube::cell_at(ROOT, c)).map(cube::index)
    }

    /// The root river from `head` to its mouth (the last river cell before the sea).
    pub fn trace0(g: &Global, head: usize) -> Vec<usize> {
        let f = root(g);
        let mut v = vec![head];
        loop {
            let c = *v.last().unwrap();
            let k = nbr_root(c)[out_dir(f.river[c])];
            if !is_river(f.river[k]) {
                return v;
            }
            v.push(k);
            assert!(v.len() < f.river.len(), "river loops");
        }
    }

    pub fn heads(g: &Global) -> Vec<usize> {
        let f = root(g);
        (0..f.river.len()).filter(|&c| is_river(f.river[c]) && f.river[c] >> IN_SHIFT & 0xf == 0).collect()
    }

    /// Lattice coordinates at `level` of the centre of root cell `a`.
    fn centre_at(a: Cell, level: u8) -> (i64, i64) {
        if level >= ROOT {
            let s = 1i64 << (level - ROOT);
            (a.i as i64 * s + s / 2, a.j as i64 * s + s / 2)
        } else {
            ((a.i >> (ROOT - level)) as i64, (a.j >> (ROOT - level)) as i64)
        }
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
            // The river's bed: the river itself. Its cell is drawn the bed plus the relief the levels
            // below will still cut (decision 0035), so between levels 3 and 9 a cell's mean may
            // rise along a gorge; the water never does. Past the carve the two are the same.
            (w.river[k], w.bed[k])
        }
    }

    pub struct Trace {
        /// Root ancestors visited, in order, each once.
        pub course: Vec<usize>,
        pub steps: usize,
        /// Smallest fall of the bed from one river cell to the next (m); positive means never uphill.
        pub min_fall: f64,
        pub windows: usize,
    }

    /// Follow the river from the head of root cell `head` at `level` (the root or finer), until it
    /// has crossed `cells0` root cells or reached the sea. Checks every step's links on the way.
    pub fn trace(g: &Global, head: usize, level: u8, cells0: usize) -> Trace {
        let h0 = cube::cell_at(ROOT, head);
        // The head's source at `level`: the river child with nothing flowing in, level by level.
        let mut s = h0;
        for l in ROOT + 1..=level {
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
        let sh = level - ROOT;
        let anc = |c: Cell| cube::index(Cell { face: c.face, level: ROOT, i: c.i >> sh, j: c.j >> sh });
        let mut t = Trace { course: vec![anc(s)], steps: 0, min_fall: f64::INFINITY, windows: 0 };
        let (mut c, (mut f, mut e)) = (s, r.get(s));
        loop {
            assert!(is_river(f), "{c:?} is on the river");
            let d = out_dir(f);
            let n = cube::wrap(c.face, level, c.i as i64 + STEP[d].0, c.j as i64 + STEP[d].1);
            let a = anc(n);
            if !is_river(root(g).river[a]) {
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
    fn root_rivers_fall_to_the_sea_and_coarse_levels_hold_them() {
        let g = Global::generate(2);
        let f = root(&g);
        let rivers: Vec<usize> = (0..f.river.len()).filter(|&c| is_river(f.river[c])).collect();
        assert!(rivers.len() > 200 << (2 * ROOT), "{} river cells", rivers.len());
        for &c in &rivers {
            let k = nbr_root(c)[out_dir(f.river[c])];
            assert!(f.elev[k] < f.elev[c], "river at {c} runs uphill");
            if is_river(f.river[k]) {
                let back = (0..4).find(|&d| nbr_root(k)[d] == c).unwrap();
                assert!(enters_from(f.river[k], back));
            } else {
                assert!(f.elev[k] < 0.0, "a river ends only at the sea");
            }
            // Coarser levels: the cell holding it is a river cell, or the sea.
            let cc = cube::cell_at(ROOT, c);
            for l in 0..ROOT {
                let sh = ROOT - l;
                let a = cube::index(Cell { face: cc.face, level: l, i: cc.i >> sh, j: cc.j >> sh });
                let fl = &g.coarse.levels[l as usize];
                assert!(
                    is_river(fl.river[a]) || !drains(fl.drain[a]),
                    "level {l}: root river cell {c} lies in a cell that is neither river nor sea"
                );
            }
        }
    }

    /// The longest river, and the longest that crosses a face edge.
    fn test_rivers(g: &Global) -> Vec<Vec<usize>> {
        let all: Vec<Vec<usize>> = heads(g).into_iter().map(|h| trace0(g, h)).collect();
        let longest = all.iter().max_by_key(|v| v.len()).unwrap().clone();
        let face = |c: usize| cube::cell_at(ROOT, c).face;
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
            for (level, cells0) in [(3u8, usize::MAX), (4, usize::MAX), (7, 96), (10, 32), (13, 16)] {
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
    /// Above the root a cell carries only its largest stream (a summary), so it may carry less
    /// than enters it.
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
                        // Step 2: the crossing is one point on the sphere, read from either side.
                        let x = w.cross[k];
                        let canon = |c: Cell, d: usize| channel::canonical(c.face, level, c.i as i64, c.j as i64, d);
                        let a = point3(c, d, x.flip(canon(c, d)).s);
                        let b = point3(n, back, x.flip(canon(n, back)).s);
                        let cell = 2.0 / cube::cells_per_edge(level) as f64;
                        let gap = crate::det::dot(crate::det::sub(a, b), crate::det::sub(a, b)).sqrt();
                        assert!(gap < 1e-6 * cell, "{c:?} -> {n:?}: crossing {gap:e} apart ({x:?})");
                    }
                    if enters_from(f, d) {
                        assert!(drains(fd) && out_dir(fd) == back, "{n:?} drains into {c:?} as it says");
                        inflow += w.q[kn];
                    } else if drains(fd) {
                        assert!(out_dir(fd) != back, "{n:?} drains into {c:?} unannounced");
                    }
                }
                if level >= ROOT {
                    assert!(w.q[k] >= inflow * (1.0 - 1e-12), "{c:?} carries what enters it");
                }
            }
        }
        (cells, heads)
    }

    /// The point at `s` along edge `d` of cell `c`, on the sphere.
    fn point3(c: Cell, d: usize, s: f64) -> [f64; 3] {
        let p = channel::edge_point(d, s);
        let n = cube::cells_per_edge(c.level) as f64;
        cube::dir_of(c.face, -1.0 + (c.i as f64 + p[0]) * 2.0 / n, -1.0 + (c.j as f64 + p[1]) * 2.0 / n)
    }

    /// Step 2 of decision 0025, "no channel on a grid line": of the channel length in a window
    /// (cells with water entering), the share within 0.05 cells of a cell edge or a child edge and
    /// within 20 degrees of running along it. Returns (curves, share).
    pub fn along_grid(g: &Global, face: u8, level: u8, i0: i64, j0: i64, side: i64) -> (usize, f64) {
        let w = cascade::window(g, face, level, i0 - 1, j0 - 1, side as usize + 2, side as usize + 2);
        let (mut n, mut total, mut along) = (0, 0.0, 0.0);
        let cos20 = 20f64.to_radians().cos();
        for j in j0..j0 + side {
            for i in i0..i0 + side {
                let Some(cv) = w.curves(g.seed, i, j) else { continue };
                if w.drain[w.index(i, j)] >> IN_SHIFT & 0xf == 0 {
                    continue;
                }
                for c in std::iter::once(&cv.stem).chain(cv.tribs[..cv.n_tribs].iter().map(|t| &t.1)) {
                    n += 1;
                    const M: usize = 64;
                    for m in 0..M {
                        let (a, b) = (c.at(m as f64 / M as f64), c.at((m + 1) as f64 / M as f64));
                        let seg = [b[0] - a[0], b[1] - a[1]];
                        let l = channel::len(seg);
                        if l == 0.0 {
                            continue;
                        }
                        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                        let near = |x: f64| [0.0, 0.5, 1.0].iter().any(|&g| (x - g).abs() < 0.05);
                        // Along x (a horizontal line, y fixed) or along y.
                        let par =
                            (near(mid[1]) && seg[0].abs() / l > cos20) || (near(mid[0]) && seg[1].abs() / l > cos20);
                        total += l;
                        if par {
                            along += l;
                        }
                    }
                }
            }
        }
        (n, if total > 0.0 { along / total } else { 0.0 })
    }

    /// Heading bias of the channel network itself, scored as `relief` scores aspect: the
    /// length-weighted share of curve within 10 degrees of a grid axis, over the 2/9 an
    /// unbiased network gives. Valley walls face across their channels, so a network above
    /// 1.15 fails the relief axis test whatever heights are drawn on it (decision 0025, step 3).
    #[test]
    #[ignore = "measure: cargo test --release -p linger-planet curve_heading -- --ignored --nocapture"]
    fn curve_heading_axis_bias() {
        let g = Global::generate(1);
        let course = &test_rivers(&g)[0];
        let a = cube::cell_at(ROOT, course[course.len() / 2]);
        for level in [5u8, 8, 11, 14] {
            let (ci, cj) = centre_at(a, level);
            let (i0, j0, side) = (ci - 60, cj - 60, 120i64);
            let w = cascade::window(&g, a.face, level, i0 - 1, j0 - 1, side as usize + 2, side as usize + 2);
            let (mut total, mut on, mut heads_total, mut heads_on) = (0.0, 0.0, 0.0, 0.0);
            let tan10 = 10f64.to_radians().tan();
            for j in j0..j0 + side {
                for i in i0..i0 + side {
                    let Some(cv) = w.curves(g.seed, i, j) else { continue };
                    let head = w.drain[w.index(i, j)] >> IN_SHIFT & 0xf == 0;
                    for c in std::iter::once(&cv.stem).chain(cv.tribs[..cv.n_tribs].iter().map(|t| &t.1)) {
                        const M: usize = 64;
                        for m in 0..M {
                            let (p, q) = (c.at(m as f64 / M as f64), c.at((m + 1) as f64 / M as f64));
                            let (dx, dy) = ((q[0] - p[0]).abs(), (q[1] - p[1]).abs());
                            let l = (dx * dx + dy * dy).sqrt();
                            let axis = if dx.min(dy) < tan10 * dx.max(dy) { l } else { 0.0 };
                            total += l;
                            on += axis;
                            if head {
                                heads_total += l;
                                heads_on += axis;
                            }
                        }
                    }
                }
            }
            println!(
                "level {level:2}: axis bias {:.2} (heads {:.2}, head share of length {:.2})",
                on / total / (2.0 / 9.0),
                heads_on / heads_total / (2.0 / 9.0),
                heads_total / total
            );
        }
    }

    #[test]
    fn no_channel_runs_on_a_grid_line() {
        let g = Global::generate(2);
        let course = &test_rivers(&g)[0];
        let a = cube::cell_at(ROOT, course[course.len() / 2]);
        let mut worst: f64 = 0.0;
        for level in [0u8, 2, 5, 8, 11, 14] {
            let (ci, cj) = centre_at(a, level);
            let (n, share) = along_grid(&g, a.face, level, ci - 20, cj - 20, 40);
            println!("level {level:2}: {n} curves, {:.1}% of length along a grid line", share * 100.0);
            worst = worst.max(share);
            assert!(n > 50, "level {level}: {n} curves");
        }
        // A channel with no grid preference scores 9% (random headings and places); lattice paths
        // between cell centres score near 100%.
        assert!(worst < 0.08, "{:.1}% along grid lines", worst * 100.0);
    }

    #[test]
    fn every_land_cell_drains_and_links_agree() {
        let g = Global::generate(2);
        let course = &test_rivers(&g)[1]; // crosses a face edge
        let face = |c: usize| cube::cell_at(ROOT, c).face;
        let w = course.windows(2).find(|w| face(w[0]) != face(w[1])).unwrap();
        let mut total = 0;
        for level in [1u8, 2, 3, 4, 7, 10, 13] {
            // Around the river where it crosses the face edge, and on a cube corner.
            let a = cube::cell_at(ROOT, w[0]);
            let (ci, cj) = centre_at(a, level);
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
            let n = root(&g).river.iter().filter(|&&f| is_river(f)).count();
            println!("seed {seed}: {n} river cells, {} heads", heads(&g).len());
            for course in test_rivers(&g) {
                println!("  river of {} cells from {}", course.len(), course[0]);
                for level in [3u8, 4, 7, 10, 13, 16] {
                    let cells0 = if level <= 10 { usize::MAX } else { 24 };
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

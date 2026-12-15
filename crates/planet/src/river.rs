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

/// Refine one river cell (pi, pj) of `face` at level `level - 1` into its children at `level`.
pub fn refine_block(seed: u64, face: u8, level: u8, pi: i64, pj: i64, p: &Parent) -> Block {
    let mut b = Block::default();
    let out = out_dir(p.flags);
    let exit = edge_local(out, edge_offset(seed, face, level, pi, pj, out));
    // Entries, largest discharge first (the main stem), ties by direction.
    let mut entries: Vec<usize> = (0..4).filter(|&d| enters_from(p.flags, d)).collect();
    entries.sort_by(|&a, &c| p.nbr_flow[c].total_cmp(&p.nbr_flow[a]).then(a.cmp(&c)));
    let bend = |salt: i64| det::hash(seed, T_BEND, face as i64, level as i64, pi, pj ^ (salt << 40)) & 1 == 0;
    let mut s = Paths::default();
    let start = match entries.first() {
        Some(&d) => edge_local(d, edge_offset(seed, face, level, pi, pj, d)),
        None => {
            let k = (det::hash(seed, T_HEAD, face as i64, level as i64, pi, pj) % 4) as usize;
            (k & 1, k >> 1)
        }
    };
    s.route(start, exit, idx(exit), p.flow, bend(0));
    for (n, &d) in entries.iter().enumerate() {
        let e = edge_local(d, edge_offset(seed, face, level, pi, pj, d));
        s.in_mask[idx(e)] |= 1 << d;
        if s.on[idx(e)] {
            continue;
        }
        // Join an adjacent river child, the most upstream one; else go round a corner.
        let mut order: Vec<usize> = (0..4).filter(|&k| s.on[k]).collect();
        order.sort_by_key(|&k| (std::cmp::Reverse(s.dist(k)), k));
        let adj = order.iter().map(|&k| (k & 1, k >> 1)).find(|c| (c.0 == e.0) != (c.1 == e.1));
        let to = adj.unwrap_or((order[0] & 1, order[0] >> 1));
        s.route(e, to, idx(exit), p.nbr_flow[d], bend(1 + n as i64));
    }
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
    for &d in &entries {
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

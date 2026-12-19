//! Addressing: a cube-sphere. Each of six faces carries a square lattice; the lattice at level k
//! has `BASE << k` cells per face edge, so a cell at level k contains exactly four at level k+1
//! (coarser levels contain finer ones exactly). Positions use the gnomonic projection: a point
//! (u, v) on a face maps to the direction normalize(n + u·a_u + v·a_v). Addresses never depend on
//! runtime state, hardware or game version.
//!
//! The planet's rotation axis is +y (north).

use serde::{Deserialize, Serialize};

use crate::det::{dot, norm};

/// Cells per face edge at level 0 (the global pass).
pub const BASE: u32 = 128;

/// (normal, u axis, v axis) for faces +X, -X, +Y, -Y, +Z, -Z.
const FACES: [[[f64; 3]; 3]; 6] = [
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]],
    [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
    [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
    [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
    [[0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
];

/// A cell of the lattice at `level`: face, column `i` (along u) and row `j` (along v).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Cell {
    pub face: u8,
    pub level: u8,
    pub i: u32,
    pub j: u32,
}

pub fn cells_per_edge(level: u8) -> u32 {
    BASE << level
}

impl Cell {
    pub fn parent(self) -> Cell {
        assert!(self.level > 0);
        Cell { face: self.face, level: self.level - 1, i: self.i / 2, j: self.j / 2 }
    }

    /// Face coordinates of the cell centre.
    pub fn uv(self) -> (f64, f64) {
        let n = cells_per_edge(self.level) as f64;
        (-1.0 + (self.i as f64 + 0.5) * 2.0 / n, -1.0 + (self.j as f64 + 0.5) * 2.0 / n)
    }

    pub fn dir(self) -> [f64; 3] {
        let (u, v) = self.uv();
        dir_of(self.face, u, v)
    }
}

pub fn dir_of(face: u8, u: f64, v: f64) -> [f64; 3] {
    let [n, a, b] = FACES[face as usize];
    norm([n[0] + u * a[0] + v * b[0], n[1] + u * a[1] + v * b[1], n[2] + u * a[2] + v * b[2]])
}

/// Face and face coordinates of a direction.
pub fn face_uv(d: [f64; 3]) -> (u8, f64, f64) {
    let ax = [d[0].abs(), d[1].abs(), d[2].abs()];
    let face = if ax[0] >= ax[1] && ax[0] >= ax[2] {
        if d[0] >= 0.0 { 0 } else { 1 }
    } else if ax[1] >= ax[2] {
        if d[1] >= 0.0 { 2 } else { 3 }
    } else if d[2] >= 0.0 {
        4
    } else {
        5
    };
    let [n, a, b] = FACES[face as usize];
    let w = dot(d, n);
    (face, dot(d, a) / w, dot(d, b) / w)
}

/// The cell at `level` containing direction `d`.
pub fn cell_of(d: [f64; 3], level: u8) -> Cell {
    let (face, u, v) = face_uv(d);
    let n = cells_per_edge(level);
    let idx = |x: f64| (((x + 1.0) * 0.5 * n as f64).floor() as i64).clamp(0, n as i64 - 1) as u32;
    Cell { face, level, i: idx(u), j: idx(v) }
}

/// The cell named by lattice coordinates (i, j) of `face` at `level`, which may lie past the
/// face's edges (by less than a face). The lattices of two faces meet one to one along their
/// shared edge (the gnomonic edge maps linearly), so the lattice unfolds across an edge exactly,
/// in integers. Past a corner, where the unfolded lattice has no unique cell (three faces meet),
/// the edge with the larger overshoot is crossed first, u on a tie: a fixed rule, so every
/// window asks for the same cell (I1).
pub fn wrap(face: u8, level: u8, i: i64, j: i64) -> Cell {
    let n = cells_per_edge(level) as i64;
    let over = |x: i64| if x < 0 { -x } else { (x - n + 1).max(0) };
    let (oi, oj) = (over(i), over(j));
    if oi == 0 && oj == 0 {
        return Cell { face, level, i: i as u32, j: j as u32 };
    }
    assert!(oi <= n && oj <= n, "lattice point more than a face past the edge");
    let [nf, a, b] = FACES[face as usize];
    // Cross the u edge (along = j) or the v edge (along = i).
    let (axis, along_axis, x, along) = if oi >= oj { (a, b, i, j) } else { (b, a, j, i) };
    let out = if x < 0 { neg(axis) } else { axis };
    let depth = over(x); // 1 for the first cell past the edge
    let f2 = FACES.iter().position(|f| f[0] == out).expect("cube face") as u8;
    let [_, a2, b2] = FACES[f2 as usize];
    // On the new face, our normal points to the shared edge and our along axis runs along it.
    let edge_side = |ax: [f64; 3]| dot(nf, ax);
    let dir_along = |ax: [f64; 3]| dot(along_axis, ax);
    let into = |side: f64| if side > 0.0 { n - depth } else { depth - 1 };
    let map_along = |s: f64| if s > 0.0 { along } else { n - 1 - along };
    let (i2, j2) = if edge_side(a2) != 0.0 {
        (into(edge_side(a2)), map_along(dir_along(b2)))
    } else {
        (map_along(dir_along(a2)), into(edge_side(b2)))
    };
    wrap(f2, level, i2, j2)
}

/// Whether the direction a cell's edge `d` runs along (+j for d 0 and 1, +i for 2 and 3) points
/// the way x + y + z grows. Along a face edge both faces' along axes lie on the same cube edge, so
/// this orients the edge the same way from either side (channel crossings, decision 0025).
pub fn along_positive(face: u8, d: usize) -> bool {
    let [_, a, b] = FACES[face as usize];
    let v = if d < 2 { b } else { a };
    v[0] + v[1] + v[2] > 0.0
}

fn neg(v: [f64; 3]) -> [f64; 3] {
    [-v[0], -v[1], -v[2]]
}

/// The four edge neighbours (+u, -u, +v, -v), crossing face edges where needed.
pub fn neighbours4(c: Cell) -> [Cell; 4] {
    let (i, j) = (c.i as i64, c.j as i64);
    [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(di, dj)| wrap(c.face, c.level, i + di, j + dj))
}

/// Dense index of a cell at one level: face-major, then row, then column.
pub fn index(c: Cell) -> usize {
    let n = cells_per_edge(c.level) as usize;
    (c.face as usize * n + c.j as usize) * n + c.i as usize
}

pub fn cell_at(level: u8, idx: usize) -> Cell {
    let n = cells_per_edge(level) as usize;
    Cell { face: (idx / (n * n)) as u8, level, i: (idx % n) as u32, j: ((idx / n) % n) as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_round_trip_to_their_cell() {
        for level in [0u8, 3, 9] {
            let n = cells_per_edge(level);
            for face in 0..6u8 {
                for (i, j) in [(0, 0), (n - 1, 0), (n / 2, n / 3), (n - 1, n - 1)] {
                    let c = Cell { face, level, i, j };
                    assert_eq!(cell_of(c.dir(), level), c);
                }
            }
        }
    }

    #[test]
    fn neighbours_are_mutual_across_face_edges() {
        let n = cells_per_edge(0);
        for face in 0..6u8 {
            for (i, j) in [(0, 5), (n - 1, 5), (7, 0), (7, n - 1), (0, 0)] {
                let c = Cell { face, level: 0, i, j };
                for nb in neighbours4(c) {
                    assert_ne!(nb, c);
                    assert!(neighbours4(nb).contains(&c), "{c:?} -> {nb:?}");
                }
            }
        }
    }

    #[test]
    fn wrap_matches_the_sphere_across_every_edge() {
        // One cell past an edge, the unfolded lattice and the extended face plane agree.
        for level in [0u8, 4, 12] {
            let n = cells_per_edge(level) as i64;
            for face in 0..6u8 {
                for m in [1, n / 3, n - 2] {
                    for (i, j) in [(-1, m), (n, m), (m, -1), (m, n)] {
                        let h = 2.0 / n as f64;
                        let (u, v) = (-1.0 + (i as f64 + 0.5) * h, -1.0 + (j as f64 + 0.5) * h);
                        assert_eq!(wrap(face, level, i, j), cell_of(dir_of(face, u, v), level), "{face} {i} {j}");
                    }
                }
            }
        }
    }

    #[test]
    fn wrap_steps_back_the_way_it_came() {
        // Step k cells past an edge, then k cells back along the unfolded lattice: the start cell.
        let level = 5;
        let n = cells_per_edge(level) as i64;
        for face in 0..6u8 {
            for (i, j, di, dj) in [(n - 1, 7, 1, 0), (0, 9, -1, 0), (11, n - 1, 0, 1), (13, 0, 0, -1)] {
                for k in 1..4 {
                    let c = wrap(face, level, i + k * di, j + k * dj);
                    // Walk back from c toward face: the neighbour that reduces distance to start.
                    let mut cur = c;
                    for _ in 0..k {
                        let start = Cell { face, level, i: i as u32, j: j as u32 };
                        let d0 = dist(cur.dir(), start.dir());
                        cur = *neighbours4(cur)
                            .iter()
                            .min_by(|x, y| dist(x.dir(), start.dir()).total_cmp(&dist(y.dir(), start.dir())))
                            .unwrap();
                        assert!(dist(cur.dir(), start.dir()) < d0);
                    }
                    assert_eq!(cur, Cell { face, level, i: i as u32, j: j as u32 });
                }
            }
        }
    }

    fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
        let d = crate::det::sub(a, b);
        dot(d, d)
    }

    #[test]
    fn children_lie_inside_their_parent() {
        let c = Cell { face: 4, level: 6, i: 1234, j: 4321 };
        assert_eq!(cell_of(c.dir(), 5), c.parent());
        assert_eq!(cell_of(c.dir(), 0), Cell { face: 4, level: 0, i: 1234 >> 6, j: 4321 >> 6 });
    }
}

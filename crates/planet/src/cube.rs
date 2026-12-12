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

/// The four edge neighbours (+u, -u, +v, -v), crossing face edges where needed.
pub fn neighbours4(c: Cell) -> [Cell; 4] {
    let n = cells_per_edge(c.level) as i64;
    let step = |di: i64, dj: i64| {
        let (i, j) = (c.i as i64 + di, c.j as i64 + dj);
        if (0..n).contains(&i) && (0..n).contains(&j) {
            Cell { face: c.face, level: c.level, i: i as u32, j: j as u32 }
        } else {
            // Extend the face plane one cell past its edge and find where that lands.
            let u = -1.0 + (i as f64 + 0.5) * 2.0 / n as f64;
            let v = -1.0 + (j as f64 + 0.5) * 2.0 / n as f64;
            cell_of(dir_of(c.face, u, v), c.level)
        }
    };
    [step(1, 0), step(-1, 0), step(0, 1), step(0, -1)]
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
    fn children_lie_inside_their_parent() {
        let c = Cell { face: 4, level: 6, i: 1234, j: 4321 };
        assert_eq!(cell_of(c.dir(), 5), c.parent());
        assert_eq!(cell_of(c.dir(), 0), Cell { face: 4, level: 0, i: 1234 >> 6, j: 4321 >> 6 });
    }
}

//! Tiles: the unit the map (and later the descent) asks the cascade for. A tile is a square of
//! TILE x TILE cells of one face at one level, so level 0 has one tile per face and every tile has
//! exactly four children at the next level: a quadtree over the cube. A tile carries a BORDER-cell
//! ring of its neighbours' cells (across face edges where it touches one) so it can be shaded and
//! interpolated on its own. Its content is `cascade::window` over its cells, so it depends only on
//! the seed and the address, never on which tiles were asked for first or on which thread (I1, P4).

use crate::cascade::{self, Grid, MAX_LEVEL};
use crate::cube::{self, Cell};
use crate::global::Global;

/// Cells per tile edge. Equal to `cube::BASE`, so a level-0 tile is a whole face.
pub const TILE: u32 = cube::BASE;
/// Cells of the neighbouring tiles carried on each side.
pub const BORDER: u32 = 2;
/// Samples per tile edge, border included.
pub const SIDE: u32 = TILE + 2 * BORDER;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub face: u8,
    pub level: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    pub fn tiles_per_edge(level: u8) -> u32 {
        1 << level
    }

    pub fn root(face: u8) -> TileId {
        TileId { face, level: 0, x: 0, y: 0 }
    }

    /// The tile holding a cell.
    pub fn of(c: Cell) -> TileId {
        TileId { face: c.face, level: c.level, x: c.i / TILE, y: c.j / TILE }
    }

    pub fn parent(self) -> Option<TileId> {
        (self.level > 0).then(|| TileId { face: self.face, level: self.level - 1, x: self.x / 2, y: self.y / 2 })
    }

    pub fn children(self) -> [TileId; 4] {
        assert!(self.level < MAX_LEVEL);
        let (l, x, y) = (self.level + 1, self.x * 2, self.y * 2);
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| TileId { face: self.face, level: l, x: x + dx, y: y + dy })
    }

    /// One integer naming the tile: face (3 bits), level (5), x and y (24 each).
    pub fn key(self) -> u64 {
        (self.face as u64) << 61 | (self.level as u64) << 56 | (self.x as u64) << 28 | self.y as u64
    }

    /// Lattice coordinates of the tile's first interior cell.
    pub fn origin(self) -> (i64, i64) {
        (self.x as i64 * TILE as i64, self.y as i64 * TILE as i64)
    }
}

/// The tile's cells and its border ring: a SIDE x SIDE window whose interior starts at
/// (BORDER, BORDER).
pub fn build(g: &Global, id: TileId) -> Grid {
    let (i0, j0) = id.origin();
    let b = BORDER as i64;
    cascade::window(g, id.face, id.level, i0 - b, j0 - b, SIDE as usize, SIDE as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_holds_the_cells_any_window_gives() {
        let g = Global::generate(3);
        let id = TileId { face: 2, level: 9, x: 300, y: 41 };
        let t = build(&g, id);
        let (i0, j0) = id.origin();
        let w = cascade::window(&g, 2, 9, i0 + 60, j0 - 7, 90, 30);
        for j in j0 - 2..j0 + 23 {
            for i in i0 + 60..i0 + 130 {
                assert_eq!(t.at(i, j).0.to_bits(), w.at(i, j).0.to_bits(), "{i} {j}");
            }
        }
    }

    #[test]
    fn a_border_is_the_neighbours_interior_across_face_edges() {
        let g = Global::generate(4);
        for level in [0u8, 5] {
            let n = TileId::tiles_per_edge(level);
            for face in 0..6u8 {
                // The tile in a face corner: its border crosses two edges and the corner.
                let id = TileId { face, level, x: n - 1, y: n - 1 };
                let t = build(&g, id);
                let (i0, j0) = id.origin();
                for (di, dj) in [(TILE as i64, 5), (TILE as i64 + 1, 70), (9, TILE as i64), (40, -2), (-1, 3)] {
                    let (i, j) = (i0 + di, j0 + dj);
                    let c = cube::wrap(face, level, i, j);
                    let other = build(&g, TileId::of(c));
                    assert_eq!(
                        t.at(i, j).0.to_bits(),
                        other.at(c.i as i64, c.j as i64).0.to_bits(),
                        "{face} {level} {i} {j}"
                    );
                }
            }
        }
    }

    #[test]
    fn four_children_average_to_their_parent_tile() {
        let g = Global::generate(5);
        let id = TileId { face: 1, level: 11, x: 1500, y: 2047 };
        let p = build(&g, id);
        let kids: Vec<Grid> = id.children().iter().map(|&c| build(&g, c)).collect();
        let (i0, j0) = id.origin();
        let child_at = |i: i64, j: i64| {
            let c = TileId { face: 1, level: 12, x: (i / TILE as i64) as u32, y: (j / TILE as i64) as u32 };
            let k = id.children().iter().position(|&x| x == c).unwrap();
            kids[k].at(i, j).0
        };
        for j in j0..j0 + TILE as i64 {
            for i in i0..i0 + TILE as i64 {
                let m = (child_at(2 * i, 2 * j)
                    + child_at(2 * i + 1, 2 * j)
                    + child_at(2 * i, 2 * j + 1)
                    + child_at(2 * i + 1, 2 * j + 1))
                    * 0.25;
                let e = p.at(i, j).0;
                assert!((m - e).abs() <= 1e-9 * e.abs().max(1.0), "{i} {j}: {m} vs {e}");
            }
        }
    }

    #[test]
    fn keys_are_unique_at_the_extremes() {
        let n = TileId::tiles_per_edge(MAX_LEVEL) - 1;
        let a = TileId { face: 5, level: MAX_LEVEL, x: n, y: 0 };
        let b = TileId { face: 5, level: MAX_LEVEL, x: 0, y: n };
        assert_ne!(a.key(), b.key());
        assert_eq!(a.key() >> 61, 5);
        assert_eq!((a.key() >> 56) & 31, MAX_LEVEL as u64);
    }

    /// Build time per tile at each level (release: cargo test --release -p linger-planet -- --ignored
    /// --nocapture tile_cost).
    #[test]
    #[ignore]
    fn tile_cost() {
        let g = Global::generate(1);
        for level in 0..=MAX_LEVEL {
            let n = TileId::tiles_per_edge(level);
            let t = std::time::Instant::now();
            for k in 0..8u32 {
                build(&g, TileId { face: 4, level, x: (n / 3 + k) % n, y: n / 2 });
            }
            println!("level {level:2}: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / 8.0);
        }
    }
}

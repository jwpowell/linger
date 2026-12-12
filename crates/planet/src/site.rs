//! Choosing the starting place and the local frame around it. For the POC the place is a dry
//! desert wash at the foot of a rocky slope, so the search looks for a hot-desert cell on a
//! mountain front, then for the foot of the steepest slope inside it at about 600 m resolution.

use serde::{Deserialize, Serialize};

use crate::cascade;
use crate::cube::{self, BASE, Cell};
use crate::det::{cross, dot, norm, scale, sub};
use crate::global::{Biome, Global};

/// Level used to find the foot of the slope (about 600 m cells).
const FOOT_LEVEL: u8 = 7;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Site {
    pub cell: Cell,
    pub face: u8,
    /// Face coordinates of the anchor.
    pub u: f64,
    pub v: f64,
    pub dir: [f64; 3],
    /// Elevation of the anchor at the foot-finding level (m).
    pub elevation_m: f64,
    pub biome: Biome,
    pub sin_latitude: f64,
    /// Local frame: east, north and up unit vectors at the anchor.
    pub east: [f64; 3],
    pub north: [f64; 3],
    pub up: [f64; 3],
    /// How the place was chosen, for labels and logs.
    pub why: String,
}

pub fn choose(g: &Global) -> Site {
    let n = BASE as i64;
    let mut best: Option<(f64, usize, String)> = None;
    for pass in 0..3 {
        for c in 0..g.n {
            let cell = cube::cell_at(0, c);
            let (i, j) = (cell.i as i64, cell.j as i64);
            if i < n / 8 || j < n / 8 || i >= n - n / 8 || j >= n - n / 8 {
                continue; // stay well inside a face so the cascade never crosses an edge
            }
            let wanted = match pass {
                0 => g.biome[c] == Biome::HotDesert,
                1 => matches!(g.biome[c], Biome::HotDesert | Biome::ColdDesert),
                _ => matches!(g.biome[c], Biome::HotDesert | Biome::ColdDesert | Biome::Shrubland | Biome::Savanna),
            };
            let e = g.elevation[c];
            if !wanted || !(200.0..2200.0).contains(&e) {
                continue;
            }
            // Highest ground within two cells: a mountain front nearby.
            let mut ring = vec![c];
            for _ in 0..2 {
                let next: Vec<usize> = ring.iter().flat_map(|&k| g.nbr[k].map(|x| x as usize)).collect();
                ring.extend(next);
            }
            let peak = ring.iter().map(|&k| g.elevation[k]).fold(f64::MIN, f64::max);
            let rise = peak - e;
            if rise < 400.0 {
                continue;
            }
            let score = rise - (g.precipitation[c] - 120.0).abs();
            if best.as_ref().is_none_or(|b| score > b.0) {
                let why = format!("{:?} at {:.0} m with ground {:.0} m higher within 160 km", g.biome[c], e, rise);
                best = Some((score, c, why));
            }
        }
        if best.is_some() {
            break;
        }
    }
    let (_, c, why) = best.expect("the planet has no dry land for a wash");
    let cell = cube::cell_at(0, c);

    // Foot of the slope: inside the cell, the low point with the biggest rise within three cells.
    let k = 1i64 << FOOT_LEVEL;
    let (i0, j0) = (cell.i as i64 * k, cell.j as i64 * k);
    let grid = cascade::window(g, cell.face, FOOT_LEVEL, i0 - 3, j0 - 3, k as usize + 6, k as usize + 6);
    let mut foot = (f64::MIN, i0, j0);
    for j in j0..j0 + k {
        for i in i0..i0 + k {
            let (e, _) = grid.at(i, j);
            let mut rise: f64 = 0.0;
            for dj in -3..=3 {
                for di in -3..=3 {
                    rise = rise.max(grid.at(i + di, j + dj).0 - e);
                }
            }
            let flat =
                (grid.at(i + 1, j).0 - grid.at(i - 1, j).0).abs() + (grid.at(i, j + 1).0 - grid.at(i, j - 1).0).abs();
            let score = rise - 2.0 * flat;
            if score > foot.0 {
                foot = (score, i, j);
            }
        }
    }
    let (_, fi, fj) = foot;
    let nl = cube::cells_per_edge(FOOT_LEVEL) as f64;
    let (u, v) = (-1.0 + (fi as f64 + 0.5) * 2.0 / nl, -1.0 + (fj as f64 + 0.5) * 2.0 / nl);
    let dir = cube::dir_of(cell.face, u, v);
    let up = dir;
    let east = norm(cross([0.0, 1.0, 0.0], up));
    let north = norm(cross(up, east));
    Site {
        cell,
        face: cell.face,
        u,
        v,
        dir,
        elevation_m: grid.at(fi, fj).0,
        biome: g.biome[c],
        sin_latitude: dir[1],
        east,
        north,
        up,
        why: format!("{why}; foot of the steepest slope in the cell"),
    }
}

impl Site {
    /// Planet-centred position of the local origin: the anchor direction at the anchor elevation.
    pub fn origin(&self, radius_m: f64) -> [f64; 3] {
        scale(self.dir, radius_m + self.elevation_m)
    }

    /// Local coordinates (x east, y up, z south) of a planet-centred point.
    pub fn to_local(&self, radius_m: f64, p: [f64; 3]) -> [f64; 3] {
        let d = sub(p, self.origin(radius_m));
        [dot(d, self.east), dot(d, self.up), -dot(d, self.north)]
    }

    /// Direction from the planet centre through a point of the local tangent plane.
    pub fn dir_at(&self, radius_m: f64, x: f64, z: f64) -> [f64; 3] {
        let o = self.origin(radius_m);
        norm([
            o[0] + x * self.east[0] - z * self.north[0],
            o[1] + x * self.east[1] - z * self.north[1],
            o[2] + x * self.east[2] - z * self.north[2],
        ])
    }
}

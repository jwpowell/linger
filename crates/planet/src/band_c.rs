//! Band C (W6): the region from tens of metres down to about a metre, read from band B's solved
//! fields. This first slice interpolates band B smoothly (Catmull-Rom on the grid) and carries its
//! fields to any point; the hillslope processes (talus under cliffs, channel reaches from the
//! spine, rills) refine it next. Everything is a pure function of the solved region and the point.

use crate::band_b::Region;
use crate::region::RegionInput;

/// A point's handed-down state.
#[derive(Clone, Copy, Debug)]
pub struct Fields {
    /// Surface elevation (m).
    pub height: f64,
    /// Loose cover over the rock (m).
    pub loose: f64,
    /// Bed under the cover (index into the rock column; `layers.len()` is the basement).
    pub layer: usize,
    /// Contributing area (m²) of the nearest cell: where water gathers.
    pub area: f64,
    /// On an arid basin's flat floor.
    pub playa: bool,
}

/// Band B's solve with what band C reads from it.
pub struct RegionField {
    pub input: RegionInput,
    pub region: Region,
}

/// Catmull-Rom weights for a fraction t in [0, 1).
fn cr(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [0.5 * (-t3 + 2.0 * t2 - t), 0.5 * (3.0 * t3 - 5.0 * t2 + 2.0), 0.5 * (-3.0 * t3 + 4.0 * t2 + t), 0.5 * (t3 - t2)]
}

impl RegionField {
    pub fn new(input: RegionInput, region: Region) -> Self {
        RegionField { input, region }
    }

    pub fn size_m(&self) -> f64 {
        self.region.n as f64 * self.region.cell
    }

    /// Grid position of region point (x, z): the cell below-left of it and the fractions.
    fn grid(&self, x: f64, z: f64) -> (i64, i64, f64, f64) {
        let r = &self.region;
        let gx = (x / r.cell - 0.5).clamp(0.0, (r.n - 1) as f64);
        let gz = (z / r.cell - 0.5).clamp(0.0, (r.n - 1) as f64);
        let (i, j) = (gx.floor() as i64, gz.floor() as i64);
        (i, j, gx - i as f64, gz - j as f64)
    }

    fn at(&self, v: &[f64], i: i64, j: i64) -> f64 {
        let n = self.region.n as i64;
        v[(j.clamp(0, n - 1) * n + i.clamp(0, n - 1)) as usize]
    }

    /// Surface elevation at region point (x, z) (m), smooth (C1) between cell centres.
    pub fn height(&self, x: f64, z: f64) -> f64 {
        let (i, j, u, v) = self.grid(x, z);
        let (wu, wv) = (cr(u), cr(v));
        let mut h = 0.0;
        for (b, wb) in wv.iter().enumerate() {
            let mut row = 0.0;
            for (a, wa) in wu.iter().enumerate() {
                row += wa * self.at(&self.region.z, i - 1 + a as i64, j - 1 + b as i64);
            }
            h += wb * row;
        }
        h
    }

    /// The handed-down state at region point (x, z).
    pub fn fields(&self, x: f64, z: f64) -> Fields {
        let (i, j, u, v) = self.grid(x, z);
        let bil = |f: &[f64]| {
            let a = self.at(f, i, j) + (self.at(f, i + 1, j) - self.at(f, i, j)) * u;
            let b = self.at(f, i, j + 1) + (self.at(f, i + 1, j + 1) - self.at(f, i, j + 1)) * u;
            a + (b - a) * v
        };
        let r = &self.region;
        let n = r.n as i64;
        let (ni, nj) = ((i + (u >= 0.5) as i64).clamp(0, n - 1), (j + (v >= 0.5) as i64).clamp(0, n - 1));
        let k = (nj * n + ni) as usize;
        Fields {
            height: self.height(x, z),
            loose: bil(&r.loose),
            layer: r.layer[k] as usize,
            area: r.area[k],
            playa: r.playa[k],
        }
    }

    /// A plain tint for the form view: playa, loose cover, or the bed's own.
    pub fn tint(&self, f: &Fields) -> [f64; 3] {
        if f.playa {
            [0.78, 0.76, 0.7]
        } else if f.loose > 1.0 {
            let t = ((f.loose - 1.0) / 3.0).min(1.0);
            let rock = self.input.layer(f.layer).tint;
            let alluvium = [0.72, 0.64, 0.5];
            [0, 1, 2].map(|c| rock[c] + (alluvium[c] - rock[c]) * t)
        } else {
            self.input.layer(f.layer).tint
        }
    }
}

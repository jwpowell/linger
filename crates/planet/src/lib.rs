//! S1 Planet Generator. The base world is a pure function of the seed and the generator version
//! (I1): a global pass at save creation (plates, uplift, climate, drainage, broad erosion, biomes,
//! astronomy), then a refinement cascade from about 78 km cells down to about a centimetre, each
//! level constrained by the one above. Only exactly rounded floating point is used, so the output
//! is bit-identical on every supported machine (P4); `clippy.toml` here enforces it, and the
//! pinned hashes in the tests and in CI on two CPU architectures check it.

pub mod astro;
pub mod cascade;
pub mod cube;
pub mod det;
pub mod global;
pub mod micro;
pub mod river;
pub mod site;
pub mod tile;
pub mod wash;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use astro::Astronomy;
pub use global::{Biome, Global};
pub use site::Site;
pub use wash::Wash;

/// Pinned for the life of a save. Bump it whenever generated content changes, and update the
/// pinned hashes in the same commit.
pub const GENERATOR_VERSION: u32 = 12;

pub struct Planet {
    pub seed: u64,
    pub global: Global,
    pub astro: Astronomy,
    pub site: Site,
}

/// A heightfield on a regular grid of the site's local frame: x east, z south, y up (m).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Patch {
    /// Samples per side; the patch spans `(n - 1) * spacing` metres, centred on the site.
    pub n: usize,
    pub spacing: f64,
    pub level: u8,
    pub heights: Vec<f64>,
}

impl Patch {
    pub fn half_extent(&self) -> f64 {
        (self.n - 1) as f64 * self.spacing * 0.5
    }

    /// Height at local (x, z) by bilinear interpolation; clamped at the patch edge.
    pub fn height(&self, x: f64, z: f64) -> f64 {
        let h = self.half_extent();
        let fx = ((x + h) / self.spacing).clamp(0.0, (self.n - 1) as f64);
        let fz = ((z + h) / self.spacing).clamp(0.0, (self.n - 1) as f64);
        let (ix, iz) = ((fx.floor() as usize).min(self.n - 2), (fz.floor() as usize).min(self.n - 2));
        let (tx, tz) = (fx - ix as f64, fz - iz as f64);
        let e = |a: usize, b: usize| self.heights[b * self.n + a];
        let top = e(ix, iz) + (e(ix + 1, iz) - e(ix, iz)) * tx;
        let bot = e(ix, iz + 1) + (e(ix + 1, iz + 1) - e(ix, iz + 1)) * tx;
        top + (bot - top) * tz
    }

    pub fn hash(&self) -> String {
        let mut h = det::Hasher::default();
        h.u64(self.n as u64);
        h.f64(self.spacing);
        h.f64s(&self.heights);
        h.hex()
    }
}

impl Planet {
    pub fn generate(seed: u64) -> Planet {
        let global = Global::generate(seed);
        let astro = Astronomy::generate(seed);
        let site = site::choose(&global);
        Planet { seed, global, astro, site }
    }

    pub fn radius_m(&self) -> f64 {
        self.global.radius_m
    }

    /// The coarsest level whose cells at the site are no larger than `spacing / 2`.
    pub fn level_for(&self, spacing: f64) -> u8 {
        let mut level = 0u8;
        while level < cascade::MAX_LEVEL && self.cell_size_m(level) > spacing * 0.5 {
            level += 1;
        }
        level
    }

    /// Approximate cell edge at the site for a level (m).
    pub fn cell_size_m(&self, level: u8) -> f64 {
        let a = cube::dir_of(self.site.face, self.site.u, self.site.v);
        let du = 2.0 / cube::cells_per_edge(level) as f64;
        let b = cube::dir_of(self.site.face, self.site.u + du, self.site.v);
        let d = det::sub(a, b);
        det::dot(d, d).sqrt() * self.radius_m()
    }

    /// Face lattice coordinates (cell centres at integers) of local point (x, z) at a level.
    fn lattice(&self, level: u8, x: f64, z: f64) -> (f64, f64) {
        let d = self.site.dir_at(self.radius_m(), x, z);
        let (face, u, v) = cube::face_uv(d);
        assert_eq!(face, self.site.face, "patch crosses a face edge");
        let n = cube::cells_per_edge(level) as f64;
        ((u + 1.0) * 0.5 * n - 0.5, (v + 1.0) * 0.5 * n - 0.5)
    }

    /// Sample the cascade onto a local grid of `n` x `n` points, `spacing` metres apart.
    pub fn patch(&self, n: usize, spacing: f64) -> Patch {
        let level = self.level_for(spacing);
        let half = (n - 1) as f64 * spacing * 0.5;
        let corners = [(-half, -half), (half, -half), (-half, half), (half, half)];
        let lat: Vec<(f64, f64)> = corners.iter().map(|&(x, z)| self.lattice(level, x, z)).collect();
        let i0 = lat.iter().map(|p| p.0.floor() as i64).min().unwrap() - 2;
        let j0 = lat.iter().map(|p| p.1.floor() as i64).min().unwrap() - 2;
        let i1 = lat.iter().map(|p| p.0.ceil() as i64).max().unwrap() + 2;
        let j1 = lat.iter().map(|p| p.1.ceil() as i64).max().unwrap() + 2;
        let grid = cascade::window(
            &self.global,
            self.site.face,
            level,
            i0,
            j0,
            (i1 - i0 + 1) as usize,
            (j1 - j0 + 1) as usize,
        );
        let r = self.radius_m();
        let mut heights = Vec::with_capacity(n * n);
        for iz in 0..n {
            for ix in 0..n {
                let (x, z) = (ix as f64 * spacing - half, iz as f64 * spacing - half);
                let (fi, fj) = self.lattice(level, x, z);
                let e = grid.sample(fi, fj);
                let d = self.site.dir_at(r, x, z);
                let p = det::scale(d, r + e);
                heights.push(self.site.to_local(r, p)[1]);
            }
        }
        Patch { n, spacing, level, heights }
    }

    /// Pinned digests of every generated layer: the global pass, astronomy, the site, the cascade
    /// at five levels around the site, and a near-field patch.
    /// The near-field patch and its process-driven dressing (W2).
    pub fn wash(&self, n: usize, spacing: f64) -> (Patch, Wash) {
        let p = self.patch(n, spacing);
        let w = Wash::generate(self.seed, &self.global, &self.site, n, spacing, &p.heights);
        (p, w)
    }

    pub fn hashes(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        m.insert("generator_version".into(), GENERATOR_VERSION.to_string());
        m.insert("global".into(), self.global.hash());
        m.insert("astronomy".into(), self.astro.hash());
        let mut h = det::Hasher::default();
        h.u64(cube::index(self.site.cell) as u64);
        h.f64s(&[self.site.u, self.site.v, self.site.elevation_m]);
        m.insert("site".into(), h.hex());
        for level in [4u8, 8, 12, 16, 20] {
            let n = cube::cells_per_edge(level) as f64;
            let ci = ((self.site.u + 1.0) * 0.5 * n) as i64;
            let cj = ((self.site.v + 1.0) * 0.5 * n) as i64;
            let g = cascade::window(&self.global, self.site.face, level, ci - 16, cj - 16, 32, 32);
            m.insert(format!("cascade_level_{level:02}"), g.hash());
        }
        m.insert("patch_64m".into(), self.patch(129, 0.5).hash());
        let w = self.wash(257, 0.5).1;
        m.insert("wash_128m".into(), w.hash());
        // Micro-relief of every surface on a 64 x 64 grid at 7 mm (R2).
        let micro = micro::Micro::new(self.seed, [0.6, -0.8], &w);
        let mut h = det::Hasher::default();
        for s in [wash::Surface::Pavement, wash::Surface::BedSand, wash::Surface::BarGravel, wash::Surface::Bank] {
            for j in 0..64 {
                for i in 0..64 {
                    let r = micro.sample(s, i as f64 * 0.007 - 3.1, j as f64 * 0.007 + 1.7);
                    h.f64(r.dh);
                    h.u64(r.clast_id);
                    h.f64(r.edge);
                }
            }
        }
        m.insert("micro_45cm".into(), h.hex());
        // Map tiles on every face and edge from planet scale to the finest level (M1).
        let tiles = tile::sample_set(self.seed).into_iter().map(|id| (id, tile::digest(&self.global, id))).collect();
        m.insert("tiles".into(), tile::set_digest(&tiles));
        m
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub seed: u64,
    pub hashes: BTreeMap<String, String>,
}

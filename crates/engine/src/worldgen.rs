//! The engine's view of S1. The ground comes from the planet generator (crates/planet): the
//! global pass picks a desert fan at the foot of a mountain front, the refinement cascade gives
//! the heights around it, and the wash dressing (W2) cuts the channel and places debris, drift and
//! shrubs by process, each with a label. Everything here is a pure function of the seed (I1) using
//! exactly rounded arithmetic (P4).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use glam::DVec3;
use linger_planet::wash::{Deposit, Item, Surface};
use linger_planet::{Patch, Planet, Wash, det};

/// Near-field ground: 513 x 513 samples, 0.5 m apart (256 m across), centred on the site.
pub const PATCH_N: usize = 513;
pub const PATCH_SPACING: f64 = 0.5;

pub struct World {
    pub planet: Planet,
    /// The cascade's heights before dressing.
    pub patch: Patch,
    /// The dressed ground the player walks on.
    pub ground: Patch,
    pub wash: Wash,
    /// Quads (row-major, (n - 1)²) where the channel cut runs: there the near field draws the cut
    /// itself (nearfield::base_height) instead of the samples' triangles.
    pub cut_quads: Vec<bool>,
    /// Heights of the coarse ground mesh: the dressed heights, lowered in cut quads so the mesh
    /// lies under the cut the near field draws.
    pub coarse: Vec<f64>,
}

/// The generated world for a seed, built once per process and shared.
pub fn world(seed: u64) -> &'static World {
    // Tile workers call this per vertex; a per-thread copy of the last answer keeps them off the
    // lock, which serialised them and stalled frames after a jump (B1).
    thread_local! {
        static LAST: std::cell::Cell<Option<(u64, &'static World)>> = const { std::cell::Cell::new(None) };
    }
    if let Some((s, w)) = LAST.with(|c| c.get())
        && s == seed
    {
        return w;
    }
    let w = world_locked(seed);
    LAST.with(|c| c.set(Some((seed, w))));
    w
}

fn world_locked(seed: u64) -> &'static World {
    static WORLDS: OnceLock<Mutex<HashMap<u64, &'static World>>> = OnceLock::new();
    let mut m = WORLDS.get_or_init(Default::default).lock().unwrap();
    m.entry(seed).or_insert_with(|| {
        let t = std::time::Instant::now();
        let planet = Planet::generate(seed);
        let (patch, wash) = planet.wash(PATCH_N, PATCH_SPACING);
        let ground = Patch { heights: wash.heights.clone(), ..patch.clone() };
        log::info!(
            "planet {seed}: {} at sin(lat) {:.3}, cascade level {} for the near field; wash {:.0} m wide, {:.1} m deep \
             from {:.0} km²; generated in {:.0} ms",
            planet.site.why,
            planet.site.sin_latitude,
            patch.level,
            wash.flow.width_m,
            wash.flow.depth_m,
            wash.flow.catchment_km2,
            t.elapsed().as_secs_f64() * 1e3
        );
        let cut_quads = cut_quads(&patch, &wash);
        let mut w = World { planet, patch, ground, wash, cut_quads, coarse: Vec::new() };
        w.coarse = crate::nearfield::coarse_heights(&w);
        Box::leak(Box::new(w))
    })
}

/// Quads with a carved corner, grown by one quad: between samples the cut can dip a little where
/// no sample was carved.
fn cut_quads(patch: &Patch, wash: &Wash) -> Vec<bool> {
    let n = patch.n;
    let m = n - 1;
    let carved = |i: usize, j: usize| wash.heights[j * n + i] != patch.heights[j * n + i];
    let mut hit = vec![false; m * m];
    for j in 0..m {
        for i in 0..m {
            hit[j * m + i] = carved(i, j) || carved(i + 1, j) || carved(i, j + 1) || carved(i + 1, j + 1);
        }
    }
    let mut out = vec![false; m * m];
    for j in 0..m {
        for i in 0..m {
            if hit[j * m + i] {
                for b in j.saturating_sub(1)..(j + 2).min(m) {
                    for a in i.saturating_sub(1)..(i + 2).min(m) {
                        out[b * m + a] = true;
                    }
                }
            }
        }
    }
    out
}

/// Integer hash of a seed and lattice coordinates. Bit-identical everywhere.
pub fn hash3(seed: u64, x: i64, y: i64, z: i64) -> u64 {
    det::hash(seed, 0x5745_4c31, x, y, z, 0)
}

pub fn unit(h: u64) -> f64 {
    det::unit(h)
}

/// Ground height in metres at a local position (x east, z south), from the generated patch.
pub fn ground_height(seed: u64, x: f64, z: f64) -> f64 {
    world(seed).ground.height(x, z)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Rock,
    Box,
    Plant,
    /// A twig or dry stem.
    Drift,
}

pub const ROCK_VARIANTS: u32 = 4;

#[derive(Clone, Debug)]
pub struct BaseObject {
    pub id: String,
    pub kind: Kind,
    pub variant: u32,
    pub material: u32,
    pub pos: DVec3,
    pub yaw: f64,
    pub scale: f64,
}

/// Base objects placed by the wash dressing (W2). Identity derives from the placement's index
/// within its kind, so a record always names the same stone.
pub fn base_objects(seed: u64) -> Vec<BaseObject> {
    let w = &world(seed).wash;
    let mut count = [0usize; 4];
    let mut out = Vec::with_capacity(w.placements.len());
    for (k, p) in w.placements.iter().enumerate() {
        let slot = p.item as usize;
        let i = count[slot];
        count[slot] += 1;
        let h = |c: i64| unit(hash3(seed, k as i64, c, 31));
        let (name, kind, material, sink) = match p.item {
            Item::Cobble | Item::Boulder => {
                let varnished = w.surface[surface_index(seed, p.pos[0], p.pos[2])] == Surface::Pavement;
                let m = if varnished {
                    MAT_VARNISHED
                } else if h(1) < 0.35 {
                    MAT_BASALT
                } else {
                    MAT_SANDSTONE
                };
                (if p.item == Item::Cobble { "cobble" } else { "boulder" }, Kind::Rock, m, 0.05)
            }
            Item::Drift => ("drift", Kind::Drift, MAT_DRIFT, 0.0),
            Item::Shrub => ("shrub", Kind::Plant, MAT_SHRUB, 0.0),
        };
        out.push(BaseObject {
            id: format!("{name}-{i}"),
            kind,
            variant: match kind {
                Kind::Rock => (hash3(seed, k as i64, 4, 31) % ROCK_VARIANTS as u64) as u32,
                // Species and form: creosote or bursage (gfx::plants).
                Kind::Plant => (hash3(seed, k as i64, 5, 31) % crate::gfx::plants::SHRUB_VARIANTS as u64) as u32,
                _ => 0,
            },
            material,
            // Seated on the ground as it is drawn (the coarse mesh the tiles refine). The wash's own
            // placement height comes from its generation grid, which on banks and bar edges lay up to
            // 2 m off the drawn ground and buried a quarter of the stones out of sight (seen in G3).
            pos: DVec3::new(
                p.pos[0],
                crate::nearfield::base_height(seed, p.pos[0], p.pos[2]) - p.size * sink,
                p.pos[2],
            ),
            yaw: p.turn * std::f64::consts::TAU,
            scale: p.size,
        });
    }
    out
}

/// Index of the ground sample nearest a local position.
pub fn surface_index(seed: u64, x: f64, z: f64) -> usize {
    let g = &world(seed).ground;
    let h = g.half_extent();
    let ix = (((x + h) / g.spacing).round() as i64).clamp(0, g.n as i64 - 1) as usize;
    let iz = (((z + h) / g.spacing).round() as i64).clamp(0, g.n as i64 - 1) as usize;
    iz * g.n + ix
}

/// Material of a ground sample: the surface, or for a bank face the stratum it cuts.
pub fn ground_material(seed: u64, i: usize) -> u32 {
    let w = &world(seed).wash;
    match w.surface[i] {
        Surface::Pavement => MAT_PAVEMENT,
        Surface::BedSand => MAT_SAND,
        Surface::BarGravel => MAT_GRAVEL,
        Surface::Bank => stratum_material(seed, w.depth[i]),
    }
}

/// Material of the stratum at a depth below the fan surface.
pub fn stratum_material(seed: u64, depth: f64) -> u32 {
    match world(seed).wash.layer_at(depth).deposit {
        Deposit::AvHorizon => MAT_SILT,
        Deposit::Caliche => MAT_CALICHE,
        Deposit::DebrisFlow => MAT_DEBRIS_FLOW,
        Deposit::Sheetflood => MAT_SAND,
    }
}

pub const MAT_SAND: u32 = 0;
pub const MAT_SANDSTONE: u32 = 1;
pub const MAT_BASALT: u32 = 2;
pub const MAT_GREY: u32 = 3;
pub const MAT_SHRUB: u32 = 4;
pub const MAT_PAVEMENT: u32 = 6;
pub const MAT_GRAVEL: u32 = 7;
pub const MAT_SILT: u32 = 8;
pub const MAT_CALICHE: u32 = 9;
pub const MAT_DEBRIS_FLOW: u32 = 10;
pub const MAT_VARNISHED: u32 = 11;
pub const MAT_DRIFT: u32 = 12;

/// Stand-in for S2: name, linear albedo (rgb) and roughness. Values are typical measured
/// reflectances, to be replaced by scanned material atoms. Sand and silt hue were checked against
/// the photos in docs/references (2026-12-13).
pub const MATERIALS: &[(&str, [f32; 3], f32)] = &[
    ("sand", [0.42, 0.365, 0.30], 0.9),
    ("sandstone", [0.36, 0.25, 0.18], 0.8),
    ("basalt", [0.07, 0.07, 0.075], 0.7),
    ("grey18", [0.18, 0.18, 0.18], 0.9),
    ("shrub", [0.08, 0.10, 0.05], 0.8),
    ("clay", [0.30, 0.22, 0.17], 0.85),
    // Desert pavement: varnished pebbles over silt, darker than loose sand.
    ("pavement", [0.24, 0.18, 0.13], 0.85),
    ("gravel", [0.30, 0.26, 0.21], 0.85),
    ("silt", [0.35, 0.325, 0.28], 0.95),
    // Pedogenic carbonate is nearly white.
    ("caliche", [0.62, 0.58, 0.52], 0.9),
    ("debris_flow", [0.33, 0.27, 0.21], 0.9),
    // Rock varnish (manganese and iron oxides) on long-exposed stones.
    ("varnished", [0.10, 0.075, 0.06], 0.6),
    ("drift", [0.22, 0.18, 0.13], 0.9),
];

pub fn material_by_name(name: &str) -> Option<u32> {
    MATERIALS.iter().position(|m| m.0 == name).map(|i| i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_world_is_a_pure_function_of_the_seed() {
        let a = base_objects(7);
        let b = base_objects(7);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.id, y.id);
            assert_eq!(x.pos.to_array().map(f64::to_bits), y.pos.to_array().map(f64::to_bits));
        }
        assert_ne!(base_objects(8)[0].pos, a[0].pos);
        assert_eq!(ground_height(1, 3.25, -7.5).to_bits(), ground_height(1, 3.25, -7.5).to_bits());
    }

    /// F2 determinism suite: the engine's base world (planet patch and stand-in objects) for a fixed
    /// seed is pinned bit for bit, so a change in
    /// compiler, platform or code that moves the world is caught. A deliberate generator change
    /// updates the pinned value in the same commit and says so in the message.
    #[test]
    fn base_world_is_pinned() {
        let mut h = crate::hash::StableHasher::default();
        for o in base_objects(1) {
            h.str(&o.id);
            h.u64(o.variant as u64);
            h.u64(o.material as u64);
            for v in o.pos.to_array().into_iter().chain([o.yaw, o.scale]) {
                h.f64(v);
            }
        }
        for i in -20..20 {
            for j in -20..20 {
                h.f64(ground_height(1, i as f64 * 3.7, j as f64 * 2.9));
            }
        }
        assert_eq!(crate::hash::hex(h.finish()), "0f9bc4759dbdec1d");
    }
}

//! The engine's view of S1. The ground comes from the planet generator (crates/planet): the
//! global pass picks a desert wash at the foot of a slope and the refinement cascade gives the
//! heights around it. Scattered rocks and shrubs are still a stand-in until W2 places them by
//! process. Everything here is a pure function of the seed (I1) using exactly rounded arithmetic (P4).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use glam::DVec3;
use linger_planet::{Patch, Planet, det};

/// Near-field ground: 513 x 513 samples, 0.5 m apart (256 m across), centred on the site.
pub const PATCH_N: usize = 513;
pub const PATCH_SPACING: f64 = 0.5;

pub struct World {
    pub planet: Planet,
    pub patch: Patch,
}

/// The generated world for a seed, built once per process and shared.
pub fn world(seed: u64) -> &'static World {
    static WORLDS: OnceLock<Mutex<HashMap<u64, &'static World>>> = OnceLock::new();
    let mut m = WORLDS.get_or_init(Default::default).lock().unwrap();
    m.entry(seed).or_insert_with(|| {
        let t = std::time::Instant::now();
        let planet = Planet::generate(seed);
        let patch = planet.patch(PATCH_N, PATCH_SPACING);
        log::info!(
            "planet {seed}: {} at sin(lat) {:.3}, cascade level {} for the near field, generated in {:.0} ms",
            planet.site.why,
            planet.site.sin_latitude,
            patch.level,
            t.elapsed().as_secs_f64() * 1e3
        );
        Box::leak(Box::new(World { planet, patch }))
    })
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
    world(seed).patch.height(x, z)
}

/// A point in the annulus [r0, r1] around the origin, uniform by area, without trigonometry (P4).
fn annulus(seed: u64, tag: i64, i: i64, r0: f64, r1: f64) -> (f64, f64) {
    let mut k = 0;
    loop {
        let x = (unit(hash3(seed, tag, i, k * 2)) * 2.0 - 1.0) * r1;
        let z = (unit(hash3(seed, tag, i, k * 2 + 1)) * 2.0 - 1.0) * r1;
        let d2 = x * x + z * z;
        if d2 >= r0 * r0 && d2 <= r1 * r1 {
            return (x, z);
        }
        k += 1;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Rock,
    Box,
    Plant,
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

/// Base objects for the patch around the origin. Identity derives from placement index, so a
/// record always names the same rock.
pub fn base_objects(seed: u64) -> Vec<BaseObject> {
    let mut out = Vec::new();
    for i in 0..60i64 {
        let h = |k| unit(hash3(seed, i, k, 7));
        let (x, z) = annulus(seed, 7, i, 3.0, 58.0);
        let scale = 0.15 + 0.9 * h(3) * h(3) * h(3);
        let y = ground_height(seed, x, z) - scale * 0.25;
        out.push(BaseObject {
            id: format!("rock-{i}"),
            kind: Kind::Rock,
            variant: (hash3(seed, i, 4, 7) % ROCK_VARIANTS as u64) as u32,
            material: if h(5) < 0.7 { MAT_SANDSTONE } else { MAT_BASALT },
            pos: DVec3::new(x, y, z),
            yaw: h(6) * std::f64::consts::TAU,
            scale,
        });
    }
    for i in 0..25i64 {
        let h = |k| unit(hash3(seed, i, k, 11));
        let (x, z) = annulus(seed, 11, i, 4.0, 54.0);
        out.push(BaseObject {
            id: format!("shrub-{i}"),
            kind: Kind::Plant,
            variant: 0,
            material: MAT_SHRUB,
            pos: DVec3::new(x, ground_height(seed, x, z), z),
            yaw: h(3) * std::f64::consts::TAU,
            scale: 0.5 + 0.8 * h(4),
        });
    }
    out
}

pub const MAT_SAND: u32 = 0;
pub const MAT_SANDSTONE: u32 = 1;
pub const MAT_BASALT: u32 = 2;
pub const MAT_GREY: u32 = 3;
pub const MAT_SHRUB: u32 = 4;

/// Stand-in for S2: name, linear albedo (rgb) and roughness. Values are typical measured
/// reflectances, to be replaced by scanned material atoms.
pub const MATERIALS: &[(&str, [f32; 3], f32)] = &[
    ("sand", [0.42, 0.35, 0.27], 0.9),
    ("sandstone", [0.36, 0.25, 0.18], 0.8),
    ("basalt", [0.07, 0.07, 0.075], 0.7),
    ("grey18", [0.18, 0.18, 0.18], 0.9),
    ("shrub", [0.08, 0.10, 0.05], 0.8),
    ("clay", [0.30, 0.22, 0.17], 0.85),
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
        assert_eq!(crate::hash::hex(h.finish()), "716f2397b70d6993");
    }
}

//! Stand-in for S1, the planet generator: just enough deterministic base world (a patch of desert
//! wash with scattered rocks) for the live link to have something to change. Real generation (W1)
//! replaces this. Everything here is a pure function of the seed, as I1 will require.

use glam::DVec3;

/// Integer hash of a seed and lattice coordinates. Bit-identical everywhere.
pub fn hash3(seed: u64, x: i64, y: i64, z: i64) -> u64 {
    let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
    for v in [x as u64, y as u64, z as u64] {
        h ^= v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = h.rotate_left(31).wrapping_mul(0x94D0_49BB_1331_11EB);
    }
    h ^ (h >> 29)
}

pub fn unit(h: u64) -> f64 {
    (h >> 11) as f64 / (1u64 << 53) as f64
}

fn value_noise(seed: u64, x: f64, z: f64) -> f64 {
    let (xi, zi) = (x.floor(), z.floor());
    let (fx, fz) = (x - xi, z - zi);
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sz) = (s(fx), s(fz));
    let (xi, zi) = (xi as i64, zi as i64);
    let v = |dx, dz| unit(hash3(seed, xi + dx, 0, zi + dz)) * 2.0 - 1.0;
    let a = v(0, 0) + (v(1, 0) - v(0, 0)) * sx;
    let b = v(0, 1) + (v(1, 1) - v(0, 1)) * sx;
    a + (b - a) * sz
}

/// Ground height in metres at a horizontal position: a shallow wash running east to west, with a
/// rising slope to the north and small undulations.
pub fn ground_height(seed: u64, x: f64, z: f64) -> f64 {
    let wash = -0.6 * (-(z / 9.0).powi(2)).exp();
    let slope = (-z).max(0.0) * 0.12;
    let mut n = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0 / 24.0;
    for o in 0..4 {
        n += amp * value_noise(seed.wrapping_add(o), x * freq, z * freq);
        amp *= 0.45;
        freq *= 2.3;
    }
    wash + slope + n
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
        let r = 3.0 + 55.0 * h(1).sqrt();
        let a = h(2) * std::f64::consts::TAU;
        let (x, z) = (r * a.cos(), r * a.sin());
        let scale = 0.15 + 0.9 * h(3).powi(3);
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
        let r = 4.0 + 50.0 * h(1).sqrt();
        let a = h(2) * std::f64::consts::TAU;
        let (x, z) = (r * a.cos(), r * a.sin());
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

    /// F2 determinism suite: the base world for a fixed seed is pinned bit for bit, so a change in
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
        assert_eq!(crate::hash::hex(h.finish()), "af258050f6bdda69");
    }
}

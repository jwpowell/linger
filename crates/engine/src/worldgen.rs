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
    if let Some(r) = region(seed) {
        return r.height(x, z);
    }
    world(seed).ground.height(x, z)
}

/// The hand-set region W6 generates from (regions/*.json), built into the binary; LINGER_REGION
/// names another file, or "none" for the older single-site world.
const DEFAULT_REGION: &str = include_str!("../../../regions/mojave-block.json");
/// Band B's grid for the region: cells per side.
pub const REGION_N: usize = 512;

static REGION_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Generate the world as a region (W6). The game turns it on at start; unit tests of the older
/// single-site generator leave it off.
/// Which handed-down field the form view tints the region with (T6): band_c::field_tint's index.
static FIELD_TINT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The field tints' names, in band_c::field_tint's order.
pub const FIELD_TINTS: [&str; 6] = [
    "rock and its cover",
    "loose cover depth (0 to 30 m)",
    "grain size (sand to boulders)",
    "where water runs (dark: more; blue: the active channel)",
    "surface age (blue: young wash; yellow: old fan)",
    "slope (flat to 50 degrees)",
];

pub fn field_tint() -> u32 {
    FIELD_TINT.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_field_tint(field: u32) {
    FIELD_TINT.store(field, std::sync::atomic::Ordering::Relaxed);
}

pub fn set_region_mode(on: bool) {
    REGION_MODE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The region around the player (W6): band B's solve, read through band C, in the site frame. The
/// site's origin is a point on the alluvium near the region's middle (where the player starts) and
/// heights are relative to the ground there.
pub struct RegionWorld {
    pub field: linger_planet::band_c::RegionField,
    /// Region coordinates of the site frame's origin, and the ground's elevation there (m).
    pub origin: [f64; 2],
    pub y0: f64,
    /// The playtest's suggested stops (linger_planet::stops), in the site frame.
    pub stops: Vec<linger_planet::stops::Stop>,
}

impl RegionWorld {
    pub fn height(&self, x: f64, z: f64) -> f64 {
        self.field.height(self.origin[0] + x, self.origin[1] + z) - self.y0
    }

    /// The form view's tint on ground at site height y.
    pub fn tint(&self, x: f64, z: f64, y: f64) -> [f64; 3] {
        self.tint_with(field_tint(), x, z, y)
    }

    /// The tint of one field (index into FIELD_TINTS) on ground at site height y.
    pub fn tint_with(&self, field: u32, x: f64, z: f64, y: f64) -> [f64; 3] {
        self.field.field_tint(field, self.origin[0] + x, self.origin[1] + z, y + self.y0)
    }

    /// The region's extent in the site frame: (west, north, east, south) (m).
    pub fn bounds(&self) -> [f64; 4] {
        let s = self.field.size_m();
        [-self.origin[0], -self.origin[1], s - self.origin[0], s - self.origin[1]]
    }
}

/// The region for a seed, solved once (or read from `cache/`) and shared; None when region mode
/// is off.
pub fn region(seed: u64) -> Option<&'static RegionWorld> {
    if !REGION_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    thread_local! {
        static LAST: std::cell::Cell<Option<(u64, Option<&'static RegionWorld>)>> = const { std::cell::Cell::new(None) };
    }
    if let Some((s, r)) = LAST.with(|c| c.get())
        && s == seed
    {
        return r;
    }
    static REGIONS: OnceLock<Mutex<HashMap<u64, Option<&'static RegionWorld>>>> = OnceLock::new();
    let r = *REGIONS.get_or_init(Default::default).lock().unwrap().entry(seed).or_insert_with(|| build_region(seed));
    LAST.with(|c| c.set(Some((seed, r))));
    r
}

fn build_region(seed: u64) -> Option<&'static RegionWorld> {
    use linger_planet::band_b::Region;
    use linger_planet::region::RegionInput;
    let text = match std::env::var("LINGER_REGION") {
        Ok(v) if v == "none" => return None,
        Ok(path) => std::fs::read_to_string(&path).map_err(|e| log::error!("region file {path}: {e}")).ok()?,
        Err(_) => DEFAULT_REGION.to_string(),
    };
    let input = RegionInput::from_json(&text).map_err(|e| log::error!("region file: {e}")).ok()?;
    let t = std::time::Instant::now();
    let path = format!("cache/region-{:016x}-{seed}-{REGION_N}.bin", input.hash());
    let region = match std::fs::read(&path).ok().and_then(|b| Region::from_bytes(&b)) {
        Some(r) => r,
        None => {
            log::info!("solving region '{}' at {REGION_N}² (once; kept in {path})", input.name);
            let r = Region::solve(&input, seed, REGION_N);
            let _ = std::fs::create_dir_all("cache");
            if let Err(e) = std::fs::write(&path, r.to_bytes()) {
                log::warn!("region cache {path}: {e}");
            }
            r
        }
    };
    let field = linger_planet::band_c::RegionField::new(input, region);
    // Start on a fan near the middle: loose cover, off the playa, in the lower third of the
    // region's relief (so not a valley floor up in the range), nearest the middle.
    let r = &field.region;
    let mid = r.n as f64 * 0.5;
    let (lo, hi) = r.z.iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
    let k = (0..r.n * r.n)
        .filter(|&k| r.loose[k] > 2.0 && !r.playa[k] && r.z[k] < lo + 0.3 * (hi - lo))
        .min_by(|&a, &b| {
            let d = |k: usize| ((k % r.n) as f64 - mid).powi(2) + ((k / r.n) as f64 - mid).powi(2);
            d(a).total_cmp(&d(b)).then(a.cmp(&b))
        })
        .unwrap_or(r.n * r.n / 2 + r.n / 2);
    let origin = [((k % r.n) as f64 + 0.5) * r.cell, ((k / r.n) as f64 + 0.5) * r.cell];
    let y0 = field.height(origin[0], origin[1]);
    log::info!(
        "region '{}': {:.1} km across, {:.0} to {:.0} m, ready in {:.1} s; the player starts at ({:.0}, {:.0}) m, {:.0} m up",
        field.input.name,
        field.size_m() / 1000.0,
        r.z.iter().cloned().fold(f64::MAX, f64::min),
        r.z.iter().cloned().fold(f64::MIN, f64::max),
        t.elapsed().as_secs_f64(),
        origin[0],
        origin[1],
        y0
    );
    let stops = linger_planet::stops::stops(&field)
        .into_iter()
        .map(|s| linger_planet::stops::Stop { x: s.x - origin[0], z: s.z - origin[1], ..s })
        .collect();
    Some(Box::leak(Box::new(RegionWorld { field, origin, y0, stops })))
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

/// Stones from band C's one rule (W6), around where the player starts and around each suggested
/// stop: everything 5 cm across and up within 30 m. Plants wait for band D (W7). A stone's id is
/// its place, so the same stone keeps its name whichever stop placed it.
/// Where a generated stone's origin sits, given the lowest ground under it: its widest point (the
/// hull's origin) at that ground, so its lower third is buried. On a slope it rests on its
/// downhill side. Sunk deeper, the ground would close over its bulge, which the stones'
/// heightfield cannot hold: it lifted every simulated stone out by centimetres, releasing its
/// socket, whose slump woke the next stone (PG-G dry run, 2026-12-13: 400 stones, 180k cells).
pub fn seat_y(lowest_ground: f64) -> f64 {
    lowest_ground
}

/// The lowest generated ground at (x, z) and at eight points on a circle of radius r around it.
fn lowest_under(seed: u64, x: f64, z: f64, r: f64) -> f64 {
    const H: f64 = std::f64::consts::FRAC_1_SQRT_2;
    const RING: [(f64, f64); 8] =
        [(1.0, 0.0), (H, H), (0.0, 1.0), (-H, H), (-1.0, 0.0), (-H, -H), (0.0, -1.0), (H, -H)];
    RING.iter()
        .map(|(c, s)| crate::nearfield::base_height(seed, x + r * c, z + r * s))
        .fold(crate::nearfield::base_height(seed, x, z), f64::min)
}

/// A stone's material from the bed it broke from: red-brown beds as sandstone, the rest as grey
/// rock (the form view shows them as clay of the bed's hue either way).
fn stone_material(rw: &RegionWorld, layer: u16) -> u32 {
    let t = rw.field.input.layer(layer as usize).tint;
    if t[0] - t[2] > 0.15 { MAT_SANDSTONE } else { MAT_GREY }
}

fn region_stones(seed: u64, rw: &RegionWorld) -> Vec<BaseObject> {
    const R: f64 = 30.0;
    let mut centres = vec![[0.0, 0.0]];
    centres.extend(rw.stops.iter().map(|s| [s.x, s.z]));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut counts = Vec::new();
    for c in centres {
        counts.push(out.len());
        let (x0, z0) = (rw.origin[0] + c[0], rw.origin[1] + c[1]);
        for st in rw.field.stones(x0 - R, z0 - R, x0 + R, z0 + R) {
            let (dx, dz) = (st.x - x0, st.z - z0);
            let d2 = dx * dx + dz * dz;
            if st.radius < 0.025 || d2 > R * R {
                continue;
            }
            // Gravel thins out with distance (a 4 cm stone is a few pixels at 15 m), cobbles
            // further out: each stone keeps a hashed threshold, so the edge is a gradient, not a ring.
            let keep_to = if st.radius < 0.06 {
                12.0
            } else if st.radius < 0.12 {
                22.0
            } else {
                R
            };
            let hk = linger_planet::det::hash(
                seed,
                0x5448_494e,
                (st.x * 100.0).round() as i64,
                (st.z * 100.0).round() as i64,
                0,
                0,
            );
            let reach = keep_to * (0.7 + 0.3 * linger_planet::det::unit(hk));
            if d2 > reach * reach {
                continue;
            }
            let key = ((st.x * 100.0).round() as i64, (st.z * 100.0).round() as i64);
            if !seen.insert(key) {
                continue;
            }
            let h = linger_planet::det::hash(seed, 0x5253_544e, key.0, key.1, 0, 0);
            let (x, z) = (st.x - rw.origin[0], st.z - rw.origin[1]);
            let d = 2.0 * st.radius;
            out.push(BaseObject {
                id: format!("stone-{}-{}", key.0, key.1),
                kind: Kind::Rock,
                variant: (h % ROCK_VARIANTS as u64) as u32,
                material: stone_material(rw, st.layer),
                pos: DVec3::new(x, seat_y(lowest_under(seed, x, z, 0.45 * d)), z),
                yaw: linger_planet::det::unit(h >> 3) * std::f64::consts::TAU,
                scale: d,
            });
        }
    }
    counts.push(out.len());
    let per: Vec<usize> = counts.windows(2).map(|w| w[1] - w[0]).collect();
    log::info!("region stones: {} near the start and the stops ({per:?})", out.len());
    out
}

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
    if let Some(rw) = region(seed) {
        return region_stones(seed, rw);
    }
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

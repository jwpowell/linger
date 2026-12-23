//! The global pass: plates, uplift and climate on the level-0 lattice (about 78 km cells for an
//! Earth-sized planet), then the erosion solve (`erode`) that makes the ground, and the level-0
//! summary of it. Everything here is a pure function of the seed.

use serde::{Deserialize, Serialize};

use crate::cube::{self, BASE, Cell};
use crate::det::{self, cross, dot, norm, scale, sub};
use crate::river;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Biome {
    Ocean,
    Ice,
    Tundra,
    BorealForest,
    TemperateForest,
    Grassland,
    Shrubland,
    ColdDesert,
    HotDesert,
    Savanna,
    TropicalForest,
}

pub struct Global {
    pub seed: u64,
    pub radius_m: f64,
    pub n: usize,
    pub dir: Vec<[f64; 3]>,
    pub nbr: Vec<[u32; 4]>,
    pub plate: Vec<u16>,
    pub plate_continental: Vec<bool>,
    /// Convergence-driven uplift, spread from the boundaries (m).
    pub uplift: Vec<f64>,
    /// Elevation above sea level (m): at level 0 the mean of the eroded level 3 (decision 0034).
    pub elevation: Vec<f64>,
    /// Mean annual temperature reduced to sea level (°C): what the cascade refines.
    pub temperature_sl: Vec<f64>,
    /// Mean annual temperature at the surface (°C).
    pub temperature: Vec<f64>,
    /// Mean annual precipitation (mm/yr).
    pub precipitation: Vec<f64>,
    /// Downstream neighbour (u32::MAX for ocean or outlet). This and the drainage fields below are
    /// the level-0 summary of the level-3 network (`coarse`).
    pub flow_to: Vec<u32>,
    /// Upstream catchment discharge proxy: sum of precipitation x area (m³/yr).
    pub discharge: Vec<f64>,
    /// River flags (`river::RIVER`, the direction out, directions in), 0 off the rivers.
    pub river: Vec<u8>,
    /// Drainage flags (`river::DRAIN`, the direction out, directions in) of every land cell, 0 at
    /// sea (decision 0025). Derived from `flow_to`, so the digest does not repeat it.
    pub drain: Vec<u8>,
    /// Local relief proxy for the refinement cascade (m): how rough terrain under this cell is.
    pub roughness: Vec<f64>,
    pub biome: Vec<Biome>,
    /// Crust and convergence uplift before relief noise and erosion (m): with `relief_noise`, the
    /// base the level-3 erosion solve lifts (decision 0034), with no level-0 routing in it.
    pub base_smooth: Vec<f64>,
    /// The plate under any direction, for levels finer than this one.
    pub plates: Plates,
    /// The fault blocks under any direction (basin and range).
    pub blocks: Blocks,
    /// The solved levels, from level 0 to the cascade's root (decision 0034): in memory for a
    /// generated planet, mapped from disk for a baked one.
    pub coarse: crate::coarse::Coarse,
    /// The region taken to full depth, if there is one (`region`): the game's planet has one
    /// around its site; planets generated in memory have none.
    pub region: Option<crate::region::Region>,
}

/// Amplitude of the broad relief noise on the base (m).
pub const RELIEF_NOISE_M: f64 = 900.0;

/// The broad relief noise on the base, to be scaled by RELIEF_NOISE_M.
pub fn relief_noise(seed: u64) -> det::FbmSphere {
    det::FbmSphere::new(seed, T_ELEV, 3.0, 6)
}

/// Basin and range: in some provinces the crust is broken into long blocks that rise and sink
/// side by side, a range and a basin every 30 km or so. A function of the seed and the direction
/// alone, so every level of the solve and the region's finer solves read the same blocks.
///
/// A province is where a broad noise is high; dry land is likelier to be one (dry is where the
/// basins stay closed, and the game's site is a desert basin). Its blocks are the highs and lows
/// of a noise that is stretched along the strike, which runs along circles about one of two poles
/// and is bent a little by noise at two scales. The noise is two sets of blocks whose strikes
/// differ, so ranges end, fork and run together, and a broad bias makes them bulky in one place
/// and thin in the next (stripes of one spacing read as corduroy, not as land). A range's outline
/// is the blocks' own, moved across the strike in bays and spurs. The noise is read a little way
/// up its own slope, which leans every block one way: a steep front and a long back slope.
pub struct Blocks {
    seed: u64,
    province: det::FbmSphere,
    /// Each family's pole, and two directions square to it and to each other.
    frames: [[[f64; 3]; 3]; 2],
    bend_far: det::FbmSphere,
    bend_near: det::FbmSphere,
    outline: det::FbmSphere,
    knots: det::FbmSphere,
    bulk: det::FbmSphere,
}

/// The block under a point.
#[derive(Clone, Copy, Debug, Default)]
pub struct Block {
    /// How much of the land here is the province's: 0 outside one, 1 well inside.
    pub strength: f64,
    /// The height of the tectonic surface in its province: -1 deep in a basin, 1 on a high
    /// range, 0 between.
    pub s: f64,
    /// How fast the ground rises: 0 on a basin's floor, about 1 over a range.
    pub rise: f64,
    /// How much of the ground is basin floor (sediment), from 0 to 1.
    pub floor: f64,
    /// How near a floor is to the ranges that feed it: 1 at their foot, 0 in the middle of a
    /// wide basin.
    pub supply: f64,
}

/// A range and a basin together across the strike (m), about.
pub const BLOCK_SPACING_M: f64 = 2.0 * BLOCK_LATTICE_M.0;
/// The throw of the tectonic surface (m): a high range stands this far above the province's mean
/// surface, and a deep basin half of it below.
pub const BLOCK_THROW_M: f64 = 800.0;
/// The lattice of the blocks' noise across and along the strike (m): a block is about one wide
/// and two or three long.
const BLOCK_LATTICE_M: (f64, f64) = (16_000.0, 70_000.0);
/// How far up its own slope the noise is read, in lattice steps at one standard deviation.
const BLOCK_LEAN: f64 = 0.4;
/// Rain (mm/yr) below which land is as likely a province as it gets, and above which rain makes
/// it no likelier.
const BLOCK_DRY: (f64, f64) = (200.0, 500.0);
/// How far the two bends move a block across its strike (m), either way at one unit of noise.
const BLOCK_BEND_M: (f64, f64) = (90_000.0, 6_000.0);
/// How far a range's outline is moved across its strike (m), in bays and spurs from 12 km
/// across down to 1.5 km.
const BLOCK_OUTLINE_M: f64 = 3_000.0;
/// How unevenly a range rises from place to place inside it, as a share at one unit of noise.
const BLOCK_KNOTS: f64 = 0.8;
/// How much the ranges' bulk varies over some 150 km, in standard deviations of the blocks' noise
/// at one unit of its own.
const BLOCK_BULK: f64 = 0.6;

impl Blocks {
    pub fn new(seed: u64) -> Blocks {
        let pole = det::random_dir(seed, T_BLOCKS, 0);
        // The second family of blocks strikes across the first wherever both could be.
        let other = norm(cross(pole, det::random_dir(seed, T_BLOCKS, 1)));
        let frame = |p: [f64; 3], q: [f64; 3]| [p, q, cross(p, q)];
        Blocks {
            seed,
            province: det::FbmSphere::new(seed, T_BLOCKS + 1, 4.0, 2),
            frames: [frame(pole, other), frame(other, pole)],
            bend_far: det::FbmSphere::new(seed, T_BLOCKS + 20, 12.0, 2),
            bend_near: det::FbmSphere::new(seed, T_BLOCKS + 40, 80.0, 2),
            outline: det::FbmSphere::new(seed, T_BLOCKS + 50, 530.0, 4),
            knots: det::FbmSphere::new(seed, T_BLOCKS + 55, 700.0, 2),
            bulk: det::FbmSphere::new(seed, T_BLOCKS + 57, 45.0, 1),
        }
    }

    /// The blocks' noise of one family at a point of its lattice, in standard deviations or
    /// about: the tectonic surface. It is two sets of blocks whose strikes differ by up to 20
    /// degrees: where they agree a range is a massif, and where they part it forks or ends
    /// beside the next one's start. (A finer noise added to it for the ranges' outlines stood
    /// beside every range as splinters, knobs and blades, and its hollows were a dry lake bed
    /// each, tens of thousands of them a cell or two wide.)
    fn shape(&self, family: usize, q: [f64; 3]) -> f64 {
        let tag = T_BLOCKS + 60 + 10 * family as u64;
        let other = [0.8 * q[0] + 0.8 * q[1] - 0.8 * q[2] + 31.7, 0.7 * q[1] + 3.3, 0.7 * q[2] + 12.9];
        (0.8 * det::grad3(self.seed, tag, q) + 0.5 * det::grad3(self.seed, tag + 5, other)) / 0.26
    }

    /// The block under direction `d`, where `rain` mm/yr falls, on a planet of radius `radius_m`.
    pub fn at(&self, d: [f64; 3], rain: f64, radius_m: f64) -> Block {
        let step = |x: f64| {
            let t = x.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let dry = 1.0 - step((rain - BLOCK_DRY.0) / (BLOCK_DRY.1 - BLOCK_DRY.0));
        let n = self.province.at(d);
        // Which family: the sign of the noise. How much: how far it is from 0, less far if dry.
        let (family, score) = if n >= 0.0 { (0, n) } else { (1, -n) };
        let [pole, e1, e2] = self.frames[family];
        let cosine = dot(d, pole);
        // Near a family's poles its circles are too small to read as ranges side by side.
        let open = step((1.0 - cosine * cosine).sqrt() * 4.0 - 1.0);
        let strength = step((score + 0.2 * dry - 0.45) / 0.1) * open;
        if strength <= 0.0 {
            return Block::default();
        }
        // The lattice: across the strike the distance from the pole, bent; along it the place
        // on the circle about the pole.
        let across = cosine.clamp(-1.0, 1.0).acos() * radius_m
            + BLOCK_BEND_M.0 * self.bend_far.at(d)
            + BLOCK_BEND_M.1 * self.bend_near.at(d)
            + BLOCK_OUTLINE_M * self.outline.at(d);
        let along = radius_m / BLOCK_LATTICE_M.1;
        let q = [across / BLOCK_LATTICE_M.0, dot(d, e1) * along, dot(d, e2) * along];
        let broad = self.shape(family, [q[0] - BLOCK_LEAN * self.shape(family, q), q[1], q[2]]);
        // Ranges are bulky in one place and thin, with wide floors, in the next.
        let t = broad + BLOCK_BULK * self.bulk.at(d);
        // Inside a range the rock rises unevenly, in knots and saddles some 9 km across: the crest
        // wanders from knot to knot and the canyons that find a saddle grow at their neighbours'
        // cost. (Rising evenly, a range was a feather: one straight crest down its middle and
        // canyons of one size straight off both sides. Twice as uneven as this, it had no crest.)
        let knot = (1.0 + BLOCK_KNOTS * self.knots.at(d)).clamp(0.5, 1.5);
        // A range rises most along its crest and less and less toward its foot, and the more the
        // larger it is; and only where the broad surface is not low. (Rising as much at its edge
        // as in its middle, a range was a cut-out filled with ridges of one height, with no
        // crest to it and a foot as clean as a shoreline.)
        let rise = 1.3 * ((t - 0.2) / 1.1).clamp(0.0, 1.0).powf(0.75) * step((broad + 0.45) / 0.2) * knot;
        Block {
            strength,
            s: (broad / 1.2).clamp(-1.25, 1.25),
            rise,
            // Whatever hardly rises is floor. (Rock that rose a little was too low to be cut by
            // gullies and stood on the floors as smooth blades and lens-shaped mounds.)
            floor: 1.0 - step((rise - 0.02) / 0.1),
            supply: step((t + 1.3) / 1.2),
        }
    }
}

const T_PLATES: u64 = 1;
const T_PLATE_WARP: u64 = 2;
/// How far plate boundaries are pushed from great-circle arcs: the warp moves a direction by this
/// many radians per unit of noise (about 0.05 rad, 300 km, at one standard deviation of the three
/// components), bending boundaries at every scale the warp holds.
const PLATE_WARP: f64 = 0.25;
const T_CONT: u64 = 3;
const T_POLE: u64 = 4;
const T_ELEV: u64 = 5;
const T_RAIN: u64 = 6;
const T_BLOCKS: u64 = 900;
/// Below sea level and connected to at least this many level-0 cells (about 1 million km²) is
/// ocean; smaller bodies are land (`Global::ocean`).
pub const MIN_OCEAN_CELLS: usize = 200;

/// Mean annual temperature at sea level for a direction (°C): warm tropics, cold poles.
pub fn sea_level_temperature(d: [f64; 3]) -> f64 {
    29.0 - 48.0 * d[1] * d[1]
}

/// Air cools 6.5 °C per km of height above sea level (standard lapse rate). Over the sea the
/// surface is the water, at sea level.
pub fn temperature_at(sea_level: f64, elevation: f64) -> f64 {
    sea_level - 6.5 * elevation.max(0.0) / 1000.0
}

/// Biome from mean annual temperature (°C), precipitation (mm/yr) and elevation (m), a Whittaker
/// diagram simplified. The same rule at every level, so a biome follows its refined climate.
pub fn biome_of(t: f64, p: f64, e: f64) -> Biome {
    if e < 0.0 {
        Biome::Ocean
    } else if t < -8.0 {
        Biome::Ice
    } else if t < 0.0 {
        Biome::Tundra
    } else if p < 250.0 {
        if t > 14.0 { Biome::HotDesert } else { Biome::ColdDesert }
    } else if p < 500.0 {
        if t > 18.0 { Biome::Savanna } else { Biome::Shrubland }
    } else if t < 6.0 {
        Biome::BorealForest
    } else if p < 900.0 {
        Biome::Grassland
    } else if t > 20.0 {
        Biome::TropicalForest
    } else {
        Biome::TemperateForest
    }
}

/// Smooth a field over the lattice by Jacobi iterations of the 4-neighbour mean.
fn diffuse(v: &mut [f64], nbr: &[[u32; 4]], iters: usize, keep: f64) {
    let mut tmp = v.to_vec();
    for _ in 0..iters {
        for (c, t) in tmp.iter_mut().enumerate() {
            let s: f64 = nbr[c].iter().map(|&k| v[k as usize]).sum();
            *t = keep * v[c] + (1.0 - keep) * 0.25 * s;
        }
        v.copy_from_slice(&tmp);
    }
}

/// How many plates a seed has.
fn plate_count(seed: u64) -> usize {
    12 + (det::mix(seed) % 9) as usize
}

/// The plate under any direction: nearest of the plate seeds, with a noisy boundary. A function
/// of the seed and the direction alone, so finer levels draw the same boundaries (decision 0034).
pub struct Plates {
    seeds: Vec<[f64; 3]>,
    warps: Vec<det::FbmSphere>,
    wf: det::FbmSphere,
    per_plate: Vec<det::FbmSphere>,
}

impl Plates {
    pub fn new(seed: u64) -> Plates {
        let plates = plate_count(seed);
        // Boundaries meander: each direction is warped by gradient noise at scales from about
        // 3,000 km to 200 km before the nearest seed is found, so no boundary, and no range raised
        // along one, runs as a great-circle arc (M2.5 rung 1: a straight 1,500 km ridge at seed 7,
        // 20.7 N 136 E). Gradient noise, not value noise: its lattice is not axis-aligned.
        Plates {
            seeds: (0..plates).map(|p| det::random_dir(seed, T_PLATES, p as i64)).collect(),
            warps: (0..3).map(|k| det::FbmSphere::new(seed, T_PLATE_WARP + 50 + k, 2.0, 5)).collect(),
            wf: det::FbmSphere::new(seed, T_PLATE_WARP, 2.0, 4),
            per_plate: (0..plates).map(|p| det::FbmSphere::new(seed, T_PLATE_WARP + 100 + p as u64, 3.0, 1)).collect(),
        }
    }

    pub fn at(&self, d: [f64; 3]) -> u16 {
        let w3 = [self.warps[0].at(d), self.warps[1].at(d), self.warps[2].at(d)];
        let dw = norm(sub(d, scale(w3, -PLATE_WARP)));
        let w = self.wf.at(d) * 0.25;
        let mut best = (f64::NEG_INFINITY, 0u16);
        for (p, s) in self.seeds.iter().enumerate() {
            let score = dot(dw, *s) + w * self.per_plate[p].at(d);
            if score > best.0 {
                best = (score, p as u16);
            }
        }
        best.1
    }
}

/// Cells of the ocean: below sea level and in a connected body of at least `min_cells` cells.
pub fn ocean_bodies(elev: &[f64], nbr: &[[u32; 4]], min_cells: usize) -> Vec<bool> {
    let n = elev.len();
    let mut ocean = vec![false; n];
    let mut seen = vec![false; n];
    let mut stack = Vec::new();
    for s in 0..n {
        if seen[s] || elev[s] >= 0.0 {
            continue;
        }
        let mut body = vec![s];
        seen[s] = true;
        stack.push(s);
        while let Some(c) = stack.pop() {
            for &k in &nbr[c] {
                let k = k as usize;
                if !seen[k] && elev[k] < 0.0 {
                    seen[k] = true;
                    body.push(k);
                    stack.push(k);
                }
            }
        }
        if body.len() >= min_cells {
            for c in body {
                ocean[c] = true;
            }
        }
    }
    if !ocean.iter().any(|&o| o) {
        // No ocean: drain to the lowest cell.
        let c = (0..n).min_by(|&a, &b| elev[a].total_cmp(&elev[b]).then(a.cmp(&b))).unwrap();
        ocean[c] = true;
    }
    ocean
}

impl Global {
    /// The planet of `seed` with its erosion solved in memory at 9.8 km cells: a second or two,
    /// for tests and tools. The game's planet is `open`.
    pub fn generate(seed: u64) -> Global {
        Global::generate_at(seed, crate::coarse::ROOT)
    }

    /// The planet of `seed` with its erosion solved in memory down to level `root`.
    pub fn generate_at(seed: u64, root: u8) -> Global {
        let mut g = Global::unsolved(seed);
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        g.coarse = crate::coarse::build(crate::erode::solve_to(&g, root, threads), threads);
        g.summarise();
        g
    }

    /// The baked planet of `seed`: solved to `bake::level()` (1.2 km cells) the first time a
    /// build asks for it, which takes about a minute, and read from disk after that. With its
    /// region (`region`) around the site, unless LINGER_REGION=0.
    pub fn open(seed: u64) -> Global {
        let mut g = Global::open_bare(seed);
        if std::env::var("LINGER_REGION").as_deref() != Ok("0") {
            // The region is placed around the site the bare planet gives.
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
            g.region = Some(crate::region::open_site(&g, threads));
        }
        g
    }

    /// The baked planet of `seed` with no region: the bake and the cascade alone.
    pub fn open_bare(seed: u64) -> Global {
        let mut g = Global::unsolved(seed);
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        g.coarse = crate::bake::open(&g, crate::bake::level(), threads);
        g.summarise();
        g
    }

    /// Plates, uplift and climate at level 0: what the erosion solve starts from.
    fn unsolved(seed: u64) -> Global {
        let radius_m = 6_371_000.0;
        let n = 6 * (BASE as usize) * (BASE as usize);
        let cells: Vec<Cell> = (0..n).map(|k| cube::cell_at(0, k)).collect();
        let dir: Vec<[f64; 3]> = cells.iter().map(|c| c.dir()).collect();
        let nbr: Vec<[u32; 4]> = cells.iter().map(|&c| cube::neighbours4(c).map(|x| cube::index(x) as u32)).collect();

        // --- Plates: nearest of P seed points, with a noisy boundary ---
        let plates = plate_count(seed);
        let continental: Vec<bool> =
            (0..plates).map(|p| det::unit(det::hash(seed, T_CONT, p as i64, 0, 0, 0)) < 0.42).collect();
        // Euler poles: angular velocity vectors (rad per unit time), magnitude varies per plate.
        let poles: Vec<[f64; 3]> = (0..plates)
            .map(|p| {
                scale(
                    det::random_dir(seed, T_POLE, p as i64),
                    0.3 + det::unit(det::hash(seed, T_POLE, p as i64, 9, 0, 0)),
                )
            })
            .collect();
        let plates_field = Plates::new(seed);
        let plate: Vec<u16> = dir.iter().map(|&d| plates_field.at(d)).collect();

        // --- Uplift from boundary convergence ---
        let mut uplift = vec![0.0; n];
        for c in 0..n {
            let pa = plate[c] as usize;
            for &k in &nbr[c] {
                let pb = plate[k as usize] as usize;
                if pa == pb {
                    continue;
                }
                let d = dir[c];
                let vrel = cross(sub(poles[pa], poles[pb]), d);
                let normal = norm(sub(dir[k as usize], d));
                let conv = dot(vrel, normal); // > 0: this plate moves into the other
                let both_cont = continental[pa] && continental[pb];
                let gain = if conv > 0.0 {
                    if both_cont {
                        5200.0
                    } else if continental[pa] {
                        3600.0 // continental margin over a subducting slab
                    } else {
                        -2500.0 // the subducting side: a trench
                    }
                } else {
                    1200.0 // divergence: ridge (ocean) or rift shoulder
                };
                uplift[c] += gain * conv.abs() * 0.5;
            }
        }
        diffuse(&mut uplift, &nbr, 6, 0.35);

        // --- Elevation: crust type, uplift and broad noise ---
        let mut crust: Vec<f64> = plate.iter().map(|&p| if continental[p as usize] { 1.0 } else { 0.0 }).collect();
        diffuse(&mut crust, &nbr, 4, 0.5);
        let relief = relief_noise(seed);
        // Ocean floor -4200 m, continents +500 m, plus convergence uplift.
        let base_smooth: Vec<f64> = (0..n).map(|c| -4200.0 + crust[c] * 4700.0 + uplift[c]).collect();
        let elevation: Vec<f64> = (0..n).map(|c| base_smooth[c] + RELIEF_NOISE_M * relief.at(dir[c])).collect();

        // --- Climate ---
        // Prevailing wind by latitude band (sin latitude = y): trades, westerlies, polar easterlies.
        let east = |d: [f64; 3]| norm(cross([0.0, 1.0, 0.0], d));
        let north = |d: [f64; 3]| norm(cross(d, east(d)));
        let wind_dir = |d: [f64; 3]| {
            let s = d[1].abs();
            let e = east(d);
            let nn = north(d);
            let eq = if d[1] >= 0.0 { -1.0 } else { 1.0 }; // toward the equator
            if s < 0.5 {
                norm(sub(scale(e, -1.0), scale(nn, -0.3 * eq))) // trades: from the east, toward the equator
            } else if s < 0.86 {
                norm(sub(e, scale(nn, 0.3 * eq))) // westerlies: from the west, poleward
            } else {
                scale(e, -1.0)
            }
        };
        // Upwind neighbour: the one most opposite to the wind.
        let upwind: Vec<u32> = (0..n)
            .map(|c| {
                let w = wind_dir(dir[c]);
                let mut best = (f64::INFINITY, nbr[c][0]);
                for &k in &nbr[c] {
                    let s = dot(sub(dir[k as usize], dir[c]), w);
                    if s < best.0 {
                        best = (s, k);
                    }
                }
                best.1
            })
            .collect();
        // Moisture carried inland from the ocean, lost to rain and to rising ground.
        let mut moisture: Vec<f64> = elevation.iter().map(|&e| if e < 0.0 { 1.0 } else { 0.0 }).collect();
        let mut orographic = vec![0.0; n];
        for _ in 0..96 {
            let prev = moisture.clone();
            for c in 0..n {
                if elevation[c] < 0.0 {
                    continue;
                }
                let u = upwind[c] as usize;
                let rise = (elevation[c].max(0.0) - elevation[u].max(0.0)).max(0.0);
                let lost = 0.035 + rise / 2500.0;
                moisture[c] = prev[u] * (1.0 - lost.min(0.9));
                orographic[c] = prev[u] * (rise / 2500.0).min(0.9);
            }
        }
        let band = |s: f64| {
            // Annual rainfall by latitude: wet tropics, dry subtropics, wet mid-latitudes, dry poles.
            let s2 = s * s;
            let tropics = 2200.0 * (1.0 - s2 * 9.0).max(0.0);
            let subtropic_dry = 1.0 - 0.85 * (1.0 - ((s - 0.47) * (s - 0.47) * 40.0).min(1.0));
            let midlat = 900.0 * (1.0 - ((s - 0.75) * (s - 0.75) * 25.0).min(1.0));
            (250.0 + tropics + midlat) * subtropic_dry * (1.0 - 0.8 * s2 * s2)
        };
        let rain_noise = det::FbmSphere::new(seed, T_RAIN, 4.0, 3);
        let precipitation: Vec<f64> = (0..n)
            .map(|c| {
                let s = dir[c][1].abs();
                let local = 0.85 + 0.3 * rain_noise.at(dir[c]);
                if elevation[c] < 0.0 {
                    band(s) * local
                } else {
                    (band(s) * (0.15 + 0.85 * moisture[c]) + 2500.0 * orographic[c]) * local
                }
            })
            .collect();

        let temperature_sl: Vec<f64> = (0..n).map(|c| sea_level_temperature(dir[c])).collect();
        Global {
            seed,
            radius_m,
            n,
            dir,
            nbr,
            plate,
            plate_continental: continental,
            uplift,
            elevation,
            temperature_sl,
            temperature: Vec::new(),
            precipitation,
            flow_to: Vec::new(),
            discharge: Vec::new(),
            river: Vec::new(),
            drain: Vec::new(),
            roughness: Vec::new(),
            biome: Vec::new(),
            base_smooth,
            plates: plates_field,
            blocks: Blocks::new(seed),
            coarse: crate::coarse::Coarse { root: 0, levels: Vec::new() },
            region: None,
        }
    }

    /// The level-0 fields that follow from the solved ground: level 0 of `coarse`.
    fn summarise(&mut self) {
        let n = self.n;
        let l0 = &self.coarse.levels[0];
        self.elevation = l0.elev.iter().map(|&e| e as f64).collect();
        self.drain = l0.drain.to_vec();
        self.river = l0.river.to_vec();
        self.discharge = l0.q.iter().map(|&q| q as f64).collect();
        self.roughness = l0.rough.iter().map(|&r| r as f64).collect();
        self.flow_to = (0..n)
            .map(|c| if river::drains(self.drain[c]) { self.nbr[c][river::out_dir(self.drain[c])] } else { u32::MAX })
            .collect();
        self.temperature = (0..n).map(|c| temperature_at(self.temperature_sl[c], self.elevation[c])).collect();
        self.biome = (0..n).map(|c| biome_of(self.temperature[c], self.precipitation[c], self.elevation[c])).collect();
    }

    pub fn index_of(&self, d: [f64; 3]) -> usize {
        cube::index(cube::cell_of(d, 0))
    }

    /// Bit-exact digest of every field.
    pub fn hash(&self) -> String {
        let mut h = det::Hasher::default();
        h.u64(self.seed);
        for c in 0..self.n {
            h.u64(self.plate[c] as u64);
            h.f64(self.uplift[c]);
            h.f64(self.elevation[c]);
            h.f64(self.temperature[c]);
            h.f64(self.precipitation[c]);
            h.u64(self.flow_to[c] as u64);
            h.f64(self.discharge[c]);
            h.u64(self.river[c] as u64);
            h.f64(self.roughness[c]);
            h.u64(self.biome[c] as u64);
        }
        // The root the cascade refines (decision 0034).
        let r = &self.coarse.levels[self.coarse.root as usize];
        for k in 0..r.elev.len() {
            h.u64(((r.elev[k].to_bits() as u64) << 32) | r.q[k].to_bits() as u64);
            h.u64(((r.drain[k] as u64) << 8) | r.river[k] as u64);
        }
        h.hex()
    }

    pub fn summary(&self) -> serde_summary::Summary {
        let land = self.elevation.iter().filter(|e| **e >= 0.0).count();
        let mut biomes = std::collections::BTreeMap::new();
        for b in &self.biome {
            *biomes.entry(format!("{b:?}")).or_insert(0usize) += 1;
        }
        serde_summary::Summary {
            cells: self.n,
            land_fraction: land as f64 / self.n as f64,
            highest_m: self.elevation.iter().copied().fold(f64::MIN, f64::max),
            deepest_m: self.elevation.iter().copied().fold(f64::MAX, f64::min),
            biomes,
        }
    }
}

pub mod serde_summary {
    #[derive(Debug, serde::Serialize)]
    pub struct Summary {
        pub cells: usize,
        pub land_fraction: f64,
        pub highest_m: f64,
        pub deepest_m: f64,
        pub biomes: std::collections::BTreeMap<String, usize>,
    }
}

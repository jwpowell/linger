//! The global pass (S1, at save creation): plates, uplift, elevation, climate, drainage, broad
//! erosion and biomes on the level-0 lattice (about 78 km cells for an Earth-sized planet).
//! Everything here is a pure function of the seed (I1) and uses only exactly rounded arithmetic (P4).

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
    /// Elevation above sea level after erosion (m).
    pub elevation: Vec<f64>,
    /// Mean annual temperature reduced to sea level (°C): what the cascade refines.
    pub temperature_sl: Vec<f64>,
    /// Mean annual temperature at the surface (°C).
    pub temperature: Vec<f64>,
    /// Mean annual precipitation (mm/yr).
    pub precipitation: Vec<f64>,
    /// Downstream neighbour (u32::MAX for ocean or outlet).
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
    /// Height of each land cell's channel where it leaves the cell (m), 0 at sea: the level-0
    /// beds the cascade cuts its valleys from (decision 0033). Derived from elevation, flow and
    /// roughness, so the digest does not repeat it.
    pub bed: Vec<f64>,
    /// Crust and convergence uplift before relief noise and erosion (m): with `relief_noise`, the
    /// base the level-3 erosion solve lifts (decision 0034), with no level-0 routing in it.
    pub base_smooth: Vec<f64>,
    /// Levels 0 to 3 from the level-3 erosion solve, when the cascade roots there (decision
    /// 0034, `cascade::ERODED`).
    pub coarse: Option<crate::coarse::Coarse>,
}

/// Amplitude of the broad relief noise on the base (m).
pub const RELIEF_NOISE_M: f64 = 900.0;

/// The broad relief noise on the base, to be scaled by RELIEF_NOISE_M.
pub fn relief_noise(seed: u64) -> det::FbmSphere {
    det::FbmSphere::new(seed, T_ELEV, 3.0, 6)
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
const T_FLAT: u64 = 7;
const T_ROUTE: u64 = 8;
/// Below sea level and connected to at least this many level-0 cells (about 1 million km²) is
/// ocean; smaller bodies are land (`Global::ocean`).
const MIN_OCEAN_CELLS: usize = 200;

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
    pub fn generate(seed: u64) -> Global {
        let radius_m = 6_371_000.0;
        let n = 6 * (BASE as usize) * (BASE as usize);
        let cells: Vec<Cell> = (0..n).map(|k| cube::cell_at(0, k)).collect();
        let dir: Vec<[f64; 3]> = cells.iter().map(|c| c.dir()).collect();
        let nbr: Vec<[u32; 4]> = cells.iter().map(|&c| cube::neighbours4(c).map(|x| cube::index(x) as u32)).collect();
        let cell_area = 4.0 * std::f64::consts::PI * radius_m * radius_m / n as f64;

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
        let mut elevation: Vec<f64> = (0..n).map(|c| base_smooth[c] + RELIEF_NOISE_M * relief.at(dir[c])).collect();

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

        // --- Drainage: priority flood from the ocean, then flow to the lowest neighbour ---
        // The ocean is the open water: below sea level and part of a large connected body. A
        // smaller hollow below sea level inland is land that fills to its spill like any other
        // (M2.5 rung 1: inland cells taken as sea showed as speckled water along valley floors).
        let ocean = Self::ocean(&elevation, &nbr);
        let (mut flow_to, mut order) = Self::drain(seed, &elevation, &ocean, &nbr);
        // --- Broad erosion: stream power on the drainage network, then re-drain ---
        let mut discharge = Self::accumulate(&flow_to, &order, &precipitation, cell_area);
        let cell_len = (cell_area).sqrt();
        for _ in 0..8 {
            for &c in order.iter().rev() {
                // downstream first, so each cell erodes toward an already-lowered outlet
                let c = c as usize;
                let t = flow_to[c];
                if t == u32::MAX || elevation[c] <= 0.0 {
                    continue;
                }
                let down = elevation[t as usize].max(0.0);
                let slope = (elevation[c] - down).max(0.0) / cell_len;
                let cut = 2.0e-3 * (discharge[c] / 1e6).sqrt() * slope * cell_len;
                elevation[c] = (elevation[c] - cut).max(down + 0.5);
            }
            (flow_to, order) = Self::drain(seed, &elevation, &ocean, &nbr);
            discharge = Self::accumulate(&flow_to, &order, &precipitation, cell_area);
        }
        // Water runs downhill: every land cell stands above the one it drains to (the priority
        // flood routed over filled pits; raise them to their spill). Outlets first, so each cell
        // is set against an already-final downstream cell. Rivers refine this strict fall (0023).
        for &c in &order {
            let c = c as usize;
            let t = flow_to[c];
            if t != u32::MAX && !ocean[c] {
                elevation[c] = elevation[c].max(elevation[t as usize].max(0.0) + 0.5);
            }
        }
        let is_river =
            |c: usize| elevation[c] >= 0.0 && flow_to[c] != u32::MAX && discharge[c] >= river::RIVER_MIN_DISCHARGE;
        let river: Vec<u8> = (0..n)
            .map(|c| {
                if !is_river(c) {
                    return 0;
                }
                let out = nbr[c].iter().position(|&k| k == flow_to[c]).expect("drains to a neighbour");
                let mut in_mask = 0u8;
                for (d, &k) in nbr[c].iter().enumerate() {
                    if flow_to[k as usize] == c as u32 && is_river(k as usize) {
                        in_mask |= 1 << d;
                    }
                }
                river::flags(out, in_mask)
            })
            .collect();
        let drains = |c: usize| elevation[c] >= 0.0 && flow_to[c] != u32::MAX;
        let drain: Vec<u8> = (0..n)
            .map(|c| {
                if !drains(c) {
                    return 0;
                }
                let out = nbr[c].iter().position(|&k| k == flow_to[c]).expect("drains to a neighbour");
                let mut in_mask = 0u8;
                for (d, &k) in nbr[c].iter().enumerate() {
                    if flow_to[k as usize] == c as u32 && drains(k as usize) {
                        in_mask |= 1 << d;
                    }
                }
                river::drain_flags(out, in_mask)
            })
            .collect();

        let temperature_sl: Vec<f64> = (0..n).map(|c| sea_level_temperature(dir[c])).collect();
        let temperature: Vec<f64> = (0..n).map(|c| temperature_at(temperature_sl[c], elevation[c])).collect();
        let roughness: Vec<f64> = (0..n)
            .map(|c| {
                let relief: f64 =
                    nbr[c].iter().map(|&k| (elevation[k as usize] - elevation[c]).abs()).fold(0.0, f64::max);
                40.0 + 0.5 * relief + 0.15 * uplift[c].abs()
            })
            .collect();
        let biome: Vec<Biome> = (0..n).map(|c| biome_of(temperature[c], precipitation[c], elevation[c])).collect();
        let bed = Self::beds(&elevation, &flow_to, &drain, &roughness);

        let mut g = Global {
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
            temperature,
            precipitation,
            flow_to,
            discharge,
            river,
            drain,
            roughness,
            biome,
            bed,
            base_smooth,
            coarse: None,
        };
        if crate::cascade::ERODED {
            // Threads only split per-cell maps (P4); the erosion test checks 1 and 8 agree.
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
            let e = crate::erode::solve(&g, threads);
            g.coarse = Some(crate::coarse::build(&g, &e, threads));
        }
        g
    }

    /// Level-0 beds (decision 0033): a land cell's valley cut below it by the cascade's valley
    /// depth at level 0, never closer than BED0_FALL above the bed it drains to, nor above the
    /// cell; at the sea, sea level. Elevation falls along the flow (the strict fall above), so
    /// rising order settles each receiver first.
    fn beds(elevation: &[f64], flow_to: &[u32], drain: &[u8], roughness: &[f64]) -> Vec<f64> {
        const BED0_FALL: f64 = 0.25;
        let n = elevation.len();
        let mut order: Vec<usize> = (0..n).filter(|&c| river::drains(drain[c])).collect();
        order.sort_by(|&a, &b| elevation[a].total_cmp(&elevation[b]).then(a.cmp(&b)));
        let mut bed = vec![0.0; n];
        for c in order {
            let r = flow_to[c] as usize;
            let down = if river::drains(drain[r]) { bed[r] } else { 0.0 };
            let want = elevation[c] - crate::cascade::valley_cut(0, roughness[c]);
            bed[c] = want.max(down + BED0_FALL).min(elevation[c]);
        }
        bed
    }

    /// Cells of the ocean: below sea level and in a connected body of at least MIN_OCEAN_CELLS.
    fn ocean(elev: &[f64], nbr: &[[u32; 4]]) -> Vec<bool> {
        ocean_bodies(elev, nbr, MIN_OCEAN_CELLS)
    }

    /// Priority flood (Barnes et al. 2014) from every ocean cell, then each land cell's
    /// downstream neighbour, and the order cells were reached (outlets first).
    ///
    /// The downstream neighbour is drawn among the neighbours lower on the filled surface with
    /// odds in proportion to the drop to each (M2.5 rung 1). Steepest descent over four
    /// neighbours snaps every path to a lattice axis, so valleys ran in straight lines with right
    /// angles; drawn by the drop, a path's mean step points down the true slope. Across a filled
    /// hollow each step up is a little random, so paths through it wander instead of running
    /// straight out from the spill. Draws are hashes of the seed and the cell, so the result is
    /// deterministic (I1).
    fn drain(seed: u64, elev: &[f64], ocean: &[bool], nbr: &[[u32; 4]]) -> (Vec<u32>, Vec<u32>) {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        #[derive(PartialEq, Eq, PartialOrd, Ord)]
        struct Key(u64, u32);
        // Order-preserving map of f64 to u64 (total order, no NaN here).
        let key = |e: f64| {
            let b = e.to_bits();
            if b >> 63 == 1 { !b } else { b | (1 << 63) }
        };
        let n = elev.len();
        let mut flow = vec![u32::MAX; n];
        let mut filled = elev.to_vec();
        let mut done = vec![false; n];
        let mut order = Vec::with_capacity(n);
        let mut heap = BinaryHeap::new();
        for c in 0..n {
            if ocean[c] {
                done[c] = true;
                heap.push(Reverse(Key(key(elev[c]), c as u32)));
            }
        }
        while let Some(Reverse(Key(_, c))) = heap.pop() {
            order.push(c);
            for &k in &nbr[c as usize] {
                let k = k as usize;
                if done[k] {
                    continue;
                }
                done[k] = true;
                // Raise pits just above their spill point so water can leave.
                let up = 1e-3 * (0.5 + det::unit(det::hash(seed, T_FLAT, k as i64, 0, 0, 0)));
                filled[k] = filled[k].max(filled[c as usize] + up);
                heap.push(Reverse(Key(key(filled[k]), k as u32)));
            }
        }
        for c in 0..n {
            if ocean[c] {
                continue;
            }
            let lower: Vec<(u32, f64)> =
                nbr[c].iter().map(|&k| (k, filled[c] - filled[k as usize])).filter(|&(_, d)| d > 0.0).collect();
            let total: f64 = lower.iter().map(|x| x.1).sum();
            let mut r = det::unit(det::hash(seed, T_ROUTE, c as i64, 0, 0, 0)) * total;
            flow[c] = lower[lower.len() - 1].0;
            for &(k, d) in &lower {
                if r < d {
                    flow[c] = k;
                    break;
                }
                r -= d;
            }
        }
        (flow, order)
    }

    fn accumulate(flow: &[u32], order: &[u32], precip: &[f64], area: f64) -> Vec<f64> {
        let mut q: Vec<f64> = precip.iter().map(|p| p * 1e-3 * area).collect();
        for &c in order.iter().rev() {
            let t = flow[c as usize];
            if t != u32::MAX {
                q[t as usize] += q[c as usize];
            }
        }
        q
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

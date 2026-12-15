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
    /// Drainage flags (`river::DRAIN`, `river::RIVER`, the direction out, directions in), 0 at sea.
    pub river: Vec<u8>,
    /// Channel floor depth below the cell's mean elevation (m), land cells (decision 0025).
    pub gap: Vec<f64>,
    /// Local relief proxy for the refinement cascade (m): how rough terrain under this cell is.
    pub roughness: Vec<f64>,
    pub biome: Vec<Biome>,
}

const T_PLATES: u64 = 1;
const T_PLATE_WARP: u64 = 2;
const T_CONT: u64 = 3;
const T_POLE: u64 = 4;
const T_ELEV: u64 = 5;
const T_RAIN: u64 = 6;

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

impl Global {
    pub fn generate(seed: u64) -> Global {
        let radius_m = 6_371_000.0;
        let n = 6 * (BASE as usize) * (BASE as usize);
        let cells: Vec<Cell> = (0..n).map(|k| cube::cell_at(0, k)).collect();
        let dir: Vec<[f64; 3]> = cells.iter().map(|c| c.dir()).collect();
        let nbr: Vec<[u32; 4]> = cells.iter().map(|&c| cube::neighbours4(c).map(|x| cube::index(x) as u32)).collect();
        let cell_area = 4.0 * std::f64::consts::PI * radius_m * radius_m / n as f64;

        // --- Plates: nearest of P seed points, with a noisy boundary ---
        let plates = 12 + (det::mix(seed) % 9) as usize;
        let seeds: Vec<[f64; 3]> = (0..plates).map(|p| det::random_dir(seed, T_PLATES, p as i64)).collect();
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
        let plate: Vec<u16> = dir
            .iter()
            .map(|&d| {
                let w = det::fbm3(seed, T_PLATE_WARP, d, 2.0, 4) * 0.25;
                let mut best = (f64::NEG_INFINITY, 0u16);
                for (p, s) in seeds.iter().enumerate() {
                    let score = dot(d, *s) + w * det::value3(seed, T_PLATE_WARP + 100 + p as u64, scale(d, 3.0));
                    if score > best.0 {
                        best = (score, p as u16);
                    }
                }
                best.1
            })
            .collect();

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
        let mut elevation: Vec<f64> = (0..n)
            .map(|c| {
                let base = -4200.0 + crust[c] * 4700.0; // ocean floor -4200 m, continents +500 m
                base + uplift[c] + 900.0 * det::fbm3(seed, T_ELEV, dir[c], 3.0, 6)
            })
            .collect();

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
        let precipitation: Vec<f64> = (0..n)
            .map(|c| {
                let s = dir[c][1].abs();
                let local = 0.85 + 0.3 * det::fbm3(seed, T_RAIN, dir[c], 4.0, 3);
                if elevation[c] < 0.0 {
                    band(s) * local
                } else {
                    (band(s) * (0.15 + 0.85 * moisture[c]) + 2500.0 * orographic[c]) * local
                }
            })
            .collect();

        // --- Drainage: priority flood from the ocean, then flow to the lowest neighbour ---
        let (mut flow_to, mut order) = Self::drain(&elevation, &nbr);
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
            (flow_to, order) = Self::drain(&elevation, &nbr);
            discharge = Self::accumulate(&flow_to, &order, &precipitation, cell_area);
        }
        // Water runs downhill: every land cell stands above the one it drains to (the priority
        // flood routed over filled pits; raise them to their spill). Outlets first, so each cell
        // is set against an already-final downstream cell. Rivers refine this strict fall (0023).
        for &c in &order {
            let c = c as usize;
            let t = flow_to[c];
            if t != u32::MAX && elevation[c] >= 0.0 && elevation[t as usize] >= 0.0 {
                elevation[c] = elevation[c].max(elevation[t as usize] + 0.5);
            }
        }
        // Every land cell drains to a neighbour (decision 0025); cells whose catchment passes
        // RIVER_MIN_DISCHARGE carry a river (0023).
        let drains = |c: usize| elevation[c] >= 0.0 && flow_to[c] != u32::MAX;
        let river: Vec<u8> = (0..n)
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
                river::flags(out, in_mask, discharge[c] >= river::RIVER_MIN_DISCHARGE)
            })
            .collect();
        // Gap: how far a cell's channel floor lies below its mean elevation. Wanted from the
        // setting (steep where uplift is young), never growing downstream and never so large that
        // a floor fails to stand above the floor it drains to. Outlets first, so each cell is set
        // against an already-final downstream cell (decision 0025).
        let cell_m = cell_len;
        let mut gap = vec![0.0; n];
        for &c in &order {
            let c = c as usize;
            if !drains(c) {
                continue;
            }
            let want = river::want_gap(uplift[c], elevation[c], cell_m);
            let t = flow_to[c] as usize;
            gap[c] = if drains(t) {
                want.clamp(gap[t], gap[t] + (elevation[c] - elevation[t]) - 0.25)
            } else {
                want.min(elevation[c] + 0.5)
            };
        }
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
            temperature,
            precipitation,
            flow_to,
            discharge,
            river,
            gap,
            roughness,
            biome,
        }
    }

    /// Priority flood (Barnes et al. 2014) from every ocean cell. Returns each land cell's
    /// downstream neighbour and the order cells were reached (outlets first). Ties break on index,
    /// so the result is deterministic.
    fn drain(elev: &[f64], nbr: &[[u32; 4]]) -> (Vec<u32>, Vec<u32>) {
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
            if elev[c] < 0.0 {
                done[c] = true;
                heap.push(Reverse(Key(key(elev[c]), c as u32)));
            }
        }
        if heap.is_empty() {
            // No ocean: drain to the lowest cell.
            let c = (0..n).min_by(|&a, &b| elev[a].total_cmp(&elev[b]).then(a.cmp(&b))).unwrap();
            done[c] = true;
            heap.push(Reverse(Key(key(elev[c]), c as u32)));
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
                filled[k] = filled[k].max(filled[c as usize] + 1e-3);
                flow[k] = c;
                heap.push(Reverse(Key(key(filled[k]), k as u32)));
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
            h.f64(self.gap[c]);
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

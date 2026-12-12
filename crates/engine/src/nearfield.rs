//! Near-field ground (R2): 2 m tiles at 1 cm around the player carry the micro-relief the wash
//! dressing implies (ripples, packed clasts, pavement), with a material per vertex. They sit a
//! few millimetres above the 0.5 m ground mesh, so rays meet them first, and further out the coarse
//! ground carries on.
//!
//! Tiles are a pure function of the seed (I1). When a tile is needed is fixed by the frame
//! counter, not by how fast the worker thread is: a tile asked for at frame f is shown at frame
//! f + DELAY_FRAMES at the latest, and the frame waits for the worker if it is late. So live play
//! and replay draw the same tiles on the same frames.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crossbeam_channel::{Receiver, Sender, unbounded};
use glam::DVec3;
use linger_planet::micro::Micro;
use linger_planet::wash::Surface;

use crate::gfx::mesh::Vertex;
use crate::worldgen;

pub const TILE_M: f64 = 2.0;
/// Quads per tile side (1 cm).
pub const TILE_N: usize = 200;
pub const TILE_VERTS: usize = (TILE_N + 1) * (TILE_N + 1);
/// Tiles whose nearest point is within this distance of the player are fine.
pub const RADIUS_M: f64 = 6.0;
/// Tiles are dropped only once they are this much further away (no flicker at the edge).
const HYSTERESIS_M: f64 = 1.5;
pub const SLOTS: usize = 64;
const DELAY_FRAMES: u64 = 20;
/// Height of the fine surface above the coarse triangles, so the coarse mesh never shows through.
const LIFT_M: f64 = 0.004;
/// Prevailing sand-moving wind, toward the east-north-east (from 250°, see wind::regional).
const PREVAILING_TOWARD: [f64; 2] = [0.939_692_620_785_908_4, -0.342_020_143_325_668_7];

type Key = (i32, i32);

enum State {
    Pending { due: u64 },
    Ready { slot: usize },
}

pub struct NearField {
    tiles: BTreeMap<Key, State>,
    free: BTreeSet<usize>,
    done: HashMap<Key, Vec<Vertex>>,
    job_tx: Sender<Key>,
    res_rx: Receiver<(Key, Vec<Vertex>)>,
    /// Uploads waiting for the renderer this frame: (slot, vertices).
    pub uploads: Vec<(usize, Vec<Vertex>)>,
}

/// Height of the coarse ground mesh (the planar triangles mesh::ground builds) at a point.
fn coarse_plane(seed: u64, x: f64, z: f64) -> f64 {
    let g = &worldgen::world(seed).ground;
    let n = g.n as i64;
    let half = g.half_extent();
    let fx = ((x + half) / g.spacing).clamp(0.0, (n - 1) as f64 - 1e-9);
    let fz = ((z + half) / g.spacing).clamp(0.0, (n - 1) as f64 - 1e-9);
    let (i, j) = (fx.floor() as i64, fz.floor() as i64);
    let (u, v) = (fx - i as f64, fz - j as f64);
    let h = |a: i64, b: i64| g.heights[(b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize];
    let (ha, hb, hc, hd) = (h(i, j), h(i + 1, j), h(i, j + 1), h(i + 1, j + 1));
    // The mesh splits each quad along the b-c diagonal.
    if u + v <= 1.0 { ha + (hb - ha) * u + (hc - ha) * v } else { hd + (hc - hd) * (1.0 - u) + (hb - hd) * (1.0 - v) }
}

/// Clast lithology for a clast on a surface: pavement stones are varnished; bar clasts mix the
/// basin's rocks (sandstone and basalt from the slope, caliche fragments from the banks).
fn clast_material(surface: Surface, id: u64) -> u32 {
    let u = linger_planet::det::unit(linger_planet::det::mix(id ^ 0x4c49));
    match surface {
        Surface::Pavement => {
            if u < 0.8 {
                worldgen::MAT_VARNISHED
            } else {
                worldgen::MAT_SANDSTONE
            }
        }
        _ => {
            if u < 0.35 {
                worldgen::MAT_BASALT
            } else if u < 0.8 {
                worldgen::MAT_SANDSTONE
            } else {
                worldgen::MAT_CALICHE
            }
        }
    }
}

/// The vertices of tile (tx, tz), relative to its corner (tx·4 m, 0, tz·4 m).
pub fn tile_vertices(seed: u64, key: Key) -> Vec<Vertex> {
    let w = worldgen::world(seed);
    let micro = Micro { seed, toward: PREVAILING_TOWARD, max_grain_m: w.wash.flow.max_grain_m };
    let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
    let step = TILE_M / TILE_N as f64;
    let n = TILE_N + 1;
    // One extra ring of heights for normals at the edges.
    let m = n + 2;
    let mut h = vec![0.0f64; m * m];
    let mut mat = vec![0u32; n * n];
    for j in 0..m {
        for i in 0..m {
            let (x, z) = (x0 + (i as f64 - 1.0) * step, z0 + (j as f64 - 1.0) * step);
            // Which surface: the nearest dressing sample, from a slightly wandering point so the
            // boundaries between sand, gravel and pavement don't follow the 0.5 m grid.
            let wx = linger_planet::det::value3(seed, 0x4e46_5758, [x * 1.7, z * 1.7, 0.0]) * 0.3;
            let wz = linger_planet::det::value3(seed, 0x4e46_575a, [x * 1.7, z * 1.7, 0.0]) * 0.3;
            let si = worldgen::surface_index(seed, x + wx, z + wz);
            let surface = w.wash.surface[si];
            let s = micro.sample(surface, x, z);
            h[j * m + i] = coarse_plane(seed, x, z) + LIFT_M + s.dh;
            if (1..=n).contains(&i) && (1..=n).contains(&j) {
                mat[(j - 1) * n + (i - 1)] = if s.clast {
                    clast_material(surface, s.clast_id)
                } else {
                    match surface {
                        // Between pavement stones lies the silt they sheltered; between bar clasts, sand.
                        // (aggregate_albedo uses the same choice.)
                        Surface::Pavement => worldgen::MAT_SILT,
                        Surface::BarGravel => worldgen::MAT_SAND,
                        _ => worldgen::ground_material(seed, si),
                    }
                };
            }
        }
    }
    let mut out = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let (a, b) = (i + 1, j + 1);
            let dx = (h[b * m + a - 1] - h[b * m + a + 1]) / (2.0 * step);
            let dz = (h[(b - 1) * m + a] - h[(b + 1) * m + a]) / (2.0 * step);
            let len = (dx * dx + 1.0 + dz * dz).sqrt();
            out.push(Vertex {
                pos: [(i as f64 * step) as f32, h[b * m + a] as f32, (j as f64 * step) as f32, 1.0],
                nrm: [(dx / len) as f32, (1.0 / len) as f32, (dz / len) as f32, mat[j * n + i] as f32],
            });
        }
    }
    out
}

/// Albedo of the coarse ground for the clast surfaces: the cover-weighted mean of what the fine
/// tiles put there, so the two agree in brightness where they meet (C2). Measured on a 1 cm grid
/// over 2 m x 2 m of each surface.
pub fn aggregate_albedo(seed: u64) -> [(u32, [f32; 3]); 2] {
    let w = worldgen::world(seed);
    let micro = Micro { seed, toward: PREVAILING_TOWARD, max_grain_m: w.wash.flow.max_grain_m };
    let mean = |surface: Surface, matrix: u32| {
        let mut acc = [0.0f64; 3];
        let n = 200;
        for j in 0..n {
            for i in 0..n {
                let (x, z) = (i as f64 * 0.01 + 1000.0, j as f64 * 0.01 + 1000.0);
                let s = micro.sample(surface, x, z);
                let m = if s.clast { clast_material(surface, s.clast_id) } else { matrix };
                let c = worldgen::MATERIALS[m as usize].1;
                for k in 0..3 {
                    acc[k] += c[k] as f64;
                }
            }
        }
        acc.map(|a| (a / (n * n) as f64) as f32)
    };
    [
        (worldgen::MAT_PAVEMENT, mean(Surface::Pavement, worldgen::MAT_SILT)),
        (worldgen::MAT_GRAVEL, mean(Surface::BarGravel, worldgen::MAT_SAND)),
    ]
}

/// The index pattern every tile shares (indices are relative to the tile's first vertex).
pub fn tile_indices() -> Vec<u32> {
    let n = (TILE_N + 1) as u32;
    let mut v = Vec::with_capacity(TILE_N * TILE_N * 6);
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let a = j * n + i;
            let (b, c, d) = (a + 1, a + n, a + n + 1);
            v.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    v
}

fn tile_distance(key: Key, p: DVec3) -> f64 {
    let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
    let dx = (x0 - p.x).max(0.0).max(p.x - (x0 + TILE_M));
    let dz = (z0 - p.z).max(0.0).max(p.z - (z0 + TILE_M));
    (dx * dx + dz * dz).sqrt()
}

impl NearField {
    pub fn new(seed: u64) -> NearField {
        let (job_tx, job_rx) = unbounded::<Key>();
        let (res_tx, res_rx) = unbounded();
        for k in 0..2 {
            let (rx, tx) = (job_rx.clone(), res_tx.clone());
            std::thread::Builder::new()
                .name(format!("nearfield-{k}"))
                .spawn(move || {
                    while let Ok(key) = rx.recv() {
                        if tx.send((key, tile_vertices(seed, key))).is_err() {
                            break;
                        }
                    }
                })
                .expect("near-field worker");
        }
        NearField {
            tiles: BTreeMap::new(),
            free: (0..SLOTS).collect(),
            done: HashMap::new(),
            job_tx,
            res_rx,
            uploads: Vec::new(),
        }
    }

    /// Decide the tile set for this frame and queue at most one upload. Deterministic in `frame`
    /// and `player` alone.
    pub fn update(&mut self, frame: u64, player: DVec3) {
        let r = RADIUS_M + TILE_M;
        let (cx0, cx1) = (((player.x - r) / TILE_M).floor() as i32, ((player.x + r) / TILE_M).floor() as i32);
        let (cz0, cz1) = (((player.z - r) / TILE_M).floor() as i32, ((player.z + r) / TILE_M).floor() as i32);
        // Drop far tiles.
        let drop: Vec<Key> =
            self.tiles.keys().copied().filter(|k| tile_distance(*k, player) > RADIUS_M + HYSTERESIS_M).collect();
        for k in drop {
            if let Some(State::Ready { slot }) = self.tiles.remove(&k) {
                self.free.insert(slot);
            }
            self.done.remove(&k);
        }
        // Ask for near ones, nearest first, while slots last.
        let mut want: Vec<(f64, Key)> = Vec::new();
        for tz in cz0..=cz1 {
            for tx in cx0..=cx1 {
                let k = (tx, tz);
                let d = tile_distance(k, player);
                if d <= RADIUS_M && !self.tiles.contains_key(&k) {
                    want.push((d, k));
                }
            }
        }
        want.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let pending = self.tiles.values().filter(|s| matches!(s, State::Pending { .. })).count();
        let capacity = SLOTS.saturating_sub(self.tiles.len().max(pending));
        for (_, k) in want.into_iter().take(capacity) {
            let _ = self.job_tx.send(k);
            self.tiles.insert(k, State::Pending { due: frame + DELAY_FRAMES });
        }
        // At most one tile goes in per frame: the earliest due, in key order, once it is due or done.
        while let Ok((k, v)) = self.res_rx.try_recv() {
            self.done.insert(k, v);
        }
        let next = self
            .tiles
            .iter()
            .filter_map(|(k, s)| if let State::Pending { due } = s { Some((*due, *k)) } else { None })
            .min();
        if let Some((due, k)) = next
            && due <= frame
            && let Some(&slot) = self.free.iter().next()
        {
            // Due now: wait for the worker if it is late, so the frame it appears on never varies.
            let verts = loop {
                if let Some(v) = self.done.remove(&k) {
                    break v;
                }
                match self.res_rx.recv() {
                    Ok((k2, v)) => {
                        self.done.insert(k2, v);
                    }
                    Err(_) => return,
                }
            };
            self.free.remove(&slot);
            self.tiles.insert(k, State::Ready { slot });
            self.uploads.push((slot, verts));
        }
    }

    /// Ready tiles as (slot, corner position).
    pub fn ready(&self) -> impl Iterator<Item = (usize, DVec3)> + '_ {
        self.tiles.iter().filter_map(|(k, s)| match s {
            State::Ready { slot } => Some((*slot, DVec3::new(k.0 as f64 * TILE_M, 0.0, k.1 as f64 * TILE_M))),
            State::Pending { .. } => None,
        })
    }

    pub fn counts(&self) -> (usize, usize) {
        let ready = self.tiles.values().filter(|s| matches!(s, State::Ready { .. })).count();
        (ready, self.tiles.len() - ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fine_ground_never_dips_under_the_coarse_mesh() {
        let v = tile_vertices(1, (0, 1));
        let step = TILE_M / TILE_N as f64;
        for (k, p) in v.iter().enumerate().step_by(97) {
            let (i, j) = (k % (TILE_N + 1), k / (TILE_N + 1));
            let (x, z) = (i as f64 * step, TILE_M + j as f64 * step);
            assert!(p.pos[1] as f64 >= coarse_plane(1, x, z) + 0.0004, "vertex {k} below the coarse ground");
        }
    }

    #[test]
    fn tiles_are_a_pure_function_of_the_seed() {
        let a = tile_vertices(3, (-2, 5));
        let b = tile_vertices(3, (-2, 5));
        assert!(a.iter().zip(&b).all(|(x, y)| x.pos == y.pos && x.nrm == y.nrm));
    }
}

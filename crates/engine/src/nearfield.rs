//! Near-field ground (R2): 2 m tiles at 1 cm around the player carry the micro-relief the wash
//! dressing implies (ripples, packed clasts, pavement), with an albedo per vertex and each clast's
//! outline carried as a distance field, so it is drawn sharper than the 5 mm vertex spacing. They sit a
//! few millimetres above the 0.5 m ground mesh, so rays meet them first, and further out the coarse
//! ground carries on.
//!
//! Tiles are a pure function of the seed (I1). When a tile is needed is fixed by the frame
//! counter, not by how fast the worker thread is: a tile asked for at frame f goes in on the first
//! upload frame of its level from f + DELAY_FRAMES on, in request order, and the frame waits for
//! the worker if it is late. So live play and replay draw the same tiles on the same frames.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crossbeam_channel::{Receiver, Sender, unbounded};
use glam::DVec3;
use linger_planet::micro::Micro;
use linger_planet::wash::Surface;

use crate::gfx::mesh::Vertex;
use crate::worldgen;

pub const TILE_M: f64 = 2.0;

/// One ring of tiles: quads per tile side, the distance it reaches, how many slots it has, and
/// its upload rate: up to `per_frame` tiles on every `every`-th frame.
#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub n: usize,
    pub radius: f64,
    pub slots: usize,
    pub per_frame: usize,
    pub every: u64,
}

impl Level {
    pub const fn verts(&self) -> usize {
        (self.n + 1) * (self.n + 1)
    }
}

/// Fine: 5 mm quads (a 2 cm pebble spans four, enough for an outline and facets) out to 6 m.
/// Mid: 2 cm out to 16 m, where a 2 cm stone is about a pixel and a half at 1440p. Far: 8 cm out
/// to 40 m, point samples of the same stones, so the ground keeps its speckle and patchiness until
/// they are smaller than a pixel or two; past it the coarse mesh's mean colour matches. A key's
/// finest ready tile is the one drawn.
pub const LEVELS: [Level; 3] = [
    Level { n: 400, radius: 6.0, slots: 64, per_frame: 1, every: 4 },
    Level { n: 100, radius: 16.0, slots: 300, per_frame: 1, every: 2 },
    Level { n: 25, radius: 40.0, slots: 1500, per_frame: 4, every: 1 },
];
// Upload rates: walking at 1.4 m/s needs about 4 fine, 11 mid and 28 far tiles a second; the rates
// above give 15, 30 and 240, and stay below what the workers can build, so a frame never waits on
// them (B1). Faster rates made frames wait up to 100 ms after a jump; the coarser levels and the
// 0.5 m ground cover the gap while a jumped-to view refills.
/// Tiles are dropped only once they are this much further away (no flicker at the edge).
const HYSTERESIS_M: f64 = 1.5;
const DELAY_FRAMES: u64 = 20;
/// Height of the fine surface above the coarse triangles, so the coarse mesh never shows through.
const LIFT_M: f64 = 0.004;
/// Prevailing sand-moving wind, toward the east-north-east (from 250°, see wind::regional).
const PREVAILING_TOWARD: [f64; 2] = [0.939_692_620_785_908_4, -0.342_020_143_325_668_7];

pub type Key = (i32, i32);

enum State {
    /// Asked for; due by frame `due`. `seq` is the order it was asked in, which is the order the
    /// workers build in, so uploads follow it and never wait on a tile queued behind others.
    Pending {
        due: u64,
        seq: u64,
    },
    Ready {
        slot: usize,
    },
}

pub struct NearField {
    level: Level,
    tiles: BTreeMap<Key, State>,
    free: BTreeSet<usize>,
    done: HashMap<Key, Vec<Vertex>>,
    job_tx: Sender<Key>,
    res_rx: Receiver<(Key, Vec<Vertex>)>,
    /// Uploads waiting for the renderer this frame: (slot, vertices).
    pub uploads: Vec<(usize, Vec<Vertex>)>,
    /// Requests made so far.
    asked: u64,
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
/// A clast's lithology and its own linear albedo. Each stone differs: the palettes follow the
/// colour clusters of the pavement and bar-gravel photos in docs/references/desert-wash.md
/// (mostly near-neutral dark varnish on pavement; pink, tan, grey and a little white on bars),
/// set to typical measured reflectances, and every stone gets its own lightness and tint.
fn clast_kind(surface: Surface, id: u64) -> (u32, [f32; 3]) {
    // The lithology's material id is kept for S2 (footsteps, roughness) once it reads the tiles.
    use worldgen::{MAT_BASALT, MAT_CALICHE, MAT_SANDSTONE, MAT_VARNISHED};
    // Read off o41 (docs/references): mostly dark grey varnished stones, a few lighter greys and
    // only a scatter of brown and pink.
    const PAVEMENT: &[(f64, u32, [f32; 3])] = &[
        (0.50, MAT_VARNISHED, [0.05, 0.048, 0.047]),
        (0.25, MAT_BASALT, [0.11, 0.11, 0.115]),
        (0.12, MAT_BASALT, [0.17, 0.17, 0.17]),
        (0.05, MAT_VARNISHED, [0.13, 0.11, 0.095]),
        (0.04, MAT_SANDSTONE, [0.28, 0.27, 0.25]),
        (0.04, MAT_SANDSTONE, [0.20, 0.15, 0.13]),
    ];
    const BARS: &[(f64, u32, [f32; 3])] = &[
        (0.30, MAT_SANDSTONE, [0.28, 0.20, 0.16]),
        (0.25, MAT_SANDSTONE, [0.36, 0.28, 0.20]),
        (0.20, MAT_BASALT, [0.18, 0.17, 0.16]),
        (0.15, MAT_BASALT, [0.07, 0.07, 0.075]),
        (0.10, MAT_CALICHE, [0.55, 0.52, 0.47]),
    ];
    // Grit under a centimetre is mostly sand-coloured granules (quartz, feldspar, caliche bits),
    // not dark varnished stones: o41's matrix is pale and grainy, not peppered black.
    const GRIT: &[(f64, u32, [f32; 3])] = &[
        (0.45, MAT_SANDSTONE, [0.42, 0.37, 0.30]),
        (0.20, MAT_CALICHE, [0.55, 0.52, 0.47]),
        (0.20, MAT_BASALT, [0.20, 0.19, 0.18]),
        (0.15, MAT_VARNISHED, [0.08, 0.075, 0.07]),
    ];
    let table = if id & 2 != 0 {
        GRIT
    } else if surface == Surface::Pavement {
        PAVEMENT
    } else {
        BARS
    };
    let unit = |k: u64| linger_planet::det::unit(linger_planet::det::mix(id ^ k));
    let u = unit(0x4c49);
    let mut acc = 0.0;
    let mut pick = table[table.len() - 1];
    for e in table {
        acc += e.0;
        if u < acc {
            pick = *e;
            break;
        }
    }
    // Lightness 0.75x to 1.15x, and a small shift between warm and cool.
    let l = (0.75 + 0.4 * unit(0x4c4a)) as f32;
    let t = ((unit(0x4c4b) - 0.5) * 0.12) as f32;
    let c = pick.2;
    (pick.1, [(c[0] * l * (1.0 + t)).min(0.9), (c[1] * l).min(0.9), (c[2] * l * (1.0 - t)).min(0.9)])
}

/// Sand and silt seen at 5 mm are grains of different minerals: each vertex gets its own
/// lightness (mean 1), and a few are dark lithic or magnetite grains.
fn grain_albedo(seed: u64, m: u32, x: f64, z: f64) -> [f32; 3] {
    let h = linger_planet::det::hash(seed, 0x4752_4e53, (x * 400.0).round() as i64, (z * 400.0).round() as i64, 0, 0);
    let u = linger_planet::det::unit(h);
    // Up close the matrix is sand and granules of mixed rock, not an even paste: o41's silt shows
    // a fifth dark lithic grains and a wide spread of lightness between the rest.
    let v = linger_planet::det::unit(linger_planet::det::mix(h ^ 1));
    let l = if u < 0.08 { 0.45 + 0.3 * v } else { 0.7 + 0.6 * v } as f32;
    // Silt is not an even paste at the 5 to 20 cm scale either: damp-darkened and wind-sorted
    // patches, a little redder or greyer (o41, o42). Mean 1, so aggregate_albedo still holds.
    let p = linger_planet::det::fbm3(seed, 0x4752_4e54, [x * 12.0, z * 12.0, 0.0], 1.0, 3);
    let q = linger_planet::det::value3(seed, 0x4752_4e55, [x * 6.0, z * 6.0, 0.0]);
    let l = l * (1.0 + 0.18 * p) as f32;
    let t = (0.06 * q) as f32;
    let c = worldgen::MATERIALS[m as usize].1;
    [(c[0] * l * (1.0 + t)).min(0.9), (c[1] * l).min(0.9), (c[2] * l * (1.0 - t)).min(0.9)]
}

/// A stone's face is not one flat colour: weathering rind, mineral grains and varnish film
/// mottle it at millimetre to centimetre scale (o41: pitted, streaked faces). Mean 1 over a stone.
fn stone_texture(seed: u64, id: u64, c: [f32; 3], x: f64, z: f64) -> [f32; 3] {
    let k = linger_planet::det::mix(id ^ 0x5354_4f4e);
    let off = (linger_planet::det::unit(k) * 97.0, linger_planet::det::unit(linger_planet::det::mix(k)) * 97.0);
    let blot = linger_planet::det::fbm3(seed, 0x5354_4f4e, [x * 60.0 + off.0, z * 60.0 + off.1, 0.0], 1.0, 3);
    let h = linger_planet::det::hash(seed, 0x5354_4f4f, (x * 400.0).round() as i64, (z * 400.0).round() as i64, 0, 0);
    let speck = linger_planet::det::unit(h) - 0.5;
    let l = (1.0 + 0.3 * blot + 0.25 * speck) as f32;
    c.map(|v| (v * l).clamp(0.0, 0.9))
}

/// A linear albedo packed into a vertex's otherwise unused w (negative marks it; the shader's
/// vertex_albedo decodes it). Square-root coded, 8 bits a channel, for precision in the darks.
pub(crate) fn pack_albedo(c: [f32; 3]) -> f32 {
    let q = |v: f32| (v.max(0.0).sqrt() * 255.0).round().min(255.0) as u32;
    -((q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16) as f32 + 1.0)
}

/// The vertices of tile (tx, tz), relative to its corner (tx·4 m, 0, tz·4 m).
pub fn tile_vertices(seed: u64, key: Key, n_quads: usize) -> Vec<Vertex> {
    let w = worldgen::world(seed);
    let micro = Micro { seed, toward: PREVAILING_TOWARD, max_grain_m: w.wash.flow.max_grain_m };
    let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
    let step = TILE_M / n_quads as f64;
    let n = n_quads + 1;
    // One extra ring of heights for normals at the edges.
    let m = n + 2;
    let mut h = vec![0.0f64; m * m];
    let mut col = vec![1.0f32; n * n];
    let mut edge = vec![1.0f32; n * n];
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
                edge[(j - 1) * n + (i - 1)] = s.edge.clamp(-0.05, 0.05) as f32;
                col[(j - 1) * n + (i - 1)] = if s.clast {
                    pack_albedo(stone_texture(seed, s.clast_id, clast_kind(surface, s.clast_id).1, x, z))
                } else {
                    let m = match surface {
                        // Between pavement stones lies the silt they sheltered; between bar clasts, sand.
                        // (aggregate_albedo uses the same choice.)
                        Surface::Pavement => worldgen::MAT_SILT,
                        Surface::BarGravel => worldgen::MAT_SAND,
                        _ => worldgen::ground_material(seed, si),
                    };
                    pack_albedo(grain_albedo(seed, m, x, z))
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
                pos: [(i as f64 * step) as f32, h[b * m + a] as f32, (j as f64 * step) as f32, col[j * n + i]],
                // w: signed distance to a clast outline (the tile instance is drawn in edge mode).
                nrm: [(dx / len) as f32, (1.0 / len) as f32, (dz / len) as f32, edge[j * n + i]],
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
                // A 10 m square, so the patchy stone cover averages out.
                let (x, z) = (i as f64 * 0.05 + 1000.0, j as f64 * 0.05 + 1000.0);
                let s = micro.sample(surface, x, z);
                let c =
                    if s.clast { clast_kind(surface, s.clast_id).1 } else { worldgen::MATERIALS[matrix as usize].1 };
                for k in 0..3 {
                    acc[k] += c[k] as f64;
                }
            }
        }
        // Stones shade the silt and each other, which a flat triangle can't: the tiles reflect
        // about 13% less than their mean albedo. Measured 2026-12-13 on seed 1 pavement at 10:00
        // (radiance 7 to 16 m against 18 to 30 m in one view); assumed for every sun height.
        acc.map(|a| (a / (n * n) as f64 * MICRO_SHADOW) as f32)
    };
    [
        (worldgen::MAT_PAVEMENT, mean(Surface::Pavement, worldgen::MAT_SILT)),
        (worldgen::MAT_GRAVEL, mean(Surface::BarGravel, worldgen::MAT_SAND)),
    ]
}

/// Effective reflectance of tile ground relative to its mean albedo (see aggregate_albedo).
const MICRO_SHADOW: f64 = 0.87;

/// The index pattern every tile shares (indices are relative to the tile's first vertex).
pub fn tile_indices(n_quads: usize) -> Vec<u32> {
    let n = (n_quads + 1) as u32;
    let mut v = Vec::with_capacity(n_quads * n_quads * 6);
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
    pub fn new(seed: u64, level: Level) -> NearField {
        let (job_tx, job_rx) = unbounded::<Key>();
        let (res_tx, res_rx) = unbounded();
        // The fine level's tiles take the longest to build; it gets more workers so a jump or the
        // first frames don't wait on them (B1).
        let workers = if level.verts() > 100_000 { 12 } else { 3 };
        for k in 0..workers {
            let (rx, tx) = (job_rx.clone(), res_tx.clone());
            std::thread::Builder::new()
                .name(format!("nearfield-{}-{k}", level.n))
                .spawn(move || {
                    while let Ok(key) = rx.recv() {
                        if tx.send((key, tile_vertices(seed, key, level.n))).is_err() {
                            break;
                        }
                    }
                })
                .expect("near-field worker");
        }
        NearField {
            level,
            tiles: BTreeMap::new(),
            free: (0..level.slots).collect(),
            done: HashMap::new(),
            job_tx,
            res_rx,
            uploads: Vec::new(),
            asked: 0,
        }
    }

    /// Decide the tile set for this frame and queue at most one upload. Deterministic in `frame`
    /// and `player` alone.
    pub fn update(&mut self, frame: u64, player: DVec3) {
        let radius = self.level.radius;
        let r = radius + TILE_M;
        let (cx0, cx1) = (((player.x - r) / TILE_M).floor() as i32, ((player.x + r) / TILE_M).floor() as i32);
        let (cz0, cz1) = (((player.z - r) / TILE_M).floor() as i32, ((player.z + r) / TILE_M).floor() as i32);
        // Drop far tiles.
        let drop: Vec<Key> =
            self.tiles.keys().copied().filter(|k| tile_distance(*k, player) > radius + HYSTERESIS_M).collect();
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
                if d <= radius && !self.tiles.contains_key(&k) {
                    want.push((d, k));
                }
            }
        }
        want.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let pending = self.tiles.values().filter(|s| matches!(s, State::Pending { .. })).count();
        let capacity = self.level.slots.saturating_sub(self.tiles.len().max(pending));
        for (_, k) in want.into_iter().take(capacity) {
            let _ = self.job_tx.send(k);
            self.tiles.insert(k, State::Pending { due: frame + DELAY_FRAMES, seq: self.asked });
            self.asked += 1;
        }
        // Tiles go in earliest due first, in request order, once due or done, up to a fixed vertex
        // budget per frame (one fine tile, or many small ones).
        while let Ok((k, v)) = self.res_rx.try_recv() {
            self.done.insert(k, v);
        }
        let per_frame = if frame.is_multiple_of(self.level.every) { self.level.per_frame } else { 0 };
        for _ in 0..per_frame {
            let next = self
                .tiles
                .iter()
                .filter_map(|(k, s)| if let State::Pending { due, seq } = s { Some((*due, *seq, *k)) } else { None })
                .min();
            let Some((due, _, k)) = next else { break };
            if due > frame {
                break;
            }
            let Some(&slot) = self.free.iter().next() else { break };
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

    /// Ready tiles as (key, slot, corner position).
    pub fn ready(&self) -> impl Iterator<Item = (Key, usize, DVec3)> + '_ {
        self.tiles.iter().filter_map(|(k, s)| match s {
            State::Ready { slot } => Some((*k, *slot, DVec3::new(k.0 as f64 * TILE_M, 0.0, k.1 as f64 * TILE_M))),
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
        let n = LEVELS[0].n;
        let v = tile_vertices(1, (0, 1), n);
        let step = TILE_M / n as f64;
        for (k, p) in v.iter().enumerate().step_by(97) {
            let (i, j) = (k % (n + 1), k / (n + 1));
            let (x, z) = (i as f64 * step, TILE_M + j as f64 * step);
            assert!(p.pos[1] as f64 >= coarse_plane(1, x, z) + 0.0004, "vertex {k} below the coarse ground");
        }
    }

    #[test]
    fn tiles_are_a_pure_function_of_the_seed() {
        let a = tile_vertices(3, (-2, 5), LEVELS[1].n);
        let b = tile_vertices(3, (-2, 5), LEVELS[1].n);
        assert!(a.iter().zip(&b).all(|(x, y)| x.pos == y.pos && x.nrm == y.nrm));
    }
}

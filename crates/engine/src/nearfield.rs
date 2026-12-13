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
    /// Worker threads that build its tiles.
    pub workers: usize,
}

impl Level {
    pub const fn verts(&self) -> usize {
        (self.n + 1) * (self.n + 1)
    }
}

/// Each level's vertex spacing is about a pixel at its outer radius at 1440p, so a coarser level
/// never shows less than the screen can (R3; PG1: a soft ring past 6 m when mid was 2 cm there).
/// Fine: 5 mm quads (a 2 cm pebble spans four, enough for an outline and facets) out to 6 m.
/// Then 1 cm to 12 m, 2 cm to 20 m and 4 cm to 40 m, each the fine surface averaged over its
/// footprint; past 40 m the coarse mesh's mean colour matches. A key's finest ready tile is drawn,
/// fading into the next coarser one near its radius.
pub const LEVELS: [Level; 4] = [
    Level { n: 400, radius: 6.0, slots: 64, per_frame: 1, every: 4, workers: 8 },
    Level { n: 200, radius: 12.0, slots: 200, per_frame: 1, every: 2, workers: 9 },
    Level { n: 100, radius: 20.0, slots: 450, per_frame: 2, every: 2, workers: 5 },
    Level { n: 50, radius: 40.0, slots: 1600, per_frame: 4, every: 1, workers: 6 },
];
// Upload rates: walking at 1.4 m/s needs about 4, 8, 14 and 28 tiles a second from fine to far;
// the rates above give 15, 30, 60 and 240. A tile takes about 175, 175, 50 and 15 ms to build on
// one core (2026-12-13), so a refill after a jump keeps 2.7, 5.2, 3.0 and 3.4 cores busy; each
// level gets workers with about half again that in hand, so a frame never waits on them (B1).
// Faster rates made frames wait up to 100 ms after a jump; the coarser levels and the
// 0.5 m ground cover the gap while a jumped-to view refills.
/// Tiles are dropped only once they are this much further away (no flicker at the edge).
const HYSTERESIS_M: f64 = 1.5;
const DELAY_FRAMES: u64 = 20;
/// Height samples a frame may spend patching small ground changes into drawn tiles (patch).
const PATCH_BUDGET: usize = 8_000;
/// Height of the fine surface above the coarse triangles, so the coarse mesh never shows through.
const LIFT_M: f64 = 0.004;
/// Prevailing sand-moving wind, toward the east-north-east (from 250°, see wind::regional).
const PREVAILING_TOWARD: [f64; 2] = [0.939_692_620_785_908_4, -0.342_020_143_325_668_7];

pub type Key = (i32, i32);

enum State {
    /// Asked for; due by frame `due`. `seq` is the order it was asked in, which is the order the
    /// workers build in, so uploads follow it and never wait on a tile queued behind others.
    Pending { due: u64, seq: u64, build: u64 },
    Ready {
        slot: usize,
        /// Frame it went in, for its fade-in.
        since: u64,
        /// A rebuild asked for because the ground under it changed (G1): (due, seq, build). It goes
        /// into the same slot when due; the old one is drawn until then.
        redo: Option<(u64, u64, u64)>,
    },
}

pub struct NearField {
    level: Level,
    tiles: BTreeMap<Key, State>,
    free: BTreeSet<usize>,
    /// Built tiles by key, with the request generation they were built for.
    done: HashMap<Key, (u64, Vec<Vertex>)>,
    job_tx: Sender<(Key, u64, GroundView)>,
    res_rx: Receiver<(Key, u64, Vec<Vertex>)>,
    /// The layered ground's disturbed cells, as of the last change (G1).
    view: GroundView,
    /// Uploads waiting for the renderer this frame: (slot, vertices).
    pub uploads: Vec<(usize, Vec<Vertex>)>,
    /// Small changes patched into drawn tiles this frame: (slot, vertex rect [i0, i1, j0, j1] of
    /// the tile's grid, its vertices row by row).
    pub patches: Vec<(usize, [usize; 4], Vec<Vertex>)>,
    /// Requests made so far.
    asked: u64,
}

/// Height of the coarse ground mesh (the planar triangles mesh::ground builds) at a point.
pub(crate) fn coarse_plane(seed: u64, x: f64, z: f64) -> f64 {
    if let Some(r) = worldgen::region(seed) {
        // The region's near ring lies 15 cm under the ground (mesh::region_grid).
        return r.height(x, z) - 0.15;
    }
    let w = worldgen::world(seed);
    tri(w, &w.coarse, x, z)
}

/// Height of the generated ground the near field draws at (x, z): the fan between samples as
/// the coarse mesh's triangles, and in the channel the cut itself, evaluated here (W2's carve),
/// so a bank steeper than the 0.5 m samples can hold keeps its straight edge instead of a
/// sawtooth of facets. The coarse mesh lies under it (coarse_heights).
pub(crate) fn base_height(seed: u64, x: f64, z: f64) -> f64 {
    if let Some(r) = worldgen::region(seed) {
        return r.height(x, z);
    }
    let w = worldgen::world(seed);
    let fan = tri(w, &w.patch.heights, x, z);
    let g = &w.ground;
    let m = g.n - 1;
    let half = g.half_extent();
    let qi = (((x + half) / g.spacing).floor().max(0.0) as usize).min(m - 1);
    let qj = (((z + half) / g.spacing).floor().max(0.0) as usize).min(m - 1);
    if !w.cut_quads[qj * m + qi] {
        return fan;
    }
    fan.min(w.wash.carve.at(x, z, fan).h)
}

/// The coarse mesh's vertex heights: the dressed samples, each lowered under the cut the near
/// field draws in the quads around it (sampled 5 x 5 a quad, 2 cm spare for what the samples
/// miss), so the mesh never shows through the fine ground (the planar triangle under three low
/// corners lies under the surface above them).
pub(crate) fn coarse_heights(w: &worldgen::World) -> Vec<f64> {
    let g = &w.ground;
    let (n, m) = (g.n, g.n - 1);
    let half = g.half_extent();
    // The whole mesh sits 5 cm under the samples, so a footprint (3 cm at most, G5) never needs
    // it lowered: lowering rebuilds its BLAS. Past 40 m, where it shows, 5 cm is under 2 pixels.
    let mut out: Vec<f64> = g.heights.iter().map(|h| h - 0.05).collect();
    for qj in 0..m {
        for qi in 0..m {
            if !w.cut_quads[qj * m + qi] {
                continue;
            }
            let mut lo = f64::INFINITY;
            for b in 0..=4 {
                for a in 0..=4 {
                    let x = -half + (qi as f64 + a as f64 / 4.0) * g.spacing;
                    let z = -half + (qj as f64 + b as f64 / 4.0) * g.spacing;
                    let fan = tri(w, &w.patch.heights, x, z);
                    lo = lo.min(fan.min(w.wash.carve.at(x, z, fan).h));
                }
            }
            for (a, b) in [(qi, qj), (qi + 1, qj), (qi, qj + 1), (qi + 1, qj + 1)] {
                let v = &mut out[b * n + a];
                *v = v.min(lo - 0.02);
            }
        }
    }
    out
}

/// Planar-triangle interpolation of heights `hs` on the ground grid, split as the coarse mesh is.
fn tri(w: &worldgen::World, hs: &[f64], x: f64, z: f64) -> f64 {
    let g = &w.ground;
    let n = g.n as i64;
    let half = g.half_extent();
    let fx = ((x + half) / g.spacing).clamp(0.0, (n - 1) as f64 - 1e-9);
    let fz = ((z + half) / g.spacing).clamp(0.0, (n - 1) as f64 - 1e-9);
    let (i, j) = (fx.floor() as i64, fz.floor() as i64);
    let (u, v) = (fx - i as f64, fz - j as f64);
    let at = |a: i64, b: i64| (b.clamp(0, n - 1) * n + a.clamp(0, n - 1)) as usize;
    let d = |a, b| g.heights[at(a, b)];
    let split = split_ad(d(i, j), d(i + 1, j), d(i, j + 1), d(i + 1, j + 1));
    let h = |a, b| hs[at(a, b)];
    let (ha, hb, hc, hd) = (h(i, j), h(i + 1, j), h(i, j + 1), h(i + 1, j + 1));
    if split {
        if u >= v { ha + (hb - ha) * u + (hd - hb) * v } else { ha + (hc - ha) * v + (hd - hc) * u }
    } else if u + v <= 1.0 {
        ha + (hb - ha) * u + (hc - ha) * v
    } else {
        hd + (hc - hd) * (1.0 - u) + (hb - hd) * (1.0 - v)
    }
}

/// Which diagonal the coarse mesh splits a quad along (corners a, b = a + x, c = a + z, d): the
/// one whose ends are nearer in height, so the edge lies along the slope's contour. A fixed
/// diagonal cut a bank running across it into a sawtooth of facets.
pub(crate) fn split_ad(ha: f64, hb: f64, hc: f64, hd: f64) -> bool {
    (ha - hd).abs() < (hb - hc).abs()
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
    // Young fan surface: unvarnished stones of every lithology the catchment sheds, tan, grey,
    // white, rust and a few dark (f02, f03, f04 in docs/references/desert-floor.md).
    const YOUNG: &[(f64, u32, [f32; 3])] = &[
        (0.24, MAT_SANDSTONE, [0.36, 0.30, 0.24]),
        (0.20, MAT_BASALT, [0.21, 0.20, 0.19]),
        (0.14, MAT_CALICHE, [0.56, 0.53, 0.48]),
        (0.12, MAT_SANDSTONE, [0.34, 0.22, 0.16]),
        (0.12, MAT_BASALT, [0.10, 0.10, 0.10]),
        (0.18, MAT_VARNISHED, [0.15, 0.13, 0.11]),
    ];
    let table = if id & 2 != 0 {
        GRIT
    } else if id & 4 != 0 && surface == Surface::Pavement {
        YOUNG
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

/// Depth (m) of a bank face below the fan surface at (x, z), interpolated: it picks the stratum
/// a cut exposes. The nearest dressing sample's depth stepped every 0.5 m, so the strata drew a
/// sawtooth down the face instead of level bands.
pub fn bank_depth(seed: u64, x: f64, z: f64) -> f64 {
    (worldgen::world(seed).patch.height(x, z) - base_height(seed, x, z)).max(0.0)
}

/// `base_height` over one tile and a margin. Where the cut runs, it is sampled on a 5 cm lattice
/// aligned to the origin (so neighbouring tiles agree) and interpolated: the cut is smooth at that
/// scale (under 4 mm off at a bank's lip), and evaluating it at each of a fine tile's 160 000
/// vertices, several times over, stalled frames by hundreds of milliseconds while walking (B1).
/// Elsewhere it is the triangles, exactly.
struct BaseGrid {
    seed: u64,
    i0: i64,
    j0: i64,
    /// Lattice columns and rows (0: no cut near, the triangles exactly).
    nx: usize,
    nz: usize,
    h: Vec<f64>,
}

impl BaseGrid {
    const STEP: f64 = 0.05;

    /// For tile `key`, sampled over [x0, x1] x [z0, z1] and a margin: the whole tile, or only the
    /// rect a patch rewrites. Whether to interpolate is decided by the whole tile and the lattice is
    /// fixed, so a patch gives exactly the values a rebuild would.
    fn new(seed: u64, key: Key, (x0, z0): (f64, f64), (x1, z1): (f64, f64)) -> BaseGrid {
        let (tx, tz) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
        if worldgen::region(seed).is_some() {
            return BaseGrid { seed, i0: 0, j0: 0, nx: 0, nz: 0, h: Vec::new() };
        }
        let w = worldgen::world(seed);
        let g = &w.ground;
        let (m, half) = (g.n - 1, g.half_extent());
        let pad = 0.6;
        let q = |v: f64| (((v + half) / g.spacing).floor().max(0.0) as usize).min(m - 1);
        let cut = (q(tz - pad)..=q(tz + TILE_M + pad))
            .any(|j| (q(tx - pad)..=q(tx + TILE_M + pad)).any(|i| w.cut_quads[j * m + i]));
        let i0 = ((x0 - pad) / Self::STEP).floor() as i64;
        let j0 = ((z0 - pad) / Self::STEP).floor() as i64;
        if !cut {
            return BaseGrid { seed, i0, j0, nx: 0, nz: 0, h: Vec::new() };
        }
        let nx = ((x1 + pad) / Self::STEP).ceil() as i64 - i0 + 2;
        let nz = ((z1 + pad) / Self::STEP).ceil() as i64 - j0 + 2;
        let (nx, nz) = (nx as usize, nz as usize);
        let mut h = Vec::with_capacity(nx * nz);
        for j in 0..nz {
            for i in 0..nx {
                h.push(base_height(seed, (i0 + i as i64) as f64 * Self::STEP, (j0 + j as i64) as f64 * Self::STEP));
            }
        }
        BaseGrid { seed, i0, j0, nx, nz, h }
    }

    fn at(&self, x: f64, z: f64) -> f64 {
        if self.nx == 0 {
            return base_height(self.seed, x, z);
        }
        let fx = x / Self::STEP - self.i0 as f64;
        let fz = z / Self::STEP - self.j0 as f64;
        let (i, j) = (fx.floor(), fz.floor());
        if i < 0.0 || j < 0.0 || i as usize + 1 >= self.nx || j as usize + 1 >= self.nz {
            return base_height(self.seed, x, z);
        }
        let (u, v) = (fx - i, fz - j);
        let (k, n) = (j as usize * self.nx + i as usize, self.nx);
        let (a, b, c, d) = (self.h[k], self.h[k + 1], self.h[k + n], self.h[k + n + 1]);
        (a + (b - a) * u) * (1.0 - v) + (c + (d - c) * u) * v
    }
}

/// A linear albedo packed into a vertex's otherwise unused w (negative marks it; the shader's
/// vertex_albedo decodes it). Square-root coded, 8 bits a channel, for precision in the darks.
pub(crate) fn pack_albedo(c: [f32; 3]) -> f32 {
    let q = |v: f32| (v.max(0.0).sqrt() * 255.0).round().min(255.0) as u32;
    -((q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16) as f32 + 1.0)
}

/// Which surface the dressing puts at (x, z), and its dressing sample: the nearest sample, from a
/// slightly wandering point so the boundaries between sand, gravel and pavement don't follow the
/// 0.5 m grid. The tiles and the layered ground (G1) both use it.
pub fn surface_at(seed: u64, x: f64, z: f64) -> (Surface, usize) {
    surface_at_by(seed, x, z, &|x, z| base_height(seed, x, z))
}

fn surface_at_by(seed: u64, x: f64, z: f64, base_height: &dyn Fn(f64, f64) -> f64) -> (Surface, usize) {
    let w = worldgen::world(seed);
    let wx = linger_planet::det::value3(seed, 0x4e46_5758, [x * 1.7, z * 1.7, 0.0]) * 0.3;
    let wz = linger_planet::det::value3(seed, 0x4e46_575a, [x * 1.7, z * 1.7, 0.0]) * 0.3;
    let si = worldgen::surface_index(seed, x + wx, z + wz);
    let mut surface = w.wash.surface[si];
    // A lag of flat-lying stones can't stay on a face steeper than about 30°: there the bank's
    // silt shows (PG1 note 1: pavement wrapping over the bank edge). The dressing samples are
    // 0.5 m apart, so a crest sample's surface otherwise runs down the face below it.
    // The other way, strata show only where the face is steep enough to stay fresh: a gentle
    // inner bank (a slip-off slope, metres wide) is mantled in gravel and sand from above and from
    // the bed (post-PG2: a pale caliche band with sawtooth edges where the sample grid said
    // "bank"). Deciding both by the slope of the drawn cut puts the boundary on a smooth contour,
    // with a little noise for a ragged lip.
    if matches!(surface, Surface::Pavement | Surface::BarGravel | Surface::Bank) {
        let gx = base_height(x + 0.25, z) - base_height(x - 0.25, z);
        let gz = base_height(x, z + 0.25) - base_height(x, z - 0.25);
        // Rise over 0.5 m: 0.3 m is a slope of 0.6, about 31°.
        let lip = 0.3 + 0.015 * linger_planet::det::value3(seed, 0x4c49_5050, [x * 3.0, z * 3.0, 0.0]);
        let steep = gx * gx + gz * gz > lip * lip;
        if steep && surface != Surface::Bank {
            surface = Surface::Bank;
        } else if !steep && surface == Surface::Bank {
            surface = Surface::Pavement;
        }
    }
    (surface, si)
}

/// The disturbed cells of the layered ground (G1) as the tiles see them: surface height and top
/// material. Shared with the tile workers; a new one goes out whenever the ground changes.
pub type GroundView = std::sync::Arc<BTreeMap<(i32, i32), GroundCell>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundCell {
    /// Its surface above the generated ground there (m; negative in a dig or a footprint). Carried
    /// so a tile need not work out the generated height again: in a region that is band C, and
    /// tiles over stone sockets and footprints asked it four times a vertex (PG-G profile,
    /// 2026-12-13).
    pub rise: f32,
    pub mat: crate::ground::Mat,
    pub moisture: f32,
}

/// Linear albedo of disturbed ground: its material's grains, darker when damp (water fills the
/// pores and light is trapped; wet sand reflects about half as much as dry).
fn disturbed_albedo(seed: u64, g: &GroundCell, x: f64, z: f64) -> [f32; 3] {
    use crate::ground::Mat;
    let m = match g.mat {
        Mat::Sand | Mat::Sheetflood => worldgen::MAT_SAND,
        Mat::Gravel => worldgen::MAT_GRAVEL,
        Mat::Pavement | Mat::Silt => worldgen::MAT_SILT,
        Mat::Caliche => worldgen::MAT_CALICHE,
        Mat::DebrisFlow | Mat::Colluvium => worldgen::MAT_DEBRIS_FLOW,
        Mat::Rock => worldgen::MAT_GREY,
    };
    let wet = 1.0 - 0.5 * (g.moisture / 0.1).clamp(0.0, 1.0);
    grain_albedo(seed, m, x, z).map(|v| v * wet)
}

/// Where the ground was disturbed (dug, thrown, slumped or worked by water): how far its surface
/// stands from the generated one (m), its colour, and how much of the point it covers (0 to 1).
/// All three are blended between the cell centres, so a patch fades into the dressed ground
/// around it over one cell instead of stepping at a cell's edge, and an untouched corner keeps
/// its own relief and colour (the caller mixes them in by 1 − cover). None where no disturbed
/// cell is near.
fn edited(view: &GroundView, seed: u64, x: f64, z: f64) -> Option<(f64, [f32; 3], f64)> {
    use crate::ground::CELL;
    if view.is_empty() {
        return None;
    }
    let (fx, fz) = (x / CELL - 0.5, z / CELL - 0.5);
    let (i, j) = (fx.floor() as i32, fz.floor() as i32);
    let (u, v) = (fx - i as f64, fz - j as f64);
    let corners = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)];
    let wts = [(1.0 - u) * (1.0 - v), u * (1.0 - v), (1.0 - u) * v, u * v];
    let (mut offset, mut cover, mut c) = (0.0, 0.0, [0.0f32; 3]);
    for (k, cell) in corners.iter().enumerate() {
        if let Some(g) = view.get(cell) {
            offset += wts[k] * g.rise as f64;
            cover += wts[k];
            let a = disturbed_albedo(seed, g, x, z);
            for q in 0..3 {
                c[q] += wts[k] as f32 * a[q];
            }
        }
    }
    if cover <= 0.0 {
        return None;
    }
    Some((offset, c.map(|v| v / cover as f32), cover))
}

/// The vertices of tile (tx, tz), relative to its corner (tx·4 m, 0, tz·4 m).
pub fn tile_vertices(seed: u64, key: Key, n_quads: usize, view: &GroundView) -> Vec<Vertex> {
    tile_vertices_rect(seed, key, n_quads, view, [0, n_quads, 0, n_quads])
}

/// Samples a side for a vertex's box filter at `n_quads` a tile. The far level's 4 cm boxes take
/// 3 x 3: with the young fan's pale pebbles among dark ones, 2 x 2 left an error of 0.63 of the
/// filtered ground's spread (R3).
fn box_samples(n_quads: usize) -> usize {
    match n_quads {
        400.. => 1,
        100.. => 2,
        _ => 3,
    }
}

/// The vertices of a rectangle of tile `key`'s grid, columns r[0]..=r[1] and rows r[2]..=r[3],
/// row by row: the same values tile_vertices gives there (every vertex depends only on the ground
/// around it), so a small change can be patched into a drawn tile without rebuilding it.
pub fn tile_vertices_rect(seed: u64, key: Key, n_quads: usize, view: &GroundView, r: [usize; 4]) -> Vec<Vertex> {
    if let Some(rw) = worldgen::region(seed) {
        return region_tile(seed, rw, key, n_quads, view, r);
    }
    let w = worldgen::world(seed);
    let micro = Micro::new(seed, PREVAILING_TOWARD, &w.wash);
    let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
    let step = TILE_M / n_quads as f64;
    let (ri, rj) = (r[0], r[2]);
    let (nx, nz) = (r[1] - r[0] + 1, r[3] - r[2] + 1);
    // One extra ring of heights for normals at the edges.
    let (mx, mz) = (nx + 2, nz + 2);
    let mut h = vec![0.0f64; mx * mz];
    let mut col = vec![1.0f32; nx * nz];
    let mut edge = vec![1.0f32; nx * nz];
    // Coarser levels carry the fine surface averaged over each vertex's footprint (R3, B11): a box
    // of `sub` x `sub` samples. Point samples alias: 8 cm spacing on 8.5 cm ripples drew moiré, and
    // 2 cm spacing on 2 cm stones drew them flat and blotchy (PG1 notes 3 and 4).
    let sub = box_samples(n_quads);
    // The rect and its ring of normal samples.
    let lo = |o: f64, r: usize| o + (r as f64 - 1.0) * step;
    let hi = |o: f64, r: usize| o + (r as f64 + 1.0) * step;
    let grid = BaseGrid::new(seed, key, (lo(x0, r[0]), lo(z0, r[2])), (hi(x0, r[1]), hi(z0, r[3])));
    let base = |x: f64, z: f64| grid.at(x, z);
    let at = |x: f64, z: f64| -> (f64, [f32; 3], f32) {
        let (surface, si) = surface_at_by(seed, x, z, &base);
        let ed = edited(view, seed, x, z);
        if let Some((offset, c, 1.0)) = ed {
            return (offset, c, 0.05);
        }
        let s = micro.sample(surface, x, z);
        let w = worldgen::world(seed);
        let c = if s.clast {
            stone_texture(seed, s.clast_id, clast_kind(surface, s.clast_id).1, x, z)
        } else {
            // Between pavement stones lies the silt they sheltered, between young fan stones and
            // bar clasts, sand. (aggregate_albedo uses the same choice.)
            let g = |m: u32| grain_albedo(seed, m, x, z);
            match surface {
                Surface::Pavement => {
                    let (silt, sand, k) = (g(worldgen::MAT_SILT), g(worldgen::MAT_SAND), s.young as f32);
                    [0, 1, 2].map(|q| silt[q] * (1.0 - k) + sand[q] * k)
                }
                Surface::BarGravel => g(worldgen::MAT_SAND),
                Surface::Bank if w.wash.surface[si] != Surface::Bank => g(worldgen::MAT_SILT),
                Surface::Bank => g(worldgen::stratum_material(seed, (w.patch.height(x, z) - base(x, z)).max(0.0))),
                _ => g(worldgen::ground_material(seed, si)),
            }
        };
        match ed {
            // At a disturbed patch's rim: its surface and colour over the dressed ground's.
            Some((offset, dc, w)) => {
                let k = w as f32;
                let mixed = [0, 1, 2].map(|q| c[q] * (1.0 - k) + dc[q] * k);
                (offset + s.dh * (1.0 - w), mixed, (s.edge * (1.0 - w) + 0.05 * w).clamp(-0.05, 0.05) as f32)
            }
            None => (s.dh, c, s.edge.clamp(-0.05, 0.05) as f32),
        }
    };
    for j in 0..mz {
        for i in 0..mx {
            let (x, z) = (x0 + ((ri + i) as f64 - 1.0) * step, z0 + ((rj + j) as f64 - 1.0) * step);
            let inner = (1..=nx).contains(&i) && (1..=nz).contains(&j);
            let (dh, c, e) = if sub == 1 {
                at(x, z)
            } else {
                let (mut dh, mut c) = (0.0, [0.0f32; 3]);
                for b in 0..sub {
                    for a in 0..sub {
                        let o = |k: usize| ((k as f64 + 0.5) / sub as f64 - 0.5) * step;
                        let (h, ci, _) = at(x + o(a), z + o(b));
                        dh += h;
                        for k in 0..3 {
                            c[k] += ci[k];
                        }
                    }
                }
                let q = (sub * sub) as f64;
                // A smoothed surface loses the shade stones cast on the silt and on each other, so
                // it reflects more: each level gives back what lod_ab.luau measures it gaining
                // over the fine level (noon, 2026-12-13).
                let shade = match n_quads {
                    200.. => 0.98,
                    100.. => 0.95,
                    _ => 0.91,
                };
                // No outlines below the vertex spacing: the edge field stays outside every clast.
                (dh / q, c.map(|v| v / q as f32 * shade), 0.05)
            };
            h[j * mx + i] = base(x, z) + LIFT_M + dh;
            if inner {
                edge[(j - 1) * nx + (i - 1)] = e;
                col[(j - 1) * nx + (i - 1)] = pack_albedo(c);
            }
        }
    }
    let mut out = Vec::with_capacity(nx * nz);
    for j in 0..nz {
        for i in 0..nx {
            let (a, b) = (i + 1, j + 1);
            let dx = (h[b * mx + a - 1] - h[b * mx + a + 1]) / (2.0 * step);
            let dz = (h[(b - 1) * mx + a] - h[(b + 1) * mx + a]) / (2.0 * step);
            let len = (dx * dx + 1.0 + dz * dz).sqrt();
            let (vi, vj) = (ri + i, rj + j);
            out.push(Vertex {
                pos: [(vi as f64 * step) as f32, h[b * mx + a] as f32, (vj as f64 * step) as f32, col[j * nx + i]],
                // w: signed distance to a clast outline (the tile instance is drawn in edge mode).
                nrm: [(dx / len) as f32, (1.0 / len) as f32, (dz / len) as f32, edge[j * nx + i]],
            });
        }
    }
    out
}

/// A near-field tile over the region (W6): band C's ground and the flat tint of its fields, plus
/// what the player changed. No stones or grains until band D derives them from the fields (W7).
/// The region lattice's spacing (m): the coarsest level's vertex spacing.
const REGION_LATTICE_M: f64 = TILE_M / 50.0;

/// Band C read on the region lattice over one tile rect and its ring, for the levels finer than it.
struct RegionLattice {
    /// Vertices a lattice step, and the tile's first vertex in global vertex indices.
    sub: i64,
    g0: (i64, i64),
    /// Lattice index of the first stored point, the stored width, and the heights and tints.
    l0: (i64, i64),
    w: usize,
    h: Vec<f64>,
    tint: Vec<[f64; 3]>,
}

impl RegionLattice {
    /// None for a level whose vertices are no finer than the lattice (it reads band C directly).
    fn new(
        rw: &worldgen::RegionWorld,
        key: Key,
        n_quads: usize,
        (ri, rj): (usize, usize),
        (mx, mz): (usize, usize),
    ) -> Option<Self> {
        let per_tile = (TILE_M / REGION_LATTICE_M).round() as usize;
        if n_quads <= per_tile || !n_quads.is_multiple_of(per_tile) {
            return None;
        }
        let sub = (n_quads / per_tile) as i64;
        let n = n_quads as i64;
        let g0 = (key.0 as i64 * n, key.1 as i64 * n);
        // The rect's ring of vertices runs from (ri - 1, rj - 1) to (ri + mx - 2, rj + mz - 2); a
        // Catmull-Rom span needs one more lattice point on each side.
        let lo = |g: i64, r: usize| (g + r as i64 - 1).div_euclid(sub) - 1;
        let hi = |g: i64, r: usize, m: usize| (g + (r + m) as i64 - 2).div_euclid(sub) + 2;
        let l0 = (lo(g0.0, ri), lo(g0.1, rj));
        let l1 = (hi(g0.0, ri, mx), hi(g0.1, rj, mz));
        let w = (l1.0 - l0.0 + 1) as usize;
        let rows = (l1.1 - l0.1 + 1) as usize;
        let mut h = Vec::with_capacity(w * rows);
        let mut tint = Vec::with_capacity(w * rows);
        for b in 0..rows as i64 {
            for a in 0..w as i64 {
                let (x, z) = ((l0.0 + a) as f64 * REGION_LATTICE_M, (l0.1 + b) as f64 * REGION_LATTICE_M);
                let y = rw.height(x, z);
                h.push(y);
                tint.push(rw.tint(x, z, y));
            }
        }
        Some(RegionLattice { sub, g0, l0, w, h, tint })
    }

    /// Height and tint at the tile's vertex (i, j) of the rect's ring frame (i = ri + column):
    /// exactly the lattice values on lattice points.
    fn at(&self, i: usize, j: usize, tint: bool) -> (f64, [f64; 3]) {
        let gx = self.g0.0 + i as i64 - 1;
        let gz = self.g0.1 + j as i64 - 1;
        let (lx, lz) = (gx.div_euclid(self.sub), gz.div_euclid(self.sub));
        let (tx, tz) =
            (gx.rem_euclid(self.sub) as f64 / self.sub as f64, gz.rem_euclid(self.sub) as f64 / self.sub as f64);
        let idx = |a: i64, b: i64| ((b - self.l0.1) as usize) * self.w + (a - self.l0.0) as usize;
        let (wx, wz) = (catmull_rom(tx), catmull_rom(tz));
        let mut y = 0.0;
        for (b, wb) in wz.iter().enumerate() {
            let mut row = 0.0;
            for (a, wa) in wx.iter().enumerate() {
                row += wa * self.h[idx(lx + a as i64 - 1, lz + b as i64 - 1)];
            }
            y += wb * row;
        }
        let mut c = [0.0; 3];
        if tint {
            let corners =
                [(0, 0, (1.0 - tx) * (1.0 - tz)), (1, 0, tx * (1.0 - tz)), (0, 1, (1.0 - tx) * tz), (1, 1, tx * tz)];
            for (a, b, w) in corners {
                let t = self.tint[idx(lx + a, lz + b)];
                for q in 0..3 {
                    c[q] += w * t[q];
                }
            }
        }
        (y, c)
    }
}

/// Catmull-Rom weights for the four points around a fraction t in [0, 1): [0, 1, 0, 0] at t = 0.
fn catmull_rom(t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [-0.5 * t3 + t2 - 0.5 * t, 1.5 * t3 - 2.5 * t2 + 1.0, -1.5 * t3 + 2.0 * t2 + 0.5 * t, 0.5 * t3 - 0.5 * t2]
}

fn region_tile(
    seed: u64,
    rw: &worldgen::RegionWorld,
    key: Key,
    n_quads: usize,
    view: &GroundView,
    r: [usize; 4],
) -> Vec<Vertex> {
    let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
    let step = TILE_M / n_quads as f64;
    let (ri, rj) = (r[0], r[2]);
    let (nx, nz) = (r[1] - r[0] + 1, r[3] - r[2] + 1);
    let (mx, mz) = (nx + 2, nz + 2);
    let mut h = vec![0.0f64; mx * mz];
    let mut col = vec![0.0f32; nx * nz];
    // Band C's finest smooth form is about 4 m across, and its ledges and banks are bends, not
    // steps: a level finer than the region lattice reads it there and interpolates between
    // (Catmull-Rom for height, so shading shows no lattice; linear for the tint). Every level sees
    // the same lattice values, so tiles, patches and levels agree. Sampled at every 5 mm vertex
    // a fine tile took 1.7 s (4.3 s at worst) against the 250 ms budget, and each one held up its
    // frame (PG-G dry run, 2026-12-13; decision 0022).
    let lattice = RegionLattice::new(rw, key, n_quads, (ri, rj), (mx, mz));
    for j in 0..mz {
        for i in 0..mx {
            let (x, z) = (x0 + ((ri + i) as f64 - 1.0) * step, z0 + ((rj + j) as f64 - 1.0) * step);
            let inner = (1..=nx).contains(&i) && (1..=nz).contains(&j);
            let (mut y, mut c) = match &lattice {
                Some(l) => {
                    let (y, c) = l.at(ri + i, rj + j, inner);
                    (y, c.map(|v| v as f32))
                }
                None => {
                    let y = rw.height(x, z);
                    (y, if inner { rw.tint(x, z, y).map(|v| v as f32) } else { [0.0; 3] })
                }
            };
            if let Some((offset, dc, w)) = edited(view, seed, x, z) {
                y += offset;
                let k = w as f32;
                c = [0, 1, 2].map(|q| c[q] * (1.0 - k) + dc[q] * k);
            }
            h[j * mx + i] = y + LIFT_M;
            if inner {
                col[(j - 1) * nx + (i - 1)] = pack_albedo(c);
            }
        }
    }
    let mut out = Vec::with_capacity(nx * nz);
    for j in 0..nz {
        for i in 0..nx {
            let (a, b) = (i + 1, j + 1);
            let dx = (h[b * mx + a - 1] - h[b * mx + a + 1]) / (2.0 * step);
            let dz = (h[(b - 1) * mx + a] - h[(b + 1) * mx + a]) / (2.0 * step);
            let len = (dx * dx + 1.0 + dz * dz).sqrt();
            out.push(Vertex {
                pos: [
                    ((ri + i) as f64 * step) as f32,
                    h[b * mx + a] as f32,
                    ((rj + j) as f64 * step) as f32,
                    col[j * nx + i],
                ],
                nrm: [(dx / len) as f32, (1.0 / len) as f32, (dz / len) as f32, 0.05],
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
    let micro = Micro::new(seed, PREVAILING_TOWARD, &w.wash);
    let mean = |surface: Surface, matrix: u32| {
        let mut acc = [0.0f64; 3];
        let n = 200;
        for j in 0..n {
            for i in 0..n {
                // A 60 m square, so the patchy stone cover and the fan's lobes of different age
                // average out.
                let (x, z) = (i as f64 * 0.3 + 1000.0 + 0.013 * j as f64, j as f64 * 0.3 + 1000.0);
                let s = micro.sample(surface, x, z);
                let c = if s.clast {
                    clast_kind(surface, s.clast_id).1
                } else if surface == Surface::Pavement {
                    let (silt, sand, k) = (
                        worldgen::MATERIALS[matrix as usize].1,
                        worldgen::MATERIALS[worldgen::MAT_SAND as usize].1,
                        s.young as f32,
                    );
                    [0, 1, 2].map(|q| silt[q] * (1.0 - k) + sand[q] * k)
                } else {
                    worldgen::MATERIALS[matrix as usize].1
                };
                for k in 0..3 {
                    acc[k] += c[k] as f64;
                }
            }
        }
        // Stones shade the silt and each other, which a flat triangle can't: the fine tiles reflect
        // about 21% less than their mean albedo. First measured 2026-12-13 at 10:00 (13%, against
        // the far tiles, which had their own excess); remeasured at noon with lod_ab.luau against
        // the fine level through mid and far. Assumed for every sun height.
        acc.map(|a| (a / (n * n) as f64 * MICRO_SHADOW) as f32)
    };
    [
        (worldgen::MAT_PAVEMENT, mean(Surface::Pavement, worldgen::MAT_SILT)),
        (worldgen::MAT_GRAVEL, mean(Surface::BarGravel, worldgen::MAT_SAND)),
    ]
}

/// Effective reflectance of tile ground relative to its mean albedo (see aggregate_albedo).
const MICRO_SHADOW: f64 = 0.79;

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
        let (job_tx, job_rx) = unbounded::<(Key, u64, GroundView)>();
        let (res_tx, res_rx) = unbounded();
        let workers = level.workers;
        for k in 0..workers {
            let (rx, tx) = (job_rx.clone(), res_tx.clone());
            std::thread::Builder::new()
                .name(format!("nearfield-{}-{k}", level.n))
                .spawn(move || {
                    while let Ok((key, build, view)) = rx.recv() {
                        let t = std::time::Instant::now();
                        let v = tile_vertices(seed, key, level.n, &view);
                        let ms = t.elapsed().as_secs_f64() * 1e3;
                        // Past the 250 ms tile budget a due tile holds up its frame.
                        if ms > 250.0 {
                            log::info!("slow tile: level {} ({} quads) {key:?} in {ms:.0} ms", level.radius, level.n);
                        }
                        if tx.send((key, build, v)).is_err() {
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
            view: GroundView::default(),
            uploads: Vec::new(),
            patches: Vec::new(),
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
            if let Some(State::Ready { slot, .. }) = self.tiles.remove(&k) {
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
            let build = self.asked;
            let _ = self.job_tx.send((k, build, self.view.clone()));
            self.tiles.insert(k, State::Pending { due: frame + DELAY_FRAMES, seq: self.asked, build });
            self.asked += 1;
        }
        // Tiles go in earliest due first, in request order, once due or done, up to a fixed vertex
        // budget per frame (one fine tile, or many small ones).
        while let Ok((k, g, v)) = self.res_rx.try_recv() {
            self.keep(k, g, v);
        }
        let per_frame = if frame.is_multiple_of(self.level.every) { self.level.per_frame } else { 0 };
        for _ in 0..per_frame {
            let next = self
                .tiles
                .iter()
                .filter_map(|(k, s)| match s {
                    State::Pending { due, seq, build } => Some((*due, *seq, *k, *build)),
                    State::Ready { redo: Some((due, seq, build)), .. } => Some((*due, *seq, *k, *build)),
                    State::Ready { .. } => None,
                })
                .min();
            let Some((due, _, k, build)) = next else { break };
            if due > frame {
                break;
            }
            // A rebuild reuses its slot; a new tile takes a free one.
            let slot = match self.tiles.get(&k) {
                Some(State::Ready { slot, .. }) => *slot,
                _ => match self.free.iter().next() {
                    Some(&s) => s,
                    None => break,
                },
            };
            // Due now: wait for the worker if it is late, so the frame it appears on never varies.
            let verts = loop {
                if let Some((g, _)) = self.done.get(&k)
                    && *g == build
                {
                    break self.done.remove(&k).map(|d| d.1).unwrap_or_default();
                }
                match self.res_rx.recv() {
                    Ok((k2, g2, v)) => self.keep(k2, g2, v),
                    Err(_) => return,
                }
            };
            self.free.remove(&slot);
            let since = match self.tiles.get(&k) {
                Some(State::Ready { since, .. }) => *since,
                _ => frame,
            };
            self.tiles.insert(k, State::Ready { slot, since, redo: None });
            self.uploads.push((slot, verts));
        }
    }

    /// Keep a built tile if it is the one its key is waiting for; older builds are dropped.
    fn keep(&mut self, k: Key, g: u64, v: Vec<Vertex>) {
        let want = match self.tiles.get(&k) {
            Some(State::Pending { build, .. }) => Some(*build),
            Some(State::Ready { redo: Some((_, _, build)), .. }) => Some(*build),
            _ => None,
        };
        if want == Some(g) {
            self.done.insert(k, (g, v));
        }
    }

    /// Rebuild every tile (the form view's field tint changed).
    pub fn rebuild_all(&mut self, frame: u64) {
        let keys: BTreeSet<Key> = self.tiles.keys().copied().collect();
        let view = self.view.clone();
        self.ground_changed(frame, &view, &keys);
    }

    /// The layered ground changed under `keys` (G1): rebuild those tiles with the new view.
    /// Decided by the frame counter like every other request, so replays match.
    pub fn ground_changed(&mut self, frame: u64, view: &GroundView, keys: &BTreeSet<Key>) {
        self.view = view.clone();
        for k in keys {
            let build = self.asked;
            let due = frame + DELAY_FRAMES;
            match self.tiles.get_mut(k) {
                Some(State::Ready { redo, .. }) => *redo = Some((due, build, build)),
                Some(State::Pending { build: g, .. }) => *g = build,
                None => continue,
            }
            self.done.remove(k);
            let _ = self.job_tx.send((*k, build, view.clone()));
            self.asked += 1;
        }
    }

    /// A small change (a footprint, a spadeful) goes into the drawn tiles at once, worked out here
    /// on the main thread, instead of waiting DELAY_FRAMES and the upload queue for a rebuild (PG2
    /// note 1: footprints popped in a second after the foot lifted). Only the vertices the changed
    /// cells can reach are recomputed (edited() blends over one cell; normals and the coarser
    /// levels' box filter reach a vertex or two further). Tiles with a rebuild in flight, and
    /// changes too large to do in a frame, are returned for ground_changed. Pure in the seed and
    /// the view, decided at the same tick as before, so replays match.
    pub fn patch(
        &mut self,
        seed: u64,
        view: &GroundView,
        cells: &BTreeSet<(i32, i32)>,
        keys: &BTreeSet<Key>,
    ) -> BTreeSet<Key> {
        use crate::ground::CELL;
        let n = self.level.n;
        // Only the finest level, which draws everything within 6 m: a coarser tile for the same
        // key shows the change only from 6 m out, by when its rebuild is long in. Patching all
        // four levels cost about 25 ms of a tick for a footprint (B1).
        if n < LEVELS[0].n {
            return keys.clone();
        }
        let step = TILE_M / n as f64;
        let reach = CELL + 2.0 * step;
        // A tile's vertex rect: the changed cells' reach, clipped to its grid.
        let mut rects: Vec<(Key, usize, [usize; 4])> = Vec::new();
        let mut rest = BTreeSet::new();
        let mut cost = 0usize;
        for &k in keys {
            let slot = match self.tiles.get(&k) {
                Some(State::Ready { slot, redo: None, .. }) => *slot,
                Some(_) => {
                    rest.insert(k);
                    continue;
                }
                None => continue,
            };
            let (x0, z0) = (k.0 as f64 * TILE_M, k.1 as f64 * TILE_M);
            let mut b = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
            for &(i, j) in cells {
                let (cx0, cz0) = (i as f64 * CELL - reach, j as f64 * CELL - reach);
                let (cx1, cz1) = ((i + 1) as f64 * CELL + reach, (j + 1) as f64 * CELL + reach);
                if cx1 < x0 || cx0 > x0 + TILE_M || cz1 < z0 || cz0 > z0 + TILE_M {
                    continue;
                }
                b = [b[0].min(cx0), b[1].max(cx1), b[2].min(cz0), b[3].max(cz1)];
            }
            if b[0] > b[1] {
                continue;
            }
            let lo = |v: f64, o: f64| (((v - o) / step).floor().max(0.0) as usize).min(n);
            let hi = |v: f64, o: f64| (((v - o) / step).ceil().max(0.0) as usize).min(n);
            let r = [lo(b[0], x0), hi(b[1], x0), lo(b[2], z0), hi(b[3], z0)];
            let sub = box_samples(n);
            cost += (r[1] - r[0] + 3) * (r[3] - r[2] + 3) * sub * sub;
            rects.push((k, slot, r));
        }
        // About 10 ms of one core at most (a footprint is about 3000); past that the workers rebuild.
        if cost > PATCH_BUDGET {
            rest.extend(rects.iter().map(|r| r.0));
            return rest;
        }
        self.view = view.clone();
        for (k, slot, r) in rects {
            self.patches.push((slot, r, tile_vertices_rect(seed, k, n, view, r)));
        }
        rest
    }

    /// Ready tiles as (key, slot, corner position, frame it went in).
    pub fn ready(&self) -> impl Iterator<Item = (Key, usize, DVec3, u64)> + '_ {
        self.tiles.iter().filter_map(|(k, s)| match s {
            State::Ready { slot, since, .. } => {
                Some((*k, *slot, DVec3::new(k.0 as f64 * TILE_M, 0.0, k.1 as f64 * TILE_M), *since))
            }
            State::Pending { .. } => None,
        })
    }

    pub fn level(&self) -> Level {
        self.level
    }
}

/// Width of each level's fade band (m), inside its radius: the finer level fades into the next
/// coarser one over this distance, pixel by pixel, instead of switching whole tiles (R3, B11).
pub const FADE_BAND_M: [u32; 4] = [2, 3, 4, 8];
/// Frames a newly arrived tile takes to fade in over the coarser one, so it never pops (half a
/// second; counted in frames so replays match).
pub const FADE_IN_FRAMES: u64 = 30;

/// How a key's tiles are drawn: its finest ready tile, and when that is fading (in its band, or
/// just arrived), the next coarser ready tile under it. Returns (level, slot, corner, mask, flags).
/// The coarsest level fades into the 0.5 m ground, which is always there.
pub fn draw_tiles(levels: &[NearField], frame: u64, player: DVec3, skip: u32) -> Vec<(usize, usize, DVec3, u8, u32)> {
    let mut by_key: BTreeMap<Key, Vec<(usize, usize, DVec3, u64)>> = BTreeMap::new();
    for (l, nf) in levels.iter().enumerate().filter(|(l, _)| skip & (1 << l) == 0) {
        for (key, slot, corner, since) in nf.ready() {
            by_key.entry(key).or_default().push((l, slot, corner, since));
        }
    }
    let mut out = Vec::new();
    for (key, tiles) in by_key {
        let (l, slot, corner, since) = tiles[0];
        let lv = levels[l].level();
        let band = FADE_BAND_M[l] as f64;
        // Farthest point of the tile from the player: the band's inner edge reaches it.
        let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
        let fx = (player.x - x0).abs().max((player.x - x0 - TILE_M).abs());
        let fz = (player.z - z0).abs().max((player.z - z0 - TILE_M).abs());
        let far = (fx * fx + fz * fz).sqrt();
        let age = frame.saturating_sub(since);
        let ramp = (age as f64 / FADE_IN_FRAMES as f64).min(1.0);
        let coarser = tiles.get(1).copied();
        let fading = far > lv.radius - band || ramp < 1.0;
        let coarsest = (l + 1..levels.len()).all(|k| skip & (1 << k) != 0);
        if fading && (coarser.is_some() || coarsest) {
            let flags =
                4 | ((ramp * 255.0).round() as u32) << 8 | ((lv.radius * 16.0) as u32) << 16 | (band as u32) << 28;
            out.push((l, slot, corner, 0x01, flags));
            if let Some((l2, slot2, corner2, _)) = coarser {
                out.push((l2, slot2, corner2, 0x02, 0));
            }
        } else {
            out.push((l, slot, corner, 0xff, 0));
        }
    }
    out
}

impl NearField {
    pub fn counts(&self) -> (usize, usize) {
        let ready = self.tiles.values().filter(|s| matches!(s, State::Ready { .. })).count();
        (ready, self.tiles.len() - ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small region solved here (64², a few seconds), with the site frame at a point on a slope.
    fn small_region() -> worldgen::RegionWorld {
        use linger_planet::{band_b::Region, band_c::RegionField, region::RegionInput};
        let input = RegionInput::from_json(include_str!("../../../regions/mojave-block.json")).unwrap();
        let region = Region::solve(&input, 1, 64);
        let field = RegionField::new(input, region);
        // The steepest band B cell: ledges and gullies, the bends interpolation could round.
        let r = &field.region;
        let k = (0..r.n * r.n)
            .filter(|&k| (2..r.n - 2).contains(&(k % r.n)) && (2..r.n - 2).contains(&(k / r.n)))
            .max_by(|&a, &b| {
                let s = |k: usize| (r.z[k + 1] - r.z[k - 1]).abs() + (r.z[k + r.n] - r.z[k - r.n]).abs();
                s(a).total_cmp(&s(b))
            })
            .unwrap();
        let origin = [((k % r.n) as f64 + 0.5) * r.cell, ((k / r.n) as f64 + 0.5) * r.cell];
        let y0 = field.height(origin[0], origin[1]);
        worldgen::RegionWorld { field, origin, y0, stops: Vec::new() }
    }

    #[test]
    fn region_tiles_read_band_c_on_the_lattice_and_interpolate_closely_between() {
        let rw = small_region();
        let view = GroundView::default();
        // The tile with the most band C relief among those near the site (sampled every 25 cm):
        // gullies, ledges and channel banks, where interpolation could go wrong.
        let detail = |x: f64, z: f64| rw.field.detail(rw.origin[0] + x, rw.origin[1] + z);
        let relief = |k: Key| {
            let (x0, z0) = (k.0 as f64 * TILE_M, k.1 as f64 * TILE_M);
            let v: Vec<f64> = (0..64).map(|q| detail(x0 + (q % 8) as f64 * 0.25, z0 + (q / 8) as f64 * 0.25)).collect();
            v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
        };
        let key = (-60..60)
            .step_by(3)
            .flat_map(|a| (-60..60).step_by(3).map(move |b| (a, b)))
            .max_by(|&a, &b| relief(a).total_cmp(&relief(b)).then(a.cmp(&b)))
            .unwrap();
        eprintln!("tile {key:?}: band C relief {:.2} m", relief(key));
        assert!(relief(key) > 0.2, "no band C relief to test against");
        for &n in &[400usize, 200, 100] {
            let full = region_tile(1, &rw, key, n, &view, [0, n, 0, n]);
            let step = TILE_M / n as f64;
            let sub = n / 50;
            let (x0, z0) = (key.0 as f64 * TILE_M, key.1 as f64 * TILE_M);
            let mut errs = Vec::new();
            for j in 0..=n {
                for i in 0..=n {
                    let (x, z) = (x0 + i as f64 * step, z0 + j as f64 * step);
                    let y = full[j * (n + 1) + i].pos[1] as f64 - LIFT_M;
                    let direct = rw.height(x, z);
                    if i % sub == 0 && j % sub == 0 {
                        // On the lattice: band C itself (to f32 rounding of the vertex).
                        let l = rw.height(
                            (key.0 as i64 * 50 + (i / sub) as i64) as f64 * REGION_LATTICE_M,
                            (key.1 as i64 * 50 + (j / sub) as i64) as f64 * REGION_LATTICE_M,
                        );
                        assert_eq!((l + LIFT_M) as f32, full[j * (n + 1) + i].pos[1], "n {n} lattice point ({i}, {j})");
                    }
                    errs.push((y - direct).abs());
                }
            }
            errs.sort_by(f64::total_cmp);
            let (p99, max) = (errs[errs.len() * 99 / 100], errs[errs.len() - 1]);
            eprintln!("n {n}: interpolation error p99 {:.2} mm, max {:.2} mm", p99 * 1e3, max * 1e3);
            // Measured 0.2 mm at worst on 0.7 m of band C relief across the tile.
            assert!(max < 0.002, "n {n}: max error {:.2} mm", max * 1e3);
            // A patch rect matches the whole tile.
            let r = [15, 80, 100, 160].map(|v| v * n / 200);
            let part = region_tile(1, &rw, key, n, &view, r);
            let w = r[1] - r[0] + 1;
            for (row, j) in (r[2]..=r[3]).enumerate() {
                for i in r[0]..=r[1] {
                    let (a, b) = (full[j * (n + 1) + i], part[row * w + i - r[0]]);
                    assert!(a.pos == b.pos && a.nrm == b.nrm, "n {n} vertex ({i}, {j}) differs in the patch");
                }
            }
        }
    }

    #[test]
    fn a_patched_rect_matches_the_rebuilt_tile() {
        // A footprint's cells, then the rect patch() would write, against the whole tile rebuilt.
        let mut cells = BTreeMap::new();
        for i in 20..32 {
            for j in 60..66 {
                cells.insert((i, j), GroundCell { rise: -0.015, mat: crate::ground::Mat::Sand, moisture: 0.0 });
            }
        }
        let view: GroundView = std::sync::Arc::new(cells);
        // A tile clear of the channel (0, 0), and one the cut runs through, where the base is
        // interpolated from a lattice.
        let cut = (-20..20)
            .flat_map(|a| (-20..20).map(move |b| (a, b)))
            .find(|&k| BaseGrid::new(1, k, (0.0, 0.0), (0.0, 0.0)).nx > 0)
            .expect("a tile in the cut");
        for (key, n) in [((0, 0), 100), ((0, 0), 200), (cut, 100), (cut, 200)] {
            let full = tile_vertices(1, key, n, &view);
            let r = [15, 80, 100, 160].map(|v| v * n / 200);
            let part = tile_vertices_rect(1, key, n, &view, r);
            let w = r[1] - r[0] + 1;
            for (row, j) in (r[2]..=r[3]).enumerate() {
                for i in r[0]..=r[1] {
                    let (a, b) = (full[j * (n + 1) + i], part[row * w + i - r[0]]);
                    assert!(a.pos == b.pos && a.nrm == b.nrm, "n {n} vertex ({i}, {j}) differs");
                }
            }
        }
    }

    #[test]
    fn a_bank_runs_straight_and_the_coarse_mesh_stays_under_it() {
        let w = worldgen::world(1);
        let g = &w.ground;
        let half = g.half_extent();
        let [dx, dz] = w.wash.flow.downslope;
        // The near field draws the samples where they are, within the 2 cm the generator ignores.
        let mut worst: f64 = 0.0;
        for k in (0..g.n * g.n).step_by(7) {
            let (x, z) = (-half + (k % g.n) as f64 * g.spacing, -half + (k / g.n) as f64 * g.spacing);
            worst = worst.max((base_height(1, x, z) - g.heights[k]).abs());
        }
        assert!(worst < 0.021, "base differs from the samples by {worst} m");
        // Along the steepest bank faces near the site: where the face crosses half its height,
        // traced down the channel. The samples' triangles zigzag it every half metre; the drawn
        // surface keeps it smooth.
        let (px, pz) = (dz, -dx);
        let contour = |f: &dyn Fn(f64, f64) -> f64, x0: f64, z0: f64| -> f64 {
            let at = |s: f64, t: f64| f(x0 + dx * s + px * t, z0 + dz * s + pz * t);
            let mid = 0.5 * (at(0.0, -1.5) + at(0.0, 1.5));
            let up = at(0.0, 1.5) > at(0.0, -1.5);
            let cross =
                |s: f64| (0..300).map(|k| -1.5 + k as f64 * 0.01).find(|&t| (at(s, t) > mid) == up).unwrap_or(1.5);
            let c: Vec<f64> = (-8..=8).map(|i| cross(i as f64 * 0.25)).collect();
            c.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs()).fold(0.0, f64::max)
        };
        let (mut zig_base, mut zig_tri, mut lines) = (0.0f64, 0.0f64, 0);
        for k in (0..g.n * g.n).step_by(3) {
            let (x, z) = (-half + (k % g.n) as f64 * g.spacing, -half + (k / g.n) as f64 * g.spacing);
            if x.abs() > 40.0 || z.abs() > 40.0 || w.wash.surface[k] != linger_planet::wash::Surface::Bank {
                continue;
            }
            // Outer banks only: a drop of half a metre within a metre across.
            let f = |x: f64, z: f64| base_height(1, x, z);
            if (f(x + px * 0.5, z + pz * 0.5) - f(x - px * 0.5, z - pz * 0.5)).abs() < 0.5 || lines >= 12 {
                continue;
            }
            zig_base = zig_base.max(contour(&f, x, z));
            zig_tri = zig_tri.max(contour(&|x, z| tri(w, &g.heights, x, z), x, z));
            lines += 1;
        }
        assert!(lines > 5, "found {lines} steep bank samples");
        assert!(zig_base < 0.3 * zig_tri, "drawn bank edge zigzags {zig_base} m, the samples' triangles {zig_tri} m");
        // The coarse mesh under the drawn ground everywhere in the cut.
        let m = g.n - 1;
        for q in (0..m * m).filter(|&q| w.cut_quads[q]).step_by(13) {
            for (a, b) in [(0.13, 0.71), (0.5, 0.5), (0.87, 0.21)] {
                let x = -half + ((q % m) as f64 + a) * g.spacing;
                let z = -half + ((q / m) as f64 + b) * g.spacing;
                assert!(coarse_plane(1, x, z) <= base_height(1, x, z), "coarse mesh above the cut at ({x}, {z})");
            }
        }
    }

    #[test]
    fn the_fine_ground_never_dips_under_the_coarse_mesh() {
        let n = LEVELS[0].n;
        let v = tile_vertices(1, (0, 1), n, &GroundView::default());
        let step = TILE_M / n as f64;
        for (k, p) in v.iter().enumerate().step_by(97) {
            let (i, j) = (k % (n + 1), k / (n + 1));
            let (x, z) = (i as f64 * step, TILE_M + j as f64 * step);
            assert!(p.pos[1] as f64 >= coarse_plane(1, x, z) + 0.0004, "vertex {k} below the coarse ground");
        }
    }

    #[test]
    fn tiles_are_a_pure_function_of_the_seed() {
        let a = tile_vertices(3, (-2, 5), LEVELS[1].n, &GroundView::default());
        let b = tile_vertices(3, (-2, 5), LEVELS[1].n, &GroundView::default());
        assert!(a.iter().zip(&b).all(|(x, y)| x.pos == y.pos && x.nrm == y.nrm));
    }

    fn unpack(w: f32) -> [f64; 3] {
        let q = (-w - 1.0) as u32;
        [q & 255, (q >> 8) & 255, (q >> 16) & 255].map(|c| (c as f64 / 255.0).powi(2))
    }

    #[test]
    fn coarse_levels_carry_the_fine_ground_filtered_to_their_spacing() {
        // R3 (B11): a coarser level must show what the fine level shows, averaged to its own
        // spacing, or it aliases (PG1: moiré in the sand, flat blotchy stones in the mid ring).
        let key = (3, -4);
        let fine = tile_vertices(1, key, LEVELS[0].n, &GroundView::default());
        let nf = LEVELS[0].n + 1;
        for (level, lv) in LEVELS.iter().enumerate().skip(1) {
            let n = lv.n;
            let coarse = tile_vertices(1, key, n, &GroundView::default());
            let r = LEVELS[0].n / n; // fine quads per coarse quad
            let (mut err, mut var, mut mean) = (0.0, 0.0, 0.0);
            let mut k = 0.0;
            // Interior coarse vertices: average the fine vertices inside the footprint.
            for j in 1..n {
                for i in 1..n {
                    let mut box_ = 0.0;
                    let mut cnt = 0.0;
                    for b in 0..r {
                        for a in 0..r {
                            let (fi, fj) = (i * r + a - r / 2, j * r + b - r / 2);
                            box_ += unpack(fine[fj * nf + fi].pos[3])[1];
                            cnt += 1.0;
                        }
                    }
                    let want = box_ / cnt;
                    let got = unpack(coarse[j * (n + 1) + i].pos[3])[1];
                    err += (got - want) * (got - want);
                    var += want * want;
                    mean += want;
                    k += 1.0;
                }
            }
            let mean = mean / k;
            let sd = (var / k - mean * mean).sqrt();
            let rms = (err / k).sqrt();
            assert!(
                rms < 0.5 * sd.max(0.01),
                "level {level}: rms error {rms:.4} against spread {sd:.4} of the filtered fine ground"
            );
        }
    }
}

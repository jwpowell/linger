//! Placeholder geometry built on the CPU: the ground patch, a few rock shapes, a box and a shrub.
//! Real geometry comes from the generator and the material library later.

use std::sync::OnceLock;

use glam::{Mat3, Vec3};

use crate::worldgen;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Vertex {
    pub pos: [f32; 4],
    pub nrm: [f32; 4],
}

#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    fn push(&mut self, p: Vec3, n: Vec3) -> u32 {
        self.vertices.push(Vertex { pos: [p.x, p.y, p.z, 1.0], nrm: [n.x, n.y, n.z, 0.0] });
        self.vertices.len() as u32 - 1
    }

    fn recompute_normals(&mut self) {
        let mut acc = vec![Vec3::ZERO; self.vertices.len()];
        for t in self.indices.chunks_exact(3) {
            let p = |i: u32| Vec3::from_slice(&self.vertices[i as usize].pos[..3]);
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            for &i in t {
                acc[i as usize] += n;
            }
        }
        for (v, n) in self.vertices.iter_mut().zip(acc) {
            let n = n.normalize_or_zero();
            v.nrm = [n.x, n.y, n.z, 0.0];
        }
    }
}

/// The generated ground patch around the site, one vertex per sample.
pub fn ground(seed: u64) -> Mesh {
    if let Some(r) = worldgen::region(seed) {
        return region_ring(r, (0.0, 0.0)).0;
    }
    // The dressed ground (W2), the same heights the player walks on.
    let p = &worldgen::world(seed).ground;
    let n = p.n as i64;
    let half = p.half_extent();
    let step = p.spacing;
    // Vertex heights lowered under the cut the near field draws (nearfield::coarse_heights).
    let coarse = &worldgen::world(seed).coarse;
    let h = |i: i64, j: i64| coarse[(j.clamp(0, n - 1) * n + i.clamp(0, n - 1)) as usize];
    let mut m = Mesh::default();
    for j in 0..n {
        for i in 0..n {
            let (x, z) = (-half + i as f64 * step, -half + j as f64 * step);
            let nrm = Vec3::new(
                ((h(i - 1, j) - h(i + 1, j)) / (2.0 * step)) as f32,
                1.0,
                ((h(i, j - 1) - h(i, j + 1)) / (2.0 * step)) as f32,
            )
            .normalize();
            let v = m.push(Vec3::new(x as f32, h(i, j) as f32, z as f32), nrm);
            m.vertices[v as usize].nrm[3] = worldgen::ground_material(seed, (j * n + i) as usize) as f32;
        }
    }
    let n = n as u32;
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let a = j * n + i;
            let (b, c, d) = (a + 1, a + n, a + n + 1);
            let hh = |v: u32| p.heights[v as usize];
            // The diagonal coarse_plane uses, along the contour.
            if crate::nearfield::split_ad(hh(a), hh(b), hh(c), hh(d)) {
                m.indices.extend_from_slice(&[a, c, d, a, d, b]);
            } else {
                m.indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
    }
    m
}

/// Far terrain rings around the dressed patch (a first slice of R4): the same cascade the patch
/// refines, sampled at 50 m out to 6 km and at 400 m out to 51 km, curvature included (the
/// patch heights are in the site's local frame). Each ring drops slightly under the ring inside
/// it, so the finer surface is the one a ray meets, and leaves out the quads it fully covers.
/// Albedo comes from slope alone until W3 gives distant ground a surface: bare rock on steep
/// faces, shrub-covered alluvium on the fans (colours read off the reference photos,
/// docs/references/desert-wash.md).
pub fn far(seed: u64) -> Mesh {
    if let Some(r) = worldgen::region(seed) {
        // The whole region at band B's spacing, under the near ring and leaving out what it covers.
        let step = r.field.region.cell;
        let b = r.bounds();
        let half = (-b[0]).max(-b[1]).max(b[2]).max(b[3]);
        // No hole: the near ring follows the player (region_ring), so it does not stay over one
        // square; the far mesh lies under it everywhere.
        return region_grid(r, (0.0, 0.0), step, (half / step).ceil() * step, 0.0, -4.0).0;
    }
    let w = worldgen::world(seed);
    let a = w.planet.patch(241, 50.0);
    let b = w.planet.patch(257, 400.0);
    let ground = &w.ground;
    let pave = crate::nearfield::aggregate_albedo(seed)
        .iter()
        .find(|a| a.0 == worldgen::MAT_PAVEMENT)
        .map(|a| a.1)
        .expect("pavement aggregate");
    let mut m = Mesh::default();
    type Ring<'a> = (&'a linger_planet::Patch, f64, &'a dyn Fn(f64, f64) -> f64);
    let rings: [Ring; 2] = [
        (&a, ground.half_extent(), &|x, z| ground.height(x, z) - 0.5),
        (&b, a.half_extent(), &|x, z| a.height(x, z) - 10.0),
    ];
    for (p, hole, inner) in rings {
        let n = p.n as i64;
        let half = p.half_extent();
        let pos = |i: i64| -half + i.clamp(0, n - 1) as f64 * p.spacing;
        let inside = |x: f64, z: f64| x.abs() <= hole && z.abs() <= hole;
        let h = |i: i64, j: i64| {
            let (x, z) = (pos(i), pos(j));
            if inside(x, z) { inner(x, z) } else { p.heights[(j.clamp(0, n - 1) * n + i.clamp(0, n - 1)) as usize] }
        };
        let base = m.vertices.len() as u32;
        for j in 0..n {
            for i in 0..n {
                let (x, z) = (pos(i), pos(j));
                let step = 2.0 * p.spacing;
                let nrm = Vec3::new(
                    ((h(i - 1, j) - h(i + 1, j)) / step) as f32,
                    1.0,
                    ((h(i, j - 1) - h(i, j + 1)) / step) as f32,
                )
                .normalize();
                let v = m.push(Vec3::new(x as f32, h(i, j) as f32, z as f32), nrm);
                // Slope as rise over run; bare rock from about 8 degrees up to full at 22.
                let slope = (1.0 - nrm.y * nrm.y).max(0.0).sqrt() / nrm.y;
                let rock = ((slope - 0.14) / 0.26).clamp(0.0, 1.0);
                // Seen from a few km at a grazing angle, shrubs and their shadows hide much of a
                // fan: o13 shows distant fan at about 0.68 of the near ground's linear level, and
                // warmer. Distant bare slopes read grey (o13, o20 ranges).
                let fan = [0.13, 0.11, 0.085];
                let bare = [0.12, 0.105, 0.095];
                // Close to the patch the shrubs are real geometry, so the fan starts at the
                // patch's own ground colour and reaches the distant shrub-covered value by 1 km.
                let near_t = (((x * x + z * z).sqrt() - ground.half_extent()) / 900.0).clamp(0.0, 1.0) as f32;
                let fan = [0, 1, 2].map(|k| pave[k] + (fan[k] - pave[k]) * near_t);
                let c = [0, 1, 2].map(|k| fan[k] + (bare[k] - fan[k]) * rock);
                m.vertices[v as usize].pos[3] = crate::nearfield::pack_albedo(c);
            }
        }
        let n = n as u32;
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let covered = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)]
                    .iter()
                    .all(|&(a, b)| pos(a as i64).abs() < hole && pos(b as i64).abs() < hole);
                if covered {
                    continue;
                }
                let a = base + j * n + i;
                let (b, c, d) = (a + 1, a + n, a + n + 1);
                m.indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
    }
    m
}

/// The region's near ground ring (W6): 2 m spacing out to a kilometre square around the player,
/// under the near-field tiles.
pub const REGION_NEAR_STEP: f64 = 2.0;
pub const REGION_NEAR_HALF: f64 = 512.0;
/// How far the near ring sits under the ground (m).
pub const REGION_NEAR_DROP: f64 = 0.15;
/// The near ring is centred on a lattice this far apart (m), a multiple of its step so every
/// centre puts its vertices on the same 2 m lattice.
pub const REGION_NEAR_SNAP: f64 = 64.0;

/// The region's near ring around `centre` (site metres, on the REGION_NEAR_SNAP lattice), and its
/// vertex heights in mesh order. Field tints other than the plain one are left to the caller.
pub fn region_ring(r: &worldgen::RegionWorld, centre: (f64, f64)) -> (Mesh, Vec<f32>) {
    region_grid(r, centre, REGION_NEAR_STEP, REGION_NEAR_HALF, 0.0, REGION_NEAR_DROP)
}

/// Where the near ring should be centred for a viewer at (x, z): the snap lattice point nearest.
pub fn ring_centre(x: f64, z: f64) -> (f64, f64) {
    ((x / REGION_NEAR_SNAP).round() * REGION_NEAR_SNAP, (z / REGION_NEAR_SNAP).round() * REGION_NEAR_SNAP)
}

/// The region's near ring and far mesh vertex albedos for each field tint, in mesh order, worked
/// out once on background threads (prepare_tints) so a key press retints at once (T6). Display
/// only: no content depends on them, so threads are allowed here (P4 covers generation).
static TINTS: [OnceLock<(Vec<f32>, Vec<f32>)>; worldgen::FIELD_TINTS.len()] = [const { OnceLock::new() }; 6];

/// Start working out every field tint's albedos for the region, if there is one; returns at once.
pub fn prepare_tints(seed: u64) {
    if worldgen::region(seed).is_none() {
        return;
    }
    std::thread::spawn(move || {
        let r = worldgen::region(seed).expect("region");
        let step = r.field.region.cell;
        let b = r.bounds();
        let half = (-b[0]).max(-b[1]).max(b[2]).max(b[3]);
        let far_half = (half / step).ceil() * step;
        for (f, slot) in TINTS.iter().enumerate() {
            let near = region_albedo(r, f as u32, (0.0, 0.0), REGION_NEAR_STEP, REGION_NEAR_HALF);
            let far = region_albedo(r, f as u32, (0.0, 0.0), step, far_half);
            let _ = slot.set((near, far));
        }
    });
}

/// One field tint's (near ring, far mesh) albedos, once prepare_tints has worked them out.
pub fn ground_albedo(field: u32) -> Option<&'static (Vec<f32>, Vec<f32>)> {
    TINTS.get(field as usize)?.get()
}

/// The packed albedos of region_grid(r, step, half, ..)'s vertices under one field tint, rows
/// shared out over threads.
pub fn region_albedo(r: &worldgen::RegionWorld, field: u32, centre: (f64, f64), step: f64, half: f64) -> Vec<f32> {
    let n = (2.0 * half / step).round() as usize + 1;
    let b = r.bounds();
    let pos = |i: usize| -half + i as f64 * step;
    let threads = std::thread::available_parallelism().map_or(4, |c| c.get()).clamp(1, 16);
    let mut out = vec![0f32; n * n];
    std::thread::scope(|s| {
        for (t, chunk) in out.chunks_mut(n * n.div_ceil(threads)).enumerate() {
            s.spawn(move || {
                for (q, a) in chunk.iter_mut().enumerate() {
                    let k = t * n * n.div_ceil(threads) + q;
                    let (cx, cz) =
                        ((centre.0 + pos(k % n)).clamp(b[0], b[2]), (centre.1 + pos(k / n)).clamp(b[1], b[3]));
                    let c = r.tint_with(field, cx, cz, r.height(cx, cz)).map(|v| v as f32);
                    *a = crate::nearfield::pack_albedo(c);
                }
            });
        }
    });
    out
}

/// A square grid of the region's ground around `centre` (site metres), `step` apart out to `half`,
/// lowered by `drop` (so a finer surface is the one a ray meets) and by the planet's curvature,
/// A negative `drop` lowers each vertex under the lowest of nine band C samples a third of a step
/// apart around it, and then by -drop: band C cuts gullies and ledges tens of metres deep between
/// a coarse mesh's vertices, and a mesh at the vertices' heights floated over them; from a gully
/// floor its underside showed as a black band (PG-G note 1).
/// leaving out quads inside `hole`, tinted by the handed-down fields (the form view's flat tints).
/// Returns the mesh and its vertex heights in mesh order. Heights and tints are worked out on
/// threads, a row band each: display only, and each value is a pure function of its point (P4).
fn region_grid(
    r: &worldgen::RegionWorld,
    centre: (f64, f64),
    step: f64,
    half: f64,
    hole: f64,
    drop: f64,
) -> (Mesh, Vec<f32>) {
    const R_EARTH: f64 = 6.371e6;
    let n = (2.0 * half / step).round() as i64 + 1;
    let b = r.bounds();
    let pos = |i: i64| -half + i as f64 * step;
    // Heights with a border of one for the normals, and albedos.
    let m2 = (n + 2) as usize;
    let mut hb = vec![0f64; m2 * m2];
    let mut alb = vec![0f32; (n * n) as usize];
    let threads = std::thread::available_parallelism().map_or(4, |c| c.get()).clamp(1, 16);
    std::thread::scope(|sc| {
        let rows = m2.div_ceil(threads);
        for (t, chunk) in hb.chunks_mut(rows * m2).enumerate() {
            sc.spawn(move || {
                for (q, v) in chunk.iter_mut().enumerate() {
                    let k = t * rows * m2 + q;
                    let (i, j) = ((k % m2) as i64 - 1, (k / m2) as i64 - 1);
                    let (x, z) = (centre.0 + pos(i), centre.1 + pos(j));
                    let (cx, cz) = (x.clamp(b[0], b[2]), z.clamp(b[1], b[3]));
                    let ground = if drop >= 0.0 {
                        r.height(cx, cz) - drop
                    } else {
                        let o = step / 3.0;
                        let mut lo = f64::INFINITY;
                        for dj in -1..=1 {
                            for di in -1..=1 {
                                let (sx, sz) =
                                    ((cx + di as f64 * o).clamp(b[0], b[2]), (cz + dj as f64 * o).clamp(b[1], b[3]));
                                lo = lo.min(r.height(sx, sz));
                            }
                        }
                        lo + drop
                    };
                    *v = ground - (x * x + z * z) / (2.0 * R_EARTH);
                }
            });
        }
        let rows = (n as usize).div_ceil(threads);
        for (t, chunk) in alb.chunks_mut(rows * n as usize).enumerate() {
            sc.spawn(move || {
                for (q, a) in chunk.iter_mut().enumerate() {
                    let k = t * rows * n as usize + q;
                    let (x, z) = (centre.0 + pos(k as i64 % n), centre.1 + pos(k as i64 / n));
                    let (cx, cz) = (x.clamp(b[0], b[2]), z.clamp(b[1], b[3]));
                    let c = r.tint(cx, cz, r.height(cx, cz)).map(|v| v as f32);
                    *a = crate::nearfield::pack_albedo(c);
                }
            });
        }
    });
    let h = |i: i64, j: i64| hb[(j + 1) as usize * m2 + (i + 1) as usize];
    let mut m = Mesh::default();
    let mut heights = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            let (x, z) = (centre.0 + pos(i), centre.1 + pos(j));
            let nrm = Vec3::new(
                ((h(i - 1, j) - h(i + 1, j)) / (2.0 * step)) as f32,
                1.0,
                ((h(i, j - 1) - h(i, j + 1)) / (2.0 * step)) as f32,
            )
            .normalize();
            let y = h(i, j) as f32;
            heights.push(y);
            let v = m.push(Vec3::new(x as f32, y, z as f32), nrm);
            m.vertices[v as usize].pos[3] = alb[(j * n + i) as usize];
        }
    }
    let n = n as u32;
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let inside = |a: u32| pos(a as i64).abs() < hole;
            if inside(i) && inside(i + 1) && inside(j) && inside(j + 1) {
                continue;
            }
            let a = j * n + i;
            let (bb, c, d) = (a + 1, a + n, a + n + 1);
            m.indices.extend_from_slice(&[a, c, bb, bb, c, d]);
        }
    }
    (m, heights)
}

fn icosphere(subdiv: u32) -> Mesh {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut verts: Vec<Vec3> = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z).normalize())
    .collect();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..subdiv {
        let mut cache = std::collections::HashMap::new();
        let mut mid = |a: u32, b: u32, verts: &mut Vec<Vec3>| {
            *cache.entry((a.min(b), a.max(b))).or_insert_with(|| {
                verts.push(((verts[a as usize] + verts[b as usize]) * 0.5).normalize());
                verts.len() as u32 - 1
            })
        };
        let mut nf = Vec::with_capacity(faces.len() * 4);
        for [a, b, c] in faces {
            let ab = mid(a, b, &mut verts);
            let bc = mid(b, c, &mut verts);
            let ca = mid(c, a, &mut verts);
            nf.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = nf;
    }
    let mut m = Mesh::default();
    for v in verts {
        m.push(v, v);
    }
    m.indices = faces.into_iter().flatten().collect();
    m
}

fn noise3(seed: u64, p: Vec3) -> f32 {
    let f = p.floor();
    let t = p - f;
    let s = t * t * (Vec3::splat(3.0) - 2.0 * t);
    let h = |dx: i64, dy: i64, dz: i64| {
        worldgen::unit(worldgen::hash3(seed, f.x as i64 + dx, f.y as i64 + dy, f.z as i64 + dz)) as f32 * 2.0 - 1.0
    };
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(l(h(0, 0, 0), h(1, 0, 0), s.x), l(h(0, 1, 0), h(1, 1, 0), s.x), s.y),
        l(l(h(0, 0, 1), h(1, 0, 1), s.x), l(h(0, 1, 1), h(1, 1, 1), s.x), s.y),
        s.z,
    )
}

/// A rough rock about 1 m across, flattened underneath.
pub fn rock(seed: u64, variant: u32) -> Mesh {
    let mut m = icosphere(4);
    let shape = RockShape::new(seed, variant);
    for v in &mut m.vertices {
        let p = shape.at(Vec3::from_slice(&v.pos[..3]));
        v.pos = [p.x, p.y, p.z, 1.0];
    }
    m.recompute_normals();
    m
}

/// Points on the same rock at a coarser subdivision: what its convex hull is built from (G3).
pub fn rock_points(seed: u64, variant: u32) -> Vec<Vec3> {
    let shape = RockShape::new(seed, variant);
    icosphere(2).vertices.iter().map(|v| shape.at(Vec3::from_slice(&v.pos[..3]))).collect()
}

struct RockShape {
    s: u64,
    squash: f32,
}

impl RockShape {
    fn new(seed: u64, variant: u32) -> Self {
        let s = seed ^ (0xA0C0 + variant as u64);
        RockShape { s, squash: 0.55 + 0.25 * worldgen::unit(worldgen::hash3(s, 1, 2, 3)) as f32 }
    }

    /// The rock's surface in the unit direction d.
    fn at(&self, d: Vec3) -> Vec3 {
        let s = self.s;
        let r =
            0.5 * (1.0 + 0.28 * noise3(s, d * 1.7) + 0.10 * noise3(s + 1, d * 4.3) + 0.035 * noise3(s + 2, d * 11.0));
        let mut p = d * r;
        p.y *= self.squash;
        if p.y < -0.1 {
            p.y = -0.1 + (p.y + 0.1) * 0.3;
        }
        p
    }
}

fn add_box(m: &mut Mesh, xf: Mat3, origin: Vec3) {
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (-Vec3::X, Vec3::Y, -Vec3::Z),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (-Vec3::Y, Vec3::Z, -Vec3::X),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (-Vec3::Z, Vec3::X, -Vec3::Y),
    ];
    for (n, u, v) in faces {
        let wn = (xf.inverse().transpose() * n).normalize();
        let c = |a: f32, b: f32| origin + xf * (n * 0.5 + u * a + v * b);
        let base = m.vertices.len() as u32;
        for (a, b) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            m.push(c(a, b), wn);
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// A unit cube centred on the origin.
/// A twig: a thin bar one metre long along x, scaled to its length by the instance.
pub fn stick() -> Mesh {
    let mut m = cube();
    for v in &mut m.vertices {
        v.pos[0] *= 1.0;
        v.pos[1] = v.pos[1] * 0.02 + 0.01;
        v.pos[2] *= 0.02;
    }
    m.recompute_normals();
    m
}

pub fn cube() -> Mesh {
    let mut m = Mesh::default();
    add_box(&mut m, Mat3::IDENTITY, Vec3::ZERO);
    m
}

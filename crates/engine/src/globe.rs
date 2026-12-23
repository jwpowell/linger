//! M2 descent: the planet in 3D, drawn from the same tiles as the map (`planet::tile`, decision
//! 0021). Each tile becomes a grid of vertices over its cell centres, one ring into its
//! neighbours, so tiles of one level share their edge samples and tiles of two levels overlap by
//! half a cell instead of leaving a crack.
//!
//! Rays meet a mesh over every vertex, or every second, fourth or eighth: the coarsest that stays
//! within a fraction of a pixel of the tile's own samples for as long as the tile is drawn
//! (`MESH_ERR_PX`). The sea and the plains take few triangles, the mountains all of them. What a
//! ray hits is shaded from the full grid (common.glsl planet_shade), so the light on the ground
//! has the tile's whole detail whatever its mesh.
//!
//! A tile splits into its four children where its cells grow past `K_PX` pixels. The parent is
//! drawn until all four have arrived, then the two cross-fade (the renderer's ray masks,
//! common.glsl g_mask) and the parent leaves. So the view never shows a hole and nothing is
//! swapped in a single frame (the promise, M2 done-when).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use glam::DVec3;
use linger_planet::Global;
use linger_planet::cube;
use linger_planet::tile::{self, BORDER, SIDE, TILE, TileId};

use crate::gfx::mesh::Vertex;
use crate::worldgen::World;

/// Vertices per tile edge: the cell centres -1 to TILE.
pub const EDGE: usize = TILE as usize + 2;
/// A tile's vertices: the grid, then its skirt, the four edges over again one cell lower (top
/// row, bottom row, left column, right column). The skirt closes the slit a grazing ray would
/// find where two tiles of different detail overlap at slightly different heights.
pub const GRID: usize = EDGE * EDGE;
pub const VERTS: usize = GRID + 4 * EDGE;
/// Tiles the GPU holds (vertices and one bottom-level structure each).
pub const SLOTS: usize = 4096;
/// The meshes a tile can have: one vertex in every STEPS[kind], along each edge.
pub const STEPS: [usize; 4] = [1, 2, 4, 8];
/// Tiles that may have the mesh of a kind at one time (a structure of every vertex is 3.8 MB).
/// A tile past its kind's count takes the next coarser mesh, and `Stats::coarsened` counts it.
/// Meshes follow distance (`mesh_for`), so only the ground near the camera needs fine ones.
/// 3840 x 2060 low over seed 1's hills asks for 360 full and 1,063 half meshes.
pub const KIND_MAX: [usize; 4] = [512, 1536, SLOTS, SLOTS];
/// A tile's mesh may stray this many pixels from the tile's own samples while the tile is drawn.
pub const MESH_ERR_PX: f64 = 0.5;
/// A mesh is made coarser only when the coarser one would stray less than this share of
/// MESH_ERR_PX: tiles at the edge of a kind's distance do not switch back and forth.
const COARSEN_SHARE: f64 = 0.5;
/// The finest level drawn: 1.2 m cells (M2: "Terrain is a heightfield down to 1 m").
pub const MAX_LEVEL: u8 = 16;
/// A tile splits when its cells are larger than this many pixels at its nearest point. The
/// one-pixel test (`fly.check`) is what holds this number.
pub const K_PX: f64 = 3.0;
/// Children merge back below this fraction of the split threshold.
const MERGE: f64 = 0.85;
/// Tiles are chosen for where the player will be, at the velocity they have now: a split starts
/// its fade this far ahead (s), so the fade is over when the split is due, and its children are
/// asked for this far ahead, which leaves time for the delay and the fade both. Flight eases its
/// speed (flight.rs), so the velocity now says where the player will be.
const LEAD_FADE_S: f64 = 0.3;
const LEAD_FETCH_S: f64 = 0.5;
/// Frames between asking for a tile and drawing it.
pub const DELAY_FRAMES: u64 = 8;
/// Frames a split or a merge takes to cross-fade.
pub const FADE_FRAMES: u8 = 16;
/// Tiles sent to the GPU in one frame (each is a bottom-level build in that frame's commands).
pub const UPLOADS_PER_FRAME: usize = 16;
/// Samples per tile edge kept for distance and horizon tests.
const SAMPLES: usize = 9;
/// Ground hidden by the sphere of this much below sea level is over the horizon.
const HORIZON_MARGIN_M: f64 = 30.0;

/// A tile's mesh, made on a worker.
pub struct Built {
    /// Planet-centred position the vertices are relative to (m).
    pub centre: DVec3,
    pub verts: Vec<Vertex>,
    samples: Vec<DVec3>,
    cell_m: f64,
    /// Highest drawn ground in the tile above the sea (m), and the cap of the sphere the tile
    /// lies in (its middle, its angular radius): what the horizon test goes by.
    top: f64,
    dir: DVec3,
    cap: f64,
    /// Farthest any vertex lies from the mesh of each kind (m).
    err_m: [f64; 4],
    ms: f64,
}

/// The vertex a mesh corner sits on: every `step`-th, and the last.
fn corner(k: usize, step: usize) -> usize {
    (k * step).min(EDGE - 1)
}

/// The grid vertex a skirt vertex hangs under: vertex k of edge e.
fn edge_vertex(e: usize, k: usize) -> usize {
    match e {
        0 => k,
        1 => (EDGE - 1) * EDGE + k,
        2 => k * EDGE,
        _ => k * EDGE + EDGE - 1,
    }
}

/// Triangles of the mesh over every `step`-th vertex. Quad q of row r is triangles 2(r n + q) and
/// the next, corners (a, c, b) and (b, c, d): common.glsl planet_shade reads the same order. The
/// skirt's triangles come after the grid's.
pub fn indices(step: usize) -> Vec<u32> {
    let n = (EDGE - 1).div_ceil(step);
    let mut v = Vec::with_capacity(n * n * 6 + n * 24);
    for y in 0..n {
        for x in 0..n {
            let at = |i: usize, j: usize| (corner(j, step) * EDGE + corner(i, step)) as u32;
            let (a, b, c, d) = (at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1));
            v.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    for e in 0..4 {
        for q in 0..n {
            let (k0, k1) = (corner(q, step), corner(q + 1, step));
            let (a, b) = (edge_vertex(e, k0) as u32, edge_vertex(e, k1) as u32);
            let (c, d) = ((GRID + e * EDGE + k0) as u32, (GRID + e * EDGE + k1) as u32);
            v.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    v
}

/// Farthest a vertex lies from the mesh over every `step`-th vertex (m): each vertex against its
/// place in the triangle over it, in space, so the sphere's own curve under a long facet counts.
fn mesh_error(p: &[DVec3], step: usize) -> f64 {
    let n = (EDGE - 1).div_ceil(step);
    let mut worst: f64 = 0.0;
    for qy in 0..n {
        for qx in 0..n {
            let (x0, x1, y0, y1) = (corner(qx, step), corner(qx + 1, step), corner(qy, step), corner(qy + 1, step));
            let at = |x: usize, y: usize| p[y * EDGE + x];
            let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (u, v) = ((x - x0) as f64 / (x1 - x0) as f64, (y - y0) as f64 / (y1 - y0) as f64);
                    // Triangle (a, c, b) holds u + v <= 1, (b, c, d) the rest.
                    let q = if u + v <= 1.0 {
                        a + (b - a) * u + (c - a) * v
                    } else {
                        d + (c - d) * (1.0 - u) + (b - d) * (1.0 - v)
                    };
                    worst = worst.max((at(x, y) - q).length());
                }
            }
        }
    }
    worst
}

/// Height of the drawn surface over the sphere for a cell's elevation: the sea is drawn level.
pub fn surface(elev: f64) -> f64 {
    elev.max(0.0)
}

/// The walking game's dressed ground (`World::ground`) lies on the planet's tiles. Under it a tile's
/// mesh sinks this far below the lowest dressed ground within a cell (m), so rays meet the ground.
const SINK_M: f64 = 0.3;
/// Beyond the dressed ground its wash runs on across the tiles, this far, shallower all the way (m).
const WASH_ON_M: f64 = 400.0;
/// Tiles with larger cells than this pay the dressed ground no heed (m): they are never drawn near it.
const UNDER_CELL_M: f64 = 10.0;

/// Where a tile's ground at `p` lies once the dressed ground is on it, and where its mesh goes.
fn under(w: &World, cell_m: f64, p: DVec3) -> (DVec3, DVec3) {
    let half = w.ground.half_extent();
    let site = &w.planet.site;
    let [x, y, z] = site.to_local(w.planet.radius_m(), p.into());
    let (cx, cz) = (x.clamp(-half, half), z.clamp(-half, half));
    let off = (x - cx).hypot(z - cz);
    if off >= WASH_ON_M || y.abs() > 1000.0 {
        return (p, p);
    }
    let up = DVec3::from(site.up);
    if off > 0.0 {
        let t = 1.0 - off / WASH_ON_M;
        let cut = w.ground.height(cx, cz) - w.patch.height(cx, cz);
        let q = p + up * (cut * t * t * (3.0 - 2.0 * t));
        return (q, q);
    }
    let mut low = f64::MAX;
    for a in -2..=2 {
        for b in -2..=2 {
            low = low.min(w.ground.height(x + a as f64 * 0.5 * cell_m, z + b as f64 * 0.5 * cell_m));
        }
    }
    (p + up * (w.ground.height(x, z) - y), p + up * (low - SINK_M - y))
}

/// A tile's mesh; with `world`, laid under that world's dressed ground (the walking game).
pub fn build(g: &Global, id: TileId, world: Option<&World>) -> Built {
    let t0 = Instant::now();
    let grid = tile::build(g, id);
    let side = SIDE as usize;
    let n = cube::cells_per_edge(id.level) as i64;
    let (i0, j0) = id.origin();
    let b = BORDER as i64;
    let r = g.radius_m;
    let mut pos = Vec::with_capacity(side * side);
    for y in 0..side as i64 {
        for x in 0..side as i64 {
            let (i, j) = (i0 - b + x, j0 - b + y);
            // Past a face edge the lattice unfolds onto the neighbouring face (cube::wrap).
            let c = if (0..n).contains(&i) && (0..n).contains(&j) {
                cube::Cell { face: id.face, level: id.level, i: i as u32, j: j as u32 }
            } else {
                cube::wrap(id.face, id.level, i, j)
            };
            let e = grid.elev[y as usize * side + x as usize];
            pos.push(DVec3::from(c.dir()) * (r + surface(e)));
        }
    }
    let mut drawn = pos.clone();
    let cell = std::f64::consts::FRAC_PI_2 * r / n as f64;
    if let Some(w) = world.filter(|w| w.planet.site.face == id.face && cell < UNDER_CELL_M) {
        for (p, d) in pos.iter_mut().zip(&mut drawn) {
            (*p, *d) = under(w, cell, *p);
        }
    }
    let mid = side / 2;
    let centre = pos[mid * side + mid];
    let cell_m = (pos[mid * side + mid + 1] - centre).length();
    let mut verts = Vec::with_capacity(VERTS);
    let mut inner = Vec::with_capacity(GRID);
    for y in 1..side - 1 {
        for x in 1..side - 1 {
            let k = y * side + x;
            let p = pos[k];
            let up = p.normalize();
            let mut nrm = (pos[k + 1] - pos[k - 1]).cross(pos[k + side] - pos[k - side]).normalize_or_zero();
            if nrm.dot(up) < 0.0 {
                nrm = -nrm;
            }
            // At a cube corner the unfolded lattice is not a chart; the sphere's normal stands in.
            if nrm.dot(up) < 0.2 {
                nrm = up;
            }
            let q = (drawn[k] - centre).as_vec3();
            // The normal's w carries the elevation: below zero is sea, decided per pixel.
            let e = grid.elev[k] as f32;
            verts.push(Vertex { pos: [q.x, q.y, q.z, 0.0], nrm: [nrm.x as f32, nrm.y as f32, nrm.z as f32, e] });
            inner.push(drawn[k]);
        }
    }
    // The skirt: each edge vertex again, a cell lower, with the light of the vertex it hangs under.
    for e in 0..4 {
        for k in 0..EDGE {
            let i = edge_vertex(e, k);
            let q = (inner[i] - inner[i].normalize() * cell_m - centre).as_vec3();
            verts.push(Vertex { pos: [q.x, q.y, q.z, 0.0], nrm: verts[i].nrm });
        }
    }
    let err_m = STEPS.map(|step| if step == 1 { 0.0 } else { mesh_error(&inner, step) });
    let mut samples = Vec::with_capacity(SAMPLES * SAMPLES);
    let step = (EDGE - 1) as f64 / (SAMPLES - 1) as f64;
    for sy in 0..SAMPLES {
        for sx in 0..SAMPLES {
            let (x, y) = (1 + (sx as f64 * step).round() as usize, 1 + (sy as f64 * step).round() as usize);
            samples.push(pos[y * side + x]);
        }
    }
    let top = surface(grid.elev.iter().copied().fold(f64::MIN, f64::max));
    // The cap of the sphere the tile lies in: around the mean of its samples, out to the farthest.
    let dir = samples.iter().sum::<DVec3>().normalize();
    let cap = samples.iter().map(|s| dir.dot(s.normalize()).clamp(-1.0, 1.0).acos()).fold(0.0, f64::max);
    Built { centre, verts, samples, cell_m, top, dir, cap, err_m, ms: t0.elapsed().as_secs_f64() * 1e3 }
}

#[derive(Default)]
struct Jobs {
    queue: VecDeque<TileId>,
    done: HashMap<TileId, Built>,
    stop: bool,
}

struct Shared {
    jobs: Mutex<Jobs>,
    /// Wakes workers for a job and the frame thread for a result.
    wake: Condvar,
    global: &'static Global,
    /// The world whose dressed ground lies on the tiles, in the walking game.
    world: Option<&'static World>,
}

fn worker(s: &Shared) {
    loop {
        let id = {
            let mut j = s.jobs.lock().unwrap();
            loop {
                if j.stop {
                    return;
                }
                if let Some(id) = j.queue.pop_front() {
                    break id;
                }
                j = s.wake.wait(j).unwrap();
            }
        };
        let built = build(s.global, id, s.world);
        s.jobs.lock().unwrap().done.insert(id, built);
        s.wake.notify_all();
    }
}

struct Tile {
    slot: u32,
    centre: DVec3,
    samples: Vec<DVec3>,
    cell_m: f64,
    top: f64,
    dir: DVec3,
    cap: f64,
    /// Which of STEPS its mesh has, and how far each kind's mesh strays from the samples (m).
    kind: u8,
    err_m: [f64; 4],
    /// Last frame the selection walked through this tile (it or a descendant is drawn), last
    /// frame anything wanted it (that, or a parent asked for it ahead of need), and last frame
    /// it was drawn.
    seen: u64,
    used: u64,
    drawn: u64,
}

/// One tile to draw this frame.
#[derive(Clone, Copy, Debug)]
pub struct Draw {
    pub id: TileId,
    pub slot: u32,
    pub centre: DVec3,
    /// 0xff alone; 0x02 the parent of a cross-fade, 0x01 a child in one.
    pub mask: u8,
    /// Instance flags of a fading child (common.glsl tile_fade), else 0.
    pub fade: u32,
    /// Which of STEPS its mesh has.
    pub kind: u8,
    /// All of it is over the horizon (so it is not refined).
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub resident: usize,
    pub drawn: usize,
    pub fading: usize,
    pub queued: usize,
    pub uploads: usize,
    /// Time this frame spent waiting for workers (ms), and the worst since the last reset.
    pub wait_ms: f64,
    pub wait_max_ms: f64,
    pub finest: u8,
    /// Tiles the selection wanted but no slot was free for.
    pub starved: usize,
    /// Resident tiles by kind of mesh, and tiles that took a coarser mesh than their ground asks.
    pub kinds: [usize; 4],
    pub coarsened: usize,
    /// Drawn tiles by the kind of mesh their distance asks for, and resident tiles not drawn
    /// this frame by the kind they hold.
    pub want: [usize; 4],
    pub idle: [usize; 4],
    pub build_ms_max: f64,
    pub tiles_built: u64,
}

pub struct View {
    pub cam: DVec3,
    /// The camera's velocity (m/s): tiles are chosen for where it is heading.
    pub vel: DVec3,
    /// Angle one pixel subtends (rad).
    pub px_angle: f64,
    pub frame: u64,
    /// The view jumped: bring everything it needs in now, without fades.
    pub cut: bool,
    /// Draw every tile this many levels coarser than it should be (dev, `render.planet_coarser`):
    /// the image against the normal one is the change a level makes (M2 done-when).
    pub coarser: u32,
}

pub struct Globe {
    shared: Arc<Shared>,
    workers: Vec<std::thread::JoinHandle<()>>,
    pub global: &'static Global,
    tiles: BTreeMap<TileId, Tile>,
    /// Cross-fade progress of a node's children: 1 to FADE_FRAMES; absent while the node is whole.
    split: BTreeMap<TileId, u8>,
    /// Asked for and not yet in: the tile and the frame it is due.
    queue: VecDeque<(TileId, u64)>,
    asked: BTreeSet<TileId>,
    free: Vec<u32>,
    pub stats: Stats,
    /// Tiles for the renderer: slot, kind of mesh, vertices.
    pub uploads: Vec<(u32, u8, Vec<Vertex>)>,
    /// Resident tiles whose mesh changes this frame: slot, kind. Uploads and these together are
    /// at most UPLOADS_PER_FRAME, the structures one frame builds.
    pub remesh: Vec<(u32, u8)>,
}

impl Globe {
    pub fn new(global: &'static Global) -> Globe {
        Globe::with(global, None)
    }

    /// The planet around the walking game's site, its tiles laid under the dressed ground.
    pub fn around(world: &'static World) -> Globe {
        Globe::with(&world.planet.global, Some(world))
    }

    fn with(global: &'static Global, world: Option<&'static World>) -> Globe {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).saturating_sub(2).max(1);
        let shared = Arc::new(Shared { jobs: Mutex::default(), wake: Condvar::new(), global, world });
        let workers = (0..threads)
            .map(|k| {
                let s = shared.clone();
                std::thread::Builder::new()
                    .name(format!("globe-tile-{k}"))
                    .spawn(move || worker(&s))
                    .expect("spawn tile worker")
            })
            .collect();
        let mut g = Globe {
            shared,
            workers,
            global,
            tiles: BTreeMap::new(),
            split: BTreeMap::new(),
            queue: VecDeque::new(),
            asked: BTreeSet::new(),
            free: (0..SLOTS as u32).rev().collect(),
            stats: Stats::default(),
            uploads: Vec::new(),
            remesh: Vec::new(),
        };
        // The six faces are in before the first frame and never leave: there is always a parent.
        for f in 0..6u8 {
            g.ask(TileId::root(f), 0);
        }
        // No camera yet: the roots take full meshes, and the first frames' views remesh them.
        let none = View { cam: DVec3::ZERO, vel: DVec3::ZERO, px_angle: 0.0, frame: 0, cut: true, coarser: 0 };
        g.receive(&none, true);
        g
    }

    fn ask(&mut self, id: TileId, due: u64) {
        if self.asked.insert(id) {
            self.queue.push_back((id, due));
            self.shared.jobs.lock().unwrap().queue.push_back(id);
            self.shared.wake.notify_all();
        }
    }

    /// Wait for a tile a worker is building.
    fn take(&mut self, id: TileId) -> Built {
        let t0 = Instant::now();
        let mut j = self.shared.jobs.lock().unwrap();
        let b = loop {
            if let Some(b) = j.done.remove(&id) {
                break b;
            }
            j = self.shared.wake.wait(j).unwrap();
        };
        drop(j);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        self.stats.wait_ms += ms;
        self.stats.build_ms_max = self.stats.build_ms_max.max(b.ms);
        self.stats.tiles_built += 1;
        b
    }

    /// A slot for a new tile: a free one, else the least recently needed tile's, if one has been
    /// out of the selection and off the GPU's frames in flight for two frames.
    fn slot(&mut self, frame: u64) -> Option<u32> {
        if let Some(s) = self.free.pop() {
            return Some(s);
        }
        let victim = self
            .tiles
            .iter()
            .filter(|(id, t)| id.level > 0 && t.seen + 2 <= frame && t.drawn + 2 <= frame)
            .min_by_key(|(id, t)| (t.used, **id))
            .map(|(id, _)| *id)?;
        self.split.remove(&victim);
        Some(self.tiles.remove(&victim).unwrap().slot)
    }

    /// Nearest distance from the camera, now or LEAD_FETCH_S ahead, to any of a tile's ground
    /// (m): the nearest sample less the farthest any ground lies from its nearest sample.
    fn nearest_m(samples: &[DVec3], cell_m: f64, v: &View) -> f64 {
        let ahead = v.cam + v.vel * LEAD_FETCH_S;
        let d2 = samples
            .iter()
            .map(|s| (*s - v.cam).length_squared().min((*s - ahead).length_squared()))
            .fold(f64::MAX, f64::min);
        // Samples lie 16 cells apart: any ground is within 12 cells (and its relief) of one.
        (d2.sqrt() - 12.0 * cell_m).max(0.0)
    }

    /// The coarsest mesh that strays at most `share` of MESH_ERR_PX from the tile's samples as
    /// seen from the camera, now or ahead (M2: no drawn tile more than a pixel from its finest
    /// version). By distance, not by the nearest the tile could be drawn from: at 3840 x 2060 that
    /// asked for full meshes on far more tiles than the GPU holds, and the rest went coarser
    /// than any rule (up to 4 px off, flying low over hills).
    fn mesh_for(err_m: &[f64; 4], near_m: f64, v: &View, share: f64) -> usize {
        let tol = share * MESH_ERR_PX * v.px_angle * near_m;
        (0..4).rev().find(|&k| err_m[k] <= tol).unwrap_or(0)
    }

    /// Take in the tiles that are due, up to the frame's budget (all of them on a cut).
    fn receive(&mut self, v: &View, all: bool) {
        let frame = v.frame;
        while let Some(&(id, due)) = self.queue.front() {
            if !all && (due > frame || self.uploads.len() >= UPLOADS_PER_FRAME) {
                break;
            }
            let Some(slot) = self.slot(frame) else {
                self.stats.starved += 1;
                break;
            };
            self.queue.pop_front();
            self.asked.remove(&id);
            let b = self.take(id);
            let near = Self::nearest_m(&b.samples, b.cell_m, v);
            let mut want = Self::mesh_for(&b.err_m, near, v, 1.0);
            let mut counts = [0usize; 4];
            for t in self.tiles.values() {
                counts[t.kind as usize] += 1;
            }
            while counts[want] >= KIND_MAX[want] {
                want += 1;
                self.stats.coarsened += 1;
            }
            self.tiles.insert(
                id,
                Tile {
                    slot,
                    centre: b.centre,
                    samples: b.samples,
                    cell_m: b.cell_m,
                    top: b.top,
                    dir: b.dir,
                    cap: b.cap,
                    kind: want as u8,
                    err_m: b.err_m,
                    // In use from the frame it arrives: its structure is built in this frame's
                    // commands, so `slot` must not hand it out again before then (it did, with
                    // every slot taken, and one structure was built twice in one batch: a GPU hang).
                    seen: frame,
                    used: frame,
                    drawn: frame,
                },
            );
            self.uploads.push((slot, want as u8, b.verts));
        }
    }

    /// How far a tile is past its split: its cell size in pixels at its nearest sample over K_PX
    /// (above 1 it splits). Now or LEAD_FADE_S ahead, whichever is more; the same with
    /// LEAD_FETCH_S; and whether all of it is over the horizon.
    fn measure(&self, t: &Tile, v: &View) -> (f64, f64, bool) {
        let (fade, fetch) = (v.cam + v.vel * LEAD_FADE_S, v.cam + v.vel * LEAD_FETCH_S);
        let mut d2 = [f64::MAX; 3];
        for s in &t.samples {
            d2[0] = d2[0].min((*s - v.cam).length_squared());
            d2[1] = d2[1].min((*s - fade).length_squared());
            d2[2] = d2[2].min((*s - fetch).length_squared());
        }
        // Over the horizon: seen from the planet's centre, the camera sees ground at height h out
        // to acos(r / |cam|) + acos(r / (r + h)) from its own direction, r being a sphere no
        // ground lies under. The tile is hidden when its whole cap is farther round than that.
        let r = self.global.radius_m - HORIZON_MARGIN_M;
        let cam_r = v.cam.length();
        let round = (t.dir.dot(v.cam) / cam_r).clamp(-1.0, 1.0).acos() - t.cap;
        let reach = (r / cam_r).min(1.0).acos() + (r / (self.global.radius_m + t.top)).min(1.0).acos();
        let hidden = round > reach;
        let k = K_PX * (1u32 << v.coarser.min(8)) as f64;
        let past = |d2: f64| t.cell_m / (d2.sqrt().max(1e-3) * v.px_angle) / k;
        let now = past(d2[0]).max(past(d2[1]));
        (now, now.max(past(d2[2])), hidden)
    }

    fn visit(&mut self, id: TileId, v: &View, out: &mut Vec<Draw>, changed: &mut bool) {
        let (px, ahead, hidden, whole) = {
            let t = self.tiles.get_mut(&id).expect("a visited tile is resident");
            (t.seen, t.used) = (v.frame, v.frame);
            let whole = Draw { id, slot: t.slot, centre: t.centre, mask: 0xff, fade: 0, kind: t.kind, hidden: false };
            let (px, ahead, hidden) = self.measure(&self.tiles[&id], v);
            (px, ahead, hidden, Draw { hidden, ..whole })
        };
        let can = id.level < MAX_LEVEL && !hidden;
        let s = self.split.get(&id).copied().unwrap_or(0);
        if s == 0 {
            if can && ahead > 1.0 {
                let mut all = true;
                for c in id.children() {
                    match self.tiles.get_mut(&c) {
                        Some(t) => t.used = v.frame,
                        None => {
                            all = false;
                            self.ask(c, if v.cut { v.frame } else { v.frame + DELAY_FRAMES });
                        }
                    }
                }
                if !all && v.cut {
                    *changed = true;
                }
                if all && px > 1.0 {
                    self.split.insert(id, if v.cut { FADE_FRAMES } else { 1 });
                    *changed = true;
                    // The children are part of the picture from here on: not to be given away.
                    for c in id.children() {
                        self.tiles.get_mut(&c).unwrap().seen = v.frame;
                    }
                }
            }
            if self.split.get(&id) == Some(&FADE_FRAMES) {
                // A cut: the children are drawn at once.
                for c in id.children() {
                    self.visit(c, v, out, changed);
                }
            } else {
                out.push(whole);
            }
            return;
        }
        let keep = can && px > MERGE;
        if s < FADE_FRAMES {
            // Mid-fade: the children are whole tiles, drawn with the parent under them.
            let s2 = match (v.cut, keep) {
                (true, true) => FADE_FRAMES,
                (true, false) => 0,
                (false, true) => s + 1,
                (false, false) => s - 1,
            };
            if s2 == 0 {
                self.split.remove(&id);
                out.push(whole);
                return;
            }
            self.split.insert(id, s2);
            let ramp = (s2 as u32 * 255) / FADE_FRAMES as u32;
            for c in id.children() {
                let t = self.tiles.get_mut(&c).expect("a fading child is resident");
                (t.seen, t.used) = (v.frame, v.frame);
                let (mask, fade) = if s2 == FADE_FRAMES { (0xff, 0) } else { (0x01, 4 | 8 | ramp << 8) };
                out.push(Draw { id: c, slot: t.slot, centre: t.centre, mask, fade, kind: t.kind, hidden: false });
            }
            if s2 < FADE_FRAMES {
                out.push(Draw { mask: 0x02, ..whole });
            }
            return;
        }
        let mut deeper = false;
        for c in id.children() {
            self.visit(c, v, out, changed);
            deeper |= self.split.contains_key(&c);
        }
        if !keep && !deeper {
            // Merge: fade the children out from the next frame (they are whole now).
            if v.cut {
                self.split.remove(&id);
                *changed = true;
            } else {
                self.split.insert(id, FADE_FRAMES - 1);
            }
        }
    }

    /// Choose this frame's tiles. Leaves the new tiles' vertices in `uploads` for the renderer.
    pub fn update(&mut self, v: &View) -> Vec<Draw> {
        self.stats.wait_ms = 0.0;
        self.stats.starved = 0;
        self.stats.coarsened = 0;
        self.receive(v, false);
        let mut out = Vec::new();
        for _ in 0..64 {
            out.clear();
            let mut changed = false;
            for f in 0..6u8 {
                self.visit(TileId::root(f), v, &mut out, &mut changed);
            }
            if !(v.cut && changed) {
                break;
            }
            self.receive(v, true);
        }
        for d in &out {
            self.tiles.get_mut(&d.id).unwrap().drawn = v.frame;
        }
        self.remesh_drawn(v, &mut out);
        let st = &mut self.stats;
        st.resident = self.tiles.len();
        st.kinds = [0; 4];
        for t in self.tiles.values() {
            st.kinds[t.kind as usize] += 1;
        }
        st.drawn = out.len();
        st.fading = out.iter().filter(|d| d.mask == 0x01).count();
        st.queued = self.queue.len();
        st.uploads = self.uploads.len();
        st.wait_max_ms = st.wait_max_ms.max(st.wait_ms);
        st.finest = out.iter().map(|d| d.id.level).max().unwrap_or(0);
        out
    }

    /// Meshes follow the camera: a drawn tile whose mesh would stray over MESH_ERR_PX from where
    /// the camera is or will be gets a finer one, nearest first; one far enough for a coarser mesh
    /// gives its fine one up, farthest first, drawn or not. Only the structure is rebuilt (the vertices stay),
    /// in this frame's commands before the top level, within what is left of the frame's builds.
    fn remesh_drawn(&mut self, v: &View, out: &mut [Draw]) {
        self.remesh.clear();
        let budget = UPLOADS_PER_FRAME.saturating_sub(self.uploads.len());
        if budget == 0 {
            return;
        }
        let mut counts = [0usize; 4];
        for t in self.tiles.values() {
            counts[t.kind as usize] += 1;
        }
        let mut finer = Vec::new();
        let mut coarser = Vec::new();
        let mut seen = BTreeSet::new();
        self.stats.want = [0; 4];
        self.stats.idle = [0; 4];
        // Tiles held but not drawn (children asked ahead, ground left behind) give up meshes
        // finer than their distance asks for too: at 3840 x 2060 they held 283 of the 320 full ones.
        for (id, t) in self.tiles.iter().filter(|(_, t)| t.drawn != v.frame) {
            self.stats.idle[t.kind as usize] += 1;
            if t.kind < 3 && !self.uploads.iter().any(|u| u.0 == t.slot) {
                // A split tile (its children drawn instead) needs no fine mesh until a merge
                // draws it again, and then this pass gives it one in that frame, nearest first.
                // Over hills even its merge distance asks for a full mesh, which held 331 of them.
                let near = Self::nearest_m(&t.samples, t.cell_m, v);
                let room =
                    if self.split.contains_key(id) { 3 } else { Self::mesh_for(&t.err_m, near, v, COARSEN_SHARE) };
                if room > t.kind as usize {
                    coarser.push((near, *id, room));
                }
            }
        }
        for d in out.iter() {
            if !seen.insert(d.id) {
                continue;
            }
            let t = &self.tiles[&d.id];
            // A tile that arrived this frame was meshed for this view, and its structure is
            // already among this frame's builds.
            if self.uploads.iter().any(|u| u.0 == t.slot) {
                continue;
            }
            let near = Self::nearest_m(&t.samples, t.cell_m, v);
            let k = t.kind as usize;
            let need = Self::mesh_for(&t.err_m, near, v, 1.0);
            self.stats.want[need] += 1;
            if need < k {
                finer.push((near, d.id, need));
            } else {
                let room = Self::mesh_for(&t.err_m, near, v, COARSEN_SHARE);
                if room > k {
                    coarser.push((near, d.id, room));
                }
            }
        }
        finer.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        coarser.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut changes = Vec::new();
        for (_, id, mut want) in finer {
            if changes.len() >= budget {
                break;
            }
            let k = self.tiles[&id].kind as usize;
            while want < k && counts[want] >= KIND_MAX[want] {
                want += 1;
                self.stats.coarsened += 1;
            }
            if want < k {
                counts[k] -= 1;
                counts[want] += 1;
                changes.push((id, want));
            }
        }
        for (_, id, want) in coarser {
            if changes.len() >= budget {
                break;
            }
            let k = self.tiles[&id].kind as usize;
            counts[k] -= 1;
            counts[want] += 1;
            changes.push((id, want));
        }
        for (id, want) in changes {
            let t = self.tiles.get_mut(&id).unwrap();
            t.kind = want as u8;
            self.remesh.push((t.slot, want as u8));
            for d in out.iter_mut().filter(|d| d.id == id) {
                d.kind = want as u8;
            }
        }
    }

    pub fn reset_stats(&mut self) {
        self.stats.wait_max_ms = 0.0;
        self.stats.build_ms_max = 0.0;
        self.stats.tiles_built = 0;
    }

    /// What decides the next frames, for state checkpoints: the tiles held and the fades under way.
    pub fn hash_into(&self, h: &mut crate::hash::StableHasher) {
        for (id, t) in &self.tiles {
            h.u64(id.key());
            h.u64(t.slot as u64);
            h.u64(t.kind as u64);
        }
        for (id, s) in &self.split {
            h.u64(id.key());
            h.u64(*s as u64);
        }
        for (id, due) in &self.queue {
            h.u64(id.key());
            h.u64(*due);
        }
    }
}

impl Drop for Globe {
    fn drop(&mut self) {
        self.shared.jobs.lock().unwrap().stop = true;
        self.shared.wake.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(cam: DVec3, frame: u64, cut: bool) -> View {
        View { cam, vel: DVec3::ZERO, px_angle: 2.0 * (32.5f64.to_radians()).tan() / 1440.0, frame, cut, coarser: 0 }
    }

    #[test]
    fn neighbours_share_their_edge_vertices() {
        let g = Global::generate(2);
        // Two tiles side by side, and two across a face edge.
        let a = build(&g, TileId { face: 4, level: 3, x: 2, y: 5 }, None);
        let b = build(&g, TileId { face: 4, level: 3, x: 3, y: 5 }, None);
        let world = |t: &Built, x: usize, y: usize| {
            let v = t.verts[y * EDGE + x];
            t.centre + DVec3::new(v.pos[0] as f64, v.pos[1] as f64, v.pos[2] as f64)
        };
        for y in 0..EDGE {
            // a's last two columns are b's first two.
            for k in 0..2 {
                let d = (world(&a, EDGE - 2 + k, y) - world(&b, k, y)).length();
                assert!(d < 0.5, "row {y}: {d} m apart");
            }
        }
    }

    #[test]
    fn a_cut_brings_in_everything_and_never_leaves_a_hole() {
        let g: &'static Global = Box::leak(Box::new(Global::generate(1)));
        let r = g.radius_m;
        let mut globe = Globe::new(g);
        // From orbit: every root or its descendants drawn, each exactly once.
        let d = globe.update(&view(DVec3::new(0.3, 0.5, 0.8).normalize() * (r * 3.2), 1, true));
        let area: f64 = d.iter().map(|t| 0.25f64.powi(t.id.level as i32)).sum();
        assert!((area - 6.0).abs() < 1e-9, "the drawn tiles cover the cube once: {area}");
        assert!(d.iter().all(|t| t.mask == 0xff));
        // Down to 2 km: the ground under the camera is at a fine level, the cover still whole.
        globe.uploads.clear();
        let cam = DVec3::new(0.3, 0.5, 0.8).normalize() * (r + 9000.0);
        let d = globe.update(&view(cam, 2, true));
        let area: f64 = d.iter().map(|t| 0.25f64.powi(t.id.level as i32)).sum();
        assert!((area - 6.0).abs() < 1e-9, "{area}");
        assert!(globe.stats.finest >= 9, "finest level {}", globe.stats.finest);
        assert!(d.len() < SLOTS / 2, "{} tiles drawn", d.len());
    }

    /// With every slot taken (a 4K window low over the ground), a slot is never handed out again
    /// while a frame in flight may still read it: not in the frame it was filled, and not while
    /// the last frame (which may still be on the GPU) draws it. Reusing one in its own frame built one structure twice in one
    /// batch, which corrupted it and hung the GPU (playtest-9 at 3840 x 2060).
    #[test]
    fn a_full_pool_never_reuses_a_slot_in_flight() {
        let g: &'static Global = Box::leak(Box::new(Global::generate(1)));
        let r = g.radius_m;
        let mut globe = Globe::new(g);
        let dir = DVec3::new(0.3, 0.5, 0.8).normalize();
        let px_angle = 2.0 * (32.5f64.to_radians()).tan() / 4320.0;
        let at = |f: u64| dir * (r + 2.0e6 * 0.985f64.powi(f as i32));
        globe.update(&View { cam: at(1), vel: DVec3::ZERO, px_angle, frame: 1, cut: true, coarser: 0 });
        globe.uploads.clear();
        let mut last: BTreeSet<u32> = BTreeSet::new();
        let mut most = 0;
        for f in 2..500u64 {
            let vel = (at(f + 1) - at(f)) * 60.0;
            let d = globe.update(&View { cam: at(f), vel, px_angle, frame: f, cut: false, coarser: 0 });
            let up: Vec<u32> = globe.uploads.drain(..).map(|(s, _, _)| s).collect();
            let unique: BTreeSet<u32> = up.iter().copied().collect();
            assert_eq!(unique.len(), up.len(), "frame {f}: a slot filled twice in one frame");
            for s in &unique {
                assert!(!last.contains(s), "frame {f}: slot {s} refilled while the last frame draws it");
            }
            last = d.iter().map(|t| t.slot).collect();
            most = most.max(globe.stats.resident);
        }
        assert_eq!(most, SLOTS, "the pool must fill for this test to mean anything");
    }

    #[test]
    fn a_split_fades_in_after_the_delay_with_the_parent_under_it() {
        let g: &'static Global = Box::leak(Box::new(Global::generate(1)));
        let r = g.radius_m;
        let mut globe = Globe::new(g);
        let dir = DVec3::new(0.3, 0.5, 0.8).normalize();
        globe.update(&view(dir * (r * 3.2), 1, true));
        globe.uploads.clear();
        // Move closer without a cut: nothing changes at once, then children fade in over their parents.
        let cam = dir * (r * 1.9);
        let d = globe.update(&view(cam, 2, false));
        assert!(d.iter().all(|t| t.mask == 0xff), "no tile is swapped in the frame it is asked for");
        let mut seen_fade = false;
        for f in 3..200 {
            globe.uploads.clear();
            let d = globe.update(&view(cam, f, false));
            let area: f64 = d.iter().filter(|t| t.mask != 0x01).map(|t| 0.25f64.powi(t.id.level as i32)).sum();
            assert!((area - 6.0).abs() < 1e-9, "frame {f}: whole tiles and fading parents cover the cube: {area}");
            let kids: f64 = d.iter().filter(|t| t.mask == 0x01).map(|t| 0.25f64.powi(t.id.level as i32)).sum();
            let parents: f64 = d.iter().filter(|t| t.mask == 0x02).map(|t| 0.25f64.powi(t.id.level as i32)).sum();
            assert!((kids - parents).abs() < 1e-9, "frame {f}: fading children lie over fading parents");
            seen_fade |= kids > 0.0;
            assert!(globe.uploads.len() <= UPLOADS_PER_FRAME);
        }
        assert!(seen_fade);
        let d = globe.update(&view(cam, 200, false));
        assert!(d.iter().all(|t| t.mask == 0xff), "the fades end");
    }

    /// Meshes follow the camera (M2, 4K low over hills): down to about 20 m over seed 1's hills at
    /// 3840 x 2060, every drawn tile's mesh is within MESH_ERR_PX of its samples at its distance
    /// once the camera has held still a few frames, no frame builds more structures than it can,
    /// and no slot is both filled and remeshed in one frame.
    #[test]
    fn meshes_follow_the_camera_within_half_a_pixel() {
        let g: &'static Global = Box::leak(Box::new(Global::generate(1)));
        let r = g.radius_m;
        let mut globe = Globe::new(g);
        // 16 N 172 E: hills of about 1,450 m.
        let dir = crate::flight::dir_of(16.0, 172.0);
        let px_angle = 2.0 * (32.5f64.to_radians()).tan() / 2060.0;
        let at = |f: u64| dir * (r + 1460.0 + 2.0e5 * 0.96f64.powi(f as i32));
        let v = |f: u64, vel: DVec3| View { cam: at(f), vel, px_angle, frame: f, cut: f == 1, coarser: 0 };
        globe.update(&v(1, DVec3::ZERO));
        globe.uploads.clear();
        globe.remesh.clear();
        let mut remeshed = 0;
        for f in 2..240u64 {
            let d = globe.update(&v(f, (at(f + 1) - at(f)) * 60.0));
            let up: BTreeSet<u32> = globe.uploads.drain(..).map(|(s, _, _)| s).collect();
            let re: Vec<u32> = globe.remesh.drain(..).map(|(s, _)| s).collect();
            assert!(up.len() + re.len() <= UPLOADS_PER_FRAME, "frame {f}: {} + {} builds", up.len(), re.len());
            assert!(re.iter().all(|s| !up.contains(s)), "frame {f}: a slot filled and remeshed at once");
            remeshed += re.len();
            assert!(!d.is_empty());
        }
        assert!(remeshed > 0, "the descent must change some meshes for this test to mean anything");
        // Hold still: the remaining changes go through within the frame budget.
        let still = |f: u64| View { cam: at(239), vel: DVec3::ZERO, px_angle, frame: f, cut: false, coarser: 0 };
        let mut d = Vec::new();
        for f in 240..300u64 {
            d = globe.update(&still(f));
            globe.uploads.clear();
            globe.remesh.clear();
        }
        let v = still(300);
        let mut worst: f64 = 0.0;
        for t in &d {
            let tile = &globe.tiles[&t.id];
            let near = Globe::nearest_m(&tile.samples, tile.cell_m, &v);
            let px = tile.err_m[t.kind as usize] / (near.max(1e-3) * px_angle);
            worst = worst.max(px);
        }
        assert_eq!(globe.stats.coarsened, 0, "no tile is held coarser by the caps");
        assert!(worst <= MESH_ERR_PX, "a drawn mesh strays {worst:.2} px from its samples");
    }
}

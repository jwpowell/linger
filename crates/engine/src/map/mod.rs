//! M1 map: a development view of the whole planet that zooms from planet scale to 10 m. Tiles come
//! from `planet::tile` on worker threads and are cached on the GPU; the shader draws each pixel
//! from the finest resident tile, so the parent shows until the child arrives and the view never
//! has a hole. Threads only decide when a tile is built, never what it holds (I1, P4). The map
//! changes no world state, so nothing here goes through the session log (I8 is untouched).

pub mod app;
pub mod gpu;
pub mod view;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, unbounded};
use linger_planet::Global;
use linger_planet::cascade::Grid;
use linger_planet::tile::{self, SIDE, TileId};
use serde_json::{Value, json};

use gpu::{HEADER, MapGpu, PixelStats, SLOTS, TABLE};
use view::View;

const EMPTY: u64 = u64::MAX;
/// Mean level-0 cell edge (m): a quarter of the circumference over 128 cells.
const CELL0_M: f64 = 78_200.0;
/// Pixels beyond the window edge whose tiles are fetched ahead of a pan.
const PREFETCH_MARGIN_PX: f64 = 256.0;
/// Tiles of this level and coarser (510 of them) are built once per planet and never evicted, so a
/// view from the top of the map is sharp wherever it jumps (M1: "jumps between places seen from
/// high altitude show no visible delay"), and any other jump starts from cells 10 km wide.
const PIN_LEVEL: u8 = 3;

struct Queue {
    jobs: Vec<TileId>,
    /// Taken by a worker and not yet received: never queued twice.
    taken: HashSet<TileId>,
    epoch: u64,
    global: Arc<Global>,
    stop: bool,
}

struct Built {
    id: TileId,
    epoch: u64,
    grid: Packed,
    ms: f64,
    started: Instant,
}

struct Resident {
    slot: u32,
    used: u64,
}

/// IEEE half-precision bits of a value, as GLSL `unpackHalf2x16` reads them (display only:
/// rounds toward zero, flushes subnormals, saturates).
fn half(x: f64) -> u32 {
    let b = (x as f32).to_bits();
    let sign = (b >> 16) & 0x8000;
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    if exp <= 0 {
        return sign;
    }
    if exp >= 31 {
        return sign | 0x7bff;
    }
    sign | (exp as u32) << 10 | (b >> 13) & 0x3ff
}

/// A tile as the GPU holds it, made on the worker that built it: heights relative to the tile's
/// mean in f32, and the other layers packed three words a sample (as map.comp reads them).
struct Packed {
    base: f32,
    rel: Vec<f32>,
    layers: Vec<u32>,
}

impl Packed {
    fn new(grid: &Grid, seed: u64) -> Packed {
        let n = (SIDE * SIDE) as usize;
        let base = (grid.elev.iter().sum::<f64>() / n as f64) as f32;
        let rel = grid.elev.iter().map(|&e| (e - base as f64) as f32).collect();
        let mut layers = Vec::with_capacity(n * 3);
        let cells = linger_planet::cube::cells_per_edge(grid.level) as i64;
        for k in 0..n {
            let t = linger_planet::global::temperature_at(grid.tsl[k], grid.elev[k]);
            let biome = linger_planet::global::biome_of(t, grid.rain[k], grid.elev[k]);
            // Temperature to 1/8 °C from -70 °C (10 bits), and the drainage class: how many
            // cells' rain a cell carries (discharge over the rain on one cell of this level), in
            // half-doublings (6 bits), for a channel's width at any zoom.
            let tq = ((t + 70.0) * 8.0).round().clamp(0.0, 1023.0) as u32;
            let d = grid.drain[k];
            let dq = if linger_planet::river::drains(d) {
                let cell_m = CELL0_M / (1u64 << grid.level) as f64;
                let own = grid.rain[k].max(10.0) * 1e-3 * cell_m * cell_m;
                (2.0 * (grid.q[k] / own).max(1.0).log2()).round().min(63.0) as u32
            } else {
                0
            };
            layers.push(half(grid.uplift[k]) | tq << 16 | dq << 26);
            // Drainage: the bit and the direction out (a river cell drains the way it flows);
            // rivers: the bit and a discharge class (doublings above the threshold, 3 bits).
            let r = grid.river[k];
            let rq = if linger_planet::river::is_river(r) {
                1 | ((grid.flow[k] / linger_planet::river::RIVER_MIN_DISCHARGE).max(1.0).log2().min(7.0) as u32) << 1
            } else {
                0
            };
            let drain =
                if linger_planet::river::drains(d) { 1 | (linger_planet::river::out_dir(d) as u32) << 1 } else { 0 };
            layers.push(
                half(grid.rain[k])
                    | (grid.plate[k] as u32 & 0x1f) << 16
                    | (biome as u32) << 21
                    | drain << 25
                    | rq << 28,
            );
            // Channel curves (decision 0025): the exit crossing and the main entry in the cell's
            // own frame, and the entries (heads carry too little water to be drawn). Only for cells on the tile's face with
            // their neighbours in the tile (the shader skips the rest).
            let (i, j) = (grid.i0 + (k % grid.w) as i64, grid.j0 + (k / grid.w) as i64);
            let inside = (0..cells).contains(&i) && (0..cells).contains(&j);
            let edge = k % grid.w == 0 || k / grid.w == 0 || k % grid.w == grid.w - 1 || k / grid.w == grid.h - 1;
            let ci = if inside && !edge { grid.cell_in(seed, i, j) } else { None };
            let mut z = 0u32;
            if let Some(c) = ci {
                // Position along the edge in 63rds (6 bits), lean in 15ths from -1 (5 bits).
                let s6 = |s: f64| (s * 63.0).round().clamp(0.0, 63.0) as u32;
                let l5 = |l: f64| (l * 15.0 + 15.0).round().clamp(0.0, 31.0) as u32;
                z = s6(c.exit.s) | l5(c.exit.lean) << 6;
                if let Some((m, e)) = c.main {
                    z |= s6(e.s) << 11 | l5(e.lean) << 17 | (m as u32) << 22 | 1 << 24;
                }
                for (d, e) in c.entries.iter().enumerate() {
                    if e.is_some() {
                        z |= 1 << (25 + d);
                    }
                }
            }
            layers.push(z);
        }
        Packed { base, rel, layers }
    }
}

/// What the map shows (M1: "They can switch the layer shown").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Relief,
    Plates,
    Uplift,
    Temperature,
    Rainfall,
    Biomes,
    Rivers,
    Channels,
}

impl Layer {
    pub const ALL: [Layer; 8] = [
        Layer::Relief,
        Layer::Plates,
        Layer::Uplift,
        Layer::Temperature,
        Layer::Rainfall,
        Layer::Biomes,
        Layer::Rivers,
        Layer::Channels,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Layer::Relief => "relief",
            Layer::Plates => "plates",
            Layer::Uplift => "uplift",
            Layer::Temperature => "temperature",
            Layer::Rainfall => "rainfall",
            Layer::Biomes => "biomes",
            Layer::Rivers => "rivers",
            Layer::Channels => "channels",
        }
    }

    pub fn parse(s: &str) -> Option<Layer> {
        Layer::ALL.into_iter().find(|l| l.name() == s)
    }

    /// The next layer (or the previous with `back`).
    pub fn step(self, back: bool) -> Layer {
        let i = Layer::ALL.iter().position(|&l| l == self).unwrap();
        let n = Layer::ALL.len();
        Layer::ALL[if back { (i + n - 1) % n } else { (i + 1) % n }]
    }
}

/// Tiles asked for, being built and resident, and the workers that build them.
pub struct Tiles {
    shared: Arc<(Mutex<Queue>, Condvar)>,
    done: Receiver<Built>,
    workers: Vec<std::thread::JoinHandle<()>>,
    pub global: Arc<Global>,
    epoch: u64,
    requested: HashMap<TileId, Instant>,
    resident: HashMap<TileId, Resident>,
    free: Vec<u32>,
    /// Tiles uploaded since the last frame: when first asked for, when a worker took them.
    arrived: Vec<(Instant, Instant)>,
    build_ms: Vec<f64>,
    wanted_prev: HashSet<TileId>,
    prefetch: HashSet<TileId>,
    /// Tiles of PIN_LEVEL and coarser not yet resident.
    pins: Vec<TileId>,
}

/// Every tile of levels 1 to PIN_LEVEL, coarsest first (the roots are built with the planet).
fn pins() -> Vec<TileId> {
    let mut v = Vec::new();
    for level in 1..=PIN_LEVEL {
        let n = TileId::tiles_per_edge(level);
        for face in 0..6u8 {
            for y in 0..n {
                for x in 0..n {
                    v.push(TileId { face, level, x, y });
                }
            }
        }
    }
    v
}

impl Tiles {
    pub fn new(global: Global, threads: usize, g: &mut MapGpu) -> Self {
        let global = Arc::new(global);
        let shared = Arc::new((
            Mutex::new(Queue {
                jobs: Vec::new(),
                taken: HashSet::new(),
                epoch: 0,
                global: global.clone(),
                stop: false,
            }),
            Condvar::new(),
        ));
        let (tx, rx) = unbounded();
        let workers = (0..threads)
            .map(|k| {
                let (shared, tx): (Arc<(Mutex<Queue>, Condvar)>, Sender<Built>) = (shared.clone(), tx.clone());
                std::thread::Builder::new()
                    .name(format!("map-tile-{k}"))
                    .spawn(move || worker(&shared, &tx))
                    .expect("spawn tile worker")
            })
            .collect();
        let mut t = Tiles {
            shared,
            done: rx,
            workers,
            global,
            epoch: 0,
            requested: HashMap::new(),
            resident: HashMap::new(),
            free: (0..SLOTS as u32).rev().collect(),
            arrived: Vec::new(),
            build_ms: Vec::new(),
            wanted_prev: HashSet::new(),
            prefetch: HashSet::new(),
            pins: pins(),
        };
        t.build_roots(g);
        t
    }

    fn build_roots(&mut self, g: &mut MapGpu) {
        for f in 0..6u8 {
            let id = TileId::root(f);
            let grid = tile::build(&self.global, id);
            self.upload(id, &Packed::new(&grid, self.global.seed), g, 0);
        }
    }

    /// Start over with a new planet. Root tiles (one per face) are built at once, so the view has
    /// something to draw from the first frame.
    pub fn regenerate(&mut self, global: Global, g: &mut MapGpu) {
        self.global = Arc::new(global);
        self.epoch += 1;
        {
            let mut q = self.shared.0.lock().unwrap();
            q.jobs.clear();
            q.taken.clear();
            q.epoch = self.epoch;
            q.global = self.global.clone();
        }
        self.requested.clear();
        self.resident.clear();
        self.free = (0..SLOTS as u32).rev().collect();
        self.arrived.clear();
        self.wanted_prev.clear();
        self.prefetch.clear();
        self.pins = pins();
        self.build_roots(g);
    }

    /// Ask for exactly these tiles this frame, most wanted first, then `prefetch` (tiles the view
    /// is likely to want next) behind them. Tiles no longer asked for leave the queue (a tile
    /// already being built still lands). Call before `receive`, so eviction spares what is drawn.
    pub fn want(&mut self, wanted: &[TileId], prefetch: &[TileId], frame: u64, now: Instant) {
        let (lock, cv) = &*self.shared;
        let mut q = lock.lock().unwrap();
        let mut jobs = Vec::new();
        let set: HashSet<TileId> = wanted.iter().copied().collect();
        self.requested.retain(|id, _| set.contains(id));
        for &id in wanted {
            let fresh = !self.wanted_prev.contains(&id);
            if let Some(r) = self.resident.get_mut(&id) {
                r.used = frame;
                if fresh {
                    // Already here when first wanted (prefetched or kept): on screen this frame.
                    self.arrived.push((now, now));
                }
                continue;
            }
            self.requested.entry(id).or_insert(now);
            if !q.taken.contains(&id) {
                jobs.push(id);
            }
        }
        self.wanted_prev = set;
        // Resident ancestors of what is drawn stay too: they are what shows while children build.
        for &id in wanted {
            let mut p = id.parent();
            while let Some(t) = p {
                if let Some(r) = self.resident.get_mut(&t) {
                    if r.used == frame {
                        break;
                    }
                    r.used = frame;
                }
                p = t.parent();
            }
        }
        // After what the view draws, before what it may draw next: the pinned levels.
        self.pins.retain(|id| !self.resident.contains_key(id));
        for &id in &self.pins {
            if !self.requested.contains_key(&id) && !q.taken.contains(&id) {
                jobs.push(id);
            }
        }
        self.prefetch.clear();
        for &id in prefetch {
            if let Some(r) = self.resident.get_mut(&id) {
                r.used = r.used.max(frame.saturating_sub(1));
            } else if !self.requested.contains_key(&id) {
                self.prefetch.insert(id);
                if !q.taken.contains(&id) {
                    jobs.push(id);
                }
            }
        }
        q.jobs = jobs;
        drop(q);
        cv.notify_all();
    }

    /// Take finished tiles into the atlas.
    pub fn receive(&mut self, g: &mut MapGpu, frame: u64) {
        while let Ok(b) = self.done.try_recv() {
            if b.epoch != self.epoch {
                continue;
            }
            self.shared.0.lock().unwrap().taken.remove(&b.id);
            self.build_ms.push(b.ms);
            if self.resident.contains_key(&b.id) {
                continue;
            }
            let Some(t0) = self.requested.remove(&b.id) else {
                // Prefetched, or no longer wanted: keep it (prefetched ones may evict older tiles,
                // never ones drawn this frame), it is likely wanted soon.
                if b.id.level <= PIN_LEVEL || self.prefetch.contains(&b.id) || !self.free.is_empty() {
                    self.upload(b.id, &b.grid, g, frame.saturating_sub(1));
                }
                continue;
            };
            if self.upload(b.id, &b.grid, g, frame) {
                self.arrived.push((t0, b.started));
            }
        }
    }

    fn upload(&mut self, id: TileId, grid: &Packed, g: &mut MapGpu, frame: u64) -> bool {
        let slot = match self.free.pop() {
            Some(s) => s,
            None => {
                // Evict the least recently used tile that this frame does not draw; pinned levels stay.
                let Some((&victim, _)) = self
                    .resident
                    .iter()
                    .filter(|(t, r)| t.level > PIN_LEVEL && r.used < frame)
                    .min_by_key(|(_, r)| r.used)
                else {
                    return false;
                };
                self.resident.remove(&victim).unwrap().slot
            }
        };
        let n = (SIDE * SIDE) as usize;
        g.atlas.write(slot as usize * n * 4, &grid.rel);
        g.layers.write(slot as usize * n * 12, &grid.layers);
        g.slots.write(slot as usize * 16, &[grid.base, view::cell_m(&self.global, id) as f32, 0.0, 0.0]);
        self.resident.insert(id, Resident { slot, used: frame });
        true
    }

    /// Write the resident tiles' hash table (open addressing, as map.comp probes it).
    fn write_table(&self, g: &mut MapGpu) {
        let mut table = vec![(EMPTY, 0u32, 0u32); TABLE];
        for (id, r) in &self.resident {
            let key = id.key();
            let mut h = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as usize & (TABLE - 1);
            while table[h].0 != EMPTY {
                h = (h + 1) & (TABLE - 1);
            }
            table[h] = (key, r.slot, 0);
        }
        let mut bytes = Vec::with_capacity(TABLE * 16);
        for (k, s, p) in table {
            bytes.extend_from_slice(&k.to_le_bytes());
            bytes.extend_from_slice(&s.to_le_bytes());
            bytes.extend_from_slice(&p.to_le_bytes());
        }
        g.params.write(HEADER, &bytes);
    }

    pub fn pending(&self) -> usize {
        self.requested.len()
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().stop = true;
        self.shared.1.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

fn worker(shared: &(Mutex<Queue>, Condvar), tx: &Sender<Built>) {
    loop {
        let (id, epoch, global) = {
            let mut q = shared.0.lock().unwrap();
            loop {
                if q.stop {
                    return;
                }
                if !q.jobs.is_empty() {
                    break;
                }
                q = shared.1.wait(q).unwrap();
            }
            let id = q.jobs.remove(0);
            q.taken.insert(id);
            (id, q.epoch, q.global.clone())
        };
        let t = Instant::now();
        let grid = Packed::new(&tile::build(&global, id), global.seed);
        if tx.send(Built { id, epoch, grid, ms: t.elapsed().as_secs_f64() * 1e3, started: t }).is_err() {
            return;
        }
    }
}

/// The map: view, tiles, renderer and the numbers the M1 checks read.
pub struct Map {
    pub gpu: MapGpu,
    pub tiles: Tiles,
    pub view: View,
    pub seed: u64,
    frame: u64,
    /// Request-to-screen latency of every tile that arrived since the last reset (ms).
    latencies: Vec<f64>,
    /// Of that, the wait before a worker took the tile (ms).
    waits: Vec<f64>,
    /// CPU time of each frame, GPU wait included (ms).
    frame_ms: Vec<f64>,
    hole_frames: u64,
    frames: u64,
    last_pixels: PixelStats,
    pub generate_ms: f64,
    regen_started: Option<Instant>,
    pub regen_ms: Option<f64>,
    level_bias: f64,
    last_m_per_px: f64,
    pub layer: Layer,
}

impl Map {
    pub fn new(gpu: MapGpu, seed: u64) -> Self {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).saturating_sub(2).max(1);
        let t = Instant::now();
        let global = Global::open(seed);
        let generate_ms = t.elapsed().as_secs_f64() * 1e3;
        let mut gpu = gpu;
        let view = View::whole_planet(global.radius_m, gpu.extent.height);
        let tiles = Tiles::new(global, threads, &mut gpu);
        Map {
            gpu,
            tiles,
            view,
            seed,
            frame: 0,
            latencies: Vec::new(),
            waits: Vec::new(),
            frame_ms: Vec::new(),
            hole_frames: 0,
            frames: 0,
            last_pixels: PixelStats::default(),
            generate_ms,
            regen_started: Some(t),
            regen_ms: None,
            level_bias: 0.5,
            last_m_per_px: f64::MAX,
            layer: Layer::Relief,
        }
    }

    pub fn frame_index(&self) -> u64 {
        self.frame
    }

    /// New seed: open its planet, baking it first if this build has not (about a minute, during
    /// which the window does not answer). `regen_ms` is measured from here until every tile the
    /// view wants has arrived.
    pub fn regenerate(&mut self, seed: u64) {
        let t = Instant::now();
        let global = Global::open(seed);
        self.generate_ms = t.elapsed().as_secs_f64() * 1e3;
        self.seed = seed;
        self.tiles.regenerate(global, &mut self.gpu);
        self.regen_started = Some(t);
        self.regen_ms = None;
    }

    pub fn frame(&mut self, capture: bool) -> Result<Option<Vec<u8>>> {
        self.gpu.poll_shader();
        let now = Instant::now();
        let ext = self.gpu.extent;
        let g = &self.tiles.global;
        let wanted = self.view.wanted(g, ext.width, ext.height, self.level_bias, 0.0);
        // Prefetch a margin for panning and, while zooming in, the next finer level.
        let mut prefetch = self.view.wanted(g, ext.width, ext.height, self.level_bias, PREFETCH_MARGIN_PX);
        if self.view.m_per_px < self.last_m_per_px * 0.9999 {
            // What the view wants once it has zoomed in by half a level: the next level's tiles
            // over the part of the window it will then cover.
            let mut ahead = self.view.clone();
            ahead.m_per_px *= std::f64::consts::FRAC_1_SQRT_2;
            prefetch.extend(ahead.wanted(g, ext.width, ext.height, self.level_bias, 0.0));
        }
        self.last_m_per_px = self.view.m_per_px;
        self.tiles.want(&wanted, &prefetch, self.frame, now);
        self.tiles.receive(&mut self.gpu, self.frame);
        self.tiles.write_table(&mut self.gpu);
        self.view.write_params(&mut self.gpu, self.tiles.global.radius_m, self.level_bias, self.layer as u32);
        let (px, pixels) = self.gpu.frame(capture)?;
        let shown = Instant::now();
        for (t0, started) in self.tiles.arrived.drain(..) {
            self.latencies.push((shown - t0).as_secs_f64() * 1e3);
            self.waits.push(started.saturating_duration_since(t0).as_secs_f64() * 1e3);
        }
        self.frame_ms.push((shown - now).as_secs_f64() * 1e3);
        if px.holes > 0 {
            self.hole_frames += 1;
        }
        self.frames += 1;
        self.last_pixels = px;
        if let Some(t) = self.regen_started
            && self.tiles.pending() == 0
        {
            self.regen_ms = Some(t.elapsed().as_secs_f64() * 1e3);
            self.regen_started = None;
        }
        self.frame += 1;
        Ok(pixels)
    }

    pub fn settled(&self) -> bool {
        self.tiles.pending() == 0
    }

    pub fn reset_stats(&mut self) {
        self.latencies.clear();
        self.waits.clear();
        self.frame_ms.clear();
        self.tiles.build_ms.clear();
        self.hole_frames = 0;
        self.frames = 0;
    }

    pub fn stats(&self) -> Value {
        let pct = |v: &[f64], p: f64| {
            if v.is_empty() {
                return 0.0;
            }
            let mut s = v.to_vec();
            s.sort_by(f64::total_cmp);
            s[((s.len() - 1) as f64 * p).round() as usize]
        };
        let r2 = |x: f64| (x * 100.0).round() / 100.0;
        let px = self.last_pixels;
        json!({
            "seed": self.seed,
            "layer": self.layer.name(),
            "frames": self.frames,
            "tiles_arrived": self.latencies.len(),
            "latency_ms": {"p50": r2(pct(&self.latencies, 0.5)), "p95": r2(pct(&self.latencies, 0.95)),
                           "max": r2(pct(&self.latencies, 1.0))},
            "wait_ms": {"p50": r2(pct(&self.waits, 0.5)), "p95": r2(pct(&self.waits, 0.95)), "max": r2(pct(&self.waits, 1.0))},
            "frame_ms": {"p50": r2(pct(&self.frame_ms, 0.5)), "p99": r2(pct(&self.frame_ms, 0.99)), "max": r2(pct(&self.frame_ms, 1.0))},
            "build_ms": {"p50": r2(pct(&self.tiles.build_ms, 0.5)), "max": r2(pct(&self.tiles.build_ms, 1.0))},
            "hole_frames": self.hole_frames,
            "last_frame": {"holes": px.holes, "planet_px": px.planet,
                           "coarser_fraction": r2(px.coarser as f64 / px.planet.max(1) as f64)},
            "pending": self.tiles.pending(),
            "resident": self.tiles.resident.len(),
            "generate_ms": r2(self.generate_ms),
            "regen_ms": self.regen_ms.map(r2),
            "view": self.view.describe(self.tiles.global.radius_m, self.gpu.extent.width),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    /// M2 done-when: "The terrain matches the map: the same point shows the same relief and rivers
    /// in both." Both are drawn from `tile::build`; this holds what each actually sends to the GPU,
    /// the descent's vertices against the map's packed heights, cell by cell, at three places from
    /// level 2 to the finest. A river cell of the map is a vertex of the descent at the river's
    /// own height, so the valley it runs in is the one drawn.
    #[test]
    fn the_descent_draws_the_maps_ground() {
        let g = linger_planet::Global::generate(1);
        let (r, side, edge) = (g.radius_m, SIDE as usize, crate::globe::EDGE);
        let (mut cells, mut rivers, mut worst) = (0usize, 0usize, 0.0f64);
        for level in [2u8, 6, 10, 14, 16] {
            for (lat, lon) in [(16.0, 172.0), (20.0, 30.0), (0.0, -60.0)] {
                let id = TileId::of(linger_planet::cube::cell_of(view::dir_of(lat, lon).to_array(), level));
                let m = Packed::new(&tile::build(&g, id), g.seed);
                let b = crate::globe::build(&g, id, None);
                let cell_m = view::cell_m(&g, id);
                for vy in 0..edge {
                    for vx in 0..edge {
                        let k = (vy + 1) * side + vx + 1;
                        let v = b.verts[vy * edge + vx].pos;
                        let h = (b.centre + DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64)).length() - r;
                        let on_map = crate::globe::surface(m.base as f64 + m.rel[k] as f64);
                        worst = worst.max((h - on_map).abs() / cell_m);
                        cells += 1;
                        rivers += (m.layers[k * 3 + 1] >> 28 & 1) as usize;
                    }
                }
            }
        }
        assert!(rivers > 100, "only {rivers} river cells among {cells}");
        // In pixels when a cell is drawn one pixel wide: the map's finest view of the tile.
        assert!(worst < 0.01, "the descent's ground is {worst} cells off the map's");
    }
}

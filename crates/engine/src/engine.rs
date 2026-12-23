//! The frame loop. One frame:
//!
//! 1. wait for the frame slot and collect finished GPU work (timings, captures, probes);
//! 2. live: drain live-link requests, shader reloads and frame-phase scripts. Replay: apply the logged changes;
//! 3. run this frame's simulation ticks (tick-phase scripts resume just before their tick);
//! 4. render and present, then answer requests that wait for the change to be on screen (B14).
//!
//! Every change is logged by frame (and tick), together with the tick each frame rendered at,
//! so a replay reproduces the same frames.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use ash::vk;
use crossbeam_channel::{Receiver, Sender};
use glam::DVec3;
use serde_json::{Value, json};

use crate::env::{self, EnvParams, TICK_DT};
use crate::flight::Flight;
use crate::gfx::ctx::Ctx;
use crate::gfx::renderer::{
    self, CaptureJob, DrawInstance, DrawLight, FrameUniforms, KernelJob, MeshKey, ProbeJob, Renderer, Source,
};
use crate::gfx::shaders::{self, ShaderWatcher};
use crate::globe::Globe;
use crate::hash::{self, StableHasher};
use crate::params::{PValue, ParamId, Params};
use crate::player::{Camera, Input, PlayerParams};
use crate::probes::{self, KernelRun};
use crate::scene::Scene;
use crate::script::{Script, Slot};
use crate::session::{CaptureRecord, Change, Header, Replay, SessionLog};
use crate::telemetry::{self, FrameRec, Telemetry, WorkerDone, WorkerJob};
use linger_link::{LinkServer, Replier};

/// Where an answer goes: a live-link client, a waiting script, or nowhere.
pub enum Reply {
    Link(Replier),
    Slot(Slot),
    Silent,
}

impl Reply {
    pub fn ok(self, v: Value) {
        match self {
            Reply::Link(r) => r.ok(v),
            Reply::Slot(s) => *s.borrow_mut() = Some(Ok(v)),
            Reply::Silent => {}
        }
    }
    pub fn err(self, e: impl Into<String>) {
        let e = e.into();
        match self {
            Reply::Link(r) => r.err(e),
            Reply::Slot(s) => *s.borrow_mut() = Some(Err(e)),
            Reply::Silent => {}
        }
    }
    pub fn result(self, r: Result<Value>) {
        match r {
            Ok(v) => self.ok(v),
            Err(e) => self.err(format!("{e:#}")),
        }
    }
}

/// The sky's place on the planet: over the point straight below `up` (M2).
fn orbit_over(o: &mut env::Orbit, up: DVec3) {
    o.latitude = up.y.clamp(-1.0, 1.0).asin();
    o.longitude = up.x.atan2(up.z);
}

pub struct RenderParams {
    pub sky_samples: ParamId,
    pub planet_sky_samples: ParamId,
    pub tile_skip: ParamId,
    pub planet_coarser: ParamId,
    pub view_mode: ParamId,
    pub exposure_bias: ParamId,
    pub auto_exposure: ParamId,
    pub manual_ev: ParamId,
    pub display_white: ParamId,
    pub cone_regen: ParamId,
    pub rod_regen: ParamId,
    pub noise_photons: ParamId,
    pub rod_tint: ParamId,
    pub glare: ParamId,
    pub noise: ParamId,
    pub tau_light: ParamId,
    pub tau_dark: ParamId,
}

impl RenderParams {
    fn register(p: &mut Params) -> Self {
        Self {
            tile_skip: p.register(
                "render.tile_skip",
                "S9",
                PValue::I32(0),
                (0.0, 15.0),
                "bits",
                "Near-field levels left undrawn (bit k is LEVELS[k], 0 the finest): to compare levels (R3)",
            ),
            planet_coarser: p.register(
                "render.planet_coarser",
                "M2",
                PValue::I32(0),
                (0.0, 4.0),
                "levels",
                "Planet tiles drawn this many levels coarser than the view asks: to compare levels (M2)",
            ),
            // Two: with the planet's tiles around the site four took 21 ms of trace at 2560 x 1440, two
            // 13.5 (playtest-20).
            sky_samples: p.register(
                "render.sky_samples",
                "S9",
                PValue::I32(2),
                (0.0, 64.0),
                "rays/px",
                "Sky visibility rays per pixel (noisy until a denoiser lands)",
            ),
            // One in the planet view: at 3840x2060 four bounce rays took 6 ms of a 20 ms frame over
            // hills, and over the coast two still took 4 ms more than one (long rays over flat
            // ground). Flying at 20 m, shimmer p95 goes from 0.0025 (four) to 0.0045 over hills and
            // 0.0065 over the coast (line 0.02). Under load cut spatial work (I7); this buys least.
            planet_sky_samples: p.register(
                "render.planet_sky_samples",
                "S9",
                PValue::I32(1),
                (0.0, 64.0),
                "rays/px",
                "Bounce rays per pixel in the planet view (flight and the planet's ground)",
            ),
            view_mode: p.register(
                "render.view_mode",
                "S9",
                PValue::I32(0),
                (0.0, 3.0),
                "",
                "0 final, 1 normals, 2 depth, 3 false-colour luminance",
            ),
            exposure_bias: p.register(
                "eye.exposure_bias_ev",
                "S10",
                PValue::F32(0.0),
                (-10.0, 10.0),
                "EV",
                "Development exposure bias on top of adaptation",
            ),
            auto_exposure: p.register(
                "eye.auto",
                "S10",
                PValue::Bool(true),
                (0.0, 1.0),
                "",
                "Adapt like a human eye (off: fixed exposure from eye.manual_ev100)",
            ),
            manual_ev: p.register(
                "eye.manual_ev100",
                "S10",
                PValue::F32(12.0),
                (-10.0, 20.0),
                "EV100",
                "Fixed exposure when eye.auto is off",
            ),
            display_white: p.register(
                "eye.display_white_cd_m2",
                "S10",
                PValue::F32(250.0),
                (50.0, 2000.0),
                "cd/m²",
                "Luminance of display white; the eye shows its adapted level at 12.7% of it, where a light meter puts the scene average (after Ferwerda 1996)",
            ),
            cone_regen: p.register(
                "eye.cone_regen_s",
                "S10",
                PValue::F32(120.0),
                (10.0, 600.0),
                "s",
                "Cone photopigment regeneration time constant (Rushton)",
            ),
            rod_regen: p.register(
                "eye.rod_regen_s",
                "S10",
                PValue::F32(400.0),
                (60.0, 1200.0),
                "s",
                "Rod photopigment regeneration time constant (Rushton); sets the slow part of dark adaptation",
            ),
            noise_photons: p.register(
                "eye.noise_photons_per_td",
                "S10",
                PValue::F32(2000.0),
                (10.0, 1.0e6),
                "1/td",
                "Photon events per scotopic troland per pixel and frame; fewer means grainier night vision",
            ),
            rod_tint: p.register(
                "eye.rod_tint",
                "S10",
                PValue::F32(0.5),
                (0.0, 1.0),
                "",
                "Blue shift of rod vision: 0 grey, 1 chromaticity x = y = 0.25",
            ),
            glare: p.register(
                "eye.glare",
                "S10",
                PValue::Bool(true),
                (0.0, 1.0),
                "",
                "Veiling glare from bright sources (CIE 146)",
            ),
            noise: p.register(
                "eye.noise",
                "S10",
                PValue::Bool(true),
                (0.0, 1.0),
                "",
                "Low-light photon noise in rod vision",
            ),
            tau_light: p.register(
                "eye.tau_light_s",
                "S10",
                PValue::F32(0.4),
                (0.01, 30.0),
                "s",
                "Neural and pupil time constant when brightening",
            ),
            tau_dark: p.register(
                "eye.tau_dark_s",
                "S10",
                PValue::F32(2.0),
                (0.1, 1800.0),
                "s",
                "Neural time constant when darkening; the slow part of dark adaptation is pigment regeneration",
            ),
        }
    }
}

pub struct Options {
    pub seed: u64,
    pub shaders_dir: PathBuf,
    pub sessions_dir: PathBuf,
    pub captures_dir: PathBuf,
    pub link_addr: Option<String>,
    pub replay: Option<PathBuf>,
    /// During a replay, save the final frame every this many frames to the replayed session's
    /// shots/ folder (to see what a playtest showed).
    pub shots: Option<u64>,
    pub log: bool,
    /// Open the sound device; otherwise the mixer runs silent (clips still capture).
    pub audio_device: bool,
    /// M2: the planet game, starting here. None is the walking game at the site.
    pub planet: Option<FlyStart>,
    /// Which way the walking game looks at its start (degrees, as `camera.set` takes them).
    pub walk_yaw_deg: Option<f64>,
}

/// Where a planet game starts: degrees as the map names places, metres above the ground.
#[derive(Clone, Copy, Debug)]
pub struct FlyStart {
    pub lat: f64,
    pub lon: f64,
    pub alt_m: f64,
    pub heading_deg: f64,
    pub pitch_deg: f64,
}

impl FlyStart {
    /// In orbit with the whole planet in view (M2: "starts in orbit"), over the middle of the
    /// morning so relief shows toward the terminator.
    pub fn orbit(lon: f64) -> Self {
        FlyStart { lat: 15.0, lon, alt_m: 14.0e6, heading_deg: 0.0, pitch_deg: -89.0 }
    }
}

/// M2: the player on the planet and the tiles drawn around them.
pub struct PlanetView {
    pub flight: Flight,
    pub probe: crate::flight::Probe,
    pub globe: Globe,
    /// The view jumped: the next frame takes in every tile it needs at once, without fades.
    pub cut: bool,
    /// The tiles of the last frame drawn.
    pub draws: Vec<crate::globe::Draw>,
    /// The one-pixel check, while the live link has it running (flycheck.rs).
    pub check: Option<crate::flycheck::Checker>,
}

/// The planet's tiles around the walking game's site: everything beyond the dressed ground.
pub struct Around {
    pub globe: Globe,
    /// The site's frame: planet axes to local (x east, y up, z south), and where its origin is.
    pub to_local: glam::DMat3,
    pub origin: DVec3,
    pub draws: Vec<crate::globe::Draw>,
    /// Where the camera was last frame (local); None before the first.
    pub last: Option<DVec3>,
}

impl Around {
    fn new(w: &'static crate::worldgen::World) -> Around {
        let s = &w.planet.site;
        let rows = glam::DMat3::from_cols(s.east.into(), s.up.into(), -DVec3::from(s.north));
        Around {
            globe: Globe::around(w),
            to_local: rows.transpose(),
            origin: s.origin(w.planet.radius_m()).into(),
            draws: Vec::new(),
            last: None,
        }
    }
}

/// A camera that moved farther than this in a frame jumped (m).
const AROUND_JUMP_M: f64 = 2.0;

pub struct CaptureTask {
    pub reply: Option<Reply>,
    pub source: Source,
    pub region: [u32; 4],
    pub out: [u32; 2],
    pub total: usize,
    pub every: u64,
    pub next_frame: u64,
    pub issued: usize,
    pub results: Vec<Option<Value>>,
    pub paths: Vec<Option<PathBuf>>,
    pub inline: bool,
    pub clip: bool,
    pub start_frame: u64,
}

pub struct ReplayDriver {
    pub replay: Replay,
    pub expected: HashMap<(u64, String), String>,
    pub matched: usize,
    pub states_matched: usize,
    pub mismatched: Vec<Value>,
}

pub struct Engine {
    pub r: Renderer,
    pub params: Params,
    pub pp: PlayerParams,
    pub ep: EnvParams,
    pub rp: RenderParams,
    pub scene: Scene,
    pub camera: Camera,
    /// Where the player started: scenarios are placed from here.
    pub spawn: Camera,
    /// Playtest HUD (time, help, notes, confirmations); drawn only when visible.
    pub hud: crate::playtest::Hud,
    pub seed: u64,
    pub start_planet_s: f64,
    /// The site's place on the planet and the planet's motion: drives the sky (S7).
    pub orbit: env::Orbit,
    pub wind: crate::wind::Wind,
    pub shrubs: Vec<crate::wind::Shrub>,
    shrub_index: HashMap<String, usize>,
    pub tick: u64,
    pub input: Input,
    pub tick_phase: Option<u64>,
    pub log: Option<SessionLog>,
    pub replay: Option<ReplayDriver>,
    pub opts: Options,
    pub watcher: Option<ShaderWatcher>,
    pub shader_hashes: BTreeMap<String, String>,
    pub shader_status: Value,
    pending_reload: Option<(Instant, f64)>,
    link: Option<LinkServer>,
    pub views: BTreeMap<String, Camera>,
    pub telemetry: Telemetry,
    cap_tx: Sender<WorkerJob>,
    cap_rx: Receiver<WorkerDone>,
    pub tasks: HashMap<u64, CaptureTask>,
    pub next_task: u64,
    pub probes: Vec<(ProbeJob, Option<Reply>)>,
    pub probe_waiters: HashMap<u64, Reply>,
    pub scripts: Vec<Script>,
    pub next_script: u64,
    pub deferred: Vec<(Reply, Value, Instant)>,
    last_frame_start: Option<Instant>,
    acc: f64,
    pub quit: bool,
    /// The eye stage's state from the last finished frame (see renderer::FrameDone::eye).
    pub eye: [f32; 12],
    /// Settle the eye to the view on the next frame (start, time jumps, eye.settle).
    pub settle_eye: bool,
    pub resize_to: Option<(u32, u32)>,
    pub last_sky: Option<env::Sky>,
    pub kernel_runs: VecDeque<KernelRun>,
    next_kernel: u64,
    /// Last rendered frame's camera basis (right, up, forward) and position, for motion vectors.
    prev_view: Option<[DVec3; 4]>,
    pub reference: Option<ReferenceBuild>,
    pub reference_reply: Option<(Reply, Instant)>,
    /// Describes the last finished reference: when, where, how many samples.
    pub reference_info: Value,
    pub next_note: u32,
    pub notes_open: BTreeMap<u32, crate::notes::Note>,
    pub notes: Vec<crate::notes::Note>,
    pub audio: crate::audio::Audio,
    pub ap: crate::audio::AudioParams,
    /// Distance walked since the last footfall (m), and which foot falls next.
    stride: f64,
    foot_side: f32,
    /// Shrub index playing in each plant voice, kept stable so voices don't jump between plants.
    shrub_slots: [Option<usize>; crate::audio::mixer::MAX_SHRUBS],
    /// Workbench water sources (position, bubbles per second); only heard off the world bench (I8).
    pub water: Vec<(DVec3, f32)>,
    pub audio_clip: Option<(Reply, PathBuf, Instant)>,
    /// The keys the window (or headless host) last reported.
    host_keys: u32,
    /// Start temporal accumulation afresh on the next frame.
    pub drop_history: bool,
    /// Near-field tile rings, fine then mid (nearfield::LEVELS).
    pub nearfield: Vec<crate::nearfield::NearField>,
    /// The layered ground where tools have touched it (G1, S5 owns it: I8).
    pub ground: crate::ground::Ground<crate::ground::WashBase>,
    /// Ground cells changed since the tiles and coarse mesh last caught up.
    ground_dirty: std::collections::BTreeSet<crate::ground::Cell>,
    /// Wetness of the ground outside the water window (water::open_wetness).
    open_wet: f32,
    /// Coarse mesh vertices lowered under dug ground, as last sent to the renderer.
    coarse_sent: BTreeMap<u32, f32>,
    pub spade: Spade,
    /// Stones as rigid bodies (G3).
    pub stones: crate::stones::Stones,
    /// Surface water on the ground around the spawn point (G2).
    pub surface_water: crate::water::Water,
    /// Where a stream coming down the wash enters the water window: cells and their shares.
    stream_cells: Vec<((i32, i32), f32)>,
    /// The stream's peak (L/s) as last set, and the tick it was set at: it recedes from there.
    stream: (f64, u64),
    /// M2: the planet game, when this is one.
    pub planet: Option<PlanetView>,
    /// The walking game: the planet around the site.
    pub around: Option<Around>,
}

/// IEEE half-precision bits of x (round to nearest; finite inputs in half range), for GLSL's
/// unpackHalf2x16.
fn f16_bits(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let e = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let m = b & 0x7f_ffff;
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = (m | 0x80_0000) >> (1 - e);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    if e >= 31 {
        return sign | 0x7bff;
    }
    let h = ((e as u32) << 10) + ((m + 0x1000) >> 13);
    sign | h.min(0x7bff) as u16
}

/// How fast a flood's tail recedes in a small desert wash (s): flow falls by e every half hour,
/// the order of recession constants measured on ephemeral channels after a storm upstream.
const STREAM_RECESSION_S: f64 = 1800.0;

/// Where the water window sits and where a stream enters it (G2). The window is centred between
/// the spawn and the nearest point of the channel's centreline, so it holds the fan the player
/// starts on and the wash bed below it. A stream enters at the most up-fan centreline point inside
/// the window, a body length in from its edge. Pure function of the seed (I1).
pub fn water_site(seed: u64) -> ((f64, f64), (f64, f64)) {
    let spawn = Camera::spawn(seed);
    let (sx, sz) = (spawn.pos[0], spawn.pos[2]);
    let wash = &crate::worldgen::world(seed).wash;
    let d2 = |p: &[f64; 2]| (p[0] - sx).powi(2) + (p[1] - sz).powi(2);
    let near = wash.centreline.iter().min_by(|a, b| d2(a).total_cmp(&d2(b))).copied().unwrap_or([sx, sz]);
    let centre = ((sx + near[0]) * 0.5, (sz + near[1]) * 0.5);
    let half = WATER_N as f64 * crate::water::CELL * 0.5 - 1.0;
    let down = wash.flow.downslope;
    let inflow = wash
        .centreline
        .iter()
        .filter(|p| (p[0] - centre.0).abs() < half && (p[1] - centre.1).abs() < half)
        .min_by(|a, b| (a[0] * down[0] + a[1] * down[1]).total_cmp(&(b[0] * down[0] + b[1] * down[1])))
        .copied()
        .unwrap_or(near);
    (centre, (inflow[0], inflow[1]))
}

/// Water cells per side of the water window: 24 m at 5 cm (water::CELL).
pub const WATER_N: usize = 480;

/// What surface water stands on: the dug ground where there is some, else the generated surface,
/// and how that surface soaks.
pub struct WorldBed<'a> {
    pub ground: &'a crate::ground::Ground<crate::ground::WashBase>,
    pub seed: u64,
}

impl crate::water::Bed for WorldBed<'_> {
    fn bed(&self, i: i32, j: i32) -> (f32, crate::ground::Mat, bool) {
        use crate::ground::{Ground, Mat, WashBase};
        use linger_planet::wash::Surface;
        let (x, z) = ((i as f64 + 0.5) * crate::water::CELL, (j as f64 + 0.5) * crate::water::CELL);
        if let Some(h) = self.ground.disturbed_height(x, z) {
            let col = self.ground.column(Ground::<WashBase>::cell_at(x, z));
            let (m, loose) = col.surface().map(|s| (s.mat, s.loose)).unwrap_or((Mat::Sand, true));
            return (h, m, loose);
        }
        let m = match crate::nearfield::surface_at(self.seed, x, z).0 {
            Surface::BedSand => Mat::Sand,
            Surface::BarGravel => Mat::Gravel,
            Surface::Pavement => Mat::Pavement,
            Surface::Bank => Mat::Silt,
        };
        (crate::nearfield::base_height(self.seed, x, z) as f32, m, false)
    }
}

/// The spade (G1): what it holds, and the work under way.
#[derive(Default)]
pub struct Spade {
    pub load: Option<crate::ground::Cut>,
    /// (dig, x, z, tick the work is done).
    pub busy: Option<(bool, f64, f64, u64)>,
    /// Where the last bite was taken.
    pub last_dig: Option<(f64, f64)>,
}

/// A spade's blade cuts about a 20 cm disc 10 cm deep per bite (a round-point shovel's blade is
/// about 22 by 30 cm, driven in part way); it reaches a metre past the feet, 2.2 m from the eye.
pub const SPADE_RADIUS_M: f64 = 0.098;
pub const SPADE_DEPTH_M: f32 = 0.1;
pub const SPADE_REACH_M: f64 = 2.2;
/// Relaxation sweeps per tick: a slump settles over a few ticks, and the cost stays bounded (I7).
const GROUND_SWEEPS: usize = 4;
/// Ticks between pushes of the changed ground to the tiles while it is still moving.
const GROUND_PUSH_TICKS: u64 = 12;

pub struct ReferenceBuild {
    pub total: u32,
    pub done: u32,
    pub camera: Camera,
}

impl Engine {
    /// The stream's inflow now (m³/s): its peak receding since it was set (G2).
    pub fn stream_now_m3s(&self) -> f64 {
        let (peak, t0) = self.stream;
        let t = self.tick.saturating_sub(t0) as f64 * TICK_DT;
        let q = peak * 1e-3 * (-t / STREAM_RECESSION_S).exp();
        // Below a tenth of a litre a second the bed sand takes it all within a metre.
        if q < 1e-4 { 0.0 } else { q }
    }

    /// Feed the stream into the water window: find where it enters the first time, start the
    /// recession when the peak is set, and spread the flow over the lowest cells there.
    fn update_stream(&mut self) {
        let peak = self.scene.weather.stream_l_s;
        if peak != self.stream.0 {
            self.stream = (peak, self.tick);
        }
        if peak > 0.0 && self.stream_cells.is_empty() {
            // The cells within a metre of the entry point that lie within 8 cm of the lowest,
            // each taking a share by how far it lies below that: the flow comes in across the
            // thread of the channel, deepest where the bed is lowest, not as a jet into one cell.
            let (_, at) = water_site(self.seed);
            let w = &self.surface_water;
            let c = crate::water::Water::cell_at(at.0, at.1);
            let r = (1.0 / crate::water::CELL) as i32;
            let mut cells = Vec::new();
            for j in -r..=r {
                for i in -r..=r {
                    if i * i + j * j <= r * r
                        && let Some(b) = w.bed_at((c.0 + i, c.1 + j))
                    {
                        cells.push(((c.0 + i, c.1 + j), b));
                    }
                }
            }
            let lo = cells.iter().map(|c| c.1).fold(f32::MAX, f32::min);
            let mut shares: Vec<((i32, i32), f32)> =
                cells.into_iter().filter(|c| c.1 < lo + 0.08).map(|(c, b)| (c, lo + 0.08 - b)).collect();
            let total: f32 = shares.iter().map(|s| s.1).sum();
            for s in &mut shares {
                s.1 /= total.max(1e-9);
            }
            self.stream_cells = shares;
        }
        self.surface_water.inflow_load = crate::water::STREAM_LOAD;
        let q = self.stream_now_m3s() as f32;
        self.surface_water.inflows =
            if q > 0.0 { self.stream_cells.iter().map(|&(c, s)| (c, q * s)).collect() } else { Vec::new() };
    }

    pub fn new(ctx: Ctx, extent: vk::Extent2D, vsync: bool, opts: Options) -> Result<Self> {
        let replay = match &opts.replay {
            Some(p) => Some(Replay::load(p)?),
            None => None,
        };
        let seed = replay.as_ref().map(|r| r.header.seed).unwrap_or(opts.seed);
        let extent =
            replay.as_ref().map(|r| vk::Extent2D { width: r.header.width, height: r.header.height }).unwrap_or(extent);
        let global: &'static linger_planet::Global = &crate::worldgen::world(seed).planet.global;
        let mut probe = crate::flight::Probe::default();
        let flight = match (&replay, &opts.planet) {
            (Some(r), _) => r.header.flight.clone(),
            (None, Some(s)) => Some(Flight::at(global, &mut probe, s.lat, s.lon, s.alt_m, s.heading_deg, s.pitch_deg)),
            (None, None) => None,
        };
        let mut r = Renderer::new(ctx, seed, extent, vsync, true)?;

        let mut params = Params::default();
        let pp = PlayerParams::register(&mut params);
        let ep = EnvParams::register(&mut params);
        let rp = RenderParams::register(&mut params);
        let ap = crate::audio::AudioParams::register(&mut params);
        let audio = crate::audio::Audio::start(opts.audio_device);
        // The coarse ground's clast surfaces take the mean colour of the fine tiles (C2).
        for (id, rgb) in crate::nearfield::aggregate_albedo(seed) {
            log::info!("aggregate albedo for {}: {:.3?}", crate::worldgen::MATERIALS[id as usize].0, rgb);
            r.set_albedo(id, rgb);
        }

        // Pipelines: from the session in replay, else compiled from the shader directory.
        let mut shader_hashes = BTreeMap::new();
        let mut spirv_store = BTreeMap::new();
        if let Some(rep) = &replay {
            for (name, h) in &rep.header.shaders {
                let words = rep.load_spirv(h)?;
                let p = Renderer::create_pipeline(&r.ctx.device, r.layout, &words)?;
                r.install_pipeline(name, p);
                shader_hashes.insert(name.clone(), h.clone());
            }
        } else {
            let res = shaders::compile_all(&opts.shaders_dir, Instant::now(), None);
            for (name, e) in &res.errors {
                if !shaders::is_kernel(name) {
                    bail!("shader {name} failed to compile:\n{e}");
                }
                log::warn!("measurement kernel {name} failed to compile; it is unavailable until fixed:\n{e}");
            }
            for c in res.compiled {
                let p = Renderer::create_pipeline(&r.ctx.device, r.layout, &c.spirv)?;
                r.install_pipeline(&c.name, p);
                let h = hash::hex(c.hash);
                shader_hashes.insert(c.name.clone(), h.clone());
                spirv_store.insert(h, c.spirv);
            }
        }

        let camera = replay.as_ref().map(|r| r.header.camera.clone()).unwrap_or_else(|| {
            let mut c = Camera::spawn(seed);
            if let Some(y) = opts.walk_yaw_deg {
                c.yaw = y.to_radians().rem_euclid(std::f64::consts::TAU);
            }
            c
        });
        let orbit = {
            let w = crate::worldgen::world(seed);
            env::Orbit::new(&w.planet.astro, &w.planet.site)
        };
        let shrubs: Vec<crate::wind::Shrub> = crate::worldgen::base_objects(seed)
            .into_iter()
            .filter(|o| o.kind == crate::worldgen::Kind::Plant)
            .map(|o| crate::wind::Shrub {
                omega: crate::wind::natural_omega(o.scale),
                id: o.id,
                pos: o.pos,
                size: o.scale,
                sway: Default::default(),
            })
            .collect();
        let shrub_index = shrubs.iter().enumerate().map(|(k, s)| (s.id.clone(), k)).collect();
        let mut start_planet_s =
            replay.as_ref().map(|r| r.header.start_planet_s).unwrap_or_else(|| orbit.default_start());
        if let (Some(f), None) = (&flight, &replay) {
            // The planet game starts in the middle of the morning where the player is. Decided
            // before the header is written, so a replay keeps the same clock.
            let mut o = orbit.clone();
            orbit_over(&mut o, f.up());
            start_planet_s = o.time_at_hour(start_planet_s, 9.5);
        }
        if let Some(rep) = &replay {
            for (k, v) in rep.header.params.as_object().into_iter().flatten() {
                if let Ok(pv) = params.parse(k, v) {
                    let _ = params.set(k, pv);
                }
            }
        }

        let log = if opts.log && replay.is_none() {
            let header = Header {
                linger_session: 1,
                seed,
                start_planet_s,
                width: extent.width,
                height: extent.height,
                params: params.snapshot(),
                camera: camera.clone(),
                flight: flight.clone(),
                shaders: shader_hashes.clone(),
                created: now_stamp(),
            };
            Some(SessionLog::create(&opts.sessions_dir, &header, &spirv_store)?)
        } else {
            None
        };

        let watcher = if cfg!(feature = "dev") && replay.is_none() {
            let device = r.ctx.device.clone();
            let layout = r.layout;
            Some(ShaderWatcher::start(
                opts.shaders_dir.clone(),
                Box::new(move |spirv: &[u32]| Renderer::create_pipeline(&device, layout, spirv)),
            ))
        } else {
            None
        };
        let link = match (&opts.link_addr, &replay) {
            (Some(a), None) if cfg!(feature = "dev") => {
                let l = LinkServer::start(a)?;
                log::info!("live link listening on {}", l.addr);
                if a.ends_with(":0") {
                    let f = opts.sessions_dir.join("agent.addr");
                    std::fs::create_dir_all(&opts.sessions_dir)?;
                    std::fs::write(&f, l.addr.to_string())?;
                }
                Some(l)
            }
            _ => None,
        };
        let views = load_views(&opts.sessions_dir);
        let (cap_tx, cap_rx) = telemetry::start_worker();
        let replay = replay.map(|rep| {
            let expected = rep
                .captures
                .iter()
                .map(|c| ((c.frame, format!("{:?}{:?}{:?}", c.source, c.region, c.out)), c.hash.clone()))
                .collect();
            ReplayDriver { replay: rep, expected, matched: 0, states_matched: 0, mismatched: Vec::new() }
        });
        r.extent = extent;
        let planet = flight.map(|flight| PlanetView {
            flight,
            probe,
            globe: Globe::new(global),
            cut: true,
            draws: Vec::new(),
            check: None,
        });
        let around = planet.is_none().then(|| Around::new(crate::worldgen::world(seed)));
        let mut hud = crate::playtest::Hud::new(false);
        hud.planet = planet.is_some();
        let mut e = Self {
            r,
            params,
            pp,
            ep,
            rp,
            scene: Scene::new(seed),
            spawn: camera.clone(),
            camera,
            hud,
            seed,
            start_planet_s,
            orbit,
            wind: crate::wind::Wind::new(seed),
            shrubs,
            shrub_index,
            tick: 0,
            input: Input::default(),
            tick_phase: None,
            log,
            replay,
            opts,
            watcher,
            shader_hashes,
            shader_status: json!({"errors": []}),
            pending_reload: None,
            link,
            views,
            telemetry: Telemetry::default(),
            cap_tx,
            cap_rx,
            tasks: HashMap::new(),
            next_task: 1,
            probes: Vec::new(),
            probe_waiters: HashMap::new(),
            scripts: Vec::new(),
            next_script: 1,
            deferred: Vec::new(),
            last_frame_start: None,
            acc: 0.0,
            quit: false,
            eye: [0.0; 12],
            settle_eye: true,
            resize_to: None,
            last_sky: None,
            kernel_runs: VecDeque::new(),
            next_kernel: 1,
            prev_view: None,
            reference: None,
            reference_reply: None,
            reference_info: Value::Null,
            next_note: 1,
            notes_open: BTreeMap::new(),
            notes: Vec::new(),
            audio,
            ap,
            stride: 0.0,
            foot_side: 1.0,
            shrub_slots: [None; crate::audio::mixer::MAX_SHRUBS],
            water: Vec::new(),
            audio_clip: None,
            host_keys: 0,
            drop_history: true,
            nearfield: crate::nearfield::LEVELS.iter().map(|l| crate::nearfield::NearField::new(seed, *l)).collect(),
            surface_water: {
                let t = Instant::now();
                let g = crate::ground::Ground::new(crate::ground::WashBase { seed });
                let (centre, _) = water_site(seed);
                let (ci, cj) = crate::water::Water::cell_at(centre.0, centre.1);
                let half = (WATER_N / 2) as i32;
                let w = crate::water::Water::new(WATER_N, (ci - half, cj - half), &WorldBed { ground: &g, seed });
                log::info!(
                    "water window {} m centred at ({:.1}, {:.1}), bed read in {:.0} ms",
                    WATER_N as f64 * crate::water::CELL,
                    centre.0,
                    centre.1,
                    t.elapsed().as_secs_f64() * 1e3
                );
                w
            },
            stream_cells: Vec::new(),
            stream: (0.0, 0),
            ground: crate::ground::Ground::new(crate::ground::WashBase { seed }),
            ground_dirty: Default::default(),
            open_wet: 0.0,
            coarse_sent: Default::default(),
            spade: Spade::default(),
            stones: crate::stones::Stones::new(seed),
            planet,
            around,
        };
        e.sync_orbit();
        Ok(e)
    }

    /// M2: the sky follows the player. The clock and the sun are those of the place they are over.
    fn sync_orbit(&mut self) {
        if let Some(pv) = &self.planet {
            orbit_over(&mut self.orbit, pv.flight.up());
        }
    }

    /// The planet's generated layers.
    pub fn global(&self) -> &'static linger_planet::Global {
        &crate::worldgen::world(self.seed).planet.global
    }

    pub fn frame_index(&self) -> u64 {
        self.r.frame_index()
    }

    pub fn site_elevation_m(&self) -> f64 {
        crate::worldgen::world(self.seed).planet.site.elevation_m
    }

    /// Local day number and local solar hour at planet time `pt`.
    pub fn clock(&self, pt: f64) -> (f64, f64) {
        (self.orbit.local_day(pt), (self.orbit.local_solar_hour(pt) * 100.0).round() / 100.0)
    }

    pub fn planet_time(&self) -> f64 {
        env::planet_time(self.start_planet_s, self.tick, self.scene.time_offset_s)
    }

    /// Apply a change to the world or the dev state. Shared by live play and replay.
    pub fn apply_change(&mut self, c: &Change) -> Result<Value> {
        // Changes that move the view or the light at once start the temporal history afresh (R2).
        if matches!(
            c,
            Change::Camera { .. }
                | Change::Fly { .. }
                | Change::Lamp { .. }
                | Change::Dev { .. }
                | Change::OverlayRemove { .. }
                | Change::OverlayClear
                | Change::EyeSettle
                | Change::Resize { .. }
        ) {
            self.drop_history = true;
        }
        Ok(match c {
            Change::Param { name, value } => {
                let v = self.params.parse(name, value)?;
                let old = self.params.set(name, v)?;
                json!({"name": name, "value": v.to_json(), "previous": old.to_json()})
            }
            Change::ParamReset => {
                self.params.reset_all();
                json!({})
            }
            Change::Dev { op } => {
                // A stone being simulated that a directive moves or removes leaves the simulation
                // first; a placed rock joins it, so it falls and settles where it was put (I8).
                if let crate::scene::DevOp::Move { id, .. } | crate::scene::DevOp::Remove { id } = op
                    && self.stones.is_simulated(id)
                {
                    self.stones.clear();
                }
                let seq = self.scene.apply(op.clone(), self.frame_index())?;
                if let crate::scene::DevOp::Place { id, kind: crate::worldgen::Kind::Rock, .. } = op
                    && let Some(o) = self.scene.objects.get(id).cloned()
                {
                    self.stones.promote(id, &o, true, &mut self.ground);
                }
                json!({"overlay_seq": seq})
            }
            Change::OverlayRemove { seq } => {
                self.stones.clear();
                self.scene.remove_overlay_entry(*seq)?;
                json!({})
            }
            Change::OverlayClear => {
                self.stones.clear();
                self.scene.clear_overlay();
                json!({})
            }
            Change::Shader { name, hash } => {
                if let Some(rd) = &self.replay {
                    let words = rd.replay.load_spirv(hash)?;
                    let p = Renderer::create_pipeline(&self.r.ctx.device, self.r.layout, &words)?;
                    self.r.install_pipeline(name, p);
                }
                self.shader_hashes.insert(name.clone(), hash.clone());
                json!({})
            }
            Change::Input { input } => {
                self.input = *input;
                match &mut self.planet {
                    Some(pv) => pv.flight.apply_look(input.look),
                    None => self.camera.apply_look(input.look),
                }
                json!({})
            }
            Change::Fly { flight } => {
                let Some(pv) = &mut self.planet else { bail!("this is the walking game; start with --fly") };
                pv.flight = flight.clone();
                pv.cut = true;
                self.sync_orbit();
                json!({"flight": flight})
            }
            Change::Camera { camera } => {
                self.camera = camera.clone();
                json!({"camera": camera})
            }
            Change::Resize { width, height } => {
                self.r.resize(vk::Extent2D { width: *width, height: *height })?;
                self.reference_info = Value::Null;
                json!({})
            }
            Change::Reference { frames } => {
                self.reference = Some(ReferenceBuild { total: *frames, done: 0, camera: self.camera.clone() });
                json!({"frames": frames})
            }
            Change::Lamp { on } => {
                self.camera.lamp = *on;
                json!({"lamp": on})
            }
            Change::EyeSettle => {
                self.settle_eye = true;
                json!({})
            }
            Change::Hud { visible } => {
                self.hud.visible = *visible;
                json!({"hud": visible})
            }
            Change::Spade { dig, x, z } => self.spade_start(*dig, *x, *z),
            Change::Hand { eye, dir } => {
                use crate::stones::Hand;
                let h = self.stones.hand(DVec3::from(*eye), DVec3::from(*dir), &self.scene.objects, &mut self.ground);
                let name = |id: &str| {
                    self.scene.objects.get(id).map_or("stone", |o| crate::worldgen::MATERIALS[o.material as usize].0)
                };
                match h {
                    Hand::Lifted { id, kg } => {
                        json!({"lifted": id, "kg": kg, "material": name(&id)})
                    }
                    Hand::SetDown { id } => json!({"set_down": id}),
                    Hand::Shoved { id, kg } => json!({"shoved": id, "kg": kg, "material": name(&id)}),
                    Hand::Nothing => json!({"error": "nothing in reach"}),
                }
            }
        })
    }

    /// Live path: apply a change and log it at the current frame (and tick, inside the tick loop).
    pub fn commit(&mut self, c: Change) -> Result<Value> {
        let v = self.apply_change(&c)?;
        let (f, t) = (self.frame_index(), self.tick_phase);
        if let Some(log) = &mut self.log {
            log.change(f, t, &c)?;
        }
        Ok(v)
    }

    /// One live frame. `input` is the player's input gathered since the last frame.
    pub fn frame_live(&mut self, input: Input) -> Result<()> {
        let start = Instant::now();
        let interval = self.last_frame_start.map(|t| start.duration_since(t).as_secs_f64()).unwrap_or(0.0);
        self.last_frame_start = Some(start);
        self.acc += interval;
        let ticks = ((self.acc / TICK_DT).floor() as u64).min(600);
        self.acc -= ticks as f64 * TICK_DT;
        if self.acc > 1.0 {
            self.acc = 0.0;
        }

        let t_wait = Instant::now();
        let done = self.r.begin_frame()?;
        let wait_ms = ms(t_wait);
        let t_s14 = Instant::now();
        if let Some(d) = done {
            self.frame_done(d);
        }
        if let Some((w, h)) = self.resize_to.take()
            && (w, h) != (self.r.extent.width, self.r.extent.height)
            && w > 0
            && h > 0
        {
            self.commit(Change::Resize { width: w, height: h })?;
        }
        self.poll_link();
        self.poll_shaders()?;
        self.poll_capture_worker();
        self.run_scripts(None);
        let s14_ms = ms(t_s14);

        // Commit what the host's keys did; input held over the live link (player.input) stays until
        // the host's keys change.
        if input.keys != self.host_keys || input.look != [0.0, 0.0] {
            self.host_keys = input.keys;
            self.commit(Change::Input { input })?;
        }
        let t_sim = Instant::now();
        let s14_tick_ms = self.run_ticks(ticks, None)?;
        let sim_ms = ms(t_sim) - s14_tick_ms;
        self.render_and_finish(start, interval, ticks, [wait_ms, s14_ms + s14_tick_ms, sim_ms])
    }

    /// One replayed frame. Returns false when the log has no more frames.
    pub fn frame_replay(&mut self) -> Result<bool> {
        let start = Instant::now();
        let f = self.frame_index();
        let Some(target) = self.replay.as_ref().and_then(|r| r.replay.schedule.get(f as usize).copied()) else {
            return Ok(false);
        };
        let done = self.r.begin_frame()?;
        if let Some(d) = done {
            self.frame_done(d);
        }
        self.poll_capture_worker();
        let entries = self.replay.as_mut().unwrap().replay.changes.remove(&f).unwrap_or_default();
        let (pre, tick_entries): (Vec<_>, Vec<_>) = entries.into_iter().partition(|e| e.tick.is_none());
        for e in &pre {
            self.apply_change(&e.change).with_context(|| format!("replaying frame {f}"))?;
        }
        // Captures recorded for this frame.
        let wanted: Vec<CaptureRecord> =
            self.replay.as_ref().unwrap().replay.captures.iter().filter(|c| c.frame == f).cloned().collect();
        for c in wanted {
            let source: Source = serde_json::from_value(json!(c.source))?;
            self.add_task(CaptureTask {
                reply: None,
                source,
                region: c.region,
                out: c.out,
                total: 1,
                every: 1,
                next_frame: f,
                issued: 0,
                results: vec![None],
                paths: vec![None],
                inline: false,
                clip: false,
                start_frame: f,
            });
        }
        // --shots: what the player saw, every n frames. Not logged captures, so nothing to match.
        if let Some(n) = self.opts.shots
            && f.is_multiple_of(n.max(1))
        {
            let dir = self.replay.as_ref().unwrap().replay.dir.join("shots");
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            self.handle_capture("frame", &json!({"path": dir.join(format!("{f:06}.png")), "width": 960}))?;
            let rad = dir.join(format!("{f:06}.exr"));
            self.handle_capture("frame", &json!({"path": rad, "source": "radiance", "width": 960}))?;
            // Where it was, in the terms fly.goto and env.time take, to stand there again.
            if let Some(pv) = &self.planet {
                let (lat, lon, heading) = pv.flight.place();
                let at = json!({"lat": lat, "lon": lon, "alt_m": pv.flight.alt, "heading_deg": heading,
                    "pitch_deg": pv.flight.pitch.to_degrees(), "planet_time_s": self.planet_time()});
                std::fs::write(dir.join(format!("{f:06}.json")), at.to_string())?;
            }
        }
        let ticks = target.checked_sub(self.tick).context("replay schedule goes backwards")?;
        let mut tick_entries = tick_entries.into_iter().peekable();
        for _ in 0..ticks {
            while let Some(e) = tick_entries.next_if(|e| e.tick == Some(self.tick)) {
                self.apply_change(&e.change)?;
            }
            self.step_tick();
        }
        self.render_and_finish(start, 0.0, ticks, [0.0; 3])?;
        Ok(true)
    }

    fn step_tick(&mut self) {
        if self.planet.is_some() {
            let p = &self.params;
            let paces = [p.f32(self.pp.walk) as f64, p.f32(self.pp.brisk) as f64];
            let eye = p.f32(self.pp.eye) as f64;
            let (input, g) = (self.input, self.global());
            let pv = self.planet.as_mut().unwrap();
            pv.flight.tick(&input, TICK_DT, g, &mut pv.probe, paces, eye);
            self.sync_orbit();
            self.tick += 1;
            return;
        }
        let input = self.input;
        let before = DVec3::from(self.camera.pos);
        let ground = &self.ground;
        self.camera.tick(&input, TICK_DT, self.seed, &self.params, &self.pp, |x, z| {
            ground.disturbed_height(x, z).map(f64::from)
        });
        let step = self.footfall(before);
        self.ground_tick();
        self.stones_tick();
        // Wind and plants (G4).
        let t = self.planet_time();
        let w = &self.scene.weather;
        let (mut speed, mut dir) = if w.wind_set {
            let a = w.wind_dir_deg.to_radians();
            (w.wind_speed, glam::DVec2::new(-a.sin(), a.cos()))
        } else {
            crate::wind::regional(self.seed, t, self.orbit.local_solar_hour(t))
        };
        // A front brings its gust front and the wind behind it (W5 to G4).
        if let Some(f) = w.front {
            let (v, d) = f.wind(t, speed, (dir.x, dir.y));
            speed = v;
            dir = glam::DVec2::new(d.0, d.1);
        }
        self.wind.update(t, speed, dir);
        crate::wind::step(&mut self.shrubs, &self.wind, TICK_DT);
        self.audio_tick(before, step);
        self.tick += 1;
    }

    /// Begin spade work at (x, z): a bite when the spade is empty, a drop when it is full. The
    /// ground changes when the work is done, its effort time later (C8).
    fn spade_start(&mut self, dig: bool, x: f64, z: f64) -> Value {
        use crate::ground::Ground;
        if self.spade.busy.is_some() {
            return json!({"busy": true});
        }
        let (effort, volume) = if dig {
            if self.spade.load.is_some() {
                return json!({"error": "the spade is full"});
            }
            let c = self.ground.preview_dig(x, z, SPADE_RADIUS_M, SPADE_DEPTH_M);
            (c.effort_s, c.volume())
        } else {
            match &self.spade.load {
                Some(c) => (c.drop_effort_s(), c.volume()),
                None => return json!({"error": "the spade is empty"}),
            }
        };
        if volume < 1e-6 {
            return json!({"error": "nothing to dig"});
        }
        let ticks = (effort as f64 / TICK_DT).ceil().max(1.0) as u64;
        self.spade.busy = Some((dig, x, z, self.tick + ticks));
        let (i, j) = Ground::<crate::ground::WashBase>::cell_at(x, z);
        json!({"dig": dig, "effort_s": effort, "litres": volume * 1000.0, "cell": [i, j]})
    }

    /// Ground for this tick (S5): finish spade work that is due, relax slopes a bounded number of
    /// sweeps (I7), and pass changed ground to the tiles and the coarse mesh.
    fn ground_tick(&mut self) {
        if let Some((dig, x, z, done)) = self.spade.busy
            && self.tick >= done
        {
            self.spade.busy = None;
            if dig {
                self.spade.load = Some(self.ground.dig(x, z, SPADE_RADIUS_M, SPADE_DEPTH_M));
                self.spade.last_dig = Some((x, z));
            } else if let Some(c) = self.spade.load.take() {
                // Spoil is thrown, so it lands a little wider than the blade.
                self.ground.drop(x, z, SPADE_RADIUS_M * 1.5, &c);
            }
        }
        let t0 = Instant::now();
        self.ground.settle(GROUND_SWEEPS);
        let t_settle = t0.elapsed();
        // Water steps at 30 Hz (I7 budget; the pipe model is stable at this step for any depth
        // under about 0.9 m).
        if self.tick.is_multiple_of(2) {
            self.surface_water.rain = (self.weather_now().rain_mm_h / 3.6e6) as f32;
            self.open_wet = crate::water::open_wetness(self.open_wet, self.surface_water.rain, (2.0 * TICK_DT) as f32);
            self.update_stream();
            self.surface_water.step(2.0 * TICK_DT);
            // What the water cut and laid goes into the ground (I8) every two seconds; the
            // ground slumps around it.
            let changes =
                if self.tick.is_multiple_of(120) { self.surface_water.take_bed_changes() } else { Vec::new() };
            for c in changes {
                let cell = crate::water::CELL;
                let lo = (c.cell.0 as f64 * cell, c.cell.1 as f64 * cell);
                self.ground.water_work(lo, (lo.0 + cell, lo.1 + cell), c.cut, c.sand, c.silt);
            }
            let w = &self.surface_water;
            // The shaders get the water level (bed + depth; far below anything where dry) so stones
            // stand out of a film thinner than they are tall.
            let half2 = |a: f32, b: f32| f32::from_bits(f16_bits(a) as u32 | (f16_bits(b) as u32) << 16);
            self.r.set_water_cells((0..w.depth.len()).map(|k| {
                let d = w.depth[k];
                if d <= 2e-4 {
                    return [-1e6, half2(w.wet[k], 0.0), 0.0, 0.0];
                }
                let (ux, uz) = w.velocity(k);
                [w.bed()[k] + d, half2(w.wet[k], w.silt_concentration(k)), half2(ux, uz), 0.0]
            }));
        }
        let t_water = t0.elapsed();
        let changed = self.ground.take_changed();
        self.stones.ground_changed(&changed, &self.scene.objects, &mut self.ground);
        self.ground_dirty.extend(changed);
        if !self.ground_dirty.is_empty() && (self.tick.is_multiple_of(GROUND_PUSH_TICKS) || self.ground.is_settled()) {
            self.push_ground();
        }
        let t_all = t0.elapsed();
        if t_all.as_secs_f64() > 0.02 {
            log::info!(
                "slow ground/water tick: settle {:.1} ms, water {:.1} ms, push {:.1} ms",
                t_settle.as_secs_f64() * 1e3,
                (t_water - t_settle).as_secs_f64() * 1e3,
                (t_all - t_water).as_secs_f64() * 1e3
            );
        }
        self.hud.status = self.spade_status();
    }

    fn spade_status(&self) -> Vec<String> {
        let load = self.spade.load.as_ref().map(|c| {
            let names: Vec<&str> = c.taken.keys().map(|m| m.name()).collect();
            format!("spade: {:.1} L of {}, {:.1} kg", c.volume() * 1000.0, names.join(" and "), c.mass())
        });
        let busy = self.spade.busy.map(|(dig, _, _, done)| {
            let left = done.saturating_sub(self.tick) as f64 * TICK_DT;
            format!("{} ({left:.0} s)", if dig { "digging" } else { "throwing" })
        });
        let held = self.stones.held().map(|(id, kg)| {
            let m = self.scene.objects.get(id).map_or("stone", |o| crate::worldgen::MATERIALS[o.material as usize].0);
            format!("holding a {kg:.0} kg {m} stone (E sets it down where you look)")
        });
        load.into_iter().chain(busy).chain(held).collect()
    }

    /// The weather at the site now: the live overrides combined with a front's (W5). A storm set by
    /// hand and a front's rain do not add; the heavier wins.
    pub fn weather_now(&self) -> crate::scene::Weather {
        let mut w = self.scene.weather.clone();
        if let Some(f) = w.front {
            let l = f.at_site(self.planet_time());
            w.rain_mm_h = w.rain_mm_h.max(l.rain_mm_h);
            w.cloud_cover = w.cloud_cover.max(l.cover);
        }
        w
    }

    /// The deck's uniforms (shaders/clouds.glsl): the front's distance and direction, a hand-set
    /// cover, the deck's drift with the front, and the rain at the site.
    fn cloud_uniforms(&self) -> [[f32; 4]; 2] {
        let t = self.planet_time();
        let w = &self.scene.weather;
        let (s, (ux, uz), drift) = match w.front {
            Some(f) => {
                let moved = f.speed_m_s * (t - f.start_s) / 1000.0;
                // The texture rides with the front (wrapped far beyond any view).
                let m = moved.rem_euclid(400.0);
                (f.s_at(t), f.upwind(), (f.upwind().0 * m, f.upwind().1 * m))
            }
            None => (1e4, (0.0, 0.0), (0.0, 0.0)),
        };
        [
            [s as f32, ux as f32, uz as f32, w.cloud_cover as f32],
            [drift.0 as f32, drift.1 as f32, self.weather_now().rain_mm_h as f32, 0.0],
        ]
    }

    /// Start a front toward the site from upwind (W5): `dist_km` out, coming from where the wind
    /// blows from now.
    pub fn bring_front(&mut self, dist_km: f64) -> Result<Value> {
        let t = self.planet_time();
        let d = self.wind.dir;
        let from_deg = (-d.x).atan2(d.y).to_degrees().rem_euclid(360.0);
        let front = crate::weather::Front { start_s: t, dist_km, from_deg, speed_m_s: 12.0 };
        self.commit(Change::Dev { op: crate::scene::DevOp::Front { front: Some(front) } })?;
        Ok(json!({"front": front, "arrives_in_min": (front.arrival_s() - t) / 60.0}))
    }

    /// Stones for this tick (G3): step the rigid bodies and write the poses of those that moved
    /// back to the scene, which owns them as scenery again once they rest.
    fn stones_tick(&mut self) {
        let eye = DVec3::from(self.camera.pos);
        let f = self.camera.forward();
        let ahead = DVec3::new(f.x, 0.0, f.z).normalize_or(DVec3::NEG_Z);
        for (id, p, r) in self.stones.tick(eye, ahead, &self.scene.objects, &mut self.ground) {
            self.scene.set_pose(&id, p, r);
        }
    }

    /// The player's hands where they look, within reach: logged as a change (S8).
    pub fn hand_use(&mut self) -> Result<Value> {
        let eye = DVec3::from(self.camera.pos);
        let dir = self.camera.forward();
        let v = self.commit(Change::Hand { eye: eye.to_array(), dir: dir.to_array() })?;
        let kg = v.get("kg").and_then(Value::as_f64).unwrap_or(0.0);
        let m = v.get("material").and_then(Value::as_str).unwrap_or("stone");
        if v.get("lifted").is_some() {
            self.hud.toast(format!("You lift a {kg:.0} kg {m} stone"));
        } else if v.get("shoved").is_some() {
            self.hud.toast(format!("Too heavy to lift ({kg:.0} kg of {m}): you shove it"));
        } else if v.get("set_down").is_some() {
            self.hud.toast("You set the stone down");
        } else {
            self.hud.toast("nothing in reach: look at a stone near your feet");
        }
        Ok(v)
    }

    /// Hand the changed ground to the tiles (rebuilt in place) and lower the coarse mesh under it.
    fn push_ground(&mut self) {
        use crate::ground::CELL;
        use crate::nearfield::{GroundCell, TILE_M};
        let dirty = std::mem::take(&mut self.ground_dirty);
        let view: crate::nearfield::GroundView = std::sync::Arc::new(
            self.ground
                .touched()
                .filter(|(_, c)| c.disturbed)
                .filter_map(|(k, c)| {
                    c.surface().map(|s| (*k, GroundCell { top: c.top(), mat: s.mat, moisture: s.moisture }))
                })
                .collect(),
        );
        let mut keys = std::collections::BTreeSet::new();
        for &(i, j) in &dirty {
            for (di, dj) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (x, z) = ((i + di) as f64 * CELL, (j + dj) as f64 * CELL);
                keys.insert(((x / TILE_M).floor() as i32, (z / TILE_M).floor() as i32));
            }
        }
        // The water's bed follows the ground: re-read the water cells that hold a changed cell.
        {
            let to_w = |gi: i32| ((gi as f64 + 0.5) * CELL / crate::water::CELL).floor() as i32;
            let o = self.surface_water.origin;
            let mut cells = std::collections::BTreeSet::new();
            for &(i, j) in &dirty {
                cells.insert((to_w(i) - o.0, to_w(j) - o.1));
            }
            let bed = WorldBed { ground: &self.ground, seed: self.seed };
            for (i, j) in cells {
                self.surface_water.refresh_bed(&bed, (i, j), (i + 1, j + 1));
            }
        }
        let frame = self.frame_index();
        for nf in &mut self.nearfield {
            let rest = nf.patch(self.seed, &view, &dirty, &keys);
            nf.ground_changed(frame, &view, &rest);
        }
        // Coarse mesh: every quad must lie under the fine surface, so each vertex drops by the
        // most any cell in its four quads needs (bilinear weights sum to one).
        let wd = crate::worldgen::world(self.seed);
        let g = &wd.ground;
        let (n, half, sp) = (g.n as i64, g.half_extent(), g.spacing);
        let quad = |x: f64, z: f64| (((x + half) / sp).floor() as i64, ((z + half) / sp).floor() as i64);
        let mut verts = std::collections::BTreeSet::new();
        for &(i, j) in &dirty {
            let (qi, qj) = quad((i as f64 + 0.5) * CELL, (j as f64 + 0.5) * CELL);
            verts.extend([(qi, qj), (qi + 1, qj), (qi, qj + 1), (qi + 1, qj + 1)]);
        }
        // Only the quads around those vertices can change a vertex's drop: read the disturbed
        // cells in them (row by row from the ordered view), not the whole view, which grows with
        // everything the spade and the water have touched.
        let mut quads = std::collections::BTreeSet::new();
        for &(vi, vj) in &verts {
            quads.extend([(vi - 1, vj - 1), (vi, vj - 1), (vi - 1, vj), (vi, vj)]);
        }
        let mut drop: BTreeMap<(i64, i64), f64> = BTreeMap::new();
        let cell_of = |q: i64| ((q as f64 * sp - half) / CELL).floor() as i32;
        for &(qi, qj) in &quads {
            let (i0, i1) = (cell_of(qi), cell_of(qi + 1) + 1);
            let (j0, j1) = (cell_of(qj), cell_of(qj + 1) + 1);
            for i in i0..=i1 {
                for (&(ci, cj), c) in view.range((i, j0)..=(i, j1)) {
                    let (x, z) = ((ci as f64 + 0.5) * CELL, (cj as f64 + 0.5) * CELL);
                    if quad(x, z) != (qi, qj) {
                        continue;
                    }
                    let need = crate::nearfield::coarse_plane(self.seed, x, z) - c.top as f64 + 0.02;
                    if need > 0.0 {
                        for v in [(qi, qj), (qi + 1, qj), (qi, qj + 1), (qi + 1, qj + 1)] {
                            let d = drop.entry(v).or_insert(0.0);
                            *d = d.max(need);
                        }
                    }
                }
            }
        }
        let heights: Vec<(u32, f32)> = verts
            .into_iter()
            .filter(|&(i, j)| (0..n).contains(&i) && (0..n).contains(&j))
            .map(|(i, j)| {
                let y = wd.coarse[(j * n + i) as usize] - drop.get(&(i, j)).copied().unwrap_or(0.0);
                ((j * n + i) as u32, y as f32)
            })
            // Only vertices that move: each send rebuilds the whole mesh's BLAS and waits for the
            // GPU, 60 to 120 ms, which every footprint used to cost (B1).
            .filter(|&(k, y)| y != self.coarse_sent.get(&k).copied().unwrap_or(wd.coarse[k as usize] as f32))
            .collect();
        for &(k, y) in &heights {
            self.coarse_sent.insert(k, y);
        }
        if let Err(e) = self.r.set_ground_heights(&heights) {
            log::error!("ground mesh: {e:#}");
        }
    }

    /// Height of the ground surface the player sees at (x, z): the dug ground where there is
    /// some, else the generated surface.
    pub fn surface_height(&self, x: f64, z: f64) -> f64 {
        self.ground
            .disturbed_height(x, z)
            .map(f64::from)
            .unwrap_or_else(|| crate::nearfield::base_height(self.seed, x, z))
    }

    /// Work the spade where the player looks, within reach: logged as a change (S8).
    pub fn spade_use(&mut self) -> Result<Value> {
        let eye = DVec3::from(self.camera.pos);
        let f = self.camera.forward();
        let mut t = 0.0;
        while t < SPADE_REACH_M {
            t += 0.02;
            let p = eye + f * t;
            if p.y <= self.surface_height(p.x, p.z) {
                let dig = self.spade.load.is_none();
                let v = self.commit(Change::Spade { dig, x: p.x, z: p.z })?;
                if let Some(err) = v.get("error").and_then(Value::as_str) {
                    self.hud.toast(err.to_string());
                }
                return Ok(v);
            }
        }
        self.hud.toast("out of reach: look at the ground at your feet");
        Ok(json!({"error": "out of reach"}))
    }

    /// A footfall this tick, if the walked distance completed a step (S5): where the foot came
    /// down and the heading. The sole presses the ground (G5, C6); the sound plays it (S11).
    fn footfall(&mut self, before: DVec3) -> Option<(DVec3, f64)> {
        let cam = DVec3::from(self.camera.pos);
        let (sx, sz) = (cam.x - before.x, cam.z - before.z);
        let moved = (sx * sx + sz * sz).sqrt();
        if self.camera.free || moved == 0.0 {
            if moved == 0.0 {
                self.stride = self.stride.min(0.3);
            }
            return None;
        }
        let speed = moved / TICK_DT;
        // Step length grows with speed (about 0.72 m at 1.4 m/s; Grieve 1968).
        self.stride += moved;
        let step_len = 0.72 * (speed / 1.4).max(0.2).powf(0.6);
        if self.stride < step_len {
            return None;
        }
        self.stride -= step_len;
        self.foot_side = -self.foot_side;
        let right = DVec3::new(self.camera.yaw.cos(), 0.0, self.camera.yaw.sin());
        let foot = cam + right * (0.1 * self.foot_side as f64);
        let heading = sz.atan2(sx);
        // A sole about 27 by 10 cm (an adult boot).
        self.ground.press(foot.x, foot.z, heading, 0.27, 0.10);
        Some((foot, heading))
    }

    /// Sound for this tick (S11): footfalls from the walked distance, the wind and plants around the
    /// listener, and the propagation when the listener has moved. Output only; reads the world.
    fn audio_tick(&mut self, before: DVec3, step: Option<(DVec3, f64)>) {
        use crate::audio::{self, Bench, mixer};
        let cam = DVec3::from(self.camera.pos);
        let (sx, sz) = (cam.x - before.x, cam.z - before.z);
        let moved = (sx * sx + sz * sz).sqrt();
        let speed = moved / TICK_DT;
        let ground = crate::worldgen::ground_height(self.seed, cam.x, cam.z);
        let eye = cam.y - ground;
        if let Some((foot, _)) = step {
            {
                let i = crate::worldgen::surface_index(self.seed, foot.x, foot.z);
                let mut mat = crate::worldgen::ground_material(self.seed, i);
                // A twig or dry stem underfoot snaps.
                let drift = crate::worldgen::material_by_name("drift").unwrap_or(0);
                if self
                    .scene
                    .objects
                    .values()
                    .any(|o| o.material == drift && (o.pos.x - foot.x).powi(2) + (o.pos.z - foot.z).powi(2) < 0.09)
                {
                    mat = drift;
                }
                let name = crate::worldgen::MATERIALS[mat as usize].0;
                let material = audio::materials::ACOUSTIC.iter().position(|a| a.name == name).unwrap_or(0);
                self.audio.step(mixer::Step {
                    material,
                    speed: speed as f32,
                    side: self.foot_side,
                    seed: (self.tick as u32).wrapping_mul(2654435761) | 1,
                });
            }
        }
        let air = audio::acoustics::Air::at_elevation(self.site_elevation_m());
        let a4k = air.db_per_m()[1];
        let yaw = self.camera.yaw;
        // Head frame: x right, z ahead.
        let rel = |p: DVec3| {
            let d = p - cam;
            let (c, s) = (yaw.cos(), yaw.sin());
            [(d.x * c + d.z * s) as f32, d.y as f32, (d.x * s - d.z * c) as f32]
        };
        let w = self.wind.at(cam.x, cam.z, eye.max(0.5));
        let mut f = mixer::Frame {
            ear_wind_ms: (w.x * w.x + w.z * w.z).sqrt() as f32,
            sand_flux: self.wind.sand_flux(cam.x, cam.z) as f32,
            yaw: yaw as f32,
            full_scale_pa: self.params.f32(self.ap.full_scale),
            trim_db: self.ap.trim.map(|t| self.params.f32(t)),
            ..Default::default()
        };
        // The wind comes from the opposite of where it blows.
        let from = rel(cam - DVec3::new(self.wind.dir.x, 0.0, self.wind.dir.y));
        f.wind_from_az = from[0].atan2(from[2]);
        // Plants: the nearest within 25 m, each keeping its voice while it stays near.
        let mut near: Vec<(f64, usize)> = self
            .shrubs
            .iter()
            .enumerate()
            .map(|(i, s)| ((s.pos - cam).length_squared(), i))
            .filter(|(d, _)| *d < 625.0)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(mixer::MAX_SHRUBS);
        let keep: Vec<usize> = near.iter().map(|n| n.1).collect();
        for slot in self.shrub_slots.iter_mut() {
            if slot.is_some_and(|i| !keep.contains(&i)) {
                *slot = None;
            }
        }
        for i in keep {
            if !self.shrub_slots.contains(&Some(i))
                && let Some(free) = self.shrub_slots.iter_mut().find(|s| s.is_none())
            {
                *free = Some(i);
            }
        }
        // Voices are filled densely; an empty slot plays silence.
        for (k, slot) in self.shrub_slots.iter().enumerate() {
            if let Some(i) = slot {
                let s = &self.shrubs[*i];
                let top = s.pos + DVec3::Y * (s.size * 0.7);
                let v = self.wind.at(s.pos.x, s.pos.z, s.size * 0.7);
                f.shrubs[k] = mixer::ShrubSrc {
                    rel: rel(top),
                    crown_ms: (v.x * v.x + v.z * v.z).sqrt() as f32,
                    size: s.size as f32,
                    air_fc: audio::air_cutoff(a4k, (top - cam).length()),
                };
            }
        }
        f.n_shrubs = mixer::MAX_SHRUBS;
        let bench = Bench::from_i32(self.params.i32(self.ap.bench));
        if bench != Bench::World {
            for (k, (p, rate)) in self.water.iter().take(f.water.len()).enumerate() {
                f.water[k] = mixer::WaterSrc { rel: rel(*p), bubbles_per_s: *rate };
                f.n_water = k + 1;
            }
        }
        self.audio.frame(f);
        let seed = self.seed;
        let objects = &self.scene.objects;
        self.audio.update_acoustics(cam, DVec3::new(cam.x, ground + 0.05, cam.z), bench, air, || {
            let rocks = objects
                .values()
                .filter(|o| o.kind == crate::worldgen::Kind::Rock && o.scale > 0.25 && (o.pos - cam).length() < 40.0)
                .map(|o| {
                    let m = audio::materials::acoustic(o.material);
                    (o.pos + DVec3::Y * (o.scale * 0.3), o.scale * 0.5, m.alpha)
                })
                .collect();
            audio::geometry(bench, seed, rocks)
        });
    }

    /// Run `ticks` simulation steps, resuming tick-phase scripts before each. Returns script time in ms.
    fn run_ticks(&mut self, ticks: u64, _unused: Option<()>) -> Result<f64> {
        let mut script_ms = 0.0;
        for _ in 0..ticks {
            if self.scripts.iter().any(|s| s.due(self.frame_index(), self.tick, true)) {
                let t = Instant::now();
                self.tick_phase = Some(self.tick);
                self.run_scripts(Some(self.tick));
                self.tick_phase = None;
                script_ms += ms(t);
            }
            self.step_tick();
        }
        Ok(script_ms)
    }

    fn render_and_finish(&mut self, start: Instant, interval: f64, ticks: u64, cpu: [f64; 3]) -> Result<()> {
        let t_build = Instant::now();
        let f = self.frame_index();
        let pt = self.planet_time();
        let sky = self.orbit.sky(pt, &self.weather_now());
        self.last_sky = Some(sky);
        let mut u = self.uniforms(&sky, ticks);
        // The view as kept from frame to frame: in the site's frame when walking there; on the
        // planet in the planet's own, turned into this frame's local one (east, up, south at
        // the player) for the shaders.
        let (view, to_local) = match &self.planet {
            Some(pv) => {
                let f = &pv.flight;
                let (fwd, right) = (f.forward(), f.right());
                ([right, right.cross(fwd).normalize(), fwd, DVec3::from(f.pos)], f.to_local())
            }
            None => (
                [
                    DVec3::from_slice(&u.cam_right.map(f64::from)[..3]),
                    DVec3::from_slice(&u.cam_up.map(f64::from)[..3]),
                    DVec3::from_slice(&u.cam_fwd.map(f64::from)[..3]),
                    DVec3::from(self.camera.pos),
                ],
                glam::DMat3::IDENTITY,
            ),
        };
        let prev = self.prev_view.unwrap_or(view);
        let v4 = |v: DVec3, w: f32| [v.x as f32, v.y as f32, v.z as f32, w];
        u.prev_right = v4(to_local * prev[0], 0.0);
        u.prev_up = v4(to_local * prev[1], 0.0);
        u.prev_fwd = v4(to_local * prev[2], 0.0);
        u.cam_delta = v4(to_local * (view[3] - prev[3]), 0.0);
        let mut reference_done = None;
        if let Some(rb) = &mut self.reference {
            let j = probes::jitter(rb.done);
            u.reference = [j[0], j[1], rb.done as f32, 1.0];
            rb.done += 1;
            if rb.done >= rb.total {
                let moved = rb.camera != self.camera;
                reference_done = Some(json!({"frames": rb.total, "finished_frame": f, "camera": rb.camera,
                                             "camera_moved_while_building": moved}));
            }
        } else if let Some(n) = self.reference_info.get("frames").and_then(|v| v.as_f64()) {
            // Not building: z still tells the probes how many samples the reference holds.
            u.reference = [0.0, 0.0, n as f32, 0.0];
        }
        let (kernel, copy_history) = self.kernel_job();
        if let Some(pv) = &mut self.planet {
            // Planet tiles for this frame (M2): decided by the frame counter, so replays match.
            let e = self.r.extent;
            let th = (self.params.f32(self.pp.fov).to_radians() * 0.5).tan() as f64;
            let v = crate::globe::View {
                cam: DVec3::from(pv.flight.pos),
                vel: DVec3::from(pv.flight.vel),
                px_angle: 2.0 * th / e.height as f64,
                frame: f,
                cut: pv.cut,
                coarser: self.params.i32(self.rp.planet_coarser).clamp(0, 4) as u32,
            };
            pv.draws = pv.globe.update(&v);
            if let Some(c) = &mut pv.check
                && c.idle()
            {
                // The one-pixel check (dev): the next shot goes out when the last is done.
                let tiles = pv.draws.iter().filter(|d| !d.hidden).map(|d| (d.id, d.kind)).collect();
                c.send(crate::flycheck::Shot {
                    cam: v.cam,
                    px_angle: v.px_angle,
                    frame: f,
                    alt_m: pv.flight.alt,
                    tiles,
                });
            }
            for (slot, kind, verts) in pv.globe.uploads.drain(..) {
                self.r.planet_write(slot, kind, &verts)?;
            }
            for (slot, kind) in pv.globe.remesh.drain(..) {
                self.r.planet_remesh(slot, kind)?;
            }
            if pv.cut {
                self.r.planet_build_now()?;
            }
            pv.cut = false;
        } else {
            // Near-field tiles for this frame (R2): decided by the frame counter, so replays match.
            let (mut uploads, mut patches) = (Vec::new(), Vec::new());
            for (level, nf) in self.nearfield.iter_mut().enumerate() {
                nf.update(f, DVec3::from(self.camera.pos));
                uploads.extend(std::mem::take(&mut nf.uploads).into_iter().map(|(slot, verts)| (level, slot, verts)));
                patches.extend(
                    std::mem::take(&mut nf.patches).into_iter().map(|(slot, r, verts)| (level, slot, r, verts)),
                );
            }
            self.r.upload_tiles(&uploads)?;
            self.r.patch_tiles(&patches)?;
            if let Some(ar) = &mut self.around {
                let e = self.r.extent;
                let th = (self.params.f32(self.pp.fov).to_radians() * 0.5).tan() as f64;
                let cam = DVec3::from(self.camera.pos);
                let cut = ar.last.is_none_or(|l| (cam - l).length() > AROUND_JUMP_M);
                ar.last = Some(cam);
                ar.draws = ar.globe.update(&crate::globe::View {
                    cam: ar.origin + ar.to_local.transpose() * cam,
                    vel: DVec3::ZERO,
                    px_angle: 2.0 * th / e.height as f64,
                    frame: f,
                    cut,
                    coarser: self.params.i32(self.rp.planet_coarser).clamp(0, 4) as u32,
                });
                for (slot, kind, verts) in ar.globe.uploads.drain(..) {
                    self.r.planet_write(slot, kind, &verts)?;
                }
                for (slot, kind) in ar.globe.remesh.drain(..) {
                    self.r.planet_remesh(slot, kind)?;
                }
                if cut {
                    self.r.planet_build_now()?;
                }
            }
        }
        let (instances, lights) = self.draw_lists(f);

        // Capture jobs due this frame.
        let mut jobs = Vec::new();
        for (&tid, t) in self.tasks.iter_mut() {
            if t.issued < t.total && t.next_frame <= f {
                jobs.push(CaptureJob {
                    id: (tid << 16) | t.issued as u64,
                    source: t.source,
                    region: t.region,
                    out: t.out,
                });
                t.issued += 1;
                t.next_frame = f + t.every;
            }
        }
        let probe = if self.probes.is_empty() {
            None
        } else {
            let (job, reply) = self.probes.remove(0);
            if let Some(r) = reply {
                self.probe_waiters.insert(job.id, r);
            }
            Some(job)
        };
        let build_ms = ms(t_build);
        if let Some(pv) = &self.planet {
            self.hud.status = crate::playtest::flight_status(&pv.flight);
        }
        let hud = self.hud.lines(self.hour_now(), self.r.frame_index());
        let scale = if self.r.extent.height >= 1200 { 2 } else { 1 };
        self.r.set_hud(&hud, scale);
        {
            // The water grid relative to the camera, in f64 then rounded (camera-relative rendering).
            let w = &self.surface_water;
            let c = &self.camera.pos;
            let cell = crate::water::CELL;
            self.r.set_water_head([
                (w.origin.0 as f64 * cell - c[0]) as f32,
                (w.origin.1 as f64 * cell - c[2]) as f32,
                cell as f32,
                w.n as f32,
                self.weather_now().rain_mm_h as f32,
                (self.tick as f64 * TICK_DT % 3600.0) as f32,
                c[1] as f32,
                self.open_wet,
            ]);
        }
        let t_render = Instant::now();
        let ok = self.r.render(
            &u,
            &instances,
            &lights,
            renderer::Measure { captures: jobs, probe, kernel, copy_history },
        )?;
        self.prev_view = Some(view);
        if ok {
            self.settle_eye = false;
            self.drop_history = false;
        }
        if let Some(info) = reference_done {
            self.reference = None;
            self.reference_info = info.clone();
            if let Some((reply, received)) = self.reference_reply.take() {
                self.deferred.push((reply, info, received));
            }
        }
        if !ok && self.r.swap.is_some() {
            let e = self.r.extent;
            self.r.resize(e)?;
        }
        let render_ms = ms(t_render);

        let t_after = Instant::now();
        let now = Instant::now();
        for (reply, mut v, received) in self.deferred.drain(..) {
            v["latency_ms"] = json!(round2(now.duration_since(received).as_secs_f64() * 1e3));
            v["shown_frame"] = json!(f);
            reply.ok(v);
        }
        self.poll_audio_clip();
        if let Some((detected, compile_ms)) = self.pending_reload.take() {
            self.shader_status["last_reload"] = json!({
                "compile_ms": round2(compile_ms),
                "detected_to_present_ms": round2(now.duration_since(detected).as_secs_f64() * 1e3),
                "shown_frame": f,
            });
        }
        if let Some(log) = &mut self.log {
            log.frame(f, self.tick)?;
            // T4: the player's path, once a second.
            if f.is_multiple_of(60) {
                log.path(f, self.tick, &self.camera)?;
            }
        }
        self.state_checkpoint(f)?;
        let after_ms = ms(t_after);
        self.telemetry.push(FrameRec {
            frame: f,
            interval_ms: (interval * 1e3) as f32,
            cpu: [
                ms(start) as f32,
                cpu[0] as f32,
                (cpu[1] + after_ms) as f32,
                cpu[2] as f32,
                build_ms as f32,
                render_ms as f32,
            ],
            gpu: None,
        });
        Ok(())
    }

    fn uniforms(&self, sky: &env::Sky, ticks: u64) -> FrameUniforms {
        let mut u = self.site_uniforms(sky, ticks);
        if let Some(pv) = &self.planet {
            // The planet game: the camera in the local frame at the player, their height above
            // the sea, and none of the site's weather, sand or water.
            let f = &pv.flight;
            let m = f.to_local();
            let (fwd, right) = (m * f.forward(), m * f.right());
            let up = right.cross(fwd).normalize();
            let v3 = |v: DVec3, w: f32| [v.x as f32, v.y as f32, v.z as f32, w];
            u.cam_right = v3(right, u.cam_right[3]);
            u.cam_up = v3(up, u.cam_up[3]);
            u.cam_fwd = v3(fwd, 0.0);
            u.atmo[0] = ((DVec3::from(f.pos).length() - self.global().radius_m) / 1000.0) as f32;
            u.ints[2] = 0;
            u.cam_world = [0.0; 4];
            u.wind = [1.0, 0.0, 0.0, 0.0];
            u.sand = [0.0, 0.05, 0.0, 0.0];
            u.cloud = [1e4, 0.0, 0.0, 0.0];
            u.cloud2 = [0.0; 4];
            u.planet = [1.0, 1.0e8, 4.0e-6, u.planet[3]];
        }
        u
    }

    fn site_uniforms(&self, sky: &env::Sky, ticks: u64) -> FrameUniforms {
        let fwd = self.camera.forward();
        let right = DVec3::new(self.camera.yaw.cos(), 0.0, self.camera.yaw.sin());
        let up = right.cross(fwd).normalize();
        let e = self.r.extent;
        let th = (self.params.f32(self.pp.fov).to_radians() * 0.5).tan();
        let v4 = |v: DVec3, w: f32| [v.x as f32, v.y as f32, v.z as f32, w];
        let p = &self.params;
        let rp = &self.rp;
        // A level-0 cell of the planet's tiles: a quarter of the way round, over the tile's cells.
        let cell0 = std::f64::consts::FRAC_PI_2 * self.global().radius_m / linger_planet::tile::TILE as f64;
        FrameUniforms {
            planet: [0.0, 3.0e5, 0.0, cell0 as f32],
            cam_right: v4(right, th),
            cam_up: v4(up, e.width as f32 / e.height as f32),
            cam_fwd: v4(fwd, 0.0),
            res: [e.width as f32, e.height as f32, 1.0 / e.width as f32, 1.0 / e.height as f32],
            sun_dir: v4(sky.sun_dir, sky.sun_toa_lux as f32),
            sun_color: [sky.sun_color[0], sky.sun_color[1], sky.sun_color[2], sky.sun_angular_radius as f32],
            moon_dir: v4(sky.moon_dir, sky.moon_toa_lux as f32),
            moon_color: [sky.sun_color[0], sky.sun_color[1], sky.sun_color[2], sky.moon_angular_radius as f32],
            atmo: [
                ((self.site_elevation_m() + self.camera.pos[1]) / 1000.0) as f32,
                p.f32(self.ep.airglow),
                sky.moon_albedo as f32,
                if self.drop_history || self.settle_eye { 1.0 } else { 0.0 },
            ],
            star_x: v4(sky.celestial_to_local.x_axis, 0.0),
            star_y: v4(sky.celestial_to_local.y_axis, 0.0),
            star_z: v4(sky.celestial_to_local.z_axis, 0.0),
            stars_info: [
                self.r.star_stats.horizontal_lux,
                2.0 * th / e.height as f32,
                self.r.star_stats.brightest_lux,
                0.0,
            ],
            ints: [
                self.frame_index() as u32,
                self.tick as u32,
                (self.scene.lights.len() + self.camera.lamp as usize).min(renderer::MAX_LIGHTS) as u32,
                p.i32(if self.planet.is_some() { rp.planet_sky_samples } else { rp.sky_samples }) as u32,
            ],
            eye: [
                (ticks as f64 * TICK_DT) as f32,
                p.f32(rp.tau_light),
                p.f32(rp.tau_dark),
                if self.settle_eye { 1.0 } else { 0.0 },
            ],
            eye2: [p.f32(rp.cone_regen), p.f32(rp.rod_regen), p.f32(rp.display_white), p.f32(rp.noise_photons)],
            eye3: [
                p.f32(rp.rod_tint),
                if p.bool(rp.glare) { 1.0 } else { 0.0 },
                if p.bool(rp.noise) { 1.0 } else { 0.0 },
                0.0,
            ],
            view: [
                p.i32(rp.view_mode) as f32,
                p.f32(rp.exposure_bias),
                p.f32(rp.manual_ev),
                if p.bool(rp.auto_exposure) { 1.0 } else { 0.0 },
            ],
            cam_world: [self.camera.pos[0] as f32, self.camera.pos[1] as f32, self.camera.pos[2] as f32, 0.0],
            wind: {
                let (cx, cz) = (self.camera.pos[0], self.camera.pos[2]);
                let us = self.wind.ustar_at(cx, cz).max(1e-3);
                // Grains hop at a few times u*; the layer holds flux / (speed x height).
                let (speed, height) = (4.0 * us, 0.05);
                let c = self.wind.sand_flux(cx, cz) / (speed * height);
                [self.wind.dir.x as f32, self.wind.dir.y as f32, c as f32, (self.planet_time() % 100_000.0) as f32]
            },
            sand: [(4.0 * self.wind.ustar_at(self.camera.pos[0], self.camera.pos[2])) as f32, 0.05, 0.0, 0.0],
            cloud: self.cloud_uniforms()[0],
            cloud2: {
                // w: wind speed at 2 m (m/s), which slants the falling rain.
                let w = self.wind.at(self.camera.pos[0], self.camera.pos[2], 2.0);
                let mut c = self.cloud_uniforms()[1];
                c[3] = (w.x * w.x + w.z * w.z).sqrt() as f32;
                c
            },
            // Motion and reference fields are filled in by render_and_finish.
            ..Default::default()
        }
    }

    fn draw_lists(&self, frame: u64) -> (Vec<DrawInstance>, Vec<DrawLight>) {
        // The planet's tiles, for a frame `m` (planet axes to local) with the camera at `cam`.
        let tiles = |draws: &[crate::globe::Draw], m: glam::DMat3, cam: DVec3| -> Vec<DrawInstance> {
            let rot = Some(glam::DQuat::from_mat3(&m));
            draws
                .iter()
                .map(|d| DrawInstance {
                    mesh: MeshKey::Planet(d.slot),
                    material: crate::worldgen::MAT_LAND,
                    pos: m * (d.centre - cam),
                    yaw: 0.0,
                    scale: 1.0,
                    lean: glam::DVec2::ZERO,
                    rot,
                    mask: d.mask,
                    // Bits 16 up: the tile's level, for the cell size a ray leaves it by.
                    fade: d.fade | (d.id.level as u32) << 16,
                })
                .collect()
        };
        if let Some(pv) = &self.planet {
            return (tiles(&pv.draws, pv.flight.to_local(), DVec3::from(pv.flight.pos)), Vec::new());
        }
        let cam = DVec3::from(self.camera.pos);
        let mut inst = vec![DrawInstance {
            mesh: MeshKey::Ground,
            material: crate::worldgen::MAT_SAND,
            pos: -cam,
            yaw: 0.0,
            scale: 1.0,
            lean: glam::DVec2::ZERO,
            rot: None,
            mask: 0xff,
            fade: 0,
        }];
        if let Some(ar) = &self.around {
            // What lies over the horizon could only cast a shadow; it is left out.
            let near: Vec<_> = ar.draws.iter().filter(|d| !d.hidden).copied().collect();
            inst.extend(tiles(&near, ar.to_local, ar.origin + ar.to_local.transpose() * cam));
        }
        // A key's finest ready tile is drawn, fading into the next coarser one in its band (R3).
        for (level, slot, corner, mask, fade) in
            crate::nearfield::draw_tiles(&self.nearfield, frame, cam, self.params.i32(self.rp.tile_skip) as u32)
        {
            inst.push(DrawInstance {
                mesh: MeshKey::Tile(level as u32, slot as u32),
                material: crate::worldgen::MAT_SAND,
                pos: corner - cam,
                yaw: 0.0,
                scale: 1.0,
                lean: glam::DVec2::ZERO,
                rot: None,
                mask,
                fade,
            });
        }
        for (id, o) in self.scene.objects.iter() {
            inst.push(DrawInstance {
                mesh: renderer::mesh_for(o.kind, o.variant),
                material: o.material,
                pos: o.pos - cam,
                yaw: o.yaw,
                scale: o.scale,
                lean: self.shrub_index.get(id).map(|&k| self.shrubs[k].sway.lean).unwrap_or_default(),
                rot: o.rot,
                mask: 0xff,
                fade: 0,
            });
        }
        let light = |pos: DVec3, lumens: f64, kelvin: f64, radius: f64| {
            let c = env::kelvin_rgb(kelvin);
            let cd = (lumens / (4.0 * std::f64::consts::PI)) as f32;
            DrawLight { pos: pos - cam, intensity: [c[0] * cd, c[1] * cd, c[2] * cd], radius: radius as f32 }
        };
        let mut lights = Vec::new();
        // The carried lamp first, so it is always among the eye's glare sources.
        if self.camera.lamp {
            let p = &self.params;
            lights.push(light(
                self.camera.lamp_pos(),
                p.f32(self.pp.lamp_lumens) as f64,
                p.f32(self.pp.lamp_kelvin) as f64,
                0.02,
            ));
        }
        lights.extend(self.scene.lights.values().map(|l| light(l.pos, l.lumens, l.kelvin, l.radius)));
        (inst, lights)
    }

    fn frame_done(&mut self, d: renderer::FrameDone) {
        self.telemetry.set_gpu(d.frame, d.gpu);
        self.eye = d.eye;
        for c in d.captures {
            let tid = c.id >> 16;
            let idx = (c.id & 0xffff) as usize;
            let Some(t) = self.tasks.get(&tid) else { continue };
            let _ = self.cap_tx.send(WorkerJob {
                task: tid,
                index: idx,
                frame: c.frame,
                job: c.job,
                data: c.data,
                path: t.paths.get(idx).cloned().flatten(),
                inline: t.inline,
            });
        }
        if let Some(k) = d.kernel
            && let Some(run) = self.kernel_runs.front_mut()
            && run.id == k.id >> 16
        {
            run.results.push(k);
            if run.results.len() as u32 >= run.frames {
                let mut run = self.kernel_runs.pop_front().unwrap();
                let v = probes::summarize(&run);
                if let Some(r) = run.reply.take() {
                    r.ok(v);
                }
            }
        }
        for p in d.probes {
            if let Some(r) = self.probe_waiters.remove(&p.id) {
                let readings: Vec<Value> = p
                    .values
                    .iter()
                    .map(|v| {
                        json!({"sun_lux": v[0], "sky_lux": v[1], "lamps_lux": v[2], "moon_lux": v[3],
                               "total_lux": v[0] + v[1] + v[2] + v[3]})
                    })
                    .collect();
                r.ok(json!({"frame": p.frame, "readings": readings}));
            }
        }
    }

    /// The measurement kernel for this frame, and whether to keep last frame's radiance (T3).
    fn kernel_job(&mut self) -> (Option<KernelJob>, bool) {
        let Some(run) = self.kernel_runs.front_mut() else { return (None, false) };
        let history = run.needs_history();
        if run.warmup > 0 {
            run.warmup -= 1;
            return (None, history);
        }
        if run.issued >= run.frames {
            return (None, false);
        }
        let Some(&pipeline) = self.r.pipelines.get(&format!("kernel:{}", run.name)) else {
            let run = self.kernel_runs.pop_front().unwrap();
            if let Some(r) = run.reply {
                r.err(format!("kernel {} is no longer loaded (compile error?)", run.name));
            }
            return (None, false);
        };
        run.issued += 1;
        (Some(KernelJob { id: (run.id << 16) | run.issued as u64, pipeline, params: run.params }), history)
    }

    /// Queue a measurement kernel run. On error the reply is handed back with the error.
    pub fn start_kernel_run(&mut self, p: &Value, reply: Reply) -> Result<(), Box<(Reply, anyhow::Error)>> {
        let r = (|| -> Result<KernelRun> {
            let name = p.get("name").and_then(|v| v.as_str()).context("name is required")?.to_string();
            if !self.r.pipelines.contains_key(&format!("kernel:{name}")) {
                bail!("no kernel {name}: add shaders/probes/{name}.comp (probe.list shows the loaded ones)");
            }
            if self.replay.is_some() {
                bail!("kernels do not run during replay");
            }
            let sun_lux = self.last_sky.map(|s| s.sun_lux as f32).unwrap_or(0.0);
            let (mut params, frames) = probes::default_params(&name, self.eye[0], sun_lux);
            probes::apply_params(&mut params, p.get("params").unwrap_or(&Value::Null))?;
            let frames = p.get("frames").and_then(|v| v.as_u64()).map(|v| v as u32).unwrap_or(frames).clamp(1, 3600);
            let id = self.next_kernel;
            self.next_kernel += 1;
            let mut context = json!({"eye_adapted_cd_m2": self.eye[0], "sun_lux": sun_lux,
                                     "render.sky_samples": self.params.i32(self.rp.sky_samples),
                                     "render.planet_sky_samples": self.params.i32(self.rp.planet_sky_samples)});
            if name == "delta_e" {
                if self.reference_info.is_null() {
                    bail!("no reference yet: run reference.build first, with the camera still");
                }
                context["reference"] = self.reference_info.clone();
                context["camera_matches_reference"] = json!(self.reference_info["camera"] == json!(self.camera));
            }
            let mut run = KernelRun {
                id,
                name,
                params,
                frames,
                warmup: 0,
                issued: 0,
                results: Vec::new(),
                reply: None,
                extent: [self.r.extent.width, self.r.extent.height],
                context,
            };
            run.warmup = if run.needs_history() { 1 } else { 0 };
            Ok(run)
        })();
        match r {
            Ok(mut run) => {
                run.reply = Some(reply);
                self.kernel_runs.push_back(run);
                Ok(())
            }
            Err(e) => Err(Box::new((reply, e))),
        }
    }

    pub fn add_task(&mut self, t: CaptureTask) -> u64 {
        let id = self.next_task;
        self.next_task += 1;
        self.tasks.insert(id, t);
        id
    }

    pub fn poll_capture_worker(&mut self) {
        while let Ok(done) = self.cap_rx.try_recv() {
            let Some(t) = self.tasks.get_mut(&done.task) else { continue };
            let mut v = done.result;
            v["hash"] = json!(done.hash);
            let key = format!("{:?}{:?}{:?}", t.source, t.region, t.out).to_lowercase();
            let rec = CaptureRecord {
                frame: done.frame,
                source: format!("{:?}", t.source).to_lowercase(),
                region: done.job.region,
                out: done.job.out,
                hash: done.hash.clone(),
            };
            // Kernel output is a measurement, not a rendered frame, and kernels are not replayed.
            if let Some(log) = &mut self.log
                && t.source != Source::Kernel
            {
                let _ = log.capture(&rec);
            }
            if let Some(rd) = &mut self.replay {
                let k = (done.frame, format!("{:?}{:?}{:?}", rec.source, rec.region, rec.out));
                match rd.expected.get(&k) {
                    Some(h) if *h == done.hash => rd.matched += 1,
                    Some(h) => rd
                        .mismatched
                        .push(json!({"frame": done.frame, "source": rec.source, "expected": h, "got": done.hash})),
                    None => {}
                }
            }
            let _ = key;
            if done.index < t.results.len() {
                t.results[done.index] = Some(v);
            }
            if t.results.iter().all(|r| r.is_some()) {
                let t = self.tasks.remove(&done.task).unwrap();
                let results: Vec<Value> = t.results.into_iter().flatten().collect();
                if let Some(r) = t.reply {
                    if t.clip {
                        let summary = self.telemetry.summary(0, Some(t.start_frame));
                        r.ok(json!({"frames": results, "timings_during_clip": summary}));
                    } else {
                        r.ok(results.into_iter().next().unwrap_or(Value::Null));
                    }
                }
            }
        }
    }

    fn poll_link(&mut self) {
        let Some(link) = &self.link else { return };
        let incoming: Vec<_> = link.rx.try_iter().collect();
        for inc in incoming {
            // T4: every live request goes in the session log (not replayed; changes are logged separately).
            if inc.method != "ping"
                && let Some(log) = &mut self.log
            {
                let _ = log.request(self.r.frame_index(), &inc.method, &inc.params);
            }
            self.handle(&inc.method, inc.params, Reply::Link(inc.reply), inc.received);
        }
    }

    fn poll_shaders(&mut self) -> Result<()> {
        let Some(w) = &self.watcher else { return Ok(()) };
        let results: Vec<_> = w.results.try_iter().collect();
        for res in results {
            let mut swapped = Vec::new();
            for c in res.compiled {
                let h = hash::hex(c.hash);
                let Some(p) = c.pipeline else { continue };
                if self.shader_hashes.get(&c.name) == Some(&h) {
                    unsafe { self.r.ctx.device.destroy_pipeline(p, None) };
                    continue;
                }
                if let Some(log) = &self.log {
                    log.store_spirv(&h, &c.spirv)?;
                }
                self.r.install_pipeline(&c.name, p);
                self.commit(Change::Shader { name: c.name.clone(), hash: h })?;
                swapped.push(c.name);
            }
            let errors: Vec<Value> = res.errors.iter().map(|(n, e)| json!({"shader": n, "error": e})).collect();
            for (n, e) in &res.errors {
                log::warn!("shader {n} failed; keeping the previous version:\n{e}");
            }
            self.shader_status = json!({"errors": errors, "swapped": swapped, "compile_ms": round2(res.compile_ms),
                                        "last_reload": self.shader_status.get("last_reload").cloned().unwrap_or(Value::Null)});
            if !swapped.is_empty() {
                self.pending_reload = Some((res.detected, res.compile_ms));
            }
        }
        Ok(())
    }

    /// Resume due scripts. `tick` is Some inside the tick loop.
    pub fn run_scripts(&mut self, tick: Option<u64>) {
        if self.scripts.is_empty() {
            return;
        }
        let mut scripts = std::mem::take(&mut self.scripts);
        let f = self.frame_index();
        for s in scripts.iter_mut() {
            if !s.due(f, self.tick, tick.is_some()) {
                continue;
            }
            let now = Instant::now();
            s.resume(f, self.tick, &mut |m, p, slot| self.handle(m, p, Reply::Slot(slot), now));
            if s.state != crate::script::State::Running {
                let st = s.status();
                for w in s.waiters.drain(..) {
                    w.ok(st.clone());
                }
            }
        }
        // Scripts started by scripts are appended while we held the list.
        scripts.append(&mut self.scripts);
        self.scripts = scripts;
    }

    pub fn shutdown(&mut self) -> Result<Value> {
        for d in self.r.drain()? {
            self.frame_done(d);
        }
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while !self.tasks.is_empty() && Instant::now() < deadline {
            self.poll_capture_worker();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let f = self.frame_index();
        if self.replay.is_some() {
            self.state_checkpoint(f)?;
        }
        let end_state = self.state_hashes();
        if let Some(log) = &mut self.log {
            let mut h = end_state.clone();
            h["at"] = json!(f);
            log.state(&h)?;
            log.finish(f)?;
        }
        Ok(match &self.replay {
            Some(rd) => json!({"frames": f, "captures_checked": rd.expected.len(), "captures_matched": rd.matched,
                               "states_checked": rd.replay.states.len(), "states_matched": rd.states_matched,
                               "mismatched": rd.mismatched, "state_hash": self.state_hashes()}),
            None => {
                json!({"frames": f, "session": self.log.as_ref().map(|l| l.dir.display().to_string()), "state_hash": end_state})
            }
        })
    }

    /// Every 300 frames the live game logs its state hashes, keyed by the frame just rendered;
    /// a replay checks them at the same point. The final state is checked at shutdown.
    fn state_checkpoint(&mut self, at: u64) -> Result<()> {
        if self.log.is_some() && at.is_multiple_of(300) {
            let mut h = self.state_hashes();
            h["at"] = json!(at);
            if let Some(log) = &mut self.log {
                log.state(&h)?;
            }
        }
        let expected = self.replay.as_ref().and_then(|rd| rd.replay.states.get(&at).cloned());
        if let Some(mut exp) = expected {
            exp.as_object_mut().map(|o| o.remove("at"));
            let got = self.state_hashes();
            let rd = self.replay.as_mut().unwrap();
            if exp == got {
                rd.states_matched += 1;
            } else {
                rd.mismatched.push(json!({"at_frame": at, "state_expected": exp, "state_got": got}));
            }
        }
        Ok(())
    }

    pub fn state_hashes(&self) -> Value {
        let mut hs = StableHasher::default();
        self.scene.hash_into(&mut hs);
        let mut he = StableHasher::default();
        self.scene.hash_env_into(&mut he);
        he.u64(self.tick);
        he.f64(self.start_planet_s);
        he.f64(self.wind.speed10);
        for s in &self.shrubs {
            he.f64(s.sway.lean.x);
            he.f64(s.sway.lean.y);
        }
        let mut hc = StableHasher::default();
        hc.str(&serde_json::to_string(&self.camera).unwrap_or_default());
        if let Some(pv) = &self.planet {
            pv.flight.hash_into(&mut hc);
            pv.globe.hash_into(&mut hc);
        }
        if let Some(ar) = &self.around {
            ar.globe.hash_into(&mut hc);
        }
        let mut hp = StableHasher::default();
        self.params.hash_into(&mut hp);
        let mut ho = StableHasher::default();
        ho.str(&serde_json::to_string(&self.scene.overlay).unwrap_or_default());
        let mut all = StableHasher::default();
        for h in [&hs, &he, &hc, &hp, &ho] {
            all.u64(h.finish());
        }
        json!({"tick": self.tick, "scene": hash::hex(hs.finish()), "env": hash::hex(he.finish()),
               "camera": hash::hex(hc.finish()), "params": hash::hex(hp.finish()), "overlay": hash::hex(ho.finish()),
               "total": hash::hex(all.finish())})
    }

    pub fn title(&self) -> String {
        let s = self.telemetry.summary(60, None);
        format!(
            "Linger [dev] frame {} tick {} | {:.1} fps | overlay {} change(s)",
            self.frame_index(),
            self.tick,
            s["fps"].as_f64().unwrap_or(0.0),
            self.scene.overlay.len()
        )
    }

    pub fn save_views(&self) {
        let p = self.opts.sessions_dir.join("views.json");
        let _ = std::fs::create_dir_all(&self.opts.sessions_dir);
        let _ = std::fs::write(p, serde_json::to_string_pretty(&self.views).unwrap_or_default());
    }
}

fn load_views(dir: &std::path::Path) -> BTreeMap<String, Camera> {
    std::fs::read_to_string(dir.join("views.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

pub fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

pub(crate) fn now_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (d, s) = (secs / 86400, secs % 86400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = d as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}T{:02}-{:02}-{:02}Z", s / 3600, (s / 60) % 60, s % 60)
}

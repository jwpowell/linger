//! Running the map: headless (an agent's, driven over the live link) or in a window (drag to pan,
//! wheel to zoom about the pointer, keys and on-screen help for a playtest: a typed seed, notes
//! saved with a picture of the view). Both answer the same `map.*` link methods (dev only, I16).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ash::vk;
use linger_link::{Incoming, LinkServer, Replier};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use serde_json::{Value, json};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use super::Map;
use super::gpu::MapGpu;
use super::view::View;
use crate::gfx::ctx::Ctx;

pub struct MapArgs {
    pub seed: u64,
    pub width: u32,
    pub height: u32,
    pub vsync: bool,
    pub validation: bool,
    pub link: Option<String>,
    /// Centre on (lat, lon), this many metres across (`--at`).
    pub at: Option<(f64, f64, Option<f64>)>,
}

const METHODS: &[(&str, &str)] = &[
    ("help", "this list"),
    ("map.view", "lat, lon (degrees), span_m (metres across the window): centre the view, north up"),
    ("map.pan", "dx, dy (pixels): drag the map"),
    ("map.zoom", "f (below 1 zooms in), x, y (pixel, default centre)"),
    ("map.stats", "tile latency, holes, regeneration time; reset=true clears"),
    ("map.settle", "reply when every wanted tile has arrived (timeout_s, default 30)"),
    ("map.frame", "path: save the next frame as PNG"),
    ("map.seed", "seed: regenerate the planet"),
    (
        "map.layer",
        "name: relief, plates, uplift, temperature, rainfall, biomes, rivers or channels (omit to step to the next)",
    ),
    ("map.tour", "seconds, span_m (end), pan_x, pan_y (px a frame): fly the view at frame rate, reply with stats"),
    ("quit", "exit"),
];

/// Link requests waiting on a later frame.
#[derive(Default)]
struct Waiting {
    frames: Vec<(PathBuf, Replier)>,
    /// Captures nobody waits on (a playtest note's picture).
    shots: Vec<PathBuf>,
    settles: Vec<(Instant, Replier)>,
    tour: Option<Tour>,
}

/// A scripted flight over the map at frame rate: zoom by a fixed factor each frame toward a span,
/// panning steadily, then wait for the last tiles and reply with the stats.
struct Tour {
    frames_left: u64,
    zoom: f64,
    pan: (f64, f64),
    reply: Replier,
}

fn start_link(addr: &Option<String>) -> Result<Option<LinkServer>> {
    let Some(a) = addr else { return Ok(None) };
    if !cfg!(feature = "dev") {
        return Ok(None);
    }
    let l = LinkServer::start(a)?;
    log::info!("map live link listening on {}", l.addr);
    if a.ends_with(":0") {
        std::fs::create_dir_all("sessions")?;
        std::fs::write(linger_link::AGENT_ADDR_FILE, l.addr.to_string())?;
    }
    Ok(Some(l))
}

fn f(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(Value::as_f64)
}

/// Handle one request; true to quit.
fn handle(map: &mut Map, w: &mut Waiting, inc: Incoming) -> bool {
    let (p, r) = (inc.params, inc.reply);
    let rad = map.tiles.global.radius_m;
    let ext = map.gpu.extent;
    match inc.method.as_str() {
        "ping" => r.ok(json!("pong")),
        "help" => r.ok(json!(METHODS.iter().map(|(m, d)| json!({"method": m, "params": d})).collect::<Vec<_>>())),
        "map.view" => {
            let cur = map.view.describe(rad, ext.width);
            let lat = f(&p, "lat").unwrap_or(cur["lat"].as_f64().unwrap_or(0.0));
            let lon = f(&p, "lon").unwrap_or(cur["lon"].as_f64().unwrap_or(0.0));
            let span = f(&p, "span_m").unwrap_or(cur["span_m"].as_f64().unwrap_or(1e6));
            map.view.goto(lat, lon, span, ext.width, rad);
            r.ok(map.view.describe(rad, ext.width));
        }
        "map.pan" => {
            map.view.pan(f(&p, "dx").unwrap_or(0.0), f(&p, "dy").unwrap_or(0.0), rad);
            r.ok(map.view.describe(rad, ext.width));
        }
        "map.zoom" => {
            let x = f(&p, "x").unwrap_or(ext.width as f64 * 0.5);
            let y = f(&p, "y").unwrap_or(ext.height as f64 * 0.5);
            map.view.zoom_at(f(&p, "f").unwrap_or(0.5), x, y, ext.width, ext.height, rad);
            r.ok(map.view.describe(rad, ext.width));
        }
        "map.stats" => {
            let s = map.stats();
            if p.get("reset").and_then(Value::as_bool) == Some(true) {
                map.reset_stats();
            }
            r.ok(s);
        }
        "map.settle" => {
            let t = f(&p, "timeout_s").unwrap_or(30.0);
            w.settles.push((Instant::now() + Duration::from_secs_f64(t), r));
        }
        "map.frame" => {
            let path = p.get("path").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(format!(
                    "captures/map-{}.png",
                    std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis()
                ))
            });
            w.frames.push((path, r));
        }
        "map.tour" => {
            // From the current view to span_m over `seconds`, panning pan_px pixels a frame.
            let secs = f(&p, "seconds").unwrap_or(20.0).max(1.0 / 60.0);
            let frames = (secs * 60.0).round() as u64;
            let span = f(&p, "span_m").unwrap_or(10.0);
            let now = map.view.m_per_px * ext.width as f64;
            let zoom = (span / now).powf(1.0 / frames as f64);
            let pan = (f(&p, "pan_x").unwrap_or(0.0), f(&p, "pan_y").unwrap_or(0.0));
            if p.get("reset").and_then(Value::as_bool) != Some(false) {
                map.reset_stats();
            }
            w.tour = Some(Tour { frames_left: frames, zoom, pan, reply: r });
        }
        "map.seed" => {
            let seed = p.get("seed").and_then(Value::as_u64).unwrap_or(map.seed + 1);
            map.regenerate(seed);
            r.ok(json!({"seed": seed, "generate_ms": map.generate_ms}));
        }
        "map.layer" => match p.get("name").and_then(Value::as_str) {
            None => {
                map.layer = map.layer.step(false);
                r.ok(json!({"layer": map.layer.name()}));
            }
            Some(n) => match super::Layer::parse(n) {
                Some(l) => {
                    map.layer = l;
                    r.ok(json!({"layer": l.name()}));
                }
                None => r.err(format!("unknown layer {n}")),
            },
        },
        "quit" => {
            r.ok(json!("bye"));
            return true;
        }
        m => r.err(format!("unknown method {m}; try help")),
    }
    false
}

/// Drain the link, draw a frame and answer whatever waited on it. True to quit.
fn step(map: &mut Map, link: &Option<LinkServer>, w: &mut Waiting) -> Result<bool> {
    let mut quit = false;
    if let Some(l) = link {
        while let Ok(inc) = l.rx.try_recv() {
            quit |= handle(map, w, inc);
        }
    }
    if let Some(t) = w.tour.as_mut() {
        let ext = map.gpu.extent;
        let rad = map.tiles.global.radius_m;
        if t.frames_left > 0 {
            map.view.zoom_at(t.zoom, ext.width as f64 * 0.5, ext.height as f64 * 0.5, ext.width, ext.height, rad);
            map.view.pan(t.pan.0, t.pan.1, rad);
            t.frames_left -= 1;
        } else {
            let t = w.tour.take().unwrap();
            w.settles.push((Instant::now() + Duration::from_secs(30), t.reply));
        }
    }
    let capture = !w.frames.is_empty() || !w.shots.is_empty();
    let pixels = map.frame(capture)?;
    if let Some(px) = pixels {
        let ext = map.gpu.extent;
        for path in w.shots.drain(..) {
            if let Err(e) = crate::telemetry::write_png(&path, ext.width, ext.height, png::ColorType::Rgba, &px) {
                log::error!("note picture {}: {e:#}", path.display());
            }
        }
        for (path, r) in w.frames.drain(..) {
            match crate::telemetry::write_png(&path, ext.width, ext.height, png::ColorType::Rgba, &px) {
                Ok(()) => r.ok(json!({"path": path.display().to_string(), "width": ext.width, "height": ext.height})),
                Err(e) => r.err(format!("{e:#}")),
            }
        }
    }
    let now = Instant::now();
    let settled = map.settled();
    let mut keep = Vec::new();
    for (deadline, r) in w.settles.drain(..) {
        if settled {
            r.ok(map.stats());
        } else if now > deadline {
            r.err(format!("not settled: {}", map.stats()));
        } else {
            keep.push((deadline, r));
        }
    }
    w.settles = keep;
    Ok(quit)
}

pub fn run_headless(a: MapArgs) -> Result<()> {
    let ctx = Ctx::new(None, a.validation)?;
    let gpu = MapGpu::new(ctx, vk::Extent2D { width: a.width, height: a.height }, false, &shader_dir())?;
    let mut map = Map::new(gpu, a.seed);
    start_at(&mut map, a.at);
    let link = start_link(&a.link)?;
    let mut w = Waiting::default();
    let pace = Duration::from_secs_f64(1.0 / 60.0);
    let mut next = Instant::now();
    loop {
        if step(&mut map, &link, &mut w)? {
            break;
        }
        next += pace;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    println!("{}", serde_json::to_string_pretty(&map.stats())?);
    Ok(())
}

fn start_at(map: &mut Map, at: Option<(f64, f64, Option<f64>)>) {
    if let Some((lat, lon, span)) = at {
        let r = map.tiles.global.radius_m;
        let w = map.gpu.extent.width;
        map.view.goto(lat, lon, span.unwrap_or(2.0e6).min(2.2 * r), w, r);
    }
}

fn shader_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_default().join("shaders")
}

pub fn run_windowed(a: MapArgs) -> Result<()> {
    let el = EventLoop::new()?;
    let mut app = App {
        args: a,
        map: None,
        link: None,
        waiting: Waiting::default(),
        window: None,
        drag: None,
        cursor: (0.0, 0.0),
        keys: Keys::default(),
        shift: false,
        help: true,
        typing: None,
        toast: None,
        error: None,
    };
    el.run_app(&mut app)?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[derive(Default)]
struct Keys {
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    zoom_in: bool,
    zoom_out: bool,
}

// Field order matters: the map (and its Vulkan surface) must drop before the window.
struct App {
    args: MapArgs,
    map: Option<Map>,
    link: Option<LinkServer>,
    waiting: Waiting,
    window: Option<Arc<Window>>,
    drag: Option<(f64, f64)>,
    cursor: (f64, f64),
    keys: Keys,
    shift: bool,
    /// The key list on screen (H toggles it).
    help: bool,
    /// A seed or note being typed: the keys type into it until Enter or Esc.
    typing: Option<Typing>,
    /// A short message on screen until the given time.
    toast: Option<(String, Instant)>,
    error: Option<anyhow::Error>,
}

enum Typing {
    Seed(String),
    Note(String),
}

const HELP: &[&str] = &[
    "drag, arrows or WASD  pan       wheel, E / Q  zoom       Home  whole planet",
    "L / Shift+L  next / previous layer: relief, plates, uplift, temperature,",
    "             rainfall, biomes, rivers, channels",
    "PgUp / PgDn  next / previous seed       Enter  type a seed",
    "F  fly down to the middle of the view (M in flight comes back here)",
    "1-6  places (seed 1): young range 400 km, the same 90 km, its front 90 km, a second young range,",
    "     an old range, plains (400 km)",
    "N  write a note (saved with a picture of this view)      H  hide this help      Esc  quit",
];

/// Places a playtest jumps to with the number keys (M2.5 rung 3, seed 1's probe places from
/// `relief places`): latitude, longitude and the span of the window's height (km).
const PLACES: [(f64, f64, f64); 6] = [
    (-31.39, 41.94, 400.0),
    (-31.39, 41.94, 90.0),
    (-31.39, 44.0, 90.0),
    (13.41, 169.81, 400.0),
    (-34.82, 101.91, 400.0),
    (45.93, -83.05, 400.0),
];

/// Where playtest notes go, in the folder the map runs from (the playtest's frozen copy).
const NOTES_DIR: &str = "sessions/map-notes";

impl App {
    fn init(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let attrs = Window::default_attributes()
            .with_title("Linger map [dev]")
            .with_inner_size(winit::dpi::PhysicalSize::new(self.args.width, self.args.height));
        let window = Arc::new(el.create_window(attrs)?);
        let handles = (window.display_handle()?.as_raw(), window.window_handle()?.as_raw());
        let ctx = Ctx::new(Some(handles), self.args.validation)?;
        let sz = window.inner_size();
        let gpu = MapGpu::new(ctx, vk::Extent2D { width: sz.width, height: sz.height }, self.args.vsync, &shader_dir())
            .context("map renderer")?;
        let mut map = Map::new(gpu, self.args.seed);
        start_at(&mut map, self.args.at);
        self.map = Some(map);
        self.link = start_link(&self.args.link)?;
        self.window = Some(window);
        Ok(())
    }

    /// What the window shows over the map: where the view is, then help, typing or a message.
    fn hud_lines(help: bool, typing: &Option<Typing>, toast: &Option<(String, Instant)>, map: &Map) -> Vec<String> {
        let mut lines = vec![Self::status(map)];
        if map.regen_ms.is_none() {
            lines[0].push_str("   generating...");
        }
        match typing {
            Some(Typing::Seed(t)) => lines.push(format!("seed: {t}_      (digits, Enter to generate, Esc to cancel)")),
            Some(Typing::Note(t)) => lines.push(format!("note: {t}_      (Enter to save, Esc to cancel)")),
            None => {}
        }
        if let Some((m, until)) = toast
            && Instant::now() < *until
        {
            lines.push(m.clone());
        }
        if help {
            lines.push(String::new());
            lines.extend(HELP.iter().map(|l| l.to_string()));
        } else {
            lines.push("H  help".into());
        }
        lines
    }

    fn status(map: &Map) -> String {
        let ext = map.gpu.extent;
        let v = map.view.describe(map.tiles.global.radius_m, ext.width);
        let span = v["span_m"].as_f64().unwrap_or(0.0);
        let span = if span >= 2000.0 { format!("{:.0} km", span / 1000.0) } else { format!("{span:.1} m") };
        let (lat, lon) = (v["lat"].as_f64().unwrap_or(0.0), v["lon"].as_f64().unwrap_or(0.0));
        format!(
            "seed {}   {}   {:.4} {}, {:.4} {}   {} across",
            map.seed,
            map.layer.name(),
            lat.abs(),
            if lat >= 0.0 { 'N' } else { 'S' },
            lon.abs(),
            if lon >= 0.0 { 'E' } else { 'W' },
            span
        )
    }

    fn say(&mut self, m: String) {
        self.toast = Some((m, Instant::now() + Duration::from_secs(4)));
    }

    /// Save a note: a line in notes.md with the time, the view and the text, and a picture of the
    /// view (taken on the next frame, without the on-screen text).
    fn save_note(&mut self, text: &str) {
        let Some(map) = self.map.as_ref() else { return };
        let stamp = crate::engine::now_stamp();
        let dir = PathBuf::from(NOTES_DIR);
        let png = format!("{stamp}.png");
        let line = format!("- {stamp}  {}  [{png}]\n  {text}\n", Self::status(map));
        let r = std::fs::create_dir_all(&dir).and_then(|_| {
            use std::io::Write;
            std::fs::OpenOptions::new().create(true).append(true).open(dir.join("notes.md"))?.write_all(line.as_bytes())
        });
        match r {
            Ok(()) => {
                self.waiting.shots.push(dir.join(&png));
                self.say(format!("note saved to {NOTES_DIR}/notes.md"));
            }
            Err(e) => self.say(format!("note not saved: {e}")),
        }
    }

    /// A key while typing a seed or note. True if it was taken.
    fn type_key(&mut self, code: KeyCode, text: Option<&str>) -> bool {
        let Some(t) = self.typing.as_mut() else { return false };
        let seed = matches!(t, Typing::Seed(_));
        let buf = match t {
            Typing::Seed(b) | Typing::Note(b) => b,
        };
        match code {
            KeyCode::Escape => self.typing = None,
            KeyCode::Backspace => {
                buf.pop();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => match self.typing.take() {
                Some(Typing::Seed(b)) => match b.trim().parse::<u64>() {
                    Ok(seed) => {
                        if let Some(map) = self.map.as_mut() {
                            map.regenerate(seed);
                        }
                    }
                    Err(_) if b.trim().is_empty() => {}
                    Err(_) => self.say(format!("not a seed: {b}")),
                },
                Some(Typing::Note(b)) if !b.trim().is_empty() => self.save_note(b.trim()),
                _ => {}
            },
            _ => {
                for ch in text.unwrap_or("").chars() {
                    let ok = if seed { ch.is_ascii_digit() } else { !ch.is_control() };
                    if ok && buf.len() < if seed { 20 } else { 100 } {
                        buf.push(ch);
                    }
                }
            }
        }
        true
    }

    fn title(map: &Map) -> String {
        let ext = map.gpu.extent;
        let v = map.view.describe(map.tiles.global.radius_m, ext.width);
        let span = v["span_m"].as_f64().unwrap_or(0.0);
        let span = if span >= 2000.0 { format!("{:.0} km", span / 1000.0) } else { format!("{span:.1} m") };
        format!(
            "Linger map [dev]  seed {}  {}  {:.4}°, {:.4}°  {} across",
            map.seed,
            map.layer.name(),
            v["lat"].as_f64().unwrap_or(0.0),
            v["lon"].as_f64().unwrap_or(0.0),
            span
        )
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.map.is_none()
            && let Err(e) = self.init(el)
        {
            log::error!("{e:#}");
            self.error = Some(e);
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        let Some(map) = self.map.as_mut() else { return };
        let rad = map.tiles.global.radius_m;
        let ext = map.gpu.extent;
        match ev {
            WindowEvent::CloseRequested => {
                self.map = None;
                el.exit();
            }
            WindowEvent::Resized(sz) => {
                if sz.width > 0
                    && sz.height > 0
                    && let Err(e) = map.gpu.resize(vk::Extent2D { width: sz.width, height: sz.height })
                {
                    log::error!("resize: {e:#}");
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = (position.x, position.y);
                if let Some(d) = self.drag {
                    map.view.pan(p.0 - d.0, p.1 - d.1, rad);
                    self.drag = Some(p);
                }
                self.cursor = p;
            }
            WindowEvent::MouseInput { button: MouseButton::Left, state, .. } => {
                self.drag = (state == ElementState::Pressed).then_some(self.cursor);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / 60.0,
                };
                let (x, y) = self.cursor;
                map.view.zoom_at(0.8f64.powf(notches), x, y, ext.width, ext.height, rad);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                let PhysicalKey::Code(code) = event.physical_key else { return };
                if down && self.type_key(code, event.text.as_deref()) {
                    return;
                }
                let Some(map) = self.map.as_mut() else { return };
                match code {
                    KeyCode::ArrowLeft | KeyCode::KeyA => self.keys.left = down,
                    KeyCode::ArrowRight | KeyCode::KeyD => self.keys.right = down,
                    KeyCode::ArrowUp | KeyCode::KeyW => self.keys.up = down,
                    KeyCode::ArrowDown | KeyCode::KeyS => self.keys.down = down,
                    KeyCode::Equal | KeyCode::NumpadAdd | KeyCode::KeyE => self.keys.zoom_in = down,
                    KeyCode::Minus | KeyCode::NumpadSubtract | KeyCode::KeyQ => self.keys.zoom_out = down,
                    KeyCode::PageUp if down && !event.repeat => map.regenerate(map.seed + 1),
                    KeyCode::PageDown if down && !event.repeat => map.regenerate(map.seed.saturating_sub(1)),
                    KeyCode::Home if down => map.view = View::whole_planet(rad, ext.height),
                    KeyCode::KeyL if down && !event.repeat => {
                        map.layer = map.layer.step(self.shift);
                        if let Some(w) = &self.window {
                            w.set_title(&Self::title(map));
                        }
                    }
                    KeyCode::ShiftLeft | KeyCode::ShiftRight => self.shift = down,
                    KeyCode::KeyH if down && !event.repeat => self.help = !self.help,
                    KeyCode::Digit1
                    | KeyCode::Digit2
                    | KeyCode::Digit3
                    | KeyCode::Digit4
                    | KeyCode::Digit5
                    | KeyCode::Digit6
                        if down && !event.repeat =>
                    {
                        let k = match code {
                            KeyCode::Digit1 => 0,
                            KeyCode::Digit2 => 1,
                            KeyCode::Digit3 => 2,
                            KeyCode::Digit4 => 3,
                            KeyCode::Digit5 => 4,
                            _ => 5,
                        };
                        let (lat, lon, km) = PLACES[k];
                        let span = km * 1000.0 * ext.width as f64 / ext.height as f64;
                        map.view.goto(lat, lon, span, ext.width, rad);
                    }
                    KeyCode::Enter | KeyCode::NumpadEnter if down && !event.repeat => {
                        self.typing = Some(Typing::Seed(String::new()))
                    }
                    KeyCode::KeyN if down && !event.repeat => self.typing = Some(Typing::Note(String::new())),
                    KeyCode::KeyF if down && !event.repeat => {
                        // Fly down to the middle of the view, from a height that sees about as
                        // much as the map shows (M2: pick a point on the map, fly down).
                        let v = map.view.describe(rad, ext.width);
                        let (lat, lon) = (v["lat"].as_f64().unwrap_or(0.0), v["lon"].as_f64().unwrap_or(0.0));
                        let span = v["span_m"].as_f64().unwrap_or(1.0e6);
                        let alt = (span / crate::SPAN_PER_ALT).clamp(2.0, 14.0e6);
                        let seed = map.seed;
                        self.map = None;
                        let args = [
                            "--fly".into(),
                            "--seed".into(),
                            seed.to_string(),
                            "--at".into(),
                            format!("{lat},{lon},{alt}"),
                        ];
                        self.error = Some(crate::switch_program(&args));
                        el.exit();
                    }
                    KeyCode::Escape if down => {
                        self.map = None;
                        el.exit();
                    }
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                // Held keys pan a tenth of the window per second-ish and zoom by 2x a second.
                let k = &self.keys;
                let step = ext.width.min(ext.height) as f64 * 0.012;
                let (dx, dy) =
                    ((k.left as i32 - k.right as i32) as f64 * step, (k.up as i32 - k.down as i32) as f64 * step);
                if dx != 0.0 || dy != 0.0 {
                    map.view.pan(dx, dy, rad);
                }
                let z = (k.zoom_out as i32 - k.zoom_in as i32) as f64;
                if z != 0.0 {
                    map.view.zoom_at(
                        2f64.powf(z / 60.0),
                        ext.width as f64 * 0.5,
                        ext.height as f64 * 0.5,
                        ext.width,
                        ext.height,
                        rad,
                    );
                }
                let lines = Self::hud_lines(self.help, &self.typing, &self.toast, map);
                let scale = if ext.width >= 1800 { 2 } else { 1 };
                map.gpu.set_hud(&lines, scale);
                match step_frame(map, &self.link, &mut self.waiting) {
                    Ok(true) => {
                        self.map = None;
                        el.exit();
                        return;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        log::error!("{e:#}");
                        self.error = Some(e);
                        el.exit();
                        return;
                    }
                }
                if map.frame_index() % 15 == 0
                    && let Some(w) = &self.window
                {
                    w.set_title(&Self::title(map));
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

fn step_frame(map: &mut Map, link: &Option<LinkServer>, w: &mut Waiting) -> Result<bool> {
    step(map, link, w)
}

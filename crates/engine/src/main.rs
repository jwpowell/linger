//! Linger development build. Windowed by default; `--headless` renders offscreen and
//! `--replay <session>` replays a session log and checks every capture hash.

mod audio;
mod devlink;
mod engine;
mod env;
mod flight;
mod flycheck;
mod gfx;
mod globe;
mod ground;
mod hash;
mod map;
mod nearfield;
mod notes;
mod params;
mod player;
mod playtest;
mod probes;
mod scene;
mod script;
mod session;
mod stones;
mod telemetry;
mod water;
mod weather;
mod wind;
mod worldgen;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use ash::vk;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use engine::{Engine, Options, Reply};
use player::{Input, keys};

struct Args {
    headless: bool,
    frames: Option<u64>,
    replay: Option<PathBuf>,
    /// --shots N: during a replay, save the frame (PNG), its radiance (EXR) and the place every N
    /// frames to <session>/shots/.
    shots: Option<u64>,
    link: Option<String>,
    width: u32,
    height: u32,
    vsync: bool,
    validation: bool,
    seed: u64,
    script: Option<PathBuf>,
    no_log: bool,
    mute: bool,
    sound: bool,
    map: bool,
    walk: bool,
    fly: bool,
    /// --at: where the planet game starts, or the map is centred.
    at: Option<At>,
    /// --yaw DEG: which way the walking game looks at its start.
    yaw: Option<f64>,
}

/// --at PLACE[,ALT_M[,HEADING[,PITCH]]]: PLACE is LAT,LON or `site`, the seed's site, wherever the
/// planet of this build puts it. For the map the third number is its width across (m).
#[derive(Clone, Copy)]
struct At {
    /// Latitude and longitude (degrees); None is the site.
    place: Option<(f64, f64)>,
    alt: Option<f64>,
    heading: Option<f64>,
    pitch: Option<f64>,
}

const AT: &str = "--at LAT,LON[,ALT_M[,HEADING[,PITCH]]] or --at site[,ALT_M[,HEADING[,PITCH]]]";

impl At {
    fn parse(v: &str) -> Result<At> {
        let mut parts: Vec<&str> = v.split(',').map(str::trim).collect();
        let site = parts.first() == Some(&"site");
        if site {
            parts.remove(0);
        }
        let n: Vec<f64> = parts.iter().map(|x| x.parse()).collect::<Result<_, _>>().context(AT)?;
        let (place, rest) = if site {
            (None, &n[..])
        } else if n.len() >= 2 {
            (Some((n[0], n[1])), &n[2..])
        } else {
            bail!(AT)
        };
        if rest.len() > 3 {
            bail!(AT);
        }
        Ok(At { place, alt: rest.first().copied(), heading: rest.get(1).copied(), pitch: rest.get(2).copied() })
    }

    /// Latitude and longitude (degrees) on the planet of `seed`.
    fn lat_lon(&self, seed: u64) -> (f64, f64) {
        self.place.unwrap_or_else(|| {
            let d = worldgen::world(seed).planet.site.dir;
            (d[1].clamp(-1.0, 1.0).asin().to_degrees(), (-d[2]).atan2(d[0]).to_degrees())
        })
    }
}

const USAGE: &str =
    "linger [--fly | --map | --walk] [--at PLACE[,ALT_M[,HEADING[,PITCH]]]] [--yaw DEG] [--headless] [--frames N]
       [--replay SESSION [--shots N]] [--link ADDR | --no-link] [--mute] [--sound] [--size WxH] [--no-vsync]
       [--validation] [--seed N] [--script FILE.luau] [--no-log]
In a window it opens the planet game in orbit (--fly), unless --map asks for the planet map or --walk for the
walking game at the site. Headless it runs the walking game unless --fly or --map is given; a replay runs
whichever game was logged. PLACE is LAT,LON or the word site; --at puts the planet game there, ALT_M above the
ground, looking HEADING degrees from north and PITCH degrees up. --yaw turns the walking game's first look.";

/// The map's width across, against the planet game's height above the ground, for the same view
/// (65 degrees of field down, a 16:9 window: 2 tan(32.5) 16/9).
pub const SPAN_PER_ALT: f64 = 2.27;

/// Hand the window to the other program, the map or the planet game, over the same place (M2:
/// "The player picks a point on the map ... They fly down."). This run's other options (window
/// size, link, vsync) go along. Replaces this process; returns only if that fails.
pub fn switch_program(args: &[String]) -> anyhow::Error {
    use std::os::unix::process::CommandExt;
    let mut all: Vec<String> = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--map" | "--fly" | "--walk" => {}
            "--at" | "--yaw" | "--seed" | "--script" | "--replay" | "--shots" | "--frames" => {
                it.next();
            }
            _ => all.push(a),
        }
    }
    all.extend(args.iter().cloned());
    match std::env::current_exe() {
        Ok(exe) => {
            log::info!("switching to {} {}", exe.display(), all.join(" "));
            std::process::Command::new(exe).args(&all).exec().into()
        }
        Err(e) => e.into(),
    }
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        headless: false,
        frames: None,
        replay: None,
        shots: None,
        link: None,
        width: 2560,
        height: 1440,
        vsync: true,
        validation: false,
        seed: 1,
        script: None,
        no_log: false,
        mute: false,
        sound: false,
        map: false,
        walk: false,
        fly: false,
        at: None,
        yaw: None,
    };
    let mut link_set = false;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--headless" => a.headless = true,
            "--frames" => a.frames = Some(val()?.parse()?),
            "--replay" => a.replay = Some(val()?.into()),
            "--shots" => a.shots = Some(val()?.parse()?),
            "--link" => {
                a.link = Some(val()?);
                link_set = true;
            }
            "--no-link" => {
                a.link = None;
                link_set = true;
            }
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                a.width = w.parse()?;
                a.height = h.parse()?;
            }
            "--no-vsync" => a.vsync = false,
            "--validation" => a.validation = true,
            "--seed" => a.seed = val()?.parse()?,
            "--script" => a.script = Some(val()?.into()),
            "--no-log" => a.no_log = true,
            "--mute" => a.mute = true,
            "--sound" => a.sound = true,
            "--map" => a.map = true,
            "--walk" => a.walk = true,
            "--fly" => a.fly = true,
            "--at" => a.at = Some(At::parse(&val()?)?),
            "--yaw" => a.yaw = Some(val()?.parse().context("--yaw DEG")?),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    if a.map as u8 + a.walk as u8 + a.fly as u8 > 1 {
        bail!("--fly, --map and --walk are different programs; pick one\n{USAGE}");
    }
    // M2: "The player ... starts in orbit with the whole planet in view." A window opens the
    // planet game by default; agents' headless games keep the walking game unless asked.
    if !a.walk && !a.map && !a.headless && a.replay.is_none() {
        a.fly = true;
    }
    if !link_set {
        // The player's windowed game takes the well-known port; a headless game (an agent's)
        // takes an ephemeral one and writes it to AGENT_ADDR_FILE, so the two never collide.
        a.link = Some(if a.headless { "127.0.0.1:0".into() } else { linger_link::DEFAULT_ADDR.into() });
    }
    Ok(a)
}

fn options(a: &Args) -> Options {
    let root = std::env::current_dir().unwrap_or_default();
    Options {
        seed: a.seed,
        shaders_dir: root.join("shaders"),
        sessions_dir: root.join("sessions"),
        captures_dir: root.join("captures"),
        link_addr: a.link.clone(),
        replay: a.replay.clone(),
        shots: a.shots,
        log: !a.no_log,
        audio_device: (a.sound || (!a.headless && a.replay.is_none() && !a.fly)) && !a.mute,
        planet: a.fly.then(|| match a.at {
            Some(at) => {
                let (lat, lon) = at.lat_lon(a.seed);
                engine::FlyStart {
                    lat,
                    lon,
                    alt_m: at.alt.unwrap_or(14.0e6),
                    heading_deg: at.heading.unwrap_or(0.0),
                    pitch_deg: at.pitch.unwrap_or(if at.alt.is_some_and(|h| h < 1.0e5) { -20.0 } else { -89.0 }),
                }
            }
            None => engine::FlyStart::orbit(0.0),
        }),
        walk_yaw_deg: a.yaw,
    }
}

fn start_script(e: &mut Engine, path: &Option<PathBuf>) {
    if let Some(p) = path {
        let params = serde_json::json!({"path": p.display().to_string()});
        e.handle("script.run", params, Reply::Silent, Instant::now());
    }
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = parse_args()?;
    if args.map {
        // M1: the planet map (a development tool), instead of the game.
        let m = map::app::MapArgs {
            seed: args.seed,
            width: args.width,
            height: args.height,
            vsync: args.vsync,
            validation: args.validation,
            link: args.link.clone(),
            at: args.at.map(|at| {
                let (lat, lon) = at.lat_lon(args.seed);
                (lat, lon, at.alt)
            }),
        };
        return if args.headless { map::app::run_headless(m) } else { map::app::run_windowed(m) };
    }
    if args.headless || args.replay.is_some() {
        run_headless(args)
    } else {
        let el = EventLoop::new()?;
        let mut app = App {
            args,
            engine: None,
            window: None,
            keys: 0,
            look: [0.0; 2],
            looking: false,
            captured: false,
            note: None,
            error: None,
        };
        el.run_app(&mut app)?;
        match app.error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn run_headless(args: Args) -> Result<()> {
    let ctx = gfx::ctx::Ctx::new(None, args.validation)?;
    let extent = vk::Extent2D { width: args.width, height: args.height };
    let mut e = Engine::new(ctx, extent, args.vsync, options(&args))?;
    let replay = args.replay.is_some();
    start_script(&mut e, &args.script);
    let pace = Duration::from_secs_f64(1.0 / 60.0);
    let mut next = Instant::now();
    loop {
        if replay {
            if !e.frame_replay()? {
                break;
            }
        } else {
            e.frame_live(Input::default())?;
            next += pace;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now;
            }
        }
        if e.quit || args.frames.is_some_and(|n| e.frame_index() >= n) {
            break;
        }
    }
    let report = e.shutdown()?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if replay && report["mismatched"].as_array().is_some_and(|m| !m.is_empty()) {
        bail!("replay did not reproduce every captured frame");
    }
    Ok(())
}

// Field order matters: the engine (and its Vulkan surface) must drop before the window.
struct App {
    args: Args,
    engine: Option<Engine>,
    window: Option<Arc<Window>>,
    keys: u32,
    look: [f64; 2],
    looking: bool,
    /// The mouse is captured (click in the window; Esc or losing focus releases it): it looks
    /// around without a button held, as in a usual first-person game.
    captured: bool,
    /// T4: a note being typed (id, text so far). Movement keys go to the note while it is open.
    note: Option<(u32, String)>,
    error: Option<anyhow::Error>,
}

impl App {
    fn init(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let attrs = Window::default_attributes()
            .with_title("Linger [dev]")
            .with_inner_size(winit::dpi::PhysicalSize::new(self.args.width, self.args.height));
        let window = Arc::new(el.create_window(attrs)?);
        let handles = (window.display_handle()?.as_raw(), window.window_handle()?.as_raw());
        let ctx = gfx::ctx::Ctx::new(Some(handles), self.args.validation)?;
        let sz = window.inner_size();
        let mut e = Engine::new(
            ctx,
            vk::Extent2D { width: sz.width, height: sz.height },
            self.args.vsync,
            options(&self.args),
        )?;
        start_script(&mut e, &self.args.script);
        e.hud.visible = true;
        self.engine = Some(e);
        self.window = Some(window);
        Ok(())
    }

    fn fail(&mut self, el: &ActiveEventLoop, e: anyhow::Error) {
        log::error!("{e:#}");
        self.error = Some(e);
        el.exit();
    }
}

/// Playtest controls (time, scenarios, help): true when the key was one of them.
fn control_key(e: &mut Engine, key: &PhysicalKey, repeat: bool, held: u32) -> bool {
    let PhysicalKey::Code(code) = key else { return false };
    let (name, fine) = (format!("{code:?}"), held & keys::BRISK != 0);
    let c = if e.planet.is_some() {
        playtest::Control::from_fly_key(&name, fine)
    } else {
        playtest::Control::from_key(&name, fine)
    };
    let Some(c) = c else { return false };
    // Holding a time key steps the clock; the others act once per press.
    if repeat && !matches!(c, playtest::Control::Time(_)) {
        return true;
    }
    if let Err(err) = e.control(c) {
        log::error!("control: {err:#}");
        e.hud.toast(format!("Failed: {err}"));
    }
    true
}

impl App {
    fn capture_mouse(&mut self, on: bool) {
        let Some(w) = &self.window else { return };
        if on {
            // Locked keeps the pointer still (raw motion only); some compositors only confine.
            let ok = w
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined))
                .is_ok();
            w.set_cursor_visible(!ok);
            self.captured = ok;
        } else if self.captured {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
            w.set_cursor_visible(true);
            self.captured = false;
        }
        self.looking = false;
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.engine.is_none()
            && let Err(e) = self.init(el)
        {
            self.fail(el, e);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        let Some(e) = self.engine.as_mut() else { return };
        match ev {
            WindowEvent::CloseRequested => {
                if let Err(err) = e.shutdown() {
                    log::error!("{err:#}");
                }
                self.engine = None;
                el.exit();
            }
            WindowEvent::Resized(sz) => e.resize_to = Some((sz.width, sz.height)),
            WindowEvent::KeyboardInput { event, .. } if self.note.is_some() => {
                if event.state != ElementState::Pressed {
                    return;
                }
                let Some((id, mut text)) = self.note.take() else { return };
                match &event.logical_key {
                    Key::Named(NamedKey::Enter | NamedKey::Escape) => {
                        match e.note_finish(id, &text, &[]) {
                            Ok(_) => {
                                log::info!("note {id} saved");
                                e.hud.toast(format!("Note {id} saved with a still and a 3 s clip"));
                            }
                            Err(err) => {
                                log::error!("note {id}: {err:#}");
                                e.hud.toast(format!("Note {id} failed: {err}"));
                            }
                        }
                        if let Some(w) = &self.window {
                            w.set_title(&e.title());
                        }
                        return;
                    }
                    Key::Named(NamedKey::Backspace) => {
                        text.pop();
                    }
                    _ => {
                        if let Some(t) = &event.text {
                            text.extend(t.chars().filter(|c| !c.is_control()));
                        }
                    }
                }
                if let Some(w) = &self.window {
                    w.set_title(&format!("NOTE {id}: {text}_    (Enter saves, Esc saves as is)"));
                }
                self.note = Some((id, text));
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && event.physical_key == PhysicalKey::Code(KeyCode::KeyN) =>
            {
                match e.note_begin("key") {
                    Ok(id) => {
                        self.keys = 0;
                        self.note = Some((id, String::new()));
                        if let Some(w) = &self.window {
                            w.set_title(&format!("NOTE {id}: _    (type, then Enter; #word adds a tag)"));
                        }
                    }
                    Err(err) => log::error!("note: {err:#}"),
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && e.planet.is_none()
                    && event.physical_key == PhysicalKey::Code(KeyCode::KeyL) =>
            {
                let on = !e.camera.lamp;
                if let Err(err) = e.commit(crate::session::Change::Lamp { on }) {
                    log::error!("lamp: {err:#}");
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && e.planet.is_some()
                    && event.physical_key == PhysicalKey::Code(KeyCode::KeyM) =>
            {
                // To the map, centred here and as wide as the view (M2: the map and the descent
                // are one place).
                let Some(pv) = &e.planet else { return };
                let (lat, lon, _) = pv.flight.place();
                let span = (pv.flight.alt.max(1.0) * SPAN_PER_ALT).min(2.2 * e.global().radius_m);
                let seed = e.seed;
                if let Err(err) = e.shutdown() {
                    log::error!("{err:#}");
                }
                self.engine = None;
                let args =
                    ["--map".into(), "--seed".into(), seed.to_string(), "--at".into(), format!("{lat},{lon},{span}")];
                let err = switch_program(&args);
                self.fail(el, err);
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && event.physical_key == PhysicalKey::Code(KeyCode::Escape) =>
            {
                self.capture_mouse(false);
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && control_key(e, &event.physical_key, event.repeat, self.keys) => {}
            WindowEvent::KeyboardInput { event, .. } => {
                let bit = match event.physical_key {
                    PhysicalKey::Code(KeyCode::KeyW | KeyCode::ArrowUp) => keys::FORWARD,
                    PhysicalKey::Code(KeyCode::KeyS | KeyCode::ArrowDown) => keys::BACK,
                    PhysicalKey::Code(KeyCode::KeyA | KeyCode::ArrowLeft) => keys::LEFT,
                    PhysicalKey::Code(KeyCode::KeyD | KeyCode::ArrowRight) => keys::RIGHT,
                    PhysicalKey::Code(KeyCode::ShiftLeft | KeyCode::ShiftRight) => keys::BRISK,
                    PhysicalKey::Code(KeyCode::Space | KeyCode::KeyE) => keys::UP,
                    PhysicalKey::Code(KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::KeyQ) => keys::DOWN,
                    _ => 0,
                };
                if event.state == ElementState::Pressed {
                    self.keys |= bit;
                } else {
                    self.keys &= !bit;
                }
            }
            WindowEvent::MouseInput { button: MouseButton::Left, state: ElementState::Pressed, .. }
                if !self.captured =>
            {
                self.capture_mouse(true);
            }
            WindowEvent::MouseInput { button: MouseButton::Left, state: ElementState::Pressed, .. }
                if e.planet.is_none() =>
            {
                if let Err(err) = e.control(playtest::Control::Spade) {
                    log::error!("spade: {err:#}");
                }
            }
            WindowEvent::MouseInput { button: MouseButton::Right, state, .. } if !self.captured => {
                // Drag to look while the mouse is free.
                self.looking = state == ElementState::Pressed;
            }
            WindowEvent::Focused(false) => self.capture_mouse(false),
            WindowEvent::RedrawRequested => {
                e.hud.note = self.note.clone();
                let input = Input { keys: self.keys, look: std::mem::take(&mut self.look) };
                if let Err(err) = e.frame_live(input) {
                    self.fail(el, err);
                    return;
                }
                if e.frame_index() % 30 == 0
                    && self.note.is_none()
                    && let Some(w) = &self.window
                {
                    w.set_title(&e.title());
                }
                let quit = e.quit || self.args.frames.is_some_and(|n| e.frame_index() >= n);
                if quit {
                    match e.shutdown() {
                        Ok(r) => println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default()),
                        Err(err) => log::error!("{err:#}"),
                    }
                    self.engine = None;
                    el.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, ev: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = ev
            && (self.looking || self.captured)
        {
            self.look[0] += delta.0 * 0.0025;
            self.look[1] -= delta.1 * 0.0025;
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

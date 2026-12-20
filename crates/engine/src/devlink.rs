//! S14 request handlers: the methods the live link and scripts can call. World changes go
//! through `Engine::commit`, which applies them through the owning subsystem and logs them.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use glam::DVec3;
use serde_json::{Value, json};

use crate::engine::{CaptureTask, Engine, Reply, round2};
use crate::gfx::renderer::{MAX_PROBES, ProbeJob, Source};
use crate::scene::DevOp;
use crate::script::Script;
use crate::session::Change;
use crate::worldgen::{self, Kind};

pub const METHODS: &[(&str, &str)] = &[
    ("help", "List methods"),
    ("ping", "Frame and tick"),
    ("state", "Frame, tick, planet time, sun, camera, overlay size, eye state"),
    ("param.list", "{filter?} Registered parameters with type, range, unit, owner"),
    ("param.get", "{name}"),
    ("param.set", "{name, value} Replies once the change is on screen, with latency_ms"),
    ("param.reset", "Reset every parameter to its default"),
    ("scene.list", "{filter?, near?: radius_m} Objects, lights, weather"),
    (
        "scene.place",
        "{kind: rock|box|plant, pos?, yaw_deg?, scale?, material?, variant?, id?} pos defaults to 3 m ahead on the ground",
    ),
    ("scene.move", "{id, pos?, yaw_deg?, scale?}"),
    ("scene.remove", "{id}"),
    (
        "scene.light",
        "{pos?, lumens?, kelvin?, radius?, id?} A point light; pos defaults to 1.5 m ahead at waist height",
    ),
    (
        "env.time",
        "{hour? | planet_time_s? | offset_s?, settle?: true} Set planet time (dev overlay); settle adapts the eye at once",
    ),
    ("water.line", "{from: [x, z], to: [x, z], n?} bed then and now, depth, speed, load along a line"),
    ("env.weather", "{cloud_cover?, wind_speed?, wind_dir_deg?, rain_mm_h?, stream_l_s?}"),
    ("overlay.list", "Every dev change in the overlay"),
    ("overlay.remove", "{seq} Remove one overlay entry"),
    ("overlay.clear", "Remove the whole overlay"),
    ("camera.get", ""),
    ("fly.goto", "{lat, lon, alt_m?, heading_deg?, pitch_deg?} Planet game: put the player over a place (a jump)"),
    (
        "fly.check",
        "{start?, stop?} Planet game: how far the drawn tiles lie from the finest level, in pixels (M2). start begins a tally, stop ends it (a shot still being measured is left out); either way replies with the tally so far",
    ),
    (
        "fly.ground",
        "{points: [[lat, lon],...], level?: 10} Planet game: ground elevation (m, negative under the sea) at places",
    ),
    (
        "fly.state",
        "{reset?} Planet game: where the player is, how high, and the tiles drawn; reset clears the worst-case counters",
    ),
    ("camera.set", "{pos?, yaw_deg?, pitch_deg?} A dev view; walking returns to the ground"),
    ("view.save", "{name}"),
    ("view.goto", "{name}"),
    ("view.list", ""),
    ("shader.status", "Compile errors and last reload latency"),
    ("shader.reload", "Recompile all shaders now"),
    ("shader.set", "{name, source} Replace a shader file's source (then hot reloaded)"),
    (
        "frame",
        "{source?: final|radiance|depth|normal|kernel|reference|motion, region?: [x,y,w,h], width?, height?, scale?, path?, inline?}",
    ),
    ("clip", "{frames, every?, source?, region?, scale?, width?, height?, dir?} Also returns timings during the clip"),
    ("timings", "{frames?: 300, since_frame?} CPU and GPU timing summary"),
    ("probe.light", "{points: [[x,y,z],...], normal?: [x,y,z]} Illuminance (lux) by source at world points"),
    ("probe.pixel", "{x, y} Radiance and luminance at a pixel"),
    ("probe.eye", "Eye state: adaptation levels, pigments, pupil, threshold elevation, glare"),
    (
        "place.why",
        "{pos?: [x, z], radius?: 3} What the wash dressing put here and why: surface, strata, nearby placements",
    ),
    ("player.lamp", "{on?} Light or put out the carried lamp (toggles without on), as the L key does"),
    ("player.input", "{keys: [forward|back|left|right|brisk]} Hold these keys as the player would (empty releases)"),
    ("eye.settle", "Adapt the eye to the current view at once (env.time does this itself)"),
    ("hud.show", "{on?} Show or hide the playtest HUD (headless it is drawn into captures, to check it)"),
    (
        "hud.key",
        "{key, shift?} Press a playtest key as the player would: BracketLeft/Right, KeyT, KeyH, KeyF (spade), KeyE (hands), KeyC (front), KeyR (rain), KeyG (stream), Digit1-9",
    ),
    ("water.state", "{pos?: [x, z]} Surface water: depth at pos (default the last bite), volumes, wet cells"),
    ("spade.use", "Work the spade where the player looks, as the F key does; replies with the effort or why not"),
    ("env.front", "{dist_km?: 20, clear?} A storm front from upwind (W5), as the C key does; replies with its arrival"),
    ("hand.use", "The hands where the player looks, as the E key does: lift, set down or shove a stone"),
    ("stones.state", "Rigid bodies (G3): how many are simulated and awake, what is held, promotions and demotions"),
    (
        "ground.state",
        "{pos?: [x, z]} The spade's load and work, the dug ground, and the surface at pos (default: the last bite)",
    ),
    ("audio.state", "Sound levels by group (dB SPL), the device, and the traced propagation"),
    ("audio.clip", "{seconds?: 5, path?} Record what the listener hears to a float WAV; replies when done"),
    (
        "audio.ir",
        "{bench?: world|slot|open, path?, rays?: 1024} Trace the propagation here and render its impulse response",
    ),
    ("audio.step", "{material?: sand, speed?: 1.4} Play one footfall on a material (workbench; T5)"),
    ("audio.water", "{pos?: [x,y,z], bubbles_per_s?: 400 | off} A water source, heard only off the world bench (I8)"),
    (
        "probe.run",
        "{name, frames?, params?: [..] | {p0..p7}} Run a measurement kernel (shaders/probes/<name>.comp) and summarise it",
    ),
    ("probe.list", "Measurement kernels that are loaded"),
    ("reference.build", "{frames?: 256} Accumulate a supersampled reference image; replies when done"),
    ("hash", "Stable state hashes"),
    (
        "script.run",
        "{source | path, name?, wait?, args?} Run a Luau script (args: the global ARGS); wait replies when it ends",
    ),
    ("script.status", "{id}"),
    ("script.list", ""),
    ("script.stop", "{id}"),
    ("session.info", "Session log folder and frame count"),
    (
        "note.add",
        "{text, tags?: [..]} Take a playtest note here and now: view, time, still, 3 s clip (#words in text are tags)",
    ),
    ("note.list", "Notes taken this session"),
    ("quit", "Close the game"),
];

/// A JSON value as a Luau expression (arrays become sequences from 1).
fn lua_literal(v: &Value) -> String {
    match v {
        Value::Null => "nil".into(),
        Value::Bool(b) => b.to_string(),
        // Numbers keep serde_json's shortest round-trip spelling.
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        Value::Array(a) => format!("{{{}}}", a.iter().map(lua_literal).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("[{}] = {}", serde_json::to_string(k).unwrap_or_default(), lua_literal(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn f64_at(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(|v| v.as_f64())
}

fn vec3_at(p: &Value, k: &str) -> Result<Option<[f64; 3]>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut out = [0.0; 3];
            for (o, v) in out.iter_mut().zip(a) {
                *o = v.as_f64().ok_or_else(|| anyhow!("{k} must be three numbers"))?;
            }
            Ok(Some(out))
        }
        Some(Value::String(s)) => {
            let v: Vec<f64> = s.split(',').map(|x| x.trim().parse()).collect::<Result<_, _>>()?;
            if v.len() != 3 {
                bail!("{k} must be x,y,z");
            }
            Ok(Some([v[0], v[1], v[2]]))
        }
        _ => bail!("{k} must be [x, y, z]"),
    }
}

impl Engine {
    pub fn audio_state(&self) -> Value {
        use crate::audio::mixer::{LEVEL_NAMES, pa_to_db};
        let lv = self.audio.levels.get();
        let levels: serde_json::Map<String, Value> =
            LEVEL_NAMES.iter().zip(lv).map(|(n, pa)| (n.to_string(), json!(round2(pa_to_db(pa) as f64)))).collect();
        json!({
            "device": self.audio.device,
            "rate": self.audio.rate,
            "levels_db_spl": levels,
            "full_scale_pa": self.params.f32(self.ap.full_scale),
            "bench": crate::audio::Bench::from_i32(self.params.i32(self.ap.bench)).name(),
            "acoustics": acoustics_json(&self.audio.acoustics),
            "dropped_commands": self.audio.dropped,
        })
    }

    /// Trace the propagation here (or on a stand-in) and render the reverberation's impulse response.
    fn audio_ir(&mut self, p: &Value) -> Result<Value> {
        use crate::audio::{self, Bench, acoustics};
        let bench = match p.get("bench").and_then(|v| v.as_str()) {
            Some("slot") => Bench::Slot,
            Some("open") => Bench::Open,
            Some("world") => Bench::World,
            Some(o) => anyhow::bail!("unknown bench {o}"),
            None => Bench::from_i32(self.params.i32(self.ap.bench)),
        };
        let rays = p.get("rays").and_then(|v| v.as_u64()).unwrap_or(1024).clamp(16, 16384) as usize;
        let cam = glam::DVec3::from(self.camera.pos);
        let ground = crate::worldgen::ground_height(self.seed, cam.x, cam.z);
        let rocks = self
            .scene
            .objects
            .values()
            .filter(|o| o.kind == crate::worldgen::Kind::Rock && o.scale > 0.25 && (o.pos - cam).length() < 40.0)
            .map(|o| {
                (o.pos + glam::DVec3::Y * (o.scale * 0.3), o.scale * 0.5, audio::materials::acoustic(o.material).alpha)
            })
            .collect();
        let geom = audio::geometry(bench, self.seed, rocks);
        let (src, rcv) = match bench {
            Bench::World => (glam::DVec3::new(cam.x, ground + 0.05, cam.z), cam),
            _ => (glam::DVec3::new(0.0, 0.05, 0.0), glam::DVec3::new(0.0, 1.6, 0.0)),
        };
        let air = acoustics::Air::at_elevation(self.site_elevation_m());
        let a = acoustics::compute(&*geom, src, rcv, rays, air);
        let rate = self.audio.rate;
        let ir = audio::mixer::Mixer::impulse_response(rate as f32, a, 3.0);
        // Decay of the rendered response, broadband, in 2.5 ms bins.
        let bin = (rate as f64 * 0.0025) as usize;
        let e: Vec<f64> = ir.chunks(bin * 2).map(|c| c.iter().map(|x| (*x as f64).powi(2)).sum()).collect();
        let rendered = acoustics::schroeder_rt60(&e, 0.0025);
        let energy: f64 = ir.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / 2.0;
        let mut out = json!({
            "bench": bench.name(),
            "rays": rays,
            "traced": acoustics_json(&a),
            "rendered_rt60_s": round3(rendered),
            "rendered_reflected_db_re_direct_1m": round2(10.0 * energy.max(1e-30).log10()),
        });
        if let Some(path) = p.get("path").and_then(|v| v.as_str()) {
            audio::write_wav(std::path::Path::new(path), rate, &ir)?;
            out["path"] = json!(path);
        }
        Ok(out)
    }

    /// Answer a finished sound clip.
    pub fn poll_audio_clip(&mut self) {
        if self.audio_clip.is_none() {
            return;
        }
        if let Some(buf) = self.audio.take_recording() {
            let (reply, path, received) = self.audio_clip.take().unwrap();
            let rate = self.audio.rate;
            let peak = buf.iter().fold(0.0f32, |a, x| a.max(x.abs()));
            let rms = (buf.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / buf.len().max(1) as f64).sqrt();
            let fs = self.params.f32(self.ap.full_scale) as f64;
            let (bands, centroid) = crate::audio::octaves(&buf, rate as f32, fs as f32);
            let bands: serde_json::Map<String, Value> =
                bands.iter().map(|(f, db)| (format!("{f}"), json!(round2(*db as f64)))).collect();
            match crate::audio::write_wav(&path, rate, &buf) {
                Ok(()) => reply.ok(json!({
                    "path": path,
                    "rate": rate,
                    "seconds": round3(buf.len() as f64 / 2.0 / rate as f64),
                    "peak_dbfs": round2(20.0 * (peak.max(1e-9) as f64).log10()),
                    "rms_db_spl": round2(20.0 * (rms * fs / 20e-6).max(1e-9).log10()),
                    "full_scale_pa": fs,
                    "octaves_db_spl": bands,
                    "centroid_hz": round2(centroid as f64),
                    "latency_ms": round2(received.elapsed().as_secs_f64() * 1e3),
                })),
                Err(e) => reply.err(format!("{e:#}")),
            }
        }
    }
}

impl Engine {
    pub fn eye_json(&self) -> Value {
        let e = &self.eye;
        json!({"adapted_cd_m2": e[0], "scene_avg_cd_m2": e[1], "rod_adapted_scot_cd_m2": e[2],
               "scene_avg_scot_cd_m2": e[3], "cone_pigment": e[5], "rod_pigment": e[6], "pupil_mm": e[7],
               "cone_elevation_log10": e[8], "rod_elevation_log10": e[9], "veil_cd_m2": e[10]})
    }

    pub fn handle(&mut self, method: &str, p: Value, reply: Reply, received: Instant) {
        match method {
            // Methods that answer later.
            "param.set" | "param.reset" | "scene.place" | "scene.move" | "scene.remove" | "scene.light"
            | "env.time" | "env.weather" | "overlay.remove" | "overlay.clear" | "camera.set" | "view.goto"
            | "player.lamp" | "eye.settle" | "player.input" | "hud.show" | "fly.goto" => {
                match self.handle_change(method, &p) {
                    Ok(v) => self.deferred.push((reply, v, received)),
                    Err(e) => reply.err(format!("{e:#}")),
                }
            }
            "audio.clip" => {
                if self.audio_clip.is_some() {
                    reply.err("a sound clip is already recording");
                } else {
                    let secs = p.get("seconds").and_then(|v| v.as_f64()).unwrap_or(5.0).clamp(0.1, 120.0);
                    let path = match p.get("path").and_then(|v| v.as_str()) {
                        Some(s) => PathBuf::from(s),
                        None => self.opts.captures_dir.join("audio").join(format!("clip-{}.wav", self.tick)),
                    };
                    self.audio.record(secs);
                    self.audio_clip = Some((reply, path, received));
                }
            }
            "frame" | "clip" | "probe.pixel" => match self.handle_capture(method, &p) {
                Ok(id) => {
                    if let Some(t) = self.tasks.get_mut(&id) {
                        t.reply = Some(reply);
                    }
                }
                Err(e) => reply.err(format!("{e:#}")),
            },
            "probe.run" => {
                if let Err(e) = self.start_kernel_run(&p, reply) {
                    // start_kernel_run hands the reply back on error.
                    let (reply, e) = *e;
                    reply.err(format!("{e:#}"));
                }
            }
            "reference.build" => {
                let frames = p.get("frames").and_then(|v| v.as_u64()).unwrap_or(256).clamp(1, 4096) as u32;
                if self.reference.is_some() {
                    reply.err("a reference is already building");
                } else {
                    match self.commit(Change::Reference { frames }) {
                        Ok(_) => self.reference_reply = Some((reply, received)),
                        Err(e) => reply.err(format!("{e:#}")),
                    }
                }
            }
            "probe.light" => match self.probe_job(&p) {
                Ok(job) => self.probes.push((job, Some(reply))),
                Err(e) => reply.err(format!("{e:#}")),
            },
            "script.run" => {
                let wait = p.get("wait").and_then(|v| v.as_bool()).unwrap_or(false);
                match self.start_script(&p) {
                    Ok(id) if wait => {
                        if let Some(s) = self.scripts.iter_mut().find(|s| s.id == id) {
                            s.waiters.push(reply);
                        }
                    }
                    Ok(id) => reply.ok(json!({"id": id})),
                    Err(e) => reply.err(format!("{e:#}")),
                }
            }
            "hud.key" => {
                let key = p.get("key").and_then(|v| v.as_str()).unwrap_or_default();
                let shift = p.get("shift").and_then(|v| v.as_bool()).unwrap_or(false);
                let c = if self.planet.is_some() {
                    crate::playtest::Control::from_fly_key(key, shift)
                } else {
                    crate::playtest::Control::from_key(key, shift)
                };
                match c {
                    Some(c) => match self.control(c) {
                        Ok(()) => reply.ok(json!({"control": format!("{c:?}"), "hour": self.hour_now()})),
                        Err(e) => reply.err(format!("{e:#}")),
                    },
                    None => reply.err(format!("{key} is not a playtest key")),
                }
            }
            _ => reply.result(self.handle_now(method, &p)),
        }
    }

    fn handle_change(&mut self, method: &str, p: &Value) -> Result<Value> {
        let s = |k: &str| p.get(k).and_then(|v| v.as_str()).map(String::from);
        let change = match method {
            "param.set" => {
                let name = s("name").context("name is required")?;
                let value = p.get("value").cloned().context("value is required")?;
                let v = self.params.parse(&name, &value)?;
                Change::Param { name, value: v.to_json() }
            }
            "param.reset" => Change::ParamReset,
            "player.lamp" => Change::Lamp { on: p.get("on").and_then(|v| v.as_bool()).unwrap_or(!self.camera.lamp) },
            "eye.settle" => Change::EyeSettle,
            "hud.show" => Change::Hud { visible: p.get("on").and_then(|v| v.as_bool()).unwrap_or(!self.hud.visible) },
            "player.input" => {
                use crate::player::keys;
                let mut k = 0;
                for name in p.get("keys").and_then(|v| v.as_array()).into_iter().flatten() {
                    k |= match name.as_str().unwrap_or("") {
                        "forward" => keys::FORWARD,
                        "back" => keys::BACK,
                        "left" => keys::LEFT,
                        "right" => keys::RIGHT,
                        "brisk" => keys::BRISK,
                        "up" => keys::UP,
                        "down" => keys::DOWN,
                        o => bail!("unknown key {o}"),
                    };
                }
                Change::Input { input: crate::player::Input { keys: k, look: [0.0, 0.0] } }
            }
            "fly.goto" => {
                let g = self.global();
                let Some(pv) = &mut self.planet else { bail!("this is the walking game; start with --fly") };
                let (lat0, lon0, heading0) = pv.flight.place();
                let lat = f64_at(p, "lat").unwrap_or(lat0);
                let lon = f64_at(p, "lon").unwrap_or(lon0);
                let alt = f64_at(p, "alt_m").unwrap_or(pv.flight.alt);
                let heading = f64_at(p, "heading_deg").unwrap_or(heading0);
                let pitch = f64_at(p, "pitch_deg").unwrap_or(pv.flight.pitch.to_degrees());
                Change::Fly { flight: crate::flight::Flight::at(g, &mut pv.probe, lat, lon, alt, heading, pitch) }
            }
            "scene.place" => {
                let kind: Kind = serde_json::from_value(p.get("kind").cloned().unwrap_or(json!("rock")))?;
                let pos = match vec3_at(p, "pos")? {
                    Some(v) => v,
                    None => self.ahead_on_ground(3.0),
                };
                let id = s("id").unwrap_or_else(|| self.scene.new_id(&format!("{kind:?}").to_lowercase()));
                Change::Dev {
                    op: DevOp::Place {
                        id,
                        kind,
                        pos,
                        yaw: f64_at(p, "yaw_deg").unwrap_or(0.0).to_radians(),
                        scale: f64_at(p, "scale").unwrap_or(1.0),
                        material: s("material"),
                        variant: p.get("variant").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                    },
                }
            }
            "scene.move" => Change::Dev {
                op: DevOp::Move {
                    id: s("id").context("id is required")?,
                    pos: vec3_at(p, "pos")?,
                    yaw: f64_at(p, "yaw_deg").map(f64::to_radians),
                    scale: f64_at(p, "scale"),
                },
            },
            "scene.remove" => Change::Dev { op: DevOp::Remove { id: s("id").context("id is required")? } },
            "scene.light" => {
                let pos = match vec3_at(p, "pos")? {
                    Some(v) => v,
                    None => {
                        let mut a = self.ahead_on_ground(1.5);
                        a[1] += 1.0;
                        a
                    }
                };
                Change::Dev {
                    op: DevOp::Light {
                        id: s("id").unwrap_or_else(|| self.scene.new_id("light")),
                        pos,
                        lumens: f64_at(p, "lumens").unwrap_or(300.0),
                        kelvin: f64_at(p, "kelvin").unwrap_or(2700.0),
                        radius: f64_at(p, "radius").unwrap_or(0.02),
                    },
                }
            }
            "env.time" => {
                let natural = self.planet_time() - self.scene.time_offset_s;
                let offset_s = if let Some(o) = f64_at(p, "offset_s") {
                    o
                } else if let Some(t) = f64_at(p, "planet_time_s") {
                    t - natural
                } else if let Some(h) = f64_at(p, "hour") {
                    self.orbit.time_at_hour(natural, h) - natural
                } else {
                    bail!("give hour, planet_time_s or offset_s");
                };
                Change::Dev { op: DevOp::Time { offset_s } }
            }
            "env.weather" => Change::Dev {
                op: DevOp::Weather {
                    cloud_cover: f64_at(p, "cloud_cover"),
                    wind_speed: f64_at(p, "wind_speed"),
                    wind_dir_deg: f64_at(p, "wind_dir_deg"),
                    rain_mm_h: f64_at(p, "rain_mm_h"),
                    stream_l_s: f64_at(p, "stream_l_s"),
                },
            },
            "overlay.remove" => {
                Change::OverlayRemove { seq: p.get("seq").and_then(|v| v.as_u64()).context("seq is required")? }
            }
            "overlay.clear" => Change::OverlayClear,
            "camera.set" => {
                let mut c = self.camera.clone();
                if let Some(pos) = vec3_at(p, "pos")? {
                    c.pos = pos;
                    c.free = true;
                }
                if let Some(y) = f64_at(p, "yaw_deg") {
                    c.yaw = y.to_radians().rem_euclid(std::f64::consts::TAU);
                }
                if let Some(pi) = f64_at(p, "pitch_deg") {
                    c.pitch = pi.to_radians().clamp(-1.5, 1.5);
                }
                Change::Camera { camera: c }
            }
            "view.goto" => {
                let name = s("name").context("name is required")?;
                let mut c = self.views.get(&name).cloned().with_context(|| format!("no saved view {name}"))?;
                c.free = true;
                // A view is a place to look from; the lamp stays as the player has it.
                c.lamp = self.camera.lamp;
                Change::Camera { camera: c }
            }
            _ => unreachable!(),
        };
        let settle = method == "env.time" && p.get("settle").and_then(|v| v.as_bool()).unwrap_or(true);
        let mut v = self.commit(change)?;
        if settle {
            // A jump in time is not something an eye lives through; start it adapted.
            self.commit(Change::EyeSettle)?;
        }
        v["applied_frame"] = json!(self.r.frame_index());
        Ok(v)
    }

    fn ahead_on_ground(&self, dist: f64) -> [f64; 3] {
        let f = DVec3::new(self.camera.yaw.sin(), 0.0, -self.camera.yaw.cos());
        let p = DVec3::from(self.camera.pos) + f * dist;
        [p.x, worldgen::ground_height(self.seed, p.x, p.z), p.z]
    }

    pub(crate) fn handle_capture(&mut self, method: &str, p: &Value) -> Result<u64> {
        let e = self.r.extent;
        let source: Source = serde_json::from_value(p.get("source").cloned().unwrap_or(json!("final")))?;
        let region = match p.get("region") {
            Some(Value::Array(a)) if a.len() == 4 => {
                let v: Vec<u32> = a.iter().map(|x| x.as_u64().unwrap_or(0) as u32).collect();
                let x = v[0].min(e.width - 1);
                let y = v[1].min(e.height - 1);
                [x, y, v[2].clamp(1, e.width - x), v[3].clamp(1, e.height - y)]
            }
            Some(Value::Null) | None => [0, 0, e.width, e.height],
            _ => bail!("region must be [x, y, w, h]"),
        };
        let (region, inline_default) = if method == "probe.pixel" {
            let x = p.get("x").and_then(|v| v.as_u64()).context("x is required")? as u32;
            let y = p.get("y").and_then(|v| v.as_u64()).context("y is required")? as u32;
            ([x.min(e.width - 1), y.min(e.height - 1), 1, 1], true)
        } else {
            (region, false)
        };
        let source = if method == "probe.pixel" { Source::Radiance } else { source };
        let default_scale = if method == "clip" { 0.25 } else { 1.0 };
        let scale = f64_at(p, "scale").unwrap_or(default_scale).clamp(0.01, 4.0);
        let w = p.get("width").and_then(|v| v.as_u64()).map(|v| v as u32);
        let h = p.get("height").and_then(|v| v.as_u64()).map(|v| v as u32);
        let aspect = region[2] as f64 / region[3] as f64;
        let out = match (w, h) {
            (Some(w), Some(h)) => [w, h],
            (Some(w), None) => [w, ((w as f64 / aspect).round() as u32).max(1)],
            (None, Some(h)) => [((h as f64 * aspect).round() as u32).max(1), h],
            (None, None) => {
                [((region[2] as f64 * scale).round() as u32).max(1), ((region[3] as f64 * scale).round() as u32).max(1)]
            }
        };
        if out[0] > 8192 || out[1] > 8192 {
            bail!("output too large");
        }
        let inline = p.get("inline").and_then(|v| v.as_bool()).unwrap_or(inline_default);
        if inline && out[0] * out[1] > 64 * 64 {
            bail!("inline captures are limited to 4096 pixels; give a path instead");
        }
        let total = if method == "clip" {
            p.get("frames").and_then(|v| v.as_u64()).context("frames is required")?.clamp(1, 3600) as usize
        } else {
            1
        };
        let every = p.get("every").and_then(|v| v.as_u64()).unwrap_or(1).max(1);
        let ext = match source {
            Source::Final | Source::Normal => "png",
            _ => "pfm",
        };
        let session = self
            .log
            .as_ref()
            .and_then(|l| l.dir.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "nosession".into());
        let base = self.opts.captures_dir.join(session);
        let f0 = self.r.frame_index();
        let src = format!("{source:?}").to_lowercase();
        let paths: Vec<Option<PathBuf>> = if inline && p.get("path").is_none() {
            vec![None; total]
        } else if method == "clip" {
            let dir = p
                .get("dir")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .unwrap_or_else(|| base.join(format!("clip-{f0}-{src}")));
            (0..total).map(|i| Some(dir.join(format!("{i:04}.{ext}")))).collect()
        } else {
            let path = p
                .get("path")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .unwrap_or_else(|| base.join(format!("frame-{f0}-{src}.{ext}")));
            vec![Some(path)]
        };
        Ok(self.add_task(CaptureTask {
            reply: None,
            source,
            region,
            out,
            total,
            every,
            next_frame: f0,
            issued: 0,
            results: vec![None; total],
            paths,
            inline,
            clip: method == "clip",
            start_frame: f0,
        }))
    }

    fn probe_job(&mut self, p: &Value) -> Result<ProbeJob> {
        let pts = p.get("points").and_then(|v| v.as_array()).context("points is required: [[x,y,z], ...]")?;
        if pts.is_empty() || pts.len() > MAX_PROBES {
            bail!("between 1 and {MAX_PROBES} points");
        }
        let normal = vec3_at(p, "normal")?.unwrap_or([0.0, 1.0, 0.0]);
        let cam = DVec3::from(self.camera.pos);
        let mut points = Vec::new();
        for v in pts {
            let a: Vec<f64> =
                v.as_array().context("each point is [x,y,z]")?.iter().filter_map(|x| x.as_f64()).collect();
            if a.len() != 3 {
                bail!("each point is [x,y,z]");
            }
            let r = DVec3::new(a[0], a[1], a[2]) - cam;
            points.push([r.x as f32, r.y as f32, r.z as f32]);
        }
        let n = DVec3::from(normal).normalize();
        let id = self.next_task;
        self.next_task += 1;
        Ok(ProbeJob { id, normals: vec![[n.x as f32, n.y as f32, n.z as f32]; points.len()], points })
    }

    fn start_script(&mut self, p: &Value) -> Result<u64> {
        let (source, name) = match (p.get("source").and_then(|v| v.as_str()), p.get("path").and_then(|v| v.as_str())) {
            (Some(s), _) => (s.to_string(), p.get("name").and_then(|v| v.as_str()).unwrap_or("inline").to_string()),
            (None, Some(path)) => (
                std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?,
                path.rsplit('/').next().unwrap_or(path).to_string(),
            ),
            _ => bail!("give source or path"),
        };
        // `args` reaches the script as the global ARGS. It is written into the source, so the
        // session log's copy of the script replays with the same arguments.
        let source = match p.get("args") {
            Some(a) if !a.is_null() => format!("ARGS = {}\n{source}", lua_literal(a)),
            _ => source,
        };
        let id = self.next_script;
        self.next_script += 1;
        let s = Script::new(id, &name, &source, self.r.frame_index()).map_err(|e| anyhow!("{e}"))?;
        if let Some(log) = &mut self.log {
            log.store_script(id, &name, &source)?;
            log.note(self.r.frame_index(), json!({"script_started": {"id": id, "name": name}}))?;
        }
        self.scripts.push(s);
        Ok(id)
    }

    fn handle_now(&mut self, method: &str, p: &Value) -> Result<Value> {
        let s = |k: &str| p.get(k).and_then(|v| v.as_str()).map(String::from);
        Ok(match method {
            "help" => json!(METHODS.iter().map(|(m, d)| json!({"method": m, "params": d})).collect::<Vec<_>>()),
            "ping" => json!({"frame": self.r.frame_index(), "tick": self.tick}),
            "spade.use" => self.spade_use()?,
            "hand.use" => self.hand_use()?,
            "env.front" => {
                if p.get("clear").and_then(Value::as_bool).unwrap_or(false) {
                    self.commit(Change::Dev { op: DevOp::Front { front: None } })?
                } else {
                    self.bring_front(f64_at(p, "dist_km").unwrap_or(20.0))?
                }
            }
            "stones.state" => {
                let held = self.stones.held().map(|(id, kg)| json!({"id": id, "kg": kg}));
                json!({"simulated": self.stones.active(), "awake": self.stones.awake(), "held": held,
                       "promoted": self.stones.promoted, "demoted": self.stones.demoted,
                       "moving": self.stones.awake_bodies().into_iter().map(|(id, p, v, w)| json!({"id": id, "pos": p.to_array(), "speed": v, "spin": w})).collect::<Vec<_>>()})
            }
            "water.state" => {
                let w = &self.surface_water;
                let (x, z) = match p.get("pos").and_then(|v| v.as_array()) {
                    Some(a) => (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)),
                    None => self.spade.last_dig.unwrap_or((self.camera.pos[0], self.camera.pos[2])),
                };
                let c = crate::water::Water::cell_at(x, z);
                let wet = w.depth.iter().filter(|&&d| d > crate::water::WET_M).count();
                let (kmax, max) =
                    w.depth.iter().cloned().enumerate().fold((0, 0.0f32), |a, (k, d)| if d > a.1 { (k, d) } else { a });
                let at_max = [
                    (w.origin.0 + (kmax % w.n) as i32) as f64 * crate::water::CELL,
                    (w.origin.1 + (kmax / w.n) as i32) as f64 * crate::water::CELL,
                ];
                json!({"pos": [x, z], "depth_m": w.depth_at(c), "rain_mm_h": self.scene.weather.rain_mm_h,
                       "surface_m3": w.volume(), "soaked_m3": w.soaked_volume(), "left_window_m3": w.lost_m3,
                       "wet_cells": wet, "max_depth_m": max, "max_depth_at": at_max,
                       "max_cut_m": -w.worked.iter().cloned().fold(0.0f32, f32::min),
                       "deepest_lowering_m": w.bed0.iter().zip(w.bed()).map(|(a, b)| a - b).fold(0.0f32, f32::max),
                       "highest_raising_m": w.bed0.iter().zip(w.bed()).map(|(a, b)| b - a).fold(0.0f32, f32::max),
                       "max_laid_m": w.worked.iter().cloned().fold(0.0f32, f32::max), "sediment_m3": w.sed_volume(), "sediment_left_m3": w.sed_lost_m3, "tick": self.tick,
                       "stream_m3s": self.stream_now_m3s(), "stream_at": crate::engine::water_site(self.seed).1})
            }
            "water.line" => {
                // Bed then and now, depth, speed and load along a line, for looking at what the
                // water did (G2).
                let w = &self.surface_water;
                let pt = |k: &str| -> Result<(f64, f64)> {
                    let a = p.get(k).and_then(|v| v.as_array()).context("from and to are [x, z]")?;
                    Ok((a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)))
                };
                let (a, b) = (pt("from")?, pt("to")?);
                let steps = p.get("n").and_then(|v| v.as_u64()).unwrap_or(20).max(2);
                let mut out = Vec::new();
                for i in 0..steps {
                    let t = i as f64 / (steps - 1) as f64;
                    let (x, z) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    let c = crate::water::Water::cell_at(x, z);
                    let (ci, cj) = (c.0 - w.origin.0, c.1 - w.origin.1);
                    if ci < 0 || cj < 0 || ci as usize >= w.n || cj as usize >= w.n {
                        continue;
                    }
                    let k = cj as usize * w.n + ci as usize;
                    let (ux, uz) = w.velocity(k);
                    out.push(json!({"x": x, "z": z, "bed0": w.bed0[k], "bed": w.bed()[k], "depth": w.depth[k],
                                    "speed": (ux * ux + uz * uz).sqrt(), "sand": w.sed[k][0], "silt": w.sed[k][1],
                                    "worked": w.worked[k]}));
                }
                json!(out)
            }
            "ground.state" => {
                let pos = p.get("pos").and_then(|v| v.as_array());
                let (x, z) = match pos {
                    Some(a) => (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)),
                    None => self.spade.last_dig.unwrap_or((self.camera.pos[0], self.camera.pos[2])),
                };
                let load = self.spade.load.as_ref().map(|c| {
                    json!({"litres": c.volume() * 1000.0, "kg": c.mass(),
                           "materials": c.taken.keys().map(|m| m.name()).collect::<Vec<_>>()})
                });
                let disturbed = self.ground.touched().filter(|c| c.1.disturbed).count();
                let col = self.ground.column(crate::ground::Ground::<crate::ground::WashBase>::cell_at(x, z));
                let layers: Vec<Value> = col
                    .segs
                    .iter()
                    .rev()
                    .take(4)
                    .map(|s| json!({"mat": s.mat.name(), "cm": s.thick * 100.0, "moisture": s.moisture}))
                    .collect();
                let mut v = json!({"load": load, "busy": self.spade.busy.map(|b| json!({"dig": b.0, "done_tick": b.3})),
                       "tick": self.tick, "settled": self.ground.is_settled(), "cells_disturbed": disturbed,
                       "cells_touched": self.ground.touched().count(), "cells_awake": self.ground.awake(),
                       "touched_box": self.ground.touched().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |b, (c, _)| [b[0].min(c.0), b[1].min(c.1), b[2].max(c.0), b[3].max(c.1)]),
                       "pos": [x, z], "surface_m": self.surface_height(x, z), "layers_here": layers,
                       "generated_m": crate::nearfield::base_height(self.seed, x, z)});
                // Leave out what is absent rather than sending null, which scripts read as true.
                if let Value::Object(m) = &mut v {
                    m.retain(|_, x| !x.is_null());
                }
                v
            }
            "state" => {
                let pt = self.planet_time();
                let (day, hour) = self.clock(pt);
                let sky = self.last_sky;
                let wn = self.weather_now();
                let weather = json!({"rain_mm_h": round2(wn.rain_mm_h), "cloud_cover": round2(wn.cloud_cover),
                                     "front_km": wn.front.map(|f| round2(f.s_at(pt)))});
                let w = crate::worldgen::world(self.seed);
                let site = json!({"why": w.planet.site.why, "biome": w.planet.site.biome,
                       "latitude_deg": round2(w.planet.site.sin_latitude.asin().to_degrees()),
                       "elevation_m": round2(w.planet.site.elevation_m), "cascade_level": w.patch.level,
                       "generator_version": linger_planet::GENERATOR_VERSION});
                json!({
                    "frame": self.r.frame_index(), "tick": self.tick,
                    "planet_time_s": pt, "day": day, "hour": hour,
                    "sun_elevation_deg": sky.map(|s| round2(s.sun_elevation_deg)),
                    "sun_lux": sky.map(|s| s.sun_lux.round()),
                    "moon_elevation_deg": sky.map(|s| round2(s.moon_elevation_deg)),
                    "moon_illuminated": sky.map(|s| round2(s.moon_illuminated)),
                    "camera": self.camera, "overlay_entries": self.scene.overlay.len(),
                    "extent": [self.r.extent.width, self.r.extent.height],
                    "eye": self.eye_json(),
                    "lamp": self.camera.lamp,
                    "weather": weather,
                    "near_field_tiles": self.nearfield.iter().map(|nf| json!({"ready": nf.counts().0, "pending": nf.counts().1})).collect::<Vec<_>>(),
                    "wind": {"speed10_m_s": round2(self.wind.speed10), "toward": [round2(self.wind.dir.x), round2(self.wind.dir.y)],
                             "here_10m_m_s": round2(self.wind.speed10_at(self.camera.pos[0], self.camera.pos[2])),
                             "ustar_m_s": round2(self.wind.ustar_at(self.camera.pos[0], self.camera.pos[2])),
                             "sand_flux_g_m_s": round2(1e3 * self.wind.sand_flux(self.camera.pos[0], self.camera.pos[2])),
                             "override": self.scene.weather.wind_set},
                    "scripts_running": self.scripts.iter().filter(|s| s.state == crate::script::State::Running).count(),
                    "gpu": self.r.ctx.device_name,
                    "site": site,
                    "replay": self.replay.is_some(),
                })
            }
            "probe.list" => {
                let names: Vec<&str> = self
                    .r
                    .pipelines
                    .keys()
                    .filter_map(|k| k.strip_prefix("kernel:"))
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                json!({"kernels": names, "running": self.kernel_runs.iter().map(|r| &r.name).collect::<Vec<_>>(),
                       "reference": self.reference_info})
            }
            "note.add" => {
                let text = s("text").unwrap_or_default();
                let tags: Vec<String> = p
                    .get("tags")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                let id = self.note_begin("link")?;
                let mut v = self.note_finish(id, &text, &tags)?;
                v["folder"] = json!(self.log.as_ref().map(|l| l.dir.display().to_string()));
                v
            }
            "note.list" => json!({"notes": self.notes, "open": self.notes_open.keys().collect::<Vec<_>>()}),
            "param.list" => self.params.list(&s("filter").unwrap_or_default()),
            "param.get" => {
                let name = s("name").context("name is required")?;
                json!({"name": name, "value": self.params.get(&name).with_context(|| format!("unknown parameter {name}"))?.to_json()})
            }
            "scene.list" => {
                let near = f64_at(p, "near").map(|r| (DVec3::from(self.camera.pos), r));
                self.scene.describe(&s("filter").unwrap_or_default(), near)
            }
            "overlay.list" => json!(self.scene.overlay),
            "camera.get" => json!(self.camera),
            "fly.check" => {
                let flag = |k: &str| p.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
                let g = self.global();
                let Some(pv) = &mut self.planet else { bail!("this is the walking game; start with --fly") };
                if flag("start") {
                    pv.check = Some(crate::flycheck::Checker::new(g));
                }
                let Some(c) = &mut pv.check else { bail!("no tally is running: fly.check start=true") };
                c.idle();
                let t = c.total.clone();
                if flag("stop") {
                    pv.check = None;
                }
                json!({
                    "shots": t.shots, "samples": t.samples, "over_one_px": t.over_one,
                    "p50_px": t.quantile(0.5), "p95_px": t.quantile(0.95), "p99_px": t.quantile(0.99),
                    "max_px": t.worst.as_ref().map_or(0.0, |w| round2(w.px)),
                    "worst": t.worst,
                })
            }
            "fly.ground" => {
                let level =
                    p.get("level").and_then(|v| v.as_u64()).unwrap_or(10).min(crate::globe::MAX_LEVEL as u64) as u8;
                let pts: Vec<[f64; 2]> =
                    serde_json::from_value(p.get("points").cloned().context("points is required")?)?;
                let g = self.global();
                let Some(pv) = &mut self.planet else { bail!("this is the walking game; start with --fly") };
                let e: Vec<f64> =
                    pts.iter().map(|q| round2(pv.probe.elev(g, crate::flight::dir_of(q[0], q[1]), level))).collect();
                json!({"level": level, "elev_m": e})
            }
            "fly.state" => {
                let reset = p.get("reset").and_then(|v| v.as_bool()).unwrap_or(false);
                let radius = self.global().radius_m;
                let structures = self.r.planet_structures();
                let Some(pv) = &mut self.planet else { bail!("this is the walking game; start with --fly") };
                let (lat, lon, heading) = pv.flight.place();
                let st = pv.globe.stats;
                if reset {
                    pv.globe.reset_stats();
                }
                json!({
                    "lat": lat, "lon": lon, "heading_deg": round2(heading),
                    "pitch_deg": round2(pv.flight.pitch.to_degrees()),
                    "alt_m": pv.flight.alt, "walking": pv.flight.walking,
                    "ground_m": round2(glam::DVec3::from(pv.flight.pos).length() - pv.flight.alt - radius),
                    "speed_limit_m_s": pv.flight.speed(true),
                    "hour": self.hour_now(),
                    "tiles": {"resident": st.resident, "drawn": st.drawn, "fading": st.fading, "queued": st.queued,
                              "finest_level": st.finest, "starved": st.starved,
                              "wait_max_ms": round2(st.wait_max_ms), "build_max_ms": round2(st.build_ms_max),
                              "built": st.tiles_built, "meshes": st.kinds, "coarsened": st.coarsened, "want": st.want, "idle": st.idle,
                              "structures": structures.0, "structures_mb": round2(structures.1)},
                })
            }
            "view.save" => {
                let name = s("name").context("name is required")?;
                self.views.insert(name.clone(), self.camera.clone());
                self.save_views();
                json!({"saved": name})
            }
            "view.list" => json!(self.views),
            "shader.status" => {
                let mut v = self.shader_status.clone();
                v["pipelines"] = json!(self.shader_hashes);
                v
            }
            "shader.reload" => {
                let w = self.watcher.as_ref().context("hot reload is not available in this mode")?;
                w.force.send(Instant::now())?;
                json!({"requested": true})
            }
            "shader.set" => {
                let name = s("name").context("name is required")?;
                let source = s("source").context("source is required")?;
                if name.contains('/') || name.contains("..") {
                    bail!("name must be a file in the shader folder, like render.comp");
                }
                let path = self.opts.shaders_dir.join(&name);
                std::fs::write(&path, source)?;
                json!({"written": path.display().to_string()})
            }
            "timings" => {
                let n = p.get("frames").and_then(|v| v.as_u64()).unwrap_or(300) as usize;
                self.telemetry.summary(n, p.get("since_frame").and_then(|v| v.as_u64()))
            }
            "probe.eye" => self.eye_json(),
            "audio.state" => self.audio_state(),
            "audio.ir" => self.audio_ir(p)?,
            "audio.step" => {
                let name = p.get("material").and_then(|v| v.as_str()).unwrap_or("sand");
                let material = crate::audio::materials::ACOUSTIC
                    .iter()
                    .position(|a| a.name == name)
                    .with_context(|| format!("no acoustic material {name}"))?;
                let speed = p.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.4) as f32;
                self.audio.step(crate::audio::mixer::Step { material, speed, side: 1.0, seed: self.tick as u32 | 1 });
                json!({"material": name, "speed": speed})
            }
            "audio.water" => {
                if p.get("off").and_then(|v| v.as_bool()).unwrap_or(false) {
                    self.water.clear();
                } else {
                    let pos = vec3_at(p, "pos")?.unwrap_or_else(|| self.ahead_on_ground(2.0));
                    let rate = p.get("bubbles_per_s").and_then(|v| v.as_f64()).unwrap_or(400.0) as f32;
                    self.water.push((DVec3::from(pos), rate));
                }
                json!({"sources": self.water.len(), "heard": self.params.i32(self.ap.bench) != 0})
            }
            "place.why" => {
                let w = crate::worldgen::world(self.seed);
                let (x, z) = match p.get("pos").and_then(|v| v.as_array()) {
                    Some(a) if a.len() >= 2 => (a[0].as_f64().unwrap_or(0.0), a[a.len() - 1].as_f64().unwrap_or(0.0)),
                    _ => (self.camera.pos[0], self.camera.pos[2]),
                };
                let r = f64_at(p, "radius").unwrap_or(3.0);
                let i = crate::worldgen::surface_index(self.seed, x, z);
                let wash = &w.wash;
                let depth = wash.depth[i];
                let column: Vec<Value> = wash
                    .strata
                    .iter()
                    .filter(|l| l.top < depth.max(0.0) + 1e-9 || wash.surface[i] == linger_planet::wash::Surface::Pavement && l.top == 0.0)
                    .map(|l| json!({"top_m": round2(l.top), "thickness_m": round2(l.thickness), "deposit": l.deposit, "why": l.why}))
                    .collect();
                let near: Vec<Value> = wash
                    .placements
                    .iter()
                    .filter(|q| (q.pos[0] - x).powi(2) + (q.pos[2] - z).powi(2) <= r * r)
                    .map(|q| {
                        json!({"item": q.item, "pos": [round2(q.pos[0]), round2(q.pos[1]), round2(q.pos[2])],
                                    "size_m": round2(q.size), "from": q.from, "why": q.why})
                    })
                    .collect();
                json!({"pos": [x, z], "surface": wash.surface[i], "below_fan_surface_m": round2(depth),
                       "material": crate::worldgen::MATERIALS[crate::worldgen::ground_material(self.seed, i) as usize].0,
                       "strata_cut_here": column, "nearby": near, "flow": wash.flow})
            }
            "hash" => self.state_hashes(),
            "script.status" => {
                let id = p.get("id").and_then(|v| v.as_u64()).context("id is required")?;
                self.scripts
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.status())
                    .with_context(|| format!("no script {id}"))?
            }
            "script.list" => json!(self.scripts.iter().map(|s| s.status()).collect::<Vec<_>>()),
            "script.stop" => {
                let id = p.get("id").and_then(|v| v.as_u64()).context("id is required")?;
                let s = self.scripts.iter_mut().find(|s| s.id == id).with_context(|| format!("no script {id}"))?;
                s.state = crate::script::State::Stopped;
                let st = s.status();
                for w in s.waiters.drain(..) {
                    w.ok(st.clone());
                }
                json!({"stopped": id})
            }
            "session.info" => {
                json!({"dir": self.log.as_ref().map(|l| l.dir.display().to_string()), "frames": self.r.frame_index()})
            }
            "quit" => {
                self.quit = true;
                json!({"quitting": true})
            }
            _ => bail!("unknown method {method}; try help"),
        })
    }
}

fn acoustics_json(a: &crate::audio::acoustics::Acoustics) -> Value {
    json!({
        "rt60_s": [round3(a.rt60[0] as f64), round3(a.rt60[1] as f64)],
        "bands_hz": crate::audio::acoustics::BANDS,
        "late_db_re_direct_1m": a.late.map(|e| round2(10.0 * (e.max(1e-30) as f64).log10())),
        "early_taps": a.n_taps,
        "first_tap_ms": if a.n_taps > 0 { round2(a.taps[..a.n_taps].iter().map(|t| t.0).fold(f32::MAX, f32::min) as f64 * 1e3) } else { 0.0 },
        "mean_free_path_m": round2(a.mean_free_path as f64),
        "open_sky": round3(a.open_sky as f64),
        "c50_db": round2(a.c50 as f64),
        "trace_ms": round2(a.ms as f64),
    })
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

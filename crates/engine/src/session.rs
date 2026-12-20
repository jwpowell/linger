//! Session log: every change to the running game, stamped with the frame (and tick) it took
//! effect on, plus the frame schedule and the hash of every capture. Replaying the log rebuilds
//! the same state and the same frames (T1 done-when). One JSON object per line.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::player::{Camera, Input};
use crate::scene::DevOp;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Param {
        name: String,
        value: Value,
    },
    ParamReset,
    Dev {
        op: DevOp,
    },
    OverlayRemove {
        seq: u64,
    },
    OverlayClear,
    /// A pipeline swapped to new SPIR-V, stored in the session's shader folder by hash.
    Shader {
        name: String,
        hash: String,
    },
    Input {
        input: Input,
    },
    Camera {
        camera: Camera,
    },
    /// M2: the player placed somewhere on the planet (a jump: the map's pick, a script, a start).
    Fly {
        flight: crate::flight::Flight,
    },
    Resize {
        width: u32,
        height: u32,
    },
    /// Accumulate a supersampled reference over the next `frames` frames (T3). The primary rays
    /// are jittered while it builds, which changes the rendered frames, so it is logged.
    Reference {
        frames: u32,
    },
    /// The player lights or puts out the carried lamp.
    Lamp {
        on: bool,
    },
    /// Development: bring the eye to the steady state for the current view at once (S10), as
    /// after a time jump. Changes the rendered frames, so it is logged.
    EyeSettle,
    /// Development: show or hide the playtest HUD. Headless, it is drawn into the frame (so an
    /// agent can check it), which changes captures, so it is logged.
    Hud {
        visible: bool,
    },
    /// The player works the spade at (x, z) (S8 → IF8 → S5): a cut when it is empty, dropping its
    /// load when it is full. The ground changes when the work is done, after its effort time (C8).
    Spade {
        dig: bool,
        x: f64,
        z: f64,
    },
    /// The player's hands along the look ray from `eye` (G3): set down what they hold, lift a
    /// stone they can carry, shove one they cannot.
    Hand {
        eye: [f64; 3],
        dir: [f64; 3],
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Header {
    pub linger_session: u32,
    pub seed: u64,
    pub start_planet_s: f64,
    pub width: u32,
    pub height: u32,
    pub params: Value,
    pub camera: Camera,
    /// M2: the player's start on the planet, when the session is a planet game.
    #[serde(default)]
    pub flight: Option<crate::flight::Flight>,
    pub shaders: BTreeMap<String, String>,
    pub created: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CaptureRecord {
    pub frame: u64,
    pub source: String,
    pub region: [u32; 4],
    pub out: [u32; 2],
    pub hash: String,
}

pub struct SessionLog {
    pub dir: PathBuf,
    out: BufWriter<File>,
    ticks_from: u64,
    ticks: Vec<u64>,
}

impl SessionLog {
    pub fn create(root: &Path, header: &Header, spirv: &BTreeMap<String, Vec<u32>>) -> Result<Self> {
        let stamp = header.created.replace([':', ' '], "-");
        let dir = root.join(stamp);
        std::fs::create_dir_all(dir.join("shaders"))?;
        std::fs::create_dir_all(dir.join("scripts"))?;
        let mut s =
            Self { out: BufWriter::new(File::create(dir.join("log.jsonl"))?), dir, ticks_from: 0, ticks: Vec::new() };
        for (hash, words) in spirv {
            s.store_spirv(hash, words)?;
        }
        s.line(&serde_json::to_value(header)?)?;
        Ok(s)
    }

    pub fn store_spirv(&self, hash: &str, words: &[u32]) -> Result<()> {
        let p = self.dir.join("shaders").join(format!("{hash}.spv"));
        if !p.exists() {
            std::fs::write(p, crate::gfx::shaders::bytemuck_u32(words))?;
        }
        Ok(())
    }

    pub fn store_script(&self, id: u64, name: &str, source: &str) -> Result<()> {
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
            .collect();
        std::fs::write(self.dir.join("scripts").join(format!("{id:04}-{safe}")), source)?;
        Ok(())
    }

    fn line(&mut self, v: &Value) -> Result<()> {
        serde_json::to_writer(&mut self.out, v)?;
        self.out.write_all(b"\n")?;
        Ok(())
    }

    pub fn change(&mut self, frame: u64, tick: Option<u64>, c: &Change) -> Result<()> {
        let mut v = json!({"f": frame, "c": c});
        if let Some(t) = tick {
            v["t"] = json!(t);
        }
        self.line(&v)
    }

    pub fn note(&mut self, frame: u64, v: Value) -> Result<()> {
        self.line(&json!({"f": frame, "note": v}))
    }

    /// Where the player was (T4 path). Not replayed.
    pub fn path(&mut self, frame: u64, tick: u64, cam: &Camera) -> Result<()> {
        self.line(&json!({"f": frame, "path": {"tick": tick, "pos": cam.pos, "yaw": cam.yaw, "pitch": cam.pitch}}))
    }

    /// A live-link request as received (T4). Not replayed.
    pub fn request(&mut self, frame: u64, method: &str, params: &Value) -> Result<()> {
        self.line(&json!({"f": frame, "request": {"method": method, "params": params}}))
    }

    pub fn state(&mut self, hashes: &Value) -> Result<()> {
        self.line(&json!({"state": hashes}))
    }

    pub fn capture(&mut self, rec: &CaptureRecord) -> Result<()> {
        self.line(&json!({"capture": rec}))
    }

    /// Record the tick at which `frame` was rendered.
    pub fn frame(&mut self, frame: u64, tick: u64) -> Result<()> {
        if self.ticks.is_empty() {
            self.ticks_from = frame;
        }
        self.ticks.push(tick);
        if self.ticks.len() >= 120 {
            self.flush_ticks()?;
        }
        Ok(())
    }

    fn flush_ticks(&mut self) -> Result<()> {
        if !self.ticks.is_empty() {
            let v = json!({"frames_from": self.ticks_from, "ticks": self.ticks});
            self.line(&v)?;
            self.ticks.clear();
        }
        self.out.flush()?;
        Ok(())
    }

    pub fn finish(&mut self, frames: u64) -> Result<()> {
        self.flush_ticks()?;
        self.line(&json!({"end": {"frames": frames}}))?;
        self.out.flush()?;
        Ok(())
    }
}

pub struct Entry {
    pub tick: Option<u64>,
    pub change: Change,
}

/// A parsed session, ready to replay.
pub struct Replay {
    pub dir: PathBuf,
    pub header: Header,
    /// Changes by frame, in log order.
    pub changes: BTreeMap<u64, Vec<Entry>>,
    /// Tick at which each frame was rendered.
    pub schedule: Vec<u64>,
    pub captures: Vec<CaptureRecord>,
    /// State hash checkpoints by frame (taken after the frame's ticks, before rendering).
    pub states: BTreeMap<u64, Value>,
}

impl Replay {
    pub fn load(path: &Path) -> Result<Self> {
        let (dir, file) = if path.is_dir() {
            (path.to_path_buf(), path.join("log.jsonl"))
        } else {
            (path.parent().unwrap().to_path_buf(), path.to_path_buf())
        };
        let rd = BufReader::new(File::open(&file).with_context(|| format!("opening {}", file.display()))?);
        let mut lines = rd.lines();
        let header: Header = serde_json::from_str(&lines.next().context("empty log")??)?;
        let mut changes: BTreeMap<u64, Vec<Entry>> = BTreeMap::new();
        let mut schedule = Vec::new();
        let mut captures = Vec::new();
        let mut states = BTreeMap::new();
        for line in lines {
            let v: Value = serde_json::from_str(&line?)?;
            if let Some(c) = v.get("c") {
                let f = v["f"].as_u64().context("change without frame")?;
                let tick = v.get("t").and_then(|t| t.as_u64());
                changes.entry(f).or_default().push(Entry { tick, change: serde_json::from_value(c.clone())? });
            } else if let Some(t) = v.get("ticks") {
                let from = v["frames_from"].as_u64().unwrap_or(0) as usize;
                if from != schedule.len() {
                    bail!("frame schedule has a gap at frame {}", schedule.len());
                }
                schedule.extend(t.as_array().context("ticks")?.iter().filter_map(|x| x.as_u64()));
            } else if let Some(c) = v.get("capture") {
                captures.push(serde_json::from_value(c.clone())?);
            } else if let Some(st) = v.get("state") {
                states.insert(st["at"].as_u64().unwrap_or(0), st.clone());
            }
        }
        Ok(Self { dir, header, changes, schedule, captures, states })
    }

    pub fn load_spirv(&self, hash: &str) -> Result<Vec<u32>> {
        let p = self.dir.join("shaders").join(format!("{hash}.spv"));
        let b = std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
        Ok(b.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_round_trips_changes_schedule_and_exact_floats() {
        let dir = std::env::temp_dir().join(format!("linger-session-test-{}", std::process::id()));
        let cam =
            Camera { pos: [0.1 + 0.2, 1.4303895691749675, -3.0], yaw: 1.0 / 3.0, pitch: 0.0, free: false, lamp: true };
        let header = Header {
            linger_session: 1,
            seed: 3,
            start_planet_s: 1.0,
            width: 8,
            height: 8,
            params: json!({}),
            camera: cam.clone(),
            shaders: BTreeMap::new(),
            created: "test".into(),
            flight: None,
        };
        let mut log = SessionLog::create(&dir, &header, &BTreeMap::new()).unwrap();
        log.change(0, None, &Change::Camera { camera: cam.clone() }).unwrap();
        log.change(1, Some(5), &Change::Param { name: "x".into(), value: json!(0.1) }).unwrap();
        for f in 0..300 {
            log.frame(f, f * 2).unwrap();
        }
        log.finish(300).unwrap();
        let r = Replay::load(&log.dir).unwrap();
        assert_eq!(r.header.camera, cam);
        assert_eq!(r.schedule.len(), 300);
        assert_eq!(r.schedule[299], 598);
        assert_eq!(r.changes[&1][0].tick, Some(5));
        assert_eq!(r.changes[&0][0].change, Change::Camera { camera: cam });
        let _ = std::fs::remove_dir_all(&dir);
    }
}

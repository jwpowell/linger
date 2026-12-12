//! S11 audio: sound from simulation events and environment fields, keyed to S2 materials, with
//! propagation computed on world geometry. The mixer runs on its own thread (the sound device's, or a
//! paced thread when there is none, so headless runs can still capture clips). Sound is output only:
//! nothing here feeds back into the simulation, so it sits outside the determinism rules (P1, P4).

pub mod acoustics;
pub mod dsp;
pub mod materials;
pub mod mixer;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use glam::DVec3;

use acoustics::{Acoustics, Air, Geometry, Plain, Slot, Terrain};
use mixer::{Cmd, Frame, Levels, Mixer, Step};

pub const RATE_FALLBACK: u32 = 48_000;

/// Which geometry the propagation uses: the world, or a stand-in for listening comparisons (A1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bench {
    World,
    Slot,
    Open,
}

impl Bench {
    pub fn from_i32(v: i32) -> Bench {
        match v {
            1 => Bench::Slot,
            2 => Bench::Open,
            _ => Bench::World,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Bench::World => "world",
            Bench::Slot => "slot",
            Bench::Open => "open",
        }
    }
}

pub fn geometry(bench: Bench, seed: u64, rocks: Vec<(DVec3, f64, [f32; 2])>) -> Arc<dyn Geometry> {
    match bench {
        Bench::World => Arc::new(Terrain::new(seed, rocks)),
        Bench::Slot => Arc::new(Slot { width: 1.5, height: 25.0 }),
        Bench::Open => Arc::new(Plain),
    }
}

struct Job {
    geom: Arc<dyn Geometry>,
    src: DVec3,
    rcv: DVec3,
    air: Air,
}

pub struct Audio {
    tx: Sender<Cmd>,
    rec_rx: Receiver<Vec<f32>>,
    pub levels: Arc<Levels>,
    pub rate: u32,
    pub device: String,
    _stream: Option<cpal::Stream>,
    stop: Arc<AtomicBool>,
    job_tx: Sender<Job>,
    res_rx: Receiver<Acoustics>,
    busy: bool,
    pub acoustics: Acoustics,
    /// Where and with what the last propagation was traced.
    traced: Option<(DVec3, Bench)>,
    pub dropped: u64,
}

fn spawn_mixer_thread(
    mut mixer: Mixer,
    rx: Receiver<Cmd>,
    rec_tx: Sender<Vec<f32>>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    // No device: run the mixer at real-time pace in 10 ms blocks so clips still capture.
    std::thread::Builder::new()
        .name("audio-null".into())
        .spawn(move || {
            let block = (mixer.rate / 100.0) as usize;
            let mut buf = vec![0.0f32; block * 2];
            let start = Instant::now();
            let mut done = 0u64;
            while !stop.load(Ordering::Relaxed) {
                while let Ok(c) = rx.try_recv() {
                    mixer.command(c);
                }
                mixer.render(&mut buf, 2);
                if let Some(b) = mixer.recorded.take() {
                    let _ = rec_tx.try_send(b);
                }
                done += block as u64;
                let due = start + Duration::from_secs_f64(done as f64 / mixer.rate as f64);
                if let Some(d) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(d);
                }
            }
        })
        .expect("audio thread")
}

impl Audio {
    /// Open the default output device, or a paced null output when `device` is false or none opens.
    pub fn start(device: bool) -> Audio {
        let (tx, rx) = bounded::<Cmd>(1024);
        let (rec_tx, rec_rx) = bounded::<Vec<f32>>(2);
        let levels = Arc::new(Levels::new());
        let stop = Arc::new(AtomicBool::new(false));
        let mut stream = None;
        let mut name = "none".to_string();
        let mut rate = RATE_FALLBACK;
        if device {
            match Self::open_device(rx.clone(), rec_tx.clone(), levels.clone()) {
                Ok((s, n, r)) => {
                    stream = Some(s);
                    name = n;
                    rate = r;
                }
                Err(e) => log::warn!("audio: no output device ({e:#}); running silent"),
            }
        }
        if stream.is_none() {
            let m = Mixer::new(rate as f32, levels.clone());
            spawn_mixer_thread(m, rx, rec_tx, stop.clone());
        }
        let (job_tx, job_rx) = bounded::<Job>(1);
        let (res_tx, res_rx) = bounded::<Acoustics>(1);
        std::thread::Builder::new()
            .name("acoustics".into())
            .spawn(move || {
                while let Ok(j) = job_rx.recv() {
                    let a = acoustics::compute(&*j.geom, j.src, j.rcv, 384, j.air);
                    if res_tx.send(a).is_err() {
                        break;
                    }
                }
            })
            .expect("acoustics thread");
        log::info!("audio: {name} at {rate} Hz");
        Audio {
            tx,
            rec_rx,
            levels,
            rate,
            device: name,
            _stream: stream,
            stop,
            job_tx,
            res_rx,
            busy: false,
            acoustics: Acoustics::default(),
            traced: None,
            dropped: 0,
        }
    }

    fn open_device(
        rx: Receiver<Cmd>,
        rec_tx: Sender<Vec<f32>>,
        levels: Arc<Levels>,
    ) -> Result<(cpal::Stream, String, u32)> {
        let host = cpal::default_host();
        let dev = host.default_output_device().context("no default output device")?;
        let cfg = dev.default_output_config()?;
        anyhow::ensure!(
            cfg.sample_format() == cpal::SampleFormat::F32,
            "output format {:?} is not f32",
            cfg.sample_format()
        );
        let config: cpal::StreamConfig = cfg.into();
        let rate = config.sample_rate;
        let channels = config.channels as usize;
        let mut mixer = Mixer::new(rate as f32, levels);
        let stream = dev.build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                while let Ok(c) = rx.try_recv() {
                    mixer.command(c);
                }
                mixer.render(data, channels);
                if let Some(b) = mixer.recorded.take() {
                    let _ = rec_tx.try_send(b);
                }
            },
            |e| log::warn!("audio stream: {e}"),
            None,
        )?;
        stream.play()?;
        let name = dev.id().map(|i| i.to_string()).unwrap_or_else(|_| "default".into());
        Ok((stream, name, rate))
    }

    fn send(&mut self, c: Cmd) {
        match self.tx.try_send(c) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => self.dropped += 1,
        }
    }

    pub fn step(&mut self, s: Step) {
        self.send(Cmd::Step(s));
    }

    pub fn frame(&mut self, f: Frame) {
        self.send(Cmd::Frame(Box::new(f)));
    }

    /// Start recording `seconds` of the output; collect it with `take_recording`.
    pub fn record(&mut self, seconds: f64) {
        let n = (seconds * self.rate as f64) as usize * 2;
        self.send(Cmd::Record(vec![0.0; n.max(2)]));
    }

    pub fn take_recording(&mut self) -> Option<Vec<f32>> {
        self.rec_rx.try_recv().ok()
    }

    /// Re-trace the propagation when the listener has moved a metre or the geometry changed.
    /// Runs on its own thread; the result reaches the mixer when it is done.
    pub fn update_acoustics(
        &mut self,
        listener: DVec3,
        feet: DVec3,
        bench: Bench,
        air: Air,
        geom: impl FnOnce() -> Arc<dyn Geometry>,
    ) {
        if let Ok(a) = self.res_rx.try_recv() {
            self.busy = false;
            self.acoustics = a;
            self.send(Cmd::Acoustics(Box::new(a)));
        }
        let stale = match self.traced {
            None => true,
            Some((p, b)) => b != bench || (b == Bench::World && p.distance(listener) > 1.0),
        };
        if stale && !self.busy {
            let (src, rcv) = match bench {
                Bench::World => (feet, listener),
                _ => (DVec3::new(0.0, 0.05, 0.0), DVec3::new(0.0, 1.6, 0.0)),
            };
            if self.job_tx.try_send(Job { geom: geom(), src, rcv, air }).is_ok() {
                self.busy = true;
                self.traced = Some((listener, bench));
            }
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Write interleaved stereo float samples as a 32-bit float WAV.
pub fn write_wav(path: &Path, rate: u32, samples: &[f32]) -> Result<()> {
    let data_len = (samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 8).to_le_bytes());
    b.extend_from_slice(&8u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, b)?;
    Ok(())
}

/// Air absorption over `r` metres as a one-pole low-pass cutoff: the attenuation at 4 kHz matched.
pub fn air_cutoff(air_db_per_m_4k: f64, r: f64) -> f32 {
    let a = air_db_per_m_4k * r;
    if a < 0.01 {
        return 18_000.0;
    }
    (4000.0 / (10f64.powf(a / 10.0) - 1.0).sqrt()).clamp(500.0, 18_000.0) as f32
}

pub struct AudioParams {
    pub full_scale: crate::params::ParamId,
    pub bench: crate::params::ParamId,
    pub trim: [crate::params::ParamId; 6],
}

impl AudioParams {
    pub fn register(p: &mut crate::params::Params) -> Self {
        use crate::params::PValue;
        let t = |p: &mut crate::params::Params, name: &str, desc: &'static str| {
            p.register(name, "S11", PValue::F32(0.0), (-40.0, 20.0), "dB", desc)
        };
        AudioParams {
            full_scale: p.register(
                "audio.full_scale_pa",
                "S11",
                PValue::F32(2.0),
                (0.02, 200.0),
                "Pa",
                "Sound pressure that maps to full-scale output: the playback calibration (2 Pa is 100 dB SPL)",
            ),
            bench: p.register(
                "audio.bench",
                "S11",
                PValue::I32(0),
                (0.0, 2.0),
                "",
                "Propagation geometry: 0 the world, 1 a slot canyon, 2 open flat sand (listening comparisons)",
            ),
            trim: [
                t(p, "audio.trim_steps_db", "Footstep trim for tuning (T5); 0 is the material's measured level"),
                t(p, "audio.trim_wind_db", "Wind-at-the-ear trim for tuning"),
                t(p, "audio.trim_plants_db", "Plant rustle trim for tuning"),
                t(p, "audio.trim_sand_db", "Blowing sand trim for tuning"),
                t(p, "audio.trim_water_db", "Water trim for tuning"),
                t(p, "audio.trim_reverb_db", "Reflections and reverberation trim for tuning"),
            ],
        }
    }
}

/// Octave-band levels (dB SPL) of interleaved stereo output, and the energy-weighted centre frequency.
pub fn octaves(buf: &[f32], rate: f32, full_scale_pa: f32) -> (Vec<(u32, f32)>, f32) {
    const CENTRES: [u32; 9] = [63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
    let mut out = Vec::new();
    let (mut num, mut den) = (0.0f64, 0.0f64);
    let n = (buf.len() / 2).max(1) as f64;
    for &c in &CENTRES {
        if c as f32 > rate * 0.45 {
            break;
        }
        // Q of an octave band: sqrt(2).
        let mut f = dsp::Biquad::bandpass(c as f32, std::f32::consts::SQRT_2, rate);
        let e: f64 = buf
            .chunks(2)
            .map(|s| f.run(0.5 * (s[0] + s.get(1).copied().unwrap_or(s[0])) * full_scale_pa) as f64)
            .map(|x| x * x)
            .sum::<f64>()
            / n;
        out.push((c, (10.0 * (e / 4e-10).max(1e-12).log10()) as f32));
        num += e * c as f64;
        den += e;
    }
    (out, if den > 0.0 { (num / den) as f32 } else { 0.0 })
}

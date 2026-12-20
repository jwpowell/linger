//! T2 telemetry: per-frame CPU and GPU timings kept in a ring buffer and summarised on request,
//! and a worker thread that encodes captured frames (PNG for display images, PFM for physical
//! buffers) so encoding never runs on the frame thread. Nothing is captured unless asked (B13).

use std::collections::VecDeque;
use std::path::PathBuf;

use crossbeam_channel::{Receiver, Sender, unbounded};
use serde_json::{Value, json};

use crate::gfx::renderer::{CaptureJob, GpuTimes, Source};
use crate::hash;

/// CPU scopes measured every frame. "s14" is all live-link work, the B13 overhead.
pub const SCOPES: &[&str] = &["frame", "wait", "s14", "sim", "build", "render"];
pub const RING: usize = 7200;

#[derive(Clone, Default)]
pub struct FrameRec {
    pub frame: u64,
    /// Wall time since the previous frame started, in ms.
    pub interval_ms: f32,
    pub cpu: [f32; 6],
    pub gpu: Option<GpuTimes>,
}

#[derive(Default)]
pub struct Telemetry {
    ring: VecDeque<FrameRec>,
}

impl Telemetry {
    pub fn push(&mut self, r: FrameRec) {
        if self.ring.len() == RING {
            self.ring.pop_front();
        }
        self.ring.push_back(r);
    }

    pub fn set_gpu(&mut self, frame: u64, g: GpuTimes) {
        if let Some(r) = self.ring.iter_mut().rev().take(8).find(|r| r.frame == frame) {
            r.gpu = Some(g);
        }
    }

    /// Summary over the most recent `n` frames, or over frames since `since_frame`.
    pub fn summary(&self, n: usize, since_frame: Option<u64>) -> Value {
        let recs: Vec<&FrameRec> = match since_frame {
            Some(f) => self.ring.iter().filter(|r| r.frame >= f).collect(),
            None => self.ring.iter().rev().take(n).rev().collect(),
        };
        if recs.is_empty() {
            return json!({"frames": 0});
        }
        let st = |mut v: Vec<f32>| -> Value {
            v.sort_by(|a, b| a.total_cmp(b));
            let pct = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
            let mean = v.iter().map(|x| *x as f64).sum::<f64>() / v.len() as f64;
            json!({"mean": round3(mean), "p50": round3(pct(0.5) as f64), "p95": round3(pct(0.95) as f64),
                   "p99": round3(pct(0.99) as f64), "max": round3(*v.last().unwrap() as f64)})
        };
        let intervals: Vec<f32> = recs.iter().skip(1).map(|r| r.interval_ms).collect();
        let wall_s: f64 = intervals.iter().map(|x| *x as f64).sum::<f64>() / 1000.0;
        let mut cpu = serde_json::Map::new();
        for (i, name) in SCOPES.iter().enumerate() {
            cpu.insert(name.to_string(), st(recs.iter().map(|r| r.cpu[i]).collect()));
        }
        let gpus: Vec<GpuTimes> = recs.iter().filter_map(|r| r.gpu).collect();
        let gpu = if gpus.is_empty() {
            Value::Null
        } else {
            json!({
                "tlas": st(gpus.iter().map(|g| g.tlas_ms as f32).collect()),
                "render": st(gpus.iter().map(|g| g.render_ms as f32).collect()),
                "sky": st(gpus.iter().map(|g| g.sky_ms as f32).collect()),
                "trace": st(gpus.iter().map(|g| g.trace_ms as f32).collect()),
                "accumulate": st(gpus.iter().map(|g| g.accumulate_ms as f32).collect()),
                "post": st(gpus.iter().map(|g| g.post_ms as f32).collect()),
                "capture": st(gpus.iter().map(|g| g.capture_ms as f32).collect()),
                "total": st(gpus.iter().map(|g| g.total_ms as f32).collect()),
            })
        };
        json!({
            "frames": recs.len(),
            "first_frame": recs[0].frame,
            "last_frame": recs.last().unwrap().frame,
            "fps": if wall_s > 0.0 { round3(intervals.len() as f64 / wall_s) } else { 0.0 },
            "frame_interval_ms": if intervals.is_empty() { Value::Null } else { st(intervals.clone()) },
            "frames_over_50ms": intervals.iter().filter(|x| **x > 50.0).count(),
            // The first ten of them: which frame, and where its time went.
            "long_frames": recs.iter().skip(1).filter(|r| r.interval_ms > 50.0).take(10).map(|r| json!({
                "frame": r.frame, "interval_ms": round3(r.interval_ms as f64),
                "cpu_frame_ms": round3(r.cpu[0] as f64),
                "gpu_total_ms": r.gpu.map(|g| round3(g.total_ms)),
            })).collect::<Vec<_>>(),
            "cpu_ms": cpu,
            "gpu_ms": gpu,
        })
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

pub struct WorkerJob {
    pub task: u64,
    pub index: usize,
    pub frame: u64,
    pub job: CaptureJob,
    pub data: Vec<u8>,
    pub path: Option<PathBuf>,
    pub inline: bool,
}

pub struct WorkerDone {
    pub task: u64,
    pub index: usize,
    pub frame: u64,
    pub job: CaptureJob,
    pub hash: String,
    pub result: Value,
}

pub fn start_worker() -> (Sender<WorkerJob>, Receiver<WorkerDone>) {
    let (tx, rx) = unbounded::<WorkerJob>();
    let (dtx, drx) = unbounded();
    std::thread::Builder::new()
        .name("capture-encode".into())
        .spawn(move || {
            for j in rx {
                let r = encode(&j);
                let _ = dtx.send(WorkerDone {
                    task: j.task,
                    index: j.index,
                    frame: j.frame,
                    hash: hash::hex(hash::hash_bytes(&j.data)),
                    result: r,
                    job: j.job,
                });
            }
        })
        .expect("spawning capture worker");
    (tx, drx)
}

fn floats(data: &[u8]) -> Vec<f32> {
    data.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn encode(j: &WorkerJob) -> Value {
    let [w, h] = j.job.out;
    let mut out = json!({"frame": j.frame, "width": w, "height": h, "source": j.job.source, "region": j.job.region});
    let res: anyhow::Result<()> = (|| {
        match j.job.source {
            Source::Final => {
                if j.inline {
                    let px: Vec<[u8; 3]> = j.data.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect();
                    out["pixels"] = json!(px);
                }
                if let Some(p) = &j.path {
                    let rgb: Vec<u8> = j.data.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
                    write_png(p, w, h, png::ColorType::Rgb, &rgb)?;
                }
            }
            Source::Normal => {
                let f = floats(&j.data);
                if j.inline {
                    out["normals"] = json!(f.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect::<Vec<_>>());
                }
                if let Some(p) = &j.path {
                    let rgb: Vec<u8> = f
                        .chunks_exact(4)
                        .flat_map(|c| {
                            (0..3)
                                .map(|i| ((c[i] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8)
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    write_png(p, w, h, png::ColorType::Rgb, &rgb)?;
                }
            }
            Source::Radiance | Source::Reference => {
                let f = floats(&j.data);
                let lum: Vec<f32> = f.chunks_exact(4).map(|c| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).collect();
                out["luminance_cd_m2"] = stats(&lum);
                if j.inline {
                    out["radiance"] = json!(f.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect::<Vec<_>>());
                }
                if let Some(p) = &j.path {
                    let rgb: Vec<f32> = f.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
                    write_pfm(p, w, h, 3, &rgb)?;
                }
            }
            Source::Kernel | Source::Motion => {
                let f = floats(&j.data);
                let channels: Vec<Value> = (0..4)
                    .map(|c| stats(&f.chunks_exact(4).map(|p| p[c]).filter(|x| x.is_finite()).collect::<Vec<_>>()))
                    .collect();
                out["channels"] = json!(channels);
                if j.inline {
                    out["values"] = json!(f.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect::<Vec<_>>());
                }
                if let Some(p) = &j.path {
                    let rgb: Vec<f32> = f.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
                    write_pfm(p, w, h, 3, &rgb)?;
                }
            }
            Source::Depth => {
                let f: Vec<f32> = floats(&j.data).chunks_exact(4).map(|c| c[0]).collect();
                let hits: Vec<f32> = f.iter().copied().filter(|d| *d < 1e8).collect();
                out["depth_m"] = stats(&hits);
                out["sky_fraction"] = json!(1.0 - hits.len() as f64 / f.len().max(1) as f64);
                if j.inline {
                    out["depth"] = json!(f);
                }
                if let Some(p) = &j.path {
                    write_pfm(p, w, h, 1, &f)?;
                }
            }
        }
        Ok(())
    })();
    if let Some(p) = &j.path {
        out["path"] = json!(p.display().to_string());
    }
    if let Err(e) = res {
        out["error"] = json!(e.to_string());
    }
    out
}

fn stats(v: &[f32]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    let min = v.iter().copied().fold(f32::INFINITY, f32::min);
    let max = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mean = v.iter().map(|x| *x as f64).sum::<f64>() / v.len() as f64;
    let log_avg = (v.iter().map(|x| (x.max(1e-9) as f64).ln()).sum::<f64>() / v.len() as f64).exp();
    json!({"min": min, "mean": mean, "max": max, "log_avg": log_avg})
}

pub fn write_png(p: &PathBuf, w: u32, h: u32, ct: png::ColorType, data: &[u8]) -> anyhow::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let f = std::io::BufWriter::new(std::fs::File::create(p)?);
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(ct);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    e.write_header()?.write_image_data(data)?;
    Ok(())
}

fn write_pfm(p: &PathBuf, w: u32, h: u32, channels: usize, data: &[f32]) -> anyhow::Result<()> {
    use std::io::Write;
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(p)?);
    write!(f, "{}\n{} {}\n-1.0\n", if channels == 3 { "PF" } else { "Pf" }, w, h)?;
    let row = w as usize * channels;
    for y in (0..h as usize).rev() {
        for v in &data[y * row..(y + 1) * row] {
            f.write_all(&v.to_le_bytes())?;
        }
    }
    Ok(())
}

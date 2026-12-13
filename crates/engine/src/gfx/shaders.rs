//! Runtime GLSL compilation and hot reload (P8, S14 "Shader and material hot reload").
//!
//! A watcher thread polls the shader directory. On any change it recompiles every pipeline on that
//! thread (compilation never stalls the frame loop) and sends the SPIR-V to the game, which swaps
//! pipelines at the next frame boundary. A failed compile keeps the old pipeline and reports the error.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender, unbounded};

/// The compute pipelines the renderer builds. Each is one GLSL file in the shader directory.
pub const PIPELINES: &[&str] = &[
    "sky_transmittance",
    "sky_multiscatter",
    "sky_view",
    "render",
    "accumulate",
    "adapt",
    "post",
    "capture",
    "probe",
    "hud",
];

/// T3 measurement kernels live in this subdirectory; `probes/<name>.comp` becomes pipeline `kernel:<name>`.
pub const KERNEL_DIR: &str = "probes";

/// Every pipeline to build: (pipeline name, source path relative to the shader directory, without `.comp`).
pub fn sources(dir: &Path) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = PIPELINES.iter().map(|n| (n.to_string(), n.to_string())).collect();
    let mut kernels: Vec<String> = std::fs::read_dir(dir.join(KERNEL_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_suffix(".comp").map(str::to_string)
        })
        .collect();
    kernels.sort();
    v.extend(kernels.into_iter().map(|k| (format!("kernel:{k}"), format!("{KERNEL_DIR}/{k}"))));
    v
}

pub fn is_kernel(name: &str) -> bool {
    name.starts_with("kernel:")
}

pub struct Compiled {
    pub name: String,
    pub spirv: Vec<u32>,
    pub hash: u64,
    /// Built on the watcher thread so pipeline creation never stalls a frame.
    pub pipeline: Option<ash::vk::Pipeline>,
}

/// Builds a pipeline from SPIR-V. Runs on the watcher thread.
pub type Factory = Box<dyn Fn(&[u32]) -> Result<ash::vk::Pipeline> + Send>;

pub struct ReloadResult {
    /// When the watcher saw the change (or the reload was requested).
    pub detected: Instant,
    pub compiled: Vec<Compiled>,
    pub errors: Vec<(String, String)>,
    pub compile_ms: f64,
}

pub fn compile(dir: &Path, name: &str) -> Result<Vec<u32>> {
    let compiler = shaderc::Compiler::new().map_err(|e| anyhow!("shaderc: {e}"))?;
    let path = dir.join(format!("{name}.comp"));
    let src = std::fs::read_to_string(&path).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    let mut opts = shaderc::CompileOptions::new().map_err(|e| anyhow!("shaderc: {e}"))?;
    opts.set_target_env(shaderc::TargetEnv::Vulkan, shaderc::EnvVersion::Vulkan1_3 as u32);
    opts.set_target_spirv(shaderc::SpirvVersion::V1_6);
    opts.set_optimization_level(shaderc::OptimizationLevel::Performance);
    opts.set_generate_debug_info();
    let inc_dir = dir.to_path_buf();
    opts.set_include_callback(move |requested, _ty, _from, _depth| {
        let p = inc_dir.join(requested);
        std::fs::read_to_string(&p)
            .map(|content| shaderc::ResolvedInclude { resolved_name: p.display().to_string(), content })
            .map_err(|e| format!("{}: {e}", p.display()))
    });
    let art = compiler
        .compile_into_spirv(&src, shaderc::ShaderKind::Compute, &format!("{name}.comp"), "main", Some(&opts))
        .map_err(|e| anyhow!("{e}"))?;
    Ok(art.as_binary().to_vec())
}

pub fn spirv_hash(words: &[u32]) -> u64 {
    crate::hash::hash_bytes(bytemuck_u32(words))
}

pub fn bytemuck_u32(words: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(words.as_ptr() as *const u8, words.len() * 4) }
}

pub fn compile_all(dir: &Path, detected: Instant, factory: Option<&Factory>) -> ReloadResult {
    let t = Instant::now();
    let mut compiled = Vec::new();
    let mut errors = Vec::new();
    for (name, src) in sources(dir) {
        let name = name.as_str();
        match compile(dir, &src) {
            Ok(spirv) => {
                let hash = spirv_hash(&spirv);
                let pipeline = match factory.map(|f| f(&spirv)) {
                    Some(Ok(p)) => Some(p),
                    Some(Err(e)) => {
                        errors.push((name.to_string(), e.to_string()));
                        continue;
                    }
                    None => None,
                };
                compiled.push(Compiled { name: name.into(), spirv, hash, pipeline });
            }
            Err(e) => errors.push((name.to_string(), e.to_string())),
        }
    }
    ReloadResult { detected, compiled, errors, compile_ms: t.elapsed().as_secs_f64() * 1e3 }
}

pub struct ShaderWatcher {
    pub results: Receiver<ReloadResult>,
    pub force: Sender<Instant>,
}

impl ShaderWatcher {
    pub fn start(dir: PathBuf, factory: Factory) -> Self {
        let (tx, results) = unbounded();
        let (force, force_rx) = unbounded::<Instant>();
        std::thread::Builder::new()
            .name("shader-watch".into())
            .spawn(move || {
                let mut stamps = scan(&dir);
                loop {
                    let forced = force_rx.recv_timeout(Duration::from_millis(150)).ok();
                    let now = scan(&dir);
                    let changed = now != stamps;
                    stamps = now;
                    if forced.is_some() || changed {
                        let detected = forced.unwrap_or_else(Instant::now);
                        // Editors often write in several steps; let the file settle briefly.
                        if changed {
                            std::thread::sleep(Duration::from_millis(30));
                            stamps = scan(&dir);
                        }
                        if tx.send(compile_all(&dir, detected, Some(&factory))).is_err() {
                            break;
                        }
                    }
                }
            })
            .expect("spawning shader watcher");
        Self { results, force }
    }
}

fn scan(dir: &Path) -> HashMap<PathBuf, (SystemTime, u64)> {
    let mut m = HashMap::new();
    for d in [dir.to_path_buf(), dir.join(KERNEL_DIR)] {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if let Ok(md) = e.metadata()
                && md.is_file()
            {
                m.insert(e.path(), (md.modified().unwrap_or(SystemTime::UNIX_EPOCH), md.len()));
            }
        }
    }
    m
}

//! Minimal S9 renderer for the tooling track: hardware ray-traced primary visibility, sun and
//! lamp shadows and sky light, all in physical units, followed by a placeholder eye adaptation
//! (S10 stand-in) and display mapping. Every pass is a compute shader so it can be hot reloaded,
//! and every intermediate buffer (radiance, depth, normals) can be captured over the live link.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use ash::vk;
use glam::{DVec3, Mat3, Vec3};
use gpu_allocator::MemoryLocation;

use super::ctx::{Buffer, Ctx, Image, barrier, image_barrier};
use super::mesh::{self, Mesh, Vertex};
use crate::worldgen::{self, Kind};

pub const FRAMES_IN_FLIGHT: usize = 2;
pub const MAX_INSTANCES: usize = 8192;
/// Cells in the surface-water window the shaders read (engine::WATER_N squared).
const WATER_CELLS: usize = crate::engine::WATER_N * crate::engine::WATER_N;
pub const MAX_LIGHTS: usize = 256;
/// On-screen text grid (shaders/hud.glsl): characters per line and lines.
pub const HUD_COLS: usize = 96;
pub const HUD_ROWS: usize = 32;
pub const MAX_PROBES: usize = 64;
const N_TIMESTAMPS: u32 = 9;
/// Eye state (common.glsl `Eye`): 12 scalars, 20 glare vectors, then the adapted white.
const EYE_BYTES: u64 = 48 + 20 * 16 + 16;
/// The probe buffer starts with a copy of the eye's 12 scalars.
const PROBE_HEAD: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MeshKey {
    Ground,
    Rock(u32),
    Cube,
    /// A shrub variant (plants.rs).
    Shrub(u32),
    Stick,
    /// The far terrain rings around the patch (mesh::far).
    Far,
    /// A near-field ground tile: level, slot (nearfield.rs).
    Tile(u32, u32),
    /// A planet tile by slot (globe.rs, M2).
    Planet(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Final,
    Radiance,
    Depth,
    Normal,
    /// The last kernel's output image.
    Kernel,
    /// The accumulated supersampled reference.
    Reference,
    Motion,
}

impl Source {
    pub fn index(self) -> u32 {
        self as u32
    }
    pub fn bytes_per_pixel(self) -> u64 {
        match self {
            Source::Final => 4,
            Source::Radiance | Source::Depth | Source::Normal | Source::Kernel | Source::Reference | Source::Motion => {
                16
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct DrawInstance {
    pub mesh: MeshKey,
    pub material: u32,
    pub pos: DVec3,
    pub yaw: f64,
    pub scale: f64,
    /// Lean of the instance about its base (rad), as a direction and angle (plants in wind).
    pub lean: glam::DVec2,
    /// Full orientation of a stone that has moved as a rigid body (G3); replaces yaw.
    pub rot: Option<glam::DQuat>,
    /// Ray mask (0xff: every ray sees it; 0x01 and 0x02: the finer and coarser tile of a detail
    /// cross-fade, see common.glsl g_mask).
    pub mask: u8,
    /// Extra instance flags for a fading tile (bit 2 and up, see common.glsl tile_fade).
    pub fade: u32,
}

pub struct DrawLight {
    pub pos: DVec3,
    /// Luminous intensity in candela, per linear RGB channel.
    pub intensity: [f32; 3],
    pub radius: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameUniforms {
    pub cam_right: [f32; 4],
    pub cam_up: [f32; 4],
    pub cam_fwd: [f32; 4],
    pub res: [f32; 4],
    /// w: illuminance above the atmosphere (lux).
    pub sun_dir: [f32; 4],
    /// rgb luminance-normalised, w angular radius (rad).
    pub sun_color: [f32; 4],
    pub moon_dir: [f32; 4],
    pub moon_color: [f32; 4],
    pub ints: [u32; 4],
    pub eye: [f32; 4],
    pub view: [f32; 4],
    /// Previous frame's camera basis and the camera's movement since then (for motion vectors).
    pub prev_right: [f32; 4],
    pub prev_up: [f32; 4],
    pub prev_fwd: [f32; 4],
    pub cam_delta: [f32; 4],
    /// xy: sub-pixel jitter, z: reference sample index, w: 1 while accumulating the reference.
    pub reference: [f32; 4],
    /// Camera altitude (km), airglow zenith luminance (cd/m²), moon geometric albedo.
    pub atmo: [f32; 4],
    /// Rows of the local-to-celestial rotation.
    pub star_x: [f32; 4],
    pub star_y: [f32; 4],
    pub star_z: [f32; 4],
    /// x: horizontal starlight above the air (lux), y: pixel angle (rad), z: brightest star (lux).
    pub stars_info: [f32; 4],
    /// Cone and rod pigment regeneration time constants (s), display white (cd/m²), photons per
    /// scotopic troland per pixel.
    pub eye2: [f32; 4],
    /// Rod tint strength, glare on, low-light noise on.
    pub eye3: [f32; 4],
    pub cam_world: [f32; 4],
    /// Wind toward (x, z), near-ground sand concentration (kg/m³), time (s).
    pub wind: [f32; 4],
    /// Grain speed (m/s), saltation scale height (m).
    pub sand: [f32; 4],
    /// W5 front: s at the site (km, 1e4 none), unit vector toward it (x, z), hand-set cover.
    pub cloud: [f32; 4],
    /// Deck drift (x, z km), rain at the site (mm/h), 0.
    pub cloud2: [f32; 4],
    /// M2 planet view: x 1 when on, y the longest ray (m), z ray offset per metre of distance.
    pub planet: [f32; 4],
}

/// The dev measurements to take on a frame: captures, a light probe, a kernel, and whether to keep
/// this frame's radiance as next frame's history (only while a kernel needs it).
#[derive(Default)]
pub struct Measure {
    pub captures: Vec<CaptureJob>,
    pub probe: Option<ProbeJob>,
    pub kernel: Option<KernelJob>,
    pub copy_history: bool,
}

/// A measurement kernel to run on this frame's buffers (T3).
#[derive(Clone, Copy, Debug)]
pub struct KernelJob {
    pub id: u64,
    pub pipeline: vk::Pipeline,
    pub params: [f32; 8],
}

pub struct KernelResult {
    pub id: u64,
    pub frame: u64,
    pub bins: Vec<u32>,
    /// Sum over every workgroup of its two partial vectors.
    pub partial: [f64; 8],
}

pub const KERNEL_BINS: usize = 4096;
/// Histogram, then two vec4 partials per 8x8 workgroup, up to 3840x2160.
const KOUT_SIZE: u64 = (KERNEL_BINS as u64) * 4 + (3840 / 8) * (2160 / 8) * 32;

#[derive(Clone, Debug)]
pub struct CaptureJob {
    pub id: u64,
    pub source: Source,
    /// Region of the full image: x, y, width, height.
    pub region: [u32; 4],
    /// Output size.
    pub out: [u32; 2],
}

pub struct CaptureResult {
    pub id: u64,
    pub frame: u64,
    pub job: CaptureJob,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ProbeJob {
    pub id: u64,
    /// Camera-relative points and normals.
    pub points: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

pub struct ProbeResult {
    pub id: u64,
    pub frame: u64,
    /// Per point: illuminance (lux) from sun, sky, lamps, and total.
    pub values: Vec<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GpuTimes {
    pub tlas_ms: f64,
    pub render_ms: f64,
    /// Parts of render_ms: the sky LUTs, the traced frame, temporal accumulation and publish.
    pub sky_ms: f64,
    pub trace_ms: f64,
    pub accumulate_ms: f64,
    pub post_ms: f64,
    pub capture_ms: f64,
    pub total_ms: f64,
}

pub struct FrameDone {
    pub frame: u64,
    pub gpu: GpuTimes,
    pub captures: Vec<CaptureResult>,
    pub probes: Vec<ProbeResult>,
    pub kernel: Option<KernelResult>,
    /// The eye stage's state (the first 48 bytes of the Eye buffer in common.glsl).
    pub eye: [f32; 12],
}

struct Pending {
    frame: u64,
    captures: Vec<(CaptureJob, u64)>,
    probe: Option<ProbeJob>,
    kernel: Option<u64>,
}

struct Slot {
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    ubo: Buffer,
    instances: Buffer,
    lights: Buffer,
    tlas_instances: Buffer,
    tlas_buf: Buffer,
    tlas: vk::AccelerationStructureKHR,
    scratch: Buffer,
    capture: Buffer,
    probe: Buffer,
    kout: Buffer,
    hud: Buffer,
    /// Surface water for the shaders (G2): header and (depth, wetness) per cell.
    water: Buffer,
    water_seen: u64,
    set: vk::DescriptorSet,
    queries: vk::QueryPool,
    pending: Option<Pending>,
}

/// Storage for the planet's tiles (globe.rs): every slot has room for one tile's vertices and one
/// bottom-level structure, rebuilt in place inside the frame's own commands when its tile changes.
/// A tile's mesh is one of globe::STEPS kinds; structures are made as tiles of a kind first need
/// them and passed on between slots after.
struct PlanetPool {
    /// First vertex of slot 0.
    v0: u32,
    /// The index block, triangle count and structure size of each kind of mesh.
    i0: [u32; 4],
    ntri: [u32; 4],
    blas_size: [u64; 4],
    /// The kind of mesh in each slot, and structures of each kind no slot is using.
    kind: Vec<u8>,
    spare: [Vec<Blas>; 4],
    made: [usize; 4],
    scratch_each: u64,
    scratch: Buffer,
    /// Slots whose vertices were written and whose structure is still to be built.
    pending: Vec<u32>,
}

/// Bottom-level builds one frame's commands can hold (the scratch buffer's size).
pub const PLANET_BUILDS: usize = 16;

struct Blas {
    buf: Buffer,
    accel: vk::AccelerationStructureKHR,
    address: u64,
    vtx_off: u32,
    idx_off: u32,
}

pub struct SwapTarget {
    pub swapchain: vk::SwapchainKHR,
    pub images: Vec<vk::Image>,
    pub done: Vec<vk::Semaphore>,
    pub extent: vk::Extent2D,
}

pub struct Targets {
    radiance: Image,
    depth: Image,
    normal: Image,
    ldr: Image,
    history: Image,
    motion: Image,
    reference: Image,
    kimg: Image,
    accum: [Image; 2],
    geo: [Image; 2],
}

impl Targets {
    fn all(&mut self) -> [&mut Image; 12] {
        let [a0, a1] = &mut self.accum;
        let [g0, g1] = &mut self.geo;
        [
            &mut self.radiance,
            &mut self.depth,
            &mut self.normal,
            &mut self.ldr,
            &mut self.history,
            &mut self.motion,
            &mut self.reference,
            &mut self.kimg,
            a0,
            a1,
            g0,
            g1,
        ]
    }
}

pub struct Renderer {
    pub ctx: Ctx,
    set_layout: vk::DescriptorSetLayout,
    pub layout: vk::PipelineLayout,
    pool: vk::DescriptorPool,
    pub pipelines: HashMap<String, vk::Pipeline>,
    retired: Vec<(u64, vk::Pipeline)>,
    /// HUD text for the post pass: [cols, rows, scale, on] then the characters, four to a word.
    hud_data: Vec<u32>,
    /// Surface water grid as the shaders see it, and a counter bumped when it changes.
    water_cells: Vec<[f32; 4]>,
    water_ver: u64,
    water_head: [f32; 8],
    vertices: Buffer,
    indices: Buffer,
    materials: Buffer,
    eye: Buffer,
    /// Atmosphere LUTs: transmittance, multiple scattering, sky view, sky irradiance (shaders/sky.glsl).
    luts: [Image; 4],
    planet: Option<PlanetPool>,
    stars: Buffer,
    star_cells: Buffer,
    pub star_stats: StarStats,
    blas: HashMap<MeshKey, Blas>,
    /// Near-field tile storage: first vertex of slot 0, the shared index block, triangles per tile.
    tiles: Vec<(u32, u32, u32)>,
    /// The coarse ground mesh's (vertex offset, index offset, vertices, triangles), for lowering it
    /// under dug ground.
    ground_geo: (u32, u32, u32, u32),
    slots: Vec<Slot>,
    targets: Option<Targets>,
    pub swap: Option<SwapTarget>,
    pub extent: vk::Extent2D,
    frame: u64,
    pub vsync: bool,
}

impl Renderer {
    pub fn new(ctx: Ctx, seed: u64, extent: vk::Extent2D, vsync: bool, planet: bool) -> Result<Self> {
        let d = &ctx.device;
        let stage = vk::ShaderStageFlags::COMPUTE;
        let bn = |i: u32, t: vk::DescriptorType, n: u32| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(i)
                .descriptor_type(t)
                .descriptor_count(n)
                .stage_flags(stage)
        };
        let b = |i: u32, t: vk::DescriptorType| bn(i, t, 1);
        use vk::DescriptorType as T;
        let bindings = [
            b(0, T::ACCELERATION_STRUCTURE_KHR),
            b(1, T::STORAGE_IMAGE),
            b(2, T::STORAGE_IMAGE),
            b(3, T::STORAGE_IMAGE),
            b(4, T::STORAGE_IMAGE),
            b(5, T::STORAGE_BUFFER),
            b(6, T::STORAGE_BUFFER),
            b(7, T::STORAGE_BUFFER),
            b(8, T::STORAGE_BUFFER),
            b(9, T::UNIFORM_BUFFER),
            b(10, T::STORAGE_BUFFER),
            b(11, T::STORAGE_BUFFER),
            b(12, T::STORAGE_BUFFER),
            b(13, T::STORAGE_BUFFER),
            b(14, T::STORAGE_BUFFER),
            b(15, T::STORAGE_IMAGE),
            b(16, T::STORAGE_IMAGE),
            b(17, T::STORAGE_IMAGE),
            b(18, T::STORAGE_IMAGE),
            b(19, T::STORAGE_IMAGE),
            b(20, T::STORAGE_IMAGE),
            b(21, T::STORAGE_IMAGE),
            b(22, T::STORAGE_BUFFER),
            b(23, T::STORAGE_BUFFER),
            bn(24, T::STORAGE_IMAGE, 2),
            bn(25, T::STORAGE_IMAGE, 2),
            b(26, T::STORAGE_BUFFER),
            b(27, T::STORAGE_BUFFER),
            b(28, T::STORAGE_IMAGE),
        ];
        let set_layout = unsafe {
            d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)?
        };
        let pcr = [vk::PushConstantRange::default().stage_flags(stage).offset(0).size(32)];
        let sls = [set_layout];
        let layout = unsafe {
            d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&sls).push_constant_ranges(&pcr),
                None,
            )?
        };
        let n = FRAMES_IN_FLIGHT as u32;
        let sizes = [
            vk::DescriptorPoolSize { ty: T::ACCELERATION_STRUCTURE_KHR, descriptor_count: n },
            vk::DescriptorPoolSize { ty: T::STORAGE_IMAGE, descriptor_count: 16 * n },
            vk::DescriptorPoolSize { ty: T::STORAGE_BUFFER, descriptor_count: 16 * n },
            vk::DescriptorPoolSize { ty: T::UNIFORM_BUFFER, descriptor_count: n },
        ];
        let pool = unsafe {
            d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(n).pool_sizes(&sizes), None)?
        };

        // Geometry: all meshes in one vertex and one index buffer.
        let mut meshes: Vec<(MeshKey, Mesh)> = vec![(MeshKey::Ground, mesh::ground(seed))];
        for v in 0..worldgen::ROCK_VARIANTS {
            meshes.push((MeshKey::Rock(v), mesh::rock(seed, v)));
        }
        meshes.push((MeshKey::Cube, mesh::cube()));
        for v in 0..super::plants::SHRUB_VARIANTS {
            meshes.push((MeshKey::Shrub(v), super::plants::shrub(seed, v)));
        }
        meshes.push((MeshKey::Stick, mesh::stick()));
        meshes.push((MeshKey::Far, mesh::far(seed)));
        // Room for the near-field tiles after the fixed meshes; the tiles of a level share one
        // index pattern.
        let levels = crate::nearfield::LEVELS;
        let tile_idx: Vec<Vec<u32>> = levels.iter().map(|l| crate::nearfield::tile_indices(l.n)).collect();
        // The planet's tiles (M2) come last, and only when the planet is drawn.
        let planet_idx: [Vec<u32>; 4] =
            crate::globe::STEPS.map(|step| if planet { crate::globe::indices(step) } else { Vec::new() });
        let planet_verts = if planet { crate::globe::SLOTS * crate::globe::VERTS } else { 0 };
        let nv: usize = meshes.iter().map(|m| m.1.vertices.len()).sum::<usize>()
            + levels.iter().map(|l| l.slots * l.verts()).sum::<usize>()
            + planet_verts;
        let ni: usize = meshes.iter().map(|m| m.1.indices.len()).sum::<usize>()
            + tile_idx.iter().map(|t| t.len()).sum::<usize>()
            + planet_idx.iter().map(|t| t.len()).sum::<usize>();
        let geo_usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR;
        let mut vertices =
            ctx.create_buffer((nv * size_of::<Vertex>()) as u64, geo_usage, MemoryLocation::CpuToGpu, "vertices")?;
        let mut indices = ctx.create_buffer((ni * 4) as u64, geo_usage, MemoryLocation::CpuToGpu, "indices")?;
        let mut offs = Vec::new();
        let (mut vo, mut io) = (0usize, 0usize);
        for (k, m) in &meshes {
            vertices.write(vo * size_of::<Vertex>(), &m.vertices);
            indices.write(io * 4, &m.indices);
            offs.push((*k, vo as u32, io as u32, m.vertices.len() as u32, m.indices.len() as u32 / 3));
            vo += m.vertices.len();
            io += m.indices.len();
        }
        let ground_geo =
            offs.iter().find(|o| o.0 == MeshKey::Ground).map(|o| (o.1, o.2, o.3, o.4)).expect("ground mesh");
        let mut tiles = Vec::new();
        for (l, idx) in levels.iter().zip(&tile_idx) {
            indices.write(io * 4, idx);
            tiles.push((vo as u32, io as u32, idx.len() as u32 / 3));
            vo += l.slots * l.verts();
            io += idx.len();
        }
        let mut planet_geo = (vo as u32, [0u32; 4], [0u32; 4]);
        for (k, idx) in planet_idx.iter().enumerate() {
            indices.write(io * 4, idx);
            planet_geo.1[k] = io as u32;
            planet_geo.2[k] = idx.len() as u32 / 3;
            io += idx.len();
        }

        let mut materials = ctx.create_buffer(
            (worldgen::MATERIALS.len() * 16) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryLocation::CpuToGpu,
            "materials",
        )?;
        let mats: Vec<[f32; 4]> = worldgen::MATERIALS.iter().map(|m| [m.1[0], m.1[1], m.1[2], m.2]).collect();
        materials.write(0, &mats);
        let mut eye = ctx.create_buffer(
            EYE_BYTES,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::CpuToGpu,
            "eye",
        )?;
        // Deterministic starting state for adaptation: a daylight-adapted eye.
        // (The first frame settles it to the view anyway.)
        let mut init = [0.0f32; EYE_BYTES as usize / 4];
        init[..11].copy_from_slice(&[1000.0, 1000.0, 2500.0, 2500.0, 0.0, 0.5, 0.5, 2.5, 0.0, 0.0, 0.0]);
        // Adapted white starts at the display's (D65, linear sRGB 1, 1, 1).
        let n = init.len();
        init[n - 4..n - 1].copy_from_slice(&[1.0, 1.0, 1.0]);
        eye.write(0, &init);

        use vk::ImageUsageFlags as U;
        let lut = |w: u32, h: u32, name: &str| {
            ctx.create_image(
                vk::Extent2D { width: w, height: h },
                vk::Format::R32G32B32A32_SFLOAT,
                U::STORAGE | U::TRANSFER_SRC,
                name,
            )
        };
        let luts = [
            lut(256, 64, "sky transmittance")?,
            lut(32, 32, "sky multiscatter")?,
            lut(256, 256, "sky view")?,
            lut(64, 8, "sky irradiance")?,
        ];
        let lut_images: Vec<vk::Image> = luts.iter().map(|i| i.image).collect();
        let dev = ctx.device.clone();
        ctx.one_shot(|cmd| {
            for i in lut_images {
                image_barrier(
                    &dev,
                    cmd,
                    i,
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::GENERAL,
                    (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE),
                    (vk::PipelineStageFlags2::COMPUTE_SHADER, vk::AccessFlags2::SHADER_STORAGE_WRITE),
                );
            }
        })?;
        let (star_data, cell_data, star_stats) = star_tables(seed);
        let mut stars = ctx.create_buffer(
            (star_data.len() * 32) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryLocation::CpuToGpu,
            "stars",
        )?;
        stars.write(0, &star_data);
        let mut star_cells = ctx.create_buffer(
            (cell_data.len() * 4) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryLocation::CpuToGpu,
            "star cells",
        )?;
        star_cells.write(0, &cell_data);

        let mut r = Self {
            ctx,
            set_layout,
            layout,
            pool,
            pipelines: HashMap::new(),
            retired: Vec::new(),
            hud_data: vec![0; 4 + HUD_COLS * HUD_ROWS / 4],
            water_cells: vec![[0.0; 4]; WATER_CELLS],
            water_ver: 1,
            water_head: [0.0; 8],
            vertices,
            indices,
            materials,
            eye,
            luts,
            planet: None,
            stars,
            star_cells,
            star_stats,
            blas: HashMap::new(),
            tiles,
            ground_geo,
            slots: Vec::new(),
            targets: None,
            swap: None,
            extent,
            frame: 0,
            vsync,
        };
        for (k, vo, io, nvtx, ntri) in offs {
            let b = r.build_blas(vo, io, nvtx, ntri)?;
            r.blas.insert(k, b);
        }
        if planet {
            let (v0, i0, ntri) = planet_geo;
            let sizes = [0, 1, 2, 3].map(|k| r.blas_sizes(v0, i0[k], crate::globe::VERTS as u32, ntri[k]));
            let scratch_each = align(sizes.iter().map(|s| s.build_scratch_size).max().unwrap(), r.ctx.scratch_align);
            let scratch = r.ctx.create_buffer(
                scratch_each * PLANET_BUILDS as u64 + r.ctx.scratch_align,
                vk::BufferUsageFlags::STORAGE_BUFFER,
                MemoryLocation::GpuOnly,
                "planet blas scratch",
            )?;
            log::info!(
                "planet tiles: {} slots, {:.0} MB of vertices; meshes of {:?} triangles, structures of {:?} kB",
                crate::globe::SLOTS,
                (planet_verts * size_of::<Vertex>()) as f64 / 1e6,
                ntri,
                sizes.map(|s| s.acceleration_structure_size / 1000)
            );
            r.planet = Some(PlanetPool {
                v0,
                i0,
                ntri,
                blas_size: sizes.map(|s| s.acceleration_structure_size),
                kind: vec![0; crate::globe::SLOTS],
                spare: Default::default(),
                made: [0; 4],
                scratch_each,
                scratch,
                pending: Vec::new(),
            });
        }
        for _ in 0..FRAMES_IN_FLIGHT {
            let s = r.create_slot()?;
            r.slots.push(s);
        }
        r.resize(extent)?;
        Ok(r)
    }

    /// Triangle geometry over a range of the shared vertex and index buffers.
    fn triangles(&self, vtx_off: u32, idx_off: u32, nvtx: u32) -> vk::AccelerationStructureGeometryKHR<'static> {
        let tri = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
            .vertex_format(vk::Format::R32G32B32_SFLOAT)
            .vertex_data(vk::DeviceOrHostAddressConstKHR {
                device_address: self.vertices.address + vtx_off as u64 * size_of::<Vertex>() as u64,
            })
            .vertex_stride(size_of::<Vertex>() as u64)
            .max_vertex(nvtx - 1)
            .index_type(vk::IndexType::UINT32)
            .index_data(vk::DeviceOrHostAddressConstKHR { device_address: self.indices.address + idx_off as u64 * 4 });
        vk::AccelerationStructureGeometryKHR::default()
            .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
            .geometry(vk::AccelerationStructureGeometryDataKHR { triangles: tri })
            .flags(vk::GeometryFlagsKHR::OPAQUE)
    }

    fn blas_sizes(
        &self,
        vtx_off: u32,
        idx_off: u32,
        nvtx: u32,
        ntri: u32,
    ) -> vk::AccelerationStructureBuildSizesInfoKHR<'static> {
        let geom = [self.triangles(vtx_off, idx_off, nvtx)];
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_BUILD)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geom);
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        unsafe {
            self.ctx.accel.get_acceleration_structure_build_sizes(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &info,
                &[ntri],
                &mut sizes,
            )
        };
        sizes
    }

    /// Put a planet tile's vertices in a slot (M2), with a mesh of the given kind (globe::STEPS).
    /// Its structure is built with the next frame's commands, or at once by `planet_build_now`.
    /// The caller keeps a slot out of the drawn set for two frames before reusing it, so no frame
    /// in flight still reads it or the structure it had (globe.rs).
    pub fn planet_write(&mut self, slot: u32, kind: u8, verts: &[Vertex]) -> Result<()> {
        let Some(p) = &mut self.planet else { bail!("the renderer was made without the planet") };
        debug_assert_eq!(verts.len(), crate::globe::VERTS);
        let vo = p.v0 as usize + slot as usize * crate::globe::VERTS;
        self.vertices.write(vo * size_of::<Vertex>(), verts);
        self.planet_remesh(slot, kind)
    }

    /// Give a planet tile already in a slot a mesh of another kind (globe::STEPS): its structure
    /// is rebuilt over the same vertices with the next frame's commands. Frames run on the GPU in
    /// order (each starts after the last one's work), so the frame still drawing the old
    /// structure is done with it before it is rebuilt or passed to another slot.
    pub fn planet_remesh(&mut self, slot: u32, kind: u8) -> Result<()> {
        let Some(p) = &mut self.planet else { bail!("the renderer was made without the planet") };
        let vo = p.v0 as usize + slot as usize * crate::globe::VERTS;
        // One build per structure per batch: two builds into one structure in one call are not
        // allowed (VUID 03698) and corrupt it.
        if !p.pending.contains(&slot) {
            p.pending.push(slot);
        }
        let key = MeshKey::Planet(slot);
        let k = kind as usize;
        let old = p.kind[slot as usize] as usize;
        p.kind[slot as usize] = kind;
        if old != k
            && let Some(b) = self.blas.remove(&key)
        {
            p.spare[old].push(b);
        }
        if !self.blas.contains_key(&key) {
            let (size, i0) = (p.blas_size[k], p.i0[k]);
            let b = match p.spare[k].pop() {
                Some(b) => Blas { vtx_off: vo as u32, idx_off: i0, ..b },
                None => {
                    p.made[k] += 1;
                    let buf = self.ctx.create_buffer(
                        size,
                        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
                        MemoryLocation::GpuOnly,
                        "planet blas",
                    )?;
                    let accel = unsafe {
                        self.ctx.accel.create_acceleration_structure(
                            &vk::AccelerationStructureCreateInfoKHR::default()
                                .buffer(buf.buffer)
                                .size(size)
                                .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL),
                            None,
                        )?
                    };
                    let address = unsafe {
                        self.ctx.accel.get_acceleration_structure_device_address(
                            &vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(accel),
                        )
                    };
                    Blas { buf, accel, address, vtx_off: vo as u32, idx_off: i0 }
                }
            };
            self.blas.insert(key, b);
        }
        Ok(())
    }

    /// Planet structures made so far by kind of mesh, and the memory they take (MB).
    pub fn planet_structures(&self) -> ([usize; 4], f64) {
        self.planet.as_ref().map_or(([0; 4], 0.0), |p| {
            (p.made, p.made.iter().zip(&p.blas_size).map(|(n, s)| *n as f64 * *s as f64).sum::<f64>() / 1e6)
        })
    }

    /// Record the builds of up to PLANET_BUILDS pending planet tiles into `cmd`.
    fn planet_builds(&mut self, cmd: vk::CommandBuffer) -> usize {
        let Some(p) = &mut self.planet else { return 0 };
        let n = p.pending.len().min(PLANET_BUILDS);
        if n == 0 {
            return 0;
        }
        let slots: Vec<u32> = p.pending.drain(..n).collect();
        let (v0, i0, ntri, each) = (p.v0, p.i0, p.ntri, p.scratch_each);
        let base = align(p.scratch.address, self.ctx.scratch_align);
        let kinds: Vec<usize> = slots.iter().map(|&s| p.kind[s as usize] as usize).collect();
        let geoms: Vec<[vk::AccelerationStructureGeometryKHR; 1]> = slots
            .iter()
            .zip(&kinds)
            .map(|(&s, &k)| [self.triangles(v0 + s * crate::globe::VERTS as u32, i0[k], crate::globe::VERTS as u32)])
            .collect();
        let infos: Vec<vk::AccelerationStructureBuildGeometryInfoKHR> = slots
            .iter()
            .zip(&geoms)
            .enumerate()
            .map(|(k, (s, g))| {
                vk::AccelerationStructureBuildGeometryInfoKHR::default()
                    .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
                    .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_BUILD)
                    .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
                    .geometries(g)
                    .dst_acceleration_structure(self.blas[&MeshKey::Planet(*s)].accel)
                    .scratch_data(vk::DeviceOrHostAddressKHR { device_address: base + k as u64 * each })
            })
            .collect();
        let ranges: Vec<[vk::AccelerationStructureBuildRangeInfoKHR; 1]> = kinds
            .iter()
            .map(|&k| [vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(ntri[k])])
            .collect();
        let range_refs: Vec<&[vk::AccelerationStructureBuildRangeInfoKHR]> = ranges.iter().map(|r| &r[..]).collect();
        unsafe { self.ctx.accel.cmd_build_acceleration_structures(cmd, &infos, &range_refs) };
        n
    }

    /// Planet tiles written and not yet built.
    pub fn planet_pending(&self) -> usize {
        self.planet.as_ref().map_or(0, |p| p.pending.len())
    }

    /// Build every pending planet tile now, waiting for the GPU (a view that jumped: one long frame).
    pub fn planet_build_now(&mut self) -> Result<()> {
        if self.planet_pending() == 0 {
            return Ok(());
        }
        unsafe { self.ctx.device.device_wait_idle()? };
        while self.planet_pending() > 0 {
            let pool = self.ctx.cmd_pool;
            let d = self.ctx.device.clone();
            let cmd = unsafe {
                d.allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1),
                )?[0]
            };
            unsafe {
                d.begin_command_buffer(
                    cmd,
                    &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )?;
            }
            self.planet_builds(cmd);
            unsafe {
                d.end_command_buffer(cmd)?;
                let cmds = [cmd];
                d.queue_submit(self.ctx.queue, &[vk::SubmitInfo::default().command_buffers(&cmds)], vk::Fence::null())?;
                d.queue_wait_idle(self.ctx.queue)?;
                d.free_command_buffers(pool, &cmds);
            }
        }
        Ok(())
    }

    /// Replace a material's albedo (keeps its roughness).
    pub fn set_albedo(&mut self, id: u32, rgb: [f32; 3]) {
        let m = worldgen::MATERIALS[id as usize];
        self.materials.write(id as usize * 16, &[[rgb[0], rgb[1], rgb[2], m.2]]);
    }

    /// Surface water cells row by row (G2): water level (m, or -1e6 where dry); wetness 0-1 and
    /// silt concentration as two halves; flow velocity east and north (m/s) as two halves; spare.
    /// Copied to each frame slot once.
    pub fn set_water_cells(&mut self, cells: impl Iterator<Item = [f32; 4]>) {
        for (d, c) in self.water_cells.iter_mut().zip(cells) {
            *d = c;
        }
        self.water_ver += 1;
    }

    /// Where the water grid lies this frame: its south-west corner relative to the camera (x, z),
    /// cell size and cells per side; then the rain rate (mm/h), the time (s) for ripples and the
    /// camera's height.
    pub fn set_water_head(&mut self, head: [f32; 8]) {
        self.water_head = head;
    }

    /// Set the heights of coarse ground vertices, (index in the mesh, height), and rebuild its BLAS:
    /// dug ground lowers the coarse surface so it never lids a hole (G1). Waits for the GPU.
    pub fn set_ground_heights(&mut self, heights: &[(u32, f32)]) -> Result<()> {
        if heights.is_empty() {
            return Ok(());
        }
        unsafe { self.ctx.device.device_wait_idle()? };
        let (vo, io, nv, nt) = self.ground_geo;
        for &(i, y) in heights {
            self.vertices.write((vo + i) as usize * size_of::<Vertex>() + 4, &[y]);
        }
        let b = self.build_blas(vo, io, nv, nt)?;
        if let Some(mut old) = self.blas.insert(MeshKey::Ground, b) {
            unsafe { self.ctx.accel.destroy_acceleration_structure(old.accel, None) };
            self.ctx.destroy_buffer(&mut old.buf);
        }
        Ok(())
    }

    /// Put a near-field tile's vertices in its slot and build its BLAS. Waits for the GPU, since
    /// frames in flight may still read the slot's old tile.
    /// Upload this frame's new near-field tiles, (level, slot, vertices), and build their BLAS
    /// together: one wait for the GPU and one submission for the lot. One wait and one submit per
    /// tile cost over 100 ms when hundreds of small far tiles arrived at once.
    pub fn upload_tiles(&mut self, tiles: &[(usize, usize, Vec<Vertex>)]) -> Result<()> {
        if tiles.is_empty() {
            return Ok(());
        }
        unsafe { self.ctx.device.device_wait_idle()? };
        let mut jobs = Vec::with_capacity(tiles.len());
        for (level, slot, verts) in tiles {
            let (v0, i0, ntri) = self.tiles[*level];
            let vo = v0 + (slot * crate::nearfield::LEVELS[*level].verts()) as u32;
            self.vertices.write(vo as usize * size_of::<Vertex>(), verts);
            let key = MeshKey::Tile(*level as u32, *slot as u32);
            if let Some(mut old) = self.blas.remove(&key) {
                unsafe { self.ctx.accel.destroy_acceleration_structure(old.accel, None) };
                self.ctx.destroy_buffer(&mut old.buf);
            }
            jobs.push((key, vo, i0, verts.len() as u32, ntri));
        }
        let geo: Vec<(u32, u32, u32, u32)> = jobs.iter().map(|j| (j.1, j.2, j.3, j.4)).collect();
        let built = self.build_blases(&geo)?;
        for (j, b) in jobs.into_iter().zip(built) {
            self.blas.insert(j.0, b);
        }
        Ok(())
    }

    /// Write rectangles of vertices into drawn tiles (level, slot, [i0, i1, j0, j1], rows), then
    /// rebuild each touched tile's structure once.
    pub fn patch_tiles(&mut self, patches: &[(usize, usize, [usize; 4], Vec<Vertex>)]) -> Result<()> {
        if patches.is_empty() {
            return Ok(());
        }
        unsafe { self.ctx.device.device_wait_idle()? };
        let mut touched = std::collections::BTreeSet::new();
        for (level, slot, r, verts) in patches {
            let lv = crate::nearfield::LEVELS[*level];
            let (v0, _, _) = self.tiles[*level];
            let vo = v0 as usize + slot * lv.verts();
            let w = r[1] - r[0] + 1;
            for (row, j) in (r[2]..=r[3]).enumerate() {
                let at = vo + j * (lv.n + 1) + r[0];
                self.vertices.write(at * size_of::<Vertex>(), &verts[row * w..(row + 1) * w]);
            }
            touched.insert((*level, *slot));
        }
        let mut jobs = Vec::with_capacity(touched.len());
        for (level, slot) in touched {
            let (v0, i0, ntri) = self.tiles[level];
            let lv = crate::nearfield::LEVELS[level];
            let vo = v0 + (slot * lv.verts()) as u32;
            let key = MeshKey::Tile(level as u32, slot as u32);
            if let Some(mut old) = self.blas.remove(&key) {
                unsafe { self.ctx.accel.destroy_acceleration_structure(old.accel, None) };
                self.ctx.destroy_buffer(&mut old.buf);
            }
            jobs.push((key, vo, i0, lv.verts() as u32, ntri));
        }
        let geo: Vec<(u32, u32, u32, u32)> = jobs.iter().map(|j| (j.1, j.2, j.3, j.4)).collect();
        let built = self.build_blases(&geo)?;
        for (j, b) in jobs.into_iter().zip(built) {
            self.blas.insert(j.0, b);
        }
        Ok(())
    }

    fn build_blas(&self, vtx_off: u32, idx_off: u32, nvtx: u32, ntri: u32) -> Result<Blas> {
        Ok(self.build_blases(&[(vtx_off, idx_off, nvtx, ntri)])?.remove(0))
    }

    /// Build bottom-level structures for (vertex offset, index offset, vertices, triangles), all in
    /// one submission, each with its own slice of one scratch buffer.
    fn build_blases(&self, geo: &[(u32, u32, u32, u32)]) -> Result<Vec<Blas>> {
        let ctx = &self.ctx;
        let geoms: Vec<[vk::AccelerationStructureGeometryKHR; 1]> = geo
            .iter()
            .map(|&(vtx_off, idx_off, nvtx, _)| {
                let tri = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                    .vertex_format(vk::Format::R32G32B32_SFLOAT)
                    .vertex_data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.vertices.address + vtx_off as u64 * size_of::<Vertex>() as u64,
                    })
                    .vertex_stride(size_of::<Vertex>() as u64)
                    .max_vertex(nvtx - 1)
                    .index_type(vk::IndexType::UINT32)
                    .index_data(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.indices.address + idx_off as u64 * 4,
                    });
                [vk::AccelerationStructureGeometryKHR::default()
                    .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                    .geometry(vk::AccelerationStructureGeometryDataKHR { triangles: tri })
                    .flags(vk::GeometryFlagsKHR::OPAQUE)]
            })
            .collect();
        let mut infos = Vec::with_capacity(geo.len());
        let mut out = Vec::with_capacity(geo.len());
        let mut scratch_offsets = Vec::with_capacity(geo.len());
        let mut scratch_total = 0u64;
        for (g, &(vtx_off, idx_off, _, ntri)) in geoms.iter().zip(geo) {
            let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
                .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
                .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
                .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
                .geometries(g);
            let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
            unsafe {
                ctx.accel.get_acceleration_structure_build_sizes(
                    vk::AccelerationStructureBuildTypeKHR::DEVICE,
                    &info,
                    &[ntri],
                    &mut sizes,
                )
            };
            let buf = ctx.create_buffer(
                sizes.acceleration_structure_size,
                vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
                MemoryLocation::GpuOnly,
                "blas",
            )?;
            let accel = unsafe {
                ctx.accel.create_acceleration_structure(
                    &vk::AccelerationStructureCreateInfoKHR::default()
                        .buffer(buf.buffer)
                        .size(sizes.acceleration_structure_size)
                        .ty(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL),
                    None,
                )?
            };
            scratch_offsets.push(scratch_total);
            scratch_total = align(scratch_total + sizes.build_scratch_size, ctx.scratch_align);
            infos.push(info.dst_acceleration_structure(accel));
            out.push(Blas { buf, accel, address: 0, vtx_off, idx_off });
        }
        let mut scratch = ctx.create_buffer(
            scratch_total + ctx.scratch_align,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryLocation::GpuOnly,
            "blas scratch",
        )?;
        let base = align(scratch.address, ctx.scratch_align);
        for (info, off) in infos.iter_mut().zip(&scratch_offsets) {
            *info = info.scratch_data(vk::DeviceOrHostAddressKHR { device_address: base + off });
        }
        let ranges: Vec<[vk::AccelerationStructureBuildRangeInfoKHR; 1]> = geo
            .iter()
            .map(|&(_, _, _, ntri)| [vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(ntri)])
            .collect();
        let range_refs: Vec<&[vk::AccelerationStructureBuildRangeInfoKHR]> = ranges.iter().map(|r| &r[..]).collect();
        ctx.one_shot(|cmd| unsafe { ctx.accel.cmd_build_acceleration_structures(cmd, &infos, &range_refs) })?;
        ctx.destroy_buffer(&mut scratch);
        for b in &mut out {
            b.address = unsafe {
                ctx.accel.get_acceleration_structure_device_address(
                    &vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(b.accel),
                )
            };
        }
        Ok(out)
    }

    fn tlas_sizes(&self) -> vk::AccelerationStructureBuildSizesInfoKHR<'static> {
        let geom = [Self::tlas_geometry(0)];
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geom);
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        unsafe {
            self.ctx.accel.get_acceleration_structure_build_sizes(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &info,
                &[MAX_INSTANCES as u32],
                &mut sizes,
            )
        };
        sizes
    }

    fn tlas_geometry(address: u64) -> vk::AccelerationStructureGeometryKHR<'static> {
        vk::AccelerationStructureGeometryKHR::default().geometry_type(vk::GeometryTypeKHR::INSTANCES).geometry(
            vk::AccelerationStructureGeometryDataKHR {
                instances: vk::AccelerationStructureGeometryInstancesDataKHR::default()
                    .data(vk::DeviceOrHostAddressConstKHR { device_address: address }),
            },
        )
    }

    fn create_slot(&self) -> Result<Slot> {
        let ctx = &self.ctx;
        let d = &ctx.device;
        let cmd = unsafe {
            d.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default().command_pool(ctx.cmd_pool).command_buffer_count(1),
            )?[0]
        };
        let fence =
            unsafe { d.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None)? };
        let acquired = unsafe { d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)? };
        let ssbo = vk::BufferUsageFlags::STORAGE_BUFFER;
        let ubo = ctx.create_buffer(
            size_of::<FrameUniforms>() as u64,
            vk::BufferUsageFlags::UNIFORM_BUFFER,
            MemoryLocation::CpuToGpu,
            "ubo",
        )?;
        let instances = ctx.create_buffer((MAX_INSTANCES * 16) as u64, ssbo, MemoryLocation::CpuToGpu, "instances")?;
        let lights = ctx.create_buffer((MAX_LIGHTS * 32) as u64, ssbo, MemoryLocation::CpuToGpu, "lights")?;
        let tlas_instances = ctx.create_buffer(
            (MAX_INSTANCES * size_of::<vk::AccelerationStructureInstanceKHR>()) as u64,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
            MemoryLocation::CpuToGpu,
            "tlas instances",
        )?;
        let sizes = self.tlas_sizes();
        let tlas_buf = ctx.create_buffer(
            sizes.acceleration_structure_size,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR,
            MemoryLocation::GpuOnly,
            "tlas",
        )?;
        let tlas = unsafe {
            ctx.accel.create_acceleration_structure(
                &vk::AccelerationStructureCreateInfoKHR::default()
                    .buffer(tlas_buf.buffer)
                    .size(sizes.acceleration_structure_size)
                    .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL),
                None,
            )?
        };
        let scratch = ctx.create_buffer(
            sizes.build_scratch_size + ctx.scratch_align,
            ssbo,
            MemoryLocation::GpuOnly,
            "tlas scratch",
        )?;
        let capture = ctx.create_buffer(1 << 20, ssbo, MemoryLocation::GpuToCpu, "capture")?;
        let probe = ctx.create_buffer(
            (PROBE_HEAD + MAX_PROBES * 48) as u64,
            ssbo | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuToCpu,
            "probe",
        )?;
        let kout = ctx.create_buffer(
            KOUT_SIZE,
            ssbo | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuToCpu,
            "kernel out",
        )?;
        let hud =
            ctx.create_buffer(((4 + HUD_COLS * HUD_ROWS / 4) * 4) as u64, ssbo, MemoryLocation::CpuToGpu, "hud")?;
        let water = ctx.create_buffer((32 + WATER_CELLS * 16) as u64, ssbo, MemoryLocation::CpuToGpu, "water")?;
        let sls = [self.set_layout];
        let set = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.pool).set_layouts(&sls),
            )?[0]
        };
        let queries = unsafe {
            d.create_query_pool(
                &vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(N_TIMESTAMPS),
                None,
            )?
        };
        unsafe { d.reset_query_pool(queries, 0, N_TIMESTAMPS) };
        Ok(Slot {
            cmd,
            fence,
            acquired,
            ubo,
            instances,
            lights,
            tlas_instances,
            tlas_buf,
            tlas,
            scratch,
            capture,
            probe,
            kout,
            hud,
            water,
            water_seen: 0,
            set,
            queries,
            pending: None,
        })
    }

    fn write_set(&self, s: &Slot) {
        let t = self.targets.as_ref().unwrap();
        let img =
            |i: &Image| [vk::DescriptorImageInfo::default().image_view(i.view).image_layout(vk::ImageLayout::GENERAL)];
        let buf = |b: &Buffer| [vk::DescriptorBufferInfo::default().buffer(b.buffer).range(vk::WHOLE_SIZE)];
        let tl = [s.tlas];
        let mut asw = vk::WriteDescriptorSetAccelerationStructureKHR::default().acceleration_structures(&tl);
        let (i1, i2, i3, i4) = (img(&t.radiance), img(&t.depth), img(&t.normal), img(&t.ldr));
        let (b5, b6, b7, b8, b9, b10, b11, b12, b13) = (
            buf(&self.vertices),
            buf(&self.indices),
            buf(&s.instances),
            buf(&self.materials),
            buf(&s.ubo),
            buf(&s.lights),
            buf(&self.eye),
            buf(&s.probe),
            buf(&s.capture),
        );
        let b14 = buf(&s.kout);
        let (i15, i16, i17, i18) = (img(&t.history), img(&t.motion), img(&t.reference), img(&t.kimg));
        let (i19, i20, i21) = (img(&self.luts[0]), img(&self.luts[1]), img(&self.luts[2]));
        let i28 = img(&self.luts[3]);
        let (b22, b23) = (buf(&self.stars), buf(&self.star_cells));
        let pair = |a: &[Image; 2]| {
            [0, 1].map(|k| {
                vk::DescriptorImageInfo::default().image_view(a[k].view).image_layout(vk::ImageLayout::GENERAL)
            })
        };
        let (i24, i25) = (pair(&t.accum), pair(&t.geo));
        let b26 = buf(&s.hud);
        let b27 = buf(&s.water);
        use vk::DescriptorType as T;
        let w = |b: u32| vk::WriteDescriptorSet::default().dst_set(s.set).dst_binding(b);
        let writes = [
            w(0).descriptor_type(T::ACCELERATION_STRUCTURE_KHR).descriptor_count(1).push_next(&mut asw),
            w(1).descriptor_type(T::STORAGE_IMAGE).image_info(&i1),
            w(2).descriptor_type(T::STORAGE_IMAGE).image_info(&i2),
            w(3).descriptor_type(T::STORAGE_IMAGE).image_info(&i3),
            w(4).descriptor_type(T::STORAGE_IMAGE).image_info(&i4),
            w(5).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b5),
            w(6).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b6),
            w(7).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b7),
            w(8).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b8),
            w(9).descriptor_type(T::UNIFORM_BUFFER).buffer_info(&b9),
            w(10).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b10),
            w(11).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b11),
            w(12).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b12),
            w(13).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b13),
            w(14).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b14),
            w(15).descriptor_type(T::STORAGE_IMAGE).image_info(&i15),
            w(16).descriptor_type(T::STORAGE_IMAGE).image_info(&i16),
            w(17).descriptor_type(T::STORAGE_IMAGE).image_info(&i17),
            w(18).descriptor_type(T::STORAGE_IMAGE).image_info(&i18),
            w(19).descriptor_type(T::STORAGE_IMAGE).image_info(&i19),
            w(20).descriptor_type(T::STORAGE_IMAGE).image_info(&i20),
            w(21).descriptor_type(T::STORAGE_IMAGE).image_info(&i21),
            w(22).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b22),
            w(23).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b23),
            w(24).descriptor_type(T::STORAGE_IMAGE).image_info(&i24),
            w(25).descriptor_type(T::STORAGE_IMAGE).image_info(&i25),
            w(26).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b26),
            w(27).descriptor_type(T::STORAGE_BUFFER).buffer_info(&b27),
            w(28).descriptor_type(T::STORAGE_IMAGE).image_info(&i28),
        ];
        unsafe { self.ctx.device.update_descriptor_sets(&writes, &[]) };
    }

    /// (Re)create render targets and, if windowed, the swapchain.
    pub fn resize(&mut self, extent: vk::Extent2D) -> Result<()> {
        unsafe { self.ctx.device.device_wait_idle()? };
        let extent = if self.ctx.swapchain_fn.is_some() { self.create_swapchain(extent)? } else { extent };
        self.extent = extent;
        if let Some(mut t) = self.targets.take() {
            for i in t.all() {
                self.ctx.destroy_image(i);
            }
        }
        use vk::ImageUsageFlags as U;
        let u = U::STORAGE | U::TRANSFER_SRC;
        let t = Targets {
            radiance: self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "radiance")?,
            depth: self.ctx.create_image(extent, vk::Format::R32_SFLOAT, u, "depth")?,
            normal: self.ctx.create_image(extent, vk::Format::R16G16B16A16_SFLOAT, u, "normal")?,
            ldr: self.ctx.create_image(extent, vk::Format::R8G8B8A8_UNORM, u, "ldr")?,
            history: self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u | U::TRANSFER_DST, "history")?,
            motion: self.ctx.create_image(extent, vk::Format::R16G16B16A16_SFLOAT, u, "motion")?,
            reference: self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "reference")?,
            kimg: self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "kernel image")?,
            accum: [
                self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "accum 0")?,
                self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "accum 1")?,
            ],
            geo: [
                self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "geo 0")?,
                self.ctx.create_image(extent, vk::Format::R32G32B32A32_SFLOAT, u, "geo 1")?,
            ],
        };
        let mut t = t;
        let imgs: Vec<vk::Image> = t.all().iter().map(|i| i.image).collect();
        let dev = self.ctx.device.clone();
        self.ctx.one_shot(|cmd| {
            for i in imgs {
                image_barrier(
                    &dev,
                    cmd,
                    i,
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::GENERAL,
                    (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE),
                    (vk::PipelineStageFlags2::COMPUTE_SHADER, vk::AccessFlags2::SHADER_STORAGE_WRITE),
                );
            }
        })?;
        self.targets = Some(t);
        for s in &self.slots {
            self.write_set(s);
        }
        Ok(())
    }

    fn create_swapchain(&mut self, want: vk::Extent2D) -> Result<vk::Extent2D> {
        let ctx = &self.ctx;
        let sf = ctx.surface_fn.as_ref().unwrap();
        let sw = ctx.swapchain_fn.as_ref().unwrap();
        let caps = unsafe { sf.get_physical_device_surface_capabilities(ctx.pdev, ctx.surface)? };
        let formats = unsafe { sf.get_physical_device_surface_formats(ctx.pdev, ctx.surface)? };
        let format = formats
            .iter()
            .find(|f| f.format == vk::Format::B8G8R8A8_UNORM || f.format == vk::Format::R8G8B8A8_UNORM)
            .copied()
            .unwrap_or(formats[0]);
        let extent = if caps.current_extent.width != u32::MAX {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: want.width.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                height: want.height.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
            }
        };
        let modes = unsafe { sf.get_physical_device_surface_present_modes(ctx.pdev, ctx.surface)? };
        let mode = if self.vsync || !modes.contains(&vk::PresentModeKHR::MAILBOX) {
            vk::PresentModeKHR::FIFO
        } else {
            vk::PresentModeKHR::MAILBOX
        };
        let mut count = caps.min_image_count + 1;
        if caps.max_image_count > 0 {
            count = count.min(caps.max_image_count);
        }
        let old = self.swap.as_ref().map(|s| s.swapchain).unwrap_or_default();
        let ci = vk::SwapchainCreateInfoKHR::default()
            .surface(ctx.surface)
            .min_image_count(count)
            .image_format(format.format)
            .image_color_space(format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
            .pre_transform(caps.current_transform)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(mode)
            .clipped(true)
            .old_swapchain(old);
        let swapchain = unsafe { sw.create_swapchain(&ci, None).context("creating swapchain")? };
        if let Some(s) = self.swap.take() {
            unsafe {
                for sem in s.done {
                    ctx.device.destroy_semaphore(sem, None);
                }
                sw.destroy_swapchain(s.swapchain, None);
            }
        }
        let images = unsafe { sw.get_swapchain_images(swapchain)? };
        let done = images
            .iter()
            .map(|_| unsafe { ctx.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) })
            .collect::<Result<Vec<_>, _>>()?;
        self.swap = Some(SwapTarget { swapchain, images, done, extent });
        Ok(extent)
    }

    pub fn create_pipeline(device: &ash::Device, layout: vk::PipelineLayout, spirv: &[u32]) -> Result<vk::Pipeline> {
        unsafe {
            let module = device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(spirv), None)?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main");
            let ci = [vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
            let r = device.create_compute_pipelines(vk::PipelineCache::null(), &ci, None);
            device.destroy_shader_module(module, None);
            match r {
                Ok(p) => Ok(p[0]),
                Err((_, e)) => bail!("creating compute pipeline: {e}"),
            }
        }
    }

    /// Swap in a new pipeline; the old one is destroyed once no frame in flight can use it.
    pub fn install_pipeline(&mut self, name: &str, p: vk::Pipeline) {
        if let Some(old) = self.pipelines.insert(name.to_string(), p) {
            self.retired.push((self.frame, old));
        }
    }

    pub fn frame_index(&self) -> u64 {
        self.frame
    }

    /// Wait for the slot of the next frame and collect its finished work.
    pub fn begin_frame(&mut self) -> Result<Option<FrameDone>> {
        let si = (self.frame % FRAMES_IN_FLIGHT as u64) as usize;
        let d = self.ctx.device.clone();
        unsafe { d.wait_for_fences(&[self.slots[si].fence], true, u64::MAX)? };
        let frame = self.frame;
        self.retired.retain(|(f, p)| {
            if frame > f + FRAMES_IN_FLIGHT as u64 {
                unsafe { d.destroy_pipeline(*p, None) };
                false
            } else {
                true
            }
        });
        Ok(self.collect(si))
    }

    fn collect(&mut self, si: usize) -> Option<FrameDone> {
        let period = self.ctx.timestamp_period_ns as f64 * 1e-6;
        let s = &mut self.slots[si];
        let p = s.pending.take()?;
        let mut ts = [0u64; N_TIMESTAMPS as usize];
        let ok = unsafe {
            self.ctx.device.get_query_pool_results(s.queries, 0, &mut ts, vk::QueryResultFlags::TYPE_64).is_ok()
        };
        let ms = |a: usize, b: usize| if ok { ts[b].saturating_sub(ts[a]) as f64 * period } else { 0.0 };
        let gpu = GpuTimes {
            tlas_ms: ms(0, 1),
            render_ms: ms(1, 2),
            sky_ms: ms(1, 6),
            trace_ms: ms(6, 7),
            accumulate_ms: ms(7, 8),
            post_ms: ms(2, 3),
            capture_ms: ms(3, 4),
            total_ms: ms(0, 5),
        };
        let mapped = s.capture.mapped();
        let captures = p
            .captures
            .into_iter()
            .map(|(job, off)| {
                let n = (job.out[0] * job.out[1]) as u64 * job.source.bytes_per_pixel();
                CaptureResult {
                    id: job.id,
                    frame: p.frame,
                    data: mapped[off as usize..(off + n) as usize].to_vec(),
                    job,
                }
            })
            .collect();
        let pm = s.probe.mapped();
        let f = |o: usize| f32::from_le_bytes(pm[o..o + 4].try_into().unwrap());
        let eye = std::array::from_fn(|i| f(i * 4));
        let probes = p
            .probe
            .map(|job| {
                let base = PROBE_HEAD + MAX_PROBES * 32;
                let values = (0..job.points.len())
                    .map(|i| {
                        let o = base + i * 16;
                        [f(o), f(o + 4), f(o + 8), f(o + 12)]
                    })
                    .collect();
                vec![ProbeResult { id: job.id, frame: p.frame, values }]
            })
            .unwrap_or_default();
        let kernel = p.kernel.map(|id| {
            let km = s.kout.mapped();
            let bins: Vec<u32> =
                km[..KERNEL_BINS * 4].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            let groups = self.extent.width.div_ceil(8) * self.extent.height.div_ceil(8);
            let mut partial = [0.0f64; 8];
            for g in km[KERNEL_BINS * 4..KERNEL_BINS * 4 + groups as usize * 32].chunks_exact(32) {
                for (i, p) in partial.iter_mut().enumerate() {
                    *p += f32::from_le_bytes(g[i * 4..i * 4 + 4].try_into().unwrap()) as f64;
                }
            }
            KernelResult { id, frame: p.frame, bins, partial }
        });
        Some(FrameDone { frame: p.frame, gpu, captures, probes, kernel, eye })
    }

    /// Text to draw over the frame, top left, at `scale` screen pixels per font pixel. Empty
    /// hides it. Lines are cut to HUD_COLS characters and HUD_ROWS lines; non-ASCII shows as '?'.
    pub fn set_hud(&mut self, lines: &[String], scale: u32) {
        let mut chars = vec![0u8; HUD_COLS * HUD_ROWS];
        for (r, l) in lines.iter().take(HUD_ROWS).enumerate() {
            for (c, ch) in l.chars().take(HUD_COLS).enumerate() {
                chars[r * HUD_COLS + c] = if ch.is_ascii() { ch as u8 } else { b'?' };
            }
        }
        self.hud_data[0] = HUD_COLS as u32;
        self.hud_data[1] = HUD_ROWS as u32;
        self.hud_data[2] = scale.max(1);
        self.hud_data[3] = u32::from(!lines.is_empty());
        for (i, w) in chars.chunks_exact(4).enumerate() {
            self.hud_data[4 + i] = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        }
    }

    /// Record, submit and present one frame. Returns false if the swapchain needs recreating.
    pub fn render(
        &mut self,
        u: &FrameUniforms,
        instances: &[DrawInstance],
        lights: &[DrawLight],
        m: Measure,
    ) -> Result<bool> {
        let Measure { captures, probe, kernel, copy_history } = m;
        let captures = &captures[..];
        let si = (self.frame % FRAMES_IN_FLIGHT as u64) as usize;
        let d = self.ctx.device.clone();

        // Size the capture buffer for this frame's jobs.
        let mut offsets = Vec::new();
        let mut total = 0u64;
        for c in captures {
            offsets.push(total);
            total += align((c.out[0] * c.out[1]) as u64 * c.source.bytes_per_pixel(), 256);
        }
        if total > self.slots[si].capture.size {
            let mut old = std::mem::replace(
                &mut self.slots[si].capture,
                self.ctx.create_buffer(
                    total.next_power_of_two(),
                    vk::BufferUsageFlags::STORAGE_BUFFER,
                    MemoryLocation::GpuToCpu,
                    "capture",
                )?,
            );
            self.ctx.destroy_buffer(&mut old);
            let s = &self.slots[si];
            self.write_set(s);
        }

        let image_index = if let Some(sw) = &self.swap {
            let r = unsafe {
                self.ctx.swapchain_fn.as_ref().unwrap().acquire_next_image(
                    sw.swapchain,
                    u64::MAX,
                    self.slots[si].acquired,
                    vk::Fence::null(),
                )
            };
            match r {
                Ok((i, _)) => Some(i),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        } else {
            None
        };

        // Upload per-frame data.
        let (inst_table, tlas_inst) = self.instance_data(instances);
        let s = &mut self.slots[si];
        s.ubo.write(0, std::slice::from_ref(u));
        s.instances.write(0, &inst_table);
        s.tlas_instances.write(0, &tlas_inst);
        let ld: Vec<[f32; 8]> = lights
            .iter()
            .take(MAX_LIGHTS)
            .map(|l| {
                [
                    l.pos.x as f32,
                    l.pos.y as f32,
                    l.pos.z as f32,
                    l.radius,
                    l.intensity[0],
                    l.intensity[1],
                    l.intensity[2],
                    0.0,
                ]
            })
            .collect();
        s.lights.write(0, &ld);
        s.hud.write(0, &self.hud_data);
        s.water.write(0, &self.water_head);
        if s.water_seen != self.water_ver {
            s.water.write(32, &self.water_cells);
            s.water_seen = self.water_ver;
        }
        if let Some(pj) = &probe {
            let mut buf = vec![[0f32; 4]; MAX_PROBES * 2];
            for (i, (p, n)) in pj.points.iter().zip(&pj.normals).enumerate().take(MAX_PROBES) {
                buf[i] = [p[0], p[1], p[2], pj.points.len() as f32];
                buf[MAX_PROBES + i] = [n[0], n[1], n[2], 0.0];
            }
            s.probe.write(PROBE_HEAD, &buf);
        }

        let cmd = s.cmd;
        unsafe {
            d.reset_fences(&[s.fence])?;
            d.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            d.cmd_reset_query_pool(cmd, s.queries, 0, N_TIMESTAMPS);
            d.cmd_write_timestamp2(cmd, vk::PipelineStageFlags2::TOP_OF_PIPE, s.queries, 0);
        }

        // The previous frame's commands may still run on the queue: its planet builds share the
        // scratch buffer with this frame's, and its probe copy reads the eye buffer this frame
        // clears. Without this, sync validation reports both, and a planet structure built over a
        // half-written scratch hung the GPU in playtest-9 (ring timeout, 2026-12-19).
        {
            use vk::AccessFlags2 as A;
            use vk::PipelineStageFlags2 as P;
            let all = A::MEMORY_READ | A::MEMORY_WRITE;
            barrier(&d, cmd, P::ALL_COMMANDS, all, P::ALL_COMMANDS, all);
        }
        // Planet tiles that arrived this frame (M2): their structures, before the top level.
        let planet_built = self.planet_builds(cmd);
        let s = &mut self.slots[si];

        // Top-level acceleration structure, rebuilt each frame relative to the camera.
        let geom = [Self::tlas_geometry(s.tlas_instances.address)];
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geom)
            .dst_acceleration_structure(s.tlas)
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: align(s.scratch.address, self.ctx.scratch_align),
            });
        let range = [vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(tlas_inst.len() as u32)];
        use vk::AccessFlags2 as A;
        use vk::PipelineStageFlags2 as P;
        unsafe {
            barrier(
                &d,
                cmd,
                P::COMPUTE_SHADER,
                A::SHADER_READ,
                P::ACCELERATION_STRUCTURE_BUILD_KHR,
                A::ACCELERATION_STRUCTURE_WRITE_KHR,
            );
            if planet_built > 0 {
                // The tiles' structures were built just above; the top level reads them.
                barrier(
                    &d,
                    cmd,
                    P::ACCELERATION_STRUCTURE_BUILD_KHR,
                    A::ACCELERATION_STRUCTURE_WRITE_KHR,
                    P::ACCELERATION_STRUCTURE_BUILD_KHR,
                    A::ACCELERATION_STRUCTURE_READ_KHR,
                );
            }
            self.ctx.accel.cmd_build_acceleration_structures(cmd, &[info], &[&range]);
            barrier(
                &d,
                cmd,
                P::ACCELERATION_STRUCTURE_BUILD_KHR,
                A::ACCELERATION_STRUCTURE_WRITE_KHR,
                P::COMPUTE_SHADER,
                A::ACCELERATION_STRUCTURE_READ_KHR,
            );
            d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 1);
            d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::COMPUTE, self.layout, 0, &[s.set], &[]);
        }
        let (w, h) = (self.extent.width, self.extent.height);
        let rw = A::SHADER_STORAGE_READ | A::SHADER_STORAGE_WRITE;
        let dispatch = |name: &str, x: u32, y: u32, pc: &[u32; 8]| -> Result<()> {
            let p = *self.pipelines.get(name).with_context(|| format!("pipeline {name} is not loaded"))?;
            unsafe {
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, p);
                d.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::COMPUTE, 0, bytes_of(pc));
                d.cmd_dispatch(cmd, x, y, 1);
            }
            Ok(())
        };
        // Atmosphere (S9, sky.glsl). The LUTs are cheap enough to rebuild every frame, which keeps
        // them in step with hot-reloaded constants. The sky-view pass also records the brightest
        // sky radiance for the darkness audit, so that slot is cleared first.
        unsafe { d.cmd_fill_buffer(cmd, self.eye.buffer, 16, 4, 0) };
        barrier(&d, cmd, P::TRANSFER | P::COMPUTE_SHADER, A::TRANSFER_WRITE | rw, P::COMPUTE_SHADER, rw);
        dispatch("sky_transmittance", 256 / 8, 64 / 8, &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        dispatch("sky_multiscatter", 32, 32, &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        if self.pipelines.contains_key("sky_irradiance") {
            // Absent from sessions logged before M2; their shaders never read it.
            dispatch("sky_irradiance", 64 / 8, 1, &[0; 8])?;
            barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        }
        dispatch("sky_view", 256 / 8, 256 / 8, &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        unsafe { d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 6) };
        dispatch("render", w.div_ceil(8), h.div_ceil(8), &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        unsafe { d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 7) };
        dispatch("accumulate", w.div_ceil(8), h.div_ceil(8), &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        dispatch("accumulate", w.div_ceil(8), h.div_ceil(8), &[1, 0, 0, 0, 0, 0, 0, 0])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        unsafe { d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 8) };
        unsafe { d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 2) };
        dispatch("adapt", 1, 1, &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER, rw);
        dispatch("post", w.div_ceil(8), h.div_ceil(8), &[0; 8])?;
        barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER | P::TRANSFER, rw | A::TRANSFER_READ);
        unsafe { d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 3) };

        if let Some(k) = &kernel {
            let pc: [u32; 8] = k.params.map(f32::to_bits);
            unsafe {
                d.cmd_fill_buffer(cmd, s.kout.buffer, 0, (KERNEL_BINS * 4) as u64, 0);
                barrier(&d, cmd, P::TRANSFER, A::TRANSFER_WRITE, P::COMPUTE_SHADER, rw);
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, k.pipeline);
                d.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::COMPUTE, 0, bytes_of(&pc));
                d.cmd_dispatch(cmd, w.div_ceil(8), h.div_ceil(8), 1);
            }
            barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER | P::HOST, rw | A::HOST_READ);
        }

        if self.swap.is_none() && self.hud_data[3] != 0 {
            // Headless (hud.show): drawn before captures, so an agent can see what the player would.
            dispatch("hud", w.div_ceil(8), h.div_ceil(8), &[0; 8])?;
            barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER | P::TRANSFER, rw | A::TRANSFER_READ);
        }
        for (c, off) in captures.iter().zip(&offsets) {
            let pc = [
                c.region[0],
                c.region[1],
                c.region[2],
                c.region[3],
                c.out[0],
                c.out[1],
                c.source.index(),
                (*off / 4) as u32,
            ];
            dispatch("capture", c.out[0].div_ceil(8), c.out[1].div_ceil(8), &pc)?;
        }
        if let Some(pj) = &probe {
            dispatch("probe", 1, 1, &[pj.points.len().min(MAX_PROBES) as u32, 0, 0, 0, 0, 0, 0, 0])?;
        }
        barrier(&d, cmd, P::COMPUTE_SHADER, A::SHADER_STORAGE_WRITE, P::TRANSFER, A::TRANSFER_READ);
        unsafe {
            d.cmd_copy_buffer(
                cmd,
                self.eye.buffer,
                s.probe.buffer,
                &[vk::BufferCopy { src_offset: 0, dst_offset: 0, size: PROBE_HEAD as u64 }],
            );
        }
        barrier(
            &d,
            cmd,
            P::COMPUTE_SHADER | P::TRANSFER,
            A::SHADER_STORAGE_WRITE | A::TRANSFER_WRITE,
            P::HOST,
            A::HOST_READ,
        );
        if copy_history {
            let t = self.targets.as_ref().unwrap();
            let sub = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
            let region = [vk::ImageCopy::default().src_subresource(sub).dst_subresource(sub).extent(vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            })];
            unsafe {
                d.cmd_copy_image(
                    cmd,
                    t.radiance.image,
                    vk::ImageLayout::GENERAL,
                    t.history.image,
                    vk::ImageLayout::GENERAL,
                    &region,
                );
            }
            barrier(&d, cmd, P::TRANSFER, A::TRANSFER_WRITE, P::COMPUTE_SHADER, rw);
        }
        if self.swap.is_some() && self.hud_data[3] != 0 {
            // In the window, after captures and probes have read the frame: stills and clips stay clean.
            barrier(&d, cmd, P::COMPUTE_SHADER | P::TRANSFER, rw | A::TRANSFER_READ, P::COMPUTE_SHADER, rw);
            dispatch("hud", w.div_ceil(8), h.div_ceil(8), &[0; 8])?;
            barrier(&d, cmd, P::COMPUTE_SHADER, rw, P::COMPUTE_SHADER | P::TRANSFER, rw | A::TRANSFER_READ);
        }
        unsafe { d.cmd_write_timestamp2(cmd, P::COMPUTE_SHADER, s.queries, 4) };

        let ldr = self.targets.as_ref().unwrap().ldr.image;
        if let (Some(sw), Some(ii)) = (&self.swap, image_index) {
            let simg = sw.images[ii as usize];
            image_barrier(
                &d,
                cmd,
                simg,
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                (P::TRANSFER, A::NONE),
                (P::TRANSFER, A::TRANSFER_WRITE),
            );
            let sub = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
            let corner = [vk::Offset3D::default(), vk::Offset3D { x: w as i32, y: h as i32, z: 1 }];
            let se = sw.extent;
            let dcorner = [vk::Offset3D::default(), vk::Offset3D { x: se.width as i32, y: se.height as i32, z: 1 }];
            let region = [vk::ImageBlit::default()
                .src_subresource(sub)
                .src_offsets(corner)
                .dst_subresource(sub)
                .dst_offsets(dcorner)];
            unsafe {
                d.cmd_blit_image(
                    cmd,
                    ldr,
                    vk::ImageLayout::GENERAL,
                    simg,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &region,
                    vk::Filter::NEAREST,
                );
            }
            image_barrier(
                &d,
                cmd,
                simg,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ImageLayout::PRESENT_SRC_KHR,
                (P::TRANSFER, A::TRANSFER_WRITE),
                (P::BOTTOM_OF_PIPE, A::NONE),
            );
        }
        unsafe {
            d.cmd_write_timestamp2(cmd, P::BOTTOM_OF_PIPE, s.queries, 5);
            d.end_command_buffer(cmd)?;
        }

        let cmds = [cmd];
        let (waits, signals): (Vec<vk::Semaphore>, Vec<vk::Semaphore>) = match (&self.swap, image_index) {
            (Some(sw), Some(ii)) => (vec![s.acquired], vec![sw.done[ii as usize]]),
            _ => (vec![], vec![]),
        };
        let stages = [vk::PipelineStageFlags::TRANSFER];
        let submit = vk::SubmitInfo::default()
            .command_buffers(&cmds)
            .wait_semaphores(&waits)
            .wait_dst_stage_mask(&stages[..waits.len()])
            .signal_semaphores(&signals);
        unsafe { d.queue_submit(self.ctx.queue, &[submit], s.fence)? };
        s.pending = Some(Pending {
            frame: self.frame,
            captures: captures.iter().cloned().zip(offsets).collect(),
            probe,
            kernel: kernel.map(|k| k.id),
        });
        self.frame += 1;

        if let (Some(sw), Some(ii)) = (&self.swap, image_index) {
            let scs = [sw.swapchain];
            let idx = [ii];
            let pi = vk::PresentInfoKHR::default().wait_semaphores(&signals).swapchains(&scs).image_indices(&idx);
            match unsafe { self.ctx.swapchain_fn.as_ref().unwrap().queue_present(self.ctx.queue, &pi) } {
                Ok(false) => {}
                Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(true)
    }

    fn instance_data(&self, instances: &[DrawInstance]) -> (Vec<[u32; 4]>, Vec<vk::AccelerationStructureInstanceKHR>) {
        let mut table = Vec::with_capacity(instances.len());
        let mut tl = Vec::with_capacity(instances.len());
        for (i, inst) in instances.iter().take(MAX_INSTANCES).enumerate() {
            let Some(b) = self.blas.get(&inst.mesh) else { continue };
            let r = inst.rot.map_or_else(|| Mat3::from_rotation_y(-inst.yaw as f32), |q| Mat3::from_quat(q.as_quat()));
            let mut m = r * (inst.scale as f32);
            let lean = inst.lean.as_vec2();
            let a = lean.length();
            if a > 1e-5 {
                // Tilt the crown toward the lean direction about the base.
                let axis = Vec3::new(lean.y, 0.0, -lean.x) / a;
                m = Mat3::from_axis_angle(axis, a.min(1.2)) * m;
            }
            let p: Vec3 = inst.pos.as_vec3();
            let c = m.to_cols_array_2d();
            let matrix =
                [c[0][0], c[1][0], c[2][0], p.x, c[0][1], c[1][1], c[2][1], p.y, c[0][2], c[1][2], c[2][2], p.z];
            // Bit 0: per-vertex albedo. Bit 1: near-field tile, whose normal w is a clast edge distance.
            // Bit 4: planet tile, shaded from its whole grid; bits 5 and 6: the kind of its mesh.
            let flags = match inst.mesh {
                MeshKey::Ground | MeshKey::Far | MeshKey::Shrub(..) => 1,
                MeshKey::Tile(..) => 3,
                MeshKey::Planet(s) => 16 | (self.planet.as_ref().map_or(0, |p| p.kind[s as usize] as u32) << 5),
                _ => 0,
            };
            table.push([b.vtx_off, b.idx_off, inst.material, flags | inst.fade]);
            tl.push(vk::AccelerationStructureInstanceKHR {
                transform: vk::TransformMatrixKHR { matrix },
                instance_custom_index_and_mask: vk::Packed24_8::new(i as u32, inst.mask),
                instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(
                    0,
                    vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE.as_raw() as u8,
                ),
                acceleration_structure_reference: vk::AccelerationStructureReferenceKHR { device_handle: b.address },
            });
        }
        (table, tl)
    }

    /// Wait for all frames and collect their results (used at shutdown and in replay).
    pub fn drain(&mut self) -> Result<Vec<FrameDone>> {
        unsafe { self.ctx.device.device_wait_idle()? };
        let mut out = Vec::new();
        for k in 0..FRAMES_IN_FLIGHT as u64 {
            let si = ((self.frame + k) % FRAMES_IN_FLIGHT as u64) as usize;
            if let Some(f) = self.collect(si) {
                out.push(f);
            }
        }
        out.sort_by_key(|f| f.frame);
        Ok(out)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let ctx = &self.ctx;
        unsafe {
            let _ = ctx.device.device_wait_idle();
            for (_, p) in self.retired.drain(..) {
                ctx.device.destroy_pipeline(p, None);
            }
            for (_, p) in self.pipelines.drain() {
                ctx.device.destroy_pipeline(p, None);
            }
            for mut s in self.slots.drain(..) {
                ctx.device.destroy_fence(s.fence, None);
                ctx.device.destroy_semaphore(s.acquired, None);
                ctx.device.destroy_query_pool(s.queries, None);
                ctx.accel.destroy_acceleration_structure(s.tlas, None);
                for b in [
                    &mut s.ubo,
                    &mut s.instances,
                    &mut s.lights,
                    &mut s.tlas_instances,
                    &mut s.tlas_buf,
                    &mut s.scratch,
                    &mut s.capture,
                    &mut s.probe,
                    &mut s.kout,
                    &mut s.hud,
                    &mut s.water,
                ] {
                    ctx.destroy_buffer(b);
                }
            }
            for (_, mut b) in self.blas.drain() {
                ctx.accel.destroy_acceleration_structure(b.accel, None);
                ctx.destroy_buffer(&mut b.buf);
            }
            if let Some(mut p) = self.planet.take() {
                ctx.destroy_buffer(&mut p.scratch);
                for mut b in p.spare.into_iter().flatten() {
                    ctx.accel.destroy_acceleration_structure(b.accel, None);
                    ctx.destroy_buffer(&mut b.buf);
                }
            }
            if let Some(mut t) = self.targets.take() {
                for i in t.all() {
                    ctx.destroy_image(i);
                }
            }
            if let Some(s) = self.swap.take() {
                for sem in s.done {
                    ctx.device.destroy_semaphore(sem, None);
                }
                ctx.swapchain_fn.as_ref().unwrap().destroy_swapchain(s.swapchain, None);
            }
            for b in [
                &mut self.vertices,
                &mut self.indices,
                &mut self.materials,
                &mut self.eye,
                &mut self.stars,
                &mut self.star_cells,
            ] {
                ctx.destroy_buffer(b);
            }
            for i in &mut self.luts {
                ctx.destroy_image(i);
            }
            ctx.device.destroy_descriptor_pool(self.pool, None);
            ctx.device.destroy_pipeline_layout(self.layout, None);
            ctx.device.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

/// Totals the engine needs for the frame uniforms and the darkness audit.
#[derive(Clone, Copy, Debug, Default)]
pub struct StarStats {
    /// Sum over stars of illuminance on a horizontal surface, averaged over the sky's rotation:
    /// half the total, since half the stars are below the horizon at any time.
    pub horizontal_lux: f32,
    pub brightest_lux: f32,
}

const STAR_CELLS: usize = 16;

/// Cube-map cell of a celestial direction, the same arithmetic as `star_bucket` in sky.glsl.
fn star_bucket(c: [f32; 3]) -> usize {
    let a = c.map(f32::abs);
    let (face, w, u, v) = if a[0] >= a[1] && a[0] >= a[2] {
        (if c[0] >= 0.0 { 0 } else { 1 }, a[0], c[1], c[2])
    } else if a[1] >= a[2] {
        (if c[1] >= 0.0 { 2 } else { 3 }, a[1], c[0], c[2])
    } else {
        (if c[2] >= 0.0 { 4 } else { 5 }, a[2], c[0], c[1])
    };
    let n = STAR_CELLS as f32;
    let i = (((u / w + 1.0) * 0.5 * n).floor() as i32).clamp(0, STAR_CELLS as i32 - 1) as usize;
    let j = (((v / w + 1.0) * 0.5 * n).floor() as i32).clamp(0, STAR_CELLS as i32 - 1) as usize;
    (face * STAR_CELLS + j) * STAR_CELLS + i
}

/// The save's stars as GPU tables: `[dir, lux]` and `[rgb, 0]` per star, then per-cell lists. A
/// star is listed in every cell its image could reach (up to 0.01 rad away, several times the
/// widest point spread at any supported resolution), so the shader only looks in one cell.
fn star_tables(seed: u64) -> (Vec<[f32; 8]>, Vec<u32>, StarStats) {
    let stars = crate::env::stars(seed);
    let ncell = 6 * STAR_CELLS * STAR_CELLS;
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); ncell];
    let mut data = Vec::with_capacity(stars.len());
    let mut stats = StarStats::default();
    const MARGIN: f64 = 0.01;
    for (k, st) in stars.iter().enumerate() {
        let d = st.dir;
        data.push([d.x as f32, d.y as f32, d.z as f32, st.lux as f32, st.color[0], st.color[1], st.color[2], 0.0]);
        stats.horizontal_lux += (st.lux * 0.25) as f32; // mean of max(cos z, 0) over the sphere is 1/4
        stats.brightest_lux = stats.brightest_lux.max(st.lux as f32);
        let t1 = d.any_orthonormal_vector();
        let t2 = d.cross(t1);
        for a in [-1.0, 0.0, 1.0] {
            for b in [-1.0, 0.0, 1.0] {
                let p = (d + t1 * (a * MARGIN) + t2 * (b * MARGIN)).normalize();
                let c = star_bucket([p.x as f32, p.y as f32, p.z as f32]);
                if lists[c].last() != Some(&(k as u32)) && !lists[c].contains(&(k as u32)) {
                    lists[c].push(k as u32);
                }
            }
        }
    }
    let mut cells = Vec::with_capacity(ncell + 1 + stars.len() * 2);
    let mut at = (ncell + 1) as u32;
    for l in &lists {
        cells.push(at);
        at += l.len() as u32;
    }
    cells.push(at);
    for l in &lists {
        cells.extend_from_slice(l);
    }
    (data, cells, stats)
}

pub fn align(v: u64, a: u64) -> u64 {
    v.div_ceil(a.max(1)) * a.max(1)
}

fn bytes_of(pc: &[u32; 8]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(pc.as_ptr() as *const u8, 32) }
}

/// Which mesh draws a scene object.
pub fn mesh_for(kind: Kind, variant: u32) -> MeshKey {
    match kind {
        Kind::Rock => MeshKey::Rock(variant),
        Kind::Box => MeshKey::Cube,
        Kind::Plant => MeshKey::Shrub(variant % super::plants::SHRUB_VARIANTS),
        Kind::Drift => MeshKey::Stick,
    }
}

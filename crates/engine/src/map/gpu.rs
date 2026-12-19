//! The map's renderer: one compute pass (`shaders/map.comp`) into an RGBA8 image, blitted to the
//! window or read back for a capture. One frame in flight: the map is light, and a synchronous
//! frame makes "on screen" an exact moment for the tile latency measure.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use ash::vk;
use gpu_allocator::MemoryLocation;

use crate::gfx::ctx::{Buffer, Ctx, Image, image_barrier};
use crate::gfx::shaders;

/// Atlas slots (tiles resident on the GPU at once).
pub const SLOTS: usize = 2048;
/// Hash table entries (a power of two, at least twice SLOTS).
pub const TABLE: usize = 8192;
/// Bytes of the parameter header before the table (std430 layout of `Params` in map.comp).
pub const HEADER: usize = 144;
const SIDE: usize = linger_planet::tile::SIDE as usize;
/// On-screen text (playtest help, typed seed or note): columns and rows, one byte a character.
pub const HUD_COLS: usize = 120;
pub const HUD_ROWS: usize = 16;

pub struct Swap {
    swapchain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    done: Vec<vk::Semaphore>,
}

/// What the shader counted on the last frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct PixelStats {
    pub holes: u32,
    pub coarser: u32,
    pub planet: u32,
}

pub struct MapGpu {
    pub ctx: Ctx,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    pipeline: vk::Pipeline,
    shader_dir: PathBuf,
    shader_mtime: Option<SystemTime>,
    out: Option<Image>,
    pub extent: vk::Extent2D,
    pub params: Buffer,
    pub atlas: Buffer,
    pub layers: Buffer,
    pub slots: Buffer,
    stats: Buffer,
    hud: Buffer,
    hud_shown: bool,
    readback: Option<Buffer>,
    swap: Option<Swap>,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    vsync: bool,
}

impl MapGpu {
    pub fn new(ctx: Ctx, extent: vk::Extent2D, vsync: bool, shader_dir: &Path) -> Result<Self> {
        let d = ctx.device.clone();
        use vk::DescriptorType as T;
        let b = |i: u32, t: T| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(i)
                .descriptor_type(t)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [
            b(0, T::STORAGE_IMAGE),
            b(1, T::STORAGE_BUFFER),
            b(2, T::STORAGE_BUFFER),
            b(3, T::STORAGE_BUFFER),
            b(4, T::STORAGE_BUFFER),
            b(5, T::STORAGE_BUFFER),
            b(6, T::STORAGE_BUFFER),
        ];
        let set_layout = unsafe {
            d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)?
        };
        let sls = [set_layout];
        let layout =
            unsafe { d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sls), None)? };
        let sizes = [
            vk::DescriptorPoolSize { ty: T::STORAGE_IMAGE, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: T::STORAGE_BUFFER, descriptor_count: 6 },
        ];
        let pool = unsafe {
            d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None)?
        };
        let set = unsafe {
            d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&sls),
            )?
        }[0];
        let spirv = shaders::compile(shader_dir, "map").context("compiling map.comp")?;
        let pipeline = crate::gfx::renderer::Renderer::create_pipeline(&d, layout, &spirv)?;
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let params = ctx.create_buffer((HEADER + TABLE * 16) as u64, usage, MemoryLocation::CpuToGpu, "map params")?;
        let atlas =
            ctx.create_buffer((SLOTS * SIDE * SIDE * 4) as u64, usage, MemoryLocation::CpuToGpu, "map atlas")?;
        // The other layers, packed three words a sample (see `Tiles::upload` and map.comp).
        let layers =
            ctx.create_buffer((SLOTS * SIDE * SIDE * 12) as u64, usage, MemoryLocation::CpuToGpu, "map layers")?;
        let slots = ctx.create_buffer((SLOTS * 16) as u64, usage, MemoryLocation::CpuToGpu, "map slots")?;
        let stats = ctx.create_buffer(16, usage, MemoryLocation::GpuToCpu, "map stats")?;
        let mut hud =
            ctx.create_buffer((16 + HUD_COLS * HUD_ROWS) as u64, usage, MemoryLocation::CpuToGpu, "map hud")?;
        hud.write(0, &[0u32; 4]);
        let cmd = unsafe {
            d.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default().command_pool(ctx.cmd_pool).command_buffer_count(1),
            )?
        }[0];
        let fence = unsafe { d.create_fence(&vk::FenceCreateInfo::default(), None)? };
        let acquired = unsafe { d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)? };
        let mut g = Self {
            ctx,
            set_layout,
            layout,
            pool,
            set,
            pipeline,
            shader_dir: shader_dir.to_path_buf(),
            shader_mtime: None,
            out: None,
            extent,
            params,
            atlas,
            layers,
            slots,
            stats,
            hud,
            hud_shown: false,
            readback: None,
            swap: None,
            cmd,
            fence,
            acquired,
            vsync,
        };
        g.shader_mtime = g.mtime();
        g.resize(extent)?;
        Ok(g)
    }

    fn mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(self.shader_dir.join("map.comp")).and_then(|m| m.modified()).ok()
    }

    /// Hot reload (P8): rebuild the pipeline when map.comp changes; a failed compile keeps the old one.
    pub fn poll_shader(&mut self) {
        let m = self.mtime();
        if m == self.shader_mtime {
            return;
        }
        self.shader_mtime = m;
        match shaders::compile(&self.shader_dir, "map")
            .and_then(|s| crate::gfx::renderer::Renderer::create_pipeline(&self.ctx.device, self.layout, &s))
        {
            Ok(p) => unsafe {
                self.ctx.device.device_wait_idle().ok();
                self.ctx.device.destroy_pipeline(self.pipeline, None);
                self.pipeline = p;
                log::info!("map.comp reloaded");
            },
            Err(e) => log::error!("map.comp: {e:#}"),
        }
    }

    pub fn resize(&mut self, want: vk::Extent2D) -> Result<()> {
        unsafe { self.ctx.device.device_wait_idle()? };
        let extent = if self.ctx.swapchain_fn.is_some() { self.create_swapchain(want)? } else { want };
        self.extent = extent;
        if let Some(mut o) = self.out.take() {
            self.ctx.destroy_image(&mut o);
        }
        if let Some(mut r) = self.readback.take() {
            self.ctx.destroy_buffer(&mut r);
        }
        let out = self.ctx.create_image(
            extent,
            vk::Format::R8G8B8A8_UNORM,
            vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_SRC,
            "map out",
        )?;
        self.readback = Some(self.ctx.create_buffer(
            extent.width as u64 * extent.height as u64 * 4,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuToCpu,
            "map readback",
        )?);
        let ii = [vk::DescriptorImageInfo::default().image_view(out.view).image_layout(vk::ImageLayout::GENERAL)];
        let bi = |b: &Buffer| [vk::DescriptorBufferInfo::default().buffer(b.buffer).range(vk::WHOLE_SIZE)];
        let (b1, b2, b3, b4) = (bi(&self.params), bi(&self.atlas), bi(&self.slots), bi(&self.stats));
        let (b5, b6) = (bi(&self.layers), bi(&self.hud));
        let w = |i: u32| vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(i);
        let writes = [
            w(0).descriptor_type(vk::DescriptorType::STORAGE_IMAGE).image_info(&ii),
            w(1).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&b1),
            w(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&b2),
            w(3).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&b3),
            w(4).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&b4),
            w(5).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&b5),
            w(6).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&b6),
        ];
        unsafe { self.ctx.device.update_descriptor_sets(&writes, &[]) };
        self.out = Some(out);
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
        self.swap = Some(Swap { swapchain, images, done });
        Ok(extent)
    }

    /// Text to draw over the map, top left, at `scale` screen pixels per font pixel; no lines
    /// hides it. Lines are cut to HUD_COLS characters and HUD_ROWS lines; non-ASCII shows as '?'.
    /// Captures never contain it (see `frame`).
    pub fn set_hud(&mut self, lines: &[String], scale: u32) {
        let mut chars = vec![0u8; HUD_COLS * HUD_ROWS];
        for (r, l) in lines.iter().take(HUD_ROWS).enumerate() {
            for (c, ch) in l.chars().take(HUD_COLS).enumerate() {
                chars[r * HUD_COLS + c] = if ch.is_ascii() { ch as u8 } else { b'?' };
            }
        }
        self.hud_shown = !lines.is_empty();
        self.hud.write(0, &[HUD_COLS as u32, HUD_ROWS as u32, scale.max(1), u32::from(self.hud_shown)]);
        self.hud.write(16, &chars);
    }

    /// Draw one frame and wait for it. With `capture`, returns the frame's RGBA8 pixels, drawn
    /// without the on-screen text (the window shows that frame without it too).
    pub fn frame(&mut self, capture: bool) -> Result<(PixelStats, Option<Vec<u8>>)> {
        let d = self.ctx.device.clone();
        self.stats.write(0, &[0u32; 4]);
        self.hud.write(12, &[u32::from(self.hud_shown && !capture)]);
        let mut image_index = None;
        if let (Some(sw), Some(f)) = (&self.swap, &self.ctx.swapchain_fn) {
            match unsafe { f.acquire_next_image(sw.swapchain, u64::MAX, self.acquired, vk::Fence::null()) } {
                Ok((i, _)) => image_index = Some(i),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.resize(self.extent)?;
                    return Ok((PixelStats::default(), None));
                }
                Err(e) => return Err(e.into()),
            }
        }
        let out = self.out.as_ref().unwrap().image;
        let ext = self.extent;
        let cs = vk::PipelineStageFlags2::COMPUTE_SHADER;
        let tr = vk::PipelineStageFlags2::TRANSFER;
        unsafe {
            d.reset_command_buffer(self.cmd, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(
                self.cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            image_barrier(
                &d,
                self.cmd,
                out,
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::GENERAL,
                (tr, vk::AccessFlags2::TRANSFER_READ),
                (cs, vk::AccessFlags2::SHADER_STORAGE_WRITE),
            );
            d.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            d.cmd_bind_descriptor_sets(self.cmd, vk::PipelineBindPoint::COMPUTE, self.layout, 0, &[self.set], &[]);
            d.cmd_dispatch(self.cmd, ext.width.div_ceil(8), ext.height.div_ceil(8), 1);
            image_barrier(
                &d,
                self.cmd,
                out,
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                (cs, vk::AccessFlags2::SHADER_STORAGE_WRITE),
                (tr, vk::AccessFlags2::TRANSFER_READ),
            );
            if capture {
                let region = [vk::BufferImageCopy::default()
                    .image_subresource(
                        vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1),
                    )
                    .image_extent(vk::Extent3D { width: ext.width, height: ext.height, depth: 1 })];
                d.cmd_copy_image_to_buffer(
                    self.cmd,
                    out,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.readback.as_ref().unwrap().buffer,
                    &region,
                );
            }
            if let (Some(sw), Some(ii)) = (&self.swap, image_index) {
                let dst = sw.images[ii as usize];
                image_barrier(
                    &d,
                    self.cmd,
                    dst,
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    (tr, vk::AccessFlags2::NONE),
                    (tr, vk::AccessFlags2::TRANSFER_WRITE),
                );
                let off = [vk::Offset3D::default(), vk::Offset3D { x: ext.width as i32, y: ext.height as i32, z: 1 }];
                let sub = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
                let blit = [vk::ImageBlit::default()
                    .src_subresource(sub)
                    .src_offsets(off)
                    .dst_subresource(sub)
                    .dst_offsets(off)];
                d.cmd_blit_image(
                    self.cmd,
                    out,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    dst,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &blit,
                    vk::Filter::NEAREST,
                );
                image_barrier(
                    &d,
                    self.cmd,
                    dst,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::ImageLayout::PRESENT_SRC_KHR,
                    (tr, vk::AccessFlags2::TRANSFER_WRITE),
                    (vk::PipelineStageFlags2::BOTTOM_OF_PIPE, vk::AccessFlags2::NONE),
                );
            }
            d.end_command_buffer(self.cmd)?;
            let cmds = [self.cmd];
            let (waits, signals) = match (&self.swap, image_index) {
                (Some(sw), Some(ii)) => (vec![self.acquired], vec![sw.done[ii as usize]]),
                _ => (vec![], vec![]),
            };
            let stages = vec![vk::PipelineStageFlags::TRANSFER; waits.len()];
            let si = vk::SubmitInfo::default()
                .command_buffers(&cmds)
                .wait_semaphores(&waits)
                .wait_dst_stage_mask(&stages)
                .signal_semaphores(&signals);
            d.queue_submit(self.ctx.queue, &[si], self.fence)?;
            if let (Some(sw), Some(ii)) = (&self.swap, image_index) {
                let scs = [sw.swapchain];
                let idx = [ii];
                let pi = vk::PresentInfoKHR::default().wait_semaphores(&signals).swapchains(&scs).image_indices(&idx);
                match self.ctx.swapchain_fn.as_ref().unwrap().queue_present(self.ctx.queue, &pi) {
                    Ok(_) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR | vk::Result::SUBOPTIMAL_KHR) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            d.wait_for_fences(&[self.fence], true, u64::MAX)?;
            d.reset_fences(&[self.fence])?;
        }
        let m = self.stats.mapped();
        let u = |o: usize| u32::from_le_bytes(m[o..o + 4].try_into().unwrap());
        let stats = PixelStats { holes: u(0), coarser: u(4), planet: u(8) };
        let pixels = capture.then(|| {
            let n = ext.width as usize * ext.height as usize * 4;
            self.readback.as_ref().unwrap().mapped()[..n].to_vec()
        });
        Ok((stats, pixels))
    }
}

impl Drop for MapGpu {
    fn drop(&mut self) {
        let ctx = &self.ctx;
        unsafe {
            let _ = ctx.device.device_wait_idle();
            if let Some(mut o) = self.out.take() {
                ctx.destroy_image(&mut o);
            }
            for b in
                [&mut self.params, &mut self.atlas, &mut self.layers, &mut self.slots, &mut self.stats, &mut self.hud]
            {
                ctx.destroy_buffer(b);
            }
            if let Some(mut r) = self.readback.take() {
                ctx.destroy_buffer(&mut r);
            }
            if let Some(s) = self.swap.take() {
                for sem in s.done {
                    ctx.device.destroy_semaphore(sem, None);
                }
                ctx.swapchain_fn.as_ref().unwrap().destroy_swapchain(s.swapchain, None);
            }
            ctx.device.destroy_semaphore(self.acquired, None);
            ctx.device.destroy_fence(self.fence, None);
            ctx.device.destroy_pipeline(self.pipeline, None);
            ctx.device.destroy_descriptor_pool(self.pool, None);
            ctx.device.destroy_pipeline_layout(self.layout, None);
            ctx.device.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

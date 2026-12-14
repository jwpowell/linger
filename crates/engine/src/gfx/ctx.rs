//! Vulkan instance, device, queue and allocator (P2: explicit API with hardware ray tracing).

use std::ffi::{CStr, c_char};
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use ash::vk;
use gpu_allocator::MemoryLocation;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme, Allocator, AllocatorCreateDesc};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

pub struct Ctx {
    /// Keeps the Vulkan loader library loaded for the life of the context.
    pub _entry: ash::Entry,
    pub instance: ash::Instance,
    pub pdev: vk::PhysicalDevice,
    pub device: ash::Device,
    pub queue: vk::Queue,
    pub allocator: ManuallyDrop<Arc<Mutex<Allocator>>>,
    pub accel: ash::khr::acceleration_structure::Device,
    pub surface_fn: Option<ash::khr::surface::Instance>,
    pub swapchain_fn: Option<ash::khr::swapchain::Device>,
    pub surface: vk::SurfaceKHR,
    pub debug_utils: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    pub device_name: String,
    pub timestamp_period_ns: f32,
    pub scratch_align: u64,
    pub cmd_pool: vk::CommandPool,
}

pub struct Buffer {
    pub buffer: vk::Buffer,
    pub alloc: Option<Allocation>,
    pub size: u64,
    pub address: u64,
}

impl Buffer {
    pub fn mapped(&self) -> &[u8] {
        self.alloc.as_ref().and_then(|a| a.mapped_slice()).expect("buffer is not host visible")
    }
    pub fn mapped_mut(&mut self) -> &mut [u8] {
        self.alloc.as_mut().and_then(|a| a.mapped_slice_mut()).expect("buffer is not host visible")
    }
    pub fn write<T: Copy>(&mut self, offset: usize, data: &[T]) {
        let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) };
        self.mapped_mut()[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
}

pub struct Image {
    pub image: vk::Image,
    pub view: vk::ImageView,
    pub alloc: Option<Allocation>,
}

unsafe extern "system" fn debug_cb(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _ty: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user: *mut std::ffi::c_void,
) -> vk::Bool32 {
    let msg = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        log::error!("vulkan: {msg}");
    } else {
        log::warn!("vulkan: {msg}");
    }
    vk::FALSE
}

impl Ctx {
    pub fn new(window: Option<(RawDisplayHandle, RawWindowHandle)>, validation: bool) -> Result<Self> {
        let entry = unsafe { ash::Entry::load().context("loading the Vulkan loader")? };
        let app = vk::ApplicationInfo::default()
            .application_name(c"linger")
            .engine_name(c"linger")
            .api_version(vk::API_VERSION_1_3);

        let mut exts: Vec<*const c_char> = Vec::new();
        if let Some((d, _)) = window {
            exts.extend_from_slice(ash_window::enumerate_required_extensions(d)?);
        }
        let mut layers: Vec<*const c_char> = Vec::new();
        if validation {
            exts.push(ash::ext::debug_utils::NAME.as_ptr());
            layers.push(c"VK_LAYER_KHRONOS_validation".as_ptr());
        }
        let ici = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&exts)
            .enabled_layer_names(&layers);
        let instance = unsafe { entry.create_instance(&ici, None).context("creating Vulkan instance")? };

        let debug_utils = if validation {
            let du = ash::ext::debug_utils::Instance::new(&entry, &instance);
            let ci = vk::DebugUtilsMessengerCreateInfoEXT::default()
                .message_severity(
                    vk::DebugUtilsMessageSeverityFlagsEXT::ERROR | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
                )
                .message_type(
                    vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                        | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                        | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
                )
                .pfn_user_callback(Some(debug_cb));
            let m = unsafe { du.create_debug_utils_messenger(&ci, None)? };
            Some((du, m))
        } else {
            None
        };

        let (surface_fn, surface) = match window {
            Some((d, w)) => {
                let sf = ash::khr::surface::Instance::new(&entry, &instance);
                let s = unsafe { ash_window::create_surface(&entry, &instance, d, w, None)? };
                (Some(sf), s)
            }
            None => (None, vk::SurfaceKHR::null()),
        };

        // Pick the discrete GPU with ray query support.
        let pdevs = unsafe { instance.enumerate_physical_devices()? };
        let mut chosen = None;
        for &pd in &pdevs {
            let props = unsafe { instance.get_physical_device_properties(pd) };
            let exts = unsafe { instance.enumerate_device_extension_properties(pd)? };
            let has = |n: &CStr| exts.iter().any(|e| e.extension_name_as_c_str().ok() == Some(n));
            if !(has(ash::khr::ray_query::NAME) && has(ash::khr::acceleration_structure::NAME)) {
                continue;
            }
            let qf = unsafe { instance.get_physical_device_queue_family_properties(pd) };
            let fam = qf.iter().enumerate().find(|(i, q)| {
                q.queue_flags.contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
                    && surface_fn.as_ref().is_none_or(|sf| unsafe {
                        sf.get_physical_device_surface_support(pd, *i as u32, surface).unwrap_or(false)
                    })
            });
            let Some((fam, _)) = fam else { continue };
            let score = if props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU { 2 } else { 1 };
            if chosen.as_ref().is_none_or(|(_, _, s)| score > *s) {
                chosen = Some((pd, fam as u32, score));
            }
        }
        let Some((pdev, queue_family, _)) = chosen else { bail!("no GPU with Vulkan ray query support found") };
        let props = unsafe { instance.get_physical_device_properties(pdev) };
        let device_name = props.device_name_as_c_str().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();

        let mut as_props = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut as_props);
        unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
        let scratch_align = as_props.min_acceleration_structure_scratch_offset_alignment as u64;

        let mut dev_exts = vec![
            ash::khr::acceleration_structure::NAME.as_ptr(),
            ash::khr::ray_query::NAME.as_ptr(),
            ash::khr::deferred_host_operations::NAME.as_ptr(),
        ];
        if window.is_some() {
            dev_exts.push(ash::khr::swapchain::NAME.as_ptr());
        }
        let mut f12 = vk::PhysicalDeviceVulkan12Features::default()
            .buffer_device_address(true)
            .scalar_block_layout(true)
            .host_query_reset(true);
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
        let mut f_as = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true);
        let mut f_rq = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
        // Doubles: the map (M1) carries positions on the sphere to 1 cm in its shader.
        let base = vk::PhysicalDeviceFeatures::default().shader_int64(true).shader_float64(true);
        let mut f2 = vk::PhysicalDeviceFeatures2::default()
            .features(base)
            .push_next(&mut f12)
            .push_next(&mut f13)
            .push_next(&mut f_as)
            .push_next(&mut f_rq);
        let prio = [1.0f32];
        let qci = [vk::DeviceQueueCreateInfo::default().queue_family_index(queue_family).queue_priorities(&prio)];
        let dci = vk::DeviceCreateInfo::default()
            .queue_create_infos(&qci)
            .enabled_extension_names(&dev_exts)
            .push_next(&mut f2);
        let device = unsafe { instance.create_device(pdev, &dci, None).context("creating Vulkan device")? };
        let queue = unsafe { device.get_device_queue(queue_family, 0) };

        let allocator = Allocator::new(&AllocatorCreateDesc {
            instance: instance.clone(),
            device: device.clone(),
            physical_device: pdev,
            debug_settings: Default::default(),
            buffer_device_address: true,
            allocation_sizes: Default::default(),
        })?;
        let accel = ash::khr::acceleration_structure::Device::new(&instance, &device);
        let swapchain_fn = window.map(|_| ash::khr::swapchain::Device::new(&instance, &device));
        let cmd_pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?
        };
        log::info!("GPU: {device_name}");
        Ok(Self {
            _entry: entry,
            instance,
            pdev,
            device,
            queue,
            allocator: ManuallyDrop::new(Arc::new(Mutex::new(allocator))),
            accel,
            surface_fn,
            swapchain_fn,
            surface,
            debug_utils,
            device_name,
            timestamp_period_ns: props.limits.timestamp_period,
            scratch_align,
            cmd_pool,
        })
    }

    pub fn create_buffer(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
        name: &str,
    ) -> Result<Buffer> {
        let size = size.max(16);
        let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let buffer =
            unsafe { self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None)? };
        let req = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        let alloc = self.allocator.lock().unwrap().allocate(&AllocationCreateDesc {
            name,
            requirements: req,
            location,
            linear: true,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })?;
        unsafe { self.device.bind_buffer_memory(buffer, alloc.memory(), alloc.offset())? };
        let address =
            unsafe { self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer)) };
        Ok(Buffer { buffer, alloc: Some(alloc), size, address })
    }

    pub fn destroy_buffer(&self, b: &mut Buffer) {
        if let Some(a) = b.alloc.take() {
            let _ = self.allocator.lock().unwrap().free(a);
            unsafe { self.device.destroy_buffer(b.buffer, None) };
        }
    }

    pub fn create_image(
        &self,
        extent: vk::Extent2D,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        name: &str,
    ) -> Result<Image> {
        let ci = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width: extent.width, height: extent.height, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let image = unsafe { self.device.create_image(&ci, None)? };
        let req = unsafe { self.device.get_image_memory_requirements(image) };
        let alloc = self.allocator.lock().unwrap().allocate(&AllocationCreateDesc {
            name,
            requirements: req,
            location: MemoryLocation::GpuOnly,
            linear: false,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })?;
        unsafe { self.device.bind_image_memory(image, alloc.memory(), alloc.offset())? };
        let view = unsafe {
            self.device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(color_range()),
                None,
            )?
        };
        Ok(Image { image, view, alloc: Some(alloc) })
    }

    pub fn destroy_image(&self, img: &mut Image) {
        if let Some(a) = img.alloc.take() {
            unsafe {
                self.device.destroy_image_view(img.view, None);
                self.device.destroy_image(img.image, None);
            }
            let _ = self.allocator.lock().unwrap().free(a);
        }
    }

    /// Record and submit a one-off command buffer, then wait for it.
    pub fn one_shot(&self, f: impl FnOnce(vk::CommandBuffer)) -> Result<()> {
        unsafe {
            let cmd = self.device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default().command_pool(self.cmd_pool).command_buffer_count(1),
            )?[0];
            self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            f(cmd);
            self.device.end_command_buffer(cmd)?;
            let cmds = [cmd];
            let fence = self.device.create_fence(&vk::FenceCreateInfo::default(), None)?;
            self.device.queue_submit(self.queue, &[vk::SubmitInfo::default().command_buffers(&cmds)], fence)?;
            self.device.wait_for_fences(&[fence], true, u64::MAX)?;
            self.device.destroy_fence(fence, None);
            self.device.free_command_buffers(self.cmd_pool, &cmds);
        }
        Ok(())
    }
}

impl Drop for Ctx {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device.destroy_command_pool(self.cmd_pool, None);
            ManuallyDrop::drop(&mut self.allocator);
            self.device.destroy_device(None);
            if let Some(sf) = &self.surface_fn {
                sf.destroy_surface(self.surface, None);
            }
            if let Some((du, m)) = &self.debug_utils {
                du.destroy_debug_utils_messenger(*m, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

pub fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1)
}

/// A full memory barrier between two pipeline stages (synchronization2).
pub fn barrier(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    src: vk::PipelineStageFlags2,
    src_access: vk::AccessFlags2,
    dst: vk::PipelineStageFlags2,
    dst_access: vk::AccessFlags2,
) {
    let mb = [vk::MemoryBarrier2::default()
        .src_stage_mask(src)
        .src_access_mask(src_access)
        .dst_stage_mask(dst)
        .dst_access_mask(dst_access)];
    unsafe { device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&mb)) };
}

pub fn image_barrier(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    image: vk::Image,
    old: vk::ImageLayout,
    new: vk::ImageLayout,
    src: (vk::PipelineStageFlags2, vk::AccessFlags2),
    dst: (vk::PipelineStageFlags2, vk::AccessFlags2),
) {
    let ib = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(src.0)
        .src_access_mask(src.1)
        .dst_stage_mask(dst.0)
        .dst_access_mask(dst.1)
        .old_layout(old)
        .new_layout(new)
        .image(image)
        .subresource_range(color_range())];
    unsafe { device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(&ib)) };
}

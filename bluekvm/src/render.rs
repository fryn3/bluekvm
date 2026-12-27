//! Render the viewer using wgpu.
//!
//! Upload YCbCr planes directly, convert them to RGB and scale to the window.
//!
//! Prefer integrated graphics and avoid waking an idle discrete GPU on Linux.

#[cfg(target_os = "linux")]
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use egui_wgpu::ScreenDescriptor;

use crate::jpeg::{Chroma, Frame};

/// Mac image bounds in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct View {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ConvertParams {
    size: [f32; 2],
    gray: f32,
    _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ScaleParams {
    src: [f32; 2],
    dst: [f32; 2],
    origin: [f32; 2],
    mode: u32,
    light: f32,
}

/// GPU textures for one frame size and sampling format.
struct Video {
    width: u32,
    height: u32,
    chroma: Chroma,
    y: wgpu::Texture,
    cb: wgpu::Texture,
    cr: wgpu::Texture,
    /// Native-size RGB output of conversion and input to scaling.
    rgb: wgpu::TextureView,
    convert_group: wgpu::BindGroup,
    scale_group: wgpu::BindGroup,
    /// The planes are newer than the RGB texture.
    dirty: bool,
}

/// Track changed source rows since the last refresh.
#[derive(Clone, Debug, PartialEq)]
pub enum Fresh {
    /// New textures or a complete upload invalidate everything.
    All,
    /// Half-open changed row intervals. Empty means unchanged.
    Rows(Vec<(u32, u32)>),
}

/// Convert uploaded planes into RGB, then scale them into the target rectangle.
pub struct VideoPipeline {
    convert_layout: wgpu::BindGroupLayout,
    scale_layout: wgpu::BindGroupLayout,
    convert_pipeline: wgpu::RenderPipeline,
    scale_pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    convert_params: wgpu::Buffer,
    scale_params: wgpu::Buffer,
    video: Option<Video>,
    /// Invalidate dependent bind groups when the frame texture generation changes.
    generation: u64,
    /// Use bicubic reconstruction or hardware bilinear sampling.
    pub sharp: bool,
    /// Rows that require a refresh in the cached window image.
    fresh: Fresh,
}

/// Uniform buffer for one rendering pass.
fn uniform_buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None }
}

fn texture_entry(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
    )
}

impl VideoPipeline {
    /// Select the scaling target format for presentation or off-screen tests.
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> VideoPipeline {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("video"),
            source: wgpu::ShaderSource::Wgsl(include_str!("video.wgsl").into()),
        });
        let convert_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("convert"),
            entries: &[
                texture_entry(0, false),
                texture_entry(1, true),
                texture_entry(2, true),
                entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                uniform_entry(4),
            ],
        });
        let scale_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scale"),
            entries: &[
                texture_entry(0, true),
                uniform_entry(1),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, fs: &str, target: wgpu::TextureFormat| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(fs),
                bind_group_layouts: &[Some(layout)],
                ..Default::default()
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let convert_pipeline = pipeline(&convert_layout, "fs_convert", wgpu::TextureFormat::Rgba8Unorm);
        let scale_pipeline = pipeline(&scale_layout, "fs_scale", target);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("chroma"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        VideoPipeline {
            convert_layout,
            scale_layout,
            convert_pipeline,
            scale_pipeline,
            sampler,
            convert_params: uniform_buffer(device, "convert", size_of::<ConvertParams>()),
            scale_params: uniform_buffer(device, "scale", size_of::<ScaleParams>()),
            video: None,
            generation: 0,
            sharp: true,
            fresh: Fresh::All,
        }
    }

    /// Consume changes since the last call.
    fn take_fresh(&mut self) -> Fresh {
        std::mem::replace(&mut self.fresh, Fresh::Rows(Vec::new()))
    }

    /// Current source dimensions, if initialized.
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        self.video.as_ref().map(|v| (v.width, v.height))
    }

    /// Upload strip planes directly. Request a full frame if incremental updates lack a valid base.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame) -> bool {
        let fits = self
            .video
            .as_ref()
            .is_some_and(|v| (v.width, v.height, v.chroma) == (frame.width, frame.height, frame.chroma));
        if !fits && !frame.full {
            return false;
        }
        if !fits {
            self.video = Some(self.create_video(device, queue, frame.width, frame.height, frame.chroma));
            self.generation += 1;
        }
        if !fits || frame.full {
            self.fresh = Fresh::All;
        } else if let Fresh::Rows(rows) = &mut self.fresh {
            rows.extend(frame.strips.iter().map(|s| (s.top, s.bottom)));
            if rows.len() > 256 {
                self.fresh = Fresh::All; // Bound accumulation while the window is minimized.
            }
        }
        let video = self.video.as_mut().expect("frame textures");
        let write = |texture: &wgpu::Texture, data: &[u8], y: u32, w: u32, h: u32| {
            if w == 0 || h == 0 || data.len() < (w * h) as usize {
                return;
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &data[..(w * h) as usize],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        };
        for strip in &frame.strips {
            let rows = strip.bottom - strip.top;
            write(&video.y, &strip.y, strip.top, frame.width, rows);
            if let Chroma::Planes { y: sy, .. } = frame.chroma {
                let (cw, ch) = frame.chroma.plane(frame.width, rows);
                write(&video.cb, &strip.cb, strip.top / sy, cw, ch);
                write(&video.cr, &strip.cr, strip.top / sy, cw, ch);
            }
        }
        video.dirty = true;
        true
    }

    fn create_video(&self, d: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32, chroma: Chroma) -> Video {
        let plane = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let (cw, ch) = match chroma {
            Chroma::Gray => (1, 1),
            _ => chroma.plane(width, height),
        };
        let y = texture(d, "Y", width, height, wgpu::TextureFormat::R8Unorm, plane);
        let cb = texture(d, "Cb", cw, ch, wgpu::TextureFormat::R8Unorm, plane);
        let cr = texture(d, "Cr", cw, ch, wgpu::TextureFormat::R8Unorm, plane);
        let rgb = texture(
            d,
            "RGB",
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let rgb = view(&rgb);
        let convert_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("convert"),
            layout: &self.convert_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view(&y)) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view(&cb)) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view(&cr)) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: self.convert_params.as_entire_binding() },
            ],
        });
        let scale_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scale"),
            layout: &self.scale_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&rgb) },
                wgpu::BindGroupEntry { binding: 1, resource: self.scale_params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let params = ConvertParams {
            size: [width as f32, height as f32],
            gray: if chroma == Chroma::Gray { 1.0 } else { 0.0 },
            _pad: 0.0,
        };
        queue.write_buffer(&self.convert_params, 0, bytemuck::bytes_of(&params));
        Video { width, height, chroma, y, cb, cr, rgb, convert_group, scale_group, dirty: false }
    }

    /// Refresh the native RGB texture only when source planes change.
    pub fn convert(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some(video) = self.video.as_mut().filter(|v| v.dirty) else { return };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("convert"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &video.rgb,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.convert_pipeline);
        pass.set_bind_group(0, &video.convert_group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        video.dirty = false;
    }

    /// Prepare scaling parameters before queue submission and report whether a frame exists.
    pub fn prepare(&self, queue: &wgpu::Queue, view: View, light: f32) -> bool {
        self.write_params(queue, &self.scale_params, view, light)
    }

    /// Give secondary targets such as previews a separate parameter binding.
    pub fn scale_group(&self, device: &wgpu::Device, params: &wgpu::Buffer) -> Option<wgpu::BindGroup> {
        let v = self.video.as_ref()?;
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scale"),
            layout: &self.scale_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&v.rgb) },
                wgpu::BindGroupEntry { binding: 1, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        }))
    }

    /// Write scaling uniforms for an available source frame.
    fn write_params(&self, queue: &wgpu::Queue, params: &wgpu::Buffer, view: View, light: f32) -> bool {
        let Some(v) = self.video.as_ref() else { return false };
        if view.w == 0 || view.h == 0 {
            return false;
        }
        let (src, dst) = ((v.width, v.height), (view.w, view.h));
        let mode = if src == dst {
            0
        } else if dst.0 < src.0 {
            1
        } else if self.sharp {
            2
        } else {
            3
        };
        let scale = ScaleParams {
            src: [v.width as f32, v.height as f32],
            dst: [view.w as f32, view.h as f32],
            origin: [view.x as f32, view.y as f32],
            mode,
            light,
        };
        queue.write_buffer(params, 0, bytemuck::bytes_of(&scale));
        true
    }

    /// Render the video into the requested viewport.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, view: View, target: (u32, u32)) {
        let Some(v) = self.video.as_ref() else { return };
        self.draw_with(pass, &v.scale_group, view, target);
    }

    /// Refresh only the affected area of a persistent target.
    pub fn redraw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view: View,
        light: f32,
        drawn: &mut Option<Drawn>,
    ) {
        let fresh = self.take_fresh();
        let Some(v) = self.video.as_ref() else { return };
        let key = (view, light.to_bits(), self.generation, self.sharp);
        let whole = *drawn != Some(key) || fresh == Fresh::All;
        let rows = match fresh {
            _ if whole => vec![(0, size.1)],
            Fresh::Rows(rows) => window_rows(&rows, v.height, view),
            Fresh::All => unreachable!(),
        };
        *drawn = Some(key);
        if rows.is_empty() {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("image"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if whole { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load },
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        self.draw_rows(&mut pass, &v.scale_group, view, size, &rows);
    }

    /// Draw with the supplied scaling bind group.
    fn draw_with(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup, view: View, target: (u32, u32)) {
        self.draw_rows(pass, group, view, target, &[(0, target.1)]);
    }

    /// Limit drawing to a half-open range of destination rows.
    fn draw_rows(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        group: &wgpu::BindGroup,
        view: View,
        target: (u32, u32),
        rows: &[(u32, u32)],
    ) {
        let (w, h) = target;
        let (x, y) = (view.x.min(w - 1), view.y.min(h - 1));
        let (vw, bottom) = (view.w.min(w - x), (view.y + view.h).min(h));
        pass.set_viewport(view.x as f32, view.y as f32, view.w as f32, view.h as f32, 0.0, 1.0);
        pass.set_pipeline(&self.scale_pipeline);
        pass.set_bind_group(0, group, &[]);
        for &(top, end) in rows {
            let (top, end) = (top.max(y), end.min(bottom));
            if top < end {
                pass.set_scissor_rect(x, top, vw.max(1), end - top);
                pass.draw(0..3, 0..1);
            }
        }
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, w, h);
    }
}

/// Include neighboring rows touched by chroma interpolation and scaling filters.
const ROWS_AROUND: u32 = 5;

/// Map a source row interval to affected destination pixels.
fn window_rows(rows: &[(u32, u32)], height: u32, view: View) -> Vec<(u32, u32)> {
    let k = view.h as f64 / height.max(1) as f64;
    let out: Vec<(u32, u32)> = rows
        .iter()
        .filter(|(top, bottom)| top < bottom)
        .map(|&(top, bottom)| {
            let top = (top.saturating_sub(ROWS_AROUND) as f64 * k).floor() as u32;
            let bottom = ((bottom + ROWS_AROUND) as f64 * k).ceil() as u32 + 1;
            (view.y + top.saturating_sub(1), view.y + bottom.min(view.h))
        })
        .collect();
    merge(out)
}

/// Sort and merge adjacent or overlapping strips.
fn merge(mut rows: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    rows.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(rows.len());
    for (top, bottom) in rows {
        match merged.last_mut() {
            Some(last) if top <= last.1 => last.1 = last.1.max(bottom),
            _ => merged.push((top, bottom)),
        }
    }
    merged
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pub adapter: String,
    video: VideoPipeline,
    egui: egui_wgpu::Renderer,
    /// Defer egui texture releases until after rendering.
    egui_free: Vec<egui::TextureId>,
    /// Allocate a live preview only while the UI needs it.
    thumb: Option<Thumbnail>,
    /// Scheduled window captures for tests.
    screenshots: Vec<Shot>,
    /// Optional window-sized cache for sharp enlargement.
    picture: Option<Picture>,
}

/// Keep a persistent scaled image so changes can be redrawn in bands.
struct Picture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    drawn: Option<Drawn>,
}

/// Track viewport, brightness and source generation to detect cache invalidation.
pub type Drawn = (View, u32, u64, bool);

/// Refresh the live egui preview through its own scaling pass.
struct Thumbnail {
    size: (u32, u32),
    /// Output texture registered with egui.
    view: wgpu::TextureView,
    params: wgpu::Buffer,
    /// Bind group and source texture generation.
    group: Option<(u64, wgpu::BindGroup)>,
    id: egui::TextureId,
}

impl Picture {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: (u32, u32)) -> Picture {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let texture = texture(device, "image", size.0, size.1, format, usage);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Picture { texture, view, size, drawn: None }
    }
}

/// Output path, capture deadline and video requirement for a test snapshot.
struct Shot {
    path: std::path::PathBuf,
    at: std::time::Instant,
    picture: bool,
}

/// Set `BLUEKVM_SCREENSHOT=window.ppm` to capture after six seconds with video. Use `a.ppm@4,b.ppm@9.5` for
/// explicit deadlines even without video.
fn screenshots() -> Vec<Shot> {
    let Some(spec) = std::env::var_os("BLUEKVM_SCREENSHOT") else { return Vec::new() };
    let start = std::time::Instant::now();
    let mut shots: Vec<Shot> = spec
        .to_string_lossy()
        .split(',')
        .filter(|item| !item.is_empty())
        .map(|item| match item.rsplit_once('@').map(|(path, s)| (path, s.parse::<f64>())) {
            Some((path, Ok(seconds))) => {
                Shot { path: path.into(), at: start + std::time::Duration::from_secs_f64(seconds), picture: false }
            }
            _ => Shot { path: item.into(), at: start + std::time::Duration::from_secs(6), picture: true },
        })
        .collect();
    shots.sort_by_key(|s| s.at);
    shots
}

/// Vulkan drivers for proprietary NVIDIA and Mesa NVK.
#[cfg(target_os = "linux")]
const NVIDIA_DRIVERS: &str = "*nvidia*,*nouveau*";

/// Respect explicit Vulkan driver and GPU selection variables.
#[cfg(target_os = "linux")]
const GPU_VARS: [&str; 7] = [
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "VK_LOADER_DRIVERS_SELECT",
    "VK_LOADER_DRIVERS_DISABLE",
    "MESA_VK_DEVICE_SELECT",
    "DRI_PRIME",
    "__NV_PRIME_RENDER_OFFLOAD",
];

/// Whether NVIDIA drivers should be excluded to preserve runtime suspend.
static NVIDIA_ASLEEP: AtomicBool = AtomicBool::new(false);

/// Avoid loading a driver that would wake a sleeping discrete GPU on Linux.
///
/// # Safety
///
/// This mutates the process environment and must run before other threads start.
#[cfg(target_os = "linux")]
pub unsafe fn keep_nvidia_asleep() {
    if GPU_VARS.iter().any(|v| std::env::var_os(v).is_some())
        || !wakes_for_nothing(&pci_gpus(Path::new("/sys/bus/pci/devices")))
    {
        return;
    }
    unsafe { std::env::set_var("VK_LOADER_DRIVERS_DISABLE", NVIDIA_DRIVERS) };
    NVIDIA_ASLEEP.store(true, Ordering::Relaxed);
}

/// PCI graphics device.
#[cfg(target_os = "linux")]
struct PciGpu {
    nvidia: bool,
    /// Bound kernel driver, if any.
    driver: String,
    /// Runtime power management state.
    asleep: bool,
}

/// Read PCI display class devices from sysfs without probing the graphics driver.
#[cfg(target_os = "linux")]
fn pci_gpus(devices: &Path) -> Vec<PciGpu> {
    let Ok(dir) = std::fs::read_dir(devices) else { return Vec::new() };
    let read = |dev: &Path, file: &str| std::fs::read_to_string(dev.join(file)).unwrap_or_default().trim().to_owned();
    dir.flatten()
        .map(|entry| entry.path())
        .filter(|dev| read(dev, "class").starts_with("0x03"))
        .map(|dev| PciGpu {
            nvidia: read(&dev, "vendor") == "0x10de",
            driver: std::fs::read_link(dev.join("driver"))
                .ok()
                .and_then(|link| Some(link.file_name()?.to_string_lossy().into_owned()))
                .unwrap_or_default(),
            asleep: matches!(read(&dev, "power/runtime_status").as_str(), "suspended" | "suspending"),
        })
        .collect()
}

/// Skip NVIDIA only if all such adapters are asleep and another GPU is available.
#[cfg(target_os = "linux")]
fn wakes_for_nothing(gpus: &[PciGpu]) -> bool {
    gpus.iter().any(|g| g.nvidia)
        && gpus.iter().all(|g| !g.nvidia || g.asleep)
        && gpus.iter().any(|g| matches!(g.driver.as_str(), "i915" | "xe" | "amdgpu"))
}

/// Create the window surface and select an adapter from the requested backends.
fn open(
    window: &sdl3::video::Window,
    backends: wgpu::Backends,
) -> Result<(wgpu::Surface<'static>, wgpu::Adapter), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
    });
    let target =
        unsafe { wgpu::SurfaceTargetUnsafe::from_display_and_window(window, window) }.map_err(|e| e.to_string())?;
    let surface = unsafe { instance.create_surface_unsafe(target) }.map_err(|e| e.to_string())?;
    // Prefer integrated graphics for lower battery use.
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .map_err(|e| e.to_string())?;
    Ok((surface, adapter))
}

impl Renderer {
    /// The window must outlive the renderer.
    pub fn new(window: &sdl3::video::Window) -> Result<Renderer, String> {
        let backends = wgpu::Backends::from_env().unwrap_or_default();
        let without_gl = backends - wgpu::Backends::GL;
        // Try Linux without GL first because EGL can probe every GPU on startup.
        let found = if cfg!(target_os = "linux") && !without_gl.is_empty() && without_gl != backends {
            open(window, without_gl).ok()
        } else {
            None
        };
        let (surface, adapter) = match found {
            Some(found) => found,
            None => open(window, backends)?,
        };
        let info = adapter.get_info();
        if NVIDIA_ASLEEP.load(Ordering::Relaxed) && info.device_type == wgpu::DeviceType::Cpu {
            log::warn!(
                "The integrated GPU cannot draw to this window. Using CPU rendering. Check X11 DRI3 support or try VK_LOADER_DRIVERS_SELECT='*nvidia*' bluekvm"
            );
        }
        let name = format!("{} ({:?}, {})", info.name, info.backend, info.driver_info);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("bluekvm"),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;

        let caps = surface.get_capabilities(&adapter);
        // Use a non-sRGB surface to preserve video and egui pixel values.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
            .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
            .unwrap_or(caps.formats[0]);
        // Mailbox presents the latest frame without queuing older frames.
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };
        let (w, h) = window.size_in_pixels();
        let screenshots = screenshots();
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if !screenshots.is_empty() {
            usage |= wgpu::TextureUsages::COPY_SRC;
        }
        // Use the cached texture only if the surface accepts copies.
        let copy = caps.usages.contains(wgpu::TextureUsages::COPY_DST);
        if copy {
            usage |= wgpu::TextureUsages::COPY_DST;
        }
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            width: w.max(1),
            height: h.max(1),
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        let asleep = NVIDIA_ASLEEP.load(Ordering::Relaxed).then_some(", NVIDIA asleep with drivers unloaded");
        log::info!("GPU: {name}, {format:?}, {present_mode:?}{}", asleep.unwrap_or_default());
        let video = VideoPipeline::new(&device, format);
        let egui = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
        let picture = copy.then(|| Picture::new(&device, format, (w.max(1), h.max(1))));
        Ok(Renderer {
            surface,
            device,
            queue,
            config,
            adapter: name,
            video,
            egui,
            egui_free: Vec::new(),
            thumb: None,
            screenshots,
            picture,
        })
    }

    /// Expose a live egui video texture of the requested size.
    pub fn thumbnail(&mut self, size: Option<(u32, u32)>) -> Option<egui::TextureId> {
        let Some(size) = size.filter(|(w, h)| *w > 0 && *h > 0) else {
            if let Some(old) = self.thumb.take() {
                self.egui_free.push(old.id);
            }
            return None;
        };
        if let Some(thumb) = self.thumb.as_ref().filter(|t| t.size == size) {
            return Some(thumb.id);
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = texture(&self.device, "thumbnail", size.0, size.1, self.config.format, usage);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let filter = wgpu::FilterMode::Linear;
        let id = match self.thumb.take() {
            Some(old) => {
                self.egui.update_egui_texture_from_wgpu_texture(&self.device, &view, filter, old.id);
                old.id
            }
            None => self.egui.register_native_texture(&self.device, &view, filter),
        };
        let params = uniform_buffer(&self.device, "thumbnail", size_of::<ScaleParams>());
        self.thumb = Some(Thumbnail { size, view, params, group: None, id });
        Some(id)
    }

    /// Scale the RGB preview before egui samples it.
    fn draw_thumbnail(&mut self, encoder: &mut wgpu::CommandEncoder, light: f32) {
        let Some(thumb) = self.thumb.as_mut() else { return };
        let view = View { x: 0, y: 0, w: thumb.size.0, h: thumb.size.1 };
        if !self.video.write_params(&self.queue, &thumb.params, view, light) {
            return;
        }
        let generation = self.video.generation;
        if thumb.group.as_ref().is_none_or(|(g, _)| *g != generation) {
            thumb.group = self.video.scale_group(&self.device, &thumb.params).map(|group| (generation, group));
        }
        let Some((_, group)) = thumb.group.as_ref() else { return };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("thumbnail"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &thumb.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        self.video.draw_with(&mut pass, group, view, thumb.size);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) != (self.config.width, self.config.height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Current source dimensions, if initialized.
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        self.video.frame_size()
    }

    /// Upload the frame strips or request a full replacement.
    pub fn upload(&mut self, frame: &Frame) -> bool {
        self.video.upload(&self.device, &self.queue, frame)
    }

    /// Toggle bicubic enlargement or bilinear sampling.
    pub fn set_sharp(&mut self, sharp: bool) {
        self.video.sharp = sharp;
    }

    /// Apply egui texture updates before drawing and release old textures afterward.
    pub fn egui_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, images) in &delta.set {
            for image in images {
                self.egui.update_texture(&self.device, &self.queue, *id, image);
            }
        }
        self.egui_free.extend(delta.free.iter().copied());
    }

    /// Composite optional video with the requested brightness and UI primitives.
    pub fn render(
        &mut self,
        view: Option<View>,
        light: f32,
        egui: &[egui::ClippedPrimitive],
        fresh: bool,
        pixels_per_point: f32,
    ) -> Result<(), String> {
        let output = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return Ok(()); // Retry on the next event after a resize.
            }
            other => return Err(format!("{other:?}")),
        };
        let target = output.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("window") });
        self.video.convert(&mut encoder);
        self.draw_thumbnail(&mut encoder, light);
        let screen = ScreenDescriptor { size_in_pixels: [self.config.width, self.config.height], pixels_per_point };
        if fresh {
            self.egui.update_buffers(&self.device, &self.queue, &mut encoder, egui, &screen);
        }
        let view = view.filter(|v| self.video.prepare(&self.queue, *v, light));
        let copied = view.is_some_and(|v| self.draw_picture(&mut encoder, &output.texture, v, light));
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("window"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: if copied { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::BLACK) },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            if let Some(view) = view.filter(|_| !copied) {
                self.video.draw(&mut pass, view, (self.config.width, self.config.height));
            }
            self.egui.render(&mut pass, egui, &screen);
        }
        let due = self
            .screenshots
            .first()
            .is_some_and(|s| std::time::Instant::now() >= s.at && (view.is_some() || !s.picture));
        let shot = due.then(|| copy_out(&self.device, &mut encoder, &output.texture, self.size()));
        self.queue.submit([encoder.finish()]);
        self.queue.present(output);
        if let Some((buffer, bytes_per_row)) = shot {
            self.save_screenshot(&buffer, bytes_per_row);
        }
        for id in self.egui_free.drain(..) {
            self.egui.free_texture(&id);
        }
        Ok(())
    }

    /// Cache sharp enlargement and update the bands affected by new source rows.
    fn draw_picture(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::Texture,
        view: View,
        light: f32,
    ) -> bool {
        let size = (self.config.width, self.config.height);
        let Some(picture) = self.picture.as_mut() else {
            self.video.take_fresh();
            return false;
        };
        if !self.video.sharp || self.video.frame_size().is_none_or(|(w, h)| view.w <= w && view.h <= h) {
            // Render native size, reductions and efficient scaling directly to avoid an extra window-sized
            // copy.
            self.video.take_fresh();
            picture.drawn = None;
            return false;
        }
        if picture.size != size {
            *picture = Picture::new(&self.device, self.config.format, size);
        }
        self.video.redraw(encoder, &picture.view, size, view, light, &mut picture.drawn);
        let whole = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
        encoder.copy_texture_to_texture(picture.texture.as_image_copy(), output.as_image_copy(), whole);
        true
    }

    /// Next test capture deadline independent of incoming video.
    pub fn next_screenshot(&self) -> Option<std::time::Instant> {
        self.screenshots.first().filter(|s| !s.picture).map(|s| s.at)
    }

    /// Write the rendered window as an RGB PPM image.
    fn save_screenshot(&mut self, buffer: &wgpu::Buffer, bytes_per_row: u32) {
        if self.screenshots.is_empty() {
            return;
        }
        let path = self.screenshots.remove(0).path;
        let bgra = self.config.format == wgpu::TextureFormat::Bgra8Unorm;
        let size = self.size();
        match read_rgb(&self.device, buffer, bytes_per_row, size, bgra) {
            Some(rgb) => match write_ppm(&path, size, &rgb) {
                Ok(()) => log::info!("window capture: {}", path.display()),
                Err(e) => log::warn!("failed to save window capture: {e}"),
            },
            None => log::warn!("could not read window capture"),
        }
    }
}

/// Copy the texture to a readable buffer and return its padded row stride.
pub fn copy_out(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    size: (u32, u32),
) -> (wgpu::Buffer, u32) {
    let (w, h) = size;
    let bytes_per_row = (w * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("screenshot"),
        size: (bytes_per_row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    (buffer, bytes_per_row)
}

/// Remove row padding and convert BGRA or RGBA to packed RGB.
pub fn read_rgb(
    device: &wgpu::Device,
    buffer: &wgpu::Buffer,
    bytes_per_row: u32,
    size: (u32, u32),
    bgra: bool,
) -> Option<Vec<u8>> {
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let data = slice.get_mapped_range().ok()?;
    let (w, h) = (size.0 as usize, size.1 as usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for row in 0..h {
        let line = &data[row * bytes_per_row as usize..][..w * 4];
        for px in line.as_chunks::<4>().0 {
            rgb.extend_from_slice(&if bgra { [px[2], px[1], px[0]] } else { [px[0], px[1], px[2]] });
        }
    }
    Some(rgb)
}

pub fn write_ppm(path: &std::path::Path, (w, h): (u32, u32), rgb: &[u8]) -> std::io::Result<()> {
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    ppm.extend_from_slice(rgb);
    std::fs::write(path, ppm)
}

#[cfg(test)]
mod rows_tests {
    use super::*;

    #[test]
    fn window_rows_cover_new_rows_with_margin() {
        // Scale 1080 rows to 1620 with a 90-pixel vertical offset.
        let view = View { x: 0, y: 90, w: 2880, h: 1620 };
        let rows = window_rows(&[(160, 176)], 1080, view);
        assert_eq!(rows.len(), 1);
        let (top, bottom) = rows[0];
        assert!(top < 90 + ((160 - ROWS_AROUND) as f64 * 1.5) as u32, "{rows:?}");
        assert!(bottom > 90 + ((176 + ROWS_AROUND) as f64 * 1.5) as u32, "{rows:?}");
        assert!(bottom - top < 50, "strip only: {rows:?}");
    }

    #[test]
    fn window_rows_merge_and_clamp() {
        let view = View { x: 0, y: 0, w: 1440, h: 810 };
        // Merge neighboring bands and clip to the image.
        let rows = window_rows(&[(1064, 1080), (0, 16), (16, 32), (500, 516)], 1080, view);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(rows[0].0, 0);
        assert_eq!(rows[2].1, 810);
        assert!(rows.windows(2).all(|w| w[0].1 < w[1].0), "{rows:?}");
        assert!(window_rows(&[], 1080, view).is_empty());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn gpu(nvidia: bool, driver: &str, asleep: bool) -> PciGpu {
        PciGpu { nvidia, driver: driver.into(), asleep }
    }

    #[test]
    fn nvidia_sleeps_while_another_gpu_draws() {
        let intel = || gpu(false, "i915", false);
        assert!(wakes_for_nothing(&[intel(), gpu(true, "nvidia", true)]), "laptop with Intel and sleeping NVIDIA");
        assert!(
            wakes_for_nothing(&[gpu(false, "amdgpu", false), gpu(true, "nouveau", true)]),
            "AMD and NVIDIA with nouveau"
        );
        assert!(!wakes_for_nothing(&[intel(), gpu(true, "nvidia", false)]), "NVIDIA already awake");
        let two = [intel(), gpu(true, "nvidia", true), gpu(true, "nvidia", false)];
        assert!(!wakes_for_nothing(&two), "One of two NVIDIA GPUs is awake");
        assert!(!wakes_for_nothing(&[gpu(true, "nvidia", true)]), "Only NVIDIA available");
        assert!(!wakes_for_nothing(&[gpu(false, "", false), gpu(true, "nvidia", true)]), "Intel driver missing");
        assert!(!wakes_for_nothing(&[intel()]), "No NVIDIA GPU");
    }

    #[test]
    fn gpus_from_sysfs() {
        let root = std::env::temp_dir().join(format!("bluekvm-pci-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let device = |name: &str, class: &str, vendor: &str, driver: &str, status: &str| {
            let dev = root.join(name);
            std::fs::create_dir_all(dev.join("power")).unwrap();
            std::fs::write(dev.join("class"), format!("{class}\n")).unwrap();
            std::fs::write(dev.join("vendor"), format!("{vendor}\n")).unwrap();
            std::fs::write(dev.join("power/runtime_status"), format!("{status}\n")).unwrap();
            std::os::unix::fs::symlink(format!("../../../bus/pci/drivers/{driver}"), dev.join("driver")).unwrap();
        };
        device("0000:00:02.0", "0x030000", "0x8086", "i915", "active");
        // Laptop NVIDIA GPUs may use PCI class 0x0302 for 3D controllers.
        device("0000:01:00.0", "0x030200", "0x10de", "nvidia", "suspended");
        device("0000:00:14.0", "0x0c0330", "0x8086", "xhci_hcd", "active");
        let mut gpus = pci_gpus(&root);
        gpus.sort_by_key(|g| g.nvidia);
        let found: Vec<_> = gpus.iter().map(|g| (g.nvidia, g.driver.as_str(), g.asleep)).collect();
        assert_eq!(found, [(false, "i915", false), (true, "nvidia", true)], "USB controller is not a GPU");
        assert!(wakes_for_nothing(&gpus));
        std::fs::remove_dir_all(&root).unwrap();
    }
}

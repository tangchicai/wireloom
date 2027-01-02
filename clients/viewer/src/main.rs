#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod forza_hud;

use std::path::PathBuf;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::Parser;
use tokio::sync::mpsc as tokio_mpsc;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId};
use wireloom_daemon::{IpcClient, default_socket_path};
use wireloom_proto::ipc::v1::{
    Request, ScreenShareActionRequest, event as ipc_event, request, response,
};
use wireloom_video::{FrameMeta, FrameRingReader, PixelFormat, default_frame_shm_path};

/// WGSL dual-mode GPU presenter:
/// - mode = 0: crisp idle dark studio pattern
/// - mode = 1: hardware BT.709 NV12 (Y R8Unorm + UV Rg8Unorm) -> RGB on GPU
/// - mode = 2: direct RGBA8 texture presentation
///
/// Preserves exact aspect ratio at 1:1 physical pixels on 4K 1.50x fractional Wayland displays.
const VIDEO_WGSL: &str = r#"
struct Uniforms {
    scale_xy: vec2<f32>,
    mode: u32,
    tick: u32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_y: texture_2d<f32>;
@group(0) @binding(3) var tex_uv: texture_2d<f32>;
@group(0) @binding(4) var tex_rgba: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0)
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0)
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    out.uv = uvs[idx];
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let centered = (in.uv - vec2<f32>(0.5, 0.5)) / u.scale_xy + vec2<f32>(0.5, 0.5);
    if (centered.x < 0.0 || centered.x > 1.0 || centered.y < 0.0 || centered.y > 1.0) {
        return vec4<f32>(0.035, 0.045, 0.065, 1.0);
    }

    if (u.mode == 1u) {
        // BT.709 studio-range NV12 -> RGB conversion directly on GPU
        let y_raw = textureSample(tex_y, samp, centered).r;
        let uv_raw = textureSample(tex_uv, samp, centered).rg;
        let y = max(0.0, (y_raw - 0.062745) * 1.164383);
        let cb = uv_raw.x - 0.5;
        let cr = uv_raw.y - 0.5;
        let r = clamp(y + 1.792741 * cr, 0.0, 1.0);
        let g = clamp(y - 0.213249 * cb - 0.532909 * cr, 0.0, 1.0);
        let b = clamp(y + 2.112402 * cb, 0.0, 1.0);
        return vec4<f32>(r, g, b, 1.0);
    }

    if (u.mode == 2u) {
        return textureSample(tex_rgba, samp, centered);
    }

    // Idle studio waiting screen with subtle horizontal cyan scan pulse
    let gx = floor(centered.x * 24.0);
    let gy = floor(centered.y * 14.0);
    let checker = ((u32(gx) + u32(gy)) & 1u);
    let base = select(vec3<f32>(0.055, 0.072, 0.102), vec3<f32>(0.068, 0.088, 0.125), checker == 1u);
    let phase = fract(f32(u.tick) * 0.008);
    let band = exp(-abs(centered.x - phase) * 28.0) * 0.18;
    return vec4<f32>(base + vec3<f32>(0.05, 0.45, 0.55) * band, 1.0);
}
"#;

#[derive(Debug, Parser)]
#[command(
    name = "wireloom-viewer",
    version,
    about = "Independent pure-Wayland / native GPU low-latency screen-share viewer for WireLoom"
)]
struct Args {
    /// Path to wireloomd AF_UNIX IPC socket
    #[arg(long, env = "WIRELOOM_SOCKET")]
    socket: Option<PathBuf>,

    /// Optional direct path to shared-memory video frame ring (auto-negotiated via IPC by default)
    #[arg(long)]
    shm: Option<PathBuf>,

    /// Optional hex NodeId of specific sharer peer to watch
    #[arg(long)]
    peer: Option<String>,

    /// Do not automatically send `watch` / `stop_watch` commands (attach passively to existing stream)
    #[arg(long)]
    passive: bool,

    /// Launch mode: "viewer" (default screen-share viewer) or "hud" (transparent Forza telemetry HUD)
    #[arg(long, default_value = "viewer")]
    mode: String,

    /// Optional path to Forza shared-memory telemetry ring (for --mode hud)
    #[arg(long)]
    forza_shm: Option<PathBuf>,

    /// HUD layout mode: "standard" | "compact" | "dual" (for --mode hud)
    #[arg(long, default_value = "standard")]
    hud_layout: String,

    /// HUD backdrop opacity 0.25..1.0 (for --mode hud)
    #[arg(long, default_value_t = 0.85)]
    hud_opacity: f32,

    /// Start HUD in click-through locked mode (for --mode hud; press Ctrl+Alt+L / L to toggle)
    #[arg(long)]
    hud_locked: bool,

    /// Show Track Mini-Map inside Standard & Dual PK HUD layouts: "true" | "false"
    #[arg(long, default_value = "true")]
    hud_minimap: String,

    /// Reset persisted HUD window position and size to defaults on launch
    #[arg(long)]
    hud_reset_pos: bool,

    /// Verify WGSL shader & SHM reader configuration and exit without creating a window
    #[arg(long)]
    check: bool,
}

#[derive(Clone, Debug, Default)]
struct LiveHudState {
    connected: bool,
    watch_ready: bool,
    status_note: String,
    shm_path: Option<PathBuf>,
    video_bitrate_kbps: u32,
    video_fps: f32,
    rtt_ms: u32,
    effective_mtu: u32,
    loss_percent: f32,
    fec_percent: f32,
    zero_copy_active: bool,
}

enum IpcCommand {
    RequestPli,
    StopAndExit,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UniformBytes {
    scale_x: f32,
    scale_y: f32,
    mode: u32,
    tick: u32,
}

impl UniformBytes {
    fn as_bytes(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&self.scale_x.to_le_bytes());
        out[4..8].copy_from_slice(&self.scale_y.to_le_bytes());
        out[8..12].copy_from_slice(&self.mode.to_le_bytes());
        out[12..16].copy_from_slice(&self.tick.to_le_bytes());
        out
    }
}

struct GpuPresenter {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    tex_y: wgpu::Texture,
    tex_uv: wgpu::Texture,
    tex_rgba: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    video_w: u32,
    video_h: u32,
    active_mode: u32,
    backend_label: String,
}

impl GpuPresenter {
    fn new(window: Arc<Window>) -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
            ..Default::default()
        });
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("create_surface failed: {e}"))?;

        let adapter = pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .map_err(|e| format!("no compatible GPU adapter found: {e}"))?;

        let info = adapter.get_info();
        let backend_label = format!("{:?}/{}", info.backend, info.name);

        let phys = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        // Explicitly prefer standard 8-bit swapchain formats (zero extra device features required);
        // avoids selecting Rgba16Unorm on modern HDR/10-bit/16-bit Wayland displays (e.g. Intel Xe/285K),
        // which would require FeaturesWGPU::TEXTURE_FORMAT_16BIT_NORM.
        const PREFERRED_FORMATS: &[wgpu::TextureFormat] = &[
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Rgb10a2Unorm,
        ];
        let format = PREFERRED_FORMATS
            .iter()
            .copied()
            .find(|f| caps.formats.contains(f))
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| "surface reported zero texture formats".to_string())?;

        let mut required_features = wgpu::Features::empty();
        if matches!(
            format,
            wgpu::TextureFormat::Rgba16Unorm | wgpu::TextureFormat::Rg16Unorm
        ) && adapter
            .features()
            .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        {
            required_features |= wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;
        }

        let (device, queue) = pollster_block(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("wireloom-viewer-device"),
            required_features,
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| format!("request_device failed: {e}"))?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else {
            wgpu::PresentMode::Fifo
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: phys.width.max(1),
            height: phys.height.max(1),
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wireloom-video-shader"),
            source: wgpu::ShaderSource::Wgsl(VIDEO_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("video-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                texture_entry(3),
                texture_entry(4),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("video-pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("video-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("video-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("video-uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let (tex_y, tex_uv, tex_rgba) = create_video_textures(&device, 2, 2);
        let bind_group = build_bind_group(
            &device,
            &bind_group_layout,
            &uniform_buf,
            &sampler,
            &tex_y,
            &tex_uv,
            &tex_rgba,
        );

        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            bind_group_layout,
            sampler,
            uniform_buf,
            tex_y,
            tex_uv,
            tex_rgba,
            bind_group,
            video_w: 2,
            video_h: 2,
            active_mode: 0,
            backend_label,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    fn upload_frame(&mut self, meta: FrameMeta, data: &[u8]) {
        let w = meta.width.max(2);
        let h = meta.height.max(2);
        if w != self.video_w || h != self.video_h {
            let (ty, tuv, trgba) = create_video_textures(&self.device, w, h);
            self.bind_group = build_bind_group(
                &self.device,
                &self.bind_group_layout,
                &self.uniform_buf,
                &self.sampler,
                &ty,
                &tuv,
                &trgba,
            );
            self.tex_y = ty;
            self.tex_uv = tuv;
            self.tex_rgba = trgba;
            self.video_w = w;
            self.video_h = h;
        }

        match meta.pixel_format {
            PixelFormat::Nv12 => {
                let y_len = (w as usize) * (h as usize);
                let uv_w = (w / 2).max(1);
                let uv_h = (h / 2).max(1);
                let uv_len = (uv_w as usize) * (uv_h as usize) * 2;
                if data.len() >= y_len + uv_len {
                    self.queue.write_texture(
                        self.tex_y.as_image_copy(),
                        &data[..y_len],
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(w),
                            rows_per_image: Some(h),
                        },
                        wgpu::Extent3d {
                            width: w,
                            height: h,
                            depth_or_array_layers: 1,
                        },
                    );
                    self.queue.write_texture(
                        self.tex_uv.as_image_copy(),
                        &data[y_len..y_len + uv_len],
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(uv_w * 2),
                            rows_per_image: Some(uv_h),
                        },
                        wgpu::Extent3d {
                            width: uv_w,
                            height: uv_h,
                            depth_or_array_layers: 1,
                        },
                    );
                    self.active_mode = 1;
                }
            }
            PixelFormat::Rgba8 => {
                let expected = (w as usize) * (h as usize) * 4;
                if data.len() >= expected {
                    self.queue.write_texture(
                        self.tex_rgba.as_image_copy(),
                        &data[..expected],
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(w * 4),
                            rows_per_image: Some(h),
                        },
                        wgpu::Extent3d {
                            width: w,
                            height: h,
                            depth_or_array_layers: 1,
                        },
                    );
                    self.active_mode = 2;
                }
            }
        }
    }

    fn clear_frame(&mut self) {
        self.active_mode = 0;
    }

    fn render(&mut self, tick: u32) {
        let surf_aspect = (self.config.width as f32) / (self.config.height.max(1) as f32);
        let vid_aspect = if self.active_mode == 0 {
            surf_aspect
        } else {
            (self.video_w as f32) / (self.video_h.max(1) as f32)
        };
        let (scale_x, scale_y) = if surf_aspect > vid_aspect {
            (vid_aspect / surf_aspect, 1.0)
        } else {
            (1.0, surf_aspect / vid_aspect)
        };

        let u = UniformBytes {
            scale_x,
            scale_y,
            mode: self.active_mode,
            tick,
        };
        self.queue.write_buffer(&self.uniform_buf, 0, &u.as_bytes());

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            Err(_) => return,
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("video-render-enc"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("video-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.035,
                            g: 0.045,
                            b: 0.065,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        frame.present();
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn create_video_textures(
    device: &wgpu::Device,
    w: u32,
    h: u32,
) -> (wgpu::Texture, wgpu::Texture, wgpu::Texture) {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    let tex_y = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("video-y"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage,
        view_formats: &[],
    });
    let tex_uv = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("video-uv"),
        size: wgpu::Extent3d {
            width: (w / 2).max(1),
            height: (h / 2).max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg8Unorm,
        usage,
        view_formats: &[],
    });
    let tex_rgba = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("video-rgba"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage,
        view_formats: &[],
    });
    (tex_y, tex_uv, tex_rgba)
}

fn build_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    tex_y: &wgpu::Texture,
    tex_uv: &wgpu::Texture,
    tex_rgba: &wgpu::Texture,
) -> wgpu::BindGroup {
    let y_view = tex_y.create_view(&wgpu::TextureViewDescriptor::default());
    let uv_view = tex_uv.create_view(&wgpu::TextureViewDescriptor::default());
    let rgba_view = tex_rgba.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("video-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&y_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&uv_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&rgba_view),
            },
        ],
    })
}

fn pollster_block<F: std::future::Future>(fut: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("mini runtime");
    rt.block_on(fut)
}

struct ViewerApp {
    hud: Arc<Mutex<LiveHudState>>,
    cmd_tx: tokio_mpsc::UnboundedSender<IpcCommand>,
    explicit_shm: Option<PathBuf>,
    passive: bool,
    // Drop GPU/wgpu surface strictly BEFORE the Wayland Window to avoid EGL wl_display UAF SIGSEGV.
    gpu: Option<GpuPresenter>,
    window: Option<Arc<Window>>,
    shm_reader: Option<FrameRingReader>,
    opened_shm_path: Option<PathBuf>,
    frame_buf: Vec<u8>,
    last_meta: Option<FrameMeta>,
    last_title_update: Instant,
    tick: u32,
    frames_presented: u64,
    fps_window_start: Instant,
    fps_window_frames: u64,
    present_fps: f32,
}

impl ViewerApp {
    fn try_attach_shm(&mut self) {
        let (watch_ready, hud_shm) = {
            let h = self.hud.lock().expect("hud lock");
            (h.watch_ready, h.shm_path.clone())
        };
        // Avoid racing ahead of `wireloomd`'s `start_watch()` SHM reset on startup.
        if !self.passive && self.explicit_shm.is_none() && !watch_ready {
            return;
        }

        let desired = self
            .explicit_shm
            .clone()
            .or(hud_shm)
            .unwrap_or_else(default_frame_shm_path);

        if self.opened_shm_path.as_ref() == Some(&desired) && self.shm_reader.is_some() {
            return;
        }
        if let Ok(mut reader) = FrameRingReader::open(&desired) {
            if !self.passive && !reader.read_telemetry().watching {
                reader.skip_existing();
            }
            self.shm_reader = Some(reader);
            self.opened_shm_path = Some(desired);
        }
    }

    fn update_title_if_due(&mut self) {
        if self.last_title_update.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_title_update = Instant::now();

        let fps_dt = self.fps_window_start.elapsed().as_secs_f32();
        if fps_dt >= 0.5 {
            self.present_fps = (self.fps_window_frames as f32) / fps_dt;
            self.fps_window_start = Instant::now();
            self.fps_window_frames = 0;
        }

        let Some(win) = &self.window else { return };
        let hud = self.hud.lock().expect("hud lock").clone();
        let backend = self
            .gpu
            .as_ref()
            .map(|g| g.backend_label.as_str())
            .unwrap_or("GPU");
        let phys = win.inner_size();
        let scale = win.scale_factor();

        let title = if let Some(meta) = self.last_meta {
            let fmt = match meta.pixel_format {
                PixelFormat::Nv12 => "NV12",
                PixelFormat::Rgba8 => "RGBA8",
            };
            let mbps = hud.video_bitrate_kbps as f32 / 1000.0;
            let fps = if hud.video_fps > 0.5 {
                hud.video_fps
            } else {
                self.present_fps
            };
            format!(
                "WireLoom Viewer — {}x{} {} | {:.1} Mbps @ {:.1} fps | RTT {}ms | MTU {} | Loss {:.2}% | FEC {:.1}% | ZC:{} | {}x{}@{:.2}x ({})",
                meta.width,
                meta.height,
                fmt,
                mbps,
                fps,
                hud.rtt_ms,
                hud.effective_mtu,
                hud.loss_percent,
                hud.fec_percent,
                if hud.zero_copy_active { "ON" } else { "OFF" },
                phys.width,
                phys.height,
                scale,
                backend
            )
        } else {
            format!(
                "WireLoom Viewer — {} | {}x{}@{:.2}x ({}) [F:Full P:PLI Q:Quit]",
                if hud.status_note.is_empty() {
                    "Waiting for remote 50Mbps stream..."
                } else {
                    &hud.status_note
                },
                phys.width,
                phys.height,
                scale,
                backend
            )
        };
        win.set_title(&title);
    }
}

impl ApplicationHandler for ViewerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        #[allow(unused_mut)]
        let mut attrs = WindowAttributes::default()
            .with_title("WireLoom Viewer — Connecting to wireloomd...")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attrs = attrs.with_name("org.wireloom.viewer", "wireloom-viewer");
        }
        match event_loop.create_window(attrs) {
            Ok(w) => {
                let win = Arc::new(w);
                match GpuPresenter::new(win.clone()) {
                    Ok(gpu) => {
                        self.gpu = Some(gpu);
                        self.window = Some(win);
                    }
                    Err(e) => {
                        eprintln!("wireloom-viewer GPU init failed: {e}");
                        event_loop.exit();
                    }
                }
            }
            Err(e) => {
                eprintln!("wireloom-viewer failed to create Wayland/native window: {e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                let _ = self.cmd_tx.send(IpcCommand::StopAndExit);
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.resize(size.width, size.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        let _ = self.cmd_tx.send(IpcCommand::StopAndExit);
                        event_loop.exit();
                    }
                    Key::Named(NamedKey::F11) => {
                        if let Some(w) = &self.window {
                            let next = if w.fullscreen().is_some() {
                                None
                            } else {
                                Some(Fullscreen::Borderless(None))
                            };
                            w.set_fullscreen(next);
                        }
                    }
                    Key::Character(ref s) if s.eq_ignore_ascii_case("q") => {
                        let _ = self.cmd_tx.send(IpcCommand::StopAndExit);
                        event_loop.exit();
                    }
                    Key::Character(ref s) if s.eq_ignore_ascii_case("f") => {
                        if let Some(w) = &self.window {
                            let next = if w.fullscreen().is_some() {
                                None
                            } else {
                                Some(Fullscreen::Borderless(None))
                            };
                            w.set_fullscreen(next);
                        }
                    }
                    Key::Character(ref s) if s.eq_ignore_ascii_case("p") => {
                        let _ = self.cmd_tx.send(IpcCommand::RequestPli);
                    }
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                self.tick = self.tick.wrapping_add(1);
                self.try_attach_shm();
                if let Some(reader) = self.shm_reader.as_mut() {
                    if reader.current_seq() == 0 {
                        reader.reset_cursor();
                        if self.last_meta.take().is_some()
                            && let Some(gpu) = self.gpu.as_mut()
                        {
                            gpu.clear_frame();
                        }
                    } else if let Some(meta) = reader.read_latest_into(&mut self.frame_buf) {
                        if let Some(gpu) = self.gpu.as_mut() {
                            gpu.upload_frame(meta, &self.frame_buf);
                        }
                        self.last_meta = Some(meta);
                        self.frames_presented += 1;
                        self.fps_window_frames += 1;
                    }
                    // Also mirror SHM telemetry fallback if IPC event stream isn't connected.
                    let tel = reader.read_telemetry();
                    let mut h = self.hud.lock().expect("hud lock");
                    if !h.connected && tel.effective_mtu > 0 {
                        h.video_bitrate_kbps = tel.video_bitrate_kbps;
                        h.video_fps = tel.video_fps_x10 as f32 / 10.0;
                        h.effective_mtu = tel.effective_mtu;
                        h.loss_percent = tel.loss_x100 as f32 / 100.0;
                        h.fec_percent = tel.fec_x100 as f32 / 100.0;
                        h.zero_copy_active = tel.zero_copy_active;
                    }
                }
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.render(self.tick);
                }
                self.update_title_if_due();
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Release EGL/wgpu surface while Wayland display connection is still valid.
        self.gpu = None;
        self.window = None;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.try_attach_shm();
        if let Some(reader) = self.shm_reader.as_ref() {
            let cleared_while_showing = reader.current_seq() == 0 && self.last_meta.is_some();
            if reader.has_new_frame() || cleared_while_showing {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(4),
                ));
            } else {
                // No new frame in SHM yet: skip redundant GPU render passes!
                let poll = if self.last_meta.is_some() {
                    Duration::from_millis(8)
                } else {
                    Duration::from_millis(50)
                };
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + poll));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(100),
            ));
        }
        self.update_title_if_due();
    }
}

fn spawn_ipc_background(
    socket_path: PathBuf,
    target_peer_hex: Option<String>,
    passive: bool,
    hud: Arc<Mutex<LiveHudState>>,
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<IpcCommand>,
) -> std::thread::JoinHandle<()> {
    let (ready_tx, ready_rx) = std_mpsc::channel::<()>();
    let handle = std::thread::Builder::new()
        .name("wl-viewer-ipc".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("viewer tokio runtime");
            let _ = ready_tx.send(());
            rt.block_on(async move {
                let target_bytes = target_peer_hex
                    .as_deref()
                    .and_then(decode_hex_opt)
                    .unwrap_or_default();

                let mut client = match IpcClient::connect(
                    &socket_path,
                    "viewer",
                    env!("CARGO_PKG_VERSION"),
                    vec!["media".into()],
                )
                .await
                {
                    Ok(c) => c,
                    Err(e) => {
                        let mut h = hud.lock().expect("hud lock");
                        h.watch_ready = true;
                        h.status_note = format!("Daemon offline ({e}); watching local SHM");
                        return;
                    }
                };

                {
                    let mut h = hud.lock().expect("hud lock");
                    h.connected = true;
                    h.status_note = format!(
                        "Connected to wireloomd v{}",
                        client.hello_ack().daemon_version
                    );
                }

                let action = if passive { "status" } else { "watch" };
                if let Ok(resp) = client
                    .request(Request {
                        payload: Some(request::Payload::ScreenShareAction(
                            ScreenShareActionRequest {
                                action: action.into(),
                                target_node_id: target_bytes.clone(),
                                target_bitrate_mbps: 0,
                                target_fps: 0,
                                mtu_override: 0,
                            },
                        )),
                    })
                    .await
                    && resp.ok
                    && let Some(response::Payload::ScreenShareAction(sa)) = resp.payload
                {
                    let mut h = hud.lock().expect("hud lock");
                    h.effective_mtu = sa.negotiated_mtu;
                    h.zero_copy_active = sa.zero_copy_active;
                    if !sa.frame_shm_path.is_empty() {
                        h.shm_path = Some(PathBuf::from(sa.frame_shm_path));
                    }
                    h.status_note = format!(
                        "Watching (MTU {} | codec={})",
                        sa.negotiated_mtu, sa.codec
                    );
                }
                {
                    hud.lock().expect("hud lock").watch_ready = true;
                }

                let mut events_rx = client.take_event_receiver();
                loop {
                    tokio::select! {
                        cmd = cmd_rx.recv() => {
                            match cmd {
                                Some(IpcCommand::RequestPli) => {
                                    let _ = client.request(Request {
                                        payload: Some(request::Payload::ScreenShareAction(
                                            ScreenShareActionRequest {
                                                action: "pli".into(),
                                                target_node_id: target_bytes.clone(),
                                                target_bitrate_mbps: 0,
                                                target_fps: 0,
                                                mtu_override: 0,
                                            },
                                        )),
                                    }).await;
                                }
                                Some(IpcCommand::StopAndExit) | None => {
                                    // Always notify wireloomd to stop watching when the viewer window
                                    // closes so GUI "Watch / Stop Watch" buttons stay in sync on Windows/Linux/macOS.
                                    let _ = tokio::time::timeout(
                                        Duration::from_millis(800),
                                        client.request(Request {
                                            payload: Some(request::Payload::ScreenShareAction(
                                                ScreenShareActionRequest {
                                                    action: "stop_watch".into(),
                                                    target_node_id: vec![],
                                                    target_bitrate_mbps: 0,
                                                    target_fps: 0,
                                                    mtu_override: 0,
                                                },
                                            )),
                                        }),
                                    )
                                    .await;
                                    break;
                                }
                            }
                        }
                        ev_opt = async {
                            match &mut events_rx {
                                Some(rx) => rx.recv().await,
                                None => std::future::pending().await,
                            }
                        } => {
                            let Some(ev) = ev_opt else { break; };
                            if let Some(ipc_event::Payload::MediaTelemetry(t)) = ev.payload {
                                let mut h = hud.lock().expect("hud lock");
                                h.video_bitrate_kbps = t.video_bitrate_kbps;
                                h.video_fps = t.video_fps;
                                h.rtt_ms = t.rtt_ms;
                                h.effective_mtu = t.effective_mtu;
                                h.loss_percent = t.packet_loss_percent;
                                h.fec_percent = t.fec_overhead_percent;
                                h.zero_copy_active = t.zero_copy_active;
                            }
                        }
                    }
                }
            });
        })
        .expect("spawn viewer ipc thread");
    let _ = ready_rx.recv();
    handle
}

fn decode_hex_opt(s: &str) -> Option<Vec<u8>> {
    let trimmed = s.trim();
    if trimmed.is_empty() || !trimmed.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for i in (0..trimmed.len()).step_by(2) {
        let byte = u8::from_str_radix(&trimmed[i..i + 2], 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

fn main() {
    let args = Args::parse();
    let socket_path = args.socket.unwrap_or_else(default_socket_path);

    if args.check {
        let shm_path = args.shm.unwrap_or_else(default_frame_shm_path);
        println!(
            "wireloom-viewer check OK | pure-Wayland winit (X11 disabled) | wgpu BT.709 NV12/RGBA8 shader ({} bytes) | socket={} | shm={}",
            VIDEO_WGSL.len(),
            socket_path.display(),
            shm_path.display()
        );
        return;
    }

    if args.mode.eq_ignore_ascii_case("hud") {
        let show_minimap = !matches!(
            args.hud_minimap.trim().to_ascii_lowercase().as_str(),
            "false" | "0" | "off" | "no"
        );
        forza_hud::run_forza_hud(
            args.forza_shm,
            &args.hud_layout,
            args.hud_opacity,
            args.hud_locked,
            show_minimap,
            args.hud_reset_pos,
        );
        return;
    }

    let hud = Arc::new(Mutex::new(LiveHudState {
        status_note: "Connecting to wireloomd...".into(),
        shm_path: args.shm.clone(),
        ..Default::default()
    }));
    let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();

    let ipc_handle =
        spawn_ipc_background(socket_path, args.peer, args.passive, hud.clone(), cmd_rx);

    let event_loop = EventLoop::new().expect("create Wayland/native event loop");
    let mut app = ViewerApp {
        hud,
        cmd_tx: cmd_tx.clone(),
        explicit_shm: args.shm,
        passive: args.passive,
        window: None,
        gpu: None,
        shm_reader: None,
        opened_shm_path: None,
        frame_buf: Vec::new(),
        last_meta: None,
        last_title_update: Instant::now() - Duration::from_secs(1),
        tick: 0,
        frames_presented: 0,
        fps_window_start: Instant::now(),
        fps_window_frames: 0,
        present_fps: 0.0,
    };

    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("wireloom-viewer exited with error: {e}");
    }
    let _ = cmd_tx.send(IpcCommand::StopAndExit);
    drop(cmd_tx);
    drop(app);
    let _ = ipc_handle.join();
}

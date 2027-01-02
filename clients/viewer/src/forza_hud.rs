use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmic_text::{Align, Attrs, Buffer, Color as CtColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use serde::{Deserialize, Serialize};
use tiny_skia::{
    Color as SkColor, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke,
    Transform,
};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, ResizeDirection, Window, WindowAttributes, WindowId, WindowLevel};
use wireloom_forza::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot, ForzaGPoint,
    ForzaShmHeader, ForzaShmReader, ForzaTrackBounds, ForzaTrackPoint, car_class_to_str,
    default_forza_shm_path,
};

/// Fullscreen textured blit WGSL shader (premultiplied RGBA8 Pixmap -> transparent Wayland/Win32 surface).
const HUD_BLIT_WGSL: &str = r#"
@group(0) @binding(0) var hud_tex: texture_2d<f32>;
@group(0) @binding(1) var hud_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var p = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(p[idx], 0.0, 1.0);
    out.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(hud_tex, hud_samp, in.uv);
}
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudLayoutMode {
    Standard = 0,
    Compact = 1,
    DualPk = 2,
}

impl HudLayoutMode {
    fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "compact" | "mini" => Self::Compact,
            "dual" | "dual_pk" | "pk" => Self::DualPk,
            _ => Self::Standard,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Compact => "compact",
            Self::DualPk => "dual",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Standard => Self::Compact,
            Self::Compact => Self::DualPk,
            Self::DualPk => Self::Standard,
        }
    }

    fn default_size(self) -> (u32, u32) {
        match self {
            Self::Standard => (580, 214),
            Self::Compact => (540, 112),
            Self::DualPk => (600, 214),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HudSavedConfig {
    #[serde(default = "default_x")]
    x: i32,
    #[serde(default = "default_y")]
    y: i32,
    #[serde(default = "default_w")]
    width: u32,
    #[serde(default = "default_h")]
    height: u32,
    #[serde(default = "default_layout")]
    layout: String,
    #[serde(default = "default_opacity")]
    opacity: f32,
    #[serde(default = "default_true")]
    show_minimap: bool,
    #[serde(default)]
    locked: bool,
}

fn default_x() -> i32 { 48 }
fn default_y() -> i32 { 48 }
fn default_w() -> u32 { 580 }
fn default_h() -> u32 { 214 }
fn default_layout() -> String { "standard".to_string() }
fn default_opacity() -> f32 { 0.86 }
fn default_true() -> bool { true }

impl Default for HudSavedConfig {
    fn default() -> Self {
        Self {
            x: 48,
            y: 48,
            width: 580,
            height: 214,
            layout: default_layout(),
            opacity: default_opacity(),
            show_minimap: true,
            locked: false,
        }
    }
}

impl HudSavedConfig {
    fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("wireloom")
            .join("forza-hud.json")
    }

    fn load() -> Self {
        let p = Self::path();
        std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
enum HudUserEvent {
    ToggleLock,
    ToggleVisible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitZone {
    None,
    DragBar,
    BtnStd,
    BtnCompact,
    BtnDual,
    BtnMap,
    BtnOpDown,
    BtnOpUp,
    BtnLock,
    BtnClose,
    ResizeGrip,
}

#[derive(Clone, Copy, Debug)]
struct HitRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    zone: HitZone,
}

impl HitRect {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

struct HudGpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    tex_w: u32,
    tex_h: u32,
    tex_format: wgpu::TextureFormat,
}

impl HudGpu {
    fn new(window: Arc<Window>) -> Self {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
            ..Default::default()
        });
        let surface = instance.create_surface(window.clone()).expect("hud surface");
        let adapter = pollster_block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
        }))
        .expect("hud wgpu adapter");
        let (device, queue) =
            pollster_block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("hud wgpu device");

        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        const PREFERRED: &[wgpu::TextureFormat] = &[
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ];
        let format = PREFERRED
            .iter()
            .copied()
            .find(|f| caps.formats.contains(f))
            .unwrap_or(caps.formats[0]);

        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
        {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else {
            caps.alpha_modes[0]
        };

        let w = size.width.max(1);
        let h = size.height.max(1);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: w,
            height: h,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &config);

        let tex_format = if format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("forza-hud-blit-wgsl"),
            source: wgpu::ShaderSource::Wgsl(HUD_BLIT_WGSL.into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hud-samp"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud-pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud-pipe"),
            layout: Some(&layout),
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

        let (texture, bind_group) = Self::create_tex_and_bg(&device, &bgl, &sampler, tex_format, w, h);

        Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            bgl,
            sampler,
            texture,
            bind_group,
            tex_w: w,
            tex_h: h,
            tex_format,
        }
    }

    fn create_tex_and_bg(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        tex_format: wgpu::TextureFormat,
        w: u32,
        h: u32,
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud-pixmap-tex"),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: tex_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud-bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        (texture, bind_group)
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
            if self.tex_w != width || self.tex_h != height {
                let (tex, bg) = Self::create_tex_and_bg(
                    &self.device,
                    &self.bgl,
                    &self.sampler,
                    self.tex_format,
                    width,
                    height,
                );
                self.texture = tex;
                self.bind_group = bg;
                self.tex_w = width;
                self.tex_h = height;
            }
        }
    }

    fn present_pixmap(&mut self, pixmap: &Pixmap) {
        let pw = pixmap.width();
        let ph = pixmap.height();
        if pw != self.tex_w || ph != self.tex_h {
            self.resize(pw, ph);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixmap.data(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pw * 4),
                rows_per_image: Some(ph),
            },
            wgpu::Extent3d {
                width: pw,
                height: ph,
                depth_or_array_layers: 1,
            },
        );
        let Ok(frame) = self.surface.get_current_texture() else {
            return;
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud-rp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rp.set_pipeline(&self.pipeline);
            rp.set_bind_group(0, &self.bind_group, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
        frame.present();
    }
}

fn pollster_block_on<F: std::future::Future>(fut: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("hud tokio rt");
    rt.block_on(fut)
}

// ============================================================================
// Pure Neutral Obsidian + Motorsport Telemetry Palette
// ============================================================================
#[inline]
fn col_rgba(r: u8, g: u8, b: u8, a: u8) -> SkColor {
    SkColor::from_rgba8(r, g, b, a)
}

const COL_TEXT_HI: [u8; 3] = [0xF4, 0xF4, 0xF5];
const COL_TEXT_SEC: [u8; 3] = [0xA1, 0xA1, 0xAA];
const COL_TEXT_MUTED: [u8; 3] = [0x71, 0x71, 0x7A];
const COL_CYAN: [u8; 3] = [0x00, 0xD9, 0xF5];
const COL_LIME: [u8; 3] = [0xC8, 0xFF, 0x2E];
const COL_GREEN: [u8; 3] = [0x24, 0xE6, 0x85];
const COL_AMBER: [u8; 3] = [0xFF, 0xB8, 0x24];
const COL_RED: [u8; 3] = [0xFF, 0x4C, 0x5C];
const COL_PURPLE: [u8; 3] = [0xA8, 0x55, 0xF7];

#[inline]
fn tire_temp_rgb8(temp_c: f32) -> [u8; 3] {
    if temp_c < 60.0 {
        [0x48, 0x8F, 0xF5]
    } else if temp_c < 85.0 {
        [0x2E, 0xCC, 0x9E]
    } else if temp_c < 105.0 {
        [0xF2, 0xAD, 0x2E]
    } else {
        [0xF2, 0x47, 0x52]
    }
}

fn format_lap_time(sec: f32) -> String {
    if !sec.is_finite() || sec <= 0.05 {
        return "--:--.---".to_string();
    }
    let total_ms = (sec * 1000.0).round() as u64;
    let mins = total_ms / 60_000;
    let rem_s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{mins:02}:{rem_s:02}.{ms:03}")
}

fn game_short_name(game_id: u32) -> &'static str {
    match DetectedGame::from_u32(game_id) {
        DetectedGame::Sled => "SLED",
        DetectedGame::Fm7 => "FM7",
        DetectedGame::Fh4 => "FH4",
        DetectedGame::Fh5 => "FH5",
        DetectedGame::Fh6 => "FH6",
        DetectedGame::Fm23 => "FM23",
        DetectedGame::Fh5Or6 => "FH5/6",
        DetectedGame::Unknown => "IDLE",
    }
}

// ============================================================================
// Crisp Anti-Aliased Vector & Text Canvas Helpers (tiny-skia + cosmic-text)
// ============================================================================
struct HudCanvas {
    font_system: FontSystem,
    swash_cache: SwashCache,
    text_buf: Buffer,
}

impl HudCanvas {
    fn new() -> Self {
        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let mut text_buf = Buffer::new_empty(Metrics::new(14.0, 18.0));
        text_buf.set_wrap(Wrap::None);
        Self {
            font_system,
            swash_cache,
            text_buf,
        }
    }

    fn build_rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
        if w <= 0.5 || h <= 0.5 {
            return None;
        }
        let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
        if r < 0.5 {
            return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
        }
        let k = 0.552_284_8 * r;
        let x0 = x;
        let y0 = y;
        let x1 = x + w;
        let y1 = y + h;
        let mut pb = PathBuilder::new();
        pb.move_to(x0 + r, y0);
        pb.line_to(x1 - r, y0);
        pb.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
        pb.line_to(x1, y1 - r);
        pb.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
        pb.line_to(x0 + r, y1);
        pb.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
        pb.line_to(x0, y0 + r);
        pb.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
        pb.close();
        pb.finish()
    }

    fn fill_rrect(pm: &mut Pixmap, scale: f32, x: f32, y: f32, w: f32, h: f32, r: f32, color: SkColor) {
        if let Some(path) = Self::build_rrect(x, y, w, h, r) {
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            pm.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::from_scale(scale, scale),
                None,
            );
        }
    }

    fn stroke_rrect(
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        color: SkColor,
    ) {
        if let Some(path) = Self::build_rrect(x, y, w, h, r) {
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            let stroke = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(
                &path,
                &paint,
                &stroke,
                Transform::from_scale(scale, scale),
                None,
            );
        }
    }

    fn fill_circle(pm: &mut Pixmap, scale: f32, cx: f32, cy: f32, r: f32, color: SkColor) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, r.max(0.5)) {
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            pm.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::from_scale(scale, scale),
                None,
            );
        }
    }

    fn stroke_circle(pm: &mut Pixmap, scale: f32, cx: f32, cy: f32, r: f32, width: f32, color: SkColor) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, r.max(0.5)) {
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            pm.stroke_path(
                &path,
                &paint,
                &stroke,
                Transform::from_scale(scale, scale),
                None,
            );
        }
    }

    fn stroke_line(
        pm: &mut Pixmap,
        scale: f32,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: SkColor,
    ) {
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            let stroke = Stroke {
                width,
                line_cap: LineCap::Round,
                ..Default::default()
            };
            pm.stroke_path(
                &path,
                &paint,
                &stroke,
                Transform::from_scale(scale, scale),
                None,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pm: &mut Pixmap,
        scale: f32,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        font_size: f32,
        bold: bool,
        mono: bool,
        align: Align,
        rgb: [u8; 3],
        alpha: u8,
    ) {
        if text.is_empty() || max_w <= 2.0 || alpha == 0 {
            return;
        }
        let px_size = (font_size * scale).max(6.0);
        let line_h = (px_size * 1.24).ceil();
        self.text_buf.set_metrics(Metrics::new(px_size, line_h));
        self.text_buf
            .set_size(Some((max_w * scale).max(4.0)), Some(line_h * 1.5));
        let attrs = Attrs::new()
            .family(if mono { Family::Monospace } else { Family::SansSerif })
            .weight(if bold { Weight::BOLD } else { Weight::MEDIUM });
        self.text_buf
            .set_text(text, &attrs, Shaping::Advanced, Some(align));

        let ox = (x * scale).round() as i32;
        let oy = (y * scale).round() as i32;
        let pw = pm.width() as i32;
        let ph = pm.height() as i32;
        let data = pm.data_mut();
        let base_col = CtColor::rgba(rgb[0], rgb[1], rgb[2], alpha);

        self.text_buf.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            base_col,
            |gx, gy, gw, gh, c| {
                let ca = c.a() as u32;
                if ca == 0 || gw == 0 || gh == 0 {
                    return;
                }
                let src_r = c.r() as u32;
                let src_g = c.g() as u32;
                let src_b = c.b() as u32;
                let x_start = (ox + gx).max(0);
                let y_start = (oy + gy).max(0);
                let x_end = (ox + gx + gw as i32).min(pw);
                let y_end = (oy + gy + gh as i32).min(ph);
                if x_start >= x_end || y_start >= y_end {
                    return;
                }
                // Premultiplied source-over blend into tiny-skia RGBA8 pixmap
                let sr = (src_r * ca + 127) / 255;
                let sg = (src_g * ca + 127) / 255;
                let sb = (src_b * ca + 127) / 255;
                let inv_a = 255 - ca;
                for py in y_start..y_end {
                    let row = (py as usize) * (pw as usize) * 4;
                    for px_i in x_start..x_end {
                        let off = row + (px_i as usize) * 4;
                        let dr = data[off] as u32;
                        let dg = data[off + 1] as u32;
                        let db = data[off + 2] as u32;
                        let da = data[off + 3] as u32;
                        data[off] = (sr + (dr * inv_a + 127) / 255).min(255) as u8;
                        data[off + 1] = (sg + (dg * inv_a + 127) / 255).min(255) as u8;
                        data[off + 2] = (sb + (db * inv_a + 127) / 255).min(255) as u8;
                        data[off + 3] = (ca + (da * inv_a + 127) / 255).min(255) as u8;
                    }
                }
            },
        );
    }

    fn draw_vbar(
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        val: f32,
        rgb: [u8; 3],
        bg_alpha: u8,
    ) {
        Self::fill_rrect(pm, scale, x, y, w, h, 3.0, col_rgba(32, 32, 32, bg_alpha));
        let fh = h * val.clamp(0.0, 1.0);
        if fh > 1.0 {
            Self::fill_rrect(
                pm,
                scale,
                x,
                y + h - fh,
                w,
                fh,
                3.0,
                col_rgba(rgb[0], rgb[1], rgb[2], 240),
            );
        }
    }

    fn draw_single_mini_track(
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        pts: &[ForzaTrackPoint],
        bounds: ForzaTrackBounds,
        pos_x: f32,
        pos_z: f32,
        has_pos: bool,
    ) {
        if pts.len() < 2 || !bounds.valid {
            return;
        }
        let pad = 9.0;
        let span_x = (bounds.max_x - bounds.min_x).max(40.0);
        let span_z = (bounds.max_z - bounds.min_z).max(40.0);
        let sc = ((w - pad * 2.0) / span_x).min((h - pad * 2.0) / span_z);
        let mid_x = (bounds.min_x + bounds.max_x) * 0.5;
        let mid_z = (bounds.min_z + bounds.max_z) * 0.5;
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let to_x = |px: f32| cx + (px - mid_x) * sc;
        let to_y = |pz: f32| cy + (pz - mid_z) * sc;

        let stride = (pts.len() / 260).max(1);
        let mut pb = PathBuilder::new();
        pb.move_to(to_x(pts[0].x), to_y(pts[0].z));
        let mut i = stride;
        while i < pts.len() {
            pb.line_to(to_x(pts[i].x), to_y(pts[i].z));
            i += stride;
        }
        let last = pts[pts.len() - 1];
        pb.line_to(to_x(last.x), to_y(last.z));
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 208));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.0,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(
                &path,
                &paint,
                &stroke,
                Transform::from_scale(scale, scale),
                None,
            );
        }
        if has_pos {
            Self::fill_circle(
                pm,
                scale,
                to_x(pos_x),
                to_y(pos_z),
                4.0,
                col_rgba(COL_LIME[0], COL_LIME[1], COL_LIME[2], 255),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_dual_mini_track(
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        pts_a: &[ForzaTrackPoint],
        pts_b: &[ForzaTrackPoint],
        bounds: ForzaTrackBounds,
        pos_a: Option<(f32, f32)>,
        pos_b: Option<(f32, f32)>,
    ) {
        if !bounds.valid || (pts_a.len() < 2 && pts_b.len() < 2) {
            return;
        }
        let pad = 9.0;
        let span_x = (bounds.max_x - bounds.min_x).max(40.0);
        let span_z = (bounds.max_z - bounds.min_z).max(40.0);
        let sc = ((w - pad * 2.0) / span_x).min((h - pad * 2.0) / span_z);
        let mid_x = (bounds.min_x + bounds.max_x) * 0.5;
        let mid_z = (bounds.min_z + bounds.max_z) * 0.5;
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let to_x = |px: f32| cx + (px - mid_x) * sc;
        let to_y = |pz: f32| cy + (pz - mid_z) * sc;

        let draw_trail = |pm: &mut Pixmap, pts: &[ForzaTrackPoint], rgb: [u8; 3]| {
            if pts.len() < 2 {
                return;
            }
            let stride = (pts.len() / 220).max(1);
            let mut pb = PathBuilder::new();
            pb.move_to(to_x(pts[0].x), to_y(pts[0].z));
            let mut i = stride;
            while i < pts.len() {
                pb.line_to(to_x(pts[i].x), to_y(pts[i].z));
                i += stride;
            }
            let last = pts[pts.len() - 1];
            pb.line_to(to_x(last.x), to_y(last.z));
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(col_rgba(rgb[0], rgb[1], rgb[2], 210));
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: 2.0,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                };
                pm.stroke_path(
                    &path,
                    &paint,
                    &stroke,
                    Transform::from_scale(scale, scale),
                    None,
                );
            }
        };

        draw_trail(pm, pts_b, COL_CYAN);
        draw_trail(pm, pts_a, COL_RED);
        if let Some((bx, bz)) = pos_b {
            Self::fill_circle(
                pm,
                scale,
                to_x(bx),
                to_y(bz),
                4.0,
                col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 255),
            );
        }
        if let Some((ax, az)) = pos_a {
            Self::fill_circle(
                pm,
                scale,
                to_x(ax),
                to_y(az),
                4.0,
                col_rgba(COL_RED[0], COL_RED[1], COL_RED[2], 255),
            );
        }
    }
}

// ============================================================================
// Windows Native Click-Through (WS_EX_TRANSPARENT) & Global Hotkeys
// ============================================================================
#[cfg(target_os = "windows")]
mod win32_hud {
    use super::HudUserEvent;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use winit::event_loop::EventLoopProxy;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, MSG, PostThreadMessageW,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos,
        WM_HOTKEY, WM_QUIT, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    const HOTKEY_TOGGLE_LOCK: i32 = 0x5101;
    const HOTKEY_TOGGLE_VISIBLE: i32 = 0x5102;
    const VK_H: u32 = 0x48;
    const VK_L: u32 = 0x4C;

    pub fn apply_click_through(window: &winit::window::Window, locked: bool) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return;
        };
        let hwnd = h.hwnd.get() as HWND;
        unsafe {
            let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
            let mut next = cur | (WS_EX_TOOLWINDOW as usize);
            if locked {
                next |= (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as usize;
            } else {
                next &= !((WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as usize);
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    pub struct GlobalHotkeys {
        tid: Arc<AtomicU32>,
        handle: Option<JoinHandle<()>>,
    }

    impl GlobalHotkeys {
        pub fn start(proxy: EventLoopProxy<HudUserEvent>) -> Self {
            let tid = Arc::new(AtomicU32::new(0));
            let tid_bg = Arc::clone(&tid);
            let handle = std::thread::Builder::new()
                .name("wl-hud-hotkeys".into())
                .spawn(move || unsafe {
                    tid_bg.store(GetCurrentThreadId(), Ordering::Release);
                    let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                    let lock_ok = RegisterHotKey(std::ptr::null_mut(), HOTKEY_TOGGLE_LOCK, mods, VK_L) != 0;
                    let vis_ok = RegisterHotKey(std::ptr::null_mut(), HOTKEY_TOGGLE_VISIBLE, mods, VK_H) != 0;
                    let mut msg: MSG = std::mem::zeroed();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        if msg.message == WM_HOTKEY {
                            match msg.wParam as i32 {
                                HOTKEY_TOGGLE_LOCK => {
                                    let _ = proxy.send_event(HudUserEvent::ToggleLock);
                                }
                                HOTKEY_TOGGLE_VISIBLE => {
                                    let _ = proxy.send_event(HudUserEvent::ToggleVisible);
                                }
                                _ => {}
                            }
                        }
                    }
                    if lock_ok {
                        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_TOGGLE_LOCK);
                    }
                    if vis_ok {
                        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_TOGGLE_VISIBLE);
                    }
                })
                .ok();
            Self { tid, handle }
        }
    }

    impl Drop for GlobalHotkeys {
        fn drop(&mut self) {
            let id = self.tid.load(Ordering::Acquire);
            if id != 0 {
                unsafe {
                    PostThreadMessageW(id, WM_QUIT, 0, 0);
                }
            }
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

// ============================================================================
// Main HUD Application State & Rendering
// ============================================================================
struct ForzaHudApp {
    shm_path: PathBuf,
    reader: Option<ForzaShmReader>,
    // Drop wgpu surface strictly BEFORE Wayland Window to avoid EGL wl_display UAF SIGSEGV.
    gpu: Option<HudGpu>,
    window: Option<Arc<Window>>,
    canvas: HudCanvas,
    pixmap: Option<Pixmap>,

    // Pre-allocated zero-allocation telemetry scratch buffers
    hdr: ForzaShmHeader,
    slot_a: ForzaDriverSlot,
    slot_b: ForzaDriverSlot,
    has_a: bool,
    has_b: bool,
    track_a: Vec<ForzaTrackPoint>,
    track_a_len: usize,
    bounds_a: ForzaTrackBounds,
    track_b: Vec<ForzaTrackPoint>,
    track_b_len: usize,
    bounds_b: ForzaTrackBounds,
    g_trail: Vec<ForzaGPoint>,
    g_trail_len: usize,

    last_gen: u64,
    was_streaming: bool,
    vsync_win_start: Instant,
    vsync_frames: u32,
    measured_fps: f32,

    // Persistent HUD settings & interactive edit-mode state
    layout_mode: HudLayoutMode,
    opacity: f32,
    show_minimap: bool,
    locked: bool,
    visible: bool,
    saved_x: i32,
    saved_y: i32,
    saved_w: u32,
    saved_h: u32,
    config_dirty: bool,
    last_save_at: Instant,

    hit_rects: Vec<HitRect>,
    hovered_zone: HitZone,
    cursor_logical: (f32, f32),

    #[cfg(target_os = "windows")]
    _hotkeys: Option<win32_hud::GlobalHotkeys>,
}

impl ForzaHudApp {
    fn apply_lock_state(&mut self) {
        if let Some(w) = &self.window {
            let _ = w.set_cursor_hittest(!self.locked);
            #[cfg(target_os = "windows")]
            win32_hud::apply_click_through(w, self.locked);
            if self.locked {
                self.hovered_zone = HitZone::None;
                w.set_cursor(CursorIcon::Default);
            }
            w.request_redraw();
        }
        self.persist_config(true);
    }

    fn set_layout_mode(&mut self, mode: HudLayoutMode) {
        if self.layout_mode == mode {
            return;
        }
        self.layout_mode = mode;
        if let Some(w) = &self.window {
            let scale = w.scale_factor().max(1.0);
            let cur = w.inner_size();
            let cur_w = (cur.width as f64 / scale).round() as u32;
            let cur_h = (cur.height as f64 / scale).round() as u32;
            let (def_w, def_h) = mode.default_size();
            let next_h = match mode {
                HudLayoutMode::Compact if cur_h > 140 => def_h,
                HudLayoutMode::Standard | HudLayoutMode::DualPk if cur_h < 165 => def_h,
                _ => cur_h.max(def_h),
            };
            let next_w = cur_w.max(def_w.min(540));
            self.saved_w = next_w;
            self.saved_h = next_h;
            let _ = w.request_inner_size(LogicalSize::new(next_w as f64, next_h as f64));
            w.request_redraw();
        }
        self.persist_config(true);
    }

    fn reset_position(&mut self) {
        let (dw, dh) = self.layout_mode.default_size();
        self.saved_x = 48;
        self.saved_y = 48;
        self.saved_w = dw;
        self.saved_h = dh;
        if let Some(w) = &self.window {
            w.set_outer_position(PhysicalPosition::new(48, 48));
            let _ = w.request_inner_size(LogicalSize::new(dw as f64, dh as f64));
            w.request_redraw();
        }
        self.persist_config(true);
    }

    fn persist_config(&mut self, immediate: bool) {
        if !immediate && !self.config_dirty {
            return;
        }
        if !immediate && self.last_save_at.elapsed() < Duration::from_millis(600) {
            return;
        }
        self.config_dirty = false;
        self.last_save_at = Instant::now();
        let cfg = HudSavedConfig {
            x: self.saved_x,
            y: self.saved_y,
            width: self.saved_w.clamp(320, 1400),
            height: self.saved_h.clamp(86, 680),
            layout: self.layout_mode.as_str().to_string(),
            opacity: self.opacity.clamp(0.25, 1.0),
            show_minimap: self.show_minimap,
            locked: self.locked,
        };
        cfg.save();
    }

    fn poll_shm(&mut self) -> bool {
        if self.reader.is_none() {
            self.reader = ForzaShmReader::open(&self.shm_path).ok();
        }
        let Some(reader) = self.reader.as_ref() else {
            self.has_a = false;
            self.has_b = false;
            return false;
        };
        let g = reader.current_generation();
        if g == self.last_gen && self.last_gen != 0 {
            return false;
        }
        self.last_gen = g;
        self.hdr = reader.read_header();
        self.has_a = reader.read_driver_into(self.hdr.primary_driver_idx as usize, &mut self.slot_a);
        self.has_b = self.hdr.secondary_driver_idx != u32::MAX
            && reader.read_driver_into(self.hdr.secondary_driver_idx as usize, &mut self.slot_b);
        if self.has_a {
            let (na, ba) = reader.read_track_into(false, &mut self.track_a);
            self.track_a_len = na;
            self.bounds_a = ba;
            self.g_trail_len = reader.read_g_trail_into(&mut self.g_trail);
        } else {
            self.track_a_len = 0;
            self.g_trail_len = 0;
        }
        if self.has_b {
            let (nb, bb) = reader.read_track_into(true, &mut self.track_b);
            self.track_b_len = nb;
            self.bounds_b = bb;
        } else {
            self.track_b_len = 0;
        }
        true
    }

    fn render_hud(&mut self) {
        let Some(win) = self.window.as_ref() else {
            return;
        };
        let phys = win.inner_size();
        if phys.width < 40 || phys.height < 40 {
            return;
        }
        let scale = (win.scale_factor() as f32).max(1.0);
        let w = phys.width as f32 / scale;
        let h = phys.height as f32 / scale;

        let need_alloc = self
            .pixmap
            .as_ref()
            .map(|p| p.width() != phys.width || p.height() != phys.height)
            .unwrap_or(true);
        if need_alloc {
            self.pixmap = Pixmap::new(phys.width, phys.height);
        }
        let Some(mut pm_owned) = self.pixmap.take() else {
            return;
        };
        let pm = &mut pm_owned;
        pm.fill(SkColor::TRANSPARENT);
        self.hit_rects.clear();

        let bg_alpha = ((self.opacity.clamp(0.25, 1.0) * 232.0).round() as u8).clamp(48, 238);
        let card_x = 2.0;
        let card_y = 2.0;
        let card_w = (w - 4.0).max(80.0);
        let card_h = (h - 4.0).max(60.0);

        // Pure Neutral Obsidian main backdrop (#0C0C0C)
        HudCanvas::fill_rrect(
            pm,
            scale,
            card_x,
            card_y,
            card_w,
            card_h,
            11.0,
            col_rgba(12, 12, 12, bg_alpha),
        );

        // Interactive Edit Chrome Bar (completely hidden when click-through locked!)
        let content_top = if !self.locked {
            let bar_h = 24.0;
            HudCanvas::fill_rrect(
                pm,
                scale,
                card_x + 1.0,
                card_y + 1.0,
                card_w - 2.0,
                bar_h,
                10.0,
                col_rgba(22, 22, 22, bg_alpha.max(210)),
            );
            HudCanvas::stroke_line(
                pm,
                scale,
                card_x + 1.0,
                card_y + bar_h,
                card_x + card_w - 1.0,
                card_y + bar_h,
                1.0,
                col_rgba(255, 255, 255, 26),
            );

            // Right-aligned edit action pills
            let mut rx = card_x + card_w - 6.0;
            let py = card_y + 4.0;
            let ph = 16.0;
            let mut add_pill = |canvas: &mut HudCanvas,
                                pm: &mut Pixmap,
                                hit_rects: &mut Vec<HitRect>,
                                label: &str,
                                pw: f32,
                                active: bool,
                                danger: bool,
                                zone: HitZone| {
                rx -= pw;
                let hovered = self.hovered_zone == zone;
                let bg = if danger && hovered {
                    col_rgba(220, 48, 60, 235)
                } else if active {
                    col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 220)
                } else if hovered {
                    col_rgba(52, 52, 52, 235)
                } else {
                    col_rgba(34, 34, 34, 210)
                };
                HudCanvas::fill_rrect(pm, scale, rx, py, pw, ph, 4.0, bg);
                let txt_rgb = if active { [12, 12, 12] } else { COL_TEXT_HI };
                canvas.draw_text(
                    pm,
                    scale,
                    label,
                    rx,
                    py + 2.0,
                    pw,
                    9.5,
                    true,
                    false,
                    Align::Center,
                    txt_rgb,
                    255,
                );
                hit_rects.push(HitRect {
                    x: rx,
                    y: py,
                    w: pw,
                    h: ph,
                    zone,
                });
                rx -= 4.0;
            };

            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "X", 18.0, false, true, HitZone::BtnClose);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "Lock", 34.0, false, false, HitZone::BtnLock);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "+", 18.0, false, false, HitZone::BtnOpUp);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "-", 18.0, false, false, HitZone::BtnOpDown);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "Map", 32.0, self.show_minimap, false, HitZone::BtnMap);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "PK", 24.0, self.layout_mode == HudLayoutMode::DualPk, false, HitZone::BtnDual);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "Mini", 32.0, self.layout_mode == HudLayoutMode::Compact, false, HitZone::BtnCompact);
            add_pill(&mut self.canvas, pm, &mut self.hit_rects, "Std", 28.0, self.layout_mode == HudLayoutMode::Standard, false, HitZone::BtnStd);

            let hint = if cfg!(target_os = "windows") {
                format!("Drag · {:.0}% · Ctrl+Alt+L Lock", self.opacity * 100.0)
            } else {
                format!("Drag · {:.0}% · L Lock · M Mode", self.opacity * 100.0)
            };
            let title_w = (rx - (card_x + 8.0)).max(20.0);
            self.canvas.draw_text(
                pm,
                scale,
                &hint,
                card_x + 8.0,
                card_y + 5.5,
                title_w,
                9.5,
                true,
                false,
                Align::Left,
                COL_CYAN,
                235,
            );
            self.hit_rects.push(HitRect {
                x: card_x,
                y: card_y,
                w: card_w,
                h: bar_h,
                zone: HitZone::DragBar,
            });
            card_y + bar_h + 2.0
        } else {
            card_y
        };

        let inner_h = (card_y + card_h - content_top).max(40.0);
        match self.layout_mode {
            HudLayoutMode::Compact => {
                self.render_compact(pm, scale, card_x, content_top, card_w, inner_h, bg_alpha);
            }
            HudLayoutMode::DualPk => {
                self.render_dual_pk(pm, scale, card_x, content_top, card_w, inner_h, bg_alpha);
            }
            HudLayoutMode::Standard => {
                self.render_standard(pm, scale, card_x, content_top, card_w, inner_h, bg_alpha);
            }
        }

        // Outer frame border (accent cyan when unlocked in Edit Mode, subtle neutral hairline when locked)
        let border_col = if !self.locked {
            col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 220)
        } else if self.hdr.is_streaming() {
            col_rgba(255, 255, 255, 38)
        } else {
            col_rgba(255, 255, 255, 22)
        };
        HudCanvas::stroke_rrect(
            pm,
            scale,
            card_x,
            card_y,
            card_w,
            card_h,
            11.0,
            if !self.locked { 1.6 } else { 1.0 },
            border_col,
        );

        // Bottom-right resize grip (only in unlocked edit mode)
        if !self.locked {
            let gx = card_x + card_w - 18.0;
            let gy = card_y + card_h - 18.0;
            let grip_col = if self.hovered_zone == HitZone::ResizeGrip {
                col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 240)
            } else {
                col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 145)
            };
            HudCanvas::stroke_line(pm, scale, gx + 4.0, gy + 13.0, gx + 13.0, gy + 4.0, 1.5, grip_col);
            HudCanvas::stroke_line(pm, scale, gx + 8.0, gy + 13.0, gx + 13.0, gy + 8.0, 1.5, grip_col);
            self.hit_rects.push(HitRect {
                x: gx - 2.0,
                y: gy - 2.0,
                w: 20.0,
                h: 20.0,
                zone: HitZone::ResizeGrip,
            });
        }

        if let Some(gpu) = self.gpu.as_mut() {
            gpu.present_pixmap(pm);
        }
        self.pixmap = Some(pm_owned);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_compact(
        &mut self,
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bg_alpha: u8,
    ) {
        let pad = 10.0;
        let f = self.slot_a.curr;
        let streaming = self.hdr.is_streaming() && self.has_a;
        let imp = self.hdr.use_imperial;
        let max_rpm = if f.max_rpm > 1.0 { f.max_rpm } else { 9000.0 };
        let rpm_frac = if streaming {
            (f.rpm / max_rpm).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let redline = streaming && f.is_race_on() && rpm_frac >= 0.92;

        // Top 20-LED shift strip (Cyan -> Green -> Amber -> Red, matching Homealo)
        const LEDS: usize = 20;
        let led_gap = 3.0;
        let led_w = ((w - pad * 2.0 - led_gap * (LEDS as f32 - 1.0)) / LEDS as f32).max(2.0);
        let led_h = 8.0;
        let lit = (rpm_frac * LEDS as f32).round() as usize;
        for i in 0..LEDS {
            let lx = x + pad + i as f32 * (led_w + led_gap);
            let col = if i >= lit {
                col_rgba(34, 34, 34, bg_alpha)
            } else {
                let rgb = if i < 8 {
                    COL_CYAN
                } else if i < 13 {
                    COL_GREEN
                } else if i < 17 {
                    COL_AMBER
                } else {
                    COL_RED
                };
                col_rgba(rgb[0], rgb[1], rgb[2], 245)
            };
            HudCanvas::fill_rrect(pm, scale, lx, y + pad * 0.7, led_w, led_h, 2.2, col);
        }

        let body_top = y + pad * 0.7 + led_h + 7.0;
        let body_bot = y + h - pad * 0.7;
        let body_h = (body_bot - body_top).max(34.0);
        let cy = (body_top + body_bot) * 0.5;

        // Gear Circle
        let gr = (body_h * 0.44).clamp(16.0, 32.0);
        let gcx = x + pad + gr + 2.0;
        HudCanvas::fill_circle(pm, scale, gcx, cy, gr, col_rgba(20, 20, 20, bg_alpha));
        let ring_rgb = if redline { COL_RED } else { COL_LIME };
        HudCanvas::stroke_circle(
            pm,
            scale,
            gcx,
            cy,
            gr,
            2.5,
            col_rgba(ring_rgb[0], ring_rgb[1], ring_rgb[2], 245),
        );
        let gear_str = if streaming { f.gear_str() } else { "N" };
        let g_font = (gr * 1.05).clamp(14.0, 30.0);
        self.canvas.draw_text(
            pm,
            scale,
            gear_str,
            gcx - gr,
            cy - g_font * 0.62,
            gr * 2.0,
            g_font,
            true,
            true,
            Align::Center,
            if redline { COL_RED } else { COL_TEXT_HI },
            255,
        );

        // Speed + unit + RPM
        let spd_x = gcx + gr + 12.0;
        let disp_spd = if streaming {
            if imp { f.speed_mph } else { f.speed_kph }
        } else {
            0.0
        };
        let spd_font = (body_h * 0.62).clamp(22.0, 42.0);
        self.canvas.draw_text(
            pm,
            scale,
            &format!("{disp_spd:3.0}"),
            spd_x,
            cy - spd_font * 0.62,
            92.0,
            spd_font,
            true,
            true,
            Align::Left,
            COL_TEXT_HI,
            255,
        );
        let meta_x = spd_x + 84.0;
        self.canvas.draw_text(
            pm,
            scale,
            if imp { "MPH" } else { "KM/H" },
            meta_x,
            cy - 15.0,
            68.0,
            10.0,
            true,
            true,
            Align::Left,
            COL_CYAN,
            245,
        );
        let rpm_txt = if streaming {
            format!("{:.0} RPM", f.rpm)
        } else {
            "IDLE".to_string()
        };
        self.canvas.draw_text(
            pm,
            scale,
            &rpm_txt,
            meta_x,
            cy + 2.0,
            78.0,
            10.0,
            false,
            true,
            Align::Left,
            COL_TEXT_SEC,
            240,
        );

        // Vertical Pedal bars (THR / BRK / CLU)
        let ped_x = meta_x + 80.0;
        if ped_x + 44.0 < x + w - pad {
            HudCanvas::draw_vbar(pm, scale, ped_x, body_top + 2.0, 10.0, body_h - 4.0, if streaming { f.throttle } else { 0.0 }, COL_GREEN, bg_alpha);
            HudCanvas::draw_vbar(pm, scale, ped_x + 14.0, body_top + 2.0, 10.0, body_h - 4.0, if streaming { f.brake } else { 0.0 }, COL_RED, bg_alpha);
            HudCanvas::draw_vbar(pm, scale, ped_x + 28.0, body_top + 2.0, 10.0, body_h - 4.0, if streaming { f.clutch } else { 0.0 }, COL_AMBER, bg_alpha);
        }

        // Right-aligned 4 Tire Temp blocks (FL/FR/RL/RR)
        let right_left = ped_x + 50.0;
        if x + w - pad - right_left >= 76.0 {
            let tw = 34.0;
            let th = ((body_h - 4.0) * 0.5).clamp(14.0, 24.0);
            let tx = x + w - pad - tw * 2.0 - 4.0;
            for i in 0..4 {
                let rx = tx + (i % 2) as f32 * (tw + 4.0);
                let ry = body_top + (i / 2) as f32 * (th + 4.0);
                let tc = if streaming { f.tire_temp_c[i] } else { 0.0 };
                let rgb = tire_temp_rgb8(tc);
                HudCanvas::fill_rrect(pm, scale, rx, ry, tw, th, 4.0, col_rgba(rgb[0], rgb[1], rgb[2], 78));
                HudCanvas::stroke_rrect(pm, scale, rx, ry, tw, th, 4.0, 1.0, col_rgba(rgb[0], rgb[1], rgb[2], 225));
                let disp_t = if imp { tc * 1.8 + 32.0 } else { tc };
                self.canvas.draw_text(
                    pm,
                    scale,
                    &format!("{disp_t:.0}°"),
                    rx,
                    ry + (th - 11.0) * 0.5,
                    tw,
                    9.0,
                    true,
                    true,
                    Align::Center,
                    COL_TEXT_HI,
                    245,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_standard(
        &mut self,
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bg_alpha: u8,
    ) {
        let pad = 11.0;
        let f = self.slot_a.curr;
        let streaming = self.hdr.is_streaming() && self.has_a;
        let imp = self.hdr.use_imperial;
        let max_rpm = if f.max_rpm > 1.0 { f.max_rpm } else { 9000.0 };
        let rpm_frac = if streaming {
            (f.rpm / max_rpm).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let redline = streaming && f.is_race_on() && rpm_frac >= 0.92;

        // 1. Header line: Car Class/PI + Car Name (left) | Game · UDP Hz · VSync fps (right)
        let header_y = y + 5.0;
        let car_title = if self.has_a {
            let cls = car_class_to_str(f.car_class_raw, DetectedGame::from_u32(self.slot_a.game_id), f.car_pi);
            let cname = if !self.slot_a.car_name_str().is_empty() {
                self.slot_a.car_name_str().to_string()
            } else if f.car_ordinal > 0 {
                format!("Forza #{}", f.car_ordinal)
            } else {
                "Forza Vehicle".to_string()
            };
            if f.car_pi > 0 {
                format!("[{cls} {}] {cname}", f.car_pi)
            } else {
                cname
            }
        } else {
            "WireLoom Forza HUD — Waiting for Telemetry".to_string()
        };
        let in_hz = if self.has_a && self.slot_a.driver_hz_x10 > 0 {
            self.slot_a.driver_hz_x10 as f32 / 10.0
        } else {
            self.hdr.udp_hz()
        };
        let game_tag = if streaming {
            game_short_name(self.slot_a.game_id)
        } else {
            "IDLE"
        };
        let rate_str = format!("{game_tag} · {in_hz:.0}Hz · {:.0}fps", self.measured_fps);
        self.canvas.draw_text(
            pm,
            scale,
            &car_title,
            x + pad,
            header_y,
            (w - pad * 2.0 - 155.0).max(60.0),
            11.0,
            true,
            false,
            Align::Left,
            COL_TEXT_HI,
            245,
        );
        self.canvas.draw_text(
            pm,
            scale,
            &rate_str,
            x + w - pad - 155.0,
            header_y + 1.0,
            155.0,
            9.5,
            true,
            true,
            Align::Right,
            if streaming { COL_CYAN } else { COL_TEXT_MUTED },
            240,
        );

        // 2. 24-LED Shift Strip
        const LEDS: usize = 24;
        let led_top = header_y + 17.0;
        let led_gap = 2.5;
        let led_w = ((w - pad * 2.0 - led_gap * (LEDS as f32 - 1.0)) / LEDS as f32).max(2.0);
        let led_h = 10.0;
        let lit = (rpm_frac * LEDS as f32).round() as usize;
        for i in 0..LEDS {
            let lx = x + pad + i as f32 * (led_w + led_gap);
            let col = if i >= lit {
                col_rgba(34, 34, 34, bg_alpha)
            } else {
                let rgb = if i < 10 {
                    COL_CYAN
                } else if i < 16 {
                    COL_GREEN
                } else if i < 20 {
                    COL_AMBER
                } else {
                    COL_RED
                };
                col_rgba(rgb[0], rgb[1], rgb[2], 245)
            };
            HudCanvas::fill_rrect(pm, scale, lx, led_top, led_w, led_h, 2.2, col);
        }

        // 3. Main Body (Gear + Speed + Pedals + G-Radar + Optional Track Mini-Map)
        let body_top = led_top + led_h + 8.0;
        let body_bot = y + h - pad - 24.0;
        let body_h = (body_bot - body_top).max(52.0);

        let draw_map = self.show_minimap && w >= 420.0;
        let map_w = if draw_map {
            (w * 0.25).clamp(98.0, 156.0)
        } else {
            0.0
        };
        let main_right = x + w - pad - if draw_map { map_w + 10.0 } else { 0.0 };
        let main_w = (main_right - (x + pad)).max(150.0);

        // Left: Gear Circle
        let gr = (body_h * 0.38).clamp(20.0, 36.0);
        let gcx = x + pad + gr + 2.0;
        let gcy = body_top + body_h * 0.48;
        HudCanvas::fill_circle(pm, scale, gcx, gcy, gr, col_rgba(20, 20, 20, bg_alpha));
        let ring_rgb = if redline { COL_RED } else { COL_LIME };
        HudCanvas::stroke_circle(
            pm,
            scale,
            gcx,
            gcy,
            gr,
            2.8,
            col_rgba(ring_rgb[0], ring_rgb[1], ring_rgb[2], 245),
        );
        let gear_str = if streaming { f.gear_str() } else { "N" };
        let g_font = (gr * 1.05).clamp(18.0, 34.0);
        self.canvas.draw_text(
            pm,
            scale,
            gear_str,
            gcx - gr,
            gcy - g_font * 0.62,
            gr * 2.0,
            g_font,
            true,
            true,
            Align::Center,
            if redline { COL_RED } else { COL_TEXT_HI },
            255,
        );

        // Speed + Unit + RPM/MaxRPM + Alerts
        let spd_left = gcx + gr + 12.0;
        let disp_spd = if streaming {
            if imp { f.speed_mph } else { f.speed_kph }
        } else {
            0.0
        };
        let spd_font = (body_h * 0.50).clamp(28.0, 48.0);
        self.canvas.draw_text(
            pm,
            scale,
            &format!("{disp_spd:.0}"),
            spd_left,
            gcy - spd_font * 0.72,
            120.0,
            spd_font,
            true,
            true,
            Align::Left,
            COL_TEXT_HI,
            255,
        );
        let sub_y = gcy + spd_font * 0.28;
        self.canvas.draw_text(
            pm,
            scale,
            if imp { "MPH" } else { "KM/H" },
            spd_left + 1.0,
            sub_y,
            40.0,
            9.5,
            true,
            true,
            Align::Left,
            COL_CYAN,
            245,
        );
        let rpm_lbl = format!("{:.0} / {:.0}", if streaming { f.rpm } else { 0.0 }, max_rpm);
        self.canvas.draw_text(
            pm,
            scale,
            &rpm_lbl,
            spd_left + 40.0,
            sub_y,
            100.0,
            9.5,
            false,
            true,
            Align::Left,
            COL_TEXT_SEC,
            235,
        );

        // Alert badges (ABS / SPIN / AIR / HIT) if active
        if streaming {
            let mut alert = String::new();
            if f.abs_lock() { alert.push_str("ABS "); }
            if f.wheel_spin() { alert.push_str("SPIN "); }
            if f.is_airborne() { alert.push_str("AIR "); }
            if self.slot_a.impact_active != 0 { alert.push_str("HIT"); }
            if !alert.is_empty() {
                self.canvas.draw_text(
                    pm,
                    scale,
                    alert.trim(),
                    spd_left,
                    body_top,
                    120.0,
                    9.0,
                    true,
                    true,
                    Align::Left,
                    COL_RED,
                    255,
                );
            }
        }

        // Center-Right: 3 Vertical Pedals (THR / BRK / HBK) + 64-pt G-Force Radar
        let mid_x = x + pad + main_w * 0.57;
        if main_right - mid_x >= 108.0 {
            let ped_h = (body_h - 14.0).max(24.0);
            HudCanvas::draw_vbar(pm, scale, mid_x, body_top + 2.0, 10.0, ped_h, if streaming { f.throttle } else { 0.0 }, COL_GREEN, bg_alpha);
            HudCanvas::draw_vbar(pm, scale, mid_x + 14.0, body_top + 2.0, 10.0, ped_h, if streaming { f.brake } else { 0.0 }, COL_RED, bg_alpha);
            HudCanvas::draw_vbar(pm, scale, mid_x + 28.0, body_top + 2.0, 10.0, ped_h, if streaming { f.handbrake } else { 0.0 }, COL_PURPLE, bg_alpha);
            self.canvas.draw_text(pm, scale, "T", mid_x, body_top + ped_h + 3.0, 10.0, 8.0, true, true, Align::Center, COL_GREEN, 210);
            self.canvas.draw_text(pm, scale, "B", mid_x + 14.0, body_top + ped_h + 3.0, 10.0, 8.0, true, true, Align::Center, COL_RED, 210);
            self.canvas.draw_text(pm, scale, "H", mid_x + 28.0, body_top + ped_h + 3.0, 10.0, 8.0, true, true, Align::Center, COL_PURPLE, 210);

            let g_rad = (body_h * 0.44).min(34.0);
            let gmx = mid_x + 48.0 + g_rad;
            let gmy = (body_top + body_bot) * 0.5;
            if gmx + g_rad <= main_right - 2.0 {
                HudCanvas::fill_circle(pm, scale, gmx, gmy, g_rad, col_rgba(20, 20, 20, bg_alpha));
                HudCanvas::stroke_circle(pm, scale, gmx, gmy, g_rad, 1.0, col_rgba(255, 255, 255, 48));
                HudCanvas::stroke_circle(pm, scale, gmx, gmy, g_rad * 0.5, 1.0, col_rgba(255, 255, 255, 28));
                HudCanvas::stroke_line(pm, scale, gmx - g_rad, gmy, gmx + g_rad, gmy, 1.0, col_rgba(255, 255, 255, 28));
                HudCanvas::stroke_line(pm, scale, gmx, gmy - g_rad, gmx, gmy + g_rad, 1.0, col_rgba(255, 255, 255, 28));

                let gc = self.g_trail_len.min(self.g_trail.len());
                for i in 0..gc {
                    let gp = self.g_trail[i];
                    let px = gmx + (gp.g_lat / 2.2).clamp(-1.0, 1.0) * g_rad;
                    let py = gmy - (gp.g_long / 2.2).clamp(-1.0, 1.0) * g_rad;
                    let a = (38 + (110 * (i + 1)) / gc.max(1)).min(180) as u8;
                    HudCanvas::fill_circle(pm, scale, px, py, 2.0, col_rgba(COL_LIME[0], COL_LIME[1], COL_LIME[2], a));
                }
                if streaming {
                    let bx = gmx + (f.g_lat / 2.2).clamp(-1.0, 1.0) * g_rad;
                    let by = gmy - (f.g_long / 2.2).clamp(-1.0, 1.0) * g_rad;
                    HudCanvas::fill_circle(pm, scale, bx, by, 4.0, col_rgba(COL_LIME[0], COL_LIME[1], COL_LIME[2], 255));
                }
            }
        }

        // Right: Optional Track Mini-Map
        if draw_map {
            let mx = main_right + 10.0;
            HudCanvas::fill_rrect(pm, scale, mx, body_top, map_w, body_h, 8.0, col_rgba(20, 20, 20, bg_alpha));
            HudCanvas::stroke_rrect(pm, scale, mx, body_top, map_w, body_h, 8.0, 1.0, col_rgba(255, 255, 255, 24));
            HudCanvas::draw_single_mini_track(
                pm,
                scale,
                mx,
                body_top,
                map_w,
                body_h,
                &self.track_a[..self.track_a_len],
                self.bounds_a,
                f.pos_x,
                f.pos_z,
                streaming,
            );
        }

        // 4. Bottom Telemetry Strip: LAP · CurLap | FUEL | DRIFT | TIRES + thin Steering bar
        let bot_y = y + h - pad - 14.0;
        let t0 = if imp { f.tire_temp_c[0] * 1.8 + 32.0 } else { f.tire_temp_c[0] };
        let t1 = if imp { f.tire_temp_c[1] * 1.8 + 32.0 } else { f.tire_temp_c[1] };
        let t2 = if imp { f.tire_temp_c[2] * 1.8 + 32.0 } else { f.tire_temp_c[2] };
        let t3 = if imp { f.tire_temp_c[3] * 1.8 + 32.0 } else { f.tire_temp_c[3] };
        let fuel_pct = if streaming { (f.fuel * 100.0).clamp(0.0, 100.0) } else { 0.0 };
        let lap_no = if streaming { f.lap_number.max(0) + 1 } else { 0 };
        let bottom_line = format!(
            "LAP {lap_no} · {}   |   FUEL {fuel_pct:.0}%   |   DRIFT {:.1}°   |   TIRES {t0:.0}/{t1:.0}/{t2:.0}/{t3:.0}°",
            if streaming { format_lap_time(f.current_lap_s) } else { "--:--.---".into() },
            if streaming { f.drift_deg.abs() } else { 0.0 },
        );
        self.canvas.draw_text(
            pm,
            scale,
            &bottom_line,
            x + pad,
            bot_y,
            w - pad * 2.0,
            9.5,
            false,
            true,
            Align::Left,
            COL_TEXT_SEC,
            235,
        );

        // Sleek steering indicator line at bottom edge
        let sy = y + h - 5.5;
        let sw = (w - pad * 2.0).max(20.0);
        HudCanvas::fill_rrect(pm, scale, x + pad, sy, sw, 3.0, 1.5, col_rgba(32, 32, 32, bg_alpha));
        if streaming {
            let s = f.steer.clamp(-1.0, 1.0);
            let mid = x + pad + sw * 0.5;
            let span = (s.abs() * sw * 0.5).max(1.5);
            let sx = if s >= 0.0 { mid } else { mid - span };
            HudCanvas::fill_rrect(pm, scale, sx, sy, span, 3.0, 1.5, col_rgba(COL_CYAN[0], COL_CYAN[1], COL_CYAN[2], 235));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dual_pk(
        &mut self,
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bg_alpha: u8,
    ) {
        let pad = 10.0;
        let imp = self.hdr.use_imperial;
        let unit = if imp { "mph" } else { "km/h" };
        let streaming = self.hdr.is_streaming() && self.has_a;
        let fa = self.slot_a.curr;
        let fb = self.slot_b.curr;
        let spd_a = if self.has_a { if imp { fa.speed_mph } else { fa.speed_kph } } else { 0.0 };
        let spd_b = if self.has_b { if imp { fb.speed_mph } else { fb.speed_kph } } else { 0.0 };
        let delta = spd_a - spd_b;

        let delta_str = if !self.has_b || delta.abs() < 0.5 {
            format!("PK 0.0 {unit}")
        } else if delta > 0.0 {
            format!("A +{:.1} {unit}", delta.abs())
        } else {
            format!("B +{:.1} {unit}", delta.abs())
        };
        let dist_str = if self.has_a && self.has_b {
            let dx = fa.pos_x - fb.pos_x;
            let dy = fa.pos_y - fb.pos_y;
            let dz = fa.pos_z - fb.pos_z;
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            if d >= 1000.0 {
                format!("GAP {:.2}km", d / 1000.0)
            } else {
                format!("GAP {d:.0}m")
            }
        } else {
            "GAP --".to_string()
        };

        let top_col = if delta > 0.5 {
            COL_RED
        } else if delta < -0.5 {
            COL_CYAN
        } else {
            COL_TEXT_HI
        };
        self.canvas.draw_text(
            pm,
            scale,
            &format!("{delta_str}  ·  {dist_str}  ·  {:.0}fps", self.measured_fps),
            x + pad,
            y + 6.0,
            w - pad * 2.0,
            11.0,
            true,
            true,
            Align::Center,
            top_col,
            248,
        );

        let body_top = y + 25.0;
        let body_h = (h - 25.0 - pad).max(60.0);
        let draw_map = self.show_minimap && w >= 420.0;
        let map_w = if draw_map { (w * 0.28).clamp(108.0, 170.0) } else { 0.0 };
        let side_w = ((w - pad * 2.0 - if draw_map { map_w + 16.0 } else { 10.0 }) * 0.5).max(80.0);

        let name_a = if self.has_a && !self.slot_a.name_str().is_empty() {
            self.slot_a.name_str().to_string()
        } else {
            "Driver A".to_string()
        };
        let name_b = if self.has_b && !self.slot_b.name_str().is_empty() {
            self.slot_b.name_str().to_string()
        } else {
            "Driver B".to_string()
        };
        let rpm_a = if streaming && fa.max_rpm > 1.0 { (fa.rpm / fa.max_rpm).clamp(0.0, 1.0) } else { 0.0 };
        let rpm_b = if streaming && self.has_b && fb.max_rpm > 1.0 { (fb.rpm / fb.max_rpm).clamp(0.0, 1.0) } else { 0.0 };
        let gear_a = if self.has_a { fa.gear_str() } else { "N" };
        let gear_b = if self.has_b { fb.gear_str() } else { "N" };

        self.draw_pk_card(pm, scale, x + pad, body_top, side_w, body_h, "A", &name_a, spd_a, unit, gear_a, rpm_a, COL_RED, bg_alpha);

        let b_x = if draw_map {
            let mx = x + pad + side_w + 8.0;
            HudCanvas::fill_rrect(pm, scale, mx, body_top, map_w, body_h, 8.0, col_rgba(20, 20, 20, bg_alpha));
            HudCanvas::stroke_rrect(pm, scale, mx, body_top, map_w, body_h, 8.0, 1.0, col_rgba(255, 255, 255, 24));
            let merged = self.bounds_a.merge(&self.bounds_b);
            HudCanvas::draw_dual_mini_track(
                pm,
                scale,
                mx,
                body_top,
                map_w,
                body_h,
                &self.track_a[..self.track_a_len],
                &self.track_b[..self.track_b_len],
                merged,
                self.has_a.then_some((fa.pos_x, fa.pos_z)),
                self.has_b.then_some((fb.pos_x, fb.pos_z)),
            );
            mx + map_w + 8.0
        } else {
            x + pad + side_w + 10.0
        };

        self.draw_pk_card(pm, scale, b_x, body_top, side_w, body_h, "B", &name_b, spd_b, unit, gear_b, rpm_b, COL_CYAN, bg_alpha);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pk_card(
        &mut self,
        pm: &mut Pixmap,
        scale: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tag: &str,
        name: &str,
        spd: f32,
        unit: &str,
        gear: &str,
        rpm_frac: f32,
        accent: [u8; 3],
        bg_alpha: u8,
    ) {
        HudCanvas::fill_rrect(pm, scale, x, y, w, h, 8.0, col_rgba(20, 20, 20, bg_alpha));
        HudCanvas::stroke_rrect(pm, scale, x, y, w, h, 8.0, 1.2, col_rgba(accent[0], accent[1], accent[2], 145));

        self.canvas.draw_text(
            pm,
            scale,
            &format!("{tag} · {name}"),
            x + 8.0,
            y + 6.0,
            (w - 16.0).max(20.0),
            9.5,
            true,
            false,
            Align::Left,
            accent,
            245,
        );

        let spd_font = (h * 0.34).clamp(20.0, 36.0);
        let mid_y = y + h * 0.48;
        self.canvas.draw_text(
            pm,
            scale,
            &format!("{spd:.0}"),
            x + 10.0,
            mid_y - spd_font * 0.56,
            w * 0.62,
            spd_font,
            true,
            true,
            Align::Left,
            COL_TEXT_HI,
            255,
        );
        self.canvas.draw_text(
            pm,
            scale,
            unit,
            x + 10.0,
            mid_y + spd_font * 0.42,
            48.0,
            8.5,
            false,
            true,
            Align::Left,
            COL_TEXT_MUTED,
            225,
        );
        self.canvas.draw_text(
            pm,
            scale,
            gear,
            x + w - 44.0,
            mid_y - 14.0,
            34.0,
            22.0,
            true,
            true,
            Align::Right,
            accent,
            255,
        );

        let bar_x = x + 8.0;
        let bar_y = y + h - 14.0;
        let bar_w = (w - 16.0).max(12.0);
        HudCanvas::fill_rrect(pm, scale, bar_x, bar_y, bar_w, 7.0, 3.5, col_rgba(36, 36, 36, bg_alpha));
        if rpm_frac > 0.01 {
            let col = if rpm_frac >= 0.92 { COL_RED } else { accent };
            HudCanvas::fill_rrect(
                pm,
                scale,
                bar_x,
                bar_y,
                (bar_w * rpm_frac).max(4.0),
                7.0,
                3.5,
                col_rgba(col[0], col[1], col[2], 240),
            );
        }
    }

    fn hit_test(&self, lx: f32, ly: f32) -> HitZone {
        if self.locked {
            return HitZone::None;
        }
        // Check interactive buttons and resize grip before DragBar fallback
        for r in &self.hit_rects {
            if r.zone != HitZone::DragBar && r.contains(lx, ly) {
                return r.zone;
            }
        }
        for r in &self.hit_rects {
            if r.zone == HitZone::DragBar && r.contains(lx, ly) {
                return r.zone;
            }
        }
        HitZone::None
    }
}

impl ApplicationHandler<HudUserEvent> for ForzaHudApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("WireLoom Forza HUD")
            .with_inner_size(LogicalSize::new(self.saved_w as f64, self.saved_h as f64))
            .with_min_inner_size(LogicalSize::new(320.0, 86.0))
            .with_transparent(true)
            .with_decorations(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_resizable(true);
        let win = Arc::new(event_loop.create_window(attrs).expect("create hud window"));
        win.set_outer_position(PhysicalPosition::new(self.saved_x, self.saved_y));
        let _ = win.set_cursor_hittest(!self.locked);
        #[cfg(target_os = "windows")]
        win32_hud::apply_click_through(&win, self.locked);

        let gpu = HudGpu::new(win.clone());
        self.window = Some(win);
        self.gpu = Some(gpu);
        let _ = self.poll_shm();
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: HudUserEvent) {
        match event {
            HudUserEvent::ToggleLock => {
                self.locked = !self.locked;
                self.apply_lock_state();
            }
            HudUserEvent::ToggleVisible => {
                self.visible = !self.visible;
                if let Some(w) = &self.window {
                    w.set_visible(self.visible);
                    if self.visible {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.persist_config(true);
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(g) = self.gpu.as_mut() {
                    g.resize(size.width, size.height);
                }
                if let Some(w) = &self.window {
                    let sc = w.scale_factor().max(1.0);
                    self.saved_w = ((size.width as f64) / sc).round() as u32;
                    self.saved_h = ((size.height as f64) / sc).round() as u32;
                    self.config_dirty = true;
                    w.request_redraw();
                }
            }
            WindowEvent::Moved(pos) => {
                if !self.locked {
                    self.saved_x = pos.x;
                    self.saved_y = pos.y;
                    self.config_dirty = true;
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(w) = &self.window {
                    let sc = w.scale_factor().max(1.0) as f32;
                    let lx = position.x as f32 / sc;
                    let ly = position.y as f32 / sc;
                    self.cursor_logical = (lx, ly);
                    let zone = self.hit_test(lx, ly);
                    if zone != self.hovered_zone {
                        self.hovered_zone = zone;
                        let icon = match zone {
                            HitZone::ResizeGrip => CursorIcon::NwseResize,
                            HitZone::BtnStd
                            | HitZone::BtnCompact
                            | HitZone::BtnDual
                            | HitZone::BtnMap
                            | HitZone::BtnOpDown
                            | HitZone::BtnOpUp
                            | HitZone::BtnLock
                            | HitZone::BtnClose => CursorIcon::Pointer,
                            _ if !self.locked => CursorIcon::Grab,
                            _ => CursorIcon::Default,
                        };
                        w.set_cursor(icon);
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if self.hovered_zone != HitZone::None {
                    self.hovered_zone = HitZone::None;
                    if let Some(w) = &self.window {
                        w.set_cursor(CursorIcon::Default);
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                if self.locked {
                    return;
                }
                let zone = self.hit_test(self.cursor_logical.0, self.cursor_logical.1);
                match zone {
                    HitZone::BtnClose => {
                        self.persist_config(true);
                        event_loop.exit();
                    }
                    HitZone::BtnLock => {
                        self.locked = true;
                        self.apply_lock_state();
                    }
                    HitZone::BtnStd => self.set_layout_mode(HudLayoutMode::Standard),
                    HitZone::BtnCompact => self.set_layout_mode(HudLayoutMode::Compact),
                    HitZone::BtnDual => self.set_layout_mode(HudLayoutMode::DualPk),
                    HitZone::BtnMap => {
                        self.show_minimap = !self.show_minimap;
                        self.persist_config(true);
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                    }
                    HitZone::BtnOpDown => {
                        self.opacity = ((self.opacity - 0.1) * 20.0).round() / 20.0;
                        self.opacity = self.opacity.clamp(0.25, 1.0);
                        self.persist_config(true);
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                    }
                    HitZone::BtnOpUp => {
                        self.opacity = ((self.opacity + 0.1) * 20.0).round() / 20.0;
                        self.opacity = self.opacity.clamp(0.25, 1.0);
                        self.persist_config(true);
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                    }
                    HitZone::ResizeGrip => {
                        if let Some(w) = &self.window {
                            let _ = w.drag_resize_window(ResizeDirection::SouthEast);
                        }
                    }
                    HitZone::DragBar | HitZone::None => {
                        if let Some(w) = &self.window {
                            let _ = w.drag_window();
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Right,
                ..
            } if !self.locked => {
                self.persist_config(true);
                event_loop.exit();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if matches!(event.logical_key, Key::Named(NamedKey::Escape))
                    || matches!(event.logical_key.as_ref(), Key::Character("q" | "Q"))
                {
                    self.persist_config(true);
                    event_loop.exit();
                } else if matches!(event.logical_key.as_ref(), Key::Character("l" | "L")) {
                    self.locked = !self.locked;
                    self.apply_lock_state();
                } else if matches!(event.logical_key.as_ref(), Key::Character("m" | "M")) {
                    self.set_layout_mode(self.layout_mode.next());
                } else if matches!(event.logical_key.as_ref(), Key::Character("t" | "T")) {
                    self.show_minimap = !self.show_minimap;
                    self.persist_config(true);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                } else if matches!(event.logical_key.as_ref(), Key::Character("r" | "R")) {
                    self.reset_position();
                } else if matches!(event.logical_key.as_ref(), Key::Character("+" | "=")) {
                    self.opacity = (self.opacity + 0.1).min(1.0);
                    self.persist_config(true);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                } else if matches!(event.logical_key.as_ref(), Key::Character("-" | "_")) {
                    self.opacity = (self.opacity - 0.1).max(0.25);
                    self.persist_config(true);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let _ = self.poll_shm();
                let streaming = self.hdr.is_streaming();
                self.was_streaming = streaming;
                if streaming {
                    self.vsync_frames += 1;
                    let dt = self.vsync_win_start.elapsed().as_secs_f32();
                    if dt >= 0.5 {
                        let fps = self.vsync_frames as f32 / dt;
                        self.measured_fps = if self.measured_fps < 0.1 {
                            fps
                        } else {
                            self.measured_fps * 0.35 + fps * 0.65
                        };
                        self.vsync_frames = 0;
                        self.vsync_win_start = Instant::now();
                    }
                } else {
                    self.measured_fps = 0.0;
                    self.vsync_frames = 0;
                    self.vsync_win_start = Instant::now();
                }
                self.render_hud();
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.persist_config(true);
        // Release EGL/wgpu surface while Wayland display connection is still alive.
        self.gpu = None;
        self.window = None;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.config_dirty {
            self.persist_config(false);
        }
        if !self.visible {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if self.reader.is_none() {
            self.reader = ForzaShmReader::open(&self.shm_path).ok();
        }
        let (has_new, streaming) = self
            .reader
            .as_ref()
            .map(|r| {
                let g = r.current_generation();
                (g != self.last_gen, r.read_header().is_streaming())
            })
            .unwrap_or((false, false));
        if has_new || self.was_streaming != streaming {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(if streaming { 4 } else { 500 }),
            ));
        } else {
            // Near-0% idle CPU sleep when Forza isn't streaming (500ms SHM check),
            // or 8ms paced wait while streaming between packets.
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(if streaming { 8 } else { 500 }),
            ));
        }
    }
}

pub fn run_forza_hud(
    shm_path: Option<PathBuf>,
    layout: &str,
    opacity: f32,
    locked: bool,
    show_minimap: bool,
    reset_pos: bool,
) {
    let path = shm_path.unwrap_or_else(default_forza_shm_path);
    let saved = HudSavedConfig::load();
    let layout_mode = HudLayoutMode::from_str(layout);
    let (def_w, def_h) = layout_mode.default_size();

    let (init_x, init_y, init_w, init_h) = if reset_pos {
        (48, 48, def_w, def_h)
    } else {
        let w = saved.width.clamp(320, 1400);
        let h = if layout_mode == HudLayoutMode::Compact && saved.height > 140 {
            def_h
        } else if layout_mode != HudLayoutMode::Compact && saved.height < 165 {
            def_h
        } else {
            saved.height.clamp(86, 680)
        };
        (
            saved.x.clamp(-3840, 7680),
            saved.y.clamp(-2160, 4320),
            w,
            h,
        )
    };

    let event_loop = EventLoop::<HudUserEvent>::with_user_event()
        .build()
        .expect("create HUD event loop");
    let _proxy: EventLoopProxy<HudUserEvent> = event_loop.create_proxy();

    #[cfg(target_os = "windows")]
    let hotkeys = Some(win32_hud::GlobalHotkeys::start(_proxy));

    let mut app = ForzaHudApp {
        shm_path: path,
        reader: None,
        gpu: None,
        window: None,
        canvas: HudCanvas::new(),
        pixmap: None,
        hdr: ForzaShmHeader::default(),
        slot_a: ForzaDriverSlot::default(),
        slot_b: ForzaDriverSlot::default(),
        has_a: false,
        has_b: false,
        track_a: vec![ForzaTrackPoint::default(); FORZA_TRACK_POINTS],
        track_a_len: 0,
        bounds_a: ForzaTrackBounds::empty(),
        track_b: vec![ForzaTrackPoint::default(); FORZA_TRACK_POINTS],
        track_b_len: 0,
        bounds_b: ForzaTrackBounds::empty(),
        g_trail: vec![ForzaGPoint::default(); FORZA_G_TRAIL_POINTS],
        g_trail_len: 0,
        last_gen: 0,
        was_streaming: false,
        vsync_win_start: Instant::now(),
        vsync_frames: 0,
        measured_fps: 0.0,
        layout_mode,
        opacity: opacity.clamp(0.25, 1.0),
        show_minimap,
        locked,
        visible: true,
        saved_x: init_x,
        saved_y: init_y,
        saved_w: init_w,
        saved_h: init_h,
        config_dirty: reset_pos,
        last_save_at: Instant::now(),
        hit_rects: Vec::with_capacity(16),
        hovered_zone: HitZone::None,
        cursor_logical: (0.0, 0.0),
        #[cfg(target_os = "windows")]
        _hotkeys: hotkeys,
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("wireloom-viewer hud exited with error: {e}");
    }
}

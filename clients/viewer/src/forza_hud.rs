use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId, WindowLevel};
use wireloom_forza::{ForzaDriverSlot, ForzaShmReader, default_forza_shm_path};

/// Pure GPU vector motorsport HUD rendered in WGSL (zero font deps, crisp at 4K/HiDPI, 0 alloc/frame).
/// Renders 24-LED shift strip, RPM arc/bar, digital speed (7-seg), gear, throttle/brake/steer, and G-dot.
const HUD_WGSL: &str = r#"
struct HudUniform {
    rpm_norm: f32,
    throttle: f32,
    brake: f32,
    steer: f32,
    g_lat: f32,
    g_long: f32,
    speed_disp: f32,
    gear_code: f32,   // -1=R, 0=N, 1..10
    streaming: f32,
    flags: f32,       // bit0=abs, bit1=spin, bit2=air
    aspect: f32,
    close_hover: f32,
    opacity: f32,     // 0.25..1.0 backdrop opacity
    layout_mode: f32, // 0=standard, 1=compact, 2=dual
    speed_b_disp: f32,
    rpm_b_norm: f32,
};

@group(0) @binding(0) var<uniform> h: HudUniform;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var p = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(p[idx], 0.0, 1.0);
    out.uv = vec2<f32>(p[idx].x * 0.5 + 0.5, 0.5 - p[idx].y * 0.5);
    return out;
}

fn seg_mask(digit: i32) -> u32 {
    // bits: a=1, b=2, c=4, d=8, e=16, f=32, g=64
    switch (digit) {
        case 0: { return 63u; }
        case 1: { return 6u; }
        case 2: { return 91u; }
        case 3: { return 79u; }
        case 4: { return 102u; }
        case 5: { return 109u; }
        case 6: { return 125u; }
        case 7: { return 7u; }
        case 8: { return 127u; }
        case 9: { return 111u; }
        case -1: { return 49u; } // R approx
        case -2: { return 55u; } // N approx
        default: { return 64u; }
    }
}

fn in_rect(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    return select(0.0, 1.0, p.x >= a.x && p.x <= b.x && p.y >= a.y && p.y <= b.y);
}

fn draw_7seg(p: vec2<f32>, digit: i32) -> f32 {
    let m = seg_mask(digit);
    let t = 0.16;
    var v = 0.0;
    if ((m & 1u) != 0u)  { v = max(v, in_rect(p, vec2<f32>(0.15, 0.00), vec2<f32>(0.85, t))); }
    if ((m & 2u) != 0u)  { v = max(v, in_rect(p, vec2<f32>(0.82, 0.08), vec2<f32>(1.00, 0.48))); }
    if ((m & 4u) != 0u)  { v = max(v, in_rect(p, vec2<f32>(0.82, 0.52), vec2<f32>(1.00, 0.92))); }
    if ((m & 8u) != 0u)  { v = max(v, in_rect(p, vec2<f32>(0.15, 1.0 - t), vec2<f32>(0.85, 1.00))); }
    if ((m & 16u) != 0u) { v = max(v, in_rect(p, vec2<f32>(0.00, 0.52), vec2<f32>(0.18, 0.92))); }
    if ((m & 32u) != 0u) { v = max(v, in_rect(p, vec2<f32>(0.00, 0.08), vec2<f32>(0.18, 0.48))); }
    if ((m & 64u) != 0u) { v = max(v, in_rect(p, vec2<f32>(0.15, 0.43), vec2<f32>(0.85, 0.57))); }
    return v;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let op = clamp(h.opacity, 0.25, 1.0);
    // Translucent dark carbon backdrop pill
    var col = vec3<f32>(0.04, 0.06, 0.09);
    var alpha = 0.72 * op;

    // 1px accent frame
    let border = (uv.x < 0.006 || uv.x > 0.994 || uv.y < 0.015 || uv.y > 0.985);
    if (border) {
        col = select(vec3<f32>(0.22, 0.28, 0.36), vec3<f32>(0.0, 0.85, 0.95), h.streaming > 0.5);
        alpha = 0.9 * op;
    }

    // 24-LED shift bar across top (leaving top-right corner clear for close button)
    if (uv.y >= 0.06 && uv.y <= 0.16 && uv.x >= 0.03 && uv.x <= 0.895) {
        let local_x = (uv.x - 0.03) / 0.865;
        let idx = floor(local_x * 24.0);
        let cell = fract(local_x * 24.0);
        if (cell > 0.12 && cell < 0.88) {
            let frac = (idx + 0.5) / 24.0;
            let lit = h.rpm_norm >= frac && h.streaming > 0.5;
            var led = vec3<f32>(0.14, 0.18, 0.24);
            if (lit) {
                if (frac < 0.65) { led = vec3<f32>(0.10, 0.92, 0.52); }
                else if (frac < 0.86) { led = vec3<f32>(1.00, 0.72, 0.10); }
                else { led = vec3<f32>(1.00, 0.18, 0.24); }
            }
            col = led;
            alpha = 0.95;
        }
    }

    // Top-right close button (X) so HUD can always be closed directly from UI
    if (uv.x >= 0.915 && uv.x <= 0.985 && uv.y >= 0.04 && uv.y <= 0.24) {
        let hovered = h.close_hover > 0.5;
        col = select(vec3<f32>(0.15, 0.20, 0.28), vec3<f32>(0.88, 0.20, 0.26), hovered);
        alpha = 0.96;
        let lx = (uv.x - 0.950) / 0.035;
        let ly = (uv.y - 0.140) / 0.100;
        let in_glyph = abs(lx) <= 0.52 && abs(ly) <= 0.52;
        if (in_glyph && (abs(lx - ly) < 0.18 || abs(lx + ly) < 0.18)) {
            col = vec3<f32>(0.97, 0.98, 1.00);
            alpha = 1.0;
        }
    }

    // RPM linear fill bar
    if (uv.y >= 0.20 && uv.y <= 0.24 && uv.x >= 0.03 && uv.x <= 0.895) {
        let lx = (uv.x - 0.03) / 0.865;
        col = select(
            vec3<f32>(0.10, 0.14, 0.20),
            mix(vec3<f32>(0.0, 0.85, 0.95), vec3<f32>(1.0, 0.20, 0.28), smoothstep(0.75, 1.0, lx)),
            lx <= clamp(h.rpm_norm, 0.0, 1.0) && h.streaming > 0.5
        );
        alpha = 0.92;
    }

    // Digital 3-digit speed (left-center)
    let spd = i32(clamp(round(h.speed_disp), 0.0, 999.0));
    let d2 = (spd / 100) % 10;
    let d1 = (spd / 10) % 10;
    let d0 = spd % 10;
    let spd_col = select(vec3<f32>(0.38, 0.45, 0.55), vec3<f32>(0.96, 0.99, 1.00), h.streaming > 0.5);
    if (uv.y >= 0.34 && uv.y <= 0.78) {
        let sy = (uv.y - 0.34) / 0.44;
        if (uv.x >= 0.05 && uv.x <= 0.15 && d2 > 0) {
            let v = draw_7seg(vec2<f32>((uv.x - 0.05) / 0.10, sy), d2);
            if (v > 0.5) { col = spd_col; alpha = 1.0; }
        } else if (uv.x >= 0.17 && uv.x <= 0.27 && (d2 > 0 || d1 > 0)) {
            let v = draw_7seg(vec2<f32>((uv.x - 0.17) / 0.10, sy), d1);
            if (v > 0.5) { col = spd_col; alpha = 1.0; }
        } else if (uv.x >= 0.29 && uv.x <= 0.39) {
            let v = draw_7seg(vec2<f32>((uv.x - 0.29) / 0.10, sy), d0);
            if (v > 0.5) { col = spd_col; alpha = 1.0; }
        }
    }

    // Gear badge box (center)
    if (uv.x >= 0.44 && uv.x <= 0.57 && uv.y >= 0.32 && uv.y <= 0.80) {
        col = select(vec3<f32>(0.08, 0.12, 0.18), vec3<f32>(0.04, 0.24, 0.32), h.streaming > 0.5);
        let gx = (uv.x - 0.46) / 0.09;
        let gy = (uv.y - 0.38) / 0.36;
        if (gx >= 0.0 && gx <= 1.0 && gy >= 0.0 && gy <= 1.0) {
            let gc = i32(round(h.gear_code));
            let gdig = select(select(gc, -1, gc < 0), -2, gc == 0);
            let v = draw_7seg(vec2<f32>(gx, gy), gdig);
            if (v > 0.5) { col = vec3<f32>(0.0, 0.92, 1.0); alpha = 1.0; }
        }
    }

    // Throttle (green) & Brake (red) vertical bars
    if (uv.x >= 0.62 && uv.x <= 0.66 && uv.y >= 0.32 && uv.y <= 0.82) {
        let fy = 1.0 - (uv.y - 0.32) / 0.50;
        col = select(vec3<f32>(0.10, 0.14, 0.18), vec3<f32>(0.12, 0.92, 0.48), fy <= h.throttle);
        alpha = 0.94;
    }
    if (uv.x >= 0.68 && uv.x <= 0.72 && uv.y >= 0.32 && uv.y <= 0.82) {
        let fy = 1.0 - (uv.y - 0.32) / 0.50;
        col = select(vec3<f32>(0.10, 0.14, 0.18), vec3<f32>(0.98, 0.24, 0.28), fy <= h.brake);
        alpha = 0.94;
    }

    // Mini G-Force radar circle (standard) OR Rival B speed readout (dual PK mode)
    if (h.layout_mode > 1.5) {
        // Dual PK mode: show Rival B 3-digit speed (red tint) + RPM bar on the right
        let spdb = i32(clamp(round(h.speed_b_disp), 0.0, 999.0));
        let b2 = (spdb / 100) % 10;
        let b1 = (spdb / 10) % 10;
        let b0 = spdb % 10;
        let rcol = select(vec3<f32>(0.42, 0.36, 0.40), vec3<f32>(1.0, 0.36, 0.42), h.streaming > 0.5);
        if (uv.y >= 0.34 && uv.y <= 0.72) {
            let sy = (uv.y - 0.34) / 0.38;
            if (uv.x >= 0.74 && uv.x <= 0.81 && b2 > 0) {
                let v = draw_7seg(vec2<f32>((uv.x - 0.74) / 0.07, sy), b2);
                if (v > 0.5) { col = rcol; alpha = 1.0; }
            } else if (uv.x >= 0.825 && uv.x <= 0.895 && (b2 > 0 || b1 > 0)) {
                let v = draw_7seg(vec2<f32>((uv.x - 0.825) / 0.07, sy), b1);
                if (v > 0.5) { col = rcol; alpha = 1.0; }
            } else if (uv.x >= 0.91 && uv.x <= 0.98) {
                let v = draw_7seg(vec2<f32>((uv.x - 0.91) / 0.07, sy), b0);
                if (v > 0.5) { col = rcol; alpha = 1.0; }
            }
        }
        if (uv.y >= 0.78 && uv.y <= 0.84 && uv.x >= 0.74 && uv.x <= 0.98) {
            let lx = (uv.x - 0.74) / 0.24;
            col = select(vec3<f32>(0.12, 0.14, 0.20), vec3<f32>(1.0, 0.28, 0.36), lx <= clamp(h.rpm_b_norm, 0.0, 1.0));
            alpha = 0.92;
        }
    } else if (h.layout_mode < 0.5) {
        let gcenter = vec2<f32>(0.855, 0.57);
        let gscale = vec2<f32>(h.aspect, 1.0);
        let gd = (uv - gcenter) * gscale;
        let r = length(gd);
        if (r < 0.24) {
            col = vec3<f32>(0.06, 0.09, 0.14);
            if (abs(r - 0.23) < 0.012 || abs(r - 0.115) < 0.008 || abs(gd.x) < 0.006 || abs(gd.y) < 0.006) {
                col = vec3<f32>(0.22, 0.34, 0.44);
            }
            let dot = vec2<f32>(clamp(h.g_lat / 2.2, -1.0, 1.0), clamp(-h.g_long / 2.2, -1.0, 1.0)) * 0.21;
            if (length(gd - dot) < 0.035) {
                col = vec3<f32>(1.0, 0.75, 0.12);
            }
            alpha = 0.94 * op;
        }
    }

    // Steering bar along bottom
    if (uv.y >= 0.88 && uv.y <= 0.93 && uv.x >= 0.03 && uv.x <= 0.72) {
        let sx = (uv.x - 0.03) / 0.69 * 2.0 - 1.0;
        col = vec3<f32>(0.10, 0.14, 0.20);
        let s = clamp(h.steer, -1.0, 1.0);
        if ((s >= 0.0 && sx >= 0.0 && sx <= s) || (s < 0.0 && sx <= 0.0 && sx >= s)) {
            col = vec3<f32>(0.0, 0.85, 0.95);
        }
        alpha = 0.92;
    }

    return vec4<f32>(col, alpha);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HudUniform {
    rpm_norm: f32,
    throttle: f32,
    brake: f32,
    steer: f32,
    g_lat: f32,
    g_long: f32,
    speed_disp: f32,
    gear_code: f32,
    streaming: f32,
    flags: f32,
    aspect: f32,
    close_hover: f32,
    opacity: f32,
    layout_mode: f32,
    speed_b_disp: f32,
    rpm_b_norm: f32,
}

impl HudUniform {
    fn as_bytes(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                self as *const Self as *const u8,
                std::mem::size_of::<Self>(),
            )
        }
    }
}

struct HudGpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl HudGpu {
    fn new(window: Arc<Window>) -> Self {
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone()).expect("surface");
        let adapter = pollster_block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
        }))
        .expect("wgpu adapter");
        let (device, queue) =
            pollster_block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("wgpu device");

        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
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

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("forza-hud-wgsl"),
            source: wgpu::ShaderSource::Wgsl(HUD_WGSL.into()),
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud-uniform"),
            size: std::mem::size_of::<HudUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud-bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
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
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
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

        Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            uniform_buf,
            bind_group,
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    fn render(&mut self, mut u: HudUniform) {
        u.aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        self.queue.write_buffer(&self.uniform_buf, 0, u.as_bytes());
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

struct ForzaHudApp {
    shm_path: PathBuf,
    reader: Option<ForzaShmReader>,
    // Drop GPU/wgpu surface strictly BEFORE the Wayland Window to avoid EGL wl_display UAF SIGSEGV.
    gpu: Option<HudGpu>,
    window: Option<Arc<Window>>,
    slot_scratch: ForzaDriverSlot,
    slot_b_scratch: ForzaDriverSlot,
    last_gen: u64,
    was_streaming: bool,
    close_hovered: bool,
    opacity: f32,
    layout_mode: u8, // 0=standard, 1=compact, 2=dual
    locked: bool,
}

impl ForzaHudApp {
    fn is_in_close_rect(u: f32, v: f32) -> bool {
        (0.905..=0.995).contains(&u) && (0.01..=0.27).contains(&v)
    }

    fn size_for_layout(mode: u8) -> LogicalSize<f64> {
        match mode {
            1 => LogicalSize::new(360.0, 96.0),
            2 => LogicalSize::new(500.0, 148.0),
            _ => LogicalSize::new(430.0, 142.0),
        }
    }

    fn sample_uniform(&mut self) -> (HudUniform, bool) {
        if self.reader.is_none() {
            self.reader = ForzaShmReader::open(&self.shm_path).ok();
        }
        let close_hover = if self.close_hovered { 1.0 } else { 0.0 };
        let base_u = HudUniform {
            close_hover,
            opacity: self.opacity,
            layout_mode: self.layout_mode as f32,
            ..HudUniform::default()
        };
        let Some(reader) = self.reader.as_ref() else {
            return (base_u, false);
        };
        let hdr = reader.read_header();
        let streaming = hdr.is_streaming();
        if !reader.read_driver_into(hdr.primary_driver_idx as usize, &mut self.slot_scratch) {
            return (base_u, streaming);
        }
        let f = &self.slot_scratch.curr;
        let rpm_norm = if f.max_rpm > 1.0 {
            (f.rpm / f.max_rpm).clamp(0.0, 1.05)
        } else {
            0.0
        };
        let gear_code = match f.gear_raw {
            0 => -1.0,
            11 => 0.0,
            g => g.min(10) as f32,
        };
        let spd = if hdr.use_imperial {
            f.speed_mph
        } else {
            f.speed_kph
        };
        let (speed_b_disp, rpm_b_norm) = if hdr.secondary_driver_idx != u32::MAX
            && reader.read_driver_into(hdr.secondary_driver_idx as usize, &mut self.slot_b_scratch)
        {
            let fb = &self.slot_b_scratch.curr;
            let sb = if hdr.use_imperial {
                fb.speed_mph
            } else {
                fb.speed_kph
            };
            let rb = if fb.max_rpm > 1.0 {
                (fb.rpm / fb.max_rpm).clamp(0.0, 1.05)
            } else {
                0.0
            };
            (sb, rb)
        } else {
            (0.0, 0.0)
        };
        let u = HudUniform {
            rpm_norm,
            throttle: f.throttle,
            brake: f.brake,
            steer: f.steer,
            g_lat: f.g_lat,
            g_long: f.g_long,
            speed_disp: spd,
            gear_code,
            streaming: if streaming { 1.0 } else { 0.0 },
            flags: f.flags as f32,
            aspect: 3.0,
            close_hover,
            opacity: self.opacity,
            layout_mode: self.layout_mode as f32,
            speed_b_disp,
            rpm_b_norm,
        };
        (u, streaming)
    }
}

impl ApplicationHandler for ForzaHudApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("WireLoom Forza HUD")
            .with_inner_size(Self::size_for_layout(self.layout_mode))
            .with_transparent(true)
            .with_decorations(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_resizable(true);
        let win = Arc::new(event_loop.create_window(attrs).expect("create hud window"));
        if self.locked {
            let _ = win.set_cursor_hittest(false);
        }
        let gpu = HudGpu::new(win.clone());
        self.window = Some(win);
        self.gpu = Some(gpu);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(g) = self.gpu.as_mut() {
                    g.resize(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(w) = &self.window {
                    let sz = w.inner_size();
                    let u = (position.x as f32) / (sz.width.max(1) as f32);
                    let v = (position.y as f32) / (sz.height.max(1) as f32);
                    let hovered = Self::is_in_close_rect(u, v);
                    if hovered != self.close_hovered {
                        self.close_hovered = hovered;
                        w.set_cursor(if hovered {
                            CursorIcon::Pointer
                        } else {
                            CursorIcon::Grab
                        });
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if self.close_hovered {
                    self.close_hovered = false;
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
                if self.close_hovered {
                    event_loop.exit();
                } else if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Right,
                ..
            } => {
                event_loop.exit();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if matches!(event.logical_key, Key::Named(NamedKey::Escape))
                    || matches!(event.logical_key.as_ref(), Key::Character("q" | "Q"))
                {
                    event_loop.exit();
                } else if matches!(event.logical_key.as_ref(), Key::Character("l" | "L")) {
                    self.locked = !self.locked;
                    if let Some(w) = &self.window {
                        let _ = w.set_cursor_hittest(!self.locked);
                    }
                } else if matches!(event.logical_key.as_ref(), Key::Character("m" | "M")) {
                    self.layout_mode = (self.layout_mode + 1) % 3;
                    if let Some(w) = &self.window {
                        let _ = w.request_inner_size(Self::size_for_layout(self.layout_mode));
                        w.request_redraw();
                    }
                } else if matches!(event.logical_key.as_ref(), Key::Character("+" | "=")) {
                    self.opacity = (self.opacity + 0.1).min(1.0);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                } else if matches!(event.logical_key.as_ref(), Key::Character("-" | "_")) {
                    self.opacity = (self.opacity - 0.1).max(0.25);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let (u, streaming) = self.sample_uniform();
                self.was_streaming = streaming;
                if let Some(r) = self.reader.as_ref() {
                    self.last_gen = r.current_generation();
                }
                if let Some(g) = self.gpu.as_mut() {
                    g.render(u);
                }
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Release EGL/wgpu surface while Wayland display connection is still alive.
        self.gpu = None;
        self.window = None;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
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
            // Idle zero-CPU sleep when Forza isn't streaming (or 8ms paced wait while streaming with no new packet).
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(if streaming { 8 } else { 500 }),
            ));
        }
    }
}

pub fn run_forza_hud(shm_path: Option<PathBuf>, layout: &str, opacity: f32, locked: bool) {
    let path = shm_path.unwrap_or_else(default_forza_shm_path);
    let layout_mode = match layout.trim().to_ascii_lowercase().as_str() {
        "compact" => 1,
        "dual" | "dual_pk" | "pk" => 2,
        _ => 0,
    };
    let event_loop = EventLoop::new().expect("create HUD event loop");
    let mut app = ForzaHudApp {
        shm_path: path,
        reader: None,
        window: None,
        gpu: None,
        slot_scratch: ForzaDriverSlot::default(),
        slot_b_scratch: ForzaDriverSlot::default(),
        last_gen: 0,
        was_streaming: false,
        close_hovered: false,
        opacity: opacity.clamp(0.25, 1.0),
        layout_mode,
        locked,
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("wireloom-viewer hud exited with error: {e}");
    }
}

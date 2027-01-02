use std::f32::consts::PI;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    BorderStyle, Bounds, Context, Edges, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point,
    Render, Rgba, StrokeOptions, Window, canvas, div, fill, point, prelude::*, px, quad, rgb, rgba,
    size, transparent_black,
};
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_MAX_DRIVERS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS,
    ForzaDriverSlot, ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTracePoint,
    ForzaTrackBounds, ForzaTrackPoint, SpeedScaleDamper, car_class_to_str,
    decimate_trace_time_anchored, drivetrain_to_str, format_lap_time, tire_temp_rgb,
};
use wireloom_ui_common::{RefreshRateMeter, Strings, ThemeTokens};

const FORZA_TRACE_WINDOW_SEC: f32 = 60.0;
const FORZA_TRACE_BUCKET_SEC: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForzaPanelMode {
    Split = 0,
    Map = 1,
    Chart = 2,
    Pro = 3,
}

#[derive(Clone, Debug)]
pub struct ForzaDriverSummary {
    pub driver_id: String,
    pub display_name: String,
}

/// Immutable frame snapshot shared via `Arc` across all canvas closures (ZERO per-frame Vec clones!).
pub struct ForzaFrameData {
    pub has_primary: bool,
    pub has_secondary: bool,
    pub dual_pk: bool,
    pub panel_mode: ForzaPanelMode,
    pub imperial: bool,
    pub primary: ForzaDriverSlot,
    pub secondary: ForzaDriverSlot,
    pub track_a: Vec<ForzaTrackPoint>,
    pub track_b: Vec<ForzaTrackPoint>,
    pub bounds_a: ForzaTrackBounds,
    pub bounds_b: ForzaTrackBounds,
    pub trace_spd: Vec<(f32, f32)>,
    pub trace_rpm: Vec<(f32, f32)>,
    pub trace_thr: Vec<(f32, f32)>,
    pub speed_scale_max: f32,
    pub g_trail: Vec<ForzaGPoint>,
    pub theme: ThemeTokens,
}

impl Default for ForzaFrameData {
    fn default() -> Self {
        Self {
            has_primary: false,
            has_secondary: false,
            dual_pk: false,
            panel_mode: ForzaPanelMode::Split,
            imperial: false,
            primary: ForzaDriverSlot::default(),
            secondary: ForzaDriverSlot::default(),
            track_a: Vec::new(),
            track_b: Vec::new(),
            bounds_a: ForzaTrackBounds::empty(),
            bounds_b: ForzaTrackBounds::empty(),
            trace_spd: Vec::new(),
            trace_rpm: Vec::new(),
            trace_thr: Vec::new(),
            speed_scale_max: 380.0,
            g_trail: Vec::new(),
            theme: ThemeTokens::from_hex("#52525B"),
        }
    }
}

pub struct ForzaGpuiState {
    pub shm_path: Option<String>,
    reader: Option<ForzaShmReader>,
    pub streaming: bool,
    pub udp_listening: bool,
    pub demo_active: bool,
    pub demo_dual: bool,
    pub demo_hz: u32,
    pub dual_pk_mode: bool,
    pub auto_follow: bool,
    pub panel_mode: ForzaPanelMode,
    pub use_imperial: bool,
    pub recording: bool,
    pub auto_reset_enabled: bool,
    pub last_auto_reset_seq: u32,
    pub auto_reset_hint_until: Option<Instant>,
    pub driver_count: u32,
    pub last_gen: u64,
    pub hdr: ForzaShmHeader,
    pub primary: ForzaDriverSlot,
    pub secondary: ForzaDriverSlot,
    pub has_primary: bool,
    pub has_secondary: bool,
    track_a: Vec<ForzaTrackPoint>,
    track_a_len: usize,
    bounds_a: ForzaTrackBounds,
    track_b: Vec<ForzaTrackPoint>,
    track_b_len: usize,
    bounds_b: ForzaTrackBounds,
    trace: Vec<ForzaTracePoint>,
    trace_len: usize,
    g_trail: Vec<ForzaGPoint>,
    g_trail_len: usize,
    speed_damper: SpeedScaleDamper,
    speed_scale_max: f32,
    pub theme: ThemeTokens,
    pub rate: RefreshRateMeter,
    cached_frame: Arc<ForzaFrameData>,
    scratch_slot: ForzaDriverSlot,
}

impl Default for ForzaGpuiState {
    fn default() -> Self {
        Self {
            shm_path: None,
            reader: None,
            streaming: false,
            udp_listening: false,
            demo_active: false,
            demo_dual: false,
            demo_hz: 120,
            dual_pk_mode: false,
            auto_follow: true,
            panel_mode: ForzaPanelMode::Split,
            use_imperial: false,
            recording: false,
            auto_reset_enabled: true,
            last_auto_reset_seq: 0,
            auto_reset_hint_until: None,
            driver_count: 0,
            last_gen: 0,
            hdr: ForzaShmHeader::default(),
            primary: ForzaDriverSlot::default(),
            secondary: ForzaDriverSlot::default(),
            has_primary: false,
            has_secondary: false,
            track_a: vec![ForzaTrackPoint::default(); FORZA_TRACK_POINTS],
            track_a_len: 0,
            bounds_a: ForzaTrackBounds::empty(),
            track_b: vec![ForzaTrackPoint::default(); FORZA_TRACK_POINTS],
            track_b_len: 0,
            bounds_b: ForzaTrackBounds::empty(),
            trace: vec![ForzaTracePoint::default(); FORZA_TRACE_POINTS],
            trace_len: 0,
            g_trail: vec![ForzaGPoint::default(); FORZA_G_TRAIL_POINTS],
            g_trail_len: 0,
            speed_damper: SpeedScaleDamper::default(),
            speed_scale_max: 380.0,
            theme: ThemeTokens::from_hex("#52525B"),
            rate: RefreshRateMeter::new(),
            cached_frame: Arc::new(ForzaFrameData::default()),
            scratch_slot: ForzaDriverSlot::default(),
        }
    }
}

impl ForzaGpuiState {
    pub fn on_vsync_frame(&mut self) -> bool {
        if self.reader.is_none()
            && let Some(p) = self.shm_path.as_deref()
        {
            self.reader = ForzaShmReader::open(p).ok();
        }
        let Some(reader) = self.reader.as_mut() else {
            self.rate.tick(false);
            return false;
        };
        let g = reader.current_generation();
        if g == self.last_gen && self.last_gen != 0 {
            self.rate.tick(false);
            return false;
        }
        self.last_gen = g;
        self.hdr = reader.read_header();
        self.streaming = self.hdr.is_streaming();
        self.use_imperial = self.hdr.use_imperial;
        self.auto_reset_enabled = self.hdr.is_auto_reset();
        let mut reset_detected = false;
        if self.hdr.auto_reset_seq != self.last_auto_reset_seq {
            if self.hdr.auto_reset_seq > 0 {
                self.auto_reset_hint_until = Some(Instant::now() + Duration::from_secs(4));
                reset_detected = true;
            }
            self.last_auto_reset_seq = self.hdr.auto_reset_seq;
        }
        self.driver_count = self.hdr.driver_count;
        self.has_primary =
            reader.read_driver_into(self.hdr.primary_driver_idx as usize, &mut self.primary);
        self.has_secondary = self.hdr.secondary_driver_idx != u32::MAX
            && reader.read_driver_into(self.hdr.secondary_driver_idx as usize, &mut self.secondary);
        if self.has_primary {
            let (na, ba) = reader.read_track_into(false, &mut self.track_a);
            self.track_a_len = na;
            self.bounds_a = ba;
            let next_trace_len = reader.read_trace_into(&mut self.trace);
            if next_trace_len > 0 || !self.streaming || reset_detected {
                self.trace_len = next_trace_len;
            }
            self.g_trail_len = reader.read_g_trail_into(&mut self.g_trail);
        } else {
            self.track_a_len = 0;
            self.trace_len = 0;
            self.g_trail_len = 0;
        }
        if self.has_secondary {
            let (nb, bb) = reader.read_track_into(true, &mut self.track_b);
            self.track_b_len = nb;
            self.bounds_b = bb;
        } else {
            self.track_b_len = 0;
        }
        self.rebuild_cached_frame();
        self.rate.tick(true);
        true
    }

    pub fn rebuild_cached_frame(&mut self) {
        self.speed_scale_max = self
            .speed_damper
            .update(&self.trace[..self.trace_len], self.use_imperial);
        // Decimate track/g-trail rings, and use time-anchored fixed 0.25s buckets (~240 vertices)
        // for the 1-minute 60Hz trace ring so sealed historical buckets never shift or flicker!
        fn decimate_into<T: Copy>(src: &[T], dst: &mut Vec<T>, max_pts: usize) {
            dst.clear();
            let n = src.len();
            if n <= max_pts {
                dst.extend_from_slice(src);
                return;
            }
            let step = (n / max_pts).max(1);
            let mut i = 0;
            while i < n {
                dst.push(src[i]);
                i += step;
            }
            if dst.last().map(|_| (i - step) != n - 1).unwrap_or(false) {
                dst.push(src[n - 1]);
            }
        }

        if let Some(prev) = Arc::get_mut(&mut self.cached_frame) {
            prev.has_primary = self.has_primary;
            prev.has_secondary = self.has_secondary;
            prev.dual_pk = self.dual_pk_mode && self.has_secondary;
            prev.panel_mode = self.panel_mode;
            prev.imperial = self.use_imperial;
            prev.primary = self.primary;
            prev.secondary = self.secondary;
            prev.bounds_a = self.bounds_a;
            prev.bounds_b = self.bounds_b;
            prev.speed_scale_max = self.speed_scale_max;
            prev.theme = self.theme;
            decimate_into(&self.track_a[..self.track_a_len], &mut prev.track_a, 220);
            decimate_into(&self.track_b[..self.track_b_len], &mut prev.track_b, 220);
            decimate_trace_time_anchored(
                &self.trace[..self.trace_len],
                FORZA_TRACE_WINDOW_SEC,
                FORZA_TRACE_BUCKET_SEC,
                self.use_imperial,
                &mut prev.trace_spd,
                &mut prev.trace_rpm,
                &mut prev.trace_thr,
            );
            decimate_into(&self.g_trail[..self.g_trail_len], &mut prev.g_trail, 28);
        } else {
            let mut frame = ForzaFrameData {
                has_primary: self.has_primary,
                has_secondary: self.has_secondary,
                dual_pk: self.dual_pk_mode && self.has_secondary,
                panel_mode: self.panel_mode,
                imperial: self.use_imperial,
                primary: self.primary,
                secondary: self.secondary,
                track_a: Vec::with_capacity(224),
                track_b: Vec::with_capacity(224),
                bounds_a: self.bounds_a,
                bounds_b: self.bounds_b,
                trace_spd: Vec::with_capacity(256),
                trace_rpm: Vec::with_capacity(256),
                trace_thr: Vec::with_capacity(256),
                speed_scale_max: self.speed_scale_max,
                g_trail: Vec::with_capacity(32),
                theme: self.theme,
            };
            decimate_into(&self.track_a[..self.track_a_len], &mut frame.track_a, 220);
            decimate_into(&self.track_b[..self.track_b_len], &mut frame.track_b, 220);
            decimate_trace_time_anchored(
                &self.trace[..self.trace_len],
                FORZA_TRACE_WINDOW_SEC,
                FORZA_TRACE_BUCKET_SEC,
                self.use_imperial,
                &mut frame.trace_spd,
                &mut frame.trace_rpm,
                &mut frame.trace_thr,
            );
            decimate_into(&self.g_trail[..self.g_trail_len], &mut frame.g_trail, 28);
            self.cached_frame = Arc::new(frame);
        }
    }

    pub fn frame_arc(&self) -> Arc<ForzaFrameData> {
        Arc::clone(&self.cached_frame)
    }

    pub fn active_drivers(&mut self) -> Vec<ForzaDriverSummary> {
        let mut out = Vec::new();
        let Some(reader) = self.reader.as_mut() else {
            return out;
        };
        for idx in 0..FORZA_MAX_DRIVERS {
            if reader.read_driver_into(idx, &mut self.scratch_slot)
                && self.scratch_slot.active != 0
            {
                let id = self.scratch_slot.id_str().to_string();
                let name = self.scratch_slot.name_str().to_string();
                out.push(ForzaDriverSummary {
                    driver_id: if id.is_empty() {
                        format!("driver-{idx}")
                    } else {
                        id
                    },
                    display_name: if name.is_empty() {
                        format!("Driver {}", idx + 1)
                    } else {
                        name
                    },
                });
            }
        }
        out
    }

    pub fn primary_driver_id(&self) -> String {
        if self.has_primary {
            self.primary.id_str().to_string()
        } else {
            String::new()
        }
    }

    pub fn secondary_driver_id(&self) -> String {
        if self.has_secondary {
            self.secondary.id_str().to_string()
        } else {
            String::new()
        }
    }

    pub fn primary_car_ordinal(&self) -> i32 {
        if self.has_primary {
            self.primary.curr.car_ordinal
        } else {
            0
        }
    }

    pub fn car_badge(&self) -> String {
        if !self.has_primary {
            return "—".into();
        }
        let f = &self.primary.curr;
        let cls = car_class_to_str(
            f.car_class_raw,
            DetectedGame::from_u32(self.primary.game_id),
            f.car_pi,
        );
        let drive = drivetrain_to_str(f.drivetrain);
        let name = if self.primary.car_name_str().is_empty() {
            format!("#{}", f.car_ordinal)
        } else {
            self.primary.car_name_str().to_string()
        };
        format!("{cls} {} · {name} · {drive}", f.car_pi)
    }
}

fn paint_rect(window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
    window.paint_quad(fill(
        Bounds::new(point(px(x), px(y)), size(px(w.max(1.0)), px(h.max(1.0)))),
        color,
    ));
}

fn paint_stroke_poly(window: &mut Window, pts: &[Point<Pixels>], width: f32, color: Rgba) {
    if pts.len() < 2 {
        return;
    }
    // Round join + Round cap keep smooth continuous curves without miter explosions or bevel notches.
    let mut b = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 1.0,
    }));
    b.move_to(pts[0]);
    for &p in &pts[1..] {
        b.line_to(p);
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn paint_circle_ring(window: &mut Window, cx: f32, cy: f32, r: f32, width: f32, color: Rgba) {
    // Zero-tessellation GPU SDF circle ring (single instanced quad instead of 24-segment PathBuilder).
    let d = (r * 2.0).max(2.0);
    window.paint_quad(quad(
        Bounds::new(point(px(cx - r), px(cy - r)), size(px(d), px(d))),
        px(r),
        transparent_black(),
        Edges::all(px(width)),
        color,
        BorderStyle::Solid,
    ));
}

fn paint_circle_dot(window: &mut Window, cx: f32, cy: f32, r: f32, color: Rgba) {
    // Zero-tessellation GPU SDF circle dot (64x faster than PathBuilder::fill per dot).
    let d = (r * 2.0).max(2.0);
    window.paint_quad(
        fill(
            Bounds::new(point(px(cx - r), px(cy - r)), size(px(d), px(d))),
            color,
        )
        .corner_radii(px(r)),
    );
}

/// Isolated child GPUI Entity for the Forza telemetry canvas + status strip.
/// Drives its own adaptive VSync loop ONLY while Forza workspace is active & streaming,
/// and only calls `cx.notify()` on ITSELF when SHM generation advances — never re-rendering
/// the parent app's 200-message chat list, peers, or chrome at 120–240 Hz!
pub struct ForzaStageEntity {
    pub state: ForzaGpuiState,
    pub strings: &'static Strings,
    pub udp_ports: Vec<u32>,
    pub visible: bool,
    frame_scheduled: bool,
}

impl ForzaStageEntity {
    pub fn new(strings: &'static Strings) -> Self {
        Self {
            state: ForzaGpuiState::default(),
            strings,
            udp_ports: vec![5300, 5555],
            visible: false,
            frame_scheduled: false,
        }
    }

    pub fn sync_from(
        &mut self,
        shm_path: Option<&str>,
        streaming: bool,
        udp_listening: bool,
        dual_pk_mode: bool,
        panel_mode: ForzaPanelMode,
        use_imperial: bool,
        strings: &'static Strings,
        udp_ports: &[u32],
        visible: bool,
        theme: ThemeTokens,
        cx: &mut Context<Self>,
    ) {
        self.strings = strings;
        if self.udp_ports.as_slice() != udp_ports {
            self.udp_ports.clear();
            self.udp_ports.extend_from_slice(udp_ports);
        }
        let path_changed = shm_path.map(|p| self.state.shm_path.as_deref() != Some(p)).unwrap_or(false);
        if path_changed {
            self.state.shm_path = shm_path.map(|s| s.to_string());
            self.state.reader = None;
        }
        let was_visible = self.visible;
        let was_streaming = self.state.streaming;
        let theme_changed = self.state.theme.bg_l0_rgb != theme.bg_l0_rgb
            || self.state.theme.accent_rgb != theme.accent_rgb
            || self.state.theme.border_rgb != theme.border_rgb;
        let layout_changed = self.state.dual_pk_mode != dual_pk_mode
            || self.state.panel_mode != panel_mode
            || self.state.use_imperial != use_imperial
            || self.state.udp_listening != udp_listening
            || was_visible != visible
            || theme_changed;
        let stream_changed = was_streaming != streaming;
        self.state.streaming = streaming;
        self.state.udp_listening = udp_listening;
        self.state.dual_pk_mode = dual_pk_mode;
        self.state.panel_mode = panel_mode;
        self.state.use_imperial = use_imperial;
        self.state.theme = theme;
        self.visible = visible;
        if !streaming || !visible {
            self.state.rate.reset();
        }
        if layout_changed || path_changed || stream_changed {
            if visible {
                if path_changed || !was_visible || (!was_streaming && streaming) {
                    self.state.last_gen = 0;
                    let _ = self.state.on_vsync_frame();
                } else {
                    self.state.rebuild_cached_frame();
                }
            }
            cx.notify();
        }
    }

    fn schedule_vsync_if_needed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frame_scheduled || !self.visible || !self.state.streaming {
            return;
        }
        self.frame_scheduled = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.frame_scheduled = false;
            if !this.visible {
                return;
            }
            let changed = this.state.on_vsync_frame();
            if changed {
                cx.notify();
            }
            if this.state.streaming {
                this.schedule_vsync_if_needed(window, cx);
            }
        });
    }
}

impl Render for ForzaStageEntity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.schedule_vsync_if_needed(window, cx);
        let s = self.strings;
        let ports_str = self
            .udp_ports
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let hint_active = self
            .state
            .auto_reset_hint_until
            .map(|until| Instant::now() < until)
            .unwrap_or(false);
        if !hint_active && self.state.auto_reset_hint_until.is_some() {
            self.state.auto_reset_hint_until = None;
        }
        let live_txt = if self.state.streaming {
            if hint_active {
                format!(
                    "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz · {}",
                    s.forza_live,
                    self.state.rate.vsync_hz,
                    self.state.rate.draw_hz,
                    self.state.hdr.udp_hz(),
                    s.forza_auto_reset_triggered,
                )
            } else {
                format!(
                    "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz",
                    s.forza_live,
                    self.state.rate.vsync_hz,
                    self.state.rate.draw_hz,
                    self.state.hdr.udp_hz(),
                )
            }
        } else if self.state.udp_listening {
            format!("○ {} | UDP {ports_str}", s.forza_idle)
        } else {
            format!("○ {}", s.forza_idle)
        };
        let is_live = self.state.streaming;
        let snap = self.state.frame_arc();
        let car_badge = self.state.car_badge();

        let theme = self.state.theme;
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .bg(rgb(theme.bg_l2_rgb))
                    .border_1()
                    .border_color(rgb(theme.border_rgb))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_primary_rgb))
                            .child(car_badge),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(10.5))
                            .text_color(if is_live { rgb(0x23e685) } else { rgb(theme.text_secondary_rgb) })
                            .child(live_txt),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(theme.border_rgb))
                    .child(render_forza_canvas(snap, self.strings, &self.udp_ports)),
            )
    }
}

pub fn render_forza_canvas(
    snap: Arc<ForzaFrameData>,
    s: &'static Strings,
    udp_ports: &[u32],
) -> impl IntoElement {
    let theme = snap.theme;
    let f = &snap.primary.curr;
    let unit = if snap.imperial {
        s.forza_units_imperial
    } else {
        s.forza_units_metric
    };
    let spd_a = if snap.imperial { f.speed_mph } else { f.speed_kph };
    let spd_b = if snap.imperial {
        snap.secondary.curr.speed_mph
    } else {
        snap.secondary.curr.speed_kph
    };
    let top_a = if snap.imperial {
        snap.primary.top_speed_kph * 0.621_371
    } else {
        snap.primary.top_speed_kph
    };
    let rpm_norm = if f.max_rpm > 1.0 {
        (f.rpm / f.max_rpm).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let race_on = f.is_race_on();

    let shift_strip = canvas(
        move |_bounds, _window, _cx| (rpm_norm, race_on),
        move |bounds, (rn, active), window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w < 40.0 || h < 6.0 {
                return;
            }
            let gap = 4.0;
            let cw = ((w - gap * 23.0) / 24.0).max(2.0);
            for i in 0..24 {
                let frac = (i as f32 + 0.5) / 24.0;
                let col = if rn < frac || !active {
                    rgb(theme.bg_l3_rgb)
                } else if frac < 0.65 {
                    rgb(0x23e685)
                } else if frac < 0.86 {
                    rgb(0xffb824)
                } else {
                    rgb(0xff424d)
                };
                paint_rect(window, ox + i as f32 * (cw + gap), oy, cw, h, col);
            }
        },
    )
    .w_full()
    .h(px(14.0));

    if !snap.has_primary {
        let ports_str = udp_ports
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(" / ");
        return div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.bg_l0_rgb))
            .p(px(12.0))
            .gap(px(10.0))
            .child(shift_strip)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .rounded(px(8.0))
                    .bg(rgb(theme.bg_l2_rgb))
                    .border_1()
                    .border_color(rgb(theme.border_rgb))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .text_color(rgb(0x00d9f5))
                            .whitespace_nowrap()
                            .child(s.forza_waiting_signal),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_secondary_rgb))
                            .child(format!("{} (UDP {ports_str})", s.forza_waiting_hint)),
                    ),
            );
    }

    // Bottom vector canvas (Arc-shared — ZERO Vec clones!)
    let bottom_snap = Arc::clone(&snap);
    let bottom_canvas = canvas(
        move |_bounds, _window, _cx| Arc::clone(&bottom_snap),
        move |bounds, fs, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w < 80.0 || h < 50.0 {
                return;
            }
            match fs.panel_mode {
                ForzaPanelMode::Map => paint_track_panel(window, &fs, ox, oy, w, h),
                ForzaPanelMode::Chart => paint_trace_panel(window, &fs, ox, oy, w, h),
                ForzaPanelMode::Pro => paint_attitude_panel(window, &fs, ox, oy, w, h),
                ForzaPanelMode::Split => {
                    let gap = 8.0;
                    if fs.dual_pk {
                        let mw = (w - gap) * 0.48;
                        let tw = w - mw - gap;
                        paint_track_panel(window, &fs, ox, oy, mw, h);
                        paint_trace_panel(window, &fs, ox + mw + gap, oy, tw, h);
                    } else {
                        let mw = w * 0.36;
                        let tw = w * 0.46;
                        let aw = (w - mw - tw - gap * 2.0).max(0.0);
                        paint_track_panel(window, &fs, ox, oy, mw, h);
                        paint_trace_panel(window, &fs, ox + mw + gap, oy, tw, h);
                        if aw > 60.0 {
                            paint_attitude_panel(window, &fs, ox + mw + gap + tw + gap, oy, aw, h);
                        }
                    }
                }
            }
        },
    )
    .size_full();

    // Session & Alert Strip
    let mut alerts = String::new();
    if f.abs_lock() {
        alerts.push_str("[ABS] ");
    }
    if f.wheel_spin() {
        alerts.push_str("[SPIN] ");
    }
    if f.is_airborne() {
        alerts.push_str("[AIR] ");
    }
    if snap.primary.impact_active != 0 {
        alerts.push_str("[HIT] ");
    }
    if f.on_rumble() {
        alerts.push_str("[RUMBLE]");
    }
    let session_strip = div()
        .flex()
        .flex_row()
        .justify_between()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .bg(rgb(theme.bg_l2_rgb))
        .border_1()
        .border_color(rgb(theme.border_rgb))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme.text_secondary_rgb))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(format!(
                    "{}: #{} · {}: {} · {}: {:.0}% · {}: {:.2} km · {}: {}",
                    s.forza_pos,
                    f.race_position,
                    s.forza_lap,
                    f.lap_number,
                    s.forza_fuel,
                    f.fuel * 100.0,
                    s.forza_dist,
                    f.distance_m / 1000.0,
                    s.forza_cur_lap,
                    format_lap_time(f.current_lap_s),
                )),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(0xffb824))
                .whitespace_nowrap()
                .child(alerts.trim().to_string()),
        );

    let build_speed_card = |slot: &ForzaDriverSlot, spd: f32, accent: u32| {
        let cf = &slot.curr;
        let rn = if cf.max_rpm > 1.0 {
            (cf.rpm / cf.max_rpm).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bar_col = if rn > 0.88 {
            rgb(0xff4c5c)
        } else if rn > 0.72 {
            rgb(0xffb824)
        } else {
            rgb(accent)
        };
        let top = if snap.imperial {
            slot.top_speed_kph * 0.621_371
        } else {
            slot.top_speed_kph
        };
        let rpm_bar = canvas(
            move |_, _, _| rn,
            move |b, norm, w, _| {
                let ox: f32 = b.origin.x.into();
                let oy: f32 = b.origin.y.into();
                let bw: f32 = b.size.width.into();
                let bh: f32 = b.size.height.into();
                paint_rect(w, ox, oy, bw, bh, rgb(theme.bg_l3_rgb));
                paint_rect(w, ox, oy, (bw * norm).max(1.0), bh, bar_col);
            },
        )
        .w_full()
        .h(px(10.0));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .p(px(10.0))
            .gap(px(5.0))
            .rounded(px(8.0))
            .bg(rgb(theme.bg_l2_rgb))
            .border_1()
            .border_color(rgb(theme.border_rgb))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_secondary_rgb))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(slot.name_str().to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(0xffb824))
                            .whitespace_nowrap()
                            .child(format!("{} {top:.0} {unit}", s.forza_top_speed)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .justify_center()
                    .gap(px(10.0))
                    .py(px(4.0))
                    .child(
                        div()
                            .text_size(px(34.0))
                            .text_color(rgb(theme.text_primary_rgb))
                            .whitespace_nowrap()
                            .child(format!("{spd:.0}")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_secondary_rgb))
                            .whitespace_nowrap()
                            .child(unit),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(rgb(theme.bg_l3_rgb))
                            .border_1()
                            .border_color(rgb(accent))
                            .text_size(px(20.0))
                            .text_color(rgb(accent))
                            .whitespace_nowrap()
                            .child(format!("G{}", cf.gear_str())),
                    ),
            )
            .child(rpm_bar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .text_size(px(10.5))
                    .text_color(rgb(theme.text_secondary_rgb))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .child(format!("RPM {:.0}/{:.0}", cf.rpm, cf.max_rpm)),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .child(format!("{:.0} HP · {:+.2} bar", cf.power_hp, cf.boost_bar)),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(0xffb824))
                    .whitespace_nowrap()
                    .child(format!(
                        "{}: {}",
                        s.forza_best_lap,
                        format_lap_time(cf.best_lap_s)
                    )),
            )
    };

    let tire_labels = [s.forza_fl, s.forza_fr, s.forza_rl, s.forza_rr];
    let has_wear = f.has_wear();
    let make_tire_cell = |idx: usize| {
        let (r, g, b) = tire_temp_rgb(f.tire_temp_c[idx]);
        let hex = ((r * 255.0) as u32) << 16 | ((g * 255.0) as u32) << 8 | ((b * 255.0) as u32);
        let sub = if has_wear {
            format!(
                "{} {:.2} · {:.0}%",
                s.forza_slip,
                f.tire_slip[idx],
                f.tire_wear[idx] * 100.0
            )
        } else {
            format!(
                "{} {:.2} · {} {:.0}%",
                s.forza_slip,
                f.tire_slip[idx],
                s.forza_susp,
                f.tire_susp[idx] * 100.0
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .p(px(5.0))
            .gap(px(2.0))
            .rounded(px(6.0))
            .bg(rgba((hex << 8) | 0x33))
            .border_1()
            .border_color(rgb(hex))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(0xf8fafc))
                    .whitespace_nowrap()
                    .child(format!("{} {:.0}°C", tire_labels[idx], f.tire_temp_c[idx])),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(0xcbd5e1))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(sub),
            )
    };

    let accel_lbl = if snap.imperial {
        s.forza_accel_0_60
    } else {
        s.forza_accel_0_100
    };
    let accel_txt = if snap.primary.accel_result_s > 0.05 {
        format!("{:.2}s", snap.primary.accel_result_s)
    } else if snap.primary.accel_phase == 1 {
        s.forza_running.to_string()
    } else {
        s.forza_ready.to_string()
    };

    let tires_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(8.0))
        .gap(px(5.0))
        .rounded(px(8.0))
        .bg(rgb(theme.bg_l2_rgb))
        .border_1()
        .border_color(rgb(theme.border_rgb))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme.text_secondary_rgb))
                .whitespace_nowrap()
                .child(s.forza_tires),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(5.0))
                .child(make_tire_cell(0))
                .child(make_tire_cell(1)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(5.0))
                .child(make_tire_cell(2))
                .child(make_tire_cell(3)),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(0x00d9f5))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(format!(
                    "{:.0} Nm · {accel_lbl} {accel_txt} · {} {:.0}°/{:.0}°",
                    f.torque_nm,
                    s.forza_drift_peak,
                    f.drift_deg.abs(),
                    snap.primary.peak_drift_deg,
                )),
        );

    let g_snap = Arc::clone(&snap);
    let g_radar = canvas(
        move |_, _, _| Arc::clone(&g_snap),
        move |b, fs, w, _| {
            let ox: f32 = b.origin.x.into();
            let oy: f32 = b.origin.y.into();
            let bw: f32 = b.size.width.into();
            let bh: f32 = b.size.height.into();
            if bw < 40.0 || bh < 40.0 {
                return;
            }
            let rcx = ox + bw * 0.5;
            let rcy = oy + bh * 0.5;
            let rr = (bw.min(bh) * 0.42).max(16.0);
            paint_circle_ring(w, rcx, rcy, rr, 1.0, rgb(fs.theme.border_rgb));
            paint_circle_ring(w, rcx, rcy, rr * 0.5, 1.0, rgb(fs.theme.bg_l3_rgb));
            paint_rect(w, rcx - rr, rcy - 0.5, rr * 2.0, 1.0, rgb(fs.theme.border_rgb));
            paint_rect(w, rcx - 0.5, rcy - rr, 1.0, rr * 2.0, rgb(fs.theme.border_rgb));
            for (idx, gp) in fs.g_trail.iter().enumerate() {
                let px_g = rcx + (gp.g_lat / 2.5).clamp(-1.0, 1.0) * rr;
                let py_g = rcy - (gp.g_long / 2.5).clamp(-1.0, 1.0) * rr;
                let a = (((idx + 1) as f32 / fs.g_trail.len().max(1) as f32) * 180.0) as u32;
                paint_circle_dot(w, px_g, py_g, 2.0, rgba(0x00d9f500 | a));
            }
            let gx = rcx + (fs.primary.curr.g_lat / 2.5).clamp(-1.0, 1.0) * rr;
            let gy = rcy - (fs.primary.curr.g_long / 2.5).clamp(-1.0, 1.0) * rr;
            paint_circle_dot(w, gx, gy, 4.5, rgb(0xffb824));
        },
    )
    .w_full()
    .h(px(64.0));

    let steer_val = f.steer.clamp(-1.0, 1.0);
    let steer_bar = canvas(
        move |_, _, _| steer_val,
        move |b, sv, w, _| {
            let ox: f32 = b.origin.x.into();
            let oy: f32 = b.origin.y.into();
            let bw: f32 = b.size.width.into();
            let bh: f32 = b.size.height.into();
            paint_rect(w, ox, oy, bw, bh, rgb(theme.bg_l3_rgb));
            let mid = ox + bw * 0.5;
            paint_rect(w, mid - 0.5, oy, 1.0, bh, rgb(theme.border_rgb));
            let span = (sv.abs() * bw * 0.5).max(1.0);
            if sv >= 0.0 {
                paint_rect(w, mid, oy, span, bh, rgb(0x38bdf8));
            } else {
                paint_rect(w, mid - span, oy, span, bh, rgb(0x38bdf8));
            }
        },
    )
    .w_full()
    .h(px(5.0));

    let pedal_bar = |lbl: &'static str, val: f32, col: u32| {
        let clamped = val.clamp(0.0, 1.0);
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .child(
                div()
                    .w(px(28.0))
                    .text_size(px(9.5))
                    .text_color(rgb(theme.text_secondary_rgb))
                    .whitespace_nowrap()
                    .child(lbl),
            )
            .child(
                div().flex_1().h(px(7.0)).child(
                    canvas(
                        move |_, _, _| clamped,
                        move |b, v, w, _| {
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let bw: f32 = b.size.width.into();
                            let bh: f32 = b.size.height.into();
                            paint_rect(w, ox, oy, bw, bh, rgb(theme.bg_l3_rgb));
                            if v > 0.01 {
                                paint_rect(w, ox, oy, bw * v, bh, rgb(col));
                            }
                        },
                    )
                    .size_full(),
                ),
            )
            .child(
                div()
                    .w(px(28.0))
                    .text_size(px(9.5))
                    .text_color(rgb(theme.text_primary_rgb))
                    .whitespace_nowrap()
                    .child(format!("{:.0}%", clamped * 100.0)),
            )
    };

    let dynamics_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(8.0))
        .gap(px(3.0))
        .rounded(px(8.0))
        .bg(rgb(theme.bg_l2_rgb))
        .border_1()
        .border_color(rgb(theme.border_rgb))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .text_size(px(10.5))
                .text_color(rgb(theme.text_secondary_rgb))
                .child(div().whitespace_nowrap().child(s.forza_pedals))
                .child(
                    div()
                        .text_color(rgb(0xffb824))
                        .whitespace_nowrap()
                        .child(format!("{:+.2}/{:+.2}G", f.g_lat, f.g_long)),
                ),
        )
        .child(g_radar)
        .child(steer_bar)
        .child(pedal_bar(s.forza_throttle, f.throttle, 0x23e685))
        .child(pedal_bar(s.forza_brake, f.brake, 0xff4c5c))
        .child(pedal_bar(s.forza_clutch, f.clutch, 0xffb824))
        .child(pedal_bar(s.forza_handbrake, f.handbrake, 0x00d9f5));

    let middle_section = if snap.dual_pk {
        let dx = snap.primary.curr.pos_x - snap.secondary.curr.pos_x;
        let dy = snap.primary.curr.pos_y - snap.secondary.curr.pos_y;
        let dz = snap.primary.curr.pos_z - snap.secondary.curr.pos_z;
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(rgb(theme.bg_l2_rgb))
                    .border_1()
                    .border_color(rgb(theme.border_rgb))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0x389eff))
                            .whitespace_nowrap()
                            .child(format!("A: {} ({spd_a:.0} {unit})", snap.primary.name_str())),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0xffb824))
                            .whitespace_nowrap()
                            .child(format!(
                                "{} {dist:.1}m · Δ{:+.1} {unit}",
                                s.forza_gap,
                                spd_a - spd_b
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0xff4c5c))
                            .whitespace_nowrap()
                            .child(format!(
                                "B: {} ({spd_b:.0} {unit})",
                                snap.secondary.name_str()
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(build_speed_card(&snap.primary, spd_a, 0x389eff))
                    .child(build_speed_card(&snap.secondary, spd_b, 0xff4c5c)),
            )
    } else {
        div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .child(build_speed_card(&snap.primary, spd_a, 0x00d9f5))
            .child(tires_card)
            .child(dynamics_card)
    };

    let info_cell = |width_px: f32, color: u32, text: String| {
        div()
            .w(px(width_px))
            .flex_shrink_0()
            .font_family("monospace")
            .text_size(px(10.5))
            .text_color(rgb(color))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(text)
    };
    let info_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .bg(rgb(theme.bg_l2_rgb))
        .border_1()
        .border_color(rgb(theme.border_rgb))
        .overflow_hidden()
        .child(info_cell(80.0, 0x00d9f5, format!("{spd_a:3.0} {unit}")))
        .child(info_cell(36.0, 0x23e685, format!("G {:>2}", f.gear_str())))
        .child(info_cell(
            118.0,
            theme.text_primary_rgb,
            format!("RPM {:5.0}/{:5.0}", f.rpm, f.max_rpm),
        ))
        .child(info_cell(66.0, theme.text_secondary_rgb, format!("{:4.0} HP", f.power_hp)))
        .child(info_cell(76.0, theme.text_secondary_rgb, format!("{:+.2} bar", f.boost_bar)))
        .child(info_cell(
            82.0,
            0xffb824,
            format!("{} {:3.0}", s.forza_top_speed, top_a),
        ))
        .child(info_cell(
            92.0,
            0xffb824,
            format!("{} {:.2}G", s.forza_peak_g, snap.primary.peak_g),
        ));

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(rgb(theme.bg_l0_rgb))
        .p(px(8.0))
        .gap(px(6.0))
        .child(shift_strip)
        .child(session_strip)
        .child(middle_section)
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h(px(110.0))
                .child(bottom_canvas),
        )
        .when(snap.panel_mode == ForzaPanelMode::Pro, |el| {
            el.child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(rgb(theme.bg_l2_rgb))
                    .text_size(px(10.5))
                    .text_color(rgb(0x00d9f5))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(format!(
                        "{}: {:+.1}°/{:+.1}° · {}: {:.0}° · {}: {:+.2} · {}: {:+.2}G · {}: {:.1}m",
                        s.forza_pitch_roll,
                        f.pitch_deg,
                        f.roll_deg,
                        s.forza_yaw,
                        f.yaw_deg,
                        s.forza_oversteer,
                        f.balance,
                        s.forza_vert_g,
                        f.g_vert,
                        s.forza_altitude,
                        f.pos_y,
                    )),
            )
        })
        .child(info_bar)
}

fn paint_track_panel(window: &mut Window, fs: &ForzaFrameData, ox: f32, oy: f32, w: f32, h: f32) {
    paint_rect(window, ox, oy, w, h, rgb(fs.theme.bg_l2_rgb));
    let tbounds = if fs.dual_pk {
        fs.bounds_a.merge(&fs.bounds_b)
    } else {
        fs.bounds_a
    };
    if tbounds.valid && fs.track_a.len() >= 2 {
        let sx = (tbounds.max_x - tbounds.min_x).max(10.0);
        let sz = (tbounds.max_z - tbounds.min_z).max(10.0);
        let sc = ((w - 24.0) / sx).min((h - 24.0) / sz);
        let midx = (tbounds.min_x + tbounds.max_x) * 0.5;
        let midz = (tbounds.min_z + tbounds.max_z) * 0.5;
        let map_p = |x: f32, z: f32| {
            point(
                px(ox + w * 0.5 + (x - midx) * sc),
                px(oy + h * 0.5 + (z - midz) * sc),
            )
        };
        let pts_a: Vec<_> = fs.track_a.iter().map(|p| map_p(p.x, p.z)).collect();
        paint_stroke_poly(
            window,
            &pts_a,
            2.0,
            if fs.dual_pk { rgb(0x389eff) } else { rgb(0x00d9f5) },
        );
        let ca = map_p(fs.primary.curr.pos_x, fs.primary.curr.pos_z);
        paint_circle_dot(window, ca.x.into(), ca.y.into(), 4.5, rgb(0x23e685));
        if fs.dual_pk && fs.track_b.len() >= 2 {
            let pts_b: Vec<_> = fs.track_b.iter().map(|p| map_p(p.x, p.z)).collect();
            paint_stroke_poly(window, &pts_b, 2.0, rgb(0xff4c5c));
            let cb = map_p(fs.secondary.curr.pos_x, fs.secondary.curr.pos_z);
            paint_circle_dot(window, cb.x.into(), cb.y.into(), 4.5, rgb(0xff4c5c));
        }
    }
}

fn paint_trace_panel(window: &mut Window, fs: &ForzaFrameData, ox: f32, oy: f32, w: f32, h: f32) {
    paint_rect(window, ox, oy, w, h, rgb(fs.theme.bg_l2_rgb));
    if fs.trace_spd.len() < 2 {
        return;
    }
    let max_spd = fs
        .speed_scale_max
        .max(if fs.imperial { 240.0 } else { 380.0 });
    let tx = ox + 8.0;
    let tw_i = (w - 16.0).max(10.0);
    let ty = oy + 8.0;
    let th_i = (h - 16.0).max(10.0);

    // Subtle horizontal reference grid lines (25% / 50% / 75%) using Pure Neutral ThemeToken
    let grid_col = rgba((fs.theme.border_rgb << 8) | 0x55);
    for frac in [0.25_f32, 0.50, 0.75] {
        paint_rect(window, tx, ty + th_i * frac, tw_i, 1.0, grid_col);
    }

    let to_pts = |src: &[(f32, f32)], scale: f32| -> Vec<Point<Pixels>> {
        let mut out = Vec::with_capacity(src.len());
        for &(xn, v) in src {
            out.push(point(
                px(tx + tw_i * xn),
                px(ty + th_i * (1.0 - (v / scale).clamp(0.0, 1.0))),
            ));
        }
        out
    };
    let thr_pts = to_pts(&fs.trace_thr, 1.0);
    let rpm_pts = to_pts(&fs.trace_rpm, 1.0);
    let spd_pts = to_pts(&fs.trace_spd, max_spd);
    paint_stroke_poly(window, &thr_pts, 1.4, rgba(0x23e68594));
    paint_stroke_poly(window, &rpm_pts, 1.6, rgba(0xffb824bf));
    paint_stroke_poly(window, &spd_pts, 2.0, rgb(0x00d9f5));
}

fn paint_attitude_panel(window: &mut Window, fs: &ForzaFrameData, ox: f32, oy: f32, w: f32, h: f32) {
    paint_rect(window, ox, oy, w, h, rgb(fs.theme.bg_l2_rgb));
    let cx = ox + w * 0.5;
    let cy = oy + h * 0.5;
    let r = (w.min(h) * 0.36).max(16.0);
    paint_circle_ring(window, cx, cy, r, 1.2, rgb(fs.theme.border_rgb));
    paint_rect(window, cx - r, cy - 0.5, r * 2.0, 1.0, rgb(fs.theme.bg_l3_rgb));
    let f = &fs.primary.curr;
    let roll = f.roll_deg * PI / 180.0;
    let po = (f.pitch_deg / 30.0).clamp(-1.0, 1.0) * r * 0.6;
    let p1 = point(
        px(cx - roll.cos() * r * 0.85),
        px(cy + po - roll.sin() * r * 0.85),
    );
    let p2 = point(
        px(cx + roll.cos() * r * 0.85),
        px(cy + po + roll.sin() * r * 0.85),
    );
    paint_stroke_poly(window, &[p1, p2], 2.4, rgb(0x00d9f5));
    let yaw = f.yaw_deg * PI / 180.0;
    paint_circle_dot(
        window,
        cx + yaw.sin() * r * 0.85,
        cy - yaw.cos() * r * 0.85,
        3.5,
        rgb(0xffb824),
    );
}

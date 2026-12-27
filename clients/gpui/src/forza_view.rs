use std::f32::consts::PI;

use gpui::{
    Bounds, PathBuilder, Pixels, Point, Rgba, Window, canvas, div, fill, point, prelude::*, px,
    rgb, rgba, size,
};
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot,
    ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTracePoint, ForzaTrackBounds,
    ForzaTrackPoint, car_class_to_str, tire_temp_rgb,
};
use wireloom_ui_common::RefreshRateMeter;

pub struct ForzaGpuiState {
    pub shm_path: Option<String>,
    reader: Option<ForzaShmReader>,
    pub streaming: bool,
    pub udp_listening: bool,
    pub demo_active: bool,
    pub demo_dual: bool,
    pub demo_hz: u32,
    pub dual_pk_mode: bool,
    pub use_imperial: bool,
    pub recording: bool,
    pub show_controls: bool,
    pub last_gen: u64,
    pub hdr: ForzaShmHeader,
    pub primary: ForzaDriverSlot,
    pub secondary: ForzaDriverSlot,
    pub has_primary: bool,
    #[allow(dead_code)]
    pub has_secondary: bool,
    pub track_a: Vec<ForzaTrackPoint>,
    pub track_a_len: usize,
    pub bounds_a: ForzaTrackBounds,
    pub track_b: Vec<ForzaTrackPoint>,
    pub track_b_len: usize,
    pub bounds_b: ForzaTrackBounds,
    pub trace: Vec<ForzaTracePoint>,
    pub trace_len: usize,
    pub g_trail: Vec<ForzaGPoint>,
    pub g_trail_len: usize,
    pub rate: RefreshRateMeter,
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
            use_imperial: false,
            recording: false,
            show_controls: false,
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
            rate: RefreshRateMeter::new(),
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
        self.has_primary =
            reader.read_driver_into(self.hdr.primary_driver_idx as usize, &mut self.primary);
        self.has_secondary = self.hdr.secondary_driver_idx != u32::MAX
            && reader.read_driver_into(self.hdr.secondary_driver_idx as usize, &mut self.secondary);
        if self.has_primary {
            let (na, ba) = reader.read_track_into(false, &mut self.track_a);
            self.track_a_len = na;
            self.bounds_a = ba;
            self.trace_len = reader.read_trace_into(&mut self.trace);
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
        self.rate.tick(true);
        true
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
        let name = if self.primary.car_name_str().is_empty() {
            format!("#{}", f.car_ordinal)
        } else {
            self.primary.car_name_str().to_string()
        };
        format!("{cls} {} · {name}", f.car_pi)
    }
}

/// Snapshot copied cheaply for the GPUI `canvas` paint closure.
#[derive(Clone)]
pub struct ForzaPaintSnapshot {
    pub has_primary: bool,
    #[allow(dead_code)]
    pub has_secondary: bool,
    pub dual_pk: bool,
    pub imperial: bool,
    pub primary: ForzaDriverSlot,
    pub secondary: ForzaDriverSlot,
    pub track_a: Vec<ForzaTrackPoint>,
    pub track_b: Vec<ForzaTrackPoint>,
    pub bounds_a: ForzaTrackBounds,
    pub bounds_b: ForzaTrackBounds,
    pub trace: Vec<ForzaTracePoint>,
    pub g_trail: Vec<ForzaGPoint>,
}

impl ForzaGpuiState {
    pub fn snapshot(&self) -> ForzaPaintSnapshot {
        ForzaPaintSnapshot {
            has_primary: self.has_primary,
            has_secondary: self.has_secondary,
            dual_pk: self.dual_pk_mode && self.has_secondary,
            imperial: self.use_imperial,
            primary: self.primary,
            secondary: self.secondary,
            track_a: self.track_a[..self.track_a_len].to_vec(),
            track_b: self.track_b[..self.track_b_len].to_vec(),
            bounds_a: self.bounds_a,
            bounds_b: self.bounds_b,
            trace: self.trace[..self.trace_len].to_vec(),
            g_trail: self.g_trail[..self.g_trail_len].to_vec(),
        }
    }
}

fn paint_rect(window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
    window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(w.max(1.0)), px(h.max(1.0)))), color));
}

fn paint_stroke_poly(window: &mut Window, pts: &[Point<Pixels>], width: f32, color: Rgba) {
    if pts.len() < 2 {
        return;
    }
    let mut b = PathBuilder::stroke(px(width));
    b.move_to(pts[0]);
    for &p in &pts[1..] {
        b.line_to(p);
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn paint_circle_dot(window: &mut Window, cx: f32, cy: f32, r: f32, color: Rgba) {
    paint_rect(window, cx - r, cy - r, r * 2.0, r * 2.0, color);
}

pub fn render_forza_canvas(snap: ForzaPaintSnapshot) -> impl IntoElement {
    let shift_snap = snap.clone();
    let f = &snap.primary.curr;
    let unit = if snap.imperial { "mph" } else { "km/h" };
    let spd_a = if snap.imperial { f.speed_mph } else { f.speed_kph };
    let spd_b = if snap.imperial { snap.secondary.curr.speed_mph } else { snap.secondary.curr.speed_kph };
    let top_a = if snap.imperial { snap.primary.top_speed_kph * 0.621_371 } else { snap.primary.top_speed_kph };

    let vector_area = canvas(
        move |_bounds, _window, _cx| shift_snap.clone(),
        move |bounds, s, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w < 80.0 || h < 60.0 {
                return;
            }
            paint_rect(window, ox, oy, w, h, rgb(0x090c13));

            if !s.has_primary {
                return;
            }

            // 24-LED shift bar
            let rpm_norm = if s.primary.curr.max_rpm > 1.0 {
                (s.primary.curr.rpm / s.primary.curr.max_rpm).clamp(0.0, 1.05)
            } else {
                0.0
            };
            let gap = 4.0;
            let cw = ((w - 20.0 - gap * 23.0) / 24.0).max(2.0);
            for i in 0..24 {
                let frac = (i as f32 + 0.5) / 24.0;
                let col = if rpm_norm < frac || !s.primary.curr.is_race_on() {
                    rgb(0x1b2333)
                } else if frac < 0.65 {
                    rgb(0x23e685)
                } else if frac < 0.86 {
                    rgb(0xffb824)
                } else {
                    rgb(0xff424d)
                };
                paint_rect(window, ox + 10.0 + i as f32 * (cw + gap), oy + 8.0, cw, 14.0, col);
            }

            // Middle row: RPM arc (left), 4-Tire thermals (center), G-Force radar (right)
            let my = oy + 32.0;
            let mh = (h * 0.50).max(90.0);
            let col_w = (w - 36.0) / 3.0;

            // Arc gauge
            let gcx = ox + 10.0 + col_w * 0.5;
            let gcy = my + mh * 0.54;
            let rad = (col_w.min(mh) * 0.40).max(24.0);
            let steps = 32usize;
            let a0 = 150.0 * PI / 180.0;
            let sweep = 240.0 * PI / 180.0;
            let mut bg_pts = Vec::with_capacity(steps + 1);
            let mut fg_pts = Vec::with_capacity(steps + 1);
            let active_n = ((steps as f32 * rpm_norm.min(1.0)).round() as usize).max(1);
            for i in 0..=steps {
                let a = a0 + sweep * (i as f32 / steps as f32);
                let p = point(px(gcx + a.cos() * rad), px(gcy + a.sin() * rad));
                bg_pts.push(p);
                if i <= active_n {
                    fg_pts.push(p);
                }
            }
            paint_stroke_poly(window, &bg_pts, 8.0, rgb(0x222c3d));
            let arc_col = if rpm_norm > 0.88 {
                rgb(0xff4c5c)
            } else if rpm_norm > 0.72 {
                rgb(0xffb824)
            } else {
                rgb(0x00d9f5)
            };
            paint_stroke_poly(window, &fg_pts, 8.0, arc_col);

            // 4-Tire heatmap
            let tx0 = ox + 18.0 + col_w;
            let tw = (col_w - 8.0) * 0.5;
            let th = (mh - 12.0) * 0.5;
            for i in 0..4 {
                let (r, g, b) = tire_temp_rgb(s.primary.curr.tire_temp_c[i]);
                let hex = ((r * 255.0) as u32) << 16 | ((g * 255.0) as u32) << 8 | ((b * 255.0) as u32);
                let rx = tx0 + (i % 2) as f32 * (tw + 8.0);
                let ry = my + (i / 2) as f32 * (th + 8.0);
                paint_rect(window, rx, ry, tw, th, rgba((hex << 8) | 0x44));
                let sh = (th - 6.0) * s.primary.curr.tire_susp[i].clamp(0.0, 1.0);
                paint_rect(window, rx + tw - 8.0, ry + th - 3.0 - sh, 5.0, sh, rgb(hex));
            }

            // G-Force radar
            let rx0 = ox + 26.0 + col_w * 2.0;
            let rcx = rx0 + col_w * 0.5;
            let rcy = my + mh * 0.5;
            let rr = (col_w.min(mh) * 0.38).max(20.0);
            paint_rect(window, rcx - rr, rcy - 0.5, rr * 2.0, 1.0, rgb(0x28364a));
            paint_rect(window, rcx - 0.5, rcy - rr, 1.0, rr * 2.0, rgb(0x28364a));
            for (idx, gp) in s.g_trail.iter().enumerate() {
                let px_g = rcx + (gp.g_lat / 2.5).clamp(-1.0, 1.0) * rr;
                let py_g = rcy - (gp.g_long / 2.5).clamp(-1.0, 1.0) * rr;
                let a = (((idx + 1) as f32 / s.g_trail.len().max(1) as f32) * 180.0) as u32;
                paint_circle_dot(window, px_g, py_g, 2.0, rgba(0x00d9f500 | a));
            }
            let gx = rcx + (s.primary.curr.g_lat / 2.5).clamp(-1.0, 1.0) * rr;
            let gy = rcy - (s.primary.curr.g_long / 2.5).clamp(-1.0, 1.0) * rr;
            paint_circle_dot(window, gx, gy, 5.0, rgb(0xffb824));

            // Bottom row: Track map (left 48%) + Speed/RPM Trace (right 52%)
            let by = my + mh + 12.0;
            let bh = (oy + h - by - 10.0).max(50.0);
            let map_w = (w - 28.0) * 0.48;
            let tr_w = (w - 28.0) - map_w;
            paint_rect(window, ox + 10.0, by, map_w, bh, rgb(0x101622));
            paint_rect(window, ox + 18.0 + map_w, by, tr_w, bh, rgb(0x101622));

            let bounds = if s.dual_pk {
                s.bounds_a.merge(&s.bounds_b)
            } else {
                s.bounds_a
            };
            if bounds.valid && s.track_a.len() >= 2 {
                let sx = (bounds.max_x - bounds.min_x).max(10.0);
                let sz = (bounds.max_z - bounds.min_z).max(10.0);
                let sc = ((map_w - 20.0) / sx).min((bh - 20.0) / sz);
                let midx = (bounds.min_x + bounds.max_x) * 0.5;
                let midz = (bounds.min_z + bounds.max_z) * 0.5;
                let map_p = |x: f32, z: f32| {
                    point(
                        px(ox + 10.0 + map_w * 0.5 + (x - midx) * sc),
                        px(by + bh * 0.5 + (z - midz) * sc),
                    )
                };
                let pts_a: Vec<_> = s.track_a.iter().map(|p| map_p(p.x, p.z)).collect();
                paint_stroke_poly(window, &pts_a, 2.0, if s.dual_pk { rgb(0x389eff) } else { rgb(0x00d9f5) });
                let ca = map_p(s.primary.curr.pos_x, s.primary.curr.pos_z);
                paint_circle_dot(window, ca.x.into(), ca.y.into(), 4.5, rgb(0x23e685));
                if s.dual_pk && s.track_b.len() >= 2 {
                    let pts_b: Vec<_> = s.track_b.iter().map(|p| map_p(p.x, p.z)).collect();
                    paint_stroke_poly(window, &pts_b, 2.0, rgb(0xff4c5c));
                    let cb = map_p(s.secondary.curr.pos_x, s.secondary.curr.pos_z);
                    paint_circle_dot(window, cb.x.into(), cb.y.into(), 4.5, rgb(0xff4c5c));
                }
            }

            if s.trace.len() >= 2 {
                let max_spd = if s.imperial { 240.0 } else { 380.0 };
                let tx = ox + 18.0 + map_w + 6.0;
                let tw_i = tr_w - 12.0;
                let mut spd_pts = Vec::with_capacity(s.trace.len());
                let mut rpm_pts = Vec::with_capacity(s.trace.len());
                for (i, p) in s.trace.iter().enumerate() {
                    let px_t = tx + tw_i * (i as f32 / (s.trace.len() - 1) as f32);
                    let sv = if s.imperial { p.speed_kph * 0.621_371 } else { p.speed_kph };
                    spd_pts.push(point(px(px_t), px(by + 6.0 + (bh - 12.0) * (1.0 - (sv / max_spd).clamp(0.0, 1.0)))));
                    rpm_pts.push(point(px(px_t), px(by + 6.0 + (bh - 12.0) * (1.0 - p.rpm_norm.clamp(0.0, 1.0)))));
                }
                paint_stroke_poly(window, &rpm_pts, 1.5, rgba(0xffb824aa));
                paint_stroke_poly(window, &spd_pts, 2.0, rgb(0x00d9f5));
            }
        },
    )
    .size_full();

    // Crisp native GPU text overlay bar at bottom of stage
    let info_line = if !snap.has_primary {
        "Forza Telemetry Idle (0% CPU) — Start UDP (5300/5555) or Demo".to_string()
    } else if snap.dual_pk {
        let dx = snap.primary.curr.pos_x - snap.secondary.curr.pos_x;
        let dz = snap.primary.curr.pos_z - snap.secondary.curr.pos_z;
        let dist = (dx * dx + dz * dz).sqrt();
        format!(
            "🔵 {} {spd_a:.0} {unit} [G{}]   |   Gap {dist:.1}m Δ{:+.1}   |   🔴 {} {spd_b:.0} {unit} [G{}]",
            snap.primary.name_str(),
            snap.primary.curr.gear_str(),
            spd_a - spd_b,
            snap.secondary.name_str(),
            snap.secondary.curr.gear_str(),
        )
    } else {
        format!(
            "{spd_a:.0} {unit}  |  G{}  |  RPM {:.0}/{:.0}  |  {:.0} HP  {:.2} bar  |  T{:.0}% B{:.0}%  |  Top {top_a:.0}  |  Peak {:.2}G",
            f.gear_str(),
            f.rpm,
            f.max_rpm,
            f.power_hp,
            f.boost_bar,
            f.throttle * 100.0,
            f.brake * 100.0,
            snap.primary.peak_g,
        )
    };

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(rgb(0x090c13))
        .child(div().flex_1().w_full().child(vector_area))
        .child(
            div()
                .px_3()
                .py_1()
                .bg(rgb(0x101622))
                .border_t_1()
                .border_color(rgb(0x243347))
                .text_xs()
                .text_color(rgb(0x00d9f5))
                .child(info_line),
        )
}

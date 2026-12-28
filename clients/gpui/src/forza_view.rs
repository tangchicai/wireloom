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
    let f = &snap.primary.curr;
    let unit = if snap.imperial { "mph" } else { "km/h" };
    let spd_a = if snap.imperial { f.speed_mph } else { f.speed_kph };
    let spd_b = if snap.imperial { snap.secondary.curr.speed_mph } else { snap.secondary.curr.speed_kph };
    let top_a = if snap.imperial { snap.primary.top_speed_kph * 0.621_371 } else { snap.primary.top_speed_kph };
    let rpm_norm = if f.max_rpm > 1.0 {
        (f.rpm / f.max_rpm).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let race_on = f.is_race_on();

    // 24-LED shift bar rendered via lightweight canvas strip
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
                    rgb(0x1b2333)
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
    .h(px(16.0));

    if !snap.has_primary {
        return div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x090c13))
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
                    .bg(rgb(0x101622))
                    .border_1()
                    .border_color(rgb(0x243347))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .text_color(rgb(0x00d9f5))
                            .whitespace_nowrap()
                            .child("Forza Telemetry Idle (0% CPU)"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0x94a3b8))
                            .child("Listening on UDP 5300 / 5555 — Start game Data Out or launch Demo"),
                    ),
            );
    }

    // Bottom vector canvas: Track Map (left 48%) + Speed/RPM Trace (right 52%)
    let bottom_snap = snap.clone();
    let bottom_canvas = canvas(
        move |_bounds, _window, _cx| bottom_snap.clone(),
        move |bounds, s, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w < 80.0 || h < 50.0 {
                return;
            }
            let map_w = (w - 8.0) * 0.48;
            let tr_w = (w - 8.0) - map_w;
            paint_rect(window, ox, oy, map_w, h, rgb(0x101622));
            paint_rect(window, ox + map_w + 8.0, oy, tr_w, h, rgb(0x101622));

            let tbounds = if s.dual_pk {
                s.bounds_a.merge(&s.bounds_b)
            } else {
                s.bounds_a
            };
            if tbounds.valid && s.track_a.len() >= 2 {
                let sx = (tbounds.max_x - tbounds.min_x).max(10.0);
                let sz = (tbounds.max_z - tbounds.min_z).max(10.0);
                let sc = ((map_w - 24.0) / sx).min((h - 24.0) / sz);
                let midx = (tbounds.min_x + tbounds.max_x) * 0.5;
                let midz = (tbounds.min_z + tbounds.max_z) * 0.5;
                let map_p = |x: f32, z: f32| {
                    point(
                        px(ox + map_w * 0.5 + (x - midx) * sc),
                        px(oy + h * 0.5 + (z - midz) * sc),
                    )
                };
                // Draw full track polyline without stride-skipping to avoid ring-shift parity jitter.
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
                let tx = ox + map_w + 14.0;
                let tw_i = (tr_w - 12.0).max(10.0);
                let denom = (s.trace.len() - 1) as f32;
                let mut spd_pts = Vec::with_capacity(s.trace.len());
                let mut rpm_pts = Vec::with_capacity(s.trace.len());
                // Render every point in the ring buffer (no `step_by` stride aliasing on ring shift).
                for (i, p) in s.trace.iter().enumerate() {
                    let px_t = tx + tw_i * (i as f32 / denom);
                    let sv = if s.imperial { p.speed_kph * 0.621_371 } else { p.speed_kph };
                    spd_pts.push(point(px(px_t), px(oy + 8.0 + (h - 16.0) * (1.0 - (sv / max_spd).clamp(0.0, 1.0)))));
                    rpm_pts.push(point(px(px_t), px(oy + 8.0 + (h - 16.0) * (1.0 - p.rpm_norm.clamp(0.0, 1.0)))));
                }
                paint_stroke_poly(window, &rpm_pts, 1.5, rgba(0xffb824aa));
                paint_stroke_poly(window, &spd_pts, 2.0, rgb(0x00d9f5));
            }
        },
    )
    .size_full();

    // Native GPUI card for RPM + Speed + Gear (crisp text, zero glyph garbling!)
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
                paint_rect(w, ox, oy, bw, bh, rgb(0x1b2333));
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
            .gap(px(6.0))
            .rounded(px(8.0))
            .bg(rgb(0x101622))
            .border_1()
            .border_color(rgb(0x243347))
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
                            .text_color(rgb(0x94a3b8))
                            .whitespace_nowrap()
                            .child(slot.name_str().to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(0xffb824))
                            .whitespace_nowrap()
                            .child(format!("Top {top:.0} {unit}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .justify_center()
                    .gap(px(10.0))
                    .py(px(6.0))
                    .child(
                        div()
                            .text_size(px(36.0))
                            .text_color(rgb(0xf8fafc))
                            .whitespace_nowrap()
                            .child(format!("{spd:.0}")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0x94a3b8))
                            .whitespace_nowrap()
                            .child(unit),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(rgb(0x0b2533))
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
                    .text_size(px(11.0))
                    .text_color(rgb(0x94a3b8))
                    .child(div().whitespace_nowrap().child(format!("RPM {:.0} / {:.0}", cf.rpm, cf.max_rpm)))
                    .child(div().whitespace_nowrap().child(format!("{:.0} HP · {:.2} bar", cf.power_hp, cf.boost_bar))),
            )
    };

    // Tire thermal 2x2 card
    let tire_labels = ["FL", "FR", "RL", "RR"];
    let make_tire_cell = |idx: usize| {
        let (r, g, b) = tire_temp_rgb(f.tire_temp_c[idx]);
        let hex = ((r * 255.0) as u32) << 16 | ((g * 255.0) as u32) << 8 | ((b * 255.0) as u32);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .p(px(6.0))
            .gap(px(2.0))
            .rounded(px(6.0))
            .bg(rgba((hex << 8) | 0x33))
            .border_1()
            .border_color(rgb(hex))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(0xf8fafc))
                    .whitespace_nowrap()
                    .child(format!("{} {:.0}°C", tire_labels[idx], f.tire_temp_c[idx])),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(0xcbd5e1))
                    .whitespace_nowrap()
                    .child(format!("Slip {:.2} · Susp {:.0}%", f.tire_slip[idx], f.tire_susp[idx] * 100.0)),
            )
    };

    let tires_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(10.0))
        .gap(px(6.0))
        .rounded(px(8.0))
        .bg(rgb(0x101622))
        .border_1()
        .border_color(rgb(0x243347))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(0x94a3b8))
                .whitespace_nowrap()
                .child("Tires (Temp / Slip / Susp)"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(make_tire_cell(0))
                .child(make_tire_cell(1)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(make_tire_cell(2))
                .child(make_tire_cell(3)),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(0x00d9f5))
                .whitespace_nowrap()
                .child(format!(
                    "{:.0} Nm · Fuel {:.0}% · Peak {:.2}G",
                    f.torque_nm,
                    f.fuel * 100.0,
                    snap.primary.peak_g
                )),
        );

    // G-Force radar + pedals card
    let g_snap = snap.clone();
    let g_radar = canvas(
        move |_, _, _| g_snap.clone(),
        move |b, s, w, _| {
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
            paint_rect(w, rcx - rr, rcy - 0.5, rr * 2.0, 1.0, rgb(0x28364a));
            paint_rect(w, rcx - 0.5, rcy - rr, 1.0, rr * 2.0, rgb(0x28364a));
            for (idx, gp) in s.g_trail.iter().enumerate() {
                let px_g = rcx + (gp.g_lat / 2.5).clamp(-1.0, 1.0) * rr;
                let py_g = rcy - (gp.g_long / 2.5).clamp(-1.0, 1.0) * rr;
                let a = (((idx + 1) as f32 / s.g_trail.len().max(1) as f32) * 180.0) as u32;
                paint_circle_dot(w, px_g, py_g, 2.0, rgba(0x00d9f500 | a));
            }
            let gx = rcx + (s.primary.curr.g_lat / 2.5).clamp(-1.0, 1.0) * rr;
            let gy = rcy - (s.primary.curr.g_long / 2.5).clamp(-1.0, 1.0) * rr;
            paint_circle_dot(w, gx, gy, 4.5, rgb(0xffb824));
        },
    )
    .w_full()
    .h(px(74.0));

    let pedal_bar = |lbl: &'static str, val: f32, col: u32| {
        let clamped = val.clamp(0.0, 1.0);
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(14.0))
                    .text_size(px(10.0))
                    .text_color(rgb(0x94a3b8))
                    .whitespace_nowrap()
                    .child(lbl),
            )
            .child(
                div().flex_1().h(px(8.0)).child(
                    canvas(
                        move |_, _, _| clamped,
                        move |b, v, w, _| {
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let bw: f32 = b.size.width.into();
                            let bh: f32 = b.size.height.into();
                            paint_rect(w, ox, oy, bw, bh, rgb(0x1b2333));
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
                    .w(px(30.0))
                    .text_size(px(10.0))
                    .text_color(rgb(0xcbd5e1))
                    .whitespace_nowrap()
                    .child(format!("{:.0}%", clamped * 100.0)),
            )
    };

    let dynamics_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p(px(10.0))
        .gap(px(4.0))
        .rounded(px(8.0))
        .bg(rgb(0x101622))
        .border_1()
        .border_color(rgb(0x243347))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .text_size(px(11.0))
                .text_color(rgb(0x94a3b8))
                .child(div().whitespace_nowrap().child("G-Force & Pedals"))
                .child(
                    div()
                        .text_color(rgb(0xffb824))
                        .whitespace_nowrap()
                        .child(format!("{:+.2} / {:+.2}G", f.g_lat, f.g_long)),
                ),
        )
        .child(g_radar)
        .child(pedal_bar("T", f.throttle, 0x23e685))
        .child(pedal_bar("B", f.brake, 0xff4c5c))
        .child(pedal_bar("C", f.clutch, 0xffb824));

    let middle_section = if snap.dual_pk {
        let dx = snap.primary.curr.pos_x - snap.secondary.curr.pos_x;
        let dz = snap.primary.curr.pos_z - snap.secondary.curr.pos_z;
        let dist = (dx * dx + dz * dz).sqrt();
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
                    .bg(rgb(0x101622))
                    .border_1()
                    .border_color(rgb(0x243347))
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
                            .child(format!("Gap {dist:.1}m · Δ{:+.1} {unit}", spd_a - spd_b)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0xff4c5c))
                            .whitespace_nowrap()
                            .child(format!("B: {} ({spd_b:.0} {unit})", snap.secondary.name_str())),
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

    // Fixed-width monospace telemetry cells prevent horizontal text jitter as digits change.
    let info_cell = |width_px: f32, color: u32, text: String| {
        div()
            .w(px(width_px))
            .flex_shrink_0()
            .font_family("monospace")
            .text_size(px(11.0))
            .text_color(rgb(color))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(text)
    };
    let info_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .bg(rgb(0x101622))
        .border_1()
        .border_color(rgb(0x243347))
        .overflow_hidden()
        .child(info_cell(84.0, 0x00d9f5, format!("{spd_a:3.0} {unit}")))
        .child(info_cell(38.0, 0x23e685, format!("G {:>2}", f.gear_str())))
        .child(info_cell(124.0, 0xe2e8f0, format!("RPM {:5.0}/{:5.0}", f.rpm, f.max_rpm)))
        .child(info_cell(70.0, 0x93c5fd, format!("{:4.0} HP", f.power_hp)))
        .child(info_cell(82.0, 0x93c5fd, format!("{:+.2} bar", f.boost_bar)))
        .child(info_cell(58.0, 0x23e685, format!("T {:3.0}%", f.throttle * 100.0)))
        .child(info_cell(58.0, 0xff4c5c, format!("B {:3.0}%", f.brake * 100.0)))
        .child(info_cell(76.0, 0xffb824, format!("Top {:3.0}", top_a)))
        .child(info_cell(88.0, 0xffb824, format!("Peak {:.2}G", snap.primary.peak_g)));

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(rgb(0x090c13))
        .p(px(10.0))
        .gap(px(8.0))
        .child(shift_strip)
        .child(middle_section)
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h(px(120.0))
                .child(bottom_canvas),
        )
        .child(info_bar)
}

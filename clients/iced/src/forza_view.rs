use std::f32::consts::PI;

use iced::mouse;
use iced::widget::canvas::{self, Action, Cache, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot,
    ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTelemetryFrame, ForzaTracePoint,
    ForzaTrackBounds, ForzaTrackPoint, car_class_to_str, format_lap_time, tire_temp_rgb,
};
use wireloom_ui_common::{RefreshRateMeter, Strings};

const BG_DARK: Color = Color::from_rgb(0.035, 0.047, 0.075);
const CARD_BG: Color = Color::from_rgb(0.063, 0.086, 0.133);
const BORDER_DIM: Color = Color::from_rgb(0.14, 0.20, 0.29);
const CYAN: Color = Color::from_rgb(0.0, 0.85, 0.96);
const BLUE_A: Color = Color::from_rgb(0.22, 0.62, 1.0);
const RED_B: Color = Color::from_rgb(1.0, 0.30, 0.36);
const GREEN: Color = Color::from_rgb(0.14, 0.90, 0.52);
const AMBER: Color = Color::from_rgb(1.0, 0.72, 0.14);
const TEXT_HI: Color = Color::from_rgb(0.95, 0.98, 1.0);
const TEXT_DIM: Color = Color::from_rgb(0.56, 0.66, 0.78);

/// Live client-side Forza state driven strictly by `ForzaShmReader` + native VSync `window::frames()`.
pub struct ForzaDashboardState {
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
    pub game_profile: String,
    pub show_controls_drawer: bool,
    pub last_gen: u64,
    pub hdr: ForzaShmHeader,
    pub primary: ForzaDriverSlot,
    pub secondary: ForzaDriverSlot,
    pub has_primary: bool,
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
    pub cache: Cache,
}

impl Default for ForzaDashboardState {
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
            game_profile: "auto".into(),
            show_controls_drawer: false,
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
            cache: Cache::new(),
        }
    }
}

impl ForzaDashboardState {
    pub fn on_vsync_frame(&mut self) -> bool {
        if self.reader.is_none()
            && let Some(path) = self.shm_path.as_deref()
        {
            self.reader = ForzaShmReader::open(path).ok();
        }
        let Some(reader) = self.reader.as_mut() else {
            self.rate.tick(false);
            return false;
        };
        let gen_now = reader.current_generation();
        if gen_now == self.last_gen && self.last_gen != 0 {
            self.rate.tick(false);
            return false;
        }
        self.last_gen = gen_now;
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
        self.cache.clear();
        self.rate.tick(true);
        true
    }

    pub fn force_refresh(&mut self) {
        self.last_gen = 0;
        let _ = self.on_vsync_frame();
    }

    pub fn current_car_badge(&self) -> String {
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

    pub fn view_program<'a>(&'a self, strings: &'static Strings) -> ForzaCanvas<'a> {
        ForzaCanvas {
            state: self,
            strings,
        }
    }
}

pub struct ForzaCanvas<'a> {
    pub state: &'a ForzaDashboardState,
    pub strings: &'static Strings,
}

impl<'a, Message> canvas::Program<Message> for ForzaCanvas<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let geom = self.state.cache.draw(renderer, bounds.size(), |frame| {
            let w = bounds.width.max(320.0);
            let h = bounds.height.max(240.0);
            frame.fill_rectangle(Point::ORIGIN, Size::new(w, h), BG_DARK);

            if !self.state.has_primary {
                draw_idle_screen(frame, w, h, self.strings);
                return;
            }

            let pad = 10.0;
            // Top 24-LED shift light bar
            let shift_h = 18.0;
            draw_shift_bar(frame, pad, pad, w - pad * 2.0, shift_h, &self.state.primary.curr);

            let top_y = pad + shift_h + 10.0;
            let body_h = (h - top_y - pad).max(160.0);

            if self.state.dual_pk_mode && self.state.has_secondary {
                draw_dual_pk(frame, pad, top_y, w - pad * 2.0, body_h, self.state, self.strings);
            } else {
                draw_single_driver(frame, pad, top_y, w - pad * 2.0, body_h, self.state, self.strings);
            }
        });
        vec![geom]
    }

    fn update(
        &self,
        _state: &mut (),
        _event: &canvas::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        None
    }
}

fn draw_card(frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, border: Color) {
    let rect = Path::rounded_rectangle(Point::new(x, y), Size::new(w.max(1.0), h.max(1.0)), 8.0.into());
    frame.fill(&rect, CARD_BG);
    frame.stroke(&rect, Stroke::default().with_color(border).with_width(1.0));
}

fn draw_text(frame: &mut Frame, x: f32, y: f32, size: f32, color: Color, content: String) {
    frame.fill_text(Text {
        content,
        position: Point::new(x, y),
        color,
        size: size.into(),
        ..Default::default()
    });
}

fn draw_idle_screen(frame: &mut Frame, w: f32, h: f32, s: &Strings) {
    draw_card(frame, 16.0, 16.0, w - 32.0, h - 32.0, BORDER_DIM);
    draw_text(
        frame,
        w * 0.5 - 150.0,
        h * 0.5 - 24.0,
        18.0,
        CYAN,
        s.forza_waiting_signal.to_string(),
    );
    draw_text(
        frame,
        w * 0.5 - 240.0,
        h * 0.5 + 10.0,
        12.0,
        TEXT_DIM,
        s.forza_waiting_hint.to_string(),
    );
}

fn draw_shift_bar(frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, f: &ForzaTelemetryFrame) {
    let rpm_norm = if f.max_rpm > 1.0 {
        (f.rpm / f.max_rpm).clamp(0.0, 1.05)
    } else {
        0.0
    };
    let count = 24usize;
    let gap = 4.0;
    let cell_w = ((w - gap * (count as f32 - 1.0)) / count as f32).max(2.0);
    for i in 0..count {
        let frac = (i as f32 + 0.5) / count as f32;
        let lit = rpm_norm >= frac && f.is_race_on();
        let col = if !lit {
            Color::from_rgb(0.11, 0.14, 0.20)
        } else if frac < 0.65 {
            GREEN
        } else if frac < 0.86 {
            AMBER
        } else {
            RED_B
        };
        frame.fill_rectangle(
            Point::new(x + i as f32 * (cell_w + gap), y),
            Size::new(cell_w, h),
            col,
        );
    }
}

fn draw_single_driver(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &ForzaDashboardState,
    s: &Strings,
) {
    let gap = 10.0;
    let row1_h = (h * 0.58).max(160.0);
    let row2_h = (h - row1_h - gap).max(90.0);
    let row2_y = y + row1_h + gap;

    let col1_w = w * 0.34;
    let col2_w = w * 0.33;
    let col3_w = w - col1_w - col2_w - gap * 2.0;

    // Row 1 Col 1: Speed/RPM/Gear gauge
    draw_gauge_card(frame, x, y, col1_w, row1_h, &st.primary, st.use_imperial, CYAN, s);

    // Row 1 Col 2: 4-Wheel Thermal/Slip/Susp + Dynamics + Powertrain
    draw_tires_card(frame, x + col1_w + gap, y, col2_w, row1_h, &st.primary.curr, s);

    // Row 1 Col 3: G-Force Radar + Pedals/Steer
    let r_top_h = row1_h * 0.62;
    draw_g_meter(
        frame,
        x + col1_w + col2_w + gap * 2.0,
        y,
        col3_w,
        r_top_h,
        &st.primary.curr,
        &st.g_trail[..st.g_trail_len],
        st.primary.peak_g,
        s,
    );
    draw_pedals(
        frame,
        x + col1_w + col2_w + gap * 2.0,
        y + r_top_h + gap * 0.6,
        col3_w,
        row1_h - r_top_h - gap * 0.6,
        &st.primary.curr,
        s,
    );

    // Row 2: Track Map + Speed/RPM Trace + Attitude Horizon
    let map_w = w * 0.36;
    let trace_w = w * 0.42;
    let att_w = w - map_w - trace_w - gap * 2.0;
    draw_track_map(frame, x, row2_y, map_w, row2_h, st, false, s);
    draw_trace_chart(frame, x + map_w + gap, row2_y, trace_w, row2_h, &st.trace[..st.trace_len], st.use_imperial, s);
    draw_attitude_horizon(frame, x + map_w + trace_w + gap * 2.0, row2_y, att_w, row2_h, &st.primary.curr, s);
}

fn draw_dual_pk(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &ForzaDashboardState,
    s: &Strings,
) {
    let gap = 10.0;
    let banner_h = 54.0;
    draw_card(frame, x, y, w, banner_h, BORDER_DIM);
    let spd_a = if st.use_imperial { st.primary.curr.speed_mph } else { st.primary.curr.speed_kph };
    let spd_b = if st.use_imperial { st.secondary.curr.speed_mph } else { st.secondary.curr.speed_kph };
    let unit = if st.use_imperial { "mph" } else { "km/h" };
    let diff = spd_a - spd_b;
    let dx = st.primary.curr.pos_x - st.secondary.curr.pos_x;
    let dz = st.primary.curr.pos_z - st.secondary.curr.pos_z;
    let dist_m = (dx * dx + dz * dz).sqrt();
    let ratio = ((diff / 60.0) * 0.5 + 0.5).clamp(0.05, 0.95);

    draw_text(
        frame,
        x + 14.0,
        y + 8.0,
        13.0,
        BLUE_A,
        format!("A: {} ({spd_a:.0} {unit})", st.primary.name_str()),
    );
    draw_text(
        frame,
        x + w - 210.0,
        y + 8.0,
        13.0,
        RED_B,
        format!("B: {} ({spd_b:.0} {unit})", st.secondary.name_str()),
    );
    draw_text(
        frame,
        x + w * 0.5 - 64.0,
        y + 8.0,
        12.0,
        AMBER,
        format!("{}: {dist_m:.1} m | Δ{diff:+.1}", s.forza_gap),
    );
    let bar_w = w - 28.0;
    frame.fill_rectangle(Point::new(x + 14.0, y + 32.0), Size::new(bar_w * ratio, 10.0), BLUE_A);
    frame.fill_rectangle(
        Point::new(x + 14.0 + bar_w * ratio, y + 32.0),
        Size::new(bar_w * (1.0 - ratio), 10.0),
        RED_B,
    );

    let y2 = y + banner_h + gap;
    let card_h = ((h - banner_h - gap * 2.0) * 0.52).max(150.0);
    let half_w = (w - gap) * 0.5;
    draw_gauge_card(frame, x, y2, half_w, card_h, &st.primary, st.use_imperial, BLUE_A, s);
    draw_gauge_card(frame, x + half_w + gap, y2, half_w, card_h, &st.secondary, st.use_imperial, RED_B, s);

    let y3 = y2 + card_h + gap;
    let bot_h = (h - banner_h - card_h - gap * 2.0).max(90.0);
    draw_track_map(frame, x, y3, w * 0.52, bot_h, st, true, s);
    draw_trace_chart(frame, x + w * 0.52 + gap, y3, w * 0.48 - gap, bot_h, &st.trace[..st.trace_len], st.use_imperial, s);
}

fn draw_gauge_card(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    slot: &ForzaDriverSlot,
    imperial: bool,
    accent: Color,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    let f = &slot.curr;
    let cx = x + w * 0.5;
    let cy = y + h * 0.48;
    let radius = (w.min(h) * 0.36).max(36.0);
    let rpm_norm = if f.max_rpm > 1.0 {
        (f.rpm / f.max_rpm).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Background arc (240° sweep)
    let start_ang = 150.0 * PI / 180.0;
    let sweep_ang = 240.0 * PI / 180.0;
    let steps = 40usize;
    let mut bg_arc = canvas::path::Builder::new();
    for i in 0..=steps {
        let a = start_ang + sweep_ang * (i as f32 / steps as f32);
        let p = Point::new(cx + a.cos() * radius, cy + a.sin() * radius);
        if i == 0 { bg_arc.move_to(p); } else { bg_arc.line_to(p); }
    }
    frame.stroke(
        &bg_arc.build(),
        Stroke::default()
            .with_color(Color::from_rgb(0.14, 0.18, 0.25))
            .with_width(10.0),
    );

    // Active RPM arc
    let active_steps = ((steps as f32 * rpm_norm).round() as usize).max(1);
    let mut fg_arc = canvas::path::Builder::new();
    for i in 0..=active_steps {
        let a = start_ang + sweep_ang * (i as f32 / steps as f32);
        let p = Point::new(cx + a.cos() * radius, cy + a.sin() * radius);
        if i == 0 { fg_arc.move_to(p); } else { fg_arc.line_to(p); }
    }
    let arc_col = if rpm_norm > 0.88 { RED_B } else if rpm_norm > 0.72 { AMBER } else { accent };
    frame.stroke(&fg_arc.build(), Stroke::default().with_color(arc_col).with_width(10.0));

    let spd = if imperial { f.speed_mph } else { f.speed_kph };
    let unit = if imperial { "mph" } else { "km/h" };
    let top_spd = if imperial { slot.top_speed_kph * 0.621_371 } else { slot.top_speed_kph };

    draw_text(frame, cx - 34.0, cy - 26.0, 36.0, TEXT_HI, format!("{spd:.0}"));
    draw_text(frame, cx - 18.0, cy + 16.0, 12.0, TEXT_DIM, unit.to_string());
    draw_text(frame, cx - 12.0, cy + 36.0, 24.0, accent, f.gear_str().to_string());
    draw_text(frame, x + 12.0, y + 8.0, 11.0, TEXT_DIM, slot.name_str().to_string());
    draw_text(frame, x + 12.0, y + h - 22.0, 11.0, TEXT_DIM, format!("RPM {:.0} / {:.0}", f.rpm, f.max_rpm));
    draw_text(
        frame,
        x + w - 125.0,
        y + h - 22.0,
        11.0,
        AMBER,
        format!("{}: {top_spd:.0}", s.forza_top_speed),
    );
}

fn draw_tires_card(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    f: &ForzaTelemetryFrame,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    draw_text(frame, x + 10.0, y + 8.0, 12.0, TEXT_DIM, s.forza_tires.to_string());

    let labels = ["FL", "FR", "RL", "RR"];
    let tw = (w - 30.0) * 0.5;
    let th = ((h - 90.0) * 0.5).max(38.0);
    for i in 0..4 {
        let col_i = (i % 2) as f32;
        let row_i = (i / 2) as f32;
        let tx = x + 10.0 + col_i * (tw + 10.0);
        let ty = y + 30.0 + row_i * (th + 8.0);
        let (r, g, b) = tire_temp_rgb(f.tire_temp_c[i]);
        let tc = Color::from_rgb(r, g, b);
        let rect = Path::rounded_rectangle(Point::new(tx, ty), Size::new(tw, th), 6.0.into());
        frame.fill(&rect, Color::from_rgba(r, g, b, 0.20));
        frame.stroke(&rect, Stroke::default().with_color(tc).with_width(1.2));
        draw_text(frame, tx + 6.0, ty + 4.0, 11.0, TEXT_HI, format!("{} {:.0}°C", labels[i], f.tire_temp_c[i]));
        draw_text(frame, tx + 6.0, ty + 20.0, 10.0, TEXT_DIM, format!("Slip {:.2}", f.tire_slip[i]));
        let susp_h = (th - 8.0) * f.tire_susp[i].clamp(0.0, 1.0);
        frame.fill_rectangle(Point::new(tx + tw - 8.0, ty + th - 4.0 - susp_h), Size::new(4.0, susp_h), tc);
    }

    let info_y = y + h - 46.0;
    draw_text(
        frame,
        x + 10.0,
        info_y,
        11.0,
        CYAN,
        format!("{:.0} HP  |  {:.0} Nm  |  {:.2} bar  |  Fuel {:.0}%", f.power_hp, f.torque_nm, f.boost_bar, f.fuel * 100.0),
    );
    let mut flags = Vec::new();
    if f.abs_lock() { flags.push("ABS"); }
    if f.wheel_spin() { flags.push("SPIN"); }
    if f.is_airborne() { flags.push("AIR"); }
    if f.on_rumble() { flags.push("RUMBLE"); }
    let badge = if flags.is_empty() {
        format!("Best {}", format_lap_time(f.best_lap_s))
    } else {
        flags.join(" · ")
    };
    draw_text(frame, x + 10.0, info_y + 18.0, 11.0, AMBER, badge);
}

fn draw_g_meter(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    f: &ForzaTelemetryFrame,
    trail: &[ForzaGPoint],
    peak_g: f32,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    draw_text(frame, x + 10.0, y + 6.0, 11.0, TEXT_DIM, format!("{} ({}: {peak_g:.2}G)", s.forza_g_meter, s.forza_peak_g));
    let cx = x + w * 0.5;
    let cy = y + h * 0.55;
    let r = (w.min(h) * 0.36).max(20.0);
    for frac in [0.5, 1.0] {
        frame.stroke(
            &Path::circle(Point::new(cx, cy), r * frac),
            Stroke::default().with_color(BORDER_DIM).with_width(1.0),
        );
    }
    frame.stroke(&Path::line(Point::new(cx - r, cy), Point::new(cx + r, cy)), Stroke::default().with_color(BORDER_DIM).with_width(1.0));
    frame.stroke(&Path::line(Point::new(cx, cy - r), Point::new(cx, cy + r)), Stroke::default().with_color(BORDER_DIM).with_width(1.0));

    let max_g = 2.5;
    for (idx, p) in trail.iter().enumerate() {
        let alpha = (idx as f32 + 1.0) / trail.len().max(1) as f32;
        let px = cx + (p.g_lat / max_g).clamp(-1.0, 1.0) * r;
        let py = cy - (p.g_long / max_g).clamp(-1.0, 1.0) * r;
        frame.fill(&Path::circle(Point::new(px, py), 2.2), Color::from_rgba(0.0, 0.85, 0.96, alpha * 0.6));
    }
    let dx = cx + (f.g_lat / max_g).clamp(-1.0, 1.0) * r;
    let dy = cy - (f.g_long / max_g).clamp(-1.0, 1.0) * r;
    frame.fill(&Path::circle(Point::new(dx, dy), 5.0), AMBER);
}

fn draw_pedals(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    f: &ForzaTelemetryFrame,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    draw_text(frame, x + 10.0, y + 6.0, 11.0, TEXT_DIM, s.forza_pedals.to_string());
    let bars = [
        ("T", f.throttle, GREEN),
        ("B", f.brake, RED_B),
        ("C", f.clutch, AMBER),
        ("H", f.handbrake, CYAN),
    ];
    let bw = ((w - 40.0) / 4.0).max(12.0);
    let bh = (h - 46.0).max(16.0);
    for (i, (lbl, val, col)) in bars.iter().enumerate() {
        let bx = x + 12.0 + i as f32 * (bw + 6.0);
        frame.fill_rectangle(Point::new(bx, y + 24.0), Size::new(bw, bh), Color::from_rgb(0.10, 0.14, 0.20));
        let fh = bh * val.clamp(0.0, 1.0);
        frame.fill_rectangle(Point::new(bx, y + 24.0 + bh - fh), Size::new(bw, fh), *col);
        draw_text(frame, bx + bw * 0.35, y + h - 16.0, 10.0, TEXT_DIM, lbl.to_string());
    }
}

fn draw_track_map(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &ForzaDashboardState,
    dual: bool,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    draw_text(frame, x + 10.0, y + 6.0, 11.0, TEXT_DIM, s.forza_track_map.to_string());
    let bounds = if dual { st.bounds_a.merge(&st.bounds_b) } else { st.bounds_a };
    if !bounds.valid || st.track_a_len < 2 {
        return;
    }
    let span_x = (bounds.max_x - bounds.min_x).max(10.0);
    let span_z = (bounds.max_z - bounds.min_z).max(10.0);
    let pad = 18.0;
    let scale = ((w - pad * 2.0) / span_x).min((h - 32.0) / span_z);
    let map_pt = |px: f32, pz: f32| {
        Point::new(
            x + w * 0.5 + (px - (bounds.min_x + bounds.max_x) * 0.5) * scale,
            y + 20.0 + (h - 28.0) * 0.5 + (pz - (bounds.min_z + bounds.max_z) * 0.5) * scale,
        )
    };
    let draw_poly = |frame: &mut Frame, pts: &[ForzaTrackPoint], col: Color| {
        let mut b = canvas::path::Builder::new();
        for (i, p) in pts.iter().enumerate() {
            let pt = map_pt(p.x, p.z);
            if i == 0 { b.move_to(pt); } else { b.line_to(pt); }
        }
        frame.stroke(&b.build(), Stroke::default().with_color(col).with_width(2.0));
    };
    draw_poly(frame, &st.track_a[..st.track_a_len], if dual { BLUE_A } else { CYAN });
    frame.fill(&Path::circle(map_pt(st.primary.curr.pos_x, st.primary.curr.pos_z), 4.5), if dual { BLUE_A } else { GREEN });
    if dual && st.has_secondary && st.track_b_len >= 2 {
        draw_poly(frame, &st.track_b[..st.track_b_len], RED_B);
        frame.fill(&Path::circle(map_pt(st.secondary.curr.pos_x, st.secondary.curr.pos_z), 4.5), RED_B);
    }
}

fn draw_trace_chart(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    trace: &[ForzaTracePoint],
    imperial: bool,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    draw_text(frame, x + 10.0, y + 6.0, 11.0, TEXT_DIM, s.forza_speed_rpm_chart.to_string());
    if trace.len() < 2 {
        return;
    }
    let gx = x + 10.0;
    let gy = y + 26.0;
    let gw = w - 20.0;
    let gh = h - 36.0;
    let max_spd = if imperial { 240.0 } else { 380.0 };
    let mut spd_b = canvas::path::Builder::new();
    let mut rpm_b = canvas::path::Builder::new();
    for (i, p) in trace.iter().enumerate() {
        let px = gx + gw * (i as f32 / (trace.len() - 1) as f32);
        let sv = if imperial { p.speed_kph * 0.621_371 } else { p.speed_kph };
        let sy = gy + gh * (1.0 - (sv / max_spd).clamp(0.0, 1.0));
        let ry = gy + gh * (1.0 - p.rpm_norm.clamp(0.0, 1.0));
        if i == 0 {
            spd_b.move_to(Point::new(px, sy));
            rpm_b.move_to(Point::new(px, ry));
        } else {
            spd_b.line_to(Point::new(px, sy));
            rpm_b.line_to(Point::new(px, ry));
        }
    }
    frame.stroke(&rpm_b.build(), Stroke::default().with_color(Color::from_rgba(1.0, 0.72, 0.14, 0.65)).with_width(1.5));
    frame.stroke(&spd_b.build(), Stroke::default().with_color(CYAN).with_width(2.0));
}

fn draw_attitude_horizon(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    f: &ForzaTelemetryFrame,
    s: &Strings,
) {
    draw_card(frame, x, y, w, h, BORDER_DIM);
    draw_text(frame, x + 10.0, y + 6.0, 11.0, TEXT_DIM, s.forza_attitude.to_string());
    let cx = x + w * 0.5;
    let cy = y + h * 0.56;
    let r = (w.min(h) * 0.32).max(18.0);
    frame.stroke(&Path::circle(Point::new(cx, cy), r), Stroke::default().with_color(BORDER_DIM).with_width(1.2));
    let roll = f.roll_deg * PI / 180.0;
    let pitch_off = (f.pitch_deg / 30.0).clamp(-1.0, 1.0) * r * 0.6;
    let dx = roll.cos() * r * 0.9;
    let dy = roll.sin() * r * 0.9;
    frame.stroke(
        &Path::line(Point::new(cx - dx, cy + pitch_off - dy), Point::new(cx + dx, cy + pitch_off + dy)),
        Stroke::default().with_color(CYAN).with_width(2.2),
    );
    draw_text(
        frame,
        x + 8.0,
        y + h - 18.0,
        10.0,
        TEXT_DIM,
        format!("P:{:+.1}° R:{:+.1}° D:{:+.1}°", f.pitch_deg, f.roll_deg, f.drift_deg),
    );
}

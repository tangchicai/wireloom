use std::f32::consts::PI;
use std::time::{Duration, Instant};

use iced::alignment;
use iced::mouse;
use iced::widget::canvas::{self, Action, Cache, Frame, Geometry, LineCap, LineJoin, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_MAX_DRIVERS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS,
    ForzaDriverSlot, ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTelemetryFrame,
    ForzaTracePoint, ForzaTrackBounds, ForzaTrackPoint, SpeedScaleDamper, car_class_to_str,
    decimate_trace_time_anchored, format_lap_time, tire_temp_rgb,
};
use wireloom_ui_common::{RefreshRateMeter, Strings, ThemeTokens};

const FORZA_TRACE_WINDOW_SEC: f32 = 60.0;
const FORZA_TRACE_BUCKET_SEC: f32 = 0.25;

#[inline]
fn rgb_u32(c: u32) -> Color {
    Color::from_rgb(
        ((c >> 16) & 0xFF) as f32 / 255.0,
        ((c >> 8) & 0xFF) as f32 / 255.0,
        (c & 0xFF) as f32 / 255.0,
    )
}

#[derive(Clone, Copy)]
struct ForzaPalette {
    bg_dark: Color,
    card_bg: Color,
    slot_bg: Color,
    border_dim: Color,
    text_hi: Color,
    text_dim: Color,
}

impl ForzaPalette {
    fn from_theme(t: ThemeTokens) -> Self {
        Self {
            bg_dark: rgb_u32(t.bg_l0_rgb),
            card_bg: rgb_u32(t.bg_l2_rgb),
            slot_bg: rgb_u32(t.bg_l3_rgb),
            border_dim: rgb_u32(t.border_rgb),
            text_hi: rgb_u32(t.text_primary_rgb),
            text_dim: rgb_u32(t.text_secondary_rgb),
        }
    }
}

const CYAN: Color = Color::from_rgb(0.0, 0.85, 0.96);
const BLUE_A: Color = Color::from_rgb(0.22, 0.62, 1.0);
const RED_B: Color = Color::from_rgb(1.0, 0.30, 0.36);
const GREEN: Color = Color::from_rgb(0.14, 0.90, 0.52);
const AMBER: Color = Color::from_rgb(1.0, 0.72, 0.14);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForzaPanelMode {
    #[default]
    Split,
    Map,
    Chart,
    Pro,
}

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
    pub auto_reset_enabled: bool,
    pub last_auto_reset_seq: u32,
    pub auto_reset_hint_until: Option<Instant>,
    pub game_profile: String,
    pub panel_mode: ForzaPanelMode,
    pub auto_follow: bool,
    pub last_gen: u64,
    pub hdr: ForzaShmHeader,
    pub primary: ForzaDriverSlot,
    pub secondary: ForzaDriverSlot,
    pub scratch_slot: ForzaDriverSlot,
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
    pub trace_spd: Vec<(f32, f32)>,
    pub trace_rpm: Vec<(f32, f32)>,
    pub trace_thr: Vec<(f32, f32)>,
    pub g_trail: Vec<ForzaGPoint>,
    pub g_trail_len: usize,
    pub speed_damper: SpeedScaleDamper,
    pub speed_scale_max: f32,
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
            auto_reset_enabled: true,
            last_auto_reset_seq: 0,
            auto_reset_hint_until: None,
            game_profile: "auto".into(),
            panel_mode: ForzaPanelMode::Split,
            auto_follow: true,
            last_gen: 0,
            hdr: ForzaShmHeader::default(),
            primary: ForzaDriverSlot::default(),
            secondary: ForzaDriverSlot::default(),
            scratch_slot: ForzaDriverSlot::default(),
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
            trace_spd: Vec::with_capacity(256),
            trace_rpm: Vec::with_capacity(256),
            trace_thr: Vec::with_capacity(256),
            g_trail: vec![ForzaGPoint::default(); FORZA_G_TRAIL_POINTS],
            g_trail_len: 0,
            speed_damper: SpeedScaleDamper::default(),
            speed_scale_max: 380.0,
            rate: RefreshRateMeter::new(),
            cache: Cache::new(),
        }
    }
}

impl ForzaDashboardState {
    pub fn redecimate_trace(&mut self) {
        self.speed_scale_max = self
            .speed_damper
            .update(&self.trace[..self.trace_len], self.use_imperial);
        decimate_trace_time_anchored(
            &self.trace[..self.trace_len],
            FORZA_TRACE_WINDOW_SEC,
            FORZA_TRACE_BUCKET_SEC,
            self.use_imperial,
            &mut self.trace_spd,
            &mut self.trace_rpm,
            &mut self.trace_thr,
        );
    }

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
        self.auto_reset_enabled = self.hdr.is_auto_reset();
        let mut reset_detected = false;
        if self.hdr.auto_reset_seq != self.last_auto_reset_seq {
            if self.hdr.auto_reset_seq > 0 {
                self.auto_reset_hint_until = Some(Instant::now() + Duration::from_secs(4));
                reset_detected = true;
            }
            self.last_auto_reset_seq = self.hdr.auto_reset_seq;
        }
        self.has_primary =
            reader.read_driver_into(self.hdr.primary_driver_idx as usize, &mut self.primary);
        self.has_secondary = self.hdr.secondary_driver_idx != u32::MAX
            && reader.read_driver_into(self.hdr.secondary_driver_idx as usize, &mut self.secondary);
        if self.has_primary {
            let (na, ba) = reader.read_track_into(false, &mut self.track_a);
            self.track_a_len = na;
            self.bounds_a = ba;
            let next_trace_len = reader.read_trace_into(&mut self.trace);
            // Guard against transient empty reads during active session
            if next_trace_len > 0 || !self.streaming || reset_detected {
                self.trace_len = next_trace_len;
            }
            self.g_trail_len = reader.read_g_trail_into(&mut self.g_trail);
        } else {
            self.track_a_len = 0;
            self.trace_len = 0;
            self.trace_spd.clear();
            self.trace_rpm.clear();
            self.trace_thr.clear();
            self.g_trail_len = 0;
        }
        if self.has_secondary {
            let (nb, bb) = reader.read_track_into(true, &mut self.track_b);
            self.track_b_len = nb;
            self.bounds_b = bb;
        } else {
            self.track_b_len = 0;
        }
        if self.has_primary {
            self.redecimate_trace();
        }
        self.cache.clear();
        self.rate.tick(true);
        true
    }

    pub fn force_refresh(&mut self) {
        self.last_gen = 0;
        let _ = self.on_vsync_frame();
    }

    pub fn active_drivers(&mut self) -> Vec<(String, String)> {
        if self.reader.is_none()
            && let Some(path) = self.shm_path.as_deref()
        {
            self.reader = ForzaShmReader::open(path).ok();
        }
        let Some(reader) = self.reader.as_mut() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for idx in 0..FORZA_MAX_DRIVERS {
            if reader.read_driver_into(idx, &mut self.scratch_slot)
                && self.scratch_slot.active != 0
            {
                let id = self.scratch_slot.id_str().to_string();
                let name = self.scratch_slot.name_str().to_string();
                if !id.is_empty() {
                    out.push((id, name));
                }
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

    pub fn view_program<'a>(
        &'a self,
        strings: &'static Strings,
        theme: ThemeTokens,
    ) -> ForzaCanvas<'a> {
        ForzaCanvas {
            state: self,
            strings,
            palette: ForzaPalette::from_theme(theme),
        }
    }
}

pub struct ForzaCanvas<'a> {
    pub state: &'a ForzaDashboardState,
    pub strings: &'static Strings,
    palette: ForzaPalette,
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
        let pal = self.palette;
        let geom = self.state.cache.draw(renderer, bounds.size(), |frame| {
            let w = bounds.width.max(320.0);
            let h = bounds.height.max(240.0);
            frame.fill_rectangle(Point::ORIGIN, Size::new(w, h), pal.bg_dark);

            if !self.state.has_primary {
                draw_idle_screen(frame, w, h, self.strings, pal);
                return;
            }

            let pad = 10.0;
            // Top 24-LED shift light bar
            let shift_h = 16.0;
            draw_shift_bar(frame, pad, pad, w - pad * 2.0, shift_h, &self.state.primary.curr, pal);

            // Session status strip
            let strip_y = pad + shift_h + 6.0;
            let strip_h = 26.0;
            draw_session_strip(frame, pad, strip_y, w - pad * 2.0, strip_h, self.state, self.strings, pal);

            let top_y = strip_y + strip_h + 8.0;
            let body_h = (h - top_y - pad).max(160.0);

            if self.state.dual_pk_mode && self.state.has_secondary {
                draw_dual_pk(frame, pad, top_y, w - pad * 2.0, body_h, self.state, self.strings, pal);
            } else {
                draw_single_driver(frame, pad, top_y, w - pad * 2.0, body_h, self.state, self.strings, pal);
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

fn draw_card(frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, pal: ForzaPalette) {
    let rect = Path::rounded_rectangle(Point::new(x, y), Size::new(w.max(1.0), h.max(1.0)), 8.0.into());
    frame.fill(&rect, pal.card_bg);
    frame.stroke(&rect, Stroke::default().with_color(pal.border_dim).with_width(1.0));
}

fn draw_text_left(frame: &mut Frame, x: f32, y: f32, size: f32, color: Color, content: String) {
    frame.fill_text(Text {
        content,
        position: Point::new(x, y),
        color,
        size: size.into(),
        align_x: alignment::Horizontal::Left.into(),
        align_y: alignment::Vertical::Top,
        ..Default::default()
    });
}

fn draw_text_center(frame: &mut Frame, cx: f32, cy: f32, size: f32, color: Color, content: String) {
    frame.fill_text(Text {
        content,
        position: Point::new(cx, cy),
        color,
        size: size.into(),
        align_x: alignment::Horizontal::Center.into(),
        align_y: alignment::Vertical::Center,
        ..Default::default()
    });
}

fn draw_text_right(frame: &mut Frame, rx: f32, y: f32, size: f32, color: Color, content: String) {
    frame.fill_text(Text {
        content,
        position: Point::new(rx, y),
        color,
        size: size.into(),
        align_x: alignment::Horizontal::Right.into(),
        align_y: alignment::Vertical::Top,
        ..Default::default()
    });
}

fn draw_idle_screen(frame: &mut Frame, w: f32, h: f32, s: &Strings, pal: ForzaPalette) {
    draw_card(frame, 16.0, 16.0, w - 32.0, h - 32.0, pal);
    draw_text_center(frame, w * 0.5, h * 0.5 - 16.0, 18.0, CYAN, s.forza_waiting_signal.to_string());
    draw_text_center(frame, w * 0.5, h * 0.5 + 14.0, 12.0, pal.text_dim, s.forza_waiting_hint.to_string());
}

fn draw_shift_bar(frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, f: &ForzaTelemetryFrame, pal: ForzaPalette) {
    let rpm_norm = if f.max_rpm > 1.0 {
        (f.rpm / f.max_rpm).clamp(0.0, 1.0)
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
            pal.slot_bg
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

fn draw_session_strip(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &ForzaDashboardState,
    s: &Strings,
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    let f = &st.primary.curr;
    let status_lbl = if st.demo_active {
        s.forza_demo_badge
    } else if f.is_race_on() {
        s.forza_live
    } else {
        s.forza_paused
    };
    let status_col = if f.is_race_on() { GREEN } else { AMBER };
    draw_text_left(frame, x + 10.0, y + 6.0, 11.0, status_col, format!("● {status_lbl}"));

    let dist_km = f.distance_m / 1000.0;
    let mid = format!(
        "{}: {}  |  {}: {}  |  {}: {:.0}%  |  {}: {:.2} km  |  {}: {}  |  {}: {}",
        s.forza_pos,
        f.race_position,
        s.forza_lap,
        f.lap_number,
        s.forza_fuel,
        f.fuel * 100.0,
        s.forza_dist,
        dist_km,
        s.forza_cur_lap,
        format_lap_time(f.current_lap_s),
        s.forza_best_lap,
        format_lap_time(f.best_lap_s),
    );
    draw_text_center(frame, x + w * 0.52, y + h * 0.5, 11.0, pal.text_hi, mid);

    let mut alert = String::new();
    if f.abs_lock() {
        alert.push_str("ABS ");
    }
    if f.wheel_spin() {
        alert.push_str("SPIN ");
    }
    if f.is_airborne() {
        alert.push_str("AIR ");
    }
    if st.primary.impact_active != 0 {
        alert.push_str("HIT ");
    }
    if !alert.is_empty() {
        draw_text_right(frame, x + w - 10.0, y + 6.0, 11.0, RED_B, alert.trim().to_string());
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
    pal: ForzaPalette,
) {
    let gap = 10.0;
    let row1_h = (h * 0.57).max(165.0);
    let row2_h = (h - row1_h - gap).max(95.0);
    let row2_y = y + row1_h + gap;

    let col1_w = w * 0.34;
    let col2_w = w * 0.34;
    let col3_w = w - col1_w - col2_w - gap * 2.0;

    draw_gauge_card(frame, x, y, col1_w, row1_h, &st.primary, st.use_imperial, CYAN, s, pal);
    draw_tires_and_dynamics_card(frame, x + col1_w + gap, y, col2_w, row1_h, &st.primary, st.use_imperial, s, pal);

    let r_top_h = row1_h * 0.58;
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
        pal,
    );
    draw_pedals_and_steer(
        frame,
        x + col1_w + col2_w + gap * 2.0,
        y + r_top_h + gap * 0.6,
        col3_w,
        row1_h - r_top_h - gap * 0.6,
        &st.primary.curr,
        s,
        pal,
    );

    match st.panel_mode {
        ForzaPanelMode::Split => {
            let map_w = w * 0.36;
            let trace_w = w * 0.42;
            let att_w = w - map_w - trace_w - gap * 2.0;
            draw_track_map(frame, x, row2_y, map_w, row2_h, st, false, s, pal);
            draw_trace_chart(frame, x + map_w + gap, row2_y, trace_w, row2_h, st, s, pal);
            draw_attitude_horizon(frame, x + map_w + trace_w + gap * 2.0, row2_y, att_w, row2_h, &st.primary.curr, s, pal);
        }
        ForzaPanelMode::Map => {
            draw_track_map(frame, x, row2_y, w, row2_h, st, false, s, pal);
        }
        ForzaPanelMode::Chart => {
            draw_trace_chart(frame, x, row2_y, w, row2_h, st, s, pal);
        }
        ForzaPanelMode::Pro => {
            let left_w = w * 0.45;
            draw_attitude_horizon(frame, x, row2_y, left_w, row2_h, &st.primary.curr, s, pal);
            draw_pro_chassis_lab(frame, x + left_w + gap, row2_y, w - left_w - gap, row2_h, &st.primary, s, pal);
        }
    }
}

fn draw_dual_pk(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &ForzaDashboardState,
    s: &Strings,
    pal: ForzaPalette,
) {
    let gap = 10.0;
    let banner_h = 52.0;
    draw_card(frame, x, y, w, banner_h, pal);
    let spd_a = if st.use_imperial { st.primary.curr.speed_mph } else { st.primary.curr.speed_kph };
    let spd_b = if st.use_imperial { st.secondary.curr.speed_mph } else { st.secondary.curr.speed_kph };
    let unit = if st.use_imperial { s.forza_units_imperial } else { s.forza_units_metric };
    let diff = spd_a - spd_b;
    let dx = st.primary.curr.pos_x - st.secondary.curr.pos_x;
    let dz = st.primary.curr.pos_z - st.secondary.curr.pos_z;
    let dist_m = (dx * dx + dz * dz).sqrt();
    let ratio = ((diff / 60.0) * 0.5 + 0.5).clamp(0.05, 0.95);

    draw_text_left(
        frame,
        x + 12.0,
        y + 8.0,
        12.0,
        BLUE_A,
        format!("A: {} ({spd_a:.0} {unit})", st.primary.name_str()),
    );
    draw_text_center(
        frame,
        x + w * 0.5,
        y + 15.0,
        12.0,
        AMBER,
        format!("{}: {dist_m:.1} m | Δ{diff:+.1} {unit}", s.forza_gap),
    );
    draw_text_right(
        frame,
        x + w - 12.0,
        y + 8.0,
        12.0,
        RED_B,
        format!("B: {} ({spd_b:.0} {unit})", st.secondary.name_str()),
    );
    let bar_w = (w - 24.0).max(20.0);
    frame.fill_rectangle(Point::new(x + 12.0, y + 32.0), Size::new(bar_w * ratio, 10.0), BLUE_A);
    frame.fill_rectangle(
        Point::new(x + 12.0 + bar_w * ratio, y + 32.0),
        Size::new(bar_w * (1.0 - ratio), 10.0),
        RED_B,
    );

    let y2 = y + banner_h + gap;
    let card_h = ((h - banner_h - gap * 2.0) * 0.52).max(150.0);
    let half_w = (w - gap) * 0.5;
    draw_gauge_card(frame, x, y2, half_w, card_h, &st.primary, st.use_imperial, BLUE_A, s, pal);
    draw_gauge_card(frame, x + half_w + gap, y2, half_w, card_h, &st.secondary, st.use_imperial, RED_B, s, pal);

    let y3 = y2 + card_h + gap;
    let bot_h = (h - banner_h - card_h - gap * 2.0).max(90.0);
    draw_track_map(frame, x, y3, w * 0.52, bot_h, st, true, s, pal);
    draw_trace_chart(frame, x + w * 0.52 + gap, y3, w * 0.48 - gap, bot_h, st, s, pal);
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
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    let f = &slot.curr;
    let cx = x + w * 0.5;
    let cy = y + h * 0.48;
    let radius = (w.min(h) * 0.35).max(34.0);
    let rpm_norm = if f.max_rpm > 1.0 {
        (f.rpm / f.max_rpm).clamp(0.0, 1.0)
    } else {
        0.0
    };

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
            .with_color(pal.slot_bg)
            .with_width(9.0)
            .with_line_join(LineJoin::Bevel)
            .with_line_cap(LineCap::Round),
    );

    let active_steps = ((steps as f32 * rpm_norm).round() as usize).max(1);
    let mut fg_arc = canvas::path::Builder::new();
    for i in 0..=active_steps {
        let a = start_ang + sweep_ang * (i as f32 / steps as f32);
        let p = Point::new(cx + a.cos() * radius, cy + a.sin() * radius);
        if i == 0 { fg_arc.move_to(p); } else { fg_arc.line_to(p); }
    }
    let arc_col = if rpm_norm > 0.88 { RED_B } else if rpm_norm > 0.72 { AMBER } else { accent };
    frame.stroke(
        &fg_arc.build(),
        Stroke::default()
            .with_color(arc_col)
            .with_width(9.0)
            .with_line_join(LineJoin::Bevel)
            .with_line_cap(LineCap::Round),
    );

    let spd = if imperial { f.speed_mph } else { f.speed_kph };
    let unit = if imperial { s.forza_units_imperial } else { s.forza_units_metric };
    let top_spd = if imperial { slot.top_speed_kph * 0.621_371 } else { slot.top_speed_kph };
    let cls = car_class_to_str(f.car_class_raw, DetectedGame::from_u32(slot.game_id), f.car_pi);

    let spd_size = (radius * 0.48).clamp(20.0, 38.0);
    let gear_size = (radius * 0.32).clamp(16.0, 26.0);
    draw_text_center(frame, cx, cy - spd_size * 0.18, spd_size, pal.text_hi, format!("{spd:.0}"));
    draw_text_center(frame, cx, cy + spd_size * 0.42, 11.0, pal.text_dim, unit.to_string());
    draw_text_center(frame, cx, cy + spd_size * 0.92, gear_size, accent, f.gear_str().to_string());

    draw_text_left(frame, x + 10.0, y + 8.0, 11.0, pal.text_hi, slot.name_str().to_string());
    draw_text_right(frame, x + w - 10.0, y + 8.0, 11.0, CYAN, format!("{cls} {}", f.car_pi));
    draw_text_left(frame, x + 10.0, y + h - 20.0, 11.0, pal.text_dim, format!("RPM {:.0}/{:.0}", f.rpm, f.max_rpm));
    draw_text_right(frame, x + w - 10.0, y + h - 20.0, 11.0, AMBER, format!("{}: {top_spd:.0}", s.forza_top_speed));
}

fn draw_tires_and_dynamics_card(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    slot: &ForzaDriverSlot,
    imperial: bool,
    s: &Strings,
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 7.0, 11.0, pal.text_dim, s.forza_tires.to_string());
    let f = &slot.curr;
    let labels = [s.forza_fl, s.forza_fr, s.forza_rl, s.forza_rr];
    let tw = ((w - 28.0) * 0.5).max(32.0);
    let th = ((h - 108.0) * 0.5).max(36.0);
    for i in 0..4 {
        let col_i = (i % 2) as f32;
        let row_i = (i / 2) as f32;
        let tx = x + 10.0 + col_i * (tw + 8.0);
        let ty = y + 26.0 + row_i * (th + 6.0);
        let (r, g, b) = tire_temp_rgb(f.tire_temp_c[i]);
        let tc = Color::from_rgb(r, g, b);
        let rect = Path::rounded_rectangle(Point::new(tx, ty), Size::new(tw, th), 6.0.into());
        frame.fill(&rect, Color::from_rgba(r, g, b, 0.20));
        frame.stroke(&rect, Stroke::default().with_color(tc).with_width(1.2));
        draw_text_left(frame, tx + 6.0, ty + 4.0, 11.0, pal.text_hi, format!("{} {:.0}°C", labels[i], f.tire_temp_c[i]));
        let wear_pct = (f.tire_wear[i] * 100.0).clamp(0.0, 100.0);
        draw_text_left(
            frame,
            tx + 6.0,
            ty + 19.0,
            10.0,
            pal.text_dim,
            format!("{} {:.2} · {} {:.0}%", s.forza_slip, f.tire_slip[i], s.forza_wear, wear_pct),
        );
        let susp_h = (th - 8.0).max(4.0) * f.tire_susp[i].clamp(0.0, 1.0);
        frame.fill_rectangle(Point::new(tx + tw - 8.0, ty + th - 4.0 - susp_h), Size::new(4.0, susp_h), tc);
    }

    let info_y = y + h - 66.0;
    draw_text_left(
        frame,
        x + 10.0,
        info_y,
        11.0,
        CYAN,
        format!(
            "{:.0} HP  |  {:.0} Nm  |  {:.2} bar",
            f.power_hp, f.torque_nm, f.boost_bar
        ),
    );
    let accel_lbl = if imperial { s.forza_accel_0_60 } else { s.forza_accel_0_100 };
    let accel_val = if slot.accel_result_s > 0.01 {
        format!("{:.2}s", slot.accel_result_s)
    } else if slot.accel_phase != 0 {
        s.forza_running.to_string()
    } else {
        s.forza_ready.to_string()
    };
    draw_text_left(
        frame,
        x + 10.0,
        info_y + 18.0,
        10.5,
        pal.text_hi,
        format!("{accel_lbl}: {accel_val}  |  {}: {:.1}°/{:.1}°", s.forza_drift_peak, f.drift_deg.abs(), slot.peak_drift_deg),
    );
    draw_text_left(
        frame,
        x + 10.0,
        info_y + 36.0,
        10.5,
        AMBER,
        format!("{}: {:.2}s / {:.2}s", s.forza_air_time, slot.air_current_s, slot.air_best_s),
    );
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
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 6.0, 11.0, pal.text_dim, s.forza_g_meter.to_string());
    draw_text_right(frame, x + w - 10.0, y + 6.0, 11.0, AMBER, format!("{}: {peak_g:.2}G", s.forza_peak_g));
    let cx = x + w * 0.5;
    let cy = y + h * 0.56;
    let r = (w.min(h) * 0.35).max(18.0);
    for frac in [0.5, 1.0] {
        frame.stroke(
            &Path::circle(Point::new(cx, cy), r * frac),
            Stroke::default().with_color(pal.border_dim).with_width(1.0),
        );
    }
    frame.stroke(&Path::line(Point::new(cx - r, cy), Point::new(cx + r, cy)), Stroke::default().with_color(pal.border_dim).with_width(1.0));
    frame.stroke(&Path::line(Point::new(cx, cy - r), Point::new(cx, cy + r)), Stroke::default().with_color(pal.border_dim).with_width(1.0));

    let max_g = 2.5;
    for (idx, p) in trail.iter().enumerate() {
        let alpha = (idx as f32 + 1.0) / trail.len().max(1) as f32;
        let px = cx + (p.g_lat / max_g).clamp(-1.0, 1.0) * r;
        let py = cy - (p.g_long / max_g).clamp(-1.0, 1.0) * r;
        frame.fill(&Path::circle(Point::new(px, py), 2.2), Color::from_rgba(0.0, 0.85, 0.96, alpha * 0.65));
    }
    let dx = cx + (f.g_lat / max_g).clamp(-1.0, 1.0) * r;
    let dy = cy - (f.g_long / max_g).clamp(-1.0, 1.0) * r;
    frame.fill(&Path::circle(Point::new(dx, dy), 4.8), AMBER);
}

fn draw_pedals_and_steer(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    f: &ForzaTelemetryFrame,
    s: &Strings,
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 5.0, 11.0, pal.text_dim, s.forza_pedals.to_string());

    // Steering bar (-1..+1)
    let steer_y = y + 22.0;
    let steer_w = (w - 20.0).max(20.0);
    frame.fill_rectangle(Point::new(x + 10.0, steer_y), Size::new(steer_w, 6.0), pal.slot_bg);
    let mid_x = x + 10.0 + steer_w * 0.5;
    let sw = (f.steer.clamp(-1.0, 1.0)) * (steer_w * 0.5);
    if sw >= 0.0 {
        frame.fill_rectangle(Point::new(mid_x, steer_y), Size::new(sw, 6.0), CYAN);
    } else {
        frame.fill_rectangle(Point::new(mid_x + sw, steer_y), Size::new(-sw, 6.0), CYAN);
    }

    let bars = [
        (s.forza_throttle, f.throttle, GREEN),
        (s.forza_brake, f.brake, RED_B),
        (s.forza_clutch, f.clutch, AMBER),
        (s.forza_handbrake, f.handbrake, CYAN),
    ];
    let bw = ((w - 38.0) / 4.0).max(12.0);
    let top_bar_y = steer_y + 12.0;
    let bh = (h - 54.0).max(14.0);
    for (i, (lbl, val, col)) in bars.iter().enumerate() {
        let bx = x + 10.0 + i as f32 * (bw + 6.0);
        frame.fill_rectangle(Point::new(bx, top_bar_y), Size::new(bw, bh), pal.slot_bg);
        let fh = bh * val.clamp(0.0, 1.0);
        frame.fill_rectangle(Point::new(bx, top_bar_y + bh - fh), Size::new(bw, fh), *col);
        draw_text_center(frame, bx + bw * 0.5, y + h - 10.0, 9.5, pal.text_dim, (*lbl).to_string());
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
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 6.0, 11.0, pal.text_dim, s.forza_track_map.to_string());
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
        frame.stroke(
            &b.build(),
            Stroke::default()
                .with_color(col)
                .with_width(2.0)
                .with_line_join(LineJoin::Bevel)
                .with_line_cap(LineCap::Round),
        );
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
    st: &ForzaDashboardState,
    s: &Strings,
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 6.0, 11.0, pal.text_dim, s.forza_speed_rpm_chart.to_string());
    if st.trace_spd.len() < 2 {
        return;
    }
    let gx = x + 10.0;
    let gy = y + 26.0;
    let gw = (w - 20.0).max(20.0);
    let gh = (h - 36.0).max(20.0);

    // Subtle horizontal grid guides matching Avalonia (25% / 50% / 75%)
    let grid_col = Color {
        a: 0.35,
        ..pal.border_dim
    };
    let grid_stroke = Stroke::default().with_color(grid_col).with_width(1.0);
    for frac in [0.25_f32, 0.50, 0.75] {
        let ly = gy + gh * frac;
        frame.stroke(&Path::line(Point::new(gx, ly), Point::new(gx + gw, ly)), grid_stroke);
    }

    let max_spd = st
        .speed_scale_max
        .max(if st.use_imperial { 240.0 } else { 380.0 });
    let build_line = |pts: &[(f32, f32)], scale_max: f32| -> Path {
        let mut b = canvas::path::Builder::new();
        for (i, &(xn, val)) in pts.iter().enumerate() {
            let px = gx + gw * xn;
            let py = gy + gh * (1.0 - (val / scale_max).clamp(0.0, 1.0));
            if i == 0 {
                b.move_to(Point::new(px, py));
            } else {
                b.line_to(Point::new(px, py));
            }
        }
        b.build()
    };

    let stroke_smooth = |col: Color, width: f32| {
        Stroke::default()
            .with_color(col)
            .with_width(width)
            .with_line_join(LineJoin::Round)
            .with_line_cap(LineCap::Round)
    };
    frame.stroke(&build_line(&st.trace_thr, 1.0), stroke_smooth(Color::from_rgba(0.14, 0.90, 0.52, 0.58), 1.4));
    frame.stroke(&build_line(&st.trace_rpm, 1.0), stroke_smooth(Color::from_rgba(1.0, 0.72, 0.14, 0.75), 1.6));
    frame.stroke(&build_line(&st.trace_spd, max_spd), stroke_smooth(CYAN, 2.0));
}

fn draw_attitude_horizon(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    f: &ForzaTelemetryFrame,
    s: &Strings,
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 6.0, 11.0, pal.text_dim, s.forza_attitude.to_string());
    let cx = x + w * 0.5;
    let cy = y + h * 0.52;
    let r = (w.min(h) * 0.30).max(18.0);
    frame.stroke(&Path::circle(Point::new(cx, cy), r), Stroke::default().with_color(pal.border_dim).with_width(1.2));
    let roll = f.roll_deg * PI / 180.0;
    let pitch_off = (f.pitch_deg / 30.0).clamp(-1.0, 1.0) * r * 0.6;
    let dx = roll.cos() * r * 0.9;
    let dy = roll.sin() * r * 0.9;
    frame.stroke(
        &Path::line(Point::new(cx - dx, cy + pitch_off - dy), Point::new(cx + dx, cy + pitch_off + dy)),
        Stroke::default().with_color(CYAN).with_width(2.2),
    );
    draw_text_center(
        frame,
        cx,
        y + h - 12.0,
        10.0,
        pal.text_dim,
        format!("{}: {:+.1}° / {:+.1}°", s.forza_pitch_roll, f.pitch_deg, f.roll_deg),
    );
}

fn draw_pro_chassis_lab(
    frame: &mut Frame,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    slot: &ForzaDriverSlot,
    s: &Strings,
    pal: ForzaPalette,
) {
    draw_card(frame, x, y, w, h, pal);
    draw_text_left(frame, x + 10.0, y + 6.0, 11.0, CYAN, s.forza_pro_lab.to_string());
    let f = &slot.curr;
    let rear_slip = (f.tire_slip[2] + f.tire_slip[3]) * 0.5;
    let front_slip = (f.tire_slip[0] + f.tire_slip[1]) * 0.5;
    let oversteer = rear_slip - front_slip;
    let rows = [
        (s.forza_pitch_roll, format!("{:+.1}° / {:+.1}°", f.pitch_deg, f.roll_deg)),
        (s.forza_yaw, format!("{:+.1}°", f.yaw_deg)),
        (s.forza_oversteer, format!("{oversteer:+.2}")),
        (s.forza_vert_g, format!("{:+.2} G", f.g_vert)),
        (s.forza_altitude, format!("{:.1} m", f.pos_y)),
    ];
    let step = ((h - 32.0) / rows.len() as f32).max(16.0);
    for (idx, (lbl, val)) in rows.iter().enumerate() {
        let ry = y + 26.0 + idx as f32 * step;
        draw_text_left(frame, x + 12.0, ry, 11.0, pal.text_dim, (*lbl).to_string());
        draw_text_right(frame, x + w - 12.0, ry, 11.0, pal.text_hi, val.clone());
    }
}

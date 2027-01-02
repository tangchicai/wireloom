use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_MAX_DRIVERS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS,
    ForzaDriverSlot, ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTracePoint,
    ForzaTrackBounds, ForzaTrackPoint, car_class_to_str, drivetrain_to_str, format_lap_time,
};
use wireloom_ui_common::{Locale, RefreshRateMeter, Strings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForzaPanelMode {
    Split = 0,
    Map = 1,
    Chart = 2,
    Pro = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForzaDriverSummary {
    pub driver_id: String,
    pub display_name: String,
    pub car_pi: u32,
    pub is_primary: bool,
    pub is_secondary: bool,
}

pub struct ForzaGtkState {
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
    pub game_profile: String,
    pub udp_ports: Vec<u32>,
    pub driver_count: u32,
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
    tick_active: bool,
    last_badge_text: String,
    last_car_text: String,
    last_badge_at: Instant,
    scratch_slot: ForzaDriverSlot,
}

impl Default for ForzaGtkState {
    fn default() -> Self {
        let now = Instant::now();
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
            game_profile: "auto".into(),
            udp_ports: vec![5300, 5555],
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
            rate: RefreshRateMeter::new(),
            tick_active: false,
            last_badge_text: String::new(),
            last_car_text: String::new(),
            last_badge_at: now - Duration::from_secs(1),
            scratch_slot: ForzaDriverSlot::default(),
        }
    }
}

impl ForzaGtkState {
    pub fn poll_shm(&mut self) -> bool {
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
        if self.hdr.auto_reset_seq != self.last_auto_reset_seq {
            if self.hdr.auto_reset_seq > 0 {
                self.auto_reset_hint_until = Some(Instant::now() + Duration::from_secs(4));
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

    pub fn active_drivers(&mut self) -> Vec<ForzaDriverSummary> {
        let mut out = Vec::new();
        let Some(reader) = self.reader.as_mut() else {
            return out;
        };
        let p_idx = self.hdr.primary_driver_idx as usize;
        let s_idx = self.hdr.secondary_driver_idx as usize;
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
                    car_pi: self.scratch_slot.curr.car_pi as u32,
                    is_primary: idx == p_idx,
                    is_secondary: idx == s_idx,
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

#[derive(Clone)]
struct SpeedCardWidgets {
    root: gtk4::Box,
    driver_lbl: gtk4::Label,
    top_lbl: gtk4::Label,
    speed_lbl: gtk4::Label,
    unit_lbl: gtk4::Label,
    gear_lbl: gtk4::Label,
    rpm_bar: gtk4::ProgressBar,
    rpm_lbl: gtk4::Label,
}

impl SpeedCardWidgets {
    fn new(accent_class: &str) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        root.add_css_class("wl-fz-card");
        root.set_hexpand(true);

        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let driver_lbl = mono_label("—", 12, 0.0);
        driver_lbl.set_hexpand(true);
        driver_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let top_lbl = mono_label("0", 12, 1.0);
        top_lbl.add_css_class("wl-fz-amber");
        top_row.append(&driver_lbl);
        top_row.append(&top_lbl);

        let mid_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        mid_row.set_valign(gtk4::Align::Center);
        mid_row.set_vexpand(true);
        let spd_col = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        spd_col.set_hexpand(true);
        let speed_lbl = mono_label("  0", 4, 0.0);
        speed_lbl.add_css_class("wl-fz-speed");
        let unit_lbl = mono_label("km/h", 6, 0.0);
        unit_lbl.add_css_class("wl-fz-dim");
        spd_col.append(&speed_lbl);
        spd_col.append(&unit_lbl);

        let gear_lbl = mono_label("N", 2, 0.5);
        gear_lbl.add_css_class("wl-fz-gear");
        gear_lbl.add_css_class(accent_class);
        mid_row.append(&spd_col);
        mid_row.append(&gear_lbl);

        let rpm_bar = gtk4::ProgressBar::new();
        rpm_bar.add_css_class("wl-fz-rpm");
        let rpm_lbl = mono_label("RPM     0 /     0", 18, 0.0);
        rpm_lbl.add_css_class("wl-fz-dim");

        root.append(&top_row);
        root.append(&mid_row);
        root.append(&rpm_bar);
        root.append(&rpm_lbl);

        Self {
            root,
            driver_lbl,
            top_lbl,
            speed_lbl,
            unit_lbl,
            gear_lbl,
            rpm_bar,
            rpm_lbl,
        }
    }

    fn update(&self, slot: &ForzaDriverSlot, imperial: bool, s: &Strings, buf: &mut String) {
        let f = &slot.curr;
        let spd = if imperial { f.speed_mph } else { f.speed_kph };
        let top = if imperial {
            slot.top_speed_kph * 0.621_371
        } else {
            slot.top_speed_kph
        };
        let unit = if imperial {
            s.forza_units_imperial
        } else {
            s.forza_units_metric
        };
        let rn = if f.max_rpm > 1.0 {
            (f.rpm / f.max_rpm).clamp(0.0, 1.0) as f64
        } else {
            0.0
        };
        self.driver_lbl.set_text(slot.name_str());
        buf.clear();
        let _ = write!(buf, "{} {top:3.0} {unit}", s.forza_top_speed);
        self.top_lbl.set_text(buf);
        buf.clear();
        let _ = write!(buf, "{spd:3.0}");
        self.speed_lbl.set_text(buf);
        self.unit_lbl.set_text(unit);
        self.gear_lbl.set_text(f.gear_str());
        self.rpm_bar.set_fraction(rn);
        buf.clear();
        let _ = write!(buf, "RPM {:5.0}/{:5.0}", f.rpm, f.max_rpm);
        self.rpm_lbl.set_text(buf);
    }
}

#[derive(Clone)]
struct TireCellWidgets {
    box_el: gtk4::Box,
    temp_lbl: gtk4::Label,
    slip_lbl: gtk4::Label,
    susp_bar: gtk4::ProgressBar,
    last_tier: Rc<Cell<u8>>,
}

#[derive(Clone)]
pub struct ForzaGtkDashboard {
    pub root: gtk4::Box,
    idle_box: gtk4::Box,
    idle_title: gtk4::Label,
    idle_hint: gtk4::Label,
    active_box: gtk4::Box,
    shift_area: gtk4::DrawingArea,
    session_lbl: gtk4::Label,
    alerts_lbl: gtk4::Label,
    pk_bar: gtk4::Box,
    pk_a_lbl: gtk4::Label,
    pk_gap_lbl: gtk4::Label,
    pk_b_lbl: gtk4::Label,
    card_a: SpeedCardWidgets,
    card_b: SpeedCardWidgets,
    tires_card: gtk4::Box,
    tires_hdr: gtk4::Label,
    tire_cells: [TireCellWidgets; 4],
    power_lbl: gtk4::Label,
    lap_lbl: gtk4::Label,
    dyn_card: gtk4::Box,
    g_hdr_lbl: gtk4::Label,
    g_area: gtk4::DrawingArea,
    steer_bar: gtk4::ProgressBar,
    pedal_lbls: [gtk4::Label; 4],
    pedal_bars: [gtk4::ProgressBar; 4],
    dynamics_lbl: gtk4::Label,
    plots_area: gtk4::DrawingArea,
    pro_metrics_lbl: gtk4::Label,
    info_spd: gtk4::Label,
    info_gear: gtk4::Label,
    info_rpm: gtk4::Label,
    info_hp: gtk4::Label,
    info_boost: gtk4::Label,
    info_pedals: gtk4::Label,
    info_peak: gtk4::Label,
    last_locale: Rc<Cell<Option<Locale>>>,
    fmt_buf: Rc<RefCell<String>>,
}

fn mono_label(initial: &str, width_chars: i32, xalign: f32) -> gtk4::Label {
    let l = gtk4::Label::new(Some(initial));
    l.add_css_class("wl-fz-mono");
    l.set_width_chars(width_chars);
    l.set_xalign(xalign);
    l
}

impl ForzaGtkDashboard {
    /// Builds a hybrid GPU-composited GTK4 Homealo-grade FH6 dashboard:
    /// - Numeric cards, gauges, tires, dynamics, pedals & alerts are native GSK GPU widgets.
    /// - Shift LED strip, G-radar, and configurable Split/Map/Chart/Pro plots use Cairo DrawingArea.
    pub fn new(state: Rc<RefCell<ForzaGtkState>>, s0: &Strings) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        root.set_hexpand(true);
        root.set_vexpand(true);

        // Idle placeholder (0% CPU)
        let idle_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        idle_box.add_css_class("wl-fz-card");
        idle_box.set_hexpand(true);
        idle_box.set_vexpand(true);
        idle_box.set_valign(gtk4::Align::Fill);
        let idle_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        idle_inner.set_valign(gtk4::Align::Center);
        idle_inner.set_vexpand(true);
        let idle_title = gtk4::Label::new(Some(s0.forza_waiting_signal));
        idle_title.add_css_class("wl-fz-cyan");
        let idle_hint = gtk4::Label::new(Some(s0.forza_waiting_hint));
        idle_hint.add_css_class("wl-fz-dim");
        idle_hint.set_wrap(true);
        idle_inner.append(&idle_title);
        idle_inner.append(&idle_hint);
        idle_box.append(&idle_inner);
        root.append(&idle_box);

        // Active telemetry container
        let active_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        active_box.set_hexpand(true);
        active_box.set_vexpand(true);
        active_box.set_visible(false);

        // 1. Shift LED strip (14px tall)
        let shift_area = gtk4::DrawingArea::new();
        shift_area.set_hexpand(true);
        shift_area.set_content_height(14);
        {
            let st = state.clone();
            shift_area.set_draw_func(move |_w, cr, width, height| {
                let s = st.borrow();
                let f = &s.primary.curr;
                let rn = if f.max_rpm > 1.0 {
                    (f.rpm / f.max_rpm).clamp(0.0, 1.05)
                } else {
                    0.0
                };
                let active = f.is_race_on();
                let count = 24usize;
                let gap = 3.0;
                let cw = ((width as f64 - gap * (count as f64 - 1.0)) / count as f64).max(2.0);
                let h = height as f64;
                for i in 0..count {
                    let frac = (i as f32 + 0.5) / count as f32;
                    if rn >= frac && active {
                        if frac < 0.65 {
                            cr.set_source_rgb(0.14, 0.90, 0.52);
                        } else if frac < 0.86 {
                            cr.set_source_rgb(1.0, 0.72, 0.14);
                        } else {
                            cr.set_source_rgb(1.0, 0.26, 0.30);
                        }
                    } else {
                        cr.set_source_rgb(0.11, 0.14, 0.20);
                    }
                    cr.rectangle(i as f64 * (cw + gap), 0.0, cw, h);
                    let _ = cr.fill();
                }
            });
        }
        active_box.append(&shift_area);

        // 1b. FH6 Session & Alert Strip
        let session_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let session_lbl = mono_label("", 36, 0.0);
        session_lbl.add_css_class("wl-fz-dim");
        session_lbl.set_hexpand(true);
        session_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let alerts_lbl = mono_label("", 22, 1.0);
        alerts_lbl.add_css_class("wl-fz-amber");
        session_row.append(&session_lbl);
        session_row.append(&alerts_lbl);
        active_box.append(&session_row);

        // 2. Dual-PK header strip
        let pk_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        pk_bar.add_css_class("wl-fz-card");
        pk_bar.set_visible(false);
        let pk_a_lbl = mono_label("A: —", 18, 0.0);
        pk_a_lbl.add_css_class("wl-fz-blue");
        pk_a_lbl.set_hexpand(true);
        let pk_gap_lbl = mono_label("—", 20, 0.5);
        pk_gap_lbl.add_css_class("wl-fz-amber");
        let pk_b_lbl = mono_label("B: —", 18, 1.0);
        pk_b_lbl.add_css_class("wl-fz-red");
        pk_b_lbl.set_hexpand(true);
        pk_bar.append(&pk_a_lbl);
        pk_bar.append(&pk_gap_lbl);
        pk_bar.append(&pk_b_lbl);
        active_box.append(&pk_bar);

        // 3. Middle GPU-composited cards row
        let cards_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        cards_row.set_hexpand(true);

        let card_a = SpeedCardWidgets::new("wl-fz-cyan");
        let card_b = SpeedCardWidgets::new("wl-fz-red");
        card_b.root.set_visible(false);

        // Tires 2x2 card
        let tires_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        tires_card.add_css_class("wl-fz-card");
        tires_card.set_hexpand(true);
        let tires_hdr = gtk4::Label::new(Some(s0.forza_tires));
        tires_hdr.add_css_class("wl-fz-dim");
        tires_hdr.set_halign(gtk4::Align::Start);
        tires_card.append(&tires_hdr);

        let tire_grid = gtk4::Grid::new();
        tire_grid.set_row_spacing(6);
        tire_grid.set_column_spacing(6);
        tire_grid.set_row_homogeneous(true);
        tire_grid.set_column_homogeneous(true);
        let make_tire = |tag: &str| {
            let b = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            b.add_css_class("wl-fz-tire");
            b.add_css_class("wl-fz-tire-opt");
            let t_lbl = mono_label(&format!("{tag}   0°C"), 10, 0.0);
            let s_lbl = mono_label("0.00", 12, 0.0);
            s_lbl.add_css_class("wl-fz-dim");
            let sb = gtk4::ProgressBar::new();
            sb.add_css_class("wl-fz-mini-bar");
            b.append(&t_lbl);
            b.append(&s_lbl);
            b.append(&sb);
            TireCellWidgets {
                box_el: b,
                temp_lbl: t_lbl,
                slip_lbl: s_lbl,
                susp_bar: sb,
                last_tier: Rc::new(Cell::new(1)),
            }
        };
        let t_fl = make_tire(s0.forza_fl);
        let t_fr = make_tire(s0.forza_fr);
        let t_rl = make_tire(s0.forza_rl);
        let t_rr = make_tire(s0.forza_rr);
        tire_grid.attach(&t_fl.box_el, 0, 0, 1, 1);
        tire_grid.attach(&t_fr.box_el, 1, 0, 1, 1);
        tire_grid.attach(&t_rl.box_el, 0, 1, 1, 1);
        tire_grid.attach(&t_rr.box_el, 1, 1, 1, 1);
        tires_card.append(&tire_grid);

        let power_lbl = mono_label("   0 HP |    0 Nm | +0.00 bar", 28, 0.0);
        power_lbl.add_css_class("wl-fz-cyan");
        let lap_lbl = mono_label("", 28, 0.0);
        lap_lbl.add_css_class("wl-fz-amber");
        tires_card.append(&power_lbl);
        tires_card.append(&lap_lbl);

        // Dynamics card: G-radar + Steering bar + 4 localized pedal progress bars + Timing/Drift/Air
        let dyn_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        dyn_card.add_css_class("wl-fz-card");
        dyn_card.set_hexpand(true);
        let g_hdr_lbl = mono_label("G (+0.00/+0.00G)", 22, 0.0);
        g_hdr_lbl.add_css_class("wl-fz-amber");
        dyn_card.append(&g_hdr_lbl);

        let g_area = gtk4::DrawingArea::new();
        g_area.set_content_width(110);
        g_area.set_content_height(78);
        g_area.set_hexpand(true);
        {
            let st = state.clone();
            g_area.set_draw_func(move |_w, cr, width, height| {
                let s = st.borrow();
                let w = width as f64;
                let h = height as f64;
                let cx = w * 0.5;
                let cy = h * 0.5;
                let r = (w.min(h) * 0.44).max(16.0);
                cr.set_antialias(cairo::Antialias::Fast);
                cr.set_line_width(1.0);
                cr.set_source_rgb(0.18, 0.25, 0.36);
                cr.arc(cx, cy, r, 0.0, PI * 2.0);
                let _ = cr.stroke();
                cr.arc(cx, cy, r * 0.5, 0.0, PI * 2.0);
                let _ = cr.stroke();
                cr.move_to(cx - r, cy);
                cr.line_to(cx + r, cy);
                cr.move_to(cx, cy - r);
                cr.line_to(cx, cy + r);
                let _ = cr.stroke();

                let trail = &s.g_trail[..s.g_trail_len];
                if trail.len() >= 2 {
                    cr.set_source_rgba(0.0, 0.85, 0.96, 0.55);
                    cr.set_line_width(1.6);
                    for (i, p) in trail.iter().enumerate() {
                        let px = cx + (p.g_lat / 2.5).clamp(-1.0, 1.0) as f64 * r;
                        let py = cy - (p.g_long / 2.5).clamp(-1.0, 1.0) as f64 * r;
                        if i == 0 {
                            cr.move_to(px, py);
                        } else {
                            cr.line_to(px, py);
                        }
                    }
                    let _ = cr.stroke();
                }
                let f = &s.primary.curr;
                let dx = cx + (f.g_lat / 2.5).clamp(-1.0, 1.0) as f64 * r;
                let dy = cy - (f.g_long / 2.5).clamp(-1.0, 1.0) as f64 * r;
                cr.set_source_rgb(1.0, 0.72, 0.14);
                cr.arc(dx, dy, 4.5, 0.0, PI * 2.0);
                let _ = cr.fill();
            });
        }
        dyn_card.append(&g_area);

        let steer_bar = gtk4::ProgressBar::new();
        steer_bar.add_css_class("wl-fz-mini-bar");
        steer_bar.set_fraction(0.5);
        dyn_card.append(&steer_bar);

        let make_pedal = |tag: &str, css: &str| {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let lbl = mono_label(tag, 4, 0.0);
            lbl.add_css_class("wl-fz-dim");
            let pb = gtk4::ProgressBar::new();
            pb.set_hexpand(true);
            pb.set_valign(gtk4::Align::Center);
            pb.add_css_class("wl-fz-pedal");
            pb.add_css_class(css);
            row.append(&lbl);
            row.append(&pb);
            dyn_card.append(&row);
            (lbl, pb)
        };
        let (lt, pt) = make_pedal(s0.forza_throttle, "wl-fz-pedal-t");
        let (lb, pb) = make_pedal(s0.forza_brake, "wl-fz-pedal-b");
        let (lc, pc) = make_pedal(s0.forza_clutch, "wl-fz-pedal-c");
        let (lh, ph) = make_pedal(s0.forza_handbrake, "wl-fz-pedal-h");

        let dynamics_lbl = mono_label("", 28, 0.0);
        dynamics_lbl.add_css_class("wl-fz-dim");
        dynamics_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        dyn_card.append(&dynamics_lbl);

        cards_row.append(&card_a.root);
        cards_row.append(&card_b.root);
        cards_row.append(&tires_card);
        cards_row.append(&dyn_card);
        active_box.append(&cards_row);

        // 4. Configurable bottom vector plots (Split / Map / Chart / Pro)
        let plots_area = gtk4::DrawingArea::new();
        plots_area.set_hexpand(true);
        plots_area.set_vexpand(true);
        plots_area.set_content_height(145);
        {
            let st = state.clone();
            plots_area.set_draw_func(move |_w, cr, width, height| {
                let s = st.borrow();
                let w = width as f64;
                let h = height as f64;
                if w < 100.0 || h < 50.0 {
                    return;
                }
                cr.set_antialias(cairo::Antialias::Fast);
                let gap = 8.0;
                let dual = s.dual_pk_mode && s.has_secondary;
                match s.panel_mode {
                    ForzaPanelMode::Map => {
                        draw_track_map(cr, &s, dual, 0.0, 0.0, w, h);
                    }
                    ForzaPanelMode::Chart => {
                        draw_trace_chart(cr, &s, 0.0, 0.0, w, h);
                    }
                    ForzaPanelMode::Pro => {
                        draw_attitude_lab(cr, &s, 0.0, 0.0, w, h);
                    }
                    ForzaPanelMode::Split => {
                        let (mw, tw, aw) = if dual {
                            let m = (w - gap) * 0.48;
                            (m, w - m - gap, 0.0)
                        } else {
                            let m = w * 0.36;
                            let t = w * 0.46;
                            (m, t, (w - m - t - gap * 2.0).max(0.0))
                        };
                        draw_track_map(cr, &s, dual, 0.0, 0.0, mw, h);
                        draw_trace_chart(cr, &s, mw + gap, 0.0, tw, h);
                        if aw > 60.0 {
                            draw_attitude_lab(cr, &s, mw + gap + tw + gap, 0.0, aw, h);
                        }
                    }
                }
            });
        }
        active_box.append(&plots_area);

        let pro_metrics_lbl = mono_label("", 48, 0.0);
        pro_metrics_lbl.add_css_class("wl-fz-cyan");
        pro_metrics_lbl.set_visible(false);
        pro_metrics_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        active_box.append(&pro_metrics_lbl);

        // 5. Fixed-width monospace bottom telemetry bar
        let info_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        info_bar.add_css_class("wl-fz-card");
        let info_spd = mono_label("  0 km/h", 9, 0.0);
        info_spd.add_css_class("wl-fz-cyan");
        let info_gear = mono_label("G N", 4, 0.0);
        info_gear.add_css_class("wl-fz-green");
        let info_rpm = mono_label("RPM     0/    0", 16, 0.0);
        let info_hp = mono_label("   0 HP", 8, 0.0);
        let info_boost = mono_label("+0.00 bar", 10, 0.0);
        let info_pedals = mono_label("0% / 0%", 14, 0.0);
        let info_peak = mono_label("0.00G", 13, 0.0);
        info_peak.add_css_class("wl-fz-amber");
        info_bar.append(&info_spd);
        info_bar.append(&info_gear);
        info_bar.append(&info_rpm);
        info_bar.append(&info_hp);
        info_bar.append(&info_boost);
        info_bar.append(&info_pedals);
        info_bar.append(&info_peak);
        active_box.append(&info_bar);

        root.append(&active_box);

        Self {
            root,
            idle_box,
            idle_title,
            idle_hint,
            active_box,
            shift_area,
            session_lbl,
            alerts_lbl,
            pk_bar,
            pk_a_lbl,
            pk_gap_lbl,
            pk_b_lbl,
            card_a,
            card_b,
            tires_card,
            tires_hdr,
            tire_cells: [t_fl, t_fr, t_rl, t_rr],
            power_lbl,
            lap_lbl,
            dyn_card,
            g_hdr_lbl,
            g_area,
            steer_bar,
            pedal_lbls: [lt, lb, lc, lh],
            pedal_bars: [pt, pb, pc, ph],
            dynamics_lbl,
            plots_area,
            pro_metrics_lbl,
            info_spd,
            info_gear,
            info_rpm,
            info_hp,
            info_boost,
            info_pedals,
            info_peak,
            last_locale: Rc::new(Cell::new(None)),
            fmt_buf: Rc::new(RefCell::new(String::with_capacity(128))),
        }
    }

    pub fn refresh(&self, st: &ForzaGtkState, s: &Strings) {
        if self.last_locale.get() != Some(s.locale) {
            self.last_locale.set(Some(s.locale));
            self.idle_title.set_text(s.forza_waiting_signal);
            self.idle_hint.set_text(s.forza_waiting_hint);
            self.tires_hdr.set_text(s.forza_tires);
            self.pedal_lbls[0].set_text(s.forza_throttle);
            self.pedal_lbls[1].set_text(s.forza_brake);
            self.pedal_lbls[2].set_text(s.forza_clutch);
            self.pedal_lbls[3].set_text(s.forza_handbrake);
        }

        if !st.has_primary {
            self.idle_box.set_visible(true);
            self.active_box.set_visible(false);
            return;
        }
        self.idle_box.set_visible(false);
        self.active_box.set_visible(true);

        let dual = st.dual_pk_mode && st.has_secondary;
        self.pk_bar.set_visible(dual);
        self.card_b.root.set_visible(dual);
        self.tires_card.set_visible(!dual);
        self.dyn_card.set_visible(!dual);
        self.pro_metrics_lbl
            .set_visible(st.panel_mode == ForzaPanelMode::Pro);

        let mut buf = self.fmt_buf.borrow_mut();
        self.card_a.update(&st.primary, st.use_imperial, s, &mut buf);
        let unit = if st.use_imperial {
            s.forza_units_imperial
        } else {
            s.forza_units_metric
        };
        let f = &st.primary.curr;
        let spd_a = if st.use_imperial {
            f.speed_mph
        } else {
            f.speed_kph
        };

        // Session bar
        buf.clear();
        let _ = write!(
            buf,
            "{}: #{} | {}: {} | {}: {:.0}% | {}: {:.2} km | {}: {}",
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
        );
        self.session_lbl.set_text(&buf);

        // Alerts
        buf.clear();
        if f.abs_lock() {
            buf.push_str("[ABS] ");
        }
        if f.wheel_spin() {
            buf.push_str("[SPIN] ");
        }
        if f.is_airborne() {
            buf.push_str("[AIR] ");
        }
        if st.primary.impact_active != 0 {
            buf.push_str("[HIT] ");
        }
        if f.on_rumble() {
            buf.push_str("[RUMBLE]");
        }
        self.alerts_lbl.set_text(buf.trim());

        if dual {
            self.card_b.update(&st.secondary, st.use_imperial, s, &mut buf);
            let spd_b = if st.use_imperial {
                st.secondary.curr.speed_mph
            } else {
                st.secondary.curr.speed_kph
            };
            let dx = f.pos_x - st.secondary.curr.pos_x;
            let dy = f.pos_y - st.secondary.curr.pos_y;
            let dz = f.pos_z - st.secondary.curr.pos_z;
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            buf.clear();
            let _ = write!(buf, "A: {} ({spd_a:3.0} {unit})", st.primary.name_str());
            self.pk_a_lbl.set_text(&buf);
            buf.clear();
            let _ = write!(buf, "{}: {dist:5.1}m | Δ{:+.1} {unit}", s.forza_gap, spd_a - spd_b);
            self.pk_gap_lbl.set_text(&buf);
            buf.clear();
            let _ = write!(buf, "B: {} ({spd_b:3.0} {unit})", st.secondary.name_str());
            self.pk_b_lbl.set_text(&buf);
        } else {
            let tags = [s.forza_fl, s.forza_fr, s.forza_rl, s.forza_rr];
            let has_wear = f.has_wear();
            for i in 0..4 {
                let tc = &self.tire_cells[i];
                let temp = f.tire_temp_c[i];
                buf.clear();
                let _ = write!(buf, "{} {:3.0}°C", tags[i], temp);
                tc.temp_lbl.set_text(&buf);
                buf.clear();
                if has_wear {
                    let _ = write!(
                        buf,
                        "{} {:4.2} · {:.0}%",
                        s.forza_slip,
                        f.tire_slip[i],
                        f.tire_wear[i] * 100.0
                    );
                } else {
                    let _ = write!(buf, "{} {:4.2}", s.forza_slip, f.tire_slip[i]);
                }
                tc.slip_lbl.set_text(&buf);
                tc.susp_bar.set_fraction(f.tire_susp[i].clamp(0.0, 1.0) as f64);
                let tier: u8 = if temp < 60.0 {
                    0
                } else if temp < 85.0 {
                    1
                } else if temp < 105.0 {
                    2
                } else {
                    3
                };
                if tc.last_tier.get() != tier {
                    tc.last_tier.set(tier);
                    tc.box_el.remove_css_class("wl-fz-tire-cold");
                    tc.box_el.remove_css_class("wl-fz-tire-opt");
                    tc.box_el.remove_css_class("wl-fz-tire-warm");
                    tc.box_el.remove_css_class("wl-fz-tire-hot");
                    tc.box_el.add_css_class(match tier {
                        0 => "wl-fz-tire-cold",
                        1 => "wl-fz-tire-opt",
                        2 => "wl-fz-tire-warm",
                        _ => "wl-fz-tire-hot",
                    });
                }
            }
            buf.clear();
            let _ = write!(
                buf,
                "{:4.0} HP | {:4.0} Nm | {:+.2} bar",
                f.power_hp, f.torque_nm, f.boost_bar
            );
            self.power_lbl.set_text(&buf);
            buf.clear();
            let _ = write!(
                buf,
                "{}: {:3.0}% | {}: {}",
                s.forza_fuel,
                f.fuel * 100.0,
                s.forza_best_lap,
                format_lap_time(f.best_lap_s)
            );
            self.lap_lbl.set_text(&buf);
            buf.clear();
            let _ = write!(buf, "G ({:+.2} / {:+.2}G)", f.g_lat, f.g_long);
            self.g_hdr_lbl.set_text(&buf);
            self.steer_bar
                .set_fraction(((f.steer + 1.0) * 0.5).clamp(0.0, 1.0) as f64);
            let pedals = [f.throttle, f.brake, f.clutch, f.handbrake];
            for i in 0..4 {
                self.pedal_bars[i].set_fraction(pedals[i].clamp(0.0, 1.0) as f64);
            }
            let accel_lbl = if st.use_imperial {
                s.forza_accel_0_60
            } else {
                s.forza_accel_0_100
            };
            buf.clear();
            if st.primary.accel_result_s > 0.05 {
                let _ = write!(
                    buf,
                    "{accel_lbl}: {:.2}s | {}: {:.0}°/{:.0}° | {}: {:.1}s",
                    st.primary.accel_result_s,
                    s.forza_drift_peak,
                    f.drift_deg.abs(),
                    st.primary.peak_drift_deg,
                    s.forza_air_time,
                    st.primary.air_best_s,
                );
            } else {
                let phase = if st.primary.accel_phase == 1 {
                    s.forza_running
                } else {
                    s.forza_ready
                };
                let _ = write!(
                    buf,
                    "{accel_lbl}: {phase} | {}: {:.0}°/{:.0}° | {}: {:.1}s",
                    s.forza_drift_peak,
                    f.drift_deg.abs(),
                    st.primary.peak_drift_deg,
                    s.forza_air_time,
                    st.primary.air_best_s,
                );
            }
            self.dynamics_lbl.set_text(&buf);
            self.g_area.queue_draw();
        }

        if st.panel_mode == ForzaPanelMode::Pro {
            buf.clear();
            let _ = write!(
                buf,
                "{}: {:+.1}°/{:+.1}° | {}: {:.0}° | {}: {:+.2} | {}: {:+.2}G | {}: {:.1}m",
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
            );
            self.pro_metrics_lbl.set_text(&buf);
        }

        buf.clear();
        let _ = write!(buf, "{spd_a:3.0} {unit}");
        self.info_spd.set_text(&buf);
        buf.clear();
        let _ = write!(buf, "G {:>2}", f.gear_str());
        self.info_gear.set_text(&buf);
        buf.clear();
        let _ = write!(buf, "RPM {:5.0}/{:5.0}", f.rpm, f.max_rpm);
        self.info_rpm.set_text(&buf);
        buf.clear();
        let _ = write!(buf, "{:4.0} HP", f.power_hp);
        self.info_hp.set_text(&buf);
        buf.clear();
        let _ = write!(buf, "{:+.2} bar", f.boost_bar);
        self.info_boost.set_text(&buf);
        buf.clear();
        let _ = write!(
            buf,
            "{} {:3.0}% {} {:3.0}%",
            s.forza_throttle,
            f.throttle * 100.0,
            s.forza_brake,
            f.brake * 100.0
        );
        self.info_pedals.set_text(&buf);
        buf.clear();
        let _ = write!(buf, "{} {:.2}G", s.forza_peak_g, st.primary.peak_g);
        self.info_peak.set_text(&buf);

        self.shift_area.queue_draw();
        self.plots_area.queue_draw();
    }

    /// Native Wayland `GdkFrameClock` tick callback (follows 60..360Hz/VRR automatically).
    /// Stops cleanly (`ControlFlow::Break`) the instant streaming stops or widget is hidden -> 0.0% idle CPU.
    pub fn ensure_tick_running(
        &self,
        state: &Rc<RefCell<ForzaGtkState>>,
        badge_lbl: &gtk4::Label,
        car_lbl: &gtk4::Label,
        strings_fn: impl Fn() -> &'static Strings + 'static,
    ) {
        if state.borrow().tick_active {
            return;
        }
        state.borrow_mut().tick_active = true;
        let st = state.clone();
        let dash = self.clone();
        let badge = badge_lbl.clone();
        let car = car_lbl.clone();
        self.root.add_tick_callback(move |w, _clock| {
            let mut s_guard = st.borrow_mut();
            if !s_guard.streaming || !w.is_visible() || !w.is_mapped() {
                s_guard.tick_active = false;
                s_guard.rate.reset();
                let tr = strings_fn();
                let idle_txt = format!("○ {}", tr.forza_idle);
                if s_guard.last_badge_text != idle_txt {
                    s_guard.last_badge_text = idle_txt.clone();
                    badge.set_label(&idle_txt);
                }
                dash.refresh(&s_guard, tr);
                return glib::ControlFlow::Break;
            }

            let drew = s_guard.poll_shm();
            let now = Instant::now();
            let tr = strings_fn();
            let hint_active = s_guard
                .auto_reset_hint_until
                .map(|until| now < until)
                .unwrap_or(false);
            if !hint_active && s_guard.auto_reset_hint_until.is_some() {
                s_guard.auto_reset_hint_until = None;
            }
            if now.duration_since(s_guard.last_badge_at) >= Duration::from_millis(400) || hint_active {
                s_guard.last_badge_at = now;
                let new_badge = if hint_active {
                    format!(
                        "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz · {}",
                        tr.forza_live,
                        s_guard.rate.vsync_hz,
                        s_guard.rate.draw_hz,
                        s_guard.hdr.udp_hz(),
                        tr.forza_auto_reset_triggered
                    )
                } else {
                    format!(
                        "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz",
                        tr.forza_live,
                        s_guard.rate.vsync_hz,
                        s_guard.rate.draw_hz,
                        s_guard.hdr.udp_hz()
                    )
                };
                if s_guard.last_badge_text != new_badge {
                    s_guard.last_badge_text = new_badge.clone();
                    badge.set_label(&new_badge);
                }
                let new_car = s_guard.car_badge();
                if s_guard.last_car_text != new_car {
                    s_guard.last_car_text = new_car.clone();
                    car.set_label(&new_car);
                }
            }
            if drew {
                dash.refresh(&s_guard, tr);
            }
            glib::ControlFlow::Continue
        });
    }
}

fn draw_plot_box(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    cr.set_source_rgb(0.063, 0.086, 0.133);
    cr.rectangle(x, y, w.max(1.0), h.max(1.0));
    let _ = cr.fill_preserve();
    cr.set_source_rgb(0.14, 0.20, 0.29);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

fn draw_track_map(cr: &cairo::Context, s: &ForzaGtkState, dual: bool, x: f64, y: f64, w: f64, h: f64) {
    draw_plot_box(cr, x, y, w, h);
    let b = if dual {
        s.bounds_a.merge(&s.bounds_b)
    } else {
        s.bounds_a
    };
    if b.valid && s.track_a_len >= 2 {
        let sx = (b.max_x - b.min_x).max(10.0) as f64;
        let sz = (b.max_z - b.min_z).max(10.0) as f64;
        let scale = ((w - 24.0) / sx).min((h - 20.0) / sz);
        let midx = (b.min_x + b.max_x) * 0.5;
        let midz = (b.min_z + b.max_z) * 0.5;
        let mx = |px: f32| x + w * 0.5 + (px - midx) as f64 * scale;
        let mz = |pz: f32| y + h * 0.5 + (pz - midz) as f64 * scale;

        cr.set_line_width(2.0);
        if dual {
            cr.set_source_rgb(0.22, 0.62, 1.0);
        } else {
            cr.set_source_rgb(0.0, 0.85, 0.96);
        }
        for (i, p) in s.track_a[..s.track_a_len].iter().enumerate() {
            if i == 0 {
                cr.move_to(mx(p.x), mz(p.z));
            } else {
                cr.line_to(mx(p.x), mz(p.z));
            }
        }
        let _ = cr.stroke();
        cr.set_source_rgb(0.14, 0.90, 0.52);
        cr.arc(
            mx(s.primary.curr.pos_x),
            mz(s.primary.curr.pos_z),
            4.2,
            0.0,
            PI * 2.0,
        );
        let _ = cr.fill();

        if dual && s.track_b_len >= 2 {
            cr.set_source_rgb(1.0, 0.30, 0.36);
            for (i, p) in s.track_b[..s.track_b_len].iter().enumerate() {
                if i == 0 {
                    cr.move_to(mx(p.x), mz(p.z));
                } else {
                    cr.line_to(mx(p.x), mz(p.z));
                }
            }
            let _ = cr.stroke();
            cr.arc(
                mx(s.secondary.curr.pos_x),
                mz(s.secondary.curr.pos_z),
                4.2,
                0.0,
                PI * 2.0,
            );
            let _ = cr.fill();
        }
    }
}

fn draw_trace_chart(cr: &cairo::Context, s: &ForzaGtkState, x: f64, y: f64, w: f64, h: f64) {
    draw_plot_box(cr, x, y, w, h);
    let trace = &s.trace[..s.trace_len];
    if trace.len() >= 2 {
        let gx = x + 8.0;
        let gy = y + 8.0;
        let gw = (w - 16.0).max(10.0);
        let gh = (h - 16.0).max(10.0);
        let denom = (trace.len() - 1) as f64;
        let peak_spd = trace
            .iter()
            .map(|p| if s.use_imperial { p.speed_kph * 0.621_371 } else { p.speed_kph })
            .fold(if s.use_imperial { 200.0_f32 } else { 320.0_f32 }, f32::max);

        // Throttle trace (green)
        cr.set_line_width(1.2);
        cr.set_source_rgba(0.14, 0.90, 0.52, 0.50);
        for (i, p) in trace.iter().enumerate() {
            let px = gx + gw * (i as f64 / denom);
            let py = gy + gh * (1.0 - p.throttle.clamp(0.0, 1.0) as f64);
            if i == 0 {
                cr.move_to(px, py);
            } else {
                cr.line_to(px, py);
            }
        }
        let _ = cr.stroke();

        // RPM trace (amber)
        cr.set_line_width(1.5);
        cr.set_source_rgba(1.0, 0.72, 0.14, 0.75);
        for (i, p) in trace.iter().enumerate() {
            let px = gx + gw * (i as f64 / denom);
            let py = gy + gh * (1.0 - p.rpm_norm.clamp(0.0, 1.0) as f64);
            if i == 0 {
                cr.move_to(px, py);
            } else {
                cr.line_to(px, py);
            }
        }
        let _ = cr.stroke();

        // Speed trace (cyan)
        cr.set_line_width(2.0);
        cr.set_source_rgb(0.0, 0.85, 0.96);
        for (i, p) in trace.iter().enumerate() {
            let px = gx + gw * (i as f64 / denom);
            let sv = if s.use_imperial {
                p.speed_kph * 0.621_371
            } else {
                p.speed_kph
            };
            let py = gy + gh * (1.0 - (sv / peak_spd.max(60.0)).clamp(0.0, 1.0) as f64);
            if i == 0 {
                cr.move_to(px, py);
            } else {
                cr.line_to(px, py);
            }
        }
        let _ = cr.stroke();
    }
}

fn draw_attitude_lab(cr: &cairo::Context, s: &ForzaGtkState, x: f64, y: f64, w: f64, h: f64) {
    draw_plot_box(cr, x, y, w, h);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let r = (w.min(h) * 0.38).max(16.0);
    cr.set_line_width(1.1);
    cr.set_source_rgb(0.18, 0.25, 0.36);
    cr.arc(cx, cy, r, 0.0, PI * 2.0);
    let _ = cr.stroke();
    cr.move_to(cx - r, cy);
    cr.line_to(cx + r, cy);
    let _ = cr.stroke();

    let f = &s.primary.curr;
    let roll = f.roll_deg as f64 * PI / 180.0;
    let po = (f.pitch_deg / 30.0).clamp(-1.0, 1.0) as f64 * r * 0.6;
    cr.set_line_width(2.4);
    cr.set_source_rgb(0.0, 0.85, 0.96);
    cr.move_to(cx - roll.cos() * r * 0.88, cy + po - roll.sin() * r * 0.88);
    cr.line_to(cx + roll.cos() * r * 0.88, cy + po + roll.sin() * r * 0.88);
    let _ = cr.stroke();

    // Yaw heading indicator
    let yaw = f.yaw_deg as f64 * PI / 180.0;
    cr.set_source_rgb(1.0, 0.72, 0.14);
    cr.arc(cx + yaw.sin() * r * 0.85, cy - yaw.cos() * r * 0.85, 3.5, 0.0, PI * 2.0);
    let _ = cr.fill();
}

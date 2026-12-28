use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot,
    ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTracePoint, ForzaTrackBounds,
    ForzaTrackPoint, car_class_to_str, format_lap_time,
};
use wireloom_ui_common::{RefreshRateMeter, Strings};

pub struct ForzaGtkState {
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
    #[allow(dead_code)]
    pub game_profile: String,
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
            use_imperial: false,
            recording: false,
            game_profile: "auto".into(),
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
        let top_lbl = mono_label("Top   0", 12, 1.0);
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

    fn update(&self, slot: &ForzaDriverSlot, imperial: bool) {
        let f = &slot.curr;
        let spd = if imperial { f.speed_mph } else { f.speed_kph };
        let top = if imperial {
            slot.top_speed_kph * 0.621_371
        } else {
            slot.top_speed_kph
        };
        let unit = if imperial { "mph" } else { "km/h" };
        let rn = if f.max_rpm > 1.0 {
            (f.rpm / f.max_rpm).clamp(0.0, 1.0) as f64
        } else {
            0.0
        };
        self.driver_lbl.set_text(slot.name_str());
        self.top_lbl.set_text(&format!("Top {top:3.0} {unit}"));
        self.speed_lbl.set_text(&format!("{spd:3.0}"));
        self.unit_lbl.set_text(unit);
        self.gear_lbl.set_text(f.gear_str());
        self.rpm_bar.set_fraction(rn);
        self.rpm_lbl
            .set_text(&format!("RPM {:5.0}/{:5.0}", f.rpm, f.max_rpm));
    }
}

#[derive(Clone)]
struct TireCellWidgets {
    box_el: gtk4::Box,
    temp_lbl: gtk4::Label,
    slip_lbl: gtk4::Label,
    susp_bar: gtk4::ProgressBar,
    last_tier: Rc<std::cell::Cell<u8>>,
}

#[derive(Clone)]
pub struct ForzaGtkDashboard {
    pub root: gtk4::Box,
    idle_box: gtk4::Box,
    idle_title: gtk4::Label,
    idle_hint: gtk4::Label,
    active_box: gtk4::Box,
    shift_area: gtk4::DrawingArea,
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
    pedal_bars: [gtk4::ProgressBar; 4],
    plots_area: gtk4::DrawingArea,
    info_spd: gtk4::Label,
    info_gear: gtk4::Label,
    info_rpm: gtk4::Label,
    info_hp: gtk4::Label,
    info_boost: gtk4::Label,
    info_pedals: gtk4::Label,
    info_peak: gtk4::Label,
}

fn mono_label(initial: &str, width_chars: i32, xalign: f32) -> gtk4::Label {
    let l = gtk4::Label::new(Some(initial));
    l.add_css_class("wl-fz-mono");
    l.set_width_chars(width_chars);
    l.set_xalign(xalign);
    l
}

impl ForzaGtkDashboard {
    /// Builds a hybrid GPU-composited GTK4 Forza dashboard:
    /// - All numeric cards, gauges, tires, pedals, and info cells are native GSK GPU widgets (zero CPU text rasterization!).
    /// - Only the compact Shift LED strip, G-radar, and Track/Trace vector plots use Cairo DrawingArea (<25% pixel area, zero stride jitter).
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

        // 1. Shift LED strip (14px tall -> negligible pixels)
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

        // 2. Dual-PK header strip (hidden in single-car mode)
        let pk_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        pk_bar.add_css_class("wl-fz-card");
        pk_bar.set_visible(false);
        let pk_a_lbl = mono_label("A: —", 18, 0.0);
        pk_a_lbl.add_css_class("wl-fz-blue");
        pk_a_lbl.set_hexpand(true);
        let pk_gap_lbl = mono_label("Gap 0.0m | Δ+0.0", 20, 0.5);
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
            let t_lbl = mono_label(&format!("{tag}   0°C"), 9, 0.0);
            let s_lbl = mono_label("Slip 0.00", 9, 0.0);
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
                last_tier: Rc::new(std::cell::Cell::new(1)),
            }
        };
        let t_fl = make_tire("FL");
        let t_fr = make_tire("FR");
        let t_rl = make_tire("RL");
        let t_rr = make_tire("RR");
        tire_grid.attach(&t_fl.box_el, 0, 0, 1, 1);
        tire_grid.attach(&t_fr.box_el, 1, 0, 1, 1);
        tire_grid.attach(&t_rl.box_el, 0, 1, 1, 1);
        tire_grid.attach(&t_rr.box_el, 1, 1, 1, 1);
        tires_card.append(&tire_grid);

        let power_lbl = mono_label("   0 HP |    0 Nm | +0.00 bar", 28, 0.0);
        power_lbl.add_css_class("wl-fz-cyan");
        let lap_lbl = mono_label("Fuel 100% | Best --:--.---", 26, 0.0);
        lap_lbl.add_css_class("wl-fz-amber");
        tires_card.append(&power_lbl);
        tires_card.append(&lap_lbl);

        // Dynamics card: small G-radar + 4 native pedal progress bars
        let dyn_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        dyn_card.add_css_class("wl-fz-card");
        dyn_card.set_hexpand(true);
        let g_hdr_lbl = mono_label("G-Force (+0.00/+0.00G)", 22, 0.0);
        g_hdr_lbl.add_css_class("wl-fz-amber");
        dyn_card.append(&g_hdr_lbl);

        let g_area = gtk4::DrawingArea::new();
        g_area.set_content_width(110);
        g_area.set_content_height(88);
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

                // Single batched polyline for G-trail (zero per-dot arc+fill CPU storm!)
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

        let make_pedal = |tag: &str, css: &str| {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let lbl = mono_label(tag, 2, 0.0);
            lbl.add_css_class("wl-fz-dim");
            let pb = gtk4::ProgressBar::new();
            pb.set_hexpand(true);
            pb.set_valign(gtk4::Align::Center);
            pb.add_css_class("wl-fz-pedal");
            pb.add_css_class(css);
            row.append(&lbl);
            row.append(&pb);
            dyn_card.append(&row);
            pb
        };
        let p_t = make_pedal("T", "wl-fz-pedal-t");
        let p_b = make_pedal("B", "wl-fz-pedal-b");
        let p_c = make_pedal("C", "wl-fz-pedal-c");
        let p_h = make_pedal("H", "wl-fz-pedal-h");

        cards_row.append(&card_a.root);
        cards_row.append(&card_b.root);
        cards_row.append(&tires_card);
        cards_row.append(&dyn_card);
        active_box.append(&cards_row);

        // 4. Compact bottom vector plots (Track Map + Speed/RPM Trace + Attitude)
        // Full-resolution points (NO `step_by` stride-skipping -> zero curve jitter!)
        let plots_area = gtk4::DrawingArea::new();
        plots_area.set_hexpand(true);
        plots_area.set_vexpand(true);
        plots_area.set_content_height(150);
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
                let (mw, tw, aw) = if dual {
                    let m = (w - gap) * 0.48;
                    (m, w - m - gap, 0.0)
                } else {
                    let m = w * 0.36;
                    let t = w * 0.46;
                    (m, t, (w - m - t - gap * 2.0).max(0.0))
                };

                // Track Map
                draw_plot_box(cr, 0.0, 0.0, mw, h);
                let b = if dual {
                    s.bounds_a.merge(&s.bounds_b)
                } else {
                    s.bounds_a
                };
                if b.valid && s.track_a_len >= 2 {
                    let sx = (b.max_x - b.min_x).max(10.0) as f64;
                    let sz = (b.max_z - b.min_z).max(10.0) as f64;
                    let scale = ((mw - 24.0) / sx).min((h - 20.0) / sz);
                    let midx = (b.min_x + b.max_x) * 0.5;
                    let midz = (b.min_z + b.max_z) * 0.5;
                    let mx = |px: f32| mw * 0.5 + (px - midx) as f64 * scale;
                    let mz = |pz: f32| h * 0.5 + (pz - midz) as f64 * scale;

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

                // Speed/RPM Trace (all samples rendered directly — zero stride jitter)
                let tx = mw + gap;
                draw_plot_box(cr, tx, 0.0, tw, h);
                let trace = &s.trace[..s.trace_len];
                if trace.len() >= 2 {
                    let gx = tx + 8.0;
                    let gy = 8.0;
                    let gw = (tw - 16.0).max(10.0);
                    let gh = (h - 16.0).max(10.0);
                    let denom = (trace.len() - 1) as f64;
                    let max_spd = if s.use_imperial { 240.0 } else { 380.0 };

                    cr.set_line_width(1.5);
                    cr.set_source_rgba(1.0, 0.72, 0.14, 0.72);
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

                    cr.set_line_width(2.0);
                    cr.set_source_rgb(0.0, 0.85, 0.96);
                    for (i, p) in trace.iter().enumerate() {
                        let px = gx + gw * (i as f64 / denom);
                        let sv = if s.use_imperial {
                            p.speed_kph * 0.621_371
                        } else {
                            p.speed_kph
                        };
                        let py = gy + gh * (1.0 - (sv / max_spd).clamp(0.0, 1.0) as f64);
                        if i == 0 {
                            cr.move_to(px, py);
                        } else {
                            cr.line_to(px, py);
                        }
                    }
                    let _ = cr.stroke();
                }

                // Attitude Horizon (single mode)
                if aw > 60.0 {
                    let ax = tx + tw + gap;
                    draw_plot_box(cr, ax, 0.0, aw, h);
                    let cx = ax + aw * 0.5;
                    let cy = h * 0.5;
                    let r = (aw.min(h) * 0.36).max(16.0);
                    cr.set_line_width(1.1);
                    cr.set_source_rgb(0.18, 0.25, 0.36);
                    cr.arc(cx, cy, r, 0.0, PI * 2.0);
                    let _ = cr.stroke();
                    let f = &s.primary.curr;
                    let roll = f.roll_deg as f64 * PI / 180.0;
                    let po = (f.pitch_deg / 30.0).clamp(-1.0, 1.0) as f64 * r * 0.6;
                    cr.set_line_width(2.2);
                    cr.set_source_rgb(0.0, 0.85, 0.96);
                    cr.move_to(cx - roll.cos() * r * 0.88, cy + po - roll.sin() * r * 0.88);
                    cr.line_to(cx + roll.cos() * r * 0.88, cy + po + roll.sin() * r * 0.88);
                    let _ = cr.stroke();
                }
            });
        }
        active_box.append(&plots_area);

        // 5. Fixed-width monospace bottom telemetry bar (zero text jitter)
        let info_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        info_bar.add_css_class("wl-fz-card");
        let info_spd = mono_label("  0 km/h", 9, 0.0);
        info_spd.add_css_class("wl-fz-cyan");
        let info_gear = mono_label("G N", 4, 0.0);
        info_gear.add_css_class("wl-fz-green");
        let info_rpm = mono_label("RPM     0/    0", 16, 0.0);
        let info_hp = mono_label("   0 HP", 8, 0.0);
        let info_boost = mono_label("+0.00 bar", 10, 0.0);
        let info_pedals = mono_label("T  0% B  0%", 12, 0.0);
        let info_peak = mono_label("Peak 0.00G", 11, 0.0);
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
            pedal_bars: [p_t, p_b, p_c, p_h],
            plots_area,
            info_spd,
            info_gear,
            info_rpm,
            info_hp,
            info_boost,
            info_pedals,
            info_peak,
        }
    }

    pub fn refresh(&self, st: &ForzaGtkState, s: &Strings) {
        self.idle_title.set_text(s.forza_waiting_signal);
        self.idle_hint.set_text(s.forza_waiting_hint);
        self.tires_hdr.set_text(s.forza_tires);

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

        self.card_a.update(&st.primary, st.use_imperial);
        let unit = if st.use_imperial { "mph" } else { "km/h" };
        let f = &st.primary.curr;
        let spd_a = if st.use_imperial {
            f.speed_mph
        } else {
            f.speed_kph
        };

        if dual {
            self.card_b.update(&st.secondary, st.use_imperial);
            let spd_b = if st.use_imperial {
                st.secondary.curr.speed_mph
            } else {
                st.secondary.curr.speed_kph
            };
            let dx = f.pos_x - st.secondary.curr.pos_x;
            let dz = f.pos_z - st.secondary.curr.pos_z;
            let dist = (dx * dx + dz * dz).sqrt();
            self.pk_a_lbl
                .set_text(&format!("A: {} ({spd_a:3.0} {unit})", st.primary.name_str()));
            self.pk_gap_lbl
                .set_text(&format!("{}: {dist:5.1}m | Δ{:+.1}", s.forza_gap, spd_a - spd_b));
            self.pk_b_lbl
                .set_text(&format!("B: {} ({spd_b:3.0} {unit})", st.secondary.name_str()));
        } else {
            const TAGS: [&str; 4] = ["FL", "FR", "RL", "RR"];
            for i in 0..4 {
                let tc = &self.tire_cells[i];
                let temp = f.tire_temp_c[i];
                tc.temp_lbl.set_text(&format!("{} {:3.0}°C", TAGS[i], temp));
                tc.slip_lbl.set_text(&format!("Slip {:4.2}", f.tire_slip[i]));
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
            self.power_lbl.set_text(&format!(
                "{:4.0} HP | {:4.0} Nm | {:+.2} bar",
                f.power_hp, f.torque_nm, f.boost_bar
            ));
            self.lap_lbl.set_text(&format!(
                "Fuel {:3.0}% | Best {}",
                f.fuel * 100.0,
                format_lap_time(f.best_lap_s)
            ));
            self.g_hdr_lbl
                .set_text(&format!("G ({:+.2} / {:+.2}G)", f.g_lat, f.g_long));
            let pedals = [f.throttle, f.brake, f.clutch, f.handbrake];
            for i in 0..4 {
                self.pedal_bars[i].set_fraction(pedals[i].clamp(0.0, 1.0) as f64);
            }
            self.g_area.queue_draw();
        }

        self.info_spd.set_text(&format!("{spd_a:3.0} {unit}"));
        self.info_gear.set_text(&format!("G {:>2}", f.gear_str()));
        self.info_rpm
            .set_text(&format!("RPM {:5.0}/{:5.0}", f.rpm, f.max_rpm));
        self.info_hp.set_text(&format!("{:4.0} HP", f.power_hp));
        self.info_boost.set_text(&format!("{:+.2} bar", f.boost_bar));
        self.info_pedals.set_text(&format!(
            "T {:3.0}% B {:3.0}%",
            f.throttle * 100.0,
            f.brake * 100.0
        ));
        self.info_peak
            .set_text(&format!("Peak {:.2}G", st.primary.peak_g));

        self.shift_area.queue_draw();
        self.plots_area.queue_draw();
    }

    /// Starts the native Wayland `GdkFrameClock` tick callback (follows 60..360Hz/VRR automatically, NO 60fps cap!).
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
            if now.duration_since(s_guard.last_badge_at) >= Duration::from_millis(400) {
                s_guard.last_badge_at = now;
                let new_badge = format!(
                    "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz",
                    tr.forza_live,
                    s_guard.rate.vsync_hz,
                    s_guard.rate.draw_hz,
                    s_guard.hdr.udp_hz()
                );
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

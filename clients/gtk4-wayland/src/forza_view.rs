use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use wireloom_ui_common::forza_shm::{
    DetectedGame, FORZA_G_TRAIL_POINTS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot,
    ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaTelemetryFrame, ForzaTracePoint,
    ForzaTrackBounds, ForzaTrackPoint, car_class_to_str, format_lap_time, tire_temp_rgb,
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
    last_draw_at: Instant,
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
            last_draw_at: now - Duration::from_secs(1),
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

/// Starts the native Wayland `GdkFrameClock` tick callback (follows 60..360Hz/VRR automatically).
/// Stops cleanly (`ControlFlow::Break`) the instant streaming stops or widget is hidden -> 0.0% idle CPU.
pub fn ensure_tick_running(
    area: &gtk4::DrawingArea,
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
    let badge = badge_lbl.clone();
    let car = car_lbl.clone();
    area.add_tick_callback(move |w, _clock| {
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
            w.queue_draw();
            return glib::ControlFlow::Break;
        }
        let now = Instant::now();
        // Software Cairo on GTK DrawingArea: pace SHM poll + Cairo redraw cleanly (~60 Hz cap)
        // and only touch GtkLabel text when it actually changes (>= 400 ms) so GTK never relayouts
        // the entire window tree 120-240 times/sec!
        let due_draw = now.duration_since(s_guard.last_draw_at) >= Duration::from_millis(16);
        let drew = if due_draw { s_guard.poll_shm() } else { false };
        if drew {
            s_guard.last_draw_at = now;
        }
        if now.duration_since(s_guard.last_badge_at) >= Duration::from_millis(400) {
            s_guard.last_badge_at = now;
            let tr = strings_fn();
            let new_badge = format!(
                "● {} | Draw {:.0} | UDP {:.0} Hz",
                tr.forza_live,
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
        drop(s_guard);
        if drew {
            w.queue_draw();
        }
        glib::ControlFlow::Continue
    });
}

pub fn attach_draw_func(
    area: &gtk4::DrawingArea,
    state: Rc<RefCell<ForzaGtkState>>,
    strings_fn: Rc<dyn Fn() -> &'static Strings>,
) {
    area.set_draw_func(move |_w, cr, width, height| {
        cr.set_antialias(cairo::Antialias::Fast);
        let w = width as f64;
        let h = height as f64;
        let st = state.borrow();
        let s = strings_fn();

        // Dark carbon backdrop
        cr.set_source_rgb(0.035, 0.047, 0.075);
        let _ = cr.paint();

        if !st.has_primary {
            draw_card(cr, 16.0, 16.0, w - 32.0, h - 32.0);
            cr.set_source_rgb(0.0, 0.85, 0.96);
            cr.set_font_size(18.0);
            cr.move_to(w * 0.5 - 150.0, h * 0.5 - 10.0);
            let _ = cr.show_text(s.forza_waiting_signal);
            cr.set_source_rgb(0.56, 0.66, 0.78);
            cr.set_font_size(12.0);
            cr.move_to(w * 0.5 - 240.0, h * 0.5 + 18.0);
            let _ = cr.show_text(s.forza_waiting_hint);
            return;
        }

        let pad = 10.0;
        let shift_h = 18.0;
        draw_shift_bar(cr, pad, pad, w - pad * 2.0, shift_h, &st.primary.curr);
        let top_y = pad + shift_h + 10.0;
        let body_h = (h - top_y - pad).max(160.0);

        if st.dual_pk_mode && st.has_secondary {
            draw_dual_pk(cr, pad, top_y, w - pad * 2.0, body_h, &st, s);
        } else {
            draw_single(cr, pad, top_y, w - pad * 2.0, body_h, &st, s);
        }
    });
}

fn draw_card(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    cr.set_source_rgb(0.063, 0.086, 0.133);
    cr.rectangle(x, y, w.max(1.0), h.max(1.0));
    let _ = cr.fill_preserve();
    cr.set_source_rgb(0.14, 0.20, 0.29);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

fn draw_shift_bar(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, f: &ForzaTelemetryFrame) {
    let rpm_norm = if f.max_rpm > 1.0 { (f.rpm / f.max_rpm).clamp(0.0, 1.05) } else { 0.0 };
    let count = 24usize;
    let gap = 4.0;
    let cw = ((w - gap * (count as f64 - 1.0)) / count as f64).max(2.0);
    for i in 0..count {
        let frac = (i as f32 + 0.5) / count as f32;
        if rpm_norm >= frac && f.is_race_on() {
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
        cr.rectangle(x + i as f64 * (cw + gap), y, cw, h);
        let _ = cr.fill();
    }
}

fn draw_single(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, st: &ForzaGtkState, s: &Strings) {
    let gap = 10.0;
    let row1_h = (h * 0.58).max(160.0);
    let row2_h = (h - row1_h - gap).max(90.0);
    let row2_y = y + row1_h + gap;
    let c1w = w * 0.34;
    let c2w = w * 0.33;
    let c3w = w - c1w - c2w - gap * 2.0;

    draw_gauge(cr, x, y, c1w, row1_h, &st.primary, st.use_imperial, (0.0, 0.85, 0.96), s);
    draw_tires(cr, x + c1w + gap, y, c2w, row1_h, &st.primary.curr, s);

    let r_top = row1_h * 0.62;
    draw_g_meter(cr, x + c1w + c2w + gap * 2.0, y, c3w, r_top, &st.primary.curr, &st.g_trail[..st.g_trail_len], st.primary.peak_g, s);
    draw_pedals(cr, x + c1w + c2w + gap * 2.0, y + r_top + gap * 0.6, c3w, row1_h - r_top - gap * 0.6, &st.primary.curr, s);

    let mw = w * 0.36;
    let tw = w * 0.42;
    let aw = w - mw - tw - gap * 2.0;
    draw_track(cr, x, row2_y, mw, row2_h, st, false, s);
    draw_trace(cr, x + mw + gap, row2_y, tw, row2_h, &st.trace[..st.trace_len], st.use_imperial, s);
    draw_attitude(cr, x + mw + tw + gap * 2.0, row2_y, aw, row2_h, &st.primary.curr, s);
}

fn draw_dual_pk(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, st: &ForzaGtkState, s: &Strings) {
    let gap = 10.0;
    let bh = 52.0;
    draw_card(cr, x, y, w, bh);
    let unit = if st.use_imperial { "mph" } else { "km/h" };
    let sa = if st.use_imperial { st.primary.curr.speed_mph } else { st.primary.curr.speed_kph };
    let sb = if st.use_imperial { st.secondary.curr.speed_mph } else { st.secondary.curr.speed_kph };
    let diff = sa - sb;
    let dx = st.primary.curr.pos_x - st.secondary.curr.pos_x;
    let dz = st.primary.curr.pos_z - st.secondary.curr.pos_z;
    let dist_m = (dx * dx + dz * dz).sqrt();
    let ratio = ((diff / 60.0) * 0.5 + 0.5).clamp(0.05, 0.95) as f64;

    cr.set_font_size(12.0);
    cr.set_source_rgb(0.22, 0.62, 1.0);
    cr.move_to(x + 12.0, y + 20.0);
    let _ = cr.show_text(&format!("A: {} ({sa:.0} {unit})", st.primary.name_str()));
    cr.set_source_rgb(1.0, 0.30, 0.36);
    cr.move_to(x + w - 180.0, y + 20.0);
    let _ = cr.show_text(&format!("B: {} ({sb:.0} {unit})", st.secondary.name_str()));
    cr.set_source_rgb(1.0, 0.72, 0.14);
    cr.move_to(x + w * 0.5 - 60.0, y + 20.0);
    let _ = cr.show_text(&format!("{}: {dist_m:.1}m | Δ{diff:+.1}", s.forza_gap));

    let bw = w - 24.0;
    cr.set_source_rgb(0.22, 0.62, 1.0);
    cr.rectangle(x + 12.0, y + 32.0, bw * ratio, 10.0);
    let _ = cr.fill();
    cr.set_source_rgb(1.0, 0.30, 0.36);
    cr.rectangle(x + 12.0 + bw * ratio, y + 32.0, bw * (1.0 - ratio), 10.0);
    let _ = cr.fill();

    let y2 = y + bh + gap;
    let ch = ((h - bh - gap * 2.0) * 0.52).max(150.0);
    let hw = (w - gap) * 0.5;
    draw_gauge(cr, x, y2, hw, ch, &st.primary, st.use_imperial, (0.22, 0.62, 1.0), s);
    draw_gauge(cr, x + hw + gap, y2, hw, ch, &st.secondary, st.use_imperial, (1.0, 0.30, 0.36), s);
    let y3 = y2 + ch + gap;
    let bot_h = (h - bh - ch - gap * 2.0).max(90.0);
    draw_track(cr, x, y3, w * 0.52, bot_h, st, true, s);
    draw_trace(cr, x + w * 0.52 + gap, y3, w * 0.48 - gap, bot_h, &st.trace[..st.trace_len], st.use_imperial, s);
}

fn draw_gauge(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, slot: &ForzaDriverSlot, imperial: bool, acc: (f64, f64, f64), s: &Strings) {
    draw_card(cr, x, y, w, h);
    let f = &slot.curr;
    let cx = x + w * 0.5;
    let cy = y + h * 0.48;
    let r = (w.min(h) * 0.35).max(34.0);
    let rpm_norm = if f.max_rpm > 1.0 { (f.rpm / f.max_rpm).clamp(0.0, 1.0) as f64 } else { 0.0 };
    let a0 = 150.0 * PI / 180.0;
    let sweep = 240.0 * PI / 180.0;

    cr.set_line_width(10.0);
    cr.set_source_rgb(0.14, 0.18, 0.25);
    cr.arc(cx, cy, r, a0, a0 + sweep);
    let _ = cr.stroke();

    if rpm_norm > 0.88 {
        cr.set_source_rgb(1.0, 0.30, 0.36);
    } else if rpm_norm > 0.72 {
        cr.set_source_rgb(1.0, 0.72, 0.14);
    } else {
        cr.set_source_rgb(acc.0, acc.1, acc.2);
    }
    cr.arc(cx, cy, r, a0, a0 + sweep * rpm_norm);
    let _ = cr.stroke();

    let spd = if imperial { f.speed_mph } else { f.speed_kph };
    let unit = if imperial { "mph" } else { "km/h" };
    let top_spd = if imperial { slot.top_speed_kph * 0.621_371 } else { slot.top_speed_kph };

    cr.set_source_rgb(0.95, 0.98, 1.0);
    cr.set_font_size(34.0);
    cr.move_to(cx - 32.0, cy + 6.0);
    let _ = cr.show_text(&format!("{spd:.0}"));
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(cx - 16.0, cy + 24.0);
    let _ = cr.show_text(unit);
    cr.set_source_rgb(acc.0, acc.1, acc.2);
    cr.set_font_size(22.0);
    cr.move_to(cx - 8.0, cy + 52.0);
    let _ = cr.show_text(f.gear_str());

    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 12.0, y + 18.0);
    let _ = cr.show_text(slot.name_str());
    cr.move_to(x + 12.0, y + h - 10.0);
    let _ = cr.show_text(&format!("RPM {:.0}/{:.0}", f.rpm, f.max_rpm));
    cr.set_source_rgb(1.0, 0.72, 0.14);
    cr.move_to(x + w - 105.0, y + h - 10.0);
    let _ = cr.show_text(&format!("{}: {top_spd:.0}", s.forza_top_speed));
}

fn draw_tires(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, f: &ForzaTelemetryFrame, s: &Strings) {
    draw_card(cr, x, y, w, h);
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + 18.0);
    let _ = cr.show_text(s.forza_tires);
    let labels = ["FL", "FR", "RL", "RR"];
    let tw = (w - 30.0) * 0.5;
    let th = ((h - 90.0) * 0.5).max(38.0);
    for i in 0..4 {
        let tx = x + 10.0 + (i % 2) as f64 * (tw + 10.0);
        let ty = y + 28.0 + (i / 2) as f64 * (th + 8.0);
        let (r, g, b) = tire_temp_rgb(f.tire_temp_c[i]);
        cr.set_source_rgba(r as f64, g as f64, b as f64, 0.22);
        cr.rectangle(tx, ty, tw, th);
        let _ = cr.fill_preserve();
        cr.set_source_rgb(r as f64, g as f64, b as f64);
        cr.set_line_width(1.2);
        let _ = cr.stroke();
        cr.set_source_rgb(0.95, 0.98, 1.0);
        cr.set_font_size(11.0);
        cr.move_to(tx + 6.0, ty + 16.0);
        let _ = cr.show_text(&format!("{} {:.0}°C", labels[i], f.tire_temp_c[i]));
        cr.set_source_rgb(0.65, 0.74, 0.85);
        cr.set_font_size(10.0);
        cr.move_to(tx + 6.0, ty + 32.0);
        let _ = cr.show_text(&format!("Slip {:.2}", f.tire_slip[i]));
        let sh = (th - 8.0) * f.tire_susp[i].clamp(0.0, 1.0) as f64;
        cr.set_source_rgb(r as f64, g as f64, b as f64);
        cr.rectangle(tx + tw - 8.0, ty + th - 4.0 - sh, 4.0, sh);
        let _ = cr.fill();
    }
    cr.set_source_rgb(0.0, 0.85, 0.96);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + h - 28.0);
    let _ = cr.show_text(&format!("{:.0}HP | {:.0}Nm | {:.2}bar | Fuel {:.0}%", f.power_hp, f.torque_nm, f.boost_bar, f.fuel * 100.0));
    cr.set_source_rgb(1.0, 0.72, 0.14);
    cr.move_to(x + 10.0, y + h - 10.0);
    let _ = cr.show_text(&format!("Best {}", format_lap_time(f.best_lap_s)));
}

fn draw_g_meter(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, f: &ForzaTelemetryFrame, trail: &[ForzaGPoint], peak_g: f32, s: &Strings) {
    draw_card(cr, x, y, w, h);
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + 16.0);
    let _ = cr.show_text(&format!("{} ({peak_g:.2}G)", s.forza_g_meter));
    let cx = x + w * 0.5;
    let cy = y + h * 0.56;
    let r = (w.min(h) * 0.35).max(18.0);
    cr.set_line_width(1.0);
    cr.set_source_rgb(0.18, 0.25, 0.36);
    cr.arc(cx, cy, r, 0.0, PI * 2.0);
    let _ = cr.stroke();
    cr.arc(cx, cy, r * 0.5, 0.0, PI * 2.0);
    let _ = cr.stroke();
    for (idx, p) in trail.iter().enumerate() {
        let a = (idx as f64 + 1.0) / trail.len().max(1) as f64;
        let px = cx + (p.g_lat / 2.5).clamp(-1.0, 1.0) as f64 * r;
        let py = cy - (p.g_long / 2.5).clamp(-1.0, 1.0) as f64 * r;
        cr.set_source_rgba(0.0, 0.85, 0.96, a * 0.6);
        cr.arc(px, py, 2.2, 0.0, PI * 2.0);
        let _ = cr.fill();
    }
    let dx = cx + (f.g_lat / 2.5).clamp(-1.0, 1.0) as f64 * r;
    let dy = cy - (f.g_long / 2.5).clamp(-1.0, 1.0) as f64 * r;
    cr.set_source_rgb(1.0, 0.72, 0.14);
    cr.arc(dx, dy, 5.0, 0.0, PI * 2.0);
    let _ = cr.fill();
}

fn draw_pedals(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, f: &ForzaTelemetryFrame, s: &Strings) {
    draw_card(cr, x, y, w, h);
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + 16.0);
    let _ = cr.show_text(s.forza_pedals);
    let bars = [
        ("T", f.throttle, (0.14, 0.90, 0.52)),
        ("B", f.brake, (1.0, 0.30, 0.36)),
        ("C", f.clutch, (1.0, 0.72, 0.14)),
        ("H", f.handbrake, (0.0, 0.85, 0.96)),
    ];
    let bw = ((w - 40.0) / 4.0).max(12.0);
    let bh = (h - 42.0).max(16.0);
    for (i, (lbl, val, col)) in bars.iter().enumerate() {
        let bx = x + 12.0 + i as f64 * (bw + 6.0);
        cr.set_source_rgb(0.10, 0.14, 0.20);
        cr.rectangle(bx, y + 24.0, bw, bh);
        let _ = cr.fill();
        let fh = bh * val.clamp(0.0, 1.0) as f64;
        cr.set_source_rgb(col.0, col.1, col.2);
        cr.rectangle(bx, y + 24.0 + bh - fh, bw, fh);
        let _ = cr.fill();
        cr.set_source_rgb(0.56, 0.66, 0.78);
        cr.set_font_size(10.0);
        cr.move_to(bx + bw * 0.32, y + h - 5.0);
        let _ = cr.show_text(lbl);
    }
}

fn draw_track(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, st: &ForzaGtkState, dual: bool, s: &Strings) {
    draw_card(cr, x, y, w, h);
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + 16.0);
    let _ = cr.show_text(s.forza_track_map);
    let b = if dual { st.bounds_a.merge(&st.bounds_b) } else { st.bounds_a };
    if !b.valid || st.track_a_len < 2 { return; }
    let sx = (b.max_x - b.min_x).max(10.0) as f64;
    let sz = (b.max_z - b.min_z).max(10.0) as f64;
    let scale = ((w - 36.0) / sx).min((h - 32.0) / sz);
    let mx = |px: f32| x + w * 0.5 + (px - (b.min_x + b.max_x) * 0.5) as f64 * scale;
    let mz = |pz: f32| y + 20.0 + (h - 28.0) * 0.5 + (pz - (b.min_z + b.max_z) * 0.5) as f64 * scale;

    cr.set_line_width(2.0);
    if dual { cr.set_source_rgb(0.22, 0.62, 1.0); } else { cr.set_source_rgb(0.0, 0.85, 0.96); }
    let step_a = (st.track_a_len / 200).max(1);
    for (i, p) in st.track_a[..st.track_a_len].iter().step_by(step_a).enumerate() {
        if i == 0 { cr.move_to(mx(p.x), mz(p.z)); } else { cr.line_to(mx(p.x), mz(p.z)); }
    }
    let _ = cr.stroke();
    cr.arc(mx(st.primary.curr.pos_x), mz(st.primary.curr.pos_z), 4.5, 0.0, PI * 2.0);
    let _ = cr.fill();

    if dual && st.has_secondary && st.track_b_len >= 2 {
        cr.set_source_rgb(1.0, 0.30, 0.36);
        let step_b = (st.track_b_len / 200).max(1);
        for (i, p) in st.track_b[..st.track_b_len].iter().step_by(step_b).enumerate() {
            if i == 0 { cr.move_to(mx(p.x), mz(p.z)); } else { cr.line_to(mx(p.x), mz(p.z)); }
        }
        let _ = cr.stroke();
        cr.arc(mx(st.secondary.curr.pos_x), mz(st.secondary.curr.pos_z), 4.5, 0.0, PI * 2.0);
        let _ = cr.fill();
    }
}

fn draw_trace(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, trace: &[ForzaTracePoint], imperial: bool, s: &Strings) {
    draw_card(cr, x, y, w, h);
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + 16.0);
    let _ = cr.show_text(s.forza_speed_rpm_chart);
    if trace.len() < 2 { return; }
    let gx = x + 10.0;
    let gy = y + 26.0;
    let gw = w - 20.0;
    let gh = h - 36.0;
    let max_spd = if imperial { 240.0 } else { 380.0 };

    let step = (trace.len() / 180).max(1);
    let denom = (trace.len() - 1) as f64;
    cr.set_line_width(1.5);
    cr.set_source_rgba(1.0, 0.72, 0.14, 0.7);
    let mut first = true;
    for (i, p) in trace.iter().enumerate().step_by(step) {
        let px = gx + gw * (i as f64 / denom);
        let py = gy + gh * (1.0 - p.rpm_norm.clamp(0.0, 1.0) as f64);
        if first { cr.move_to(px, py); first = false; } else { cr.line_to(px, py); }
    }
    let _ = cr.stroke();

    cr.set_line_width(2.0);
    cr.set_source_rgb(0.0, 0.85, 0.96);
    first = true;
    for (i, p) in trace.iter().enumerate().step_by(step) {
        let px = gx + gw * (i as f64 / denom);
        let sv = if imperial { p.speed_kph * 0.621_371 } else { p.speed_kph };
        let py = gy + gh * (1.0 - (sv / max_spd).clamp(0.0, 1.0) as f64);
        if first { cr.move_to(px, py); first = false; } else { cr.line_to(px, py); }
    }
    let _ = cr.stroke();
}

fn draw_attitude(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, f: &ForzaTelemetryFrame, s: &Strings) {
    draw_card(cr, x, y, w, h);
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(11.0);
    cr.move_to(x + 10.0, y + 16.0);
    let _ = cr.show_text(s.forza_attitude);
    let cx = x + w * 0.5;
    let cy = y + h * 0.56;
    let r = (w.min(h) * 0.30).max(18.0);
    cr.set_line_width(1.2);
    cr.set_source_rgb(0.18, 0.25, 0.36);
    cr.arc(cx, cy, r, 0.0, PI * 2.0);
    let _ = cr.stroke();
    let roll = f.roll_deg as f64 * PI / 180.0;
    let po = (f.pitch_deg / 30.0).clamp(-1.0, 1.0) as f64 * r * 0.6;
    cr.set_line_width(2.2);
    cr.set_source_rgb(0.0, 0.85, 0.96);
    cr.move_to(cx - roll.cos() * r * 0.9, cy + po - roll.sin() * r * 0.9);
    cr.line_to(cx + roll.cos() * r * 0.9, cy + po + roll.sin() * r * 0.9);
    let _ = cr.stroke();
    cr.set_source_rgb(0.56, 0.66, 0.78);
    cr.set_font_size(10.0);
    cr.move_to(x + 8.0, y + h - 8.0);
    let _ = cr.show_text(&format!("P:{:+.1}° R:{:+.1}° D:{:+.1}°", f.pitch_deg, f.roll_deg, f.drift_deg));
}

use std::time::Instant;

use crate::cars::{CarDatabase, copy_utf8_truncated};
use crate::parser::{
    DetectedGame, FORZA_FLAG_IS_DEMO, FORZA_FLAG_ONLINE, ForzaTelemetryFrame, car_class_to_str,
};
use crate::shm::{
    FORZA_G_TRAIL_POINTS, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot, ForzaGPoint,
    ForzaShmWriter, ForzaTracePoint, ForzaTrackBounds, ForzaTrackPoint,
};

#[derive(Default)]
pub struct TrackRingState {
    pub write_idx: usize,
    pub count: usize,
    pub bounds: ForzaTrackBounds,
    last_x: f32,
    last_z: f32,
    has_last: bool,
}

impl TrackRingState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn maybe_push(
        &mut self,
        x: f32,
        z: f32,
        speed_kph: f32,
    ) -> Option<(usize, ForzaTrackPoint, usize, usize, ForzaTrackBounds)> {
        if !x.is_finite() || !z.is_finite() || (x == 0.0 && z == 0.0) {
            return None;
        }
        if self.has_last {
            let dx = x - self.last_x;
            let dz = z - self.last_z;
            if dx * dx + dz * dz < 6.25 {
                // Skip samples closer than 2.5m to keep full circuits inside 2048 points.
                return None;
            }
        }
        self.last_x = x;
        self.last_z = z;
        self.has_last = true;
        self.bounds.expand(x, z);
        let slot = self.write_idx;
        let pt = ForzaTrackPoint { x, z, speed_kph };
        self.write_idx = (self.write_idx + 1) % FORZA_TRACK_POINTS;
        self.count = (self.count + 1).min(FORZA_TRACK_POINTS);
        Some((slot, pt, self.write_idx, self.count, self.bounds))
    }
}

/// Zero-allocation per-driver telemetry analytics & rate tracker.
pub struct DriverAnalytics {
    pub id: String,
    pub slot: ForzaDriverSlot,
    pub detected_game: DetectedGame,
    pub is_demo: bool,
    pub track: TrackRingState,
    pub trace_write_idx: usize,
    pub trace_count: usize,
    pub g_write_idx: usize,
    pub g_count: usize,
    rate_window_start: Instant,
    rate_window_count: u32,
    measured_hz: f32,
    air_start_ms: u64,
    accel_start_ms: u64,
    last_trace_ms: u64,
    last_g_ms: u64,
    start_instant: Instant,
    impact_until_ms: u64,
    last_g_mag: f32,
    // Auto-reset detector state (per-driver)
    last_valid_pos: Option<(f32, f32)>,
    saw_race_off_since_last_pos: bool,
    prev_race_time_s: f32,
    prev_distance_m: f32,
    prev_lap_number: i32,
    last_auto_reset_ms: u64,
}

impl DriverAnalytics {
    pub fn new(id: String, display_name: &str, is_demo: bool, now: Instant) -> Self {
        let mut slot = ForzaDriverSlot::default();
        slot.id_len = copy_utf8_truncated(&id, &mut slot.id_utf8) as u32;
        slot.name_len = copy_utf8_truncated(display_name, &mut slot.name_utf8) as u32;
        Self {
            id,
            slot,
            detected_game: DetectedGame::Unknown,
            is_demo,
            track: TrackRingState::default(),
            trace_write_idx: 0,
            trace_count: 0,
            g_write_idx: 0,
            g_count: 0,
            rate_window_start: now,
            rate_window_count: 0,
            measured_hz: 0.0,
            air_start_ms: 0,
            accel_start_ms: 0,
            last_trace_ms: 0,
            last_g_ms: 0,
            start_instant: now,
            impact_until_ms: 0,
            last_g_mag: 0.0,
            last_valid_pos: None,
            saw_race_off_since_last_pos: false,
            prev_race_time_s: 0.0,
            prev_distance_m: 0.0,
            prev_lap_number: 0,
            last_auto_reset_ms: 0,
        }
    }

    pub fn update_display_name(&mut self, name: &str) {
        self.slot.name_len = copy_utf8_truncated(name, &mut self.slot.name_utf8) as u32;
    }

    pub fn measured_hz(&self) -> f32 {
        self.measured_hz
    }

    pub fn reset_trajectory_and_buffers(&mut self) {
        self.track.clear();
        self.trace_write_idx = 0;
        self.trace_count = 0;
        self.g_write_idx = 0;
        self.g_count = 0;
        self.last_trace_ms = 0;
        self.last_g_ms = 0;
    }

    pub fn reset_stats(&mut self) {
        self.slot.top_speed_kph = 0.0;
        self.slot.peak_g = 0.0;
        self.slot.peak_drift_deg = 0.0;
        self.slot.air_current_s = 0.0;
        self.slot.air_best_s = 0.0;
        self.slot.accel_result_s = 0.0;
        self.slot.accel_phase = 0;
        self.slot.impact_active = 0;
        self.reset_trajectory_and_buffers();
        self.air_start_ms = 0;
        self.accel_start_ms = 0;
        self.impact_until_ms = 0;
        self.last_valid_pos = None;
        self.saw_race_off_since_last_pos = false;
        self.prev_race_time_s = 0.0;
        self.prev_distance_m = 0.0;
        self.prev_lap_number = 0;
    }

    fn detect_auto_reset(
        &mut self,
        frame: &ForzaTelemetryFrame,
        unix_ms: u64,
        auto_reset_enabled: bool,
    ) -> bool {
        if !frame.is_race_on() {
            if self.last_valid_pos.is_some() {
                self.saw_race_off_since_last_pos = true;
            }
            return false;
        }

        let has_valid_pos = frame.pos_x.is_finite()
            && frame.pos_z.is_finite()
            && (frame.pos_x != 0.0 || frame.pos_z != 0.0);

        let has_buffered_data =
            self.track.count > 0 || self.trace_count > 0 || self.g_count > 0;
        let cooldown_ok = self.last_auto_reset_ms == 0
            || unix_ms.saturating_sub(self.last_auto_reset_ms) >= 2500;

        let race_time_reset = self.prev_race_time_s > 3.0
            && frame.race_time_s.is_finite()
            && frame.race_time_s >= 0.0
            && frame.race_time_s < 1.5;

        let distance_reset = self.prev_distance_m > 100.0
            && frame.distance_m.is_finite()
            && frame.distance_m >= 0.0
            && frame.distance_m < 25.0;

        let lap_reset = self.prev_lap_number > 0 && frame.lap_number == 0;

        let grid_teleport = if self.saw_race_off_since_last_pos && has_valid_pos {
            if let Some((lx, lz)) = self.last_valid_pos {
                let dx = frame.pos_x - lx;
                let dz = frame.pos_z - lz;
                (dx * dx + dz * dz) > (50.0 * 50.0)
            } else {
                false
            }
        } else {
            false
        };

        // Always advance detector state so toggling auto-reset ON never false-fires on stale history.
        if frame.race_time_s.is_finite() && frame.race_time_s >= 0.0 {
            self.prev_race_time_s = frame.race_time_s;
        }
        if frame.distance_m.is_finite() && frame.distance_m >= 0.0 {
            self.prev_distance_m = frame.distance_m;
        }
        if frame.lap_number >= 0 {
            self.prev_lap_number = frame.lap_number;
        }
        if has_valid_pos {
            self.last_valid_pos = Some((frame.pos_x, frame.pos_z));
        }
        self.saw_race_off_since_last_pos = false;

        let triggered = auto_reset_enabled
            && has_buffered_data
            && cooldown_ok
            && (race_time_reset || distance_reset || lap_reset || grid_teleport);

        if triggered {
            self.last_auto_reset_ms = unix_ms;
        }
        triggered
    }

    /// Ingests a freshly parsed telemetry frame into this driver slot and optionally updates SHM rings.
    /// Returns `true` if race auto-reset cleared this driver's trajectory/trace buffers on this frame.
    #[allow(clippy::too_many_arguments)]
    pub fn ingest(
        &mut self,
        mut frame: ForzaTelemetryFrame,
        detected: DetectedGame,
        unix_ms: u64,
        now: Instant,
        cars: &CarDatabase,
        shm: &mut ForzaShmWriter,
        slot_idx: usize,
        is_primary: bool,
        is_secondary: bool,
        auto_reset_enabled: bool,
    ) -> bool {
        let auto_reset_fired = self.detect_auto_reset(&frame, unix_ms, auto_reset_enabled);
        if auto_reset_fired {
            self.reset_trajectory_and_buffers();
            if is_primary {
                shm.clear_track_ring(false);
                shm.clear_trace_ring();
                shm.clear_g_ring();
            } else if is_secondary {
                shm.clear_track_ring(true);
            }
        }
        self.detected_game = detected;
        frame.flags |= FORZA_FLAG_ONLINE;
        if self.is_demo {
            frame.flags |= FORZA_FLAG_IS_DEMO;
        }

        // Dynamic Hz measurement (never hardcoded to 60Hz).
        self.rate_window_count += 1;
        let elapsed = now.duration_since(self.rate_window_start).as_secs_f32();
        if elapsed >= 0.45 {
            let inst_hz = self.rate_window_count as f32 / elapsed;
            self.measured_hz = if self.measured_hz < 0.1 {
                inst_hz
            } else {
                self.measured_hz * 0.35 + inst_hz * 0.65
            };
            self.rate_window_start = now;
            self.rate_window_count = 0;
        }

        let car_changed = frame.car_ordinal != self.slot.curr.car_ordinal || self.slot.car_name_len == 0;
        if car_changed {
            let (written, is_custom) = cars.lookup_into(frame.car_ordinal, &mut self.slot.car_name_utf8);
            self.slot.car_name_len = written as u32;
            if is_custom {
                frame.flags |= crate::parser::FORZA_FLAG_CAR_NAME_CUSTOM;
            }
        }

        // Advance double-buffer for smooth high-refresh interpolation.
        self.slot.prev = if self.slot.active != 0 {
            self.slot.curr
        } else {
            frame
        };
        self.slot.curr = frame;
        self.slot.active = 1;
        self.slot.driver_hz_x10 = (self.measured_hz * 10.0).round().max(0.0) as u32;
        self.slot.last_rx_unix_ms = unix_ms;
        self.slot.last_rx_mono_ns = frame.sample_mono_ns;
        self.slot.game_id = detected as u32;

        if frame.is_race_on() {
            if frame.speed_kph > self.slot.top_speed_kph {
                self.slot.top_speed_kph = frame.speed_kph;
            }
            let g_mag = (frame.g_lat * frame.g_lat + frame.g_long * frame.g_long).sqrt();
            if g_mag > self.slot.peak_g {
                self.slot.peak_g = g_mag;
            }
            if (g_mag - self.last_g_mag).abs() > 3.2 && g_mag > 3.8 {
                self.impact_until_ms = unix_ms.saturating_add(1600);
            }
            self.last_g_mag = g_mag;
            self.slot.impact_active = (unix_ms < self.impact_until_ms) as u32;

            let drift_abs = frame.drift_deg.abs();
            if drift_abs > self.slot.peak_drift_deg && drift_abs < 88.0 {
                self.slot.peak_drift_deg = drift_abs;
            }

            if frame.is_airborne() {
                if self.air_start_ms == 0 {
                    self.air_start_ms = unix_ms;
                }
                let air_s = (unix_ms.saturating_sub(self.air_start_ms) as f32) / 1000.0;
                self.slot.air_current_s = air_s;
                if air_s > self.slot.air_best_s {
                    self.slot.air_best_s = air_s;
                }
            } else {
                self.air_start_ms = 0;
                self.slot.air_current_s = 0.0;
            }

            // 0-100 km/h launch timer
            if frame.speed_kph < 1.5 {
                self.slot.accel_phase = 1; // Ready
                self.accel_start_ms = 0;
            } else if self.slot.accel_phase == 1 && frame.throttle > 0.2 {
                self.slot.accel_phase = 2; // Running
                self.accel_start_ms = unix_ms;
            } else if self.slot.accel_phase == 2 && frame.speed_kph >= 100.0 {
                self.slot.accel_phase = 3; // Done
                self.slot.accel_result_s = (unix_ms.saturating_sub(self.accel_start_ms) as f32) / 1000.0;
            }

            if let Some((pt_slot, pt, widx, cnt, bounds)) =
                self.track.maybe_push(frame.pos_x, frame.pos_z, frame.speed_kph)
            {
                if is_primary {
                    shm.write_track_point(false, pt_slot, pt, widx, cnt, bounds);
                } else if is_secondary {
                    shm.write_track_point(true, pt_slot, pt, widx, cnt, bounds);
                }
            }

            // 60 Hz native trace ring capture (~16ms interval × 3600 slots = 1 full minute).
            if is_primary && unix_ms.saturating_sub(self.last_trace_ms) >= 16 {
                self.last_trace_ms = unix_ms;
                let t_sec = now.duration_since(self.start_instant).as_secs_f32();
                let rpm_norm = if frame.max_rpm > 1.0 {
                    (frame.rpm / frame.max_rpm).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let tr_pt = ForzaTracePoint {
                    t_sec,
                    speed_kph: frame.speed_kph,
                    rpm_norm,
                    throttle: frame.throttle,
                };
                let idx = self.trace_write_idx;
                self.trace_write_idx = (self.trace_write_idx + 1) % FORZA_TRACE_POINTS;
                self.trace_count = (self.trace_count + 1).min(FORZA_TRACE_POINTS);
                shm.write_trace_point(idx, tr_pt, self.trace_write_idx, self.trace_count);
            }

            if is_primary && unix_ms.saturating_sub(self.last_g_ms) >= 50 {
                self.last_g_ms = unix_ms;
                let g_pt = ForzaGPoint {
                    g_lat: frame.g_lat,
                    g_long: frame.g_long,
                };
                let idx = self.g_write_idx;
                self.g_write_idx = (self.g_write_idx + 1) % FORZA_G_TRAIL_POINTS;
                self.g_count = (self.g_count + 1).min(FORZA_G_TRAIL_POINTS);
                shm.write_g_point(idx, g_pt, self.g_write_idx, self.g_count);
            }
        }

        shm.write_driver_slot(slot_idx, &self.slot);
        auto_reset_fired
    }
}

/// Formats a concise Markdown battle report card for posting straight into a WireLoom chat channel.
pub fn format_battle_report_markdown(
    a: &ForzaDriverSlot,
    b: Option<&ForzaDriverSlot>,
    use_imperial: bool,
) -> String {
    let unit = if use_imperial { "mph" } else { "km/h" };
    let spd = |v_kph: f32| if use_imperial { v_kph * 0.621_371 } else { v_kph };
    let cls = |s: &ForzaDriverSlot| {
        car_class_to_str(
            s.curr.car_class_raw,
            DetectedGame::from_u32(s.game_id),
            s.curr.car_pi,
        )
    };
    let name_a = if a.name_str().is_empty() { "Driver A" } else { a.name_str() };
    let car_a = if a.car_name_str().is_empty() {
        format!("#{}", a.curr.car_ordinal)
    } else {
        a.car_name_str().to_string()
    };

    if let Some(rival) = b {
        let name_b = if rival.name_str().is_empty() { "Driver B" } else { rival.name_str() };
        let car_b = if rival.car_name_str().is_empty() {
            format!("#{}", rival.curr.car_ordinal)
        } else {
            rival.car_name_str().to_string()
        };
        let dx = a.curr.pos_x - rival.curr.pos_x;
        let dz = a.curr.pos_z - rival.curr.pos_z;
        let dist_m = (dx * dx + dz * dz).sqrt();
        let diff = spd(a.curr.speed_kph - rival.curr.speed_kph);
        let sign = if diff >= 0.0 { "+" } else { "" };
        format!(
            "🏁 **Forza Dual PK Report**\n- 🔵 **{name_a}** ({} {} · `{car_a}`): **{:.0} {unit}** · Gear `{}` · Peak **{:.0} {unit}** · {:.2}G\n- 🔴 **{name_b}** ({} {} · `{car_b}`): **{:.0} {unit}** · Gear `{}` · Peak **{:.0} {unit}** · {:.2}G\n- Delta: **{sign}{diff:.1} {unit}** · Gap: **{dist_m:.1} m**",
            cls(a), a.curr.car_pi, spd(a.curr.speed_kph), a.curr.gear_str(), spd(a.top_speed_kph), a.peak_g,
            cls(rival), rival.curr.car_pi, spd(rival.curr.speed_kph), rival.curr.gear_str(), spd(rival.top_speed_kph), rival.peak_g,
        )
    } else {
        let best_lap = if a.curr.best_lap_s > 0.1 {
            format!("{:.3}s", a.curr.best_lap_s)
        } else {
            "-".to_string()
        };
        format!(
            "🏎️ **Forza Telemetry Snapshot — {name_a}**\n- Car: **{} {}** · `{car_a}`\n- Speed: **{:.0} {unit}** (Peak **{:.0} {unit}**) · RPM: **{:.0}** · Gear: `{}`\n- Peak G: **{:.2}G** · Max Drift: **{:.1}°** · Best Lap: `{best_lap}` · Input: **{:.0} Hz**",
            cls(a), a.curr.car_pi, spd(a.curr.speed_kph), spd(a.top_speed_kph), a.curr.rpm, a.curr.gear_str(), a.peak_g, a.peak_drift_deg, a.driver_hz_x10 as f32 / 10.0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::FORZA_FLAG_RACE_ON;
    use crate::shm::ForzaShmReader;

    fn mk_frame(
        race_on: bool,
        race_time_s: f32,
        distance_m: f32,
        lap_number: i32,
        pos_x: f32,
        pos_z: f32,
        speed_kph: f32,
    ) -> ForzaTelemetryFrame {
        ForzaTelemetryFrame {
            flags: if race_on { FORZA_FLAG_RACE_ON } else { 0 },
            race_time_s,
            distance_m,
            lap_number,
            pos_x,
            pos_z,
            speed_kph,
            rpm: 6500.0,
            max_rpm: 9000.0,
            throttle: 0.9,
            g_lat: 1.5,
            ..Default::default()
        }
    }

    #[test]
    fn auto_reset_triggers_on_race_time_distance_lap_and_teleport_preserving_peaks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auto-reset.shm");
        let mut shm = ForzaShmWriter::create(&path).unwrap();
        let reader = ForzaShmReader::open(&path).unwrap();
        let cars = CarDatabase::load_embedded(None);
        let now = Instant::now();
        let mut drv = DriverAnalytics::new("local".into(), "Driver", false, now);

        // Seed initial driving history (5s, 200m, peak 310 km/h)
        assert!(!drv.ingest(
            mk_frame(true, 1.0, 20.0, 0, 10.0, 10.0, 150.0),
            DetectedGame::Fh6,
            1_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert!(!drv.ingest(
            mk_frame(true, 5.2, 220.0, 1, 40.0, 10.0, 310.0),
            DetectedGame::Fh6,
            2_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert_eq!(drv.track.count, 2);
        assert!((drv.slot.top_speed_kph - 310.0).abs() < 0.1);

        // 1) Race time rollback (>3.0s -> <1.5s) clears trajectory & trace but preserves peak speed
        assert!(drv.ingest(
            mk_frame(true, 0.2, 220.0, 1, 45.0, 10.0, 80.0),
            DetectedGame::Fh6,
            5_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert_eq!(drv.track.count, 1, "only new race first point should remain");
        assert!((drv.slot.top_speed_kph - 310.0).abs() < 0.1, "session peak speed must be preserved");
        let mut tr = [ForzaTracePoint::default(); 8];
        assert_eq!(reader.read_trace_into(&mut tr), 1);

        // Debounce prevents immediate re-trigger within 2.5s
        assert!(!drv.ingest(
            mk_frame(true, 0.3, 5.0, 0, 50.0, 10.0, 90.0),
            DetectedGame::Fh6,
            5_500,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));

        // 2) Distance traveled drop (>100m -> <25m) after cooldown
        assert!(!drv.ingest(
            mk_frame(true, 2.0, 350.0, 0, 60.0, 10.0, 180.0),
            DetectedGame::Fh6,
            8_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert!(drv.ingest(
            mk_frame(true, 2.1, 2.0, 0, 65.0, 10.0, 60.0),
            DetectedGame::Fh6,
            8_100,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert_eq!(drv.track.count, 1);

        // 3) Lap number reset (>0 -> 0) after cooldown
        assert!(!drv.ingest(
            mk_frame(true, 2.2, 50.0, 2, 80.0, 10.0, 140.0),
            DetectedGame::Fh6,
            11_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert!(drv.ingest(
            mk_frame(true, 2.3, 55.0, 0, 90.0, 10.0, 100.0),
            DetectedGame::Fh6,
            11_100,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert_eq!(drv.track.count, 1);

        // 4) Grid teleport: IsRaceOn 0 -> 1 with >50m jump
        assert!(!drv.ingest(
            mk_frame(false, 2.3, 55.0, 0, 90.0, 10.0, 0.0),
            DetectedGame::Fh6,
            14_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert!(drv.ingest(
            mk_frame(true, 2.4, 55.0, 0, 260.0, 10.0, 50.0),
            DetectedGame::Fh6,
            14_200,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            true,
        ));
        assert_eq!(drv.track.count, 1);

        // 5) Disabled toggle suppresses auto-reset
        assert!(!drv.ingest(
            mk_frame(true, 10.0, 400.0, 2, 300.0, 10.0, 200.0),
            DetectedGame::Fh6,
            17_000,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            false,
        ));
        assert!(!drv.ingest(
            mk_frame(true, 0.1, 0.0, 0, 310.0, 10.0, 50.0),
            DetectedGame::Fh6,
            17_200,
            now,
            &cars,
            &mut shm,
            0,
            true,
            false,
            false,
        ));
        assert_eq!(drv.track.count, 3);
    }
}

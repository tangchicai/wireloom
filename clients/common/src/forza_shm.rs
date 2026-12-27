use std::time::Instant;

pub use wireloom_forza::{
    DetectedGame, FORZA_ACTIVE_DEMO, FORZA_ACTIVE_DEMO_DUAL, FORZA_ACTIVE_DUAL_PK,
    FORZA_ACTIVE_RECORDING, FORZA_ACTIVE_STREAMING, FORZA_ACTIVE_UDP_LISTENING,
    FORZA_FLAG_ABS_LOCK, FORZA_FLAG_AIRBORNE, FORZA_FLAG_IS_DEMO, FORZA_FLAG_ON_RUMBLE,
    FORZA_FLAG_RACE_ON, FORZA_FLAG_WHEEL_SPIN, FORZA_G_TRAIL_POINTS, FORZA_MAX_DRIVERS,
    FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot, ForzaGPoint, ForzaShmHeader,
    ForzaShmReader, ForzaTelemetryFrame, ForzaTracePoint, ForzaTrackBounds, ForzaTrackPoint,
    GameProfile, car_class_to_str, default_forza_shm_path, drivetrain_to_str,
    format_battle_report_markdown, gear_to_str,
};

/// Zero-allocation dynamic VSync / Draw refresh-rate meter.
/// Never hardcodes 60fps — measures the real display compositor frame rate (60..360Hz/VRR).
#[derive(Clone, Debug)]
pub struct RefreshRateMeter {
    vsync_window_start: Instant,
    vsync_frames: u32,
    draw_frames: u32,
    pub vsync_hz: f32,
    pub draw_hz: f32,
}

impl Default for RefreshRateMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl RefreshRateMeter {
    pub fn new() -> Self {
        Self {
            vsync_window_start: Instant::now(),
            vsync_frames: 0,
            draw_frames: 0,
            vsync_hz: 0.0,
            draw_hz: 0.0,
        }
    }

    #[inline]
    pub fn tick(&mut self, drew: bool) {
        self.vsync_frames += 1;
        if drew {
            self.draw_frames += 1;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.vsync_window_start).as_secs_f32();
        if elapsed >= 0.5 {
            let v_hz = self.vsync_frames as f32 / elapsed;
            let d_hz = self.draw_frames as f32 / elapsed;
            self.vsync_hz = if self.vsync_hz < 0.1 {
                v_hz
            } else {
                self.vsync_hz * 0.35 + v_hz * 0.65
            };
            self.draw_hz = if self.draw_hz < 0.1 {
                d_hz
            } else {
                self.draw_hz * 0.35 + d_hz * 0.65
            };
            self.vsync_window_start = now;
            self.vsync_frames = 0;
            self.draw_frames = 0;
        }
    }

    pub fn reset(&mut self) {
        self.vsync_window_start = Instant::now();
        self.vsync_frames = 0;
        self.draw_frames = 0;
        self.vsync_hz = 0.0;
        self.draw_hz = 0.0;
    }
}

/// Spawns the standalone transparent click-through Forza HUD (`wireloom-viewer --mode hud`).
pub fn spawn_forza_hud_process(shm_path: Option<&str>) {
    let mut cmd = std::process::Command::new("wireloom-viewer");
    cmd.arg("--mode").arg("hud");
    if let Some(p) = shm_path
        && !p.is_empty()
    {
        cmd.arg("--forza-shm").arg(p);
    }
    let _ = cmd.spawn();
}

/// Maps tire temperature (°C) to a crisp RGB color (cold blue -> optimal green -> hot amber -> overheat red).
#[inline]
pub fn tire_temp_rgb(temp_c: f32) -> (f32, f32, f32) {
    if temp_c < 60.0 {
        (0.28, 0.56, 0.96)
    } else if temp_c < 85.0 {
        (0.18, 0.80, 0.62)
    } else if temp_c < 105.0 {
        (0.95, 0.68, 0.18)
    } else {
        (0.95, 0.28, 0.32)
    }
}

/// Formats seconds as `m:ss.mmm` or `-`.
pub fn format_lap_time(sec: f32) -> String {
    if !sec.is_finite() || sec <= 0.05 {
        return "-".to_string();
    }
    let total_ms = (sec * 1000.0).round() as u64;
    let mins = total_ms / 60_000;
    let rem_s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{mins}:{rem_s:02}.{ms:03}")
}

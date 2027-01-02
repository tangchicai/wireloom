use std::time::Instant;

pub use wireloom_forza::{
    DetectedGame, FORZA_ACTIVE_AUTO_RESET, FORZA_ACTIVE_DEMO, FORZA_ACTIVE_DEMO_DUAL,
    FORZA_ACTIVE_DUAL_PK, FORZA_ACTIVE_RECORDING, FORZA_ACTIVE_STREAMING,
    FORZA_ACTIVE_UDP_LISTENING,
    FORZA_FLAG_ABS_LOCK, FORZA_FLAG_AIRBORNE, FORZA_FLAG_IS_DEMO, FORZA_FLAG_ON_RUMBLE,
    FORZA_FLAG_RACE_ON, FORZA_FLAG_WHEEL_SPIN, FORZA_G_TRAIL_POINTS, FORZA_MAX_DRIVERS,
    FORZA_TRACE_POINTS, FORZA_TRACK_POINTS, ForzaDriverSlot, ForzaGPoint, ForzaShmHeader,
    ForzaShmReader, ForzaTelemetryFrame, ForzaTracePoint, ForzaTrackBounds, ForzaTrackPoint,
    GameProfile, SpeedScaleDamper, car_class_to_str, decimate_trace_time_anchored,
    default_forza_shm_path, drivetrain_to_str, format_battle_report_markdown, gear_to_str,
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

/// HUD launch parameters matching `wireloom-viewer --mode hud`.
#[derive(Clone, Debug)]
pub struct ForzaHudLaunchOptions<'a> {
    pub shm_path: Option<&'a str>,
    pub layout: &'a str,
    pub opacity: f32,
    pub locked: bool,
    pub show_minimap: bool,
    pub reset_position: bool,
}

impl Default for ForzaHudLaunchOptions<'_> {
    fn default() -> Self {
        Self {
            shm_path: None,
            layout: "standard",
            opacity: 0.85,
            locked: false,
            show_minimap: true,
            reset_position: false,
        }
    }
}

/// Resolves the `wireloom-viewer` binary across sibling install paths, workspace build outputs,
/// and `PATH` (handling `.exe` on Windows).
pub fn resolve_viewer_binary() -> std::path::PathBuf {
    let exe_name = if cfg!(windows) {
        "wireloom-viewer.exe"
    } else {
        "wireloom-viewer"
    };
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(dir) = cur_exe.parent()
    {
        candidates.push(dir.join(exe_name));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join(exe_name));
            if let Some(grand) = parent.parent() {
                candidates.push(grand.join("viewer").join("target").join("release").join(exe_name));
                candidates.push(grand.join("viewer").join("target").join("debug").join(exe_name));
            }
        }
    }
    candidates.push(
        std::path::PathBuf::from("clients")
            .join("viewer")
            .join("target")
            .join("release")
            .join(exe_name),
    );
    candidates.push(
        std::path::PathBuf::from("clients")
            .join("viewer")
            .join("target")
            .join("debug")
            .join(exe_name),
    );
    for cand in candidates {
        if cand.is_file() {
            return cand;
        }
    }
    std::path::PathBuf::from(exe_name)
}

/// Spawns the standalone transparent click-through Forza HUD (`wireloom-viewer --mode hud`).
pub fn spawn_forza_hud_process(shm_path: Option<&str>) {
    spawn_forza_hud_process_with_options(&ForzaHudLaunchOptions {
        shm_path,
        ..Default::default()
    });
}

/// Spawns the standalone transparent Forza HUD with explicit layout, opacity, and lock flags.
pub fn spawn_forza_hud_process_with_options(opts: &ForzaHudLaunchOptions<'_>) {
    let bin = resolve_viewer_binary();
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("--mode").arg("hud");
    if let Some(p) = opts.shm_path
        && !p.is_empty()
    {
        cmd.arg("--forza-shm").arg(p);
    }
    let layout = match opts.layout {
        "compact" | "dual" => opts.layout,
        _ => "standard",
    };
    cmd.arg("--hud-layout").arg(layout);
    let opacity = opts.opacity.clamp(0.25, 1.0);
    cmd.arg("--hud-opacity").arg(format!("{opacity:.2}"));
    if opts.locked {
        cmd.arg("--hud-locked");
    }
    cmd.arg("--hud-minimap")
        .arg(if opts.show_minimap { "true" } else { "false" });
    if opts.reset_position {
        cmd.arg("--hud-reset-pos");
    }
    let _ = cmd.spawn();
}

/// Spawns the standalone pure-Wayland / native GPU screen-share viewer (`wireloom-viewer`).
pub fn spawn_screen_viewer_process(socket_path: &std::path::Path, target_peer_hex: Option<&str>) {
    spawn_screen_viewer_process_with_exit(socket_path, target_peer_hex, || {});
}

/// Spawns `wireloom-viewer` and invokes `on_exit` from a zero-polling blocking `Child::wait()`
/// thread immediately when the viewer window closes or crashes (Windows/Linux/macOS).
pub fn spawn_screen_viewer_process_with_exit<F>(
    socket_path: &std::path::Path,
    target_peer_hex: Option<&str>,
    on_exit: F,
) where
    F: FnOnce() + Send + 'static,
{
    let bin = resolve_viewer_binary();
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("--socket").arg(socket_path).arg("--passive");
    if let Some(hex) = target_peer_hex
        && !hex.is_empty()
    {
        cmd.arg("--peer").arg(hex);
    }
    if let Ok(mut child) = cmd.spawn() {
        let _ = std::thread::Builder::new()
            .name("wl-viewer-wait".into())
            .spawn(move || {
                let _ = child.wait();
                on_exit();
            });
    } else {
        on_exit();
    }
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

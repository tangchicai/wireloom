pub mod analytics;
pub mod cars;
pub mod parser;
pub mod shm;
pub mod simulator;
pub mod udp_hub;

pub use analytics::{DriverAnalytics, format_battle_report_markdown};
pub use cars::{CarDatabase, CarDbStats, CarInfo, copy_utf8_truncated};
pub use parser::{
    DetectedGame, FORZA_FLAG_ABS_LOCK, FORZA_FLAG_AIRBORNE, FORZA_FLAG_CAR_NAME_CUSTOM,
    FORZA_FLAG_HAS_WEAR, FORZA_FLAG_IS_DEMO, FORZA_FLAG_ON_RUMBLE, FORZA_FLAG_ONLINE,
    FORZA_FLAG_RACE_ON, FORZA_FLAG_WHEEL_SPIN, ForzaError, ForzaTelemetryFrame, GameProfile,
    PacketFormat, car_class_to_str, detect_packet_format, drivetrain_to_str, gear_to_str,
    parse_forza_packet_into,
};
pub use shm::{
    FORZA_ACTIVE_AUTO_RESET, FORZA_ACTIVE_DEMO, FORZA_ACTIVE_DEMO_DUAL, FORZA_ACTIVE_DUAL_PK,
    FORZA_ACTIVE_RECORDING, FORZA_ACTIVE_STREAMING, FORZA_ACTIVE_UDP_LISTENING,
    FORZA_DRIVER_SLOT_SIZE,
    FORZA_G_TRAIL_POINTS, FORZA_HEADER_SIZE, FORZA_MAX_DRIVERS, FORZA_SHM_MAGIC,
    FORZA_SHM_TOTAL_BYTES, FORZA_SHM_VERSION, FORZA_TRACE_POINTS, FORZA_TRACK_POINTS,
    ForzaDriverSlot, ForzaGPoint, ForzaShmHeader, ForzaShmReader, ForzaShmWriter,
    ForzaTracePoint, ForzaTrackBounds, ForzaTrackPoint, SpeedScaleDamper,
    decimate_trace_time_anchored, default_forza_shm_path,
};
pub use simulator::{SimulatorCarPreset, TelemetrySimulator};
pub use udp_hub::{ForzaEdgeState, ForzaHub, ForzaHubConfig, ForzaOutboundCallback, ForzaStateCallback};

/// Self-test hook for `wireloom-cli self-test` and `x86-64-v2` QEMU `-cpu Nehalem` SIGILL gate.
pub fn run_forza_self_test() -> Result<(usize, f32), String> {
    let mut sim = TelemetrySimulator::new(SimulatorCarPreset::GT3_RS, false);
    let mut pkt = [0u8; 324];
    let mut frame = ForzaTelemetryFrame::default();
    for i in 0..60u64 {
        sim.step_into(&mut pkt, 1.0 / 120.0);
        parse_forza_packet_into(&pkt, GameProfile::Auto, false, i * 8_333_333, &mut frame)
            .map_err(|e| e.to_string())?;
    }
    let db = CarDatabase::load_embedded(None);
    if db.stats().builtin_count == 0 {
        return Err("embedded cars.json is empty".into());
    }
    Ok((db.stats().builtin_count, frame.speed_kph))
}

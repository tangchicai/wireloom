use thiserror::Error;

pub const GRAVITY: f64 = 9.80665;
pub const RAD_TO_DEG: f64 = 180.0 / std::f64::consts::PI;

pub const FORZA_FLAG_RACE_ON: u32 = 1 << 0;
pub const FORZA_FLAG_ABS_LOCK: u32 = 1 << 1;
pub const FORZA_FLAG_WHEEL_SPIN: u32 = 1 << 2;
pub const FORZA_FLAG_AIRBORNE: u32 = 1 << 3;
pub const FORZA_FLAG_ON_RUMBLE: u32 = 1 << 4;
pub const FORZA_FLAG_HAS_WEAR: u32 = 1 << 5;
pub const FORZA_FLAG_IS_DEMO: u32 = 1 << 6;
pub const FORZA_FLAG_ONLINE: u32 = 1 << 7;
pub const FORZA_FLAG_CAR_NAME_CUSTOM: u32 = 1 << 8;

#[derive(Debug, Error)]
pub enum ForzaError {
    #[error("invalid Forza UDP packet length: {0} bytes (expected >= 232)")]
    PacketTooShort(usize),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid Forza SHM header")]
    InvalidShmHeader,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum GameProfile {
    #[default]
    Auto = 0,
    Fh6 = 1,
    Fh5 = 2,
    Fh4 = 3,
    Fm = 4,
}

impl GameProfile {
    pub const fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Fh6,
            2 => Self::Fh5,
            3 => Self::Fh4,
            4 => Self::Fm,
            _ => Self::Auto,
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "fh6" => Self::Fh6,
            "fh5" => Self::Fh5,
            "fh4" => Self::Fh4,
            "fm" | "fm7" | "fm23" => Self::Fm,
            _ => Self::Auto,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fh6 => "fh6",
            Self::Fh5 => "fh5",
            Self::Fh4 => "fh4",
            Self::Fm => "fm",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum DetectedGame {
    #[default]
    Unknown = 0,
    Sled = 1,
    Fm7 = 2,
    Fh4 = 3,
    Fh5 = 4,
    Fh6 = 5,
    Fm23 = 6,
    Fh5Or6 = 7,
}

impl DetectedGame {
    pub const fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Sled,
            2 => Self::Fm7,
            3 => Self::Fh4,
            4 => Self::Fh5,
            5 => Self::Fh6,
            6 => Self::Fm23,
            7 => Self::Fh5Or6,
            _ => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "-",
            Self::Sled => "SLED",
            Self::Fm7 => "FM7",
            Self::Fh4 => "FH4",
            Self::Fh5 => "FH5",
            Self::Fh6 => "FH6",
            Self::Fm23 => "FM23",
            Self::Fh5Or6 => "FH5/FH6",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketFormat {
    Sled,
    Fm7,
    Fh,
    Fm23,
}

#[derive(Clone, Copy, Debug)]
pub struct PacketFormatMeta {
    pub format: PacketFormat,
    pub dash_offset: Option<usize>,
    pub has_horizon_header: bool,
    pub has_fm23_extra: bool,
}

#[inline]
pub fn detect_packet_format(length: usize) -> Option<PacketFormatMeta> {
    if length >= 331 {
        Some(PacketFormatMeta {
            format: PacketFormat::Fm23,
            dash_offset: Some(232),
            has_horizon_header: false,
            has_fm23_extra: true,
        })
    } else if length >= 323 {
        Some(PacketFormatMeta {
            format: PacketFormat::Fh,
            dash_offset: Some(244),
            has_horizon_header: true,
            has_fm23_extra: false,
        })
    } else if length >= 311 {
        Some(PacketFormatMeta {
            format: PacketFormat::Fm7,
            dash_offset: Some(232),
            has_horizon_header: false,
            has_fm23_extra: false,
        })
    } else if length >= 232 {
        Some(PacketFormatMeta {
            format: PacketFormat::Sled,
            dash_offset: None,
            has_horizon_header: false,
            has_fm23_extra: false,
        })
    } else {
        None
    }
}

#[inline]
fn read_f32(buf: &[u8], off: usize) -> f32 {
    let v = f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn read_i32(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
pub fn f_to_c(f: f32) -> f32 {
    if !f.is_finite() || f == 0.0 {
        0.0
    } else {
        (f - 32.0) * (5.0 / 9.0)
    }
}

#[inline]
pub fn psi_to_bar(psi: f32) -> f32 {
    psi * 0.068_947_57
}

#[inline]
pub const fn gear_to_str(gear_raw: u32, is_race_on: bool) -> &'static str {
    if !is_race_on {
        return "N";
    }
    match gear_raw {
        0 => "R",
        1 => "1",
        2 => "2",
        3 => "3",
        4 => "4",
        5 => "5",
        6 => "6",
        7 => "7",
        8 => "8",
        9 => "9",
        10 => "10",
        11 => "N",
        _ => "-",
    }
}

#[inline]
pub const fn car_class_to_str(class_raw: i32, detected: DetectedGame, pi: i32) -> &'static str {
    match class_raw {
        0 => "D",
        1 => "C",
        2 => "B",
        3 => "A",
        4 => "S1",
        5 => "S2",
        6 => match detected {
            DetectedGame::Fh6 => "R",
            DetectedGame::Fh5 | DetectedGame::Fh4 => "X",
            _ => {
                if pi > 0 && pi < 999 {
                    "R"
                } else {
                    "X"
                }
            }
        },
        7 => "X",
        _ => "-",
    }
}

#[inline]
pub const fn drivetrain_to_str(value: i32) -> &'static str {
    match value {
        0 => "FWD",
        1 => "RWD",
        2 => "AWD",
        _ => "-",
    }
}

/// Fixed-layout, 384-byte zero-allocation telemetry frame shared identically across Rust, C++ (`qt6`),
/// and C# (`avalonia`) via `forza-telemetry.shm`.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ForzaTelemetryFrame {
    pub rpm: f32,
    pub max_rpm: f32,
    pub idle_rpm: f32,
    pub speed_mps: f32,
    pub speed_kph: f32,
    pub speed_mph: f32,
    pub power_kw: f32,
    pub power_hp: f32,
    pub torque_nm: f32,
    pub boost_psi: f32,
    pub boost_bar: f32,
    pub fuel: f32,
    pub g_lat: f32,
    pub g_long: f32,
    pub g_vert: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_z: f32,
    pub pitch_deg: f32,
    pub roll_deg: f32,
    pub yaw_deg: f32,
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub throttle: f32,
    pub brake: f32,
    pub clutch: f32,
    pub handbrake: f32,
    pub steer: f32,
    pub driving_line: f32,
    pub ai_brake_diff: f32,
    pub drift_deg: f32,
    pub balance: f32,
    pub tire_temp_c: [f32; 4],
    pub tire_slip: [f32; 4],
    pub tire_slip_ratio: [f32; 4],
    pub tire_slip_angle: [f32; 4],
    pub tire_susp: [f32; 4],
    pub tire_wear: [f32; 4],
    pub wheel_speed: [f32; 4],
    pub puddle: [f32; 4],
    pub surface_rumble: [f32; 4],
    pub distance_m: f32,
    pub best_lap_s: f32,
    pub last_lap_s: f32,
    pub current_lap_s: f32,
    pub race_time_s: f32,
    pub max_puddle: f32,
    pub smash_vel_diff: f32,
    pub smash_mass: f32,
    pub rumble_strip_mask: u32,
    pub flags: u32,
    pub gear_raw: u32,
    pub car_ordinal: i32,
    pub car_class_raw: i32,
    pub car_pi: i32,
    pub drivetrain: i32,
    pub cylinders: i32,
    pub track_ordinal: i32,
    pub lap_number: i32,
    pub race_position: i32,
    pub car_group: u32,
    pub timestamp_ms: u32,
    pub sample_mono_ns: u64,
    pub reserved: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<ForzaTelemetryFrame>() == 384);

impl ForzaTelemetryFrame {
    #[inline]
    pub const fn is_race_on(&self) -> bool {
        (self.flags & FORZA_FLAG_RACE_ON) != 0
    }
    #[inline]
    pub const fn abs_lock(&self) -> bool {
        (self.flags & FORZA_FLAG_ABS_LOCK) != 0
    }
    #[inline]
    pub const fn wheel_spin(&self) -> bool {
        (self.flags & FORZA_FLAG_WHEEL_SPIN) != 0
    }
    #[inline]
    pub const fn is_airborne(&self) -> bool {
        (self.flags & FORZA_FLAG_AIRBORNE) != 0
    }
    #[inline]
    pub const fn on_rumble(&self) -> bool {
        (self.flags & FORZA_FLAG_ON_RUMBLE) != 0
    }
    #[inline]
    pub const fn has_wear(&self) -> bool {
        (self.flags & FORZA_FLAG_HAS_WEAR) != 0
    }
    #[inline]
    pub const fn is_demo(&self) -> bool {
        (self.flags & FORZA_FLAG_IS_DEMO) != 0
    }
    #[inline]
    pub const fn gear_str(&self) -> &'static str {
        gear_to_str(self.gear_raw, self.is_race_on())
    }
    /// Linearly interpolates smooth continuous quantities between `prev` and `self` for high-refresh VSync displays.
    #[inline]
    pub fn lerp_from(&self, prev: &Self, t: f32) -> Self {
        let alpha = t.clamp(0.0, 1.0);
        if alpha >= 0.999 || (self.flags & FORZA_FLAG_RACE_ON) == 0 {
            return *self;
        }
        let mut out = *self;
        let l = |a: f32, b: f32| a + (b - a) * alpha;
        out.rpm = l(prev.rpm, self.rpm);
        out.speed_mps = l(prev.speed_mps, self.speed_mps);
        out.speed_kph = l(prev.speed_kph, self.speed_kph);
        out.speed_mph = l(prev.speed_mph, self.speed_mph);
        out.power_kw = l(prev.power_kw, self.power_kw);
        out.power_hp = l(prev.power_hp, self.power_hp);
        out.torque_nm = l(prev.torque_nm, self.torque_nm);
        out.boost_psi = l(prev.boost_psi, self.boost_psi);
        out.boost_bar = l(prev.boost_bar, self.boost_bar);
        out.g_lat = l(prev.g_lat, self.g_lat);
        out.g_long = l(prev.g_long, self.g_long);
        out.g_vert = l(prev.g_vert, self.g_vert);
        out.pitch_deg = l(prev.pitch_deg, self.pitch_deg);
        out.roll_deg = l(prev.roll_deg, self.roll_deg);
        out.steer = l(prev.steer, self.steer);
        out.throttle = l(prev.throttle, self.throttle);
        out.brake = l(prev.brake, self.brake);
        out.clutch = l(prev.clutch, self.clutch);
        out.handbrake = l(prev.handbrake, self.handbrake);
        out.drift_deg = l(prev.drift_deg, self.drift_deg);
        out.balance = l(prev.balance, self.balance);
        out.pos_x = l(prev.pos_x, self.pos_x);
        out.pos_z = l(prev.pos_z, self.pos_z);
        for i in 0..4 {
            out.tire_susp[i] = l(prev.tire_susp[i], self.tire_susp[i]);
            out.tire_slip[i] = l(prev.tire_slip[i], self.tire_slip[i]);
        }
        out
    }
}

/// Zero-allocation Forza Data Out parser (SLED 232B, FM7 311B, FH4/FH5/FH6 323B/324B, FM23 331B).
pub fn parse_forza_packet_into(
    buf: &[u8],
    profile: GameProfile,
    sticky_fh6: bool,
    sample_mono_ns: u64,
    out: &mut ForzaTelemetryFrame,
) -> Result<DetectedGame, ForzaError> {
    let meta = detect_packet_format(buf.len()).ok_or(ForzaError::PacketTooShort(buf.len()))?;

    let is_race_on = read_i32(buf, 0) == 1;
    let timestamp_ms = read_u32(buf, 4);

    let max_rpm = read_f32(buf, 8);
    let idle_rpm = read_f32(buf, 12);
    let rpm = read_f32(buf, 16);

    let acc_x = read_f32(buf, 20);
    let acc_y = read_f32(buf, 24);
    let acc_z = read_f32(buf, 28);

    let vel_x = read_f32(buf, 32);
    let vel_y = read_f32(buf, 36);
    let vel_z = read_f32(buf, 40);

    let yaw = read_f32(buf, 56);
    let pitch = read_f32(buf, 60);
    let roll = read_f32(buf, 64);

    let susp = [
        read_f32(buf, 68),
        read_f32(buf, 72),
        read_f32(buf, 76),
        read_f32(buf, 80),
    ];
    let slip_ratio = [
        read_f32(buf, 84),
        read_f32(buf, 88),
        read_f32(buf, 92),
        read_f32(buf, 96),
    ];
    let wheel_speed = [
        read_f32(buf, 100),
        read_f32(buf, 104),
        read_f32(buf, 108),
        read_f32(buf, 112),
    ];
    let rumble_mask = ((read_i32(buf, 116) != 0) as u32)
        | (((read_i32(buf, 120) != 0) as u32) << 1)
        | (((read_i32(buf, 124) != 0) as u32) << 2)
        | (((read_i32(buf, 128) != 0) as u32) << 3);
    let puddle = [
        read_f32(buf, 132),
        read_f32(buf, 136),
        read_f32(buf, 140),
        read_f32(buf, 144),
    ];
    let surface_rumble = [
        read_f32(buf, 148),
        read_f32(buf, 152),
        read_f32(buf, 156),
        read_f32(buf, 160),
    ];
    let slip_angle = [
        read_f32(buf, 164),
        read_f32(buf, 168),
        read_f32(buf, 172),
        read_f32(buf, 176),
    ];
    let tire_slip = [
        read_f32(buf, 180),
        read_f32(buf, 184),
        read_f32(buf, 188),
        read_f32(buf, 192),
    ];

    let car_ordinal = read_i32(buf, 212);
    let car_class_raw = read_i32(buf, 216);
    let car_pi = read_i32(buf, 220);
    let drivetrain = read_i32(buf, 224);
    let cylinders = read_i32(buf, 228);

    *out = ForzaTelemetryFrame::default();
    out.timestamp_ms = timestamp_ms;
    out.sample_mono_ns = sample_mono_ns;
    out.rpm = rpm;
    out.max_rpm = max_rpm;
    out.idle_rpm = idle_rpm;
    out.g_lat = (acc_x as f64 / GRAVITY) as f32;
    out.g_vert = (acc_y as f64 / GRAVITY) as f32;
    out.g_long = (acc_z as f64 / GRAVITY) as f32;
    out.vel_x = vel_x;
    out.vel_y = vel_y;
    out.vel_z = vel_z;
    out.pitch_deg = (pitch as f64 * RAD_TO_DEG) as f32;
    out.roll_deg = (roll as f64 * RAD_TO_DEG) as f32;
    out.yaw_deg = (yaw as f64 * RAD_TO_DEG) as f32;
    out.tire_susp = susp;
    out.tire_slip_ratio = slip_ratio;
    out.wheel_speed = wheel_speed;
    out.rumble_strip_mask = rumble_mask;
    out.puddle = puddle;
    out.surface_rumble = surface_rumble;
    out.tire_slip_angle = slip_angle;
    out.tire_slip = tire_slip;
    out.car_ordinal = car_ordinal;
    out.car_class_raw = car_class_raw;
    out.car_pi = car_pi;
    out.drivetrain = drivetrain;
    out.cylinders = cylinders;
    out.speed_mps = (vel_x * vel_x + vel_y * vel_y + vel_z * vel_z).sqrt();
    out.gear_raw = 11;

    if meta.has_horizon_header {
        out.car_group = read_u32(buf, 232);
        out.smash_vel_diff = read_f32(buf, 236);
        out.smash_mass = read_f32(buf, 240);
    }

    if let Some(d) = meta.dash_offset {
        out.pos_x = read_f32(buf, d);
        out.pos_y = read_f32(buf, d + 4);
        out.pos_z = read_f32(buf, d + 8);
        out.speed_mps = read_f32(buf, d + 12).max(0.0);
        let power_w = read_f32(buf, d + 16);
        out.power_kw = power_w / 1000.0;
        out.power_hp = power_w / 745.699_9;
        out.torque_nm = read_f32(buf, d + 20);
        out.tire_temp_c = [
            f_to_c(read_f32(buf, d + 24)),
            f_to_c(read_f32(buf, d + 28)),
            f_to_c(read_f32(buf, d + 32)),
            f_to_c(read_f32(buf, d + 36)),
        ];
        out.boost_psi = read_f32(buf, d + 40);
        out.boost_bar = psi_to_bar(out.boost_psi);
        out.fuel = read_f32(buf, d + 44).clamp(0.0, 1.0);
        out.distance_m = read_f32(buf, d + 48);
        out.best_lap_s = read_f32(buf, d + 52);
        out.last_lap_s = read_f32(buf, d + 56);
        out.current_lap_s = read_f32(buf, d + 60);
        out.race_time_s = read_f32(buf, d + 64);
        out.lap_number = read_u16(buf, d + 68) as i32;
        out.race_position = buf[d + 70] as i32;
        out.throttle = buf[d + 71] as f32 / 255.0;
        out.brake = buf[d + 72] as f32 / 255.0;
        out.clutch = buf[d + 73] as f32 / 255.0;
        out.handbrake = buf[d + 74] as f32 / 255.0;
        out.gear_raw = buf[d + 75] as u32;
        out.steer = (buf[d + 76] as i8 as f32 / 127.0).clamp(-1.0, 1.0);
        out.driving_line = (buf[d + 77] as i8 as f32 / 127.0).clamp(-1.0, 1.0);
        out.ai_brake_diff = (buf[d + 78] as i8 as f32 / 127.0).clamp(-1.0, 1.0);
    }

    let mut flags = if is_race_on { FORZA_FLAG_RACE_ON } else { 0 };
    if meta.has_fm23_extra {
        out.tire_wear = [
            read_f32(buf, 311).clamp(0.0, 1.0),
            read_f32(buf, 315).clamp(0.0, 1.0),
            read_f32(buf, 319).clamp(0.0, 1.0),
            read_f32(buf, 323).clamp(0.0, 1.0),
        ];
        out.track_ordinal = read_i32(buf, 327);
        flags |= FORZA_FLAG_HAS_WEAR;
    }

    out.speed_kph = out.speed_mps * 3.6;
    out.speed_mph = out.speed_mps * 2.236_936_3;

    out.drift_deg = if is_race_on && out.speed_mps > 3.0 && vel_z > 1.0 {
        ((vel_x as f64).atan2(vel_z as f64) * RAD_TO_DEG).clamp(-90.0, 90.0) as f32
    } else {
        0.0
    };

    let front_slip_angle = (slip_angle[0].abs() + slip_angle[1].abs()) * 0.5;
    let rear_slip_angle = (slip_angle[2].abs() + slip_angle[3].abs()) * 0.5;
    out.balance = if is_race_on && out.speed_mps > 5.0 && (front_slip_angle > 0.08 || rear_slip_angle > 0.08) {
        ((rear_slip_angle - front_slip_angle) * 1.25).clamp(-1.0, 1.0)
    } else {
        0.0
    };

    let max_front_slip = slip_ratio[0].abs().max(slip_ratio[1].abs());
    let max_rear_slip = slip_ratio[2].abs().max(slip_ratio[3].abs());
    if is_race_on && out.brake > 0.15 && max_front_slip > 1.0 {
        flags |= FORZA_FLAG_ABS_LOCK;
    }
    if is_race_on && out.throttle > 0.2 && max_front_slip.max(max_rear_slip) > 1.05 {
        flags |= FORZA_FLAG_WHEEL_SPIN;
    }
    let max_susp = susp[0].max(susp[1]).max(susp[2]).max(susp[3]);
    if is_race_on && out.speed_mps > 5.0 && max_susp < 0.03 {
        flags |= FORZA_FLAG_AIRBORNE;
    }
    if rumble_mask != 0 {
        flags |= FORZA_FLAG_ON_RUMBLE;
    }
    out.max_puddle = puddle[0].max(puddle[1]).max(puddle[2]).max(puddle[3]);
    out.flags = flags;

    let detected = match profile {
        GameProfile::Fh6 => DetectedGame::Fh6,
        GameProfile::Fh5 => DetectedGame::Fh5,
        GameProfile::Fh4 => DetectedGame::Fh4,
        GameProfile::Fm => match meta.format {
            PacketFormat::Fm23 => DetectedGame::Fm23,
            _ => DetectedGame::Fm7,
        },
        GameProfile::Auto => match meta.format {
            PacketFormat::Fm23 => DetectedGame::Fm23,
            PacketFormat::Fm7 => DetectedGame::Fm7,
            PacketFormat::Sled => DetectedGame::Sled,
            PacketFormat::Fh => {
                let is_fh6_signal = car_class_raw == 7
                    || (car_class_raw == 6 && car_pi > 0 && car_pi < 999)
                    || (car_class_raw == 5 && car_pi > 0 && car_pi <= 900)
                    || (car_class_raw == 4 && car_pi > 0 && car_pi <= 800)
                    || (out.smash_mass > 0.0 && out.smash_mass < 1e6)
                    || (out.smash_vel_diff > 0.0 && out.smash_vel_diff < 500.0);
                if is_fh6_signal || sticky_fh6 {
                    DetectedGame::Fh6
                } else {
                    DetectedGame::Fh5Or6
                }
            }
        },
    };
    Ok(detected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_f32(buf: &mut [u8], off: usize, v: f32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_i32(buf: &mut [u8], off: usize, v: i32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u32(buf: &mut [u8], off: usize, v: u32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn parses_sled_fm7_fh6_and_fm23_packets() {
        let mut frame = ForzaTelemetryFrame::default();

        // Short packet rejected
        assert!(parse_forza_packet_into(&[0u8; 100], GameProfile::Auto, false, 0, &mut frame).is_err());

        // SLED 232B
        let mut sled = [0u8; 232];
        put_i32(&mut sled, 0, 1);
        put_f32(&mut sled, 8, 9000.0);
        put_f32(&mut sled, 16, 7500.0);
        put_f32(&mut sled, 40, 50.0);
        let det = parse_forza_packet_into(&sled, GameProfile::Auto, false, 100, &mut frame).unwrap();
        assert_eq!(det, DetectedGame::Sled);
        assert!(frame.is_race_on());
        assert!((frame.rpm - 7500.0).abs() < 0.01);
        assert!((frame.speed_kph - 180.0).abs() < 0.1);

        // FH6 324B with Class=6 (R) and PI=968
        let mut fh6 = [0u8; 324];
        put_i32(&mut fh6, 0, 1);
        put_f32(&mut fh6, 8, 9000.0);
        put_f32(&mut fh6, 16, 8200.0);
        put_i32(&mut fh6, 212, 3781);
        put_i32(&mut fh6, 216, 6);
        put_i32(&mut fh6, 220, 968);
        put_u32(&mut fh6, 232, 42);
        put_f32(&mut fh6, 244 + 12, 80.0);
        put_f32(&mut fh6, 244 + 24, 212.0); // 100C
        fh6[244 + 71] = 255; // throttle
        fh6[244 + 75] = 5;   // gear 5
        let det = parse_forza_packet_into(&fh6, GameProfile::Auto, false, 200, &mut frame).unwrap();
        assert_eq!(det, DetectedGame::Fh6);
        assert_eq!(car_class_to_str(frame.car_class_raw, det, frame.car_pi), "R");
        assert!((frame.tire_temp_c[0] - 100.0).abs() < 0.05);
        assert_eq!(frame.gear_str(), "5");
        assert_eq!(frame.car_group, 42);

        // FM23 331B
        let mut fm23 = [0u8; 331];
        put_i32(&mut fm23, 0, 1);
        put_f32(&mut fm23, 311, 0.25);
        put_i32(&mut fm23, 327, 99);
        let det = parse_forza_packet_into(&fm23, GameProfile::Auto, false, 300, &mut frame).unwrap();
        assert_eq!(det, DetectedGame::Fm23);
        assert!(frame.has_wear());
        assert!((frame.tire_wear[0] - 0.25).abs() < 0.001);
        assert_eq!(frame.track_ordinal, 99);
    }
}

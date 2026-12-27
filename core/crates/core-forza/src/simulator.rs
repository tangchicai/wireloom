use std::f64::consts::PI;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug)]
pub struct SimulatorCarPreset {
    pub car_ordinal: i32,
    pub fh6_class: i32,
    pub fh6_pi: i32,
    pub fh5_class: i32,
    pub fh5_pi: i32,
    pub drivetrain: i32,
    pub cylinders: i32,
    pub max_rpm: f64,
    pub idle_rpm: f64,
    pub top_speed_mps: f64,
    pub max_lat_accel: f64,
    pub accel_scale: f64,
    pub initial_track_offset_m: f64,
    pub race_position: u8,
    pub lateral_offset_m: f64,
}

impl SimulatorCarPreset {
    pub const GT3_RS: Self = Self {
        car_ordinal: 3781, // 2023 Porsche 911 GT3 RS
        fh6_class: 6,
        fh6_pi: 968,
        fh5_class: 5,
        fh5_pi: 928,
        drivetrain: 1,
        cylinders: 6,
        max_rpm: 9000.0,
        idle_rpm: 1150.0,
        top_speed_mps: 88.0,
        max_lat_accel: 16.2,
        accel_scale: 1.0,
        initial_track_offset_m: 0.0,
        race_position: 1,
        lateral_offset_m: 0.0,
    };

    pub const HURACAN_STO: Self = Self {
        car_ordinal: 3672, // 2020 Lamborghini Huracan STO
        fh6_class: 6,
        fh6_pi: 964,
        fh5_class: 5,
        fh5_pi: 924,
        drivetrain: 2,
        cylinders: 10,
        max_rpm: 8600.0,
        idle_rpm: 1100.0,
        top_speed_mps: 90.5,
        max_lat_accel: 15.6,
        accel_scale: 1.04,
        initial_track_offset_m: 18.0,
        race_position: 2,
        lateral_offset_m: 5.5,
    };
}

const GEAR_TOP_SPEED: [f64; 8] = [0.0, 21.0, 33.0, 45.0, 58.0, 71.0, 84.0, 96.0];
const TRACK_SAMPLES: usize = 400;

#[derive(Clone, Copy, Debug)]
struct TrackPoint {
    x: f64,
    y: f64,
    z: f64,
    s: f64,
    yaw: f64,
    curv: f64,
}

/// Zero-allocation closed-loop Forza Horizon 5/6 Dash UDP (324B) telemetry simulator.
pub struct TelemetrySimulator {
    track: Vec<TrackPoint>,
    total_len: f64,
    preset: SimulatorCarPreset,
    pub fh5_mode: bool,
    sim_time: f64,
    lap_time: f64,
    best_lap: f64,
    last_lap: f64,
    lap_number: u16,
    distance: f64,
    track_s: f64,
    speed: f64,
    rpm: f64,
    gear: i32,
    shift_cooldown: f64,
    fuel: f64,
    tire_temps_f: [f64; 4],
    prev_steer: f64,
    start_ts_ms: u64,
}

impl TelemetrySimulator {
    pub fn new(preset: SimulatorCarPreset, fh5_mode: bool) -> Self {
        let (track, total_len) = build_track(TRACK_SAMPLES);
        let mut sim = Self {
            track,
            total_len,
            preset,
            fh5_mode,
            sim_time: 0.0,
            lap_time: 0.0,
            best_lap: 0.0,
            last_lap: 0.0,
            lap_number: 0,
            distance: 0.0,
            track_s: preset.initial_track_offset_m,
            speed: 0.0,
            rpm: preset.idle_rpm + 100.0,
            gear: 1,
            shift_cooldown: 0.0,
            fuel: 0.88,
            tire_temps_f: [156.0, 156.0, 162.0, 162.0],
            prev_steer: 0.0,
            start_ts_ms: now_unix_ms(),
        };
        sim.reset();
        sim
    }

    pub fn reset(&mut self) {
        self.sim_time = 0.0;
        self.lap_time = 0.0;
        self.best_lap = 0.0;
        self.last_lap = 0.0;
        self.lap_number = 0;
        self.distance = 0.0;
        self.track_s = self.preset.initial_track_offset_m;
        self.speed = 0.0;
        self.rpm = self.preset.idle_rpm + 100.0;
        self.gear = 1;
        self.shift_cooldown = 0.0;
        self.fuel = 0.88;
        self.tire_temps_f = [156.0, 156.0, 162.0, 162.0];
        self.prev_steer = 0.0;
        self.start_ts_ms = now_unix_ms();
    }

    /// Steps physics by `dt` seconds and writes a 324-byte FH5/FH6 packet into `buf` with zero heap allocations.
    pub fn step_into(&mut self, buf: &mut [u8; 324], dt: f64) {
        buf.fill(0);
        let max_rpm = self.preset.max_rpm;
        let idle_rpm = self.preset.idle_rpm;

        self.sim_time += dt;
        self.lap_time += dt;

        let cur = self.sample_track(self.track_s);
        let ahead1 = self.sample_track(self.track_s + 55.0);
        let ahead2 = self.sample_track(self.track_s + 125.0);
        let max_curv = cur
            .curv
            .abs()
            .max(ahead1.curv.abs() * 0.95)
            .max(ahead2.curv.abs() * 0.72);

        let pace_wave = if self.preset.lateral_offset_m != 0.0 {
            1.0 + 0.05 * (self.sim_time * 0.45).sin()
        } else {
            1.0
        };
        let target_speed = (self.preset.top_speed_mps * pace_wave).min(if max_curv > 0.0012 {
            (self.preset.max_lat_accel * pace_wave / max_curv).sqrt()
        } else {
            self.preset.top_speed_mps * pace_wave
        });

        let speed_diff = target_speed - self.speed;
        let (mut throttle, mut brake) = if speed_diff > 1.5 {
            ((0.35 + speed_diff / 14.0).min(1.0), 0.0)
        } else if speed_diff < -2.0 {
            (0.0, ((-speed_diff) / 22.0).min(1.0))
        } else {
            (0.35, 0.0)
        };

        if self.sim_time < 0.45 {
            throttle = 0.0;
            brake = 0.25;
            self.speed = 0.0;
        }

        let accel_power = throttle * (13.8 * self.preset.accel_scale - self.speed * 0.115);
        let drag = 0.00055 * self.speed * self.speed + 0.22;
        let brake_decel = brake * 17.8;
        let accel_long = (accel_power - drag - brake_decel).clamp(-18.5, 13.5 * self.preset.accel_scale);

        self.speed = (self.speed + accel_long * dt).max(0.0);
        let step_dist = self.speed * dt;
        self.distance += step_dist;
        self.track_s += step_dist;

        if self.track_s >= self.total_len {
            self.track_s -= self.total_len;
            if self.lap_time > 10.0 {
                self.last_lap = self.lap_time;
                if self.best_lap == 0.0 || self.lap_time < self.best_lap {
                    self.best_lap = self.lap_time;
                }
                self.lap_number = self.lap_number.saturating_add(1);
                self.lap_time = 0.0;
            }
        }

        // Gear shift logic
        self.shift_cooldown = (self.shift_cooldown - dt).max(0.0);
        if self.shift_cooldown <= 0.0 {
            let up = GEAR_TOP_SPEED[self.gear as usize] * 0.94;
            let down = if self.gear > 1 {
                GEAR_TOP_SPEED[(self.gear - 1) as usize] * 0.72
            } else {
                0.0
            };
            if self.speed > up && self.gear < 7 {
                self.gear += 1;
                self.shift_cooldown = 0.18;
            } else if self.speed < down && self.gear > 1 {
                self.gear -= 1;
                self.shift_cooldown = 0.16;
            }
        }
        let g_lo = if self.gear > 1 {
            GEAR_TOP_SPEED[(self.gear - 1) as usize] * 0.55
        } else {
            0.0
        };
        let g_hi = GEAR_TOP_SPEED[self.gear as usize];
        let g_frac = ((self.speed - g_lo) / (g_hi - g_lo).max(1.0)).clamp(0.0, 1.0);
        let target_rpm = (idle_rpm + g_frac * (max_rpm - idle_rpm) * 0.96).min(max_rpm);
        self.rpm += (target_rpm - self.rpm) * (1.0 - (-dt * 18.0).exp());

        let steer = (cur.curv * 42.0).clamp(-1.0, 1.0);
        let steer_rate = (steer - self.prev_steer) / dt.max(1e-4);
        self.prev_steer = steer;

        let lat_accel = (self.speed * self.speed * cur.curv).clamp(-19.0, 19.0);
        let vert_accel = (self.sim_time * 3.1).sin() * 0.35;

        let pitch = (-accel_long * 0.0045).clamp(-0.18, 0.18);
        let roll = (lat_accel * 0.0042).clamp(-0.18, 0.18);
        let drift_slip = (lat_accel.abs() * 0.015).min(0.25) * lat_accel.signum();

        // Lateral track offset so dual-PK cars run visibly side-by-side
        let nx = cur.yaw.cos();
        let nz = -cur.yaw.sin();
        let pos_x = cur.x + nx * self.preset.lateral_offset_m;
        let pos_z = cur.z + nz * self.preset.lateral_offset_m;
        let pos_y = cur.y;

        // Tire thermal model
        for (i, t) in self.tire_temps_f.iter_mut().enumerate() {
            let load = if i < 2 {
                brake * 0.9 + lat_accel.abs() * 0.08
            } else {
                throttle * 0.8 + lat_accel.abs() * 0.09
            };
            let eq = 175.0 + load * 45.0;
            *t += (eq - *t) * dt * 0.12;
        }
        self.fuel = (self.fuel - throttle * dt * 0.0012).max(0.05);

        let power_w = (throttle * 490_000.0 * self.preset.accel_scale * (0.4 + 0.6 * (self.rpm / max_rpm))).max(0.0);
        let torque_nm = (power_w / (self.rpm.max(1000.0) * 0.10472)).min(950.0);
        let boost_psi = (throttle * 18.5 - 2.0).max(-5.0);

        let base_susp = 0.42;
        let weight_x = (lat_accel / 18.0) * 0.18;
        let weight_z = (accel_long / 16.0) * 0.16;
        let susp = [
            (base_susp - weight_z + weight_x).clamp(0.05, 0.95),
            (base_susp - weight_z - weight_x).clamp(0.05, 0.95),
            (base_susp + weight_z + weight_x).clamp(0.05, 0.95),
            (base_susp + weight_z - weight_x).clamp(0.05, 0.95),
        ];

        let rumble = if cur.curv.abs() > 0.0085 && (self.sim_time * 12.0).sin() > 0.2 {
            1i32
        } else {
            0
        };
        let slip_lat = (lat_accel.abs() / 16.0).clamp(0.0, 1.35);
        let slip_long = ((throttle * 0.35 + brake * 0.55) * (1.0 + slip_lat * 0.4)).clamp(0.0, 1.45);
        let wheel_omega = self.speed / 0.34;
        let ts_ms = (now_unix_ms().saturating_sub(self.start_ts_ms)) as u32;

        // Encode 324-byte FH5/FH6 packet
        put_i32(buf, 0, 1); // IsRaceOn
        put_u32(buf, 4, ts_ms);
        put_f32(buf, 8, max_rpm as f32);
        put_f32(buf, 12, idle_rpm as f32);
        put_f32(buf, 16, self.rpm as f32);
        put_f32(buf, 20, lat_accel as f32);
        put_f32(buf, 24, vert_accel as f32);
        put_f32(buf, 28, accel_long as f32);
        put_f32(buf, 32, (self.speed * drift_slip.sin()) as f32);
        put_f32(buf, 36, 0.0);
        put_f32(buf, 40, (self.speed * drift_slip.cos()) as f32);
        put_f32(buf, 44, (pitch * 0.5) as f32);
        put_f32(buf, 48, (self.speed * cur.curv) as f32);
        put_f32(buf, 52, (steer_rate * 0.1) as f32);
        put_f32(buf, 56, cur.yaw as f32);
        put_f32(buf, 60, pitch as f32);
        put_f32(buf, 64, roll as f32);
        for i in 0..4 {
            put_f32(buf, 68 + i * 4, susp[i] as f32);
            put_f32(buf, 84 + i * 4, slip_long as f32 * if i >= 2 { 1.0 } else { 0.65 });
            put_f32(buf, 100 + i * 4, wheel_omega as f32);
            put_i32(buf, 116 + i * 4, if i % 2 == 0 { rumble } else { 0 });
            put_f32(buf, 132 + i * 4, 0.0);
            put_f32(buf, 148 + i * 4, if rumble != 0 { 0.45 } else { 0.05 });
            put_f32(buf, 164 + i * 4, (slip_lat * 0.45) as f32);
            put_f32(buf, 180 + i * 4, (slip_lat * 0.72 + slip_long * 0.32).clamp(0.0, 1.5) as f32);
            put_f32(buf, 196 + i * 4, (susp[i] * 0.14) as f32);
        }
        put_i32(buf, 212, self.preset.car_ordinal);
        put_i32(
            buf,
            216,
            if self.fh5_mode { self.preset.fh5_class } else { self.preset.fh6_class },
        );
        put_i32(
            buf,
            220,
            if self.fh5_mode { self.preset.fh5_pi } else { self.preset.fh6_pi },
        );
        put_i32(buf, 224, self.preset.drivetrain);
        put_i32(buf, 228, self.preset.cylinders);

        // Horizon 12B extension header @ 232..244
        put_u32(buf, 232, 17);
        put_f32(buf, 236, 0.0);
        put_f32(buf, 240, 0.0);

        // Dash block @ 244
        let d = 244;
        put_f32(buf, d, pos_x as f32);
        put_f32(buf, d + 4, pos_y as f32);
        put_f32(buf, d + 8, pos_z as f32);
        put_f32(buf, d + 12, self.speed as f32);
        put_f32(buf, d + 16, power_w as f32);
        put_f32(buf, d + 20, torque_nm as f32);
        for i in 0..4 {
            put_f32(buf, d + 24 + i * 4, self.tire_temps_f[i] as f32);
        }
        put_f32(buf, d + 40, boost_psi as f32);
        put_f32(buf, d + 44, self.fuel as f32);
        put_f32(buf, d + 48, self.distance as f32);
        put_f32(buf, d + 52, self.best_lap as f32);
        put_f32(buf, d + 56, self.last_lap as f32);
        put_f32(buf, d + 60, self.lap_time as f32);
        put_f32(buf, d + 64, self.sim_time as f32);
        buf[d + 68..d + 70].copy_from_slice(&self.lap_number.to_le_bytes());
        buf[d + 70] = self.preset.race_position;
        buf[d + 71] = (throttle * 255.0).round() as u8;
        buf[d + 72] = (brake * 255.0).round() as u8;
        buf[d + 73] = 0;
        buf[d + 74] = 0;
        buf[d + 75] = self.gear as u8;
        buf[d + 76] = (steer * 127.0).round().clamp(-127.0, 127.0) as i8 as u8;
        buf[d + 77] = (steer * 80.0).round().clamp(-127.0, 127.0) as i8 as u8;
        buf[d + 78] = ((brake - throttle) * 90.0).round().clamp(-127.0, 127.0) as i8 as u8;
    }

    fn sample_track(&self, s: f64) -> TrackPoint {
        let wrapped = s.rem_euclid(self.total_len);
        let n = self.track.len();
        let mut lo = 0usize;
        let mut hi = n - 1;
        while lo < hi {
            let mid = (lo + hi + 1) >> 1;
            if self.track[mid].s <= wrapped {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let a = self.track[lo];
        let b = self.track[(lo + 1) % n];
        let seg_len = if lo == n - 1 {
            self.total_len - a.s
        } else {
            b.s - a.s
        };
        let frac = if seg_len > 0.0 {
            (wrapped - a.s) / seg_len
        } else {
            0.0
        };
        let mut d_yaw = b.yaw - a.yaw;
        while d_yaw > PI {
            d_yaw -= PI * 2.0;
        }
        while d_yaw < -PI {
            d_yaw += PI * 2.0;
        }
        TrackPoint {
            x: a.x + (b.x - a.x) * frac,
            y: a.y + (b.y - a.y) * frac,
            z: a.z + (b.z - a.z) * frac,
            s: wrapped,
            yaw: a.yaw + d_yaw * frac,
            curv: a.curv + (b.curv - a.curv) * frac,
        }
    }
}

fn build_track(samples: usize) -> (Vec<TrackPoint>, f64) {
    let mut xs = vec![0.0; samples];
    let mut ys = vec![0.0; samples];
    let mut zs = vec![0.0; samples];
    let mut ss = vec![0.0; samples];
    let mut yaws = vec![0.0; samples];
    for i in 0..samples {
        let t = (i as f64 / samples as f64) * PI * 2.0;
        xs[i] = 420.0 * t.cos() + 110.0 * (2.0 * t - 0.4).cos() + 55.0 * (3.0 * t + 0.8).sin();
        zs[i] = 290.0 * t.sin() + 95.0 * (2.0 * t + 0.5).sin() - 45.0 * (3.0 * t - 0.3).cos();
        ys[i] = 185.0 + 14.0 * (t + 0.6).sin() + 6.0 * (2.0 * t).cos();
    }
    let mut total_len = 0.0;
    for i in 0..samples {
        let next = (i + 1) % samples;
        ss[i] = total_len;
        let dx = xs[next] - xs[i];
        let dz = zs[next] - zs[i];
        total_len += (dx * dx + dz * dz).sqrt();
        yaws[i] = dx.atan2(dz);
    }
    let mut pts = Vec::with_capacity(samples);
    for i in 0..samples {
        let prev = (i + samples - 2) % samples;
        let next = (i + 2) % samples;
        let mut d_yaw = yaws[next] - yaws[prev];
        while d_yaw > PI {
            d_yaw -= PI * 2.0;
        }
        while d_yaw < -PI {
            d_yaw += PI * 2.0;
        }
        let dx = xs[next] - xs[prev];
        let dz = zs[next] - zs[prev];
        let ds = (dx * dx + dz * dz).sqrt().max(1.0);
        pts.push(TrackPoint {
            x: xs[i],
            y: ys[i],
            z: zs[i],
            s: ss[i],
            yaw: yaws[i],
            curv: d_yaw / ds,
        });
    }
    (pts, total_len)
}

#[inline]
fn put_f32(buf: &mut [u8], off: usize, v: f32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
#[inline]
fn put_i32(buf: &mut [u8], off: usize, v: i32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
#[inline]
fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{DetectedGame, GameProfile, parse_forza_packet_into, ForzaTelemetryFrame};

    #[test]
    fn simulator_produces_valid_fh6_packets() {
        let mut sim = TelemetrySimulator::new(SimulatorCarPreset::GT3_RS, false);
        let mut pkt = [0u8; 324];
        let mut frame = ForzaTelemetryFrame::default();
        for i in 0..180 {
            sim.step_into(&mut pkt, 1.0 / 120.0);
            let det = parse_forza_packet_into(&pkt, GameProfile::Auto, false, i * 8_333_333, &mut frame).unwrap();
            assert_eq!(det, DetectedGame::Fh6);
            assert!(frame.is_race_on());
            assert_eq!(frame.car_ordinal, 3781);
        }
        assert!(frame.speed_kph > 40.0, "expected car to accelerate, got {} kph", frame.speed_kph);
    }
}

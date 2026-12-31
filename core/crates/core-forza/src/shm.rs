use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering, fence};

use memmap2::{Mmap, MmapMut};

use crate::parser::{DetectedGame, ForzaError, ForzaTelemetryFrame, GameProfile};

pub const FORZA_SHM_MAGIC: [u8; 4] = *b"WLFZ";
pub const FORZA_SHM_VERSION: u32 = 2;
pub const FORZA_MAX_DRIVERS: usize = 16;
pub const FORZA_TRACK_POINTS: usize = 2048;
/// 60 Hz × 60 seconds = 3600 trace samples (1 full minute at native telemetry cadence).
pub const FORZA_TRACE_POINTS: usize = 3600;
pub const FORZA_G_TRAIL_POINTS: usize = 64;

pub const FORZA_ACTIVE_STREAMING: u32 = 1 << 0;
pub const FORZA_ACTIVE_DEMO: u32 = 1 << 1;
pub const FORZA_ACTIVE_DEMO_DUAL: u32 = 1 << 2;
pub const FORZA_ACTIVE_DUAL_PK: u32 = 1 << 3;
pub const FORZA_ACTIVE_RECORDING: u32 = 1 << 4;
pub const FORZA_ACTIVE_UDP_LISTENING: u32 = 1 << 5;

pub const FORZA_HEADER_SIZE: usize = 128;
pub const FORZA_DRIVER_SLOT_SIZE: usize = 1072;
pub const FORZA_TRACK_HEADER_SIZE: usize = 32;
pub const FORZA_TRACE_HEADER_SIZE: usize = 32;
pub const FORZA_G_TRAIL_HEADER_SIZE: usize = 16;

pub const OFFSET_DRIVERS: usize = FORZA_HEADER_SIZE;
pub const OFFSET_TRACK_PRIMARY: usize = OFFSET_DRIVERS + FORZA_MAX_DRIVERS * FORZA_DRIVER_SLOT_SIZE;
pub const TRACK_RING_BYTES: usize =
    FORZA_TRACK_HEADER_SIZE + FORZA_TRACK_POINTS * std::mem::size_of::<ForzaTrackPoint>();
pub const OFFSET_TRACK_SECONDARY: usize = OFFSET_TRACK_PRIMARY + TRACK_RING_BYTES;
pub const OFFSET_TRACE_PRIMARY: usize = OFFSET_TRACK_SECONDARY + TRACK_RING_BYTES;
pub const TRACE_RING_BYTES: usize =
    FORZA_TRACE_HEADER_SIZE + FORZA_TRACE_POINTS * std::mem::size_of::<ForzaTracePoint>();
pub const OFFSET_G_TRAIL_PRIMARY: usize = OFFSET_TRACE_PRIMARY + TRACE_RING_BYTES;
pub const G_TRAIL_RING_BYTES: usize =
    FORZA_G_TRAIL_HEADER_SIZE + FORZA_G_TRAIL_POINTS * std::mem::size_of::<ForzaGPoint>();
pub const FORZA_SHM_TOTAL_BYTES: usize = OFFSET_G_TRAIL_PRIMARY + G_TRAIL_RING_BYTES;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ForzaTrackPoint {
    pub x: f32,
    pub z: f32,
    pub speed_kph: f32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ForzaTracePoint {
    pub t_sec: f32,
    pub speed_kph: f32,
    pub rpm_norm: f32,
    pub throttle: f32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ForzaGPoint {
    pub g_lat: f32,
    pub g_long: f32,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ForzaTrackBounds {
    pub min_x: f32,
    pub max_x: f32,
    pub min_z: f32,
    pub max_z: f32,
    pub valid: bool,
}

impl ForzaTrackBounds {
    pub const fn empty() -> Self {
        Self {
            min_x: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            min_z: f32::INFINITY,
            max_z: f32::NEG_INFINITY,
            valid: false,
        }
    }

    pub fn expand(&mut self, x: f32, z: f32) {
        if !x.is_finite() || !z.is_finite() {
            return;
        }
        if !self.valid {
            self.min_x = x;
            self.max_x = x;
            self.min_z = z;
            self.max_z = z;
            self.valid = true;
        } else {
            self.min_x = self.min_x.min(x);
            self.max_x = self.max_x.max(x);
            self.min_z = self.min_z.min(z);
            self.max_z = self.max_z.max(z);
        }
    }

    pub fn merge(&self, other: &Self) -> Self {
        if !other.valid {
            return *self;
        }
        if !self.valid {
            return *other;
        }
        Self {
            min_x: self.min_x.min(other.min_x),
            max_x: self.max_x.max(other.max_x),
            min_z: self.min_z.min(other.min_z),
            max_z: self.max_z.max(other.max_z),
            valid: true,
        }
    }
}

/// Fixed 1072-byte driver slot with seqlock (`seq` odd = writing, even = stable).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ForzaDriverSlot {
    pub seq: u64,
    pub active: u32,
    pub driver_hz_x10: u32,
    pub last_rx_unix_ms: u64,
    pub last_rx_mono_ns: u64,
    pub top_speed_kph: f32,
    pub peak_g: f32,
    pub peak_drift_deg: f32,
    pub air_current_s: f32,
    pub air_best_s: f32,
    pub accel_result_s: f32,
    pub accel_phase: u32,
    pub impact_active: u32,
    pub id_len: u32,
    pub name_len: u32,
    pub car_name_len: u32,
    pub game_id: u32,
    pub id_utf8: [u8; 64],
    pub name_utf8: [u8; 64],
    pub car_name_utf8: [u8; 96],
    pub prev: ForzaTelemetryFrame,
    pub curr: ForzaTelemetryFrame,
}

const _: () = assert!(std::mem::size_of::<ForzaDriverSlot>() == FORZA_DRIVER_SLOT_SIZE);
const _: () = assert!(std::mem::size_of::<ForzaTrackPoint>() == 12);
const _: () = assert!(std::mem::size_of::<ForzaTracePoint>() == 16);
const _: () = assert!(std::mem::size_of::<ForzaGPoint>() == 8);
// Cross-language ABI layout invariants (must match clients/qt6/src/forza_shm_reader.h & Avalonia ForzaShmReader.cs):
const _: () = assert!(OFFSET_DRIVERS == 128);
const _: () = assert!(OFFSET_TRACK_PRIMARY == 17_280);
const _: () = assert!(OFFSET_TRACK_SECONDARY == 41_888);
const _: () = assert!(OFFSET_TRACE_PRIMARY == 66_496);
const _: () = assert!(TRACE_RING_BYTES == 57_632);
const _: () = assert!(OFFSET_G_TRAIL_PRIMARY == 124_128);
const _: () = assert!(FORZA_SHM_TOTAL_BYTES == 124_656);

/// Peak-preserving Min-Max bucket decimation for 60Hz telemetry line charts.
///
/// Reduces up to 3600 raw samples into `buckets` (typically 240–360) time buckets,
/// emitting each bucket's local minimum and maximum in chronological order.
/// Preserves every rev-limiter sawtooth and instant throttle spike while eliminating
/// stride-sampling aliasing flicker and cutting stroke tessellation cost by ~85–90%.
pub fn decimate_trace_minmax(
    trace: &[ForzaTracePoint],
    buckets: usize,
    imperial: bool,
    spd_out: &mut Vec<(f32, f32)>,
    rpm_out: &mut Vec<(f32, f32)>,
    thr_out: &mut Vec<(f32, f32)>,
) {
    spd_out.clear();
    rpm_out.clear();
    thr_out.clear();
    let n = trace.len();
    if n == 0 {
        return;
    }
    let scale = if imperial { 0.621_371_f32 } else { 1.0_f32 };
    let denom = (n.saturating_sub(1)).max(1) as f32;
    let buckets = buckets.clamp(64, 480);

    if n <= buckets * 2 {
        spd_out.reserve(n);
        rpm_out.reserve(n);
        thr_out.reserve(n);
        for (i, p) in trace.iter().enumerate() {
            let x = i as f32 / denom;
            spd_out.push((x, (p.speed_kph * scale).max(0.0)));
            rpm_out.push((x, p.rpm_norm.clamp(0.0, 1.0)));
            thr_out.push((x, p.throttle.clamp(0.0, 1.0)));
        }
        return;
    }

    spd_out.reserve(buckets * 2);
    rpm_out.reserve(buckets * 2);
    thr_out.reserve(buckets * 2);

    #[inline]
    fn push_extrema(
        out: &mut Vec<(f32, f32)>,
        min_i: usize,
        min_v: f32,
        max_i: usize,
        max_v: f32,
        denom: f32,
    ) {
        if min_i == max_i || (max_v - min_v).abs() < 1e-4 {
            out.push((min_i as f32 / denom, min_v));
        } else if min_i < max_i {
            out.push((min_i as f32 / denom, min_v));
            out.push((max_i as f32 / denom, max_v));
        } else {
            out.push((max_i as f32 / denom, max_v));
            out.push((min_i as f32 / denom, min_v));
        }
    }

    for b in 0..buckets {
        let start = b * n / buckets;
        let end = ((b + 1) * n / buckets).max(start + 1).min(n);
        if start >= end {
            continue;
        }
        let first = trace[start];
        let mut s_min_v = (first.speed_kph * scale).max(0.0);
        let mut s_max_v = s_min_v;
        let mut s_min_i = start;
        let mut s_max_i = start;

        let mut r_min_v = first.rpm_norm.clamp(0.0, 1.0);
        let mut r_max_v = r_min_v;
        let mut r_min_i = start;
        let mut r_max_i = start;

        let mut t_min_v = first.throttle.clamp(0.0, 1.0);
        let mut t_max_v = t_min_v;
        let mut t_min_i = start;
        let mut t_max_i = start;

        for (i, p) in trace.iter().enumerate().take(end).skip(start + 1) {
            let sv = (p.speed_kph * scale).max(0.0);
            if sv < s_min_v {
                s_min_v = sv;
                s_min_i = i;
            }
            if sv > s_max_v {
                s_max_v = sv;
                s_max_i = i;
            }

            let rv = p.rpm_norm.clamp(0.0, 1.0);
            if rv < r_min_v {
                r_min_v = rv;
                r_min_i = i;
            }
            if rv > r_max_v {
                r_max_v = rv;
                r_max_i = i;
            }

            let tv = p.throttle.clamp(0.0, 1.0);
            if tv < t_min_v {
                t_min_v = tv;
                t_min_i = i;
            }
            if tv > t_max_v {
                t_max_v = tv;
                t_max_i = i;
            }
        }

        push_extrema(spd_out, s_min_i, s_min_v, s_max_i, s_max_v, denom);
        push_extrema(rpm_out, r_min_i, r_min_v, r_max_i, r_max_v, denom);
        push_extrema(thr_out, t_min_i, t_min_v, t_max_i, t_max_v, denom);
    }
}

/// Damped speed Y-axis ceiling that expands smoothly for fast cars without snapping
/// when a momentary spike leaves the 1-minute sliding window.
#[derive(Clone, Copy, Debug)]
pub struct SpeedScaleDamper {
    current_max: f32,
    last_imperial: bool,
}

impl Default for SpeedScaleDamper {
    fn default() -> Self {
        Self {
            current_max: 320.0,
            last_imperial: false,
        }
    }
}

impl SpeedScaleDamper {
    pub fn update(&mut self, trace: &[ForzaTracePoint], imperial: bool) -> f32 {
        let floor = if imperial { 200.0_f32 } else { 320.0_f32 };
        let step = if imperial { 20.0_f32 } else { 40.0_f32 };
        if self.last_imperial != imperial {
            self.last_imperial = imperial;
            self.current_max = floor;
        }
        let scale = if imperial { 0.621_371_f32 } else { 1.0_f32 };
        let mut peak = 0.0_f32;
        for p in trace {
            let v = p.speed_kph * scale;
            if v.is_finite() && v > peak {
                peak = v;
            }
        }
        let target = (((peak * 1.08) / step).ceil() * step).max(floor);
        if target > self.current_max {
            // Expand quickly so peaks never clip off the top
            self.current_max += (target - self.current_max) * 0.35;
            if (target - self.current_max).abs() < 2.0 {
                self.current_max = target;
            }
        } else if target < self.current_max - step {
            // Decay very gently with hysteresis so exiting spikes never cause Y-axis flicker
            self.current_max += (target - self.current_max) * 0.03;
        }
        self.current_max.max(floor)
    }
}

impl Default for ForzaDriverSlot {
    fn default() -> Self {
        Self {
            seq: 0,
            active: 0,
            driver_hz_x10: 0,
            last_rx_unix_ms: 0,
            last_rx_mono_ns: 0,
            top_speed_kph: 0.0,
            peak_g: 0.0,
            peak_drift_deg: 0.0,
            air_current_s: 0.0,
            air_best_s: 0.0,
            accel_result_s: 0.0,
            accel_phase: 0,
            impact_active: 0,
            id_len: 0,
            name_len: 0,
            car_name_len: 0,
            game_id: 0,
            id_utf8: [0; 64],
            name_utf8: [0; 64],
            car_name_utf8: [0; 96],
            prev: ForzaTelemetryFrame::default(),
            curr: ForzaTelemetryFrame::default(),
        }
    }
}

impl ForzaDriverSlot {
    pub fn id_str(&self) -> &str {
        let len = (self.id_len as usize).min(self.id_utf8.len());
        std::str::from_utf8(&self.id_utf8[..len]).unwrap_or("")
    }
    pub fn name_str(&self) -> &str {
        let len = (self.name_len as usize).min(self.name_utf8.len());
        std::str::from_utf8(&self.name_utf8[..len]).unwrap_or("")
    }
    pub fn car_name_str(&self) -> &str {
        let len = (self.car_name_len as usize).min(self.car_name_utf8.len());
        std::str::from_utf8(&self.car_name_utf8[..len]).unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ForzaShmHeader {
    pub active_flags: u32,
    pub driver_count: u32,
    pub generation: u64,
    pub primary_driver_idx: u32,
    pub secondary_driver_idx: u32,
    pub udp_hz_x10: u32,
    pub game_profile: GameProfile,
    pub detected_game: DetectedGame,
    pub udp_port: u32,
    pub udp_packets_total: u64,
    pub last_packet_unix_ms: u64,
    pub use_imperial: bool,
}

impl ForzaShmHeader {
    pub const fn is_streaming(&self) -> bool {
        (self.active_flags & FORZA_ACTIVE_STREAMING) != 0
    }
    pub const fn is_demo(&self) -> bool {
        (self.active_flags & FORZA_ACTIVE_DEMO) != 0
    }
    pub const fn is_demo_dual(&self) -> bool {
        (self.active_flags & FORZA_ACTIVE_DEMO_DUAL) != 0
    }
    pub const fn is_recording(&self) -> bool {
        (self.active_flags & FORZA_ACTIVE_RECORDING) != 0
    }
    pub const fn is_udp_listening(&self) -> bool {
        (self.active_flags & FORZA_ACTIVE_UDP_LISTENING) != 0
    }
    pub const fn udp_hz(&self) -> f32 {
        self.udp_hz_x10 as f32 / 10.0
    }
}

pub fn default_forza_shm_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg)
                .join("wireloom")
                .join("forza-telemetry.shm");
        }
        std::env::temp_dir()
            .join("wireloom")
            .join("forza-telemetry.shm")
    }
    #[cfg(windows)]
    {
        std::env::temp_dir()
            .join("wireloom")
            .join("forza-telemetry.shm")
    }
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}
#[inline]
fn write_u32_le(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
#[inline]
fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}
#[inline]
fn write_u64_le(buf: &mut [u8], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}
#[inline]
fn read_f32_le(buf: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}
#[inline]
fn write_f32_le(buf: &mut [u8], off: usize, v: f32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Lock-free writer for `forza-telemetry.shm` owned exclusively by `wireloomd` (`core-forza`).
/// Created lazily only when Forza capture or Demo is started; never written while idle.
pub struct ForzaShmWriter {
    path: PathBuf,
    mmap: MmapMut,
    generation: u64,
}

impl ForzaShmWriter {
    pub fn create(path: impl AsRef<Path>) -> Result<Self, ForzaError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        // On Windows, calling SetEndOfFile (`set_len`) fails with ERROR_USER_MAPPED_FILE (1224)
        // when a GUI/HUD still has `forza-telemetry.shm` mapped across a daemon restart, even if
        // the file already has the required size. Only grow it when smaller.
        let cur_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if cur_len < FORZA_SHM_TOTAL_BYTES as u64 {
            file.set_len(FORZA_SHM_TOTAL_BYTES as u64)?;
        }
        let mut mmap = unsafe { MmapMut::map_mut(&file)? };
        mmap.fill(0);

        mmap[0..4].copy_from_slice(&FORZA_SHM_MAGIC);
        write_u32_le(&mut mmap, 4, FORZA_SHM_VERSION);
        write_u32_le(&mut mmap, 28, u32::MAX); // secondary = none
        write_u32_le(&mut mmap, 64, FORZA_SHM_TOTAL_BYTES as u32);
        write_u32_le(&mut mmap, 68, FORZA_MAX_DRIVERS as u32);
        write_u32_le(&mut mmap, 72, FORZA_TRACK_POINTS as u32);
        write_u32_le(&mut mmap, 76, FORZA_TRACE_POINTS as u32);
        write_u32_le(&mut mmap, 80, FORZA_G_TRAIL_POINTS as u32);
        write_u32_le(&mut mmap, 84, FORZA_DRIVER_SLOT_SIZE as u32);
        write_u32_le(&mut mmap, 88, std::mem::size_of::<ForzaTelemetryFrame>() as u32);
        write_u32_le(&mut mmap, 92, OFFSET_TRACK_PRIMARY as u32);
        write_u32_le(&mut mmap, 96, OFFSET_TRACK_SECONDARY as u32);
        write_u32_le(&mut mmap, 100, OFFSET_TRACE_PRIMARY as u32);
        write_u32_le(&mut mmap, 104, OFFSET_G_TRAIL_PRIMARY as u32);
        fence(Ordering::Release);

        Ok(Self {
            path,
            mmap,
            generation: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_header(&mut self, hdr: &ForzaShmHeader) {
        write_u32_le(&mut self.mmap, 8, hdr.active_flags);
        write_u32_le(&mut self.mmap, 12, hdr.driver_count);
        write_u32_le(&mut self.mmap, 24, hdr.primary_driver_idx);
        write_u32_le(&mut self.mmap, 28, hdr.secondary_driver_idx);
        write_u32_le(&mut self.mmap, 32, hdr.udp_hz_x10);
        write_u32_le(&mut self.mmap, 36, hdr.game_profile as u32);
        write_u32_le(&mut self.mmap, 40, hdr.detected_game as u32);
        write_u32_le(&mut self.mmap, 44, hdr.udp_port);
        write_u64_le(&mut self.mmap, 48, hdr.udp_packets_total);
        write_u64_le(&mut self.mmap, 56, hdr.last_packet_unix_ms);
        write_u32_le(&mut self.mmap, 108, hdr.use_imperial as u32);
    }

    pub fn write_driver_slot(&mut self, idx: usize, slot: &ForzaDriverSlot) {
        if idx >= FORZA_MAX_DRIVERS {
            return;
        }
        let off = OFFSET_DRIVERS + idx * FORZA_DRIVER_SLOT_SIZE;
        let ptr = unsafe { self.mmap.as_mut_ptr().add(off) as *mut ForzaDriverSlot };
        let seq_atomic = unsafe { &*(ptr as *const AtomicU64) };
        let prev_seq = seq_atomic.load(Ordering::Relaxed);
        let odd_seq = (prev_seq & !1).wrapping_add(1);
        seq_atomic.store(odd_seq, Ordering::Release);
        fence(Ordering::Release);
        unsafe {
            // Write everything after `seq` (8 bytes) so readers never observe torn state.
            let src = (slot as *const ForzaDriverSlot as *const u8).add(8);
            let dst = (ptr as *mut u8).add(8);
            std::ptr::copy_nonoverlapping(src, dst, FORZA_DRIVER_SLOT_SIZE - 8);
        }
        fence(Ordering::Release);
        seq_atomic.store(odd_seq.wrapping_add(1), Ordering::Release);
    }

    pub fn clear_driver_slot(&mut self, idx: usize) {
        self.write_driver_slot(idx, &ForzaDriverSlot::default());
    }

    pub fn write_track_ring(&mut self, secondary: bool, points: &[ForzaTrackPoint], write_idx: usize, count: usize, bounds: ForzaTrackBounds) {
        let base = if secondary { OFFSET_TRACK_SECONDARY } else { OFFSET_TRACK_PRIMARY };
        write_u32_le(&mut self.mmap, base, write_idx as u32);
        write_u32_le(&mut self.mmap, base + 4, count.min(FORZA_TRACK_POINTS) as u32);
        write_f32_le(&mut self.mmap, base + 8, bounds.min_x);
        write_f32_le(&mut self.mmap, base + 12, bounds.max_x);
        write_f32_le(&mut self.mmap, base + 16, bounds.min_z);
        write_f32_le(&mut self.mmap, base + 20, bounds.max_z);
        write_u32_le(&mut self.mmap, base + 24, bounds.valid as u32);
        let n = points.len().min(FORZA_TRACK_POINTS);
        if n > 0 {
            let dst = unsafe { self.mmap.as_mut_ptr().add(base + FORZA_TRACK_HEADER_SIZE) as *mut ForzaTrackPoint };
            unsafe {
                std::ptr::copy_nonoverlapping(points.as_ptr(), dst, n);
            }
        }
    }

    pub fn write_track_point(&mut self, secondary: bool, slot_idx: usize, pt: ForzaTrackPoint, new_write_idx: usize, new_count: usize, bounds: ForzaTrackBounds) {
        let base = if secondary { OFFSET_TRACK_SECONDARY } else { OFFSET_TRACK_PRIMARY };
        let idx = slot_idx % FORZA_TRACK_POINTS;
        let dst = unsafe {
            self.mmap.as_mut_ptr().add(base + FORZA_TRACK_HEADER_SIZE + idx * 12) as *mut ForzaTrackPoint
        };
        unsafe { std::ptr::write_unaligned(dst, pt); }
        write_u32_le(&mut self.mmap, base, new_write_idx as u32);
        write_u32_le(&mut self.mmap, base + 4, new_count.min(FORZA_TRACK_POINTS) as u32);
        write_f32_le(&mut self.mmap, base + 8, bounds.min_x);
        write_f32_le(&mut self.mmap, base + 12, bounds.max_x);
        write_f32_le(&mut self.mmap, base + 16, bounds.min_z);
        write_f32_le(&mut self.mmap, base + 20, bounds.max_z);
        write_u32_le(&mut self.mmap, base + 24, bounds.valid as u32);
    }

    pub fn clear_track_ring(&mut self, secondary: bool) {
        let base = if secondary { OFFSET_TRACK_SECONDARY } else { OFFSET_TRACK_PRIMARY };
        self.mmap[base..base + FORZA_TRACK_HEADER_SIZE].fill(0);
    }

    pub fn write_trace_point(&mut self, slot_idx: usize, pt: ForzaTracePoint, new_write_idx: usize, new_count: usize) {
        let base = OFFSET_TRACE_PRIMARY;
        let idx = slot_idx % FORZA_TRACE_POINTS;
        let dst = unsafe {
            self.mmap.as_mut_ptr().add(base + FORZA_TRACE_HEADER_SIZE + idx * 16) as *mut ForzaTracePoint
        };
        unsafe { std::ptr::write_unaligned(dst, pt); }
        write_u32_le(&mut self.mmap, base, new_write_idx as u32);
        write_u32_le(&mut self.mmap, base + 4, new_count.min(FORZA_TRACE_POINTS) as u32);
    }

    pub fn clear_trace_ring(&mut self) {
        self.mmap[OFFSET_TRACE_PRIMARY..OFFSET_TRACE_PRIMARY + FORZA_TRACE_HEADER_SIZE].fill(0);
    }

    pub fn write_g_point(&mut self, slot_idx: usize, pt: ForzaGPoint, new_write_idx: usize, new_count: usize) {
        let base = OFFSET_G_TRAIL_PRIMARY;
        let idx = slot_idx % FORZA_G_TRAIL_POINTS;
        let dst = unsafe {
            self.mmap.as_mut_ptr().add(base + FORZA_G_TRAIL_HEADER_SIZE + idx * 8) as *mut ForzaGPoint
        };
        unsafe { std::ptr::write_unaligned(dst, pt); }
        write_u32_le(&mut self.mmap, base, new_write_idx as u32);
        write_u32_le(&mut self.mmap, base + 4, new_count.min(FORZA_G_TRAIL_POINTS) as u32);
    }

    pub fn clear_g_ring(&mut self) {
        self.mmap[OFFSET_G_TRAIL_PRIMARY..OFFSET_G_TRAIL_PRIMARY + FORZA_G_TRAIL_HEADER_SIZE].fill(0);
    }

    pub fn commit_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        fence(Ordering::Release);
        let gen_atomic = unsafe { &*(self.mmap.as_ptr().add(16) as *const AtomicU64) };
        gen_atomic.store(self.generation, Ordering::Release);
        self.generation
    }

    pub fn clear_streaming_flag(&mut self, udp_listening: bool, use_imperial: bool) {
        let flags = if udp_listening { FORZA_ACTIVE_UDP_LISTENING } else { 0 };
        write_u32_le(&mut self.mmap, 8, flags);
        write_u32_le(&mut self.mmap, 32, 0); // udp_hz_x10 = 0
        write_u32_le(&mut self.mmap, 108, use_imperial as u32);
        let _ = self.commit_generation();
    }
}

/// Lock-free read-only reader used by Rust GUI heads (`iced`, `gtk4-wayland`, `gpui`) and `wireloom-viewer --mode hud`.
pub struct ForzaShmReader {
    mmap: Mmap,
    last_generation: u64,
}

impl ForzaShmReader {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ForzaError> {
        let file = File::open(path.as_ref())?;
        let mmap = unsafe { Mmap::map(&file)? };
        if mmap.len() < FORZA_SHM_TOTAL_BYTES
            || mmap[0..4] != FORZA_SHM_MAGIC
            || read_u32_le(&mmap, 4) != FORZA_SHM_VERSION
        {
            return Err(ForzaError::InvalidShmHeader);
        }
        Ok(Self {
            mmap,
            last_generation: 0,
        })
    }

    #[inline]
    pub fn current_generation(&self) -> u64 {
        let gen_atomic = unsafe { &*(self.mmap.as_ptr().add(16) as *const AtomicU64) };
        gen_atomic.load(Ordering::Acquire)
    }

    #[inline]
    pub fn has_update(&self) -> bool {
        self.current_generation() != self.last_generation
    }

    #[inline]
    pub fn mark_seen(&mut self, generation: u64) {
        self.last_generation = generation;
    }

    #[inline]
    pub fn read_header(&self) -> ForzaShmHeader {
        let generation = self.current_generation();
        ForzaShmHeader {
            active_flags: read_u32_le(&self.mmap, 8),
            driver_count: read_u32_le(&self.mmap, 12),
            generation,
            primary_driver_idx: read_u32_le(&self.mmap, 24),
            secondary_driver_idx: read_u32_le(&self.mmap, 28),
            udp_hz_x10: read_u32_le(&self.mmap, 32),
            game_profile: GameProfile::from_u32(read_u32_le(&self.mmap, 36)),
            detected_game: DetectedGame::from_u32(read_u32_le(&self.mmap, 40)),
            udp_port: read_u32_le(&self.mmap, 44),
            udp_packets_total: read_u64_le(&self.mmap, 48),
            last_packet_unix_ms: read_u64_le(&self.mmap, 56),
            use_imperial: read_u32_le(&self.mmap, 108) != 0,
        }
    }

    /// Tear-free seqlock read of driver slot `idx` into caller-owned `out`.
    pub fn read_driver_into(&self, idx: usize, out: &mut ForzaDriverSlot) -> bool {
        if idx >= FORZA_MAX_DRIVERS {
            return false;
        }
        let off = OFFSET_DRIVERS + idx * FORZA_DRIVER_SLOT_SIZE;
        let ptr = unsafe { self.mmap.as_ptr().add(off) as *const ForzaDriverSlot };
        let seq_atomic = unsafe { &*(ptr as *const AtomicU64) };
        for _ in 0..8 {
            let s1 = seq_atomic.load(Ordering::Acquire);
            if s1 == 0 {
                return false;
            }
            if (s1 & 1) != 0 {
                std::hint::spin_loop();
                continue;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    ptr as *const u8,
                    out as *mut ForzaDriverSlot as *mut u8,
                    FORZA_DRIVER_SLOT_SIZE,
                );
            }
            fence(Ordering::Acquire);
            let s2 = seq_atomic.load(Ordering::Acquire);
            if s1 == s2 {
                out.seq = s2;
                return out.active != 0;
            }
        }
        false
    }

    /// Zero-allocation copy of chronological track points (oldest -> newest) into `out`.
    pub fn read_track_into(&self, secondary: bool, out: &mut [ForzaTrackPoint]) -> (usize, ForzaTrackBounds) {
        let base = if secondary { OFFSET_TRACK_SECONDARY } else { OFFSET_TRACK_PRIMARY };
        let write_idx = read_u32_le(&self.mmap, base) as usize % FORZA_TRACK_POINTS;
        let count = (read_u32_le(&self.mmap, base + 4) as usize).min(FORZA_TRACK_POINTS);
        let bounds = ForzaTrackBounds {
            min_x: read_f32_le(&self.mmap, base + 8),
            max_x: read_f32_le(&self.mmap, base + 12),
            min_z: read_f32_le(&self.mmap, base + 16),
            max_z: read_f32_le(&self.mmap, base + 20),
            valid: read_u32_le(&self.mmap, base + 24) != 0,
        };
        let to_copy = count.min(out.len());
        if to_copy == 0 {
            return (0, bounds);
        }
        let start = if count < FORZA_TRACK_POINTS {
            count - to_copy
        } else {
            (write_idx + FORZA_TRACK_POINTS - to_copy) % FORZA_TRACK_POINTS
        };
        let src_base = base + FORZA_TRACK_HEADER_SIZE;
        for (i, dst) in out.iter_mut().take(to_copy).enumerate() {
            let slot = (start + i) % FORZA_TRACK_POINTS;
            let p = unsafe { self.mmap.as_ptr().add(src_base + slot * 12) as *const ForzaTrackPoint };
            *dst = unsafe { std::ptr::read_unaligned(p) };
        }
        (to_copy, bounds)
    }

    /// Zero-allocation copy of chronological trace points (oldest -> newest) into `out`.
    pub fn read_trace_into(&self, out: &mut [ForzaTracePoint]) -> usize {
        let base = OFFSET_TRACE_PRIMARY;
        let write_idx = read_u32_le(&self.mmap, base) as usize % FORZA_TRACE_POINTS;
        let count = (read_u32_le(&self.mmap, base + 4) as usize).min(FORZA_TRACE_POINTS);
        let to_copy = count.min(out.len());
        if to_copy == 0 {
            return 0;
        }
        let start = if count < FORZA_TRACE_POINTS {
            count - to_copy
        } else {
            (write_idx + FORZA_TRACE_POINTS - to_copy) % FORZA_TRACE_POINTS
        };
        let src_base = base + FORZA_TRACE_HEADER_SIZE;
        for (i, dst) in out.iter_mut().take(to_copy).enumerate() {
            let slot = (start + i) % FORZA_TRACE_POINTS;
            let p = unsafe { self.mmap.as_ptr().add(src_base + slot * 16) as *const ForzaTracePoint };
            *dst = unsafe { std::ptr::read_unaligned(p) };
        }
        to_copy
    }

    /// Zero-allocation copy of chronological G-Force trail points (oldest -> newest) into `out`.
    pub fn read_g_trail_into(&self, out: &mut [ForzaGPoint]) -> usize {
        let base = OFFSET_G_TRAIL_PRIMARY;
        let write_idx = read_u32_le(&self.mmap, base) as usize % FORZA_G_TRAIL_POINTS;
        let count = (read_u32_le(&self.mmap, base + 4) as usize).min(FORZA_G_TRAIL_POINTS);
        let to_copy = count.min(out.len());
        if to_copy == 0 {
            return 0;
        }
        let start = if count < FORZA_G_TRAIL_POINTS {
            count - to_copy
        } else {
            (write_idx + FORZA_G_TRAIL_POINTS - to_copy) % FORZA_G_TRAIL_POINTS
        };
        let src_base = base + FORZA_G_TRAIL_HEADER_SIZE;
        for (i, dst) in out.iter_mut().take(to_copy).enumerate() {
            let slot = (start + i) % FORZA_G_TRAIL_POINTS;
            let p = unsafe { self.mmap.as_ptr().add(src_base + slot * 8) as *const ForzaGPoint };
            *dst = unsafe { std::ptr::read_unaligned(p) };
        }
        to_copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cars::copy_utf8_truncated;

    #[test]
    fn forza_shm_seqlock_and_rings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forza-telemetry.shm");
        let mut writer = ForzaShmWriter::create(&path).unwrap();
        let reader = ForzaShmReader::open(&path).unwrap();

        let mut slot = ForzaDriverSlot::default();
        slot.active = 1;
        slot.driver_hz_x10 = 1200;
        slot.id_len = copy_utf8_truncated("local", &mut slot.id_utf8) as u32;
        slot.name_len = copy_utf8_truncated("KBL-R", &mut slot.name_utf8) as u32;
        slot.car_name_len = copy_utf8_truncated("2023 Porsche 911 GT3 RS", &mut slot.car_name_utf8) as u32;
        slot.curr.speed_kph = 278.5;
        slot.curr.rpm = 8450.0;
        slot.curr.gear_raw = 5;
        writer.write_driver_slot(0, &slot);

        let mut bounds = ForzaTrackBounds::empty();
        bounds.expand(10.0, 20.0);
        bounds.expand(100.0, -50.0);
        writer.write_track_point(false, 0, ForzaTrackPoint { x: 10.0, z: 20.0, speed_kph: 120.0 }, 1, 1, bounds);
        writer.write_track_point(false, 1, ForzaTrackPoint { x: 100.0, z: -50.0, speed_kph: 260.0 }, 2, 2, bounds);
        writer.write_trace_point(0, ForzaTracePoint { t_sec: 1.0, speed_kph: 120.0, rpm_norm: 0.7, throttle: 1.0 }, 1, 1);
        writer.write_g_point(0, ForzaGPoint { g_lat: 1.2, g_long: 0.8 }, 1, 1);
        writer.write_header(&ForzaShmHeader {
            active_flags: FORZA_ACTIVE_STREAMING | FORZA_ACTIVE_DEMO,
            driver_count: 1,
            primary_driver_idx: 0,
            secondary_driver_idx: u32::MAX,
            udp_hz_x10: 1200,
            game_profile: GameProfile::Fh6,
            detected_game: DetectedGame::Fh6,
            ..Default::default()
        });
        let generation = writer.commit_generation();
        assert!(generation >= 1);
        assert!(reader.has_update());

        let hdr = reader.read_header();
        assert!(hdr.is_streaming());
        assert!(hdr.is_demo());
        assert_eq!(hdr.driver_count, 1);
        assert_eq!(hdr.udp_hz_x10, 1200);

        let mut read_slot = ForzaDriverSlot::default();
        assert!(reader.read_driver_into(0, &mut read_slot));
        assert_eq!(read_slot.id_str(), "local");
        assert_eq!(read_slot.name_str(), "KBL-R");
        assert_eq!(read_slot.car_name_str(), "2023 Porsche 911 GT3 RS");
        assert!((read_slot.curr.speed_kph - 278.5).abs() < 0.01);

        let mut pts = [ForzaTrackPoint::default(); 8];
        let (n, rb) = reader.read_track_into(false, &mut pts);
        assert_eq!(n, 2);
        assert!(rb.valid);
        assert!((pts[1].x - 100.0).abs() < 0.01);

        let mut tr = [ForzaTracePoint::default(); 8];
        assert_eq!(reader.read_trace_into(&mut tr), 1);
        let mut gp = [ForzaGPoint::default(); 8];
        assert_eq!(reader.read_g_trail_into(&mut gp), 1);
    }

    #[test]
    fn decimate_trace_minmax_preserves_spikes_and_reduces_vertices() {
        let mut trace = Vec::with_capacity(FORZA_TRACE_POINTS);
        for i in 0..FORZA_TRACE_POINTS {
            let saw = (i % 20) as f32 / 19.0;
            let spike = if i == 1234 { 385.0 } else { 150.0 + saw * 40.0 };
            let thr = if i == 2345 { 0.0 } else { 1.0 };
            trace.push(ForzaTracePoint {
                t_sec: i as f32 / 60.0,
                speed_kph: spike,
                rpm_norm: if i == 500 { 1.0 } else { 0.4 + saw * 0.5 },
                throttle: thr,
            });
        }
        let mut spd = Vec::new();
        let mut rpm = Vec::new();
        let mut thr = Vec::new();
        decimate_trace_minmax(&trace, 300, false, &mut spd, &mut rpm, &mut thr);
        assert!(spd.len() <= 600 && spd.len() >= 300);
        assert!(spd.iter().any(|&(_, v)| (v - 385.0).abs() < 0.01), "speed spike lost");
        assert!(rpm.iter().any(|&(_, v)| (v - 1.0).abs() < 0.01), "rpm peak lost");
        assert!(thr.iter().any(|&(_, v)| v.abs() < 0.01), "throttle drop lost");

        let mut damper = SpeedScaleDamper::default();
        let s1 = damper.update(&trace, false);
        assert!(s1 >= 320.0);
    }
}

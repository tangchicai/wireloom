use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

use memmap2::{Mmap, MmapMut};
use thiserror::Error;

pub const FRAME_RING_MAGIC: [u8; 4] = *b"WLFR";
pub const FRAME_RING_VERSION: u32 = 1;
pub const FRAME_RING_SLOTS: usize = 3;
pub const GLOBAL_HEADER_LEN: usize = 128;
pub const SLOT_HEADER_LEN: usize = 64;

/// Default per-slot capacity (16 MiB) — fits full 4K NV12 (12.44 MiB), 1440p RGBA8 (14.7 MiB),
/// and 1080p RGBA8 (8.3 MiB) across a lock-free triple-buffer.
pub const DEFAULT_SLOT_CAPACITY_BYTES: usize = 16 * 1024 * 1024;
/// Smaller slot capacity (4 MiB — fits 720p RGBA8 and 1080p NV12) ideal for tests and diagnostics.
pub const COMPACT_SLOT_CAPACITY_BYTES: usize = 4 * 1024 * 1024;

pub mod frame_flags {
    pub const KEYFRAME: u32 = 1 << 0;
    pub const ZERO_COPY: u32 = 1 << 1;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum PixelFormat {
    Nv12 = 1,
    Rgba8 = 2,
}

impl PixelFormat {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Nv12),
            2 => Some(Self::Rgba8),
            _ => None,
        }
    }

    pub fn expected_bytes(self, width: u32, height: u32) -> usize {
        let pixels = (width as usize).saturating_mul(height as usize);
        match self {
            Self::Nv12 => pixels.saturating_mul(3) / 2,
            Self::Rgba8 => pixels.saturating_mul(4),
        }
    }
}

#[derive(Debug, Error)]
pub enum FrameShmError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid shared-memory frame ring header")]
    InvalidHeader,
    #[error("frame payload ({len}B) exceeds slot capacity ({cap}B)")]
    FrameTooLarge { len: usize, cap: usize },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SharedTelemetryHeader {
    pub video_bitrate_kbps: u32,
    pub video_fps_x10: u32,
    pub rtt_ms: u32,
    pub effective_mtu: u32,
    pub loss_x100: u32,
    pub fec_x100: u32,
    pub zero_copy_active: bool,
    pub sharing: bool,
    pub watching: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct FrameMeta {
    pub frame_seq: u64,
    pub pts_us: u64,
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub stride_y: u32,
    pub stride_uv: u32,
    pub payload_len: u32,
    pub codec_id: u32,
    pub flags: u32,
}

#[derive(Clone, Debug)]
pub struct DecodedVideoFrame {
    pub meta: FrameMeta,
    pub data: Vec<u8>,
}

/// Computes the default local shared-memory frame ring path alongside `wireloomd`'s socket.
pub fn default_frame_shm_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg)
                .join("wireloom")
                .join("video-frames.shm");
        }
        std::env::temp_dir()
            .join("wireloom")
            .join("video-frames.shm")
    }
    #[cfg(windows)]
    {
        std::env::temp_dir()
            .join("wireloom")
            .join("video-frames.shm")
    }
}

fn total_ring_bytes(slot_capacity: usize) -> usize {
    GLOBAL_HEADER_LEN + FRAME_RING_SLOTS * (SLOT_HEADER_LEN + slot_capacity)
}

fn slot_offset(slot_idx: usize, slot_capacity: usize) -> usize {
    GLOBAL_HEADER_LEN + slot_idx * (SLOT_HEADER_LEN + slot_capacity)
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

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

fn write_u32_le(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn write_u64_le(buf: &mut [u8], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

/// Lock-free shared-memory triple-buffer writer owned by `wireloomd`'s `VideoEngine`.
/// Readers (`wireloom-viewer`) attach read-only with zero socket serialization overhead.
pub struct FrameRingWriter {
    path: PathBuf,
    slot_capacity: usize,
    mmap: MmapMut,
    next_seq: u64,
    active_slot: usize,
}

impl FrameRingWriter {
    pub fn create(path: impl AsRef<Path>, slot_capacity: usize) -> Result<Self, FrameShmError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let slot_capacity = (slot_capacity.max(64 * 1024) + 63) & !63;
        let total = total_ring_bytes(slot_capacity);

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        file.set_len(total as u64)?;

        // SAFETY: file is freshly created and sized to `total` bytes; only this writer mutates it.
        let mut mmap = unsafe { MmapMut::map_mut(&file)? };
        mmap[0..4].copy_from_slice(&FRAME_RING_MAGIC);
        write_u32_le(&mut mmap, 4, FRAME_RING_VERSION);
        write_u32_le(&mut mmap, 8, FRAME_RING_SLOTS as u32);
        write_u32_le(&mut mmap, 12, slot_capacity as u32);
        write_u64_le(&mut mmap, 16, 0);
        write_u32_le(&mut mmap, 24, 0);
        write_u32_le(&mut mmap, 28, std::process::id());
        mmap[32..GLOBAL_HEADER_LEN].fill(0);

        Ok(Self {
            path,
            slot_capacity,
            mmap,
            next_seq: 0,
            active_slot: FRAME_RING_SLOTS - 1,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn slot_capacity(&self) -> usize {
        self.slot_capacity
    }

    #[inline]
    fn atomic_u64(&self, off: usize) -> &AtomicU64 {
        debug_assert!(off.is_multiple_of(8) && off + 8 <= GLOBAL_HEADER_LEN);
        // SAFETY: `mmap` base is page-aligned (>= 4096B) and `off` is 8-byte aligned within header.
        unsafe { &*(self.mmap.as_ptr().add(off) as *const AtomicU64) }
    }

    #[inline]
    fn atomic_u32(&self, off: usize) -> &AtomicU32 {
        debug_assert!(off.is_multiple_of(4) && off + 4 <= GLOBAL_HEADER_LEN);
        // SAFETY: `mmap` base is page-aligned (>= 4096B) and `off` is 4-byte aligned within header.
        unsafe { &*(self.mmap.as_ptr().add(off) as *const AtomicU32) }
    }

    /// Resets the ring metadata so no stale frame from a previous watch session is exposed.
    /// Called only on explicit `start_watch()` / `stop_watch()` transitions (never while idle).
    pub fn clear(&mut self) {
        self.atomic_u64(16).store(0, Ordering::Release);
        self.atomic_u32(24).store(0, Ordering::Release);
        for slot in 0..FRAME_RING_SLOTS {
            let base = slot_offset(slot, self.slot_capacity);
            write_u64_le(&mut self.mmap, base, 0);
        }
        fence(Ordering::Release);
        self.next_seq = 0;
        self.active_slot = FRAME_RING_SLOTS - 1;
    }

    pub fn write_telemetry(&self, t: SharedTelemetryHeader) {
        self.atomic_u32(32)
            .store(t.video_bitrate_kbps, Ordering::Relaxed);
        self.atomic_u32(36)
            .store(t.video_fps_x10, Ordering::Relaxed);
        self.atomic_u32(40).store(t.rtt_ms, Ordering::Relaxed);
        self.atomic_u32(44)
            .store(t.effective_mtu, Ordering::Relaxed);
        self.atomic_u32(48).store(t.loss_x100, Ordering::Relaxed);
        self.atomic_u32(52).store(t.fec_x100, Ordering::Relaxed);
        self.atomic_u32(56)
            .store(u32::from(t.zero_copy_active), Ordering::Relaxed);
        let flags = u32::from(t.sharing) | (u32::from(t.watching) << 1);
        self.atomic_u32(60).store(flags, Ordering::Release);
    }

    /// Publishes a decoded video frame into the next free triple-buffer slot without locking.
    #[allow(clippy::too_many_arguments)]
    pub fn write_frame(
        &mut self,
        pts_us: u64,
        width: u32,
        height: u32,
        pixel_format: PixelFormat,
        stride_y: u32,
        stride_uv: u32,
        codec_id: u32,
        flags: u32,
        pixels: &[u8],
    ) -> Result<u64, FrameShmError> {
        if pixels.len() > self.slot_capacity {
            return Err(FrameShmError::FrameTooLarge {
                len: pixels.len(),
                cap: self.slot_capacity,
            });
        }
        let next_slot = (self.active_slot + 1) % FRAME_RING_SLOTS;
        let next_seq = self.next_seq.wrapping_add(1).max(1);
        let base = slot_offset(next_slot, self.slot_capacity);

        // Write slot header and pixel payload into the inactive slot first.
        write_u64_le(&mut self.mmap, base, next_seq);
        write_u64_le(&mut self.mmap, base + 8, pts_us);
        write_u32_le(&mut self.mmap, base + 16, width);
        write_u32_le(&mut self.mmap, base + 20, height);
        write_u32_le(&mut self.mmap, base + 24, pixel_format as u32);
        write_u32_le(&mut self.mmap, base + 28, stride_y);
        write_u32_le(&mut self.mmap, base + 32, stride_uv);
        write_u32_le(&mut self.mmap, base + 36, pixels.len() as u32);
        write_u32_le(&mut self.mmap, base + 40, codec_id);
        write_u32_le(&mut self.mmap, base + 44, flags);
        self.mmap[base + SLOT_HEADER_LEN..base + SLOT_HEADER_LEN + pixels.len()]
            .copy_from_slice(pixels);

        // Publish slot pointer & monotonic sequence with Release ordering so readers see full frame.
        fence(Ordering::Release);
        self.atomic_u32(24)
            .store(next_slot as u32, Ordering::Release);
        self.atomic_u64(16).store(next_seq, Ordering::Release);

        self.active_slot = next_slot;
        self.next_seq = next_seq;
        Ok(next_seq)
    }
}

/// Read-only shared-memory triple-buffer consumer used by `wireloom-viewer`.
pub struct FrameRingReader {
    path: PathBuf,
    slot_capacity: usize,
    mmap: Mmap,
    last_seq: u64,
}

impl FrameRingReader {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, FrameShmError> {
        let path = path.as_ref().to_path_buf();
        let file = File::open(&path)?;
        // SAFETY: read-only mapping of daemon-owned shared-memory ring file.
        let mmap = unsafe { Mmap::map(&file)? };
        if mmap.len() < GLOBAL_HEADER_LEN {
            return Err(FrameShmError::InvalidHeader);
        }
        if mmap[0..4] != FRAME_RING_MAGIC {
            return Err(FrameShmError::InvalidHeader);
        }
        let version = read_u32_le(&mmap, 4);
        let slots = read_u32_le(&mmap, 8) as usize;
        let slot_capacity = read_u32_le(&mmap, 12) as usize;
        if version != FRAME_RING_VERSION
            || slots != FRAME_RING_SLOTS
            || mmap.len() < total_ring_bytes(slot_capacity)
        {
            return Err(FrameShmError::InvalidHeader);
        }
        Ok(Self {
            path,
            slot_capacity,
            mmap,
            last_seq: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[inline]
    fn atomic_u64(&self, off: usize) -> &AtomicU64 {
        // SAFETY: page-aligned mmap header offset.
        unsafe { &*(self.mmap.as_ptr().add(off) as *const AtomicU64) }
    }

    #[inline]
    fn atomic_u32(&self, off: usize) -> &AtomicU32 {
        // SAFETY: page-aligned mmap header offset.
        unsafe { &*(self.mmap.as_ptr().add(off) as *const AtomicU32) }
    }

    pub fn current_seq(&self) -> u64 {
        self.atomic_u64(16).load(Ordering::Acquire)
    }

    /// Marks whatever sequence is currently in the ring as already seen so stale pre-open
    /// frames are skipped until a brand-new frame is written.
    pub fn skip_existing(&mut self) {
        self.last_seq = self.current_seq();
    }

    /// Resets the reader cursor back to 0 after observing a cleared ring (`current_seq() == 0`).
    pub fn reset_cursor(&mut self) {
        self.last_seq = 0;
    }

    pub fn has_new_frame(&self) -> bool {
        let seq = self.current_seq();
        seq != 0 && seq != self.last_seq
    }

    pub fn read_telemetry(&self) -> SharedTelemetryHeader {
        let flags = self.atomic_u32(60).load(Ordering::Acquire);
        SharedTelemetryHeader {
            video_bitrate_kbps: self.atomic_u32(32).load(Ordering::Relaxed),
            video_fps_x10: self.atomic_u32(36).load(Ordering::Relaxed),
            rtt_ms: self.atomic_u32(40).load(Ordering::Relaxed),
            effective_mtu: self.atomic_u32(44).load(Ordering::Relaxed),
            loss_x100: self.atomic_u32(48).load(Ordering::Relaxed),
            fec_x100: self.atomic_u32(52).load(Ordering::Relaxed),
            zero_copy_active: self.atomic_u32(56).load(Ordering::Relaxed) != 0,
            sharing: (flags & 1) != 0,
            watching: (flags & 2) != 0,
        }
    }

    /// Reads the newest frame into `dst` if `frame_seq` advanced since last read.
    /// Returns `Some(FrameMeta)` when a fresh tear-free frame was copied into `dst`.
    pub fn read_latest_into(&mut self, dst: &mut Vec<u8>) -> Option<FrameMeta> {
        for _ in 0..3 {
            let seq_before = self.atomic_u64(16).load(Ordering::Acquire);
            if seq_before == 0 || seq_before == self.last_seq {
                return None;
            }
            let slot = (self.atomic_u32(24).load(Ordering::Acquire) as usize) % FRAME_RING_SLOTS;
            let base = slot_offset(slot, self.slot_capacity);

            let slot_seq = read_u64_le(&self.mmap, base);
            let pts_us = read_u64_le(&self.mmap, base + 8);
            let width = read_u32_le(&self.mmap, base + 16);
            let height = read_u32_le(&self.mmap, base + 20);
            let pixel_format = PixelFormat::from_u32(read_u32_le(&self.mmap, base + 24))?;
            let stride_y = read_u32_le(&self.mmap, base + 28);
            let stride_uv = read_u32_le(&self.mmap, base + 32);
            let payload_len = read_u32_le(&self.mmap, base + 36) as usize;
            let codec_id = read_u32_le(&self.mmap, base + 40);
            let flags = read_u32_le(&self.mmap, base + 44);

            if payload_len == 0 || payload_len > self.slot_capacity {
                return None;
            }

            dst.resize(payload_len, 0);
            dst.copy_from_slice(
                &self.mmap[base + SLOT_HEADER_LEN..base + SLOT_HEADER_LEN + payload_len],
            );

            fence(Ordering::Acquire);
            let slot_seq_after = read_u64_le(&self.mmap, base);
            let seq_after = self.atomic_u64(16).load(Ordering::Acquire);
            if slot_seq == slot_seq_after && seq_after.wrapping_sub(slot_seq) < FRAME_RING_SLOTS as u64 {
                self.last_seq = slot_seq;
                return Some(FrameMeta {
                    frame_seq: slot_seq,
                    pts_us,
                    width,
                    height,
                    pixel_format,
                    stride_y,
                    stride_uv,
                    payload_len: payload_len as u32,
                    codec_id,
                    flags,
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_memory_triple_buffer_roundtrip_and_telemetry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frames.shm");
        let mut writer = FrameRingWriter::create(&path, COMPACT_SLOT_CAPACITY_BYTES).unwrap();
        let mut reader = FrameRingReader::open(&path).unwrap();

        writer.write_telemetry(SharedTelemetryHeader {
            video_bitrate_kbps: 50_000,
            video_fps_x10: 600,
            rtt_ms: 1,
            effective_mtu: 1408,
            loss_x100: 12,
            fec_x100: 800,
            zero_copy_active: true,
            sharing: false,
            watching: true,
        });

        let payload = vec![0x7Cu8; 320 * 180 * 4];
        let seq = writer
            .write_frame(
                123456,
                320,
                180,
                PixelFormat::Rgba8,
                320 * 4,
                0,
                3,
                frame_flags::KEYFRAME | frame_flags::ZERO_COPY,
                &payload,
            )
            .unwrap();
        assert_eq!(seq, 1);

        let mut buf = Vec::new();
        let meta = reader.read_latest_into(&mut buf).expect("fresh frame");
        assert_eq!(meta.frame_seq, 1);
        assert_eq!(meta.width, 320);
        assert_eq!(meta.height, 180);
        assert_eq!(meta.pixel_format, PixelFormat::Rgba8);
        assert_eq!(buf, payload);
        assert!(reader.read_latest_into(&mut buf).is_none());

        let tel = reader.read_telemetry();
        assert_eq!(tel.video_bitrate_kbps, 50_000);
        assert_eq!(tel.effective_mtu, 1408);
        assert!(tel.zero_copy_active);
        assert!(tel.watching);

        // Clearing the ring hides stale frames and allows subsequent streams starting at seq=1.
        writer.clear();
        assert_eq!(reader.current_seq(), 0);
        assert!(!reader.has_new_frame());
        reader.reset_cursor();
        let seq2 = writer
            .write_frame(
                223456,
                320,
                180,
                PixelFormat::Rgba8,
                320 * 4,
                0,
                3,
                frame_flags::KEYFRAME,
                &payload,
            )
            .unwrap();
        assert_eq!(seq2, 1);
        assert!(reader.has_new_frame());
        let meta2 = reader.read_latest_into(&mut buf).expect("fresh frame after clear");
        assert_eq!(meta2.frame_seq, 1);

        // Re-opening and calling skip_existing() ignores the already-present frame.
        let mut reader2 = FrameRingReader::open(&path).unwrap();
        reader2.skip_existing();
        assert!(!reader2.has_new_frame());
        assert!(reader2.read_latest_into(&mut buf).is_none());
    }
}

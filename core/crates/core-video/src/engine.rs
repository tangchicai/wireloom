use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tokio::sync::{Notify, broadcast, mpsc};
use tracing::{debug, info, warn};
use wireloom_crypto::NodeId;
use wireloom_net::{
    MediaPacketHeader, MediaPacketKind, MediaTransport, ReceivedMediaPacket, node_short_id,
    room_stream_id,
};

use crate::fec::{FecConfig, FecController, encode_frame_rs_fec};
use crate::frame_shm::{
    DEFAULT_SLOT_CAPACITY_BYTES, FrameRingWriter, FrameShmError, SharedTelemetryHeader,
    default_frame_shm_path, frame_flags,
};
use crate::packet::{
    NackPayload, PliPayload, VideoCodec, VideoShardHeader, decode_video_shard_payload,
    derive_video_shard_bytes, encode_video_shard_payload_into, video_frame_flags,
};
use crate::pipeline::{
    EncodedAccessUnit, NativeCaptureHandle, SyntheticBitrateSource, VideoCapabilities,
    VideoDecoderSession, VideoSourceMode, probe_video_capabilities,
    try_start_wayland_portal_capture,
};
use crate::reassembly::{FrameReassembler, RetransmitCache};

#[derive(Debug, Error)]
pub enum VideoError {
    #[error("shared-memory frame ring error: {0}")]
    FrameShm(#[from] FrameShmError),
    #[error("capture error: {0}")]
    Capture(String),
    #[error("invalid video action: {0}")]
    InvalidAction(String),
}

#[derive(Clone, Debug)]
pub struct VideoConfig {
    pub frame_shm_path: PathBuf,
    pub shm_slot_capacity_bytes: usize,
    pub default_source_mode: VideoSourceMode,
    pub fec: FecConfig,
    pub telemetry_interval: Duration,
    /// When true, skips invoking OS display portals during tests/headless mode.
    pub virtual_capture_only: bool,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            frame_shm_path: default_frame_shm_path(),
            shm_slot_capacity_bytes: DEFAULT_SLOT_CAPACITY_BYTES,
            default_source_mode: VideoSourceMode::Auto,
            fec: FecConfig::default(),
            telemetry_interval: Duration::from_millis(250),
            virtual_capture_only: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ShareParams {
    pub target_bitrate_mbps: u32,
    pub target_fps: u32,
    pub mtu_override: u32,
    pub source_mode: VideoSourceMode,
    pub width: u16,
    pub height: u16,
}

impl Default for ShareParams {
    fn default() -> Self {
        Self {
            target_bitrate_mbps: 50,
            target_fps: 60,
            mtu_override: 0,
            source_mode: VideoSourceMode::Auto,
            width: 1280,
            height: 720,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VideoStatus {
    pub sharing: bool,
    pub watching: bool,
    pub negotiated_mtu: u32,
    pub target_bitrate_mbps: u32,
    pub target_fps: u32,
    pub codec: VideoCodec,
    pub source_label: String,
    pub zero_copy_active: bool,
    pub frame_shm_path: PathBuf,
    pub active_viewers: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct VideoTelemetrySnapshot {
    pub sharing: bool,
    pub watching: bool,
    pub video_bitrate_kbps: u32,
    pub video_fps: f32,
    pub effective_mtu: u32,
    pub packet_loss_percent: f32,
    pub fec_overhead_percent: f32,
    pub zero_copy_active: bool,
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub frames_sent: u64,
    pub frames_completed: u64,
    pub frames_fec_recovered: u64,
    pub frames_dropped: u64,
    pub nacks_sent: u64,
    pub nacks_retransmitted: u64,
    pub plis_sent: u64,
    pub plis_received: u64,
    pub keyframes_sent: u64,
}

impl Default for VideoTelemetrySnapshot {
    fn default() -> Self {
        Self {
            sharing: false,
            watching: false,
            video_bitrate_kbps: 0,
            video_fps: 0.0,
            effective_mtu: 1408,
            packet_loss_percent: 0.0,
            fec_overhead_percent: 0.0,
            zero_copy_active: false,
            codec: VideoCodec::H264,
            width: 0,
            height: 0,
            frames_sent: 0,
            frames_completed: 0,
            frames_fec_recovered: 0,
            frames_dropped: 0,
            nacks_sent: 0,
            nacks_retransmitted: 0,
            plis_sent: 0,
            plis_received: 0,
            keyframes_sent: 0,
        }
    }
}

#[derive(Clone, Debug)]
struct ActiveShareConfig {
    target_bitrate_mbps: u32,
    effective_bitrate_kbps: u32,
    target_fps: u32,
    mtu_override: Option<u32>,
    codec: VideoCodec,
    source_label: String,
    width: u16,
    height: u16,
    zero_copy_active: bool,
}

struct EngineShared {
    local_node_id: NodeId,
    local_short_id: [u8; 8],
    stream_id: u32,
    config: VideoConfig,
    caps: RwLock<VideoCapabilities>,
    transport: MediaTransport,

    sharing: AtomicBool,
    watching: AtomicBool,
    shutdown: AtomicBool,
    force_keyframe: AtomicBool,
    reset_rx_epoch: AtomicU64,
    effective_mtu: AtomicU32,

    share_cfg: RwLock<ActiveShareConfig>,
    native_capture: Mutex<Option<NativeCaptureHandle>>,
    viewer_peers: Mutex<HashMap<NodeId, SocketAddr>>,
    sharer_peer: Mutex<Option<(NodeId, SocketAddr)>>,
    retransmit_cache: Mutex<RetransmitCache>,
    fec_controller: Mutex<FecController>,
    frame_ring: Mutex<Option<FrameRingWriter>>,

    frames_sent: AtomicU64,
    keyframes_sent: AtomicU64,
    nacks_retransmitted: AtomicU64,
    plis_received: AtomicU64,
    tx_bitrate_kbps: AtomicU32,
    tx_fps_x10: AtomicU32,
    tx_fec_x100: AtomicU32,

    telemetry: RwLock<VideoTelemetrySnapshot>,
    telemetry_tx: broadcast::Sender<VideoTelemetrySnapshot>,

    /// Condvar parking `wl-video-tx` with 0 wakeups/sec whenever `!sharing && !shutdown`.
    tx_park_mu: Mutex<()>,
    tx_park_cv: Condvar,
    /// Async wakeup for `inbound_video_rx_loop` when watching starts or daemon shuts down.
    watch_notify: Notify,
    shutdown_notify: Notify,
}

/// M5 50Mbps / 60~120fps GPU Zero-Copy Screen Share Engine:
/// - Adaptive `1408` MTU (`DF=1`) shard framing (`1304B` even shards -> exact `1408B` wire datagram)
/// - Leopard Reed-Solomon FEC (`0%..25%` adaptive parity, runtime AVX2/SSSE3/NoSimd `x86-64-v2` safe)
/// - `P1` NACK retransmit cache & PLI immediate IDR keyframe recovery
/// - Strict `P2` token-bucket pacing (NEVER preempts `P0` Opus voice)
/// - Lock-free shared-memory triple-buffer (`video-frames.shm`) for independent native `wireloom-viewer`
#[derive(Clone)]
pub struct VideoEngine {
    shared: Arc<EngineShared>,
}

impl VideoEngine {
    pub fn start(
        local_node_id: NodeId,
        transport: MediaTransport,
        video_rx: mpsc::Receiver<ReceivedMediaPacket>,
        video_control_rx: mpsc::Receiver<ReceivedMediaPacket>,
        config: VideoConfig,
    ) -> Self {
        let caps = if config.virtual_capture_only {
            VideoCapabilities::default()
        } else {
            probe_video_capabilities()
        };
        let initial_mtu = transport.local_mtu();
        // Zero-idle disk writes: initialize `video-frames.shm` lazily when `start_watch()` is called
        // so an idle daemon never creates or dirties a 50 MB SHM file on startup.
        let (telemetry_tx, _) = broadcast::channel(64);
        let shared = Arc::new(EngineShared {
            local_node_id,
            local_short_id: node_short_id(&local_node_id),
            stream_id: room_stream_id("screen-share-v1"),
            config: config.clone(),
            caps: RwLock::new(caps),
            transport,
            sharing: AtomicBool::new(false),
            watching: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            force_keyframe: AtomicBool::new(false),
            reset_rx_epoch: AtomicU64::new(0),
            effective_mtu: AtomicU32::new(initial_mtu),
            share_cfg: RwLock::new(ActiveShareConfig {
                target_bitrate_mbps: 50,
                effective_bitrate_kbps: 50_000,
                target_fps: 60,
                mtu_override: None,
                codec: VideoCodec::WireLoomTest,
                source_label: "Test Pattern".into(),
                width: 1280,
                height: 720,
                zero_copy_active: false,
            }),
            native_capture: Mutex::new(None),
            viewer_peers: Mutex::new(HashMap::new()),
            sharer_peer: Mutex::new(None),
            retransmit_cache: Mutex::new(RetransmitCache::new(32, Duration::from_millis(320))),
            fec_controller: Mutex::new(FecController::new(config.fec)),
            frame_ring: Mutex::new(None),
            frames_sent: AtomicU64::new(0),
            keyframes_sent: AtomicU64::new(0),
            nacks_retransmitted: AtomicU64::new(0),
            plis_received: AtomicU64::new(0),
            tx_bitrate_kbps: AtomicU32::new(0),
            tx_fps_x10: AtomicU32::new(0),
            tx_fec_x100: AtomicU32::new(0),
            telemetry: RwLock::new(VideoTelemetrySnapshot {
                effective_mtu: initial_mtu,
                ..Default::default()
            }),
            telemetry_tx,
            tx_park_mu: Mutex::new(()),
            tx_park_cv: Condvar::new(),
            watch_notify: Notify::new(),
            shutdown_notify: Notify::new(),
        });

        tokio::spawn(inbound_video_rx_loop(shared.clone(), video_rx));
        tokio::spawn(inbound_video_control_loop(shared.clone(), video_control_rx));

        let tx_shared = shared.clone();
        let _ = std::thread::Builder::new()
            .name("wl-video-tx".into())
            .spawn(move || video_tx_thread(tx_shared));

        Self { shared }
    }

    pub fn capabilities(&self) -> VideoCapabilities {
        self.shared.caps.read().expect("caps rwlock").clone()
    }

    pub fn frame_shm_path(&self) -> &Path {
        &self.shared.config.frame_shm_path
    }

    pub fn subscribe_telemetry(&self) -> broadcast::Receiver<VideoTelemetrySnapshot> {
        self.shared.telemetry_tx.subscribe()
    }

    pub fn telemetry(&self) -> VideoTelemetrySnapshot {
        *self.shared.telemetry.read().expect("telemetry rwlock")
    }

    pub fn status(&self) -> VideoStatus {
        let cfg = self.shared.share_cfg.read().expect("share_cfg rwlock");
        let active_viewers = self.shared.viewer_peers.lock().expect("viewers lock").len();
        VideoStatus {
            sharing: self.shared.sharing.load(Ordering::Relaxed),
            watching: self.shared.watching.load(Ordering::Relaxed),
            negotiated_mtu: self.shared.effective_mtu.load(Ordering::Relaxed),
            target_bitrate_mbps: cfg.target_bitrate_mbps,
            target_fps: cfg.target_fps,
            codec: cfg.codec,
            source_label: cfg.source_label.clone(),
            zero_copy_active: cfg.zero_copy_active,
            frame_shm_path: self.shared.config.frame_shm_path.clone(),
            active_viewers,
        }
    }

    /// Starts screen sharing at the requested bitrate (10/25/50/80 Mbps), FPS (60/120),
    /// and MTU (0 = auto from bound WireGuard interface, e.g. 1408).
    pub async fn start_share(&self, params: ShareParams) -> Result<VideoStatus, VideoError> {
        let mbps = if params.target_bitrate_mbps == 0 {
            50
        } else {
            params.target_bitrate_mbps.clamp(2, 100)
        };
        let fps = if params.target_fps == 0 {
            60
        } else {
            params.target_fps.clamp(15, 120)
        };
        let mtu_override = (params.mtu_override >= 576).then_some(params.mtu_override);
        let eff_mtu = mtu_override.unwrap_or_else(|| self.shared.transport.local_mtu());
        self.shared.effective_mtu.store(eff_mtu, Ordering::Relaxed);
        if let Some(m) = mtu_override {
            self.shared.transport.set_local_mtu(m);
        }

        // Stop any previous capture handle first
        *self.shared.native_capture.lock().expect("cap lock") = None;

        // Re-probe capabilities dynamically so WAYLAND_DISPLAY / PipeWire started after daemon boot are seen!
        let live_caps = if self.shared.config.virtual_capture_only {
            VideoCapabilities::default()
        } else {
            let fresh = probe_video_capabilities();
            *self.shared.caps.write().expect("caps rwlock") = fresh.clone();
            fresh
        };

        let effective_mode = if self.shared.config.virtual_capture_only {
            VideoSourceMode::TestPattern
        } else {
            params.source_mode
        };

        let mut codec = VideoCodec::WireLoomTest;
        let mut source_label = "Test Pattern (synthetic)".to_string();
        let mut width = params.width.max(320);
        let mut height = params.height.max(180);
        let mut zero_copy = false;

        match effective_mode {
            VideoSourceMode::NativePortal => {
                let handle =
                    try_start_wayland_portal_capture(mbps, fps, &live_caps)
                        .await
                        .map_err(VideoError::Capture)?;
                codec = handle.codec;
                source_label = handle.source_label.clone();
                width = handle.width;
                height = handle.height;
                zero_copy = handle.zero_copy_active;
                *self.shared.native_capture.lock().expect("cap lock") = Some(handle);
            }
            VideoSourceMode::Auto => {
                match try_start_wayland_portal_capture(mbps, fps, &live_caps).await {
                    Ok(handle) => {
                        codec = handle.codec;
                        source_label = handle.source_label.clone();
                        width = handle.width;
                        height = handle.height;
                        zero_copy = handle.zero_copy_active;
                        *self.shared.native_capture.lock().expect("cap lock") = Some(handle);
                    }
                    Err(reason) => {
                        source_label = format!("Test Pattern (fallback: {reason})");
                        info!(
                            "native portal capture unavailable ({reason}); using built-in {mbps}Mbps@{fps}fps WireLoomTest stream"
                        );
                    }
                }
            }
            VideoSourceMode::TestPattern => {}
        }

        {
            let mut cfg = self.shared.share_cfg.write().expect("share_cfg rwlock");
            cfg.target_bitrate_mbps = mbps;
            cfg.effective_bitrate_kbps = mbps * 1000;
            cfg.target_fps = fps;
            cfg.mtu_override = mtu_override;
            cfg.codec = codec;
            cfg.source_label = source_label;
            cfg.width = width;
            cfg.height = height;
            cfg.zero_copy_active = zero_copy;
        }

        // Pace P2 video smoothly (giving 20% headroom for RS-FEC parity shards); P0 voice always preempts.
        let pacer_bps = (mbps as u64) * 1_200_000;
        self.shared.transport.pacer().set_p2_bitrate_bps(pacer_bps);
        self.shared.force_keyframe.store(true, Ordering::Release);
        self.shared.sharing.store(true, Ordering::Release);
        {
            let _g = self.shared.tx_park_mu.lock().expect("tx_park lock");
            self.shared.tx_park_cv.notify_one();
        }

        info!(
            "screen share started: {}Mbps@{}fps mtu={} codec={} zero_copy={}",
            mbps,
            fps,
            eff_mtu,
            codec.as_str(),
            zero_copy
        );
        Ok(self.status())
    }

    pub fn stop_share(&self) -> VideoStatus {
        self.shared.sharing.store(false, Ordering::Release);
        *self.shared.native_capture.lock().expect("cap lock") = None;
        self.shared.tx_bitrate_kbps.store(0, Ordering::Relaxed);
        self.shared.tx_fps_x10.store(0, Ordering::Relaxed);
        self.publish_telemetry_snapshot();
        info!("screen share stopped");
        self.status()
    }

    pub fn start_watch(&self, sharer: Option<(NodeId, SocketAddr)>) -> VideoStatus {
        {
            let mut ring_guard = self.shared.frame_ring.lock().expect("ring lock");
            if let Some(w) = ring_guard.as_mut() {
                w.clear();
            } else {
                match FrameRingWriter::create(
                    &self.shared.config.frame_shm_path,
                    self.shared.config.shm_slot_capacity_bytes,
                ) {
                    Ok(w) => *ring_guard = Some(w),
                    Err(e) => warn!(
                        "failed to initialize video shared-memory ring at {}: {e}",
                        self.shared.config.frame_shm_path.display()
                    ),
                }
            }
        }
        if let Some(pair) = sharer {
            *self.shared.sharer_peer.lock().expect("sharer lock") = Some(pair);
        }
        self.shared.reset_rx_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.watching.store(true, Ordering::Release);
        self.shared.watch_notify.notify_waiters();
        // Proactively ask sharer for an immediate IDR keyframe if known.
        self.send_pli_to_sharer(0, 2);
        self.publish_telemetry_snapshot();
        info!("video watch mode active (shm={})", self.frame_shm_path().display());
        self.status()
    }

    pub fn stop_watch(&self) -> VideoStatus {
        self.shared.watching.store(false, Ordering::Release);
        self.shared.reset_rx_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.watch_notify.notify_waiters();
        *self.shared.sharer_peer.lock().expect("sharer lock") = None;
        if let Some(w) = self.shared.frame_ring.lock().expect("ring lock").as_mut() {
            w.clear();
        }
        self.publish_telemetry_snapshot();
        info!("video watch mode stopped");
        self.status()
    }

    /// Registers a watching peer's UDP media address to receive paced P2 video & RS-FEC shards.
    pub fn upsert_viewer_peer(&self, peer_id: NodeId, udp_addr: SocketAddr) {
        self.shared
            .viewer_peers
            .lock()
            .expect("viewers lock")
            .insert(peer_id, udp_addr);
        // Force immediate keyframe so newly joined viewer renders on frame 1!
        self.shared.force_keyframe.store(true, Ordering::Release);
    }

    pub fn remove_viewer_peer(&self, peer_id: &NodeId) {
        self.shared
            .viewer_peers
            .lock()
            .expect("viewers lock")
            .remove(peer_id);
    }

    pub fn set_sharer_peer(&self, peer_id: NodeId, udp_addr: SocketAddr) {
        let mut guard = self.shared.sharer_peer.lock().expect("sharer lock");
        let changed = guard
            .as_ref()
            .is_none_or(|(prev_id, prev_addr)| *prev_id != peer_id || *prev_addr != udp_addr);
        *guard = Some((peer_id, udp_addr));
        if changed {
            self.shared.reset_rx_epoch.fetch_add(1, Ordering::AcqRel);
        }
    }

    pub fn active_sharer_peer(&self) -> Option<(NodeId, SocketAddr)> {
        *self.shared.sharer_peer.lock().expect("sharer lock")
    }

    pub fn active_viewer_ids(&self) -> Vec<NodeId> {
        self.shared
            .viewer_peers
            .lock()
            .expect("viewers lock")
            .keys()
            .copied()
            .collect()
    }

    pub fn remove_peer(&self, peer_id: &NodeId) {
        self.remove_viewer_peer(peer_id);
        let mut sharer = self.shared.sharer_peer.lock().expect("sharer lock");
        if sharer.as_ref().is_some_and(|(id, _)| id == peer_id) {
            *sharer = None;
        }
    }

    pub fn force_keyframe(&self) {
        self.shared.force_keyframe.store(true, Ordering::Release);
    }

    pub fn request_keyframe_from_sharer(&self) {
        self.send_pli_to_sharer(0, 3);
    }

    pub fn on_bitrate_hint_kbps(&self, bitrate_kbps: u32) {
        let clamped = bitrate_kbps.clamp(1_000, 100_000);
        {
            let mut cfg = self.shared.share_cfg.write().expect("share_cfg rwlock");
            cfg.effective_bitrate_kbps = clamped;
        }
        self.shared
            .transport
            .pacer()
            .set_p2_bitrate_bps((clamped as u64) * 1_200);
    }

    pub fn update_fec_loss_feedback(&self, loss_percent: f32) {
        self.shared
            .fec_controller
            .lock()
            .expect("fec lock")
            .update_observed_loss(loss_percent);
    }

    fn send_pli_to_sharer(&self, last_good_frame_id: u32, reason: u8) {
        let dest = self
            .shared
            .sharer_peer
            .lock()
            .expect("sharer lock")
            .map(|(_, addr)| addr);
        let Some(dest) = dest else {
            return;
        };
        send_pli_packet(&self.shared, dest, last_good_frame_id, reason);
    }

    fn publish_telemetry_snapshot(&self) {
        let sharing = self.shared.sharing.load(Ordering::Relaxed);
        let watching = self.shared.watching.load(Ordering::Relaxed);
        let snap = {
            let mut t = self.shared.telemetry.write().expect("telemetry rwlock");
            t.sharing = sharing;
            t.watching = watching;
            if !sharing && !watching {
                t.video_bitrate_kbps = 0;
                t.video_fps = 0.0;
                t.fec_overhead_percent = 0.0;
            }
            *t
        };
        let _ = self.shared.telemetry_tx.send(snap);
    }

    pub fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::Release);
        self.stop_share();
        self.stop_watch();
        {
            let _g = self.shared.tx_park_mu.lock().expect("tx_park lock");
            self.shared.tx_park_cv.notify_all();
        }
        self.shared.watch_notify.notify_waiters();
        self.shared.shutdown_notify.notify_waiters();
    }
}

fn send_nack_packet(shared: &EngineShared, dest: SocketAddr, nack: &NackPayload) {
    let hdr = MediaPacketHeader {
        kind: MediaPacketKind::MediaControl,
        flags: 0,
        reserved: 0,
        sender_short_id: shared.local_short_id,
        stream_id: shared.stream_id,
        seq: nack.frame_id,
        timestamp: 0,
        sent_at_us: now_unix_us(),
    };
    let _ = shared.transport.send_packet(dest, hdr, &nack.encode());
}

fn send_pli_packet(shared: &EngineShared, dest: SocketAddr, last_good_frame_id: u32, reason: u8) {
    let pli = PliPayload {
        last_good_frame_id,
        reason,
    };
    let hdr = MediaPacketHeader {
        kind: MediaPacketKind::MediaControl,
        flags: 0,
        reserved: 0,
        sender_short_id: shared.local_short_id,
        stream_id: shared.stream_id,
        seq: last_good_frame_id,
        timestamp: 0,
        sent_at_us: now_unix_us(),
    };
    let _ = shared.transport.send_packet(dest, hdr, &pli.encode());
}

fn video_tx_thread(shared: Arc<EngineShared>) {
    let mut synthetic = SyntheticBitrateSource::new(1280, 720, 60);
    let mut frame_id: u32 = 0;
    let mut udp_seq: u32 = 0;
    let mut win_start = Instant::now();
    let mut win_bytes: u64 = 0;
    let mut win_frames: u64 = 0;
    let mut last_tick = Instant::now();
    let start_epoch = Instant::now();
    let mut targets: Vec<SocketAddr> = Vec::with_capacity(8);
    let mut shard_payload_buf: Vec<u8> = Vec::with_capacity(1408);

    while !shared.shutdown.load(Ordering::Acquire) {
        if !shared.sharing.load(Ordering::Acquire) {
            let mut guard = shared.tx_park_mu.lock().expect("tx_park lock");
            while !shared.sharing.load(Ordering::Acquire)
                && !shared.shutdown.load(Ordering::Acquire)
            {
                guard = shared.tx_park_cv.wait(guard).expect("tx_park condvar wait");
            }
            if shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            last_tick = Instant::now();
            win_start = Instant::now();
            win_bytes = 0;
            win_frames = 0;
            continue;
        }

        let cfg = shared.share_cfg.read().expect("share_cfg rwlock").clone();
        let has_native = shared.native_capture.lock().expect("cap lock").is_some();

        // For synthetic TestPattern, pace generation at target_fps.
        // For real H.264/HEVC capture (already frame-paced by ffmpeg/gst), drain strictly ONE frame
        // at a time in FIFO order without discarding intermediate P-frames (which causes H.264 mosaic!).
        if !has_native {
            let frame_interval =
                Duration::from_secs_f64(1.0 / (cfg.target_fps.clamp(15, 120) as f64));
            let now = Instant::now();
            if now < last_tick + frame_interval {
                let rem = (last_tick + frame_interval).saturating_duration_since(now);
                std::thread::sleep(rem.min(Duration::from_millis(8)));
                continue;
            }
            last_tick = Instant::now();
        }

        let force_idr = shared.force_keyframe.swap(false, Ordering::AcqRel);
        let pts_us = start_epoch.elapsed().as_micros() as u64;

        let mut capture_disconnected = false;
        let maybe_native_au: Option<EncodedAccessUnit> = {
            let guard = shared.native_capture.lock().expect("cap lock");
            guard.as_ref().and_then(|h| match h.rx.try_recv() {
                Ok(au) => Some(au),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    capture_disconnected = true;
                    None
                }
            })
        };

        if capture_disconnected {
            warn!(
                "native video capture subprocess exited unexpectedly; falling back to diagnostic stream"
            );
            *shared.native_capture.lock().expect("cap lock") = None;
            let mut wcfg = shared.share_cfg.write().expect("share_cfg rwlock");
            wcfg.codec = VideoCodec::WireLoomTest;
            wcfg.zero_copy_active = false;
            wcfg.source_label = "Capture exited (fallback TestPattern)".into();
        }

        let au = match maybe_native_au {
            Some(native) => {
                // NEVER forge `is_keyframe = true` on a non-IDR H.264/HEVC P-frame —
                // only genuine IDR frames (SPS+PPS+IDR from AnnexBFrameSplitter) carry the keyframe flag.
                native
            }
            None => {
                if shared.native_capture.lock().expect("cap lock").is_some() {
                    // Wait briefly for next real encoded frame without busy-spinning or mixing synthetic frames.
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                synthetic.next_frame(
                    cfg.width,
                    cfg.height,
                    cfg.effective_bitrate_kbps,
                    cfg.target_fps,
                    force_idr,
                    pts_us,
                )
            }
        };

        targets.clear();
        {
            let viewers = shared.viewer_peers.lock().expect("viewers lock");
            targets.extend(viewers.values().copied());
        }

        if targets.is_empty() {
            continue;
        }

        let eff_mtu = cfg
            .mtu_override
            .unwrap_or_else(|| shared.transport.local_mtu());
        shared.effective_mtu.store(eff_mtu, Ordering::Relaxed);
        let max_shard = derive_video_shard_bytes(eff_mtu, false);

        let est_data_shards = au.bytes.len().div_ceil(max_shard);
        let parity_count = shared
            .fec_controller
            .lock()
            .expect("fec lock")
            .compute_parity_shards(est_data_shards, au.is_keyframe);

        let Ok(encoded) = encode_frame_rs_fec(&au.bytes, max_shard, parity_count) else {
            continue;
        };

        frame_id = frame_id.wrapping_add(1).max(1);
        let mut flags = 0u8;
        if au.is_keyframe {
            flags |= video_frame_flags::KEYFRAME;
            shared.keyframes_sent.fetch_add(1, Ordering::Relaxed);
        }
        if au.zero_copy_src {
            flags |= video_frame_flags::ZERO_COPY_SRC;
        }

        let header_template = VideoShardHeader {
            frame_id,
            frame_total_bytes: encoded.frame_total_bytes as u32,
            shard_idx: 0,
            data_shards: encoded.data_shards.len() as u16,
            parity_shards: encoded.parity_shards.len() as u16,
            shard_size: encoded.shard_size as u16,
            width: au.width,
            height: au.height,
            frame_flags: flags,
            codec: au.codec,
            fps_x10: (cfg.target_fps * 10) as u16,
        };

        let fec_overhead_pct = encoded.overhead_percent();
        shared
            .tx_fec_x100
            .store((fec_overhead_pct * 100.0) as u32, Ordering::Relaxed);

        let sent_base_us = now_unix_us();
        let ts_90khz = ((pts_us * 9) / 100) as u32;

        // Enqueue all data shards (`P2Video`) reusing `shard_payload_buf` (zero per-shard Vec allocs).
        for (idx, shard) in encoded.data_shards.iter().enumerate() {
            let mut sh = header_template;
            sh.shard_idx = idx as u16;
            encode_video_shard_payload_into(&sh, shard, &mut shard_payload_buf);
            for &dest in &targets {
                udp_seq = udp_seq.wrapping_add(1);
                let hdr = MediaPacketHeader {
                    kind: MediaPacketKind::VideoChunk,
                    flags: 0,
                    reserved: 0,
                    sender_short_id: shared.local_short_id,
                    stream_id: shared.stream_id,
                    seq: udp_seq,
                    timestamp: ts_90khz,
                    sent_at_us: sent_base_us.wrapping_add(idx as u64),
                };
                if shared
                    .transport
                    .send_packet(dest, hdr, &shard_payload_buf)
                    .is_ok()
                {
                    win_bytes += shard_payload_buf.len() as u64;
                }
            }
        }

        // Enqueue all RS-FEC parity shards (`P2Video`, `MediaPacketKind::VideoFec`)
        for (idx, shard) in encoded.parity_shards.iter().enumerate() {
            let mut sh = header_template;
            sh.shard_idx = idx as u16;
            encode_video_shard_payload_into(&sh, shard, &mut shard_payload_buf);
            for &dest in &targets {
                udp_seq = udp_seq.wrapping_add(1);
                let hdr = MediaPacketHeader {
                    kind: MediaPacketKind::VideoFec,
                    flags: 0,
                    reserved: 0,
                    sender_short_id: shared.local_short_id,
                    stream_id: shared.stream_id,
                    seq: udp_seq,
                    timestamp: ts_90khz,
                    sent_at_us: sent_base_us
                        .wrapping_add((encoded.data_shards.len() + idx) as u64),
                };
                if shared
                    .transport
                    .send_packet(dest, hdr, &shard_payload_buf)
                    .is_ok()
                {
                    win_bytes += shard_payload_buf.len() as u64;
                }
            }
        }

        // Store data shards in sender RetransmitCache for sub-RTT P1 NACK replay.
        shared
            .retransmit_cache
            .lock()
            .expect("retransmit lock")
            .insert(header_template, encoded.data_shards);

        shared.frames_sent.fetch_add(1, Ordering::Relaxed);
        win_frames += 1;

        let win_dt = Instant::now().saturating_duration_since(win_start);
        if win_dt >= shared.config.telemetry_interval {
            let secs = win_dt.as_secs_f64().max(0.001);
            let kbps = ((win_bytes as f64 * 8.0) / secs / 1000.0) as u32;
            let fps_val = (win_frames as f64 / secs) as f32;
            shared.tx_bitrate_kbps.store(kbps, Ordering::Relaxed);
            shared
                .tx_fps_x10
                .store((fps_val * 10.0) as u32, Ordering::Relaxed);

            // If we're sharing (and not simultaneously watching a separate stream), publish TX telemetry.
            if !shared.watching.load(Ordering::Relaxed) {
                let snap = {
                    let mut t = shared.telemetry.write().expect("telemetry rwlock");
                    t.sharing = true;
                    t.watching = false;
                    t.video_bitrate_kbps = kbps;
                    t.video_fps = fps_val;
                    t.effective_mtu = eff_mtu;
                    t.fec_overhead_percent = fec_overhead_pct;
                    t.zero_copy_active = au.zero_copy_src;
                    t.codec = au.codec;
                    t.width = au.width;
                    t.height = au.height;
                    t.frames_sent = shared.frames_sent.load(Ordering::Relaxed);
                    t.keyframes_sent = shared.keyframes_sent.load(Ordering::Relaxed);
                    t.nacks_retransmitted = shared.nacks_retransmitted.load(Ordering::Relaxed);
                    t.plis_received = shared.plis_received.load(Ordering::Relaxed);
                    *t
                };
                let _ = shared.telemetry_tx.send(snap);
            }

            win_start = Instant::now();
            win_bytes = 0;
            win_frames = 0;
        }
    }
}

async fn inbound_video_rx_loop(
    shared: Arc<EngineShared>,
    mut video_rx: mpsc::Receiver<ReceivedMediaPacket>,
) {
    let mut reassembler = FrameReassembler::default();
    let mut last_tel_emit = Instant::now();
    let mut last_reset_epoch = shared.reset_rx_epoch.load(Ordering::Acquire);
    let mut last_sender_src: Option<SocketAddr> = None;
    let mut last_frame_completed_at = Instant::now();
    let mut last_keepalive_pli_at = Instant::now();

    // Offload video decoding & shared-memory frame writes to a dedicated OS thread so the
    // Tokio async network reactor NEVER stalls behind frame decoding (protecting P0 voice RX!).
    // Deep FIFO (24 encoded AUs) prevents dropping H.264 P-frames during heavy motion decode bursts.
    let (dec_tx, dec_rx) =
        std::sync::mpsc::sync_channel::<crate::reassembly::AssembledVideoFrame>(24);
    let dec_shared = shared.clone();
    let _ = std::thread::Builder::new()
        .name("wl-video-dec".into())
        .spawn(move || video_decode_thread(dec_shared, dec_rx));

    loop {
        if shared.shutdown.load(Ordering::Acquire) {
            break;
        }

        // Zero-idle CPU & zero-idle SHM writes: when not watching, do NOT arm any 10ms timer
        // or touch `video-frames.shm`; park strictly on `watch_notify` / `shutdown_notify` / `video_rx`.
        if !shared.watching.load(Ordering::Acquire) {
            tokio::select! {
                _ = shared.shutdown_notify.notified() => break,
                _ = shared.watch_notify.notified() => {
                    last_tel_emit = Instant::now();
                    last_frame_completed_at = Instant::now();
                    last_keepalive_pli_at = Instant::now();
                    continue;
                }
                maybe_pkt = video_rx.recv() => {
                    if maybe_pkt.is_none() {
                        break;
                    }
                    continue;
                }
            }
        }

        let cur_epoch = shared.reset_rx_epoch.load(Ordering::Acquire);
        if cur_epoch != last_reset_epoch {
            last_reset_epoch = cur_epoch;
            reassembler.reset();
            last_sender_src = None;
            last_frame_completed_at = Instant::now();
        }

        let events = tokio::select! {
            _ = shared.shutdown_notify.notified() => break,
            _ = shared.watch_notify.notified() => continue,
            maybe_pkt = video_rx.recv() => {
                let Some(pkt) = maybe_pkt else { break };
                if !shared.watching.load(Ordering::Acquire) {
                    continue;
                }
                let is_parity = pkt.header.kind == MediaPacketKind::VideoFec;
                let Ok((sh, shard_data)) = decode_video_shard_payload(&pkt.payload) else {
                    continue;
                };
                // Reset reassembler cleanly whenever the video source changes or a sharer restarts
                // from frame_id=1 so old high frame_ids never drop the new stream!
                if last_sender_src.is_some_and(|prev| prev != pkt.src)
                    || (reassembler.last_completed_frame_id() > 120
                        && sh.frame_id.saturating_add(120) < reassembler.last_completed_frame_id())
                {
                    reassembler.reset();
                }
                last_sender_src = Some(pkt.src);
                // Remember active sharer address for P1 NACK/PLI feedback even before QUIC answer settles.
                {
                    let mut guard = shared.sharer_peer.lock().expect("sharer lock");
                    if guard.is_none() {
                        *guard = Some((shared.local_node_id, pkt.src));
                    }
                }
                let ev = reassembler.on_shard(sh, is_parity, shard_data, pkt.header.sent_at_us, pkt.received_at);
                (Some(pkt.src), ev)
            }
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                if !shared.watching.load(Ordering::Acquire) {
                    continue;
                }
                let src = shared.sharer_peer.lock().expect("sharer lock").map(|(_, a)| a);
                // Periodic PLI keepalive while watching with no frames arriving (punches UDP NAT/firewall
                // conntrack on Windows/Arch and prompts an immediate IDR keyframe).
                if let Some(dest) = src
                    && last_frame_completed_at.elapsed() >= Duration::from_secs(1)
                    && last_keepalive_pli_at.elapsed() >= Duration::from_secs(1)
                {
                    last_keepalive_pli_at = Instant::now();
                    send_pli_packet(&shared, dest, reassembler.last_completed_frame_id(), 4);
                }
                (src, reassembler.poll_maintenance(Instant::now()))
            }
        };

        let (reply_dest, ev) = events;
        if let Some(dest) = reply_dest {
            for nack in &ev.nacks {
                send_nack_packet(&shared, dest, nack);
            }
            for pli in &ev.plis {
                send_pli_packet(&shared, dest, pli.last_good_frame_id, pli.reason);
            }
        }

        for frame in ev.completed_frames {
            last_frame_completed_at = Instant::now();
            let zc_dec = shared.caps.read().expect("caps rwlock").zero_copy_decode_capable;
            {
                let mut t = shared.telemetry.write().expect("telemetry rwlock");
                t.codec = frame.codec;
                t.width = frame.width;
                t.height = frame.height;
                t.zero_copy_active = frame.zero_copy_src || zc_dec;
            }
            // Non-blocking handoff to dedicated decode thread (drops stale frame if decode falls behind).
            let _ = dec_tx.try_send(frame);
        }

        if last_tel_emit.elapsed() >= shared.config.telemetry_interval {
            last_tel_emit = Instant::now();
            let rs = reassembler.stats();
            let eff_mtu = shared.effective_mtu.load(Ordering::Relaxed);
            let sharing = shared.sharing.load(Ordering::Relaxed);
            let watching = shared.watching.load(Ordering::Relaxed);

            let snap = {
                let mut t = shared.telemetry.write().expect("telemetry rwlock");
                t.sharing = sharing;
                t.watching = watching;
                t.video_bitrate_kbps = rs.rx_bitrate_kbps;
                t.video_fps = rs.rx_fps;
                t.effective_mtu = eff_mtu;
                t.packet_loss_percent = rs.observed_loss_percent;
                t.fec_overhead_percent = rs.fec_overhead_percent;
                t.frames_sent = shared.frames_sent.load(Ordering::Relaxed);
                t.frames_completed = rs.frames_completed;
                t.frames_fec_recovered = rs.frames_fec_recovered;
                t.frames_dropped = rs.frames_dropped;
                t.nacks_sent = rs.nacks_sent;
                t.nacks_retransmitted = shared.nacks_retransmitted.load(Ordering::Relaxed);
                t.plis_sent = rs.plis_sent;
                t.plis_received = shared.plis_received.load(Ordering::Relaxed);
                t.keyframes_sent = shared.keyframes_sent.load(Ordering::Relaxed);
                *t
            };

            if let Some(ring) = shared.frame_ring.lock().expect("ring lock").as_ref() {
                ring.write_telemetry(SharedTelemetryHeader {
                    video_bitrate_kbps: snap.video_bitrate_kbps,
                    video_fps_x10: (snap.video_fps * 10.0) as u32,
                    rtt_ms: 0,
                    effective_mtu: snap.effective_mtu,
                    loss_x100: (snap.packet_loss_percent * 100.0) as u32,
                    fec_x100: (snap.fec_overhead_percent * 100.0) as u32,
                    zero_copy_active: snap.zero_copy_active,
                    sharing: snap.sharing,
                    watching: snap.watching,
                });
            }

            let _ = shared.telemetry_tx.send(snap);
        }
    }
}

fn video_decode_thread(
    shared: Arc<EngineShared>,
    dec_rx: std::sync::mpsc::Receiver<crate::reassembly::AssembledVideoFrame>,
) {
    let mut decoder: Option<VideoDecoderSession> = None;
    while let Ok(frame) = dec_rx.recv() {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let w = frame.width as u32;
        let h = frame.height as u32;
        let caps_snap = shared.caps.read().expect("caps rwlock").clone();
        let need_new_dec = decoder
            .as_ref()
            .is_none_or(|d| !d.matches(frame.codec, w, h));
        if need_new_dec {
            decoder = Some(VideoDecoderSession::new(frame.codec, w, h, &caps_snap));
        }

        if let Some(dec) = decoder.as_mut()
            && let Some(decoded) = dec.decode_access_unit(&frame.bytes, frame.is_keyframe)
            && let Some(ring) = shared.frame_ring.lock().expect("ring lock").as_mut()
        {
            let mut f = 0u32;
            if frame.is_keyframe {
                f |= frame_flags::KEYFRAME;
            }
            if frame.zero_copy_src || caps_snap.zero_copy_decode_capable {
                f |= frame_flags::ZERO_COPY;
            }
            if let Err(e) = ring.write_frame(
                frame.pts_us,
                decoded.width,
                decoded.height,
                decoded.pixel_format,
                decoded.stride_y,
                decoded.stride_uv,
                frame.codec as u32,
                f,
                decoded.pixels,
            ) {
                warn!("failed to write decoded video frame to SHM ring: {e}");
            }
        }
    }
}

async fn inbound_video_control_loop(
    shared: Arc<EngineShared>,
    mut ctrl_rx: mpsc::Receiver<ReceivedMediaPacket>,
) {
    let mut rtx_seq: u32 = 0x8000_0000;
    let mut shard_payload_buf: Vec<u8> = Vec::with_capacity(1408);
    while let Some(pkt) = ctrl_rx.recv().await {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        if let Ok(nack) = NackPayload::decode(&pkt.payload) {
            let shards = shared
                .retransmit_cache
                .lock()
                .expect("retransmit lock")
                .fetch_shards(nack.frame_id, &nack.missing_shards);
            let now_us = now_unix_us();
            for (i, (sh, data)) in shards.into_iter().enumerate() {
                encode_video_shard_payload_into(&sh, &data, &mut shard_payload_buf);
                rtx_seq = rtx_seq.wrapping_add(1);
                let hdr = MediaPacketHeader {
                    kind: MediaPacketKind::VideoChunk,
                    flags: 0,
                    reserved: 1, // mark retransmitted shard
                    sender_short_id: shared.local_short_id,
                    stream_id: shared.stream_id,
                    seq: rtx_seq,
                    timestamp: 0,
                    sent_at_us: now_us.wrapping_add(i as u64),
                };
                if shared
                    .transport
                    .send_packet(pkt.src, hdr, &shard_payload_buf)
                    .is_ok()
                {
                    shared.nacks_retransmitted.fetch_add(1, Ordering::Relaxed);
                }
            }
            // Gently raise FEC parity ratio when NACKs arrive.
            shared
                .fec_controller
                .lock()
                .expect("fec lock")
                .update_observed_loss(4.0);
        } else if let Ok(pli) = PliPayload::decode(&pkt.payload) {
            debug!(
                "received P1 PLI from {} (last_good={}, reason={})",
                pkt.src, pli.last_good_frame_id, pli.reason
            );
            shared.plis_received.fetch_add(1, Ordering::Relaxed);
            shared.force_keyframe.store(true, Ordering::Release);
        }
    }
}

fn now_unix_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tokio::sync::{broadcast, mpsc};
use tracing::{debug, info, warn};
use wireloom_crypto::NodeId;
use wireloom_net::{
    MediaPacketHeader, MediaPacketKind, MediaTransport, ReceivedMediaPacket, media_ctrl_subtype,
    media_flags, node_short_id, room_stream_id,
};

use crate::apm::{ApmConfig, VoiceApm};
use crate::codec::{CodecError, FrameDuration, OpusConfig, OpusVoiceDecoder, OpusVoiceEncoder};
use crate::device::AudioIoSession;
use crate::jitter::{AdaptiveJitterBuffer, JitterBufferConfig, JitterPacket, PlayoutAction};

#[derive(Debug, Error)]
pub enum VoiceError {
    #[error("codec error: {0}")]
    Codec(#[from] CodecError),
    #[error("invalid voice action: {0}")]
    InvalidAction(String),
}

#[derive(Clone, Debug)]
pub struct VoiceConfig {
    pub frame_duration: FrameDuration,
    pub bitrate_bps: i32,
    pub dtx: bool,
    pub inband_fec: bool,
    pub apm: ApmConfig,
    /// Use virtual headless audio I/O instead of opening OS audio devices (ideal for tests/CI).
    pub virtual_io: bool,
    pub telemetry_interval: Duration,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            frame_duration: FrameDuration::Ms20,
            bitrate_bps: 32_000,
            dtx: true,
            inband_fec: true,
            apm: ApmConfig::default(),
            virtual_io: false,
            telemetry_interval: Duration::from_millis(250),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VoiceQualityPreset {
    #[default]
    Voip32k,
    Voip64k,
    Music128k,
    Music256k,
    Studio510k,
    Pcm16,
    Pcm24,
}

impl VoiceQualityPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Voip32k => "voip_32k",
            Self::Voip64k => "voip_64k",
            Self::Music128k => "music_128k",
            Self::Music256k => "music_256k",
            Self::Studio510k => "studio_510k",
            Self::Pcm16 => "pcm_16",
            Self::Pcm24 => "pcm_24",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "voip_64k" | "64k" => Self::Voip64k,
            "music_128k" | "128k" => Self::Music128k,
            "music_256k" | "256k" => Self::Music256k,
            "studio_510k" | "510k" => Self::Studio510k,
            "pcm_16" | "pcm16" => Self::Pcm16,
            "pcm_24" | "pcm24" => Self::Pcm24,
            _ => Self::Voip32k,
        }
    }

    pub const fn target_bitrate_bps(self) -> i32 {
        match self {
            Self::Voip32k => 32_000,
            Self::Voip64k => 64_000,
            Self::Music128k => 128_000,
            Self::Music256k => 256_000,
            Self::Studio510k | Self::Pcm16 | Self::Pcm24 => 510_000,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct VoiceStatus {
    pub active: bool,
    pub muted: bool,
    pub deafened: bool,
    pub ptt_mode: bool,
    pub ptt_pressed: bool,
    pub master_volume: f32,
    pub vad_threshold_db: f32,
    pub quality_preset: VoiceQualityPreset,
    pub room_id: String,
    pub active_peers: usize,
    pub frame_duration_ms: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceTelemetrySnapshot {
    pub active: bool,
    pub muted: bool,
    pub deafened: bool,
    pub transmitting: bool,
    pub rtt_ms: u32,
    pub effective_mtu: u32,
    pub packet_loss_percent: f32,
    pub jitter_ms: f32,
    pub voice_level_db: f32,
    pub fec_recovered_frames: u64,
    pub plc_frames: u64,
    pub packets_sent: u64,
    pub packets_received: u64,
    pub active_peers: u32,
    pub tx_bitrate_kbps: f32,
}

#[derive(Clone, Debug)]
struct VoicePeerEndpoint {
    short_id: [u8; 8],
    udp_addr: SocketAddr,
    room_id: String,
    last_rtt_ms: u32,
    local_volume: f32,
    local_muted: bool,
}

struct RemotePeerDecoderState {
    jitter: AdaptiveJitterBuffer,
    decoder: OpusVoiceDecoder,
    decode_buf: Vec<f32>,
    last_rx: Instant,
}

struct EngineShared {
    local_node_id: NodeId,
    local_short_id: [u8; 8],
    config: VoiceConfig,
    transport: MediaTransport,
    active: AtomicBool,
    muted: AtomicBool,
    deafened: AtomicBool,
    ptt_mode: AtomicBool,
    ptt_pressed: AtomicBool,
    shutdown: AtomicBool,
    master_volume: RwLock<f32>,
    vad_threshold_db: RwLock<f32>,
    quality_preset: RwLock<VoiceQualityPreset>,
    room_id: RwLock<String>,
    peers: Mutex<HashMap<NodeId, VoicePeerEndpoint>>,
    remote_streams: Mutex<HashMap<[u8; 8], RemotePeerDecoderState>>,
    telemetry: RwLock<VoiceTelemetrySnapshot>,
    telemetry_tx: broadcast::Sender<VoiceTelemetrySnapshot>,
    /// Active audio I/O session (created on join, dropped on leave to release mic/speaker cleanly).
    audio_io: Mutex<Option<Arc<AudioIoSession>>>,
    /// Optional RTT probe tracking: probe_id -> Instant sent
    pending_probes: Mutex<HashMap<u64, (Instant, [u8; 8])>>,
    /// Condvar parking `wl-voice-pump` with 0 wakeups/sec whenever `!active && !shutdown`.
    pump_park_mu: Mutex<()>,
    pump_park_cv: Condvar,
}

/// Real-time Opus + WebRTC APM (AEC3/NS/AGC2) + Adaptive Jitter Buffer voice engine
/// wired to `MediaTransport` at strict `P0` priority (`DSCP EF`).
#[derive(Clone)]
pub struct VoiceEngine {
    shared: Arc<EngineShared>,
}

impl VoiceEngine {
    pub fn start(
        local_node_id: NodeId,
        transport: MediaTransport,
        voice_rx: mpsc::Receiver<ReceivedMediaPacket>,
        control_rx: mpsc::Receiver<ReceivedMediaPacket>,
        config: VoiceConfig,
    ) -> Self {
        let (telemetry_tx, _) = broadcast::channel(64);
        let initial_mtu = transport.local_mtu();
        let shared = Arc::new(EngineShared {
            local_node_id,
            local_short_id: node_short_id(&local_node_id),
            config,
            transport,
            active: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            ptt_mode: AtomicBool::new(false),
            ptt_pressed: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            master_volume: RwLock::new(1.0),
            vad_threshold_db: RwLock::new(-55.0),
            quality_preset: RwLock::new(VoiceQualityPreset::Voip32k),
            room_id: RwLock::new("general".into()),
            peers: Mutex::new(HashMap::new()),
            remote_streams: Mutex::new(HashMap::new()),
            telemetry: RwLock::new(VoiceTelemetrySnapshot {
                effective_mtu: initial_mtu,
                voice_level_db: -90.0,
                ..Default::default()
            }),
            telemetry_tx,
            audio_io: Mutex::new(None),
            pending_probes: Mutex::new(HashMap::new()),
            pump_park_mu: Mutex::new(()),
            pump_park_cv: Condvar::new(),
        });

        tokio::spawn(inbound_voice_rx_loop(shared.clone(), voice_rx));
        tokio::spawn(inbound_control_rx_loop(shared.clone(), control_rx));
        let pump_shared = shared.clone();
        let _ = std::thread::Builder::new()
            .name("wl-voice-pump".into())
            .spawn(move || voice_pump_thread(pump_shared));

        Self { shared }
    }

    pub fn subscribe_telemetry(&self) -> broadcast::Receiver<VoiceTelemetrySnapshot> {
        self.shared.telemetry_tx.subscribe()
    }

    pub fn status(&self) -> VoiceStatus {
        let room_id = self.shared.room_id.read().expect("room rwlock").clone();
        let active_peers = self
            .shared
            .peers
            .lock()
            .expect("peers lock")
            .values()
            .filter(|p| p.room_id == room_id)
            .count();
        VoiceStatus {
            active: self.shared.active.load(Ordering::Relaxed),
            muted: self.shared.muted.load(Ordering::Relaxed),
            deafened: self.shared.deafened.load(Ordering::Relaxed),
            ptt_mode: self.shared.ptt_mode.load(Ordering::Relaxed),
            ptt_pressed: self.shared.ptt_pressed.load(Ordering::Relaxed),
            master_volume: *self.shared.master_volume.read().expect("master_vol"),
            vad_threshold_db: *self.shared.vad_threshold_db.read().expect("vad_db"),
            quality_preset: *self.shared.quality_preset.read().expect("quality"),
            room_id,
            active_peers,
            frame_duration_ms: self.shared.config.frame_duration.as_ms(),
        }
    }

    pub fn telemetry(&self) -> VoiceTelemetrySnapshot {
        *self.shared.telemetry.read().expect("telemetry rwlock")
    }

    pub fn join(&self, room_id: &str) -> VoiceStatus {
        let room = if room_id.trim().is_empty() {
            "general".to_string()
        } else {
            room_id.trim().to_string()
        };
        *self.shared.room_id.write().expect("room rwlock") = room.clone();

        {
            let mut io_guard = self.shared.audio_io.lock().expect("audio_io lock");
            if io_guard.is_none() {
                let io = if self.shared.config.virtual_io {
                    AudioIoSession::open_virtual()
                } else {
                    AudioIoSession::open_system()
                };
                *io_guard = Some(Arc::new(io));
            }
        }

        self.shared.active.store(true, Ordering::Release);
        {
            let _g = self.shared.pump_park_mu.lock().expect("pump_park lock");
            self.shared.pump_park_cv.notify_one();
        }
        info!("voice joined room #{room}");
        self.status()
    }

    pub fn leave(&self) -> VoiceStatus {
        self.shared.active.store(false, Ordering::Relaxed);
        self.shared.muted.store(false, Ordering::Relaxed);
        *self.shared.audio_io.lock().expect("audio_io lock") = None;
        self.shared.remote_streams.lock().expect("streams lock").clear();
        {
            let mut t = self.shared.telemetry.write().expect("telemetry rwlock");
            t.active = false;
            t.muted = false;
            t.voice_level_db = -90.0;
            let snap = *t;
            let _ = self.shared.telemetry_tx.send(snap);
        }
        info!("voice left room");
        self.status()
    }

    pub fn set_muted(&self, muted: bool) -> VoiceStatus {
        self.shared.muted.store(muted, Ordering::Relaxed);
        self.status()
    }

    pub fn set_deafened(&self, deafened: bool) -> VoiceStatus {
        self.shared.deafened.store(deafened, Ordering::Relaxed);
        self.status()
    }

    pub fn set_ptt_mode(&self, enabled: bool) -> VoiceStatus {
        self.shared.ptt_mode.store(enabled, Ordering::Relaxed);
        if !enabled {
            self.shared.ptt_pressed.store(false, Ordering::Relaxed);
        }
        self.status()
    }

    pub fn set_ptt_pressed(&self, pressed: bool) -> VoiceStatus {
        self.shared.ptt_pressed.store(pressed, Ordering::Relaxed);
        self.status()
    }

    pub fn set_master_volume(&self, volume: f32) -> VoiceStatus {
        *self.shared.master_volume.write().expect("master_vol") = volume.clamp(0.0, 2.0);
        self.status()
    }

    pub fn set_vad_threshold_db(&self, db: f32) -> VoiceStatus {
        *self.shared.vad_threshold_db.write().expect("vad_db") = db.clamp(-80.0, -10.0);
        self.status()
    }

    pub fn set_quality_preset(&self, preset: VoiceQualityPreset) -> VoiceStatus {
        *self.shared.quality_preset.write().expect("quality") = preset;
        self.status()
    }

    pub fn set_peer_mix(&self, peer_id: &NodeId, volume: f32, local_muted: bool) {
        let mut peers = self.shared.peers.lock().expect("peers lock");
        if let Some(p) = peers.get_mut(peer_id) {
            p.local_volume = volume.clamp(0.0, 2.0);
            p.local_muted = local_muted;
        }
    }

    pub fn toggle_mute(&self) -> VoiceStatus {
        let prev = self.shared.muted.fetch_xor(true, Ordering::Relaxed);
        let _ = prev;
        self.status()
    }

    /// Registers or updates a remote peer's UDP media address for a voice room.
    pub fn upsert_peer_endpoint(&self, peer_id: NodeId, room_id: &str, udp_addr: SocketAddr) {
        if peer_id == self.shared.local_node_id {
            return;
        }
        let room = if room_id.trim().is_empty() {
            "general".to_string()
        } else {
            room_id.trim().to_string()
        };
        let short_id = node_short_id(&peer_id);
        let mut peers = self.shared.peers.lock().expect("peers lock");
        let changed = peers
            .get(&peer_id)
            .is_none_or(|prev| prev.udp_addr != udp_addr || prev.room_id != room);
        let (local_volume, local_muted) = peers
            .get(&peer_id)
            .map(|p| (p.local_volume, p.local_muted))
            .unwrap_or((1.0, false));
        peers.insert(
            peer_id,
            VoicePeerEndpoint {
                short_id,
                udp_addr,
                room_id: room.clone(),
                last_rtt_ms: 0,
                local_volume,
                local_muted,
            },
        );
        if changed {
            info!("voice peer endpoint registered: {peer_id} -> {udp_addr} (room=#{room})");
        }
    }

    pub fn remove_peer(&self, peer_id: &NodeId) {
        let short = node_short_id(peer_id);
        self.shared.peers.lock().expect("peers lock").remove(peer_id);
        self.shared
            .remote_streams
            .lock()
            .expect("streams lock")
            .remove(&short);
    }

    /// Returns the active `AudioIoSession` handle (useful for injecting/inspecting audio in tests).
    pub fn audio_io(&self) -> Option<Arc<AudioIoSession>> {
        self.shared.audio_io.lock().expect("audio_io lock").clone()
    }

    pub fn media_transport(&self) -> &MediaTransport {
        &self.shared.transport
    }

    pub fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::Release);
        self.leave();
        let _g = self.shared.pump_park_mu.lock().expect("pump_park lock");
        self.shared.pump_park_cv.notify_all();
    }
}

async fn inbound_voice_rx_loop(
    shared: Arc<EngineShared>,
    mut voice_rx: mpsc::Receiver<ReceivedMediaPacket>,
) {
    while let Some(pkt) = voice_rx.recv().await {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        if !shared.active.load(Ordering::Relaxed) {
            continue;
        }
        let current_room = shared.room_id.read().expect("room rwlock").clone();
        if pkt.header.stream_id != room_stream_id(&current_room) {
            continue;
        }
        if pkt.header.sender_short_id == shared.local_short_id {
            continue;
        }

        let mut streams = shared.remote_streams.lock().expect("streams lock");
        let entry = streams.entry(pkt.header.sender_short_id).or_insert_with(|| {
            info!(
                "voice RX stream started from {} (room=#{current_room})",
                pkt.src
            );
            let dur = if (pkt.header.flags & media_flags::FRAME_10MS) != 0 {
                FrameDuration::Ms10
            } else {
                shared.config.frame_duration
            };
            RemotePeerDecoderState {
                jitter: AdaptiveJitterBuffer::new(JitterBufferConfig {
                    frame_duration: dur,
                    ..Default::default()
                }),
                decoder: OpusVoiceDecoder::new(dur).expect("opus decoder init"),
                decode_buf: Vec::with_capacity(dur.samples_48k()),
                last_rx: pkt.received_at,
            }
        });
        entry.last_rx = pkt.received_at;
        entry.jitter.push(JitterPacket {
            seq: pkt.header.seq,
            timestamp: pkt.header.timestamp,
            sent_at_us: pkt.header.sent_at_us,
            received_at: pkt.received_at,
            payload: pkt.payload,
            dtx_silence: (pkt.header.flags & media_flags::DTX_SILENCE) != 0,
        });
    }
}

async fn inbound_control_rx_loop(
    shared: Arc<EngineShared>,
    mut control_rx: mpsc::Receiver<ReceivedMediaPacket>,
) {
    while let Some(pkt) = control_rx.recv().await {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        if pkt.payload.len() < 17 {
            continue;
        }
        let subtype = pkt.payload[0];
        let probe_id = u64::from_be_bytes(pkt.payload[1..9].try_into().unwrap_or([0; 8]));
        let ts_us = u64::from_be_bytes(pkt.payload[9..17].try_into().unwrap_or([0; 8]));

        match subtype {
            media_ctrl_subtype::RTT_PROBE => {
                // Immediately echo P1 RTT response back to sender
                let mut reply = [0u8; 17];
                reply[0] = media_ctrl_subtype::RTT_ECHO;
                reply[1..9].copy_from_slice(&probe_id.to_be_bytes());
                reply[9..17].copy_from_slice(&ts_us.to_be_bytes());
                let hdr = MediaPacketHeader {
                    kind: MediaPacketKind::MediaControl,
                    flags: 0,
                    reserved: 0,
                    sender_short_id: shared.local_short_id,
                    stream_id: pkt.header.stream_id,
                    seq: pkt.header.seq,
                    timestamp: 0,
                    sent_at_us: now_unix_us(),
                };
                let _ = shared.transport.send_packet(pkt.src, hdr, &reply);
            }
            media_ctrl_subtype::RTT_ECHO => {
                let pending = shared
                    .pending_probes
                    .lock()
                    .expect("probes lock")
                    .remove(&probe_id);
                if let Some((sent_at, target_short)) = pending {
                    let rtt_ms = sent_at.elapsed().as_millis().min(u32::MAX as u128) as u32;
                    let mut peers = shared.peers.lock().expect("peers lock");
                    for peer in peers.values_mut() {
                        if peer.short_id == target_short {
                            peer.last_rtt_ms = if peer.last_rtt_ms == 0 {
                                rtt_ms
                            } else {
                                (peer.last_rtt_ms * 3 + rtt_ms) / 4
                            };
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn voice_pump_thread(shared: Arc<EngineShared>) {
    let dur = shared.config.frame_duration;
    let frame_samples = dur.samples_48k();
    let tick_dur = Duration::from_millis(dur.as_ms() as u64);

    let mut encoder = OpusVoiceEncoder::new(OpusConfig {
        frame_duration: dur,
        bitrate_bps: shared.config.bitrate_bps,
        dtx: shared.config.dtx,
        inband_fec: shared.config.inband_fec,
        ..Default::default()
    })
    .expect("opus encoder init");
    let mut apm = VoiceApm::new(shared.config.apm.clone());

    let mut next_tick = Instant::now() + tick_dur;

    let mut tx_seq: u32 = 0;
    let mut tx_packets_total: u64 = 0;
    let mut dtx_keepalive_counter: u32 = 0;
    let mut probe_seq: u64 = 1;
    let mut last_probe = Instant::now() - Duration::from_secs(1);
    let mut last_telemetry = Instant::now();
    let mut vad_hangover_until = Instant::now();
    let mut capture_buf = vec![0.0f32; frame_samples];
    let mut mixed_render = vec![0.0f32; frame_samples];
    let mut dest_peers: Vec<(SocketAddr, [u8; 8], u32)> = Vec::with_capacity(16);
    let mut peer_gains: Vec<([u8; 8], f32, bool)> = Vec::with_capacity(16);

    loop {
        if !shared.active.load(Ordering::Acquire) {
            let mut guard = shared.pump_park_mu.lock().expect("pump_park lock");
            while !shared.active.load(Ordering::Acquire) && !shared.shutdown.load(Ordering::Acquire)
            {
                guard = shared
                    .pump_park_cv
                    .wait(guard)
                    .expect("pump_park condvar wait");
            }
            if shared.shutdown.load(Ordering::Acquire) {
                break;
            }
            next_tick = Instant::now() + tick_dur;
            last_probe = Instant::now() - Duration::from_secs(1);
            last_telemetry = Instant::now();
        }

        let now = Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        }
        next_tick += tick_dur;
        if next_tick + tick_dur < Instant::now() {
            // Re-sync cleanly if OS paused the process
            next_tick = Instant::now() + tick_dur;
        }
        if shared.shutdown.load(Ordering::Acquire) {
            break;
        }
        if !shared.active.load(Ordering::Acquire) {
            continue;
        }
        let Some(io) = shared.audio_io.lock().expect("audio_io lock").clone() else {
            continue;
        };

        // 1. Decode all active remote peers via AdaptiveJitterBuffer (Normal / In-Band FEC / PLC)
        //    and mix in-place into `mixed_render` with ZERO per-frame Vec cloning.
        mixed_render.fill(0.0);
        let mut mixed_count = 0usize;
        let mut agg_loss_pct = 0.0f32;
        let mut agg_jitter_ms = 0.0f32;
        let mut agg_fec = 0u64;
        let mut agg_plc = 0u64;
        let mut agg_rx = 0u64;
        let mut active_rx_streams = 0u32;

        let deafened = shared.deafened.load(Ordering::Relaxed);
        let master_vol = *shared.master_volume.read().expect("master_vol");
        peer_gains.clear();
        {
            let peers = shared.peers.lock().expect("peers lock");
            for p in peers.values() {
                peer_gains.push((p.short_id, p.local_volume, p.local_muted));
            }
        }

        {
            let mut streams = shared.remote_streams.lock().expect("streams lock");
            // Drop stale inactive streams (>15s silent)
            let now = Instant::now();
            streams.retain(|_, st| now.duration_since(st.last_rx) < Duration::from_secs(15));

            for (short_id, state) in streams.iter_mut() {
                let (peer_vol, peer_muted) = peer_gains
                    .iter()
                    .find(|(id, _, _)| id == short_id)
                    .map(|&(_, v, m)| (v, m))
                    .unwrap_or((1.0, false));
                let action = state.jitter.pop_next();
                let mut produced = false;
                match action {
                    PlayoutAction::DecodePacket(payload) => {
                        if state.decoder.decode(&payload, &mut state.decode_buf).is_ok() {
                            produced = true;
                        }
                    }
                    PlayoutAction::DecodeFec { next_payload } => {
                        if state
                            .decoder
                            .decode_fec(&next_payload, &mut state.decode_buf)
                            .is_ok()
                        {
                            produced = true;
                        }
                    }
                    PlayoutAction::Plc => {
                        if state.decoder.decode_plc(&mut state.decode_buf).is_ok() {
                            produced = true;
                        }
                    }
                    PlayoutAction::Silence => {}
                }
                if produced && !deafened && !peer_muted && peer_vol > 0.001 {
                    let n = state.decode_buf.len().min(frame_samples);
                    if mixed_count == 0 {
                        for i in 0..n {
                            mixed_render[i] = state.decode_buf[i] * peer_vol;
                        }
                    } else {
                        for i in 0..n {
                            mixed_render[i] += state.decode_buf[i] * peer_vol;
                        }
                    }
                    mixed_count += 1;
                }
                let st = state.jitter.stats();
                agg_loss_pct = agg_loss_pct.max(st.loss_percent);
                agg_jitter_ms = agg_jitter_ms.max(st.jitter_ms);
                agg_fec += st.fec_recovered;
                agg_plc += st.plc_frames;
                agg_rx += st.packets_received;
                active_rx_streams += 1;
            }
        }

        if mixed_count > 0 {
            if (master_vol - 1.0).abs() > 0.01 {
                for s in mixed_render.iter_mut() {
                    *s *= master_vol;
                }
            }
            // Soft-limiter knee at 0.85 prevents clipping on multi-speaker or >100% gain.
            for s in mixed_render.iter_mut() {
                if s.abs() > 0.85 {
                    *s = s.tanh();
                }
            }
            io.push_playback_frame(&mixed_render);
        }
        let _ = apm.process_render(&mixed_render);

        // 2. Capture near-end microphone -> HPF + AEC3 + NS + AGC2 -> VAD(250ms hangover)/PTT -> Opus P0 TX
        let muted = shared.muted.load(Ordering::Relaxed);
        let ptt_mode = shared.ptt_mode.load(Ordering::Relaxed);
        let ptt_pressed = shared.ptt_pressed.load(Ordering::Relaxed);
        let vad_db = *shared.vad_threshold_db.read().expect("vad_db");
        let preset_bitrate = shared
            .quality_preset
            .read()
            .expect("quality")
            .target_bitrate_bps();
        if encoder.config().bitrate_bps != preset_bitrate {
            let _ = encoder.set_bitrate(preset_bitrate);
        }

        let _has_capture = io.pop_capture_frame(frame_samples, &mut capture_buf);
        let level_db = if muted || deafened {
            -90.0
        } else {
            apm.process_capture(&mut capture_buf).unwrap_or(-90.0)
        };

        let now_vad = Instant::now();
        let transmitting = if muted || deafened {
            false
        } else if ptt_mode {
            ptt_pressed
        } else if level_db >= vad_db {
            vad_hangover_until = now_vad + Duration::from_millis(250);
            true
        } else {
            now_vad < vad_hangover_until
        };

        let stream_id = {
            let room = shared.room_id.read().expect("room rwlock");
            dest_peers.clear();
            let peers = shared.peers.lock().expect("peers lock");
            for p in peers.values() {
                if p.room_id == *room {
                    dest_peers.push((p.udp_addr, p.short_id, p.last_rtt_ms));
                }
            }
            room_stream_id(&room)
        };

        if transmitting && !dest_peers.is_empty() {
            // Adapt encoder FEC strength to live observed loss rate
            let target_loss_hint = (agg_loss_pct.ceil() as i32).clamp(5, 30);
            if (encoder.config().expected_packet_loss_perc - target_loss_hint).abs() >= 5 {
                let _ = encoder.set_packet_loss_perc(target_loss_hint);
            }

            match encoder.encode_slice(&capture_buf) {
                Ok((payload, is_dtx_silence)) => {
                    let should_send = if is_dtx_silence {
                        dtx_keepalive_counter += 1;
                        // Send the first DTX frame immediately as an explicit talkspurt-end marker,
                        // then 1 comfort/keepalive DTX packet every 20 frames (~400ms).
                        dtx_keepalive_counter == 1 || dtx_keepalive_counter.is_multiple_of(20)
                    } else {
                        dtx_keepalive_counter = 0;
                        true
                    };

                    if should_send {
                        let mut flags = 0u8;
                        if is_dtx_silence {
                            flags |= media_flags::DTX_SILENCE;
                        }
                        if shared.config.inband_fec {
                            flags |= media_flags::FEC_HINT;
                        }
                        if dur == FrameDuration::Ms10 {
                            flags |= media_flags::FRAME_10MS;
                        }
                        let hdr = MediaPacketHeader {
                            kind: MediaPacketKind::VoiceOpus,
                            flags,
                            reserved: 0,
                            sender_short_id: shared.local_short_id,
                            stream_id,
                            seq: tx_seq,
                            timestamp: tx_seq.wrapping_mul(frame_samples as u32),
                            sent_at_us: now_unix_us(),
                        };
                        tx_seq = tx_seq.wrapping_add(1);
                        for &(dest, _, _) in &dest_peers {
                            if let Err(e) = shared.transport.send_packet(dest, hdr, payload) {
                                debug!("voice P0 send to {dest} failed: {e}");
                            } else {
                                tx_packets_total += 1;
                            }
                        }
                    }
                }
                Err(e) => warn!("opus encode failed: {e}"),
            }
        }

        // 3. Periodic P1 RTT probes over the unified media UDP channel (every 500ms)
        if last_probe.elapsed() >= Duration::from_millis(500) && !dest_peers.is_empty() {
            last_probe = Instant::now();
            let now_inst = Instant::now();
            let now_us = now_unix_us();
            let mut probes = shared.pending_probes.lock().expect("probes lock");
            probes.retain(|_, (t, _)| now_inst.duration_since(*t) < Duration::from_secs(5));
            for &(dest, short_id, _) in &dest_peers {
                let id = probe_seq;
                probe_seq = probe_seq.wrapping_add(1);
                probes.insert(id, (now_inst, short_id));
                let mut payload = [0u8; 17];
                payload[0] = media_ctrl_subtype::RTT_PROBE;
                payload[1..9].copy_from_slice(&id.to_be_bytes());
                payload[9..17].copy_from_slice(&now_us.to_be_bytes());
                let hdr = MediaPacketHeader {
                    kind: MediaPacketKind::MediaControl,
                    flags: 0,
                    reserved: 0,
                    sender_short_id: shared.local_short_id,
                    stream_id,
                    seq: id as u32,
                    timestamp: 0,
                    sent_at_us: now_us,
                };
                let _ = shared.transport.send_packet(dest, hdr, &payload);
            }
        }

        // 4. Emit MediaTelemetrySnapshot at configured cadence (~250ms)
        if last_telemetry.elapsed() >= shared.config.telemetry_interval {
            last_telemetry = Instant::now();
            let max_rtt = dest_peers.iter().map(|p| p.2).max().unwrap_or(0);
            let snap = VoiceTelemetrySnapshot {
                active: true,
                muted,
                deafened,
                transmitting,
                rtt_ms: max_rtt,
                effective_mtu: shared.transport.local_mtu(),
                packet_loss_percent: agg_loss_pct,
                jitter_ms: agg_jitter_ms,
                voice_level_db: level_db,
                fec_recovered_frames: agg_fec,
                plc_frames: agg_plc,
                packets_sent: tx_packets_total,
                packets_received: agg_rx,
                active_peers: active_rx_streams.max(dest_peers.len() as u32),
                tx_bitrate_kbps: if transmitting {
                    preset_bitrate as f32 / 1000.0
                } else {
                    0.0
                },
            };
            *shared.telemetry.write().expect("telemetry rwlock") = snap;
            let _ = shared.telemetry_tx.send(snap);
        }
    }
}

fn now_unix_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

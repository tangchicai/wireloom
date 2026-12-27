use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use thiserror::Error;
use tokio::net::UdpSocket as TokioUdpSocket;
use tokio::sync::{Notify, mpsc};
use tracing::{debug, trace};
use wireloom_crypto::{ClusterSecret, NodeId};

use crate::adapter::derive_udp_payload_bytes;
use crate::socket_bind::{
    DSCP_AF41_TOS, DSCP_CS4_TOS, DSCP_EF_TOS, bind_udp_socket_with_options, set_udp_dscp_tos,
};

pub const MEDIA_MAGIC: [u8; 4] = *b"WLMD";
pub const MEDIA_VERSION: u8 = 1;
pub const MEDIA_HEADER_LEN: usize = 36;
pub const MEDIA_AEAD_TAG_LEN: usize = 16;
const MEDIA_KEY_CONTEXT: &str = "wireloom-udp-media-v1";
const MEDIA_SOCKET_BUF_BYTES: usize = 4 * 1024 * 1024;

pub mod media_flags {
    pub const ENCRYPTED: u8 = 1 << 0;
    pub const DTX_SILENCE: u8 = 1 << 1;
    pub const FEC_HINT: u8 = 1 << 2;
    pub const FRAME_10MS: u8 = 1 << 3;
}

pub mod media_ctrl_subtype {
    pub const RTT_PROBE: u8 = 0x01;
    pub const RTT_ECHO: u8 = 0x02;
    pub const NACK: u8 = 0x03;
    pub const PLI: u8 = 0x04;
}

#[derive(Debug, Error)]
pub enum MediaTransportError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("packet too short: {0} bytes")]
    PacketTooShort(usize),
    #[error("invalid media magic or version")]
    InvalidHeader,
    #[error("unknown media packet kind: {0}")]
    UnknownKind(u8),
    #[error("authentication / decryption failed")]
    CryptoFailed,
    #[error("packet exceeds MTU UDP payload budget ({len} > {max})")]
    ExceedsMtu { len: usize, max: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MediaPacketKind {
    VoiceOpus = 0,
    MediaControl = 1,
    VideoChunk = 2,
    VideoFec = 3,
    ForzaTelemetry = 4,
}

impl MediaPacketKind {
    pub fn from_u8(v: u8) -> Result<Self, MediaTransportError> {
        match v {
            0 => Ok(Self::VoiceOpus),
            1 => Ok(Self::MediaControl),
            2 => Ok(Self::VideoChunk),
            3 => Ok(Self::VideoFec),
            4 => Ok(Self::ForzaTelemetry),
            other => Err(MediaTransportError::UnknownKind(other)),
        }
    }

    pub fn priority(self) -> MediaPriority {
        match self {
            Self::VoiceOpus => MediaPriority::P0Voice,
            Self::MediaControl => MediaPriority::P1Control,
            Self::VideoChunk | Self::VideoFec | Self::ForzaTelemetry => MediaPriority::P2Video,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MediaPriority {
    /// Strict highest priority: zero pacing delay, immediate preemption, DSCP EF (0xB8).
    P0Voice = 0,
    /// Control plane priority (NACK / PLI / RTT probes): preempts P2, DSCP CS4 (0x80).
    P1Control = 1,
    /// Bulk screen-share video / RS-FEC packets: token-bucket paced, DSCP AF41 (0x88).
    P2Video = 2,
}

impl MediaPriority {
    pub fn dscp_tos(self) -> u8 {
        match self {
            Self::P0Voice => DSCP_EF_TOS,
            Self::P1Control => DSCP_CS4_TOS,
            Self::P2Video => DSCP_AF41_TOS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPacketHeader {
    pub kind: MediaPacketKind,
    pub flags: u8,
    pub reserved: u8,
    pub sender_short_id: [u8; 8],
    pub stream_id: u32,
    pub seq: u32,
    pub timestamp: u32,
    pub sent_at_us: u64,
}

impl MediaPacketHeader {
    pub fn encode(&self) -> [u8; MEDIA_HEADER_LEN] {
        let mut buf = [0u8; MEDIA_HEADER_LEN];
        buf[0..4].copy_from_slice(&MEDIA_MAGIC);
        buf[4] = MEDIA_VERSION;
        buf[5] = self.kind as u8;
        buf[6] = self.flags;
        buf[7] = self.reserved;
        buf[8..16].copy_from_slice(&self.sender_short_id);
        buf[16..20].copy_from_slice(&self.stream_id.to_be_bytes());
        buf[20..24].copy_from_slice(&self.seq.to_be_bytes());
        buf[24..28].copy_from_slice(&self.timestamp.to_be_bytes());
        buf[28..36].copy_from_slice(&self.sent_at_us.to_be_bytes());
        buf
    }

    pub fn decode(raw: &[u8]) -> Result<Self, MediaTransportError> {
        if raw.len() < MEDIA_HEADER_LEN {
            return Err(MediaTransportError::PacketTooShort(raw.len()));
        }
        if raw[0..4] != MEDIA_MAGIC || raw[4] != MEDIA_VERSION {
            return Err(MediaTransportError::InvalidHeader);
        }
        let kind = MediaPacketKind::from_u8(raw[5])?;
        let flags = raw[6];
        let reserved = raw[7];
        let mut sender_short_id = [0u8; 8];
        sender_short_id.copy_from_slice(&raw[8..16]);
        let stream_id = u32::from_be_bytes([raw[16], raw[17], raw[18], raw[19]]);
        let seq = u32::from_be_bytes([raw[20], raw[21], raw[22], raw[23]]);
        let timestamp = u32::from_be_bytes([raw[24], raw[25], raw[26], raw[27]]);
        let sent_at_us = u64::from_be_bytes([
            raw[28], raw[29], raw[30], raw[31], raw[32], raw[33], raw[34], raw[35],
        ]);
        Ok(Self {
            kind,
            flags,
            reserved,
            sender_short_id,
            stream_id,
            seq,
            timestamp,
            sent_at_us,
        })
    }

    fn nonce_bytes(&self) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[0..8].copy_from_slice(&self.sent_at_us.to_be_bytes());
        nonce[8..12].copy_from_slice(&self.seq.to_be_bytes());
        nonce
    }
}

pub fn node_short_id(node_id: &NodeId) -> [u8; 8] {
    let mut out = [0u8; 8];
    out.copy_from_slice(&node_id.as_bytes()[..8]);
    out
}

pub fn room_stream_id(room_id: &str) -> u32 {
    let hash = blake3::hash(room_id.as_bytes());
    let b = hash.as_bytes();
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// Authenticated ChaCha20-Poly1305 cipher for UDP media datagrams derived from `ClusterSecret`.
#[derive(Clone)]
pub struct MediaCipher {
    key: Arc<LessSafeKey>,
}

impl MediaCipher {
    pub fn from_cluster_secret(secret: &ClusterSecret) -> Self {
        let key_bytes = blake3::derive_key(MEDIA_KEY_CONTEXT, secret.as_bytes());
        let unbound =
            UnboundKey::new(&CHACHA20_POLY1305, &key_bytes).expect("chacha20-poly1305 key");
        Self {
            key: Arc::new(LessSafeKey::new(unbound)),
        }
    }

    pub fn seal(
        &self,
        mut header: MediaPacketHeader,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, MediaTransportError> {
        header.flags |= media_flags::ENCRYPTED;
        let hdr_bytes = header.encode();
        let nonce = Nonce::assume_unique_for_key(header.nonce_bytes());

        // Single allocation & single memcpy: write header + plaintext, seal in place, append tag.
        let mut wire = Vec::with_capacity(MEDIA_HEADER_LEN + plaintext.len() + MEDIA_AEAD_TAG_LEN);
        wire.extend_from_slice(&hdr_bytes);
        wire.extend_from_slice(plaintext);
        let tag = self
            .key
            .seal_in_place_separate_tag(nonce, Aad::from(&hdr_bytes), &mut wire[MEDIA_HEADER_LEN..])
            .map_err(|_| MediaTransportError::CryptoFailed)?;
        wire.extend_from_slice(tag.as_ref());
        Ok(wire)
    }

    pub fn open(&self, raw: &[u8]) -> Result<(MediaPacketHeader, Vec<u8>), MediaTransportError> {
        let header = MediaPacketHeader::decode(raw)?;
        if (header.flags & media_flags::ENCRYPTED) == 0 {
            return Err(MediaTransportError::CryptoFailed);
        }
        if raw.len() < MEDIA_HEADER_LEN + MEDIA_AEAD_TAG_LEN {
            return Err(MediaTransportError::PacketTooShort(raw.len()));
        }
        let aad = &raw[..MEDIA_HEADER_LEN];
        let nonce = Nonce::assume_unique_for_key(header.nonce_bytes());
        let mut buf = raw[MEDIA_HEADER_LEN..].to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(aad), &mut buf)
            .map_err(|_| MediaTransportError::CryptoFailed)?;
        let plain_len = plain.len();
        buf.truncate(plain_len);
        Ok((header, buf))
    }
}

pub fn encode_plain_media_packet(mut header: MediaPacketHeader, payload: &[u8]) -> Vec<u8> {
    header.flags &= !media_flags::ENCRYPTED;
    let mut out = Vec::with_capacity(MEDIA_HEADER_LEN + payload.len());
    out.extend_from_slice(&header.encode());
    out.extend_from_slice(payload);
    out
}

pub fn decode_plain_media_packet(
    raw: &[u8],
) -> Result<(MediaPacketHeader, Vec<u8>), MediaTransportError> {
    let header = MediaPacketHeader::decode(raw)?;
    Ok((header, raw[MEDIA_HEADER_LEN..].to_vec()))
}

#[derive(Clone, Debug)]
pub struct MediaPacerConfig {
    /// Target P2 video/FEC pacing bitrate in bits per second (default 50 Mbps).
    pub p2_target_bitrate_bps: u64,
    /// Small micro-burst cap for P2 (default 4 * 1380 B) to prevent kernel socket buffer bloat.
    pub p2_max_burst_bytes: usize,
    pub p0_queue_capacity: usize,
    pub p1_queue_capacity: usize,
    pub p2_queue_capacity: usize,
}

impl Default for MediaPacerConfig {
    fn default() -> Self {
        Self {
            p2_target_bitrate_bps: 50_000_000,
            p2_max_burst_bytes: 64 * 1380,
            p0_queue_capacity: 128,
            p1_queue_capacity: 256,
            p2_queue_capacity: 4096,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PacerStatsSnapshot {
    pub p0_sent: u64,
    pub p0_dropped: u64,
    pub p1_sent: u64,
    pub p1_dropped: u64,
    pub p2_sent: u64,
    pub p2_dropped: u64,
    pub p2_bytes_sent: u64,
    pub p0_max_queue_wait_us: u64,
    pub p0_avg_queue_wait_us: u64,
    pub p2_target_bitrate_bps: u64,
}

struct OutboundMediaPacket {
    dest: SocketAddr,
    bytes: Vec<u8>,
    enqueued_at: Instant,
}

struct PacerQueues {
    p0_voice: VecDeque<OutboundMediaPacket>,
    p1_control: VecDeque<OutboundMediaPacket>,
    p2_video: VecDeque<OutboundMediaPacket>,
    shutdown: bool,
}

struct PacerShared {
    tx_sock: RwLock<StdUdpSocket>,
    queues: Mutex<PacerQueues>,
    wake: Condvar,
    cfg: MediaPacerConfig,
    p2_bitrate_bps: AtomicU64,
    p0_sent: AtomicU64,
    p0_dropped: AtomicU64,
    p1_sent: AtomicU64,
    p1_dropped: AtomicU64,
    p2_sent: AtomicU64,
    p2_dropped: AtomicU64,
    p2_bytes_sent: AtomicU64,
    p0_total_wait_us: AtomicU64,
    p0_max_wait_us: AtomicU64,
}

/// Strict-priority UDP media pacer (`P0 Voice [DSCP EF, zero-buffer preemption]` >
/// `P1 Control [DSCP CS4]` > `P2 Video/FEC [DSCP AF41, token-bucket paced]`).
#[derive(Clone)]
pub struct MediaPacer {
    shared: Arc<PacerShared>,
    _worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl MediaPacer {
    pub fn spawn(tx_socket: StdUdpSocket, config: MediaPacerConfig) -> io::Result<Self> {
        // Keep the cloned UDP socket non-blocking so the shared OS open file description
        // remains compatible with Tokio's async reactor on the RX side.
        tx_socket.set_nonblocking(true)?;
        set_udp_dscp_tos(&tx_socket, DSCP_EF_TOS);

        let shared = Arc::new(PacerShared {
            tx_sock: RwLock::new(tx_socket),
            queues: Mutex::new(PacerQueues {
                p0_voice: VecDeque::with_capacity(config.p0_queue_capacity.min(256)),
                p1_control: VecDeque::with_capacity(config.p1_queue_capacity.min(256)),
                p2_video: VecDeque::with_capacity(config.p2_queue_capacity.min(1024)),
                shutdown: false,
            }),
            wake: Condvar::new(),
            p2_bitrate_bps: AtomicU64::new(config.p2_target_bitrate_bps.max(100_000)),
            cfg: config,
            p0_sent: AtomicU64::new(0),
            p0_dropped: AtomicU64::new(0),
            p1_sent: AtomicU64::new(0),
            p1_dropped: AtomicU64::new(0),
            p2_sent: AtomicU64::new(0),
            p2_dropped: AtomicU64::new(0),
            p2_bytes_sent: AtomicU64::new(0),
            p0_total_wait_us: AtomicU64::new(0),
            p0_max_wait_us: AtomicU64::new(0),
        });

        let worker_shared = shared.clone();
        let handle = std::thread::Builder::new()
            .name("wl-media-pacer".into())
            .spawn(move || pacer_worker_loop(worker_shared))?;

        Ok(Self {
            shared,
            _worker: Arc::new(Mutex::new(Some(handle))),
        })
    }

    pub fn replace_tx_socket(&self, tx_socket: StdUdpSocket) -> io::Result<()> {
        tx_socket.set_nonblocking(true)?;
        set_udp_dscp_tos(&tx_socket, DSCP_EF_TOS);
        *self.shared.tx_sock.write().expect("pacer tx_sock rwlock") = tx_socket;
        self.shared.wake.notify_one();
        Ok(())
    }

    /// Enqueues a serialized datagram at the requested priority class.
    /// `P0Voice` wakes the pacer thread immediately and preempts any queued `P1`/`P2` packets.
    pub fn enqueue(&self, priority: MediaPriority, dest: SocketAddr, bytes: Vec<u8>) {
        let pkt = OutboundMediaPacket {
            dest,
            bytes,
            enqueued_at: Instant::now(),
        };
        let mut q = self.shared.queues.lock().expect("pacer queues lock");
        if q.shutdown {
            return;
        }
        match priority {
            MediaPriority::P0Voice => {
                if q.p0_voice.len() >= self.shared.cfg.p0_queue_capacity {
                    q.p0_voice.pop_front();
                    self.shared.p0_dropped.fetch_add(1, Ordering::Relaxed);
                }
                q.p0_voice.push_back(pkt);
            }
            MediaPriority::P1Control => {
                if q.p1_control.len() >= self.shared.cfg.p1_queue_capacity {
                    q.p1_control.pop_front();
                    self.shared.p1_dropped.fetch_add(1, Ordering::Relaxed);
                }
                q.p1_control.push_back(pkt);
            }
            MediaPriority::P2Video => {
                if q.p2_video.len() >= self.shared.cfg.p2_queue_capacity {
                    // Drop oldest video packet under overload so live streams never accumulate lag.
                    q.p2_video.pop_front();
                    self.shared.p2_dropped.fetch_add(1, Ordering::Relaxed);
                }
                q.p2_video.push_back(pkt);
            }
        }
        drop(q);
        self.shared.wake.notify_one();
    }

    pub fn set_p2_bitrate_bps(&self, bps: u64) {
        self.shared
            .p2_bitrate_bps
            .store(bps.max(100_000), Ordering::Relaxed);
        self.shared.wake.notify_one();
    }

    pub fn stats(&self) -> PacerStatsSnapshot {
        let p0_sent = self.shared.p0_sent.load(Ordering::Relaxed);
        let p0_total = self.shared.p0_total_wait_us.load(Ordering::Relaxed);
        PacerStatsSnapshot {
            p0_sent,
            p0_dropped: self.shared.p0_dropped.load(Ordering::Relaxed),
            p1_sent: self.shared.p1_sent.load(Ordering::Relaxed),
            p1_dropped: self.shared.p1_dropped.load(Ordering::Relaxed),
            p2_sent: self.shared.p2_sent.load(Ordering::Relaxed),
            p2_dropped: self.shared.p2_dropped.load(Ordering::Relaxed),
            p2_bytes_sent: self.shared.p2_bytes_sent.load(Ordering::Relaxed),
            p0_max_queue_wait_us: self.shared.p0_max_wait_us.load(Ordering::Relaxed),
            p0_avg_queue_wait_us: p0_total.checked_div(p0_sent).unwrap_or(0),
            p2_target_bitrate_bps: self.shared.p2_bitrate_bps.load(Ordering::Relaxed),
        }
    }

    pub fn shutdown(&self) {
        {
            let mut q = self.shared.queues.lock().expect("pacer queues lock");
            q.shutdown = true;
        }
        self.shared.wake.notify_all();
        if let Some(handle) = self._worker.lock().expect("worker lock").take() {
            let _ = handle.join();
        }
    }
}

fn pacer_worker_loop(shared: Arc<PacerShared>) {
    let mut last_tos = DSCP_EF_TOS;
    let mut last_refill = Instant::now();
    let min_burst = shared.cfg.p2_max_burst_bytes.max(1500) as f64;
    let mut p2_tokens_bytes: f64 = min_burst;

    loop {
        let selected: Option<(MediaPriority, OutboundMediaPacket)> = {
            let mut q = shared.queues.lock().expect("pacer queues lock");
            loop {
                if q.shutdown {
                    return;
                }
                // 1. P0 Voice: unconditional immediate preemption, ZERO token-bucket delay.
                if let Some(pkt) = q.p0_voice.pop_front() {
                    break Some((MediaPriority::P0Voice, pkt));
                }
                // 2. P1 Media Control (NACK / PLI / RTT): immediate preemption over P2.
                if let Some(pkt) = q.p1_control.pop_front() {
                    break Some((MediaPriority::P1Control, pkt));
                }
                // 3. P2 Video / FEC: smooth token-bucket pacing; keep burst >= 16ms worth of bytes
                //    so Windows's default 15.6ms Condvar tick never starves 50-80 Mbps streams.
                if let Some(front) = q.p2_video.front() {
                    let now = Instant::now();
                    let dt = now.duration_since(last_refill).as_secs_f64();
                    last_refill = now;
                    let bytes_per_sec =
                        (shared.p2_bitrate_bps.load(Ordering::Relaxed) as f64) / 8.0;
                    let max_burst = (bytes_per_sec * 0.018).max(min_burst);
                    p2_tokens_bytes = (p2_tokens_bytes + dt * bytes_per_sec).min(max_burst);

                    let needed = front.bytes.len() as f64;
                    if p2_tokens_bytes >= needed {
                        p2_tokens_bytes -= needed;
                        let pkt = q.p2_video.pop_front().expect("checked front");
                        break Some((MediaPriority::P2Video, pkt));
                    }

                    let deficit = needed - p2_tokens_bytes;
                    let wait_secs = (deficit / bytes_per_sec.max(1.0)).clamp(0.000_05, 0.002);
                    let (new_q, _) = shared
                        .wake
                        .wait_timeout(q, Duration::from_secs_f64(wait_secs))
                        .expect("pacer condvar wait");
                    q = new_q;
                    continue;
                }

                // All queues empty: block indefinitely (0 wakeups/sec when idle) until a packet
                // is enqueued, socket is rebound, or shutdown is signaled.
                q = shared.wake.wait(q).expect("pacer idle wait");
                last_refill = Instant::now();
            }
        };

        let Some((prio, pkt)) = selected else {
            continue;
        };

        let sock = shared.tx_sock.read().expect("pacer tx_sock rwlock");
        let target_tos = prio.dscp_tos();
        if target_tos != last_tos {
            set_udp_dscp_tos(&sock, target_tos);
            last_tos = target_tos;
        }

        let wait_us = pkt.enqueued_at.elapsed().as_micros() as u64;
        let len = pkt.bytes.len() as u64;
        let mut attempts = 0u8;
        while let Err(e) = sock.send_to(&pkt.bytes, pkt.dest) {
            if e.kind() == io::ErrorKind::WouldBlock && attempts < 5 {
                attempts += 1;
                std::thread::sleep(Duration::from_micros(100));
                continue;
            }
            trace!("media udp send_to {} failed: {}", pkt.dest, e);
            break;
        }
        drop(sock);

        match prio {
            MediaPriority::P0Voice => {
                shared.p0_sent.fetch_add(1, Ordering::Relaxed);
                shared.p0_total_wait_us.fetch_add(wait_us, Ordering::Relaxed);
                shared.p0_max_wait_us.fetch_max(wait_us, Ordering::Relaxed);
            }
            MediaPriority::P1Control => {
                shared.p1_sent.fetch_add(1, Ordering::Relaxed);
            }
            MediaPriority::P2Video => {
                shared.p2_sent.fetch_add(1, Ordering::Relaxed);
                shared.p2_bytes_sent.fetch_add(len, Ordering::Relaxed);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ReceivedMediaPacket {
    pub src: SocketAddr,
    pub header: MediaPacketHeader,
    pub payload: Vec<u8>,
    pub received_at: Instant,
}

#[derive(Clone, Debug)]
pub struct MediaTransportConfig {
    pub bind_ip: Ipv4Addr,
    pub bind_port: u16,
    pub bind_interface_index: Option<u32>,
    pub bind_interface_name: Option<String>,
    pub local_mtu: u32,
    pub set_dont_fragment: bool,
    pub pacer: MediaPacerConfig,
}

impl Default for MediaTransportConfig {
    fn default() -> Self {
        Self {
            bind_ip: Ipv4Addr::LOCALHOST,
            bind_port: 0,
            bind_interface_index: None,
            bind_interface_name: None,
            local_mtu: 1408,
            set_dont_fragment: true,
            pacer: MediaPacerConfig::default(),
        }
    }
}

pub struct MediaRxChannels {
    pub voice_rx: mpsc::Receiver<ReceivedMediaPacket>,
    pub control_rx: mpsc::Receiver<ReceivedMediaPacket>,
    pub video_rx: mpsc::Receiver<ReceivedMediaPacket>,
    pub video_control_rx: mpsc::Receiver<ReceivedMediaPacket>,
    pub forza_rx: mpsc::Receiver<ReceivedMediaPacket>,
}

/// Unified UDP media transport shared by M4 Voice (`P0`), Control (`P1`), and M5 Video/FEC (`P2`).
#[derive(Clone)]
pub struct MediaTransport {
    local_addr: Arc<RwLock<SocketAddr>>,
    local_mtu: Arc<AtomicU64>,
    rx_sock: Arc<RwLock<Arc<TokioUdpSocket>>>,
    rebind_notify: Arc<Notify>,
    pacer: MediaPacer,
    cipher: Arc<RwLock<Option<MediaCipher>>>,
    shutdown: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
}

impl MediaTransport {
    pub fn bind(
        config: MediaTransportConfig,
        initial_secret: Option<&ClusterSecret>,
    ) -> Result<(Self, MediaRxChannels), MediaTransportError> {
        let std_rx_sock = bind_udp_socket_with_options(
            config.bind_ip,
            config.bind_port,
            config.bind_interface_index,
            config.bind_interface_name.as_deref(),
            config.set_dont_fragment,
            Some(DSCP_EF_TOS),
            Some(MEDIA_SOCKET_BUF_BYTES),
            true,
        )?;
        let local_addr = Arc::new(RwLock::new(std_rx_sock.local_addr()?));
        let std_tx_sock = std_rx_sock.try_clone()?;

        let pacer = MediaPacer::spawn(std_tx_sock, config.pacer)?;
        let cipher = Arc::new(RwLock::new(
            initial_secret.map(MediaCipher::from_cluster_secret),
        ));
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_notify = Arc::new(Notify::new());
        let rebind_notify = Arc::new(Notify::new());
        let rx_sock = Arc::new(RwLock::new(Arc::new(TokioUdpSocket::from_std(
            std_rx_sock,
        )?)));

        let (voice_tx, voice_rx) = mpsc::channel(256);
        let (control_tx, control_rx) = mpsc::channel(256);
        let (video_tx, video_rx) = mpsc::channel(4096);
        let (video_control_tx, video_control_rx) = mpsc::channel(512);
        let (forza_tx, forza_rx) = mpsc::channel(256);

        let rx_cipher = cipher.clone();
        let rx_shutdown = shutdown.clone();
        let rx_notify = shutdown_notify.clone();
        let rx_rebind = rebind_notify.clone();
        let rx_sock_loop = rx_sock.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            loop {
                if rx_shutdown.load(Ordering::Relaxed) {
                    break;
                }
                let sock = rx_sock_loop.read().expect("rx_sock rwlock").clone();
                let (n, src) = tokio::select! {
                    biased;
                    _ = rx_notify.notified() => break,
                    _ = rx_rebind.notified() => continue,
                    res = sock.recv_from(&mut buf) => match res {
                        Ok(pair) => pair,
                        Err(e) => {
                            debug!("media udp recv error: {e}");
                            continue;
                        }
                    }
                };
                let received_at = Instant::now();
                let raw = &buf[..n];
                let decoded = {
                    let guard = rx_cipher.read().expect("cipher rwlock");
                    match guard.as_ref() {
                        Some(c) => c.open(raw),
                        None => decode_plain_media_packet(raw),
                    }
                };
                let (header, payload) = match decoded {
                    Ok(v) => v,
                    Err(e) => {
                        trace!("dropped invalid/unauthenticated media packet from {src}: {e}");
                        continue;
                    }
                };
                let pkt = ReceivedMediaPacket {
                    src,
                    header,
                    payload,
                    received_at,
                };
                match header.kind {
                    MediaPacketKind::VoiceOpus => {
                        let _ = voice_tx.try_send(pkt);
                    }
                    MediaPacketKind::MediaControl => {
                        match pkt.payload.first().copied() {
                            Some(media_ctrl_subtype::NACK) | Some(media_ctrl_subtype::PLI) => {
                                let _ = video_control_tx.try_send(pkt);
                            }
                            _ => {
                                let _ = control_tx.try_send(pkt);
                            }
                        }
                    }
                    MediaPacketKind::VideoChunk | MediaPacketKind::VideoFec => {
                        let _ = video_tx.try_send(pkt);
                    }
                    MediaPacketKind::ForzaTelemetry => {
                        let _ = forza_tx.try_send(pkt);
                    }
                }
            }
        });

        Ok((
            Self {
                local_addr,
                local_mtu: Arc::new(AtomicU64::new(config.local_mtu as u64)),
                rx_sock,
                rebind_notify,
                pacer,
                cipher,
                shutdown,
                shutdown_notify,
            },
            MediaRxChannels {
                voice_rx,
                control_rx,
                video_rx,
                video_control_rx,
                forza_rx,
            },
        ))
    }

    /// Rebinds the unified UDP media socket onto a new interface/IP without restarting audio/video engines.
    pub fn rebind(&self, config: MediaTransportConfig) -> Result<SocketAddr, MediaTransportError> {
        let std_rx_sock = bind_udp_socket_with_options(
            config.bind_ip,
            config.bind_port,
            config.bind_interface_index,
            config.bind_interface_name.as_deref(),
            config.set_dont_fragment,
            Some(DSCP_EF_TOS),
            Some(MEDIA_SOCKET_BUF_BYTES),
            true,
        )?;
        let new_addr = std_rx_sock.local_addr()?;
        let std_tx_sock = std_rx_sock.try_clone()?;
        let new_rx_sock = Arc::new(TokioUdpSocket::from_std(std_rx_sock)?);

        self.pacer.replace_tx_socket(std_tx_sock)?;
        *self.rx_sock.write().expect("rx_sock rwlock") = new_rx_sock;
        *self.local_addr.write().expect("local_addr rwlock") = new_addr;
        self.set_local_mtu(config.local_mtu);
        self.rebind_notify.notify_waiters();
        Ok(new_addr)
    }

    pub fn local_addr(&self) -> SocketAddr {
        *self.local_addr.read().expect("local_addr rwlock")
    }

    pub fn local_mtu(&self) -> u32 {
        self.local_mtu.load(Ordering::Relaxed) as u32
    }

    pub fn set_local_mtu(&self, mtu: u32) {
        self.local_mtu.store(mtu as u64, Ordering::Relaxed);
    }

    pub fn max_udp_payload_bytes(&self) -> usize {
        derive_udp_payload_bytes(self.local_mtu(), false) as usize
    }

    pub fn set_cluster_secret(&self, secret: Option<&ClusterSecret>) {
        let mut guard = self.cipher.write().expect("cipher rwlock");
        *guard = secret.map(MediaCipher::from_cluster_secret);
    }

    pub fn pacer(&self) -> &MediaPacer {
        &self.pacer
    }

    pub fn pacer_stats(&self) -> PacerStatsSnapshot {
        self.pacer.stats()
    }

    /// Serializes (and encrypts if cluster secret is set) a media datagram, enforces the
    /// DF=1 MTU payload budget, and submits it to the strict-priority `MediaPacer`.
    pub fn send_packet(
        &self,
        dest: SocketAddr,
        header: MediaPacketHeader,
        payload: &[u8],
    ) -> Result<(), MediaTransportError> {
        let wire = {
            let guard = self.cipher.read().expect("cipher rwlock");
            match guard.as_ref() {
                Some(c) => c.seal(header, payload)?,
                None => encode_plain_media_packet(header, payload),
            }
        };
        let max_udp = self.max_udp_payload_bytes();
        if wire.len() > max_udp {
            return Err(MediaTransportError::ExceedsMtu {
                len: wire.len(),
                max: max_udp,
            });
        }
        self.pacer.enqueue(header.kind.priority(), dest, wire);
        Ok(())
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.shutdown_notify.notify_waiters();
        self.pacer.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireloom_crypto::NodeIdentity;

    #[test]
    fn media_header_and_aead_roundtrip_and_tamper_rejection() {
        let secret = ClusterSecret::generate();
        let wrong_secret = ClusterSecret::generate();
        let cipher = MediaCipher::from_cluster_secret(&secret);
        let wrong_cipher = MediaCipher::from_cluster_secret(&wrong_secret);

        let id = NodeIdentity::generate().node_id();
        let hdr = MediaPacketHeader {
            kind: MediaPacketKind::VoiceOpus,
            flags: media_flags::FEC_HINT,
            reserved: 0,
            sender_short_id: node_short_id(&id),
            stream_id: room_stream_id("general"),
            seq: 42,
            timestamp: 960 * 42,
            sent_at_us: 1_700_000_000_123_456,
        };
        let payload = b"opus-frame-bytes-test";
        let sealed = cipher.seal(hdr, payload).unwrap();
        assert_eq!(sealed.len(), MEDIA_HEADER_LEN + payload.len() + MEDIA_AEAD_TAG_LEN);

        let (dec_hdr, dec_payload) = cipher.open(&sealed).unwrap();
        assert_eq!(dec_hdr.kind, MediaPacketKind::VoiceOpus);
        assert_eq!(dec_hdr.seq, 42);
        assert_eq!(dec_hdr.timestamp, 960 * 42);
        assert_eq!(dec_payload, payload);

        // Wrong cluster key must be rejected
        assert!(wrong_cipher.open(&sealed).is_err());

        // Tampering with header AAD (seq byte) must be rejected
        let mut tampered = sealed.clone();
        tampered[23] ^= 0x01;
        assert!(cipher.open(&tampered).is_err());
    }

    #[tokio::test]
    async fn p0_voice_preempts_p2_50mbps_udp_saturation_with_low_jitter_and_zero_loss() {
        let secret = ClusterSecret::generate();
        let (sender, _sender_rx) = MediaTransport::bind(
            MediaTransportConfig {
                bind_ip: Ipv4Addr::LOCALHOST,
                bind_port: 0,
                local_mtu: 1408,
                pacer: MediaPacerConfig {
                    p2_target_bitrate_bps: 55_000_000, // 55 Mbps bulk video load
                    p2_max_burst_bytes: 4 * 1380,
                    p0_queue_capacity: 128,
                    p1_queue_capacity: 256,
                    p2_queue_capacity: 4096,
                },
                ..Default::default()
            },
            Some(&secret),
        )
        .unwrap();

        let (receiver, mut rx_ch) = MediaTransport::bind(
            MediaTransportConfig {
                bind_ip: Ipv4Addr::LOCALHOST,
                bind_port: 0,
                local_mtu: 1408,
                ..Default::default()
            },
            Some(&secret),
        )
        .unwrap();

        let dest = receiver.local_addr();
        let sender_id = node_short_id(&NodeIdentity::generate().node_id());
        let stream_id = room_stream_id("general");

        // Drain incoming video & control packets so receiver OS socket never fills up
        let video_rx_count = Arc::new(AtomicU64::new(0));
        let video_rx_bytes = Arc::new(AtomicU64::new(0));
        let vc = video_rx_count.clone();
        let vb = video_rx_bytes.clone();
        let video_drain = tokio::spawn(async move {
            while let Some(pkt) = rx_ch.video_rx.recv().await {
                vc.fetch_add(1, Ordering::Relaxed);
                vb.fetch_add(pkt.payload.len() as u64, Ordering::Relaxed);
            }
        });
        let ctrl_drain = tokio::spawn(async move {
            while rx_ch.control_rx.recv().await.is_some() {}
        });
        let vctrl_drain = tokio::spawn(async move {
            while rx_ch.video_control_rx.recv().await.is_some() {}
        });

        // Background P2 flooder: continuously push 1300-byte video datagrams (50+ Mbps saturation)
        // plus periodic P1 NACK/PLI control packets.
        let flood_stop = Arc::new(AtomicBool::new(false));
        let fs = flood_stop.clone();
        let flood_sender = sender.clone();
        let flood_task = tokio::spawn(async move {
            let video_payload = vec![0x5Au8; 1300];
            let ctrl_payload = vec![media_ctrl_subtype::NACK, 0, 0, 1];
            let mut vseq = 0u32;
            let mut cseq = 0u32;
            while !fs.load(Ordering::Relaxed) {
                for _ in 0..32 {
                    vseq = vseq.wrapping_add(1);
                    let hdr = MediaPacketHeader {
                        kind: MediaPacketKind::VideoChunk,
                        flags: 0,
                        reserved: 0,
                        sender_short_id: sender_id,
                        stream_id: 99,
                        seq: vseq,
                        timestamp: vseq * 90,
                        sent_at_us: vseq as u64,
                    };
                    let _ = flood_sender.send_packet(dest, hdr, &video_payload);
                }
                cseq = cseq.wrapping_add(1);
                let chdr = MediaPacketHeader {
                    kind: MediaPacketKind::MediaControl,
                    flags: 0,
                    reserved: 0,
                    sender_short_id: sender_id,
                    stream_id: 99,
                    seq: cseq,
                    timestamp: 0,
                    sent_at_us: cseq as u64,
                };
                let _ = flood_sender.send_packet(dest, chdr, &ctrl_payload);
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });

        // Let P2 saturate the pacer for 100ms before starting P0 voice stream
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Send 80 P0 Opus-sized voice packets at strict 20ms intervals (1.6 seconds)
        let total_voice_packets: u32 = 80;
        let start_voice = Instant::now();
        let voice_send_task = {
            let tx = sender.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(20));
                let voice_payload = vec![0xABu8; 80]; // ~32 kbps Opus 20ms frame
                for seq in 0..total_voice_packets {
                    ticker.tick().await;
                    let sent_us = start_voice.elapsed().as_micros() as u64;
                    let hdr = MediaPacketHeader {
                        kind: MediaPacketKind::VoiceOpus,
                        flags: media_flags::FEC_HINT,
                        reserved: 0,
                        sender_short_id: sender_id,
                        stream_id,
                        seq,
                        timestamp: seq * 960,
                        sent_at_us: sent_us,
                    };
                    tx.send_packet(dest, hdr, &voice_payload).unwrap();
                }
            })
        };

        // Receive P0 voice packets and compute RFC 3550 inter-arrival jitter & packet loss
        let mut received_seqs = Vec::with_capacity(total_voice_packets as usize);
        let mut prev_transit_ms: Option<f64> = None;
        let mut rfc3550_jitter_ms: f64 = 0.0;
        let deadline = Instant::now() + Duration::from_secs(4);
        while received_seqs.len() < total_voice_packets as usize && Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(250), rx_ch.voice_rx.recv()).await {
                Ok(Some(pkt)) => {
                    let arrival_ms = start_voice.elapsed().as_secs_f64() * 1000.0;
                    let sent_ms = pkt.header.sent_at_us as f64 / 1000.0;
                    let transit_ms = arrival_ms - sent_ms;
                    if let Some(prev) = prev_transit_ms {
                        let d = (transit_ms - prev).abs();
                        rfc3550_jitter_ms += (d - rfc3550_jitter_ms) / 16.0;
                    }
                    prev_transit_ms = Some(transit_ms);
                    received_seqs.push(pkt.header.seq);
                }
                _ => break,
            }
        }

        voice_send_task.await.unwrap();
        flood_stop.store(true, Ordering::Relaxed);
        flood_task.await.unwrap();
        let stats = sender.pacer_stats();
        let rx_video_bytes = video_rx_bytes.load(Ordering::Relaxed);
        let rx_video_pkts = video_rx_count.load(Ordering::Relaxed);

        sender.shutdown();
        receiver.shutdown();
        video_drain.abort();
        ctrl_drain.abort();
        vctrl_drain.abort();

        let loss_percent = (total_voice_packets as usize - received_seqs.len()) as f64 * 100.0
            / total_voice_packets as f64;
        assert!(
            stats.p2_sent >= 500 && rx_video_pkts >= 200 && rx_video_bytes >= 200_000,
            "P2 video saturation must be genuinely active (p2_sent={}, rx_pkts={}, rx_bytes={})",
            stats.p2_sent,
            rx_video_pkts,
            rx_video_bytes
        );
        assert!(
            loss_percent < 0.5,
            "P0 voice packet loss under P2 saturation must be < 0.5%, got {loss_percent:.2}%"
        );
        assert!(
            rfc3550_jitter_ms < 15.0,
            "P0 voice jitter under P2 saturation must be < 15ms, got {rfc3550_jitter_ms:.3}ms"
        );
        assert!(
            stats.p0_avg_queue_wait_us < 5_000,
            "P0 avg queue wait must be < 5ms, got {}us (max {}us)",
            stats.p0_avg_queue_wait_us,
            stats.p0_max_queue_wait_us
        );
    }
}

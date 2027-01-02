pub mod games_service;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::broadcast;
use wireloom_audio::{FrameDuration, VoiceConfig, VoiceEngine, VoiceError, VoiceQualityPreset};
use wireloom_forza::{
    ForzaDriverSlot, ForzaEdgeState, ForzaHub, ForzaHubConfig, ForzaShmReader, GameProfile,
    default_forza_shm_path, format_battle_report_markdown,
};
use wireloom_chunks::{ChunkError, ChunkStore, DEFAULT_LIGHT_NODE_CACHE_BYTES};
use wireloom_crypto::{
    ClusterSecret, CryptoError, INVITE_VERSION, NodeId, decode_and_verify_invite, encode_invite,
    now_unix_ms,
};
use wireloom_net::{
    AdapterInfo, AdapterKind, AdapterSettings, LivePeerSnapshot, MediaPacketHeader,
    MediaPacketKind, MediaTransport, MediaTransportConfig, MediaTransportError, MeshConfig,
    MeshEngine, MeshError, MeshEvent, PeerConnState, enumerate_system_adapters,
    node_short_id, resolve_bind_targets, select_primary_wireguard,
};
use wireloom_net::route_bypass::build_route_bypass_plan;
use wireloom_net::route_diag::{RouteDiagnosisStatus, RoutePurpose, evaluate_target_route};
use wireloom_proto::ipc::v1::{
    self as ipc, ErrorInfo, Event, Request, Response, event, request, response,
};
use wireloom_proto::wire::v1::{InvitePayload, MediaSessionControl, WireNodeRole};
use wireloom_store::{
    CoreStore, FileStatusSummary, StoreError, StoredAttachment, StoredChannel, StoredMessage,
};
use wireloom_video::{
    COMPACT_SLOT_CAPACITY_BYTES, DEFAULT_SLOT_CAPACITY_BYTES, ShareParams, VideoConfig,
    VideoEngine, VideoError, VideoSourceMode, default_frame_shm_path,
};

pub const DAEMON_VERSION: &str = env!("WIRELOOM_BUILD_VERSION");
pub const DAEMON_GIT_SHA: &str = env!("WIRELOOM_GIT_SHA");
const SETTING_PREFERRED_BIND_ADAPTER: &str = "preferred_bind_adapter";
const SETTING_FORZA_UDP_PORTS: &str = "forza_udp_ports";
const AUTO_FETCH_IMAGE_MAX_BYTES: u64 = 20 * 1024 * 1024;
const AVATARS_CHANNEL_ID: &str = "__avatars__";
const MAX_AVATAR_RAW_FALLBACK_BYTES: u64 = 1024 * 1024;

/// Bitmask capability flags advertised in `PexPeerCard` and `PresencePing/Pong`.
pub mod capabilities {
    pub const FULL_REPLICA: u64 = 1 << 0;
    pub const HEADLESS_CLI: u64 = 1 << 1;
    pub const AUDIO_OPUS: u64 = 1 << 2;
    pub const SCREEN_SHARE_50MBPS: u64 = 1 << 3;
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("chunk error: {0}")]
    Chunk(#[from] ChunkError),
    #[error("crypto error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("mesh error: {0}")]
    Mesh(#[from] MeshError),
    #[error("media transport error: {0}")]
    Media(#[from] MediaTransportError),
    #[error("voice error: {0}")]
    Voice(#[from] VoiceError),
    #[error("video error: {0}")]
    Video(#[from] VideoError),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
}

#[derive(Clone, Debug)]
pub struct CoreConfig {
    pub data_dir: Option<PathBuf>,
    pub in_memory: bool,
    pub display_name: String,
    pub role: WireNodeRole,
    pub listen_port: u16,
    pub bind_ip_override: Option<Ipv4Addr>,
    pub mtu_override: Option<u32>,
    pub wg_cidrs: Vec<String>,
    pub proxy_cidrs: Vec<String>,
    pub advertise_endpoints: Vec<String>,
    pub capabilities_bits: u64,
    pub target_replication_factor: u32,
    pub light_node_cache_bytes: u64,
    /// Voice frame duration in milliseconds (20ms default, or 10ms ultra-low latency).
    pub voice_frame_ms: u32,
    /// Use virtual headless audio I/O instead of opening OS audio devices (useful for tests/CI).
    pub voice_virtual_io: bool,
    /// Optional explicit path for M5 shared-memory video frame ring (`wireloom-viewer`).
    pub video_frame_shm_path: Option<PathBuf>,
    /// Skip OS Wayland/DXGI capture portals and use synthetic test-pattern stream (for tests/CI).
    pub video_virtual_capture: bool,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            data_dir: None,
            in_memory: false,
            display_name: default_hostname(),
            role: WireNodeRole::Full,
            listen_port: 14900,
            bind_ip_override: None,
            mtu_override: None,
            wg_cidrs: Vec::new(),
            proxy_cidrs: Vec::new(),
            advertise_endpoints: Vec::new(),
            capabilities_bits: capabilities::FULL_REPLICA
                | capabilities::HEADLESS_CLI
                | capabilities::AUDIO_OPUS
                | capabilities::SCREEN_SHARE_50MBPS,
            target_replication_factor: 2,
            light_node_cache_bytes: DEFAULT_LIGHT_NODE_CACHE_BYTES,
            voice_frame_ms: 20,
            voice_virtual_io: false,
            video_frame_shm_path: None,
            video_virtual_capture: false,
        }
    }
}

pub fn default_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wireloom")
}

fn default_hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "wireloom-node".to_string())
}

fn find_adapter_by_query(adapters: &[AdapterInfo], query: &str) -> Option<AdapterInfo> {
    let q = query.trim();
    if let Ok(ip) = q.parse::<Ipv4Addr>()
        && let Some(a) = adapters.iter().find(|a| a.ipv4_address == ip)
    {
        return Some(a.clone());
    }
    adapters
        .iter()
        .find(|a| a.id.eq_ignore_ascii_case(q) || a.name.eq_ignore_ascii_case(q))
        .cloned()
}

fn find_usable_adapter(adapters: &[AdapterInfo], query: &str) -> Option<AdapterInfo> {
    find_adapter_by_query(adapters, query)
        .filter(|a| a.is_up && a.kind != AdapterKind::ProxyTun)
}

#[derive(Clone)]
pub struct WireLoomCore {
    store: CoreStore,
    chunks: ChunkStore,
    mesh: MeshEngine,
    media_transport: MediaTransport,
    voice: VoiceEngine,
    video: VideoEngine,
    forza: ForzaHub,
    games: Arc<std::sync::Mutex<wireloom_games::manager::GamesManager>>,
    peer_media_ports: Arc<RwLock<std::collections::HashMap<NodeId, u16>>>,
    image_cache_dir: PathBuf,
    image_fetch_inflight: Arc<std::sync::Mutex<std::collections::HashSet<[u8; 32]>>>,
    image_fetch_sem: Arc<tokio::sync::Semaphore>,
    media_lru: Arc<wireloom_media::BoundedMediaLru>,
    adapter_settings: Arc<RwLock<AdapterSettings>>,
    adapters_cache: Arc<RwLock<Vec<AdapterInfo>>>,
    events_tx: broadcast::Sender<Event>,
    event_seq: Arc<AtomicU64>,
    light_node_cache_bytes: u64,
    _ephemeral_chunks_dir: Option<Arc<tempfile::TempDir>>,
}

impl WireLoomCore {
    pub async fn start(config: CoreConfig) -> Result<Self, CoreError> {
        let (store, chunks, ephemeral_dir) = if config.in_memory {
            let s = CoreStore::open_in_memory()?;
            let tmp = tempfile::tempdir().map_err(ChunkError::Io)?;
            let c = ChunkStore::open(tmp.path().join("chunks"), s.clone())?;
            (s, c, Some(Arc::new(tmp)))
        } else {
            let dir = config.data_dir.clone().unwrap_or_else(default_data_dir);
            let s = CoreStore::open_file(&dir.join("wireloom.db"))?;
            let c = ChunkStore::open(dir.join("chunks"), s.clone())?;
            (s, c, None)
        };

        let saved_overrides = store.get_adapter_overrides()?;
        let mut override_map = std::collections::HashMap::new();
        for (k, v) in saved_overrides {
            if let Some(kind) = AdapterKind::from_proto_i32(v) {
                override_map.insert(k, kind);
            }
        }

        let saved_preferred_bind = store.get_setting(SETTING_PREFERRED_BIND_ADAPTER)?;

        let settings = AdapterSettings {
            wg_cidrs: config.wg_cidrs.clone(),
            proxy_cidrs: config.proxy_cidrs.clone(),
            adapter_overrides: override_map,
            preferred_wg_adapter: None,
            preferred_physical_adapter: None,
            selected_bind_ips: config
                .bind_ip_override
                .map(|ip| vec![ip.to_string()])
                .unwrap_or_default(),
            mtu_override: config.mtu_override,
        };

        let adapters = enumerate_system_adapters(&settings);
        let bind_targets = resolve_bind_targets(&adapters, &settings, false);
        let saved_bind_match = saved_preferred_bind.as_deref().and_then(|pref| {
            find_usable_adapter(&adapters, pref)
        });
        let primary_bind = saved_bind_match
            .or_else(|| select_primary_wireguard(&adapters, &settings).cloned())
            .or_else(|| bind_targets.first().cloned());

        let (bind_ip, bind_idx, bind_name, bind_kind, local_mtu) =
            if let Some(explicit_ip) = config.bind_ip_override {
                let matched = adapters.iter().find(|a| a.ipv4_address == explicit_ip);
                (
                    explicit_ip,
                    matched.map(|a| a.interface_index),
                    matched.map(|a| a.name.clone()),
                    matched.map(|a| a.kind).unwrap_or(AdapterKind::Loopback),
                    matched
                        .map(|a| a.effective_mtu(config.mtu_override))
                        .unwrap_or_else(|| config.mtu_override.unwrap_or(1408)),
                )
            } else if let Some(target) = primary_bind {
                (
                    target.ipv4_address,
                    Some(target.interface_index),
                    Some(target.name.clone()),
                    target.kind,
                    target.effective_mtu(config.mtu_override),
                )
            } else {
                (
                    Ipv4Addr::LOCALHOST,
                    None,
                    None,
                    AdapterKind::Loopback,
                    config.mtu_override.unwrap_or(1408),
                )
            };

        let local_state = store.load_or_init_local_state(
            &config.display_name,
            config.role,
            config.capabilities_bits,
        )?;

        let mesh = MeshEngine::start(
            store.clone(),
            chunks.clone(),
            MeshConfig {
                bind_ip,
                listen_port: config.listen_port,
                bind_interface_index: bind_idx,
                bind_interface_name: bind_name,
                bind_link_kind: bind_kind,
                local_mtu,
                heartbeat_interval: Duration::from_secs(15),
                reconnect_base_delay: Duration::from_millis(400),
                target_replication_factor: config.target_replication_factor,
                replication_interval: Duration::from_secs(2),
            },
        )
        .await?;

        let bound_addr = mesh.local_addr().ok();
        let initial_eps = if !config.advertise_endpoints.is_empty() {
            config.advertise_endpoints.clone()
        } else {
            bound_addr.map(|a| vec![a.to_string()]).unwrap_or_default()
        };
        if !initial_eps.is_empty() && local_state.advertised_endpoints != initial_eps {
            let _ = store.bump_local_endpoints(initial_eps)?;
        }

        // Bind unified UDP media channel (P0 Voice / P1 Control / P2 Video) with DF=1 & DSCP EF
        let desired_media_port = if config.listen_port == 0 {
            0
        } else {
            bound_addr
                .map(|a| a.port().saturating_add(1))
                .unwrap_or_else(|| config.listen_port.saturating_add(1))
        };
        let (media_ip, media_if_idx, media_if_name, media_mtu) = mesh.bind_info();
        let media_cfg = MediaTransportConfig {
            bind_ip: media_ip,
            bind_port: desired_media_port,
            bind_interface_index: media_if_idx,
            bind_interface_name: media_if_name.clone(),
            local_mtu: media_mtu,
            set_dont_fragment: true,
            ..Default::default()
        };
        let (media_transport, media_rx) = match MediaTransport::bind(
            media_cfg.clone(),
            local_state.cluster_secret.as_ref(),
        ) {
            Ok(pair) => pair,
            Err(_) if desired_media_port != 0 => MediaTransport::bind(
                MediaTransportConfig {
                    bind_port: 0,
                    ..media_cfg
                },
                local_state.cluster_secret.as_ref(),
            )?,
            Err(e) => return Err(e.into()),
        };

        let voice_cfg = VoiceConfig {
            frame_duration: FrameDuration::from_ms(config.voice_frame_ms),
            virtual_io: config.voice_virtual_io,
            ..Default::default()
        };
        let voice = VoiceEngine::start(
            local_state.identity.node_id(),
            media_transport.clone(),
            media_rx.voice_rx,
            media_rx.control_rx,
            voice_cfg,
        );

        let frame_shm_path = if let Some(p) = config.video_frame_shm_path.clone() {
            p
        } else if let Some(tmp) = &ephemeral_dir {
            tmp.path().join("video-frames.shm")
        } else {
            default_frame_shm_path()
        };
        let video_cfg = VideoConfig {
            frame_shm_path,
            shm_slot_capacity_bytes: if config.in_memory {
                COMPACT_SLOT_CAPACITY_BYTES
            } else {
                DEFAULT_SLOT_CAPACITY_BYTES
            },
            virtual_capture_only: config.video_virtual_capture || config.in_memory,
            ..Default::default()
        };
        let video = VideoEngine::start(
            local_state.identity.node_id(),
            media_transport.clone(),
            media_rx.video_rx,
            media_rx.video_control_rx,
            video_cfg,
        );

        let forza_shm_path = if let Some(tmp) = &ephemeral_dir {
            tmp.path().join("forza-telemetry.shm")
        } else {
            default_forza_shm_path()
        };
        let forza_custom_cars = if config.in_memory {
            None
        } else {
            Some(
                config
                    .data_dir
                    .clone()
                    .unwrap_or_else(default_data_dir)
                    .join("custom_cars.json"),
            )
        };
        let image_cache_dir = if let Some(tmp) = &ephemeral_dir {
            tmp.path().join("image-cache")
        } else {
            config
                .data_dir
                .clone()
                .unwrap_or_else(default_data_dir)
                .join("image-cache")
        };
        let saved_forza_ports: Vec<u16> = store
            .get_setting(SETTING_FORZA_UDP_PORTS)
            .ok()
            .flatten()
            .map(|s| {
                s.split(',')
                    .filter_map(|p| p.trim().parse::<u16>().ok())
                    .filter(|&p| p >= 1024)
                    .collect::<Vec<u16>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![5300, 5555]);

        let forza = ForzaHub::new(ForzaHubConfig {
            shm_path: forza_shm_path,
            udp_ports: saved_forza_ports,
            custom_cars_path: forza_custom_cars,
            recordings_dir: None,
            local_driver_name: local_state.display_name.clone(),
            bind_ip: Ipv4Addr::UNSPECIFIED,
            // Auto-start zero-idle blocking UDP listeners in production daemon (0% CPU, 0 B idle disk writes)
            auto_start_udp: !config.in_memory,
        });

        let (events_tx, _) = broadcast::channel(512);
        let event_seq = Arc::new(AtomicU64::new(1));

        let games = Arc::new(std::sync::Mutex::new(
            wireloom_games::manager::GamesManager::new(
                local_state.identity.node_id().to_vec(),
                local_state.display_name.clone(),
            ),
        ));

        let core = Self {
            store,
            chunks,
            mesh,
            media_transport,
            voice,
            video,
            forza,
            games,
            peer_media_ports: Arc::new(RwLock::new(std::collections::HashMap::new())),
            image_cache_dir,
            image_fetch_inflight: Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
            image_fetch_sem: Arc::new(tokio::sync::Semaphore::new(2)),
            media_lru: Arc::new(wireloom_media::BoundedMediaLru::new(
                wireloom_media::DEFAULT_MEDIA_LRU_BYTES,
            )),
            adapter_settings: Arc::new(RwLock::new(settings)),
            adapters_cache: Arc::new(RwLock::new(adapters)),
            events_tx,
            event_seq,
            light_node_cache_bytes: config.light_node_cache_bytes,
            _ephemeral_chunks_dir: ephemeral_dir,
        };

        // Edge-triggered Forza state events (never periodic).
        let core_for_forza_ev = core.clone();
        core.forza.set_state_callback(Arc::new(move |st: ForzaEdgeState| {
            core_for_forza_ev.emit_event(event::Payload::ForzaStateChanged(
                ipc::ForzaStateChanged {
                    active: st.active,
                    udp_listening: st.udp_listening,
                    demo_active: st.demo_active,
                    demo_dual: st.demo_dual,
                    demo_hz: st.demo_hz,
                    use_imperial: st.use_imperial,
                    recording: st.recording,
                    game_profile: st.game_profile.as_str().to_string(),
                    shm_path: st.shm_path.to_string_lossy().to_string(),
                    driver_count: st.driver_count,
                    udp_ports: st.udp_ports.into_iter().map(|p| p as u32).collect(),
                    udp_packets_total: st.udp_packets_total,
                    last_source: st.last_source,
                    auto_reset: st.auto_reset,
                },
            ));
        }));

        // Forward local Forza UDP packets to online WireGuard cluster peers' real media UDP ports at P2 priority.
        // Capture Tokio runtime handle because `wl-forza-hub` is a dedicated std::thread (not a Tokio worker).
        let core_for_forza_tx = core.clone();
        let forza_rt = tokio::runtime::Handle::current();
        let local_short = node_short_id(&local_state.identity.node_id());
        let forza_tx_seq = Arc::new(AtomicU64::new(1));
        core.forza.set_outbound_callback(Arc::new(move |raw: &[u8]| {
            let core_tx = core_for_forza_tx.clone();
            let seq = forza_tx_seq.fetch_add(1, Ordering::Relaxed) as u32;
            let payload = raw.to_vec();
            forza_rt.spawn(async move {
                let peers = core_tx.mesh.live_peer_snapshots().await;
                if peers.is_empty() {
                    return;
                }
                let media_ports = core_tx
                    .peer_media_ports
                    .read()
                    .expect("peer_media_ports rwlock")
                    .clone();
                let hdr = MediaPacketHeader {
                    kind: MediaPacketKind::ForzaTelemetry,
                    flags: 0,
                    reserved: 0,
                    sender_short_id: local_short,
                    stream_id: 0x465A_0001, // "FZ"
                    seq,
                    timestamp: 0,
                    sent_at_us: now_unix_ms().saturating_mul(1000),
                };
                for (nid, snap) in peers {
                    if snap.state != PeerConnState::Online {
                        continue;
                    }
                    if let Ok(quic_dest) = snap.active_endpoint.parse::<SocketAddr>() {
                        let udp_port = media_ports
                            .get(&nid)
                            .copied()
                            .unwrap_or_else(|| quic_dest.port().saturating_add(1));
                        let media_dest = SocketAddr::new(quic_dest.ip(), udp_port);
                        let _ = core_tx.media_transport.send_packet(media_dest, hdr, &payload);
                    }
                }
            });
        }));

        // Inbound remote Forza telemetry packets over WireGuard P2 channel.
        let core_for_forza_rx = core.clone();
        let mut forza_rx = media_rx.forza_rx;
        tokio::spawn(async move {
            while let Some(pkt) = forza_rx.recv().await {
                if pkt.payload.len() < 232 || pkt.header.sender_short_id == local_short {
                    continue;
                }
                let short = pkt.header.sender_short_id;
                let mut drv_id = String::with_capacity(19);
                drv_id.push_str("wg-");
                for b in short {
                    use std::fmt::Write;
                    let _ = write!(&mut drv_id, "{b:02x}");
                }
                let display = core_for_forza_rx
                    .store
                    .list_peers()
                    .ok()
                    .and_then(|list| {
                        list.into_iter()
                            .find(|p| node_short_id(&p.node_id) == short)
                            .map(|p| p.display_name)
                    })
                    .unwrap_or_else(|| drv_id.clone());
                core_for_forza_rx
                    .forza
                    .ingest_remote_packet(drv_id, display, pkt.payload);
            }
        });

        core.spawn_mesh_event_bridge();
        core.spawn_media_telemetry_bridge();
        Ok(core)
    }

    fn spawn_media_telemetry_bridge(&self) {
        let mut voice_rx = self.voice.subscribe_telemetry();
        let mut video_rx = self.video.subscribe_telemetry();
        let core = self.clone();
        tokio::spawn(async move {
            let mut was_active = false;
            loop {
                tokio::select! {
                    res = voice_rx.recv() => {
                        if res.is_err() {
                            break;
                        }
                    }
                    res = video_rx.recv() => {
                        if res.is_err() {
                            break;
                        }
                    }
                }
                let v = core.voice.telemetry();
                let vid = core.video.telemetry();
                let is_active = v.active || vid.sharing || vid.watching;
                // Zero-idle IPC traffic: never broadcast idle telemetry to GUI heads except once
                // on the active -> idle transition so UIs reset to Idle cleanly and go silent.
                if !is_active && !was_active {
                    continue;
                }
                was_active = is_active;
                let eff_mtu = if vid.effective_mtu > 0 {
                    vid.effective_mtu
                } else {
                    v.effective_mtu
                };
                let loss = if vid.watching {
                    vid.packet_loss_percent
                } else {
                    v.packet_loss_percent
                };
                core.emit_event(event::Payload::MediaTelemetry(ipc::MediaTelemetryEvent {
                    video_bitrate_kbps: vid.video_bitrate_kbps,
                    video_fps: vid.video_fps,
                    rtt_ms: v.rtt_ms,
                    effective_mtu: eff_mtu,
                    packet_loss_percent: loss,
                    fec_overhead_percent: vid.fec_overhead_percent,
                    voice_level_db: v.voice_level_db,
                    zero_copy_active: vid.zero_copy_active,
                    deafened: v.deafened,
                    transmitting: v.transmitting,
                    tx_bitrate_kbps: v.tx_bitrate_kbps,
                    voice_active: v.active,
                    screen_sharing: vid.sharing,
                    screen_watching: vid.watching,
                }));
            }
        });
    }

    fn build_voice_control(&self, action: &str, room_id: &str) -> MediaSessionControl {
        let st = self.voice.status();
        MediaSessionControl {
            action: action.to_string(),
            target_bitrate_kbps: 32,
            max_udp_payload: self.media_transport.max_udp_payload_bytes() as u32,
            codec: "opus".to_string(),
            room_id: room_id.to_string(),
            media_udp_port: self.media_transport.local_addr().port() as u32,
            frame_duration_ms: st.frame_duration_ms,
            target_fps: 0,
            width: 0,
            height: 0,
        }
    }

    fn build_video_control(&self, action: &str) -> MediaSessionControl {
        let st = self.video.status();
        let tel = self.video.telemetry();
        MediaSessionControl {
            action: action.to_string(),
            target_bitrate_kbps: st.target_bitrate_mbps * 1000,
            max_udp_payload: self.media_transport.max_udp_payload_bytes() as u32,
            codec: st.codec.as_str().to_string(),
            room_id: "screen".to_string(),
            media_udp_port: self.media_transport.local_addr().port() as u32,
            frame_duration_ms: 0,
            target_fps: st.target_fps,
            width: tel.width as u32,
            height: tel.height as u32,
        }
    }

    fn schedule_image_autofetch(&self, mid: [u8; 32], fid: [u8; 32]) {
        {
            let mut inflight = self
                .image_fetch_inflight
                .lock()
                .expect("image_fetch_inflight mutex");
            if !inflight.insert(fid) {
                return;
            }
        }
        let core_img = self.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _permit = core_img.image_fetch_sem.acquire().await.ok();
                let pinned = core_img
                    .store
                    .load_local_state()
                    .map(|s| s.role == WireNodeRole::Full)
                    .unwrap_or(false);
                if core_img.mesh.fetch_file_chunks(fid, pinned).await.is_ok()
                    && let Ok(Some(updated)) = core_img.store.get_message(&mid)
                {
                    let core_cache = core_img.clone();
                    let updated_for_cache = updated.clone();
                    let att_paths = tokio::task::spawn_blocking(move || {
                        core_cache.resolve_message_attachment_paths(&updated_for_cache, true)
                    })
                    .await
                    .unwrap_or_default();
                    let lid = core_img.local_node_id();
                    core_img.emit_event(event::Payload::ChatMessageReceived(
                        ipc::ChatMessageReceived {
                            message: Some(message_to_proto(&updated, true, lid, &att_paths)),
                        },
                    ));
                }
                core_img
                    .image_fetch_inflight
                    .lock()
                    .expect("image_fetch_inflight mutex")
                    .remove(&fid);
            });
        } else {
            self.image_fetch_inflight
                .lock()
                .expect("image_fetch_inflight mutex")
                .remove(&fid);
        }
    }

    fn spawn_mesh_event_bridge(&self) {
        const BULK_SYNC_EVENT_THRESHOLD: usize = 5;
        const BULK_NOTIFY_COALESCE_MS: u64 = 250;

        let mut rx = self.mesh.subscribe();
        let core = self.clone();
        tokio::spawn(async move {
            let mut last_bulk_emit: Option<tokio::time::Instant> = None;
            let mut pending_bulk_flush: Option<tokio::time::Instant> = None;

            loop {
                let ev_res = tokio::select! {
                    biased;
                    _ = async {
                        match pending_bulk_flush {
                            Some(deadline) => tokio::time::sleep_until(deadline).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        pending_bulk_flush = None;
                        last_bulk_emit = Some(tokio::time::Instant::now());
                        core.emit_cluster_state_changed();
                        continue;
                    }
                    res = rx.recv() => res,
                };

                let ev = match ev_res {
                    Ok(ev) => ev,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let now = tokio::time::Instant::now();
                        if last_bulk_emit.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(BULK_NOTIFY_COALESCE_MS)) {
                            last_bulk_emit = Some(now);
                            pending_bulk_flush = None;
                            core.emit_cluster_state_changed();
                        } else if pending_bulk_flush.is_none() {
                            pending_bulk_flush = Some(now + Duration::from_millis(BULK_NOTIFY_COALESCE_MS));
                        }
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };

                match ev {
                    MeshEvent::PeerPresenceChanged(snap) => {
                        match snap.state {
                            PeerConnState::Offline => {
                                core.voice.remove_peer(&snap.node_id);
                                core.video.remove_peer(&snap.node_id);
                                core.peer_media_ports
                                    .write()
                                    .expect("peer_media_ports rwlock")
                                    .remove(&snap.node_id);
                            }
                            PeerConnState::Online => {
                                // Announce our actual UDP media port immediately so Forza/Voice/Video
                                // always reach the peer's MediaTransport socket (not its QUIC port!).
                                let hello = MediaSessionControl {
                                    action: "media_port_hello".to_string(),
                                    target_bitrate_kbps: 0,
                                    max_udp_payload: core.media_transport.max_udp_payload_bytes() as u32,
                                    codec: String::new(),
                                    room_id: String::new(),
                                    media_udp_port: core.media_transport.local_addr().port() as u32,
                                    frame_duration_ms: 0,
                                    target_fps: 0,
                                    width: 0,
                                    height: 0,
                                };
                                let _ = core.mesh.send_media_control(snap.node_id, hello).await;

                                let vst = core.voice.status();
                                if vst.active {
                                    let ctrl = core.build_voice_control("voice_join", &vst.room_id);
                                    let _ = core.mesh.send_media_control(snap.node_id, ctrl).await;
                                }
                                let vid_st = core.video.status();
                                if vid_st.sharing {
                                    let offer = core.build_video_control("offer");
                                    let _ = core.mesh.send_media_control(snap.node_id, offer).await;
                                }
                                core.sync_hosted_rooms_to_peer(snap.node_id).await;
                            }
                            PeerConnState::Connecting => {}
                        }
                        if let Ok(peer_proto) = core.build_peer_proto(&snap.node_id, Some(&snap)) {
                            core.emit_event(event::Payload::PeerPresenceChanged(
                                ipc::PeerPresenceChanged {
                                    peer: Some(peer_proto),
                                },
                            ));
                        }
                    }
                    MeshEvent::PeerBookUpdated { node_id, reason } => {
                        let live = core.mesh.live_peer_snapshots().await;
                        if let Ok(peer_proto) = core.build_peer_proto(&node_id, live.get(&node_id))
                        {
                            core.emit_event(event::Payload::PeerBookUpdated(
                                ipc::PeerBookUpdated {
                                    peer: Some(peer_proto),
                                    reason,
                                },
                            ));
                        }
                    }
                    MeshEvent::OpLogSynced {
                        message_ids,
                        file_ids,
                        ..
                    } => {
                        let local_id = core.local_node_id();
                        if !file_ids.is_empty() {
                            if let Ok(orphaned) = core.store.prune_unreferenced_local_chunks()
                                && !orphaned.is_empty()
                            {
                                let _ = core.chunks.remove_chunk_files(&orphaned);
                            }
                            for fid in &file_ids {
                                if core.store.get_file_manifest(fid).ok().flatten().is_none() {
                                    core.remove_cached_image_for_file(fid);
                                }
                            }
                            // If a newly synced file manifest corresponds to a peer's custom avatar,
                            // kick off lazy background download so UIs display it automatically.
                            if let Ok(peers) = core.store.list_peers() {
                                for p in peers {
                                    if p.avatar_file_id.len() == 32
                                        && file_ids.iter().any(|f| f.as_slice() == p.avatar_file_id.as_slice())
                                    {
                                        let _ = core.resolve_avatar_local_path(&p.avatar_file_id, Some(p.node_id));
                                    }
                                }
                            }
                        }
                        if message_ids.is_empty() || message_ids.len() > BULK_SYNC_EVENT_THRESHOLD {
                            // Bulk catch-up sync (e.g. new user joining a cluster with hundreds of messages)
                            // or channel/file metadata ops: emit a single coalesced ClusterStateChanged
                            // instead of flooding IPC with hundreds of individual ChatMessageReceived events
                            // and spawning unbounded historical image downloads.
                            let now = tokio::time::Instant::now();
                            let coalesce = Duration::from_millis(BULK_NOTIFY_COALESCE_MS);
                            if last_bulk_emit.is_none_or(|t| now.saturating_duration_since(t) >= coalesce) {
                                last_bulk_emit = Some(now);
                                pending_bulk_flush = None;
                                core.emit_cluster_state_changed();
                            } else if pending_bulk_flush.is_none() {
                                pending_bulk_flush = Some(now + coalesce);
                            }
                        } else {
                            for mid in message_ids {
                                if let Ok(Some(msg)) = core.store.get_message(&mid) {
                                    let core_cache = core.clone();
                                    let msg_for_cache = msg.clone();
                                    let att_paths = tokio::task::spawn_blocking(move || {
                                        core_cache.resolve_message_attachment_paths(&msg_for_cache, true)
                                    })
                                    .await
                                    .unwrap_or_default();
                                    core.emit_event(event::Payload::ChatMessageReceived(
                                        ipc::ChatMessageReceived {
                                            message: Some(message_to_proto(&msg, true, local_id, &att_paths)),
                                        },
                                    ));
                                    // If any remote image attachment chunks aren't local yet (<= 20 MiB),
                                    // auto-fetch chunks via bounded/deduplicated background worker.
                                    for att in &msg.attachments {
                                        if !att.ready
                                            && is_image_attachment(&att.mime, &att.filename)
                                            && att.bytes <= AUTO_FETCH_IMAGE_MAX_BYTES
                                        {
                                            core.schedule_image_autofetch(mid, att.file_id);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    MeshEvent::ChunkTransferProgress {
                        file_id,
                        completed_chunks,
                        total_chunks,
                        bytes_per_sec,
                        active_sources,
                    } => {
                        core.emit_event(event::Payload::ChunkTransferProgress(
                            ipc::ChunkTransferProgress {
                                file_id: file_id.to_vec(),
                                completed_chunks,
                                total_chunks,
                                bytes_per_sec,
                                active_sources,
                            },
                        ));
                    }
                    MeshEvent::MediaControlReceived {
                        peer_id,
                        peer_remote_addr,
                        control,
                    } => {
                        if control.media_udp_port > 0 && control.media_udp_port <= u16::MAX as u32 {
                            core.peer_media_ports
                                .write()
                                .expect("peer_media_ports rwlock")
                                .insert(peer_id, control.media_udp_port as u16);
                        }
                        let room = if control.room_id.trim().is_empty() {
                            "general".to_string()
                        } else {
                            control.room_id.clone()
                        };
                        match control.action.as_str() {
                            "media_port_hello" => {}
                            "voice_join" | "voice_offer" | "voice_answer" => {
                                let udp_port = if control.media_udp_port > 0
                                    && control.media_udp_port <= u16::MAX as u32
                                {
                                    control.media_udp_port as u16
                                } else {
                                    peer_remote_addr.port().saturating_add(1)
                                };
                                let udp_addr = SocketAddr::new(peer_remote_addr.ip(), udp_port);
                                core.voice.upsert_peer_endpoint(peer_id, &room, udp_addr);

                                if control.action != "voice_answer" {
                                    let local_vst = core.voice.status();
                                    if local_vst.active && local_vst.room_id == room {
                                        let ans =
                                            core.build_voice_control("voice_answer", &room);
                                        let _ =
                                            core.mesh.send_media_control(peer_id, ans).await;
                                    }
                                }
                            }
                            "voice_leave" => {
                                core.voice.remove_peer(&peer_id);
                            }
                            "offer" => {
                                let udp_port = if control.media_udp_port > 0
                                    && control.media_udp_port <= u16::MAX as u32
                                {
                                    control.media_udp_port as u16
                                } else {
                                    peer_remote_addr.port().saturating_add(1)
                                };
                                let udp_addr = SocketAddr::new(peer_remote_addr.ip(), udp_port);
                                core.video.set_sharer_peer(peer_id, udp_addr);
                                if core.video.status().watching {
                                    let ans = core.build_video_control("answer");
                                    let _ = core.mesh.send_media_control(peer_id, ans).await;
                                }
                            }
                            "answer" => {
                                let udp_port = if control.media_udp_port > 0
                                    && control.media_udp_port <= u16::MAX as u32
                                {
                                    control.media_udp_port as u16
                                } else {
                                    peer_remote_addr.port().saturating_add(1)
                                };
                                let udp_addr = SocketAddr::new(peer_remote_addr.ip(), udp_port);
                                core.video.upsert_viewer_peer(peer_id, udp_addr);
                            }
                            "pli" => {
                                core.video.force_keyframe();
                            }
                            "bitrate_hint" => {
                                if control.target_bitrate_kbps > 0 {
                                    core.video.on_bitrate_hint_kbps(control.target_bitrate_kbps);
                                }
                            }
                            "stop" => {
                                core.video.remove_peer(&peer_id);
                            }
                            "stop_watch" => {
                                core.video.remove_viewer_peer(&peer_id);
                            }
                            _ => {}
                        }
                    }
                    MeshEvent::GameWireReceived { peer_id, packet } => {
                        core.handle_game_wire(peer_id, packet).await;
                    }
                }
            }
        });
    }

    fn emit_event(&self, payload: event::Payload) {
        let seq = self.event_seq.fetch_add(1, Ordering::Relaxed);
        let _ = self.events_tx.send(Event {
            event_seq: seq,
            timestamp_ms: now_unix_ms(),
            payload: Some(payload),
        });
    }

    fn emit_cluster_state_changed(&self) {
        if let Ok(local) = self.store.load_local_state() {
            self.emit_event(event::Payload::ClusterStateChanged(
                ipc::ClusterStateChanged {
                    initialized: local.cluster_secret.is_some(),
                    cluster_id_hex: local
                        .cluster_secret
                        .as_ref()
                        .map(ClusterSecret::cluster_id_hex)
                        .unwrap_or_default(),
                    endpoint_seq: local.endpoint_seq,
                },
            ));
        }
    }

    fn peer_display_name(&self, peer_id: &NodeId) -> String {
        if let Ok(local) = self.store.load_local_state()
            && local.identity.node_id() == *peer_id
        {
            return format!("{} (self)", local.display_name);
        }
        if let Ok(peers) = self.store.list_peers()
            && let Some(p) = peers.into_iter().find(|p| p.node_id == *peer_id)
        {
            return p.display_name;
        }
        peer_id.fingerprint()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Event> {
        self.events_tx.subscribe()
    }

    pub fn store(&self) -> &CoreStore {
        &self.store
    }

    pub fn chunks(&self) -> &ChunkStore {
        &self.chunks
    }

    pub fn mesh(&self) -> &MeshEngine {
        &self.mesh
    }

    pub fn media_transport(&self) -> &MediaTransport {
        &self.media_transport
    }

    pub fn voice(&self) -> &VoiceEngine {
        &self.voice
    }

    pub fn video(&self) -> &VideoEngine {
        &self.video
    }

    pub async fn shutdown(&self) {
        self.video.shutdown();
        self.forza.shutdown();
        self.voice.shutdown();
        self.media_transport.shutdown();
        self.mesh.shutdown().await;
    }

    pub fn node_identity_summary(&self) -> Result<(Vec<u8>, String, String), CoreError> {
        let local = self.store.load_local_state()?;
        let id = local.identity.node_id();
        Ok((id.to_vec(), id.fingerprint(), local.display_name))
    }

    pub async fn get_status(
        &self,
        connected_ipc_clients: u32,
    ) -> Result<ipc::GetStatusResponse, CoreError> {
        let local = self.store.load_local_state()?;
        let peers = self.store.list_peers()?;
        let live = self.mesh.live_peer_snapshots().await;
        let online_count = live
            .values()
            .filter(|s| s.state == PeerConnState::Online)
            .count() as u32;
        let bound_addrs = self
            .mesh
            .local_addr()
            .map(|a| vec![a.to_string()])
            .unwrap_or_default();

        let self_avatar_path = self.resolve_avatar_local_path(&local.avatar_file_id, None);
        Ok(ipc::GetStatusResponse {
            daemon_version: DAEMON_VERSION.to_string(),
            node_id: local.identity.node_id().to_vec(),
            fingerprint: local.identity.node_id().fingerprint(),
            display_name: local.display_name,
            role: wire_role_to_ipc(local.role) as i32,
            cluster_initialized: local.cluster_secret.is_some(),
            cluster_id_hex: local
                .cluster_secret
                .as_ref()
                .map(ClusterSecret::cluster_id_hex)
                .unwrap_or_default(),
            bound_listen_addrs: bound_addrs,
            advertised_endpoints: local.advertised_endpoints,
            endpoint_seq: local.endpoint_seq,
            effective_mtu: self.mesh.local_mtu(),
            online_peer_count: online_count,
            total_peer_count: peers.len() as u32,
            connected_ipc_clients,
            avatar_file_id: local.avatar_file_id,
            avatar_local_path: self_avatar_path,
        })
    }

    pub fn list_adapters(&self, refresh: bool) -> Vec<ipc::NetworkAdapterInfo> {
        let settings = self
            .adapter_settings
            .read()
            .expect("settings rwlock")
            .clone();
        let adapters = if refresh {
            let fresh = enumerate_system_adapters(&settings);
            *self.adapters_cache.write().expect("adapters rwlock") = fresh.clone();
            fresh
        } else {
            self.adapters_cache.read().expect("adapters rwlock").clone()
        };

        let (bound_ip, _, bound_name, _) = self.mesh.bind_info();
        let has_exact_name = bound_name.as_deref().is_some_and(|bn| {
            adapters
                .iter()
                .any(|a| a.ipv4_address == bound_ip && a.name == bn)
        });

        adapters
            .iter()
            .map(|a| {
                let is_bound = a.ipv4_address == bound_ip
                    && (!has_exact_name || bound_name.as_deref() == Some(a.name.as_str()));
                a.to_proto(is_bound, settings.mtu_override)
            })
            .collect()
    }

    pub async fn list_peers(&self) -> Result<Vec<ipc::PeerInfo>, CoreError> {
        let local = self.store.load_local_state()?;
        let stored_peers = self.store.list_peers()?;
        let live = self.mesh.live_peer_snapshots().await;

        let self_avatar_path = self.resolve_avatar_local_path(&local.avatar_file_id, None);
        let mut out = Vec::with_capacity(stored_peers.len() + 1);
        out.push(ipc::PeerInfo {
            node_id: local.identity.node_id().to_vec(),
            fingerprint: local.identity.node_id().fingerprint(),
            display_name: local.display_name,
            role: wire_role_to_ipc(local.role) as i32,
            endpoint_seq: local.endpoint_seq,
            endpoints: local.advertised_endpoints,
            active_endpoint: self
                .mesh
                .local_addr()
                .map(|a| a.to_string())
                .unwrap_or_default(),
            state: ipc::PeerConnectionState::Online as i32,
            rtt_ms: 0,
            link_kind: ipc::AdapterKind::Loopback as i32,
            effective_mtu: self.mesh.local_mtu(),
            capabilities_bits: local.capabilities_bits,
            last_seen_ms: now_unix_ms(),
            is_self: true,
            avatar_file_id: local.avatar_file_id,
            avatar_local_path: self_avatar_path,
        });

        for p in stored_peers {
            let snap = live.get(&p.node_id);
            let avatar_path = self.resolve_avatar_local_path(&p.avatar_file_id, Some(p.node_id));
            out.push(peer_to_proto(&p, snap, avatar_path));
        }
        Ok(out)
    }

    pub async fn init_cluster(
        &self,
        req: ipc::InitClusterRequest,
    ) -> Result<ipc::InitClusterResponse, CoreError> {
        let secret = ClusterSecret::generate();
        let role = ipc_role_to_wire(req.role);
        let eps = if req.advertise_endpoints.is_empty() {
            None
        } else {
            Some(req.advertise_endpoints)
        };
        let state = self.store.set_cluster_config(
            &secret,
            (!req.display_name.trim().is_empty()).then_some(req.display_name.as_str()),
            role,
            eps,
        )?;
        self.media_transport.set_cluster_secret(Some(&secret));
        let invite_code = self.build_invite_string(&state, &secret, 0, Vec::new())?;
        let cluster_id_hex = secret.cluster_id_hex();

        self.emit_event(event::Payload::ClusterStateChanged(
            ipc::ClusterStateChanged {
                initialized: true,
                cluster_id_hex: cluster_id_hex.clone(),
                endpoint_seq: state.endpoint_seq,
            },
        ));

        Ok(ipc::InitClusterResponse {
            cluster_id_hex,
            invite_code,
        })
    }

    pub fn create_invite(
        &self,
        req: ipc::CreateInviteRequest,
    ) -> Result<ipc::CreateInviteResponse, CoreError> {
        let state = self.store.load_local_state()?;
        let secret = state
            .cluster_secret
            .clone()
            .ok_or(StoreError::ClusterNotInitialized)?;
        let invite_code =
            self.build_invite_string(&state, &secret, req.ttl_seconds, req.override_endpoints)?;
        Ok(ipc::CreateInviteResponse { invite_code })
    }

    pub async fn join_cluster(
        &self,
        req: ipc::JoinClusterRequest,
    ) -> Result<ipc::JoinClusterResponse, CoreError> {
        let now = now_unix_ms();
        let (secret, seed_card, _) = decode_and_verify_invite(&req.invite_code, now)?;
        let role = ipc_role_to_wire(req.role);
        let eps = if req.advertise_endpoints.is_empty() {
            None
        } else {
            Some(req.advertise_endpoints)
        };

        let state = self.store.set_cluster_config(
            &secret,
            (!req.display_name.trim().is_empty()).then_some(req.display_name.as_str()),
            role,
            eps,
        )?;
        self.media_transport.set_cluster_secret(Some(&secret));
        let (seed_id, _) = self.store.upsert_verified_peer_card(&seed_card)?;
        self.mesh.trigger_reconnect();

        let seed_proto = self.build_peer_proto(&seed_id, None)?;
        let cluster_id_hex = secret.cluster_id_hex();
        self.emit_event(event::Payload::ClusterStateChanged(
            ipc::ClusterStateChanged {
                initialized: true,
                cluster_id_hex: cluster_id_hex.clone(),
                endpoint_seq: state.endpoint_seq,
            },
        ));
        self.emit_event(event::Payload::PeerBookUpdated(ipc::PeerBookUpdated {
            peer: Some(seed_proto.clone()),
            reason: "join".to_string(),
        }));

        Ok(ipc::JoinClusterResponse {
            cluster_id_hex,
            seed_peer: Some(seed_proto),
        })
    }

    pub async fn add_peer(
        &self,
        req: ipc::AddPeerRequest,
    ) -> Result<ipc::AddPeerResponse, CoreError> {
        let node_id = NodeId::from_slice(&req.node_id)?;
        if req.endpoints.is_empty() {
            return Err(CoreError::InvalidArgument(
                "at least one endpoint is required".into(),
            ));
        }
        let role = ipc_role_to_wire(req.role).unwrap_or(WireNodeRole::Full);
        let display_name = if req.display_name.trim().is_empty() {
            format!("peer-{}", node_id.fingerprint())
        } else {
            req.display_name.trim().to_string()
        };
        let stored =
            self.store
                .upsert_manual_seed_peer(node_id, &display_name, role, req.endpoints)?;
        self.mesh.trigger_reconnect();

        let peer_proto = peer_to_proto(&stored, None, String::new());
        self.emit_event(event::Payload::PeerBookUpdated(ipc::PeerBookUpdated {
            peer: Some(peer_proto.clone()),
            reason: "manual".to_string(),
        }));

        Ok(ipc::AddPeerResponse {
            peer: Some(peer_proto),
        })
    }

    pub async fn remove_peer(
        &self,
        req: ipc::RemovePeerRequest,
    ) -> Result<ipc::RemovePeerResponse, CoreError> {
        let node_id = NodeId::from_slice(&req.node_id)?;
        let existing = self.store.get_peer(&node_id)?;
        let removed = self.store.remove_peer(&node_id)?;
        self.mesh.disconnect_peer(&node_id).await;
        self.voice.remove_peer(&node_id);
        self.video.remove_peer(&node_id);
        if let Ok(mut map) = self.peer_media_ports.write() {
            map.remove(&node_id);
        }
        let stub = existing.map(|p| peer_to_proto(&p, None, String::new())).unwrap_or_else(|| ipc::PeerInfo {
            node_id: node_id.to_vec(),
            fingerprint: node_id.fingerprint(),
            ..Default::default()
        });
        self.emit_event(event::Payload::PeerBookUpdated(ipc::PeerBookUpdated {
            peer: Some(stub),
            reason: "removed".to_string(),
        }));
        Ok(ipc::RemovePeerResponse { removed })
    }

    pub async fn update_local_endpoints(
        &self,
        req: ipc::UpdateLocalEndpointsRequest,
    ) -> Result<ipc::UpdateLocalEndpointsResponse, CoreError> {
        if req.endpoints.is_empty() {
            return Err(CoreError::InvalidArgument(
                "endpoints list cannot be empty".into(),
            ));
        }
        let (state, card) = self.store.bump_local_endpoints(req.endpoints)?;
        self.mesh.broadcast_endpoint_update(card, 0, None).await;
        self.mesh.trigger_reconnect();

        self.emit_event(event::Payload::ClusterStateChanged(
            ipc::ClusterStateChanged {
                initialized: state.cluster_secret.is_some(),
                cluster_id_hex: state
                    .cluster_secret
                    .as_ref()
                    .map(ClusterSecret::cluster_id_hex)
                    .unwrap_or_default(),
                endpoint_seq: state.endpoint_seq,
            },
        ));

        Ok(ipc::UpdateLocalEndpointsResponse {
            new_endpoint_seq: state.endpoint_seq,
            endpoints: state.advertised_endpoints,
        })
    }

    pub async fn set_display_name(
        &self,
        req: ipc::SetDisplayNameRequest,
    ) -> Result<ipc::SetDisplayNameResponse, CoreError> {
        let (state, card) = self.store.set_local_display_name(&req.display_name)?;
        self.forza.set_local_driver_name(&state.display_name);
        self.mesh.broadcast_endpoint_update(card, 0, None).await;
        self.emit_cluster_state_changed();
        Ok(ipc::SetDisplayNameResponse {
            display_name: state.display_name,
            new_endpoint_seq: state.endpoint_seq,
        })
    }

    /// Sets or clears the local user's custom avatar image (auto center-cropped to 256x256 PNG,
    /// stored in Mini ChunkStore under internal `__avatars__` channel, and broadcast via signed
    /// `PexPeerCard.avatar_file_id` to all peers).
    pub async fn set_avatar(
        &self,
        req: ipc::SetAvatarRequest,
    ) -> Result<ipc::SetAvatarResponse, CoreError> {
        let raw_path = req.local_image_path.trim().to_string();
        if raw_path.is_empty() {
            let (state, card) = self.store.set_local_avatar(&[])?;
            self.mesh.broadcast_endpoint_update(card, 0, None).await;
            self.emit_cluster_state_changed();
            self.emit_self_peer_book_updated("avatar_cleared");
            return Ok(ipc::SetAvatarResponse {
                avatar_file_id: vec![],
                avatar_local_path: String::new(),
                new_endpoint_seq: state.endpoint_seq,
            });
        }

        let src_path = PathBuf::from(&raw_path);
        if !src_path.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "avatar image not found: {raw_path}"
            )));
        }

        let cache_dir = self.image_cache_dir.clone();
        let src_for_prep = src_path.clone();
        let (prepared_path, prepared_mime, prepared_ext) =
            tokio::task::spawn_blocking(move || prepare_avatar_image(&src_for_prep, &cache_dir))
                .await
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))??;

        let chunks = self.chunks.clone();
        let prep_for_put = prepared_path.clone();
        let mime_for_put = prepared_mime.clone();
        let (manifest, hashes) = tokio::task::spawn_blocking(move || {
            chunks.put_file(
                &prep_for_put,
                AVATARS_CHANNEL_ID,
                &mime_for_put,
                None,
                true,
            )
        })
        .await
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))??;

        let mut file_id = [0u8; 32];
        file_id.copy_from_slice(&manifest.file_id);
        let hex = wireloom_crypto::encode_hex(&file_id);
        let final_cached = self.image_cache_dir.join(format!("avatar-{hex}.{prepared_ext}"));
        let _ = std::fs::create_dir_all(&self.image_cache_dir);
        if prepared_path != final_cached {
            if std::fs::rename(&prepared_path, &final_cached).is_err() {
                let _ = std::fs::copy(&prepared_path, &final_cached);
                let _ = std::fs::remove_file(&prepared_path);
            }
        }

        let entry = self.store.append_register_file_manifest(manifest)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
        self.mesh.broadcast_have_chunks(&hashes).await;

        let (state, card) = self.store.set_local_avatar(&file_id)?;
        self.mesh.broadcast_endpoint_update(card, 0, None).await;
        self.emit_cluster_state_changed();
        self.emit_self_peer_book_updated("avatar");

        Ok(ipc::SetAvatarResponse {
            avatar_file_id: file_id.to_vec(),
            avatar_local_path: final_cached.to_string_lossy().into_owned(),
            new_endpoint_seq: state.endpoint_seq,
        })
    }

    fn emit_self_peer_book_updated(&self, reason: &str) {
        if let Ok(local) = self.store.load_local_state() {
            let avatar_path = self.resolve_avatar_local_path(&local.avatar_file_id, None);
            let self_peer = ipc::PeerInfo {
                node_id: local.identity.node_id().to_vec(),
                fingerprint: local.identity.node_id().fingerprint(),
                display_name: local.display_name,
                role: wire_role_to_ipc(local.role) as i32,
                endpoint_seq: local.endpoint_seq,
                endpoints: local.advertised_endpoints,
                active_endpoint: self
                    .mesh
                    .local_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_default(),
                state: ipc::PeerConnectionState::Online as i32,
                rtt_ms: 0,
                link_kind: ipc::AdapterKind::Loopback as i32,
                effective_mtu: self.mesh.local_mtu(),
                capabilities_bits: local.capabilities_bits,
                last_seen_ms: now_unix_ms(),
                is_self: true,
                avatar_file_id: local.avatar_file_id,
                avatar_local_path: avatar_path,
            };
            self.emit_event(event::Payload::PeerBookUpdated(ipc::PeerBookUpdated {
                peer: Some(self_peer),
                reason: reason.to_string(),
            }));
        }
    }

    fn resolve_avatar_local_path(
        &self,
        avatar_file_id: &[u8],
        owner_node_id: Option<NodeId>,
    ) -> String {
        if avatar_file_id.len() != 32 {
            return String::new();
        }
        let mut fid = [0u8; 32];
        fid.copy_from_slice(avatar_file_id);
        let hex = wireloom_crypto::encode_hex(&fid);
        for ext in ["png", "jpg", "webp", "gif"] {
            let cand = self.image_cache_dir.join(format!("avatar-{hex}.{ext}"));
            if cand.is_file()
                && std::fs::metadata(&cand)
                    .map(|m| m.len() > 8)
                    .unwrap_or(false)
            {
                return cand.to_string_lossy().into_owned();
            }
        }
        // Check if chunks are already present locally and materialize once.
        if let Ok(Some(st)) = self.store.get_file_status(&fid) {
            if st.chunks_present_locally >= st.manifest.chunk_count && st.manifest.chunk_count > 0 {
                let ext = image_extension_for(&st.manifest.mime_type, &st.manifest.filename);
                let dest = self.image_cache_dir.join(format!("avatar-{hex}.{ext}"));
                let tmp = self.image_cache_dir.join(format!("avatar-{hex}.tmp.{ext}"));
                if std::fs::create_dir_all(&self.image_cache_dir).is_ok()
                    && self.chunks.export_file(&fid, &tmp).is_ok()
                {
                    if std::fs::rename(&tmp, &dest).is_ok() {
                        return dest.to_string_lossy().into_owned();
                    }
                    let _ = std::fs::remove_file(&tmp);
                }
            } else if let Some(owner) = owner_node_id {
                self.schedule_avatar_fetch(owner, fid);
            }
        }
        String::new()
    }

    fn schedule_avatar_fetch(&self, owner_node_id: NodeId, fid: [u8; 32]) {
        {
            let mut inflight = self
                .image_fetch_inflight
                .lock()
                .expect("image_fetch_inflight mutex");
            if !inflight.insert(fid) {
                return;
            }
        }
        let core_av = self.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = core_av.mesh.fetch_file_chunks(fid, true).await;
                let live = core_av.mesh.live_peer_snapshots().await;
                if let Ok(peer_proto) = core_av.build_peer_proto(&owner_node_id, live.get(&owner_node_id)) {
                    core_av.emit_event(event::Payload::PeerBookUpdated(ipc::PeerBookUpdated {
                        peer: Some(peer_proto),
                        reason: "avatar".to_string(),
                    }));
                }
                core_av
                    .image_fetch_inflight
                    .lock()
                    .expect("image_fetch_inflight mutex")
                    .remove(&fid);
            });
        } else {
            self.image_fetch_inflight
                .lock()
                .expect("image_fetch_inflight mutex")
                .remove(&fid);
        }
    }

    pub fn set_adapter_override(
        &self,
        req: ipc::SetAdapterOverrideRequest,
    ) -> Result<ipc::SetAdapterOverrideResponse, CoreError> {
        if req.adapter_id_or_name.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "adapter_id_or_name is required".into(),
            ));
        }
        let kind_opt = AdapterKind::from_proto_i32(req.kind);
        self.store.set_adapter_override(
            &req.adapter_id_or_name,
            kind_opt.map(|k| k.to_proto() as i32),
        )?;
        {
            let mut settings = self.adapter_settings.write().expect("settings rwlock");
            match kind_opt {
                Some(k) => {
                    settings
                        .adapter_overrides
                        .insert(req.adapter_id_or_name.clone(), k);
                }
                None => {
                    settings.adapter_overrides.remove(&req.adapter_id_or_name);
                }
            }
        }
        let adapters = self.list_adapters(true);
        self.emit_event(event::Payload::AdaptersChanged(ipc::AdaptersChanged {
            adapters: adapters.clone(),
        }));
        Ok(ipc::SetAdapterOverrideResponse { adapters })
    }

    /// Live-rebinds QUIC mesh + UDP media sockets onto a chosen interface (or restores Auto WG->LAN),
    /// persists the preference in SQLite, and broadcasts signed `EndpointUpdateGossip` to peers.
    pub async fn select_bind_adapter(
        &self,
        req: ipc::SelectBindAdapterRequest,
    ) -> Result<ipc::SelectBindAdapterResponse, CoreError> {
        let query = req.adapter_id_or_ip.trim().to_string();
        let settings = self
            .adapter_settings
            .read()
            .expect("settings rwlock")
            .clone();
        let fresh_adapters = enumerate_system_adapters(&settings);
        *self.adapters_cache.write().expect("adapters rwlock") = fresh_adapters.clone();

        let target = if query.is_empty() {
            let auto_settings = AdapterSettings {
                selected_bind_ips: Vec::new(),
                ..settings.clone()
            };
            let targets = resolve_bind_targets(&fresh_adapters, &auto_settings, false);
            let chosen = select_primary_wireguard(&fresh_adapters, &auto_settings)
                .cloned()
                .or_else(|| targets.first().cloned())
                .ok_or_else(|| {
                    CoreError::InvalidArgument(
                        "no usable WireGuard or Physical LAN adapter found".into(),
                    )
                })?;
            self.store
                .set_setting(SETTING_PREFERRED_BIND_ADAPTER, None)?;
            chosen
        } else {
            let matched = find_adapter_by_query(&fresh_adapters, &query).ok_or_else(|| {
                CoreError::InvalidArgument(format!("adapter '{query}' not found"))
            })?;
            if !matched.is_up {
                return Err(CoreError::InvalidArgument(format!(
                    "adapter '{}' ({}) is DOWN",
                    matched.name, matched.ipv4_address
                )));
            }
            if matched.kind == AdapterKind::ProxyTun {
                return Err(CoreError::InvalidArgument(format!(
                    "refusing to bind ProxyTun adapter '{}' ({})",
                    matched.name, matched.ipv4_address
                )));
            }
            self.store
                .set_setting(SETTING_PREFERRED_BIND_ADAPTER, Some(&matched.id))?;
            matched
        };

        let eff_mtu = target.effective_mtu(settings.mtu_override);
        let current_port = self
            .mesh
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(14900);

        let (bound_addr, new_seq) = self
            .mesh
            .rebind_interface_and_announce(
                target.ipv4_address,
                current_port,
                Some(target.interface_index),
                Some(target.name.clone()),
                target.kind,
                eff_mtu,
                Vec::new(),
            )
            .await?;

        // Also rebind unified UDP media transport (P0 Voice / P1 Control / P2 Video)
        let desired_media_port = if bound_addr.port() == 0 {
            0
        } else {
            bound_addr.port().saturating_add(1)
        };
        let media_cfg = MediaTransportConfig {
            bind_ip: target.ipv4_address,
            bind_port: desired_media_port,
            bind_interface_index: Some(target.interface_index),
            bind_interface_name: Some(target.name.clone()),
            local_mtu: eff_mtu,
            set_dont_fragment: true,
            ..Default::default()
        };
        if let Err(err) = self.media_transport.rebind(media_cfg.clone()) {
            if desired_media_port != 0 {
                let _ = self.media_transport.rebind(MediaTransportConfig {
                    bind_port: 0,
                    ..media_cfg
                });
            } else {
                tracing::warn!("media transport rebind failed: {err}");
            }
        }

        {
            let mut s = self.adapter_settings.write().expect("settings rwlock");
            s.selected_bind_ips = if query.is_empty() {
                Vec::new()
            } else {
                vec![target.ipv4_address.to_string()]
            };
        }

        let adapters = self.list_adapters(false);
        self.emit_event(event::Payload::AdaptersChanged(ipc::AdaptersChanged {
            adapters: adapters.clone(),
        }));
        if let Ok(local) = self.store.load_local_state() {
            self.emit_event(event::Payload::ClusterStateChanged(
                ipc::ClusterStateChanged {
                    initialized: local.cluster_secret.is_some(),
                    cluster_id_hex: local
                        .cluster_secret
                        .as_ref()
                        .map(ClusterSecret::cluster_id_hex)
                        .unwrap_or_default(),
                    endpoint_seq: new_seq,
                },
            ));
        }

        Ok(ipc::SelectBindAdapterResponse {
            bound_listen_addr: bound_addr.to_string(),
            effective_mtu: eff_mtu,
            new_endpoint_seq: new_seq,
            adapters,
        })
    }

    // --- M2 Chat & OpLog Methods ---

    pub async fn create_channel(
        &self,
        req: ipc::CreateChannelRequest,
    ) -> Result<ipc::CreateChannelResponse, CoreError> {
        let (entry, ch) =
            self.store
                .append_create_channel(&req.channel_id, &req.name, &req.topic)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
        self.emit_cluster_state_changed();
        Ok(ipc::CreateChannelResponse {
            channel: Some(channel_to_proto(&ch)),
        })
    }

    pub fn list_channels(&self) -> Result<ipc::ListChannelsResponse, CoreError> {
        let channels = self
            .store
            .list_channels()?
            .iter()
            .map(channel_to_proto)
            .collect();
        Ok(ipc::ListChannelsResponse { channels })
    }

    pub async fn rename_channel(
        &self,
        req: ipc::RenameChannelRequest,
    ) -> Result<ipc::RenameChannelResponse, CoreError> {
        let (entry, ch) = self
            .store
            .append_rename_channel(&req.channel_id, &req.name)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
        self.emit_cluster_state_changed();
        Ok(ipc::RenameChannelResponse {
            channel: Some(channel_to_proto(&ch)),
        })
    }

    pub async fn delete_channel(
        &self,
        req: ipc::DeleteChannelRequest,
    ) -> Result<ipc::DeleteChannelResponse, CoreError> {
        let (entry, affected) = self
            .store
            .append_delete_channel(&req.channel_id, req.move_messages_to_general)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
        self.emit_cluster_state_changed();
        Ok(ipc::DeleteChannelResponse {
            deleted: true,
            affected_messages: affected,
        })
    }

    fn local_node_id(&self) -> Option<NodeId> {
        self.store.load_local_state().ok().map(|s| s.identity.node_id())
    }

    /// Resolves two-tier cached image metadata & paths for all attachments of a message.
    ///
    /// - When `allow_blocking_transcode` is false (e.g. `list_messages`), returns LRU/disk-cached
    ///   thumbnails immediately and schedules uncached images onto the bounded background worker
    ///   pool (`max_concurrent_decodes = 2`) so UI listing never blocks.
    /// - Header precheck rejects >16384px / >100MP images before decoding pixels (`image_too_large = true`).
    fn resolve_message_attachment_paths(
        &self,
        msg: &StoredMessage,
        allow_blocking_transcode: bool,
    ) -> Vec<ResolvedAttachmentAssets> {
        msg.attachments
            .iter()
            .map(|att| {
                self.ensure_cached_image_assets_for_att(
                    msg.event_id,
                    att,
                    allow_blocking_transcode,
                )
            })
            .collect()
    }

    fn ensure_cached_image_assets_for_att(
        &self,
        mid: [u8; 32],
        att: &StoredAttachment,
        allow_blocking_transcode: bool,
    ) -> ResolvedAttachmentAssets {
        if !att.ready || !is_image_attachment(&att.mime, &att.filename) {
            return ResolvedAttachmentAssets::default();
        }
        let ext = image_extension_for(&att.mime, &att.filename);
        let hex = wireloom_crypto::encode_hex(&att.file_id);
        let raw_dest = self.image_cache_dir.join(format!("{hex}.{ext}"));
        let raw_str = if raw_dest.is_file() {
            raw_dest.to_string_lossy().into_owned()
        } else {
            String::new()
        };

        // 1. Fast path: bounded 192 MiB in-memory LRU hit (zero disk I/O).
        if let Some(cached) = self.media_lru.get(&att.file_id) {
            let thumb_valid = cached.too_large
                || (!cached.thumb_path.is_empty() && Path::new(&cached.thumb_path).is_file());
            if thumb_valid {
                return ResolvedAttachmentAssets {
                    local_path: raw_str,
                    thumb_path: cached.thumb_path,
                    preview_path: cached.preview_path,
                    width: cached.width,
                    height: cached.height,
                    too_large: cached.too_large,
                };
            }
        }

        // 2. Ensure raw original file is exported from Mini ChunkStore (off UI thread).
        if !raw_dest.is_file() {
            if !allow_blocking_transcode {
                self.schedule_attachment_preview_prepare(mid, att.clone());
                return ResolvedAttachmentAssets::default();
            }
            if std::fs::create_dir_all(&self.image_cache_dir).is_err()
                || self.chunks.export_file(&att.file_id, &raw_dest).is_err()
            {
                return ResolvedAttachmentAssets::default();
            }
        }
        let raw_str = raw_dest.to_string_lossy().into_owned();

        // 3. Fast header-only dimension precheck (ZERO full-pixel allocation!).
        let hdr = wireloom_media::probe_image_header(&raw_dest);
        if let Some(h) = hdr
            && h.too_large
        {
            let assets = wireloom_media::PreparedImageAssets {
                width: h.width,
                height: h.height,
                too_large: true,
                thumb_path: String::new(),
                preview_path: String::new(),
            };
            self.media_lru.insert(att.file_id, assets, 4096);
            return ResolvedAttachmentAssets {
                local_path: raw_str,
                thumb_path: String::new(),
                preview_path: String::new(),
                width: h.width,
                height: h.height,
                too_large: true,
            };
        }

        // 4. Check if disk Level 1 thumbnail is already present on disk (non-blocking).
        let thumb_jpg = self.image_cache_dir.join(format!("{hex}.thumb.jpg"));
        let thumb_png = self.image_cache_dir.join(format!("{hex}.thumb.png"));
        let prev_jpg = self.image_cache_dir.join(format!("{hex}.preview.jpg"));
        let prev_png = self.image_cache_dir.join(format!("{hex}.preview.png"));
        let detected = detect_attachment_mime(&raw_dest);
        let native_fmt = matches!(
            detected,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/bmp"
        );
        let existing_thumb = if thumb_png.is_file() {
            Some(thumb_png.to_string_lossy().into_owned())
        } else if thumb_jpg.is_file() {
            Some(thumb_jpg.to_string_lossy().into_owned())
        } else {
            None
        };
        let existing_prev = if prev_png.is_file() {
            Some(prev_png.to_string_lossy().into_owned())
        } else if prev_jpg.is_file() {
            Some(prev_jpg.to_string_lossy().into_owned())
        } else if native_fmt
            && hdr.is_some_and(|h| {
                h.width <= wireloom_media::LIGHTBOX_PREVIEW_MAX_SIDE
                    && h.height <= wireloom_media::LIGHTBOX_PREVIEW_MAX_SIDE
            })
        {
            Some(raw_str.clone())
        } else {
            None
        };
        if let (Some(tp), Some(pp)) = (existing_thumb, existing_prev) {
            let (w, h) = hdr.map(|x| (x.width, x.height)).unwrap_or((0, 0));
            let assets = wireloom_media::PreparedImageAssets {
                width: w,
                height: h,
                too_large: false,
                thumb_path: tp.clone(),
                preview_path: pp.clone(),
            };
            let est = wireloom_media::estimate_thumb_mem_bytes(&assets);
            self.media_lru.insert(att.file_id, assets, est);
            return ResolvedAttachmentAssets {
                local_path: raw_str,
                thumb_path: tp,
                preview_path: pp,
                width: w,
                height: h,
                too_large: false,
            };
        }

        // 5. Not cached yet: if non-blocking call, return header dimensions for skeleton & schedule worker!
        if !allow_blocking_transcode {
            self.schedule_attachment_preview_prepare(mid, att.clone());
            let (w, h) = hdr.map(|x| (x.width, x.height)).unwrap_or((0, 0));
            return ResolvedAttachmentAssets {
                local_path: raw_str,
                thumb_path: String::new(),
                preview_path: String::new(),
                width: w,
                height: h,
                too_large: false,
            };
        }

        // 6. Blocking bounded-pool worker decode + Level 1 (<=1024px) & Level 2 (<=4096px) generation.
        let prepared = match detected {
            "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/bmp" | "image/jxl" => {
                wireloom_media::prepare_two_tier_image_cache(
                    &raw_dest,
                    &self.image_cache_dir,
                    &hex,
                    native_fmt,
                )
                .ok()
            }
            "image/heic" | "image/heif" | "image/avif" => {
                let decoded_png = self.image_cache_dir.join(format!("{hex}.decoded.tmp.png"));
                let out = if transcode_modern_image_to_png(&raw_dest, &decoded_png, detected) {
                    wireloom_media::prepare_two_tier_image_cache(
                        &decoded_png,
                        &self.image_cache_dir,
                        &hex,
                        false,
                    )
                    .ok()
                } else {
                    None
                };
                let _ = std::fs::remove_file(&decoded_png);
                out
            }
            _ => None,
        };

        if let Some(assets) = prepared {
            let est = wireloom_media::estimate_thumb_mem_bytes(&assets);
            self.media_lru.insert(att.file_id, assets.clone(), est);
            ResolvedAttachmentAssets {
                local_path: raw_str,
                thumb_path: assets.thumb_path,
                preview_path: assets.preview_path,
                width: assets.width,
                height: assets.height,
                too_large: assets.too_large,
            }
        } else {
            // Smooth fallback: keep original local_path so GUIs render a safe File Card.
            let (w, h) = hdr.map(|x| (x.width, x.height)).unwrap_or((0, 0));
            ResolvedAttachmentAssets {
                local_path: raw_str,
                thumb_path: String::new(),
                preview_path: String::new(),
                width: w,
                height: h,
                too_large: false,
            }
        }
    }

    fn schedule_attachment_preview_prepare(&self, mid: [u8; 32], att: StoredAttachment) {
        let fid = att.file_id;
        {
            let mut inflight = self
                .image_fetch_inflight
                .lock()
                .expect("image_fetch_inflight mutex");
            if !inflight.insert(fid) {
                return;
            }
        }
        let core_img = self.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _permit = core_img.image_fetch_sem.acquire().await.ok();
                let core_cache = core_img.clone();
                let resolved = tokio::task::spawn_blocking(move || {
                    core_cache.ensure_cached_image_assets_for_att(mid, &att, true)
                })
                .await
                .unwrap_or_default();
                if (!resolved.thumb_path.is_empty() || resolved.too_large)
                    && let Ok(Some(updated)) = core_img.store.get_message(&mid)
                {
                    let core_cache2 = core_img.clone();
                    let updated_clone = updated.clone();
                    let assets = tokio::task::spawn_blocking(move || {
                        core_cache2.resolve_message_attachment_paths(&updated_clone, false)
                    })
                    .await
                    .unwrap_or_default();
                    let lid = core_img.local_node_id();
                    core_img.emit_event(event::Payload::ChatMessageReceived(
                        ipc::ChatMessageReceived {
                            message: Some(message_to_proto(&updated, true, lid, &assets)),
                        },
                    ));
                }
                core_img
                    .image_fetch_inflight
                    .lock()
                    .expect("image_fetch_inflight mutex")
                    .remove(&fid);
            });
        } else {
            self.image_fetch_inflight
                .lock()
                .expect("image_fetch_inflight mutex")
                .remove(&fid);
        }
    }

    pub async fn send_message(
        &self,
        req: ipc::SendMessageRequest,
    ) -> Result<ipc::SendMessageResponse, CoreError> {
        let reply_to = parse_opt_32(&req.reply_to_event_id)?;
        let mut att_ids: Vec<[u8; 32]> = Vec::new();
        if let Some(id) = parse_opt_32(&req.attachment_file_id)? {
            att_ids.push(id);
        }
        for raw_id in &req.attachment_file_ids {
            if let Some(id) = parse_opt_32(raw_id)?
                && !att_ids.contains(&id)
            {
                att_ids.push(id);
            }
        }

        // Collect all local paths from multi-attachment field + legacy single field.
        let mut local_paths: Vec<String> = Vec::new();
        for p in &req.local_attachment_paths {
            let trimmed = p.trim();
            if !trimmed.is_empty() {
                local_paths.push(trimmed.to_string());
            }
        }
        let legacy_path = req.local_image_path.trim();
        if !legacy_path.is_empty() && !local_paths.iter().any(|p| p == legacy_path) {
            local_paths.push(legacy_path.to_string());
        }

        if att_ids.len() + local_paths.len() > wireloom_store::oplog::MAX_ATTACHMENTS_PER_MESSAGE {
            return Err(CoreError::InvalidArgument(format!(
                "too many attachments (max {})",
                wireloom_store::oplog::MAX_ATTACHMENTS_PER_MESSAGE
            )));
        }

        // Unified Telegram-style attachment flow: accepts ANY files (images including JXL/HEIC or generic files).
        // Core detects real MIME via magic header + extension, chunks untouched originals via Mini ChunkStore,
        // and generates auto-previews for decodable images.
        for att_path_str in local_paths {
            let p = PathBuf::from(&att_path_str);
            if !p.is_file() {
                return Err(CoreError::InvalidArgument(format!(
                    "attachment file not found: {att_path_str}"
                )));
            }
            let mime = detect_attachment_mime(&p).to_string();
            let put_resp = self
                .put_file(ipc::PutFileRequest {
                    local_path: att_path_str,
                    channel_id: req.channel_id.clone(),
                    mime_type: mime,
                })
                .await?;
            if let Some(mf) = put_resp.manifest
                && let Some(id) = parse_opt_32(&mf.file_id)?
            {
                att_ids.push(id);
            }
        }

        if req.body_text.trim().is_empty() && att_ids.is_empty() {
            return Err(CoreError::InvalidArgument(
                "message body_text or attachment is required".into(),
            ));
        }

        let (entry, msg) = self.store.append_send_message_multi(
            &req.channel_id,
            &req.body_text,
            &att_ids,
            reply_to,
        )?;
        let synced = !self.mesh.live_peer_snapshots().await.is_empty();
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;

        let core_cache = self.clone();
        let msg_for_cache = msg.clone();
        let att_paths = tokio::task::spawn_blocking(move || {
            core_cache.resolve_message_attachment_paths(&msg_for_cache, true)
        })
        .await
        .unwrap_or_default();
        let proto = message_to_proto(&msg, synced, self.local_node_id(), &att_paths);
        self.emit_event(event::Payload::ChatMessageReceived(
            ipc::ChatMessageReceived {
                message: Some(proto.clone()),
            },
        ));
        Ok(ipc::SendMessageResponse {
            message: Some(proto),
        })
    }

    pub async fn edit_message(
        &self,
        req: ipc::EditMessageRequest,
    ) -> Result<ipc::EditMessageResponse, CoreError> {
        let target = parse_req_32(&req.target_event_id, "target_event_id")?;
        let (entry, msg_opt) = self.store.append_edit_message(target, &req.new_body_text)?;
        let synced = !self.mesh.live_peer_snapshots().await.is_empty();
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;

        let local_id = self.local_node_id();
        let proto = msg_opt.map(|m| {
            let att_paths = self.resolve_message_attachment_paths(&m, false);
            message_to_proto(&m, synced, local_id, &att_paths)
        });
        if let Some(p) = &proto {
            self.emit_event(event::Payload::ChatMessageReceived(
                ipc::ChatMessageReceived {
                    message: Some(p.clone()),
                },
            ));
        }
        Ok(ipc::EditMessageResponse { message: proto })
    }

    pub async fn delete_message(
        &self,
        req: ipc::DeleteMessageRequest,
    ) -> Result<ipc::DeleteMessageResponse, CoreError> {
        let target = parse_req_32(&req.target_event_id, "target_event_id")?;
        let entry = self.store.append_delete_message(target)?;
        let synced = !self.mesh.live_peer_snapshots().await.is_empty();
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;

        let local_id = self.local_node_id();
        if let Ok(Some(msg)) = self.store.get_message(&target) {
            self.emit_event(event::Payload::ChatMessageReceived(
                ipc::ChatMessageReceived {
                    message: Some(message_to_proto(&msg, synced, local_id, &[])),
                },
            ));
        }
        Ok(ipc::DeleteMessageResponse { deleted: true })
    }

    pub fn list_messages(
        &self,
        req: ipc::ListMessagesRequest,
    ) -> Result<ipc::ListMessagesResponse, CoreError> {
        let local_id = self.local_node_id();
        let before = if req.before_hlc_physical_ms > 0 {
            let beid = parse_opt_32(&req.before_event_id)?;
            Some((req.before_hlc_physical_ms, req.before_hlc_logical, beid))
        } else {
            None
        };
        let (rows, has_more, total_count) = self.store.list_messages_page(
            &req.channel_id,
            req.limit,
            &req.search_query,
            before,
        )?;
        let msgs = rows
            .iter()
            .map(|m| {
                let att_paths = self.resolve_message_attachment_paths(m, false);
                for att in &m.attachments {
                    if !att.ready
                        && is_image_attachment(&att.mime, &att.filename)
                        && att.bytes <= AUTO_FETCH_IMAGE_MAX_BYTES
                    {
                        self.schedule_image_autofetch(m.event_id, att.file_id);
                    }
                }
                message_to_proto(m, true, local_id, &att_paths)
            })
            .collect();
        Ok(ipc::ListMessagesResponse {
            messages: msgs,
            has_more,
            total_count,
        })
    }

    // --- M2 Mini ChunkStore Methods ---

    pub async fn put_file(
        &self,
        req: ipc::PutFileRequest,
    ) -> Result<ipc::PutFileResponse, CoreError> {
        let path = PathBuf::from(req.local_path.trim());
        if req.local_path.trim().is_empty() {
            return Err(CoreError::InvalidArgument("local_path is required".into()));
        }
        let local_role = self.store.load_local_state()?.role;
        let pinned = local_role == WireNodeRole::Full;
        let chunks = self.chunks.clone();
        let ch = req.channel_id.clone();
        let mime = req.mime_type.clone();

        let (manifest, hashes) =
            tokio::task::spawn_blocking(move || chunks.put_file(&path, &ch, &mime, None, pinned))
                .await
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))??;

        let mut file_id = [0u8; 32];
        file_id.copy_from_slice(&manifest.file_id);

        let entry = self.store.append_register_file_manifest(manifest)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
        self.mesh.broadcast_have_chunks(&hashes).await;

        let status = self
            .store
            .get_file_status(&file_id)?
            .ok_or_else(|| CoreError::InvalidArgument("manifest missing after insert".into()))?;
        Ok(ipc::PutFileResponse {
            manifest: Some(file_status_to_proto(&status)),
        })
    }

    pub fn get_file_status(
        &self,
        req: ipc::GetFileStatusRequest,
    ) -> Result<ipc::GetFileStatusResponse, CoreError> {
        let fid = parse_req_32(&req.file_id, "file_id")?;
        let status = self.store.get_file_status(&fid)?.ok_or_else(|| {
            CoreError::Chunk(ChunkError::ManifestNotFound(wireloom_crypto::encode_hex(
                &fid,
            )))
        })?;
        Ok(ipc::GetFileStatusResponse {
            manifest: Some(file_status_to_proto(&status)),
        })
    }

    pub fn list_files(
        &self,
        req: ipc::ListFilesRequest,
    ) -> Result<ipc::ListFilesResponse, CoreError> {
        let ids = self.store.list_file_ids(&req.channel_id)?;
        let mut files = Vec::with_capacity(ids.len());
        for fid in ids {
            if let Some(st) = self.store.get_file_status(&fid)? {
                // Keep internal avatar blobs out of the user's shared Files workspace.
                if req.channel_id.is_empty() && st.manifest.channel_id == AVATARS_CHANNEL_ID {
                    continue;
                }
                files.push(file_status_to_proto(&st));
            }
        }
        Ok(ipc::ListFilesResponse { files })
    }

    pub async fn fetch_file(
        &self,
        req: ipc::FetchFileRequest,
    ) -> Result<ipc::FetchFileResponse, CoreError> {
        let fid = parse_req_32(&req.file_id, "file_id")?;
        let local_role = self.store.load_local_state()?.role;
        let pinned = req.pin || local_role == WireNodeRole::Full;

        let summary = self.mesh.fetch_file_chunks(fid, pinned).await?;

        let exported_path = if !req.export_path.trim().is_empty() {
            let dest = PathBuf::from(req.export_path.trim());
            let chunks = self.chunks.clone();
            let dest_c = dest.clone();
            tokio::task::spawn_blocking(move || chunks.export_file(&fid, Path::new(&dest_c)))
                .await
                .map_err(|e| CoreError::InvalidArgument(e.to_string()))??;
            dest.to_string_lossy().into_owned()
        } else {
            String::new()
        };

        if local_role == WireNodeRole::Light {
            let chunks = self.chunks.clone();
            let budget = self.light_node_cache_bytes;
            let _ = tokio::task::spawn_blocking(move || chunks.enforce_cache_budget(budget)).await;
        }

        let status = self.store.get_file_status(&fid)?.ok_or_else(|| {
            CoreError::Chunk(ChunkError::ManifestNotFound(wireloom_crypto::encode_hex(
                &fid,
            )))
        })?;

        Ok(ipc::FetchFileResponse {
            manifest: Some(file_status_to_proto(&status)),
            exported_path,
            chunks_fetched: summary.chunks_fetched,
            sources_used: summary.sources_used.len() as u32,
        })
    }

    pub async fn delete_file(
        &self,
        req: ipc::DeleteFileRequest,
    ) -> Result<ipc::DeleteFileResponse, CoreError> {
        let fid = parse_req_32(&req.file_id, "file_id")?;
        let existed = self.store.get_file_manifest(&fid)?.is_some();
        let entry = self.store.append_delete_file(fid)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
        let orphaned = self.store.prune_unreferenced_local_chunks()?;
        let chunks = self.chunks.clone();
        let chunks_removed = tokio::task::spawn_blocking(move || chunks.remove_chunk_files(&orphaned))
            .await
            .unwrap_or(0);
        self.remove_cached_image_for_file(&fid);
        self.emit_cluster_state_changed();
        Ok(ipc::DeleteFileResponse {
            deleted: existed,
            chunks_removed,
        })
    }

    fn remove_cached_image_for_file(&self, fid: &[u8; 32]) {
        let cache_dir = &self.image_cache_dir;
        let prefix = wireloom_crypto::encode_hex(fid);
        if let Ok(entries) = std::fs::read_dir(&cache_dir) {
            for e in entries.flatten() {
                if let Some(name) = e.file_name().to_str()
                    && name.starts_with(&prefix)
                {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    // --- M4 Low-Latency Voice Methods ---

    pub async fn voice_action(
        &self,
        req: ipc::VoiceActionRequest,
    ) -> Result<ipc::VoiceActionResponse, CoreError> {
        let action = req.action.trim().to_ascii_lowercase();
        let room = if req.room_id.trim().is_empty() {
            "general".to_string()
        } else {
            req.room_id.trim().to_string()
        };

        let status = match action.as_str() {
            "join" => {
                let st = self.voice.join(&room);
                let ctrl = self.build_voice_control("voice_join", &st.room_id);
                self.mesh.broadcast_media_control(ctrl).await;
                st
            }
            "leave" => {
                let prev_room = self.voice.status().room_id;
                let st = self.voice.leave();
                let ctrl = self.build_voice_control("voice_leave", &prev_room);
                self.mesh.broadcast_media_control(ctrl).await;
                st
            }
            "toggle_join" => {
                let cur = self.voice.status();
                if cur.active {
                    let st = self.voice.leave();
                    let ctrl = self.build_voice_control("voice_leave", &cur.room_id);
                    self.mesh.broadcast_media_control(ctrl).await;
                    st
                } else {
                    let st = self.voice.join(&room);
                    let ctrl = self.build_voice_control("voice_join", &st.room_id);
                    self.mesh.broadcast_media_control(ctrl).await;
                    st
                }
            }
            "mute" => self.voice.set_muted(true),
            "unmute" => self.voice.set_muted(false),
            "toggle_mute" => self.voice.toggle_mute(),
            "deafen" => self.voice.set_deafened(true),
            "undeafen" => self.voice.set_deafened(false),
            "toggle_deafen" => {
                let cur = self.voice.status().deafened;
                self.voice.set_deafened(!cur)
            }
            "set_ptt_mode" => self.voice.set_ptt_mode(req.flag),
            "set_ptt_pressed" => self.voice.set_ptt_pressed(req.flag),
            "set_master_volume" => self.voice.set_master_volume(req.volume),
            "set_vad_threshold" => self.voice.set_vad_threshold_db(req.vad_threshold_db),
            "set_quality" => {
                let preset = VoiceQualityPreset::from_str_lossy(&req.quality_preset);
                self.voice.set_quality_preset(preset)
            }
            "set_peer_mix" => {
                if let Ok(nid) = NodeId::from_slice(&req.target_node_id) {
                    self.voice.set_peer_mix(&nid, req.volume, req.flag);
                }
                self.voice.status()
            }
            "status" => self.voice.status(),
            other => {
                return Err(CoreError::InvalidArgument(format!(
                    "unsupported voice action '{other}'"
                )));
            }
        };

        Ok(ipc::VoiceActionResponse {
            active: status.active,
            muted: status.muted,
            deafened: status.deafened,
            ptt_mode: status.ptt_mode,
            master_volume: status.master_volume,
            vad_threshold_db: status.vad_threshold_db,
            quality_preset: status.quality_preset.as_str().to_string(),
        })
    }

    // --- Forza Telemetry & Route Diagnostics ---

    pub async fn forza_action(
        &self,
        req: ipc::ForzaActionRequest,
    ) -> Result<ipc::ForzaActionResponse, CoreError> {
        let action = req.action.trim().to_ascii_lowercase();
        let st = match action.as_str() {
            "get_state" | "status" => self.forza.edge_state(),
            "start_udp" => self.forza.set_udp_enabled(true),
            "stop_udp" => self.forza.set_udp_enabled(false),
            "start_demo" => self.forza.set_demo(true, false, req.demo_hz),
            "start_demo_dual" => self.forza.set_demo(true, true, req.demo_hz),
            "stop_demo" => self.forza.set_demo(false, false, req.demo_hz),
            "set_options" => {
                let profile = (!req.game_profile.trim().is_empty())
                    .then(|| GameProfile::from_str_lossy(&req.game_profile));
                self.forza
                    .set_options(profile, req.use_imperial, req.recording, req.auto_reset)
            }
            "select_drivers" => {
                let p = (!req.primary_driver_id.trim().is_empty())
                    .then(|| req.primary_driver_id.trim().to_string());
                let s = (!req.secondary_driver_id.trim().is_empty())
                    .then(|| req.secondary_driver_id.trim().to_string());
                self.forza.select_drivers(p, s);
                self.forza.edge_state()
            }
            "reset_stats" => {
                self.forza.reset_stats();
                self.forza.edge_state()
            }
            "set_car_name" => {
                self.forza.set_custom_car_name(req.car_ordinal, &req.custom_name);
                self.forza.edge_state()
            }
            "set_driver_alias" => {
                self.forza
                    .set_driver_alias(&req.primary_driver_id, &req.custom_name);
                self.forza.edge_state()
            }
            "set_udp_ports" => {
                let ports: Vec<u16> = req
                    .udp_ports
                    .iter()
                    .filter_map(|&p| u16::try_from(p).ok())
                    .filter(|&p| p >= 1024)
                    .collect();
                let st = self.forza.set_udp_ports(ports);
                let joined = st
                    .udp_ports
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                let _ = self.store.set_setting(SETTING_FORZA_UDP_PORTS, Some(&joined));
                st
            }
            "send_report" => {
                let channel_id = if req.channel_id.trim().is_empty() {
                    "general".to_string()
                } else {
                    req.channel_id.trim().to_string()
                };
                if let Ok(reader) = ForzaShmReader::open(self.forza.shm_path()) {
                    let hdr = reader.read_header();
                    let mut slot_a = ForzaDriverSlot::default();
                    if reader.read_driver_into(hdr.primary_driver_idx as usize, &mut slot_a) {
                        let mut slot_b = ForzaDriverSlot::default();
                        let b_opt = (hdr.secondary_driver_idx != u32::MAX
                            && reader.read_driver_into(hdr.secondary_driver_idx as usize, &mut slot_b))
                        .then_some(&slot_b);
                        let md = format_battle_report_markdown(&slot_a, b_opt, hdr.use_imperial);
                        let _ = self
                            .send_message(ipc::SendMessageRequest {
                                channel_id,
                                body_text: md,
                                ..Default::default()
                            })
                            .await;
                    }
                }
                self.forza.edge_state()
            }
            other => {
                return Err(CoreError::InvalidArgument(format!(
                    "unsupported forza action '{other}'"
                )));
            }
        };

        Ok(ipc::ForzaActionResponse {
            active: st.active,
            udp_listening: st.udp_listening,
            demo_active: st.demo_active,
            demo_dual: st.demo_dual,
            demo_hz: st.demo_hz,
            use_imperial: st.use_imperial,
            recording: st.recording,
            game_profile: st.game_profile.as_str().to_string(),
            shm_path: st.shm_path.to_string_lossy().to_string(),
            udp_ports: st.udp_ports.into_iter().map(|p| p as u32).collect(),
            driver_count: st.driver_count,
            udp_packets_total: st.udp_packets_total,
            last_source: st.last_source,
            auto_reset: st.auto_reset,
        })
    }

    pub async fn diagnose_routes(
        &self,
        req: ipc::DiagnoseRoutesRequest,
    ) -> Result<ipc::DiagnoseRoutesResponse, CoreError> {
        let adapters = self.adapters_cache.read().expect("adapters rwlock").clone();
        let peers = self.mesh.live_peer_snapshots().await;
        let stored_peers = self.store.list_peers().unwrap_or_default();
        let mut peer_eps: Vec<(String, Ipv4Addr)> = Vec::new();
        for (nid, snap) in &peers {
            let label = stored_peers
                .iter()
                .find(|sp| &sp.node_id == nid)
                .map(|sp| sp.display_name.clone())
                .unwrap_or_else(|| nid.to_string());
            if let Ok(ep) = snap.active_endpoint.parse::<SocketAddr>()
                && let std::net::IpAddr::V4(ip) = ep.ip()
            {
                peer_eps.push((label, ip));
            }
        }
        for raw in &req.extra_endpoints {
            let host = raw.split(':').next().unwrap_or(raw).trim();
            if let Ok(ip) = host.parse::<Ipv4Addr>() {
                peer_eps.push((raw.clone(), ip));
            }
        }

        let mut results = Vec::new();
        let mut has_hijack = false;
        for (label, ip) in &peer_eps {
            let purpose = if ip.octets()[0] == 10 && ip.octets()[1] == 240 {
                RoutePurpose::WgOverlaySubnet
            } else {
                RoutePurpose::WgUnderlayEndpoint
            };
            let diag = evaluate_target_route(label.clone(), *ip, purpose, &adapters);
            if diag.status == RouteDiagnosisStatus::HijackedByProxyTun {
                has_hijack = true;
            }
            let status_str = match diag.status {
                RouteDiagnosisStatus::Healthy => "healthy",
                RouteDiagnosisStatus::HijackedByProxyTun => "hijacked",
                RouteDiagnosisStatus::WrongInterface => "wrong_interface",
                RouteDiagnosisStatus::Unreachable => "unreachable",
                RouteDiagnosisStatus::Unknown => "unknown",
            };
            let purpose_str = match diag.purpose {
                RoutePurpose::WgUnderlayEndpoint => "underlay",
                RoutePurpose::WgOverlaySubnet => "overlay",
            };
            let actual_kind_proto = match diag.actual_kind {
                AdapterKind::ProxyTun => ipc::AdapterKind::ProxyTun,
                AdapterKind::WireGuardTun => ipc::AdapterKind::WireguardTun,
                AdapterKind::PhysicalLan => ipc::AdapterKind::PhysicalLan,
                AdapterKind::VirtualBridge => ipc::AdapterKind::VirtualBridge,
                AdapterKind::Loopback => ipc::AdapterKind::Loopback,
                AdapterKind::Other => ipc::AdapterKind::Other,
            };
            results.push(ipc::RouteDiagnosisEntry {
                target_label: diag.target_label,
                target_ip: diag.target_ip,
                purpose: purpose_str.to_string(),
                actual_interface_name: diag.actual_interface_name,
                actual_kind: actual_kind_proto as i32,
                next_hop: diag.next_hop,
                status: status_str.to_string(),
                message: diag.message,
            });
        }

        let wg_cidrs = vec!["10.240.0.0/24".to_string()];
        let plan = build_route_bypass_plan(&adapters, &wg_cidrs, &peer_eps);
        Ok(ipc::DiagnoseRoutesResponse {
            results,
            warnings: plan.warnings,
            sing_box_exclude_json: plan.sing_box_exclude_json,
            has_hijack,
        })
    }

    // --- M5 50Mbps / 60~120fps Screen Share Methods ---

    pub async fn screen_share_action(
        &self,
        req: ipc::ScreenShareActionRequest,
    ) -> Result<ipc::ScreenShareActionResponse, CoreError> {
        let action = req.action.trim().to_ascii_lowercase();
        let target_peer: Option<NodeId> = if req.target_node_id.is_empty() {
            None
        } else {
            Some(NodeId::from_slice(&req.target_node_id)?)
        };

        let status = match action.as_str() {
            "start_share" | "start_share_portal" | "start_share_test" => {
                let source_mode = match action.as_str() {
                    "start_share_portal" => VideoSourceMode::NativePortal,
                    "start_share_test" => VideoSourceMode::TestPattern,
                    _ => VideoSourceMode::Auto,
                };
                let st = self
                    .video
                    .start_share(ShareParams {
                        target_bitrate_mbps: req.target_bitrate_mbps,
                        target_fps: req.target_fps,
                        mtu_override: req.mtu_override,
                        source_mode,
                        ..Default::default()
                    })
                    .await?;
                let offer = self.build_video_control("offer");
                if let Some(pid) = target_peer {
                    let _ = self.mesh.send_media_control(pid, offer).await;
                } else {
                    self.mesh.broadcast_media_control(offer).await;
                }
                st
            }
            "stop_share" => {
                let st = self.video.stop_share();
                let stop = self.build_video_control("stop");
                self.mesh.broadcast_media_control(stop).await;
                st
            }
            "toggle_share" => {
                if self.video.status().sharing {
                    let st = self.video.stop_share();
                    let stop = self.build_video_control("stop");
                    self.mesh.broadcast_media_control(stop).await;
                    st
                } else {
                    let st = self
                        .video
                        .start_share(ShareParams {
                            target_bitrate_mbps: req.target_bitrate_mbps,
                            target_fps: req.target_fps,
                            mtu_override: req.mtu_override,
                            source_mode: VideoSourceMode::Auto,
                            ..Default::default()
                        })
                        .await?;
                    let offer = self.build_video_control("offer");
                    if let Some(pid) = target_peer {
                        let _ = self.mesh.send_media_control(pid, offer).await;
                    } else {
                        self.mesh.broadcast_media_control(offer).await;
                    }
                    st
                }
            }
            "watch" => {
                let local = self.store.load_local_state()?;
                let local_id = local.identity.node_id();
                let local_udp = self.media_transport.local_addr();
                let online = self.mesh.online_peer_addrs().await;

                if target_peer.is_none() && online.is_empty() && self.video.status().sharing {
                    // Self-loopback preview when sharing locally with no remote peers connected.
                    self.video.upsert_viewer_peer(local_id, local_udp);
                    self.video.start_watch(Some((local_id, local_udp)))
                } else {
                    let st = self.video.start_watch(None);
                    let ans = self.build_video_control("answer");
                    if let Some(pid) = target_peer {
                        let _ = self.mesh.send_media_control(pid, ans).await;
                    } else if let Some((sharer_id, _)) = self.video.active_sharer_peer()
                        && sharer_id != local_id
                    {
                        let _ = self.mesh.send_media_control(sharer_id, ans).await;
                    } else {
                        self.mesh.broadcast_media_control(ans).await;
                    }
                    st
                }
            }
            "stop_watch" => {
                let was_watching = self.video.status().watching;
                if let Ok(local) = self.store.load_local_state() {
                    self.video.remove_viewer_peer(&local.identity.node_id());
                }
                let st = self.video.stop_watch();
                let ctrl = self.build_video_control("stop_watch");
                self.mesh.broadcast_media_control(ctrl).await;
                if was_watching {
                    self.emit_media_telemetry_snapshot();
                }
                st
            }
            "toggle_watch" => {
                if self.video.status().watching {
                    if let Ok(local) = self.store.load_local_state() {
                        self.video.remove_viewer_peer(&local.identity.node_id());
                    }
                    let st = self.video.stop_watch();
                    let ctrl = self.build_video_control("stop_watch");
                    self.mesh.broadcast_media_control(ctrl).await;
                    self.emit_media_telemetry_snapshot();
                    st
                } else {
                    let local = self.store.load_local_state()?;
                    let local_id = local.identity.node_id();
                    let local_udp = self.media_transport.local_addr();
                    let online = self.mesh.online_peer_addrs().await;
                    if target_peer.is_none() && online.is_empty() && self.video.status().sharing {
                        self.video.upsert_viewer_peer(local_id, local_udp);
                        self.video.start_watch(Some((local_id, local_udp)))
                    } else {
                        let st = self.video.start_watch(None);
                        let ans = self.build_video_control("answer");
                        if let Some(pid) = target_peer {
                            let _ = self.mesh.send_media_control(pid, ans).await;
                        } else if let Some((sharer_id, _)) = self.video.active_sharer_peer()
                            && sharer_id != local_id
                        {
                            let _ = self.mesh.send_media_control(sharer_id, ans).await;
                        } else {
                            self.mesh.broadcast_media_control(ans).await;
                        }
                        st
                    }
                }
            }
            "pli" => {
                self.video.force_keyframe();
                self.video.request_keyframe_from_sharer();
                let ctrl = self.build_video_control("pli");
                if let Some(pid) = target_peer {
                    let _ = self.mesh.send_media_control(pid, ctrl).await;
                } else {
                    self.mesh.broadcast_media_control(ctrl).await;
                }
                self.video.status()
            }
            "status" => self.video.status(),
            other => {
                return Err(CoreError::InvalidArgument(format!(
                    "unsupported screen share action '{other}' (expected start_share|start_share_portal|start_share_test|stop_share|toggle_share|watch|stop_watch|toggle_watch|pli|status)"
                )));
            }
        };

        let codec_info = if status.sharing && !status.source_label.is_empty() {
            let viewers = self.video.active_viewer_ids();
            let dest_desc = if let Some(pid) = target_peer {
                format!("to {}", self.peer_display_name(&pid))
            } else if !viewers.is_empty() {
                let names: Vec<String> = viewers
                    .iter()
                    .map(|id| self.peer_display_name(id))
                    .collect();
                format!("-> {}", names.join(", "))
            } else {
                "waiting for Watch".to_string()
            };
            format!("{} [{} | {}]", status.codec.as_str(), status.source_label, dest_desc)
        } else if status.watching {
            let src_desc = if let Some(pid) = target_peer {
                format!("from {}", self.peer_display_name(&pid))
            } else if let Some((sharer_id, _)) = self.video.active_sharer_peer() {
                format!("from {}", self.peer_display_name(&sharer_id))
            } else {
                "waiting for sharer".to_string()
            };
            format!("{} [{}]", status.codec.as_str(), src_desc)
        } else {
            status.codec.as_str().to_string()
        };

        Ok(ipc::ScreenShareActionResponse {
            active: status.sharing || status.watching,
            negotiated_mtu: status.negotiated_mtu,
            sharing: status.sharing,
            watching: status.watching,
            frame_shm_path: status.frame_shm_path.to_string_lossy().into_owned(),
            codec: codec_info,
            zero_copy_active: status.zero_copy_active,
        })
    }

    /// Invoked automatically by `wireloomd` IPC server when the last `wireloom-viewer` process
    /// disconnects (e.g. user closed `wireloom-viewer.exe` window directly on Windows/Linux/macOS).
    /// Stops active watching cleanly and broadcasts updated telemetry so all GUI heads reset immediately.
    pub fn emit_media_telemetry_snapshot(&self) {
        let v = self.voice.telemetry();
        let vid = self.video.telemetry();
        let eff_mtu = if vid.effective_mtu > 0 {
            vid.effective_mtu
        } else {
            v.effective_mtu
        };
        let loss = if vid.watching {
            vid.packet_loss_percent
        } else {
            v.packet_loss_percent
        };
        self.emit_event(event::Payload::MediaTelemetry(ipc::MediaTelemetryEvent {
            video_bitrate_kbps: vid.video_bitrate_kbps,
            video_fps: vid.video_fps,
            rtt_ms: v.rtt_ms,
            effective_mtu: eff_mtu,
            packet_loss_percent: loss,
            fec_overhead_percent: vid.fec_overhead_percent,
            voice_level_db: v.voice_level_db,
            zero_copy_active: vid.zero_copy_active,
            deafened: v.deafened,
            transmitting: v.transmitting,
            tx_bitrate_kbps: v.tx_bitrate_kbps,
            voice_active: v.active,
            screen_sharing: vid.sharing,
            screen_watching: vid.watching,
        }));
    }

    pub async fn on_last_viewer_disconnected(&self) {
        if !self.video.status().watching {
            return;
        }
        if let Ok(local) = self.store.load_local_state() {
            self.video.remove_viewer_peer(&local.identity.node_id());
        }
        let _ = self.video.stop_watch();
        let ctrl = self.build_video_control("stop_watch");
        self.mesh.broadcast_media_control(ctrl).await;
        self.emit_media_telemetry_snapshot();
    }

    pub async fn handle_request(&self, req: Request, connected_ipc_clients: u32) -> Response {
        let Some(payload) = req.payload else {
            return err_response("INVALID_ARGUMENT", "empty request payload");
        };

        let result: Result<response::Payload, CoreError> = match payload {
            request::Payload::GetStatus(_) => self
                .get_status(connected_ipc_clients)
                .await
                .map(response::Payload::GetStatus),
            request::Payload::ListAdapters(r) => {
                Ok(response::Payload::ListAdapters(ipc::ListAdaptersResponse {
                    adapters: self.list_adapters(r.refresh),
                }))
            }
            request::Payload::ListPeers(_) => self
                .list_peers()
                .await
                .map(|peers| response::Payload::ListPeers(ipc::ListPeersResponse { peers })),
            request::Payload::InitCluster(r) => self
                .init_cluster(r)
                .await
                .map(response::Payload::InitCluster),
            request::Payload::CreateInvite(r) => {
                self.create_invite(r).map(response::Payload::CreateInvite)
            }
            request::Payload::JoinCluster(r) => self
                .join_cluster(r)
                .await
                .map(response::Payload::JoinCluster),
            request::Payload::AddPeer(r) => self.add_peer(r).await.map(response::Payload::AddPeer),
            request::Payload::RemovePeer(r) => self
                .remove_peer(r)
                .await
                .map(response::Payload::RemovePeer),
            request::Payload::UpdateLocalEndpoints(r) => self
                .update_local_endpoints(r)
                .await
                .map(response::Payload::UpdateLocalEndpoints),
            request::Payload::ReconnectPeers(_) => {
                let count = self.store.list_peers().map(|v| v.len() as u32).unwrap_or(0);
                self.mesh.trigger_reconnect();
                Ok(response::Payload::ReconnectPeers(
                    ipc::ReconnectPeersResponse {
                        triggered_peers: count,
                    },
                ))
            }
            request::Payload::SetAdapterOverride(r) => self
                .set_adapter_override(r)
                .map(response::Payload::SetAdapterOverride),
            request::Payload::SelectBindAdapter(r) => self
                .select_bind_adapter(r)
                .await
                .map(response::Payload::SelectBindAdapter),
            request::Payload::SetDisplayName(r) => self
                .set_display_name(r)
                .await
                .map(response::Payload::SetDisplayName),
            request::Payload::SetAvatar(r) => self
                .set_avatar(r)
                .await
                .map(response::Payload::SetAvatar),

            // M2 Chat & OpLog
            request::Payload::CreateChannel(r) => self
                .create_channel(r)
                .await
                .map(response::Payload::CreateChannel),
            request::Payload::ListChannels(_) => {
                self.list_channels().map(response::Payload::ListChannels)
            }
            request::Payload::DeleteChannel(r) => self
                .delete_channel(r)
                .await
                .map(response::Payload::DeleteChannel),
            request::Payload::RenameChannel(r) => self
                .rename_channel(r)
                .await
                .map(response::Payload::RenameChannel),
            request::Payload::SendMessage(r) => self
                .send_message(r)
                .await
                .map(response::Payload::SendMessage),
            request::Payload::EditMessage(r) => self
                .edit_message(r)
                .await
                .map(response::Payload::EditMessage),
            request::Payload::DeleteMessage(r) => self
                .delete_message(r)
                .await
                .map(response::Payload::DeleteMessage),
            request::Payload::ListMessages(r) => {
                self.list_messages(r).map(response::Payload::ListMessages)
            }

            // M2 Mini ChunkStore
            request::Payload::PutFile(r) => self.put_file(r).await.map(response::Payload::PutFile),
            request::Payload::GetFileStatus(r) => self
                .get_file_status(r)
                .map(response::Payload::GetFileStatus),
            request::Payload::ListFiles(r) => self.list_files(r).map(response::Payload::ListFiles),
            request::Payload::FetchFile(r) => {
                self.fetch_file(r).await.map(response::Payload::FetchFile)
            }
            request::Payload::DeleteFile(r) => {
                self.delete_file(r).await.map(response::Payload::DeleteFile)
            }

            // M4 Low-Latency Opus Voice + AEC3/NS/AGC2 + P0 QoS
            request::Payload::VoiceAction(r) => self
                .voice_action(r)
                .await
                .map(response::Payload::VoiceAction),

            // M5 50Mbps / 60~120fps Screen Share
            request::Payload::ScreenShareAction(r) => self
                .screen_share_action(r)
                .await
                .map(response::Payload::ScreenShareAction),

            // Forza Telemetry & Route Diagnostics
            request::Payload::ForzaAction(r) => self
                .forza_action(r)
                .await
                .map(response::Payload::ForzaAction),
            request::Payload::DiagnoseRoutes(r) => self
                .diagnose_routes(r)
                .await
                .map(response::Payload::DiagnoseRoutes),

            // Pure-Rust Mini-Games (Yijie Xiangqi + Gomoku 15x15)
            request::Payload::GameAction(r) => self
                .game_action(r)
                .await
                .map(response::Payload::GameAction),
        };

        match result {
            Ok(p) => Response {
                ok: true,
                error: None,
                payload: Some(p),
            },
            Err(e) => {
                let code = match &e {
                    CoreError::InvalidArgument(_) => "INVALID_ARGUMENT",
                    CoreError::Store(StoreError::ClusterNotInitialized) => "NOT_INITIALIZED",
                    CoreError::Chunk(ChunkError::ManifestNotFound(_)) => "NOT_FOUND",
                    CoreError::Crypto(_) => "CRYPTO_ERROR",
                    _ => "INTERNAL",
                };
                err_response(code, &e.to_string())
            }
        }
    }

    fn build_invite_string(
        &self,
        state: &wireloom_store::LocalNodeState,
        secret: &ClusterSecret,
        ttl_seconds: u64,
        override_endpoints: Vec<String>,
    ) -> Result<String, CoreError> {
        let mut seed_card = state.build_signed_card();
        if !override_endpoints.is_empty() {
            seed_card.endpoints = override_endpoints;
            state.identity.sign_peer_card(&mut seed_card);
        }
        if seed_card.endpoints.is_empty()
            && let Ok(addr) = self.mesh.local_addr()
        {
            seed_card.endpoints = vec![addr.to_string()];
            state.identity.sign_peer_card(&mut seed_card);
        }
        if seed_card.endpoints.is_empty() {
            return Err(CoreError::InvalidArgument(
                "cannot create invite without at least one advertised endpoint".into(),
            ));
        }

        let now = now_unix_ms();
        let expires_at_ms = if ttl_seconds > 0 {
            now.saturating_add(ttl_seconds.saturating_mul(1000))
        } else {
            0
        };
        let wg_hint_cidrs = self
            .adapter_settings
            .read()
            .expect("settings rwlock")
            .wg_cidrs
            .clone();

        Ok(encode_invite(&InvitePayload {
            version: INVITE_VERSION,
            cluster_secret: secret.as_bytes().to_vec(),
            seed_card: Some(seed_card),
            wg_hint_cidrs,
            created_at_ms: now,
            expires_at_ms,
        }))
    }

    fn build_peer_proto(
        &self,
        node_id: &NodeId,
        snap: Option<&LivePeerSnapshot>,
    ) -> Result<ipc::PeerInfo, CoreError> {
        let stored = self
            .store
            .get_peer(node_id)?
            .ok_or_else(|| CoreError::InvalidArgument(format!("unknown peer {node_id}")))?;
        let avatar_path = self.resolve_avatar_local_path(&stored.avatar_file_id, Some(stored.node_id));
        Ok(peer_to_proto(&stored, snap, avatar_path))
    }
}

fn parse_req_32(bytes: &[u8], field: &str) -> Result<[u8; 32], CoreError> {
    if bytes.len() != 32 {
        return Err(CoreError::InvalidArgument(format!(
            "{field} must be 32 bytes, got {}",
            bytes.len()
        )));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(bytes);
    Ok(arr)
}

fn parse_opt_32(bytes: &[u8]) -> Result<Option<[u8; 32]>, CoreError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(parse_req_32(bytes, "attachment_file_id")?))
}

fn channel_to_proto(ch: &StoredChannel) -> ipc::ChannelInfo {
    ipc::ChannelInfo {
        channel_id: ch.channel_id.clone(),
        name: ch.name.clone(),
        topic: ch.topic.clone(),
    }
}

fn is_image_attachment(mime: &str, filename: &str) -> bool {
    let m = mime.trim().to_ascii_lowercase();
    if m.starts_with("image/") && m != "image/svg+xml" {
        return true;
    }
    let lower = filename.trim().to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
        || lower.ends_with(".bmp")
        || lower.ends_with(".jxl")
        || lower.ends_with(".heic")
        || lower.ends_with(".heif")
        || lower.ends_with(".avif")
}

fn detect_mime_from_header(buf: &[u8]) -> Option<&'static str> {
    if buf.len() >= 8 && buf[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("image/png");
    }
    if buf.len() >= 3 && buf[0..3] == [0xFF, 0xD8, 0xFF] {
        return Some("image/jpeg");
    }
    if buf.len() >= 6 && (&buf[0..6] == b"GIF87a" || &buf[0..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if buf.len() >= 2 && &buf[0..2] == b"BM" {
        return Some("image/bmp");
    }
    // JPEG XL: naked codestream (FF 0A) or ISOBMFF container (00 00 00 0C 4A 58 4C 20 0D 0A 87 0A)
    if (buf.len() >= 2 && buf[0] == 0xFF && buf[1] == 0x0A)
        || (buf.len() >= 12
            && buf[0..12] == [0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A])
    {
        return Some("image/jxl");
    }
    // ISO BMFF ftyp box: HEIC / HEIF / AVIF / MP4
    if buf.len() >= 12 && &buf[4..8] == b"ftyp" {
        let brand = &buf[8..12];
        if matches!(
            brand,
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs" | b"mif1" | b"msf1"
        ) {
            return Some("image/heic");
        }
        if matches!(brand, b"avif" | b"avis") {
            return Some("image/avif");
        }
        if matches!(brand, b"isom" | b"mp41" | b"mp42" | b"M4V " | b"qt  ") {
            return Some("video/mp4");
        }
    }
    if buf.len() >= 5 && &buf[0..5] == b"%PDF-" {
        return Some("application/pdf");
    }
    if buf.len() >= 4 && &buf[0..4] == b"PK\x03\x04" {
        return Some("application/zip");
    }
    if buf.len() >= 4 && &buf[0..4] == b"fLaC" {
        return Some("audio/flac");
    }
    if buf.len() >= 4 && &buf[0..4] == b"OggS" {
        return Some("audio/ogg");
    }
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WAVE" {
        return Some("audio/wav");
    }
    None
}

fn detect_attachment_mime(path: &Path) -> &'static str {
    if let Ok(mut f) = std::fs::File::open(path) {
        use std::io::Read;
        let mut head = [0u8; 32];
        if let Ok(n) = f.read(&mut head)
            && let Some(m) = detect_mime_from_header(&head[..n])
        {
            return m;
        }
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "jxl" => "image/jxl",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "7z" => "application/x-7z-compressed",
        "tar" => "application/x-tar",
        "gz" | "tgz" => "application/gzip",
        "zst" => "application/zstd",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "txt" | "md" | "log" | "csv" | "rs" | "cs" | "cpp" | "h" | "py" | "js" | "ts" => "text/plain",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

fn transcode_modern_image_to_png(src: &Path, dst: &Path, mime: &str) -> bool {
    let tmp = dst.with_extension("tmp.png");
    let _ = std::fs::remove_file(&tmp);

    let ok_png = |p: &Path| -> bool {
        if let Ok(mut f) = std::fs::File::open(p) {
            use std::io::Read;
            let mut h = [0u8; 8];
            if f.read_exact(&mut h).is_ok()
                && h == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
            {
                return true;
            }
        }
        false
    };

    let try_cmd = |program: &str, args: &[&std::ffi::OsStr]| -> bool {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        cmd.status().map(|s| s.success()).unwrap_or(false) && ok_png(&tmp)
    };

    let s = src.as_os_str();
    let t = tmp.as_os_str();
    let converted = if mime == "image/jxl" {
        // Pure-Rust cross-platform JXL decode first (works on Windows/Linux/macOS with zero external CLI!)
        let native_ok = wireloom_media::decode_jxl_path(src)
            .and_then(|img| {
                img.save(&tmp)
                    .map_err(|e| wireloom_media::MediaError::Encode(e.to_string()))
            })
            .is_ok()
            && ok_png(&tmp);
        native_ok
            || try_cmd("djxl", &[s, t])
            || try_cmd("magick", &[s, t])
            || try_cmd(
                "ffmpeg",
                &[
                    std::ffi::OsStr::new("-y"),
                    std::ffi::OsStr::new("-loglevel"),
                    std::ffi::OsStr::new("error"),
                    std::ffi::OsStr::new("-i"),
                    s,
                    std::ffi::OsStr::new("-frames:v"),
                    std::ffi::OsStr::new("1"),
                    t,
                ],
            )
    } else {
        #[cfg(target_os = "macos")]
        let mac_ok = try_cmd(
            "sips",
            &[
                std::ffi::OsStr::new("-s"),
                std::ffi::OsStr::new("format"),
                std::ffi::OsStr::new("png"),
                s,
                std::ffi::OsStr::new("--out"),
                t,
            ],
        );
        #[cfg(not(target_os = "macos"))]
        let mac_ok = false;

        let cli_ok = mac_ok
            || try_cmd(
                "heif-convert",
                &[std::ffi::OsStr::new("-q"), std::ffi::OsStr::new("90"), s, t],
            )
            || try_cmd("magick", &[s, t])
            || try_cmd(
                "ffmpeg",
                &[
                    std::ffi::OsStr::new("-y"),
                    std::ffi::OsStr::new("-loglevel"),
                    std::ffi::OsStr::new("error"),
                    std::ffi::OsStr::new("-i"),
                    s,
                    std::ffi::OsStr::new("-frames:v"),
                    std::ffi::OsStr::new("1"),
                    t,
                ],
            );

        #[cfg(windows)]
        let final_ok = cli_ok || transcode_via_windows_wic(src, &tmp);
        #[cfg(not(windows))]
        let final_ok = cli_ok;

        final_ok
    };

    if converted && std::fs::rename(&tmp, dst).is_ok() {
        true
    } else {
        let _ = std::fs::remove_file(&tmp);
        false
    }
}

#[cfg(windows)]
fn transcode_via_windows_wic(src: &Path, dst: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    let src_s = src.to_string_lossy().replace('\'', "''");
    let dst_s = dst.to_string_lossy().replace('\'', "''");
    // Uses native Windows Imaging Component (supports Windows HEIF / AVIF / WebP codecs when installed).
    let ps = format!(
        "Add-Type -AssemblyName PresentationCore; \
         $uri = New-Object Uri('{src_s}'); \
         $dec = [System.Windows.Media.Imaging.BitmapDecoder]::Create($uri, [System.Windows.Media.Imaging.BitmapCreateOptions]::PreservePixelFormat, [System.Windows.Media.Imaging.BitmapCacheOption]::OnLoad); \
         $enc = New-Object System.Windows.Media.Imaging.PngBitmapEncoder; \
         $enc.Frames.Add([System.Windows.Media.Imaging.BitmapFrame]::Create($dec.Frames[0])); \
         $fs = [IO.File]::Create('{dst_s}'); \
         try {{ $enc.Save($fs) }} finally {{ $fs.Dispose() }}"
    );
    for shell in ["pwsh.exe", "powershell.exe"] {
        let ok = std::process::Command::new(shell)
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && dst.is_file() {
            return true;
        }
    }
    false
}

fn prepare_avatar_image(
    src: &Path,
    cache_dir: &Path,
) -> Result<(PathBuf, String, &'static str), CoreError> {
    let mime = detect_attachment_mime(src);
    if !is_image_attachment(mime, &src.to_string_lossy()) {
        return Err(CoreError::InvalidArgument(format!(
            "unsupported avatar image format ({mime})"
        )));
    }
    std::fs::create_dir_all(cache_dir)
        .map_err(|e| CoreError::InvalidArgument(format!("failed to create avatar cache dir: {e}")))?;
    let ts = now_unix_ms();
    let working_src = if matches!(mime, "image/jxl" | "image/heic" | "image/heif" | "image/avif") {
        let decoded = cache_dir.join(format!("avatar-dec-{ts}.png"));
        if !transcode_modern_image_to_png(src, &decoded, mime) {
            return Err(CoreError::InvalidArgument(format!(
                "failed to decode {mime} avatar image"
            )));
        }
        decoded
    } else {
        src.to_path_buf()
    };

    let cropped = cache_dir.join(format!("avatar-crop-{ts}.png"));
    let cropped_ok = crop_resize_to_256_png(&working_src, &cropped);
    if working_src != src {
        let _ = std::fs::remove_file(&working_src);
    }
    if cropped_ok {
        return Ok((cropped, "image/png".to_string(), "png"));
    }

    // Fallback when no CLI image scaler is installed: accept already-standard small images as-is.
    let _ = std::fs::remove_file(&cropped);
    let fallback_src = if matches!(mime, "image/png" | "image/jpeg" | "image/webp" | "image/gif") {
        src.to_path_buf()
    } else {
        return Err(CoreError::InvalidArgument(
            "failed to crop/resize avatar image (requires magick, ffmpeg, sips, or Windows WIC)"
                .into(),
        ));
    };
    let sz = std::fs::metadata(&fallback_src)
        .map_err(|e| CoreError::InvalidArgument(format!("failed to stat avatar file: {e}")))?
        .len();
    if sz == 0 || sz > MAX_AVATAR_RAW_FALLBACK_BYTES {
        return Err(CoreError::InvalidArgument(
            "avatar image exceeds 1 MiB fallback limit when no image resizer is available".into(),
        ));
    }
    let ext = image_extension_for(mime, &fallback_src.to_string_lossy());
    let copy_dst = cache_dir.join(format!("avatar-raw-{ts}.{ext}"));
    std::fs::copy(&fallback_src, &copy_dst)
        .map_err(|e| CoreError::InvalidArgument(format!("failed to stage avatar file: {e}")))?;
    Ok((copy_dst, mime.to_string(), ext))
}

fn crop_resize_to_256_png(src: &Path, dst: &Path) -> bool {
    let tmp = dst.with_extension("tmp.png");
    let _ = std::fs::remove_file(&tmp);

    let ok_png = |p: &Path| -> bool {
        if let Ok(mut f) = std::fs::File::open(p) {
            use std::io::Read;
            let mut h = [0u8; 8];
            if f.read_exact(&mut h).is_ok()
                && h == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
            {
                return true;
            }
        }
        false
    };

    let try_cmd = |program: &str, args: &[&std::ffi::OsStr]| -> bool {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.status().map(|s| s.success()).unwrap_or(false) && ok_png(&tmp)
    };

    let s = src.as_os_str();
    let t = tmp.as_os_str();
    let os = std::ffi::OsStr::new;

    let cli_ok = try_cmd(
        "magick",
        &[
            s,
            os("-auto-orient"),
            os("-gravity"),
            os("center"),
            os("-crop"),
            os("1:1"),
            os("+repage"),
            os("-resize"),
            os("256x256!"),
            os("-strip"),
            t,
        ],
    ) || try_cmd(
        "ffmpeg",
        &[
            os("-y"),
            os("-loglevel"),
            os("error"),
            os("-i"),
            s,
            os("-frames:v"),
            os("1"),
            os("-vf"),
            os("crop=min(iw\\,ih):min(iw\\,ih),scale=256:256:flags=lanczos"),
            t,
        ],
    );

    #[cfg(target_os = "macos")]
    let platform_ok = cli_ok || crop_resize_via_macos_sips(src, &tmp);
    #[cfg(windows)]
    let platform_ok = cli_ok || crop_resize_via_windows_wic(src, &tmp);
    #[cfg(not(any(target_os = "macos", windows)))]
    let platform_ok = cli_ok;

    if platform_ok && std::fs::rename(&tmp, dst).is_ok() {
        true
    } else {
        let _ = std::fs::remove_file(&tmp);
        false
    }
}

#[cfg(target_os = "macos")]
fn crop_resize_via_macos_sips(src: &Path, dst: &Path) -> bool {
    let ok = std::process::Command::new("sips")
        .args([
            std::ffi::OsStr::new("-s"),
            std::ffi::OsStr::new("format"),
            std::ffi::OsStr::new("png"),
            std::ffi::OsStr::new("--resampleHeightWidthMax"),
            std::ffi::OsStr::new("256"),
            src.as_os_str(),
            std::ffi::OsStr::new("--out"),
            dst.as_os_str(),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok && dst.is_file()
}

#[cfg(windows)]
fn crop_resize_via_windows_wic(src: &Path, dst: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    let src_s = src.to_string_lossy().replace('\'', "''");
    let dst_s = dst.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "Add-Type -AssemblyName PresentationCore; \
         $uri = New-Object Uri('{src_s}'); \
         $dec = [System.Windows.Media.Imaging.BitmapDecoder]::Create($uri, [System.Windows.Media.Imaging.BitmapCreateOptions]::PreservePixelFormat, [System.Windows.Media.Imaging.BitmapCacheOption]::OnLoad); \
         $frame = $dec.Frames[0]; \
         $side = [Math]::Min($frame.PixelWidth, $frame.PixelHeight); \
         $x = [int](($frame.PixelWidth - $side) / 2); \
         $y = [int](($frame.PixelHeight - $side) / 2); \
         $crop = New-Object System.Windows.Media.Imaging.CroppedBitmap($frame, (New-Object System.Windows.Int32Rect($x, $y, $side, $side))); \
         $scale = 256.0 / [double]$side; \
         $xf = New-Object System.Windows.Media.Imaging.TransformedBitmap($crop, (New-Object System.Windows.Media.ScaleTransform($scale, $scale))); \
         $enc = New-Object System.Windows.Media.Imaging.PngBitmapEncoder; \
         $enc.Frames.Add([System.Windows.Media.Imaging.BitmapFrame]::Create($xf)); \
         $fs = [IO.File]::Create('{dst_s}'); \
         try {{ $enc.Save($fs) }} finally {{ $fs.Dispose() }}"
    );
    for shell in ["pwsh.exe", "powershell.exe"] {
        let ok = std::process::Command::new(shell)
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && dst.is_file() {
            return true;
        }
    }
    false
}

fn image_extension_for(mime: &str, filename: &str) -> &'static str {
    let m = mime.trim().to_ascii_lowercase();
    if m.contains("jxl") {
        return "jxl";
    }
    if m.contains("heic") {
        return "heic";
    }
    if m.contains("heif") {
        return "heif";
    }
    if m.contains("avif") {
        return "avif";
    }
    if m.contains("jpeg") || m.contains("jpg") {
        return "jpg";
    }
    if m.contains("webp") {
        return "webp";
    }
    if m.contains("gif") {
        return "gif";
    }
    if m.contains("bmp") {
        return "bmp";
    }
    if m.contains("png") {
        return "png";
    }
    let lower = filename.trim().to_ascii_lowercase();
    if lower.ends_with(".jxl") {
        "jxl"
    } else if lower.ends_with(".heic") {
        "heic"
    } else if lower.ends_with(".heif") {
        "heif"
    } else if lower.ends_with(".avif") {
        "avif"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "jpg"
    } else if lower.ends_with(".webp") {
        "webp"
    } else if lower.ends_with(".gif") {
        "gif"
    } else if lower.ends_with(".bmp") {
        "bmp"
    } else {
        "png"
    }
}

#[derive(Clone, Debug, Default)]
struct ResolvedAttachmentAssets {
    local_path: String,
    thumb_path: String,
    preview_path: String,
    width: u32,
    height: u32,
    too_large: bool,
}

fn message_to_proto(
    msg: &StoredMessage,
    synced: bool,
    local_node_id: Option<NodeId>,
    attachment_assets: &[ResolvedAttachmentAssets],
) -> ipc::ChatMessage {
    let attachments: Vec<ipc::MessageAttachment> = msg
        .attachments
        .iter()
        .enumerate()
        .map(|(idx, att)| {
            let resolved = attachment_assets.get(idx).cloned().unwrap_or_default();
            let is_img = is_image_attachment(&att.mime, &att.filename)
                && !resolved.too_large
                && !resolved.thumb_path.is_empty();
            ipc::MessageAttachment {
                file_id: att.file_id.to_vec(),
                filename: att.filename.clone(),
                mime: att.mime.clone(),
                bytes: att.bytes,
                local_path: resolved.local_path,
                ready: att.ready,
                is_image: is_img,
                thumb_path: resolved.thumb_path,
                image_width: resolved.width,
                image_height: resolved.height,
                image_too_large: resolved.too_large,
                preview_path: resolved.preview_path,
            }
        })
        .collect();
    // Legacy single-attachment preview path points strictly to the safe <=1024px thumbnail!
    let first_thumb_path = attachment_assets
        .first()
        .map(|a| a.thumb_path.clone())
        .unwrap_or_default();

    ipc::ChatMessage {
        event_id: msg.event_id.to_vec(),
        channel_id: msg.channel_id.clone(),
        sender_node_id: msg.sender_node_id.to_vec(),
        sender_name: msg.sender_name.clone(),
        hlc_physical_ms: msg.hlc_physical_ms,
        hlc_logical: msg.hlc_logical,
        body_text: msg.body_text.clone(),
        is_deleted: msg.is_deleted,
        synced,
        attachment_file_id: msg
            .attachment_file_id
            .map(|id| id.to_vec())
            .unwrap_or_default(),
        is_edited: msg.is_edited,
        is_self: local_node_id.is_some_and(|id| id == msg.sender_node_id),
        display_time: format_local_timestamp_ms(msg.hlc_physical_ms),
        reply_to_event_id: msg
            .reply_to_event_id
            .map(|id| id.to_vec())
            .unwrap_or_default(),
        reply_to_sender: msg.reply_to_sender.clone(),
        reply_to_preview: msg.reply_to_preview.clone(),
        attachment_filename: msg.attachment_filename.clone(),
        attachment_mime: msg.attachment_mime.clone(),
        attachment_bytes: msg.attachment_bytes,
        attachment_local_path: first_thumb_path,
        attachment_ready: msg.attachment_ready,
        attachments,
    }
}

fn format_local_timestamp_ms(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let secs = (ms / 1000) as i64;
    #[cfg(unix)]
    {
        let t = secs as libc::time_t;
        let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
        // SAFETY: `localtime_r` is thread-safe and writes into our stack `tm`.
        let ptr = unsafe { libc::localtime_r(&t, tm.as_mut_ptr()) };
        if !ptr.is_null() {
            let tm = unsafe { tm.assume_init() };
            return format!(
                "{:02}-{:02} {:02}:{:02}:{:02}",
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            );
        }
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct CrtTm {
            tm_sec: i32,
            tm_min: i32,
            tm_hour: i32,
            tm_mday: i32,
            tm_mon: i32,
            tm_year: i32,
            tm_wday: i32,
            tm_yday: i32,
            tm_isdst: i32,
        }
        unsafe extern "C" {
            fn _localtime64_s(tm: *mut CrtTm, time: *const i64) -> i32;
        }
        let mut tm = std::mem::MaybeUninit::<CrtTm>::zeroed();
        // SAFETY: `_localtime64_s` is thread-safe UCRT function writing into stack `tm`.
        if unsafe { _localtime64_s(tm.as_mut_ptr(), &secs) } == 0 {
            let tm = unsafe { tm.assume_init() };
            return format!(
                "{:02}-{:02} {:02}:{:02}:{:02}",
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            );
        }
    }
    let day_secs = secs.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        day_secs / 3600,
        (day_secs % 3600) / 60,
        day_secs % 60
    )
}

fn file_status_to_proto(st: &FileStatusSummary) -> ipc::FileManifestInfo {
    ipc::FileManifestInfo {
        file_id: st.manifest.file_id.to_vec(),
        filename: st.manifest.filename.clone(),
        mime_type: st.manifest.mime_type.clone(),
        total_bytes: st.manifest.total_bytes,
        chunk_size: st.manifest.chunk_size,
        total_chunks: st.manifest.chunk_count,
        chunks_present_locally: st.chunks_present_locally,
        complete_cluster_replicas: st.complete_cluster_replicas,
        holder_node_ids: st.holder_node_ids.iter().map(NodeId::to_vec).collect(),
        channel_id: st.manifest.channel_id.clone(),
        created_hlc_ms: st.manifest.created_hlc_ms,
    }
}

fn peer_to_proto(
    stored: &wireloom_store::StoredPeer,
    snap: Option<&LivePeerSnapshot>,
    avatar_local_path: String,
) -> ipc::PeerInfo {
    let (state, active_endpoint, rtt_ms, link_kind, effective_mtu, last_seen_ms) = match snap {
        Some(s) => (
            match s.state {
                PeerConnState::Offline => ipc::PeerConnectionState::Offline,
                PeerConnState::Connecting => ipc::PeerConnectionState::Connecting,
                PeerConnState::Online => ipc::PeerConnectionState::Online,
            },
            s.active_endpoint.clone(),
            s.rtt_ms,
            s.link_kind.to_proto(),
            s.effective_mtu,
            s.last_seen_ms.max(stored.last_seen_ms),
        ),
        None => (
            ipc::PeerConnectionState::Offline,
            String::new(),
            0,
            ipc::AdapterKind::Unspecified,
            0,
            stored.last_seen_ms,
        ),
    };

    ipc::PeerInfo {
        node_id: stored.node_id.to_vec(),
        fingerprint: stored.node_id.fingerprint(),
        display_name: stored.display_name.clone(),
        role: wire_role_to_ipc(stored.role) as i32,
        endpoint_seq: stored.endpoint_seq,
        endpoints: stored.endpoints.clone(),
        active_endpoint,
        state: state as i32,
        rtt_ms,
        link_kind: link_kind as i32,
        effective_mtu,
        capabilities_bits: stored.capabilities_bits,
        last_seen_ms,
        is_self: false,
        avatar_file_id: stored.avatar_file_id.clone(),
        avatar_local_path,
    }
}

fn wire_role_to_ipc(role: WireNodeRole) -> ipc::NodeRole {
    match role {
        WireNodeRole::Full => ipc::NodeRole::Full,
        WireNodeRole::Light => ipc::NodeRole::Light,
        WireNodeRole::Unspecified => ipc::NodeRole::Unspecified,
    }
}

fn ipc_role_to_wire(role: i32) -> Option<WireNodeRole> {
    match ipc::NodeRole::try_from(role).ok()? {
        ipc::NodeRole::Full => Some(WireNodeRole::Full),
        ipc::NodeRole::Light => Some(WireNodeRole::Light),
        ipc::NodeRole::Unspecified => None,
    }
}

fn err_response(code: &str, message: &str) -> Response {
    Response {
        ok: false,
        error: Some(ErrorInfo {
            code: code.to_string(),
            message: message.to_string(),
        }),
        payload: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn two_node_voice_signaling_ipc_and_telemetry_roundtrip() {
        let core_a = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "voice-a".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let core_b = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "voice-b".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let init = core_a
            .init_cluster(ipc::InitClusterRequest {
                display_name: "voice-a".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();

        core_b
            .join_cluster(ipc::JoinClusterRequest {
                invite_code: init.invite_code,
                display_name: "voice-b".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();

        // Wait until A and B complete mutual QUIC authentication
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline {
            let st_a = core_a.get_status(1).await.unwrap();
            let st_b = core_b.get_status(1).await.unwrap();
            if st_a.online_peer_count >= 1 && st_b.online_peer_count >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(core_a.get_status(1).await.unwrap().online_peer_count >= 1);

        let mut events_b = core_b.subscribe_events();

        // Join voice via IPC Request API on both nodes
        let join_a = core_a
            .handle_request(
                Request {
                    payload: Some(request::Payload::VoiceAction(ipc::VoiceActionRequest {
                        action: "join".into(),
                        room_id: "general".into(),
                        ..Default::default()
                    })),
                },
                1,
            )
            .await;
        assert!(join_a.ok);
        assert!(matches!(
            join_a.payload,
            Some(response::Payload::VoiceAction(ipc::VoiceActionResponse {
                active: true,
                muted: false,
                ..
            }))
        ));

        let join_b = core_b
            .handle_request(
                Request {
                    payload: Some(request::Payload::VoiceAction(ipc::VoiceActionRequest {
                        action: "join".into(),
                        room_id: "general".into(),
                        ..Default::default()
                    })),
                },
                1,
            )
            .await;
        assert!(join_b.ok);

        // Push a 440Hz tone into Node A's virtual mic so Opus voice flows over encrypted UDP P0
        let io_a = core_a.voice().audio_io().unwrap();
        for frame_idx in 0..25 {
            let frame: Vec<f32> = (0..960)
                .map(|i| {
                    let t = (frame_idx * 960 + i) as f32 / 48_000.0;
                    0.35 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                })
                .collect();
            io_a.push_virtual_capture(&frame);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // Verify Node B receives MediaTelemetryEvent via IPC broadcast
        let mut saw_telemetry = false;
        let tel_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < tel_deadline {
            match tokio::time::timeout(Duration::from_millis(200), events_b.recv()).await {
                Ok(Ok(ev)) => {
                    if let Some(event::Payload::MediaTelemetry(t)) = ev.payload {
                        assert_eq!(t.effective_mtu, 1408);
                        saw_telemetry = true;
                        break;
                    }
                }
                _ => break,
            }
        }
        assert!(saw_telemetry, "expected MediaTelemetryEvent on IPC event stream");

        // Verify Node B received Opus packets over encrypted UDP and decoded audio
        let tel_b = core_b.voice().telemetry();
        assert!(
            tel_b.packets_received >= 5,
            "Node B should receive encrypted UDP Opus packets from A (got {})",
            tel_b.packets_received
        );
        let io_b = core_b.voice().audio_io().unwrap();
        let played = io_b.drain_virtual_playback(48_000);
        assert!(
            played.iter().any(|&s| s.abs() > 0.01),
            "Node B virtual speaker should contain decoded voice samples"
        );

        // Toggle mute and leave cleanly
        let muted_resp = core_a
            .voice_action(ipc::VoiceActionRequest {
                action: "toggle_mute".into(),
                room_id: "general".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(muted_resp.active && muted_resp.muted);

        let leave_resp = core_a
            .voice_action(ipc::VoiceActionRequest {
                action: "leave".into(),
                room_id: "general".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(!leave_resp.active && !leave_resp.muted);

        core_a.shutdown().await;
        core_b.shutdown().await;
    }

    #[tokio::test]
    async fn m5_two_node_screen_share_signaling_udp_fec_and_shm_delivery() {
        let core_a = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "share-a".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let core_b = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "watch-b".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let init = core_a
            .init_cluster(ipc::InitClusterRequest {
                display_name: "share-a".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();

        core_b
            .join_cluster(ipc::JoinClusterRequest {
                invite_code: init.invite_code,
                display_name: "watch-b".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline {
            let st_a = core_a.get_status(1).await.unwrap();
            let st_b = core_b.get_status(1).await.unwrap();
            if st_a.online_peer_count >= 1 && st_b.online_peer_count >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(core_a.get_status(1).await.unwrap().online_peer_count >= 1);

        let mut events_b = core_b.subscribe_events();

        // Node A starts 50Mbps @ 60fps screen share over MTU 1408 via IPC Request
        let share_resp = core_a
            .handle_request(
                Request {
                    payload: Some(request::Payload::ScreenShareAction(
                        ipc::ScreenShareActionRequest {
                            action: "start_share_test".into(),
                            target_node_id: vec![],
                            target_bitrate_mbps: 50,
                            target_fps: 60,
                            mtu_override: 1408,
                        },
                    )),
                },
                1,
            )
            .await;
        assert!(share_resp.ok);
        let Some(response::Payload::ScreenShareAction(sa)) = share_resp.payload else {
            panic!("expected ScreenShareAction response");
        };
        assert!(sa.active && sa.sharing && sa.negotiated_mtu == 1408);

        // Node B calls watch via IPC Request -> QUIC answer registers UDP viewer -> live frames flow!
        let watch_resp = core_b
            .handle_request(
                Request {
                    payload: Some(request::Payload::ScreenShareAction(
                        ipc::ScreenShareActionRequest {
                            action: "watch".into(),
                            target_node_id: vec![],
                            target_bitrate_mbps: 0,
                            target_fps: 0,
                            mtu_override: 0,
                        },
                    )),
                },
                1,
            )
            .await;
        assert!(watch_resp.ok);
        let Some(response::Payload::ScreenShareAction(wb)) = watch_resp.payload else {
            panic!("expected ScreenShareAction response");
        };
        assert!(wb.active && wb.watching && !wb.frame_shm_path.is_empty());

        // Wait for live MediaTelemetryEvent with positive video bitrate & FPS on Node B
        let mut saw_video_tel = false;
        let tel_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < tel_deadline {
            match tokio::time::timeout(Duration::from_millis(250), events_b.recv()).await {
                Ok(Ok(ev)) => {
                    if let Some(event::Payload::MediaTelemetry(t)) = ev.payload
                        && t.video_bitrate_kbps > 5_000
                        && t.video_fps >= 10.0
                    {
                        assert_eq!(t.effective_mtu, 1408);
                        saw_video_tel = true;
                        break;
                    }
                }
                _ => break,
            }
        }
        assert!(
            saw_video_tel,
            "Node B must receive MediaTelemetryEvent showing live video Mbps & FPS"
        );

        // Verify shared-memory triple buffer on Node B has a valid decoded frame for wireloom-viewer
        let mut reader = wireloom_video::FrameRingReader::open(&wb.frame_shm_path).unwrap();
        let mut pixels = Vec::new();
        let meta = reader
            .read_latest_into(&mut pixels)
            .expect("Node B SHM ring must contain decoded frame");
        assert!(meta.width >= 320 && meta.height >= 180 && !pixels.is_empty());

        // Stop share & watch cleanly
        let stop_a = core_a
            .screen_share_action(ipc::ScreenShareActionRequest {
                action: "stop_share".into(),
                target_node_id: vec![],
                target_bitrate_mbps: 0,
                target_fps: 0,
                mtu_override: 0,
            })
            .await
            .unwrap();
        assert!(!stop_a.sharing);

        let stop_b = core_b
            .screen_share_action(ipc::ScreenShareActionRequest {
                action: "stop_watch".into(),
                target_node_id: vec![],
                target_bitrate_mbps: 0,
                target_fps: 0,
                mtu_override: 0,
            })
            .await
            .unwrap();
        assert!(!stop_b.watching);

        // Verify stop_watch emits an idle MediaTelemetryEvent with screen_watching=false so GUIs clear watching status.
        let mut saw_stop_idle = false;
        let idle_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < idle_deadline {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), events_b.recv()).await
                && let Some(event::Payload::MediaTelemetry(t)) = ev.payload
                && !t.screen_watching
                && !t.screen_sharing
                && !t.voice_active
                && t.video_bitrate_kbps == 0
                && t.video_fps <= 0.01
            {
                saw_stop_idle = true;
                break;
            }
        }
        assert!(
            saw_stop_idle,
            "stop_watch must emit an idle MediaTelemetryEvent with screen_watching=false"
        );

        core_a.shutdown().await;
        core_b.shutdown().await;
    }

    #[tokio::test]
    async fn ipc_create_and_delete_channel_keep_and_purge() {
        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "ch-del-test".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        // Create two custom channels and post a message in each
        for ch in ["temp-keep", "temp-purge"] {
            let r = core
                .handle_request(
                    Request {
                        payload: Some(request::Payload::CreateChannel(ipc::CreateChannelRequest {
                            channel_id: ch.into(),
                            name: ch.into(),
                            topic: String::new(),
                        })),
                    },
                    1,
                )
                .await;
            assert!(r.ok);

            let m = core
                .handle_request(
                    Request {
                        payload: Some(request::Payload::SendMessage(ipc::SendMessageRequest {
                            channel_id: ch.into(),
                            body_text: format!("msg in {ch}"),
                            ..Default::default()
                        })),
                    },
                    1,
                )
                .await;
            assert!(m.ok);
        }

        // Delete temp-keep moving messages -> #general
        let del_keep = core
            .handle_request(
                Request {
                    payload: Some(request::Payload::DeleteChannel(ipc::DeleteChannelRequest {
                        channel_id: "temp-keep".into(),
                        move_messages_to_general: true,
                    })),
                },
                1,
            )
            .await;
        assert!(del_keep.ok);
        let Some(response::Payload::DeleteChannel(dk)) = del_keep.payload else {
            panic!("expected DeleteChannel response");
        };
        assert!(dk.deleted && dk.affected_messages == 1);

        // Delete temp-purge deleting messages
        let del_purge = core
            .handle_request(
                Request {
                    payload: Some(request::Payload::DeleteChannel(ipc::DeleteChannelRequest {
                        channel_id: "temp-purge".into(),
                        move_messages_to_general: false,
                    })),
                },
                1,
            )
            .await;
        assert!(del_purge.ok);

        let list = core.list_channels().unwrap();
        assert_eq!(list.channels.len(), 1);
        assert_eq!(list.channels[0].channel_id, "general");

        let gen_msgs = core
            .list_messages(ipc::ListMessagesRequest {
                channel_id: "general".into(),
                limit: 50,
                search_query: String::new(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(gen_msgs.messages.len(), 1);
        assert_eq!(gen_msgs.messages[0].body_text, "msg in temp-keep");

        core.shutdown().await;
    }

    #[tokio::test]
    async fn idle_zero_disk_writes_regression() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let shm_a = dir_a.path().join("video-frames.shm");
        let shm_b = dir_b.path().join("video-frames.shm");

        let core_a = WireLoomCore::start(CoreConfig {
            data_dir: Some(dir_a.path().to_path_buf()),
            in_memory: false,
            display_name: "idle-a".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_frame_shm_path: Some(shm_a.clone()),
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let core_b = WireLoomCore::start(CoreConfig {
            data_dir: Some(dir_b.path().to_path_buf()),
            in_memory: false,
            display_name: "idle-b".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_frame_shm_path: Some(shm_b.clone()),
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let init = core_a
            .init_cluster(ipc::InitClusterRequest {
                display_name: "idle-a".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();
        core_b
            .join_cluster(ipc::JoinClusterRequest {
                invite_code: init.invite_code,
                display_name: "idle-b".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();

        // Wait until mutual QUIC handshake + initial PEX/VectorClock sync settles.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline {
            if core_a.get_status(1).await.unwrap().online_peer_count >= 1
                && core_b.get_status(1).await.unwrap().online_peer_count >= 1
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(core_a.get_status(1).await.unwrap().online_peer_count >= 1);
        tokio::time::sleep(Duration::from_millis(500)).await;

        // Snapshot exact contents of DB/WAL/SHM files before idle window.
        let snapshot_dir = |dir: &Path| -> Vec<(String, Vec<u8>)> {
            let mut out = Vec::new();
            for name in [
                "wireloom.db",
                "wireloom.db-wal",
                "wireloom.db-shm",
                "video-frames.shm",
            ] {
                let p = dir.join(name);
                if let Ok(bytes) = std::fs::read(&p) {
                    out.push((name.to_string(), bytes));
                }
            }
            out
        };

        let before_a = snapshot_dir(dir_a.path());
        let before_b = snapshot_dir(dir_b.path());
        // Video SHM ring must remain lazily uncreated while idle!
        assert!(
            !shm_a.exists() && !shm_b.exists(),
            "idle daemon must not create or touch video-frames.shm before watch starts"
        );

        let mut ev_a = core_a.subscribe_events();
        // Remain completely idle for 3.5 seconds — ZERO disk writes and ZERO idle telemetry events!
        let idle_until = tokio::time::Instant::now() + Duration::from_millis(3500);
        while tokio::time::Instant::now() < idle_until {
            let rem = idle_until.saturating_duration_since(tokio::time::Instant::now());
            if let Ok(Ok(ev)) = tokio::time::timeout(rem, ev_a.recv()).await {
                assert!(
                    !matches!(ev.payload, Some(event::Payload::MediaTelemetry(_))),
                    "idle daemon must NOT emit MediaTelemetryEvent while voice/video are inactive"
                );
            }
        }

        let after_a = snapshot_dir(dir_a.path());
        let after_b = snapshot_dir(dir_b.path());
        assert_eq!(
            before_a, after_a,
            "idle node A modified SQLite/WAL/SHM on disk during idle window!"
        );
        assert_eq!(
            before_b, after_b,
            "idle node B modified SQLite/WAL/SHM on disk during idle window!"
        );

        core_a.shutdown().await;
        core_b.shutdown().await;
    }

    #[tokio::test]
    async fn list_messages_more_than_200_returns_newest_and_paginates() {
        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "pager-node".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        for i in 1..=250u32 {
            core.send_message(ipc::SendMessageRequest {
                channel_id: "general".into(),
                body_text: format!("message #{i}"),
                ..Default::default()
            })
            .await
            .unwrap();
        }

        // Default page (limit=0 -> 50) MUST return the NEWEST 50 (#201..=#250) so initial UI load stays fast!
        let default_latest = core
            .list_messages(ipc::ListMessagesRequest {
                channel_id: "general".into(),
                limit: 0,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(default_latest.messages.len(), 50);
        assert!(default_latest.has_more);
        assert_eq!(default_latest.total_count, 250);
        assert_eq!(default_latest.messages.first().unwrap().body_text, "message #201");
        assert_eq!(default_latest.messages.last().unwrap().body_text, "message #250");

        // Explicit page (limit=200) MUST return the NEWEST 200 (#51..=#250), NOT oldest #1..=#200!
        let latest = core
            .list_messages(ipc::ListMessagesRequest {
                channel_id: "general".into(),
                limit: 200,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(latest.messages.len(), 200);
        assert!(latest.has_more);
        assert_eq!(latest.total_count, 250);
        assert_eq!(latest.messages.first().unwrap().body_text, "message #51");
        assert_eq!(latest.messages.last().unwrap().body_text, "message #250");

        // Load older page using cursor of messages[0] -> must return #1..=#50 with has_more=false
        let oldest_shown = latest.messages.first().unwrap();
        let older = core
            .list_messages(ipc::ListMessagesRequest {
                channel_id: "general".into(),
                limit: 200,
                before_hlc_physical_ms: oldest_shown.hlc_physical_ms,
                before_hlc_logical: oldest_shown.hlc_logical,
                before_event_id: oldest_shown.event_id.clone(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(older.messages.len(), 50);
        assert!(!older.has_more);
        assert_eq!(older.messages.first().unwrap().body_text, "message #1");
        assert_eq!(older.messages.last().unwrap().body_text, "message #50");

        core.shutdown().await;
    }

    #[tokio::test]
    async fn bulk_oplog_sync_coalesces_ipc_events_without_storm() {
        let core_a = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "bulk-sender".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();
        let invite = core_a
            .init_cluster(ipc::InitClusterRequest {
                display_name: "bulk-sender".into(),
                ..Default::default()
            })
            .await
            .unwrap()
            .invite_code;

        for i in 1..=60u32 {
            core_a
                .send_message(ipc::SendMessageRequest {
                    channel_id: "general".into(),
                    body_text: format!("history msg #{i}"),
                    ..Default::default()
                })
                .await
                .unwrap();
        }

        let core_b = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "new-joiner".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();
        let mut rx_b = core_b.subscribe_events();
        core_b
            .join_cluster(ipc::JoinClusterRequest {
                invite_code: invite,
                display_name: "new-joiner".into(),
                ..Default::default()
            })
            .await
            .unwrap();

        let mut synced = false;
        for _ in 0..80 {
            let page = core_b
                .list_messages(ipc::ListMessagesRequest {
                    channel_id: "general".into(),
                    limit: 40,
                    ..Default::default()
                })
                .unwrap();
            if page.total_count == 60 && page.messages.len() == 40 && page.has_more {
                synced = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(synced, "new joiner must sync all 60 messages and paginate to 40");

        let mut individual_chat_events = 0usize;
        let mut cluster_state_events = 0usize;
        while let Ok(ev) = rx_b.try_recv() {
            match ev.payload {
                Some(event::Payload::ChatMessageReceived(_)) => individual_chat_events += 1,
                Some(event::Payload::ClusterStateChanged(_)) => cluster_state_events += 1,
                _ => {}
            }
        }
        assert_eq!(
            individual_chat_events, 0,
            "bulk join sync must NOT flood IPC with 60 individual ChatMessageReceived events"
        );
        assert!(
            cluster_state_events >= 1,
            "bulk join sync must emit at least one coalesced ClusterStateChanged"
        );

        core_a.shutdown().await;
        core_b.shutdown().await;
    }

    #[tokio::test]
    async fn two_node_reply_rename_image_and_forza_forwarding_roundtrip() {
        let core_a = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "alice-old".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let core_b = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "bob".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            voice_virtual_io: true,
            video_virtual_capture: true,
            ..Default::default()
        })
        .await
        .unwrap();

        let init = core_a
            .init_cluster(ipc::InitClusterRequest {
                display_name: "alice-old".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();
        core_b
            .join_cluster(ipc::JoinClusterRequest {
                invite_code: init.invite_code,
                display_name: "bob".into(),
                role: ipc::NodeRole::Full as i32,
                advertise_endpoints: vec![],
            })
            .await
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline {
            if core_a.get_status(1).await.unwrap().online_peer_count >= 1
                && core_b.get_status(1).await.unwrap().online_peer_count >= 1
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(core_a.get_status(1).await.unwrap().online_peer_count >= 1);

        // 1. Rename Alice -> "AliceRenamed" and verify signed PexPeerCard propagates to Bob
        let ren = core_a
            .set_display_name(ipc::SetDisplayNameRequest {
                display_name: "AliceRenamed".into(),
            })
            .await
            .unwrap();
        assert_eq!(ren.display_name, "AliceRenamed");

        let ren_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut bob_sees_new_name = false;
        while tokio::time::Instant::now() < ren_deadline {
            let peers_b = core_b.list_peers().await.unwrap();
            if peers_b.iter().any(|p| p.display_name == "AliceRenamed") {
                bob_sees_new_name = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        assert!(bob_sees_new_name, "Bob must receive Alice's renamed display_name via PEX gossip");

        // 2. Send a message + image from Alice, then Bob replies to it
        let tmp_img_dir = tempfile::tempdir().unwrap();
        let img_path = tmp_img_dir.path().join("shot.png");
        // Valid minimal 1x1 PNG bytes
        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
            0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&img_path, png_bytes).unwrap();

        let sent = core_a
            .send_message(ipc::SendMessageRequest {
                channel_id: "general".into(),
                body_text: "Look at this lap!".into(),
                local_image_path: img_path.to_string_lossy().into_owned(),
                ..Default::default()
            })
            .await
            .unwrap()
            .message
            .unwrap();
        assert!(sent.attachment_ready);
        assert_eq!(sent.attachment_mime, "image/png");
        assert!(Path::new(&sent.attachment_local_path).is_file());

        // Wait until Bob receives the message AND auto-fetches the image into Bob's image-cache!
        let img_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut bob_got_img = false;
        while tokio::time::Instant::now() < img_deadline {
            let list_b = core_b
                .list_messages(ipc::ListMessagesRequest {
                    channel_id: "general".into(),
                    ..Default::default()
                })
                .unwrap();
            if let Some(m) = list_b.messages.iter().find(|m| m.event_id == sent.event_id)
                && m.attachment_ready
                && !m.attachment_local_path.is_empty()
                && Path::new(&m.attachment_local_path).is_file()
            {
                assert_eq!(m.sender_name, "AliceRenamed");
                bob_got_img = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(bob_got_img, "Bob must auto-fetch Alice's image attachment and populate attachment_local_path");

        // Bob replies to Alice's message
        let reply = core_b
            .send_message(ipc::SendMessageRequest {
                channel_id: "general".into(),
                body_text: "Nice lap time!".into(),
                reply_to_event_id: sent.event_id.clone(),
                ..Default::default()
            })
            .await
            .unwrap()
            .message
            .unwrap();
        assert_eq!(reply.reply_to_event_id, sent.event_id);
        assert_eq!(reply.reply_to_sender, "AliceRenamed");
        assert_eq!(reply.reply_to_preview, "Look at this lap!");

        // 3. Forza real UDP packet received on Node A -> forwarded over encrypted media_transport to Node B!
        let probe = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let fz_port = probe.local_addr().unwrap().port();
        drop(probe);

        core_a
            .forza_action(ipc::ForzaActionRequest {
                action: "set_udp_ports".into(),
                udp_ports: vec![fz_port as u32],
                ..Default::default()
            })
            .await
            .unwrap();
        core_a
            .forza_action(ipc::ForzaActionRequest {
                action: "start_udp".into(),
                ..Default::default()
            })
            .await
            .unwrap();

        // Allow media_port_hello to settle
        tokio::time::sleep(Duration::from_millis(120)).await;

        let mut pkt = [0u8; 324];
        pkt[0..4].copy_from_slice(&1i32.to_le_bytes());
        pkt[8..12].copy_from_slice(&9000.0f32.to_le_bytes());
        pkt[16..20].copy_from_slice(&8100.0f32.to_le_bytes());
        pkt[212..216].copy_from_slice(&3781i32.to_le_bytes());
        pkt[216..220].copy_from_slice(&6i32.to_le_bytes());
        pkt[220..224].copy_from_slice(&975i32.to_le_bytes());
        pkt[244 + 12..244 + 16].copy_from_slice(&85.0f32.to_le_bytes());
        pkt[244 + 75] = 5;

        let tx = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        for _ in 0..5 {
            tx.send_to(&pkt, (Ipv4Addr::LOCALHOST, fz_port)).unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let fz_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut bob_got_forza = false;
        while tokio::time::Instant::now() < fz_deadline {
            let st_b = core_b
                .forza_action(ipc::ForzaActionRequest {
                    action: "get_state".into(),
                    ..Default::default()
                })
                .await
                .unwrap();
            if st_b.active && st_b.udp_packets_total >= 1 {
                bob_got_forza = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        assert!(
            bob_got_forza,
            "Node B must receive Node A's forwarded FH6 telemetry over media_transport UDP"
        );

        // 4. DeleteFile converges to Node B & cleans up chunks, and RemovePeer removes Bob from Alice.
        let files_before = core_a
            .list_files(ipc::ListFilesRequest {
                channel_id: String::new(),
            })
            .unwrap()
            .files;
        assert!(!files_before.is_empty());
        let fid_to_del = files_before[0].file_id.clone();
        let del_resp = core_a
            .delete_file(ipc::DeleteFileRequest {
                file_id: fid_to_del.clone(),
            })
            .await
            .unwrap();
        assert!(del_resp.deleted);
        assert!(del_resp.chunks_removed >= 1);

        let del_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut bob_file_gone = false;
        while tokio::time::Instant::now() < del_deadline {
            let files_b = core_b
                .list_files(ipc::ListFilesRequest {
                    channel_id: String::new(),
                })
                .unwrap()
                .files;
            if files_b.iter().all(|f| f.file_id != fid_to_del) {
                bob_file_gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        assert!(bob_file_gone, "DeleteFile tombstone must converge to Node B");

        let bob_id = core_b.local_node_id().unwrap().to_vec();
        let rm_resp = core_a
            .remove_peer(ipc::RemovePeerRequest { node_id: bob_id.clone() })
            .await
            .unwrap();
        assert!(rm_resp.removed);
        let peers_after = core_a.list_peers().await.unwrap();
        assert!(
            peers_after.iter().all(|p| p.node_id != bob_id),
            "Removed peer must disappear from Node A peer list"
        );

        core_a.shutdown().await;
        core_b.shutdown().await;
    }

    #[test]
    fn detects_magic_headers_including_jxl_heic_and_falls_back_cleanly() {
        assert_eq!(
            detect_mime_from_header(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("image/png")
        );
        assert_eq!(detect_mime_from_header(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(detect_mime_from_header(&[0xFF, 0x0A, 0x00, 0x00]), Some("image/jxl"));
        assert_eq!(
            detect_mime_from_header(&[0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A]),
            Some("image/jxl")
        );
        assert_eq!(
            detect_mime_from_header(b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00"),
            Some("image/heic")
        );
        assert_eq!(
            detect_mime_from_header(b"\x00\x00\x00\x18ftypmif1\x00\x00\x00\x00"),
            Some("image/heic")
        );
        assert_eq!(detect_mime_from_header(b"%PDF-1.7\n"), Some("application/pdf"));
        assert!(is_image_attachment("image/jxl", "photo.jxl"));
        assert!(is_image_attachment("image/heic", "photo.heic"));
        assert!(!is_image_attachment("application/pdf", "report.pdf"));
    }

    #[tokio::test]
    async fn rename_default_channel_and_merge_deleted_channel_fts5() {
        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "tester".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            ..Default::default()
        })
        .await
        .unwrap();

        // Rename default channel ("general") -> display name changes, channel_id stays "general"
        let ren = core
            .rename_channel(ipc::RenameChannelRequest {
                channel_id: "general".into(),
                name: "#大厅".into(),
            })
            .await
            .unwrap();
        let ch = ren.channel.unwrap();
        assert_eq!(ch.channel_id, "general");
        assert_eq!(ch.name, "大厅");

        // Default channel remains strictly non-deletable even after rename
        assert!(
            core.delete_channel(ipc::DeleteChannelRequest {
                channel_id: "general".into(),
                move_messages_to_general: false,
            })
            .await
            .is_err()
        );

        // Create a secondary channel, post a message, delete with merge -> lands in "general" & FTS5 searchable!
        core.create_channel(ipc::CreateChannelRequest {
            channel_id: "race-day".into(),
            name: "赛道讨论".into(),
            topic: String::new(),
        })
        .await
        .unwrap();
        core.send_message(ipc::SendMessageRequest {
            channel_id: "race-day".into(),
            body_text: "合并测试 纽博格林圈速记录".into(),
            ..Default::default()
        })
        .await
        .unwrap();

        let del = core
            .delete_channel(ipc::DeleteChannelRequest {
                channel_id: "race-day".into(),
                move_messages_to_general: true,
            })
            .await
            .unwrap();
        assert!(del.deleted);
        assert_eq!(del.affected_messages, 1);

        // Default channel should be listed first with renamed label
        let channels = core.list_channels().unwrap().channels;
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].channel_id, "general");
        assert_eq!(channels[0].name, "大厅");

        // FTS5 search inside "general" must find the merged message!
        let found = core
            .list_messages(ipc::ListMessagesRequest {
                channel_id: "general".into(),
                limit: 50,
                search_query: "纽博格林".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.messages.len(), 1);
        assert!(found.messages[0].body_text.contains("纽博格林圈速记录"));

        core.shutdown().await;
    }

    #[tokio::test]
    async fn send_and_list_multi_attachment_message_with_legacy_compat() {
        let tmp = tempfile::tempdir().unwrap();
        // Minimal valid 1x1 PNG bytes
        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A,
            0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
            0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89,
            0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T',
            0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
            0x0D, 0x0A, 0x2D, 0xB4,
            0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D',
            0xAE, 0x42, 0x60, 0x82,
        ];
        let p1 = tmp.path().join("shot1.png");
        let p2 = tmp.path().join("shot2.png");
        let p3 = tmp.path().join("report.pdf");
        std::fs::write(&p1, png_bytes).unwrap();
        let mut png2 = png_bytes.to_vec();
        png2.push(0x00); // distinct file_id
        std::fs::write(&p2, &png2).unwrap();
        std::fs::write(&p3, b"%PDF-1.7\nhello").unwrap();

        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "album-tester".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            ..Default::default()
        })
        .await
        .unwrap();

        let sent = core
            .send_message(ipc::SendMessageRequest {
                channel_id: "general".into(),
                body_text: "多图加文档测试".into(),
                local_attachment_paths: vec![
                    p1.to_string_lossy().into_owned(),
                    p2.to_string_lossy().into_owned(),
                    p3.to_string_lossy().into_owned(),
                ],
                ..Default::default()
            })
            .await
            .unwrap()
            .message
            .unwrap();

        assert_eq!(sent.attachments.len(), 3);
        assert!(sent.attachments[0].is_image);
        assert!(!sent.attachments[0].local_path.is_empty());
        assert!(sent.attachments[1].is_image);
        assert!(!sent.attachments[1].local_path.is_empty());
        assert!(!sent.attachments[2].is_image);
        assert_eq!(sent.attachments[2].mime, "application/pdf");
        // Legacy single-attachment fields stay populated from attachments[0]
        assert_eq!(sent.attachment_filename, "shot1.png");
        assert_eq!(sent.attachment_file_id, sent.attachments[0].file_id);

        let listed = core
            .list_messages(ipc::ListMessagesRequest {
                channel_id: "general".into(),
                limit: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(listed.messages.len(), 1);
        assert_eq!(listed.messages[0].attachments.len(), 3);
        assert!(listed.messages[0].attachments[0].is_image);
        assert!(listed.messages[0].attachments[1].is_image);
        assert!(!listed.messages[0].attachments[2].is_image);

        core.shutdown().await;
    }

    #[tokio::test]
    async fn custom_avatar_set_and_reset_keeps_files_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
            0xB0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ];
        let p = tmp.path().join("me.png");
        std::fs::write(&p, png_bytes).unwrap();

        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "avatar-node".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            ..Default::default()
        })
        .await
        .unwrap();

        let set_resp = core
            .set_avatar(ipc::SetAvatarRequest {
                local_image_path: p.to_string_lossy().into_owned(),
            })
            .await
            .unwrap();
        assert_eq!(set_resp.avatar_file_id.len(), 32);
        assert!(Path::new(&set_resp.avatar_local_path).is_file());

        // Avatars must NOT clutter the user's shared Files list
        let files = core
            .list_files(ipc::ListFilesRequest {
                channel_id: String::new(),
            })
            .unwrap();
        assert!(files.files.is_empty());

        let status = core.get_status(0).await.unwrap();
        assert_eq!(status.avatar_file_id, set_resp.avatar_file_id);
        assert!(!status.avatar_local_path.is_empty());

        // Reset to default initial avatar
        let cleared = core
            .set_avatar(ipc::SetAvatarRequest {
                local_image_path: String::new(),
            })
            .await
            .unwrap();
        assert!(cleared.avatar_file_id.is_empty());
        assert!(cleared.avatar_local_path.is_empty());

        core.shutdown().await;
    }

    #[tokio::test]
    async fn viewer_disconnect_stops_watching_and_notifies() {
        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "watch-reset-node".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            ..Default::default()
        })
        .await
        .unwrap();

        let mut ev_rx = core.subscribe_events();
        let w = core
            .screen_share_action(ipc::ScreenShareActionRequest {
                action: "watch".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(w.watching);

        core.on_last_viewer_disconnected().await;
        let st = core
            .screen_share_action(ipc::ScreenShareActionRequest {
                action: "status".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(!st.watching);

        let mut saw_stop = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await
                && let Some(event::Payload::MediaTelemetry(t)) = ev.payload
                && !t.screen_watching
            {
                saw_stop = true;
                break;
            }
        }
        assert!(saw_stop, "viewer disconnect must emit idle MediaTelemetryEvent");

        core.shutdown().await;
    }
}

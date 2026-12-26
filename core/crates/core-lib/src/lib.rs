use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use thiserror::Error;
use tokio::sync::broadcast;
use wireloom_audio::{FrameDuration, VoiceConfig, VoiceEngine, VoiceError};
use wireloom_chunks::{ChunkError, ChunkStore, DEFAULT_LIGHT_NODE_CACHE_BYTES};
use wireloom_crypto::{
    ClusterSecret, CryptoError, INVITE_VERSION, NodeId, decode_and_verify_invite, encode_invite,
    now_unix_ms,
};
use wireloom_net::{
    AdapterInfo, AdapterKind, AdapterSettings, LivePeerSnapshot, MediaTransport,
    MediaTransportConfig, MediaTransportError, MeshConfig, MeshEngine, MeshError, MeshEvent,
    PeerConnState, enumerate_system_adapters, resolve_bind_targets, select_primary_wireguard,
};
use wireloom_proto::ipc::v1::{
    self as ipc, ErrorInfo, Event, Request, Response, event, request, response,
};
use wireloom_proto::wire::v1::{InvitePayload, MediaSessionControl, WireNodeRole};
use wireloom_store::{CoreStore, FileStatusSummary, StoreError, StoredChannel, StoredMessage};

pub const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");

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
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            data_dir: None,
            in_memory: false,
            display_name: default_hostname(),
            role: WireNodeRole::Full,
            listen_port: 41900,
            bind_ip_override: None,
            mtu_override: None,
            wg_cidrs: Vec::new(),
            proxy_cidrs: Vec::new(),
            advertise_endpoints: Vec::new(),
            capabilities_bits: capabilities::FULL_REPLICA
                | capabilities::HEADLESS_CLI
                | capabilities::AUDIO_OPUS,
            target_replication_factor: 2,
            light_node_cache_bytes: DEFAULT_LIGHT_NODE_CACHE_BYTES,
            voice_frame_ms: 20,
            voice_virtual_io: false,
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

#[derive(Clone)]
pub struct WireLoomCore {
    store: CoreStore,
    chunks: ChunkStore,
    mesh: MeshEngine,
    media_transport: MediaTransport,
    voice: VoiceEngine,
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
        let primary_bind = select_primary_wireguard(&adapters, &settings)
            .cloned()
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
                heartbeat_interval: Duration::from_secs(5),
                reconnect_base_delay: Duration::from_millis(400),
                target_replication_factor: config.target_replication_factor,
                replication_interval: Duration::from_secs(2),
            },
        )
        .await?;

        let bound_addr = mesh.local_addr().ok();
        let initial_eps = if !config.advertise_endpoints.is_empty() {
            config.advertise_endpoints.clone()
        } else if local_state.advertised_endpoints.is_empty() {
            bound_addr.map(|a| vec![a.to_string()]).unwrap_or_default()
        } else {
            Vec::new()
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

        let (events_tx, _) = broadcast::channel(512);
        let event_seq = Arc::new(AtomicU64::new(1));

        let core = Self {
            store,
            chunks,
            mesh,
            media_transport,
            voice,
            adapter_settings: Arc::new(RwLock::new(settings)),
            adapters_cache: Arc::new(RwLock::new(adapters)),
            events_tx,
            event_seq,
            light_node_cache_bytes: config.light_node_cache_bytes,
            _ephemeral_chunks_dir: ephemeral_dir,
        };

        core.spawn_mesh_event_bridge();
        core.spawn_voice_telemetry_bridge();
        Ok(core)
    }

    fn spawn_voice_telemetry_bridge(&self) {
        let mut rx = self.voice.subscribe_telemetry();
        let core = self.clone();
        tokio::spawn(async move {
            while let Ok(snap) = rx.recv().await {
                core.emit_event(event::Payload::MediaTelemetry(ipc::MediaTelemetryEvent {
                    video_bitrate_kbps: 0,
                    video_fps: 0.0,
                    rtt_ms: snap.rtt_ms,
                    effective_mtu: snap.effective_mtu,
                    packet_loss_percent: snap.packet_loss_percent,
                    fec_overhead_percent: 0.0,
                    voice_level_db: snap.voice_level_db,
                    zero_copy_active: false,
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
        }
    }

    fn spawn_mesh_event_bridge(&self) {
        let mut rx = self.mesh.subscribe();
        let core = self.clone();
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    MeshEvent::PeerPresenceChanged(snap) => {
                        match snap.state {
                            PeerConnState::Offline => {
                                core.voice.remove_peer(&snap.node_id);
                            }
                            PeerConnState::Online => {
                                let vst = core.voice.status();
                                if vst.active {
                                    let ctrl = core.build_voice_control("voice_join", &vst.room_id);
                                    let _ = core.mesh.send_media_control(snap.node_id, ctrl).await;
                                }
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
                    MeshEvent::OpLogSynced { message_ids, .. } => {
                        for mid in message_ids {
                            if let Ok(Some(msg)) = core.store.get_message(&mid) {
                                core.emit_event(event::Payload::ChatMessageReceived(
                                    ipc::ChatMessageReceived {
                                        message: Some(message_to_proto(&msg, true)),
                                    },
                                ));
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
                        let room = if control.room_id.trim().is_empty() {
                            "general".to_string()
                        } else {
                            control.room_id.clone()
                        };
                        match control.action.as_str() {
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
                            _ => {}
                        }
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

    pub async fn shutdown(&self) {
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

        let selected = resolve_bind_targets(&adapters, &settings, false);
        let selected_ids: std::collections::HashSet<&str> =
            selected.iter().map(|a| a.id.as_str()).collect();

        adapters
            .iter()
            .map(|a| a.to_proto(selected_ids.contains(a.id.as_str()), settings.mtu_override))
            .collect()
    }

    pub async fn list_peers(&self) -> Result<Vec<ipc::PeerInfo>, CoreError> {
        let local = self.store.load_local_state()?;
        let stored_peers = self.store.list_peers()?;
        let live = self.mesh.live_peer_snapshots().await;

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
        });

        for p in stored_peers {
            let snap = live.get(&p.node_id);
            out.push(peer_to_proto(&p, snap));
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

        let peer_proto = peer_to_proto(&stored, None);
        self.emit_event(event::Payload::PeerBookUpdated(ipc::PeerBookUpdated {
            peer: Some(peer_proto.clone()),
            reason: "manual".to_string(),
        }));

        Ok(ipc::AddPeerResponse {
            peer: Some(peer_proto),
        })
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

    // --- M2 Chat & OpLog Methods ---

    pub async fn create_channel(
        &self,
        req: ipc::CreateChannelRequest,
    ) -> Result<ipc::CreateChannelResponse, CoreError> {
        let (entry, ch) =
            self.store
                .append_create_channel(&req.channel_id, &req.name, &req.topic)?;
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;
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

    pub async fn send_message(
        &self,
        req: ipc::SendMessageRequest,
    ) -> Result<ipc::SendMessageResponse, CoreError> {
        let att = parse_opt_32(&req.attachment_file_id)?;
        let (entry, msg) = self
            .store
            .append_send_message(&req.channel_id, &req.body_text, att)?;
        let synced = !self.mesh.live_peer_snapshots().await.is_empty();
        self.mesh.broadcast_oplog_entries(vec![entry], None).await;

        let proto = message_to_proto(&msg, synced);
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

        let proto = msg_opt.map(|m| message_to_proto(&m, synced));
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

        if let Ok(Some(msg)) = self.store.get_message(&target) {
            self.emit_event(event::Payload::ChatMessageReceived(
                ipc::ChatMessageReceived {
                    message: Some(message_to_proto(&msg, synced)),
                },
            ));
        }
        Ok(ipc::DeleteMessageResponse { deleted: true })
    }

    pub fn list_messages(
        &self,
        req: ipc::ListMessagesRequest,
    ) -> Result<ipc::ListMessagesResponse, CoreError> {
        let msgs = self
            .store
            .list_messages(&req.channel_id, req.limit, &req.search_query)?
            .iter()
            .map(|m| message_to_proto(m, true))
            .collect();
        Ok(ipc::ListMessagesResponse { messages: msgs })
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
            "status" => self.voice.status(),
            other => {
                return Err(CoreError::InvalidArgument(format!(
                    "unsupported voice action '{other}' (expected join|leave|mute|unmute|toggle_mute|toggle_join|status)"
                )));
            }
        };

        Ok(ipc::VoiceActionResponse {
            active: status.active,
            muted: status.muted,
        })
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

            // M2 Chat & OpLog
            request::Payload::CreateChannel(r) => self
                .create_channel(r)
                .await
                .map(response::Payload::CreateChannel),
            request::Payload::ListChannels(_) => {
                self.list_channels().map(response::Payload::ListChannels)
            }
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

            // M4 Low-Latency Opus Voice + AEC3/NS/AGC2 + P0 QoS
            request::Payload::VoiceAction(r) => self
                .voice_action(r)
                .await
                .map(response::Payload::VoiceAction),

            // M5 Screen Share
            request::Payload::ScreenShareAction(_) => {
                return err_response("UNIMPLEMENTED", "screen share scheduled for M5 milestone");
            }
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
        Ok(peer_to_proto(&stored, snap))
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

fn message_to_proto(msg: &StoredMessage, synced: bool) -> ipc::ChatMessage {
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
    }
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
                muted: false
            }))
        ));

        let join_b = core_b
            .handle_request(
                Request {
                    payload: Some(request::Payload::VoiceAction(ipc::VoiceActionRequest {
                        action: "join".into(),
                        room_id: "general".into(),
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
            })
            .await
            .unwrap();
        assert!(muted_resp.active && muted_resp.muted);

        let leave_resp = core_a
            .voice_action(ipc::VoiceActionRequest {
                action: "leave".into(),
                room_id: "general".into(),
            })
            .await
            .unwrap();
        assert!(!leave_resp.active && !leave_resp.muted);

        core_a.shutdown().await;
        core_b.shutdown().await;
    }
}

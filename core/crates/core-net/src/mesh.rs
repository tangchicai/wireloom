use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use rustls::pki_types::CertificateDer;
use thiserror::Error;
use tokio::sync::{Mutex, Notify, broadcast, mpsc};
use tokio::task::JoinSet;
use tracing::{debug, info, warn};
use wireloom_chunks::{ChunkError, ChunkStore};
use wireloom_crypto::{
    CryptoError, NodeId, encode_hex, extract_node_id_from_cert_der, now_unix_ms, verify_peer_card,
};
use wireloom_proto::wire::v1::{
    ClusterAuthAck, ClusterAuthHello, EndpointUpdateGossip, HaveChunks, MediaSessionControl,
    OpLogBatch, OpLogWireEntry, PexPeerCard, PexSync, PresencePing, PresencePong,
    VectorClockEntry, VectorClockExchange, WireFrame, WireNodeRole, wire_frame,
};
use wireloom_proto::{WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR};
use wireloom_store::{CoreStore, PeerUpsertOutcome, StoreError, StoredChunkRef};

use crate::adapter::{AdapterKind, DEFAULT_WIREGUARD_MTU};
use crate::framing::{
    read_wire_frame, read_wire_frame_with_buf, write_wire_frame, write_wire_frame_with_buf,
};
use crate::socket_bind::bind_udp_socket;
use crate::tls::build_quic_configs;

const EXPORTER_LABEL: &[u8] = b"wireloom-cluster-auth-v1";
const MAX_GOSSIP_HOPS: u32 = 4;
const OPLOG_BATCH_LIMIT: usize = 256;
const HAVE_CHUNKS_BATCH_SIZE: usize = 512;
const DATA_STREAM_TAG_GET_CHUNK: u8 = 0x01;
const MAX_CHUNK_WIRE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IN_FLIGHT_PER_PEER: usize = 4;

#[derive(Debug, Error)]
pub enum MeshError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("crypto error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("chunk error: {0}")]
    Chunk(#[from] ChunkError),
    #[error("quic connect error: {0}")]
    QuicConnect(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("chunk transfer error: {0}")]
    Transfer(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerConnState {
    Offline,
    Connecting,
    Online,
}

#[derive(Clone, Debug)]
pub struct LivePeerSnapshot {
    pub node_id: NodeId,
    pub state: PeerConnState,
    pub active_endpoint: String,
    pub rtt_ms: u32,
    pub link_kind: AdapterKind,
    pub effective_mtu: u32,
    pub capabilities_bits: u64,
    pub last_seen_ms: u64,
}

#[derive(Clone, Debug)]
pub struct FetchSummary {
    pub file_id: [u8; 32],
    pub chunks_fetched: u32,
    pub total_chunks: u32,
    pub sources_used: HashSet<NodeId>,
}

#[derive(Clone, Debug)]
pub enum MeshEvent {
    PeerPresenceChanged(LivePeerSnapshot),
    PeerBookUpdated {
        node_id: NodeId,
        reason: String,
    },
    OpLogSynced {
        message_ids: Vec<[u8; 32]>,
        file_ids: Vec<[u8; 32]>,
    },
    ChunkTransferProgress {
        file_id: [u8; 32],
        completed_chunks: u32,
        total_chunks: u32,
        bytes_per_sec: u64,
        active_sources: u32,
    },
    MediaControlReceived {
        peer_id: NodeId,
        peer_remote_addr: SocketAddr,
        control: MediaSessionControl,
    },
    GameWireReceived {
        peer_id: NodeId,
        packet: wireloom_proto::wire::v1::GameWirePacket,
    },
}

#[derive(Clone, Debug)]
pub struct MeshConfig {
    pub bind_ip: Ipv4Addr,
    pub listen_port: u16,
    pub bind_interface_index: Option<u32>,
    pub bind_interface_name: Option<String>,
    pub bind_link_kind: AdapterKind,
    pub local_mtu: u32,
    pub heartbeat_interval: Duration,
    pub reconnect_base_delay: Duration,
    /// Target cluster replication factor for Full Nodes (default 2; Light Nodes ignore auto-replication).
    pub target_replication_factor: u32,
    pub replication_interval: Duration,
}

impl Default for MeshConfig {
    fn default() -> Self {
        Self {
            bind_ip: Ipv4Addr::UNSPECIFIED,
            listen_port: 14900,
            bind_interface_index: None,
            bind_interface_name: None,
            bind_link_kind: AdapterKind::WireGuardTun,
            local_mtu: DEFAULT_WIREGUARD_MTU,
            heartbeat_interval: Duration::from_secs(15),
            reconnect_base_delay: Duration::from_millis(400),
            target_replication_factor: 2,
            replication_interval: Duration::from_secs(2),
        }
    }
}

struct ChunkFetchOutcome {
    chunk_ref: StoredChunkRef,
    peer_id: NodeId,
    failed_peers: HashSet<NodeId>,
    result: Result<Vec<u8>, MeshError>,
}

struct ActiveSession {
    conn: quinn::Connection,
    tx: mpsc::Sender<WireFrame>,
    snapshot: LivePeerSnapshot,
    connected_at: Instant,
}

struct MeshShared {
    local_node_id: NodeId,
    local_capabilities_bits: AtomicU64,
    store: CoreStore,
    chunks: ChunkStore,
    endpoint: RwLock<quinn::Endpoint>,
    client_config: quinn::ClientConfig,
    server_config: quinn::ServerConfig,
    config: RwLock<MeshConfig>,
    sessions: Mutex<HashMap<NodeId, ActiveSession>>,
    connecting: Mutex<HashMap<NodeId, ()>>,
    dial_notify: Notify,
    replicate_notify: Notify,
    events_tx: broadcast::Sender<MeshEvent>,
    shutdown: Notify,
}

#[derive(Clone)]
pub struct MeshEngine {
    shared: Arc<MeshShared>,
}

impl MeshEngine {
    pub async fn start(
        store: CoreStore,
        chunks: ChunkStore,
        config: MeshConfig,
    ) -> Result<Self, MeshError> {
        let local_state = store.load_local_state()?;
        let (server_config, client_config) = build_quic_configs(&local_state.identity)?;

        let udp = bind_udp_socket(
            config.bind_ip,
            config.listen_port,
            config.bind_interface_index,
            config.bind_interface_name.as_deref(),
            true,
        )?;
        let runtime = quinn::default_runtime()
            .ok_or_else(|| std::io::Error::other("no async runtime for quinn"))?;
        let mut endpoint = quinn::Endpoint::new(
            quinn::EndpointConfig::default(),
            Some(server_config.clone()),
            udp,
            runtime,
        )?;
        endpoint.set_default_client_config(client_config.clone());

        let (events_tx, _) = broadcast::channel(512);
        let shared = Arc::new(MeshShared {
            local_node_id: local_state.identity.node_id(),
            local_capabilities_bits: AtomicU64::new(local_state.capabilities_bits),
            store,
            chunks,
            endpoint: RwLock::new(endpoint),
            client_config,
            server_config,
            config: RwLock::new(config),
            sessions: Mutex::new(HashMap::new()),
            connecting: Mutex::new(HashMap::new()),
            dial_notify: Notify::new(),
            replicate_notify: Notify::new(),
            events_tx,
            shutdown: Notify::new(),
        });

        let engine = Self {
            shared: shared.clone(),
        };

        spawn_accept_loop(shared.clone());
        tokio::spawn(reconnect_loop(shared.clone()));
        tokio::spawn(replication_loop(engine.clone()));

        Ok(engine)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<MeshEvent> {
        self.shared.events_tx.subscribe()
    }

    pub fn chunks(&self) -> &ChunkStore {
        &self.shared.chunks
    }

    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.shared
            .endpoint
            .read()
            .expect("endpoint rwlock")
            .local_addr()
    }

    pub fn local_mtu(&self) -> u32 {
        self.shared.config.read().expect("config rwlock").local_mtu
    }

    pub fn bind_info(&self) -> (Ipv4Addr, Option<u32>, Option<String>, u32) {
        let cfg = self.shared.config.read().expect("config rwlock");
        (
            cfg.bind_ip,
            cfg.bind_interface_index,
            cfg.bind_interface_name.clone(),
            cfg.local_mtu,
        )
    }

    /// Sends a `MediaSessionControl` message over the authenticated QUIC control stream to one peer.
    pub async fn send_media_control(&self, peer_id: NodeId, control: MediaSessionControl) -> bool {
        let tx_opt = {
            let sessions = self.shared.sessions.lock().await;
            sessions.get(&peer_id).map(|s| s.tx.clone())
        };
        if let Some(tx) = tx_opt {
            tx.send(WireFrame {
                body: Some(wire_frame::Body::MediaControl(control)),
            })
            .await
            .is_ok()
        } else {
            false
        }
    }

    /// Broadcasts a `MediaSessionControl` message to all currently online peers.
    pub async fn broadcast_media_control(&self, control: MediaSessionControl) {
        let frame = WireFrame {
            body: Some(wire_frame::Body::MediaControl(control)),
        };
        broadcast_frame(&self.shared, frame, None).await;
    }

    /// Sends a `GameWirePacket` message over the authenticated QUIC control stream to one peer.
    pub async fn send_game_wire(
        &self,
        peer_id: NodeId,
        packet: wireloom_proto::wire::v1::GameWirePacket,
    ) -> bool {
        let tx_opt = {
            let sessions = self.shared.sessions.lock().await;
            sessions.get(&peer_id).map(|s| s.tx.clone())
        };
        if let Some(tx) = tx_opt {
            tx.send(WireFrame {
                body: Some(wire_frame::Body::GameWire(packet)),
            })
            .await
            .is_ok()
        } else {
            false
        }
    }

    /// Broadcasts a `GameWirePacket` message to all currently online peers.
    pub async fn broadcast_game_wire(&self, packet: wireloom_proto::wire::v1::GameWirePacket) {
        let frame = WireFrame {
            body: Some(wire_frame::Body::GameWire(packet)),
        };
        broadcast_frame(&self.shared, frame, None).await;
    }

    /// Returns the currently active remote `SocketAddr` for each online peer.
    pub async fn online_peer_addrs(&self) -> HashMap<NodeId, SocketAddr> {
        let sessions = self.shared.sessions.lock().await;
        sessions
            .iter()
            .map(|(&id, s)| (id, s.conn.remote_address()))
            .collect()
    }

    pub fn trigger_reconnect(&self) {
        self.shared.dial_notify.notify_waiters();
    }

    pub fn trigger_replication(&self) {
        self.shared.replicate_notify.notify_waiters();
    }

    pub async fn live_peer_snapshots(&self) -> HashMap<NodeId, LivePeerSnapshot> {
        let sessions = self.shared.sessions.lock().await;
        let connecting = self.shared.connecting.lock().await;
        let mut out = HashMap::new();
        for (&id, sess) in sessions.iter() {
            out.insert(id, sess.snapshot.clone());
        }
        for &id in connecting.keys() {
            out.entry(id).or_insert(LivePeerSnapshot {
                node_id: id,
                state: PeerConnState::Connecting,
                active_endpoint: String::new(),
                rtt_ms: 0,
                link_kind: AdapterKind::Other,
                effective_mtu: 0,
                capabilities_bits: 0,
                last_seen_ms: 0,
            });
        }
        out
    }

    /// Rebinds the QUIC UDP endpoint (e.g., after a WireGuard IP change) and broadcasts a signed
    /// `EndpointUpdateGossip` so the entire cluster refreshes this node's address automatically.
    pub async fn rebind_and_announce(
        &self,
        new_bind_ip: Ipv4Addr,
        new_port: u16,
        new_advertised_endpoints: Vec<String>,
    ) -> Result<(SocketAddr, u64), MeshError> {
        let (cfg_idx, cfg_name, cfg_kind, cfg_mtu) = {
            let cfg = self.shared.config.read().expect("config rwlock");
            (
                cfg.bind_interface_index,
                cfg.bind_interface_name.clone(),
                cfg.bind_link_kind,
                cfg.local_mtu,
            )
        };
        self.rebind_interface_and_announce(
            new_bind_ip,
            new_port,
            cfg_idx,
            cfg_name,
            cfg_kind,
            cfg_mtu,
            new_advertised_endpoints,
        )
        .await
    }

    /// Rebinds the QUIC UDP endpoint onto a different network interface / IPv4 address without
    /// restarting the daemon, then broadcasts a signed `EndpointUpdateGossip` to the cluster.
    #[allow(clippy::too_many_arguments)]
    pub async fn rebind_interface_and_announce(
        &self,
        new_bind_ip: Ipv4Addr,
        new_port: u16,
        new_interface_index: Option<u32>,
        new_interface_name: Option<String>,
        new_link_kind: AdapterKind,
        new_mtu: u32,
        new_advertised_endpoints: Vec<String>,
    ) -> Result<(SocketAddr, u64), MeshError> {
        let udp = bind_udp_socket(
            new_bind_ip,
            new_port,
            new_interface_index,
            new_interface_name.as_deref(),
            true,
        )?;
        let runtime = quinn::default_runtime()
            .ok_or_else(|| std::io::Error::other("no async runtime for quinn"))?;
        let mut new_ep = quinn::Endpoint::new(
            quinn::EndpointConfig::default(),
            Some(self.shared.server_config.clone()),
            udp,
            runtime,
        )?;
        new_ep.set_default_client_config(self.shared.client_config.clone());
        let bound_addr = new_ep.local_addr()?;

        {
            let mut cfg = self.shared.config.write().expect("config rwlock");
            cfg.bind_ip = new_bind_ip;
            cfg.listen_port = bound_addr.port();
            cfg.bind_interface_index = new_interface_index;
            cfg.bind_interface_name = new_interface_name;
            cfg.bind_link_kind = new_link_kind;
            cfg.local_mtu = new_mtu;
        }

        {
            let mut sessions = self.shared.sessions.lock().await;
            for (_, sess) in sessions.drain() {
                sess.conn.close(0u32.into(), b"endpoint_rebind");
            }
        }
        {
            let mut ep_guard = self.shared.endpoint.write().expect("endpoint rwlock");
            ep_guard.close(0u32.into(), b"rebind");
            *ep_guard = new_ep;
        }
        spawn_accept_loop(self.shared.clone());

        let endpoints = if new_advertised_endpoints.is_empty() {
            vec![bound_addr.to_string()]
        } else {
            new_advertised_endpoints
        };
        let (state, card) = self.shared.store.bump_local_endpoints(endpoints)?;
        self.broadcast_endpoint_update(card, 0, None).await;
        self.trigger_reconnect();
        Ok((bound_addr, state.endpoint_seq))
    }

    pub async fn broadcast_endpoint_update(
        &self,
        card: PexPeerCard,
        hop_count: u32,
        exclude_peer: Option<NodeId>,
    ) {
        let frame = WireFrame {
            body: Some(wire_frame::Body::EndpointUpdate(EndpointUpdateGossip {
                card: Some(card),
                hop_count,
            })),
        };
        broadcast_frame(&self.shared, frame, exclude_peer).await;
    }

    /// Pushes newly written local OpLog entries immediately to all online peers.
    pub async fn broadcast_oplog_entries(
        &self,
        entries: Vec<OpLogWireEntry>,
        exclude_peer: Option<NodeId>,
    ) {
        if entries.is_empty() {
            return;
        }
        let frame = WireFrame {
            body: Some(wire_frame::Body::OplogBatch(OpLogBatch {
                entries,
                has_more: false,
            })),
        };
        broadcast_frame(&self.shared, frame, exclude_peer).await;
    }

    /// Announces newly acquired content-addressed chunk hashes to all online peers.
    pub async fn broadcast_have_chunks(&self, chunk_hashes: &[[u8; 32]]) {
        if chunk_hashes.is_empty() {
            return;
        }
        for batch in chunk_hashes.chunks(HAVE_CHUNKS_BATCH_SIZE) {
            let frame = WireFrame {
                body: Some(wire_frame::Body::HaveChunks(HaveChunks {
                    chunk_hashes: batch.iter().map(|h| h.to_vec()).collect(),
                })),
            };
            broadcast_frame(&self.shared, frame, None).await;
        }
    }

    /// Multi-source concurrent chunk fetcher with BLAKE3 integrity verification and automatic resume.
    /// Already-present chunks in local `ChunkStore` are skipped automatically.
    pub async fn fetch_file_chunks(
        &self,
        file_id: [u8; 32],
        pinned: bool,
    ) -> Result<FetchSummary, MeshError> {
        let manifest = self
            .shared
            .store
            .get_file_manifest(&file_id)?
            .ok_or_else(|| MeshError::Chunk(ChunkError::ManifestNotFound(encode_hex(&file_id))))?;

        let total_chunks = manifest.chunks.len() as u32;
        let missing = self.shared.store.list_missing_chunks_for_file(&file_id)?;
        if missing.is_empty() {
            return Ok(FetchSummary {
                file_id,
                chunks_fetched: 0,
                total_chunks,
                sources_used: HashSet::new(),
            });
        }

        // Snapshot currently online peer connections and RTTs
        let online_peers: HashMap<NodeId, (quinn::Connection, u32)> = {
            let sessions = self.shared.sessions.lock().await;
            sessions
                .iter()
                .map(|(&id, s)| (id, (s.conn.clone(), s.snapshot.rtt_ms)))
                .collect()
        };
        if online_peers.is_empty() {
            return Err(MeshError::Transfer("no online peers available".into()));
        }

        // Deduplicate missing chunks by chunk_hash (if file contains duplicate blocks, fetch once!)
        let mut unique_missing: Vec<StoredChunkRef> = Vec::new();
        let mut seen_hashes = HashSet::new();
        for ch in missing {
            if seen_hashes.insert(ch.chunk_hash) {
                unique_missing.push(ch);
            }
        }

        let start_time = Instant::now();
        let mut bytes_transferred = 0u64;
        let mut chunks_fetched = 0u32;
        let mut sources_used: HashSet<NodeId> = HashSet::new();

        // Scheduler state: work queue + per-peer in-flight & total assignment counts for multi-source load balancing
        let mut work_queue: VecDeque<(StoredChunkRef, HashSet<NodeId>)> = unique_missing
            .into_iter()
            .map(|c| (c, HashSet::new()))
            .collect();
        let mut in_flight: HashMap<NodeId, usize> = HashMap::new();
        let mut assigned_total: HashMap<NodeId, usize> = HashMap::new();
        let mut join_set: JoinSet<ChunkFetchOutcome> = JoinSet::new();

        loop {
            // Dispatch ready chunks across eligible online holders up to per-peer concurrency cap
            let mut deferred = VecDeque::new();
            while let Some((chunk_ref, failed_peers)) = work_queue.pop_front() {
                let mut holders = self
                    .shared
                    .store
                    .get_holders_for_chunk(&chunk_ref.chunk_hash)?;
                // Fallback: if holder announcement hasn't arrived yet, try manifest origin if online
                if holders.is_empty()
                    && online_peers.contains_key(&manifest.origin_node_id)
                    && manifest.origin_node_id != self.shared.local_node_id
                {
                    holders.push(manifest.origin_node_id);
                }

                let mut candidates: Vec<(NodeId, usize, usize, u32)> = holders
                    .into_iter()
                    .filter(|id| {
                        *id != self.shared.local_node_id
                            && online_peers.contains_key(id)
                            && !failed_peers.contains(id)
                    })
                    .filter_map(|id| {
                        let (_, rtt) = online_peers.get(&id)?;
                        let cur_in_flight = *in_flight.get(&id).unwrap_or(&0);
                        let cur_assigned = *assigned_total.get(&id).unwrap_or(&0);
                        Some((id, cur_in_flight, cur_assigned, *rtt))
                    })
                    .collect();

                if candidates.is_empty() {
                    return Err(MeshError::Transfer(format!(
                        "no remaining online source holds chunk {}",
                        encode_hex(&chunk_ref.chunk_hash)
                    )));
                }

                // Choose holder with capacity minimizing (in_flight, assigned_total, rtt)
                candidates.sort_by_key(|&(_, infl, assgn, rtt)| (infl, assgn, rtt));
                if let Some(&(peer_id, cur_infl, _, _)) = candidates
                    .iter()
                    .find(|&&(_, infl, _, _)| infl < MAX_IN_FLIGHT_PER_PEER)
                {
                    let (conn, _) = online_peers[&peer_id].clone();
                    in_flight.insert(peer_id, cur_infl + 1);
                    *assigned_total.entry(peer_id).or_insert(0) += 1;
                    let hash = chunk_ref.chunk_hash;
                    join_set.spawn(async move {
                        let result = fetch_single_chunk_from_peer(&conn, hash).await;
                        ChunkFetchOutcome {
                            chunk_ref,
                            peer_id,
                            failed_peers,
                            result,
                        }
                    });
                } else {
                    // All eligible peers currently saturated; wait for an in-flight chunk to complete
                    deferred.push_back((chunk_ref, failed_peers));
                }
            }
            work_queue = deferred;

            let Some(joined) = join_set.join_next().await else {
                break;
            };
            let ChunkFetchOutcome {
                chunk_ref,
                peer_id,
                mut failed_peers,
                result: res,
            } = joined.map_err(|e| MeshError::Transfer(format!("worker join failed: {e}")))?;
            if let Some(c) = in_flight.get_mut(&peer_id) {
                *c = c.saturating_sub(1);
            }

            match res {
                Ok(bytes) => {
                    let chunks_store = self.shared.chunks.clone();
                    let hash = chunk_ref.chunk_hash;
                    let len = bytes.len() as u64;
                    let write_res = tokio::task::spawn_blocking(move || {
                        chunks_store.write_verified_chunk(&hash, &bytes, pinned)
                    })
                    .await
                    .map_err(|e| MeshError::Transfer(e.to_string()))?;

                    match write_res {
                        Ok(_) => {
                            chunks_fetched += 1;
                            bytes_transferred += len;
                            sources_used.insert(peer_id);
                            self.broadcast_have_chunks(&[hash]).await;

                            let completed_now = total_chunks.saturating_sub(
                                self.shared
                                    .store
                                    .list_missing_chunks_for_file(&file_id)?
                                    .len() as u32,
                            );
                            let elapsed = start_time.elapsed().as_secs_f64().max(0.001);
                            let bps = (bytes_transferred as f64 / elapsed) as u64;
                            let _ = self
                                .shared
                                .events_tx
                                .send(MeshEvent::ChunkTransferProgress {
                                    file_id,
                                    completed_chunks: completed_now,
                                    total_chunks,
                                    bytes_per_sec: bps,
                                    active_sources: sources_used.len() as u32,
                                });
                        }
                        Err(e) => {
                            warn!(
                                "chunk {} from {} failed local verification: {}",
                                encode_hex(&hash),
                                peer_id,
                                e
                            );
                            failed_peers.insert(peer_id);
                            work_queue.push_back((chunk_ref, failed_peers));
                        }
                    }
                }
                Err(e) => {
                    warn!(
                        "chunk {} fetch from {} failed: {}",
                        encode_hex(&chunk_ref.chunk_hash),
                        peer_id,
                        e
                    );
                    failed_peers.insert(peer_id);
                    work_queue.push_back((chunk_ref, failed_peers));
                }
            }
        }

        Ok(FetchSummary {
            file_id,
            chunks_fetched,
            total_chunks,
            sources_used,
        })
    }

    /// Immediately closes any active QUIC session to `node_id` so a removed peer stops communicating.
    pub async fn disconnect_peer(&self, node_id: &NodeId) {
        let mut sessions = self.shared.sessions.lock().await;
        if let Some(sess) = sessions.remove(node_id) {
            sess.conn.close(0u32.into(), b"peer removed");
        }
    }

    pub async fn shutdown(&self) {
        self.shared.shutdown.notify_waiters();
        let mut sessions = self.shared.sessions.lock().await;
        for (_, sess) in sessions.drain() {
            sess.conn.close(0u32.into(), b"shutdown");
        }
        let ep = self
            .shared
            .endpoint
            .read()
            .expect("endpoint rwlock")
            .clone();
        ep.close(0u32.into(), b"shutdown");
    }
}

async fn replication_loop(engine: MeshEngine) {
    let mut deferred_backoff = Duration::ZERO;
    loop {
        let (target_rf, base_interval) = {
            let cfg = engine.shared.config.read().expect("config rwlock");
            (cfg.target_replication_factor, cfg.replication_interval)
        };

        let mut has_deferred_work = false;
        if target_rf >= 2
            && let Ok(local) = engine.shared.store.load_local_state()
            && local.role == WireNodeRole::Full
            && local.cluster_secret.is_some()
            && let Ok(files) = engine.shared.store.list_under_replicated_files(target_rf)
        {
            for fid in files {
                match engine.fetch_file_chunks(fid, true).await {
                    Ok(summary) if summary.chunks_fetched > 0 => {
                        info!(
                            "RF={} background replicated {} chunks of file {} from {} source(s)",
                            target_rf,
                            summary.chunks_fetched,
                            encode_hex(&fid)[..12].to_string(),
                            summary.sources_used.len()
                        );
                    }
                    Ok(_) => {}
                    Err(e) => {
                        has_deferred_work = true;
                        debug!(
                            "background replication deferred for {}: {}",
                            encode_hex(&fid),
                            e
                        );
                    }
                }
            }
        }

        // Zero-idle CPU: when all files satisfy RF (or none exist), park indefinitely until
        // a new OpLog file manifest, HaveChunks, or online peer wakes us via `replicate_notify`.
        if has_deferred_work {
            deferred_backoff = if deferred_backoff.is_zero() {
                base_interval.max(Duration::from_millis(500))
            } else {
                (deferred_backoff * 2).min(Duration::from_secs(30))
            };
            tokio::select! {
                _ = engine.shared.replicate_notify.notified() => {
                    deferred_backoff = Duration::ZERO;
                }
                _ = tokio::time::sleep(deferred_backoff) => {}
                _ = engine.shared.shutdown.notified() => break,
            }
        } else {
            deferred_backoff = Duration::ZERO;
            tokio::select! {
                _ = engine.shared.replicate_notify.notified() => {}
                _ = engine.shared.shutdown.notified() => break,
            }
        }
    }
}

async fn broadcast_frame(shared: &Arc<MeshShared>, frame: WireFrame, exclude_peer: Option<NodeId>) {
    let senders: Vec<mpsc::Sender<WireFrame>> = {
        let sessions = shared.sessions.lock().await;
        sessions
            .iter()
            .filter(|&(&id, _)| Some(id) != exclude_peer)
            .map(|(_, s)| s.tx.clone())
            .collect()
    };
    for tx in senders {
        let _ = tx.send(frame.clone()).await;
    }
}

fn spawn_accept_loop(shared: Arc<MeshShared>) {
    let ep = shared.endpoint.read().expect("endpoint rwlock").clone();
    tokio::spawn(async move {
        while let Some(incoming) = ep.accept().await {
            let shared_c = shared.clone();
            tokio::spawn(async move {
                match incoming.await {
                    Ok(conn) => {
                        if let Err(e) = handle_inbound_connection(shared_c, conn).await {
                            debug!("inbound connection closed: {e}");
                        }
                    }
                    Err(e) => debug!("incoming quic handshake failed: {e}"),
                }
            });
        }
    });
}

async fn reconnect_loop(shared: Arc<MeshShared>) {
    let mut backoff_by_peer: HashMap<NodeId, Duration> = HashMap::new();
    let mut next_attempt: HashMap<NodeId, tokio::time::Instant> = HashMap::new();

    loop {
        let base_delay = shared
            .config
            .read()
            .expect("config rwlock")
            .reconnect_base_delay;
        let local_state = match shared.store.load_local_state() {
            Ok(s) => s,
            Err(_) => {
                tokio::select! {
                    _ = shared.dial_notify.notified() => continue,
                    _ = shared.shutdown.notified() => break,
                    _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
                }
            }
        };

        let mut earliest_due: Option<tokio::time::Instant> = None;

        if local_state.cluster_secret.is_some()
            && let Ok(peers) = shared.store.list_peers()
        {
            let now = tokio::time::Instant::now();
            for peer in peers {
                if peer.node_id == shared.local_node_id || peer.endpoints.is_empty() {
                    continue;
                }
                let already_active = {
                    let s = shared.sessions.lock().await;
                    s.contains_key(&peer.node_id)
                };
                if already_active {
                    backoff_by_peer.remove(&peer.node_id);
                    next_attempt.remove(&peer.node_id);
                    continue;
                }

                let already_dialing = {
                    let c = shared.connecting.lock().await;
                    c.contains_key(&peer.node_id)
                };
                if already_dialing {
                    let check_due = now + Duration::from_secs(1);
                    earliest_due = Some(earliest_due.map_or(check_due, |e| e.min(check_due)));
                    continue;
                }

                if let Some(&due) = next_attempt.get(&peer.node_id)
                    && now < due
                {
                    earliest_due = Some(earliest_due.map_or(due, |e| e.min(due)));
                    continue;
                }

                let delay = backoff_by_peer
                    .entry(peer.node_id)
                    .and_modify(|d| *d = (*d * 2).min(Duration::from_secs(60)))
                    .or_insert(base_delay);
                let next_due = now + *delay;
                next_attempt.insert(peer.node_id, next_due);
                earliest_due = Some(earliest_due.map_or(next_due, |e| e.min(next_due)));

                shared.connecting.lock().await.insert(peer.node_id, ());
                let shared_c = shared.clone();
                let target_id = peer.node_id;
                let endpoints = peer.endpoints.clone();
                tokio::spawn(async move {
                    if let Err(e) = dial_peer_once(shared_c.clone(), target_id, endpoints).await {
                        debug!("dial peer {} failed: {}", target_id, e);
                    }
                    shared_c.connecting.lock().await.remove(&target_id);
                });
            }
        }

        // Zero-idle CPU: if all known peers are online (or cluster is empty), park indefinitely
        // on `dial_notify` / `shutdown` instead of waking up every 350ms to query SQLite.
        match earliest_due {
            Some(deadline) => {
                tokio::select! {
                    _ = shared.dial_notify.notified() => {
                        next_attempt.clear();
                        backoff_by_peer.clear();
                    }
                    _ = tokio::time::sleep_until(deadline) => {}
                    _ = shared.shutdown.notified() => break,
                }
            }
            None => {
                tokio::select! {
                    _ = shared.dial_notify.notified() => {
                        next_attempt.clear();
                        backoff_by_peer.clear();
                    }
                    _ = shared.shutdown.notified() => break,
                }
            }
        }
    }
}

async fn dial_peer_once(
    shared: Arc<MeshShared>,
    expected_peer_id: NodeId,
    endpoints: Vec<String>,
) -> Result<(), MeshError> {
    let local_state = shared.store.load_local_state()?;
    let cluster_secret = match local_state.cluster_secret.clone() {
        Some(s) => s,
        None => return Ok(()),
    };

    let ep = shared.endpoint.read().expect("endpoint rwlock").clone();
    let mut last_err = None;

    for raw_ep in &endpoints {
        let sock_addr: SocketAddr = match raw_ep.parse() {
            Ok(sa) => sa,
            Err(_) => match tokio::net::lookup_host(raw_ep).await {
                Ok(mut it) => match it.find(|a| a.is_ipv4()) {
                    Some(sa) => sa,
                    None => continue,
                },
                Err(_) => continue,
            },
        };

        let hex = expected_peer_id.to_hex();
        let server_name = format!("n{}.{}.wireloom.local", &hex[..32], &hex[32..]);
        let connecting = match ep.connect(sock_addr, &server_name) {
            Ok(c) => c,
            Err(e) => {
                last_err = Some(MeshError::QuicConnect(e.to_string()));
                continue;
            }
        };

        let conn = match tokio::time::timeout(Duration::from_secs(4), connecting).await {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                last_err = Some(MeshError::QuicConnect(e.to_string()));
                continue;
            }
            Err(_) => {
                last_err = Some(MeshError::QuicConnect("connect timeout".into()));
                continue;
            }
        };

        let peer_id = extract_peer_node_id(&conn)?;
        if peer_id != expected_peer_id {
            conn.close(1u32.into(), b"node_id_mismatch");
            return Err(MeshError::AuthFailed(format!(
                "endpoint {raw_ep} presented {peer_id}, expected {expected_peer_id}"
            )));
        }

        let exporter = export_tls_secret(&conn)?;
        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| MeshError::QuicConnect(e.to_string()))?;

        let self_card = local_state.build_signed_card();
        let client_mac =
            cluster_secret.compute_auth_mac("client", &exporter, &shared.local_node_id, &peer_id);
        let hello = WireFrame {
            body: Some(wire_frame::Body::AuthHello(ClusterAuthHello {
                wire_major: WIRE_PROTOCOL_MAJOR,
                wire_minor: WIRE_PROTOCOL_MINOR,
                node_id: shared.local_node_id.to_vec(),
                cluster_id: cluster_secret.cluster_id().to_vec(),
                auth_mac: client_mac.to_vec(),
                self_card: Some(self_card),
            })),
        };
        write_wire_frame(&mut send, &hello).await?;

        let ack_frame = read_wire_frame(&mut recv)
            .await?
            .ok_or_else(|| MeshError::AuthFailed("eof waiting for ClusterAuthAck".into()))?;
        let ack = match ack_frame.body {
            Some(wire_frame::Body::AuthAck(a)) => a,
            _ => {
                return Err(MeshError::AuthFailed(
                    "unexpected frame before AuthAck".into(),
                ));
            }
        };
        if !ack.accepted {
            conn.close(2u32.into(), b"cluster_auth_rejected");
            return Err(MeshError::AuthFailed(ack.reject_reason));
        }
        if !cluster_secret.verify_auth_mac(
            "server",
            &exporter,
            &shared.local_node_id,
            &peer_id,
            &ack.auth_mac,
        ) {
            conn.close(2u32.into(), b"invalid_server_mac");
            return Err(MeshError::AuthFailed(
                "invalid responder ClusterAuth MAC".into(),
            ));
        }

        if let Some(peer_card) = ack.self_card {
            ingest_peer_card(&shared, peer_card, "handshake", Some(peer_id), true).await?;
        }

        run_authenticated_session(shared, peer_id, conn, send, recv, raw_ep.clone(), true).await;
        return Ok(());
    }

    Err(last_err.unwrap_or_else(|| MeshError::QuicConnect("no reachable endpoints".into())))
}

async fn handle_inbound_connection(
    shared: Arc<MeshShared>,
    conn: quinn::Connection,
) -> Result<(), MeshError> {
    let local_state = shared.store.load_local_state()?;
    let cluster_secret = match local_state.cluster_secret.clone() {
        Some(s) => s,
        None => {
            conn.close(2u32.into(), b"cluster_not_initialized");
            return Err(MeshError::AuthFailed("cluster not initialized".into()));
        }
    };

    let peer_id = extract_peer_node_id(&conn)?;
    let exporter = export_tls_secret(&conn)?;
    let (mut send, mut recv) = conn
        .accept_bi()
        .await
        .map_err(|e| MeshError::QuicConnect(e.to_string()))?;

    let hello_frame = read_wire_frame(&mut recv)
        .await?
        .ok_or_else(|| MeshError::AuthFailed("eof waiting for ClusterAuthHello".into()))?;
    let hello = match hello_frame.body {
        Some(wire_frame::Body::AuthHello(h)) => h,
        _ => return Err(MeshError::AuthFailed("expected ClusterAuthHello".into())),
    };

    if hello.wire_major != WIRE_PROTOCOL_MAJOR {
        let _ = write_wire_frame(&mut send, &reject_ack("wire protocol major mismatch")).await;
        conn.close(3u32.into(), b"protocol_mismatch");
        return Err(MeshError::AuthFailed("wire protocol major mismatch".into()));
    }

    if hello.cluster_id != cluster_secret.cluster_id().as_slice()
        || !cluster_secret.verify_auth_mac(
            "client",
            &exporter,
            &peer_id,
            &shared.local_node_id,
            &hello.auth_mac,
        )
    {
        let _ = write_wire_frame(&mut send, &reject_ack("invalid cluster secret")).await;
        conn.close(2u32.into(), b"invalid_cluster_secret");
        return Err(MeshError::AuthFailed("invalid cluster secret".into()));
    }

    let peer_card = hello
        .self_card
        .ok_or_else(|| MeshError::AuthFailed("missing peer self_card".into()))?;
    let verified_card_node = verify_peer_card(&peer_card)?;
    if verified_card_node != peer_id {
        let _ = write_wire_frame(&mut send, &reject_ack("card node_id mismatch")).await;
        conn.close(2u32.into(), b"card_mismatch");
        return Err(MeshError::AuthFailed(
            "card node_id does not match TLS cert".into(),
        ));
    }

    if shared.store.is_peer_removed(&peer_id).unwrap_or(false) {
        let _ = write_wire_frame(&mut send, &reject_ack("peer removed locally")).await;
        conn.close(4u32.into(), b"peer_removed");
        return Err(MeshError::AuthFailed("peer removed locally".into()));
    }

    let server_mac =
        cluster_secret.compute_auth_mac("server", &exporter, &peer_id, &shared.local_node_id);
    let self_card = local_state.build_signed_card();
    let ack = WireFrame {
        body: Some(wire_frame::Body::AuthAck(ClusterAuthAck {
            accepted: true,
            reject_reason: String::new(),
            node_id: shared.local_node_id.to_vec(),
            auth_mac: server_mac.to_vec(),
            self_card: Some(self_card),
        })),
    };
    write_wire_frame(&mut send, &ack).await?;

    ingest_peer_card(&shared, peer_card, "handshake", Some(peer_id), true).await?;

    let remote_ep = conn.remote_address().to_string();
    run_authenticated_session(shared, peer_id, conn, send, recv, remote_ep, false).await;
    Ok(())
}

async fn run_authenticated_session(
    shared: Arc<MeshShared>,
    peer_id: NodeId,
    conn: quinn::Connection,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    active_endpoint: String,
    is_outbound: bool,
) {
    let (tx, mut rx) = mpsc::channel::<WireFrame>(256);
    let (link_kind, local_mtu, hb_interval) = {
        let cfg = shared.config.read().expect("config rwlock");
        (cfg.bind_link_kind, cfg.local_mtu, cfg.heartbeat_interval)
    };
    let now = now_unix_ms();

    let initial_rtt = conn.rtt().as_millis() as u32;
    let initial_snapshot = LivePeerSnapshot {
        node_id: peer_id,
        state: PeerConnState::Online,
        active_endpoint: active_endpoint.clone(),
        rtt_ms: initial_rtt,
        link_kind,
        effective_mtu: local_mtu,
        capabilities_bits: shared
            .store
            .get_peer(&peer_id)
            .ok()
            .flatten()
            .map(|p| p.capabilities_bits)
            .unwrap_or(0),
        last_seen_ms: now,
    };

    {
        let mut sessions = shared.sessions.lock().await;
        // Deterministic simultaneous-dial tie-breaker: if a healthy fresh session already exists,
        // keep the connection initiated by the lexicographically larger NodeId so both peers drop
        // the exact same duplicate instead of superseding an active stream mid-transfer.
        let is_tie_winner = (is_outbound && shared.local_node_id > peer_id)
            || (!is_outbound && shared.local_node_id < peer_id);
        if let Some(existing) = sessions.get(&peer_id)
            && existing.conn.close_reason().is_none()
            && existing.connected_at.elapsed() < Duration::from_secs(5)
            && !is_tie_winner
        {
            conn.close(0u32.into(), b"duplicate_simultaneous_dial");
            return;
        }
        if let Some(old) = sessions.insert(
            peer_id,
            ActiveSession {
                conn: conn.clone(),
                tx: tx.clone(),
                snapshot: initial_snapshot.clone(),
                connected_at: Instant::now(),
            },
        ) {
            old.conn.close(0u32.into(), b"superseded");
        }
    }
    let _ = shared.store.touch_peer_last_seen(&peer_id, now);
    let _ = shared
        .events_tx
        .send(MeshEvent::PeerPresenceChanged(initial_snapshot));
    shared.replicate_notify.notify_waiters();
    info!("peer {} online via {}", peer_id, active_endpoint);

    // 1. PEX peer directory exchange
    if let Ok(local_state) = shared.store.load_local_state() {
        let mut cards = shared.store.list_signed_pex_cards().unwrap_or_default();
        cards.push(local_state.build_signed_card());
        let pex_frame = WireFrame {
            body: Some(wire_frame::Body::PexSync(PexSync { cards })),
        };
        let _ = tx.send(pex_frame).await;
    }

    // 2. Local-First Vector Clock Anti-Entropy sync initiation
    if let Ok(vc_frame) = build_vector_clock_frame(&shared.store, true) {
        let _ = tx.send(vc_frame).await;
    }

    // 3. Announce locally held content-addressed chunk hashes (manifest-order independent!)
    if let Ok(local_hashes) = shared.store.list_local_chunk_hashes() {
        for batch in local_hashes.chunks(HAVE_CHUNKS_BATCH_SIZE) {
            let hc = WireFrame {
                body: Some(wire_frame::Body::HaveChunks(HaveChunks {
                    chunk_hashes: batch.iter().map(|h| h.to_vec()).collect(),
                })),
            };
            let _ = tx.send(hc).await;
        }
    }

    // Spawn dedicated QUIC data-stream acceptor for parallel chunk serving (never blocks control stream)
    let data_conn = conn.clone();
    let data_chunks = shared.chunks.clone();
    let data_handle = tokio::spawn(async move {
        while let Ok((d_send, d_recv)) = data_conn.accept_bi().await {
            let chunks_c = data_chunks.clone();
            tokio::spawn(async move {
                let _ = serve_chunk_data_stream(chunks_c, d_send, d_recv).await;
            });
        }
    });

    // Spawn control stream writer (reuses serialization buffer across frames)
    let writer_handle = tokio::spawn(async move {
        let mut tx_buf = Vec::with_capacity(4096);
        while let Some(frame) = rx.recv().await {
            if write_wire_frame_with_buf(&mut send, &frame, &mut tx_buf)
                .await
                .is_err()
            {
                break;
            }
        }
    });

    // Spawn presence ping task (zero SQLite queries on heartbeat path)
    let ping_tx = tx.clone();
    let ping_shared = shared.clone();
    let ping_handle = tokio::spawn(async move {
        let mut seq = 1u64;
        loop {
            tokio::time::sleep(hb_interval).await;
            let mtu = ping_shared.config.read().expect("config rwlock").local_mtu;
            let caps = ping_shared
                .local_capabilities_bits
                .load(Ordering::Relaxed);
            let ping = WireFrame {
                body: Some(wire_frame::Body::Ping(PresencePing {
                    seq,
                    sent_at_ms: now_unix_ms(),
                    local_mtu: mtu,
                    capabilities_bits: caps,
                })),
            };
            seq = seq.wrapping_add(1);
            if ping_tx.send(ping).await.is_err() {
                break;
            }
        }
    });

    // Control stream reader loop (reuses receive buffer across frames)
    let mut rx_buf = Vec::with_capacity(4096);
    while let Ok(Some(frame)) = read_wire_frame_with_buf(&mut recv, &mut rx_buf).await {
        match frame.body {
            Some(wire_frame::Body::Ping(p)) => {
                let mtu = shared.config.read().expect("config rwlock").local_mtu;
                let caps = shared.local_capabilities_bits.load(Ordering::Relaxed);
                let pong = WireFrame {
                    body: Some(wire_frame::Body::Pong(PresencePong {
                        seq: p.seq,
                        echoed_sent_at_ms: p.sent_at_ms,
                        responder_mtu: mtu,
                        capabilities_bits: caps,
                    })),
                };
                let _ = tx.send(pong).await;
                update_session_telemetry(
                    &shared,
                    peer_id,
                    conn.rtt().as_millis() as u32,
                    p.local_mtu,
                    p.capabilities_bits,
                )
                .await;
            }
            Some(wire_frame::Body::Pong(p)) => {
                let now_ms = now_unix_ms();
                let rtt = now_ms
                    .saturating_sub(p.echoed_sent_at_ms)
                    .min(u32::MAX as u64) as u32;
                let eff_rtt = if rtt == 0 {
                    conn.rtt().as_millis() as u32
                } else {
                    rtt
                };
                update_session_telemetry(
                    &shared,
                    peer_id,
                    eff_rtt,
                    p.responder_mtu,
                    p.capabilities_bits,
                )
                .await;
            }
            Some(wire_frame::Body::PexSync(pex)) => {
                for card in pex.cards {
                    if let Err(e) =
                        ingest_peer_card(&shared, card, "pex", Some(peer_id), false).await
                    {
                        warn!("ignored invalid PEX card from {}: {}", peer_id, e);
                    }
                }
            }
            Some(wire_frame::Body::EndpointUpdate(gossip)) => {
                if let Some(card) = gossip.card {
                    let should_forward = gossip.hop_count < MAX_GOSSIP_HOPS;
                    match ingest_peer_card(
                        &shared,
                        card.clone(),
                        "endpoint_update",
                        Some(peer_id),
                        false,
                    )
                    .await
                    {
                        Ok(true) if should_forward => {
                            forward_gossip(&shared, card, gossip.hop_count + 1, Some(peer_id))
                                .await;
                        }
                        Ok(_) => {}
                        Err(e) => {
                            warn!("rejected invalid EndpointUpdate from {}: {}", peer_id, e);
                        }
                    }
                }
            }
            Some(wire_frame::Body::VectorClock(vc)) => {
                let mut remote_clock = HashMap::new();
                for entry in vc.entries {
                    if let Ok(id) = NodeId::from_slice(&entry.origin_node_id) {
                        remote_clock.insert(id, entry.max_seq);
                    }
                }
                if let Ok((delta, has_more)) = shared
                    .store
                    .oplog_delta_for_clock(&remote_clock, OPLOG_BATCH_LIMIT)
                    && !delta.is_empty()
                {
                    let batch = WireFrame {
                        body: Some(wire_frame::Body::OplogBatch(OpLogBatch {
                            entries: delta,
                            has_more,
                        })),
                    };
                    let _ = tx.send(batch).await;
                }
                if vc.request_peer_clock
                    && let Ok(reply_vc) = build_vector_clock_frame(&shared.store, false)
                {
                    let _ = tx.send(reply_vc).await;
                }
            }
            Some(wire_frame::Body::OplogBatch(batch)) => {
                let store_for_batch = shared.store.clone();
                let entries = batch.entries;
                let has_more = batch.has_more;
                let apply_res = tokio::task::spawn_blocking(move || {
                    store_for_batch.apply_remote_oplog_batch(&entries)
                })
                .await;
                match apply_res {
                    Ok(Ok(report)) => {
                        if report.newly_inserted > 0 {
                            let message_ids = wireloom_store::oplog::dedup_ids(
                                report.affected_message_ids.clone(),
                            );
                            let file_ids =
                                wireloom_store::oplog::dedup_ids(report.affected_file_ids.clone());
                            let _ = shared.events_tx.send(MeshEvent::OpLogSynced {
                                message_ids,
                                file_ids: file_ids.clone(),
                            });
                            // Propagate newly received signed ops to other connected peers
                            let fwd = WireFrame {
                                body: Some(wire_frame::Body::OplogBatch(OpLogBatch {
                                    entries: report.new_entries,
                                    has_more: false,
                                })),
                            };
                            broadcast_frame(&shared, fwd, Some(peer_id)).await;
                            if !file_ids.is_empty() {
                                shared.replicate_notify.notify_waiters();
                            }
                        }
                        if has_more
                            && let Ok(next_vc) = build_vector_clock_frame(&shared.store, false)
                        {
                            let _ = tx.send(next_vc).await;
                        }
                    }
                    Ok(Err(e)) => {
                        warn!("rejected invalid OpLogBatch from {}: {}", peer_id, e);
                    }
                    Err(e) => {
                        warn!("oplog batch task join error from {}: {}", peer_id, e);
                    }
                }
            }
            Some(wire_frame::Body::ChunkBitfield(bf)) => {
                if let Ok(cnt) = shared.store.apply_remote_chunk_bitfield(&peer_id, &bf)
                    && cnt > 0
                {
                    shared.replicate_notify.notify_waiters();
                }
            }
            Some(wire_frame::Body::HaveChunks(hc)) => {
                let hashes: Vec<[u8; 32]> = hc
                    .chunk_hashes
                    .into_iter()
                    .filter_map(|raw| {
                        if raw.len() == 32 {
                            let mut h = [0u8; 32];
                            h.copy_from_slice(&raw);
                            Some(h)
                        } else {
                            None
                        }
                    })
                    .collect();
                if !hashes.is_empty()
                    && shared.store.record_chunk_holders(&peer_id, &hashes).is_ok()
                {
                    shared.replicate_notify.notify_waiters();
                }
            }
            Some(wire_frame::Body::MediaControl(control)) => {
                let _ = shared.events_tx.send(MeshEvent::MediaControlReceived {
                    peer_id,
                    peer_remote_addr: conn.remote_address(),
                    control,
                });
            }
            Some(wire_frame::Body::GameWire(packet)) => {
                let _ = shared.events_tx.send(MeshEvent::GameWireReceived {
                    peer_id,
                    packet,
                });
            }
            _ => {}
        }
    }

    data_handle.abort();
    ping_handle.abort();
    writer_handle.abort();

    let removed_snapshot = {
        let mut sessions = shared.sessions.lock().await;
        let is_same = sessions
            .get(&peer_id)
            .is_some_and(|s| s.conn.stable_id() == conn.stable_id());
        if is_same {
            sessions.remove(&peer_id).map(|mut s| {
                s.snapshot.state = PeerConnState::Offline;
                s.snapshot
            })
        } else {
            None
        }
    };
    if let Some(snap) = removed_snapshot {
        let _ = shared.events_tx.send(MeshEvent::PeerPresenceChanged(snap));
        shared.dial_notify.notify_waiters();
    }
}

async fn serve_chunk_data_stream(
    chunks: ChunkStore,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
) -> std::io::Result<()> {
    let mut header = [0u8; 33];
    recv.read_exact(&mut header)
        .await
        .map_err(std::io::Error::other)?;
    if header[0] != DATA_STREAM_TAG_GET_CHUNK {
        return Ok(());
    }
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&header[1..33]);

    let found_bytes = tokio::task::spawn_blocking(move || chunks.read_verified_chunk(&hash))
        .await
        .map_err(std::io::Error::other)?
        .ok()
        .flatten();

    match found_bytes {
        Some(data) if data.len() <= MAX_CHUNK_WIRE_BYTES => {
            send.write_all(&[1u8])
                .await
                .map_err(std::io::Error::other)?;
            send.write_all(&(data.len() as u32).to_le_bytes())
                .await
                .map_err(std::io::Error::other)?;
            send.write_all(&data).await.map_err(std::io::Error::other)?;
        }
        _ => {
            send.write_all(&[0u8, 0, 0, 0, 0])
                .await
                .map_err(std::io::Error::other)?;
        }
    }
    let _ = send.finish();
    Ok(())
}

async fn fetch_single_chunk_from_peer(
    conn: &quinn::Connection,
    chunk_hash: [u8; 32],
) -> Result<Vec<u8>, MeshError> {
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| MeshError::Transfer(format!("open data stream failed: {e}")))?;

    let mut req = [0u8; 33];
    req[0] = DATA_STREAM_TAG_GET_CHUNK;
    req[1..33].copy_from_slice(&chunk_hash);
    send.write_all(&req)
        .await
        .map_err(|e| MeshError::Transfer(format!("chunk request write failed: {e}")))?;
    let _ = send.finish();

    let mut resp_hdr = [0u8; 5];
    recv.read_exact(&mut resp_hdr)
        .await
        .map_err(|e| MeshError::Transfer(format!("chunk header read failed: {e}")))?;
    if resp_hdr[0] != 1 {
        return Err(MeshError::Transfer("peer reported chunk not found".into()));
    }
    let len = u32::from_le_bytes([resp_hdr[1], resp_hdr[2], resp_hdr[3], resp_hdr[4]]) as usize;
    if len > MAX_CHUNK_WIRE_BYTES {
        return Err(MeshError::Transfer(format!("chunk too large: {len}")));
    }
    let mut data = vec![0u8; len];
    recv.read_exact(&mut data)
        .await
        .map_err(|e| MeshError::Transfer(format!("chunk payload read failed: {e}")))?;

    let actual = blake3::hash(&data);
    if actual.as_bytes() != &chunk_hash {
        return Err(MeshError::Chunk(ChunkError::HashMismatch {
            expected: encode_hex(&chunk_hash),
            actual: encode_hex(actual.as_bytes()),
        }));
    }
    Ok(data)
}

fn build_vector_clock_frame(
    store: &CoreStore,
    request_peer: bool,
) -> Result<WireFrame, StoreError> {
    let vc = store.vector_clock()?;
    let entries = vc
        .into_iter()
        .map(|(id, max_seq)| VectorClockEntry {
            origin_node_id: id.to_vec(),
            max_seq,
        })
        .collect();
    Ok(WireFrame {
        body: Some(wire_frame::Body::VectorClock(VectorClockExchange {
            entries,
            request_peer_clock: request_peer,
        })),
    })
}

async fn update_session_telemetry(
    shared: &Arc<MeshShared>,
    peer_id: NodeId,
    rtt_ms: u32,
    remote_mtu: u32,
    capabilities_bits: u64,
) {
    // Zero-idle disk writes: NEVER flush volatile heartbeat `last_seen_ms` to SQLite!
    // Keep live `last_seen_ms` strictly in memory on `ActiveSession.snapshot`, and only
    // emit `PeerPresenceChanged` over IPC when observable link metrics meaningfully changed.
    let now = now_unix_ms();
    let local_mtu = shared.config.read().expect("config rwlock").local_mtu;
    let eff_mtu = if remote_mtu >= 576 {
        local_mtu.min(remote_mtu)
    } else {
        local_mtu
    };

    let updated = {
        let mut sessions = shared.sessions.lock().await;
        sessions.get_mut(&peer_id).and_then(|s| {
            let prev_rtt = s.snapshot.rtt_ms;
            let prev_mtu = s.snapshot.effective_mtu;
            let prev_caps = s.snapshot.capabilities_bits;
            let next_rtt = if prev_rtt == 0 {
                rtt_ms
            } else {
                (prev_rtt * 3 + rtt_ms) / 4
            };
            s.snapshot.rtt_ms = next_rtt;
            s.snapshot.effective_mtu = eff_mtu;
            s.snapshot.capabilities_bits = capabilities_bits;
            s.snapshot.last_seen_ms = now;

            let changed = prev_mtu != eff_mtu
                || prev_caps != capabilities_bits
                || prev_rtt.abs_diff(next_rtt) >= 2;
            changed.then(|| s.snapshot.clone())
        })
    };
    if let Some(snap) = updated {
        let _ = shared.events_tx.send(MeshEvent::PeerPresenceChanged(snap));
    }
}

async fn ingest_peer_card(
    shared: &Arc<MeshShared>,
    card: PexPeerCard,
    reason: &str,
    from_peer: Option<NodeId>,
    gossip_on_update: bool,
) -> Result<bool, MeshError> {
    let node_id = verify_peer_card(&card)?;
    if node_id == shared.local_node_id {
        return Ok(false);
    }

    let (_, outcome) = shared.store.upsert_verified_peer_card(&card)?;
    match outcome {
        PeerUpsertOutcome::Inserted | PeerUpsertOutcome::Updated => {
            let _ = shared.events_tx.send(MeshEvent::PeerBookUpdated {
                node_id,
                reason: reason.to_string(),
            });
            shared.dial_notify.notify_waiters();
            if gossip_on_update {
                forward_gossip(shared, card, 1, from_peer).await;
            }
            Ok(true)
        }
        PeerUpsertOutcome::Unchanged
        | PeerUpsertOutcome::RejectedStale
        | PeerUpsertOutcome::RejectedRemoved => Ok(false),
    }
}

async fn forward_gossip(
    shared: &Arc<MeshShared>,
    card: PexPeerCard,
    hop_count: u32,
    exclude_peer: Option<NodeId>,
) {
    let frame = WireFrame {
        body: Some(wire_frame::Body::EndpointUpdate(EndpointUpdateGossip {
            card: Some(card),
            hop_count,
        })),
    };
    broadcast_frame(shared, frame, exclude_peer).await;
}

fn reject_ack(reason: &str) -> WireFrame {
    WireFrame {
        body: Some(wire_frame::Body::AuthAck(ClusterAuthAck {
            accepted: false,
            reject_reason: reason.to_string(),
            node_id: vec![],
            auth_mac: vec![],
            self_card: None,
        })),
    }
}

fn extract_peer_node_id(conn: &quinn::Connection) -> Result<NodeId, MeshError> {
    let identity = conn
        .peer_identity()
        .ok_or_else(|| MeshError::AuthFailed("missing peer TLS certificate".into()))?;
    let certs = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| MeshError::AuthFailed("unexpected TLS peer identity type".into()))?;
    let leaf = certs
        .first()
        .ok_or_else(|| MeshError::AuthFailed("empty peer certificate chain".into()))?;
    Ok(extract_node_id_from_cert_der(leaf.as_ref())?)
}

fn export_tls_secret(conn: &quinn::Connection) -> Result<[u8; 32], MeshError> {
    let mut exporter = [0u8; 32];
    conn.export_keying_material(&mut exporter, EXPORTER_LABEL, b"")
        .map_err(|_| MeshError::AuthFailed("TLS keying material export failed".into()))?;
    Ok(exporter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireloom_crypto::{ClusterSecret, INVITE_VERSION, decode_and_verify_invite, encode_invite};
    use wireloom_proto::wire::v1::{InvitePayload, WireNodeRole};

    async fn wait_until<F, Fut>(timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        while tokio::time::Instant::now() < deadline {
            if pred().await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    fn test_mesh_cfg() -> MeshConfig {
        MeshConfig {
            bind_ip: Ipv4Addr::LOCALHOST,
            listen_port: 0,
            bind_interface_index: None,
            bind_interface_name: None,
            bind_link_kind: AdapterKind::WireGuardTun,
            local_mtu: 1408,
            heartbeat_interval: Duration::from_millis(300),
            reconnect_base_delay: Duration::from_millis(100),
            target_replication_factor: 2,
            replication_interval: Duration::from_millis(200),
        }
    }

    #[tokio::test]
    async fn pex_onboarding_and_signed_endpoint_update_self_healing() {
        let tmp = tempfile::tempdir().unwrap();
        let store_a = CoreStore::open_in_memory().unwrap();
        let store_b = CoreStore::open_in_memory().unwrap();
        let store_c = CoreStore::open_in_memory().unwrap();
        let store_rogue = CoreStore::open_in_memory().unwrap();

        let secret = ClusterSecret::generate();
        store_a
            .load_or_init_local_state("node-a", WireNodeRole::Full, 0b11)
            .unwrap();
        store_b
            .load_or_init_local_state("node-b", WireNodeRole::Full, 0b11)
            .unwrap();
        store_c
            .load_or_init_local_state("node-c", WireNodeRole::Light, 0b01)
            .unwrap();
        store_rogue
            .load_or_init_local_state("rogue", WireNodeRole::Full, 0)
            .unwrap();

        let chunks_a = ChunkStore::open(tmp.path().join("a"), store_a.clone()).unwrap();
        let chunks_b = ChunkStore::open(tmp.path().join("b"), store_b.clone()).unwrap();
        let chunks_c = ChunkStore::open(tmp.path().join("c"), store_c.clone()).unwrap();
        let chunks_r = ChunkStore::open(tmp.path().join("r"), store_rogue.clone()).unwrap();

        let mesh_a = MeshEngine::start(store_a.clone(), chunks_a, test_mesh_cfg())
            .await
            .unwrap();
        let mesh_b = MeshEngine::start(store_b.clone(), chunks_b, test_mesh_cfg())
            .await
            .unwrap();
        let mesh_c = MeshEngine::start(store_c.clone(), chunks_c, test_mesh_cfg())
            .await
            .unwrap();
        let mesh_rogue = MeshEngine::start(store_rogue.clone(), chunks_r, test_mesh_cfg())
            .await
            .unwrap();

        let addr_a = mesh_a.local_addr().unwrap();
        let addr_b = mesh_b.local_addr().unwrap();
        let addr_c = mesh_c.local_addr().unwrap();
        let addr_rogue = mesh_rogue.local_addr().unwrap();

        let state_a = store_a
            .set_cluster_config(
                &secret,
                Some("node-a"),
                None,
                Some(vec![addr_a.to_string()]),
            )
            .unwrap();
        let id_a = state_a.identity.node_id();

        let invite_code = encode_invite(&InvitePayload {
            version: INVITE_VERSION,
            cluster_secret: secret.as_bytes().to_vec(),
            seed_card: Some(state_a.build_signed_card()),
            wg_hint_cidrs: vec!["10.240.0.0/16".into()],
            created_at_ms: now_unix_ms(),
            expires_at_ms: 0,
        });

        let (sec_b, seed_b, _) = decode_and_verify_invite(&invite_code, now_unix_ms()).unwrap();
        let state_b = store_b
            .set_cluster_config(&sec_b, Some("node-b"), None, Some(vec![addr_b.to_string()]))
            .unwrap();
        let id_b = state_b.identity.node_id();
        store_b.upsert_verified_peer_card(&seed_b).unwrap();
        mesh_b.trigger_reconnect();

        assert!(
            wait_until(Duration::from_secs(5), || async {
                mesh_a.live_peer_snapshots().await.contains_key(&id_b)
                    && mesh_b.live_peer_snapshots().await.contains_key(&id_a)
            })
            .await,
            "Node A and Node B failed to connect"
        );

        let (sec_c, seed_c, _) = decode_and_verify_invite(&invite_code, now_unix_ms()).unwrap();
        let state_c = store_c
            .set_cluster_config(&sec_c, Some("node-c"), None, Some(vec![addr_c.to_string()]))
            .unwrap();
        let id_c = state_c.identity.node_id();
        store_c.upsert_verified_peer_card(&seed_c).unwrap();
        mesh_c.trigger_reconnect();

        assert!(
            wait_until(Duration::from_secs(6), || async {
                let c_peers = mesh_c.live_peer_snapshots().await;
                let b_peers = mesh_b.live_peer_snapshots().await;
                c_peers
                    .get(&id_b)
                    .is_some_and(|s| s.state == PeerConnState::Online && s.effective_mtu == 1408)
                    && b_peers
                        .get(&id_c)
                        .is_some_and(|s| s.state == PeerConnState::Online)
            })
            .await,
            "Node C did not automatically discover and connect directly to Node B via PEX"
        );

        let wrong_secret = ClusterSecret::generate();
        let state_rogue = store_rogue
            .set_cluster_config(
                &wrong_secret,
                Some("rogue"),
                None,
                Some(vec![addr_rogue.to_string()]),
            )
            .unwrap();
        store_rogue
            .upsert_verified_peer_card(&state_a.build_signed_card())
            .unwrap();
        mesh_rogue.trigger_reconnect();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            !mesh_a
                .live_peer_snapshots()
                .await
                .contains_key(&state_rogue.identity.node_id()),
            "Rogue node with invalid ClusterSecret was not rejected!"
        );

        let (new_addr_c, new_seq_c) = mesh_c
            .rebind_and_announce(Ipv4Addr::LOCALHOST, 0, vec![])
            .await
            .unwrap();
        assert_ne!(new_addr_c, addr_c);

        assert!(
            wait_until(Duration::from_secs(6), || async {
                if let Ok(Some(peer)) = store_b.get_peer(&id_c) {
                    peer.endpoint_seq == new_seq_c
                        && peer.endpoints.contains(&new_addr_c.to_string())
                } else {
                    false
                }
            })
            .await,
            "Node B did not self-heal Node C's new signed endpoint after IP/port change"
        );

        mesh_a.shutdown().await;
        mesh_b.shutdown().await;
        mesh_c.shutdown().await;
        mesh_rogue.shutdown().await;
    }

    /// Full M2 live QUIC E2E verification:
    /// 1. Node A & Node B write chat messages & a 10-chunk file completely offline (zero network blocking).
    /// 2. Node A & Node B connect -> Vector Clock anti-entropy merges all OpLog entries deterministically
    ///    AND Node B (Full Node) auto-replicates all 10 chunks in background to reach RF = 2!
    /// 3. Node C (Light Node) joins -> syncs 100% of text + manifest (0 chunks auto-downloaded!),
    ///    then triggers on-demand multi-source pull -> fetches chunks concurrently from BOTH A and B
    ///    (`sources_used.len() == 2`), verifies resume after deleting 3 chunks, and exports bit-exact file!
    #[tokio::test]
    async fn m2_offline_oplog_merge_rf2_replication_and_multisource_chunk_pull() {
        let tmp = tempfile::tempdir().unwrap();
        let store_a = CoreStore::open_in_memory().unwrap();
        let store_b = CoreStore::open_in_memory().unwrap();
        let store_c = CoreStore::open_in_memory().unwrap();

        let secret = ClusterSecret::generate();
        store_a
            .load_or_init_local_state("site-a-desktop", WireNodeRole::Full, 1)
            .unwrap();
        store_b
            .load_or_init_local_state("site-b-desktop", WireNodeRole::Full, 1)
            .unwrap();
        store_c
            .load_or_init_local_state("surface-light", WireNodeRole::Light, 0)
            .unwrap();

        let chunks_a = ChunkStore::open(tmp.path().join("chunks-a"), store_a.clone()).unwrap();
        let chunks_b = ChunkStore::open(tmp.path().join("chunks-b"), store_b.clone()).unwrap();
        let chunks_c = ChunkStore::open(tmp.path().join("chunks-c"), store_c.clone()).unwrap();

        // --- PHASE 1: Completely offline writes on A and B ---
        store_a
            .append_send_message("general", "A地离线消息：准备上传大文件", None)
            .unwrap();
        store_b
            .append_send_message("general", "B地离线消息：等待同步合并", None)
            .unwrap();

        // Create a 10-chunk deterministic file (~320 KiB with 32 KiB chunks) offline on Node A
        let src_file = tmp.path().join("recording.mkv");
        let mut original_bytes = Vec::with_capacity(320 * 1024);
        for chunk_idx in 0u32..10 {
            let mut block = vec![0u8; 32 * 1024];
            for (j, b) in block.iter_mut().enumerate() {
                *b = ((chunk_idx as usize * 37 + j * 13) & 0xFF) as u8;
            }
            original_bytes.extend_from_slice(&block);
        }
        std::fs::write(&src_file, &original_bytes).unwrap();
        let original_blake3 = *blake3::hash(&original_bytes).as_bytes();

        let (manifest, _) = chunks_a
            .put_file(
                &src_file,
                "general",
                "video/x-matroska",
                Some(32 * 1024),
                true,
            )
            .unwrap();
        assert_eq!(manifest.chunks.len(), 10);
        let mut file_id = [0u8; 32];
        file_id.copy_from_slice(&manifest.file_id);
        store_a.append_register_file_manifest(manifest).unwrap();
        store_a
            .append_send_message("general", "附带超高清录屏文件", Some(file_id))
            .unwrap();

        // --- PHASE 2: Start A & B and connect -> OpLog merge + automatic RF=2 background replication ---
        let mesh_a = MeshEngine::start(store_a.clone(), chunks_a.clone(), test_mesh_cfg())
            .await
            .unwrap();
        let mesh_b = MeshEngine::start(store_b.clone(), chunks_b.clone(), test_mesh_cfg())
            .await
            .unwrap();
        let addr_a = mesh_a.local_addr().unwrap();
        let addr_b = mesh_b.local_addr().unwrap();

        let state_a = store_a
            .set_cluster_config(&secret, None, None, Some(vec![addr_a.to_string()]))
            .unwrap();
        store_b
            .set_cluster_config(&secret, None, None, Some(vec![addr_b.to_string()]))
            .unwrap();
        store_b
            .upsert_verified_peer_card(&state_a.build_signed_card())
            .unwrap();
        mesh_b.trigger_reconnect();

        // Both sites must converge on all 3 chat messages AND Node B must auto-replicate all 10 chunks (RF=2)
        assert!(
            wait_until(Duration::from_secs(8), || async {
                let msgs_a = store_a.list_messages("general", 50, "").unwrap().len();
                let msgs_b = store_b.list_messages("general", 50, "").unwrap().len();
                let st_b = store_b.get_file_status(&file_id).unwrap();
                let st_a = store_a.get_file_status(&file_id).unwrap();
                msgs_a == 3
                    && msgs_b == 3
                    && st_b.as_ref().is_some_and(|s| {
                        s.chunks_present_locally == 10 && s.complete_cluster_replicas >= 2
                    })
                    && st_a
                        .as_ref()
                        .is_some_and(|s| s.complete_cluster_replicas >= 2)
            })
            .await,
            "Sites A and B failed to merge OpLog and reach RF=2 background replication"
        );

        // Verify Chinese FTS5 search works on Node B for Node A's synced message
        let fts_hits = store_b.list_messages("general", 20, "超高清录屏").unwrap();
        assert_eq!(fts_hits.len(), 1);
        assert_eq!(fts_hits[0].attachment_file_id, Some(file_id));

        // --- PHASE 3: Light Node C joins -> syncs text + manifest ONLY (0 chunks auto-fetched), then pulls multi-source ---
        let mesh_c = MeshEngine::start(store_c.clone(), chunks_c.clone(), test_mesh_cfg())
            .await
            .unwrap();
        let addr_c = mesh_c.local_addr().unwrap();
        store_c
            .set_cluster_config(&secret, None, None, Some(vec![addr_c.to_string()]))
            .unwrap();
        store_c
            .upsert_verified_peer_card(&state_a.build_signed_card())
            .unwrap();
        mesh_c.trigger_reconnect();

        // Wait until Light Node C has synced all 3 messages, manifest, and knows BOTH A & B hold all 10 chunks
        assert!(
            wait_until(Duration::from_secs(8), || async {
                let msgs_c = store_c.list_messages("general", 50, "").unwrap().len();
                let online_c = mesh_c
                    .live_peer_snapshots()
                    .await
                    .values()
                    .filter(|s| s.state == PeerConnState::Online)
                    .count();
                let st_c = store_c.get_file_status(&file_id).unwrap();
                msgs_c == 3
                    && online_c >= 2
                    && st_c.as_ref().is_some_and(|s| {
                        s.chunks_present_locally == 0 && s.complete_cluster_replicas == 2
                    })
            })
            .await,
            "Light Node C failed to sync OpLog/holders from both Full Nodes"
        );

        // Trigger on-demand multi-source pull on Light Node C -> MUST pull concurrently from BOTH A and B!
        let summary = mesh_c.fetch_file_chunks(file_id, false).await.unwrap();
        assert_eq!(summary.chunks_fetched, 10);
        assert_eq!(
            summary.sources_used.len(),
            2,
            "expected multi-source pull from both Full Nodes A and B"
        );

        // Simulate disconnect / partial resume: delete 3 chunks locally on C, re-fetch -> ONLY 3 chunks fetched!
        let manifest_c = store_c.get_file_manifest(&file_id).unwrap().unwrap();
        for ch in &manifest_c.chunks[0..3] {
            let _ = std::fs::remove_file(chunks_c.chunk_path(&ch.chunk_hash));
            store_c.remove_local_chunk(&ch.chunk_hash).unwrap();
        }
        assert_eq!(
            store_c
                .list_missing_chunks_for_file(&file_id)
                .unwrap()
                .len(),
            3
        );

        let resume_summary = mesh_c.fetch_file_chunks(file_id, false).await.unwrap();
        assert_eq!(resume_summary.chunks_fetched, 3);

        // Export assembled file on C and verify exact BLAKE3 match against original
        let exported = tmp.path().join("c-exported.mkv");
        chunks_c.export_file(&file_id, &exported).unwrap();
        let exported_bytes = std::fs::read(&exported).unwrap();
        assert_eq!(*blake3::hash(&exported_bytes).as_bytes(), original_blake3);

        mesh_a.shutdown().await;
        mesh_b.shutdown().await;
        mesh_c.shutdown().await;
    }
}

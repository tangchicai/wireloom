use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use thiserror::Error;
use tokio::sync::Notify;
use tracing::{debug, info};
use wireloom_core::{DAEMON_VERSION, WireLoomCore};
use wireloom_crypto::now_unix_ms;
use wireloom_proto::ipc::v1::{HelloAck, IpcEnvelope, Pong, event, ipc_envelope};
use wireloom_proto::{IPC_PROTOCOL_MAJOR, IPC_PROTOCOL_MINOR};

use crate::transport::{FramedUdsConnection, UdsListener};

#[derive(Debug, Error)]
pub enum IpcServerError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub struct IpcServer {
    socket_path: PathBuf,
    connected_clients: Arc<AtomicU32>,
    connected_viewers: Arc<AtomicU32>,
    shutdown: Arc<Notify>,
}

impl IpcServer {
    pub fn start(core: WireLoomCore, socket_path: &Path) -> Result<Self, IpcServerError> {
        let mut listener = UdsListener::bind(socket_path)?;
        let connected_clients = Arc::new(AtomicU32::new(0));
        let connected_viewers = Arc::new(AtomicU32::new(0));
        let shutdown = Arc::new(Notify::new());
        let path_owned = socket_path.to_path_buf();

        let clients_c = connected_clients.clone();
        let viewers_c = connected_viewers.clone();
        let shutdown_c = shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    maybe_conn = listener.accept() => {
                        match maybe_conn {
                            Some(conn) => {
                                let core_c = core.clone();
                                let clients_cc = clients_c.clone();
                                let viewers_cc = viewers_c.clone();
                                tokio::spawn(async move {
                                    handle_ipc_client(core_c, conn, clients_cc, viewers_cc).await;
                                });
                            }
                            None => break,
                        }
                    }
                    _ = shutdown_c.notified() => break,
                }
            }
        });

        info!(
            "wireloomd AF_UNIX IPC listening on {}",
            path_owned.display()
        );
        Ok(Self {
            socket_path: path_owned,
            connected_clients,
            connected_viewers,
            shutdown,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn connected_clients(&self) -> u32 {
        self.connected_clients.load(Ordering::Relaxed)
    }

    pub fn shutdown(&self) {
        self.shutdown.notify_waiters();
    }
}

async fn handle_ipc_client(
    core: WireLoomCore,
    mut conn: FramedUdsConnection,
    connected_clients: Arc<AtomicU32>,
    connected_viewers: Arc<AtomicU32>,
) {
    // 1. First frame MUST be Hello handshake
    let first = match conn.rx.recv().await {
        Some(f) => f,
        None => return,
    };
    let (corr_id, hello) = match first.body {
        Some(ipc_envelope::Body::Hello(h)) => (first.correlation_id, h),
        _ => return,
    };

    let (node_id, fingerprint, display_name) = core
        .node_identity_summary()
        .unwrap_or_else(|_| (vec![], String::new(), String::new()));

    if hello.protocol_major != IPC_PROTOCOL_MAJOR {
        let ack = IpcEnvelope {
            correlation_id: corr_id,
            body: Some(ipc_envelope::Body::HelloAck(HelloAck {
                protocol_major: IPC_PROTOCOL_MAJOR,
                protocol_minor: IPC_PROTOCOL_MINOR,
                daemon_version: DAEMON_VERSION.to_string(),
                node_id,
                node_fingerprint: fingerprint,
                display_name,
                accepted: false,
                reject_reason: format!(
                    "incompatible IPC major version: client={}, daemon={}",
                    hello.protocol_major, IPC_PROTOCOL_MAJOR
                ),
            })),
        };
        let _ = conn.tx.send(ack).await;
        return;
    }

    let subscriptions: HashSet<String> = hello
        .subscriptions
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let subscribe_all = subscriptions.contains("all");

    let ack = IpcEnvelope {
        correlation_id: corr_id,
        body: Some(ipc_envelope::Body::HelloAck(HelloAck {
            protocol_major: IPC_PROTOCOL_MAJOR,
            protocol_minor: IPC_PROTOCOL_MINOR,
            daemon_version: DAEMON_VERSION.to_string(),
            node_id,
            node_fingerprint: fingerprint,
            display_name,
            accepted: true,
            reject_reason: String::new(),
        })),
    };
    if conn.tx.send(ack).await.is_err() {
        return;
    }

    let is_viewer = hello.client_kind.eq_ignore_ascii_case("viewer");
    connected_clients.fetch_add(1, Ordering::Relaxed);
    if is_viewer {
        connected_viewers.fetch_add(1, Ordering::AcqRel);
    }
    debug!(
        "IPC client connected: kind={} version={}",
        hello.client_kind, hello.client_version
    );

    // 2. Spawn broadcast event forwarder if subscribed
    let event_tx = conn.tx.clone();
    let mut events_rx = core.subscribe_events();
    let event_task = if subscribe_all || !subscriptions.is_empty() {
        Some(tokio::spawn(async move {
            loop {
                match events_rx.recv().await {
                    Ok(ev) => {
                        if !subscribe_all && !event_matches_subs(&ev, &subscriptions) {
                            continue;
                        }
                        let env = IpcEnvelope {
                            correlation_id: 0,
                            body: Some(ipc_envelope::Body::Event(ev)),
                        };
                        if event_tx.send(env).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }))
    } else {
        None
    };

    // 3. Process requests & pings
    while let Some(env) = conn.rx.recv().await {
        match env.body {
            Some(ipc_envelope::Body::Request(req)) => {
                let clients_now = connected_clients.load(Ordering::Relaxed);
                let resp = core.handle_request(req, clients_now).await;
                let reply = IpcEnvelope {
                    correlation_id: env.correlation_id,
                    body: Some(ipc_envelope::Body::Response(resp)),
                };
                if conn.tx.send(reply).await.is_err() {
                    break;
                }
            }
            Some(ipc_envelope::Body::Ping(p)) => {
                let pong = IpcEnvelope {
                    correlation_id: env.correlation_id,
                    body: Some(ipc_envelope::Body::Pong(Pong {
                        nonce: p.nonce,
                        echoed_at_ms: now_unix_ms(),
                    })),
                };
                if conn.tx.send(pong).await.is_err() {
                    break;
                }
            }
            _ => {}
        }
    }

    if let Some(h) = event_task {
        h.abort();
    }
    connected_clients.fetch_sub(1, Ordering::Relaxed);
    if is_viewer {
        let prev = connected_viewers.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            core.on_last_viewer_disconnected().await;
        }
    }
}

fn event_matches_subs(ev: &wireloom_proto::ipc::v1::Event, subs: &HashSet<String>) -> bool {
    match &ev.payload {
        Some(event::Payload::PeerPresenceChanged(_))
        | Some(event::Payload::PeerBookUpdated(_))
        | Some(event::Payload::AdaptersChanged(_))
        | Some(event::Payload::ClusterStateChanged(_)) => subs.contains("presence"),
        Some(event::Payload::ChatMessageReceived(_)) => subs.contains("chat"),
        Some(event::Payload::ChunkTransferProgress(_)) => subs.contains("storage"),
        Some(event::Payload::MediaTelemetry(_)) => subs.contains("media") || subs.contains("voice"),
        Some(event::Payload::ForzaStateChanged(_)) => subs.contains("media") || subs.contains("forza"),
        Some(event::Payload::GameStateChanged(_)) => {
            subs.contains("chat") || subs.contains("games") || subs.contains("presence")
        }
        None => false,
    }
}

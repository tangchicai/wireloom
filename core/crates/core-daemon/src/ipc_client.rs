use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tokio::sync::{Mutex, mpsc, oneshot};
use wireloom_proto::ipc::v1::{
    Event, Hello, HelloAck, IpcEnvelope, Ping, Request, Response, ipc_envelope,
};
use wireloom_proto::{IPC_PROTOCOL_MAJOR, IPC_PROTOCOL_MINOR};

use crate::transport::connect_uds;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug, Error)]
pub enum IpcClientError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("handshake rejected: {0}")]
    HandshakeRejected(String),
    #[error("ipc connection closed")]
    Closed,
    #[error("request timed out")]
    Timeout,
    #[error("unexpected response type")]
    UnexpectedResponse,
}

pub struct IpcClient {
    hello_ack: HelloAck,
    tx: mpsc::Sender<IpcEnvelope>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<IpcEnvelope>>>>,
    next_corr_id: AtomicU64,
    events_rx: Option<mpsc::Receiver<Event>>,
}

impl IpcClient {
    pub async fn connect(
        socket_path: &Path,
        client_kind: &str,
        client_version: &str,
        subscriptions: Vec<String>,
    ) -> Result<Self, IpcClientError> {
        Self::connect_with_protocol(
            socket_path,
            IPC_PROTOCOL_MAJOR,
            IPC_PROTOCOL_MINOR,
            client_kind,
            client_version,
            subscriptions,
        )
        .await
    }

    pub async fn connect_with_protocol(
        socket_path: &Path,
        protocol_major: u32,
        protocol_minor: u32,
        client_kind: &str,
        client_version: &str,
        subscriptions: Vec<String>,
    ) -> Result<Self, IpcClientError> {
        let mut conn = connect_uds(socket_path).await?;
        let hello = IpcEnvelope {
            correlation_id: 1,
            body: Some(ipc_envelope::Body::Hello(Hello {
                protocol_major,
                protocol_minor,
                client_kind: client_kind.to_string(),
                client_version: client_version.to_string(),
                subscriptions,
            })),
        };
        conn.tx
            .send(hello)
            .await
            .map_err(|_| IpcClientError::Closed)?;

        let ack_env = tokio::time::timeout(Duration::from_secs(5), conn.rx.recv())
            .await
            .map_err(|_| IpcClientError::Timeout)?
            .ok_or(IpcClientError::Closed)?;
        let ack = match ack_env.body {
            Some(ipc_envelope::Body::HelloAck(a)) => a,
            _ => return Err(IpcClientError::UnexpectedResponse),
        };
        if !ack.accepted {
            return Err(IpcClientError::HandshakeRejected(ack.reject_reason));
        }

        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<IpcEnvelope>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (events_tx, events_rx) = mpsc::channel::<Event>(256);

        let pending_c = pending.clone();
        tokio::spawn(async move {
            while let Some(env) = conn.rx.recv().await {
                if env.correlation_id == 0 {
                    if let Some(ipc_envelope::Body::Event(ev)) = env.body {
                        let _ = events_tx.send(ev).await;
                    }
                    continue;
                }
                if let Some(waiter) = pending_c.lock().await.remove(&env.correlation_id) {
                    let _ = waiter.send(env);
                }
            }
            // Drop all pending waiters on disconnect
            pending_c.lock().await.clear();
        });

        Ok(Self {
            hello_ack: ack,
            tx: conn.tx,
            pending,
            next_corr_id: AtomicU64::new(2),
            events_rx: Some(events_rx),
        })
    }

    pub fn hello_ack(&self) -> &HelloAck {
        &self.hello_ack
    }

    pub fn take_event_receiver(&mut self) -> Option<mpsc::Receiver<Event>> {
        self.events_rx.take()
    }

    pub async fn request(&self, req: Request) -> Result<Response, IpcClientError> {
        let id = self.next_corr_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending.lock().await.insert(id, resp_tx);

        let env = IpcEnvelope {
            correlation_id: id,
            body: Some(ipc_envelope::Body::Request(req)),
        };
        if self.tx.send(env).await.is_err() {
            self.pending.lock().await.remove(&id);
            return Err(IpcClientError::Closed);
        }

        let reply = tokio::time::timeout(Duration::from_secs(10), resp_rx)
            .await
            .map_err(|_| IpcClientError::Timeout)?
            .map_err(|_| IpcClientError::Closed)?;
        match reply.body {
            Some(ipc_envelope::Body::Response(r)) => Ok(r),
            _ => Err(IpcClientError::UnexpectedResponse),
        }
    }

    pub async fn ping(&self, nonce: u64) -> Result<u64, IpcClientError> {
        let id = self.next_corr_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        self.pending.lock().await.insert(id, resp_tx);

        let env = IpcEnvelope {
            correlation_id: id,
            body: Some(ipc_envelope::Body::Ping(Ping {
                nonce,
                sent_at_ms: now_unix_ms(),
            })),
        };
        self.tx
            .send(env)
            .await
            .map_err(|_| IpcClientError::Closed)?;
        let reply = tokio::time::timeout(Duration::from_secs(5), resp_rx)
            .await
            .map_err(|_| IpcClientError::Timeout)?
            .map_err(|_| IpcClientError::Closed)?;
        match reply.body {
            Some(ipc_envelope::Body::Pong(p)) => Ok(p.nonce),
            _ => Err(IpcClientError::UnexpectedResponse),
        }
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use wireloom_core::{CoreConfig, WireLoomCore};
    use wireloom_proto::ipc::v1::{
        GetStatusRequest, InitClusterRequest, ListAdaptersRequest, NodeRole,
        UpdateLocalEndpointsRequest, event, request, response,
    };

    /// Full AF_UNIX IPC Conformance Test:
    /// 1. Rejects incompatible protocol_major cleanly.
    /// 2. Connects two concurrent thin-head clients ("avalonia" + "qt6") to one daemon.
    /// 3. Verifies Ping/Pong, GetStatus, ListAdapters, InitCluster, and simultaneous broadcast Event delivery!
    #[tokio::test]
    async fn af_unix_multi_head_ipc_conformance() {
        let tmp = tempfile::tempdir().unwrap();
        let sock_path = tmp.path().join("ipc.sock");

        let core = WireLoomCore::start(CoreConfig {
            in_memory: true,
            display_name: "daemon-test".into(),
            listen_port: 0,
            bind_ip_override: Some(Ipv4Addr::LOCALHOST),
            mtu_override: Some(1408),
            ..Default::default()
        })
        .await
        .unwrap();

        let server = crate::IpcServer::start(core.clone(), &sock_path).unwrap();

        // 1. Version mismatch rejection
        let bad =
            IpcClient::connect_with_protocol(&sock_path, 99, 0, "bad-client", "0.1", vec![]).await;
        assert!(matches!(bad, Err(IpcClientError::HandshakeRejected(_))));

        // 2. Two concurrent desktop thin heads attaching to the same wireloomd
        let mut head_avalonia =
            IpcClient::connect(&sock_path, "avalonia", "0.1.0", vec!["all".into()])
                .await
                .unwrap();
        let mut head_qt6 = IpcClient::connect(&sock_path, "qt6", "0.1.0", vec!["all".into()])
            .await
            .unwrap();
        assert_eq!(head_avalonia.hello_ack().display_name, "daemon-test");
        assert_eq!(
            head_qt6.hello_ack().node_id,
            head_avalonia.hello_ack().node_id
        );

        let mut ev_a = head_avalonia.take_event_receiver().unwrap();
        let mut ev_q = head_qt6.take_event_receiver().unwrap();

        assert_eq!(head_avalonia.ping(777).await.unwrap(), 777);

        // 3. GetStatus reflects 2 connected IPC clients & effective MTU 1408
        let status_resp = head_avalonia
            .request(Request {
                payload: Some(request::Payload::GetStatus(GetStatusRequest {})),
            })
            .await
            .unwrap();
        assert!(status_resp.ok);
        let status = match status_resp.payload {
            Some(response::Payload::GetStatus(s)) => s,
            other => panic!("unexpected status payload: {other:?}"),
        };
        assert_eq!(status.connected_ipc_clients, 2);
        assert_eq!(status.effective_mtu, 1408);

        // 4. ListAdapters works cleanly over AF_UNIX
        let adapters_resp = head_qt6
            .request(Request {
                payload: Some(request::Payload::ListAdapters(ListAdaptersRequest {
                    refresh: false,
                })),
            })
            .await
            .unwrap();
        assert!(adapters_resp.ok);

        // 5. InitCluster from Avalonia head broadcasts ClusterStateChanged to BOTH Avalonia & Qt6 heads!
        let init_resp = head_avalonia
            .request(Request {
                payload: Some(request::Payload::InitCluster(InitClusterRequest {
                    display_name: "desktop-main".into(),
                    role: NodeRole::Full as i32,
                    advertise_endpoints: vec!["10.240.0.2:41900".into()],
                })),
            })
            .await
            .unwrap();
        assert!(init_resp.ok);

        let got_a = tokio::time::timeout(Duration::from_secs(3), ev_a.recv())
            .await
            .unwrap()
            .unwrap();
        let got_q = tokio::time::timeout(Duration::from_secs(3), ev_q.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            got_a.payload,
            Some(event::Payload::ClusterStateChanged(ref c)) if c.initialized
        ));
        assert!(matches!(
            got_q.payload,
            Some(event::Payload::ClusterStateChanged(ref c)) if c.initialized
        ));

        // 6. UpdateLocalEndpoints increments sequence and broadcasts to both heads
        let upd_resp = head_qt6
            .request(Request {
                payload: Some(request::Payload::UpdateLocalEndpoints(
                    UpdateLocalEndpointsRequest {
                        endpoints: vec!["10.240.0.3:41900".into()],
                    },
                )),
            })
            .await
            .unwrap();
        assert!(upd_resp.ok);

        // Drain ClusterStateChanged from step 6
        let _ = tokio::time::timeout(Duration::from_secs(2), ev_a.recv()).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), ev_q.recv()).await;

        // 7. M2 Chat over AF_UNIX: Avalonia head sends Chinese message -> Qt6 head receives broadcast & FTS5 searches it
        let send_resp = head_avalonia
            .request(Request {
                payload: Some(request::Payload::SendMessage(
                    wireloom_proto::ipc::v1::SendMessageRequest {
                        channel_id: "general".into(),
                        body_text: "多端同屏测试 50Mbps 超高清投屏".into(),
                        ..Default::default()
                    },
                )),
            })
            .await
            .unwrap();
        assert!(send_resp.ok);

        let chat_ev_q = tokio::time::timeout(Duration::from_secs(3), ev_q.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            chat_ev_q.payload,
            Some(event::Payload::ChatMessageReceived(ref c))
                if c.message.as_ref().is_some_and(|m| m.body_text.contains("超高清投屏"))
        ));

        let search_resp = head_qt6
            .request(Request {
                payload: Some(request::Payload::ListMessages(
                    wireloom_proto::ipc::v1::ListMessagesRequest {
                        channel_id: "general".into(),
                        limit: 20,
                        search_query: "投屏".into(),
                        ..Default::default()
                    },
                )),
            })
            .await
            .unwrap();
        assert!(search_resp.ok);
        let found = match search_resp.payload {
            Some(response::Payload::ListMessages(r)) => r.messages,
            other => panic!("unexpected list messages payload: {other:?}"),
        };
        assert_eq!(found.len(), 1);

        server.shutdown();
        core.shutdown().await;
    }
}

use std::net::Ipv4Addr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use tracing_subscriber::EnvFilter;
use wireloom_chunks::ChunkStore;
use wireloom_core::{CoreConfig, WireLoomCore, capabilities};
use wireloom_crypto::{
    ClusterSecret, INVITE_VERSION, NodeId, NodeIdentity, decode_and_verify_invite, decode_hex,
    encode_hex, encode_invite, now_unix_ms, verify_peer_card,
};
use wireloom_daemon::{IpcClient, IpcServer, default_socket_path};
use wireloom_net::{
    AdapterKind, AdapterSettings, RawAdapterSnapshot, RawInterfaceType, classify_adapters,
    derive_media_payload_bytes, derive_udp_payload_bytes,
};
use wireloom_proto::ipc::v1::{
    self as ipc, AddPeerRequest, CreateChannelRequest, CreateInviteRequest, DeleteMessageRequest,
    EditMessageRequest, FetchFileRequest, GetFileStatusRequest, GetStatusRequest,
    InitClusterRequest, JoinClusterRequest, ListAdaptersRequest, ListChannelsRequest,
    ListFilesRequest, ListMessagesRequest, ListPeersRequest, PutFileRequest, ReconnectPeersRequest,
    Request, ScreenShareActionRequest, SendMessageRequest, SetAdapterOverrideRequest,
    UpdateLocalEndpointsRequest, VoiceActionRequest, event, request, response,
};
use wireloom_proto::wire::v1::{InvitePayload, PexPeerCard, WireNodeRole};
use wireloom_store::CoreStore;

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliRole {
    Full,
    Light,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliAdapterKind {
    Proxy,
    Wireguard,
    Physical,
    Bridge,
    Loopback,
    Other,
    Clear,
}

#[derive(Debug, Parser)]
#[command(
    name = "wireloom-cli",
    version,
    about = "First-class headless CLI for WireLoom core daemon"
)]
struct Cli {
    /// Path to wireloomd AF_UNIX socket
    #[arg(long, global = true, env = "WIRELOOM_SOCKET")]
    socket: Option<PathBuf>,

    /// Emit machine-readable JSON output
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run embedded core daemon in foreground (first-class headless replication node mode)
    Daemon {
        #[command(subcommand)]
        action: DaemonCmd,
    },
    /// Show live daemon status, identity, bound WireGuard endpoints, and peer counts
    Status,
    /// Manage WireGuard cluster identity and single-line invite codes
    Cluster {
        #[command(subcommand)]
        action: ClusterCmd,
    },
    /// Inspect network adapters, WireGuard peers, PEX address updates, and reconnects
    Net {
        #[command(subcommand)]
        action: NetCmd,
    },
    /// Local-First OpLog chat channels, messages, edits, tombstones, and CJK FTS5 search
    Chat {
        #[command(subcommand)]
        action: ChatCmd,
    },
    /// Mini ChunkStore content-addressed files, replica inspection, and multi-source fetch
    File {
        #[command(subcommand)]
        action: FileCmd,
    },
    /// Low-latency Opus voice rooms (join/leave/mute/unmute/status over P0 DSCP EF UDP)
    Voice {
        #[command(subcommand)]
        action: VoiceCmd,
    },
    /// 50Mbps / 60~120fps screen share (1408 MTU DF=1 + Leopard RS-FEC + NACK/PLI + SHM viewer)
    Screen {
        #[command(subcommand)]
        action: ScreenCmd,
    },
    /// Subscribe to real-time IPC events pushed by wireloomd
    Events,
    /// Run full offline self-test (crypto, BLAKE3, SQLite OpLog+FTS5, ChunkStore, MTU; x86-64-v2 SIGILL gate)
    SelfTest,
}

#[derive(Debug, Subcommand)]
enum DaemonCmd {
    Run {
        #[arg(long, env = "WIRELOOM_DATA_DIR")]
        data_dir: Option<PathBuf>,
        #[arg(long, env = "WIRELOOM_NODE_NAME")]
        name: Option<String>,
        #[arg(long, value_enum, env = "WIRELOOM_ROLE", default_value_t = CliRole::Full)]
        role: CliRole,
        #[arg(long, env = "WIRELOOM_LISTEN_PORT", default_value_t = 41900)]
        listen_port: u16,
        #[arg(long, env = "WIRELOOM_BIND_IP")]
        bind_ip: Option<Ipv4Addr>,
        #[arg(long, env = "WIRELOOM_MTU")]
        mtu: Option<u32>,
        #[arg(long = "wg-cidr", env = "WIRELOOM_WG_CIDRS", value_delimiter = ',')]
        wg_cidrs: Vec<String>,
        #[arg(long = "proxy-cidr", env = "WIRELOOM_PROXY_CIDRS", value_delimiter = ',')]
        proxy_cidrs: Vec<String>,
        #[arg(long = "advertise", env = "WIRELOOM_ADVERTISE", value_delimiter = ',')]
        advertise_endpoints: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ClusterCmd {
    Init {
        #[arg(long)]
        name: String,
        #[arg(long, value_enum, default_value_t = CliRole::Full)]
        role: CliRole,
        #[arg(long = "advertise")]
        advertise: Vec<String>,
    },
    Invite {
        #[arg(long, default_value_t = 0)]
        ttl_seconds: u64,
        #[arg(long = "endpoint")]
        endpoints: Vec<String>,
    },
    Join {
        invite_code: String,
        #[arg(long)]
        name: String,
        #[arg(long, value_enum, default_value_t = CliRole::Full)]
        role: CliRole,
        #[arg(long = "advertise")]
        advertise: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum NetCmd {
    Adapters {
        #[arg(long)]
        refresh: bool,
    },
    Peers,
    AddPeer {
        #[arg(long)]
        node_id_hex: String,
        #[arg(long)]
        name: String,
        #[arg(long = "endpoint", required = true)]
        endpoints: Vec<String>,
        #[arg(long, value_enum, default_value_t = CliRole::Full)]
        role: CliRole,
    },
    UpdateEndpoints {
        #[arg(required = true)]
        endpoints: Vec<String>,
    },
    Reconnect,
    OverrideAdapter {
        adapter: String,
        #[arg(value_enum)]
        kind: CliAdapterKind,
    },
}

#[derive(Debug, Subcommand)]
enum ChatCmd {
    /// List synced chat channels
    Channels,
    /// Create or update a channel via OpLog
    CreateChannel {
        channel_id: String,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long, default_value = "")]
        topic: String,
    },
    /// Send a message (optionally attaching a local file stored in Mini ChunkStore)
    Send {
        #[arg(long, default_value = "general")]
        channel: String,
        text: String,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Edit an existing message by 64-char hex event_id
    Edit {
        event_id_hex: String,
        new_text: String,
    },
    /// Soft-delete (Tombstone-Wins) a message by 64-char hex event_id
    Delete { event_id_hex: String },
    /// List or full-text search (CJK FTS5) messages in a channel
    List {
        #[arg(long, default_value = "general")]
        channel: String,
        #[arg(long, default_value_t = 100)]
        limit: u32,
        #[arg(long, default_value = "")]
        search: String,
    },
}

#[derive(Debug, Subcommand)]
enum FileCmd {
    /// Chunk a local file with BLAKE3 into Mini ChunkStore and register manifest in OpLog
    Put {
        local_path: PathBuf,
        #[arg(long, default_value = "general")]
        channel: String,
        #[arg(long, default_value = "")]
        mime: String,
    },
    /// List all known file manifests and replica status
    List {
        #[arg(long, default_value = "")]
        channel: String,
    },
    /// Show detailed chunk presence and holder count for a file_id
    Status { file_id_hex: String },
    /// Multi-source fetch missing chunks (with resume) and optionally export assembled file
    Fetch {
        file_id_hex: String,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        pin: bool,
    },
}

#[derive(Debug, Subcommand)]
enum VoiceCmd {
    /// Join a voice room (opens PipeWire/WASAPI audio + Opus 48kHz + AEC3/NS/AGC2)
    Join {
        #[arg(long, default_value = "general")]
        room: String,
    },
    /// Leave the active voice room and release audio devices
    Leave,
    /// Mute local microphone capture
    Mute,
    /// Unmute local microphone capture
    Unmute,
    /// Toggle microphone mute state
    ToggleMute,
    /// Query current voice session state (active / muted)
    Status,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliVideoSource {
    Auto,
    Portal,
    Test,
}

#[derive(Debug, Subcommand)]
enum ScreenCmd {
    /// Start screen sharing (10/25/50/80 Mbps, 60/120 fps, 1408 MTU DF=1 + RS-FEC)
    Share {
        #[arg(long, default_value_t = 50)]
        bitrate: u32,
        #[arg(long, default_value_t = 60)]
        fps: u32,
        #[arg(long, default_value_t = 0)]
        mtu: u32,
        #[arg(long, value_enum, default_value_t = CliVideoSource::Auto)]
        source: CliVideoSource,
        #[arg(long)]
        peer: Option<String>,
    },
    /// Stop active screen share
    StopShare,
    /// Start watching a remote sharer (writes decoded frames to SHM ring for wireloom-viewer)
    Watch {
        #[arg(long)]
        peer: Option<String>,
    },
    /// Stop watching remote screen share
    StopWatch,
    /// Send a P1 PLI immediate IDR keyframe request
    Pli {
        #[arg(long)]
        peer: Option<String>,
    },
    /// Query active share/watch state, negotiated MTU, codec, zero-copy status, and SHM path
    Status,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let socket_path = cli.socket.unwrap_or_else(default_socket_path);

    match cli.command {
        Commands::SelfTest => {
            run_self_test(cli.json)?;
            return Ok(());
        }
        Commands::Daemon {
            action:
                DaemonCmd::Run {
                    data_dir,
                    name,
                    role,
                    listen_port,
                    bind_ip,
                    mtu,
                    wg_cidrs,
                    proxy_cidrs,
                    advertise_endpoints,
                },
        } => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
                )
                .init();
            let wire_role = match role {
                CliRole::Full => WireNodeRole::Full,
                CliRole::Light => WireNodeRole::Light,
            };
            let caps = match role {
                CliRole::Full => {
                    capabilities::FULL_REPLICA
                        | capabilities::HEADLESS_CLI
                        | capabilities::AUDIO_OPUS
                        | capabilities::SCREEN_SHARE_50MBPS
                }
                CliRole::Light => capabilities::HEADLESS_CLI | capabilities::AUDIO_OPUS,
            };
            let mut cfg = CoreConfig {
                data_dir,
                in_memory: false,
                role: wire_role,
                listen_port,
                bind_ip_override: bind_ip,
                mtu_override: mtu,
                wg_cidrs,
                proxy_cidrs,
                advertise_endpoints,
                capabilities_bits: caps,
                ..Default::default()
            };
            if let Some(n) = name {
                cfg.display_name = n;
            }
            let core = WireLoomCore::start(cfg).await?;
            let server = IpcServer::start(core.clone(), &socket_path)?;
            tracing::info!(
                "wireloom headless daemon running on {:?}, socket={}",
                core.mesh().local_addr().ok(),
                server.socket_path().display()
            );
            #[cfg(unix)]
            {
                use tokio::signal::unix::{SignalKind, signal};
                let mut sigterm = signal(SignalKind::terminate()).ok();
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = async {
                        if let Some(ref mut s) = sigterm {
                            let _ = s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            server.shutdown();
            core.shutdown().await;
            return Ok(());
        }
        Commands::Events => {
            let mut client = IpcClient::connect(
                &socket_path,
                "cli",
                env!("CARGO_PKG_VERSION"),
                vec!["all".into()],
            )
            .await
            .with_context(|| format!("failed to connect to {}", socket_path.display()))?;
            let mut rx = client
                .take_event_receiver()
                .context("event stream unavailable")?;
            while let Some(ev) = rx.recv().await {
                if cli.json {
                    println!("{}", format_event_json(&ev));
                } else {
                    println!("{}", format_event_human(&ev));
                }
            }
            return Ok(());
        }
        other => {
            let client = IpcClient::connect(&socket_path, "cli", env!("CARGO_PKG_VERSION"), vec![])
                .await
                .with_context(|| {
                    format!(
                        "failed to connect to wireloomd at {} (is wireloomd running?)",
                        socket_path.display()
                    )
                })?;
            handle_rpc_command(client, other, cli.json).await?;
        }
    }

    Ok(())
}

async fn handle_rpc_command(client: IpcClient, cmd: Commands, as_json: bool) -> Result<()> {
    match cmd {
        Commands::Status => {
            let resp = send_ok(
                &client,
                Request {
                    payload: Some(request::Payload::GetStatus(GetStatusRequest {})),
                },
            )
            .await?;
            let Some(response::Payload::GetStatus(s)) = resp.payload else {
                bail!("unexpected response payload");
            };
            if as_json {
                println!(
                    "{}",
                    json!({
                        "daemon_version": s.daemon_version,
                        "node_id": encode_hex(&s.node_id),
                        "fingerprint": s.fingerprint,
                        "display_name": s.display_name,
                        "role": role_label(s.role),
                        "cluster_initialized": s.cluster_initialized,
                        "cluster_id": s.cluster_id_hex,
                        "bound_listen_addrs": s.bound_listen_addrs,
                        "advertised_endpoints": s.advertised_endpoints,
                        "endpoint_seq": s.endpoint_seq,
                        "effective_mtu": s.effective_mtu,
                        "online_peers": s.online_peer_count,
                        "total_peers": s.total_peer_count,
                        "connected_ipc_clients": s.connected_ipc_clients,
                    })
                );
            } else {
                println!("WireLoom Daemon v{}", s.daemon_version);
                println!("  Node:      {} ({})", s.display_name, s.fingerprint);
                println!("  Node ID:   {}", encode_hex(&s.node_id));
                println!("  Role:      {}", role_label(s.role));
                println!(
                    "  Cluster:   {}",
                    if s.cluster_initialized {
                        s.cluster_id_hex
                    } else {
                        "not initialized".into()
                    }
                );
                println!("  Listen:    {:?}", s.bound_listen_addrs);
                println!(
                    "  Advertise: {:?} (seq={})",
                    s.advertised_endpoints, s.endpoint_seq
                );
                println!(
                    "  MTU:       {} (IPv4 UDP={}B, media={}B)",
                    s.effective_mtu,
                    derive_udp_payload_bytes(s.effective_mtu, false),
                    derive_media_payload_bytes(s.effective_mtu, false)
                );
                println!(
                    "  Peers:     {}/{} online | IPC clients: {}",
                    s.online_peer_count, s.total_peer_count, s.connected_ipc_clients
                );
            }
        }
        Commands::Cluster { action } => match action {
            ClusterCmd::Init {
                name,
                role,
                advertise,
            } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::InitCluster(InitClusterRequest {
                            display_name: name,
                            role: cli_role_to_ipc(role) as i32,
                            advertise_endpoints: advertise,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::InitCluster(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!(
                        "{}",
                        json!({ "cluster_id": r.cluster_id_hex, "invite_code": r.invite_code })
                    );
                } else {
                    println!("Cluster initialized: {}", r.cluster_id_hex);
                    println!("Invite code:\n{}", r.invite_code);
                }
            }
            ClusterCmd::Invite {
                ttl_seconds,
                endpoints,
            } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::CreateInvite(CreateInviteRequest {
                            ttl_seconds,
                            override_endpoints: endpoints,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::CreateInvite(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!("{}", json!({ "invite_code": r.invite_code }));
                } else {
                    println!("{}", r.invite_code);
                }
            }
            ClusterCmd::Join {
                invite_code,
                name,
                role,
                advertise,
            } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::JoinCluster(JoinClusterRequest {
                            invite_code,
                            display_name: name,
                            role: cli_role_to_ipc(role) as i32,
                            advertise_endpoints: advertise,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::JoinCluster(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!(
                        "{}",
                        json!({
                            "cluster_id": r.cluster_id_hex,
                            "seed_peer": r.seed_peer.map(|p| p.display_name)
                        })
                    );
                } else {
                    println!("Joined cluster {}", r.cluster_id_hex);
                    if let Some(p) = r.seed_peer {
                        println!(
                            "Seed peer registered: {} ({}) {:?}",
                            p.display_name, p.fingerprint, p.endpoints
                        );
                    }
                }
            }
        },
        Commands::Net { action } => match action {
            NetCmd::Adapters { refresh } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::ListAdapters(ListAdaptersRequest {
                            refresh,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::ListAdapters(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    let list: Vec<_> = r
                        .adapters
                        .iter()
                        .map(|a| {
                            json!({
                                "id": a.id,
                                "name": a.name,
                                "description": a.description,
                                "kind": adapter_kind_label(a.kind),
                                "is_up": a.is_up,
                                "ipv4": format!("{}/{}", a.ipv4_address, a.prefix_len),
                                "gateway": a.gateway,
                                "mtu": a.mtu,
                                "media_payload_bytes": a.derived_media_payload_bytes,
                                "selected_bind": a.is_selected_bind,
                            })
                        })
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    println!(
                        "{:<14} {:<6} {:<18} {:<6} {:<6} {:<4} NAME",
                        "KIND", "STATE", "IPV4", "MTU", "MEDIA", "BIND"
                    );
                    for a in r.adapters {
                        println!(
                            "{:<14} {:<6} {:<18} {:<6} {:<6} {:<4} {} ({})",
                            adapter_kind_label(a.kind),
                            if a.is_up { "UP" } else { "DOWN" },
                            format!("{}/{}", a.ipv4_address, a.prefix_len),
                            a.mtu,
                            a.derived_media_payload_bytes,
                            if a.is_selected_bind { "*" } else { "-" },
                            a.name,
                            a.description
                        );
                    }
                }
            }
            NetCmd::Peers => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::ListPeers(ListPeersRequest {})),
                    },
                )
                .await?;
                let Some(response::Payload::ListPeers(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    let list: Vec<_> = r
                        .peers
                        .iter()
                        .map(|p| {
                            json!({
                                "node_id": encode_hex(&p.node_id),
                                "fingerprint": p.fingerprint,
                                "display_name": p.display_name,
                                "role": role_label(p.role),
                                "state": peer_state_label(p.state),
                                "rtt_ms": p.rtt_ms,
                                "link_kind": adapter_kind_label(p.link_kind),
                                "effective_mtu": p.effective_mtu,
                                "endpoint_seq": p.endpoint_seq,
                                "endpoints": p.endpoints,
                                "active_endpoint": p.active_endpoint,
                                "is_self": p.is_self,
                            })
                        })
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    println!(
                        "{:<10} {:<16} {:<8} {:<6} {:<7} {:<5} ENDPOINTS",
                        "FINGER", "NAME", "STATE", "ROLE", "RTT", "MTU"
                    );
                    for p in r.peers {
                        let name = if p.is_self {
                            format!("{} (self)", p.display_name)
                        } else {
                            p.display_name
                        };
                        println!(
                            "{:<10} {:<16} {:<8} {:<6} {:<7} {:<5} {:?}",
                            p.fingerprint,
                            name,
                            peer_state_label(p.state),
                            role_label(p.role),
                            format!("{}ms", p.rtt_ms),
                            p.effective_mtu,
                            p.endpoints
                        );
                    }
                }
            }
            NetCmd::AddPeer {
                node_id_hex,
                name,
                endpoints,
                role,
            } => {
                let node_id = NodeId::from_hex(&node_id_hex)?;
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::AddPeer(AddPeerRequest {
                            node_id: node_id.to_vec(),
                            display_name: name,
                            endpoints,
                            role: cli_role_to_ipc(role) as i32,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::AddPeer(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!("{}", json!({ "added": r.peer.map(|p| p.fingerprint) }));
                } else if let Some(p) = r.peer {
                    println!("Peer added: {} ({})", p.display_name, p.fingerprint);
                }
            }
            NetCmd::UpdateEndpoints { endpoints } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::UpdateLocalEndpoints(
                            UpdateLocalEndpointsRequest { endpoints },
                        )),
                    },
                )
                .await?;
                let Some(response::Payload::UpdateLocalEndpoints(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!(
                        "{}",
                        json!({ "endpoint_seq": r.new_endpoint_seq, "endpoints": r.endpoints })
                    );
                } else {
                    println!(
                        "Updated local endpoints (seq={}): {:?}",
                        r.new_endpoint_seq, r.endpoints
                    );
                }
            }
            NetCmd::Reconnect => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::ReconnectPeers(ReconnectPeersRequest {})),
                    },
                )
                .await?;
                let Some(response::Payload::ReconnectPeers(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!("{}", json!({ "triggered_peers": r.triggered_peers }));
                } else {
                    println!("Triggered reconnect for {} peer(s).", r.triggered_peers);
                }
            }
            NetCmd::OverrideAdapter { adapter, kind } => {
                let proto_kind = match kind {
                    CliAdapterKind::Proxy => ipc::AdapterKind::ProxyTun,
                    CliAdapterKind::Wireguard => ipc::AdapterKind::WireguardTun,
                    CliAdapterKind::Physical => ipc::AdapterKind::PhysicalLan,
                    CliAdapterKind::Bridge => ipc::AdapterKind::VirtualBridge,
                    CliAdapterKind::Loopback => ipc::AdapterKind::Loopback,
                    CliAdapterKind::Other => ipc::AdapterKind::Other,
                    CliAdapterKind::Clear => ipc::AdapterKind::Unspecified,
                };
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::SetAdapterOverride(
                            SetAdapterOverrideRequest {
                                adapter_id_or_name: adapter,
                                kind: proto_kind as i32,
                            },
                        )),
                    },
                )
                .await?;
                let Some(response::Payload::SetAdapterOverride(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!("{}", json!({ "adapters_count": r.adapters.len() }));
                } else {
                    println!("Adapter override updated ({} adapters).", r.adapters.len());
                }
            }
        },
        Commands::Chat { action } => match action {
            ChatCmd::Channels => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::ListChannels(ListChannelsRequest {})),
                    },
                )
                .await?;
                let Some(response::Payload::ListChannels(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    let list: Vec<_> = r
                        .channels
                        .iter()
                        .map(|c| json!({ "id": c.channel_id, "name": c.name, "topic": c.topic }))
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    for c in r.channels {
                        println!("#{} ({}) - {}", c.channel_id, c.name, c.topic);
                    }
                }
            }
            ChatCmd::CreateChannel {
                channel_id,
                name,
                topic,
            } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::CreateChannel(CreateChannelRequest {
                            channel_id,
                            name,
                            topic,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::CreateChannel(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!("{}", json!({ "channel": r.channel.map(|c| c.channel_id) }));
                } else if let Some(c) = r.channel {
                    println!("Channel created: #{} ({})", c.channel_id, c.name);
                }
            }
            ChatCmd::Send {
                channel,
                text,
                file,
            } => {
                let attachment_file_id = if let Some(path) = file {
                    let abs = std::fs::canonicalize(&path).unwrap_or(path);
                    let f_resp = send_ok(
                        &client,
                        Request {
                            payload: Some(request::Payload::PutFile(PutFileRequest {
                                local_path: abs.to_string_lossy().into_owned(),
                                channel_id: channel.clone(),
                                mime_type: String::new(),
                            })),
                        },
                    )
                    .await?;
                    match f_resp.payload {
                        Some(response::Payload::PutFile(pf)) => {
                            pf.manifest.map(|m| m.file_id).unwrap_or_default()
                        }
                        _ => bail!("unexpected PutFile response"),
                    }
                } else {
                    Vec::new()
                };

                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::SendMessage(SendMessageRequest {
                            channel_id: channel,
                            body_text: text,
                            attachment_file_id,
                            ..Default::default()
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::SendMessage(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if let Some(m) = r.message {
                    if as_json {
                        println!("{}", message_json(&m));
                    } else {
                        println!(
                            "Sent [{}] #{}: {}",
                            &encode_hex(&m.event_id)[..12],
                            m.channel_id,
                            m.body_text
                        );
                    }
                }
            }
            ChatCmd::Edit {
                event_id_hex,
                new_text,
            } => {
                let target = decode_hex(&event_id_hex)?;
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::EditMessage(EditMessageRequest {
                            target_event_id: target,
                            new_body_text: new_text,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::EditMessage(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!(
                        "{}",
                        json!({ "message": r.message.as_ref().map(message_json) })
                    );
                } else if let Some(m) = r.message {
                    println!(
                        "Edited [{}]: {}",
                        &encode_hex(&m.event_id)[..12],
                        m.body_text
                    );
                }
            }
            ChatCmd::Delete { event_id_hex } => {
                let target = decode_hex(&event_id_hex)?;
                let _ = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::DeleteMessage(DeleteMessageRequest {
                            target_event_id: target,
                        })),
                    },
                )
                .await?;
                if as_json {
                    println!("{}", json!({ "deleted": true, "event_id": event_id_hex }));
                } else {
                    println!("Deleted (tombstone written): {event_id_hex}");
                }
            }
            ChatCmd::List {
                channel,
                limit,
                search,
            } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::ListMessages(ListMessagesRequest {
                            channel_id: channel,
                            limit,
                            search_query: search,
                            ..Default::default()
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::ListMessages(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    let list: Vec<_> = r.messages.iter().map(message_json).collect();
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    for m in r.messages {
                        let eid = encode_hex(&m.event_id);
                        let body = if m.is_deleted {
                            "<deleted>".to_string()
                        } else if m.is_edited {
                            format!("{} (edited)", m.body_text)
                        } else {
                            m.body_text
                        };
                        let att = if m.attachment_file_id.len() == 32 {
                            format!(" [file:{}]", &encode_hex(&m.attachment_file_id)[..12])
                        } else {
                            String::new()
                        };
                        println!("[{}] <{}> {}{}", &eid[..12], m.sender_name, body, att);
                    }
                }
            }
        },
        Commands::File { action } => match action {
            FileCmd::Put {
                local_path,
                channel,
                mime,
            } => {
                let abs = std::fs::canonicalize(&local_path).unwrap_or(local_path);
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::PutFile(PutFileRequest {
                            local_path: abs.to_string_lossy().into_owned(),
                            channel_id: channel,
                            mime_type: mime,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::PutFile(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if let Some(m) = r.manifest {
                    if as_json {
                        println!("{}", file_manifest_json(&m));
                    } else {
                        println!(
                            "Stored file {} ({} bytes, {} chunks @ {}B, local {}/{}, replicas={})",
                            encode_hex(&m.file_id),
                            m.total_bytes,
                            m.total_chunks,
                            m.chunk_size,
                            m.chunks_present_locally,
                            m.total_chunks,
                            m.complete_cluster_replicas
                        );
                    }
                }
            }
            FileCmd::List { channel } => {
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::ListFiles(ListFilesRequest {
                            channel_id: channel,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::ListFiles(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    let list: Vec<_> = r.files.iter().map(file_manifest_json).collect();
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    println!(
                        "{:<14} {:<10} {:<10} {:<4} FILENAME",
                        "FILE_ID", "SIZE", "LOCAL", "RF"
                    );
                    for m in r.files {
                        println!(
                            "{:<14} {:<10} {:<10} {:<4} {}",
                            &encode_hex(&m.file_id)[..12],
                            m.total_bytes,
                            format!("{}/{}", m.chunks_present_locally, m.total_chunks),
                            m.complete_cluster_replicas,
                            m.filename
                        );
                    }
                }
            }
            FileCmd::Status { file_id_hex } => {
                let fid = decode_hex(&file_id_hex)?;
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::GetFileStatus(GetFileStatusRequest {
                            file_id: fid,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::GetFileStatus(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if let Some(m) = r.manifest {
                    if as_json {
                        println!("{}", file_manifest_json(&m));
                    } else {
                        println!("File:     {} ({})", m.filename, m.mime_type);
                        println!("ID:       {}", encode_hex(&m.file_id));
                        println!(
                            "Size:     {} bytes ({} chunks @ {}B)",
                            m.total_bytes, m.total_chunks, m.chunk_size
                        );
                        println!("Local:    {}/{}", m.chunks_present_locally, m.total_chunks);
                        println!(
                            "Replicas: {} complete | {} known holder(s)",
                            m.complete_cluster_replicas,
                            m.holder_node_ids.len()
                        );
                    }
                }
            }
            FileCmd::Fetch {
                file_id_hex,
                out,
                pin,
            } => {
                let fid = decode_hex(&file_id_hex)?;
                let export_path = out
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let resp = send_ok(
                    &client,
                    Request {
                        payload: Some(request::Payload::FetchFile(FetchFileRequest {
                            file_id: fid,
                            export_path,
                            pin,
                        })),
                    },
                )
                .await?;
                let Some(response::Payload::FetchFile(r)) = resp.payload else {
                    bail!("unexpected response payload");
                };
                if as_json {
                    println!(
                        "{}",
                        json!({
                            "chunks_fetched": r.chunks_fetched,
                            "sources_used": r.sources_used,
                            "exported_path": r.exported_path,
                            "manifest": r.manifest.as_ref().map(file_manifest_json),
                        })
                    );
                } else {
                    println!(
                        "Fetched {} missing chunk(s) from {} source(s).",
                        r.chunks_fetched, r.sources_used
                    );
                    if !r.exported_path.is_empty() {
                        println!("Exported verified file to: {}", r.exported_path);
                    }
                }
            }
        },
        Commands::Voice { action } => {
            let (act_str, room_id) = match action {
                VoiceCmd::Join { room } => ("join", room),
                VoiceCmd::Leave => ("leave", "general".to_string()),
                VoiceCmd::Mute => ("mute", "general".to_string()),
                VoiceCmd::Unmute => ("unmute", "general".to_string()),
                VoiceCmd::ToggleMute => ("toggle_mute", "general".to_string()),
                VoiceCmd::Status => ("status", "general".to_string()),
            };
            let resp = send_ok(
                &client,
                Request {
                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                        action: act_str.to_string(),
                        room_id: room_id.clone(),
                        ..Default::default()
                    })),
                },
            )
            .await?;
            let Some(response::Payload::VoiceAction(v)) = resp.payload else {
                bail!("unexpected response payload");
            };
            if as_json {
                println!(
                    "{}",
                    json!({
                        "action": act_str,
                        "room": room_id,
                        "active": v.active,
                        "muted": v.muted,
                    })
                );
            } else {
                println!(
                    "Voice ({act_str}): active={} | muted={}",
                    v.active, v.muted
                );
            }
        }
        Commands::Screen { action } => {
            let (act_str, peer_hex, bitrate, fps, mtu) = match action {
                ScreenCmd::Share {
                    bitrate,
                    fps,
                    mtu,
                    source,
                    peer,
                } => {
                    let act = match source {
                        CliVideoSource::Auto => "start_share",
                        CliVideoSource::Portal => "start_share_portal",
                        CliVideoSource::Test => "start_share_test",
                    };
                    (act, peer, bitrate, fps, mtu)
                }
                ScreenCmd::StopShare => ("stop_share", None, 0, 0, 0),
                ScreenCmd::Watch { peer } => ("watch", peer, 0, 0, 0),
                ScreenCmd::StopWatch => ("stop_watch", None, 0, 0, 0),
                ScreenCmd::Pli { peer } => ("pli", peer, 0, 0, 0),
                ScreenCmd::Status => ("status", None, 0, 0, 0),
            };
            let target_node_id = match peer_hex {
                Some(h) => decode_hex(&h)?,
                None => Vec::new(),
            };
            let resp = send_ok(
                &client,
                Request {
                    payload: Some(request::Payload::ScreenShareAction(
                        ScreenShareActionRequest {
                            action: act_str.to_string(),
                            target_node_id,
                            target_bitrate_mbps: bitrate,
                            target_fps: fps,
                            mtu_override: mtu,
                        },
                    )),
                },
            )
            .await?;
            let Some(response::Payload::ScreenShareAction(s)) = resp.payload else {
                bail!("unexpected response payload");
            };
            if as_json {
                println!(
                    "{}",
                    json!({
                        "action": act_str,
                        "active": s.active,
                        "sharing": s.sharing,
                        "watching": s.watching,
                        "negotiated_mtu": s.negotiated_mtu,
                        "codec": s.codec,
                        "zero_copy_active": s.zero_copy_active,
                        "frame_shm_path": s.frame_shm_path,
                    })
                );
            } else {
                println!(
                    "Screen ({act_str}): sharing={} | watching={} | MTU {} | codec={} | zero_copy={}",
                    s.sharing, s.watching, s.negotiated_mtu, s.codec, s.zero_copy_active
                );
                if !s.frame_shm_path.is_empty() {
                    println!("  Frame SHM: {}", s.frame_shm_path);
                }
            }
        }
        Commands::Daemon { .. } | Commands::Events | Commands::SelfTest => unreachable!(),
    }
    Ok(())
}

async fn send_ok(client: &IpcClient, req: Request) -> Result<ipc::Response> {
    let resp = client.request(req).await?;
    if !resp.ok {
        let err = resp.error.unwrap_or_default();
        bail!("[{}] {}", err.code, err.message);
    }
    Ok(resp)
}

/// Offline self-test exercising BLAKE3, Ed25519, SQLite WAL + OpLog + CJK FTS5, Mini ChunkStore,
/// and WireGuard/ProxyTun adapter classification (also serves as QEMU x86-64-v2 SIGILL gate).
fn run_self_test(as_json: bool) -> Result<()> {
    // 1. BLAKE3 multi-megabyte hash
    let blob = vec![0xA5u8; 4 * 1024 * 1024];
    let hash_hex = encode_hex(blake3::hash(&blob).as_bytes());

    // 2. Ed25519 identity + PexPeerCard sign/verify + Invite round-trip
    let id = NodeIdentity::generate();
    let secret = ClusterSecret::generate();
    let mut card = PexPeerCard {
        node_id: vec![],
        display_name: "selftest-node".into(),
        role: WireNodeRole::Full as i32,
        endpoint_seq: 1,
        endpoints: vec!["10.240.0.2:41900".into()],
        capabilities_bits: 1,
        updated_at_ms: now_unix_ms(),
        signature: vec![],
        avatar_file_id: vec![],
    };
    id.sign_peer_card(&mut card);
    assert_eq!(verify_peer_card(&card)?, id.node_id());
    let code = encode_invite(&InvitePayload {
        version: INVITE_VERSION,
        cluster_secret: secret.as_bytes().to_vec(),
        seed_card: Some(card.clone()),
        wg_hint_cidrs: vec!["10.240.0.0/16".into()],
        created_at_ms: now_unix_ms(),
        expires_at_ms: 0,
    });
    let (decoded_sec, decoded_card, _) = decode_and_verify_invite(&code, now_unix_ms())?;
    assert_eq!(decoded_sec.cluster_id(), secret.cluster_id());
    assert_eq!(decoded_card.display_name, "selftest-node");

    // 3. SQLite WAL store + OpLog + Chinese FTS5 + Mini ChunkStore
    let store = CoreStore::open_in_memory()?;
    store.load_or_init_local_state("selftest", WireNodeRole::Full, 1)?;
    store.upsert_verified_peer_card(&card)?;
    store.append_send_message("general", "自检：50Mbps 超高清投屏与分布式分块存储", None)?;
    let hits = store.list_messages("general", 10, "投屏")?;
    assert_eq!(hits.len(), 1);

    let tmp = tempfile::tempdir()?;
    let chunks = ChunkStore::open(tmp.path().join("chunks"), store.clone())?;
    let sample = tmp.path().join("selftest.bin");
    std::fs::write(&sample, vec![0x5Au8; 16384])?;
    let (mf, _) = chunks.put_file(&sample, "general", "", Some(4096), true)?;
    let mut fid = [0u8; 32];
    fid.copy_from_slice(&mf.file_id);
    store.append_register_file_manifest(mf)?;
    let out_file = tmp.path().join("exported.bin");
    chunks.export_file(&fid, &out_file)?;
    assert_eq!(std::fs::read(&out_file)?.len(), 16384);

    // 4. Adapter classifier & 1408 MTU payload verification
    let snaps = vec![
        RawAdapterSnapshot {
            id: "wg0".into(),
            name: "wg0".into(),
            description: "WireGuard".into(),
            interface_type: RawInterfaceType::Tunnel,
            is_up: true,
            interface_index: 2,
            ipv4_address: Ipv4Addr::new(10, 240, 0, 2),
            prefix_len: 24,
            gateway: None,
            mtu: 1408,
        },
        RawAdapterSnapshot {
            id: "sb".into(),
            name: "singbox_tun".into(),
            description: "sing-box".into(),
            interface_type: RawInterfaceType::Tunnel,
            is_up: true,
            interface_index: 3,
            ipv4_address: Ipv4Addr::new(172, 19, 0, 1),
            prefix_len: 30,
            gateway: None,
            mtu: 9000,
        },
    ];
    let adapters = classify_adapters(&snaps, &AdapterSettings::default());
    assert_eq!(adapters[0].kind, AdapterKind::WireGuardTun);
    assert_eq!(adapters[1].kind, AdapterKind::ProxyTun);
    assert_eq!(derive_media_payload_bytes(1408, false), 1352);

    // 5. Post-Quantum TLS 1.3 (X25519MLKEM768) + aws-lc-rs ChaCha20-Poly1305 (x86-64-v2 SIGILL gate)
    let pq_kx = wireloom_net::run_tls_pq_self_test()?;

    // 6. M4 Opus 48kHz + In-Band FEC + WebRTC AEC3/NS/AGC2 + AdaptiveJitterBuffer (x86-64-v2 SIGILL gate)
    let (audio_samples, audio_level_db) =
        wireloom_audio::run_audio_self_test().map_err(anyhow::Error::msg)?;

    // 7. M5 1408 MTU DF=1 Video Framing + Leopard RS-FEC + Shared-Memory Triple-Buffer (x86-64-v2 SIGILL gate)
    let (video_shard_1408, video_recovered_bytes) =
        wireloom_video::run_video_self_test().map_err(anyhow::Error::msg)?;

    if as_json {
        println!(
            "{}",
            json!({
                "ok": true,
                "blake3_4m": hash_hex,
                "fts5_cjk_hits": hits.len(),
                "mtu_1408_media_payload": 1352,
                "tls13_pq_kx": pq_kx,
                "audio_decoded_samples": audio_samples,
                "audio_level_db": audio_level_db,
                "video_shard_1408": video_shard_1408,
                "video_fec_recovered_bytes": video_recovered_bytes,
            })
        );
    } else {
        println!("WireLoom self-test PASSED");
        println!("  BLAKE3 4MiB: {}", &hash_hex[..16]);
        println!(
            "  Ed25519 + Invite + SQLite OpLog + CJK FTS5 + ChunkStore + Classifier(MTU=1408->1352B): OK"
        );
        println!("  TLS 1.3 Post-Quantum (aws-lc-rs): OK (preferred kx={pq_kx})");
        println!(
            "  Opus 48kHz + In-Band FEC + AEC3/NS/AGC2 + JitterBuffer: OK ({audio_samples} samples, {audio_level_db:.1} dBFS)"
        );
        println!(
            "  Video 1408 MTU ({video_shard_1408}B shard) + Leopard RS-FEC + SHM Triple-Buffer: OK ({video_recovered_bytes}B recovered)"
        );
    }
    Ok(())
}

fn message_json(m: &ipc::ChatMessage) -> serde_json::Value {
    json!({
        "event_id": encode_hex(&m.event_id),
        "channel_id": m.channel_id,
        "sender_node_id": encode_hex(&m.sender_node_id),
        "sender_name": m.sender_name,
        "hlc_physical_ms": m.hlc_physical_ms,
        "hlc_logical": m.hlc_logical,
        "body_text": m.body_text,
        "is_deleted": m.is_deleted,
        "is_edited": m.is_edited,
        "synced": m.synced,
        "attachment_file_id": if m.attachment_file_id.is_empty() { None } else { Some(encode_hex(&m.attachment_file_id)) },
    })
}

fn file_manifest_json(m: &ipc::FileManifestInfo) -> serde_json::Value {
    json!({
        "file_id": encode_hex(&m.file_id),
        "filename": m.filename,
        "mime_type": m.mime_type,
        "total_bytes": m.total_bytes,
        "chunk_size": m.chunk_size,
        "total_chunks": m.total_chunks,
        "chunks_present_locally": m.chunks_present_locally,
        "complete_cluster_replicas": m.complete_cluster_replicas,
        "holders": m.holder_node_ids.iter().map(|h| encode_hex(h)).collect::<Vec<_>>(),
        "channel_id": m.channel_id,
    })
}

fn cli_role_to_ipc(role: CliRole) -> ipc::NodeRole {
    match role {
        CliRole::Full => ipc::NodeRole::Full,
        CliRole::Light => ipc::NodeRole::Light,
    }
}

fn role_label(role: i32) -> &'static str {
    match ipc::NodeRole::try_from(role).unwrap_or(ipc::NodeRole::Unspecified) {
        ipc::NodeRole::Full => "FULL",
        ipc::NodeRole::Light => "LIGHT",
        ipc::NodeRole::Unspecified => "UNSPEC",
    }
}

fn peer_state_label(state: i32) -> &'static str {
    match ipc::PeerConnectionState::try_from(state).unwrap_or(ipc::PeerConnectionState::Unspecified)
    {
        ipc::PeerConnectionState::Online => "ONLINE",
        ipc::PeerConnectionState::Connecting => "CONNECT",
        ipc::PeerConnectionState::Offline => "OFFLINE",
        ipc::PeerConnectionState::Unspecified => "UNKNOWN",
    }
}

fn adapter_kind_label(kind: i32) -> &'static str {
    match ipc::AdapterKind::try_from(kind).unwrap_or(ipc::AdapterKind::Unspecified) {
        ipc::AdapterKind::ProxyTun => "ProxyTun",
        ipc::AdapterKind::WireguardTun => "WireGuardTun",
        ipc::AdapterKind::PhysicalLan => "PhysicalLan",
        ipc::AdapterKind::VirtualBridge => "VirtualBridge",
        ipc::AdapterKind::Loopback => "Loopback",
        ipc::AdapterKind::Other => "Other",
        ipc::AdapterKind::Unspecified => "Unspecified",
    }
}

fn format_event_json(ev: &ipc::Event) -> String {
    let kind = match &ev.payload {
        Some(event::Payload::PeerPresenceChanged(p)) => json!({
            "type": "peer_presence_changed",
            "peer": p.peer.as_ref().map(|x| json!({
                "name": x.display_name,
                "fingerprint": x.fingerprint,
                "state": peer_state_label(x.state),
                "rtt_ms": x.rtt_ms,
                "mtu": x.effective_mtu,
            }))
        }),
        Some(event::Payload::PeerBookUpdated(p)) => json!({
            "type": "peer_book_updated",
            "reason": p.reason,
            "peer": p.peer.as_ref().map(|x| x.display_name.clone()),
        }),
        Some(event::Payload::ClusterStateChanged(c)) => json!({
            "type": "cluster_state_changed",
            "initialized": c.initialized,
            "cluster_id": c.cluster_id_hex,
            "endpoint_seq": c.endpoint_seq,
        }),
        Some(event::Payload::AdaptersChanged(a)) => json!({
            "type": "adapters_changed",
            "count": a.adapters.len(),
        }),
        Some(event::Payload::ChatMessageReceived(c)) => json!({
            "type": "chat_message_received",
            "message": c.message.as_ref().map(message_json),
        }),
        Some(event::Payload::ChunkTransferProgress(p)) => json!({
            "type": "chunk_transfer_progress",
            "file_id": encode_hex(&p.file_id),
            "completed_chunks": p.completed_chunks,
            "total_chunks": p.total_chunks,
            "bytes_per_sec": p.bytes_per_sec,
            "active_sources": p.active_sources,
        }),
        Some(event::Payload::MediaTelemetry(t)) => json!({
            "type": "media_telemetry",
            "video_bitrate_kbps": t.video_bitrate_kbps,
            "video_fps": t.video_fps,
            "rtt_ms": t.rtt_ms,
            "effective_mtu": t.effective_mtu,
            "packet_loss_percent": t.packet_loss_percent,
            "fec_overhead_percent": t.fec_overhead_percent,
            "voice_level_db": t.voice_level_db,
            "zero_copy_active": t.zero_copy_active,
        }),
        _ => json!({ "type": "other" }),
    };
    json!({ "seq": ev.event_seq, "ts": ev.timestamp_ms, "event": kind }).to_string()
}

fn format_event_human(ev: &ipc::Event) -> String {
    match &ev.payload {
        Some(event::Payload::PeerPresenceChanged(p)) => {
            if let Some(peer) = &p.peer {
                format!(
                    "[#{}] PRESENCE {} ({}) -> {} rtt={}ms mtu={}",
                    ev.event_seq,
                    peer.display_name,
                    peer.fingerprint,
                    peer_state_label(peer.state),
                    peer.rtt_ms,
                    peer.effective_mtu
                )
            } else {
                format!("[#{}] PRESENCE <empty>", ev.event_seq)
            }
        }
        Some(event::Payload::PeerBookUpdated(p)) => {
            let name = p
                .peer
                .as_ref()
                .map(|x| x.display_name.as_str())
                .unwrap_or("?");
            format!(
                "[#{}] PEER_BOOK ({}) updated: {}",
                ev.event_seq, p.reason, name
            )
        }
        Some(event::Payload::ClusterStateChanged(c)) => format!(
            "[#{}] CLUSTER initialized={} id={} seq={}",
            ev.event_seq, c.initialized, c.cluster_id_hex, c.endpoint_seq
        ),
        Some(event::Payload::AdaptersChanged(a)) => {
            format!(
                "[#{}] ADAPTERS refreshed ({} total)",
                ev.event_seq,
                a.adapters.len()
            )
        }
        Some(event::Payload::ChatMessageReceived(c)) => {
            if let Some(m) = &c.message {
                format!(
                    "[#{}] CHAT #{} <{}>: {}",
                    ev.event_seq,
                    m.channel_id,
                    m.sender_name,
                    if m.is_deleted {
                        "<deleted>"
                    } else {
                        &m.body_text
                    }
                )
            } else {
                format!("[#{}] CHAT <empty>", ev.event_seq)
            }
        }
        Some(event::Payload::ChunkTransferProgress(p)) => format!(
            "[#{}] CHUNK {} {}/{} ({} B/s, {} sources)",
            ev.event_seq,
            &encode_hex(&p.file_id)[..12],
            p.completed_chunks,
            p.total_chunks,
            p.bytes_per_sec,
            p.active_sources
        ),
        Some(event::Payload::MediaTelemetry(t)) => format!(
            "[#{}] MEDIA voice={:.1}dBFS rtt={}ms mtu={} loss={:.2}% video={:.1}Mbps@{:.1}fps fec={:.1}% zc={}",
            ev.event_seq,
            t.voice_level_db,
            t.rtt_ms,
            t.effective_mtu,
            t.packet_loss_percent,
            t.video_bitrate_kbps as f32 / 1000.0,
            t.video_fps,
            t.fec_overhead_percent,
            if t.zero_copy_active { "ON" } else { "OFF" }
        ),
        _ => format!("[#{}] EVENT", ev.event_seq),
    }
}

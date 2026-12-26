use std::net::Ipv4Addr;
use std::path::PathBuf;

use clap::{Parser, ValueEnum};
use tracing_subscriber::EnvFilter;
use wireloom_core::{CoreConfig, WireLoomCore, capabilities};
use wireloom_daemon::{IpcServer, default_socket_path};
use wireloom_proto::wire::v1::WireNodeRole;

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CliRole {
    Full,
    Light,
}

#[derive(Debug, Parser)]
#[command(name = "wireloomd", version, about = "WireLoom core local daemon")]
struct Args {
    /// Directory for SQLite database and local state
    #[arg(long, env = "WIRELOOM_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Path to AF_UNIX IPC socket
    #[arg(long, env = "WIRELOOM_SOCKET")]
    socket: Option<PathBuf>,

    /// Human-readable node name
    #[arg(long, env = "WIRELOOM_NODE_NAME")]
    name: Option<String>,

    /// Node replication role (full = desktop/server RF=2 replica; light = portable/mobile)
    #[arg(long, value_enum, env = "WIRELOOM_ROLE", default_value_t = CliRole::Full)]
    role: CliRole,

    /// UDP/QUIC listen port (default 14900, below Linux ephemeral range 32768-60999)
    #[arg(long, env = "WIRELOOM_LISTEN_PORT", default_value_t = 14900)]
    listen_port: u16,

    /// Explicit IPv4 address to bind (defaults to WireGuard TUN or Physical LAN)
    #[arg(long, env = "WIRELOOM_BIND_IP")]
    bind_ip: Option<Ipv4Addr>,

    /// Optional MTU override (default: auto-read from bound WireGuard interface, e.g. 1408)
    #[arg(long, env = "WIRELOOM_MTU")]
    mtu: Option<u32>,

    /// Additional WireGuard CIDRs (repeatable, e.g. --wg-cidr 10.240.0.0/16)
    #[arg(long = "wg-cidr", env = "WIRELOOM_WG_CIDRS", value_delimiter = ',')]
    wg_cidrs: Vec<String>,

    /// Additional Proxy TUN CIDRs to exclude (repeatable)
    #[arg(long = "proxy-cidr", env = "WIRELOOM_PROXY_CIDRS", value_delimiter = ',')]
    proxy_cidrs: Vec<String>,

    /// Explicit advertised endpoints (repeatable, e.g. 10.240.0.2:14900)
    #[arg(long = "advertise", env = "WIRELOOM_ADVERTISE", value_delimiter = ',')]
    advertise_endpoints: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let role = match args.role {
        CliRole::Full => WireNodeRole::Full,
        CliRole::Light => WireNodeRole::Light,
    };
    let caps = match args.role {
        CliRole::Full => {
            capabilities::FULL_REPLICA
                | capabilities::HEADLESS_CLI
                | capabilities::AUDIO_OPUS
                | capabilities::SCREEN_SHARE_50MBPS
        }
        CliRole::Light => capabilities::HEADLESS_CLI | capabilities::AUDIO_OPUS,
    };

    let mut cfg = CoreConfig {
        data_dir: args.data_dir,
        in_memory: false,
        role,
        listen_port: args.listen_port,
        bind_ip_override: args.bind_ip,
        mtu_override: args.mtu,
        wg_cidrs: args.wg_cidrs,
        proxy_cidrs: args.proxy_cidrs,
        advertise_endpoints: args.advertise_endpoints,
        capabilities_bits: caps,
        ..Default::default()
    };
    if let Some(name) = args.name {
        cfg.display_name = name;
    }

    let socket_path = args.socket.unwrap_or_else(default_socket_path);
    let core = WireLoomCore::start(cfg).await?;
    let server = IpcServer::start(core.clone(), &socket_path)?;

    tracing::info!(
        "wireloomd started (listen={:?}, socket={})",
        core.mesh().local_addr().ok(),
        server.socket_path().display()
    );

    wait_for_shutdown_signal().await;
    tracing::info!("shutting down wireloomd...");
    server.shutdown();
    core.shutdown().await;
    Ok(())
}

async fn wait_for_shutdown_signal() {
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
}

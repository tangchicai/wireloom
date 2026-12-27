use std::io;
use std::path::{Path, PathBuf};

use prost::Message;
use tokio::sync::mpsc;
use wireloom_proto::IPC_MAX_FRAME_BYTES;
use wireloom_proto::ipc::v1::IpcEnvelope;

/// Cross-platform default AF_UNIX socket path for local desktop GUI heads & CLI.
pub fn default_socket_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR")
            && !runtime.trim().is_empty()
        {
            return PathBuf::from(runtime).join("wireloom").join("ipc.sock");
        }
        PathBuf::from("/tmp").join("wireloom").join("ipc.sock")
    }
    #[cfg(windows)]
    {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("wireloom")
            .join("ipc.sock")
    }
}

const IPC_REUSE_BUF_CAP: usize = 64 * 1024;

pub fn encode_envelope_frame_into(env: &IpcEnvelope, out: &mut Vec<u8>) -> io::Result<()> {
    let payload_len = env.encoded_len();
    if payload_len == 0 || payload_len > IPC_MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid IPC frame size: {payload_len}"),
        ));
    }
    out.clear();
    out.reserve(4 + payload_len);
    out.extend_from_slice(&(payload_len as u32).to_le_bytes());
    env.encode(out)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(())
}

pub fn encode_envelope_frame(env: &IpcEnvelope) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(4 + env.encoded_len());
    encode_envelope_frame_into(env, &mut out)?;
    Ok(out)
}

pub fn decode_envelope_payload(payload: &[u8]) -> io::Result<IpcEnvelope> {
    IpcEnvelope::decode(payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Unified async channel abstraction over platform AF_UNIX sockets.
pub struct FramedUdsConnection {
    pub tx: mpsc::Sender<IpcEnvelope>,
    pub rx: mpsc::Receiver<IpcEnvelope>,
}

/// Unified async listener abstraction over platform AF_UNIX sockets.
pub struct UdsListener {
    accept_rx: mpsc::UnboundedReceiver<FramedUdsConnection>,
    socket_path: PathBuf,
    _shutdown_guard: Option<ShutdownMarker>,
}

struct ShutdownMarker {
    path: PathBuf,
}

impl Drop for ShutdownMarker {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl UdsListener {
    pub fn bind(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        prepare_socket_path(path)?;
        bind_platform_listener(path)
    }

    pub async fn accept(&mut self) -> Option<FramedUdsConnection> {
        self.accept_rx.recv().await
    }

    pub fn path(&self) -> &Path {
        &self.socket_path
    }
}

pub async fn connect_uds(path: &Path) -> io::Result<FramedUdsConnection> {
    connect_platform_stream(path).await
}

fn prepare_socket_path(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    // Probe whether a live daemon is currently listening on this AF_UNIX socket.
    if probe_live_socket(path) {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!(
                "another wireloomd instance is already listening on {}",
                path.display()
            ),
        ));
    }
    std::fs::remove_file(path)?;
    Ok(())
}

#[cfg(unix)]
fn probe_live_socket(path: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

#[cfg(windows)]
fn probe_live_socket(path: &Path) -> bool {
    uds_windows::UnixStream::connect(path).is_ok()
}

#[cfg(unix)]
fn bind_platform_listener(path: &Path) -> io::Result<UdsListener> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::UnixListener::bind(path)?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    let (accept_tx, accept_rx) = mpsc::unbounded_channel();

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (mut reader, mut writer) = stream.into_split();
            let (out_tx, mut out_rx) = mpsc::channel::<IpcEnvelope>(128);
            let (in_tx, in_rx) = mpsc::channel::<IpcEnvelope>(128);

            tokio::spawn(async move {
                let mut tx_buf = Vec::with_capacity(4096);
                while let Some(env) = out_rx.recv().await {
                    if encode_envelope_frame_into(&env, &mut tx_buf).is_err() {
                        break;
                    }
                    if writer.write_all(&tx_buf).await.is_err() {
                        break;
                    }
                    let _ = writer.flush().await;
                    if tx_buf.capacity() > IPC_REUSE_BUF_CAP {
                        tx_buf.clear();
                        tx_buf.shrink_to(IPC_REUSE_BUF_CAP);
                    }
                }
            });

            tokio::spawn(async move {
                let mut payload = Vec::with_capacity(4096);
                loop {
                    let mut len_buf = [0u8; 4];
                    if reader.read_exact(&mut len_buf).await.is_err() {
                        break;
                    }
                    let len = u32::from_le_bytes(len_buf) as usize;
                    if len == 0 || len > IPC_MAX_FRAME_BYTES {
                        break;
                    }
                    payload.resize(len, 0);
                    if reader.read_exact(&mut payload).await.is_err() {
                        break;
                    }
                    let Ok(env) = decode_envelope_payload(&payload) else {
                        break;
                    };
                    if payload.capacity() > IPC_REUSE_BUF_CAP {
                        payload.clear();
                        payload.shrink_to(IPC_REUSE_BUF_CAP);
                    }
                    if in_tx.send(env).await.is_err() {
                        break;
                    }
                }
            });

            if accept_tx
                .send(FramedUdsConnection {
                    tx: out_tx,
                    rx: in_rx,
                })
                .is_err()
            {
                break;
            }
        }
    });

    Ok(UdsListener {
        accept_rx,
        socket_path: path.to_path_buf(),
        _shutdown_guard: Some(ShutdownMarker {
            path: path.to_path_buf(),
        }),
    })
}

#[cfg(unix)]
async fn connect_platform_stream(path: &Path) -> io::Result<FramedUdsConnection> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let stream = tokio::net::UnixStream::connect(path).await?;
    let (mut reader, mut writer) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<IpcEnvelope>(128);
    let (in_tx, in_rx) = mpsc::channel::<IpcEnvelope>(128);

    tokio::spawn(async move {
        let mut tx_buf = Vec::with_capacity(4096);
        while let Some(env) = out_rx.recv().await {
            if encode_envelope_frame_into(&env, &mut tx_buf).is_err() {
                break;
            }
            if writer.write_all(&tx_buf).await.is_err() {
                break;
            }
            let _ = writer.flush().await;
            if tx_buf.capacity() > IPC_REUSE_BUF_CAP {
                tx_buf.clear();
                tx_buf.shrink_to(IPC_REUSE_BUF_CAP);
            }
        }
    });

    tokio::spawn(async move {
        let mut payload = Vec::with_capacity(4096);
        loop {
            let mut len_buf = [0u8; 4];
            if reader.read_exact(&mut len_buf).await.is_err() {
                break;
            }
            let len = u32::from_le_bytes(len_buf) as usize;
            if len == 0 || len > IPC_MAX_FRAME_BYTES {
                break;
            }
            payload.resize(len, 0);
            if reader.read_exact(&mut payload).await.is_err() {
                break;
            }
            let Ok(env) = decode_envelope_payload(&payload) else {
                break;
            };
            if payload.capacity() > IPC_REUSE_BUF_CAP {
                payload.clear();
                payload.shrink_to(IPC_REUSE_BUF_CAP);
            }
            if in_tx.send(env).await.is_err() {
                break;
            }
        }
    });

    Ok(FramedUdsConnection {
        tx: out_tx,
        rx: in_rx,
    })
}

#[cfg(windows)]
fn bridge_windows_uds_stream(stream: uds_windows::UnixStream) -> io::Result<FramedUdsConnection> {
    use std::io::{Read, Write};

    let mut reader = stream;
    let mut writer = reader.try_clone()?;
    let (out_tx, mut out_rx) = mpsc::channel::<IpcEnvelope>(128);
    let (in_tx, in_rx) = mpsc::channel::<IpcEnvelope>(128);

    std::thread::Builder::new()
        .name("wireloom-uds-tx".into())
        .spawn(move || {
            let mut tx_buf = Vec::with_capacity(4096);
            while let Some(env) = out_rx.blocking_recv() {
                if encode_envelope_frame_into(&env, &mut tx_buf).is_err() {
                    break;
                }
                if writer.write_all(&tx_buf).is_err() {
                    break;
                }
                let _ = writer.flush();
                if tx_buf.capacity() > IPC_REUSE_BUF_CAP {
                    tx_buf.clear();
                    tx_buf.shrink_to(IPC_REUSE_BUF_CAP);
                }
            }
            let _ = writer.shutdown(std::net::Shutdown::Both);
        })?;

    std::thread::Builder::new()
        .name("wireloom-uds-rx".into())
        .spawn(move || {
            let mut payload = Vec::with_capacity(4096);
            loop {
                let mut len_buf = [0u8; 4];
                if reader.read_exact(&mut len_buf).is_err() {
                    break;
                }
                let len = u32::from_le_bytes(len_buf) as usize;
                if len == 0 || len > IPC_MAX_FRAME_BYTES {
                    break;
                }
                payload.resize(len, 0);
                if reader.read_exact(&mut payload).is_err() {
                    break;
                }
                let Ok(env) = decode_envelope_payload(&payload) else {
                    break;
                };
                if payload.capacity() > IPC_REUSE_BUF_CAP {
                    payload.clear();
                    payload.shrink_to(IPC_REUSE_BUF_CAP);
                }
                if in_tx.blocking_send(env).is_err() {
                    break;
                }
            }
        })?;

    Ok(FramedUdsConnection {
        tx: out_tx,
        rx: in_rx,
    })
}

#[cfg(windows)]
fn bind_platform_listener(path: &Path) -> io::Result<UdsListener> {
    let listener = uds_windows::UnixListener::bind(path)?;
    let (accept_tx, accept_rx) = mpsc::unbounded_channel();

    std::thread::Builder::new()
        .name("wireloom-uds-accept".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => {
                        if let Ok(conn) = bridge_windows_uds_stream(stream)
                            && accept_tx.send(conn).is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })?;

    Ok(UdsListener {
        accept_rx,
        socket_path: path.to_path_buf(),
        _shutdown_guard: Some(ShutdownMarker {
            path: path.to_path_buf(),
        }),
    })
}

#[cfg(windows)]
async fn connect_platform_stream(path: &Path) -> io::Result<FramedUdsConnection> {
    let path_owned = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let stream = uds_windows::UnixStream::connect(&path_owned)?;
        bridge_windows_uds_stream(stream)
    })
    .await
    .map_err(io::Error::other)?
}

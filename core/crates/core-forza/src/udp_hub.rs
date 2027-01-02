use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use socket2::{Domain, Protocol, Socket, Type};

use crate::analytics::DriverAnalytics;
use crate::cars::CarDatabase;
use crate::parser::{ForzaTelemetryFrame, GameProfile, parse_forza_packet_into};
use crate::shm::{
    FORZA_ACTIVE_AUTO_RESET, FORZA_ACTIVE_DEMO, FORZA_ACTIVE_DEMO_DUAL, FORZA_ACTIVE_DUAL_PK,
    FORZA_ACTIVE_RECORDING, FORZA_ACTIVE_STREAMING, FORZA_ACTIVE_UDP_LISTENING, FORZA_MAX_DRIVERS,
    ForzaShmHeader, ForzaShmWriter, default_forza_shm_path,
};
use crate::simulator::{SimulatorCarPreset, TelemetrySimulator};

/// Callback fired on edge transitions (`idle -> streaming` or `streaming -> idle`),
/// never periodically.
pub type ForzaStateCallback = Arc<dyn Fn(ForzaEdgeState) + Send + Sync>;
/// Callback fired when a local real/demo Forza packet should be broadcast over WireGuard mesh.
pub type ForzaOutboundCallback = Arc<dyn Fn(&[u8]) + Send + Sync>;

#[derive(Clone, Debug, Default)]
pub struct ForzaEdgeState {
    pub active: bool,
    pub udp_listening: bool,
    pub demo_active: bool,
    pub demo_dual: bool,
    pub demo_hz: u32,
    pub use_imperial: bool,
    pub recording: bool,
    pub game_profile: GameProfile,
    pub shm_path: PathBuf,
    pub udp_ports: Vec<u16>,
    pub driver_count: u32,
    pub udp_packets_total: u64,
    pub last_source: String,
    pub auto_reset: bool,
}

#[derive(Clone, Debug)]
pub struct ForzaHubConfig {
    pub shm_path: PathBuf,
    pub udp_ports: Vec<u16>,
    pub custom_cars_path: Option<PathBuf>,
    pub recordings_dir: Option<PathBuf>,
    pub local_driver_name: String,
    pub bind_ip: Ipv4Addr,
    /// When true, immediately binds event-driven blocking UDP listeners (0% idle CPU, 0 idle disk writes).
    pub auto_start_udp: bool,
}

impl Default for ForzaHubConfig {
    fn default() -> Self {
        Self {
            shm_path: default_forza_shm_path(),
            udp_ports: vec![5300, 5555],
            custom_cars_path: None,
            recordings_dir: None,
            local_driver_name: "Local".into(),
            bind_ip: Ipv4Addr::UNSPECIFIED,
            auto_start_udp: false,
        }
    }
}

struct ControlState {
    udp_enabled: bool,
    demo_enabled: bool,
    demo_dual: bool,
    demo_hz: u32,
    use_imperial: bool,
    auto_reset_enabled: bool,
    game_profile: GameProfile,
    recording_enabled: bool,
    primary_driver_id: Option<String>,
    secondary_driver_id: Option<String>,
    reset_requested: bool,
    shutdown: bool,
    /// Local UDP datagrams pushed from OS-blocking per-port listener threads: `(listen_port, src, bytes)`.
    local_udp_queue: Vec<(u16, SocketAddr, Vec<u8>)>,
    /// Remote WireGuard mesh datagrams pushed from `media_transport`: `(driver_id, display_name, bytes)`.
    remote_queue: Vec<(String, String, Vec<u8>)>,
    bind_ip: Ipv4Addr,
    udp_ports: Vec<u16>,
    active_bound_ports: Vec<u16>,
    local_driver_name: String,
    last_source: String,
    driver_count: u32,
}

struct ForzaHubInner {
    cfg: ForzaHubConfig,
    cars: CarDatabase,
    ctrl: Mutex<ControlState>,
    wake_cv: Condvar,
    running: AtomicBool,
    udp_packets_total: AtomicU64,
    on_state: Mutex<Option<ForzaStateCallback>>,
    on_outbound: Mutex<Option<ForzaOutboundCallback>>,
}

#[cfg(unix)]
struct UdpListenerGroup {
    wake_tx_fd: std::os::fd::OwnedFd,
    bound_ports: Vec<u16>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(unix)]
impl UdpListenerGroup {
    fn start(inner: Arc<ForzaHubInner>, bind_ip: Ipv4Addr, ports: &[u16]) -> Self {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

        let mut bound_ports = Vec::new();
        let mut sockets: Vec<(u16, UdpSocket)> = Vec::new();
        for &port in ports {
            if port == 0 || bound_ports.contains(&port) {
                continue;
            }
            let sock = match bind_forza_udp_socket(bind_ip, port, true) {
                Ok(s) => s,
                Err(_) if bind_ip != Ipv4Addr::UNSPECIFIED => {
                    match bind_forza_udp_socket(Ipv4Addr::UNSPECIFIED, port, true) {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::warn!("failed to bind Forza UDP port {port}: {e}");
                            continue;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("failed to bind Forza UDP port {port}: {e}");
                    continue;
                }
            };
            let actual_port = sock.local_addr().map(|a| a.port()).unwrap_or(port);
            bound_ports.push(actual_port);
            sockets.push((actual_port, sock));
            tracing::info!("Forza UDP listener bound on {bind_ip}:{actual_port}");
        }

        let mut pipe_fds = [0i32; 2];
        // SAFETY: `pipe_fds` is a valid 2-int buffer for POSIX pipe creation.
        let pipe_ok = unsafe { libc::pipe(pipe_fds.as_mut_ptr()) } == 0;
        let (wake_rx_fd, wake_tx_fd) = if pipe_ok {
            // SAFETY: freshly created valid pipe fds owned exclusively by this struct/thread.
            unsafe { (OwnedFd::from_raw_fd(pipe_fds[0]), OwnedFd::from_raw_fd(pipe_fds[1])) }
        } else {
            panic!("failed to create Forza UDP wakeup pipe");
        };

        let thread = if !sockets.is_empty() {
            std::thread::Builder::new()
                .name("wl-forza-udp".into())
                .spawn(move || {
                    let mut buf = [0u8; 2048];
                    let mut pfds: Vec<libc::pollfd> = Vec::with_capacity(1 + sockets.len());
                    pfds.push(libc::pollfd {
                        fd: wake_rx_fd.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    });
                    for (_, s) in &sockets {
                        pfds.push(libc::pollfd {
                            fd: s.as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        });
                    }
                    // Strictly kernel-parked poll(-1): 0.00% CPU & 0 wakeups/sec while waiting for FH5/FH6!
                    loop {
                        for p in &mut pfds {
                            p.revents = 0;
                        }
                        // SAFETY: `pfds` points to valid open file descriptors owned by this thread.
                        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1) };
                        if rc < 0 {
                            let err = std::io::Error::last_os_error();
                            if err.kind() == std::io::ErrorKind::Interrupted {
                                continue;
                            }
                            break;
                        }
                        if (pfds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
                            break;
                        }
                        let mut queued_any = false;
                        for (idx, (port, sock)) in sockets.iter().enumerate() {
                            if (pfds[idx + 1].revents & libc::POLLIN) == 0 {
                                continue;
                            }
                            loop {
                                match sock.recv_from(&mut buf) {
                                    Ok((len, src)) if len >= 232 => {
                                        let mut c = inner.ctrl.lock().expect("ctrl lock");
                                        if c.shutdown || !c.udp_enabled {
                                            return;
                                        }
                                        if c.local_udp_queue.len() < 128 {
                                            c.local_udp_queue.push((*port, src, buf[..len].to_vec()));
                                            queued_any = true;
                                        }
                                    }
                                    Ok(_) => continue,
                                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                                    Err(_) => break,
                                }
                            }
                        }
                        if queued_any {
                            inner.wake_cv.notify_one();
                        }
                    }
                })
                .ok()
        } else {
            None
        };

        Self {
            wake_tx_fd,
            bound_ports,
            thread,
        }
    }

    fn stop(mut self) {
        use std::os::fd::AsRawFd;
        let b: u8 = 1;
        // SAFETY: writing 1 byte to our wakeup pipe wakes `poll(-1)` immediately.
        unsafe {
            let _ = libc::write(self.wake_tx_fd.as_raw_fd(), (&b as *const u8).cast(), 1);
        }
        if let Some(jh) = self.thread.take() {
            let _ = jh.join();
        }
    }
}

#[cfg(not(unix))]
struct UdpListenerGroup {
    stop_flag: Arc<AtomicBool>,
    bound_ports: Vec<u16>,
    threads: Vec<JoinHandle<()>>,
}

#[cfg(not(unix))]
impl UdpListenerGroup {
    fn start(inner: Arc<ForzaHubInner>, bind_ip: Ipv4Addr, ports: &[u16]) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let mut bound_ports = Vec::new();
        let mut threads = Vec::new();

        for &port in ports {
            if port == 0 || bound_ports.contains(&port) {
                continue;
            }
            let sock = match bind_forza_udp_socket(bind_ip, port, false) {
                Ok(s) => s,
                Err(_) if bind_ip != Ipv4Addr::UNSPECIFIED => {
                    match bind_forza_udp_socket(Ipv4Addr::UNSPECIFIED, port, false) {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::warn!("failed to bind Forza UDP port {port}: {e}");
                            continue;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("failed to bind Forza UDP port {port}: {e}");
                    continue;
                }
            };
            let actual_port = sock.local_addr().map(|a| a.port()).unwrap_or(port);
            bound_ports.push(actual_port);
            let inner_c = inner.clone();
            let stop_c = stop_flag.clone();
            if let Ok(jh) = std::thread::Builder::new()
                .name(format!("wl-forza-udp-{actual_port}"))
                .spawn(move || {
                    let mut buf = [0u8; 2048];
                    loop {
                        match sock.recv_from(&mut buf) {
                            Ok((len, src)) => {
                                if stop_c.load(Ordering::Acquire) {
                                    break;
                                }
                                if len < 232 {
                                    continue;
                                }
                                let mut c = inner_c.ctrl.lock().expect("ctrl lock");
                                if c.shutdown || !c.udp_enabled {
                                    break;
                                }
                                if c.local_udp_queue.len() < 128 {
                                    c.local_udp_queue.push((actual_port, src, buf[..len].to_vec()));
                                }
                                inner_c.wake_cv.notify_one();
                            }
                            Err(_) => {
                                if stop_c.load(Ordering::Acquire) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(50));
                            }
                        }
                    }
                })
            {
                threads.push(jh);
                tracing::info!("Forza UDP listener bound on {bind_ip}:{actual_port}");
            }
        }

        Self {
            stop_flag,
            bound_ports,
            threads,
        }
    }

    fn stop(self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Ok(poke) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)) {
            for port in &self.bound_ports {
                let _ = poke.send_to(&[0u8], SocketAddrV4::new(Ipv4Addr::LOCALHOST, *port));
            }
        }
        for jh in self.threads {
            let _ = jh.join();
        }
    }
}

fn bind_forza_udp_socket(bind_ip: Ipv4Addr, port: u16, nonblocking: bool) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // On Unix, SO_REUSEADDR eases fast restarts without stealing active UDP ports.
    // On Windows, SO_REUSEADDR allows silently double-binding an occupied UDP port and losing
    // unicast packets to the other process, so leave it off on Windows for honest conflict detection.
    #[cfg(unix)]
    let _ = sock.set_reuse_address(true);
    let _ = sock.set_recv_buffer_size(1024 * 1024);
    sock.bind(&SocketAddrV4::new(bind_ip, port).into())?;
    let std_sock: UdpSocket = sock.into();
    std_sock.set_nonblocking(nonblocking)?;
    Ok(std_sock)
}

/// On-demand / zero-idle Forza telemetry hub.
///
/// Strictly honors zero-idle invariants:
/// - UDP listener threads block indefinitely in kernel `recv_from()` (0.0% CPU, 0 wakeups/sec).
/// - `wl-forza-hub` parks indefinitely on `Condvar::wait` when idle.
/// - `forza-telemetry.shm` is created LAZILY ONLY on the first received packet (>=232B) or Demo start
///   (0 bytes written to disk while armed and waiting for FH5/FH6!).
#[derive(Clone)]
pub struct ForzaHub {
    inner: Arc<ForzaHubInner>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
    udp_listeners: Arc<Mutex<Option<UdpListenerGroup>>>,
}

impl ForzaHub {
    pub fn new(cfg: ForzaHubConfig) -> Self {
        let cars = CarDatabase::load_embedded(cfg.custom_cars_path.clone());
        let bind_ip = cfg.bind_ip;
        let udp_ports = if cfg.udp_ports.is_empty() {
            vec![5300, 5555]
        } else {
            cfg.udp_ports.clone()
        };
        let local_driver_name = cfg.local_driver_name.clone();
        let auto_start_udp = cfg.auto_start_udp;
        let hub = Self {
            inner: Arc::new(ForzaHubInner {
                cfg,
                cars,
                ctrl: Mutex::new(ControlState {
                    udp_enabled: false,
                    demo_enabled: false,
                    demo_dual: false,
                    demo_hz: 120,
                    use_imperial: false,
                    auto_reset_enabled: true,
                    game_profile: GameProfile::Auto,
                    recording_enabled: false,
                    primary_driver_id: None,
                    secondary_driver_id: None,
                    reset_requested: false,
                    shutdown: false,
                    local_udp_queue: Vec::new(),
                    remote_queue: Vec::new(),
                    bind_ip,
                    udp_ports,
                    active_bound_ports: Vec::new(),
                    local_driver_name,
                    last_source: String::new(),
                    driver_count: 0,
                }),
                wake_cv: Condvar::new(),
                running: AtomicBool::new(false),
                udp_packets_total: AtomicU64::new(0),
                on_state: Mutex::new(None),
                on_outbound: Mutex::new(None),
            }),
            worker: Arc::new(Mutex::new(None)),
            udp_listeners: Arc::new(Mutex::new(None)),
        };
        if auto_start_udp {
            let _ = hub.set_udp_enabled(true);
        }
        hub
    }

    pub fn shm_path(&self) -> &Path {
        &self.inner.cfg.shm_path
    }

    pub fn cars(&self) -> &CarDatabase {
        &self.inner.cars
    }

    pub fn set_state_callback(&self, cb: ForzaStateCallback) {
        *self.inner.on_state.lock().expect("on_state lock") = Some(cb);
    }

    pub fn set_outbound_callback(&self, cb: ForzaOutboundCallback) {
        *self.inner.on_outbound.lock().expect("on_outbound lock") = Some(cb);
    }

    pub fn set_local_driver_name(&self, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut c = self.inner.ctrl.lock().expect("ctrl lock");
        c.local_driver_name = trimmed.to_string();
    }

    fn ensure_worker_started(&self) {
        let mut handle = self.worker.lock().expect("worker lock");
        if handle.is_none() {
            let inner = self.inner.clone();
            let jh = std::thread::Builder::new()
                .name("wl-forza-hub".into())
                .spawn(move || forza_hub_thread(inner))
                .expect("spawn wl-forza-hub");
            *handle = Some(jh);
        }
    }

    fn sync_udp_listeners(&self) {
        let (enabled, bind_ip, ports) = {
            let c = self.inner.ctrl.lock().expect("ctrl lock");
            (c.udp_enabled && !c.shutdown, c.bind_ip, c.udp_ports.clone())
        };
        let mut guard = self.udp_listeners.lock().expect("udp_listeners lock");
        if let Some(old) = guard.take() {
            old.stop();
        }
        if enabled {
            self.ensure_worker_started();
            let group = UdpListenerGroup::start(self.inner.clone(), bind_ip, &ports);
            let bound = group.bound_ports.clone();
            *guard = Some(group);
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.active_bound_ports = bound;
        } else {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.active_bound_ports.clear();
        }
    }

    pub fn set_udp_enabled(&self, enabled: bool) -> ForzaEdgeState {
        let (changed, needs_rebind) = {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            let prev = c.udp_enabled;
            c.udp_enabled = enabled;
            if enabled {
                self.inner.wake_cv.notify_one();
            }
            let missing_ports = enabled && c.active_bound_ports.len() < c.udp_ports.len();
            (prev != enabled, missing_ports)
        };
        if changed || needs_rebind || (enabled && self.udp_listeners.lock().expect("udp_listeners").is_none()) {
            self.sync_udp_listeners();
        }
        let st = self.edge_state();
        if (changed || needs_rebind)
            && let Some(cb) = self.inner.on_state.lock().expect("on_state").as_ref()
        {
            cb(st.clone());
        }
        st
    }

    pub fn set_udp_ports(&self, ports: Vec<u16>) -> ForzaEdgeState {
        let clean: Vec<u16> = ports
            .into_iter()
            .filter(|&p| p >= 1024)
            .collect();
        let final_ports = if clean.is_empty() {
            vec![5300, 5555]
        } else {
            clean
        };
        let was_enabled = {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.udp_ports = final_ports;
            c.udp_enabled
        };
        if was_enabled {
            self.sync_udp_listeners();
        }
        let st = self.edge_state();
        if let Some(cb) = self.inner.on_state.lock().expect("on_state").as_ref() {
            cb(st.clone());
        }
        st
    }

    pub fn set_demo(&self, enabled: bool, dual: bool, hz: u32) -> ForzaEdgeState {
        let clamped_hz = match hz {
            0..=75 => 60,
            76..=130 => 120,
            131..=190 => 144,
            _ => 240,
        };
        if enabled {
            self.ensure_worker_started();
        }
        {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.demo_enabled = enabled;
            c.demo_dual = dual;
            c.demo_hz = clamped_hz;
            self.inner.wake_cv.notify_one();
        }
        self.edge_state()
    }

    pub fn set_options(
        &self,
        profile: Option<GameProfile>,
        use_imperial: Option<bool>,
        recording: Option<bool>,
        auto_reset: Option<bool>,
    ) -> ForzaEdgeState {
        let mut changed = false;
        {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            if let Some(p) = profile
                && c.game_profile != p
            {
                c.game_profile = p;
                changed = true;
            }
            if let Some(imp) = use_imperial
                && c.use_imperial != imp
            {
                c.use_imperial = imp;
                changed = true;
            }
            if let Some(rec) = recording
                && c.recording_enabled != rec
            {
                c.recording_enabled = rec;
                changed = true;
            }
            if let Some(ar) = auto_reset
                && c.auto_reset_enabled != ar
            {
                c.auto_reset_enabled = ar;
                changed = true;
            }
            self.inner.wake_cv.notify_one();
        }
        let st = self.edge_state();
        if changed
            && let Some(cb) = self.inner.on_state.lock().expect("on_state").as_ref()
        {
            cb(st.clone());
        }
        st
    }

    pub fn select_drivers(&self, primary_id: Option<String>, secondary_id: Option<String>) {
        let mut c = self.inner.ctrl.lock().expect("ctrl lock");
        c.primary_driver_id = primary_id;
        c.secondary_driver_id = secondary_id;
        self.inner.wake_cv.notify_one();
    }

    pub fn reset_stats(&self) {
        let mut c = self.inner.ctrl.lock().expect("ctrl lock");
        c.reset_requested = true;
        self.inner.wake_cv.notify_one();
    }

    pub fn set_custom_car_name(&self, ordinal: i32, name: &str) {
        let _ = self.inner.cars.set_custom(ordinal, name);
    }

    pub fn set_driver_alias(&self, driver_id: &str, alias: &str) {
        let _ = self.inner.cars.set_driver_alias(driver_id, alias);
    }

    pub fn update_bind_ip(&self, ip: Ipv4Addr) {
        let was_enabled = {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.bind_ip = ip;
            c.udp_enabled
        };
        if was_enabled {
            self.sync_udp_listeners();
        }
    }

    /// Feeds a Forza UDP telemetry packet received over the WireGuard mesh from a remote peer.
    pub fn ingest_remote_packet(&self, driver_id: String, display_name: String, raw: Vec<u8>) {
        if raw.len() < 232 {
            return;
        }
        self.ensure_worker_started();
        let mut c = self.inner.ctrl.lock().expect("ctrl lock");
        if c.remote_queue.len() < 64 {
            c.remote_queue.push((driver_id, display_name, raw));
        }
        self.inner.wake_cv.notify_one();
    }

    pub fn edge_state(&self) -> ForzaEdgeState {
        let c = self.inner.ctrl.lock().expect("ctrl lock");
        let ports = if !c.active_bound_ports.is_empty() {
            c.active_bound_ports.clone()
        } else {
            c.udp_ports.clone()
        };
        ForzaEdgeState {
            active: self.inner.running.load(Ordering::Relaxed),
            udp_listening: c.udp_enabled && !c.active_bound_ports.is_empty(),
            demo_active: c.demo_enabled,
            demo_dual: c.demo_dual,
            demo_hz: c.demo_hz,
            use_imperial: c.use_imperial,
            recording: c.recording_enabled,
            game_profile: c.game_profile,
            shm_path: self.inner.cfg.shm_path.clone(),
            udp_ports: ports,
            driver_count: c.driver_count,
            udp_packets_total: self.inner.udp_packets_total.load(Ordering::Relaxed),
            last_source: c.last_source.clone(),
            auto_reset: c.auto_reset_enabled,
        }
    }

    pub fn shutdown(&self) {
        {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.shutdown = true;
            c.udp_enabled = false;
            c.demo_enabled = false;
            self.inner.wake_cv.notify_all();
        }
        if let Some(old) = self.udp_listeners.lock().expect("udp_listeners").take() {
            old.stop();
        }
        if let Some(jh) = self.worker.lock().expect("worker lock").take() {
            let _ = jh.join();
        }
    }
}

struct CaptureWriter {
    file: File,
    path: PathBuf,
}

impl CaptureWriter {
    fn open(dir: &Path) -> std::io::Result<Self> {
        let _ = std::fs::create_dir_all(dir);
        let ts = now_unix_ms();
        let path = dir.join(format!("forza-{ts}.wlcap"));
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;
        file.write_all(b"WLCAP\x01\x00\x00")?;
        Ok(Self { file, path })
    }

    fn write_packet(&mut self, port: u16, data: &[u8]) {
        let mut hdr = [0u8; 12];
        hdr[0..8].copy_from_slice(&now_unix_ms().to_le_bytes());
        hdr[8..10].copy_from_slice(&port.to_le_bytes());
        hdr[10..12].copy_from_slice(&(data.len().min(u16::MAX as usize) as u16).to_le_bytes());
        let _ = self.file.write_all(&hdr);
        let _ = self.file.write_all(data);
    }
}

fn forza_hub_thread(inner: Arc<ForzaHubInner>) {
    let start_epoch = Instant::now();
    let mut shm_opt: Option<ForzaShmWriter> = None;
    let mut drivers: Vec<DriverAnalytics> = Vec::new();
    let mut sim_a = TelemetrySimulator::new(SimulatorCarPreset::GT3_RS, false);
    let mut sim_b = TelemetrySimulator::new(SimulatorCarPreset::HURACAN_STO, false);
    let mut sim_buf = [0u8; 324];
    let mut frame_scratch = ForzaTelemetryFrame::default();
    let mut capture: Option<CaptureWriter> = None;
    let mut last_packet_unix_ms: u64 = 0;
    let mut last_packet_instant: Option<Instant> = None;
    let mut was_streaming = false;
    let mut next_demo_due: Option<Instant> = None;
    let mut last_demo_active = false;
    let mut last_demo_dual = false;
    let mut last_outbound_at = Instant::now() - Duration::from_secs(1);
    let mut sticky_fh6 = false;
    let mut auto_reset_seq: u32 = 0;
    let mut pending_local: Vec<(u16, SocketAddr, Vec<u8>)> = Vec::new();
    let mut pending_remote: Vec<(String, String, Vec<u8>)> = Vec::new();

    loop {
        let (
            udp_enabled,
            mut demo_enabled,
            mut demo_dual,
            demo_hz,
            use_imperial,
            auto_reset_enabled,
            game_profile,
            recording_enabled,
            primary_id_opt,
            secondary_id_opt,
            reset_requested,
            shutdown,
            req_ports,
            local_driver_name,
        ) = {
            let mut c = inner.ctrl.lock().expect("ctrl lock");
            // Strictly park on Condvar::wait whenever there is no active stream, demo, or queued packet!
            // NOTE: even when `udp_enabled == true`, we park indefinitely until an OS-blocking UDP thread
            // receives a real >=232B packet and notifies us! -> 0.00% idle CPU & 0 B idle disk writes!
            while !c.shutdown
                && !c.demo_enabled
                && c.local_udp_queue.is_empty()
                && c.remote_queue.is_empty()
                && !was_streaming
                && !c.reset_requested
            {
                drop(c);
                capture = None;
                c = inner.ctrl.lock().expect("ctrl lock");
                if !c.shutdown
                    && !c.demo_enabled
                    && c.local_udp_queue.is_empty()
                    && c.remote_queue.is_empty()
                    && !was_streaming
                    && !c.reset_requested
                {
                    c = inner.wake_cv.wait(c).expect("wake_cv wait");
                }
            }
            pending_local.append(&mut c.local_udp_queue);
            pending_remote.append(&mut c.remote_queue);
            let reset = c.reset_requested;
            c.reset_requested = false;
            let ports = if !c.active_bound_ports.is_empty() {
                c.active_bound_ports.clone()
            } else {
                c.udp_ports.clone()
            };
            (
                c.udp_enabled,
                c.demo_enabled,
                c.demo_dual,
                c.demo_hz.max(60),
                c.use_imperial,
                c.auto_reset_enabled,
                c.game_profile,
                c.recording_enabled,
                c.primary_driver_id.clone(),
                c.secondary_driver_id.clone(),
                reset,
                c.shutdown,
                ports,
                c.local_driver_name.clone(),
            )
        };

        if shutdown {
            break;
        }

        // Auto-stop Demo mode as soon as real live game UDP telemetry arrives (matching Homealo).
        if (!pending_local.is_empty() || !pending_remote.is_empty()) && demo_enabled {
            demo_enabled = false;
            demo_dual = false;
            let mut c = inner.ctrl.lock().expect("ctrl lock");
            c.demo_enabled = false;
            c.demo_dual = false;
        }

        // Lazy SHM creation: ONLY create/map `forza-telemetry.shm` once actual data or demo starts!
        let has_work_for_shm = !pending_local.is_empty()
            || !pending_remote.is_empty()
            || demo_enabled
            || was_streaming
            || reset_requested;
        if has_work_for_shm && shm_opt.is_none() {
            match ForzaShmWriter::create(&inner.cfg.shm_path) {
                Ok(w) => shm_opt = Some(w),
                Err(e) => {
                    tracing::warn!("failed to create forza-telemetry.shm: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
            }
        }

        let Some(shm) = shm_opt.as_mut() else {
            continue;
        };

        // Recording file lifecycle (explicit opt-in only).
        if recording_enabled && capture.is_none() {
            let dir = inner.cfg.recordings_dir.clone().unwrap_or_else(|| {
                dirs::data_local_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("wireloom/forza-captures")
            });
            capture = CaptureWriter::open(&dir).ok();
        } else if !recording_enabled && capture.is_some() {
            if let Some(c) = capture.take() {
                tracing::info!("closed Forza capture {}", c.path.display());
            }
        }

        if reset_requested {
            for d in &mut drivers {
                d.reset_stats();
            }
            shm.clear_track_ring(false);
            shm.clear_track_ring(true);
            shm.clear_trace_ring();
            shm.clear_g_ring();
        }

        // Demo toggle transition handling.
        if demo_enabled != last_demo_active || demo_dual != last_demo_dual {
            if demo_enabled && !last_demo_active {
                sim_a.reset();
                sim_b.reset();
                next_demo_due = Some(Instant::now());
            }
            if !demo_enabled && last_demo_active {
                drivers.retain(|d| !d.is_demo);
                shm.clear_track_ring(false);
                shm.clear_track_ring(true);
                shm.clear_trace_ring();
                shm.clear_g_ring();
                next_demo_due = None;
            } else if demo_enabled && !demo_dual && last_demo_dual {
                drivers.retain(|d| d.id != "demo-rival");
                shm.clear_track_ring(true);
            }
            last_demo_active = demo_enabled;
            last_demo_dual = demo_dual;
        }

        let now = Instant::now();
        let unix_ms = now_unix_ms();
        let mut dirty = false;
        let mut last_detected = crate::parser::DetectedGame::Unknown;
        let mut active_udp_port = 0u32;

        // 1. Process live local UDP packets (from FH5/FH6/FH4/FM on 127.0.0.1 or LAN/WG IP).
        for (port, src, raw) in pending_local.drain(..) {
            if raw.len() < 232 {
                continue;
            }
            let total_pkts = inner.udp_packets_total.fetch_add(1, Ordering::Relaxed) + 1;
            let _ = total_pkts;
            last_packet_unix_ms = unix_ms;
            last_packet_instant = Some(now);
            active_udp_port = port as u32;
            if let Some(cap) = capture.as_mut() {
                cap.write_packet(port, &raw);
            }
            let mono_ns = now.duration_since(start_epoch).as_nanos() as u64;
            if let Ok(det) = parse_forza_packet_into(
                &raw,
                game_profile,
                sticky_fh6,
                mono_ns,
                &mut frame_scratch,
            ) {
                if det == crate::parser::DetectedGame::Fh6 {
                    sticky_fh6 = true;
                }
                last_detected = det;
                let drv_id = if src.ip().is_loopback() {
                    "local".to_string()
                } else {
                    src.ip().to_string()
                };
                let fallback_name = if drv_id == "local" {
                    local_driver_name.as_str()
                } else {
                    drv_id.as_str()
                };
                let display_name = inner.cars.driver_display_name(&drv_id, fallback_name);
                if let Ok(mut c) = inner.ctrl.lock() {
                    c.last_source = format!("{}:{} -> :{}", src.ip(), src.port(), port);
                }
                if let Some(i) =
                    ensure_driver_slot(&mut drivers, &drv_id, &display_name, false, now)
                {
                    let (p_idx, s_idx) = resolve_primary_secondary(
                        &drivers,
                        primary_id_opt.as_deref(),
                        secondary_id_opt.as_deref(),
                    );
                    if drivers[i].ingest(
                        frame_scratch,
                        det,
                        unix_ms,
                        now,
                        &inner.cars,
                        shm,
                        i,
                        i == p_idx,
                        Some(i) == s_idx,
                        auto_reset_enabled,
                    ) && i == p_idx
                    {
                        auto_reset_seq = auto_reset_seq.wrapping_add(1);
                    }
                    dirty = true;
                }
                // Forward real UDP game telemetry to online WireGuard peers (throttled <= 60Hz).
                // Safe against loops because remote WireGuard packets enter `pending_remote` instead.
                if now.duration_since(last_outbound_at) >= Duration::from_millis(16) {
                    last_outbound_at = now;
                    if let Some(cb) = inner.on_outbound.lock().expect("on_outbound").as_ref() {
                        cb(&raw);
                    }
                }
            }
        }

        // 2. Process remote WireGuard mesh Forza packets
        for (drv_id, name, raw) in pending_remote.drain(..) {
            if raw.len() < 232 {
                continue;
            }
            inner.udp_packets_total.fetch_add(1, Ordering::Relaxed);
            last_packet_unix_ms = unix_ms;
            last_packet_instant = Some(now);
            let mono_ns = now.duration_since(start_epoch).as_nanos() as u64;
            if let Ok(det) = parse_forza_packet_into(
                &raw,
                game_profile,
                sticky_fh6,
                mono_ns,
                &mut frame_scratch,
            ) {
                if det == crate::parser::DetectedGame::Fh6 {
                    sticky_fh6 = true;
                }
                last_detected = det;
                let display_name = inner.cars.driver_display_name(&drv_id, &name);
                if let Ok(mut c) = inner.ctrl.lock() {
                    c.last_source = format!("wg:{name}");
                }
                if let Some(i) =
                    ensure_driver_slot(&mut drivers, &drv_id, &display_name, false, now)
                {
                    let (p_idx, s_idx) = resolve_primary_secondary(
                        &drivers,
                        primary_id_opt.as_deref(),
                        secondary_id_opt.as_deref(),
                    );
                    if drivers[i].ingest(
                        frame_scratch,
                        det,
                        unix_ms,
                        now,
                        &inner.cars,
                        shm,
                        i,
                        i == p_idx,
                        Some(i) == s_idx,
                        auto_reset_enabled,
                    ) && i == p_idx
                    {
                        auto_reset_seq = auto_reset_seq.wrapping_add(1);
                    }
                    dirty = true;
                }
            }
        }

        // 3. Step high-resolution Demo simulator (60 / 120 / 144 / 240 Hz)
        if demo_enabled {
            let period = Duration::from_secs_f64(1.0 / demo_hz as f64);
            let due = next_demo_due.unwrap_or(now);
            if now >= due {
                let dt = 1.0 / demo_hz as f64;
                sim_a.fh5_mode = game_profile == GameProfile::Fh5;
                sim_a.step_into(&mut sim_buf, dt);
                last_packet_unix_ms = unix_ms;
                last_packet_instant = Some(now);
                let mono_ns = now.duration_since(start_epoch).as_nanos() as u64;
                if let Ok(det) = parse_forza_packet_into(
                    &sim_buf,
                    game_profile,
                    sticky_fh6,
                    mono_ns,
                    &mut frame_scratch,
                ) {
                    last_detected = det;
                    let name_a = inner
                        .cars
                        .driver_display_name("demo-local", &format!("{local_driver_name} (GT3 RS)"));
                    if let Some(i) =
                        ensure_driver_slot(&mut drivers, "demo-local", &name_a, true, now)
                    {
                        let (p_idx, s_idx) = resolve_primary_secondary(
                            &drivers,
                            primary_id_opt.as_deref(),
                            secondary_id_opt.as_deref(),
                        );
                        if drivers[i].ingest(
                            frame_scratch,
                            det,
                            unix_ms,
                            now,
                            &inner.cars,
                            shm,
                            i,
                            i == p_idx,
                            Some(i) == s_idx,
                            auto_reset_enabled,
                        ) && i == p_idx
                        {
                            auto_reset_seq = auto_reset_seq.wrapping_add(1);
                        }
                        dirty = true;
                    }
                }
                if demo_dual {
                    sim_b.fh5_mode = game_profile == GameProfile::Fh5;
                    sim_b.step_into(&mut sim_buf, dt);
                    if let Ok(det) = parse_forza_packet_into(
                        &sim_buf,
                        game_profile,
                        sticky_fh6,
                        mono_ns,
                        &mut frame_scratch,
                    ) {
                        let name_b = inner.cars.driver_display_name("demo-rival", "Rival (STO)");
                        if let Some(i) =
                            ensure_driver_slot(&mut drivers, "demo-rival", &name_b, true, now)
                        {
                            let (p_idx, s_idx) = resolve_primary_secondary(
                                &drivers,
                                primary_id_opt.as_deref(),
                                secondary_id_opt.as_deref(),
                            );
                            if drivers[i].ingest(
                                frame_scratch,
                                det,
                                unix_ms,
                                now,
                                &inner.cars,
                                shm,
                                i,
                                i == p_idx,
                                Some(i) == s_idx,
                                auto_reset_enabled,
                            ) && i == p_idx
                            {
                                auto_reset_seq = auto_reset_seq.wrapping_add(1);
                            }
                            dirty = true;
                        }
                    }
                }
                let mut next = due + period;
                if next + period < now {
                    next = now + period;
                }
                next_demo_due = Some(next);
            }
        }

        // Determine streaming state (idle > 2.5s transitions cleanly back to 0% CPU VSync stop!).
        let is_streaming = demo_enabled
            || last_packet_instant
                .map(|t| now.duration_since(t) < Duration::from_millis(2500))
                .unwrap_or(false);

        let udp_total = inner.udp_packets_total.load(Ordering::Relaxed);
        if let Ok(mut c) = inner.ctrl.lock() {
            c.driver_count = drivers.len() as u32;
        }

        if dirty {
            let (p_idx, s_idx) = resolve_primary_secondary(
                &drivers,
                primary_id_opt.as_deref(),
                secondary_id_opt.as_deref(),
            );
            let mut flags = 0u32;
            if is_streaming {
                flags |= FORZA_ACTIVE_STREAMING;
            }
            if demo_enabled {
                flags |= FORZA_ACTIVE_DEMO;
            }
            if demo_dual {
                flags |= FORZA_ACTIVE_DEMO_DUAL;
            }
            if s_idx.is_some() {
                flags |= FORZA_ACTIVE_DUAL_PK;
            }
            if capture.is_some() {
                flags |= FORZA_ACTIVE_RECORDING;
            }
            if udp_enabled {
                flags |= FORZA_ACTIVE_UDP_LISTENING;
            }
            if auto_reset_enabled {
                flags |= FORZA_ACTIVE_AUTO_RESET;
            }

            let primary_hz = drivers
                .get(p_idx)
                .map(|d| (d.measured_hz() * 10.0).round() as u32)
                .unwrap_or(0);

            shm.write_header(&ForzaShmHeader {
                active_flags: flags,
                driver_count: drivers.len() as u32,
                generation: 0,
                primary_driver_idx: p_idx as u32,
                secondary_driver_idx: s_idx.map(|i| i as u32).unwrap_or(u32::MAX),
                udp_hz_x10: primary_hz,
                game_profile,
                detected_game: last_detected,
                udp_port: active_udp_port,
                udp_packets_total: udp_total,
                last_packet_unix_ms,
                use_imperial,
                auto_reset_seq,
            });
            let _ = shm.commit_generation();
        }

        if is_streaming != was_streaming {
            was_streaming = is_streaming;
            inner.running.store(is_streaming, Ordering::Release);
            if !is_streaming {
                shm.clear_streaming_flag(udp_enabled, use_imperial, auto_reset_enabled);
            }
            let last_src = inner
                .ctrl
                .lock()
                .map(|c| c.last_source.clone())
                .unwrap_or_default();
            if let Some(cb) = inner.on_state.lock().expect("on_state").as_ref() {
                cb(ForzaEdgeState {
                    active: is_streaming,
                    udp_listening: udp_enabled && !req_ports.is_empty(),
                    demo_active: demo_enabled,
                    demo_dual,
                    demo_hz,
                    use_imperial,
                    recording: capture.is_some(),
                    game_profile,
                    shm_path: inner.cfg.shm_path.clone(),
                    udp_ports: req_ports.clone(),
                    driver_count: drivers.len() as u32,
                    udp_packets_total: udp_total,
                    last_source: last_src,
                    auto_reset: auto_reset_enabled,
                });
            }
        }

        // Sleep strictly until next Demo deadline OR until the 2.5s stream-idle timeout expires
        // (and when !is_streaming && !demo_enabled, the top of the loop parks indefinitely on Condvar::wait!).
        if demo_enabled {
            let now2 = Instant::now();
            if let Some(due) = next_demo_due
                && due > now2
            {
                let wait = (due - now2).min(Duration::from_millis(20));
                let c = inner.ctrl.lock().expect("ctrl lock");
                if c.local_udp_queue.is_empty() && c.remote_queue.is_empty() && !c.shutdown {
                    let _ = inner.wake_cv.wait_timeout(c, wait);
                }
            }
        } else if is_streaming {
            if let Some(last_pkt) = last_packet_instant {
                let idle_deadline = last_pkt + Duration::from_millis(2500);
                let now2 = Instant::now();
                if idle_deadline > now2 {
                    let wait = idle_deadline - now2;
                    let c = inner.ctrl.lock().expect("ctrl lock");
                    if c.local_udp_queue.is_empty()
                        && c.remote_queue.is_empty()
                        && !c.demo_enabled
                        && !c.shutdown
                    {
                        let _ = inner.wake_cv.wait_timeout(c, wait);
                    }
                }
            }
        }
    }

    if let Some(mut shm) = shm_opt {
        shm.clear_streaming_flag(false, false, true);
    }
    inner.running.store(false, Ordering::Release);
}

fn ensure_driver_slot(
    drivers: &mut Vec<DriverAnalytics>,
    id: &str,
    display_name: &str,
    is_demo: bool,
    now: Instant,
) -> Option<usize> {
    if let Some(pos) = drivers.iter().position(|d| d.id == id) {
        drivers[pos].update_display_name(display_name);
        return Some(pos);
    }
    if drivers.len() >= FORZA_MAX_DRIVERS {
        return None;
    }
    drivers.push(DriverAnalytics::new(
        id.to_string(),
        display_name,
        is_demo,
        now,
    ));
    Some(drivers.len() - 1)
}

fn resolve_primary_secondary(
    drivers: &[DriverAnalytics],
    primary_id: Option<&str>,
    secondary_id: Option<&str>,
) -> (usize, Option<usize>) {
    if drivers.is_empty() {
        return (0, None);
    }
    let p_idx = primary_id
        .and_then(|id| drivers.iter().position(|d| d.id == id))
        .unwrap_or(0);
    let s_idx = secondary_id
        .and_then(|id| drivers.iter().position(|d| d.id == id))
        .filter(|&i| i != p_idx)
        .or_else(|| {
            if drivers.len() >= 2 {
                Some(if p_idx == 0 { 1 } else { 0 })
            } else {
                None
            }
        });
    (p_idx, s_idx)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shm::{ForzaDriverSlot, ForzaShmReader};

    #[test]
    fn event_driven_udp_receives_fh6_packet_lazily_creates_shm_and_forwards() {
        let tmp = tempfile::tempdir().unwrap();
        let shm_path = tmp.path().join("forza-telemetry.shm");

        // Pick an ephemeral free UDP port so test never collides with live daemon
        let probe = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let hub = ForzaHub::new(ForzaHubConfig {
            shm_path: shm_path.clone(),
            udp_ports: vec![port],
            custom_cars_path: None,
            recordings_dir: None,
            local_driver_name: "TestRacer".into(),
            bind_ip: Ipv4Addr::LOCALHOST,
            auto_start_udp: true,
        });

        let fwd_count = Arc::new(AtomicU64::new(0));
        let fwd_c = fwd_count.clone();
        hub.set_outbound_callback(Arc::new(move |raw: &[u8]| {
            if raw.len() == 324 {
                fwd_c.fetch_add(1, Ordering::Relaxed);
            }
        }));

        // Zero-idle disk write check: SHM MUST NOT exist before any packet arrives!
        assert!(hub.edge_state().udp_listening);
        assert!(
            !shm_path.exists(),
            "SHM must not be created while UDP listener is idle"
        );

        // Send a genuine 324-byte FH6 Data Out packet over loopback UDP
        let mut pkt = [0u8; 324];
        pkt[0..4].copy_from_slice(&1i32.to_le_bytes()); // IsRaceOn = 1
        pkt[8..12].copy_from_slice(&9000.0f32.to_le_bytes()); // MaxRPM
        pkt[16..20].copy_from_slice(&7800.0f32.to_le_bytes()); // CurrentRPM
        pkt[212..216].copy_from_slice(&3781i32.to_le_bytes()); // CarOrdinal
        pkt[216..220].copy_from_slice(&6i32.to_le_bytes()); // Class R (FH6)
        pkt[220..224].copy_from_slice(&968i32.to_le_bytes()); // PI 968
        pkt[244 + 12..244 + 16].copy_from_slice(&72.0f32.to_le_bytes()); // Speed m/s
        pkt[244 + 75] = 4; // Gear 4

        let sender = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(&pkt, SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !hub.edge_state().active {
            std::thread::sleep(Duration::from_millis(15));
        }

        let st = hub.edge_state();
        assert!(st.active, "hub should transition to active on real FH6 UDP packet");
        assert!(st.udp_packets_total >= 1);
        assert!(fwd_count.load(Ordering::Relaxed) >= 1, "outbound WireGuard forward callback must fire");

        let reader = ForzaShmReader::open(&shm_path).unwrap();
        let hdr = reader.read_header();
        assert!(hdr.is_streaming());
        assert_eq!(hdr.driver_count, 1);
        let mut slot = ForzaDriverSlot::default();
        assert!(reader.read_driver_into(0, &mut slot));
        assert!((slot.curr.rpm - 7800.0).abs() < 1.0);
        assert_eq!(slot.curr.car_pi, 968);

        hub.shutdown();
    }
}

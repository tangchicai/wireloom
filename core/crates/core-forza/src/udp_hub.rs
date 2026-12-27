use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::analytics::DriverAnalytics;
use crate::cars::CarDatabase;
use crate::parser::{ForzaTelemetryFrame, GameProfile, parse_forza_packet_into};
use crate::shm::{
    FORZA_ACTIVE_DEMO, FORZA_ACTIVE_DEMO_DUAL, FORZA_ACTIVE_DUAL_PK, FORZA_ACTIVE_RECORDING,
    FORZA_ACTIVE_STREAMING, FORZA_ACTIVE_UDP_LISTENING, FORZA_MAX_DRIVERS, ForzaShmHeader,
    ForzaShmWriter, default_forza_shm_path,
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
}

#[derive(Clone, Debug)]
pub struct ForzaHubConfig {
    pub shm_path: PathBuf,
    pub udp_ports: Vec<u16>,
    pub custom_cars_path: Option<PathBuf>,
    pub recordings_dir: Option<PathBuf>,
    pub local_driver_name: String,
    pub bind_ip: Ipv4Addr,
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
        }
    }
}

struct ControlState {
    udp_enabled: bool,
    demo_enabled: bool,
    demo_dual: bool,
    demo_hz: u32,
    use_imperial: bool,
    game_profile: GameProfile,
    recording_enabled: bool,
    primary_driver_id: Option<String>,
    secondary_driver_id: Option<String>,
    reset_requested: bool,
    shutdown: bool,
    remote_queue: Vec<(String, String, Vec<u8>)>,
    bind_ip: Ipv4Addr,
    udp_ports: Vec<u16>,
}

struct ForzaHubInner {
    cfg: ForzaHubConfig,
    cars: CarDatabase,
    ctrl: Mutex<ControlState>,
    wake_cv: Condvar,
    running: AtomicBool,
    on_state: Mutex<Option<ForzaStateCallback>>,
    on_outbound: Mutex<Option<ForzaOutboundCallback>>,
}

/// On-demand Forza telemetry hub.
///
/// Strictly honors zero-idle invariants:
/// - When `udp_enabled == false && demo_enabled == false` and no remote packets arrive:
///   0 UDP sockets bound, 0 SHM writes, thread parks indefinitely on `Condvar::wait` (0.0% CPU).
/// - `forza-telemetry.shm` is created lazily on the first start action.
#[derive(Clone)]
pub struct ForzaHub {
    inner: Arc<ForzaHubInner>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl ForzaHub {
    pub fn new(cfg: ForzaHubConfig) -> Self {
        let cars = CarDatabase::load_embedded(cfg.custom_cars_path.clone());
        let bind_ip = cfg.bind_ip;
        let udp_ports = cfg.udp_ports.clone();
        Self {
            inner: Arc::new(ForzaHubInner {
                cfg,
                cars,
                ctrl: Mutex::new(ControlState {
                    udp_enabled: false,
                    demo_enabled: false,
                    demo_dual: false,
                    demo_hz: 120,
                    use_imperial: false,
                    game_profile: GameProfile::Auto,
                    recording_enabled: false,
                    primary_driver_id: None,
                    secondary_driver_id: None,
                    reset_requested: false,
                    shutdown: false,
                    remote_queue: Vec::new(),
                    bind_ip,
                    udp_ports,
                }),
                wake_cv: Condvar::new(),
                running: AtomicBool::new(false),
                on_state: Mutex::new(None),
                on_outbound: Mutex::new(None),
            }),
            worker: Arc::new(Mutex::new(None)),
        }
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

    pub fn set_udp_enabled(&self, enabled: bool) -> ForzaEdgeState {
        if enabled {
            self.ensure_worker_started();
        }
        {
            let mut c = self.inner.ctrl.lock().expect("ctrl lock");
            c.udp_enabled = enabled;
            self.inner.wake_cv.notify_one();
        }
        self.edge_state()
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

    pub fn set_options(&self, profile: Option<GameProfile>, use_imperial: Option<bool>, recording: Option<bool>) -> ForzaEdgeState {
        let mut c = self.inner.ctrl.lock().expect("ctrl lock");
        if let Some(p) = profile {
            c.game_profile = p;
        }
        if let Some(imp) = use_imperial {
            c.use_imperial = imp;
        }
        if let Some(rec) = recording {
            c.recording_enabled = rec;
        }
        self.inner.wake_cv.notify_one();
        drop(c);
        self.edge_state()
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
        let mut c = self.inner.ctrl.lock().expect("ctrl lock");
        c.bind_ip = ip;
        self.inner.wake_cv.notify_one();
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
        ForzaEdgeState {
            active: self.inner.running.load(Ordering::Relaxed),
            udp_listening: c.udp_enabled,
            demo_active: c.demo_enabled,
            demo_dual: c.demo_dual,
            demo_hz: c.demo_hz,
            use_imperial: c.use_imperial,
            recording: c.recording_enabled,
            game_profile: c.game_profile,
            shm_path: self.inner.cfg.shm_path.clone(),
            udp_ports: c.udp_ports.clone(),
            driver_count: 0,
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
        let mut file = OpenOptions::new().create(true).write(true).truncate(true).open(&path)?;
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
    let mut sockets: Vec<(u16, UdpSocket)> = Vec::new();
    let mut bound_ip: Ipv4Addr = Ipv4Addr::UNSPECIFIED;
    let mut drivers: Vec<DriverAnalytics> = Vec::new();
    let mut sim_a = TelemetrySimulator::new(SimulatorCarPreset::GT3_RS, false);
    let mut sim_b = TelemetrySimulator::new(SimulatorCarPreset::HURACAN_STO, false);
    let mut sim_buf = [0u8; 324];
    let mut rx_buf = [0u8; 2048];
    let mut frame_scratch = ForzaTelemetryFrame::default();
    let mut capture: Option<CaptureWriter> = None;
    let mut udp_packets_total: u64 = 0;
    let mut last_packet_unix_ms: u64 = 0;
    let mut last_packet_instant: Option<Instant> = None;
    let mut was_streaming = false;
    let mut next_demo_due: Option<Instant> = None;
    let mut last_demo_active = false;
    let mut last_demo_dual = false;
    let mut last_outbound_at = Instant::now();
    let mut sticky_fh6 = false;
    let mut pending_remote: Vec<(String, String, Vec<u8>)> = Vec::new();

    loop {
        let (
            udp_enabled,
            demo_enabled,
            demo_dual,
            demo_hz,
            use_imperial,
            game_profile,
            recording_enabled,
            primary_id_opt,
            secondary_id_opt,
            reset_requested,
            shutdown,
            req_bind_ip,
            req_ports,
        ) = {
            let mut c = inner.ctrl.lock().expect("ctrl lock");
            while !c.shutdown
                && !c.udp_enabled
                && !c.demo_enabled
                && c.remote_queue.is_empty()
                && !was_streaming
            {
                // Release sockets and capture writer cleanly while parked.
                drop(c);
                sockets.clear();
                capture = None;
                c = inner.ctrl.lock().expect("ctrl lock");
                if !c.shutdown
                    && !c.udp_enabled
                    && !c.demo_enabled
                    && c.remote_queue.is_empty()
                    && !was_streaming
                {
                    c = inner.wake_cv.wait(c).expect("wake_cv wait");
                }
            }
            pending_remote.append(&mut c.remote_queue);
            let reset = c.reset_requested;
            c.reset_requested = false;
            (
                c.udp_enabled,
                c.demo_enabled,
                c.demo_dual,
                c.demo_hz.max(60),
                c.use_imperial,
                c.game_profile,
                c.recording_enabled,
                c.primary_driver_id.clone(),
                c.secondary_driver_id.clone(),
                reset,
                c.shutdown,
                c.bind_ip,
                c.udp_ports.clone(),
            )
        };

        if shutdown {
            break;
        }

        // Lazy SHM creation: only create/map when Forza actually starts being used.
        if shm_opt.is_none() {
            match ForzaShmWriter::create(&inner.cfg.shm_path) {
                Ok(w) => shm_opt = Some(w),
                Err(e) => {
                    tracing::warn!("failed to create forza-telemetry.shm: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
            }
        }
        let shm = shm_opt.as_mut().expect("shm created");

        // Bind or release UDP sockets strictly on demand.
        if udp_enabled && (sockets.is_empty() || bound_ip != req_bind_ip) {
            sockets.clear();
            bound_ip = req_bind_ip;
            for &port in &req_ports {
                if let Ok(sock) = UdpSocket::bind(SocketAddrV4::new(req_bind_ip, port)) {
                    let _ = sock.set_nonblocking(true);
                    sockets.push((port, sock));
                } else if let Ok(sock) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)) {
                    let _ = sock.set_nonblocking(true);
                    sockets.push((port, sock));
                }
            }
        } else if !udp_enabled && !sockets.is_empty() {
            sockets.clear();
        }

        // Recording file lifecycle (explicit opt-in only).
        if recording_enabled && capture.is_none() {
            let dir = inner
                .cfg
                .recordings_dir
                .clone()
                .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("wireloom/forza-captures"));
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

        // 1. Drain live UDP sockets
        for (port, sock) in &sockets {
            loop {
                match sock.recv_from(&mut rx_buf) {
                    Ok((len, src)) if len >= 232 => {
                        udp_packets_total = udp_packets_total.saturating_add(1);
                        last_packet_unix_ms = unix_ms;
                        last_packet_instant = Some(now);
                        active_udp_port = *port as u32;
                        if let Some(cap) = capture.as_mut() {
                            cap.write_packet(*port, &rx_buf[..len]);
                        }
                        let mono_ns = now.duration_since(start_epoch).as_nanos() as u64;
                        if let Ok(det) = parse_forza_packet_into(
                            &rx_buf[..len],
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
                                inner.cfg.local_driver_name.as_str()
                            } else {
                                drv_id.as_str()
                            };
                            let display_name = inner.cars.driver_display_name(&drv_id, fallback_name);
                            let idx = ensure_driver_slot(&mut drivers, &drv_id, &display_name, false, now);
                            if let Some(i) = idx {
                                let (p_idx, s_idx) = resolve_primary_secondary(&drivers, primary_id_opt.as_deref(), secondary_id_opt.as_deref());
                                drivers[i].ingest(
                                    frame_scratch,
                                    det,
                                    unix_ms,
                                    now,
                                    &inner.cars,
                                    shm,
                                    i,
                                    i == p_idx,
                                    Some(i) == s_idx,
                                );
                                dirty = true;
                            }
                            // Forward local real telemetry to subscribed WireGuard peers (throttled <= 60Hz).
                            if drv_id == "local" && now.duration_since(last_outbound_at) >= Duration::from_millis(16) {
                                last_outbound_at = now;
                                if let Some(cb) = inner.on_outbound.lock().expect("on_outbound").as_ref() {
                                    cb(&rx_buf[..len]);
                                }
                            }
                        }
                    }
                    Ok(_) => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }

        // 2. Drain remote WireGuard mesh packets
        for (drv_id, name, raw) in pending_remote.drain(..) {
            if raw.len() < 232 {
                continue;
            }
            last_packet_unix_ms = unix_ms;
            last_packet_instant = Some(now);
            let mono_ns = now.duration_since(start_epoch).as_nanos() as u64;
            if let Ok(det) = parse_forza_packet_into(&raw, game_profile, sticky_fh6, mono_ns, &mut frame_scratch) {
                last_detected = det;
                let display_name = inner.cars.driver_display_name(&drv_id, &name);
                if let Some(i) = ensure_driver_slot(&mut drivers, &drv_id, &display_name, false, now) {
                    let (p_idx, s_idx) = resolve_primary_secondary(&drivers, primary_id_opt.as_deref(), secondary_id_opt.as_deref());
                    drivers[i].ingest(
                        frame_scratch,
                        det,
                        unix_ms,
                        now,
                        &inner.cars,
                        shm,
                        i,
                        i == p_idx,
                        Some(i) == s_idx,
                    );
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
                if let Ok(det) = parse_forza_packet_into(&sim_buf, game_profile, sticky_fh6, mono_ns, &mut frame_scratch) {
                    last_detected = det;
                    let name_a = inner.cars.driver_display_name("demo-local", &format!("{} (GT3 RS)", inner.cfg.local_driver_name));
                    if let Some(i) = ensure_driver_slot(&mut drivers, "demo-local", &name_a, true, now) {
                        let (p_idx, s_idx) = resolve_primary_secondary(&drivers, primary_id_opt.as_deref(), secondary_id_opt.as_deref());
                        drivers[i].ingest(frame_scratch, det, unix_ms, now, &inner.cars, shm, i, i == p_idx, Some(i) == s_idx);
                        dirty = true;
                    }
                }
                if demo_dual {
                    sim_b.fh5_mode = game_profile == GameProfile::Fh5;
                    sim_b.step_into(&mut sim_buf, dt);
                    if let Ok(det) = parse_forza_packet_into(&sim_buf, game_profile, sticky_fh6, mono_ns, &mut frame_scratch) {
                        let name_b = inner.cars.driver_display_name("demo-rival", "Rival (STO)");
                        if let Some(i) = ensure_driver_slot(&mut drivers, "demo-rival", &name_b, true, now) {
                            let (p_idx, s_idx) = resolve_primary_secondary(&drivers, primary_id_opt.as_deref(), secondary_id_opt.as_deref());
                            drivers[i].ingest(frame_scratch, det, unix_ms, now, &inner.cars, shm, i, i == p_idx, Some(i) == s_idx);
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

        // Determine streaming state (idle > 2s transitions cleanly back to 0% CPU VSync stop!).
        let is_streaming = demo_enabled
            || last_packet_instant
                .map(|t| now.duration_since(t) < Duration::from_secs(2))
                .unwrap_or(false);

        if dirty {
            let (p_idx, s_idx) = resolve_primary_secondary(&drivers, primary_id_opt.as_deref(), secondary_id_opt.as_deref());
            let mut flags = 0u32;
            if is_streaming { flags |= FORZA_ACTIVE_STREAMING; }
            if demo_enabled { flags |= FORZA_ACTIVE_DEMO; }
            if demo_dual { flags |= FORZA_ACTIVE_DEMO_DUAL; }
            if s_idx.is_some() { flags |= FORZA_ACTIVE_DUAL_PK; }
            if capture.is_some() { flags |= FORZA_ACTIVE_RECORDING; }
            if udp_enabled { flags |= FORZA_ACTIVE_UDP_LISTENING; }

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
                udp_packets_total,
                last_packet_unix_ms,
                use_imperial,
            });
            let _ = shm.commit_generation();
        }

        if is_streaming != was_streaming {
            was_streaming = is_streaming;
            inner.running.store(is_streaming, Ordering::Release);
            if !is_streaming {
                shm.clear_streaming_flag(udp_enabled, use_imperial);
            }
            if let Some(cb) = inner.on_state.lock().expect("on_state").as_ref() {
                cb(ForzaEdgeState {
                    active: is_streaming,
                    udp_listening: udp_enabled,
                    demo_active: demo_enabled,
                    demo_dual,
                    demo_hz,
                    use_imperial,
                    recording: capture.is_some(),
                    game_profile,
                    shm_path: inner.cfg.shm_path.clone(),
                    udp_ports: req_ports.clone(),
                    driver_count: drivers.len() as u32,
                });
            }
        }

        // Sleep precisely until next Demo deadline (or park smoothly when only waiting for UDP).
        if demo_enabled {
            let now2 = Instant::now();
            if let Some(due) = next_demo_due
                && due > now2
            {
                let wait = (due - now2).min(Duration::from_millis(20));
                let c = inner.ctrl.lock().expect("ctrl lock");
                let _ = inner.wake_cv.wait_timeout(c, wait);
            }
        } else if udp_enabled {
            // Poll non-blocking UDP cleanly at low overhead while listening for game packets.
            let sleep_dur = if is_streaming {
                Duration::from_millis(4)
            } else {
                Duration::from_millis(50)
            };
            let c = inner.ctrl.lock().expect("ctrl lock");
            if c.remote_queue.is_empty() && !c.demo_enabled && !c.shutdown && c.udp_enabled {
                let _ = inner.wake_cv.wait_timeout(c, sleep_dur);
            }
        }
    }

    if let Some(mut shm) = shm_opt {
        shm.clear_streaming_flag(false, false);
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
    drivers.push(DriverAnalytics::new(id.to_string(), display_name, is_demo, now));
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

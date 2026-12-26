//! WireLoom GTK 4 + libadwaita Thin GUI Head — Strictly Linux Wayland Only.

#[cfg(not(target_os = "linux"))]
compile_error!("wireloom-ui-gtk4 targets Linux Wayland exclusively (no X11/Windows/macOS support).");

#[cfg(target_os = "linux")]
mod wayland_app {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::mpsc as std_mpsc;
    use std::time::Duration;

    use clap::Parser;
    use gtk4::gdk;
    use gtk4::glib;
    use gtk4::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;
    use tokio::sync::mpsc as tokio_mpsc;
    use wireloom_crypto::encode_hex;
    use wireloom_daemon::{IpcClient, default_socket_path};
    use wireloom_proto::ipc::v1::{
        self as ipc, GetStatusRequest, InitClusterRequest, JoinClusterRequest, ListMessagesRequest,
        ListPeersRequest, NodeRole, Request, ScreenShareActionRequest, SendMessageRequest,
        VoiceActionRequest, event as ipc_event, request, response,
    };

    #[derive(Debug, Parser)]
    #[command(
        name = "wireloom-ui-gtk4",
        version,
        about = "WireLoom GTK 4 + libadwaita thin GUI head (Linux Wayland Only)"
    )]
    struct Args {
        #[arg(long, env = "WIRELOOM_SOCKET")]
        socket: Option<PathBuf>,
    }

    enum DaemonCmd {
        Reconnect,
        Refresh { search_query: String },
        SendMessage { body: String },
        InitCluster,
        JoinCluster { invite: String },
        VoiceAction { action: String },
        ScreenShareAction { action: String },
    }

    enum DaemonUpdate {
        Connected(String),
        Disconnected(String),
        Snapshot {
            node_summary: String,
            peers: Vec<ipc::PeerInfo>,
            messages: Vec<ipc::ChatMessage>,
        },
        ChatReceived(ipc::ChatMessage),
        Telemetry(String),
        Banner(String),
        InviteGenerated(String),
    }

    pub fn run() -> glib::ExitCode {
        let args = Args::parse();
        let socket_path = args.socket.unwrap_or_else(default_socket_path);

        // Enforce native Wayland backend (never silently fall back to XWayland).
        // SAFETY: invoked at process entry before GTK/GLib initializes threads.
        unsafe {
            std::env::set_var("GDK_BACKEND", "wayland");
        }

        let app = adw::Application::builder()
            .application_id("org.wireloom.ui.gtk4")
            .build();

        let socket_clone = socket_path.clone();
        app.connect_activate(move |app| build_ui(app, socket_clone.clone()));
        app.run_with_args::<&str>(&[])
    }

    fn build_ui(app: &adw::Application, socket_path: PathBuf) {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::PreferDark);

        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel::<DaemonCmd>();
        let (upd_tx, upd_rx) = std_mpsc::channel::<DaemonUpdate>();

        std::thread::Builder::new()
            .name("wireloom-gtk4-ipc".into())
            .spawn(move || {
                let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
                rt.block_on(ipc_worker_loop(socket_path, cmd_rx, upd_tx));
            })
            .expect("spawn gtk4 ipc worker");

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("WireLoom — GTK 4 + libadwaita Thin Head (Linux Wayland)")
            .default_width(1260)
            .default_height(820)
            .build();

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let header = adw::HeaderBar::new();
        let reconnect_btn = gtk4::Button::with_label("Reconnect");
        let refresh_btn = gtk4::Button::with_label("Refresh");
        header.pack_end(&refresh_btn);
        header.pack_end(&reconnect_btn);
        root_box.append(&header);

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        content_box.set_margin_top(6);
        content_box.set_margin_bottom(8);
        content_box.set_margin_start(10);
        content_box.set_margin_end(10);
        content_box.set_vexpand(true);

        // Top status & Wayland fractional scaling diagnostics strip
        let conn_label = gtk4::Label::new(Some("Connecting to wireloomd..."));
        conn_label.set_halign(gtk4::Align::Start);
        let node_label = gtk4::Label::new(Some("Not connected"));
        node_label.set_halign(gtk4::Align::Start);
        node_label.set_hexpand(true);

        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        top_row.append(&conn_label);
        top_row.append(&node_label);
        content_box.append(&top_row);

        let scale_label = gtk4::Label::new(Some("GTK 4 Wayland | probing fractional scale..."));
        scale_label.set_halign(gtk4::Align::Start);
        scale_label.set_hexpand(true);
        let bench_label = gtk4::Label::new(Some(
            "清晰度基准 12px/14px 超高清投屏 1408 MTU — 1px 细线零模糊检测",
        ));
        let diag_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        diag_row.append(&scale_label);
        diag_row.append(&bench_label);
        content_box.append(&diag_row);
        content_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        // Main 3-column shootout layout
        let main_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        main_row.set_vexpand(true);

        // Left: Online Peers + Cluster Invite
        let left_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        left_box.set_width_request(275);
        left_box.append(&gtk4::Label::new(Some("Online Peers (WireGuard / PEX)")));
        let peer_list = gtk4::ListBox::new();
        peer_list.set_selection_mode(gtk4::SelectionMode::None);
        let peer_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&peer_list)
            .build();
        left_box.append(&peer_scroll);

        let init_btn = gtk4::Button::with_label("Init Cluster & Generate Invite");
        let invite_out = gtk4::Entry::builder()
            .editable(false)
            .placeholder_text("Generated wl1:... invite")
            .build();
        let invite_in = gtk4::Entry::builder()
            .placeholder_text("Paste wl1:... invite")
            .hexpand(true)
            .build();
        let join_btn = gtk4::Button::with_label("Join");
        let join_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        join_row.append(&invite_in);
        join_row.append(&join_btn);
        left_box.append(&init_btn);
        left_box.append(&invite_out);
        left_box.append(&join_row);
        main_row.append(&left_box);

        // Center: Chat Timeline + FTS5 Search + Native Wayland IME-Safe Composer
        let center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        center_box.set_hexpand(true);
        let search_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let ch_label = gtk4::Label::new(Some("#general — Local-First OpLog Chat"));
        ch_label.set_halign(gtk4::Align::Start);
        ch_label.set_hexpand(true);
        let search_entry = gtk4::Entry::builder()
            .placeholder_text("CJK FTS5 搜索 (如: 投屏)")
            .width_chars(22)
            .build();
        let search_btn = gtk4::Button::with_label("Search");
        search_row.append(&ch_label);
        search_row.append(&search_entry);
        search_row.append(&search_btn);
        center_box.append(&search_row);

        let msg_list = gtk4::ListBox::new();
        msg_list.set_selection_mode(gtk4::SelectionMode::None);
        let msg_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&msg_list)
            .build();
        center_box.append(&msg_scroll);

        let composer_view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .hexpand(true)
            .height_request(64)
            .build();
        let send_btn = gtk4::Button::with_label("Send");
        let comp_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        comp_row.append(&composer_view);
        comp_row.append(&send_btn);
        center_box.append(&comp_row);
        main_row.append(&center_box);

        // Right: Dedicated Simplified Chinese IME Stress Lab (IBus / Fcitx5)
        let right_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        right_box.set_width_request(330);
        right_box.append(&gtk4::Label::new(Some("简中输入法专项压测 (GTK4 IMContext)")));
        let ime_single = gtk4::Entry::builder()
            .placeholder_text("1. 单行拼音 Preedit & 候选框跟随压测...")
            .build();
        let ime_multi = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .height_request(84)
            .build();
        let ime_stats = gtk4::Label::new(Some("Send: 0 | Commits: 0"));
        ime_stats.set_halign(gtk4::Align::Start);
        let ime_log_buf = gtk4::TextBuffer::new(None);
        let ime_log_view = gtk4::TextView::builder()
            .buffer(&ime_log_buf)
            .editable(false)
            .vexpand(true)
            .build();
        let ime_log_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&ime_log_view)
            .build();
        let ime_corner = gtk4::Entry::builder()
            .placeholder_text("3. 窗口右下角候选框防漂移测试...")
            .build();

        right_box.append(&ime_single);
        right_box.append(&ime_multi);
        right_box.append(&ime_stats);
        right_box.append(&ime_log_scroll);
        right_box.append(&ime_corner);
        main_row.append(&right_box);

        content_box.append(&main_row);

        // Bottom Voice & 50Mbps Screen Share Triggers + Telemetry
        let bot_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let vj_btn = gtk4::Button::with_label("Join / Leave Voice");
        let vm_btn = gtk4::Button::with_label("Mute / Unmute");
        let ss_btn = gtk4::Button::with_label("Start / Stop 50Mbps Share");
        let sw_btn = gtk4::Button::with_label("Watch Remote (Viewer)");
        let telemetry_label = gtk4::Label::new(Some("Telemetry: Idle (M4/M5 ready)"));
        telemetry_label.set_hexpand(true);
        telemetry_label.set_halign(gtk4::Align::End);
        let banner_label = gtk4::Label::new(None);

        bot_row.append(&vj_btn);
        bot_row.append(&vm_btn);
        bot_row.append(&ss_btn);
        bot_row.append(&sw_btn);
        bot_row.append(&telemetry_label);
        bot_row.append(&banner_label);
        content_box.append(&bot_row);

        root_box.append(&content_box);
        window.set_content(Some(&root_box));

        let send_count = Rc::new(RefCell::new(0u32));
        let commit_count = Rc::new(RefCell::new(0u32));
        let append_ime_log = {
            let buf = ime_log_buf.clone();
            let stats = ime_stats.clone();
            let sc = send_count.clone();
            let cc = commit_count.clone();
            move |line: &str| {
                let mut start = buf.start_iter();
                buf.insert(&mut start, &format!("{line}\n"));
                stats.set_text(&format!("Send: {} | Commits: {}", *sc.borrow(), *cc.borrow()));
            }
        };

        // Native GTK4 Bubble-phase Enter handling:
        // GTK4 TextView's built-in IMContext (IBus/Fcitx5) consumes Enter FIRST during Preedit;
        // only non-composing bare Enter reaches Bubble phase to submit the chat message!
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Bubble);
        {
            let tx = cmd_tx.clone();
            let cv = composer_view.clone();
            let sc = send_count.clone();
            let log_fn = append_ime_log.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if (key == gdk::Key::Return || key == gdk::Key::KP_Enter)
                    && !mods.contains(gdk::ModifierType::SHIFT_MASK)
                {
                    let buf = cv.buffer();
                    let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                    let trimmed = text.trim().to_string();
                    if !trimmed.is_empty() {
                        let _ = tx.send(DaemonCmd::SendMessage {
                            body: trimmed.clone(),
                        });
                        buf.set_text("");
                        *sc.borrow_mut() += 1;
                        log_fn(&format!("SEND: \"{trimmed}\""));
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        composer_view.add_controller(key_ctrl);

        {
            let cc = commit_count.clone();
            let log_fn = append_ime_log.clone();
            ime_single.connect_changed(move |e| {
                *cc.borrow_mut() += 1;
                log_fn(&format!("SINGLE CHANGED: \"{}\"", e.text()));
            });
        }

        // Button wiring
        {
            let tx = cmd_tx.clone();
            reconnect_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Reconnect);
            });
        }
        {
            let tx = cmd_tx.clone();
            let se = search_entry.clone();
            refresh_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Refresh {
                    search_query: se.text().to_string(),
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let se = search_entry.clone();
            search_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Refresh {
                    search_query: se.text().to_string(),
                });
            });
            let tx2 = cmd_tx.clone();
            search_entry.connect_activate(move |e| {
                let _ = tx2.send(DaemonCmd::Refresh {
                    search_query: e.text().to_string(),
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let cv = composer_view.clone();
            send_btn.connect_clicked(move |_| {
                let buf = cv.buffer();
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                let trimmed = text.trim().to_string();
                if !trimmed.is_empty() {
                    let _ = tx.send(DaemonCmd::SendMessage { body: trimmed });
                    buf.set_text("");
                }
            });
        }
        {
            let tx = cmd_tx.clone();
            init_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::InitCluster);
            });
        }
        {
            let tx = cmd_tx.clone();
            let ii = invite_in.clone();
            join_btn.connect_clicked(move |_| {
                let code = ii.text().trim().to_string();
                if !code.is_empty() {
                    let _ = tx.send(DaemonCmd::JoinCluster { invite: code });
                    ii.set_text("");
                }
            });
        }
        {
            let tx = cmd_tx.clone();
            vj_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_join".into(),
                });
            });
            let tx = cmd_tx.clone();
            vm_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_mute".into(),
                });
            });
            let tx = cmd_tx.clone();
            ss_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ScreenShareAction {
                    action: "toggle_share".into(),
                });
            });
            let tx = cmd_tx.clone();
            sw_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ScreenShareAction {
                    action: "watch".into(),
                });
            });
        }

        // Poll daemon updates + refresh live GTK4 Wayland fractional surface scale (wp-fractional-scale-v1)
        let win_weak = window.downgrade();
        glib::timeout_add_local(Duration::from_millis(30), move || {
            if let Some(w) = win_weak.upgrade()
                && let Some(surf) = w.surface()
            {
                let frac_scale = surf.scale();
                let lw = w.width();
                let lh = w.height();
                let pw = (lw as f64 * frac_scale).round() as i32;
                let ph = (lh as f64 * frac_scale).round() as i32;
                scale_label.set_text(&format!(
                    "GTK 4 + libadwaita (Wayland) | Fractional Scale {frac_scale:.2}x | Logical {lw}x{lh} -> Physical {pw}x{ph} px"
                ));
            }

            while let Ok(upd) = upd_rx.try_recv() {
                match upd {
                    DaemonUpdate::Connected(ver) => {
                        conn_label.set_text(&format!("Connected (v{ver})"));
                        let _ = cmd_tx.send(DaemonCmd::Refresh {
                            search_query: search_entry.text().to_string(),
                        });
                    }
                    DaemonUpdate::Disconnected(r) => conn_label.set_text(&format!("Offline: {r}")),
                    DaemonUpdate::Snapshot {
                        node_summary,
                        peers,
                        messages,
                    } => {
                        node_label.set_text(&node_summary);
                        while let Some(child) = peer_list.first_child() {
                            peer_list.remove(&child);
                        }
                        for p in peers {
                            let dot = if p.state == ipc::PeerConnectionState::Online as i32 {
                                "●"
                            } else {
                                "○"
                            };
                            let role = if p.role == NodeRole::Light as i32 {
                                "LIGHT"
                            } else {
                                "FULL"
                            };
                            let lbl = gtk4::Label::new(Some(&format!(
                                "{dot} {} [{role}] {}ms MTU {}\n{}",
                                if p.is_self {
                                    format!("{} (self)", p.display_name)
                                } else {
                                    p.display_name
                                },
                                p.rtt_ms,
                                p.effective_mtu,
                                p.endpoints.join(", ")
                            )));
                            lbl.set_halign(gtk4::Align::Start);
                            lbl.set_wrap(true);
                            peer_list.append(&lbl);
                        }

                        while let Some(child) = msg_list.first_child() {
                            msg_list.remove(&child);
                        }
                        for m in messages {
                            append_msg_row(&msg_list, &m);
                        }
                    }
                    DaemonUpdate::ChatReceived(m) => {
                        if search_entry.text().trim().is_empty() {
                            append_msg_row(&msg_list, &m);
                        } else {
                            let _ = cmd_tx.send(DaemonCmd::Refresh {
                                search_query: search_entry.text().to_string(),
                            });
                        }
                    }
                    DaemonUpdate::Telemetry(t) => telemetry_label.set_text(&t),
                    DaemonUpdate::Banner(b) => banner_label.set_text(&b),
                    DaemonUpdate::InviteGenerated(inv) => {
                        invite_out.set_text(&inv);
                        let _ = cmd_tx.send(DaemonCmd::Refresh {
                            search_query: search_entry.text().to_string(),
                        });
                    }
                }
            }
            glib::ControlFlow::Continue
        });

        window.present();
    }

    fn append_msg_row(list: &gtk4::ListBox, m: &ipc::ChatMessage) {
        let body = if m.is_deleted {
            "<deleted>".to_string()
        } else {
            m.body_text.clone()
        };
        let short = &encode_hex(&m.event_id)[..12.min(m.event_id.len() * 2)];
        let lbl = gtk4::Label::new(Some(&format!("[{short}] <{}> {body}", m.sender_name)));
        lbl.set_halign(gtk4::Align::Start);
        lbl.set_wrap(true);
        list.append(&lbl);
    }

    async fn ipc_worker_loop(
        socket_path: PathBuf,
        mut cmd_rx: tokio_mpsc::UnboundedReceiver<DaemonCmd>,
        upd_tx: std_mpsc::Sender<DaemonUpdate>,
    ) {
        loop {
            let mut client = match IpcClient::connect(
                &socket_path,
                "gtk4",
                env!("CARGO_PKG_VERSION"),
                vec!["all".into()],
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    let _ = upd_tx.send(DaemonUpdate::Disconnected(e.to_string()));
                    tokio::select! {
                        c = cmd_rx.recv() => { if c.is_none() { return; } }
                        _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                    }
                    continue;
                }
            };
            let _ = upd_tx.send(DaemonUpdate::Connected(
                client.hello_ack().daemon_version.clone(),
            ));
            let mut events_rx = client.take_event_receiver();

            loop {
                tokio::select! {
                    cmd_opt = cmd_rx.recv() => {
                        let Some(cmd) = cmd_opt else { return; };
                        match cmd {
                            DaemonCmd::Reconnect => break,
                            DaemonCmd::Refresh { search_query } => {
                                if let Some(snap) = fetch_snapshot(&client, &search_query).await {
                                    let _ = upd_tx.send(snap);
                                }
                            }
                            DaemonCmd::SendMessage { body } => {
                                let _ = client.request(Request {
                                    payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                        channel_id: "general".into(),
                                        body_text: body,
                                        attachment_file_id: vec![],
                                    })),
                                }).await;
                            }
                            DaemonCmd::InitCluster => {
                                let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "gtk4-node".into());
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::InitCluster(InitClusterRequest {
                                        display_name: host,
                                        role: NodeRole::Full as i32,
                                        advertise_endpoints: vec![],
                                    })),
                                }).await && r.ok && let Some(response::Payload::InitCluster(ic)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ic.invite_code));
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("Cluster {}", ic.cluster_id_hex)));
                                }
                            }
                            DaemonCmd::JoinCluster { invite } => {
                                let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "gtk4-node".into());
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::JoinCluster(JoinClusterRequest {
                                        invite_code: invite,
                                        display_name: host,
                                        role: NodeRole::Full as i32,
                                        advertise_endpoints: vec![],
                                    })),
                                }).await {
                                    let msg = if r.ok {
                                        "Joined cluster".to_string()
                                    } else {
                                        r.error.map(|e| e.message).unwrap_or_else(|| "join failed".into())
                                    };
                                    let _ = upd_tx.send(DaemonUpdate::Banner(msg));
                                }
                            }
                            DaemonCmd::VoiceAction { action } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                                        action: action.clone(),
                                        room_id: "general".into(),
                                    })),
                                }).await {
                                    let msg = if r.ok {
                                        match r.payload {
                                            Some(response::Payload::VoiceAction(v)) => format!(
                                                "Voice: {} | {}",
                                                if v.active { "ACTIVE" } else { "OFF" },
                                                if v.muted { "MUTED" } else { "LIVE" }
                                            ),
                                            _ => format!("Voice {action}: OK"),
                                        }
                                    } else {
                                        let e = r.error.unwrap_or_default();
                                        format!("Voice [{}]: {}", e.code, e.message)
                                    };
                                    let _ = upd_tx.send(DaemonUpdate::Banner(msg));
                                }
                            }
                            DaemonCmd::ScreenShareAction { action } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ScreenShareAction(ScreenShareActionRequest {
                                        action: action.clone(),
                                        target_node_id: vec![],
                                        target_bitrate_mbps: 50,
                                        target_fps: 60,
                                        mtu_override: 0,
                                    })),
                                }).await {
                                    let msg = if r.ok {
                                        match r.payload {
                                            Some(response::Payload::ScreenShareAction(s)) => {
                                                let mut viewer_note = "";
                                                if action == "watch" && try_spawn_viewer(&socket_path) {
                                                    viewer_note = " (Viewer launched)";
                                                }
                                                format!(
                                                    "Screen: {}{} | MTU {} | {} | ZC:{}",
                                                    if s.sharing {
                                                        "SHARING"
                                                    } else if s.watching {
                                                        "WATCHING"
                                                    } else {
                                                        "IDLE"
                                                    },
                                                    viewer_note,
                                                    s.negotiated_mtu,
                                                    s.codec,
                                                    if s.zero_copy_active { "ON" } else { "OFF" }
                                                )
                                            }
                                            _ => format!("ScreenShare {action}: OK"),
                                        }
                                    } else {
                                        let e = r.error.unwrap_or_default();
                                        format!("ScreenShare [{}]: {}", e.code, e.message)
                                    };
                                    let _ = upd_tx.send(DaemonUpdate::Banner(msg));
                                }
                            }
                        }
                    }
                    ev_opt = async {
                        match &mut events_rx {
                            Some(rx) => rx.recv().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let Some(ev) = ev_opt else { break; };
                        match ev.payload {
                            Some(ipc_event::Payload::PeerPresenceChanged(_))
                            | Some(ipc_event::Payload::PeerBookUpdated(_))
                            | Some(ipc_event::Payload::ClusterStateChanged(_)) => {
                                if let Some(snap) = fetch_snapshot(&client, "").await {
                                    let _ = upd_tx.send(snap);
                                }
                            }
                            Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                if let Some(m) = c.message {
                                    let _ = upd_tx.send(DaemonUpdate::ChatReceived(m));
                                }
                            }
                            Some(ipc_event::Payload::MediaTelemetry(t)) => {
                                let _ = upd_tx.send(DaemonUpdate::Telemetry(format!(
                                    "Voice {:.1} dBFS | RTT {}ms | MTU {} | Loss {:.2}% | Video {:.1} Mbps@{:.0}fps | FEC {:.1}% | ZC {}",
                                    t.voice_level_db,
                                    t.rtt_ms,
                                    t.effective_mtu,
                                    t.packet_loss_percent,
                                    t.video_bitrate_kbps as f32 / 1000.0,
                                    t.video_fps,
                                    t.fec_overhead_percent,
                                    if t.zero_copy_active { "ON" } else { "OFF" }
                                )));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    async fn fetch_snapshot(client: &IpcClient, search_query: &str) -> Option<DaemonUpdate> {
        let status = client
            .request(Request {
                payload: Some(request::Payload::GetStatus(GetStatusRequest {})),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::GetStatus(s)) => Some(s),
                _ => None,
            })?;

        let role = if status.role == NodeRole::Light as i32 {
            "LIGHT"
        } else {
            "FULL"
        };
        let node_summary = format!(
            "{} ({}) | {} | MTU {} | Peers {}/{} | IPC Heads: {}",
            status.display_name,
            status.fingerprint,
            role,
            status.effective_mtu,
            status.online_peer_count,
            status.total_peer_count,
            status.connected_ipc_clients
        );

        let peers = client
            .request(Request {
                payload: Some(request::Payload::ListPeers(ListPeersRequest {})),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::ListPeers(lp)) => Some(lp.peers),
                _ => None,
            })
            .unwrap_or_default();

        let messages = client
            .request(Request {
                payload: Some(request::Payload::ListMessages(ListMessagesRequest {
                    channel_id: "general".into(),
                    limit: 200,
                    search_query: search_query.to_string(),
                })),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::ListMessages(lm)) => Some(lm.messages),
                _ => None,
            })
            .unwrap_or_default();

        Some(DaemonUpdate::Snapshot {
            node_summary,
            peers,
            messages,
        })
    }

    fn try_spawn_viewer(socket_path: &std::path::Path) -> bool {
        let exe_name = "wireloom-viewer";
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(cur) = std::env::current_exe()
            && let Some(dir) = cur.parent()
        {
            candidates.push(dir.join(exe_name));
        }
        candidates.push(PathBuf::from("clients/viewer/target/release").join(exe_name));
        candidates.push(PathBuf::from("clients/viewer/target/debug").join(exe_name));
        candidates.push(PathBuf::from("../viewer/target/release").join(exe_name));
        candidates.push(PathBuf::from("../viewer/target/debug").join(exe_name));
        candidates.push(PathBuf::from(exe_name));

        for cand in candidates {
            if cand.components().count() > 1 && !cand.exists() {
                continue;
            }
            if std::process::Command::new(&cand)
                .arg("--socket")
                .arg(socket_path)
                .spawn()
                .is_ok()
            {
                return true;
            }
        }
        false
    }
}

#[cfg(target_os = "linux")]
fn main() -> gtk4::glib::ExitCode {
    wayland_app::run()
}

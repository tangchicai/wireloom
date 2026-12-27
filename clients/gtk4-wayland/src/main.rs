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
    use gtk4::glib;
    use gtk4::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;
    use tokio::sync::mpsc as tokio_mpsc;
    use wireloom_daemon::{IpcClient, default_socket_path};
    use wireloom_proto::ipc::v1::{
        self as ipc, CreateChannelRequest, CreateInviteRequest, DeleteChannelRequest,
        DeleteMessageRequest, EditMessageRequest, FetchFileRequest, GetStatusRequest,
        InitClusterRequest, JoinClusterRequest, ListAdaptersRequest, ListChannelsRequest,
        ListFilesRequest, ListMessagesRequest, ListPeersRequest, NodeRole, PutFileRequest,
        ReconnectPeersRequest, Request, ScreenShareActionRequest, SelectBindAdapterRequest,
        SendMessageRequest, VoiceActionRequest, event as ipc_event, request, response,
    };

    type EditTarget = Rc<RefCell<Option<(Vec<u8>, String)>>>;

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
        Refresh {
            channel_id: String,
            search_query: String,
            refresh_adapters: bool,
        },
        CreateChannel {
            channel_id: String,
        },
        DeleteChannel {
            channel_id: String,
            move_messages_to_general: bool,
        },
        SendMessage {
            channel_id: String,
            body: String,
        },
        EditMessage {
            event_id: Vec<u8>,
            new_body: String,
        },
        DeleteMessage {
            event_id: Vec<u8>,
        },
        PutFile {
            channel_id: String,
            local_path: String,
        },
        FetchFile {
            file_id: Vec<u8>,
            filename: String,
        },
        InitCluster,
        CreateInvite,
        JoinCluster {
            invite: String,
        },
        ReconnectPeers,
        SelectBindAdapter(String),
        VoiceAction {
            action: String,
            room_id: String,
        },
        ScreenShareAction {
            action: String,
            bitrate_mbps: u32,
            fps: u32,
        },
    }

    enum DaemonUpdate {
        Connected(String),
        Disconnected(String),
        Snapshot {
            node_summary: String,
            channels: Vec<ipc::ChannelInfo>,
            peers: Vec<ipc::PeerInfo>,
            messages: Vec<ipc::ChatMessage>,
            files: Vec<ipc::FileManifestInfo>,
            adapters: Vec<ipc::NetworkAdapterInfo>,
        },
        ChatReceived(ipc::ChatMessage),
        ChunkProgress(String),
        VoiceState {
            active: bool,
            muted: bool,
        },
        ScreenState {
            sharing: bool,
            watching: bool,
            codec: String,
            mtu: u32,
            zero_copy: bool,
        },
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

        let active_channel = Rc::new(RefCell::new("general".to_string()));
        let editing_target: EditTarget = Rc::new(RefCell::new(None));
        let share_bitrate = Rc::new(RefCell::new(50u32));
        let share_fps = Rc::new(RefCell::new(60u32));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("WireLoom — GTK 4 + libadwaita (Wayland)")
            .default_width(1340)
            .default_height(860)
            .build();

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let header = adw::HeaderBar::new();
        let reconnect_btn = gtk4::Button::with_label("Reconnect");
        let refresh_btn = gtk4::Button::with_label("Refresh");
        header.pack_end(&refresh_btn);
        header.pack_end(&reconnect_btn);
        root_box.append(&header);

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        content_box.set_margin_top(6);
        content_box.set_margin_bottom(8);
        content_box.set_margin_start(10);
        content_box.set_margin_end(10);
        content_box.set_vexpand(true);

        // Top status strip
        let conn_label = gtk4::Label::new(Some("Connecting to wireloomd..."));
        conn_label.set_halign(gtk4::Align::Start);
        let node_label = gtk4::Label::new(Some("Not connected"));
        node_label.set_halign(gtk4::Align::Start);
        node_label.set_hexpand(true);
        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        top_row.append(&conn_label);
        top_row.append(&node_label);
        content_box.append(&top_row);
        content_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        // Main 3-column layout
        let main_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        main_row.set_vexpand(true);

        // LEFT: Channels + Peers + Cluster Invites
        let left_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        left_box.set_width_request(280);

        let ch_header = gtk4::Label::new(Some("Channels"));
        ch_header.set_halign(gtk4::Align::Start);
        left_box.append(&ch_header);

        let ch_list = gtk4::ListBox::new();
        ch_list.set_selection_mode(gtk4::SelectionMode::None);
        let ch_scroll = gtk4::ScrolledWindow::builder()
            .height_request(125)
            .child(&ch_list)
            .build();
        left_box.append(&ch_scroll);

        let new_ch_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let new_ch_entry = gtk4::Entry::builder()
            .placeholder_text("new-channel")
            .hexpand(true)
            .build();
        let new_ch_btn = gtk4::Button::with_label("+");
        new_ch_row.append(&new_ch_entry);
        new_ch_row.append(&new_ch_btn);
        left_box.append(&new_ch_row);

        left_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let peer_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let peer_lbl = gtk4::Label::new(Some("Peers (WireGuard / PEX)"));
        peer_lbl.set_halign(gtk4::Align::Start);
        peer_lbl.set_hexpand(true);
        let dial_btn = gtk4::Button::with_label("Dial");
        peer_hdr.append(&peer_lbl);
        peer_hdr.append(&dial_btn);
        left_box.append(&peer_hdr);

        let peer_list = gtk4::ListBox::new();
        peer_list.set_selection_mode(gtk4::SelectionMode::None);
        let peer_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&peer_list)
            .build();
        left_box.append(&peer_scroll);

        left_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let cluster_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let init_btn = gtk4::Button::with_label("Init Cluster");
        init_btn.set_hexpand(true);
        let new_inv_btn = gtk4::Button::with_label("New Invite");
        new_inv_btn.set_hexpand(true);
        cluster_btns.append(&init_btn);
        cluster_btns.append(&new_inv_btn);
        left_box.append(&cluster_btns);

        let invite_out = gtk4::Entry::builder()
            .placeholder_text("Generated wl1:... invite")
            .editable(false)
            .build();
        left_box.append(&invite_out);

        let join_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let join_entry = gtk4::Entry::builder()
            .placeholder_text("Paste wl1:... invite")
            .hexpand(true)
            .build();
        let join_btn = gtk4::Button::with_label("Join");
        join_row.append(&join_entry);
        join_row.append(&join_btn);
        left_box.append(&join_row);

        // CENTER: OpLog Chat + FTS5 Search + Edit/Delete + Composer
        let center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        center_box.set_hexpand(true);

        let search_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let chat_title = gtk4::Label::new(Some("#general — Local-First OpLog Chat"));
        chat_title.set_halign(gtk4::Align::Start);
        chat_title.set_hexpand(true);
        let del_ch_btn = gtk4::Button::with_label("Del #ch");
        del_ch_btn.set_visible(false);
        let search_entry = gtk4::Entry::builder()
            .placeholder_text("CJK FTS5 搜索...")
            .width_chars(20)
            .build();
        let search_btn = gtk4::Button::with_label("Search");
        search_row.append(&chat_title);
        search_row.append(&del_ch_btn);
        search_row.append(&search_entry);
        search_row.append(&search_btn);
        center_box.append(&search_row);

        let del_ch_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let del_ch_lbl = gtk4::Label::new(Some("Delete channel?"));
        del_ch_lbl.set_halign(gtk4::Align::Start);
        del_ch_lbl.set_hexpand(true);
        let del_ch_keep_btn = gtk4::Button::with_label("Keep -> #general");
        let del_ch_purge_btn = gtk4::Button::with_label("Delete Messages");
        let del_ch_cancel_btn = gtk4::Button::with_label("Cancel");
        del_ch_bar.append(&del_ch_lbl);
        del_ch_bar.append(&del_ch_keep_btn);
        del_ch_bar.append(&del_ch_purge_btn);
        del_ch_bar.append(&del_ch_cancel_btn);
        del_ch_bar.set_visible(false);
        center_box.append(&del_ch_bar);

        let msg_list = gtk4::ListBox::new();
        msg_list.set_selection_mode(gtk4::SelectionMode::None);
        let msg_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&msg_list)
            .build();
        center_box.append(&msg_scroll);

        let edit_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let edit_label = gtk4::Label::new(None);
        edit_label.set_halign(gtk4::Align::Start);
        edit_label.set_hexpand(true);
        let cancel_edit_btn = gtk4::Button::with_label("Cancel Edit");
        edit_bar.append(&edit_label);
        edit_bar.append(&cancel_edit_btn);
        edit_bar.set_visible(false);
        center_box.append(&edit_bar);

        let composer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let composer_entry = gtk4::Entry::builder()
            .placeholder_text("输入消息（Enter 发送）...")
            .hexpand(true)
            .build();
        let send_btn = gtk4::Button::with_label("Send");
        composer_row.append(&composer_entry);
        composer_row.append(&send_btn);
        center_box.append(&composer_row);

        // RIGHT: Production 3-Tab Utility Stack (Files / Media / Network)
        let right_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        right_box.set_width_request(345);

        let right_stack = gtk4::Stack::new();
        right_stack.set_vexpand(true);
        let switcher = gtk4::StackSwitcher::new();
        switcher.set_stack(Some(&right_stack));
        right_box.append(&switcher);
        right_box.append(&right_stack);

        // Tab 1: Files (Mini ChunkStore)
        let files_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let files_title = gtk4::Label::new(Some("Mini ChunkStore (BLAKE3 / RF=2)"));
        files_title.set_halign(gtk4::Align::Start);
        files_tab.append(&files_title);

        let upload_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let upload_entry = gtk4::Entry::builder()
            .placeholder_text("Local file path to upload...")
            .hexpand(true)
            .build();
        let upload_btn = gtk4::Button::with_label("Upload");
        upload_row.append(&upload_entry);
        upload_row.append(&upload_btn);
        files_tab.append(&upload_row);

        let chunk_prog_lbl = gtk4::Label::new(None);
        chunk_prog_lbl.set_halign(gtk4::Align::Start);
        chunk_prog_lbl.set_wrap(true);
        files_tab.append(&chunk_prog_lbl);

        let file_list = gtk4::ListBox::new();
        file_list.set_selection_mode(gtk4::SelectionMode::None);
        let file_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&file_list)
            .build();
        files_tab.append(&file_scroll);
        right_stack.add_titled(&files_tab, Some("files"), "Files");

        // Tab 2: Media (Opus Voice + 50Mbps Screen Share)
        let media_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let voice_title = gtk4::Label::new(Some("Opus Voice (P0 DSCP EF)"));
        voice_title.set_halign(gtk4::Align::Start);
        let voice_state_lbl = gtk4::Label::new(Some("State: OFF | Mic: LIVE"));
        voice_state_lbl.set_halign(gtk4::Align::Start);
        let media_voice_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let panel_voice_btn = gtk4::Button::with_label("Join Voice");
        panel_voice_btn.set_hexpand(true);
        let panel_mute_btn = gtk4::Button::with_label("Mute");
        panel_mute_btn.set_hexpand(true);
        media_voice_row.append(&panel_voice_btn);
        media_voice_row.append(&panel_mute_btn);
        media_tab.append(&voice_title);
        media_tab.append(&voice_state_lbl);
        media_tab.append(&media_voice_row);
        media_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let screen_title = gtk4::Label::new(Some("50Mbps Screen Share (1408 MTU + RS-FEC)"));
        screen_title.set_halign(gtk4::Align::Start);
        let screen_state_lbl = gtk4::Label::new(Some("IDLE | 50Mbps@60fps"));
        screen_state_lbl.set_halign(gtk4::Align::Start);
        let br_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        br_row.append(&gtk4::Label::new(Some("Bitrate:")));
        let br_10 = gtk4::Button::with_label("10M");
        let br_25 = gtk4::Button::with_label("25M");
        let br_50 = gtk4::Button::with_label("[50M]");
        let br_80 = gtk4::Button::with_label("80M");
        for b in [&br_10, &br_25, &br_50, &br_80] {
            br_row.append(b);
        }
        let fps_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        fps_row.append(&gtk4::Label::new(Some("FPS:")));
        let fps_60 = gtk4::Button::with_label("[60fps]");
        let fps_120 = gtk4::Button::with_label("120fps");
        fps_row.append(&fps_60);
        fps_row.append(&fps_120);

        let panel_share_btn = gtk4::Button::with_label("Start Screen Share");
        let panel_watch_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let panel_watch_btn = gtk4::Button::with_label("Watch (Viewer)");
        panel_watch_btn.set_hexpand(true);
        let panel_pli_btn = gtk4::Button::with_label("Request PLI");
        panel_pli_btn.set_hexpand(true);
        panel_watch_row.append(&panel_watch_btn);
        panel_watch_row.append(&panel_pli_btn);

        media_tab.append(&screen_title);
        media_tab.append(&screen_state_lbl);
        media_tab.append(&br_row);
        media_tab.append(&fps_row);
        media_tab.append(&panel_share_btn);
        media_tab.append(&panel_watch_row);
        right_stack.add_titled(&media_tab, Some("media"), "Media");

        // Tab 3: Network (WireGuard & Adapters)
        let net_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let net_title = gtk4::Label::new(Some("WireGuard & Adapter Classifier"));
        net_title.set_halign(gtk4::Align::Start);
        let net_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let ref_ad_btn = gtk4::Button::with_label("Refresh");
        ref_ad_btn.set_hexpand(true);
        let auto_bind_btn = gtk4::Button::with_label("Auto");
        auto_bind_btn.set_hexpand(true);
        let net_dial_btn = gtk4::Button::with_label("Dial");
        net_dial_btn.set_hexpand(true);
        net_btns.append(&ref_ad_btn);
        net_btns.append(&auto_bind_btn);
        net_btns.append(&net_dial_btn);
        let ad_list = gtk4::ListBox::new();
        ad_list.set_selection_mode(gtk4::SelectionMode::None);
        let ad_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&ad_list)
            .build();
        net_tab.append(&net_title);
        net_tab.append(&net_btns);
        net_tab.append(&ad_scroll);
        right_stack.add_titled(&net_tab, Some("network"), "Network");

        main_row.append(&left_box);
        main_row.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
        main_row.append(&center_box);
        main_row.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
        main_row.append(&right_box);
        content_box.append(&main_row);

        // Bottom Stateful Bar
        content_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let bottom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let voice_join_btn = gtk4::Button::with_label("Join Voice");
        let voice_mute_btn = gtk4::Button::with_label("Mute");
        let screen_share_btn = gtk4::Button::with_label("Start Share");
        let watch_btn = gtk4::Button::with_label("Watch (Viewer)");
        let telemetry_lbl = gtk4::Label::new(Some("Telemetry: Idle"));
        telemetry_lbl.set_hexpand(true);
        telemetry_lbl.set_halign(gtk4::Align::End);
        let banner_lbl = gtk4::Label::new(None);
        bottom_row.append(&voice_join_btn);
        bottom_row.append(&voice_mute_btn);
        bottom_row.append(&screen_share_btn);
        bottom_row.append(&watch_btn);
        bottom_row.append(&telemetry_lbl);
        bottom_row.append(&banner_lbl);
        content_box.append(&bottom_row);

        root_box.append(&content_box);
        window.set_content(Some(&root_box));

        // Wire signals
        {
            let tx = cmd_tx.clone();
            reconnect_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Reconnect);
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            refresh_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: false,
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            search_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: false,
                });
            });
            let tx2 = cmd_tx.clone();
            let ch2 = active_channel.clone();
            search_entry.connect_activate(move |entry| {
                let _ = tx2.send(DaemonCmd::Refresh {
                    channel_id: ch2.borrow().clone(),
                    search_query: entry.text().to_string(),
                    refresh_adapters: false,
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let entry = new_ch_entry.clone();
            let title = chat_title.clone();
            let create_fn = Rc::new(move || {
                let raw = entry.text().trim().trim_start_matches('#').to_string();
                if !raw.is_empty() {
                    let id = raw.to_ascii_lowercase().replace(' ', "-");
                    *ch.borrow_mut() = id.clone();
                    title.set_text(&format!("#{id} — Local-First OpLog Chat"));
                    entry.set_text("");
                    let _ = tx.send(DaemonCmd::CreateChannel { channel_id: id });
                }
            });
            let c1 = create_fn.clone();
            new_ch_btn.connect_clicked(move |_| c1());
            new_ch_entry.connect_activate(move |_| create_fn());
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let edit_tgt = editing_target.clone();
            let eb = edit_bar.clone();
            let sb = send_btn.clone();
            let ce = composer_entry.clone();
            let submit_fn = Rc::new(move || {
                let txt = ce.text().trim().to_string();
                if txt.is_empty() {
                    return;
                }
                if let Some((eid, _)) = edit_tgt.borrow_mut().take() {
                    eb.set_visible(false);
                    sb.set_label("Send");
                    let _ = tx.send(DaemonCmd::EditMessage {
                        event_id: eid,
                        new_body: txt,
                    });
                } else {
                    let _ = tx.send(DaemonCmd::SendMessage {
                        channel_id: ch.borrow().clone(),
                        body: txt,
                    });
                }
                ce.set_text("");
            });
            let s1 = submit_fn.clone();
            send_btn.connect_clicked(move |_| s1());
            composer_entry.connect_activate(move |_| submit_fn());
        }
        {
            let edit_tgt = editing_target.clone();
            let eb = edit_bar.clone();
            let sb = send_btn.clone();
            let ce = composer_entry.clone();
            cancel_edit_btn.connect_clicked(move |_| {
                *edit_tgt.borrow_mut() = None;
                eb.set_visible(false);
                sb.set_label("Send");
                ce.set_text("");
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
            new_inv_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::CreateInvite);
            });
        }
        {
            let tx = cmd_tx.clone();
            let je = join_entry.clone();
            join_btn.connect_clicked(move |_| {
                let code = je.text().trim().to_string();
                if !code.is_empty() {
                    let _ = tx.send(DaemonCmd::JoinCluster { invite: code });
                    je.set_text("");
                }
            });
        }
        {
            let tx = cmd_tx.clone();
            dial_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ReconnectPeers);
            });
            let tx2 = cmd_tx.clone();
            net_dial_btn.connect_clicked(move |_| {
                let _ = tx2.send(DaemonCmd::ReconnectPeers);
            });
            let tx3 = cmd_tx.clone();
            auto_bind_btn.connect_clicked(move |_| {
                let _ = tx3.send(DaemonCmd::SelectBindAdapter(String::new()));
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            ref_ad_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: true,
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let ue = upload_entry.clone();
            let up_fn = Rc::new(move || {
                let p = ue.text().trim().trim_matches('"').to_string();
                if !p.is_empty() {
                    let _ = tx.send(DaemonCmd::PutFile {
                        channel_id: ch.borrow().clone(),
                        local_path: p,
                    });
                    ue.set_text("");
                }
            });
            let u1 = up_fn.clone();
            upload_btn.connect_clicked(move |_| u1());
            upload_entry.connect_activate(move |_| up_fn());
        }

        // Bitrate & FPS selector buttons
        let update_br_labels = {
            let b10 = br_10.clone();
            let b25 = br_25.clone();
            let b50 = br_50.clone();
            let b80 = br_80.clone();
            let br = share_bitrate.clone();
            Rc::new(move |val: u32| {
                *br.borrow_mut() = val;
                b10.set_label(if val == 10 { "[10M]" } else { "10M" });
                b25.set_label(if val == 25 { "[25M]" } else { "25M" });
                b50.set_label(if val == 50 { "[50M]" } else { "50M" });
                b80.set_label(if val == 80 { "[80M]" } else { "80M" });
            })
        };
        for (btn, val) in [(&br_10, 10), (&br_25, 25), (&br_50, 50), (&br_80, 80)] {
            let f = update_br_labels.clone();
            btn.connect_clicked(move |_| f(val));
        }
        let update_fps_labels = {
            let f60 = fps_60.clone();
            let f120 = fps_120.clone();
            let fps = share_fps.clone();
            Rc::new(move |val: u32| {
                *fps.borrow_mut() = val;
                f60.set_label(if val == 60 { "[60fps]" } else { "60fps" });
                f120.set_label(if val == 120 { "[120fps]" } else { "120fps" });
            })
        };
        for (btn, val) in [(&fps_60, 60), (&fps_120, 120)] {
            let f = update_fps_labels.clone();
            btn.connect_clicked(move |_| f(val));
        }

        // Voice & Screen Share buttons (both bottom bar & Media panel)
        for btn in [&voice_join_btn, &panel_voice_btn] {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_join".into(),
                    room_id: ch.borrow().clone(),
                });
            });
        }
        for btn in [&voice_mute_btn, &panel_mute_btn] {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_mute".into(),
                    room_id: ch.borrow().clone(),
                });
            });
        }
        for btn in [&screen_share_btn, &panel_share_btn] {
            let tx = cmd_tx.clone();
            let br = share_bitrate.clone();
            let fps = share_fps.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ScreenShareAction {
                    action: "toggle_share".into(),
                    bitrate_mbps: *br.borrow(),
                    fps: *fps.borrow(),
                });
            });
        }
        for btn in [&watch_btn, &panel_watch_btn] {
            let tx = cmd_tx.clone();
            let br = share_bitrate.clone();
            let fps = share_fps.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ScreenShareAction {
                    action: "watch".into(),
                    bitrate_mbps: *br.borrow(),
                    fps: *fps.borrow(),
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let br = share_bitrate.clone();
            let fps = share_fps.clone();
            panel_pli_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ScreenShareAction {
                    action: "pli".into(),
                    bitrate_mbps: *br.borrow(),
                    fps: *fps.borrow(),
                });
            });
        }

        // Poll daemon updates on GTK main loop
        let rx_cell = Rc::new(RefCell::new(upd_rx));
        let cmd_for_ui = cmd_tx.clone();
        let ch_for_ui = active_channel.clone();
        let search_for_ui = search_entry.clone();
        {
            let ch = active_channel.clone();
            let bar = del_ch_bar.clone();
            let lbl = del_ch_lbl.clone();
            del_ch_btn.connect_clicked(move |_| {
                let c = ch.borrow().clone();
                if c != "general" {
                    lbl.set_text(&format!("Delete #{c}?"));
                    bar.set_visible(true);
                }
            });
        }
        {
            let bar = del_ch_bar.clone();
            del_ch_cancel_btn.connect_clicked(move |_| {
                bar.set_visible(false);
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let bar = del_ch_bar.clone();
            let btn = del_ch_btn.clone();
            let ct = chat_title.clone();
            del_ch_keep_btn.connect_clicked(move |_| {
                let c = ch.borrow().clone();
                bar.set_visible(false);
                if c != "general" {
                    *ch.borrow_mut() = "general".into();
                    ct.set_text("#general — Local-First OpLog Chat");
                    btn.set_visible(false);
                    let _ = tx.send(DaemonCmd::DeleteChannel {
                        channel_id: c,
                        move_messages_to_general: true,
                    });
                }
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let bar = del_ch_bar.clone();
            let btn = del_ch_btn.clone();
            let ct = chat_title.clone();
            del_ch_purge_btn.connect_clicked(move |_| {
                let c = ch.borrow().clone();
                bar.set_visible(false);
                if c != "general" {
                    *ch.borrow_mut() = "general".into();
                    ct.set_text("#general — Local-First OpLog Chat");
                    btn.set_visible(false);
                    let _ = tx.send(DaemonCmd::DeleteChannel {
                        channel_id: c,
                        move_messages_to_general: false,
                    });
                }
            });
        }

        let edit_tgt_ui = editing_target.clone();
        let edit_bar_ui = edit_bar.clone();
        let edit_lbl_ui = edit_label.clone();
        let send_btn_ui = send_btn.clone();
        let comp_ui = composer_entry.clone();
        let chat_title_ui = chat_title.clone();
        let del_ch_btn_ui = del_ch_btn.clone();
        let del_ch_bar_ui = del_ch_bar.clone();

        glib::timeout_add_local(Duration::from_millis(50), move || {
            let rx = rx_cell.borrow();
            while let Ok(upd) = rx.try_recv() {
                match upd {
                    DaemonUpdate::Connected(ver) => {
                        conn_label.set_text(&format!("Connected (v{ver})"));
                    }
                    DaemonUpdate::Disconnected(reason) => {
                        conn_label.set_text(&format!("Offline: {reason}"));
                    }
                    DaemonUpdate::Snapshot {
                        node_summary,
                        channels,
                        peers,
                        messages,
                        files,
                        adapters,
                    } => {
                        node_label.set_text(&node_summary);
                        clear_listbox(&ch_list);
                        let cur_ch = ch_for_ui.borrow().clone();
                        for c in channels {
                            let label = if c.channel_id == cur_ch {
                                format!("▸ #{}", c.name)
                            } else {
                                format!("  #{}", c.name)
                            };
                            let b = gtk4::Button::with_label(&label);
                            b.set_halign(gtk4::Align::Fill);
                            let cid = c.channel_id.clone();
                            let tx = cmd_for_ui.clone();
                            let ch_ref = ch_for_ui.clone();
                            let se = search_for_ui.clone();
                            let ct = chat_title_ui.clone();
                            let dbtn = del_ch_btn_ui.clone();
                            let dbar = del_ch_bar_ui.clone();
                            b.connect_clicked(move |_| {
                                *ch_ref.borrow_mut() = cid.clone();
                                ct.set_text(&format!("#{cid} — Local-First OpLog Chat"));
                                dbtn.set_visible(cid != "general");
                                dbar.set_visible(false);
                                let _ = tx.send(DaemonCmd::Refresh {
                                    channel_id: cid.clone(),
                                    search_query: se.text().to_string(),
                                    refresh_adapters: false,
                                });
                            });
                            ch_list.append(&b);
                        }
                        del_ch_btn_ui.set_visible(cur_ch != "general");

                        clear_listbox(&peer_list);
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
                            let self_tag = if p.is_self { " (self)" } else { "" };
                            let txt = format!(
                                "{dot} {}{self_tag} [{role}]\n  {}ms | MTU {} | {}",
                                p.display_name,
                                p.rtt_ms,
                                p.effective_mtu,
                                p.endpoints.join(", ")
                            );
                            let lbl = gtk4::Label::new(Some(&txt));
                            lbl.set_halign(gtk4::Align::Start);
                            lbl.set_wrap(true);
                            peer_list.append(&lbl);
                        }

                        clear_listbox(&msg_list);
                        for m in messages {
                            append_msg_row(
                                &msg_list,
                                &m,
                                &cmd_for_ui,
                                &edit_tgt_ui,
                                &edit_bar_ui,
                                &edit_lbl_ui,
                                &send_btn_ui,
                                &comp_ui,
                            );
                        }

                        clear_listbox(&file_list);
                        for f in files {
                            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                            let hex = encode_hex(&f.file_id);
                            let short = &hex[..hex.len().min(8)];
                            let info = format!(
                                "{}\n{} | {} | {}/{} chunks | RF={}",
                                f.filename,
                                short,
                                format_bytes(f.total_bytes),
                                f.chunks_present_locally,
                                f.total_chunks,
                                f.complete_cluster_replicas
                            );
                            let lbl = gtk4::Label::new(Some(&info));
                            lbl.set_halign(gtk4::Align::Start);
                            lbl.set_hexpand(true);
                            lbl.set_wrap(true);
                            let fetch_btn = gtk4::Button::with_label("Fetch");
                            let fid = f.file_id.clone();
                            let fname = f.filename.clone();
                            let tx = cmd_for_ui.clone();
                            fetch_btn.connect_clicked(move |_| {
                                let _ = tx.send(DaemonCmd::FetchFile {
                                    file_id: fid.clone(),
                                    filename: fname.clone(),
                                });
                            });
                            row.append(&lbl);
                            row.append(&fetch_btn);
                            file_list.append(&row);
                        }

                        clear_listbox(&ad_list);
                        for a in adapters {
                            let kind_enum = ipc::AdapterKind::try_from(a.kind)
                                .unwrap_or(ipc::AdapterKind::Other);
                            let kind = match kind_enum {
                                ipc::AdapterKind::WireguardTun => "WireGuardTun",
                                ipc::AdapterKind::PhysicalLan => "PhysicalLan",
                                ipc::AdapterKind::ProxyTun => "ProxyTun (EXCLUDED)",
                                ipc::AdapterKind::VirtualBridge => "VirtualBridge",
                                ipc::AdapterKind::Loopback => "Loopback",
                                _ => "Other",
                            };
                            let star = if a.is_selected_bind { "★ [BIND] " } else { "" };
                            let txt = format!(
                                "{star}{} — {kind}\n  {}/{} | MTU {} | {}",
                                a.name,
                                a.ipv4_address,
                                a.prefix_len,
                                a.mtu,
                                if a.is_up { "UP" } else { "DOWN" }
                            );
                            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                            let lbl = gtk4::Label::new(Some(&txt));
                            lbl.set_halign(gtk4::Align::Start);
                            lbl.set_hexpand(true);
                            lbl.set_wrap(true);
                            row.append(&lbl);
                            if a.is_up && !a.is_selected_bind && kind_enum != ipc::AdapterKind::ProxyTun {
                                let bind_btn = gtk4::Button::with_label("Bind");
                                bind_btn.set_valign(gtk4::Align::Center);
                                let ip = a.ipv4_address.clone();
                                let tx = cmd_for_ui.clone();
                                bind_btn.connect_clicked(move |_| {
                                    let _ = tx.send(DaemonCmd::SelectBindAdapter(ip.clone()));
                                });
                                row.append(&bind_btn);
                            }
                            ad_list.append(&row);
                        }
                    }
                    DaemonUpdate::ChatReceived(m) => {
                        if m.channel_id == *ch_for_ui.borrow() {
                            append_msg_row(
                                &msg_list,
                                &m,
                                &cmd_for_ui,
                                &edit_tgt_ui,
                                &edit_bar_ui,
                                &edit_lbl_ui,
                                &send_btn_ui,
                                &comp_ui,
                            );
                        }
                    }
                    DaemonUpdate::ChunkProgress(p) => chunk_prog_lbl.set_text(&p),
                    DaemonUpdate::VoiceState { active, muted } => {
                        voice_state_lbl.set_text(&format!(
                            "State: {} | Mic: {}",
                            if active { "IN ROOM" } else { "OFF" },
                            if muted { "MUTED" } else { "LIVE" }
                        ));
                        let jlbl = if active { "● Leave Voice" } else { "Join Voice" };
                        let mlbl = if muted { "🔇 Unmute" } else { "Mute" };
                        voice_join_btn.set_label(jlbl);
                        panel_voice_btn.set_label(jlbl);
                        voice_mute_btn.set_label(mlbl);
                        panel_mute_btn.set_label(mlbl);
                    }
                    DaemonUpdate::ScreenState {
                        sharing,
                        watching,
                        codec,
                        mtu,
                        zero_copy,
                    } => {
                        screen_state_lbl.set_text(&format!(
                            "{} | {} | MTU {} | ZC:{}",
                            if sharing {
                                "SHARING"
                            } else if watching {
                                "WATCHING"
                            } else {
                                "IDLE"
                            },
                            codec,
                            mtu,
                            if zero_copy { "ON" } else { "OFF" }
                        ));
                        let slbl = if sharing { "■ Stop Share" } else { "Start Share" };
                        screen_share_btn.set_label(slbl);
                        panel_share_btn.set_label(slbl);
                    }
                    DaemonUpdate::Telemetry(t) => telemetry_lbl.set_text(&t),
                    DaemonUpdate::Banner(b) => banner_lbl.set_text(&b),
                    DaemonUpdate::InviteGenerated(inv) => invite_out.set_text(&inv),
                }
            }
            glib::ControlFlow::Continue
        });

        window.present();
    }

    #[allow(clippy::too_many_arguments)]
    fn append_msg_row(
        msg_list: &gtk4::ListBox,
        m: &ipc::ChatMessage,
        cmd_tx: &tokio_mpsc::UnboundedSender<DaemonCmd>,
        edit_tgt: &EditTarget,
        edit_bar: &gtk4::Box,
        edit_lbl: &gtk4::Label,
        send_btn: &gtk4::Button,
        comp: &gtk4::Entry,
    ) {
        let box_row = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let tag = if m.is_deleted {
            " [tombstone]"
        } else if m.is_edited {
            " (edited)"
        } else {
            ""
        };
        let ts = if m.display_time.is_empty() {
            String::new()
        } else {
            format!("  [{}]", m.display_time)
        };
        let hdr = gtk4::Label::new(Some(&format!("{}{ts}{tag}", m.sender_name)));
        hdr.set_halign(gtk4::Align::Start);
        hdr.set_hexpand(true);
        top.append(&hdr);

        if m.is_self && !m.is_deleted {
            let edit_btn = gtk4::Button::with_label("Edit");
            let del_btn = gtk4::Button::with_label("Del");
            let eid = m.event_id.clone();
            let short: String = encode_hex(&m.event_id).chars().take(12).collect();
            let body_clone = m.body_text.clone();
            let et = edit_tgt.clone();
            let eb = edit_bar.clone();
            let el = edit_lbl.clone();
            let sb = send_btn.clone();
            let ce = comp.clone();
            edit_btn.connect_clicked(move |_| {
                *et.borrow_mut() = Some((eid.clone(), short.clone()));
                el.set_text(&format!("Editing message {short}"));
                eb.set_visible(true);
                sb.set_label("Save");
                ce.set_text(&body_clone);
            });
            let tx = cmd_tx.clone();
            let del_id = m.event_id.clone();
            del_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::DeleteMessage {
                    event_id: del_id.clone(),
                });
            });
            top.append(&edit_btn);
            top.append(&del_btn);
        }

        let body = if m.is_deleted {
            "<deleted>".to_string()
        } else {
            m.body_text.clone()
        };
        let body_lbl = gtk4::Label::new(Some(&body));
        body_lbl.set_halign(gtk4::Align::Start);
        body_lbl.set_wrap(true);
        body_lbl.set_selectable(true);

        box_row.append(&top);
        box_row.append(&body_lbl);
        msg_list.append(&box_row);
    }

    fn clear_listbox(lb: &gtk4::ListBox) {
        while let Some(child) = lb.first_child() {
            lb.remove(&child);
        }
    }

    async fn ipc_worker_loop(
        socket_path: PathBuf,
        mut cmd_rx: tokio_mpsc::UnboundedReceiver<DaemonCmd>,
        upd_tx: std_mpsc::Sender<DaemonUpdate>,
    ) {
        let mut current_channel = "general".to_string();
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
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            };
            let _ = upd_tx.send(DaemonUpdate::Connected(
                client.hello_ack().daemon_version.clone(),
            ));
            let mut events_rx = client.take_event_receiver();

            if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                let _ = upd_tx.send(snap);
            }

            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => {
                        match cmd {
                            DaemonCmd::Reconnect => break,
                            DaemonCmd::Refresh { channel_id, search_query, refresh_adapters } => {
                                current_channel = channel_id.clone();
                                if let Some(snap) = fetch_snapshot(&client, &channel_id, &search_query, refresh_adapters).await {
                                    let _ = upd_tx.send(snap);
                                }
                            }
                            DaemonCmd::CreateChannel { channel_id } => {
                                current_channel = channel_id.clone();
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::CreateChannel(CreateChannelRequest {
                                        channel_id: channel_id.clone(),
                                        name: channel_id.clone(),
                                        topic: String::new(),
                                    })),
                                }).await {
                                    if r.ok {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Channel #{channel_id} ready")));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::DeleteChannel { channel_id, move_messages_to_general } => {
                                current_channel = "general".into();
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DeleteChannel(DeleteChannelRequest {
                                        channel_id: channel_id.clone(),
                                        move_messages_to_general,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::DeleteChannel(dc)) = r.payload {
                                        let note = if move_messages_to_general {
                                            format!("Deleted #{channel_id} ({} msgs moved -> #general)", dc.affected_messages)
                                        } else {
                                            format!("Deleted #{channel_id} ({} msgs purged)", dc.affected_messages)
                                        };
                                        let _ = upd_tx.send(DaemonUpdate::Banner(note));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, "general", "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::SendMessage { channel_id, body } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                        channel_id,
                                        body_text: body,
                                        attachment_file_id: vec![],
                                    })),
                                }).await && !r.ok {
                                    let msg = r.error.map(|e| e.message).unwrap_or_default();
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("Send failed: {msg}")));
                                }
                            }
                            DaemonCmd::EditMessage { event_id, new_body } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::EditMessage(EditMessageRequest {
                                        target_event_id: event_id,
                                        new_body_text: new_body,
                                    })),
                                }).await {
                                    if !r.ok {
                                        let msg = r.error.map(|e| e.message).unwrap_or_default();
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Edit failed: {msg}")));
                                    } else if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::DeleteMessage { event_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DeleteMessage(DeleteMessageRequest {
                                        target_event_id: event_id,
                                    })),
                                }).await {
                                    if !r.ok {
                                        let msg = r.error.map(|e| e.message).unwrap_or_default();
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Delete failed: {msg}")));
                                    } else if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::PutFile { channel_id, local_path } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::PutFile(PutFileRequest {
                                        local_path,
                                        channel_id: channel_id.clone(),
                                        mime_type: String::new(),
                                    })),
                                }).await {
                                    if r.ok {
                                        let _ = upd_tx.send(DaemonUpdate::Banner("Uploaded to ChunkStore".into()));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Upload failed: {}", err.message)));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::DeleteChannel { channel_id, move_messages_to_general } => {
                                current_channel = "general".into();
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DeleteChannel(DeleteChannelRequest {
                                        channel_id: channel_id.clone(),
                                        move_messages_to_general,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::DeleteChannel(dc)) = r.payload {
                                        let note = if move_messages_to_general {
                                            format!("Deleted #{channel_id} ({} msgs moved -> #general)", dc.affected_messages)
                                        } else {
                                            format!("Deleted #{channel_id} ({} msgs purged)", dc.affected_messages)
                                        };
                                        let _ = upd_tx.send(DaemonUpdate::Banner(note));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, "general", "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::FetchFile { file_id, filename } => {
                                let dir = default_export_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                let export_path = dir.join(&filename).to_string_lossy().to_string();
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::FetchFile(FetchFileRequest {
                                        file_id,
                                        export_path: export_path.clone(),
                                        pin: true,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::FetchFile(ff)) = r.payload {
                                        let out = if ff.exported_path.is_empty() { export_path } else { ff.exported_path };
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Fetched {} chunks -> {out}", ff.chunks_fetched)));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Fetch failed: {}", err.message)));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::InitCluster => {
                                let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "gtk4-wayland".into());
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::InitCluster(InitClusterRequest {
                                        display_name: host,
                                        role: NodeRole::Full as i32,
                                        advertise_endpoints: vec![],
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::InitCluster(ic)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ic.invite_code));
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Cluster initialized: {}", ic.cluster_id_hex)));
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                            let _ = upd_tx.send(snap);
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                }
                            }
                            DaemonCmd::CreateInvite => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::CreateInvite(CreateInviteRequest {
                                        ttl_seconds: 0,
                                        override_endpoints: vec![],
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::CreateInvite(ci)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ci.invite_code));
                                        let _ = upd_tx.send(DaemonUpdate::Banner("Generated new wl1: invite".into()));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                }
                            }
                            DaemonCmd::JoinCluster { invite } => {
                                let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "gtk4-wayland".into());
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::JoinCluster(JoinClusterRequest {
                                        invite_code: invite,
                                        display_name: host,
                                        role: NodeRole::Full as i32,
                                        advertise_endpoints: vec![],
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::JoinCluster(jc)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Joined {}", jc.cluster_id_hex)));
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                            let _ = upd_tx.send(snap);
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                }
                            }
                            DaemonCmd::ReconnectPeers => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ReconnectPeers(ReconnectPeersRequest {})),
                                }).await && r.ok && let Some(response::Payload::ReconnectPeers(rp)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("Dialed {} peers", rp.triggered_peers)));
                                }
                            }
                            DaemonCmd::SelectBindAdapter(target) => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SelectBindAdapter(SelectBindAdapterRequest {
                                        adapter_id_or_ip: target,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::SelectBindAdapter(sb)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!(
                                            "Bound {} (MTU {})",
                                            sb.bound_listen_addr, sb.effective_mtu
                                        )));
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                                            let _ = upd_tx.send(snap);
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Bind failed: {}", err.message)));
                                    }
                                }
                            }
                            DaemonCmd::VoiceAction { action, room_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                                        action,
                                        room_id,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::VoiceAction(v)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::VoiceState { active: v.active, muted: v.muted });
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!(
                                            "Voice: {} | {}",
                                            if v.active { "ACTIVE" } else { "OFF" },
                                            if v.muted { "MUTED" } else { "LIVE" }
                                        )));
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Voice [{}]: {}", e.code, e.message)));
                                    }
                                }
                            }
                            DaemonCmd::ScreenShareAction { action, bitrate_mbps, fps } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ScreenShareAction(ScreenShareActionRequest {
                                        action: action.clone(),
                                        target_node_id: vec![],
                                        target_bitrate_mbps: bitrate_mbps,
                                        target_fps: fps,
                                        mtu_override: 0,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::ScreenShareAction(s)) = r.payload {
                                        let mut note = "";
                                        if action == "watch" && try_spawn_viewer(&socket_path) {
                                            note = " (Viewer launched)";
                                        }
                                        let _ = upd_tx.send(DaemonUpdate::ScreenState {
                                            sharing: s.sharing,
                                            watching: s.watching,
                                            codec: s.codec.clone(),
                                            mtu: s.negotiated_mtu,
                                            zero_copy: s.zero_copy_active,
                                        });
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!(
                                            "Screen: {}{} | {}Mbps@{}fps | MTU {}",
                                            if s.sharing { "SHARING" } else if s.watching { "WATCHING" } else { "IDLE" },
                                            note, bitrate_mbps, fps, s.negotiated_mtu
                                        )));
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("Screen [{}]: {}", e.code, e.message)));
                                    }
                                }
                            }
                        }
                    }
                    maybe_ev = async {
                        match &mut events_rx {
                            Some(rx) => rx.recv().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let Some(ev) = maybe_ev else {
                            let _ = upd_tx.send(DaemonUpdate::Disconnected("daemon closed IPC".into()));
                            break;
                        };
                        match ev.payload {
                            Some(ipc_event::Payload::PeerPresenceChanged(_))
                            | Some(ipc_event::Payload::PeerBookUpdated(_))
                            | Some(ipc_event::Payload::ClusterStateChanged(_))
                            | Some(ipc_event::Payload::AdaptersChanged(_)) => {
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap);
                                }
                            }
                            Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                if let Some(m) = c.message {
                                    let _ = upd_tx.send(DaemonUpdate::ChatReceived(m));
                                }
                            }
                            Some(ipc_event::Payload::ChunkTransferProgress(p)) => {
                                let fid = encode_hex(&p.file_id);
                                let short = &fid[..fid.len().min(8)];
                                let _ = upd_tx.send(DaemonUpdate::ChunkProgress(format!(
                                    "Transfer {short}: {}/{} chunks ({} KB/s, {} src)",
                                    p.completed_chunks, p.total_chunks, p.bytes_per_sec / 1024, p.active_sources
                                )));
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

    async fn fetch_snapshot(
        client: &IpcClient,
        channel_id: &str,
        search_query: &str,
        refresh_adapters: bool,
    ) -> Option<DaemonUpdate> {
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

        let channels = client
            .request(Request {
                payload: Some(request::Payload::ListChannels(ListChannelsRequest {})),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::ListChannels(lc)) => Some(lc.channels),
                _ => None,
            })
            .unwrap_or_default();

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
                    channel_id: channel_id.to_string(),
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

        let files = client
            .request(Request {
                payload: Some(request::Payload::ListFiles(ListFilesRequest {
                    channel_id: String::new(),
                })),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::ListFiles(lf)) => Some(lf.files),
                _ => None,
            })
            .unwrap_or_default();

        let adapters = client
            .request(Request {
                payload: Some(request::Payload::ListAdapters(ListAdaptersRequest {
                    refresh: refresh_adapters,
                })),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::ListAdapters(la)) => Some(la.adapters),
                _ => None,
            })
            .unwrap_or_default();

        Some(DaemonUpdate::Snapshot {
            node_summary,
            channels,
            peers,
            messages,
            files,
            adapters,
        })
    }

    fn encode_hex(bytes: &[u8]) -> String {
        const LUT: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            out.push(LUT[(b >> 4) as usize] as char);
            out.push(LUT[(b & 0x0f) as usize] as char);
        }
        out
    }

    fn format_bytes(b: u64) -> String {
        if b >= 1024 * 1024 {
            format!("{:.1} MiB", b as f64 / (1024.0 * 1024.0))
        } else if b >= 1024 {
            format!("{:.1} KiB", b as f64 / 1024.0)
        } else {
            format!("{b} B")
        }
    }

    fn default_export_dir() -> PathBuf {
        if let Ok(home) = std::env::var("HOME") {
            PathBuf::from(home).join("Downloads").join("WireLoom")
        } else {
            std::env::temp_dir().join("wireloom-exports")
        }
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

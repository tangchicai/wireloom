//! WireLoom GTK 4 + libadwaita Thin GUI Head — Strictly Linux Wayland Only.

#[cfg(not(target_os = "linux"))]
compile_error!("wireloom-ui-gtk4 targets Linux Wayland exclusively (no X11/Windows/macOS support).");

#[cfg(target_os = "linux")]
mod forza_view;

#[cfg(target_os = "linux")]
mod wayland_app {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    use clap::Parser;
    use gtk4::gdk;
    use gtk4::gio;
    use gtk4::glib;
    use gtk4::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;
    use tokio::sync::mpsc as tokio_mpsc;
    use wireloom_daemon::{IpcClient, default_socket_path};
    use wireloom_proto::ipc::v1::{
        self as ipc, CreateChannelRequest, CreateInviteRequest, DeleteChannelRequest,
        DeleteFileRequest, DeleteMessageRequest, EditMessageRequest, FetchFileRequest,
        GetStatusRequest, InitClusterRequest, JoinClusterRequest, ListAdaptersRequest,
        ListChannelsRequest, ListFilesRequest, ListMessagesRequest, ListPeersRequest, NodeRole,
        PutFileRequest, ReconnectPeersRequest, RemovePeerRequest, Request,
        ScreenShareActionRequest, SelectBindAdapterRequest, SendMessageRequest, VoiceActionRequest,
        event as ipc_event, request, response,
    };
    use wireloom_ui_common::{
        ChannelScrollState, LanguagePref, MdBlock, OsNotifier, Strings, UI_BUILD_VERSION,
        UI_GIT_SHA, UiState, format_date_pill, format_full_time, format_short_time,
        open_file_native, open_url_native, parse_markdown, save_clipboard_image_bytes,
        spawn_forza_hud_process, spans_to_pango,
    };
    use super::forza_view;

    type EditTarget = Rc<RefCell<Option<(Vec<u8>, String)>>>;
    type ReplyTarget = Rc<RefCell<Option<(Vec<u8>, String, String)>>>;

    const CUSTOM_CSS: &str = r#"
        .wl-date-pill {
            background-color: rgba(18, 26, 40, 0.92);
            color: #e2e8f0;
            border: 1px solid #334155;
            border-radius: 14px;
            padding: 4px 12px;
            font-size: 12px;
            font-weight: 600;
        }
        .wl-jump-fab {
            border-radius: 18px;
            padding: 6px 14px;
            font-weight: 700;
            background-color: #2563eb;
            color: #ffffff;
        }
        .wl-jump-fab-idle {
            border-radius: 18px;
            padding: 6px 12px;
            font-weight: 600;
            background-color: #334155;
            color: #f1f5f9;
        }
        .wl-code-box {
            background-color: #0b101b;
            border: 1px solid #2b3850;
            border-radius: 6px;
            padding: 6px;
        }
        .wl-code-view {
            background-color: #080c14;
            color: #dbeafe;
            font-family: monospace;
            font-size: 12px;
        }
        .wl-quote-box {
            border-left: 3px solid #38bdf8;
            background-color: rgba(30, 41, 59, 0.45);
            padding: 4px 8px;
            border-radius: 4px;
        }
        .wl-ts-btn {
            padding: 0 4px;
            min-height: 0;
            min-width: 0;
            font-size: 11px;
            color: #94a3b8;
        }
        .wl-msg-card {
            background-color: #121a29;
            border: 1px solid #1e2b3f;
            border-radius: 10px;
            padding: 8px 12px;
        }
        .wl-msg-card-self {
            background-color: #0f213a;
            border: 1px solid #1e3d66;
            border-radius: 10px;
            padding: 8px 12px;
        }
        .wl-avatar {
            background-color: #243247;
            color: #f0f9ff;
            border-radius: 11px;
            min-width: 22px;
            min-height: 22px;
            font-size: 11px;
            font-weight: 700;
        }
        .wl-avatar-self {
            background-color: #0369a1;
            color: #f0f9ff;
            border-radius: 11px;
            min-width: 22px;
            min-height: 22px;
            font-size: 11px;
            font-weight: 700;
        }
        .wl-msg-action {
            padding: 1px 6px;
            min-height: 0;
            min-width: 0;
            font-size: 11px;
            color: #8b9bb4;
        }
        .wl-composer-dock {
            background-color: #0d1320;
            border: 1px solid #23324a;
            border-radius: 10px;
            padding: 6px;
        }
        .wl-msg-highlight {
            background-color: #163459;
            border: 2px solid #38bdf8;
        }
        .wl-reply-jump:hover {
            background-color: rgba(56, 189, 248, 0.22);
        }
        .wl-fz-card {
            background-color: #101622;
            border: 1px solid #243347;
            border-radius: 8px;
            padding: 8px;
        }
        .wl-fz-mono {
            font-family: monospace;
            font-size: 11px;
        }
        .wl-fz-speed {
            font-size: 32px;
            font-weight: 800;
            color: #f2faff;
        }
        .wl-fz-gear {
            font-size: 28px;
            font-weight: 800;
            background-color: #182336;
            border: 1px solid #2c405c;
            border-radius: 8px;
            padding: 4px 10px;
        }
        .wl-fz-cyan { color: #00d9f5; }
        .wl-fz-amber { color: #ffb824; }
        .wl-fz-blue { color: #389eff; }
        .wl-fz-red { color: #ff4c5c; }
        .wl-fz-green { color: #23e685; }
        .wl-fz-dim { color: #8fa8c7; }
        .wl-fz-tire {
            border-radius: 6px;
            padding: 4px 6px;
            border: 1px solid #2c405c;
        }
        .wl-fz-tire-cold { background-color: rgba(72, 143, 245, 0.22); border-color: #488ff5; }
        .wl-fz-tire-opt  { background-color: rgba(46, 204, 158, 0.22); border-color: #2ecc9e; }
        .wl-fz-tire-warm { background-color: rgba(242, 173, 46, 0.22); border-color: #f2ad2e; }
        .wl-fz-tire-hot  { background-color: rgba(242, 71, 82, 0.24);  border-color: #f24752; }
        .wl-fz-rpm trough, .wl-fz-pedal trough, .wl-fz-mini-bar trough {
            min-height: 7px;
            background-color: #1b2333;
            border-radius: 4px;
        }
        .wl-fz-rpm progress { background-color: #00d9f5; border-radius: 4px; }
        .wl-fz-pedal-t progress { background-color: #23e685; border-radius: 4px; }
        .wl-fz-pedal-b progress { background-color: #ff4c5c; border-radius: 4px; }
        .wl-fz-pedal-c progress { background-color: #ffb824; border-radius: 4px; }
        .wl-fz-pedal-h progress { background-color: #00d9f5; border-radius: 4px; }
        .wl-fz-mini-bar trough { min-height: 4px; }
        .wl-fz-mini-bar progress { background-color: #38bdf8; border-radius: 2px; }
        .wl-composer {
            background-color: #0b1019;
            color: #f1f5f9;
            padding: 6px;
            border-radius: 6px;
        }
    "#;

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
            reply_to_event_id: Vec<u8>,
            local_image_path: String,
        },
        LoadOlderMessages {
            channel_id: String,
            before_hlc_physical_ms: u64,
            before_hlc_logical: u32,
            before_event_id: Vec<u8>,
        },
        SetDisplayName {
            display_name: String,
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
        DeleteFile {
            file_id: Vec<u8>,
        },
        RemovePeer {
            node_id: Vec<u8>,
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
            #[allow(dead_code)]
            room_id: String,
            flag: bool,
            volume: f32,
            vad_threshold_db: f32,
            quality_preset: String,
            target_node_id: Vec<u8>,
        },
        ForzaAction {
            action: String,
            demo_hz: u32,
            game_profile: String,
            use_imperial: Option<bool>,
            recording: Option<bool>,
            channel_id: String,
        },
        DiagnoseRoutes,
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
            local_display_name: String,
            channels: Vec<ipc::ChannelInfo>,
            peers: Vec<ipc::PeerInfo>,
            messages: Vec<ipc::ChatMessage>,
            has_more_messages: bool,
            files: Vec<ipc::FileManifestInfo>,
            adapters: Vec<ipc::NetworkAdapterInfo>,
        },
        OlderMessages {
            channel_id: String,
            messages: Vec<ipc::ChatMessage>,
            has_more: bool,
        },
        ChatReceived(ipc::ChatMessage),
        ChunkProgress(String),
        VoiceState {
            active: bool,
            muted: bool,
            deafened: bool,
            ptt_mode: bool,
            master_volume: f32,
            vad_threshold_db: f32,
            quality_preset: String,
        },
        ForzaState {
            active: bool,
            udp_listening: bool,
            demo_active: bool,
            demo_dual: bool,
            demo_hz: u32,
            use_imperial: bool,
            recording: bool,
            game_profile: String,
            shm_path: String,
            udp_ports: Vec<u32>,
            #[allow(dead_code)]
            udp_packets_total: u64,
        },
        RouteDiag {
            summary: String,
            sing_box_json: String,
            has_hijack: bool,
        },
        ScreenState {
            sharing: bool,
            watching: bool,
            codec: String,
            mtu: u32,
            zero_copy: bool,
        },
        Telemetry {
            text: Option<String>,
            voice_active: bool,
            screen_sharing: bool,
            screen_watching: bool,
        },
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

        let css = gtk4::CssProvider::new();
        css.load_from_string(CUSTOM_CSS);
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let ui_state = Rc::new(RefCell::new(UiState::load()));
        let strings = || -> &'static Strings { Strings::for_pref(ui_state.borrow().language) };
        let s0 = strings();

        // Zero-idle CPU: event-driven async channel consumed directly by GLib's MainContext!
        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel::<DaemonCmd>();
        let (upd_tx, mut upd_rx) = tokio_mpsc::unbounded_channel::<DaemonUpdate>();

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
        let msg_timestamps: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let chat_at_bottom = Rc::new(Cell::new(true));
        let chat_fraction = Rc::new(Cell::new(1.0f32));
        let chat_needs_initial_scroll = Rc::new(Cell::new(true));
        let unread_below = Rc::new(Cell::new(0u32));
        let voice_active_cell = Rc::new(Cell::new(false));
        let voice_muted_cell = Rc::new(Cell::new(false));
        let screen_sharing_cell = Rc::new(Cell::new(false));
        let os_notifier = OsNotifier::new("org.wireloom.ui.gtk4");
        let msg_rows: Rc<RefCell<HashMap<Vec<u8>, gtk4::Box>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let pending_jump_event_id: Rc<RefCell<Option<Vec<u8>>>> = Rc::new(RefCell::new(None));
        let highlighted_row: Rc<RefCell<Option<gtk4::Box>>> = Rc::new(RefCell::new(None));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("WireLoom — GTK 4 + libadwaita (Wayland)")
            .default_width(1160)
            .default_height(720)
            .build();

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let header = adw::HeaderBar::new();
        let forza_mode_btn = gtk4::Button::with_label(&format!("🏎 {}", s0.nav_forza));
        let toggle_right_btn = gtk4::ToggleButton::with_label("◧");
        toggle_right_btn.set_active(true);
        let reconnect_btn = gtk4::Button::with_label(s0.reconnect);
        let refresh_btn = gtk4::Button::with_label(s0.refresh);
        header.pack_end(&toggle_right_btn);
        header.pack_end(&refresh_btn);
        header.pack_end(&reconnect_btn);
        header.pack_end(&forza_mode_btn);
        root_box.append(&header);

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        content_box.set_margin_top(6);
        content_box.set_margin_bottom(8);
        content_box.set_margin_start(8);
        content_box.set_margin_end(8);
        content_box.set_vexpand(true);

        // Top status strip
        let conn_label = gtk4::Label::new(Some(s0.connecting_daemon));
        conn_label.set_halign(gtk4::Align::Start);
        conn_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let node_label = gtk4::Label::new(Some(s0.not_connected));
        node_label.set_halign(gtk4::Align::Start);
        node_label.set_hexpand(true);
        node_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        top_row.append(&conn_label);
        top_row.append(&node_label);
        content_box.append(&top_row);
        content_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        // Main 3-column layout (compact min widths so 1080x720 Surface Go displays cleanly without clipping)
        let main_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        main_row.set_vexpand(true);

        // LEFT: Channels + Peers + Cluster Invites
        let left_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        left_box.set_width_request(210);

        let ch_header = gtk4::Label::new(Some(s0.channels));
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
            .placeholder_text(s0.new_channel_placeholder)
            .hexpand(true)
            .build();
        let new_ch_btn = gtk4::Button::with_label("+");
        new_ch_row.append(&new_ch_entry);
        new_ch_row.append(&new_ch_btn);
        left_box.append(&new_ch_row);

        left_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let peer_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let peer_lbl = gtk4::Label::new(Some(s0.peers_header));
        peer_lbl.set_halign(gtk4::Align::Start);
        peer_lbl.set_hexpand(true);
        let dial_btn = gtk4::Button::with_label(s0.dial);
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
        let init_btn = gtk4::Button::with_label(s0.init_cluster);
        init_btn.set_hexpand(true);
        let new_inv_btn = gtk4::Button::with_label(s0.new_invite);
        new_inv_btn.set_hexpand(true);
        cluster_btns.append(&init_btn);
        cluster_btns.append(&new_inv_btn);
        left_box.append(&cluster_btns);

        let invite_out = gtk4::Entry::builder()
            .placeholder_text(s0.invite_output_placeholder)
            .editable(false)
            .build();
        left_box.append(&invite_out);

        let join_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let join_entry = gtk4::Entry::builder()
            .placeholder_text(s0.invite_paste_placeholder)
            .hexpand(true)
            .build();
        let join_btn = gtk4::Button::with_label(s0.join);
        join_row.append(&join_entry);
        join_row.append(&join_btn);
        left_box.append(&join_row);

        // CENTER: OpLog Chat + FTS5 Search + Sticky Date + Selectable Markdown + Jump FAB + Multiline TextView
        let center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        center_box.set_hexpand(true);

        let search_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let chat_title = gtk4::Label::new(Some(&format!("#general — {}", s0.chat_header_suffix)));
        chat_title.set_halign(gtk4::Align::Start);
        chat_title.set_hexpand(true);
        chat_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let del_ch_btn = gtk4::Button::with_label(s0.delete_channel_btn);
        del_ch_btn.set_visible(false);
        let search_entry = gtk4::Entry::builder()
            .placeholder_text(s0.search_placeholder)
            .width_chars(14)
            .build();
        let search_btn = gtk4::Button::with_label(s0.search);
        search_row.append(&chat_title);
        search_row.append(&del_ch_btn);
        search_row.append(&search_entry);
        search_row.append(&search_btn);
        center_box.append(&search_row);

        let del_ch_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let del_ch_lbl = gtk4::Label::new(None);
        del_ch_lbl.set_halign(gtk4::Align::Start);
        del_ch_lbl.set_hexpand(true);
        let del_ch_keep_btn = gtk4::Button::with_label(s0.keep_messages_general);
        let del_ch_purge_btn = gtk4::Button::with_label(s0.delete_messages);
        let del_ch_cancel_btn = gtk4::Button::with_label(s0.cancel);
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

        // Overlay for top-center sticky date pill and bottom-right Telegram-style jump FAB
        let chat_overlay = gtk4::Overlay::new();
        chat_overlay.set_vexpand(true);
        chat_overlay.set_child(Some(&msg_scroll));

        let sticky_date_lbl = gtk4::Label::new(None);
        sticky_date_lbl.add_css_class("wl-date-pill");
        sticky_date_lbl.set_halign(gtk4::Align::Center);
        sticky_date_lbl.set_valign(gtk4::Align::Start);
        sticky_date_lbl.set_margin_top(8);
        sticky_date_lbl.set_visible(false);
        chat_overlay.add_overlay(&sticky_date_lbl);

        let jump_fab = gtk4::Button::with_label("↓");
        jump_fab.add_css_class("wl-jump-fab-idle");
        jump_fab.set_halign(gtk4::Align::End);
        jump_fab.set_valign(gtk4::Align::End);
        jump_fab.set_margin_end(16);
        jump_fab.set_margin_bottom(14);
        jump_fab.set_visible(false);
        chat_overlay.add_overlay(&jump_fab);

        center_box.append(&chat_overlay);

        let edit_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let edit_label = gtk4::Label::new(None);
        edit_label.set_halign(gtk4::Align::Start);
        edit_label.set_hexpand(true);
        let cancel_edit_btn = gtk4::Button::with_label(s0.cancel_edit);
        edit_bar.append(&edit_label);
        edit_bar.append(&cancel_edit_btn);
        edit_bar.set_visible(false);
        center_box.append(&edit_bar);

        let reply_target: ReplyTarget = Rc::new(RefCell::new(None));
        let reply_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let reply_label = gtk4::Label::new(None);
        reply_label.set_halign(gtk4::Align::Start);
        reply_label.set_hexpand(true);
        reply_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let cancel_reply_btn = gtk4::Button::with_label(s0.cancel_reply);
        reply_bar.append(&reply_label);
        reply_bar.append(&cancel_reply_btn);
        reply_bar.set_visible(false);
        center_box.append(&reply_bar);

        let pending_image_path: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let img_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let img_label = gtk4::Label::new(None);
        img_label.set_halign(gtk4::Align::Start);
        img_label.set_hexpand(true);
        let cancel_img_btn = gtk4::Button::with_label("✕");
        img_bar.append(&img_label);
        img_bar.append(&cancel_img_btn);
        img_bar.set_visible(false);
        center_box.append(&img_bar);

        // Multiline GTK4 TextView Composer (native right-click menu + Ctrl+Z undo + Shift+Enter newline + Enter send!)
        let composer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        composer_row.add_css_class("wl-composer-dock");
        let composer_view = gtk4::TextView::new();
        composer_view.buffer().set_enable_undo(true);
        composer_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        composer_view.set_accepts_tab(false);
        composer_view.add_css_class("wl-composer");
        composer_view.set_tooltip_text(Some(s0.composer_placeholder));
        let composer_scroll = gtk4::ScrolledWindow::builder()
            .hexpand(true)
            .min_content_height(50)
            .max_content_height(130)
            .child(&composer_view)
            .build();
        let img_pick_btn = gtk4::Button::from_icon_name("insert-image-symbolic");
        img_pick_btn.set_tooltip_text(Some(s0.paste_image_hint));
        img_pick_btn.add_css_class("flat");
        img_pick_btn.set_valign(gtk4::Align::End);
        let send_btn = gtk4::Button::with_label(s0.send);
        send_btn.add_css_class("suggested-action");
        send_btn.set_valign(gtk4::Align::End);
        composer_row.append(&img_pick_btn);
        composer_row.append(&composer_scroll);
        composer_row.append(&send_btn);
        center_box.append(&composer_row);

        // RIGHT: 4-Tab Utility Stack (Files / Media / Network / Settings)
        let right_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        right_box.set_width_request(275);

        let right_stack = gtk4::Stack::new();
        right_stack.set_vexpand(true);
        let switcher = gtk4::StackSwitcher::new();
        switcher.set_stack(Some(&right_stack));
        right_box.append(&switcher);
        right_box.append(&right_stack);

        // Tab 1: Files
        let files_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let share_hdr = gtk4::Label::new(Some(s0.share_center_header));
        share_hdr.set_halign(gtk4::Align::Start);
        let share_res = gtk4::Label::new(Some(&format!(
            "• {} — {}\n• {} — {}\n• {} — {}",
            s0.share_clipboard_reserved, s0.reserved_phase2,
            s0.share_video_lib_reserved, s0.reserved_phase2,
            s0.share_xiangqi_reserved, s0.reserved_phase2,
        )));
        share_res.set_halign(gtk4::Align::Start);
        share_res.set_wrap(true);
        files_tab.append(&share_hdr);
        files_tab.append(&share_res);
        files_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let files_title = gtk4::Label::new(Some(s0.files_header));
        files_title.set_halign(gtk4::Align::Start);
        files_tab.append(&files_title);

        let upload_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let upload_entry = gtk4::Entry::builder()
            .placeholder_text(s0.upload_placeholder)
            .hexpand(true)
            .build();
        let upload_btn = gtk4::Button::with_label(s0.upload);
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
        let files_page = right_stack.add_titled(&files_tab, Some("files"), s0.tab_files);

        // Tab 2: Media (wrapped in ScrolledWindow so full voice + per-peer mix + screen share never clips)
        let media_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let voice_title = gtk4::Label::new(Some(s0.voice_header));
        voice_title.set_halign(gtk4::Align::Start);
        let voice_state_lbl = gtk4::Label::new(Some(&format!(
            "{}: {} | {}: {}",
            s0.voice_state_prefix, s0.voice_off, s0.mic_prefix, s0.mic_live
        )));
        voice_state_lbl.set_halign(gtk4::Align::Start);
        let media_voice_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let panel_voice_btn = gtk4::Button::with_label(s0.join_voice);
        panel_voice_btn.set_hexpand(true);
        let panel_mute_btn = gtk4::Button::with_label(s0.mute);
        panel_mute_btn.set_hexpand(true);
        let panel_deafen_btn = gtk4::Button::with_label(s0.deafen);
        panel_deafen_btn.set_hexpand(true);
        media_voice_row.append(&panel_voice_btn);
        media_voice_row.append(&panel_mute_btn);
        media_voice_row.append(&panel_deafen_btn);

        let voice_deafened_cell = Rc::new(Cell::new(false));
        let voice_ptt_mode_cell = Rc::new(Cell::new(false));
        let voice_ptt_pressed_cell = Rc::new(Cell::new(false));
        let voice_vol_cell = Rc::new(Cell::new(1.0_f32));
        let voice_vad_cell = Rc::new(Cell::new(-45.0_f32));
        let voice_quality_cell: Rc<RefCell<String>> = Rc::new(RefCell::new("voip_32k".into()));
        let peer_mix_cache: Rc<RefCell<HashMap<Vec<u8>, (f32, bool)>>> = Rc::new(RefCell::new(HashMap::new()));

        let vol_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let vol_lbl = gtk4::Label::new(Some(&format!("{}: 100%", s0.master_volume)));
        vol_lbl.set_halign(gtk4::Align::Start);
        vol_lbl.set_hexpand(true);
        let vol_down_btn = gtk4::Button::with_label("-");
        let vol_up_btn = gtk4::Button::with_label("+");
        let ptt_mode_btn = gtk4::Button::with_label(s0.ptt_mode);
        vol_row.append(&vol_lbl);
        vol_row.append(&vol_down_btn);
        vol_row.append(&vol_up_btn);
        vol_row.append(&ptt_mode_btn);

        let vad_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let vad_lbl = gtk4::Label::new(Some(&format!("{}: -45 dB", s0.vad_threshold)));
        vad_lbl.set_halign(gtk4::Align::Start);
        vad_lbl.set_hexpand(true);
        let vad_down_btn = gtk4::Button::with_label("-");
        let vad_up_btn = gtk4::Button::with_label("+");
        let ptt_hold_btn = gtk4::Button::with_label(s0.ptt_hold);
        vad_row.append(&vad_lbl);
        vad_row.append(&vad_down_btn);
        vad_row.append(&vad_up_btn);
        vad_row.append(&ptt_hold_btn);

        let vq_row1 = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        let vq_row2 = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        let vq_32 = gtk4::Button::with_label("[32k]");
        let vq_64 = gtk4::Button::with_label("64k");
        let vq_128 = gtk4::Button::with_label("128k");
        let vq_256 = gtk4::Button::with_label("256k");
        let vq_510 = gtk4::Button::with_label("510k");
        let vq_p16 = gtk4::Button::with_label("PCM16");
        let vq_p24 = gtk4::Button::with_label("PCM24");
        for b in [&vq_32, &vq_64, &vq_128, &vq_256] { vq_row1.append(b); }
        for b in [&vq_510, &vq_p16, &vq_p24] { vq_row2.append(b); }

        let peer_mix_title = gtk4::Label::new(Some(s0.peer_mix_header));
        peer_mix_title.set_halign(gtk4::Align::Start);
        let peer_mix_list = gtk4::ListBox::new();
        peer_mix_list.set_selection_mode(gtk4::SelectionMode::None);

        media_tab.append(&voice_title);
        media_tab.append(&voice_state_lbl);
        media_tab.append(&media_voice_row);
        media_tab.append(&vol_row);
        media_tab.append(&vad_row);
        media_tab.append(&vq_row1);
        media_tab.append(&vq_row2);
        media_tab.append(&peer_mix_title);
        media_tab.append(&peer_mix_list);
        media_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let screen_title = gtk4::Label::new(Some(s0.screen_header));
        screen_title.set_halign(gtk4::Align::Start);
        let screen_state_lbl = gtk4::Label::new(Some(s0.screen_idle));
        screen_state_lbl.set_halign(gtk4::Align::Start);
        let br_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let br_lbl = gtk4::Label::new(Some(s0.bitrate_label));
        br_row.append(&br_lbl);
        let br_10 = gtk4::Button::with_label("10M");
        let br_25 = gtk4::Button::with_label("25M");
        let br_50 = gtk4::Button::with_label("[50M]");
        let br_80 = gtk4::Button::with_label("80M");
        for b in [&br_10, &br_25, &br_50, &br_80] {
            br_row.append(b);
        }
        let fps_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let fps_lbl = gtk4::Label::new(Some(s0.fps_label));
        fps_row.append(&fps_lbl);
        let fps_60 = gtk4::Button::with_label("[60fps]");
        let fps_120 = gtk4::Button::with_label("120fps");
        fps_row.append(&fps_60);
        fps_row.append(&fps_120);

        let panel_share_btn = gtk4::Button::with_label(s0.start_screen_share);
        let panel_watch_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let panel_watch_btn = gtk4::Button::with_label(s0.watch_viewer);
        panel_watch_btn.set_hexpand(true);
        let panel_pli_btn = gtk4::Button::with_label(s0.request_pli);
        panel_pli_btn.set_hexpand(true);
        panel_watch_row.append(&panel_watch_btn);
        panel_watch_row.append(&panel_pli_btn);

        media_tab.append(&screen_title);
        media_tab.append(&screen_state_lbl);
        media_tab.append(&br_row);
        media_tab.append(&fps_row);
        media_tab.append(&panel_share_btn);
        media_tab.append(&panel_watch_row);
        let media_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&media_tab)
            .build();
        let media_page = right_stack.add_titled(&media_scroll, Some("media"), s0.tab_media);

        // Tab 3: Network
        let net_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let net_title = gtk4::Label::new(Some(s0.network_header));
        net_title.set_halign(gtk4::Align::Start);
        let net_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let ref_ad_btn = gtk4::Button::with_label(s0.refresh);
        ref_ad_btn.set_hexpand(true);
        let auto_bind_btn = gtk4::Button::with_label(s0.auto_bind);
        auto_bind_btn.set_hexpand(true);
        let net_dial_btn = gtk4::Button::with_label(s0.dial);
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
        let net_page = right_stack.add_titled(&net_tab, Some("network"), s0.tab_network);

        // Tab 4: Settings (Display Name + Language Switcher + Route Diagnostics)
        let settings_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let settings_title = gtk4::Label::new(Some(s0.settings_header));
        settings_title.set_halign(gtk4::Align::Start);
        let name_lbl = gtk4::Label::new(Some(s0.display_name_label));
        name_lbl.set_halign(gtk4::Align::Start);
        let name_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let name_entry = gtk4::Entry::builder()
            .placeholder_text(s0.display_name_placeholder)
            .hexpand(true)
            .build();
        let name_save_btn = gtk4::Button::with_label(s0.save_display_name);
        name_row.append(&name_entry);
        name_row.append(&name_save_btn);
        let lang_lbl = gtk4::Label::new(Some(s0.language_label));
        lang_lbl.set_halign(gtk4::Align::Start);
        let lang_auto_btn = gtk4::Button::with_label(s0.lang_auto);
        let lang_en_btn = gtk4::Button::with_label(s0.lang_en_us);
        let lang_zh_btn = gtk4::Button::with_label(s0.lang_zh_hans);
        let notif_note_lbl = gtk4::Label::new(Some(s0.settings_notifications_note));
        notif_note_lbl.set_halign(gtk4::Align::Start);
        notif_note_lbl.set_wrap(true);
        let shortcuts_note_lbl = gtk4::Label::new(Some(s0.settings_shortcuts_note));
        shortcuts_note_lbl.set_halign(gtk4::Align::Start);
        shortcuts_note_lbl.set_wrap(true);
        settings_tab.append(&settings_title);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&name_lbl);
        settings_tab.append(&name_row);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&lang_lbl);
        settings_tab.append(&lang_auto_btn);
        settings_tab.append(&lang_en_btn);
        settings_tab.append(&lang_zh_btn);
        let ver_header_lbl = gtk4::Label::new(Some(s0.version_header));
        ver_header_lbl.set_halign(gtk4::Align::Start);
        let gui_ver_lbl = gtk4::Label::new(Some(&format!(
            "{}: GTK4 Wayland · v{} ({})",
            s0.gui_version_label, UI_BUILD_VERSION, UI_GIT_SHA
        )));
        gui_ver_lbl.set_halign(gtk4::Align::Start);
        gui_ver_lbl.set_selectable(true);
        let core_ver_lbl = gtk4::Label::new(Some(&format!(
            "{}: {}",
            s0.core_version_label, s0.not_connected
        )));
        core_ver_lbl.set_halign(gtk4::Align::Start);
        core_ver_lbl.set_selectable(true);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&ver_header_lbl);
        settings_tab.append(&gui_ver_lbl);
        settings_tab.append(&core_ver_lbl);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let route_diag_title = gtk4::Label::new(Some(s0.route_diag_header));
        route_diag_title.set_halign(gtk4::Align::Start);
        let route_diag_btn = gtk4::Button::with_label(s0.diagnose_routes);
        let route_diag_lbl = gtk4::Label::new(None);
        route_diag_lbl.set_halign(gtk4::Align::Start);
        route_diag_lbl.set_wrap(true);
        let route_diag_copy_btn = gtk4::Button::with_label(s0.copy_snippet);
        route_diag_copy_btn.set_visible(false);
        let route_diag_json = Rc::new(RefCell::new(String::new()));
        settings_tab.append(&route_diag_title);
        settings_tab.append(&route_diag_btn);
        settings_tab.append(&route_diag_lbl);
        settings_tab.append(&route_diag_copy_btn);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&notif_note_lbl);
        settings_tab.append(&shortcuts_note_lbl);
        let settings_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&settings_tab)
            .build();
        let settings_page =
            right_stack.add_titled(&settings_scroll, Some("settings"), s0.tab_settings);

        {
            let tx = cmd_tx.clone();
            route_diag_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::DiagnoseRoutes);
            });
        }
        {
            let json = route_diag_json.clone();
            let win = window.clone();
            route_diag_copy_btn.connect_clicked(move |_| {
                let txt = json.borrow().clone();
                if !txt.is_empty() {
                    win.clipboard().set_text(&txt);
                }
            });
        }

        // Forza dynamic-VSync monitoring panel (Cairo DrawingArea + GdkFrameClock tick callback)
        let forza_state = Rc::new(RefCell::new(forza_view::ForzaGtkState::default()));
        let forza_mode = Rc::new(Cell::new(false));
        let forza_panel = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        forza_panel.set_hexpand(true);
        forza_panel.set_vexpand(true);
        forza_panel.set_visible(false);

        let forza_topbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let forza_car_lbl = gtk4::Label::new(Some("—"));
        forza_car_lbl.set_hexpand(true);
        forza_car_lbl.set_halign(gtk4::Align::Start);
        let forza_pk_btn = gtk4::Button::with_label(s0.forza_dual_pk_view);
        let forza_badge_lbl = gtk4::Label::new(Some(&format!("○ {}", s0.forza_idle)));
        forza_badge_lbl.set_width_chars(30);
        forza_badge_lbl.set_xalign(1.0);
        let forza_report_btn = gtk4::Button::with_label(&format!("📸 {}", s0.forza_send_report));
        let forza_hud_btn = gtk4::Button::with_label(s0.forza_hud);
        let forza_mirror_btn = gtk4::Button::with_label(&format!("⇄ {}", s0.forza_mirror_chat));
        let forza_ctrl_btn = gtk4::Button::with_label(&format!("⚙ {}", s0.forza_controls));
        forza_topbar.append(&forza_car_lbl);
        forza_topbar.append(&forza_pk_btn);
        forza_topbar.append(&forza_badge_lbl);
        forza_topbar.append(&forza_report_btn);
        forza_topbar.append(&forza_hud_btn);
        forza_topbar.append(&forza_mirror_btn);
        forza_topbar.append(&forza_ctrl_btn);
        forza_panel.append(&forza_topbar);

        let forza_ctrl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        forza_ctrl_row.set_visible(false);
        let fz_udp_btn = gtk4::Button::with_label(s0.forza_udp_start);
        let fz_demo_btn = gtk4::Button::with_label(s0.forza_demo_single);
        let fz_dual_btn = gtk4::Button::with_label(s0.forza_demo_dual);
        let fz_120_btn = gtk4::Button::with_label("120Hz");
        let fz_144_btn = gtk4::Button::with_label("144Hz");
        let fz_240_btn = gtk4::Button::with_label("240Hz");
        let fz_unit_btn = gtk4::Button::with_label(s0.forza_units_metric);
        let fz_reset_btn = gtk4::Button::with_label(s0.forza_reset_stats);
        forza_ctrl_row.append(&fz_udp_btn);
        forza_ctrl_row.append(&fz_demo_btn);
        forza_ctrl_row.append(&fz_dual_btn);
        forza_ctrl_row.append(&fz_120_btn);
        forza_ctrl_row.append(&fz_144_btn);
        forza_ctrl_row.append(&fz_240_btn);
        forza_ctrl_row.append(&fz_unit_btn);
        let forza_profile_cell: Rc<RefCell<String>> = Rc::new(RefCell::new("auto".into()));
        let fz_prof_btn = gtk4::Button::with_label("AUTO");
        let fz_rec_btn = gtk4::Button::with_label(s0.forza_csv_record);
        forza_ctrl_row.append(&fz_prof_btn);
        forza_ctrl_row.append(&fz_rec_btn);
        forza_ctrl_row.append(&fz_reset_btn);
        forza_panel.append(&forza_ctrl_row);

        let forza_dash = forza_view::ForzaGtkDashboard::new(forza_state.clone(), s0);
        forza_panel.append(&forza_dash.root);

        main_row.append(&forza_panel);
        main_row.append(&left_box);
        let sep_left = gtk4::Separator::new(gtk4::Orientation::Vertical);
        main_row.append(&sep_left);
        main_row.append(&center_box);
        let sep_right = gtk4::Separator::new(gtk4::Orientation::Vertical);
        main_row.append(&sep_right);
        main_row.append(&right_box);
        content_box.append(&main_row);

        {
            let rb = right_box.clone();
            let sr = sep_right.clone();
            let fm = forza_mode.clone();
            toggle_right_btn.connect_toggled(move |btn| {
                if !fm.get() {
                    let show = btn.is_active();
                    rb.set_visible(show);
                    sr.set_visible(show);
                }
            });
        }

        // Forza control signal wiring
        {
            let fm = forza_mode.clone();
            let fp = forza_panel.clone();
            let lb = left_box.clone();
            let sl = sep_left.clone();
            let rb = right_box.clone();
            let sr = sep_right.clone();
            let trb = toggle_right_btn.clone();
            let btn = forza_mode_btn.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let fs = forza_state.clone();
            let fd = forza_dash.clone();
            let fb = forza_badge_lbl.clone();
            let fc = forza_car_lbl.clone();
            let main_r = main_row.clone();
            let cb = center_box.clone();
            forza_mode_btn.connect_clicked(move |_| {
                let on = !fm.get();
                fm.set(on);
                fp.set_visible(on);
                lb.set_visible(!on);
                sl.set_visible(!on);
                let show_right = !on && trb.is_active();
                rb.set_visible(show_right);
                sr.set_visible(show_right);
                let s = Strings::for_pref(ui_st.borrow().language);
                btn.set_label(&if on { format!("● {}", s.nav_forza) } else { format!("🏎 {}", s.nav_forza) });
                if on {
                    if ui_st.borrow().forza_chat_mirrored {
                        main_r.reorder_child_after(&fp, Some(&cb));
                    } else {
                        main_r.reorder_child_after(&cb, Some(&fp));
                    }
                    let _ = tx.send(DaemonCmd::ForzaAction {
                        action: "get_state".into(),
                        demo_hz: fs.borrow().demo_hz,
                        game_profile: String::new(),
                        use_imperial: None,
                        recording: None,
                        channel_id: ch.borrow().clone(),
                    });
                    fd.refresh(&fs.borrow(), s);
                    if fs.borrow().streaming {
                        let u2 = ui_st.clone();
                        fd.ensure_tick_running(&fs, &fb, &fc, move || Strings::for_pref(u2.borrow().language));
                    }
                }
            });
        }
        {
            let cr = forza_ctrl_row.clone();
            forza_ctrl_btn.connect_clicked(move |_| cr.set_visible(!cr.is_visible()));
        }
        {
            let fs = forza_state.clone();
            let fd = forza_dash.clone();
            let pk = forza_pk_btn.clone();
            let ui_st = ui_state.clone();
            forza_pk_btn.connect_clicked(move |_| {
                let mut g = fs.borrow_mut();
                g.dual_pk_mode = !g.dual_pk_mode;
                let s = Strings::for_pref(ui_st.borrow().language);
                pk.set_label(if g.dual_pk_mode { s.forza_single_view } else { s.forza_dual_pk_view });
                fd.refresh(&g, s);
            });
        }
        {
            let ui_st = ui_state.clone();
            let main_r = main_row.clone();
            let fp = forza_panel.clone();
            let cb = center_box.clone();
            forza_mirror_btn.connect_clicked(move |_| {
                let mut st = ui_st.borrow_mut();
                st.forza_chat_mirrored = !st.forza_chat_mirrored;
                let mirrored = st.forza_chat_mirrored;
                st.save();
                drop(st);
                if mirrored {
                    main_r.reorder_child_after(&fp, Some(&cb));
                } else {
                    main_r.reorder_child_after(&cb, Some(&fp));
                }
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let fs = forza_state.clone();
            forza_report_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ForzaAction {
                    action: "send_report".into(),
                    demo_hz: fs.borrow().demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    channel_id: ch.borrow().clone(),
                });
            });
        }
        {
            let fs = forza_state.clone();
            forza_hud_btn.connect_clicked(move |_| {
                spawn_forza_hud_process(fs.borrow().shm_path.as_deref());
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_udp_btn.connect_clicked(move |_| {
                let action = if fs.borrow().udp_listening { "stop_udp" } else { "start_udp" };
                let _ = tx.send(DaemonCmd::ForzaAction { action: action.into(), demo_hz: fs.borrow().demo_hz, game_profile: String::new(), use_imperial: None, recording: None, channel_id: ch.borrow().clone() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_demo_btn.connect_clicked(move |_| {
                let g = fs.borrow();
                let action = if g.demo_active && !g.demo_dual { "stop_demo" } else { "start_demo" };
                let _ = tx.send(DaemonCmd::ForzaAction { action: action.into(), demo_hz: g.demo_hz, game_profile: String::new(), use_imperial: None, recording: None, channel_id: ch.borrow().clone() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_dual_btn.connect_clicked(move |_| {
                let g = fs.borrow();
                let action = if g.demo_active && g.demo_dual { "stop_demo" } else { "start_demo_dual" };
                let _ = tx.send(DaemonCmd::ForzaAction { action: action.into(), demo_hz: g.demo_hz, game_profile: String::new(), use_imperial: None, recording: None, channel_id: ch.borrow().clone() });
            });
        }
        for (btn, hz) in [(&fz_120_btn, 120u32), (&fz_144_btn, 144), (&fz_240_btn, 240)] {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ForzaAction { action: "start_demo".into(), demo_hz: hz, game_profile: String::new(), use_imperial: None, recording: None, channel_id: ch.borrow().clone() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_unit_btn.connect_clicked(move |_| {
                let next = !fs.borrow().use_imperial;
                let _ = tx.send(DaemonCmd::ForzaAction { action: "set_options".into(), demo_hz: fs.borrow().demo_hz, game_profile: String::new(), use_imperial: Some(next), recording: None, channel_id: ch.borrow().clone() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            let prof = forza_profile_cell.clone();
            let btn = fz_prof_btn.clone();
            fz_prof_btn.connect_clicked(move |_| {
                let order = ["auto", "fh6", "fh5", "fh4", "fm"];
                let cur = prof.borrow().clone();
                let idx = order.iter().position(|&p| p.eq_ignore_ascii_case(&cur)).unwrap_or(0);
                let next = order[(idx + 1) % order.len()].to_string();
                *prof.borrow_mut() = next.clone();
                btn.set_label(&next.to_ascii_uppercase());
                let _ = tx.send(DaemonCmd::ForzaAction { action: "set_options".into(), demo_hz: fs.borrow().demo_hz, game_profile: next, use_imperial: None, recording: None, channel_id: ch.borrow().clone() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_rec_btn.connect_clicked(move |_| {
                let next = !fs.borrow().recording;
                let _ = tx.send(DaemonCmd::ForzaAction { action: "set_options".into(), demo_hz: fs.borrow().demo_hz, game_profile: String::new(), use_imperial: None, recording: Some(next), channel_id: ch.borrow().clone() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_reset_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::ForzaAction { action: "reset_stats".into(), demo_hz: fs.borrow().demo_hz, game_profile: String::new(), use_imperial: None, recording: None, channel_id: ch.borrow().clone() });
            });
        }

        // Bottom Stateful Bar
        content_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let bottom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let voice_join_btn = gtk4::Button::with_label(s0.join_voice);
        let voice_mute_btn = gtk4::Button::with_label(s0.mute);
        let screen_share_btn = gtk4::Button::with_label(s0.start_share_short);
        let watch_btn = gtk4::Button::with_label(s0.watch_viewer);
        let telemetry_lbl = gtk4::Label::new(Some(s0.telemetry_idle));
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

        // Helper: update jump FAB label & style
        let update_jump_fab = {
            let fab = jump_fab.clone();
            let at_bot = chat_at_bottom.clone();
            let unread = unread_below.clone();
            Rc::new(move || {
                if at_bot.get() {
                    fab.set_visible(false);
                } else {
                    let n = unread.get();
                    fab.set_visible(true);
                    if n > 0 {
                        fab.set_label(&format!("↓ {n}"));
                        fab.remove_css_class("wl-jump-fab-idle");
                        fab.add_css_class("wl-jump-fab");
                    } else {
                        fab.set_label("↓");
                        fab.remove_css_class("wl-jump-fab");
                        fab.add_css_class("wl-jump-fab-idle");
                    }
                }
            })
        };

        // Helper: update top-center sticky date pill based on vadjustment position
        let last_vadj_page = Rc::new(Cell::new(0.0f64));
        let last_vadj_upper = Rc::new(Cell::new(0.0f64));
        let re_pinning_bottom = Rc::new(Cell::new(false));

        let update_sticky_date = {
            let adj = msg_scroll.vadjustment();
            let ts_vec = msg_timestamps.clone();
            let lbl = sticky_date_lbl.clone();
            let at_bot = chat_at_bottom.clone();
            let frac = chat_fraction.clone();
            let unread = unread_below.clone();
            let ui_st = ui_state.clone();
            let upd_fab = update_jump_fab.clone();
            let win_ref = window.clone();
            let notif = os_notifier.clone();
            let ch_ref = active_channel.clone();
            let repin = re_pinning_bottom.clone();
            let lp = last_vadj_page.clone();
            let lu = last_vadj_upper.clone();
            Rc::new(move || {
                if repin.get() {
                    return;
                }
                let upper = adj.upper();
                let page = adj.page_size();
                let val = adj.value();
                // If viewport height / content upper changed while we were pinned to bottom (e.g. window maximize),
                // re-pin to bottom instead of letting maximize scroll the chat upward!
                let geom_changed = (page - lp.get()).abs() > 1.5 || (upper - lu.get()).abs() > 1.5;
                lp.set(page);
                lu.set(upper);
                let max_scroll = (upper - page).max(0.0);
                if geom_changed && at_bot.get() && (val - max_scroll).abs() > 1.5 {
                    repin.set(true);
                    adj.set_value(max_scroll);
                    repin.set(false);
                    unread.set(0);
                    lbl.set_visible(false);
                    upd_fab();
                    return;
                }
                let is_bot = max_scroll <= 2.0 || val >= max_scroll - 16.0;
                let became_bot = is_bot && !at_bot.get();
                at_bot.set(is_bot);
                let f = if max_scroll <= 2.0 {
                    1.0
                } else {
                    (val / max_scroll).clamp(0.0, 1.0) as f32
                };
                frac.set(f);
                if is_bot {
                    unread.set(0);
                    lbl.set_visible(false);
                    if became_bot && win_ref.is_active() {
                        notif.dismiss_channel(&ch_ref.borrow());
                    }
                } else {
                    let list = ts_vec.borrow();
                    if list.is_empty() {
                        lbl.set_visible(false);
                    } else {
                        let max_idx = list.len() - 1;
                        let idx = ((f * max_idx as f32).floor() as usize).min(max_idx);
                        let loc = ui_st.borrow().language.resolve();
                        let text = format_date_pill(list[idx], loc);
                        lbl.set_text(&text);
                        lbl.set_visible(!text.is_empty());
                    }
                }
                upd_fab();
            })
        };

        {
            let f = update_sticky_date.clone();
            msg_scroll.vadjustment().connect_value_changed(move |_| f());
        }
        {
            let adj_c = msg_scroll.vadjustment();
            let at_bot = chat_at_bottom.clone();
            let repin = re_pinning_bottom.clone();
            let lp = last_vadj_page.clone();
            let lu = last_vadj_upper.clone();
            let pin_if_bottom = move |adj: &gtk4::Adjustment| {
                lp.set(adj.page_size());
                lu.set(adj.upper());
                if at_bot.get() {
                    let max_v = (adj.upper() - adj.page_size()).max(0.0);
                    if (adj.value() - max_v).abs() > 1.5 {
                        repin.set(true);
                        adj.set_value(max_v);
                        repin.set(false);
                    }
                    let adj2 = adj.clone();
                    let at_bot2 = at_bot.clone();
                    let repin2 = repin.clone();
                    glib::idle_add_local_once(move || {
                        if at_bot2.get() {
                            let mv = (adj2.upper() - adj2.page_size()).max(0.0);
                            repin2.set(true);
                            adj2.set_value(mv);
                            repin2.set(false);
                        }
                    });
                }
            };
            let pin_a = pin_if_bottom.clone();
            adj_c.connect_changed(move |adj| pin_a(adj));
            adj_c.connect_notify_local(Some("page-size"), move |adj, _| pin_if_bottom(adj));
        }

        // Dismiss OS notifications when user focuses the window while viewing the channel at bottom
        {
            let notif = os_notifier.clone();
            let ch_ref = active_channel.clone();
            let at_bot = chat_at_bottom.clone();
            window.connect_is_active_notify(move |win| {
                if win.is_active() && at_bot.get() {
                    notif.dismiss_channel(&ch_ref.borrow());
                }
            });
        }

        // Jump-to-bottom FAB click
        {
            let adj = msg_scroll.vadjustment();
            let at_bot = chat_at_bottom.clone();
            let unread = unread_below.clone();
            let upd = update_sticky_date.clone();
            let notif = os_notifier.clone();
            let ch_ref = active_channel.clone();
            jump_fab.connect_clicked(move |_| {
                at_bot.set(true);
                unread.set(0);
                let max_val = (adj.upper() - adj.page_size()).max(0.0);
                adj.set_value(max_val);
                notif.dismiss_channel(&ch_ref.borrow());
                upd();
            });
        }

        // Helper: scroll to and briefly highlight a message row by event_id (for clicking reply quotes)
        let scroll_to_event_id: Rc<dyn Fn(&[u8]) -> bool> = {
            let rows_map = msg_rows.clone();
            let ml = msg_list.clone();
            let ms = msg_scroll.clone();
            let at_bot = chat_at_bottom.clone();
            let hl_slot = highlighted_row.clone();
            Rc::new(move |target_eid: &[u8]| {
                let target_box = rows_map.borrow().get(target_eid).cloned();
                let Some(row_box) = target_box else {
                    return false;
                };
                if let Some(prev) = hl_slot.borrow_mut().take() {
                    prev.remove_css_class("wl-msg-highlight");
                }
                row_box.add_css_class("wl-msg-highlight");
                *hl_slot.borrow_mut() = Some(row_box.clone());
                at_bot.set(false);
                if let Some(bounds) = row_box.compute_bounds(&ml) {
                    let adj = ms.vadjustment();
                    let target_y = (bounds.y() as f64 - adj.page_size() * 0.35)
                        .clamp(0.0, (adj.upper() - adj.page_size()).max(0.0));
                    adj.set_value(target_y);
                }
                let rb_clear = row_box.clone();
                let hl_clear = hl_slot.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    rb_clear.remove_css_class("wl-msg-highlight");
                    let mut slot = hl_clear.borrow_mut();
                    if slot.as_ref().is_some_and(|b| b == &rb_clear) {
                        *slot = None;
                    }
                });
                true
            })
        };

        // Helper: save current channel scroll state (ONLY called on channel switch or window close)
        let save_scroll_now = {
            let ui_st = ui_state.clone();
            let ch = active_channel.clone();
            let at_bot = chat_at_bottom.clone();
            let frac = chat_fraction.clone();
            Rc::new(move || {
                let mut st = ui_st.borrow_mut();
                if st.set_scroll(
                    &ch.borrow(),
                    ChannelScrollState {
                        at_bottom: at_bot.get(),
                        fraction: frac.get(),
                        anchor_event_id: String::new(),
                    },
                ) {
                    st.save();
                }
            })
        };

        {
            let save_fn = save_scroll_now.clone();
            window.connect_close_request(move |_| {
                save_fn();
                glib::Propagation::Proceed
            });
        }

        // Live language switcher updater
        let apply_language_labels = {
            let ui_st = ui_state.clone();
            let ch = active_channel.clone();
            let edit_tgt = editing_target.clone();
            let v_act = voice_active_cell.clone();
            let v_mut = voice_muted_cell.clone();
            let s_shr = screen_sharing_cell.clone();
            let reconnect_btn = reconnect_btn.clone();
            let refresh_btn = refresh_btn.clone();
            let ch_header = ch_header.clone();
            let new_ch_entry = new_ch_entry.clone();
            let peer_lbl = peer_lbl.clone();
            let dial_btn = dial_btn.clone();
            let init_btn = init_btn.clone();
            let new_inv_btn = new_inv_btn.clone();
            let invite_out = invite_out.clone();
            let join_entry = join_entry.clone();
            let join_btn = join_btn.clone();
            let chat_title = chat_title.clone();
            let del_ch_btn = del_ch_btn.clone();
            let search_entry = search_entry.clone();
            let search_btn = search_btn.clone();
            let del_ch_keep_btn = del_ch_keep_btn.clone();
            let del_ch_purge_btn = del_ch_purge_btn.clone();
            let del_ch_cancel_btn = del_ch_cancel_btn.clone();
            let cancel_edit_btn = cancel_edit_btn.clone();
            let composer_view = composer_view.clone();
            let send_btn = send_btn.clone();
            let files_title = files_title.clone();
            let upload_entry = upload_entry.clone();
            let upload_btn = upload_btn.clone();
            let voice_title = voice_title.clone();
            let voice_state_lbl = voice_state_lbl.clone();
            let panel_voice_btn = panel_voice_btn.clone();
            let panel_mute_btn = panel_mute_btn.clone();
            let screen_title = screen_title.clone();
            let br_lbl = br_lbl.clone();
            let fps_lbl = fps_lbl.clone();
            let panel_share_btn = panel_share_btn.clone();
            let panel_watch_btn = panel_watch_btn.clone();
            let panel_pli_btn = panel_pli_btn.clone();
            let net_title = net_title.clone();
            let ref_ad_btn = ref_ad_btn.clone();
            let auto_bind_btn = auto_bind_btn.clone();
            let net_dial_btn = net_dial_btn.clone();
            let settings_title = settings_title.clone();
            let lang_lbl = lang_lbl.clone();
            let lang_auto_btn = lang_auto_btn.clone();
            let lang_en_btn = lang_en_btn.clone();
            let lang_zh_btn = lang_zh_btn.clone();
            let notif_note_lbl = notif_note_lbl.clone();
            let shortcuts_note_lbl = shortcuts_note_lbl.clone();
            let voice_join_btn = voice_join_btn.clone();
            let voice_mute_btn = voice_mute_btn.clone();
            let screen_share_btn = screen_share_btn.clone();
            let watch_btn = watch_btn.clone();
            let files_page = files_page.clone();
            let media_page = media_page.clone();
            let net_page = net_page.clone();
            let settings_page = settings_page.clone();
            let upd_sticky = update_sticky_date.clone();

            Rc::new(move || {
                let pref = ui_st.borrow().language;
                let s = Strings::for_pref(pref);
                reconnect_btn.set_label(s.reconnect);
                refresh_btn.set_label(s.refresh);
                ch_header.set_text(s.channels);
                new_ch_entry.set_placeholder_text(Some(s.new_channel_placeholder));
                peer_lbl.set_text(s.peers_header);
                dial_btn.set_label(s.dial);
                init_btn.set_label(s.init_cluster);
                new_inv_btn.set_label(s.new_invite);
                invite_out.set_placeholder_text(Some(s.invite_output_placeholder));
                join_entry.set_placeholder_text(Some(s.invite_paste_placeholder));
                join_btn.set_label(s.join);
                chat_title.set_text(&format!("#{} — {}", ch.borrow(), s.chat_header_suffix));
                del_ch_btn.set_label(s.delete_channel_btn);
                search_entry.set_placeholder_text(Some(s.search_placeholder));
                search_btn.set_label(s.search);
                del_ch_keep_btn.set_label(s.keep_messages_general);
                del_ch_purge_btn.set_label(s.delete_messages);
                del_ch_cancel_btn.set_label(s.cancel);
                cancel_edit_btn.set_label(s.cancel_edit);
                composer_view.set_tooltip_text(Some(s.composer_placeholder));
                send_btn.set_label(if edit_tgt.borrow().is_some() {
                    s.save
                } else {
                    s.send
                });
                files_title.set_text(s.files_header);
                upload_entry.set_placeholder_text(Some(s.upload_placeholder));
                upload_btn.set_label(s.upload);
                voice_title.set_text(s.voice_header);
                voice_state_lbl.set_text(&format!(
                    "{}: {} | {}: {}",
                    s.voice_state_prefix,
                    if v_act.get() { s.voice_in_room } else { s.voice_off },
                    s.mic_prefix,
                    if v_mut.get() { s.mic_muted } else { s.mic_live }
                ));
                let vj = if v_act.get() {
                    format!("● {}", s.leave_voice)
                } else {
                    s.join_voice.to_string()
                };
                let vm = if v_mut.get() {
                    format!("🔇 {}", s.unmute)
                } else {
                    s.mute.to_string()
                };
                voice_join_btn.set_label(&vj);
                panel_voice_btn.set_label(if v_act.get() { s.leave_voice } else { s.join_voice });
                voice_mute_btn.set_label(&vm);
                panel_mute_btn.set_label(if v_mut.get() { s.unmute } else { s.mute });
                screen_title.set_text(s.screen_header);
                br_lbl.set_text(s.bitrate_label);
                fps_lbl.set_text(s.fps_label);
                panel_share_btn.set_label(if s_shr.get() {
                    s.stop_screen_share
                } else {
                    s.start_screen_share
                });
                screen_share_btn.set_label(&if s_shr.get() {
                    format!("■ {}", s.stop_share_short)
                } else {
                    s.start_share_short.to_string()
                });
                panel_watch_btn.set_label(s.watch_viewer);
                watch_btn.set_label(s.watch_viewer);
                panel_pli_btn.set_label(s.request_pli);
                net_title.set_text(s.network_header);
                ref_ad_btn.set_label(s.refresh);
                auto_bind_btn.set_label(s.auto_bind);
                net_dial_btn.set_label(s.dial);
                settings_title.set_text(s.settings_header);
                lang_lbl.set_text(s.language_label);
                lang_auto_btn.set_label(&if pref == LanguagePref::Auto {
                    format!("● {}", s.lang_auto)
                } else {
                    s.lang_auto.to_string()
                });
                lang_en_btn.set_label(&if pref == LanguagePref::EnUs {
                    format!("● {}", s.lang_en_us)
                } else {
                    s.lang_en_us.to_string()
                });
                lang_zh_btn.set_label(&if pref == LanguagePref::ZhHans {
                    format!("● {}", s.lang_zh_hans)
                } else {
                    s.lang_zh_hans.to_string()
                });
                notif_note_lbl.set_text(s.settings_notifications_note);
                shortcuts_note_lbl.set_text(s.settings_shortcuts_note);
                files_page.set_title(s.tab_files);
                media_page.set_title(s.tab_media);
                net_page.set_title(s.tab_network);
                settings_page.set_title(s.tab_settings);
                upd_sticky();
            })
        };
        apply_language_labels();

        for (btn, pref) in [
            (&lang_auto_btn, LanguagePref::Auto),
            (&lang_en_btn, LanguagePref::EnUs),
            (&lang_zh_btn, LanguagePref::ZhHans),
        ] {
            let ui_st = ui_state.clone();
            let apply_fn = apply_language_labels.clone();
            let banner = banner_lbl.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            btn.connect_clicked(move |_| {
                {
                    let mut st = ui_st.borrow_mut();
                    st.language = pref;
                    st.save();
                }
                apply_fn();
                banner.set_text(Strings::for_pref(pref).settings_saved);
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: false,
                });
            });
        }

        // Composer submit (Enter sends; Shift+Enter inserts newline)
        let submit_composer = {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let edit_tgt = editing_target.clone();
            let reply_tgt = reply_target.clone();
            let pend_img = pending_image_path.clone();
            let eb = edit_bar.clone();
            let rb = reply_bar.clone();
            let ib = img_bar.clone();
            let sb = send_btn.clone();
            let cv = composer_view.clone();
            let ui_st = ui_state.clone();
            let notif = os_notifier.clone();
            Rc::new(move || {
                let buf = cv.buffer();
                let (start, end) = buf.bounds();
                let txt = buf.text(&start, &end, false).trim().to_string();
                let img = pend_img.borrow_mut().take().unwrap_or_default();
                ib.set_visible(false);
                if txt.is_empty() && img.is_empty() {
                    return;
                }
                let s = Strings::for_pref(ui_st.borrow().language);
                if let Some((eid, _)) = edit_tgt.borrow_mut().take() {
                    eb.set_visible(false);
                    sb.set_label(s.send);
                    let _ = tx.send(DaemonCmd::EditMessage {
                        event_id: eid,
                        new_body: txt,
                    });
                } else {
                    let reply_id = reply_tgt
                        .borrow_mut()
                        .take()
                        .map(|(eid, _, _)| eid)
                        .unwrap_or_default();
                    rb.set_visible(false);
                    let active_ch = ch.borrow().clone();
                    notif.dismiss_channel(&active_ch);
                    let _ = tx.send(DaemonCmd::SendMessage {
                        channel_id: active_ch,
                        body: txt,
                        reply_to_event_id: reply_id,
                        local_image_path: img,
                    });
                }
                buf.set_text("");
            })
        };
        {
            let reply_tgt = reply_target.clone();
            let rb = reply_bar.clone();
            cancel_reply_btn.connect_clicked(move |_| {
                *reply_tgt.borrow_mut() = None;
                rb.set_visible(false);
            });
        }
        {
            let pend_img = pending_image_path.clone();
            let ib = img_bar.clone();
            cancel_img_btn.connect_clicked(move |_| {
                *pend_img.borrow_mut() = None;
                ib.set_visible(false);
            });
        }
        {
            let win = window.clone();
            let pend_img = pending_image_path.clone();
            let ib = img_bar.clone();
            let il = img_label.clone();
            let ui_st = ui_state.clone();
            img_pick_btn.connect_clicked(move |_| {
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("Images"));
                for mime in ["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"] {
                    filter.add_mime_type(mime);
                }
                let filters = gio::ListStore::new::<gtk4::FileFilter>();
                filters.append(&filter);
                let dialog = gtk4::FileDialog::builder()
                    .title("Select Image")
                    .filters(&filters)
                    .build();
                let p_ref = pend_img.clone();
                let ib_ref = ib.clone();
                let il_ref = il.clone();
                let ui_ref = ui_st.clone();
                dialog.open(Some(&win), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res
                        && let Some(path) = file.path()
                    {
                        let fname = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image")
                            .to_string();
                        let s = Strings::for_pref(ui_ref.borrow().language);
                        il_ref.set_text(&format!("🖼 {}: {fname}", s.image_attached_prefix));
                        ib_ref.set_visible(true);
                        *p_ref.borrow_mut() = Some(path.to_string_lossy().into_owned());
                    }
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let ne = name_entry.clone();
            let save_name_fn = Rc::new(move || {
                let name = ne.text().trim().to_string();
                if !name.is_empty() {
                    let _ = tx.send(DaemonCmd::SetDisplayName { display_name: name });
                }
            });
            let f1 = save_name_fn.clone();
            name_save_btn.connect_clicked(move |_| f1());
            name_entry.connect_activate(move |_| save_name_fn());
        }
        {
            let s1 = submit_composer.clone();
            send_btn.connect_clicked(move |_| s1());
        }
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            let s2 = submit_composer.clone();
            let pend_img = pending_image_path.clone();
            let ib = img_bar.clone();
            let il = img_label.clone();
            let ui_st = ui_state.clone();
            let cv_for_paste = composer_view.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                    && !mods.contains(gdk::ModifierType::SHIFT_MASK)
                    && !mods.contains(gdk::ModifierType::CONTROL_MASK)
                {
                    s2();
                    return glib::Propagation::Stop;
                }
                if mods.contains(gdk::ModifierType::CONTROL_MASK)
                    && matches!(key, gdk::Key::v | gdk::Key::V)
                {
                    let clipboard = cv_for_paste.clipboard();
                    let fmts = clipboard.formats();
                    if fmts.contain_mime_type("image/png")
                        || fmts.contain_mime_type("image/jpeg")
                        || fmts.contain_mime_type("image/webp")
                        || fmts.contain_mime_type("image/bmp")
                    {
                        let p_ref = pend_img.clone();
                        let ib_ref = ib.clone();
                        let il_ref = il.clone();
                        let ui_ref = ui_st.clone();
                        clipboard.read_texture_async(gio::Cancellable::NONE, move |res| {
                            if let Ok(Some(tex)) = res {
                                let bytes = tex.save_to_png_bytes();
                                if let Some(path) = save_clipboard_image_bytes(bytes.as_ref(), "png") {
                                    let s = Strings::for_pref(ui_ref.borrow().language);
                                    il_ref.set_text(&format!("🖼 {}: clipboard.png", s.image_attached_prefix));
                                    ib_ref.set_visible(true);
                                    *p_ref.borrow_mut() = Some(path);
                                }
                            }
                        });
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            });
            composer_view.add_controller(key_ctrl);
        }

        // Remaining button signals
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
            let ui_st = ui_state.clone();
            let save_fn = save_scroll_now.clone();
            let needs_scroll = chat_needs_initial_scroll.clone();
            let create_fn = Rc::new(move || {
                let raw = entry.text().trim().trim_start_matches('#').to_string();
                if !raw.is_empty() {
                    save_fn();
                    let id = raw.to_ascii_lowercase().replace(' ', "-");
                    *ch.borrow_mut() = id.clone();
                    needs_scroll.set(true);
                    let s = Strings::for_pref(ui_st.borrow().language);
                    title.set_text(&format!("#{id} — {}", s.chat_header_suffix));
                    entry.set_text("");
                    let _ = tx.send(DaemonCmd::CreateChannel { channel_id: id });
                }
            });
            let c1 = create_fn.clone();
            new_ch_btn.connect_clicked(move |_| c1());
            new_ch_entry.connect_activate(move |_| create_fn());
        }
        {
            let edit_tgt = editing_target.clone();
            let eb = edit_bar.clone();
            let sb = send_btn.clone();
            let cv = composer_view.clone();
            let ui_st = ui_state.clone();
            cancel_edit_btn.connect_clicked(move |_| {
                *edit_tgt.borrow_mut() = None;
                eb.set_visible(false);
                sb.set_label(Strings::for_pref(ui_st.borrow().language).send);
                cv.buffer().set_text("");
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

        for btn in [&voice_join_btn, &panel_voice_btn] {
            let tx = cmd_tx.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_join".into(),
                    room_id: "general".into(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        for btn in [&voice_mute_btn, &panel_mute_btn] {
            let tx = cmd_tx.clone();
            btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_mute".into(),
                    room_id: "general".into(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            panel_deafen_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_deafen".into(),
                    room_id: "general".into(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        for (btn, delta) in [(&vol_down_btn, -0.1_f32), (&vol_up_btn, 0.1_f32)] {
            let tx = cmd_tx.clone();
            let vc = voice_vol_cell.clone();
            let vl = vol_lbl.clone();
            let u = ui_state.clone();
            btn.connect_clicked(move |_| {
                let next = ((vc.get() + delta).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                vc.set(next);
                let s = Strings::for_pref(u.borrow().language);
                vl.set_text(&format!("{}: {:.0}%", s.master_volume, next * 100.0));
                let _ = tx.send(DaemonCmd::VoiceAction { action: "set_master_volume".into(), room_id: "general".into(), flag: false, volume: next, vad_threshold_db: -45.0, quality_preset: String::new(), target_node_id: Vec::new() });
            });
        }
        for (btn, delta) in [(&vad_down_btn, -5.0_f32), (&vad_up_btn, 5.0_f32)] {
            let tx = cmd_tx.clone();
            let vc = voice_vad_cell.clone();
            let vl = vad_lbl.clone();
            let u = ui_state.clone();
            btn.connect_clicked(move |_| {
                let next = (vc.get() + delta).clamp(-80.0, -10.0);
                vc.set(next);
                let s = Strings::for_pref(u.borrow().language);
                vl.set_text(&format!("{}: {:.0} dB", s.vad_threshold, next));
                let _ = tx.send(DaemonCmd::VoiceAction { action: "set_vad_threshold".into(), room_id: "general".into(), flag: false, volume: 1.0, vad_threshold_db: next, quality_preset: String::new(), target_node_id: Vec::new() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let pc = voice_ptt_mode_cell.clone();
            let pb = ptt_mode_btn.clone();
            let u = ui_state.clone();
            ptt_mode_btn.connect_clicked(move |_| {
                let next = !pc.get();
                pc.set(next);
                let s = Strings::for_pref(u.borrow().language);
                pb.set_label(&if next { format!("● {}", s.ptt_mode) } else { s.ptt_mode.to_string() });
                let _ = tx.send(DaemonCmd::VoiceAction { action: "set_ptt_mode".into(), room_id: "general".into(), flag: next, volume: 1.0, vad_threshold_db: -45.0, quality_preset: String::new(), target_node_id: Vec::new() });
            });
        }
        {
            let tx = cmd_tx.clone();
            let pc = voice_ptt_pressed_cell.clone();
            let pb = ptt_hold_btn.clone();
            let u = ui_state.clone();
            ptt_hold_btn.connect_clicked(move |_| {
                let next = !pc.get();
                pc.set(next);
                let s = Strings::for_pref(u.borrow().language);
                pb.set_label(&if next { format!("● {}", s.ptt_hold) } else { s.ptt_hold.to_string() });
                let _ = tx.send(DaemonCmd::VoiceAction { action: "set_ptt_pressed".into(), room_id: "general".into(), flag: next, volume: 1.0, vad_threshold_db: -45.0, quality_preset: String::new(), target_node_id: Vec::new() });
            });
        }
        let vq_btns: Vec<(gtk4::Button, &'static str, &'static str)> = vec![
            (vq_32.clone(), "voip_32k", "32k"),
            (vq_64.clone(), "voip_64k", "64k"),
            (vq_128.clone(), "music_128k", "128k"),
            (vq_256.clone(), "music_256k", "256k"),
            (vq_510.clone(), "studio_510k", "510k"),
            (vq_p16.clone(), "pcm_16", "PCM16"),
            (vq_p24.clone(), "pcm_24", "PCM24"),
        ];
        for (btn, code, _lbl) in &vq_btns {
            let tx = cmd_tx.clone();
            let qc = voice_quality_cell.clone();
            let all = vq_btns.clone();
            let preset = (*code).to_string();
            btn.connect_clicked(move |_| {
                *qc.borrow_mut() = preset.clone();
                for (b, c, l) in &all {
                    b.set_label(&if *c == preset { format!("[{l}]") } else { (*l).to_string() });
                }
                let _ = tx.send(DaemonCmd::VoiceAction { action: "set_quality".into(), room_id: "general".into(), flag: false, volume: 1.0, vad_threshold_db: -45.0, quality_preset: preset.clone(), target_node_id: Vec::new() });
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
        {
            let ch = active_channel.clone();
            let bar = del_ch_bar.clone();
            let lbl = del_ch_lbl.clone();
            let ui_st = ui_state.clone();
            del_ch_btn.connect_clicked(move |_| {
                let c = ch.borrow().clone();
                if c != "general" {
                    let s = Strings::for_pref(ui_st.borrow().language);
                    lbl.set_text(&format!("{} #{c}?", s.delete_channel_prompt_prefix));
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
        for (btn, keep) in [(&del_ch_keep_btn, true), (&del_ch_purge_btn, false)] {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let bar = del_ch_bar.clone();
            let dbtn = del_ch_btn.clone();
            let ct = chat_title.clone();
            let ui_st = ui_state.clone();
            let needs_scroll = chat_needs_initial_scroll.clone();
            btn.connect_clicked(move |_| {
                let c = ch.borrow().clone();
                bar.set_visible(false);
                if c != "general" {
                    *ch.borrow_mut() = "general".into();
                    needs_scroll.set(true);
                    let s = Strings::for_pref(ui_st.borrow().language);
                    ct.set_text(&format!("#general — {}", s.chat_header_suffix));
                    dbtn.set_visible(false);
                    let _ = tx.send(DaemonCmd::DeleteChannel {
                        channel_id: c,
                        move_messages_to_general: keep,
                    });
                }
            });
        }

        // ZERO-IDLE EVENT-DRIVEN DAEMON RECEIVER ON GLIB MAIN CONTEXT (0 wakeups/sec when idle!)
        let _app_clone = app.clone();
        let win_for_ui = window.clone();
        let loaded_messages: Rc<RefCell<Vec<ipc::ChatMessage>>> = Rc::new(RefCell::new(Vec::new()));
        let has_older_messages = Rc::new(Cell::new(false));
        let jump_to_reply: Rc<dyn Fn(Vec<u8>)> = {
            let scroll_fn = scroll_to_event_id.clone();
            let pending_j = pending_jump_event_id.clone();
            let has_older = has_older_messages.clone();
            let loaded = loaded_messages.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            Rc::new(move |target_eid: Vec<u8>| {
                if target_eid.is_empty() {
                    return;
                }
                if scroll_fn(&target_eid) {
                    *pending_j.borrow_mut() = None;
                    return;
                }
                if has_older.get()
                    && let Some(oldest) = loaded.borrow().first().cloned()
                {
                    *pending_j.borrow_mut() = Some(target_eid);
                    let _ = tx.send(DaemonCmd::LoadOlderMessages {
                        channel_id: ch.borrow().clone(),
                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                        before_hlc_logical: oldest.hlc_logical,
                        before_event_id: oldest.event_id,
                    });
                }
            })
        };
        let local_display_name_seen: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        let cmd_for_ui = cmd_tx.clone();
        let ch_for_ui = active_channel.clone();
        let search_for_ui = search_entry.clone();
        let edit_tgt_ui = editing_target.clone();
        let edit_bar_ui = edit_bar.clone();
        let edit_lbl_ui = edit_label.clone();
        let reply_tgt_ui = reply_target.clone();
        let reply_bar_ui = reply_bar.clone();
        let reply_lbl_ui = reply_label.clone();
        let send_btn_ui = send_btn.clone();
        let comp_ui = composer_view.clone();
        let chat_title_ui = chat_title.clone();
        let del_ch_btn_ui = del_ch_btn.clone();
        let del_ch_bar_ui = del_ch_bar.clone();
        let banner_ui = banner_lbl.clone();
        let name_entry_ui = name_entry.clone();

        glib::MainContext::default().spawn_local(async move {
            while let Some(upd) = upd_rx.recv().await {
                let s = Strings::for_pref(ui_state.borrow().language);
                match upd {
                    DaemonUpdate::Connected(ver) => {
                        conn_label.set_text(&format!("{} (v{ver})", s.connected));
                        core_ver_lbl.set_text(&format!("{}: wireloomd v{ver}", s.core_version_label));
                    }
                    DaemonUpdate::Disconnected(reason) => {
                        conn_label.set_text(&format!("{}: {reason}", s.offline));
                        core_ver_lbl.set_text(&format!("{}: {}", s.core_version_label, s.not_connected));
                    }
                    DaemonUpdate::Snapshot {
                        node_summary,
                        local_display_name,
                        channels,
                        peers,
                        messages,
                        has_more_messages,
                        files,
                        adapters,
                    } => {
                        node_label.set_text(&node_summary);
                        if !local_display_name.is_empty()
                            && *local_display_name_seen.borrow() != local_display_name
                        {
                            *local_display_name_seen.borrow_mut() = local_display_name.clone();
                            if name_entry_ui.text().trim().is_empty() {
                                name_entry_ui.set_text(&local_display_name);
                            }
                        }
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
                            let ui_st = ui_state.clone();
                            let save_fn = save_scroll_now.clone();
                            let needs_scroll = chat_needs_initial_scroll.clone();
                            let unread_c = unread_below.clone();
                            let notif_c = os_notifier.clone();
                            b.connect_clicked(move |_| {
                                save_fn();
                                *ch_ref.borrow_mut() = cid.clone();
                                needs_scroll.set(true);
                                unread_c.set(0);
                                notif_c.dismiss_channel(&cid);
                                let s = Strings::for_pref(ui_st.borrow().language);
                                ct.set_text(&format!("#{cid} — {}", s.chat_header_suffix));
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
                        clear_listbox(&peer_mix_list);
                        let mut remote_mix_count = 0usize;
                        for p in peers {
                            let dot = if p.state == ipc::PeerConnectionState::Online as i32 {
                                "●"
                            } else {
                                "○"
                            };
                            let role = if p.role == NodeRole::Light as i32 {
                                s.role_light
                            } else {
                                s.role_full
                            };
                            let self_tag = if p.is_self {
                                format!(" {}", s.self_suffix)
                            } else {
                                String::new()
                            };
                            let txt = format!(
                                "{dot} {}{self_tag} [{role}]\n  {}ms | MTU {} | {}",
                                p.display_name,
                                p.rtt_ms,
                                p.effective_mtu,
                                p.endpoints.join(", ")
                            );
                            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                            let lbl = gtk4::Label::new(Some(&txt));
                            lbl.set_halign(gtk4::Align::Start);
                            lbl.set_hexpand(true);
                            lbl.set_wrap(true);
                            row.append(&lbl);
                            if !p.is_self {
                                remote_mix_count += 1;
                                let rm_btn = gtk4::Button::with_label("✕");
                                rm_btn.set_tooltip_text(Some(s.remove_peer));
                                rm_btn.add_css_class("flat");
                                rm_btn.set_valign(gtk4::Align::Start);
                                let nid = p.node_id.clone();
                                let tx = cmd_for_ui.clone();
                                rm_btn.connect_clicked(move |_| {
                                    let _ = tx.send(DaemonCmd::RemovePeer {
                                        node_id: nid.clone(),
                                    });
                                });
                                row.append(&rm_btn);

                                // Per-Peer Voice Mix row
                                let (pvol, pmut) = peer_mix_cache.borrow().get(&p.node_id).copied().unwrap_or((1.0, false));
                                let mrow = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
                                let mlbl = gtk4::Label::new(Some(&p.display_name));
                                mlbl.set_halign(gtk4::Align::Start);
                                mlbl.set_hexpand(true);
                                let mvlbl = gtk4::Label::new(Some(&format!("{:.0}%", pvol * 100.0)));
                                let md_btn = gtk4::Button::with_label("-");
                                let mu_btn = gtk4::Button::with_label("+");
                                let mm_btn = gtk4::Button::with_label(if pmut { "🔇" } else { "🔊" });
                                for (b, dlt) in [(&md_btn, -0.1_f32), (&mu_btn, 0.1_f32)] {
                                    let nid_c = p.node_id.clone();
                                    let cache_c = peer_mix_cache.clone();
                                    let tx_c = cmd_for_ui.clone();
                                    let vl_c = mvlbl.clone();
                                    b.connect_clicked(move |_| {
                                        let cur = cache_c.borrow().get(&nid_c).copied().unwrap_or((1.0, false));
                                        let nv = ((cur.0 + dlt).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                        cache_c.borrow_mut().insert(nid_c.clone(), (nv, cur.1));
                                        vl_c.set_text(&format!("{:.0}%", nv * 100.0));
                                        let _ = tx_c.send(DaemonCmd::VoiceAction { action: "set_peer_mix".into(), room_id: "general".into(), flag: cur.1, volume: nv, vad_threshold_db: -45.0, quality_preset: String::new(), target_node_id: nid_c.clone() });
                                    });
                                }
                                {
                                    let nid_c = p.node_id.clone();
                                    let cache_c = peer_mix_cache.clone();
                                    let tx_c = cmd_for_ui.clone();
                                    let mb_c = mm_btn.clone();
                                    mm_btn.connect_clicked(move |_| {
                                        let cur = cache_c.borrow().get(&nid_c).copied().unwrap_or((1.0, false));
                                        let nm = !cur.1;
                                        cache_c.borrow_mut().insert(nid_c.clone(), (cur.0, nm));
                                        mb_c.set_label(if nm { "🔇" } else { "🔊" });
                                        let _ = tx_c.send(DaemonCmd::VoiceAction { action: "set_peer_mix".into(), room_id: "general".into(), flag: nm, volume: cur.0, vad_threshold_db: -45.0, quality_preset: String::new(), target_node_id: nid_c.clone() });
                                    });
                                }
                                mrow.append(&mlbl);
                                mrow.append(&md_btn);
                                mrow.append(&mvlbl);
                                mrow.append(&mu_btn);
                                mrow.append(&mm_btn);
                                peer_mix_list.append(&mrow);
                            }
                            peer_list.append(&row);
                        }
                        if remote_mix_count == 0 {
                            let empty_lbl = gtk4::Label::new(Some(s.peer_mix_empty));
                            empty_lbl.set_halign(gtk4::Align::Start);
                            peer_mix_list.append(&empty_lbl);
                        }

                        *loaded_messages.borrow_mut() = messages.clone();
                        has_older_messages.set(has_more_messages);
                        rebuild_msg_list(
                            &msg_list,
                            &loaded_messages.borrow(),
                            has_older_messages.get(),
                            &cur_ch,
                            &msg_timestamps,
                            &msg_rows,
                            &jump_to_reply,
                            s,
                            &cmd_for_ui,
                            &edit_tgt_ui,
                            &edit_bar_ui,
                            &edit_lbl_ui,
                            &reply_tgt_ui,
                            &reply_bar_ui,
                            &reply_lbl_ui,
                            &send_btn_ui,
                            &comp_ui,
                            &banner_ui,
                        );

                        if chat_needs_initial_scroll.get() {
                            chat_needs_initial_scroll.set(false);
                            let saved = ui_state.borrow().get_scroll(&cur_ch).cloned();
                            let adj = msg_scroll.vadjustment();
                            let upd_s = update_sticky_date.clone();
                            glib::idle_add_local_once(move || {
                                let max_v = (adj.upper() - adj.page_size()).max(0.0);
                                if let Some(sc) = saved
                                    && !sc.at_bottom
                                {
                                    adj.set_value((sc.fraction as f64) * max_v);
                                } else {
                                    adj.set_value(max_v);
                                }
                                upd_s();
                            });
                        } else if chat_at_bottom.get() {
                            let adj = msg_scroll.vadjustment();
                            glib::idle_add_local_once(move || {
                                let max_v = (adj.upper() - adj.page_size()).max(0.0);
                                adj.set_value(max_v);
                            });
                        }

                        clear_listbox(&file_list);
                        for f in files {
                            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                            let hex = encode_hex(&f.file_id);
                            let short = &hex[..hex.len().min(8)];
                            let info = format!(
                                "{}\n{} | {} | {}/{} | RF={}",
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
                            let fetch_btn = gtk4::Button::with_label(s.fetch);
                            let fid = f.file_id.clone();
                            let fname = f.filename.clone();
                            let tx = cmd_for_ui.clone();
                            fetch_btn.connect_clicked(move |_| {
                                let _ = tx.send(DaemonCmd::FetchFile {
                                    file_id: fid.clone(),
                                    filename: fname.clone(),
                                });
                            });
                            let del_btn = gtk4::Button::with_label(s.delete_file);
                            let fid_del = f.file_id.clone();
                            let tx_del = cmd_for_ui.clone();
                            del_btn.connect_clicked(move |_| {
                                let _ = tx_del.send(DaemonCmd::DeleteFile {
                                    file_id: fid_del.clone(),
                                });
                            });
                            row.append(&lbl);
                            row.append(&fetch_btn);
                            row.append(&del_btn);
                            file_list.append(&row);
                        }

                        clear_listbox(&ad_list);
                        for a in adapters {
                            let kind_enum = ipc::AdapterKind::try_from(a.kind)
                                .unwrap_or(ipc::AdapterKind::Other);
                            let kind = match kind_enum {
                                ipc::AdapterKind::WireguardTun => "WireGuardTun",
                                ipc::AdapterKind::PhysicalLan => "PhysicalLan",
                                ipc::AdapterKind::ProxyTun => s.adapter_proxy_excluded,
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
                                if a.is_up { s.adapter_up } else { s.adapter_down }
                            );
                            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                            let lbl = gtk4::Label::new(Some(&txt));
                            lbl.set_halign(gtk4::Align::Start);
                            lbl.set_hexpand(true);
                            lbl.set_wrap(true);
                            row.append(&lbl);
                            if a.is_up
                                && !a.is_selected_bind
                                && kind_enum != ipc::AdapterKind::ProxyTun
                            {
                                let bind_btn = gtk4::Button::with_label(s.bind);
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
                    DaemonUpdate::OlderMessages {
                        channel_id,
                        messages,
                        has_more,
                    } => {
                        if channel_id == *ch_for_ui.borrow() {
                            let mut cur = loaded_messages.borrow_mut();
                            let existing_ids: std::collections::HashSet<Vec<u8>> =
                                cur.iter().map(|m| m.event_id.clone()).collect();
                            let mut merged: Vec<ipc::ChatMessage> = messages
                                .into_iter()
                                .filter(|m| !existing_ids.contains(&m.event_id))
                                .collect();
                            merged.append(&mut cur);
                            *cur = merged;
                            has_older_messages.set(has_more);
                            rebuild_msg_list(
                                &msg_list,
                                &cur,
                                has_more,
                                &channel_id,
                                &msg_timestamps,
                                &msg_rows,
                                &jump_to_reply,
                                s,
                                &cmd_for_ui,
                                &edit_tgt_ui,
                                &edit_bar_ui,
                                &edit_lbl_ui,
                                &reply_tgt_ui,
                                &reply_bar_ui,
                                &reply_lbl_ui,
                                &send_btn_ui,
                                &comp_ui,
                                &banner_ui,
                            );
                            if let Some(pending_eid) = pending_jump_event_id.borrow().clone() {
                                let sf = scroll_to_event_id.clone();
                                let pj = pending_jump_event_id.clone();
                                glib::idle_add_local_once(move || {
                                    if sf(&pending_eid) || !has_more {
                                        *pj.borrow_mut() = None;
                                    }
                                });
                            }
                        }
                    }
                    DaemonUpdate::ChatReceived(m) => {
                        // Native OS Notification ONLY via standard Freedesktop org.freedesktop.Notifications D-Bus
                        let already_seen = loaded_messages
                            .borrow()
                            .iter()
                            .any(|x| x.event_id == m.event_id);
                        let actively_reading = win_for_ui.is_active()
                            && chat_at_bottom.get()
                            && m.channel_id == *ch_for_ui.borrow();
                        if !m.is_self && !m.is_deleted && !m.is_edited && !already_seen && !actively_reading {
                            let notify_body = if m.body_text.trim().is_empty() && !m.attachment_filename.is_empty() {
                                format!("[Image] {}", m.attachment_filename)
                            } else {
                                m.body_text.clone()
                            };
                            os_notifier.notify_message(&m.sender_name, &m.channel_id, &notify_body);
                        }
                        if m.channel_id == *ch_for_ui.borrow() {
                            let was_at_bottom = chat_at_bottom.get();
                            let replaced = {
                                let mut cur = loaded_messages.borrow_mut();
                                if let Some(slot) = cur.iter_mut().find(|x| x.event_id == m.event_id) {
                                    *slot = m.clone();
                                    true
                                } else {
                                    cur.push(m.clone());
                                    false
                                }
                            };
                            if replaced {
                                let cur_ch = ch_for_ui.borrow().clone();
                                rebuild_msg_list(
                                    &msg_list,
                                    &loaded_messages.borrow(),
                                    has_older_messages.get(),
                                    &cur_ch,
                                    &msg_timestamps,
                                    &msg_rows,
                                    &jump_to_reply,
                                    s,
                                    &cmd_for_ui,
                                    &edit_tgt_ui,
                                    &edit_bar_ui,
                                    &edit_lbl_ui,
                                    &reply_tgt_ui,
                                    &reply_bar_ui,
                                    &reply_lbl_ui,
                                    &send_btn_ui,
                                    &comp_ui,
                                    &banner_ui,
                                );
                            } else {
                                msg_timestamps.borrow_mut().push(m.hlc_physical_ms);
                                append_msg_row(
                                    &msg_list,
                                    &m,
                                    &msg_rows,
                                    &jump_to_reply,
                                    s,
                                    &cmd_for_ui,
                                    &edit_tgt_ui,
                                    &edit_bar_ui,
                                    &edit_lbl_ui,
                                    &reply_tgt_ui,
                                    &reply_bar_ui,
                                    &reply_lbl_ui,
                                    &send_btn_ui,
                                    &comp_ui,
                                    &banner_ui,
                                );
                                if was_at_bottom || m.is_self {
                                    let adj = msg_scroll.vadjustment();
                                    glib::idle_add_local_once(move || {
                                        let max_v = (adj.upper() - adj.page_size()).max(0.0);
                                        adj.set_value(max_v);
                                    });
                                } else {
                                    unread_below.set(unread_below.get().saturating_add(1));
                                    update_jump_fab();
                                }
                            }
                        }
                    }
                    DaemonUpdate::ChunkProgress(p) => chunk_prog_lbl.set_text(&p),
                    DaemonUpdate::VoiceState {
                        active,
                        muted,
                        deafened,
                        ptt_mode,
                        master_volume,
                        vad_threshold_db,
                        quality_preset,
                    } => {
                        voice_active_cell.set(active);
                        voice_muted_cell.set(muted);
                        voice_deafened_cell.set(deafened);
                        voice_ptt_mode_cell.set(ptt_mode);
                        panel_deafen_btn.set_label(if deafened { s.undeafen } else { s.deafen });
                        ptt_mode_btn.set_label(&if ptt_mode { format!("● {}", s.ptt_mode) } else { s.ptt_mode.to_string() });
                        if master_volume > 0.001 || voice_vol_cell.get() != 0.0 {
                            voice_vol_cell.set(master_volume.clamp(0.0, 2.0));
                            vol_lbl.set_text(&format!("{}: {:.0}%", s.master_volume, voice_vol_cell.get() * 100.0));
                        }
                        if vad_threshold_db < -1.0 {
                            voice_vad_cell.set(vad_threshold_db.clamp(-80.0, -10.0));
                            vad_lbl.set_text(&format!("{}: {:.0} dB", s.vad_threshold, voice_vad_cell.get()));
                        }
                        if !quality_preset.is_empty() {
                            *voice_quality_cell.borrow_mut() = quality_preset.clone();
                            for (b, c, l) in &vq_btns {
                                b.set_label(&if *c == quality_preset { format!("[{l}]") } else { (*l).to_string() });
                            }
                        }
                        apply_language_labels();
                    }
                    DaemonUpdate::ForzaState {
                        active,
                        udp_listening,
                        demo_active,
                        demo_dual,
                        demo_hz,
                        use_imperial,
                        recording,
                        game_profile,
                        shm_path,
                        udp_ports,
                        udp_packets_total: _,
                    } => {
                        if !game_profile.is_empty() {
                            *forza_profile_cell.borrow_mut() = game_profile.clone();
                            fz_prof_btn.set_label(&game_profile.to_ascii_uppercase());
                        }
                        fz_rec_btn.set_label(if recording { s.forza_csv_stop } else { s.forza_csv_record });
                        {
                            let mut g = forza_state.borrow_mut();
                            g.streaming = active;
                            g.udp_listening = udp_listening;
                            g.demo_active = demo_active;
                            g.demo_dual = demo_dual;
                            g.demo_hz = demo_hz;
                            g.use_imperial = use_imperial;
                            g.recording = recording;
                            if !shm_path.is_empty() {
                                g.shm_path = Some(shm_path);
                            }
                            g.last_gen = 0;
                            let _ = g.poll_shm();
                        }
                        if !active {
                            let ports_str = udp_ports
                                .iter()
                                .map(|p| p.to_string())
                                .collect::<Vec<_>>()
                                .join(",");
                            if udp_listening && !ports_str.is_empty() {
                                forza_badge_lbl.set_label(&format!("○ {} | UDP {ports_str}", s.forza_idle));
                            } else {
                                forza_badge_lbl.set_label(&format!("○ {}", s.forza_idle));
                            }
                        }
                        fz_udp_btn.set_label(if udp_listening { s.forza_udp_stop } else { s.forza_udp_start });
                        fz_demo_btn.set_label(if demo_active && !demo_dual { s.forza_demo_stop } else { s.forza_demo_single });
                        fz_dual_btn.set_label(if demo_active && demo_dual { s.forza_demo_stop } else { s.forza_demo_dual });
                        fz_unit_btn.set_label(if use_imperial { s.forza_units_imperial } else { s.forza_units_metric });
                        forza_dash.refresh(&forza_state.borrow(), s);
                        if active && forza_mode.get() {
                            let u2 = ui_state.clone();
                            forza_dash.ensure_tick_running(
                                &forza_state,
                                &forza_badge_lbl,
                                &forza_car_lbl,
                                move || Strings::for_pref(u2.borrow().language),
                            );
                        }
                    }
                    DaemonUpdate::RouteDiag {
                        summary,
                        sing_box_json,
                        has_hijack,
                    } => {
                        route_diag_lbl.set_text(&if has_hijack {
                            format!("⚠ {}\n{summary}", s.route_hijacked)
                        } else {
                            format!("✓ {}\n{summary}", s.route_healthy)
                        });
                        let has_json = !sing_box_json.is_empty();
                        *route_diag_json.borrow_mut() = sing_box_json;
                        route_diag_copy_btn.set_visible(has_json);
                    }
                    DaemonUpdate::ScreenState {
                        sharing,
                        watching,
                        codec,
                        mtu,
                        zero_copy,
                    } => {
                        screen_sharing_cell.set(sharing);
                        let mode = if sharing {
                            s.screen_sharing
                        } else if watching {
                            s.screen_watching
                        } else {
                            s.screen_idle
                        };
                        screen_state_lbl.set_text(&format!(
                            "{mode} | {codec} | MTU {mtu} | ZC:{}",
                            if zero_copy { "ON" } else { "OFF" }
                        ));
                        apply_language_labels();
                    }
                    DaemonUpdate::Telemetry {
                        text,
                        voice_active,
                        screen_sharing,
                        screen_watching,
                    } => {
                        let media_changed = voice_active_cell.get() != voice_active
                            || screen_sharing_cell.get() != screen_sharing;
                        voice_active_cell.set(voice_active);
                        screen_sharing_cell.set(screen_sharing);
                        if !screen_sharing && !screen_watching {
                            screen_state_lbl.set_text(s.screen_idle);
                        }
                        if media_changed {
                            apply_language_labels();
                        }
                        telemetry_lbl.set_text(text.as_deref().unwrap_or(s.telemetry_idle));
                    }
                    DaemonUpdate::Banner(b) => banner_ui.set_text(&b),
                    DaemonUpdate::InviteGenerated(inv) => invite_out.set_text(&inv),
                }
            }
        });

        window.present();
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_msg_list(
        msg_list: &gtk4::ListBox,
        messages: &[ipc::ChatMessage],
        has_more: bool,
        cur_ch: &str,
        msg_timestamps: &Rc<RefCell<Vec<u64>>>,
        msg_rows: &Rc<RefCell<HashMap<Vec<u8>, gtk4::Box>>>,
        jump_to_reply: &Rc<dyn Fn(Vec<u8>)>,
        s: &'static Strings,
        cmd_tx: &tokio_mpsc::UnboundedSender<DaemonCmd>,
        edit_tgt: &EditTarget,
        edit_bar: &gtk4::Box,
        edit_lbl: &gtk4::Label,
        reply_tgt: &ReplyTarget,
        reply_bar: &gtk4::Box,
        reply_lbl: &gtk4::Label,
        send_btn: &gtk4::Button,
        comp: &gtk4::TextView,
        banner_lbl: &gtk4::Label,
    ) {
        clear_listbox(msg_list);
        msg_timestamps.borrow_mut().clear();
        msg_rows.borrow_mut().clear();
        if has_more
            && let Some(oldest) = messages.first()
        {
            let load_btn = gtk4::Button::with_label(&format!("↑ {}", s.load_older_messages));
            load_btn.set_halign(gtk4::Align::Center);
            let tx = cmd_tx.clone();
            let ch = cur_ch.to_string();
            let bp = oldest.hlc_physical_ms;
            let bl = oldest.hlc_logical;
            let beid = oldest.event_id.clone();
            load_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::LoadOlderMessages {
                    channel_id: ch.clone(),
                    before_hlc_physical_ms: bp,
                    before_hlc_logical: bl,
                    before_event_id: beid.clone(),
                });
            });
            msg_list.append(&load_btn);
        }
        for m in messages {
            msg_timestamps.borrow_mut().push(m.hlc_physical_ms);
            append_msg_row(
                msg_list,
                m,
                msg_rows,
                jump_to_reply,
                s,
                cmd_tx,
                edit_tgt,
                edit_bar,
                edit_lbl,
                reply_tgt,
                reply_bar,
                reply_lbl,
                send_btn,
                comp,
                banner_lbl,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn append_msg_row(
        msg_list: &gtk4::ListBox,
        m: &ipc::ChatMessage,
        msg_rows: &Rc<RefCell<HashMap<Vec<u8>, gtk4::Box>>>,
        jump_to_reply: &Rc<dyn Fn(Vec<u8>)>,
        s: &'static Strings,
        cmd_tx: &tokio_mpsc::UnboundedSender<DaemonCmd>,
        edit_tgt: &EditTarget,
        edit_bar: &gtk4::Box,
        edit_lbl: &gtk4::Label,
        reply_tgt: &ReplyTarget,
        reply_bar: &gtk4::Box,
        reply_lbl: &gtk4::Label,
        send_btn: &gtk4::Button,
        comp: &gtk4::TextView,
        banner_lbl: &gtk4::Label,
    ) {
        let box_row = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        box_row.set_margin_top(4);
        box_row.set_margin_bottom(4);
        box_row.set_margin_start(6);
        box_row.set_margin_end(6);
        box_row.add_css_class(if m.is_self {
            "wl-msg-card-self"
        } else {
            "wl-msg-card"
        });

        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let init_str: String = m
            .sender_name
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string());
        let avatar_lbl = gtk4::Label::new(Some(&init_str));
        avatar_lbl.set_halign(gtk4::Align::Center);
        avatar_lbl.set_valign(gtk4::Align::Center);
        avatar_lbl.add_css_class(if m.is_self {
            "wl-avatar-self"
        } else {
            "wl-avatar"
        });
        top.append(&avatar_lbl);

        let sender_lbl = gtk4::Label::new(None);
        let sender_col = if m.is_self { "#7dd3fc" } else { "#60a5fa" };
        sender_lbl.set_markup(&format!(
            "<b><span foreground=\"{sender_col}\">{}</span></b>",
            glib::markup_escape_text(&m.sender_name)
        ));
        sender_lbl.set_halign(gtk4::Align::Start);
        top.append(&sender_lbl);

        // Short timestamp button clicking toggles full timestamp (`YYYY-MM-DD HH:mm:ss`)
        let short_ts = format_short_time(m.hlc_physical_ms);
        let full_ts = format_full_time(m.hlc_physical_ms);
        let ts_btn = gtk4::Button::with_label(&short_ts);
        ts_btn.add_css_class("flat");
        ts_btn.add_css_class("wl-ts-btn");
        let expanded = Rc::new(Cell::new(false));
        {
            let exp = expanded.clone();
            let s_ts = short_ts.clone();
            let f_ts = full_ts.clone();
            ts_btn.connect_clicked(move |btn| {
                let next = !exp.get();
                exp.set(next);
                btn.set_label(if next { &f_ts } else { &s_ts });
            });
        }
        top.append(&ts_btn);

        let tag = if m.is_deleted {
            s.tag_deleted
        } else if m.is_edited {
            s.tag_edited
        } else {
            ""
        };
        if !tag.is_empty() {
            let tag_lbl = gtk4::Label::new(None);
            tag_lbl.set_markup(&format!(
                "<span foreground=\"#fbbf24\" size=\"small\">{}</span>",
                glib::markup_escape_text(tag)
            ));
            top.append(&tag_lbl);
        }

        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        top.append(&spacer);

        let copy_msg_btn = gtk4::Button::with_label(s.menu_copy);
        copy_msg_btn.add_css_class("flat");
        copy_msg_btn.add_css_class("wl-msg-action");
        if !m.is_deleted {
            let reply_btn = gtk4::Button::with_label(s.reply);
            reply_btn.add_css_class("flat");
            reply_btn.add_css_class("wl-msg-action");
            let eid = m.event_id.clone();
            let sender = m.sender_name.clone();
            let preview: String = if !m.body_text.trim().is_empty() {
                m.body_text.replace('\n', " ").chars().take(60).collect()
            } else if !m.attachment_filename.is_empty() {
                format!("[Image] {}", m.attachment_filename)
            } else {
                String::new()
            };
            let rt = reply_tgt.clone();
            let rb = reply_bar.clone();
            let rl = reply_lbl.clone();
            let et = edit_tgt.clone();
            let eb = edit_bar.clone();
            let replying_prefix = s.replying_to;
            reply_btn.connect_clicked(move |_| {
                *et.borrow_mut() = None;
                eb.set_visible(false);
                rl.set_text(&format!("↩ {replying_prefix} {sender}: {preview}"));
                rb.set_visible(true);
                *rt.borrow_mut() = Some((eid.clone(), sender.clone(), preview.clone()));
            });
            top.append(&reply_btn);

            let body_copy = m.body_text.clone();
            let b_lbl = banner_lbl.clone();
            let copied_txt = s.text_copied;
            copy_msg_btn.connect_clicked(move |_| {
                if let Some(d) = gdk::Display::default() {
                    d.clipboard().set_text(&body_copy);
                    b_lbl.set_text(copied_txt);
                }
            });
            top.append(&copy_msg_btn);
        }

        if m.is_self && !m.is_deleted {
            let edit_btn = gtk4::Button::with_label(s.edit);
            edit_btn.add_css_class("flat");
            edit_btn.add_css_class("wl-msg-action");
            let del_btn = gtk4::Button::with_label(s.delete);
            del_btn.add_css_class("flat");
            del_btn.add_css_class("wl-msg-action");
            let eid = m.event_id.clone();
            let short: String = encode_hex(&m.event_id).chars().take(12).collect();
            let body_clone = m.body_text.clone();
            let et = edit_tgt.clone();
            let eb = edit_bar.clone();
            let el = edit_lbl.clone();
            let sb = send_btn.clone();
            let cv = comp.clone();
            let editing_prefix = s.editing_prefix;
            let save_lbl = s.save;
            edit_btn.connect_clicked(move |_| {
                *et.borrow_mut() = Some((eid.clone(), short.clone()));
                el.set_text(&format!("{editing_prefix} {short}"));
                eb.set_visible(true);
                sb.set_label(save_lbl);
                cv.buffer().set_text(&body_clone);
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
        box_row.append(&top);

        // Render quoted reply + inline image + multiline Markdown blocks
        if m.is_deleted {
            let del_lbl = gtk4::Label::new(Some(s.msg_deleted));
            del_lbl.set_halign(gtk4::Align::Start);
            box_row.append(&del_lbl);
        } else {
            if !m.reply_to_preview.is_empty() {
                let qbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                qbox.add_css_class("wl-quote-box");
                qbox.add_css_class("wl-reply-jump");
                let qlbl = gtk4::Label::new(Some(&format!(
                    "↩ {}: {}",
                    m.reply_to_sender, m.reply_to_preview
                )));
                qlbl.set_halign(gtk4::Align::Start);
                qlbl.set_hexpand(true);
                qlbl.set_xalign(0.0);
                qlbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                qbox.append(&qlbl);
                if !m.reply_to_event_id.is_empty() {
                    qbox.set_cursor_from_name(Some("pointer"));
                    let click = gtk4::GestureClick::new();
                    let target_eid = m.reply_to_event_id.clone();
                    let jfn = jump_to_reply.clone();
                    click.connect_released(move |_, _, _, _| {
                        jfn(target_eid.clone());
                    });
                    qbox.add_controller(click);
                }
                box_row.append(&qbox);
            }
            let is_img = m.attachment_mime.to_ascii_lowercase().starts_with("image/")
                || m.attachment_filename.to_ascii_lowercase().ends_with(".png")
                || m.attachment_filename.to_ascii_lowercase().ends_with(".jpg")
                || m.attachment_filename.to_ascii_lowercase().ends_with(".jpeg")
                || m.attachment_filename.to_ascii_lowercase().ends_with(".webp")
                || m.attachment_filename.to_ascii_lowercase().ends_with(".gif");
            if is_img {
                if m.attachment_ready && !m.attachment_local_path.is_empty() {
                    let pic = gtk4::Picture::for_filename(&m.attachment_local_path);
                    pic.set_can_shrink(true);
                    pic.set_content_fit(gtk4::ContentFit::Contain);
                    pic.set_size_request(280, 180);
                    pic.set_halign(gtk4::Align::Start);
                    let click = gtk4::GestureClick::new();
                    let open_p = m.attachment_local_path.clone();
                    click.connect_released(move |_, _, _, _| {
                        open_file_native(&open_p);
                    });
                    pic.add_controller(click);
                    box_row.append(&pic);
                } else if !m.attachment_file_id.is_empty() {
                    let irow = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                    let ilbl = gtk4::Label::new(Some(&format!(
                        "🖼 {} ({})",
                        m.attachment_filename, s.image_loading
                    )));
                    let fbtn = gtk4::Button::with_label(s.fetch);
                    let tx = cmd_tx.clone();
                    let fid = m.attachment_file_id.clone();
                    let fname = m.attachment_filename.clone();
                    fbtn.connect_clicked(move |_| {
                        let _ = tx.send(DaemonCmd::FetchFile {
                            file_id: fid.clone(),
                            filename: fname.clone(),
                        });
                    });
                    irow.append(&ilbl);
                    irow.append(&fbtn);
                    box_row.append(&irow);
                }
            }
            // Merge consecutive Paragraph + ListItem blocks into ONE selectable Pango Label with
            // hexpand + xalign=0 so list items render cleanly AND drag-select together as a whole!
            let mut merged_pango: Vec<String> = Vec::new();
            let flush_merged_pango = |lines: &mut Vec<String>, parent: &gtk4::Box| {
                if lines.is_empty() {
                    return;
                }
                let markup = lines.join("\n");
                lines.clear();
                let lbl = gtk4::Label::new(None);
                lbl.set_markup(&markup);
                lbl.set_halign(gtk4::Align::Fill);
                lbl.set_hexpand(true);
                lbl.set_xalign(0.0);
                lbl.set_wrap(true);
                lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                lbl.set_selectable(true);
                lbl.connect_activate_link(|_, uri| {
                    open_url_native(uri);
                    glib::Propagation::Stop
                });
                parent.append(&lbl);
            };

            for blk in parse_markdown(&m.body_text) {
                match blk {
                    MdBlock::CodeBlock { lang, code } => {
                        flush_merged_pango(&mut merged_pango, &box_row);
                        let code_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                        code_box.add_css_class("wl-code-box");
                        let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                        let lang_lbl = gtk4::Label::new(Some(if lang.is_empty() {
                            "code"
                        } else {
                            &lang
                        }));
                        lang_lbl.set_halign(gtk4::Align::Start);
                        lang_lbl.set_hexpand(true);
                        let copy_btn = gtk4::Button::with_label(s.menu_copy_code);
                        let code_c = code.clone();
                        let b_lbl = banner_lbl.clone();
                        let copied_msg = s.code_copied;
                        copy_btn.connect_clicked(move |_| {
                            if let Some(d) = gdk::Display::default() {
                                d.clipboard().set_text(&code_c);
                                b_lbl.set_text(copied_msg);
                            }
                        });
                        hdr.append(&lang_lbl);
                        hdr.append(&copy_btn);
                        code_box.append(&hdr);

                        let tv = gtk4::TextView::new();
                        tv.set_editable(false);
                        tv.set_cursor_visible(false);
                        tv.set_monospace(true);
                        tv.set_wrap_mode(gtk4::WrapMode::WordChar);
                        tv.add_css_class("wl-code-view");
                        tv.buffer().set_text(&code);
                        code_box.append(&tv);
                        box_row.append(&code_box);
                    }
                    MdBlock::Quote(spans) => {
                        flush_merged_pango(&mut merged_pango, &box_row);
                        let qbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                        qbox.add_css_class("wl-quote-box");
                        let lbl = gtk4::Label::new(None);
                        lbl.set_markup(&spans_to_pango(&spans));
                        lbl.set_halign(gtk4::Align::Fill);
                        lbl.set_hexpand(true);
                        lbl.set_xalign(0.0);
                        lbl.set_wrap(true);
                        lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                        lbl.set_selectable(true);
                        lbl.connect_activate_link(|_, uri| {
                            open_url_native(uri);
                            glib::Propagation::Stop
                        });
                        qbox.append(&lbl);
                        box_row.append(&qbox);
                    }
                    MdBlock::ListItem { bullet, spans } => {
                        merged_pango.push(format!(
                            "<span foreground=\"#60a5fa\">{}</span> {}",
                            glib::markup_escape_text(&bullet),
                            spans_to_pango(&spans)
                        ));
                    }
                    MdBlock::Paragraph(spans) => {
                        merged_pango.push(spans_to_pango(&spans));
                    }
                }
            }
            flush_merged_pango(&mut merged_pango, &box_row);
        }

        msg_rows.borrow_mut().insert(m.event_id.clone(), box_row.clone());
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
        upd_tx: tokio_mpsc::UnboundedSender<DaemonUpdate>,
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("#{channel_id}")));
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!(
                                            "-#{channel_id} ({})", dc.affected_messages
                                        )));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, "general", "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::SendMessage {
                                channel_id,
                                body,
                                reply_to_event_id,
                                local_image_path,
                            } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                        channel_id,
                                        body_text: body,
                                        attachment_file_id: vec![],
                                        reply_to_event_id,
                                        local_image_path,
                                    })),
                                }).await && !r.ok {
                                    let msg = r.error.map(|e| e.message).unwrap_or_default();
                                    let _ = upd_tx.send(DaemonUpdate::Banner(msg));
                                }
                            }
                            DaemonCmd::LoadOlderMessages {
                                channel_id,
                                before_hlc_physical_ms,
                                before_hlc_logical,
                                before_event_id,
                            } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ListMessages(ListMessagesRequest {
                                        channel_id: channel_id.clone(),
                                        limit: 200,
                                        search_query: String::new(),
                                        before_hlc_physical_ms,
                                        before_hlc_logical,
                                        before_event_id,
                                    })),
                                }).await
                                    && r.ok
                                    && let Some(response::Payload::ListMessages(lm)) = r.payload
                                {
                                    let _ = upd_tx.send(DaemonUpdate::OlderMessages {
                                        channel_id,
                                        messages: lm.messages,
                                        has_more: lm.has_more,
                                    });
                                }
                            }
                            DaemonCmd::SetDisplayName { display_name } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SetDisplayName(ipc::SetDisplayNameRequest {
                                        display_name,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::SetDisplayName(sd)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("✓ {}", sd.display_name)));
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                            let _ = upd_tx.send(snap);
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(msg));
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(msg));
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
                                    if r.ok && let Some(response::Payload::PutFile(pf)) = r.payload {
                                        let fname = pf.manifest.map(|m| m.filename).unwrap_or_else(|| "file".into());
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("+ {fname}")));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("{} -> {out}", ff.chunks_fetched)));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::DeleteFile { file_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DeleteFile(DeleteFileRequest { file_id })),
                                }).await {
                                    if !r.ok && let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::RemovePeer { node_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::RemovePeer(RemovePeerRequest { node_id })),
                                }).await {
                                    if !r.ok && let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(ic.cluster_id_hex));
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(jc.cluster_id_hex));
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("Dial: {}", rp.triggered_peers)));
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
                                            "{} (MTU {})",
                                            sb.bound_listen_addr, sb.effective_mtu
                                        )));
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                                            let _ = upd_tx.send(snap);
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                }
                            }
                            DaemonCmd::VoiceAction { action, room_id: _, flag, volume, vad_threshold_db, quality_preset, target_node_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                                        action,
                                        room_id: "general".into(),
                                        flag,
                                        volume,
                                        vad_threshold_db,
                                        quality_preset,
                                        target_node_id,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::VoiceAction(v)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::VoiceState {
                                            active: v.active,
                                            muted: v.muted,
                                            deafened: v.deafened,
                                            ptt_mode: v.ptt_mode,
                                            master_volume: v.master_volume,
                                            vad_threshold_db: v.vad_threshold_db,
                                            quality_preset: v.quality_preset,
                                        });
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message)));
                                    }
                                }
                            }
                            DaemonCmd::ForzaAction { action, demo_hz, game_profile, use_imperial, recording, channel_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ForzaAction(ipc::ForzaActionRequest {
                                        action,
                                        demo_hz,
                                        game_profile,
                                        use_imperial,
                                        recording,
                                        channel_id,
                                        ..Default::default()
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::ForzaAction(fz)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::ForzaState {
                                            active: fz.active,
                                            udp_listening: fz.udp_listening,
                                            demo_active: fz.demo_active,
                                            demo_dual: fz.demo_dual,
                                            demo_hz: fz.demo_hz,
                                            use_imperial: fz.use_imperial,
                                            recording: fz.recording,
                                            game_profile: fz.game_profile,
                                            shm_path: fz.shm_path,
                                            udp_ports: fz.udp_ports,
                                            udp_packets_total: fz.udp_packets_total,
                                        });
                                    }
                                }
                            }
                            DaemonCmd::DiagnoseRoutes => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DiagnoseRoutes(ipc::DiagnoseRoutesRequest::default())),
                                }).await {
                                    if r.ok && let Some(response::Payload::DiagnoseRoutes(dr)) = r.payload {
                                        let mut parts = Vec::new();
                                        for e in dr.results {
                                            parts.push(format!("[{}] {} ({}) -> {} : {}", e.status, e.target_label, e.target_ip, e.actual_interface_name, e.message));
                                        }
                                        parts.extend(dr.warnings);
                                        let _ = upd_tx.send(DaemonUpdate::RouteDiag {
                                            summary: parts.join("\n"),
                                            sing_box_json: dr.sing_box_exclude_json,
                                            has_hijack: dr.has_hijack,
                                        });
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
                                        if action == "watch" {
                                            let _ = try_spawn_viewer(&socket_path);
                                        }
                                        let _ = upd_tx.send(DaemonUpdate::ScreenState {
                                            sharing: s.sharing,
                                            watching: s.watching,
                                            codec: s.codec,
                                            mtu: s.negotiated_mtu,
                                            zero_copy: s.zero_copy_active,
                                        });
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message)));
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
                            let _ = upd_tx.send(DaemonUpdate::Disconnected("IPC closed".into()));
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
                                    "{short}: {}/{} ({} KB/s, {} src)",
                                    p.completed_chunks, p.total_chunks, p.bytes_per_sec / 1024, p.active_sources
                                )));
                            }
                            Some(ipc_event::Payload::MediaTelemetry(t)) => {
                                let text = if !t.voice_active && !t.screen_sharing && !t.screen_watching
                                    && t.video_bitrate_kbps == 0 && t.video_fps <= 0.01 && t.voice_level_db <= -89.5
                                {
                                    None
                                } else {
                                    Some(format!(
                                        "{:.1} dBFS | RTT {}ms | MTU {} | Loss {:.2}% | {:.1} Mbps@{:.0}fps | FEC {:.1}% | ZC {}",
                                        t.voice_level_db,
                                        t.rtt_ms,
                                        t.effective_mtu,
                                        t.packet_loss_percent,
                                        t.video_bitrate_kbps as f32 / 1000.0,
                                        t.video_fps,
                                        t.fec_overhead_percent,
                                        if t.zero_copy_active { "ON" } else { "OFF" }
                                    ))
                                };
                                let _ = upd_tx.send(DaemonUpdate::Telemetry {
                                    text,
                                    voice_active: t.voice_active,
                                    screen_sharing: t.screen_sharing,
                                    screen_watching: t.screen_watching,
                                });
                            }
                            Some(ipc_event::Payload::ForzaStateChanged(fz)) => {
                                let _ = upd_tx.send(DaemonUpdate::ForzaState {
                                    active: fz.active,
                                    udp_listening: fz.udp_listening,
                                    demo_active: fz.demo_active,
                                    demo_dual: fz.demo_dual,
                                    demo_hz: fz.demo_hz,
                                    use_imperial: fz.use_imperial,
                                    recording: fz.recording,
                                    game_profile: fz.game_profile,
                                    shm_path: fz.shm_path,
                                    udp_ports: fz.udp_ports,
                                    udp_packets_total: fz.udp_packets_total,
                                });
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
            "{} ({}) | {} | MTU {} | {}/{} | IPC: {}",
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

        let (messages, has_more_messages) = client
            .request(Request {
                payload: Some(request::Payload::ListMessages(ListMessagesRequest {
                    channel_id: channel_id.to_string(),
                    limit: 200,
                    search_query: search_query.to_string(),
                    ..Default::default()
                })),
            })
            .await
            .ok()
            .and_then(|r| match r.payload {
                Some(response::Payload::ListMessages(lm)) => Some((lm.messages, lm.has_more)),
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
            local_display_name: status.display_name,
            channels,
            peers,
            messages,
            has_more_messages,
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

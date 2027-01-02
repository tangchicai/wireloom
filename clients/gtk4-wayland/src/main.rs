//! WireLoom GTK 4 + libadwaita Thin GUI Head — Strictly Linux Wayland Only.

#[cfg(not(target_os = "linux"))]
compile_error!(
    "wireloom-ui-gtk4 targets Linux Wayland exclusively (no X11/Windows/macOS support)."
);

#[cfg(target_os = "linux")]
mod dialogs;
#[cfg(target_os = "linux")]
mod forza_view;
#[cfg(target_os = "linux")]
mod games_view;

#[cfg(target_os = "linux")]
mod wayland_app {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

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
        self as ipc, AddPeerRequest, CreateChannelRequest, CreateInviteRequest,
        DeleteChannelRequest, DeleteFileRequest, DeleteMessageRequest, EditMessageRequest,
        FetchFileRequest, GetFileStatusRequest, GetStatusRequest, InitClusterRequest,
        JoinClusterRequest, ListAdaptersRequest, ListChannelsRequest, ListFilesRequest,
        ListMessagesRequest, ListPeersRequest, NodeRole, PutFileRequest, ReconnectPeersRequest,
        RemovePeerRequest, RenameChannelRequest, Request, ScreenShareActionRequest,
        SelectBindAdapterRequest, SendMessageRequest, SetAdapterOverrideRequest,
        UpdateLocalEndpointsRequest, VoiceActionRequest, event as ipc_event, request, response,
    };
    use wireloom_ui_common::{
        ACCENT_PRESETS, ALBUM_GAP_PX, ALBUM_MAX_VISIBLE_TILES, ALBUM_MAX_WIDTH_PX,
        AVATAR_PALETTE, ChannelScrollState, DEFAULT_FORZA_SPLIT_RATIO,
        DEFAULT_LEFT_CHANNELS_HEIGHT, DEFAULT_LEFT_PANE_WIDTH, DEFAULT_RIGHT_PANE_WIDTH,
        ForzaHudLaunchOptions, LanguagePref, Locale, MAX_FORZA_SPLIT_RATIO, MAX_LEFT_PANE_WIDTH,
        MAX_PENDING_ATTACHMENTS, MAX_RIGHT_PANE_WIDTH, MD_CODE_BG, MD_CODE_BORDER, MD_QUOTE_BAR,
        MD_QUOTE_BG, MD_QUOTE_FG, MIN_FORZA_SPLIT_RATIO, MIN_LEFT_PANE_WIDTH,
        MIN_RIGHT_PANE_WIDTH, MdBlock, OsNotifier, Strings, ThemeTokens, UI_BUILD_VERSION,
        UI_GIT_SHA, UiState, WindowState, avatar_bg_rgb, code_to_pango, compute_album_rows, contrast_fg_rgb,
        format_date_pill, format_full_time, format_short_time, is_likely_image_path,
        normalize_accent_hex, open_file_native, open_url_native, parse_markdown,
        extract_file_paths_from_text, save_clipboard_image_bytes,
        spawn_forza_hud_process_with_options,
        spawn_screen_viewer_process_with_exit, spans_to_pango,
    };

    use super::dialogs;
    use super::forza_view::{self, ForzaPanelMode};
    use super::games_view::GamesGtkWidget;

    type EditTarget = Rc<RefCell<Option<(Vec<u8>, String)>>>;
    type ReplyTarget = Rc<RefCell<Option<(Vec<u8>, String, String)>>>;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ActiveWorkspace {
        Chat,
        Forza,
        Games,
        Files,
        Settings,
    }

    const CUSTOM_CSS: &str = r#"
        .wl-topbar {
            min-height: 40px;
            padding: 0 6px;
        }
        .wl-topbar button, .wl-topbar menubutton > button, .wl-topbar togglebutton {
            min-height: 28px;
            border-radius: 6px;
            padding: 0 8px;
        }
        .wl-topbar-icon-btn, .wl-topbar-icon-btn > button {
            min-width: 28px;
            min-height: 28px;
            padding: 0;
            border-radius: 6px;
        }
        .wl-conn-ok {
            color: #22C55E;
            font-weight: 600;
            font-size: 12px;
        }
        .wl-conn-err {
            color: #EF4444;
            font-weight: 600;
            font-size: 12px;
        }
        .wl-conn-warn {
            color: #F59E0B;
            font-weight: 600;
            font-size: 12px;
        }
        .wl-node-summary {
            color: #8E929B;
            font-size: 12px;
        }
        .wl-bottombar {
            min-height: 40px;
            padding: 2px 6px;
        }
        .wl-nav-rail {
            padding: 10px 5px;
        }
        .wl-nav-btn {
            min-width: 44px;
            min-height: 46px;
            padding: 2px;
            border-radius: 8px;
            background: transparent;
            border: 1px solid transparent;
            color: #8E929B;
        }
        .wl-nav-icon { font-size: 16px; }
        .wl-nav-icon-forza { font-size: 18px; }
        .wl-nav-lbl { font-size: 9px; }
        .wl-ch-btn {
            min-height: 34px;
            padding: 0 10px;
            border-radius: 6px;
            margin: 2px 0;
            background-color: transparent;
            border: 1px solid transparent;
            color: #8E929B;
        }
        .wl-peer-card {
            border-radius: 7px;
            padding: 6px 8px;
            margin: 2px 0;
        }
        .wl-peer-role {
            border-radius: 4px;
            padding: 1px 6px;
            font-size: 10px;
        }
        .wl-peer-dot-on { color: #22C55E; }
        .wl-peer-dot-off { color: #5C606A; }
        .wl-peer-sub { color: #8E929B; font-size: 10.5px; }
        .wl-peer-detail-box {
            border-radius: 6px;
            padding: 6px 8px;
        }
        .wl-danger-btn { color: #EF4444; }
        .wl-date-pill {
            color: #ECEEF2;
            border-radius: 14px;
            padding: 4px 12px;
            font-size: 12px;
            font-weight: 600;
        }
        .wl-jump-fab {
            border-radius: 18px;
            padding: 6px 14px;
            font-weight: 700;
            color: #ffffff;
        }
        .wl-jump-fab-idle {
            border-radius: 18px;
            padding: 6px 12px;
            font-weight: 600;
            color: #ECEEF2;
        }
        .wl-code-box {
            border-radius: 6px;
            padding: 6px;
        }
        .wl-code-view {
            font-family: monospace;
            font-size: 12px;
        }
        .wl-quote-box {
            border-left: 3px solid #52525B;
            padding: 4px 8px;
            border-radius: 4px;
        }
        .wl-ts-btn {
            padding: 0 4px;
            min-height: 0;
            min-width: 0;
            font-size: 11px;
            color: #8E929B;
        }
        .wl-msg-card, .wl-msg-card-self {
            border-radius: 9px;
            padding: 8px 12px;
        }
        .wl-avatar, .wl-avatar-self {
            border-radius: 999px;
            min-width: 24px;
            min-height: 24px;
            font-size: 11px;
            font-weight: 700;
        }
        .wl-avatar-lg {
            border-radius: 999px;
            min-width: 44px;
            min-height: 44px;
            font-size: 18px;
            font-weight: 700;
        }
        .wl-avatar-img-wrap {
            border-radius: 999px;
            border: none;
            padding: 0;
            margin: 0;
        }
        .wl-msg-action {
            padding: 1px 6px;
            min-height: 0;
            min-width: 0;
            font-size: 11px;
            color: #A1A6B3;
        }
        .wl-composer-dock {
            border-radius: 10px;
            padding: 6px;
        }
        .wl-composer-scroll {
            border-radius: 8px;
            min-height: 34px;
            margin: 0;
            padding: 0;
        }
        .wl-composer-btn {
            min-height: 36px;
            padding: 0 12px;
            margin: 0;
            border-radius: 8px;
            background: transparent;
            border: none;
            box-shadow: none;
            outline: none;
        }
        .wl-composer-btn:active {
            opacity: 0.92;
        }
        .wl-composer-expand-btn {
            min-width: 24px;
            min-height: 22px;
            padding: 0;
            margin: 4px 6px 0 0;
            font-size: 11px;
            border-radius: 5px;
            color: #C8CBD3;
        }
        .wl-album-box {
            border-radius: 10px;
        }
        .wl-album-overflow {
            background-color: rgba(0, 0, 0, 0.58);
            color: #ffffff;
            font-size: 22px;
            font-weight: 700;
        }
        .wl-pend-thumb {
            border-radius: 7px;
        }
        .wl-pend-rm {
            min-width: 18px;
            min-height: 18px;
            padding: 0;
            border-radius: 9px;
            background-color: rgba(0, 0, 0, 0.72);
            color: #ffffff;
            font-size: 10px;
        }
        .wl-pend-rm:hover {
            background-color: #EF4444;
        }
        .wl-pend-chip {
            border-radius: 6px;
            padding: 2px 8px;
        }
        .wl-lightbox-win {
            background-color: rgba(10, 10, 13, 0.94);
            color: #ECEEF2;
        }
        .wl-fz-card {
            background-color: #121215;
            border: 1px solid rgba(255, 255, 255, 0.08);
            border-radius: 8px;
            padding: 8px;
        }
        .wl-fz-mono { font-family: monospace; font-size: 11px; }
        .wl-fz-speed { font-size: 32px; font-weight: 800; color: #ECEEF2; }
        .wl-fz-gear {
            font-size: 28px;
            font-weight: 800;
            background-color: #1E1E24;
            border: 1px solid rgba(255, 255, 255, 0.12);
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
            background-color: transparent;
            color: #f1f5f9;
            padding: 0;
            margin: 0;
            border-radius: 6px;
            font-size: 13px;
        }
        paned > separator {
            min-width: 6px;
            min-height: 6px;
            background-color: #1e2b3f;
        }
        paned > separator:hover {
            background-color: #38bdf8;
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
        RenameChannel {
            channel_id: String,
            name: String,
        },
        DeleteChannel {
            channel_id: String,
            move_messages_to_general: bool,
        },
        SendMessage {
            channel_id: String,
            body: String,
            reply_to_event_id: Vec<u8>,
            local_attachment_paths: Vec<String>,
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
        SetAvatar {
            local_image_path: String,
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
        GetFileStatus {
            file_id: Vec<u8>,
        },
        FetchFile {
            file_id: Vec<u8>,
            filename: String,
        },
        DeleteFile {
            file_id: Vec<u8>,
        },
        AddPeer {
            node_id: Vec<u8>,
            display_name: String,
            endpoints: Vec<String>,
        },
        RemovePeer {
            node_id: Vec<u8>,
        },
        UpdateLocalEndpoints {
            endpoints: Vec<String>,
        },
        SetAdapterOverride {
            adapter_id_or_name: String,
            kind: i32,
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
            auto_reset: Option<bool>,
            primary_driver_id: String,
            secondary_driver_id: String,
            car_ordinal: i32,
            custom_name: String,
            channel_id: String,
            udp_ports: Vec<u32>,
        },
        DiagnoseRoutes,
        GameAction(ipc::GameActionRequest),
        ScreenShareAction {
            action: String,
            target_node_id: Vec<u8>,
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
            cluster_initialized: bool,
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
            auto_reset: bool,
            game_profile: String,
            shm_path: String,
            udp_ports: Vec<u32>,
            driver_count: u32,
            #[allow(dead_code)]
            udp_packets_total: u64,
        },
        GameState(Box<ipc::GameStateSnapshot>),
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
            voice_deafened: bool,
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
        let accent_css = gtk4::CssProvider::new();
        let apply_accent_css = {
            let ac = accent_css.clone();
            move |hex: &str| {
                let t = ThemeTokens::from_hex(hex);
                let mut av_css = String::new();
                for (idx, &bg) in AVATAR_PALETTE.iter().enumerate() {
                    let fg = contrast_fg_rgb(bg);
                    av_css.push_str(&format!(
                        ".wl-av-{idx} {{ background-color: {}; color: {}; }}\n",
                        ThemeTokens::css_hex(bg),
                        ThemeTokens::css_hex(fg),
                    ));
                }
                let css_str = format!(
                    "window, .background {{ background-color: {l2}; color: #FFFFFF; }}\n\
                     headerbar.wl-topbar, .wl-topbar, .wl-bottombar, .wl-nav-rail {{ background-color: {l0}; border-color: rgba(255,255,255,0.07); }}\n\
                     .wl-sidebar {{ background-color: {l1}; border-right: 1px solid rgba(255,255,255,0.07); padding: 6px; }}\n\
                     .wl-canvas {{ background-color: {l2}; }}\n\
                     popover {{ background: transparent; border: none; box-shadow: none; outline: none; }}\n\
                     popover > contents {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.12); border-radius: 10px; padding: 6px; box-shadow: 0 8px 24px rgba(0,0,0,0.48); outline: none; color: #FFFFFF; }}\n\
                     popover > arrow {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.12); }}\n\
                     dialog {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.12); color: #FFFFFF; }}\n\
                     .wl-nav-btn {{ background: transparent; border: none; box-shadow: none; }}\n\
                     .wl-nav-btn:hover {{ background-color: {l3h}; color: #FFFFFF; }}\n\
                     .wl-nav-active, .wl-nav-active label {{ background: {acc}; border: none; color: {acc_fg}; }}\n\
                     .wl-ch-btn:hover {{ background-color: {l3h}; color: #FFFFFF; }}\n\
                     .wl-ch-active, .wl-ch-active label {{ background: {soft}; border-color: {brd}; color: {soft_fg}; font-weight: 600; }}\n\
                     .wl-peer-card {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.07); }}\n\
                     .wl-peer-card:hover {{ background-color: {l3h}; border-color: rgba(255,255,255,0.14); }}\n\
                     .wl-peer-role {{ background-color: {badge}; color: #C8CBD3; }}\n\
                     .wl-peer-detail-box {{ background-color: {l2}; border: 1px solid rgba(255,255,255,0.08); }}\n\
                     .wl-msg-card {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.07); color: #FFFFFF; }}\n\
                     .wl-msg-card-self {{ background-color: {l3h}; border: 1px solid rgba(255,255,255,0.09); color: #FFFFFF; }}\n\
                     .wl-msg-highlight {{ background-color: {soft}; border: 1px solid {brd}; }}\n\
                     .wl-code-box {{ background-color: {md_code_bg}; border: 1px solid {md_code_brd}; border-radius: 7px; padding: 6px 8px; }}\n\
                     .wl-code-view {{ background-color: {md_code_bg}; color: #E6EDF3; }}\n\
                     .wl-date-pill {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.14); color: #FFFFFF; }}\n\
                     .wl-jump-fab {{ background-color: {acc}; color: {acc_fg}; }}\n\
                     .wl-jump-fab-idle {{ background-color: {badge}; color: #FFFFFF; }}\n\
                     button.suggested-action {{ background: {acc}; color: {acc_fg}; border: none; }}\n\
                     button.suggested-action:hover {{ background: {hov}; color: {acc_fg}; }}\n\
                     .wl-quote-box {{ border-left: 3px solid {md_q_bar}; background: {md_q_bg}; color: {md_q_fg}; padding: 4px 10px; border-radius: 4px; }}\n\
                     .wl-reply-jump:hover {{ background: {l3h}; }}\n\
                     .wl-file-card, .wl-pend-chip {{ background: {l2}; border: 1px solid rgba(255,255,255,0.09); border-radius: 8px; padding: 8px 10px; }}\n\
                     .wl-composer-dock {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.08); }}\n\
                     .wl-composer-scroll {{ background-color: {l2}; border: 1px solid rgba(255,255,255,0.08); }}\n\
                     .wl-composer-scroll:focus-within {{ border-color: {fcs}; }}\n\
                     .wl-composer-btn {{ background: transparent; border: none; color: #C8CBD3; }}\n\
                     .wl-composer-btn:hover {{ background-color: {l3h}; color: #FFFFFF; }}\n\
                     .wl-composer-send {{ background: transparent; border: none; color: {acc_txt}; font-weight: 600; }}\n\
                     .wl-composer-send:hover {{ background-color: {l3h}; color: #FFFFFF; }}\n\
                     .wl-composer-expand-btn {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.12); }}\n\
                     entry {{ background-color: {l3}; border: 1px solid rgba(255,255,255,0.08); color: #FFFFFF; }}\n\
                     entry:focus {{ outline: none; border-color: {fcs}; }}\n\
                     textview, textview text {{ background-color: transparent; color: #FFFFFF; }}\n\
                     textview:focus {{ outline: none; }}\n\
                     {av_css}",
                    l0 = t.l0_css_hex(),
                    l1 = t.l1_css_hex(),
                    l2 = t.l2_css_hex(),
                    l3 = t.l3_css_hex(),
                    l3h = t.l3_hover_css_hex(),
                    badge = t.badge_bg_css_hex(),
                    acc = t.accent_css_hex(),
                    acc_fg = t.accent_fg_css_hex(),
                    acc_txt = t.text_css_hex(),
                    hov = t.hover_css_hex(),
                    soft = t.soft_bg_css_hex(),
                    soft_fg = t.soft_fg_css_hex(),
                    brd = t.border_css_hex(),
                    fcs = t.focus_border_css_hex(),
                    md_code_bg = ThemeTokens::css_hex(MD_CODE_BG),
                    md_code_brd = ThemeTokens::css_hex(MD_CODE_BORDER),
                    md_q_bar = ThemeTokens::css_hex(MD_QUOTE_BAR),
                    md_q_bg = ThemeTokens::css_hex(MD_QUOTE_BG),
                    md_q_fg = ThemeTokens::css_hex(MD_QUOTE_FG),
                    av_css = av_css,
                );
                ac.load_from_string(&css_str);
            }
        };
        apply_accent_css(&ui_state.borrow().accent_color);
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &accent_css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
        let s0 = Strings::for_pref(ui_state.borrow().language);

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

        let active_workspace = Rc::new(Cell::new(ActiveWorkspace::Chat));
        let active_channel = Rc::new(RefCell::new("general".to_string()));
        let editing_target: EditTarget = Rc::new(RefCell::new(None));
        let reply_target: ReplyTarget = Rc::new(RefCell::new(None));
        let pending_attachments: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let share_bitrate = Rc::new(Cell::new(50u32));
        let share_fps = Rc::new(Cell::new(60u32));
        let share_target_peer: Rc<RefCell<Option<(Vec<u8>, String)>>> = Rc::new(RefCell::new(None));
        let remote_peers_cache: Rc<RefCell<Vec<(Vec<u8>, String)>>> = Rc::new(RefCell::new(Vec::new()));
        let msg_timestamps: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let chat_at_bottom = Rc::new(Cell::new(true));
        let chat_fraction = Rc::new(Cell::new(1.0f32));
        let re_pinning_bottom = Rc::new(Cell::new(false));
        let saved_ws_at_bottom = Rc::new(Cell::new(true));
        let saved_ws_fraction = Rc::new(Cell::new(1.0f32));
        let chat_needs_initial_scroll = Rc::new(Cell::new(true));
        let unread_below = Rc::new(Cell::new(0u32));
        let voice_active_cell = Rc::new(Cell::new(false));
        let voice_muted_cell = Rc::new(Cell::new(false));
        let voice_deafened_cell = Rc::new(Cell::new(false));
        let voice_ptt_mode_cell = Rc::new(Cell::new(false));
        let voice_vol_cell = Rc::new(Cell::new(ui_state.borrow().voice_master_volume));
        let voice_vad_cell = Rc::new(Cell::new(ui_state.borrow().voice_vad_threshold_db));
        let voice_quality_cell: Rc<RefCell<String>> =
            Rc::new(RefCell::new(ui_state.borrow().voice_quality_preset.clone()));
        let peer_mix_cache: Rc<RefCell<HashMap<Vec<u8>, (f32, bool)>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let screen_sharing_cell = Rc::new(Cell::new(false));
        let screen_watching_cell = Rc::new(Cell::new(false));
        let cluster_initialized_cell = Rc::new(Cell::new(false));
        let last_invite_cell: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        let daemon_version_cell: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        let os_notifier = OsNotifier::new("org.wireloom.ui.gtk4");
        let msg_rows: Rc<RefCell<HashMap<Vec<u8>, gtk4::Box>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let pending_jump_event_id: Rc<RefCell<Option<Vec<u8>>>> = Rc::new(RefCell::new(None));
        let highlighted_row: Rc<RefCell<Option<gtk4::Box>>> = Rc::new(RefCell::new(None));

        // Layout metrics in memory (NEVER saved on drag; only saved on close/toggle/reset)
        let left_width_cell = Rc::new(Cell::new(ui_state.borrow().left_pane_width));
        let left_ch_height_cell = Rc::new(Cell::new(ui_state.borrow().left_channels_height));
        let right_width_cell = Rc::new(Cell::new(ui_state.borrow().right_pane_width));
        let left_collapsed_cell = Rc::new(Cell::new(ui_state.borrow().left_pane_collapsed));
        let right_collapsed_cell = Rc::new(Cell::new(ui_state.borrow().right_pane_collapsed));
        let forza_ratio_cell = Rc::new(Cell::new(ui_state.borrow().forza_split_ratio));
        let suppress_paned_notify = Rc::new(Cell::new(false));

        let saved_win = ui_state.borrow().get_window_state("gtk4").cloned();
        let init_win_w = saved_win
            .as_ref()
            .map(|w| w.width.round() as i32)
            .unwrap_or(1360)
            .clamp(980, 7680);
        let init_win_h = saved_win
            .as_ref()
            .map(|w| w.height.round() as i32)
            .unwrap_or(880)
            .clamp(640, 4320);
        let init_win_max = saved_win.as_ref().map(|w| w.maximized).unwrap_or(false);

        let normal_win_size = Rc::new(Cell::new((init_win_w as f32, init_win_h as f32)));
        let win_maximized_cell = Rc::new(Cell::new(init_win_max));
        let win_save_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("WireLoom — GTK 4 (Wayland)")
            .default_width(init_win_w)
            .default_height(init_win_h)
            .build();
        window.set_size_request(980, 640);
        if init_win_max {
            window.maximize();
        }

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

        // =========================================================================
        // 1. SINGLE-ROW 44px TOP BAR (Merged HeaderBar + Status Strip)
        // =========================================================================
        let header = adw::HeaderBar::new();
        header.add_css_class("wl-topbar");

        let status_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        status_strip.set_valign(gtk4::Align::Center);
        let conn_label = gtk4::Label::new(Some(&format!("● {}", s0.connecting_daemon)));
        conn_label.set_halign(gtk4::Align::Start);
        conn_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        conn_label.add_css_class("wl-conn-warn");
        let node_label = gtk4::Label::new(Some(s0.not_connected));
        node_label.set_halign(gtk4::Align::Start);
        node_label.set_hexpand(true);
        node_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        node_label.add_css_class("wl-node-summary");
        status_strip.append(&conn_label);
        status_strip.append(&node_label);
        header.set_title_widget(Some(&status_strip));

        // Helper: GtkMenuButton with explicit Label child avoids GTK4's duplicate native dropdown arrow
        let make_menu_btn = |text: &str, dir: gtk4::ArrowType| -> (gtk4::MenuButton, gtk4::Label) {
            let lbl = gtk4::Label::new(Some(&format!("{text} ▾")));
            let btn = gtk4::MenuButton::builder().direction(dir).build();
            btn.set_child(Some(&lbl));
            (btn, lbl)
        };

        // Top bar right-side menu triggers + layout toggles (Channel menu moved to left sidebar channel right-click)
        let (cluster_menu_btn, cluster_menu_lbl) =
            make_menu_btn(s0.menu_cluster, gtk4::ArrowType::Down);
        let toggle_left_btn = gtk4::ToggleButton::with_label("◧");
        toggle_left_btn.add_css_class("wl-topbar-icon-btn");
        toggle_left_btn.set_tooltip_text(Some(s0.toggle_left_pane));
        toggle_left_btn.set_active(!left_collapsed_cell.get());
        let toggle_right_btn = gtk4::ToggleButton::with_label("◨");
        toggle_right_btn.add_css_class("wl-topbar-icon-btn");
        toggle_right_btn.set_tooltip_text(Some(s0.toggle_right_pane));
        toggle_right_btn.set_active(!right_collapsed_cell.get());
        let more_menu_btn = gtk4::MenuButton::new();
        more_menu_btn.add_css_class("wl-topbar-icon-btn");
        more_menu_btn.set_child(Some(&gtk4::Label::new(Some("⋯"))));
        more_menu_btn.set_tooltip_text(Some(s0.menu_more));

        header.pack_end(&more_menu_btn);
        header.pack_end(&toggle_right_btn);
        header.pack_end(&toggle_left_btn);
        header.pack_end(&cluster_menu_btn);
        root_box.append(&header);

        // =========================================================================
        // 2. MIDDLE BODY: Fixed 54px Nav Rail + Workspace Stack (Daily vs Forza)
        // =========================================================================
        let body_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        body_row.set_vexpand(true);

        // Fixed 54px Left Navigation Rail (`zone: nav`) — Icon + Text Label across all 5 GUIs
        let nav_rail = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        nav_rail.set_width_request(54);
        nav_rail.set_hexpand(false);
        nav_rail.add_css_class("wl-nav-rail");

        let make_nav_btn = |icon: &str, text: &str, is_forza: bool| -> (gtk4::Button, gtk4::Label) {
            let b = gtk4::Button::new();
            b.add_css_class("wl-nav-btn");
            let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
            inner.set_halign(gtk4::Align::Center);
            inner.set_valign(gtk4::Align::Center);
            let ic = gtk4::Label::new(Some(icon));
            ic.add_css_class(if is_forza {
                "wl-nav-icon-forza"
            } else {
                "wl-nav-icon"
            });
            let lb = gtk4::Label::new(Some(text));
            lb.add_css_class("wl-nav-lbl");
            lb.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            inner.append(&ic);
            inner.append(&lb);
            b.set_child(Some(&inner));
            (b, lb)
        };

        let (nav_chat_btn, nav_chat_lbl) = make_nav_btn("💬", s0.nav_chat, false);
        nav_chat_btn.add_css_class("wl-nav-active");
        nav_chat_btn.set_tooltip_text(Some(&format!("{} (Ctrl+1)", s0.nav_chat)));

        let (nav_forza_btn, nav_forza_lbl) = make_nav_btn("🏎", s0.nav_forza, true);
        nav_forza_btn.set_tooltip_text(Some(&format!("{} (Ctrl+2)", s0.nav_forza)));

        let (nav_games_btn, nav_games_lbl) = make_nav_btn("♟", s0.nav_games, false);
        nav_games_btn.set_tooltip_text(Some(&format!("{} (Ctrl+3)", s0.nav_games)));
        let games_alert_dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        games_alert_dot.set_size_request(8, 8);
        games_alert_dot.set_halign(gtk4::Align::End);
        games_alert_dot.set_valign(gtk4::Align::Start);
        games_alert_dot.set_margin_top(4);
        games_alert_dot.set_margin_end(5);
        games_alert_dot.add_css_class("wl-dot-warn");
        games_alert_dot.set_visible(false);
        let nav_games_overlay = gtk4::Overlay::new();
        nav_games_overlay.set_child(Some(&nav_games_btn));
        nav_games_overlay.add_overlay(&games_alert_dot);

        let (nav_files_btn, nav_files_lbl) = make_nav_btn("📁", s0.nav_files, false);
        nav_files_btn.set_tooltip_text(Some(&format!("{} (Ctrl+4)", s0.nav_files)));

        let nav_spacer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        nav_spacer.set_vexpand(true);

        let (nav_settings_btn, nav_settings_lbl) = make_nav_btn("⚙", s0.nav_settings, false);
        nav_settings_btn.set_tooltip_text(Some(&format!("{} (Ctrl+,)", s0.nav_settings)));

        nav_rail.append(&nav_chat_btn);
        nav_rail.append(&nav_forza_btn);
        nav_rail.append(&nav_games_overlay);
        nav_rail.append(&nav_files_btn);
        nav_rail.append(&nav_spacer);
        nav_rail.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        nav_rail.append(&nav_settings_btn);
        body_row.append(&nav_rail);

        // Workspace Stack: isolates "daily" (3-pane Paned) vs "forza" (2-pane Paned)
        // Eliminates the reorder_child_after column-order corruption bug permanently!
        let workspace_stack = gtk4::Stack::new();
        workspace_stack.set_hexpand(true);
        workspace_stack.set_vexpand(true);
        workspace_stack.set_transition_type(gtk4::StackTransitionType::None);

        // --- LEFT PANE (Daily): Top Filter + `+` Modal, Auto-Sizing Channels (40% cap) + Peers (>=60%) ---
        let left_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        left_box.add_css_class("wl-sidebar");
        left_box.set_width_request(MIN_LEFT_PANE_WIDTH as i32);

        let sidebar_top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        let sidebar_filter_entry = gtk4::Entry::builder()
            .placeholder_text(s0.sidebar_filter_placeholder)
            .hexpand(true)
            .build();
        let add_ch_modal_btn = gtk4::Button::with_label("+");
        add_ch_modal_btn.set_size_request(30, 30);
        add_ch_modal_btn.set_tooltip_text(Some(s0.create_channel_title));
        sidebar_top_row.append(&sidebar_filter_entry);
        sidebar_top_row.append(&add_ch_modal_btn);
        left_box.append(&sidebar_top_row);

        let ch_section = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let ch_header = gtk4::Label::new(Some(s0.channels));
        ch_header.set_halign(gtk4::Align::Start);
        let ch_list = gtk4::ListBox::new();
        ch_list.set_selection_mode(gtk4::SelectionMode::None);
        let ch_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(false)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(260)
            .child(&ch_list)
            .build();
        ch_section.append(&ch_header);
        ch_section.append(&ch_scroll);
        left_box.append(&ch_section);
        left_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let peer_section = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        peer_section.set_vexpand(true);
        let peer_lbl = gtk4::Label::new(Some(s0.peers_header));
        peer_lbl.set_halign(gtk4::Align::Start);
        let peer_list = gtk4::ListBox::new();
        peer_list.set_selection_mode(gtk4::SelectionMode::None);
        let peer_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&peer_list)
            .build();
        peer_section.append(&peer_lbl);
        peer_section.append(&peer_scroll);
        left_box.append(&peer_section);

        let cached_channels: Rc<RefCell<Vec<ipc::ChannelInfo>>> = Rc::new(RefCell::new(Vec::new()));
        let cached_peers: Rc<RefCell<Vec<ipc::PeerInfo>>> = Rc::new(RefCell::new(Vec::new()));

        let sync_channels_cap: Rc<dyn Fn()> = {
            let cs = ch_scroll.clone();
            let win_c = window.clone();
            Rc::new(move || {
                let win_h = win_c.height().max(640);
                let avail_sidebar_h = (win_h - 40 - 42 - 20).max(260);
                let max_ch_h = ((avail_sidebar_h as f64 * 0.40) as i32 - 58).max(76);
                cs.set_max_content_height(max_ch_h);
            })
        };

        // --- CENTER CHAT COMPONENT (Reused identically in Daily Chat & Forza Side Chat!) ---
        let center_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        center_box.set_hexpand(true);
        center_box.set_vexpand(true);
        center_box.set_margin_top(6);
        center_box.set_margin_bottom(6);
        center_box.set_margin_start(0);
        center_box.set_margin_end(0);

        let search_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        search_row.set_margin_start(8);
        search_row.set_margin_end(8);
        let chat_title = gtk4::Label::new(Some("#general"));
        chat_title.set_halign(gtk4::Align::Start);
        chat_title.set_hexpand(true);
        chat_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let search_entry = gtk4::Entry::builder()
            .placeholder_text(s0.search_placeholder)
            .width_chars(14)
            .build();
        let search_btn = gtk4::Button::with_label(s0.search);
        search_row.append(&chat_title);
        search_row.append(&search_entry);
        search_row.append(&search_btn);
        center_box.append(&search_row);

        let msg_list = gtk4::ListBox::new();
        msg_list.set_selection_mode(gtk4::SelectionMode::None);
        msg_list.set_margin_start(8);
        msg_list.set_margin_end(10);
        let msg_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&msg_list)
            .build();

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

        let img_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let img_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let img_strip_scroll = gtk4::ScrolledWindow::builder()
            .hexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&img_strip)
            .build();
        let cancel_img_btn = gtk4::Button::with_label(s0.cancel);
        cancel_img_btn.add_css_class("flat");
        cancel_img_btn.add_css_class("wl-danger-btn");
        img_bar.append(&img_strip_scroll);
        img_bar.append(&cancel_img_btn);
        img_bar.set_visible(false);
        center_box.append(&img_bar);

        let composer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        composer_row.add_css_class("wl-composer-dock");
        composer_row.set_valign(gtk4::Align::End);
        let composer_expanded = Rc::new(Cell::new(false));
        let composer_view = gtk4::TextView::new();
        composer_view.buffer().set_enable_undo(true);
        composer_view.set_wrap_mode(gtk4::WrapMode::WordChar);
        composer_view.set_accepts_tab(false);
        composer_view.set_top_margin(6);
        composer_view.set_bottom_margin(6);
        composer_view.set_left_margin(10);
        composer_view.set_right_margin(10);
        composer_view.add_css_class("wl-composer");
        composer_view.set_tooltip_text(Some(s0.composer_placeholder));
        let composer_scroll = gtk4::ScrolledWindow::builder()
            .hexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .min_content_height(34)
            .max_content_height(148)
            .child(&composer_view)
            .build();
        composer_scroll.add_css_class("wl-composer-scroll");
        let composer_expand_btn = gtk4::Button::with_label("⤢");
        composer_expand_btn.add_css_class("flat");
        composer_expand_btn.add_css_class("wl-composer-expand-btn");
        composer_expand_btn.set_halign(gtk4::Align::End);
        composer_expand_btn.set_valign(gtk4::Align::Start);
        composer_expand_btn.set_can_target(true);
        composer_expand_btn.set_tooltip_text(Some(s0.expand_composer));
        composer_expand_btn.set_visible(false);
        let composer_overlay = gtk4::Overlay::new();
        composer_overlay.set_hexpand(true);
        composer_overlay.set_valign(gtk4::Align::End);
        composer_overlay.set_child(Some(&composer_scroll));
        composer_overlay.add_overlay(&composer_expand_btn);

        let img_pick_btn = gtk4::Button::with_label(&format!("+ {}", s0.attach_file));
        img_pick_btn.add_css_class("flat");
        img_pick_btn.add_css_class("wl-composer-btn");
        img_pick_btn.set_size_request(-1, 36);
        img_pick_btn.set_tooltip_text(Some(s0.paste_image_hint));
        img_pick_btn.set_valign(gtk4::Align::End);
        let send_btn = gtk4::Button::with_label(s0.send);
        send_btn.add_css_class("flat");
        send_btn.add_css_class("wl-composer-btn");
        send_btn.add_css_class("wl-composer-send");
        send_btn.set_size_request(72, 36);
        send_btn.set_valign(gtk4::Align::End);
        composer_row.append(&img_pick_btn);
        composer_row.append(&composer_overlay);
        composer_row.append(&send_btn);
        center_box.append(&composer_row);

        let sync_composer_layout: Rc<dyn Fn()> = {
            let cv = composer_view.clone();
            let cs = composer_scroll.clone();
            let co = composer_overlay.clone();
            let cr = composer_row.clone();
            let eb = composer_expand_btn.clone();
            let exp = composer_expanded.clone();
            let cb = center_box.clone();
            let win_c = window.clone();
            let ui_st = ui_state.clone();
            Rc::new(move || {
                let s = Strings::for_pref(ui_st.borrow().language);
                let mut chat_h = cb.height();
                if chat_h < 200 {
                    chat_h = (win_c.height() - 100).max(200);
                }
                let chat_content_h = (chat_h - 46).max(200);
                let auto_max_h = ((chat_content_h as f64 * 0.25) as i32).min(150).max(36);
                let expanded_h = ((chat_content_h as f64 * 0.50) as i32).max(160);
                let buf = cv.buffer();
                let (_, end_iter) = buf.bounds();
                let end_loc = cv.iter_location(&end_iter);
                let text_bottom = end_loc.y() + end_loc.height();
                let vadj_upper = cs.vadjustment().upper();
                let is_multiline = buf.line_count() > 1 || vadj_upper > 42.0 || text_bottom > 26;
                let is_exp = exp.get();
                let show_btn = is_multiline || is_exp;
                eb.set_visible(show_btn);
                cv.set_right_margin(if show_btn { 34 } else { 10 });
                if is_exp {
                    let target_h = (expanded_h - 2).max(158);
                    cs.set_propagate_natural_height(false);
                    cs.set_min_content_height(target_h);
                    cs.set_max_content_height(target_h);
                    cs.set_height_request(target_h);
                    co.set_height_request(target_h);
                    eb.set_label("⤡");
                    eb.set_tooltip_text(Some(s.collapse_composer));
                    cr.queue_resize();
                } else {
                    co.set_height_request(-1);
                    cs.set_height_request(-1);
                    cs.set_propagate_natural_height(true);
                    cs.set_min_content_height(34);
                    cs.set_max_content_height((auto_max_h - 2).max(34));
                    eb.set_label("⤢");
                    eb.set_tooltip_text(Some(s.expand_composer));
                    cr.queue_resize();
                }
            })
        };
        {
            let sync_c = sync_composer_layout.clone();
            let exp_c = composer_expanded.clone();
            composer_expand_btn.connect_clicked(move |_| {
                exp_c.set(!exp_c.get());
                sync_c();
            });
        }
        {
            let sync_c = sync_composer_layout.clone();
            composer_view.buffer().connect_changed(move |_| {
                let sync_idle = sync_c.clone();
                glib::idle_add_local_once(move || sync_idle());
            });
        }
        {
            let sync_c = sync_composer_layout.clone();
            let exp_c = composer_expanded.clone();
            composer_scroll.vadjustment().connect_upper_notify(move |_| {
                if !exp_c.get() {
                    let sync_idle = sync_c.clone();
                    glib::idle_add_local_once(move || sync_idle());
                }
            });
        }
        {
            let sync_c = sync_composer_layout.clone();
            let sync_ch = sync_channels_cap.clone();
            window.connect_notify_local(Some("default-height"), move |_, _| {
                let s1 = sync_c.clone();
                let s2 = sync_ch.clone();
                glib::idle_add_local_once(move || {
                    s1();
                    s2();
                });
            });
        }
        {
            let sync_c = sync_composer_layout.clone();
            let sync_ch = sync_channels_cap.clone();
            window.connect_notify_local(Some("maximized"), move |_, _| {
                let s1 = sync_c.clone();
                let s2 = sync_ch.clone();
                glib::idle_add_local_once(move || {
                    s1();
                    s2();
                });
            });
        }

        // --- DAILY CENTER STACK: Chat / Files / Settings ---
        let daily_center_stack = gtk4::Stack::new();
        daily_center_stack.set_hexpand(true);
        daily_center_stack.set_vexpand(true);
        daily_center_stack.set_width_request(380);
        daily_center_stack.set_transition_type(gtk4::StackTransitionType::None);

        let chat_host_daily = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        chat_host_daily.set_hexpand(true);
        chat_host_daily.set_vexpand(true);
        chat_host_daily.append(&center_box);
        daily_center_stack.add_named(&chat_host_daily, Some("chat"));

        // Files Workspace (Zero dead Share Center placeholders; native FileDialog upload!)
        let files_page_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        files_page_box.set_margin_top(8);
        files_page_box.set_margin_bottom(8);
        files_page_box.set_margin_start(0);
        files_page_box.set_margin_end(0);
        let files_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        files_hdr_row.set_margin_start(10);
        files_hdr_row.set_margin_end(10);
        let files_title = gtk4::Label::new(Some(s0.files_header));
        files_title.set_halign(gtk4::Align::Start);
        files_title.set_hexpand(true);
        let files_pick_btn = gtk4::Button::with_label(s0.pick_file);
        files_pick_btn.add_css_class("suggested-action");
        let files_refresh_btn = gtk4::Button::with_label(s0.refresh);
        files_hdr_row.append(&files_title);
        files_hdr_row.append(&files_pick_btn);
        files_hdr_row.append(&files_refresh_btn);
        files_page_box.append(&files_hdr_row);

        let upload_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        upload_row.set_margin_start(10);
        upload_row.set_margin_end(10);
        let upload_entry = gtk4::Entry::builder()
            .placeholder_text(s0.upload_placeholder)
            .hexpand(true)
            .build();
        let upload_btn = gtk4::Button::with_label(s0.upload);
        upload_row.append(&upload_entry);
        upload_row.append(&upload_btn);
        files_page_box.append(&upload_row);

        let chunk_prog_lbl = gtk4::Label::new(None);
        chunk_prog_lbl.set_halign(gtk4::Align::Start);
        chunk_prog_lbl.set_wrap(true);
        files_page_box.append(&chunk_prog_lbl);

        let file_list = gtk4::ListBox::new();
        file_list.set_selection_mode(gtk4::SelectionMode::None);
        file_list.set_margin_start(10);
        file_list.set_margin_end(10);
        let file_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .child(&file_list)
            .build();
        files_page_box.append(&file_scroll);
        daily_center_stack.add_named(&files_page_box, Some("files"));

        // Settings & Network Workspace (Scrollable, zero clipping)
        let settings_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        settings_tab.set_margin_top(10);
        settings_tab.set_margin_bottom(10);
        settings_tab.set_margin_start(12);
        settings_tab.set_margin_end(12);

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
        let lang_row = gtk4::FlowBox::new();
        lang_row.set_selection_mode(gtk4::SelectionMode::None);
        lang_row.set_max_children_per_line(3);
        let lang_auto_btn = gtk4::Button::with_label(s0.lang_auto);
        let lang_en_btn = gtk4::Button::with_label(s0.lang_en_us);
        let lang_zh_btn = gtk4::Button::with_label(s0.lang_zh_hans);
        lang_row.insert(&lang_auto_btn, -1);
        lang_row.insert(&lang_en_btn, -1);
        lang_row.insert(&lang_zh_btn, -1);

        // Cluster invite output box in Settings (quick inspection + copy)
        let invite_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let invite_out = gtk4::Entry::builder()
            .placeholder_text(s0.invite_output_placeholder)
            .editable(false)
            .hexpand(true)
            .build();
        let copy_invite_settings_btn = gtk4::Button::with_label(s0.copy_invite);
        invite_row.append(&invite_out);
        invite_row.append(&copy_invite_settings_btn);

        // Network Adapters & Diagnostics section inside Settings
        let net_title = gtk4::Label::new(Some(s0.network_header));
        net_title.set_halign(gtk4::Align::Start);
        let net_btns = gtk4::FlowBox::new();
        net_btns.set_selection_mode(gtk4::SelectionMode::None);
        net_btns.set_max_children_per_line(4);
        let ref_ad_btn = gtk4::Button::with_label(s0.refresh);
        let auto_bind_btn = gtk4::Button::with_label(s0.auto_bind);
        let update_ep_btn = gtk4::Button::with_label(s0.update_endpoints);
        let route_diag_btn = gtk4::Button::with_label(s0.diagnose_routes);
        net_btns.insert(&ref_ad_btn, -1);
        net_btns.insert(&auto_bind_btn, -1);
        net_btns.insert(&update_ep_btn, -1);
        net_btns.insert(&route_diag_btn, -1);

        let ad_list = gtk4::ListBox::new();
        ad_list.set_selection_mode(gtk4::SelectionMode::None);

        let route_diag_title = gtk4::Label::new(Some(s0.route_diag_header));
        route_diag_title.set_halign(gtk4::Align::Start);
        let route_diag_lbl = gtk4::Label::new(None);
        route_diag_lbl.set_halign(gtk4::Align::Start);
        route_diag_lbl.set_wrap(true);
        let route_diag_copy_btn = gtk4::Button::with_label(s0.copy_snippet);
        route_diag_copy_btn.set_visible(false);
        let route_diag_json = Rc::new(RefCell::new(String::new()));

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
        let copy_ver_btn = gtk4::Button::with_label(s0.about_copy_version);

        let notif_note_lbl = gtk4::Label::new(Some(s0.settings_notifications_note));
        notif_note_lbl.set_halign(gtk4::Align::Start);
        notif_note_lbl.set_wrap(true);
        let shortcuts_note_lbl = gtk4::Label::new(Some(s0.settings_shortcuts_note));
        shortcuts_note_lbl.set_halign(gtk4::Align::Start);
        shortcuts_note_lbl.set_wrap(true);

        let accent_lbl = gtk4::Label::new(Some(s0.accent_color_header));
        accent_lbl.set_halign(gtk4::Align::Start);
        let accent_presets_row = gtk4::FlowBox::new();
        accent_presets_row.set_selection_mode(gtk4::SelectionMode::None);
        accent_presets_row.set_max_children_per_line(6);
        let accent_custom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let accent_entry = gtk4::Entry::builder()
            .placeholder_text(s0.accent_custom_placeholder)
            .text(&ui_state.borrow().accent_color)
            .width_chars(12)
            .build();
        let accent_apply_btn = gtk4::Button::with_label(s0.accent_apply);
        accent_apply_btn.add_css_class("suggested-action");
        accent_custom_row.append(&accent_entry);
        accent_custom_row.append(&accent_apply_btn);
        for pr in ACCENT_PRESETS {
            let lbl_txt = if ui_state.borrow().language.resolve() == Locale::ZhHans {
                format!("● {}", pr.name_zh)
            } else {
                format!("● {}", pr.name_en)
            };
            let b = gtk4::Button::with_label(&lbl_txt);
            let hex = pr.hex;
            let ui_c = ui_state.clone();
            let ae_c = accent_entry.clone();
            let ac_fn = apply_accent_css.clone();
            b.connect_clicked(move |_| {
                ui_c.borrow_mut().accent_color = hex.to_string();
                ui_c.borrow().save();
                ae_c.set_text(hex);
                ac_fn(hex);
            });
            accent_presets_row.insert(&b, -1);
        }
        {
            let ui_c = ui_state.clone();
            let ae_c = accent_entry.clone();
            let ac_fn = apply_accent_css.clone();
            accent_apply_btn.connect_clicked(move |_| {
                let norm = normalize_accent_hex(ae_c.text().as_str());
                ui_c.borrow_mut().accent_color = norm.clone();
                ui_c.borrow().save();
                ae_c.set_text(&norm);
                ac_fn(&norm);
            });
        }

        let avatar_map: Rc<RefCell<HashMap<Vec<u8>, String>>> = Rc::new(RefCell::new(HashMap::new()));
        let self_avatar_path: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        let avatar_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        avatar_row.set_valign(gtk4::Align::Center);
        let avatar_preview_slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        avatar_preview_slot.set_size_request(44, 44);
        avatar_preview_slot.set_valign(gtk4::Align::Center);
        let avatar_upload_btn = gtk4::Button::with_label(s0.upload_avatar);
        let avatar_reset_btn = gtk4::Button::with_label(s0.reset_avatar);
        avatar_row.append(&avatar_preview_slot);
        avatar_row.append(&avatar_upload_btn);
        avatar_row.append(&avatar_reset_btn);
        {
            let win_av = window.clone();
            let tx_av = cmd_tx.clone();
            avatar_upload_btn.connect_clicked(move |_| {
                let dlg = gtk4::FileDialog::builder().build();
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("Images"));
                for pat in ["*.png", "*.jpg", "*.jpeg", "*.webp", "*.gif", "*.bmp", "*.jxl", "*.heic", "*.heif", "*.avif"] {
                    filter.add_pattern(pat);
                }
                let filters = gio::ListStore::new::<gtk4::FileFilter>();
                filters.append(&filter);
                dlg.set_filters(Some(&filters));
                let tx2 = tx_av.clone();
                dlg.open(Some(&win_av), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res
                        && let Some(p) = file.path()
                    {
                        let _ = tx2.send(DaemonCmd::SetAvatar {
                            local_image_path: p.to_string_lossy().into_owned(),
                        });
                    }
                });
            });
        }
        {
            let tx_av = cmd_tx.clone();
            avatar_reset_btn.connect_clicked(move |_| {
                let _ = tx_av.send(DaemonCmd::SetAvatar {
                    local_image_path: String::new(),
                });
            });
        }

        settings_tab.append(&settings_title);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&name_lbl);
        settings_tab.append(&name_row);
        settings_tab.append(&avatar_row);
        settings_tab.append(&accent_lbl);
        settings_tab.append(&accent_presets_row);
        settings_tab.append(&accent_custom_row);
        settings_tab.append(&lang_lbl);
        settings_tab.append(&lang_row);
        settings_tab.append(&invite_row);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&net_title);
        settings_tab.append(&net_btns);
        settings_tab.append(&ad_list);
        settings_tab.append(&route_diag_title);
        settings_tab.append(&route_diag_lbl);
        settings_tab.append(&route_diag_copy_btn);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&ver_header_lbl);
        settings_tab.append(&gui_ver_lbl);
        settings_tab.append(&core_ver_lbl);
        settings_tab.append(&copy_ver_btn);
        settings_tab.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        settings_tab.append(&notif_note_lbl);
        settings_tab.append(&shortcuts_note_lbl);

        let settings_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&settings_tab)
            .build();
        daily_center_stack.add_named(&settings_scroll, Some("settings"));

        // --- RIGHT INSPECTOR DRAWER (Scrollable, NO duplicate P0 media buttons!) ---
        let inspector_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        inspector_inner.set_margin_top(6);
        inspector_inner.set_margin_bottom(8);
        inspector_inner.set_margin_start(6);
        inspector_inner.set_margin_end(8);

        let voice_title = gtk4::Label::new(Some(s0.voice_header));
        voice_title.set_halign(gtk4::Align::Start);
        let voice_state_lbl = gtk4::Label::new(Some(&format!(
            "{}: {} | {}: {}",
            s0.voice_state_prefix, s0.voice_off, s0.mic_prefix, s0.mic_live
        )));
        voice_state_lbl.set_halign(gtk4::Align::Start);

        let vol_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let vol_lbl = gtk4::Label::new(Some(&format!(
            "{}: {:.0}%",
            s0.master_volume,
            voice_vol_cell.get() * 100.0
        )));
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
        let vad_lbl = gtk4::Label::new(Some(&format!(
            "{}: {:.0} dB",
            s0.vad_threshold,
            voice_vad_cell.get()
        )));
        vad_lbl.set_halign(gtk4::Align::Start);
        vad_lbl.set_hexpand(true);
        let vad_down_btn = gtk4::Button::with_label("-");
        let vad_up_btn = gtk4::Button::with_label("+");
        let ptt_hold_btn = gtk4::Button::with_label(s0.ptt_hold);
        vad_row.append(&vad_lbl);
        vad_row.append(&vad_down_btn);
        vad_row.append(&vad_up_btn);
        vad_row.append(&ptt_hold_btn);

        let vq_flow = gtk4::FlowBox::new();
        vq_flow.set_selection_mode(gtk4::SelectionMode::None);
        vq_flow.set_max_children_per_line(4);
        let vq_32 = gtk4::Button::with_label("[32k]");
        let vq_64 = gtk4::Button::with_label("64k");
        let vq_128 = gtk4::Button::with_label("128k");
        let vq_256 = gtk4::Button::with_label("256k");
        let vq_510 = gtk4::Button::with_label("510k");
        let vq_p16 = gtk4::Button::with_label("PCM16");
        let vq_p24 = gtk4::Button::with_label("PCM24");
        for b in [&vq_32, &vq_64, &vq_128, &vq_256, &vq_510, &vq_p16, &vq_p24] {
            vq_flow.insert(b, -1);
        }

        let peer_mix_title = gtk4::Label::new(Some(s0.peer_mix_header));
        peer_mix_title.set_halign(gtk4::Align::Start);
        let peer_mix_list = gtk4::ListBox::new();
        peer_mix_list.set_selection_mode(gtk4::SelectionMode::None);

        let screen_title = gtk4::Label::new(Some(s0.screen_header));
        screen_title.set_halign(gtk4::Align::Start);
        let screen_state_lbl = gtk4::Label::new(Some(s0.screen_idle));
        screen_state_lbl.set_halign(gtk4::Align::Start);
        screen_state_lbl.set_wrap(true);

        let target_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let target_lbl = gtk4::Label::new(Some(&format!(
            "{}: {}",
            s0.target_prefix, s0.target_all_peers
        )));
        target_lbl.set_halign(gtk4::Align::Start);
        target_lbl.set_hexpand(true);
        target_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let target_cycle_btn = gtk4::Button::with_label(s0.switch_target);
        target_row.append(&target_lbl);
        target_row.append(&target_cycle_btn);

        let br_lbl = gtk4::Label::new(Some(s0.bitrate_label));
        br_lbl.set_halign(gtk4::Align::Start);
        let br_flow = gtk4::FlowBox::new();
        br_flow.set_selection_mode(gtk4::SelectionMode::None);
        br_flow.set_max_children_per_line(4);
        let br_10 = gtk4::Button::with_label("10M");
        let br_25 = gtk4::Button::with_label("25M");
        let br_50 = gtk4::Button::with_label("[50M]");
        let br_80 = gtk4::Button::with_label("80M");
        for b in [&br_10, &br_25, &br_50, &br_80] {
            br_flow.insert(b, -1);
        }

        let fps_lbl = gtk4::Label::new(Some(s0.fps_label));
        fps_lbl.set_halign(gtk4::Align::Start);
        let fps_flow = gtk4::FlowBox::new();
        fps_flow.set_selection_mode(gtk4::SelectionMode::None);
        fps_flow.set_max_children_per_line(3);
        let fps_60 = gtk4::Button::with_label("[60fps]");
        let fps_120 = gtk4::Button::with_label("120fps");
        fps_flow.insert(&fps_60, -1);
        fps_flow.insert(&fps_120, -1);

        let screen_adv_flow = gtk4::FlowBox::new();
        screen_adv_flow.set_selection_mode(gtk4::SelectionMode::None);
        screen_adv_flow.set_max_children_per_line(2);
        let portal_share_btn = gtk4::Button::with_label(s0.share_portal);
        let test_share_btn = gtk4::Button::with_label(s0.share_test);
        let panel_pli_btn = gtk4::Button::with_label(s0.request_pli);
        screen_adv_flow.insert(&portal_share_btn, -1);
        screen_adv_flow.insert(&test_share_btn, -1);
        screen_adv_flow.insert(&panel_pli_btn, -1);

        inspector_inner.append(&voice_title);
        inspector_inner.append(&voice_state_lbl);
        inspector_inner.append(&vol_row);
        inspector_inner.append(&vad_row);
        inspector_inner.append(&vq_flow);
        inspector_inner.append(&peer_mix_title);
        inspector_inner.append(&peer_mix_list);
        inspector_inner.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        inspector_inner.append(&screen_title);
        inspector_inner.append(&screen_state_lbl);
        inspector_inner.append(&target_row);
        inspector_inner.append(&br_lbl);
        inspector_inner.append(&br_flow);
        inspector_inner.append(&fps_lbl);
        inspector_inner.append(&fps_flow);
        inspector_inner.append(&screen_adv_flow);

        let right_inspector = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&inspector_inner)
            .build();
        right_inspector.set_width_request(MIN_RIGHT_PANE_WIDTH as i32);

        // Nested Paned for Daily 3-Pane Resizable Workspace
        let inner_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        inner_paned.set_hexpand(true);
        inner_paned.set_vexpand(true);
        inner_paned.set_shrink_start_child(false);
        inner_paned.set_shrink_end_child(false);
        inner_paned.set_resize_start_child(true);
        inner_paned.set_resize_end_child(false);
        inner_paned.set_start_child(Some(&daily_center_stack));
        inner_paned.set_end_child(Some(&right_inspector));
        right_inspector.set_visible(!right_collapsed_cell.get());

        let outer_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        outer_paned.set_hexpand(true);
        outer_paned.set_vexpand(true);
        outer_paned.set_shrink_start_child(false);
        outer_paned.set_shrink_end_child(false);
        outer_paned.set_resize_start_child(false);
        outer_paned.set_resize_end_child(true);
        outer_paned.set_start_child(Some(&left_box));
        outer_paned.set_end_child(Some(&inner_paned));
        outer_paned.set_position(left_width_cell.get() as i32);
        left_box.set_visible(!left_collapsed_cell.get());

        workspace_stack.add_named(&outer_paned, Some("daily"));

        // --- FORZA COLLABORATIVE 2-PANE WORKSPACE (Native gtk4::Paned, Mirrorable, Full Chat Reuse!) ---
        let forza_state = Rc::new(RefCell::new({
            let mut st = forza_view::ForzaGtkState::default();
            st.auto_reset_enabled = ui_state.borrow().forza_auto_reset;
            st
        }));
        let forza_panel = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        forza_panel.set_hexpand(true);
        forza_panel.set_vexpand(true);
        forza_panel.set_margin_top(6);
        forza_panel.set_margin_bottom(6);
        forza_panel.set_margin_start(6);
        forza_panel.set_margin_end(6);
        forza_panel.set_width_request(560);

        let forza_topbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let forza_car_lbl = gtk4::Label::new(Some("—"));
        forza_car_lbl.set_hexpand(true);
        forza_car_lbl.set_halign(gtk4::Align::Start);
        forza_car_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let fz_udp_btn = gtk4::Button::with_label(s0.forza_udp_start);
        let fz_auto_reset_btn = gtk4::Button::with_label(&if ui_state.borrow().forza_auto_reset {
            format!("● {}", s0.forza_auto_reset)
        } else {
            s0.forza_auto_reset.to_string()
        });
        let forza_pk_btn = gtk4::Button::with_label(s0.forza_dual_pk_view);
        let forza_report_btn = gtk4::Button::with_label(s0.forza_send_report);
        let forza_hud_btn = gtk4::Button::with_label(s0.forza_hud);
        let forza_mirror_btn = gtk4::Button::with_label(&format!("⇄ {}", s0.forza_mirror_chat));
        let (forza_menu_btn, forza_menu_lbl) =
            make_menu_btn(s0.menu_forza, gtk4::ArrowType::Down);
        let forza_badge_lbl = gtk4::Label::new(Some(&format!("○ {}", s0.forza_idle)));
        forza_badge_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        forza_topbar.append(&forza_car_lbl);
        forza_topbar.append(&fz_udp_btn);
        forza_topbar.append(&fz_auto_reset_btn);
        forza_topbar.append(&forza_pk_btn);
        forza_topbar.append(&forza_report_btn);
        forza_topbar.append(&forza_hud_btn);
        forza_topbar.append(&forza_mirror_btn);
        forza_topbar.append(&forza_menu_btn);
        forza_topbar.append(&forza_badge_lbl);
        forza_panel.append(&forza_topbar);

        let forza_dash = forza_view::ForzaGtkDashboard::new(forza_state.clone(), s0);
        forza_panel.append(&forza_dash.root);

        let forza_chat_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        forza_chat_slot.set_hexpand(true);
        forza_chat_slot.set_vexpand(true);
        forza_chat_slot.set_width_request(320);

        let forza_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        forza_paned.set_hexpand(true);
        forza_paned.set_vexpand(true);
        forza_paned.set_shrink_start_child(false);
        forza_paned.set_shrink_end_child(false);
        if ui_state.borrow().forza_chat_mirrored {
            forza_paned.set_start_child(Some(&forza_chat_slot));
            forza_paned.set_end_child(Some(&forza_panel));
        } else {
            forza_paned.set_start_child(Some(&forza_panel));
            forza_paned.set_end_child(Some(&forza_chat_slot));
        }
        workspace_stack.add_named(&forza_paned, Some("forza"));

        // --- GAMES WORKSPACE (FH6-aligned: Left Vector Board + 4-Tab Panel | Right Collapsible Chat!) ---
        let game_target_peer: Rc<RefCell<Option<(Vec<u8>, String)>>> = Rc::new(RefCell::new(None));
        let games_widget = {
            let tx_g = cmd_tx.clone();
            let ch_g = active_channel.clone();
            let send_game_fn: Rc<dyn Fn(ipc::GameActionRequest)> = Rc::new(move |mut req| {
                if req.channel_id.is_empty() {
                    req.channel_id = ch_g.borrow().clone();
                }
                let _ = tx_g.send(DaemonCmd::GameAction(req));
            });
            let peers_cyc = cached_peers.clone();
            let tgt_cyc = game_target_peer.clone();
            let ui_cyc = ui_state.clone();
            let cycle_tgt: Rc<dyn Fn() -> (Vec<u8>, String)> = Rc::new(move || {
                let s = Strings::for_pref(ui_cyc.borrow().language);
                let remote: Vec<(Vec<u8>, String)> = peers_cyc
                    .borrow()
                    .iter()
                    .filter(|p| !p.is_self && p.state == 3)
                    .map(|p| (p.node_id.clone(), p.display_name.clone()))
                    .collect();
                let mut cur = tgt_cyc.borrow_mut();
                if remote.is_empty() {
                    *cur = None;
                    return (Vec::new(), s.game_online_all_channel.to_string());
                }
                let next = match cur.as_ref() {
                    Some((cid, _)) => match remote.iter().position(|(id, _)| id == cid) {
                        Some(i) if i + 1 < remote.len() => Some(remote[i + 1].clone()),
                        _ => None,
                    },
                    None => Some(remote[0].clone()),
                };
                *cur = next.clone();
                next.unwrap_or_else(|| (Vec::new(), s.game_online_all_channel.to_string()))
            });
            let tgt_cur = game_target_peer.clone();
            let ui_cur = ui_state.clone();
            let current_tgt: Rc<dyn Fn() -> (Vec<u8>, String)> = Rc::new(move || {
                let s = Strings::for_pref(ui_cur.borrow().language);
                tgt_cur
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| (Vec::new(), s.game_online_all_channel.to_string()))
            });
            let init_tok = ThemeTokens::from_hex(&ui_state.borrow().accent_color);
            GamesGtkWidget::new(s0, init_tok.accent_rgb, send_game_fn, cycle_tgt, current_tgt)
        };
        workspace_stack.add_named(&games_widget.root_paned, Some("games"));

        body_row.append(&workspace_stack);
        root_box.append(&body_row);

        // =========================================================================
        // 3. FIXED 42px BOTTOM MEDIA & TELEMETRY BAR (Unique P0 Media Controls!)
        // =========================================================================
        root_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let bottom_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        bottom_row.add_css_class("wl-bottombar");

        let voice_join_btn = gtk4::Button::with_label(s0.join_voice);
        let voice_mute_btn = gtk4::Button::with_label(s0.mute);
        let voice_deafen_btn = gtk4::Button::with_label(s0.deafen);
        let screen_share_btn = gtk4::Button::with_label(s0.start_share_short);
        let watch_btn = gtk4::Button::with_label(s0.watch_viewer);
        let (voice_menu_btn, voice_menu_lbl) =
            make_menu_btn(s0.menu_voice, gtk4::ArrowType::Up);
        let (screen_menu_btn, screen_menu_lbl) =
            make_menu_btn(s0.menu_screen, gtk4::ArrowType::Up);

        let telemetry_lbl = gtk4::Label::new(Some(s0.telemetry_idle));
        telemetry_lbl.set_hexpand(true);
        telemetry_lbl.set_halign(gtk4::Align::End);
        telemetry_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let banner_lbl = gtk4::Label::new(None);
        banner_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        banner_lbl.set_max_width_chars(38);

        bottom_row.append(&voice_join_btn);
        bottom_row.append(&voice_mute_btn);
        bottom_row.append(&voice_deafen_btn);
        bottom_row.append(&screen_share_btn);
        bottom_row.append(&watch_btn);
        bottom_row.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
        bottom_row.append(&voice_menu_btn);
        bottom_row.append(&screen_menu_btn);
        bottom_row.append(&telemetry_lbl);
        bottom_row.append(&banner_lbl);
        root_box.append(&bottom_row);

        window.set_content(Some(&root_box));

        // =========================================================================
        // PERSISTENCE HELPERS (Zero Disk Writes While Dragging!)
        // =========================================================================
        let save_all_ui_state = {
            let ui_st = ui_state.clone();
            let ch = active_channel.clone();
            let at_bot = chat_at_bottom.clone();
            let frac = chat_fraction.clone();
            let lw = left_width_cell.clone();
            let lch = left_ch_height_cell.clone();
            let rw = right_width_cell.clone();
            let lc = left_collapsed_cell.clone();
            let rc = right_collapsed_cell.clone();
            let fr = forza_ratio_cell.clone();
            let vv = voice_vol_cell.clone();
            let vad = voice_vad_cell.clone();
            let vq = voice_quality_cell.clone();
            let norm_sz = normal_win_size.clone();
            let win_max = win_maximized_cell.clone();
            let win_ref = window.clone();
            let save_tmr = win_save_timer.clone();
            Rc::new(move || {
                if let Some(src) = save_tmr.borrow_mut().take() {
                    src.remove();
                }
                let is_max = win_ref.is_maximized();
                win_max.set(is_max);
                if !is_max {
                    let (w, h) = (win_ref.width(), win_ref.height());
                    if w >= 640 && h >= 480 {
                        norm_sz.set((w as f32, h as f32));
                    }
                }
                let (nw, nh) = norm_sz.get();
                let mut st = ui_st.borrow_mut();
                st.left_pane_width = lw.get();
                st.left_channels_height = lch.get();
                st.right_pane_width = rw.get();
                st.left_pane_collapsed = lc.get();
                st.right_pane_collapsed = rc.get();
                st.forza_split_ratio = fr.get();
                st.voice_master_volume = vv.get();
                st.voice_vad_threshold_db = vad.get();
                st.voice_quality_preset = vq.borrow().clone();
                st.set_window_state(
                    "gtk4",
                    WindowState {
                        width: nw,
                        height: nh,
                        x: None,
                        y: None,
                        maximized: is_max,
                    },
                );
                st.set_scroll(
                    &ch.borrow(),
                    ChannelScrollState {
                        at_bottom: at_bot.get(),
                        fraction: frac.get(),
                        anchor_event_id: String::new(),
                    },
                );
                st.clamp_layout();
                st.save();
            })
        };

        // Debounced one-shot window geometry persistence (400ms, strictly 0 wakeups when idle).
        let schedule_win_state_save = {
            let ui_st = ui_state.clone();
            let norm_sz = normal_win_size.clone();
            let win_max = win_maximized_cell.clone();
            let save_tmr = win_save_timer.clone();
            Rc::new(move || {
                if let Some(prev) = save_tmr.borrow_mut().take() {
                    prev.remove();
                }
                let ui_c = ui_st.clone();
                let norm_c = norm_sz.clone();
                let max_c = win_max.clone();
                let tmr_c = save_tmr.clone();
                let id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    *tmr_c.borrow_mut() = None;
                    let (nw, nh) = norm_c.get();
                    let mut st = ui_c.borrow_mut();
                    if st.set_window_state(
                        "gtk4",
                        WindowState {
                            width: nw,
                            height: nh,
                            x: None,
                            y: None,
                            maximized: max_c.get(),
                        },
                    ) {
                        st.save();
                    }
                });
                *save_tmr.borrow_mut() = Some(id);
            })
        };
        {
            let norm_sz = normal_win_size.clone();
            let win_max = win_maximized_cell.clone();
            let sched = schedule_win_state_save.clone();
            let on_geom = move |w: &adw::ApplicationWindow| {
                let is_max = w.is_maximized();
                win_max.set(is_max);
                if !is_max {
                    let (ww, wh) = (w.width(), w.height());
                    if ww >= 640 && wh >= 480 {
                        norm_sz.set((ww as f32, wh as f32));
                    }
                }
                sched();
            };
            let g1 = on_geom.clone();
            window.connect_notify_local(Some("default-width"), move |w, _| g1(w));
            let g2 = on_geom.clone();
            window.connect_notify_local(Some("default-height"), move |w, _| g2(w));
            window.connect_notify_local(Some("maximized"), move |w, _| on_geom(w));
        }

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

        // Paned drag tracking — MEMORY ONLY (strictly zero disk writes in position_notify!)
        {
            let lw = left_width_cell.clone();
            let sup = suppress_paned_notify.clone();
            outer_paned.connect_position_notify(move |p| {
                if sup.get() {
                    return;
                }
                let pos = (p.position() as f32).clamp(MIN_LEFT_PANE_WIDTH, MAX_LEFT_PANE_WIDTH);
                lw.set(pos);
            });
        }
        {
            let rw = right_width_cell.clone();
            let sup = suppress_paned_notify.clone();
            inner_paned.connect_position_notify(move |p| {
                if sup.get() {
                    return;
                }
                let total = p.width();
                if total > 400 {
                    let right_w = ((total - p.position()) as f32)
                        .clamp(MIN_RIGHT_PANE_WIDTH, MAX_RIGHT_PANE_WIDTH);
                    rw.set(right_w);
                }
            });
        }
        {
            let fr = forza_ratio_cell.clone();
            let ui_st = ui_state.clone();
            let sup = suppress_paned_notify.clone();
            forza_paned.connect_position_notify(move |p| {
                if sup.get() {
                    return;
                }
                let total = p.width();
                if total > 600 {
                    let raw_ratio = p.position() as f32 / total as f32;
                    let forza_ratio = if ui_st.borrow().forza_chat_mirrored {
                        1.0 - raw_ratio
                    } else {
                        raw_ratio
                    };
                    fr.set(forza_ratio.clamp(MIN_FORZA_SPLIT_RATIO, MAX_FORZA_SPLIT_RATIO));
                }
            });
        }

        // Apply initial right-inspector & Forza split positions once realized
        {
            let ip = inner_paned.clone();
            let fp = forza_paned.clone();
            let rw = right_width_cell.clone();
            let fr = forza_ratio_cell.clone();
            let ui_st = ui_state.clone();
            let sup = suppress_paned_notify.clone();
            glib::idle_add_local_once(move || {
                sup.set(true);
                let total_i = ip.width();
                if total_i > 600 {
                    ip.set_position((total_i as f32 - rw.get()).max(380.0) as i32);
                } else {
                    ip.set_position(720);
                }
                let total_f = fp.width().max(1280);
                let ratio = if ui_st.borrow().forza_chat_mirrored {
                    1.0 - fr.get()
                } else {
                    fr.get()
                };
                fp.set_position((total_f as f32 * ratio) as i32);
                sup.set(false);
            });
        }

        {
            let save_fn = save_all_ui_state.clone();
            window.connect_close_request(move |_| {
                save_fn();
                glib::Propagation::Proceed
            });
        }

        // Helper: Reset sidebar & split sizes
        let reset_layout_fn = {
            let ui_st = ui_state.clone();
            let lw = left_width_cell.clone();
            let lch = left_ch_height_cell.clone();
            let rw = right_width_cell.clone();
            let lc = left_collapsed_cell.clone();
            let rc = right_collapsed_cell.clone();
            let fr = forza_ratio_cell.clone();
            let op = outer_paned.clone();
            let ip = inner_paned.clone();
            let fp = forza_paned.clone();
            let lb = left_box.clone();
            let ri = right_inspector.clone();
            let tlb = toggle_left_btn.clone();
            let trb = toggle_right_btn.clone();
            let f_panel = forza_panel.clone();
            let f_chat = forza_chat_slot.clone();
            let sup = suppress_paned_notify.clone();
            Rc::new(move || {
                sup.set(true);
                {
                    let mut st = ui_st.borrow_mut();
                    st.reset_layout();
                    st.save();
                }
                lw.set(DEFAULT_LEFT_PANE_WIDTH);
                lch.set(DEFAULT_LEFT_CHANNELS_HEIGHT);
                rw.set(DEFAULT_RIGHT_PANE_WIDTH);
                lc.set(false);
                rc.set(false);
                fr.set(DEFAULT_FORZA_SPLIT_RATIO);
                lb.set_visible(true);
                ri.set_visible(true);
                tlb.set_active(true);
                trb.set_active(true);
                op.set_position(DEFAULT_LEFT_PANE_WIDTH as i32);
                let total_i = ip.width().max(900);
                ip.set_position((total_i as f32 - DEFAULT_RIGHT_PANE_WIDTH).max(380.0) as i32);
                fp.set_start_child(gtk4::Widget::NONE);
                fp.set_end_child(gtk4::Widget::NONE);
                fp.set_start_child(Some(&f_panel));
                fp.set_end_child(Some(&f_chat));
                let total_f = fp.width().max(1200);
                fp.set_position((total_f as f32 * DEFAULT_FORZA_SPLIT_RATIO) as i32);
                sup.set(false);
            })
        };

        // =========================================================================
        // WORKSPACE SWITCHING (Cleanly reparents `center_box` between Daily & Forza)
        // =========================================================================
        let switch_workspace = {
            let aw = active_workspace.clone();
            let ws_stack = workspace_stack.clone();
            let daily_stack = daily_center_stack.clone();
            let c_box = center_box.clone();
            let host_daily = chat_host_daily.clone();
            let host_forza = forza_chat_slot.clone();
            let host_games = games_widget.chat_slot.clone();
            let b_chat = nav_chat_btn.clone();
            let b_forza = nav_forza_btn.clone();
            let b_games = nav_games_btn.clone();
            let b_files = nav_files_btn.clone();
            let b_settings = nav_settings_btn.clone();
            let tlb = toggle_left_btn.clone();
            let trb = toggle_right_btn.clone();
            let fs = forza_state.clone();
            let fd = forza_dash.clone();
            let fb = forza_badge_lbl.clone();
            let fc = forza_car_lbl.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let fp = forza_paned.clone();
            let gp = games_widget.root_paned.clone();
            let fr = forza_ratio_cell.clone();
            let sup = suppress_paned_notify.clone();
            let l_box = left_box.clone();
            let r_box = right_inspector.clone();
            let lc_cell = left_collapsed_cell.clone();
            let rc_cell = right_collapsed_cell.clone();
            let at_bot_sw = chat_at_bottom.clone();
            let frac_sw = chat_fraction.clone();
            let repin_sw = re_pinning_bottom.clone();
            let saved_bot_sw = saved_ws_at_bottom.clone();
            let saved_frac_sw = saved_ws_fraction.clone();
            let ms_sw = msg_scroll.clone();
            let win_sw = window.clone();
            let notif_sw = os_notifier.clone();
            Rc::new(move |target: ActiveWorkspace| {
                let prev = aw.get();
                // Strict no-op when re-clicking the already-active workspace: never rebuild or reset scroll!
                if prev == target {
                    return;
                }
                let prev_had_chat = matches!(
                    prev,
                    ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
                );
                if prev_had_chat && ms_sw.is_mapped() {
                    let adj = ms_sw.vadjustment();
                    let max_v = (adj.upper() - adj.page_size()).max(0.0);
                    let is_bot = at_bot_sw.get() || max_v <= 2.0 || adj.value() >= max_v - 24.0;
                    saved_bot_sw.set(is_bot);
                    saved_frac_sw.set(if is_bot || max_v <= 2.0 {
                        1.0
                    } else {
                        (adj.value() / max_v).clamp(0.0, 1.0) as f32
                    });
                }
                repin_sw.set(true);
                aw.set(target);
                for b in [&b_chat, &b_forza, &b_games, &b_files, &b_settings] {
                    b.remove_css_class("wl-nav-active");
                }
                match target {
                    ActiveWorkspace::Chat => b_chat.add_css_class("wl-nav-active"),
                    ActiveWorkspace::Forza => b_forza.add_css_class("wl-nav-active"),
                    ActiveWorkspace::Games => b_games.add_css_class("wl-nav-active"),
                    ActiveWorkspace::Files => b_files.add_css_class("wl-nav-active"),
                    ActiveWorkspace::Settings => b_settings.add_css_class("wl-nav-active"),
                }

                let is_forza = target == ActiveWorkspace::Forza;
                let is_games = target == ActiveWorkspace::Games;
                let is_full_pane = matches!(target, ActiveWorkspace::Settings | ActiveWorkspace::Files);
                tlb.set_visible(!is_forza && !is_games && !is_full_pane);
                trb.set_visible(!is_forza && !is_games && !is_full_pane);
                if is_full_pane {
                    // Full right-pane Settings / Files workspace (hides Channels/Peers & Inspector)
                    l_box.set_visible(false);
                    r_box.set_visible(false);
                } else if !is_forza && !is_games {
                    l_box.set_visible(!lc_cell.get());
                    r_box.set_visible(!rc_cell.get());
                }

                if is_games {
                    if c_box.parent().as_ref() != Some(host_games.upcast_ref::<gtk4::Widget>()) {
                        c_box.unparent();
                        host_games.append(&c_box);
                    }
                    ws_stack.set_visible_child_name("games");
                    let gp_c = gp.clone();
                    glib::idle_add_local_once(move || {
                        let total = gp_c.width();
                        if total > 700 {
                            gp_c.set_position((total - 330).max(520));
                        }
                    });
                    let _ = tx.send(DaemonCmd::GameAction(ipc::GameActionRequest {
                        action: "get_state".into(),
                        channel_id: ch.borrow().clone(),
                        ..Default::default()
                    }));
                } else if is_forza {
                    if c_box.parent().as_ref() != Some(host_forza.upcast_ref::<gtk4::Widget>()) {
                        c_box.unparent();
                        host_forza.append(&c_box);
                    }
                    ws_stack.set_visible_child_name("forza");
                    let fp_c = fp.clone();
                    let fr_c = fr.clone();
                    let u_c = ui_st.clone();
                    let sup_c = sup.clone();
                    glib::idle_add_local_once(move || {
                        let total = fp_c.width();
                        if total > 600 {
                            sup_c.set(true);
                            let ratio = if u_c.borrow().forza_chat_mirrored {
                                1.0 - fr_c.get()
                            } else {
                                fr_c.get()
                            };
                            fp_c.set_position((total as f32 * ratio) as i32);
                            sup_c.set(false);
                        }
                    });
                    if prev != ActiveWorkspace::Forza {
                        let _ = tx.send(DaemonCmd::ForzaAction {
                            action: "get_state".into(),
                            demo_hz: fs.borrow().demo_hz,
                            game_profile: String::new(),
                            use_imperial: None,
                            recording: None,
                            auto_reset: None,
                            primary_driver_id: String::new(),
                            secondary_driver_id: String::new(),
                            car_ordinal: 0,
                            custom_name: String::new(),
                            channel_id: ch.borrow().clone(),
                            udp_ports: vec![],
                        });
                    }
                    let s = Strings::for_pref(ui_st.borrow().language);
                    fd.refresh(&fs.borrow(), s);
                    if fs.borrow().streaming {
                        let u2 = ui_st.clone();
                        fd.ensure_tick_running(&fs, &fb, &fc, move || {
                            Strings::for_pref(u2.borrow().language)
                        });
                    }
                } else {
                    if c_box.parent().as_ref() != Some(host_daily.upcast_ref::<gtk4::Widget>()) {
                        c_box.unparent();
                        host_daily.append(&c_box);
                    }
                    ws_stack.set_visible_child_name("daily");
                    let page = match target {
                        ActiveWorkspace::Chat => "chat",
                        ActiveWorkspace::Files => "files",
                        ActiveWorkspace::Settings => "settings",
                        ActiveWorkspace::Forza | ActiveWorkspace::Games => "chat",
                    };
                    daily_stack.set_visible_child_name(page);
                }

                // Restore exact scroll position instantaneously without animation (no jump to top!)
                let next_has_chat = matches!(
                    target,
                    ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
                );
                let target_bot = saved_bot_sw.get();
                let target_frac = saved_frac_sw.get();
                at_bot_sw.set(target_bot);
                frac_sw.set(target_frac);
                if next_has_chat {
                    if target_bot && win_sw.is_active() {
                        notif_sw.dismiss_channel(&ch.borrow());
                    }
                    let adj_now = ms_sw.vadjustment();
                    let max_now = (adj_now.upper() - adj_now.page_size()).max(0.0);
                    adj_now.set_value(if target_bot {
                        max_now
                    } else {
                        (target_frac as f64 * max_now).clamp(0.0, max_now)
                    });
                    let ms_c = ms_sw.clone();
                    let ab_c = at_bot_sw.clone();
                    let fr_c2 = frac_sw.clone();
                    let rp_c = repin_sw.clone();
                    glib::idle_add_local_once(move || {
                        let adj = ms_c.vadjustment();
                        let mv = (adj.upper() - adj.page_size()).max(0.0);
                        adj.set_value(if target_bot {
                            mv
                        } else {
                            (target_frac as f64 * mv).clamp(0.0, mv)
                        });
                        ab_c.set(target_bot);
                        fr_c2.set(target_frac);
                        rp_c.set(false);
                    });
                } else {
                    let rp_c = repin_sw.clone();
                    glib::idle_add_local_once(move || {
                        rp_c.set(false);
                    });
                }
            })
        };

        {
            let sw = switch_workspace.clone();
            nav_chat_btn.connect_clicked(move |_| sw(ActiveWorkspace::Chat));
        }
        {
            let sw = switch_workspace.clone();
            nav_forza_btn.connect_clicked(move |_| sw(ActiveWorkspace::Forza));
        }
        {
            let sw = switch_workspace.clone();
            nav_games_btn.connect_clicked(move |_| sw(ActiveWorkspace::Games));
        }
        {
            let sw = switch_workspace.clone();
            nav_files_btn.connect_clicked(move |_| sw(ActiveWorkspace::Files));
        }
        {
            let sw = switch_workspace.clone();
            nav_settings_btn.connect_clicked(move |_| sw(ActiveWorkspace::Settings));
        }

        // Left / Right Pane Collapse Toggles
        {
            let lb = left_box.clone();
            let lc = left_collapsed_cell.clone();
            let ui_st = ui_state.clone();
            toggle_left_btn.connect_toggled(move |btn| {
                let show = btn.is_active();
                lb.set_visible(show);
                lc.set(!show);
                let mut st = ui_st.borrow_mut();
                st.left_pane_collapsed = !show;
                st.save();
            });
        }
        {
            let ri = right_inspector.clone();
            let rc = right_collapsed_cell.clone();
            let ui_st = ui_state.clone();
            toggle_right_btn.connect_toggled(move |btn| {
                let show = btn.is_active();
                ri.set_visible(show);
                rc.set(!show);
                let mut st = ui_st.borrow_mut();
                st.right_pane_collapsed = !show;
                st.save();
            });
        }

        // =========================================================================
        // 4. SECONDARY & OVERFLOW POPOVERS (100% Aligned with menu_schema.json v1.1.0)
        // =========================================================================

        // --- B. Peers & Cluster Popover (`trigger.cluster_menu`) ---
        let cl_pop = gtk4::Popover::new();
        let cl_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let cl_dial_btn = gtk4::Button::with_label(s0.dial);
        let cl_add_peer_btn = gtk4::Button::with_label(s0.add_peer);
        let cl_refresh_peers_btn = gtk4::Button::with_label(s0.refresh);
        let cl_new_inv_btn = gtk4::Button::with_label(s0.new_invite);
        let cl_copy_inv_btn = gtk4::Button::with_label(s0.copy_invite);
        let cl_join_btn = gtk4::Button::with_label(s0.join);
        let cl_init_btn = gtk4::Button::with_label(s0.init_cluster);
        cl_init_btn.add_css_class("wl-danger-btn");
        for b in [
            &cl_dial_btn,
            &cl_add_peer_btn,
            &cl_refresh_peers_btn,
            &cl_new_inv_btn,
            &cl_copy_inv_btn,
            &cl_join_btn,
            &cl_init_btn,
        ] {
            b.add_css_class("flat");
            b.set_halign(gtk4::Align::Fill);
        }
        cl_pop_box.append(&cl_dial_btn);
        cl_pop_box.append(&cl_add_peer_btn);
        cl_pop_box.append(&cl_refresh_peers_btn);
        cl_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        cl_pop_box.append(&cl_new_inv_btn);
        cl_pop_box.append(&cl_copy_inv_btn);
        cl_pop_box.append(&cl_join_btn);
        cl_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        cl_pop_box.append(&cl_init_btn);
        cl_pop.set_child(Some(&cl_pop_box));
        cluster_menu_btn.set_popover(Some(&cl_pop));

        {
            let pop = cl_pop.clone();
            let tx = cmd_tx.clone();
            cl_dial_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::ReconnectPeers);
            });
        }
        {
            let pop = cl_pop.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            cl_add_peer_btn.connect_clicked(move |_| {
                pop.popdown();
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                dialogs::prompt_text(
                    &win,
                    s.add_peer,
                    s.add_peer_hint,
                    "64-hex-node-id | peer-name | 10.240.0.2:41820",
                    "",
                    s.confirm_action,
                    s.cancel,
                    move |raw| {
                        let parts: Vec<&str> = raw.split('|').map(|p| p.trim()).collect();
                        if let Some(hex_id) = parts.first()
                            && let Some(nid) = decode_hex(hex_id)
                        {
                            let dname = parts.get(1).copied().unwrap_or("peer").to_string();
                            let eps: Vec<String> = parts
                                .get(2)
                                .map(|s| {
                                    s.split(',')
                                        .map(|e| e.trim().to_string())
                                        .filter(|e| !e.is_empty())
                                        .collect()
                                })
                                .unwrap_or_default();
                            let _ = tx_c.send(DaemonCmd::AddPeer {
                                node_id: nid,
                                display_name: dname,
                                endpoints: eps,
                            });
                        }
                    },
                );
            });
        }
        {
            let pop = cl_pop.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            cl_refresh_peers_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: false,
                });
            });
        }
        {
            let pop = cl_pop.clone();
            let tx = cmd_tx.clone();
            cl_new_inv_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::CreateInvite);
            });
        }
        {
            let pop = cl_pop.clone();
            let inv = last_invite_cell.clone();
            let win = window.clone();
            let bl = banner_lbl.clone();
            let ui_st = ui_state.clone();
            cl_copy_inv_btn.connect_clicked(move |_| {
                pop.popdown();
                let code = inv.borrow().clone();
                if !code.is_empty() {
                    win.clipboard().set_text(&code);
                    bl.set_text(Strings::for_pref(ui_st.borrow().language).invite_copied);
                }
            });
        }
        {
            let inv = last_invite_cell.clone();
            let win = window.clone();
            let bl = banner_lbl.clone();
            let ui_st = ui_state.clone();
            copy_invite_settings_btn.connect_clicked(move |_| {
                let code = inv.borrow().clone();
                if !code.is_empty() {
                    win.clipboard().set_text(&code);
                    bl.set_text(Strings::for_pref(ui_st.borrow().language).invite_copied);
                }
            });
        }
        {
            let pop = cl_pop.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            cl_join_btn.connect_clicked(move |_| {
                pop.popdown();
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                dialogs::prompt_text(
                    &win,
                    s.join,
                    s.invite_paste_placeholder,
                    "wl1:...",
                    "",
                    s.join,
                    s.cancel,
                    move |code| {
                        let _ = tx_c.send(DaemonCmd::JoinCluster { invite: code });
                    },
                );
            });
        }
        {
            let pop = cl_pop.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let init_flag = cluster_initialized_cell.clone();
            cl_init_btn.connect_clicked(move |_| {
                pop.popdown();
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                let _ = init_flag.get();
                dialogs::confirm_danger(
                    &win,
                    s.init_cluster,
                    s.confirm_init_cluster,
                    s.confirm_action,
                    s.cancel,
                    move || {
                        let _ = tx_c.send(DaemonCmd::InitCluster);
                    },
                );
            });
        }

        // --- C. Voice Options Popover (`trigger.voice_menu`) ---
        let voice_pop = gtk4::Popover::new();
        let voice_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let vp_ptt_mode_btn = gtk4::Button::with_label(s0.ptt_mode);
        let vp_ptt_hold_btn = gtk4::Button::with_label(s0.ptt_hold);
        let vp_open_inspector_btn = gtk4::Button::with_label(s0.toggle_right_pane);
        let vp_sync_btn = gtk4::Button::with_label(s0.sync_voice_state);
        for b in [
            &vp_ptt_mode_btn,
            &vp_ptt_hold_btn,
            &vp_open_inspector_btn,
            &vp_sync_btn,
        ] {
            b.add_css_class("flat");
            b.set_halign(gtk4::Align::Fill);
        }
        voice_pop_box.append(&vp_ptt_mode_btn);
        voice_pop_box.append(&vp_ptt_hold_btn);
        voice_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        voice_pop_box.append(&vp_open_inspector_btn);
        voice_pop_box.append(&vp_sync_btn);
        voice_pop.set_child(Some(&voice_pop_box));
        voice_menu_btn.set_popover(Some(&voice_pop));

        // --- D. Screen Share Options Popover (`trigger.screen_menu`) ---
        let screen_pop = gtk4::Popover::new();
        let screen_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let sp_target_btn = gtk4::Button::with_label(s0.switch_target);
        let sp_portal_btn = gtk4::Button::with_label(s0.share_portal);
        let sp_test_btn = gtk4::Button::with_label(s0.share_test);
        let sp_pli_btn = gtk4::Button::with_label(s0.request_pli);
        let sp_sync_btn = gtk4::Button::with_label(s0.sync_screen_state);
        for b in [
            &sp_target_btn,
            &sp_portal_btn,
            &sp_test_btn,
            &sp_pli_btn,
            &sp_sync_btn,
        ] {
            b.add_css_class("flat");
            b.set_halign(gtk4::Align::Fill);
        }
        screen_pop_box.append(&sp_target_btn);
        screen_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        screen_pop_box.append(&sp_portal_btn);
        screen_pop_box.append(&sp_test_btn);
        screen_pop_box.append(&sp_pli_btn);
        screen_pop_box.append(&sp_sync_btn);
        screen_pop.set_child(Some(&screen_pop_box));
        screen_menu_btn.set_popover(Some(&screen_pop));

        // --- E. Forza Controls Popover (`trigger.forza_menu`) ---
        let fz_pop = gtk4::Popover::new();
        let fz_pop_scroll = gtk4::ScrolledWindow::builder()
            .max_content_height(520)
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        let fz_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let fz_demo_btn = gtk4::Button::with_label(s0.forza_demo_single);
        let fz_dual_btn = gtk4::Button::with_label(s0.forza_demo_dual);
        let fz_stop_demo_btn = gtk4::Button::with_label(s0.forza_demo_stop);
        let fz_hz_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        let fz_60_btn = gtk4::Button::with_label("60Hz");
        let fz_120_btn = gtk4::Button::with_label("[120Hz]");
        let fz_144_btn = gtk4::Button::with_label("144Hz");
        let fz_240_btn = gtk4::Button::with_label("240Hz");
        for b in [&fz_60_btn, &fz_120_btn, &fz_144_btn, &fz_240_btn] {
            fz_hz_row.append(b);
        }

        let fz_sel_drivers_btn = gtk4::Button::with_label(s0.forza_drivers_select);
        let fz_auto_follow_btn = gtk4::Button::with_label(&format!("● {}", s0.forza_auto_follow));
        let fz_swap_pk_btn = gtk4::Button::with_label(s0.forza_swap_pk);
        let fz_driver_alias_btn = gtk4::Button::with_label(s0.forza_edit_driver);

        let fz_prof_btn = gtk4::Button::with_label(&format!("{}: AUTO", s0.forza_profile_label));
        let fz_unit_btn = gtk4::Button::with_label(s0.forza_units_metric);
        let fz_rec_btn = gtk4::Button::with_label(s0.forza_csv_record);
        let fz_panel_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        let fz_pm_split = gtk4::Button::with_label(&format!("[{}]", s0.forza_panel_split));
        let fz_pm_map = gtk4::Button::with_label(s0.forza_panel_map);
        let fz_pm_chart = gtk4::Button::with_label(s0.forza_panel_chart);
        let fz_pm_pro = gtk4::Button::with_label(s0.forza_panel_pro);
        for b in [&fz_pm_split, &fz_pm_map, &fz_pm_chart, &fz_pm_pro] {
            fz_panel_row.append(b);
        }
        let fz_hud_cfg_btn = gtk4::Button::with_label(s0.forza_hud_config);

        let fz_udp_ports_btn = gtk4::Button::with_label(s0.forza_udp_ports_label);
        let fz_car_name_btn = gtk4::Button::with_label(s0.forza_edit_car);
        let fz_sync_btn = gtk4::Button::with_label(s0.forza_sync_state);
        let fz_reset_btn = gtk4::Button::with_label(s0.forza_reset_stats);
        fz_reset_btn.add_css_class("wl-danger-btn");

        for b in [
            &fz_demo_btn,
            &fz_dual_btn,
            &fz_stop_demo_btn,
            &fz_sel_drivers_btn,
            &fz_auto_follow_btn,
            &fz_swap_pk_btn,
            &fz_driver_alias_btn,
            &fz_prof_btn,
            &fz_unit_btn,
            &fz_rec_btn,
            &fz_hud_cfg_btn,
            &fz_udp_ports_btn,
            &fz_car_name_btn,
            &fz_sync_btn,
            &fz_reset_btn,
        ] {
            b.add_css_class("flat");
            b.set_halign(gtk4::Align::Fill);
        }

        fz_pop_box.append(&fz_demo_btn);
        fz_pop_box.append(&fz_dual_btn);
        fz_pop_box.append(&fz_stop_demo_btn);
        fz_pop_box.append(&fz_hz_row);
        fz_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        fz_pop_box.append(&fz_sel_drivers_btn);
        fz_pop_box.append(&fz_auto_follow_btn);
        fz_pop_box.append(&fz_swap_pk_btn);
        fz_pop_box.append(&fz_driver_alias_btn);
        fz_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        fz_pop_box.append(&fz_prof_btn);
        fz_pop_box.append(&fz_unit_btn);
        fz_pop_box.append(&fz_rec_btn);
        fz_pop_box.append(&fz_panel_row);
        fz_pop_box.append(&fz_hud_cfg_btn);
        fz_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        fz_pop_box.append(&fz_udp_ports_btn);
        fz_pop_box.append(&fz_car_name_btn);
        fz_pop_box.append(&fz_sync_btn);
        fz_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        fz_pop_box.append(&fz_reset_btn);
        fz_pop_scroll.set_child(Some(&fz_pop_box));
        fz_pop.set_child(Some(&fz_pop_scroll));
        forza_menu_btn.set_popover(Some(&fz_pop));

        // --- F. Overflow "More ⋯" Popover (`trigger.more_menu`) ---
        let more_pop = gtk4::Popover::new();
        let more_pop_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let mo_name_btn = gtk4::Button::with_label(s0.display_name_label);
        let mo_lang_btn = gtk4::Button::with_label(s0.language_label);
        let mo_reset_layout_btn = gtk4::Button::with_label(s0.reset_layout);
        let mo_settings_btn = gtk4::Button::with_label(s0.settings_header);
        let mo_about_btn = gtk4::Button::with_label(s0.about_copy_version);
        let mo_ref_ad_btn = gtk4::Button::with_label(s0.network_header);
        let mo_auto_bind_btn = gtk4::Button::with_label(s0.auto_bind);
        let mo_update_ep_btn = gtk4::Button::with_label(s0.update_endpoints);
        let mo_diag_btn = gtk4::Button::with_label(s0.diagnose_routes);
        let mo_copy_sb_btn = gtk4::Button::with_label(s0.copy_snippet);
        mo_copy_sb_btn.set_visible(false);
        let mo_refresh_btn = gtk4::Button::with_label(&format!("{} (F5)", s0.refresh));
        let mo_reconnect_btn = gtk4::Button::with_label(s0.reconnect);
        for b in [
            &mo_name_btn,
            &mo_lang_btn,
            &mo_reset_layout_btn,
            &mo_settings_btn,
            &mo_about_btn,
            &mo_ref_ad_btn,
            &mo_auto_bind_btn,
            &mo_update_ep_btn,
            &mo_diag_btn,
            &mo_copy_sb_btn,
            &mo_refresh_btn,
            &mo_reconnect_btn,
        ] {
            b.add_css_class("flat");
            b.set_halign(gtk4::Align::Fill);
        }
        more_pop_box.append(&mo_name_btn);
        more_pop_box.append(&mo_lang_btn);
        more_pop_box.append(&mo_reset_layout_btn);
        more_pop_box.append(&mo_settings_btn);
        more_pop_box.append(&mo_about_btn);
        more_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        more_pop_box.append(&mo_ref_ad_btn);
        more_pop_box.append(&mo_auto_bind_btn);
        more_pop_box.append(&mo_update_ep_btn);
        more_pop_box.append(&mo_diag_btn);
        more_pop_box.append(&mo_copy_sb_btn);
        more_pop_box.append(&mo_refresh_btn);
        more_pop_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        more_pop_box.append(&mo_reconnect_btn);
        more_pop.set_child(Some(&more_pop_box));
        more_menu_btn.set_popover(Some(&more_pop));

        // =========================================================================
        // 5. SIGNAL WIRING (Voice, Screen, Forza, Overflow, Chat, Shortcuts)
        // =========================================================================

        // Helper: Copy version info
        let copy_version_fn = {
            let win = window.clone();
            let dv = daemon_version_cell.clone();
            let bl = banner_lbl.clone();
            let ui_st = ui_state.clone();
            Rc::new(move || {
                let s = Strings::for_pref(ui_st.borrow().language);
                let core_v = dv.borrow().clone();
                let info = format!(
                    "WireLoom GTK4 Wayland v{} ({}) | wireloomd {}",
                    UI_BUILD_VERSION,
                    UI_GIT_SHA,
                    if core_v.is_empty() { s.not_connected } else { &core_v }
                );
                win.clipboard().set_text(&info);
                bl.set_text(s.version_copied);
            })
        };
        {
            let f = copy_version_fn.clone();
            copy_ver_btn.connect_clicked(move |_| f());
        }
        {
            let pop = more_pop.clone();
            let f = copy_version_fn.clone();
            mo_about_btn.connect_clicked(move |_| {
                pop.popdown();
                f();
            });
        }

        // Helper: Update Advertised Endpoints prompt
        let prompt_update_endpoints = {
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            Rc::new(move || {
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                dialogs::prompt_text(
                    &win,
                    s.update_endpoints,
                    s.update_endpoints_hint,
                    "10.240.0.1:41820, 192.168.1.10:41820",
                    "",
                    s.confirm_action,
                    s.cancel,
                    move |raw| {
                        let eps: Vec<String> = raw
                            .split(',')
                            .map(|e| e.trim().to_string())
                            .filter(|e| !e.is_empty())
                            .collect();
                        if !eps.is_empty() {
                            let _ = tx_c.send(DaemonCmd::UpdateLocalEndpoints { endpoints: eps });
                        }
                    },
                );
            })
        };
        {
            let f = prompt_update_endpoints.clone();
            update_ep_btn.connect_clicked(move |_| f());
        }
        {
            let pop = more_pop.clone();
            let f = prompt_update_endpoints.clone();
            mo_update_ep_btn.connect_clicked(move |_| {
                pop.popdown();
                f();
            });
        }

        // Overflow menu actions
        {
            let pop = more_pop.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ne = name_entry.clone();
            mo_name_btn.connect_clicked(move |_| {
                pop.popdown();
                let s = Strings::for_pref(ui_st.borrow().language);
                let cur = ne.text().to_string();
                let tx_c = tx.clone();
                dialogs::prompt_text(
                    &win,
                    s.display_name_label,
                    s.display_name_placeholder,
                    s.display_name_placeholder,
                    &cur,
                    s.save_display_name,
                    s.cancel,
                    move |name| {
                        let _ = tx_c.send(DaemonCmd::SetDisplayName { display_name: name });
                    },
                );
            });
        }
        {
            let pop = more_pop.clone();
            let sw = switch_workspace.clone();
            mo_settings_btn.connect_clicked(move |_| {
                pop.popdown();
                sw(ActiveWorkspace::Settings);
            });
        }
        {
            let pop = more_pop.clone();
            let rfn = reset_layout_fn.clone();
            mo_reset_layout_btn.connect_clicked(move |_| {
                pop.popdown();
                rfn();
            });
        }
        {
            let pop = more_pop.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            mo_ref_ad_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: true,
                });
            });
        }
        {
            let pop = more_pop.clone();
            let tx = cmd_tx.clone();
            mo_auto_bind_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::SelectBindAdapter(String::new()));
            });
        }
        {
            let pop = more_pop.clone();
            let tx = cmd_tx.clone();
            mo_diag_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::DiagnoseRoutes);
            });
        }
        {
            let pop = more_pop.clone();
            let json = route_diag_json.clone();
            let win = window.clone();
            let bl = banner_lbl.clone();
            let ui_st = ui_state.clone();
            mo_copy_sb_btn.connect_clicked(move |_| {
                pop.popdown();
                let txt = json.borrow().clone();
                if !txt.is_empty() {
                    win.clipboard().set_text(&txt);
                    bl.set_text(Strings::for_pref(ui_st.borrow().language).text_copied);
                }
            });
        }
        {
            let pop = more_pop.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            mo_refresh_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::Refresh {
                    channel_id: ch.borrow().clone(),
                    search_query: se.text().to_string(),
                    refresh_adapters: false,
                });
            });
        }
        {
            let pop = more_pop.clone();
            let tx = cmd_tx.clone();
            mo_reconnect_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::Reconnect);
            });
        }

        // Route diagnostics buttons in Settings
        {
            let tx = cmd_tx.clone();
            route_diag_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::DiagnoseRoutes);
            });
        }
        {
            let json = route_diag_json.clone();
            let win = window.clone();
            let bl = banner_lbl.clone();
            let ui_st = ui_state.clone();
            route_diag_copy_btn.connect_clicked(move |_| {
                let txt = json.borrow().clone();
                if !txt.is_empty() {
                    win.clipboard().set_text(&txt);
                    bl.set_text(Strings::for_pref(ui_st.borrow().language).text_copied);
                }
            });
        }

        // Helper: update jump FAB & sticky date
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

        let last_vadj_page = Rc::new(Cell::new(0.0f64));
        let last_vadj_upper = Rc::new(Cell::new(0.0f64));
        let programmatic_bottom_until: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

        let update_sticky_date = {
            let ms_vis = msg_scroll.clone();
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
            let ws_ref = active_workspace.clone();
            let repin = re_pinning_bottom.clone();
            let lp = last_vadj_page.clone();
            let lu = last_vadj_upper.clone();
            let prog_guard = programmatic_bottom_until.clone();
            Rc::new(move || {
                if repin.get() || !ms_vis.is_mapped() || adj.page_size() <= 2.0 {
                    return;
                }
                let upper = adj.upper();
                let page = adj.page_size();
                let val = adj.value();
                let geom_changed = (page - lp.get()).abs() > 1.5 || (upper - lu.get()).abs() > 1.5;
                lp.set(page);
                lu.set(upper);
                let max_scroll = (upper - page).max(0.0);
                if let Some(until) = prog_guard.get() {
                    if Instant::now() < until {
                        if max_scroll > 2.0 && val < max_scroll - 24.0 {
                            repin.set(true);
                            adj.set_value(max_scroll);
                            repin.set(false);
                        } else {
                            prog_guard.set(None);
                        }
                        at_bot.set(true);
                        frac.set(1.0);
                        unread.set(0);
                        lbl.set_visible(false);
                        upd_fab();
                        return;
                    } else {
                        prog_guard.set(None);
                    }
                }
                if geom_changed && at_bot.get() && (val - max_scroll).abs() > 1.5 {
                    repin.set(true);
                    adj.set_value(max_scroll);
                    repin.set(false);
                    unread.set(0);
                    lbl.set_visible(false);
                    upd_fab();
                    return;
                }
                let is_bot = max_scroll <= 2.0 || val >= max_scroll - 24.0;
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
                    let chat_vis = matches!(
                        ws_ref.get(),
                        ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
                    );
                    if became_bot && win_ref.is_active() && chat_vis {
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

        {
            let notif = os_notifier.clone();
            let ch_ref = active_channel.clone();
            let at_bot = chat_at_bottom.clone();
            let ws_ref = active_workspace.clone();
            window.connect_is_active_notify(move |win| {
                let chat_vis = matches!(
                    ws_ref.get(),
                    ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
                );
                if win.is_active() && at_bot.get() && chat_vis {
                    notif.dismiss_channel(&ch_ref.borrow());
                }
            });
        }

        let jump_bottom_fn = {
            let ms = msg_scroll.clone();
            let adj = msg_scroll.vadjustment();
            let at_bot = chat_at_bottom.clone();
            let frac = chat_fraction.clone();
            let unread = unread_below.clone();
            let fab = jump_fab.clone();
            let date_lbl = sticky_date_lbl.clone();
            let repin = re_pinning_bottom.clone();
            let prog_guard = programmatic_bottom_until.clone();
            let notif = os_notifier.clone();
            let ch_ref = active_channel.clone();
            let win_ref = window.clone();
            let ws_ref = active_workspace.clone();
            Rc::new(move || {
                // Optimistic immediate UI update so the jump button hides on the very first click.
                at_bot.set(true);
                frac.set(1.0);
                unread.set(0);
                fab.set_visible(false);
                date_lbl.set_visible(false);
                prog_guard.set(Some(Instant::now() + Duration::from_millis(280)));

                // Halt any active kinetic deceleration and snap cleanly to bottom.
                repin.set(true);
                let was_kinetic = ms.is_kinetic_scrolling();
                if was_kinetic {
                    ms.set_kinetic_scrolling(false);
                }
                let max_val = (adj.upper() - adj.page_size()).max(0.0);
                adj.set_value(max_val);
                if was_kinetic {
                    ms.set_kinetic_scrolling(true);
                }
                repin.set(false);

                let chat_vis = matches!(
                    ws_ref.get(),
                    ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
                );
                if win_ref.is_active() && chat_vis {
                    notif.dismiss_channel(&ch_ref.borrow());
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
            })
        };
        {
            let f = jump_bottom_fn.clone();
            jump_fab.connect_clicked(move |_| f());
        }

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

        // =========================================================================
        // COMPLETE LIVE LANGUAGE UPDATER (Zero missed widgets!)
        // =========================================================================
        let apply_language_labels = {
            let ui_st = ui_state.clone();
            let ch = active_channel.clone();
            let edit_tgt = editing_target.clone();
            let v_act = voice_active_cell.clone();
            let v_mut = voice_muted_cell.clone();
            let v_deaf = voice_deafened_cell.clone();
            let v_ptt = voice_ptt_mode_cell.clone();
            let v_vol = voice_vol_cell.clone();
            let v_vad = voice_vad_cell.clone();
            let s_shr = screen_sharing_cell.clone();
            let s_wat = screen_watching_cell.clone();
            let s_tgt = share_target_peer.clone();
            let fs = forza_state.clone();
            let fd = forza_dash.clone();
            let dv = daemon_version_cell.clone();
            let avatar_upload_btn = avatar_upload_btn.clone();
            let avatar_reset_btn = avatar_reset_btn.clone();
            let nav_chat_btn = nav_chat_btn.clone();
            let nav_forza_btn = nav_forza_btn.clone();
            let nav_games_btn = nav_games_btn.clone();
            let nav_files_btn = nav_files_btn.clone();
            let nav_settings_btn = nav_settings_btn.clone();
            let nav_chat_lbl = nav_chat_lbl.clone();
            let nav_forza_lbl = nav_forza_lbl.clone();
            let nav_games_lbl = nav_games_lbl.clone();
            let nav_files_lbl = nav_files_lbl.clone();
            let nav_settings_lbl = nav_settings_lbl.clone();
            let toggle_left_btn = toggle_left_btn.clone();
            let toggle_right_btn = toggle_right_btn.clone();
            let cluster_menu_lbl = cluster_menu_lbl.clone();
            let more_menu_btn = more_menu_btn.clone();
            let voice_menu_lbl = voice_menu_lbl.clone();
            let screen_menu_lbl = screen_menu_lbl.clone();
            let forza_menu_lbl = forza_menu_lbl.clone();
            let ch_header = ch_header.clone();
            let sidebar_filter_entry = sidebar_filter_entry.clone();
            let add_ch_modal_btn = add_ch_modal_btn.clone();
            let peer_lbl = peer_lbl.clone();
            let chat_title = chat_title.clone();
            let search_entry = search_entry.clone();
            let search_btn = search_btn.clone();
            let cancel_edit_btn = cancel_edit_btn.clone();
            let cancel_reply_btn = cancel_reply_btn.clone();
            let composer_view = composer_view.clone();
            let img_pick_btn = img_pick_btn.clone();
            let send_btn = send_btn.clone();
            let files_title = files_title.clone();
            let files_pick_btn = files_pick_btn.clone();
            let files_refresh_btn = files_refresh_btn.clone();
            let upload_entry = upload_entry.clone();
            let upload_btn = upload_btn.clone();
            let voice_title = voice_title.clone();
            let voice_state_lbl = voice_state_lbl.clone();
            let vol_lbl = vol_lbl.clone();
            let vad_lbl = vad_lbl.clone();
            let ptt_mode_btn = ptt_mode_btn.clone();
            let ptt_hold_btn = ptt_hold_btn.clone();
            let peer_mix_title = peer_mix_title.clone();
            let screen_title = screen_title.clone();
            let target_lbl = target_lbl.clone();
            let target_cycle_btn = target_cycle_btn.clone();
            let br_lbl = br_lbl.clone();
            let fps_lbl = fps_lbl.clone();
            let portal_share_btn = portal_share_btn.clone();
            let test_share_btn = test_share_btn.clone();
            let panel_pli_btn = panel_pli_btn.clone();
            let net_title = net_title.clone();
            let ref_ad_btn = ref_ad_btn.clone();
            let auto_bind_btn = auto_bind_btn.clone();
            let update_ep_btn = update_ep_btn.clone();
            let route_diag_title = route_diag_title.clone();
            let route_diag_btn = route_diag_btn.clone();
            let route_diag_copy_btn = route_diag_copy_btn.clone();
            let settings_title = settings_title.clone();
            let name_lbl = name_lbl.clone();
            let name_entry = name_entry.clone();
            let name_save_btn = name_save_btn.clone();
            let invite_out = invite_out.clone();
            let copy_invite_settings_btn = copy_invite_settings_btn.clone();
            let lang_lbl = lang_lbl.clone();
            let lang_auto_btn = lang_auto_btn.clone();
            let lang_en_btn = lang_en_btn.clone();
            let lang_zh_btn = lang_zh_btn.clone();
            let ver_header_lbl = ver_header_lbl.clone();
            let gui_ver_lbl = gui_ver_lbl.clone();
            let core_ver_lbl = core_ver_lbl.clone();
            let copy_ver_btn = copy_ver_btn.clone();
            let notif_note_lbl = notif_note_lbl.clone();
            let shortcuts_note_lbl = shortcuts_note_lbl.clone();
            let voice_join_btn = voice_join_btn.clone();
            let voice_mute_btn = voice_mute_btn.clone();
            let voice_deafen_btn = voice_deafen_btn.clone();
            let screen_share_btn = screen_share_btn.clone();
            let watch_btn = watch_btn.clone();
            // Popover buttons
            let cl_dial_btn = cl_dial_btn.clone();
            let cl_add_peer_btn = cl_add_peer_btn.clone();
            let cl_refresh_peers_btn = cl_refresh_peers_btn.clone();
            let cl_new_inv_btn = cl_new_inv_btn.clone();
            let cl_copy_inv_btn = cl_copy_inv_btn.clone();
            let cl_join_btn = cl_join_btn.clone();
            let cl_init_btn = cl_init_btn.clone();
            let vp_ptt_mode_btn = vp_ptt_mode_btn.clone();
            let vp_ptt_hold_btn = vp_ptt_hold_btn.clone();
            let vp_open_inspector_btn = vp_open_inspector_btn.clone();
            let vp_sync_btn = vp_sync_btn.clone();
            let sp_target_btn = sp_target_btn.clone();
            let sp_portal_btn = sp_portal_btn.clone();
            let sp_test_btn = sp_test_btn.clone();
            let sp_pli_btn = sp_pli_btn.clone();
            let sp_sync_btn = sp_sync_btn.clone();
            let mo_name_btn = mo_name_btn.clone();
            let mo_lang_btn = mo_lang_btn.clone();
            let mo_reset_layout_btn = mo_reset_layout_btn.clone();
            let mo_settings_btn = mo_settings_btn.clone();
            let mo_about_btn = mo_about_btn.clone();
            let mo_ref_ad_btn = mo_ref_ad_btn.clone();
            let mo_auto_bind_btn = mo_auto_bind_btn.clone();
            let mo_update_ep_btn = mo_update_ep_btn.clone();
            let mo_diag_btn = mo_diag_btn.clone();
            let mo_copy_sb_btn = mo_copy_sb_btn.clone();
            let mo_refresh_btn = mo_refresh_btn.clone();
            let mo_reconnect_btn = mo_reconnect_btn.clone();
            // Forza buttons
            let fz_udp_btn = fz_udp_btn.clone();
            let fz_auto_reset_btn = fz_auto_reset_btn.clone();
            let forza_pk_btn = forza_pk_btn.clone();
            let forza_report_btn = forza_report_btn.clone();
            let forza_hud_btn = forza_hud_btn.clone();
            let forza_mirror_btn = forza_mirror_btn.clone();
            let fz_demo_btn = fz_demo_btn.clone();
            let fz_dual_btn = fz_dual_btn.clone();
            let fz_stop_demo_btn = fz_stop_demo_btn.clone();
            let fz_sel_drivers_btn = fz_sel_drivers_btn.clone();
            let fz_auto_follow_btn = fz_auto_follow_btn.clone();
            let fz_swap_pk_btn = fz_swap_pk_btn.clone();
            let fz_driver_alias_btn = fz_driver_alias_btn.clone();
            let fz_prof_btn = fz_prof_btn.clone();
            let fz_unit_btn = fz_unit_btn.clone();
            let fz_rec_btn = fz_rec_btn.clone();
            let fz_pm_split = fz_pm_split.clone();
            let fz_pm_map = fz_pm_map.clone();
            let fz_pm_chart = fz_pm_chart.clone();
            let fz_pm_pro = fz_pm_pro.clone();
            let fz_hud_cfg_btn = fz_hud_cfg_btn.clone();
            let fz_udp_ports_btn = fz_udp_ports_btn.clone();
            let fz_car_name_btn = fz_car_name_btn.clone();
            let fz_sync_btn = fz_sync_btn.clone();
            let fz_reset_btn = fz_reset_btn.clone();
            let upd_sticky = update_sticky_date.clone();

            Rc::new(move || {
                let pref = ui_st.borrow().language;
                let s = Strings::for_pref(pref);

                nav_chat_btn.set_tooltip_text(Some(&format!("{} (Ctrl+1)", s.nav_chat)));
                nav_forza_btn.set_tooltip_text(Some(&format!("{} (Ctrl+2)", s.nav_forza)));
                nav_games_btn.set_tooltip_text(Some(s.nav_games));
                nav_files_btn.set_tooltip_text(Some(&format!("{} (Ctrl+3)", s.nav_files)));
                nav_settings_btn.set_tooltip_text(Some(&format!("{} (Ctrl+,)", s.nav_settings)));
                nav_chat_lbl.set_text(s.nav_chat);
                nav_forza_lbl.set_text(s.nav_forza);
                nav_games_lbl.set_text(s.nav_games);
                nav_files_lbl.set_text(s.nav_files);
                nav_settings_lbl.set_text(s.nav_settings);
                toggle_left_btn.set_tooltip_text(Some(s.toggle_left_pane));
                toggle_right_btn.set_tooltip_text(Some(s.toggle_right_pane));
                cluster_menu_lbl.set_text(&format!("{} ▾", s.menu_cluster));
                more_menu_btn.set_tooltip_text(Some(s.menu_more));
                voice_menu_lbl.set_text(&format!("{} ▾", s.menu_voice));
                screen_menu_lbl.set_text(&format!("{} ▾", s.menu_screen));
                forza_menu_lbl.set_text(&format!("{} ▾", s.menu_forza));

                ch_header.set_text(s.channels);
                sidebar_filter_entry.set_placeholder_text(Some(s.sidebar_filter_placeholder));
                add_ch_modal_btn.set_tooltip_text(Some(s.create_channel_title));
                peer_lbl.set_text(s.peers_header);
                search_entry.set_placeholder_text(Some(s.search_placeholder));
                search_btn.set_label(s.search);
                cancel_edit_btn.set_label(s.cancel_edit);
                cancel_reply_btn.set_label(s.cancel_reply);
                composer_view.set_tooltip_text(Some(s.composer_placeholder));
                img_pick_btn.set_tooltip_text(Some(s.paste_image_hint));
                send_btn.set_label(if edit_tgt.borrow().is_some() {
                    s.save
                } else {
                    s.send
                });

                files_title.set_text(s.files_header);
                files_pick_btn.set_label(s.pick_file);
                files_refresh_btn.set_label(s.refresh);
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
                vol_lbl.set_text(&format!("{}: {:.0}%", s.master_volume, v_vol.get() * 100.0));
                vad_lbl.set_text(&format!("{}: {:.0} dB", s.vad_threshold, v_vad.get()));
                let ptt_lbl = if v_ptt.get() {
                    format!("● {}", s.ptt_mode)
                } else {
                    s.ptt_mode.to_string()
                };
                ptt_mode_btn.set_label(&ptt_lbl);
                vp_ptt_mode_btn.set_label(&ptt_lbl);
                ptt_hold_btn.set_label(s.ptt_hold);
                vp_ptt_hold_btn.set_label(s.ptt_hold);
                ptt_hold_btn.set_visible(v_ptt.get());
                vp_ptt_hold_btn.set_visible(v_ptt.get());
                peer_mix_title.set_text(s.peer_mix_header);

                voice_join_btn.set_label(&if v_act.get() {
                    format!("● {}", s.leave_voice)
                } else {
                    s.join_voice.to_string()
                });
                voice_mute_btn.set_label(&if v_mut.get() {
                    format!("🔇 {}", s.unmute)
                } else {
                    s.mute.to_string()
                });
                voice_deafen_btn.set_label(&if v_deaf.get() {
                    format!("🔇 {}", s.undeafen)
                } else {
                    s.deafen.to_string()
                });

                screen_title.set_text(s.screen_header);
                let tgt_name = s_tgt
                    .borrow()
                    .as_ref()
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(s.target_all_peers)
                    .to_string();
                target_lbl.set_text(&format!("{}: {tgt_name}", s.target_prefix));
                target_cycle_btn.set_label(s.switch_target);
                br_lbl.set_text(s.bitrate_label);
                fps_lbl.set_text(s.fps_label);
                portal_share_btn.set_label(s.share_portal);
                test_share_btn.set_label(s.share_test);
                panel_pli_btn.set_label(s.request_pli);

                screen_share_btn.set_label(&if s_shr.get() {
                    format!("■ {}", s.stop_share_short)
                } else {
                    s.start_share_short.to_string()
                });
                watch_btn.set_label(&if s_wat.get() {
                    format!("■ {}", s.stop_watching)
                } else {
                    s.watch_viewer.to_string()
                });

                net_title.set_text(s.network_header);
                ref_ad_btn.set_label(s.refresh);
                auto_bind_btn.set_label(s.auto_bind);
                update_ep_btn.set_label(s.update_endpoints);
                route_diag_title.set_text(s.route_diag_header);
                route_diag_btn.set_label(s.diagnose_routes);
                route_diag_copy_btn.set_label(s.copy_snippet);

                settings_title.set_text(s.settings_header);
                name_lbl.set_text(s.display_name_label);
                name_entry.set_placeholder_text(Some(s.display_name_placeholder));
                name_save_btn.set_label(s.save_display_name);
                invite_out.set_placeholder_text(Some(s.invite_output_placeholder));
                copy_invite_settings_btn.set_label(s.copy_invite);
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
                ver_header_lbl.set_text(s.version_header);
                gui_ver_lbl.set_text(&format!(
                    "{}: GTK4 Wayland · v{} ({})",
                    s.gui_version_label, UI_BUILD_VERSION, UI_GIT_SHA
                ));
                let cv = dv.borrow().clone();
                core_ver_lbl.set_text(&format!(
                    "{}: {}",
                    s.core_version_label,
                    if cv.is_empty() {
                        s.not_connected.to_string()
                    } else {
                        format!("wireloomd v{cv}")
                    }
                ));
                copy_ver_btn.set_label(s.about_copy_version);
                notif_note_lbl.set_text(s.settings_notifications_note);
                shortcuts_note_lbl.set_text(s.settings_shortcuts_note);

                // Popover labels
                cl_dial_btn.set_label(s.dial);
                cl_add_peer_btn.set_label(s.add_peer);
                cl_refresh_peers_btn.set_label(s.refresh);
                cl_new_inv_btn.set_label(s.new_invite);
                cl_copy_inv_btn.set_label(s.copy_invite);
                cl_join_btn.set_label(s.join);
                cl_init_btn.set_label(s.init_cluster);

                vp_open_inspector_btn.set_label(s.toggle_right_pane);
                vp_sync_btn.set_label(s.sync_voice_state);
                sp_target_btn.set_label(s.switch_target);
                sp_portal_btn.set_label(s.share_portal);
                sp_test_btn.set_label(s.share_test);
                sp_pli_btn.set_label(s.request_pli);
                sp_sync_btn.set_label(s.sync_screen_state);

                mo_name_btn.set_label(s.display_name_label);
                mo_lang_btn.set_label(s.language_label);
                mo_reset_layout_btn.set_label(s.reset_layout);
                mo_settings_btn.set_label(s.settings_header);
                mo_about_btn.set_label(s.about_copy_version);
                mo_ref_ad_btn.set_label(s.network_header);
                mo_auto_bind_btn.set_label(s.auto_bind);
                mo_update_ep_btn.set_label(s.update_endpoints);
                mo_diag_btn.set_label(s.diagnose_routes);
                mo_copy_sb_btn.set_label(s.copy_snippet);
                mo_refresh_btn.set_label(&format!("{} (F5)", s.refresh));
                mo_reconnect_btn.set_label(s.reconnect);

                // Forza labels
                let fg = fs.borrow();
                fz_udp_btn.set_label(if fg.udp_listening {
                    s.forza_udp_stop
                } else {
                    s.forza_udp_start
                });
                fz_auto_reset_btn.set_label(&if fg.auto_reset_enabled {
                    format!("● {}", s.forza_auto_reset)
                } else {
                    s.forza_auto_reset.to_string()
                });
                forza_pk_btn.set_label(if fg.dual_pk_mode {
                    s.forza_single_view
                } else {
                    s.forza_dual_pk_view
                });
                forza_report_btn.set_label(s.forza_send_report);
                forza_hud_btn.set_label(s.forza_hud);
                forza_mirror_btn.set_label(&format!("⇄ {}", s.forza_mirror_chat));
                fz_demo_btn.set_label(if fg.demo_active && !fg.demo_dual {
                    s.forza_demo_stop
                } else {
                    s.forza_demo_single
                });
                fz_dual_btn.set_label(if fg.demo_active && fg.demo_dual {
                    s.forza_demo_stop
                } else {
                    s.forza_demo_dual
                });
                fz_stop_demo_btn.set_label(s.forza_demo_stop);
                fz_sel_drivers_btn.set_label(s.forza_drivers_select);
                fz_auto_follow_btn.set_label(&if fg.auto_follow {
                    format!("● {}", s.forza_auto_follow)
                } else {
                    s.forza_auto_follow.to_string()
                });
                fz_swap_pk_btn.set_label(s.forza_swap_pk);
                fz_driver_alias_btn.set_label(s.forza_edit_driver);
                fz_prof_btn.set_label(&format!(
                    "{}: {}",
                    s.forza_profile_label,
                    fg.game_profile.to_ascii_uppercase()
                ));
                fz_unit_btn.set_label(if fg.use_imperial {
                    s.forza_units_imperial
                } else {
                    s.forza_units_metric
                });
                fz_rec_btn.set_label(if fg.recording {
                    s.forza_csv_stop
                } else {
                    s.forza_csv_record
                });
                let pm = fg.panel_mode;
                fz_pm_split.set_label(&if pm == ForzaPanelMode::Split {
                    format!("[{}]", s.forza_panel_split)
                } else {
                    s.forza_panel_split.to_string()
                });
                fz_pm_map.set_label(&if pm == ForzaPanelMode::Map {
                    format!("[{}]", s.forza_panel_map)
                } else {
                    s.forza_panel_map.to_string()
                });
                fz_pm_chart.set_label(&if pm == ForzaPanelMode::Chart {
                    format!("[{}]", s.forza_panel_chart)
                } else {
                    s.forza_panel_chart.to_string()
                });
                fz_pm_pro.set_label(&if pm == ForzaPanelMode::Pro {
                    format!("[{}]", s.forza_panel_pro)
                } else {
                    s.forza_panel_pro.to_string()
                });
                fz_hud_cfg_btn.set_label(s.forza_hud_config);
                fz_udp_ports_btn.set_label(s.forza_udp_ports_label);
                fz_car_name_btn.set_label(s.forza_edit_car);
                fz_sync_btn.set_label(s.forza_sync_state);
                fz_reset_btn.set_label(s.forza_reset_stats);
                avatar_upload_btn.set_label(s.upload_avatar);
                avatar_reset_btn.set_label(s.reset_avatar);
                fd.refresh(&fg, s);
                upd_sticky();
            })
        };
        apply_language_labels();

        // Language switchers
        let cycle_lang_fn = {
            let ui_st = ui_state.clone();
            let apply_fn = apply_language_labels.clone();
            let banner = banner_lbl.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            Rc::new(move |pref: LanguagePref| {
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
            })
        };
        for (btn, pref) in [
            (&lang_auto_btn, LanguagePref::Auto),
            (&lang_en_btn, LanguagePref::EnUs),
            (&lang_zh_btn, LanguagePref::ZhHans),
        ] {
            let f = cycle_lang_fn.clone();
            btn.connect_clicked(move |_| f(pref));
        }
        {
            let pop = more_pop.clone();
            let ui_st = ui_state.clone();
            let f = cycle_lang_fn.clone();
            mo_lang_btn.connect_clicked(move |_| {
                pop.popdown();
                let next = match ui_st.borrow().language {
                    LanguagePref::Auto => LanguagePref::EnUs,
                    LanguagePref::EnUs => LanguagePref::ZhHans,
                    LanguagePref::ZhHans => LanguagePref::Auto,
                };
                f(next);
            });
        }

        // Pending multi-attachment preview strip helper
        let rebuild_pending_strip: Rc<dyn Fn()> = {
            let pend = pending_attachments.clone();
            let strip = img_strip.clone();
            let bar = img_bar.clone();
            let self_ref: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
            let self_ref_inner = self_ref.clone();
            let f: Rc<dyn Fn()> = Rc::new(move || {
                while let Some(child) = strip.first_child() {
                    strip.remove(&child);
                }
                let list = pend.borrow().clone();
                bar.set_visible(!list.is_empty());
                for (idx, p) in list.iter().enumerate() {
                    let fname = std::path::Path::new(p)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string();
                    let is_img_prev = is_likely_image_path(p)
                        && std::path::Path::new(p)
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| {
                                matches!(
                                    e.to_ascii_lowercase().as_str(),
                                    "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
                                )
                            });
                    let pend_rm = pend.clone();
                    let sr_rm = self_ref_inner.clone();
                    if is_img_prev {
                        let ov = gtk4::Overlay::new();
                        ov.set_size_request(52, 52);
                        let pic = match gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(p, 104, 104, true)
                        {
                            Ok(pb) => {
                                let fmt = if pb.has_alpha() {
                                    gdk::MemoryFormat::R8g8b8a8
                                } else {
                                    gdk::MemoryFormat::R8g8b8
                                };
                                let tex = gdk::MemoryTexture::new(
                                    pb.width(),
                                    pb.height(),
                                    fmt,
                                    &pb.read_pixel_bytes(),
                                    pb.rowstride() as usize,
                                );
                                gtk4::Picture::for_paintable(&tex)
                            }
                            Err(_) => gtk4::Picture::for_filename(p),
                        };
                        pic.set_size_request(52, 52);
                        pic.set_content_fit(gtk4::ContentFit::Cover);
                        pic.add_css_class("wl-pend-thumb");
                        ov.set_child(Some(&pic));
                        let rm = gtk4::Button::with_label("×");
                        rm.add_css_class("wl-pend-rm");
                        rm.set_halign(gtk4::Align::End);
                        rm.set_valign(gtk4::Align::Start);
                        rm.set_margin_top(2);
                        rm.set_margin_end(2);
                        rm.connect_clicked(move |_| {
                            if idx < pend_rm.borrow().len() {
                                pend_rm.borrow_mut().remove(idx);
                            }
                            if let Some(cb) = sr_rm.borrow().as_ref() {
                                cb();
                            }
                        });
                        ov.add_overlay(&rm);
                        strip.append(&ov);
                    } else {
                        let chip = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                        chip.add_css_class("wl-pend-chip");
                        let lbl = gtk4::Label::new(Some(&format!("📎 {fname}")));
                        lbl.set_max_width_chars(20);
                        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        let rm = gtk4::Button::with_label("×");
                        rm.add_css_class("flat");
                        rm.add_css_class("wl-danger-btn");
                        rm.connect_clicked(move |_| {
                            if idx < pend_rm.borrow().len() {
                                pend_rm.borrow_mut().remove(idx);
                            }
                            if let Some(cb) = sr_rm.borrow().as_ref() {
                                cb();
                            }
                        });
                        chip.append(&lbl);
                        chip.append(&rm);
                        strip.append(&chip);
                    }
                }
            });
            *self_ref.borrow_mut() = Some(f.clone());
            f
        };

        let add_pending_paths: Rc<dyn Fn(Vec<String>)> = {
            let pend = pending_attachments.clone();
            let reb = rebuild_pending_strip.clone();
            let bl = banner_lbl.clone();
            let ui_st = ui_state.clone();
            Rc::new(move |paths: Vec<String>| {
                let s = Strings::for_pref(ui_st.borrow().language);
                {
                    let mut guard = pend.borrow_mut();
                    for raw in paths {
                        let trimmed = raw.trim().to_string();
                        if trimmed.is_empty() || !std::path::Path::new(&trimmed).is_file() {
                            continue;
                        }
                        if guard.len() >= MAX_PENDING_ATTACHMENTS {
                            bl.set_text(s.max_attachments_reached);
                            break;
                        }
                        if !guard.contains(&trimmed) {
                            guard.push(trimmed);
                        }
                    }
                }
                reb();
            })
        };

        // Composer submit & helpers
        let submit_composer = {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let edit_tgt = editing_target.clone();
            let reply_tgt = reply_target.clone();
            let pend_att = pending_attachments.clone();
            let reb_att = rebuild_pending_strip.clone();
            let eb = edit_bar.clone();
            let rb = reply_bar.clone();
            let sb = send_btn.clone();
            let cv = composer_view.clone();
            let ui_st = ui_state.clone();
            let notif = os_notifier.clone();
            let comp_exp = composer_expanded.clone();
            let sync_comp = sync_composer_layout.clone();
            Rc::new(move || {
                let buf = cv.buffer();
                let (start, end) = buf.bounds();
                let txt = buf.text(&start, &end, false).trim().to_string();
                let atts = std::mem::take(&mut *pend_att.borrow_mut());
                reb_att();
                if txt.is_empty() && atts.is_empty() {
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
                        local_attachment_paths: atts,
                    });
                }
                comp_exp.set(false);
                buf.set_text("");
                sync_comp();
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
            let pend_att = pending_attachments.clone();
            let reb = rebuild_pending_strip.clone();
            cancel_img_btn.connect_clicked(move |_| {
                pend_att.borrow_mut().clear();
                reb();
            });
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
            let win = window.clone();
            let add_fn = add_pending_paths.clone();
            let ui_st = ui_state.clone();
            img_pick_btn.connect_clicked(move |_| {
                let s = Strings::for_pref(ui_st.borrow().language);
                let dialog = gtk4::FileDialog::builder().title(s.pick_file).build();
                let add_c = add_fn.clone();
                dialog.open_multiple(Some(&win), gio::Cancellable::NONE, move |res| {
                    if let Ok(model) = res {
                        let mut paths = Vec::new();
                        for i in 0..model.n_items() {
                            if let Some(obj) = model.item(i)
                                && let Ok(file) = obj.downcast::<gio::File>()
                                && let Some(p) = file.path()
                            {
                                paths.push(p.to_string_lossy().into_owned());
                            }
                        }
                        if !paths.is_empty() {
                            add_c(paths);
                        }
                    }
                });
            });
            // Multi-file Drag & Drop directly onto the chat area
            let drop_target =
                gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
            let add_drop = add_pending_paths.clone();
            drop_target.connect_drop(move |_, val, _, _| {
                if let Ok(fl) = val.get::<gdk::FileList>() {
                    let paths: Vec<String> = fl
                        .files()
                        .into_iter()
                        .filter_map(|f| f.path())
                        .filter(|p| p.is_file())
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    if !paths.is_empty() {
                        add_drop(paths);
                        return true;
                    }
                }
                false
            });
            center_box.add_controller(drop_target);
        }

        // Files native FileDialog upload + path fallback
        {
            let win = window.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            files_pick_btn.connect_clicked(move |_| {
                let dialog = gtk4::FileDialog::builder().title("Select File").build();
                let tx_c = tx.clone();
                let ch_c = ch.clone();
                dialog.open(Some(&win), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res
                        && let Some(path) = file.path()
                    {
                        let _ = tx_c.send(DaemonCmd::PutFile {
                            channel_id: ch_c.borrow().clone(),
                            local_path: path.to_string_lossy().into_owned(),
                        });
                    }
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let se = search_entry.clone();
            files_refresh_btn.connect_clicked(move |_| {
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

        // Settings save display name & adapter buttons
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
            let tx = cmd_tx.clone();
            auto_bind_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::SelectBindAdapter(String::new()));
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

        // Composer Enter send & Ctrl+V clipboard image paste
        {
            let s1 = submit_composer.clone();
            send_btn.connect_clicked(move |_| s1());
        }
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            let s2 = submit_composer.clone();
            let add_paste = add_pending_paths.clone();
            let cv_for_paste = composer_view.clone();
            let comp_exp_k = composer_expanded.clone();
            let sync_comp_k = sync_composer_layout.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if key == gdk::Key::Escape && comp_exp_k.get() {
                    comp_exp_k.set(false);
                    sync_comp_k();
                    return glib::Propagation::Stop;
                }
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
                    // 1. Existing local files copied from file manager -> pass through untouched!
                    if fmts.contain_mime_type("text/uri-list") {
                        let add_c = add_paste.clone();
                        clipboard.read_text_async(gio::Cancellable::NONE, move |res| {
                            if let Ok(Some(txt)) = res {
                                let paths = extract_file_paths_from_text(txt.as_str());
                                if !paths.is_empty() {
                                    add_c(paths);
                                }
                            }
                        });
                        return glib::Propagation::Stop;
                    }
                    // 2. Raw clipboard bitmap/image stream -> encode lossless JXL on background thread!
                    if fmts.contain_mime_type("image/png")
                        || fmts.contain_mime_type("image/jpeg")
                        || fmts.contain_mime_type("image/webp")
                        || fmts.contain_mime_type("image/bmp")
                    {
                        let add_c = add_paste.clone();
                        clipboard.read_texture_async(gio::Cancellable::NONE, move |res| {
                            if let Ok(Some(tex)) = res {
                                let raw = tex.save_to_png_bytes().to_vec();
                                let (tx, rx) = tokio::sync::oneshot::channel::<String>();
                                std::thread::Builder::new()
                                    .name("wl-clip-jxl".into())
                                    .spawn(move || {
                                        if let Some(path) = save_clipboard_image_bytes(&raw, "png") {
                                            let _ = tx.send(path);
                                        }
                                    })
                                    .ok();
                                let add_ui = add_c.clone();
                                glib::MainContext::default().spawn_local(async move {
                                    if let Ok(path) = rx.await {
                                        add_ui(vec![path]);
                                    }
                                });
                            }
                        });
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            });
            composer_view.add_controller(key_ctrl);
        }

        // Search & New Channel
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
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            let title = chat_title.clone();
            let save_fn = save_scroll_now.clone();
            let needs_scroll = chat_needs_initial_scroll.clone();
            add_ch_modal_btn.connect_clicked(move |_| {
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                let ch_c = ch.clone();
                let ct_c = title.clone();
                let sf_c = save_fn.clone();
                let ns_c = needs_scroll.clone();
                dialogs::prompt_text(
                    &win,
                    s.create_channel_title,
                    s.new_channel_placeholder,
                    s.new_channel_placeholder,
                    "",
                    s.create_btn,
                    s.cancel,
                    move |raw| {
                        let id = raw
                            .trim_start_matches('#')
                            .to_ascii_lowercase()
                            .replace(' ', "-");
                        if !id.is_empty() {
                            sf_c();
                            *ch_c.borrow_mut() = id.clone();
                            ns_c.set(true);
                            ct_c.set_text(&format!("#{id}"));
                            let _ = tx_c.send(DaemonCmd::CreateChannel { channel_id: id });
                        }
                    },
                );
            });
        }

        // Voice controls (uses active channel room_id, TRUE press/release PTT Hold!)
        {
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            voice_join_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_join".into(),
                    room_id: ch.borrow().clone(),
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
            let ch = active_channel.clone();
            voice_mute_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_mute".into(),
                    room_id: ch.borrow().clone(),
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
            let ch = active_channel.clone();
            voice_deafen_btn.connect_clicked(move |_| {
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "toggle_deafen".into(),
                    room_id: ch.borrow().clone(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        for (btn, delta) in [(&vol_down_btn, -0.05_f32), (&vol_up_btn, 0.05_f32)] {
            let tx = cmd_tx.clone();
            let vc = voice_vol_cell.clone();
            let vl = vol_lbl.clone();
            let u = ui_state.clone();
            let ch = active_channel.clone();
            btn.connect_clicked(move |_| {
                let next = ((vc.get() + delta).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                vc.set(next);
                {
                    let mut st = u.borrow_mut();
                    st.voice_master_volume = next;
                    st.save();
                }
                let s = Strings::for_pref(u.borrow().language);
                vl.set_text(&format!("{}: {:.0}%", s.master_volume, next * 100.0));
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "set_master_volume".into(),
                    room_id: ch.borrow().clone(),
                    flag: false,
                    volume: next,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        for (btn, delta) in [(&vad_down_btn, -5.0_f32), (&vad_up_btn, 5.0_f32)] {
            let tx = cmd_tx.clone();
            let vc = voice_vad_cell.clone();
            let vl = vad_lbl.clone();
            let u = ui_state.clone();
            let ch = active_channel.clone();
            btn.connect_clicked(move |_| {
                let next = (vc.get() + delta).clamp(-80.0, -10.0);
                vc.set(next);
                {
                    let mut st = u.borrow_mut();
                    st.voice_vad_threshold_db = next;
                    st.save();
                }
                let s = Strings::for_pref(u.borrow().language);
                vl.set_text(&format!("{}: {:.0} dB", s.vad_threshold, next));
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "set_vad_threshold".into(),
                    room_id: ch.borrow().clone(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: next,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        for btn in [&ptt_mode_btn, &vp_ptt_mode_btn] {
            let tx = cmd_tx.clone();
            let pc = voice_ptt_mode_cell.clone();
            let ch = active_channel.clone();
            let apply_fn = apply_language_labels.clone();
            btn.connect_clicked(move |_| {
                let next = !pc.get();
                pc.set(next);
                apply_fn();
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "set_ptt_mode".into(),
                    room_id: ch.borrow().clone(),
                    flag: next,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
        }
        // True press-down / release / cancel Push-to-Talk Hold via gtk4::GestureClick!
        for btn in [&ptt_hold_btn, &vp_ptt_hold_btn] {
            let gesture = gtk4::GestureClick::new();
            gesture.set_button(1);
            let tx_down = cmd_tx.clone();
            let ch_down = active_channel.clone();
            gesture.connect_pressed(move |_, _, _, _| {
                let _ = tx_down.send(DaemonCmd::VoiceAction {
                    action: "set_ptt_pressed".into(),
                    room_id: ch_down.borrow().clone(),
                    flag: true,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
            let tx_up = cmd_tx.clone();
            let ch_up = active_channel.clone();
            gesture.connect_released(move |_, _, _, _| {
                let _ = tx_up.send(DaemonCmd::VoiceAction {
                    action: "set_ptt_pressed".into(),
                    room_id: ch_up.borrow().clone(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
            let tx_stop = cmd_tx.clone();
            let ch_stop = active_channel.clone();
            gesture.connect_stopped(move |_| {
                let _ = tx_stop.send(DaemonCmd::VoiceAction {
                    action: "set_ptt_pressed".into(),
                    room_id: ch_stop.borrow().clone(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
            });
            btn.add_controller(gesture);
        }
        {
            let pop = voice_pop.clone();
            let trb = toggle_right_btn.clone();
            let sw = switch_workspace.clone();
            vp_open_inspector_btn.connect_clicked(move |_| {
                pop.popdown();
                sw(ActiveWorkspace::Chat);
                trb.set_active(true);
            });
        }
        {
            let pop = voice_pop.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            vp_sync_btn.connect_clicked(move |_| {
                pop.popdown();
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "status".into(),
                    room_id: ch.borrow().clone(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: String::new(),
                    target_node_id: Vec::new(),
                });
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
            let u = ui_state.clone();
            let ch = active_channel.clone();
            let preset = (*code).to_string();
            btn.connect_clicked(move |_| {
                *qc.borrow_mut() = preset.clone();
                {
                    let mut st = u.borrow_mut();
                    st.voice_quality_preset = preset.clone();
                    st.save();
                }
                for (b, c, l) in &all {
                    b.set_label(&if *c == preset {
                        format!("[{l}]")
                    } else {
                        (*l).to_string()
                    });
                }
                let _ = tx.send(DaemonCmd::VoiceAction {
                    action: "set_quality".into(),
                    room_id: ch.borrow().clone(),
                    flag: false,
                    volume: 1.0,
                    vad_threshold_db: -45.0,
                    quality_preset: preset.clone(),
                    target_node_id: Vec::new(),
                });
            });
        }

        // Screen Share controls (with toggle_watch, target peer, portal & test pattern!)
        let cycle_target_fn = {
            let cache = remote_peers_cache.clone();
            let tgt = share_target_peer.clone();
            let apply_fn = apply_language_labels.clone();
            Rc::new(move || {
                let peers = cache.borrow();
                if peers.is_empty() {
                    *tgt.borrow_mut() = None;
                } else {
                    let cur_id = tgt.borrow().as_ref().map(|(id, _)| id.clone());
                    let next = match cur_id {
                        None => Some(peers[0].clone()),
                        Some(cid) => {
                            let idx = peers.iter().position(|(id, _)| id == &cid);
                            match idx {
                                Some(i) if i + 1 < peers.len() => Some(peers[i + 1].clone()),
                                _ => None,
                            }
                        }
                    };
                    *tgt.borrow_mut() = next;
                }
                apply_fn();
            })
        };
        {
            let f = cycle_target_fn.clone();
            target_cycle_btn.connect_clicked(move |_| f());
        }
        {
            let pop = screen_pop.clone();
            let f = cycle_target_fn.clone();
            sp_target_btn.connect_clicked(move |_| {
                pop.popdown();
                f();
            });
        }

        let update_br_labels = {
            let b10 = br_10.clone();
            let b25 = br_25.clone();
            let b50 = br_50.clone();
            let b80 = br_80.clone();
            let br = share_bitrate.clone();
            Rc::new(move |val: u32| {
                br.set(val);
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
                fps.set(val);
                f60.set_label(if val == 60 { "[60fps]" } else { "60fps" });
                f120.set_label(if val == 120 { "[120fps]" } else { "120fps" });
            })
        };
        for (btn, val) in [(&fps_60, 60), (&fps_120, 120)] {
            let f = update_fps_labels.clone();
            btn.connect_clicked(move |_| f(val));
        }

        let send_screen = {
            let tx = cmd_tx.clone();
            let br = share_bitrate.clone();
            let fps = share_fps.clone();
            let tgt = share_target_peer.clone();
            Rc::new(move |action: &str| {
                let target_node_id = tgt
                    .borrow()
                    .as_ref()
                    .map(|(id, _)| id.clone())
                    .unwrap_or_default();
                let _ = tx.send(DaemonCmd::ScreenShareAction {
                    action: action.to_string(),
                    target_node_id,
                    bitrate_mbps: br.get(),
                    fps: fps.get(),
                });
            })
        };
        {
            let f = send_screen.clone();
            screen_share_btn.connect_clicked(move |_| f("toggle_share"));
        }
        {
            let f = send_screen.clone();
            watch_btn.connect_clicked(move |_| f("toggle_watch"));
        }
        for (btn, pop_opt, act) in [
            (&portal_share_btn, None, "start_share_portal"),
            (&test_share_btn, None, "start_share_test"),
            (&panel_pli_btn, None, "pli"),
            (&sp_portal_btn, Some(screen_pop.clone()), "start_share_portal"),
            (&sp_test_btn, Some(screen_pop.clone()), "start_share_test"),
            (&sp_pli_btn, Some(screen_pop.clone()), "pli"),
            (&sp_sync_btn, Some(screen_pop.clone()), "status"),
        ] {
            let f = send_screen.clone();
            let act_s = act.to_string();
            btn.connect_clicked(move |_| {
                if let Some(p) = &pop_opt {
                    p.popdown();
                }
                f(&act_s);
            });
        }

        // Forza controls wiring
        let send_forza_basic = {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            Rc::new(move |action: &str, demo_hz: u32| {
                let _ = tx.send(DaemonCmd::ForzaAction {
                    action: action.to_string(),
                    demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: None,
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: ch.borrow().clone(),
                    udp_ports: vec![],
                });
                let _ = &fs;
            })
        };
        {
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            fz_udp_btn.connect_clicked(move |_| {
                let g = fs.borrow();
                f(if g.udp_listening { "stop_udp" } else { "start_udp" }, g.demo_hz);
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            let ui_st = ui_state.clone();
            let apply_fn = apply_language_labels.clone();
            fz_auto_reset_btn.connect_clicked(move |_| {
                let (next, hz) = {
                    let mut g = fs.borrow_mut();
                    g.auto_reset_enabled = !g.auto_reset_enabled;
                    (g.auto_reset_enabled, g.demo_hz)
                };
                {
                    let mut st = ui_st.borrow_mut();
                    st.forza_auto_reset = next;
                    st.save();
                }
                apply_fn();
                let _ = tx.send(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: Some(next),
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: ch.borrow().clone(),
                    udp_ports: vec![],
                });
            });
        }
        {
            let fs = forza_state.clone();
            let apply_fn = apply_language_labels.clone();
            forza_pk_btn.connect_clicked(move |_| {
                {
                    let mut g = fs.borrow_mut();
                    g.dual_pk_mode = !g.dual_pk_mode;
                }
                apply_fn();
            });
        }
        {
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            forza_report_btn.connect_clicked(move |_| {
                f("send_report", fs.borrow().demo_hz);
            });
        }
        {
            let fs = forza_state.clone();
            let ui_st = ui_state.clone();
            forza_hud_btn.connect_clicked(move |_| {
                let st = ui_st.borrow();
                spawn_forza_hud_process_with_options(&ForzaHudLaunchOptions {
                    shm_path: fs.borrow().shm_path.as_deref(),
                    layout: &st.forza_hud_layout,
                    opacity: st.forza_hud_opacity,
                    locked: st.forza_hud_locked,
                    show_minimap: st.forza_hud_show_minimap,
                    reset_position: false,
                });
            });
        }
        {
            let ui_st = ui_state.clone();
            let fp = forza_paned.clone();
            let f_panel = forza_panel.clone();
            let f_chat = forza_chat_slot.clone();
            let fr = forza_ratio_cell.clone();
            let sup = suppress_paned_notify.clone();
            forza_mirror_btn.connect_clicked(move |_| {
                let mirrored = {
                    let mut st = ui_st.borrow_mut();
                    st.forza_chat_mirrored = !st.forza_chat_mirrored;
                    st.forza_split_ratio = fr.get();
                    st.save();
                    st.forza_chat_mirrored
                };
                sup.set(true);
                fp.set_start_child(gtk4::Widget::NONE);
                fp.set_end_child(gtk4::Widget::NONE);
                if mirrored {
                    fp.set_start_child(Some(&f_chat));
                    fp.set_end_child(Some(&f_panel));
                } else {
                    fp.set_start_child(Some(&f_panel));
                    fp.set_end_child(Some(&f_chat));
                }
                let total = fp.width();
                if total > 600 {
                    let ratio = if mirrored { 1.0 - fr.get() } else { fr.get() };
                    fp.set_position((total as f32 * ratio) as i32);
                }
                sup.set(false);
            });
        }

        // Forza Popover actions
        {
            let pop = fz_pop.clone();
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            fz_demo_btn.connect_clicked(move |_| {
                pop.popdown();
                let g = fs.borrow();
                f(
                    if g.demo_active && !g.demo_dual {
                        "stop_demo"
                    } else {
                        "start_demo"
                    },
                    g.demo_hz,
                );
            });
        }
        {
            let pop = fz_pop.clone();
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            fz_dual_btn.connect_clicked(move |_| {
                pop.popdown();
                let (act, hz) = {
                    let mut g = fs.borrow_mut();
                    if g.demo_active && g.demo_dual {
                        ("stop_demo", g.demo_hz)
                    } else {
                        g.dual_pk_mode = true;
                        ("start_demo_dual", g.demo_hz)
                    }
                };
                f(act, hz);
            });
        }
        {
            let pop = fz_pop.clone();
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            fz_stop_demo_btn.connect_clicked(move |_| {
                pop.popdown();
                f("stop_demo", fs.borrow().demo_hz);
            });
        }
        let hz_btns = [
            (fz_60_btn.clone(), 60u32),
            (fz_120_btn.clone(), 120u32),
            (fz_144_btn.clone(), 144u32),
            (fz_240_btn.clone(), 240u32),
        ];
        for (btn, hz) in &hz_btns {
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            let all = hz_btns.clone();
            let hz_val = *hz;
            btn.connect_clicked(move |_| {
                // Preserve Dual PK mode when switching demo refresh rate!
                let (active, dual) = {
                    let mut g = fs.borrow_mut();
                    g.demo_hz = hz_val;
                    (g.demo_active, g.demo_dual)
                };
                for (b, h) in &all {
                    b.set_label(&if *h == hz_val {
                        format!("[{h}Hz]")
                    } else {
                        format!("{h}Hz")
                    });
                }
                if active {
                    f(if dual { "start_demo_dual" } else { "start_demo" }, hz_val);
                } else {
                    f("start_demo", hz_val);
                }
            });
        }
        {
            let pop = fz_pop.clone();
            let fs = forza_state.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            fz_sel_drivers_btn.connect_clicked(move |_| {
                pop.popdown();
                let drivers = fs.borrow_mut().active_drivers();
                let list_str = drivers
                    .iter()
                    .map(|d| format!("{} ({})", d.driver_id, d.display_name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let init_val = {
                    let g = fs.borrow();
                    let p = g.primary_driver_id();
                    let sec = g.secondary_driver_id();
                    if sec.is_empty() { p } else { format!("{p}, {sec}") }
                };
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                let ch_c = ch.clone();
                let hz = fs.borrow().demo_hz;
                dialogs::prompt_text(
                    &win,
                    s.forza_drivers_select,
                    &if list_str.is_empty() {
                        "primary_id[, secondary_id]".to_string()
                    } else {
                        list_str
                    },
                    "driver_a, driver_b",
                    &init_val,
                    s.confirm_action,
                    s.cancel,
                    move |raw| {
                        let mut parts = raw.split(',').map(|x| x.trim().to_string());
                        let primary = parts.next().unwrap_or_default();
                        let secondary = parts.next().unwrap_or_default();
                        let _ = tx_c.send(DaemonCmd::ForzaAction {
                            action: "select_drivers".into(),
                            demo_hz: hz,
                            game_profile: String::new(),
                            use_imperial: None,
                            recording: None,
                            auto_reset: None,
                            primary_driver_id: primary,
                            secondary_driver_id: secondary,
                            car_ordinal: 0,
                            custom_name: String::new(),
                            channel_id: ch_c.borrow().clone(),
                            udp_ports: vec![],
                        });
                    },
                );
            });
        }
        {
            let fs = forza_state.clone();
            let apply_fn = apply_language_labels.clone();
            fz_auto_follow_btn.connect_clicked(move |_| {
                {
                    let mut g = fs.borrow_mut();
                    g.auto_follow = !g.auto_follow;
                }
                apply_fn();
            });
        }
        {
            let pop = fz_pop.clone();
            let fs = forza_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            fz_swap_pk_btn.connect_clicked(move |_| {
                pop.popdown();
                let (p, s_id, hz) = {
                    let g = fs.borrow();
                    (g.primary_driver_id(), g.secondary_driver_id(), g.demo_hz)
                };
                if !p.is_empty() && !s_id.is_empty() {
                    let _ = tx.send(DaemonCmd::ForzaAction {
                        action: "select_drivers".into(),
                        demo_hz: hz,
                        game_profile: String::new(),
                        use_imperial: None,
                        recording: None,
                        auto_reset: None,
                        primary_driver_id: s_id,
                        secondary_driver_id: p,
                        car_ordinal: 0,
                        custom_name: String::new(),
                        channel_id: ch.borrow().clone(),
                        udp_ports: vec![],
                    });
                }
            });
        }
        {
            let pop = fz_pop.clone();
            let fs = forza_state.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            fz_driver_alias_btn.connect_clicked(move |_| {
                pop.popdown();
                let (pid, cur_name, hz) = {
                    let g = fs.borrow();
                    (
                        g.primary_driver_id(),
                        g.primary.name_str().to_string(),
                        g.demo_hz,
                    )
                };
                if pid.is_empty() {
                    return;
                }
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                let ch_c = ch.clone();
                let pid_body = pid.clone();
                dialogs::prompt_text(
                    &win,
                    s.forza_edit_driver,
                    &pid_body,
                    s.forza_edit_driver,
                    &cur_name,
                    s.save,
                    s.cancel,
                    move |alias| {
                        let _ = tx_c.send(DaemonCmd::ForzaAction {
                            action: "set_driver_alias".into(),
                            demo_hz: hz,
                            game_profile: String::new(),
                            use_imperial: None,
                            recording: None,
                            auto_reset: None,
                            primary_driver_id: pid.clone(),
                            secondary_driver_id: String::new(),
                            car_ordinal: 0,
                            custom_name: alias,
                            channel_id: ch_c.borrow().clone(),
                            udp_ports: vec![],
                        });
                    },
                );
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            let apply_fn = apply_language_labels.clone();
            fz_prof_btn.connect_clicked(move |_| {
                let order = ["auto", "fh6", "fh5", "fh4", "fm"];
                let (next, hz) = {
                    let mut g = fs.borrow_mut();
                    let idx = order
                        .iter()
                        .position(|&p| p.eq_ignore_ascii_case(&g.game_profile))
                        .unwrap_or(0);
                    let n = order[(idx + 1) % order.len()].to_string();
                    g.game_profile = n.clone();
                    (n, g.demo_hz)
                };
                apply_fn();
                let _ = tx.send(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: hz,
                    game_profile: next,
                    use_imperial: None,
                    recording: None,
                    auto_reset: None,
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: ch.borrow().clone(),
                    udp_ports: vec![],
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_unit_btn.connect_clicked(move |_| {
                let (next, hz) = {
                    let g = fs.borrow();
                    (!g.use_imperial, g.demo_hz)
                };
                let _ = tx.send(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: hz,
                    game_profile: String::new(),
                    use_imperial: Some(next),
                    recording: None,
                    auto_reset: None,
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: ch.borrow().clone(),
                    udp_ports: vec![],
                });
            });
        }
        {
            let tx = cmd_tx.clone();
            let fs = forza_state.clone();
            let ch = active_channel.clone();
            fz_rec_btn.connect_clicked(move |_| {
                let (next, hz) = {
                    let g = fs.borrow();
                    (!g.recording, g.demo_hz)
                };
                let _ = tx.send(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: Some(next),
                    auto_reset: None,
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: ch.borrow().clone(),
                    udp_ports: vec![],
                });
            });
        }
        for (btn, mode) in [
            (&fz_pm_split, ForzaPanelMode::Split),
            (&fz_pm_map, ForzaPanelMode::Map),
            (&fz_pm_chart, ForzaPanelMode::Chart),
            (&fz_pm_pro, ForzaPanelMode::Pro),
        ] {
            let fs = forza_state.clone();
            let apply_fn = apply_language_labels.clone();
            btn.connect_clicked(move |_| {
                fs.borrow_mut().panel_mode = mode;
                apply_fn();
            });
        }
        {
            let pop = fz_pop.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let fs = forza_state.clone();
            fz_hud_cfg_btn.connect_clicked(move |_| {
                pop.popdown();
                let s = Strings::for_pref(ui_st.borrow().language);
                let cur = {
                    let st = ui_st.borrow();
                    format!(
                        "{}, {:.2}, {}, {}",
                        st.forza_hud_layout,
                        st.forza_hud_opacity,
                        if st.forza_hud_locked { "locked" } else { "unlocked" },
                        if st.forza_hud_show_minimap { "map" } else { "nomap" }
                    )
                };
                let ui_c = ui_st.clone();
                let fs_c = fs.clone();
                dialogs::prompt_text(
                    &win,
                    s.forza_hud_config,
                    "standard|compact|dual, opacity(0.25..1.0), locked|unlocked, map|nomap [, reset]",
                    "standard, 0.85, unlocked, map",
                    &cur,
                    s.save,
                    s.cancel,
                    move |raw| {
                        let parts: Vec<&str> = raw.split(',').map(|x| x.trim()).collect();
                        let reset_pos = parts
                            .get(4)
                            .map(|r| r.eq_ignore_ascii_case("reset"))
                            .unwrap_or(false);
                        {
                            let mut st = ui_c.borrow_mut();
                            if let Some(l) = parts.first() {
                                st.forza_hud_layout = l.to_ascii_lowercase();
                            }
                            if let Some(op) = parts.get(1).and_then(|v| v.parse::<f32>().ok()) {
                                st.forza_hud_opacity = op;
                            }
                            if let Some(lk) = parts.get(2) {
                                st.forza_hud_locked = lk.eq_ignore_ascii_case("locked") || *lk == "true";
                            }
                            if let Some(mm) = parts.get(3) {
                                st.forza_hud_show_minimap =
                                    !(mm.eq_ignore_ascii_case("nomap") || mm.eq_ignore_ascii_case("false") || *mm == "0");
                            }
                            st.clamp_layout();
                            st.save();
                        }
                        let st = ui_c.borrow();
                        spawn_forza_hud_process_with_options(&ForzaHudLaunchOptions {
                            shm_path: fs_c.borrow().shm_path.as_deref(),
                            layout: &st.forza_hud_layout,
                            opacity: st.forza_hud_opacity,
                            locked: st.forza_hud_locked,
                            show_minimap: st.forza_hud_show_minimap,
                            reset_position: reset_pos,
                        });
                    },
                );
            });
        }
        {
            let pop = fz_pop.clone();
            let fs = forza_state.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            fz_udp_ports_btn.connect_clicked(move |_| {
                pop.popdown();
                let cur = fs
                    .borrow()
                    .udp_ports
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let hz = fs.borrow().demo_hz;
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                let ch_c = ch.clone();
                dialogs::prompt_text(
                    &win,
                    s.forza_udp_ports_label,
                    "Comma-separated UDP ports (>=1024)",
                    "5300, 5555",
                    &cur,
                    s.forza_apply_ports,
                    s.cancel,
                    move |raw| {
                        let ports: Vec<u32> = raw
                            .split(',')
                            .filter_map(|p| p.trim().parse::<u32>().ok())
                            .filter(|&p| (1024..=65535).contains(&p))
                            .collect();
                        if !ports.is_empty() {
                            let _ = tx_c.send(DaemonCmd::ForzaAction {
                                action: "set_udp_ports".into(),
                                demo_hz: hz,
                                game_profile: String::new(),
                                use_imperial: None,
                                recording: None,
                                auto_reset: None,
                                primary_driver_id: String::new(),
                                secondary_driver_id: String::new(),
                                car_ordinal: 0,
                                custom_name: String::new(),
                                channel_id: ch_c.borrow().clone(),
                                udp_ports: ports,
                            });
                        }
                    },
                );
            });
        }
        {
            let pop = fz_pop.clone();
            let fs = forza_state.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            fz_car_name_btn.connect_clicked(move |_| {
                pop.popdown();
                let (ord, cur, hz) = {
                    let g = fs.borrow();
                    (
                        g.primary_car_ordinal(),
                        g.primary.car_name_str().to_string(),
                        g.demo_hz,
                    )
                };
                if ord == 0 {
                    return;
                }
                let s = Strings::for_pref(ui_st.borrow().language);
                let tx_c = tx.clone();
                let ch_c = ch.clone();
                dialogs::prompt_text(
                    &win,
                    s.forza_edit_car,
                    &format!("Car Ordinal #{ord}"),
                    s.forza_edit_car,
                    &cur,
                    s.save,
                    s.cancel,
                    move |name| {
                        let _ = tx_c.send(DaemonCmd::ForzaAction {
                            action: "set_car_name".into(),
                            demo_hz: hz,
                            game_profile: String::new(),
                            use_imperial: None,
                            recording: None,
                            auto_reset: None,
                            primary_driver_id: String::new(),
                            secondary_driver_id: String::new(),
                            car_ordinal: ord,
                            custom_name: name,
                            channel_id: ch_c.borrow().clone(),
                            udp_ports: vec![],
                        });
                    },
                );
            });
        }
        {
            let pop = fz_pop.clone();
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            fz_sync_btn.connect_clicked(move |_| {
                pop.popdown();
                f("get_state", fs.borrow().demo_hz);
            });
        }
        {
            let pop = fz_pop.clone();
            let win = window.clone();
            let ui_st = ui_state.clone();
            let f = send_forza_basic.clone();
            let fs = forza_state.clone();
            fz_reset_btn.connect_clicked(move |_| {
                pop.popdown();
                let s = Strings::for_pref(ui_st.borrow().language);
                let f_c = f.clone();
                let hz = fs.borrow().demo_hz;
                dialogs::confirm_danger(
                    &win,
                    s.forza_reset_stats,
                    s.confirm_reset_forza,
                    s.confirm_action,
                    s.cancel,
                    move || f_c("reset_stats", hz),
                );
            });
        }

        // Global Keyboard Shortcuts (Ctrl+1/2/3/,, Ctrl+B, Ctrl+Shift+B, Ctrl+F, Ctrl+Shift+V/M/D/S, Ctrl+End, F5)
        {
            let win_key = gtk4::EventControllerKey::new();
            let sw = switch_workspace.clone();
            let tlb = toggle_left_btn.clone();
            let trb = toggle_right_btn.clone();
            let se = search_entry.clone();
            let vj = voice_join_btn.clone();
            let vm = voice_mute_btn.clone();
            let vd = voice_deafen_btn.clone();
            let ss = screen_share_btn.clone();
            let jb = jump_bottom_fn.clone();
            let tx = cmd_tx.clone();
            let ch = active_channel.clone();
            win_key.connect_key_pressed(move |_, key, _, mods| {
                let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                if key == gdk::Key::F5 {
                    let _ = tx.send(DaemonCmd::Refresh {
                        channel_id: ch.borrow().clone(),
                        search_query: se.text().to_string(),
                        refresh_adapters: false,
                    });
                    return glib::Propagation::Stop;
                }
                if ctrl && !shift {
                    match key {
                        gdk::Key::_1 => {
                            sw(ActiveWorkspace::Chat);
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::_2 => {
                            sw(ActiveWorkspace::Forza);
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::_3 => {
                            sw(ActiveWorkspace::Files);
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::comma => {
                            sw(ActiveWorkspace::Settings);
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::b | gdk::Key::B => {
                            tlb.set_active(!tlb.is_active());
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::f | gdk::Key::F => {
                            se.grab_focus();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::End => {
                            jb();
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                } else if ctrl && shift {
                    match key {
                        gdk::Key::b | gdk::Key::B => {
                            trb.set_active(!trb.is_active());
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::v | gdk::Key::V => {
                            vj.emit_clicked();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::m | gdk::Key::M => {
                            vm.emit_clicked();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::d | gdk::Key::D => {
                            vd.emit_clicked();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::s | gdk::Key::S => {
                            ss.emit_clicked();
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }
                glib::Propagation::Proceed
            });
            window.add_controller(win_key);
        }

        // =========================================================================
        // 6. ZERO-IDLE EVENT-DRIVEN DAEMON RECEIVER ON GLIB MAIN CONTEXT
        // =========================================================================
        let win_for_ui = window.clone();
        let loaded_messages: Rc<RefCell<Vec<ipc::ChatMessage>>> = Rc::new(RefCell::new(Vec::new()));
        let has_older_messages = Rc::new(Cell::new(false));
        let loading_older_messages = Rc::new(Cell::new(false));
        {
            let loaded_c = loaded_messages.clone();
            let has_older_c = has_older_messages.clone();
            let loading_c = loading_older_messages.clone();
            let tx_c = cmd_tx.clone();
            let ch_c = active_channel.clone();
            let repin_c = re_pinning_bottom.clone();
            msg_scroll.vadjustment().connect_value_changed(move |adj| {
                if repin_c.get() || !has_older_c.get() || loading_c.get() {
                    return;
                }
                let max_v = adj.upper() - adj.page_size();
                if max_v > 80.0
                    && adj.value() <= 36.0
                    && let Some(oldest) = loaded_c.borrow().first()
                {
                    loading_c.set(true);
                    let _ = tx_c.send(DaemonCmd::LoadOlderMessages {
                        channel_id: ch_c.borrow().clone(),
                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                        before_hlc_logical: oldest.hlc_logical,
                        before_event_id: oldest.event_id.clone(),
                    });
                }
            });
        }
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
        let rebuild_sidebar_fn: Rc<dyn Fn()> = {
            let cached_ch = cached_channels.clone();
            let cached_p = cached_peers.clone();
            let filter_entry = sidebar_filter_entry.clone();
            let ch_list_r = ch_list.clone();
            let peer_list_r = peer_list.clone();
            let ch_ref_r = active_channel.clone();
            let tx_r = cmd_tx.clone();
            let se_r = search_entry.clone();
            let ct_r = chat_title.clone();
            let ui_st_r = ui_state.clone();
            let save_fn_r = save_scroll_now.clone();
            let needs_scroll_r = chat_needs_initial_scroll.clone();
            let unread_r = unread_below.clone();
            let notif_r = os_notifier.clone();
            let apply_r = apply_language_labels.clone();
            let sw_r = switch_workspace.clone();
            let aw_r = active_workspace.clone();
            let win_r = window.clone();
            let cache_mix_r = peer_mix_cache.clone();
            let br_r = share_bitrate.clone();
            let fps_r = share_fps.clone();
            let bl_r = banner_lbl.clone();
            let sync_cap_r = sync_channels_cap.clone();
            let loaded_msgs_r = loaded_messages.clone();
            Rc::new(move || {
                sync_cap_r();
                let s = Strings::for_pref(ui_st_r.borrow().language);
                let needle = filter_entry.text().trim().to_ascii_lowercase();
                let cur_ch = ch_ref_r.borrow().clone();
                let default_ch_name = cached_ch
                    .borrow()
                    .iter()
                    .find(|c| c.channel_id == "general")
                    .map(|c| c.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "general".to_string());
                let active_ch_name = cached_ch
                    .borrow()
                    .iter()
                    .find(|c| c.channel_id == cur_ch)
                    .map(|c| c.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| cur_ch.clone());
                ct_r.set_text(&format!("#{active_ch_name}"));

                // Channels list (fixed 34px rows, no ▸ prefix, auto-sized up to 40% cap)
                clear_listbox(&ch_list_r);
                for c in cached_ch.borrow().iter() {
                    if !needle.is_empty()
                        && !c.name.to_ascii_lowercase().contains(&needle)
                        && !c.channel_id.to_ascii_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    let is_active = c.channel_id == cur_ch;
                    let lbl = gtk4::Label::new(Some(&format!("# {}", c.name)));
                    lbl.set_halign(gtk4::Align::Start);
                    lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    let b = gtk4::Button::new();
                    b.set_child(Some(&lbl));
                    b.set_halign(gtk4::Align::Fill);
                    b.set_size_request(-1, 34);
                    b.add_css_class("wl-ch-btn");
                    if is_active {
                        b.add_css_class("wl-ch-active");
                    }
                    let cid = c.channel_id.clone();
                    let cname = c.name.clone();
                    let tx = tx_r.clone();
                    let ch_ref = ch_ref_r.clone();
                    let se = se_r.clone();
                    let ct = ct_r.clone();
                    let save_fn = save_fn_r.clone();
                    let needs_scroll = needs_scroll_r.clone();
                    let unread_c = unread_r.clone();
                    let notif_c = notif_r.clone();
                    let apply_c = apply_r.clone();
                    let sw_c = sw_r.clone();
                    let aw_c = aw_r.clone();
                    let bl_c = bl_r.clone();
                    b.connect_clicked(move |_| {
                        save_fn();
                        bl_c.set_text("");
                        *ch_ref.borrow_mut() = cid.clone();
                        needs_scroll.set(true);
                        unread_c.set(0);
                        notif_c.dismiss_channel(&cid);
                        ct.set_text(&format!("#{cname}"));
                        if aw_c.get() != ActiveWorkspace::Forza {
                            sw_c(ActiveWorkspace::Chat);
                        }
                        apply_c();
                        let _ = tx.send(DaemonCmd::Refresh {
                            channel_id: cid.clone(),
                            search_query: se.text().to_string(),
                            refresh_adapters: false,
                        });
                    });

                    // Right-click context menu for every channel (Load older, Refresh, Rename, Manage -> Delete)
                    let rclick = gtk4::GestureClick::new();
                    rclick.set_button(3);
                    let cid_m = c.channel_id.clone();
                    let cname_m = c.name.clone();
                    let def_name_m = default_ch_name.clone();
                    let tx_m = tx_r.clone();
                    let ch_ref_m = ch_ref_r.clone();
                    let se_m = se_r.clone();
                    let ct_m = ct_r.clone();
                    let ui_m = ui_st_r.clone();
                    let win_m = win_r.clone();
                    let needs_scroll_m = needs_scroll_r.clone();
                    let loaded_m = loaded_msgs_r.clone();
                    rclick.connect_pressed(move |gesture, _, x, y| {
                        let Some(parent_w) = gesture.widget() else {
                            return;
                        };
                        let st = Strings::for_pref(ui_m.borrow().language);
                        let pop = gtk4::Popover::new();
                        pop.set_parent(&parent_w);
                        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                        let pbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);

                        let older_btn = gtk4::Button::with_label(st.load_older_messages);
                        older_btn.add_css_class("flat");
                        let pop_w = pop.downgrade();
                        let tx_o = tx_m.clone();
                        let cid_o = cid_m.clone();
                        let ch_o = ch_ref_m.clone();
                        let loaded_o = loaded_m.clone();
                        let se_o = se_m.clone();
                        older_btn.connect_clicked(move |_| {
                            if let Some(p) = pop_w.upgrade() {
                                p.popdown();
                            }
                            if *ch_o.borrow() == cid_o {
                                if let Some(oldest) = loaded_o.borrow().first().cloned() {
                                    let _ = tx_o.send(DaemonCmd::LoadOlderMessages {
                                        channel_id: cid_o.clone(),
                                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                                        before_hlc_logical: oldest.hlc_logical,
                                        before_event_id: oldest.event_id,
                                    });
                                } else {
                                    let _ = tx_o.send(DaemonCmd::Refresh {
                                        channel_id: cid_o.clone(),
                                        search_query: se_o.text().to_string(),
                                        refresh_adapters: false,
                                    });
                                }
                            } else {
                                *ch_o.borrow_mut() = cid_o.clone();
                                let _ = tx_o.send(DaemonCmd::Refresh {
                                    channel_id: cid_o.clone(),
                                    search_query: se_o.text().to_string(),
                                    refresh_adapters: false,
                                });
                            }
                        });
                        pbox.append(&older_btn);

                        let ref_btn = gtk4::Button::with_label(st.refresh);
                        ref_btn.add_css_class("flat");
                        let pop_w = pop.downgrade();
                        let tx_f = tx_m.clone();
                        let cid_f = cid_m.clone();
                        let se_f = se_m.clone();
                        ref_btn.connect_clicked(move |_| {
                            if let Some(p) = pop_w.upgrade() {
                                p.popdown();
                            }
                            let _ = tx_f.send(DaemonCmd::Refresh {
                                channel_id: cid_f.clone(),
                                search_query: se_f.text().to_string(),
                                refresh_adapters: false,
                            });
                        });
                        pbox.append(&ref_btn);

                        let ren_btn = gtk4::Button::with_label(st.rename_channel);
                        ren_btn.add_css_class("flat");
                        let pop_w = pop.downgrade();
                        let win_ren = win_m.clone();
                        let tx_ren = tx_m.clone();
                        let cid_ren = cid_m.clone();
                        let cname_ren = cname_m.clone();
                        ren_btn.connect_clicked(move |_| {
                            if let Some(p) = pop_w.upgrade() {
                                p.popdown();
                            }
                            let tx2 = tx_ren.clone();
                            let cid2 = cid_ren.clone();
                            dialogs::prompt_text(
                                &win_ren,
                                st.rename_channel_title,
                                st.rename_channel_placeholder,
                                st.rename_channel_placeholder,
                                &cname_ren,
                                st.save,
                                st.cancel,
                                move |new_name| {
                                    let _ = tx2.send(DaemonCmd::RenameChannel {
                                        channel_id: cid2.clone(),
                                        name: new_name,
                                    });
                                },
                            );
                        });
                        pbox.append(&ren_btn);

                        pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

                        let is_default = cid_m == "general";
                        let manage_btn =
                            gtk4::Button::with_label(&format!("{} ▸", st.channel_manage_submenu));
                        manage_btn.add_css_class("flat");
                        let sub_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                        sub_box.set_margin_start(12);
                        sub_box.set_visible(false);

                        let del_btn = gtk4::Button::with_label(st.delete_channel_btn);
                        del_btn.add_css_class("flat");
                        del_btn.add_css_class("wl-danger-btn");
                        if is_default {
                            del_btn.set_sensitive(false);
                            del_btn.set_tooltip_text(Some(st.default_channel_no_delete_tip));
                        } else {
                            let pop_w = pop.downgrade();
                            let win_d = win_m.clone();
                            let tx_d = tx_m.clone();
                            let cid_d = cid_m.clone();
                            let cname_d = cname_m.clone();
                            let def_d = def_name_m.clone();
                            let ch_d = ch_ref_m.clone();
                            let ct_d = ct_m.clone();
                            let ns_d = needs_scroll_m.clone();
                            del_btn.connect_clicked(move |_| {
                                if let Some(p) = pop_w.upgrade() {
                                    p.popdown();
                                }
                                let tx2 = tx_d.clone();
                                let cid2 = cid_d.clone();
                                let ch2 = ch_d.clone();
                                let ct2 = ct_d.clone();
                                let def2 = def_d.clone();
                                let ns2 = ns_d.clone();
                                dialogs::confirm_delete_channel(
                                    &win_d,
                                    &format!("{} #{cname_d}", st.delete_channel_btn),
                                    &format!("{} #{cname_d}?", st.delete_channel_prompt_prefix),
                                    &format!("{} (#{def_d})", st.delete_channel_merge_prefix),
                                    st.confirm_delete_channel_btn,
                                    st.cancel,
                                    move |merge_to_default| {
                                        if *ch2.borrow() == cid2 {
                                            *ch2.borrow_mut() = "general".to_string();
                                            ct2.set_text(&format!("#{def2}"));
                                            ns2.set(true);
                                        }
                                        let _ = tx2.send(DaemonCmd::DeleteChannel {
                                            channel_id: cid2.clone(),
                                            move_messages_to_general: merge_to_default,
                                        });
                                    },
                                );
                            });
                        }
                        sub_box.append(&del_btn);
                        {
                            let sb = sub_box.clone();
                            let mb = manage_btn.clone();
                            let lbl_txt = st.channel_manage_submenu;
                            manage_btn.connect_clicked(move |_| {
                                let next = !sb.is_visible();
                                sb.set_visible(next);
                                mb.set_label(&format!(
                                    "{lbl_txt} {}",
                                    if next { "▾" } else { "▸" }
                                ));
                            });
                        }
                        pbox.append(&manage_btn);
                        pbox.append(&sub_box);

                        pop.set_child(Some(&pbox));
                        pop.connect_closed(|p| p.unparent());
                        pop.popup();
                    });
                    b.add_controller(rclick);
                    ch_list_r.append(&b);
                }

                // Peers list (GPUI-aligned compact card + unified left/right-click detail popover)
                clear_listbox(&peer_list_r);
                for p in cached_p.borrow().iter() {
                    let eps_joined = p.endpoints.join(", ");
                    if !needle.is_empty()
                        && !p.display_name.to_ascii_lowercase().contains(&needle)
                        && !p.fingerprint.to_ascii_lowercase().contains(&needle)
                        && !eps_joined.to_ascii_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    let online = p.state == ipc::PeerConnectionState::Online as i32;
                    let role = if p.role == NodeRole::Light as i32 {
                        s.role_light
                    } else {
                        s.role_full
                    };
                    let display_name = if p.is_self {
                        format!("{} {}", p.display_name, s.self_suffix)
                    } else {
                        p.display_name.clone()
                    };

                    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                    card.add_css_class("wl-peer-card");

                    let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
                    let dot_lbl = gtk4::Label::new(Some(if online { "●" } else { "○" }));
                    dot_lbl.add_css_class(if online {
                        "wl-peer-dot-on"
                    } else {
                        "wl-peer-dot-off"
                    });
                    let name_lbl = gtk4::Label::new(Some(&display_name));
                    name_lbl.set_halign(gtk4::Align::Start);
                    name_lbl.set_hexpand(true);
                    name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    let role_lbl = gtk4::Label::new(Some(role));
                    role_lbl.add_css_class("wl-peer-role");
                    top_row.append(&dot_lbl);
                    top_row.append(&name_lbl);
                    top_row.append(&role_lbl);

                    let sub_lbl = gtk4::Label::new(Some(&format!(
                        "{}ms | MTU {}",
                        p.rtt_ms, p.effective_mtu
                    )));
                    sub_lbl.set_halign(gtk4::Align::Start);
                    sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    sub_lbl.add_css_class("wl-peer-sub");

                    card.append(&top_row);
                    card.append(&sub_lbl);

                    // Left-click AND right-click both open the unified Peer Detail & Action Popover
                    let open_peer_popover = {
                        let peer_clone = p.clone();
                        let tx_c = tx_r.clone();
                        let win_c = win_r.clone();
                        let ui_c = ui_st_r.clone();
                        let cache_c = cache_mix_r.clone();
                        let br_c = br_r.clone();
                        let fps_c = fps_r.clone();
                        let ch_c = ch_ref_r.clone();
                        let bl_c = bl_r.clone();
                        Rc::new(move |parent_w: &gtk4::Widget, x: f64, y: f64| {
                            let st = Strings::for_pref(ui_c.borrow().language);
                            let pop = gtk4::Popover::new();
                            pop.set_parent(parent_w);
                            pop.set_pointing_to(Some(&gdk::Rectangle::new(
                                x as i32, y as i32, 1, 1,
                            )));
                            let pbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);

                            // Top read-only peer details (link kind, endpoint, fingerprint)
                            let detail_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                            detail_box.add_css_class("wl-peer-detail-box");
                            let link_lbl = st.adapter_kind_label(peer_clone.link_kind);
                            let state_lbl = st.peer_state_label(peer_clone.state);
                            let eps_txt = if peer_clone.endpoints.is_empty() {
                                "-".to_string()
                            } else {
                                peer_clone.endpoints.join(", ")
                            };
                            let d_head = gtk4::Label::new(Some(&format!(
                                "{} · {}",
                                peer_clone.display_name, state_lbl
                            )));
                            d_head.set_halign(gtk4::Align::Start);
                            let d_link = gtk4::Label::new(Some(&format!(
                                "{}: {} ({}ms · MTU {})",
                                st.peer_detail_link,
                                link_lbl,
                                peer_clone.rtt_ms,
                                peer_clone.effective_mtu
                            )));
                            d_link.set_halign(gtk4::Align::Start);
                            d_link.add_css_class("wl-peer-sub");
                            let d_ep = gtk4::Label::new(Some(&format!(
                                "{}: {}",
                                st.peer_detail_endpoint, eps_txt
                            )));
                            d_ep.set_halign(gtk4::Align::Start);
                            d_ep.set_max_width_chars(34);
                            d_ep.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                            d_ep.add_css_class("wl-peer-sub");
                            let d_fp = gtk4::Label::new(Some(&format!(
                                "{}: {}",
                                st.peer_detail_fingerprint, peer_clone.fingerprint
                            )));
                            d_fp.set_halign(gtk4::Align::Start);
                            d_fp.add_css_class("wl-peer-sub");
                            detail_box.append(&d_head);
                            detail_box.append(&d_link);
                            detail_box.append(&d_ep);
                            detail_box.append(&d_fp);
                            pbox.append(&detail_box);
                            pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

                            if !peer_clone.endpoints.is_empty() {
                                let copy_ep = gtk4::Button::with_label(st.copy_peer_address);
                                copy_ep.add_css_class("flat");
                                let pop_w = pop.downgrade();
                                let win_cc = win_c.clone();
                                let bl_cc = bl_c.clone();
                                let eps_c = eps_txt.clone();
                                let copied = st.text_copied;
                                copy_ep.connect_clicked(move |_| {
                                    if let Some(p) = pop_w.upgrade() {
                                        p.popdown();
                                    }
                                    win_cc.clipboard().set_text(&eps_c);
                                    bl_cc.set_text(copied);
                                });
                                pbox.append(&copy_ep);
                            }

                            let copy_p = gtk4::Button::with_label(st.copy_peer_info);
                            copy_p.add_css_class("flat");
                            {
                                let pop_w = pop.downgrade();
                                let win_cc = win_c.clone();
                                let bl_cc = bl_c.clone();
                                let info = format!(
                                    "{} ({}) {}",
                                    peer_clone.display_name,
                                    peer_clone.fingerprint,
                                    eps_txt
                                );
                                let copied = st.text_copied;
                                copy_p.connect_clicked(move |_| {
                                    if let Some(p) = pop_w.upgrade() {
                                        p.popdown();
                                    }
                                    win_cc.clipboard().set_text(&info);
                                    bl_cc.set_text(copied);
                                });
                            }
                            pbox.append(&copy_p);

                            if !peer_clone.is_self {
                                pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                                let (pvol, pmut) = cache_c
                                    .borrow()
                                    .get(&peer_clone.node_id)
                                    .copied()
                                    .unwrap_or((1.0, false));
                                let mix_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                                let m_lbl = gtk4::Label::new(Some(&format!(
                                    "{}: {:.0}%",
                                    st.peer_voice_mix,
                                    pvol * 100.0
                                )));
                                let md = gtk4::Button::with_label("-");
                                let mu = gtk4::Button::with_label("+");
                                let mm = gtk4::Button::with_label(if pmut { "🔇" } else { "🔊" });
                                for (b, dlt) in [(&md, -0.1_f32), (&mu, 0.1_f32)] {
                                    let nid = peer_clone.node_id.clone();
                                    let cc = cache_c.clone();
                                    let txc = tx_c.clone();
                                    let chc = ch_c.clone();
                                    let ml = m_lbl.clone();
                                    let prefix = st.peer_voice_mix;
                                    b.connect_clicked(move |_| {
                                        let cur = cc.borrow().get(&nid).copied().unwrap_or((1.0, false));
                                        let nv = ((cur.0 + dlt).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                        cc.borrow_mut().insert(nid.clone(), (nv, cur.1));
                                        ml.set_text(&format!("{prefix}: {:.0}%", nv * 100.0));
                                        let _ = txc.send(DaemonCmd::VoiceAction {
                                            action: "set_peer_mix".into(),
                                            room_id: chc.borrow().clone(),
                                            flag: cur.1,
                                            volume: nv,
                                            vad_threshold_db: -45.0,
                                            quality_preset: String::new(),
                                            target_node_id: nid.clone(),
                                        });
                                    });
                                }
                                {
                                    let nid = peer_clone.node_id.clone();
                                    let cc = cache_c.clone();
                                    let txc = tx_c.clone();
                                    let chc = ch_c.clone();
                                    mm.connect_clicked(move |mb| {
                                        let cur = cc.borrow().get(&nid).copied().unwrap_or((1.0, false));
                                        let nm = !cur.1;
                                        cc.borrow_mut().insert(nid.clone(), (cur.0, nm));
                                        mb.set_label(if nm { "🔇" } else { "🔊" });
                                        let _ = txc.send(DaemonCmd::VoiceAction {
                                            action: "set_peer_mix".into(),
                                            room_id: chc.borrow().clone(),
                                            flag: nm,
                                            volume: cur.0,
                                            vad_threshold_db: -45.0,
                                            quality_preset: String::new(),
                                            target_node_id: nid.clone(),
                                        });
                                    });
                                }
                                mix_row.append(&m_lbl);
                                mix_row.append(&md);
                                mix_row.append(&mu);
                                mix_row.append(&mm);
                                pbox.append(&mix_row);

                                let watch_p = gtk4::Button::with_label(st.watch_peer_screen);
                                watch_p.add_css_class("flat");
                                watch_p.set_sensitive(
                                    peer_clone.state == ipc::PeerConnectionState::Online as i32,
                                );
                                let pop_w = pop.downgrade();
                                let nid = peer_clone.node_id.clone();
                                let txc = tx_c.clone();
                                let brv = br_c.get();
                                let fpsv = fps_c.get();
                                watch_p.connect_clicked(move |_| {
                                    if let Some(p) = pop_w.upgrade() {
                                        p.popdown();
                                    }
                                    let _ = txc.send(DaemonCmd::ScreenShareAction {
                                        action: "watch".into(),
                                        target_node_id: nid.clone(),
                                        bitrate_mbps: brv,
                                        fps: fpsv,
                                    });
                                });
                                pbox.append(&watch_p);

                                pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                                let rm_p = gtk4::Button::with_label(st.remove_peer);
                                rm_p.add_css_class("flat");
                                rm_p.add_css_class("wl-danger-btn");
                                let pop_w = pop.downgrade();
                                let win_cc = win_c.clone();
                                let txc = tx_c.clone();
                                let nid = peer_clone.node_id.clone();
                                let pname = peer_clone.display_name.clone();
                                rm_p.connect_clicked(move |_| {
                                    if let Some(p) = pop_w.upgrade() {
                                        p.popdown();
                                    }
                                    let txc2 = txc.clone();
                                    let nid2 = nid.clone();
                                    dialogs::confirm_danger(
                                        &win_cc,
                                        st.remove_peer,
                                        &format!("{} ({pname})", st.confirm_remove_peer),
                                        st.confirm_action,
                                        st.cancel,
                                        move || {
                                            let _ = txc2.send(DaemonCmd::RemovePeer {
                                                node_id: nid2.clone(),
                                            });
                                        },
                                    );
                                });
                                pbox.append(&rm_p);
                            }

                            pop.set_child(Some(&pbox));
                            pop.connect_closed(|p| p.unparent());
                            pop.popup();
                        })
                    };

                    for btn_num in [1u32, 3u32] {
                        let click = gtk4::GestureClick::new();
                        click.set_button(btn_num);
                        let open_fn = open_peer_popover.clone();
                        click.connect_pressed(move |gesture, _, x, y| {
                            if let Some(w) = gesture.widget() {
                                open_fn(&w, x, y);
                            }
                        });
                        card.add_controller(click);
                    }

                    peer_list_r.append(&card);
                }
            })
        };

        {
            let rb = rebuild_sidebar_fn.clone();
            sidebar_filter_entry.connect_changed(move |_| rb());
        }

        let comp_ui = composer_view.clone();
        let banner_ui = banner_lbl.clone();
        let name_entry_ui = name_entry.clone();
        let hz_btns_ui = hz_btns.clone();
        let avatar_map_ui = avatar_map.clone();
        let self_avatar_ui = self_avatar_path.clone();
        let avatar_preview_ui = avatar_preview_slot.clone();
        let mut last_msg_render_locale: Option<Locale> = None;
        let mut last_avatar_map_snapshot: HashMap<Vec<u8>, String> = HashMap::new();

        glib::MainContext::default().spawn_local(async move {
            while let Some(upd) = upd_rx.recv().await {
                let s = Strings::for_pref(ui_state.borrow().language);
                match upd {
                    DaemonUpdate::Connected(ver) => {
                        *daemon_version_cell.borrow_mut() = ver.clone();
                        conn_label.remove_css_class("wl-conn-err");
                        conn_label.remove_css_class("wl-conn-warn");
                        conn_label.add_css_class("wl-conn-ok");
                        conn_label.set_text(&format!("● {} (v{ver})", s.connected));
                        core_ver_lbl.set_text(&format!("{}: wireloomd v{ver}", s.core_version_label));
                        let saved_ar = ui_state.borrow().forza_auto_reset;
                        let _ = cmd_for_ui.send(DaemonCmd::ForzaAction {
                            action: "set_options".into(),
                            demo_hz: forza_state.borrow().demo_hz,
                            game_profile: String::new(),
                            use_imperial: None,
                            recording: None,
                            auto_reset: Some(saved_ar),
                            primary_driver_id: String::new(),
                            secondary_driver_id: String::new(),
                            car_ordinal: 0,
                            custom_name: String::new(),
                            channel_id: ch_for_ui.borrow().clone(),
                            udp_ports: vec![],
                        });
                    }
                    DaemonUpdate::Disconnected(reason) => {
                        daemon_version_cell.borrow_mut().clear();
                        conn_label.remove_css_class("wl-conn-ok");
                        conn_label.remove_css_class("wl-conn-warn");
                        conn_label.add_css_class("wl-conn-err");
                        conn_label.set_text(&format!("● {}: {reason}", s.offline));
                        core_ver_lbl
                            .set_text(&format!("{}: {}", s.core_version_label, s.not_connected));
                    }
                    DaemonUpdate::Snapshot {
                        node_summary,
                        local_display_name,
                        cluster_initialized,
                        channels,
                        peers,
                        messages,
                        has_more_messages,
                        files,
                        adapters,
                    } => {
                        cluster_initialized_cell.set(cluster_initialized);
                        node_label.set_text(&node_summary);
                        if !local_display_name.is_empty()
                            && *local_display_name_seen.borrow() != local_display_name
                        {
                            *local_display_name_seen.borrow_mut() = local_display_name.clone();
                            if name_entry_ui.text().trim().is_empty() {
                                name_entry_ui.set_text(&local_display_name);
                            }
                        }

                        // Cache & render filtered Channels + Peers sidebar + Avatar map
                        let cur_ch = ch_for_ui.borrow().clone();
                        *cached_channels.borrow_mut() = channels;
                        *cached_peers.borrow_mut() = peers.clone();
                        {
                            let mut am = avatar_map_ui.borrow_mut();
                            am.clear();
                            let mut self_av = String::new();
                            for p in &peers {
                                if !p.avatar_local_path.is_empty() {
                                    am.insert(p.node_id.clone(), p.avatar_local_path.clone());
                                    if p.is_self {
                                        self_av = p.avatar_local_path.clone();
                                    }
                                }
                            }
                            if *self_avatar_ui.borrow() != self_av || avatar_preview_ui.first_child().is_none() {
                                *self_avatar_ui.borrow_mut() = self_av.clone();
                                while let Some(ch) = avatar_preview_ui.first_child() {
                                    avatar_preview_ui.remove(&ch);
                                }
                                let preview_w = build_avatar_widget(
                                    &local_display_name,
                                    &local_display_name,
                                    &self_av,
                                    44,
                                );
                                avatar_preview_ui.append(&preview_w);
                            }
                        }
                        rebuild_sidebar_fn();

                        // Per-Peer Mix in right inspector
                        clear_listbox(&peer_mix_list);
                        remote_peers_cache.borrow_mut().clear();
                        let mut remote_mix_count = 0usize;
                        for p in peers {
                            if !p.is_self {
                                remote_mix_count += 1;
                                remote_peers_cache
                                    .borrow_mut()
                                    .push((p.node_id.clone(), p.display_name.clone()));

                                let (pvol, pmut) = peer_mix_cache
                                    .borrow()
                                    .get(&p.node_id)
                                    .copied()
                                    .unwrap_or((1.0, false));
                                let mrow = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
                                let mlbl = gtk4::Label::new(Some(&p.display_name));
                                mlbl.set_halign(gtk4::Align::Start);
                                mlbl.set_hexpand(true);
                                mlbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                                let mvlbl = gtk4::Label::new(Some(&format!("{:.0}%", pvol * 100.0)));
                                let md_btn = gtk4::Button::with_label("-");
                                let mu_btn = gtk4::Button::with_label("+");
                                let mm_btn = gtk4::Button::with_label(if pmut { "🔇" } else { "🔊" });
                                for (b, dlt) in [(&md_btn, -0.1_f32), (&mu_btn, 0.1_f32)] {
                                    let nid_c = p.node_id.clone();
                                    let cache_c = peer_mix_cache.clone();
                                    let tx_c = cmd_for_ui.clone();
                                    let ch_c = ch_for_ui.clone();
                                    let vl_c = mvlbl.clone();
                                    b.connect_clicked(move |_| {
                                        let cur = cache_c
                                            .borrow()
                                            .get(&nid_c)
                                            .copied()
                                            .unwrap_or((1.0, false));
                                        let nv = ((cur.0 + dlt).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                        cache_c.borrow_mut().insert(nid_c.clone(), (nv, cur.1));
                                        vl_c.set_text(&format!("{:.0}%", nv * 100.0));
                                        let _ = tx_c.send(DaemonCmd::VoiceAction {
                                            action: "set_peer_mix".into(),
                                            room_id: ch_c.borrow().clone(),
                                            flag: cur.1,
                                            volume: nv,
                                            vad_threshold_db: -45.0,
                                            quality_preset: String::new(),
                                            target_node_id: nid_c.clone(),
                                        });
                                    });
                                }
                                {
                                    let nid_c = p.node_id.clone();
                                    let cache_c = peer_mix_cache.clone();
                                    let tx_c = cmd_for_ui.clone();
                                    let ch_c = ch_for_ui.clone();
                                    mm_btn.connect_clicked(move |mb_c| {
                                        let cur = cache_c
                                            .borrow()
                                            .get(&nid_c)
                                            .copied()
                                            .unwrap_or((1.0, false));
                                        let nm = !cur.1;
                                        cache_c.borrow_mut().insert(nid_c.clone(), (cur.0, nm));
                                        mb_c.set_label(if nm { "🔇" } else { "🔊" });
                                        let _ = tx_c.send(DaemonCmd::VoiceAction {
                                            action: "set_peer_mix".into(),
                                            room_id: ch_c.borrow().clone(),
                                            flag: nm,
                                            volume: cur.0,
                                            vad_threshold_db: -45.0,
                                            quality_preset: String::new(),
                                            target_node_id: nid_c.clone(),
                                        });
                                    });
                                }
                                mrow.append(&mlbl);
                                mrow.append(&md_btn);
                                mrow.append(&mvlbl);
                                mrow.append(&mu_btn);
                                mrow.append(&mm_btn);
                                peer_mix_list.append(&mrow);
                            }
                        }
                        if remote_mix_count == 0 {
                            let empty_lbl = gtk4::Label::new(Some(s.peer_mix_empty));
                            empty_lbl.set_halign(gtk4::Align::Start);
                            peer_mix_list.append(&empty_lbl);
                        }

                        // Chat messages: skip costly DOM + image rebuild when unchanged (e.g. PeerPresenceChanged snapshots)
                        let avatars_changed = *avatar_map_ui.borrow() != last_avatar_map_snapshot;
                        let msgs_changed = messages != *loaded_messages.borrow()
                            || has_more_messages != has_older_messages.get()
                            || chat_needs_initial_scroll.get()
                            || last_msg_render_locale != Some(s.locale)
                            || avatars_changed
                            || msg_list.first_child().is_none();
                        if msgs_changed {
                            *loaded_messages.borrow_mut() = messages.clone();
                            has_older_messages.set(has_more_messages);
                            loading_older_messages.set(false);
                            last_msg_render_locale = Some(s.locale);
                            last_avatar_map_snapshot = avatar_map_ui.borrow().clone();
                            rebuild_msg_list(
                                &win_for_ui,
                                &msg_list,
                                &loaded_messages.borrow(),
                                has_older_messages.get(),
                                &cur_ch,
                                &msg_timestamps,
                                &msg_rows,
                                &avatar_map_ui.borrow(),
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
                        }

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

                        // Files list + Right-Click Context Menu (`ctx.file`) + Confirmed Delete
                        clear_listbox(&file_list);
                        if files.is_empty() {
                            let empty_lbl = gtk4::Label::new(Some(s.files_empty));
                            empty_lbl.set_halign(gtk4::Align::Start);
                            empty_lbl.set_wrap(true);
                            file_list.append(&empty_lbl);
                        }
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
                            row.append(&lbl);
                            row.append(&fetch_btn);

                            // Attach Right-Click Context Menu (`ctx.file`)
                            {
                                let rclick = gtk4::GestureClick::new();
                                rclick.set_button(3);
                                let fid_c = f.file_id.clone();
                                let fname_c = f.filename.clone();
                                let tx_c = cmd_for_ui.clone();
                                let win_c = win_for_ui.clone();
                                let ui_c = ui_state.clone();
                                rclick.connect_pressed(move |gesture, _, x, y| {
                                    let Some(parent_w) = gesture.widget() else {
                                        return;
                                    };
                                    let st = Strings::for_pref(ui_c.borrow().language);
                                    let pop = gtk4::Popover::new();
                                    pop.set_parent(&parent_w);
                                    pop.set_pointing_to(Some(&gdk::Rectangle::new(
                                        x as i32, y as i32, 1, 1,
                                    )));
                                    let pbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);

                                    let b_fetch = gtk4::Button::with_label(st.fetch);
                                    b_fetch.add_css_class("flat");
                                    {
                                        let pop_w = pop.downgrade();
                                        let txc = tx_c.clone();
                                        let fid2 = fid_c.clone();
                                        let fn2 = fname_c.clone();
                                        b_fetch.connect_clicked(move |_| {
                                            if let Some(p) = pop_w.upgrade() {
                                                p.popdown();
                                            }
                                            let _ = txc.send(DaemonCmd::FetchFile {
                                                file_id: fid2.clone(),
                                                filename: fn2.clone(),
                                            });
                                        });
                                    }
                                    let b_stat = gtk4::Button::with_label(st.inspect_file_status);
                                    b_stat.add_css_class("flat");
                                    {
                                        let pop_w = pop.downgrade();
                                        let txc = tx_c.clone();
                                        let fid2 = fid_c.clone();
                                        b_stat.connect_clicked(move |_| {
                                            if let Some(p) = pop_w.upgrade() {
                                                p.popdown();
                                            }
                                            let _ = txc.send(DaemonCmd::GetFileStatus {
                                                file_id: fid2.clone(),
                                            });
                                        });
                                    }
                                    let b_del = gtk4::Button::with_label(st.delete_file);
                                    b_del.add_css_class("flat");
                                    b_del.add_css_class("wl-danger-btn");
                                    {
                                        let pop_w = pop.downgrade();
                                        let win_cc = win_c.clone();
                                        let txc = tx_c.clone();
                                        let fid2 = fid_c.clone();
                                        let fn2 = fname_c.clone();
                                        b_del.connect_clicked(move |_| {
                                            if let Some(p) = pop_w.upgrade() {
                                                p.popdown();
                                            }
                                            let txc2 = txc.clone();
                                            let fid3 = fid2.clone();
                                            dialogs::confirm_danger(
                                                &win_cc,
                                                st.delete_file,
                                                &format!("{} ({fn2})", st.confirm_delete_file),
                                                st.confirm_action,
                                                st.cancel,
                                                move || {
                                                    let _ = txc2.send(DaemonCmd::DeleteFile {
                                                        file_id: fid3.clone(),
                                                    });
                                                },
                                            );
                                        });
                                    }
                                    pbox.append(&b_fetch);
                                    pbox.append(&b_stat);
                                    pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                                    pbox.append(&b_del);
                                    pop.set_child(Some(&pbox));
                                    pop.connect_closed(|p| p.unparent());
                                    pop.popup();
                                });
                                row.add_controller(rclick);
                            }

                            file_list.append(&row);
                        }

                        // Network Adapters + Right-Click Context Menu (`ctx.adapter` with SetAdapterOverride!)
                        clear_listbox(&ad_list);
                        for a in adapters {
                            let kind_enum = ipc::AdapterKind::try_from(a.kind)
                                .unwrap_or(ipc::AdapterKind::Other);
                            let kind_txt = if kind_enum == ipc::AdapterKind::ProxyTun {
                                s.adapter_proxy_excluded
                            } else {
                                s.adapter_kind_label(a.kind)
                            };
                            let star = if a.is_selected_bind { "★ " } else { "" };
                            let txt = format!(
                                "{star}{} — {kind_txt}\n  {}/{} | MTU {} | {}",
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

                            // Attach Right-Click Context Menu (`ctx.adapter`)
                            {
                                let rclick = gtk4::GestureClick::new();
                                rclick.set_button(3);
                                let ad_clone = a.clone();
                                let tx_c = cmd_for_ui.clone();
                                let ui_c = ui_state.clone();
                                rclick.connect_pressed(move |gesture, _, x, y| {
                                    let Some(parent_w) = gesture.widget() else {
                                        return;
                                    };
                                    let st = Strings::for_pref(ui_c.borrow().language);
                                    let pop = gtk4::Popover::new();
                                    pop.set_parent(&parent_w);
                                    pop.set_pointing_to(Some(&gdk::Rectangle::new(
                                        x as i32, y as i32, 1, 1,
                                    )));
                                    let pbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);

                                    if ad_clone.is_up
                                        && !ad_clone.is_selected_bind
                                        && ad_clone.kind != ipc::AdapterKind::ProxyTun as i32
                                    {
                                        let b_bind = gtk4::Button::with_label(st.bind);
                                        b_bind.add_css_class("flat");
                                        let pop_w = pop.downgrade();
                                        let ip = ad_clone.ipv4_address.clone();
                                        let txc = tx_c.clone();
                                        b_bind.connect_clicked(move |_| {
                                            if let Some(p) = pop_w.upgrade() {
                                                p.popdown();
                                            }
                                            let _ = txc.send(DaemonCmd::SelectBindAdapter(ip.clone()));
                                        });
                                        pbox.append(&b_bind);
                                        pbox.append(&gtk4::Separator::new(
                                            gtk4::Orientation::Horizontal,
                                        ));
                                    }

                                    let hdr = gtk4::Label::new(Some(st.override_adapter));
                                    hdr.set_halign(gtk4::Align::Start);
                                    pbox.append(&hdr);
                                    for (lbl_txt, kind_val) in [
                                        (st.adapter_kind_wireguard, ipc::AdapterKind::WireguardTun as i32),
                                        (st.adapter_kind_lan, ipc::AdapterKind::PhysicalLan as i32),
                                        (st.adapter_kind_proxy, ipc::AdapterKind::ProxyTun as i32),
                                        (st.adapter_kind_bridge, ipc::AdapterKind::VirtualBridge as i32),
                                        (st.clear_override, ipc::AdapterKind::Unspecified as i32),
                                    ] {
                                        let b = gtk4::Button::with_label(lbl_txt);
                                        b.add_css_class("flat");
                                        let pop_w = pop.downgrade();
                                        let txc = tx_c.clone();
                                        let aname = ad_clone.name.clone();
                                        b.connect_clicked(move |_| {
                                            if let Some(p) = pop_w.upgrade() {
                                                p.popdown();
                                            }
                                            let _ = txc.send(DaemonCmd::SetAdapterOverride {
                                                adapter_id_or_name: aname.clone(),
                                                kind: kind_val,
                                            });
                                        });
                                        pbox.append(&b);
                                    }

                                    pop.set_child(Some(&pbox));
                                    pop.connect_closed(|p| p.unparent());
                                    pop.popup();
                                });
                                row.add_controller(rclick);
                            }

                            ad_list.append(&row);
                        }
                    }
                    DaemonUpdate::OlderMessages {
                        channel_id,
                        messages,
                        has_more,
                    } => {
                        loading_older_messages.set(false);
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
                                &win_for_ui,
                                &msg_list,
                                &cur,
                                has_more,
                                &channel_id,
                                &msg_timestamps,
                                &msg_rows,
                                &avatar_map_ui.borrow(),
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
                        let already_seen = loaded_messages
                            .borrow()
                            .iter()
                            .any(|x| x.event_id == m.event_id);
                        let chat_visible = matches!(
                            active_workspace.get(),
                            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
                        );
                        let actively_reading = win_for_ui.is_active()
                            && chat_visible
                            && chat_at_bottom.get()
                            && m.channel_id == *ch_for_ui.borrow();
                        if !m.is_self
                            && !m.is_deleted
                            && !m.is_edited
                            && !already_seen
                            && !actively_reading
                        {
                            let notify_body = if m.body_text.trim().is_empty()
                                && !m.attachment_filename.is_empty()
                            {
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
                                if let Some(slot) = cur.iter_mut().find(|x| x.event_id == m.event_id)
                                {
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
                                    &win_for_ui,
                                    &msg_list,
                                    &loaded_messages.borrow(),
                                    has_older_messages.get(),
                                    &cur_ch,
                                    &msg_timestamps,
                                    &msg_rows,
                                    &avatar_map_ui.borrow(),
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
                                    &win_for_ui,
                                    &msg_list,
                                    &m,
                                    &msg_rows,
                                    &avatar_map_ui.borrow(),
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
                        if master_volume > 0.001 || voice_vol_cell.get() != 0.0 {
                            voice_vol_cell.set(master_volume.clamp(0.0, 2.0));
                        }
                        if vad_threshold_db < -1.0 {
                            voice_vad_cell.set(vad_threshold_db.clamp(-80.0, -10.0));
                        }
                        if !quality_preset.is_empty() {
                            *voice_quality_cell.borrow_mut() = quality_preset.clone();
                            for (b, c, l) in &vq_btns {
                                b.set_label(&if *c == quality_preset {
                                    format!("[{l}]")
                                } else {
                                    (*l).to_string()
                                });
                            }
                        }
                        apply_language_labels();
                    }
                    DaemonUpdate::GameState(st) => {
                        let s = Strings::for_pref(ui_state.borrow().language);
                        games_alert_dot.set_visible(st.your_turn_alert);
                        games_widget.apply_state(*st, s);
                    }
                    DaemonUpdate::ForzaState {
                        active,
                        udp_listening,
                        demo_active,
                        demo_dual,
                        demo_hz,
                        use_imperial,
                        recording,
                        auto_reset,
                        game_profile,
                        shm_path,
                        udp_ports,
                        driver_count,
                        udp_packets_total: _,
                    } => {
                        {
                            let mut g = forza_state.borrow_mut();
                            g.streaming = active;
                            g.udp_listening = udp_listening;
                            g.demo_active = demo_active;
                            g.demo_dual = demo_dual;
                            if demo_hz > 0 {
                                g.demo_hz = demo_hz;
                            }
                            g.use_imperial = use_imperial;
                            g.recording = recording;
                            g.auto_reset_enabled = auto_reset;
                            if !game_profile.is_empty() {
                                g.game_profile = game_profile;
                            }
                            if !shm_path.is_empty() {
                                g.shm_path = Some(shm_path);
                            }
                            if !udp_ports.is_empty() {
                                g.udp_ports = udp_ports.clone();
                            }
                            g.driver_count = driver_count;
                            g.last_gen = 0;
                            let _ = g.poll_shm();
                        }
                        let cur_hz = forza_state.borrow().demo_hz;
                        for (b, h) in &hz_btns_ui {
                            b.set_label(&if *h == cur_hz {
                                format!("[{h}Hz]")
                            } else {
                                format!("{h}Hz")
                            });
                        }
                        if !active {
                            let ports_str = udp_ports
                                .iter()
                                .map(|p| p.to_string())
                                .collect::<Vec<_>>()
                                .join(",");
                            if udp_listening && !ports_str.is_empty() {
                                forza_badge_lbl
                                    .set_label(&format!("○ {} | UDP {ports_str}", s.forza_idle));
                            } else {
                                forza_badge_lbl.set_label(&format!("○ {}", s.forza_idle));
                            }
                        }
                        apply_language_labels();
                        if active && active_workspace.get() == ActiveWorkspace::Forza {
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
                        mo_copy_sb_btn.set_visible(has_json);
                    }
                    DaemonUpdate::ScreenState {
                        sharing,
                        watching,
                        codec,
                        mtu,
                        zero_copy,
                    } => {
                        screen_sharing_cell.set(sharing);
                        screen_watching_cell.set(watching);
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
                        voice_deafened,
                        screen_sharing,
                        screen_watching,
                    } => {
                        let media_changed = voice_active_cell.get() != voice_active
                            || voice_deafened_cell.get() != voice_deafened
                            || screen_sharing_cell.get() != screen_sharing
                            || screen_watching_cell.get() != screen_watching;
                        voice_active_cell.set(voice_active);
                        voice_deafened_cell.set(voice_deafened);
                        screen_sharing_cell.set(screen_sharing);
                        screen_watching_cell.set(screen_watching);
                        if !screen_sharing && !screen_watching {
                            screen_state_lbl.set_text(s.screen_idle);
                        }
                        if media_changed {
                            apply_language_labels();
                        }
                        telemetry_lbl.set_text(text.as_deref().unwrap_or(s.telemetry_idle));
                    }
                    DaemonUpdate::Banner(b) => banner_ui.set_text(&b),
                    DaemonUpdate::InviteGenerated(inv) => {
                        *last_invite_cell.borrow_mut() = inv.clone();
                        invite_out.set_text(&inv);
                        win_for_ui.clipboard().set_text(&inv);
                        banner_ui.set_text(s.invite_copied);
                    }
                }
            }
        });

        window.present();
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_msg_list(
        win: &adw::ApplicationWindow,
        msg_list: &gtk4::ListBox,
        messages: &[ipc::ChatMessage],
        has_more: bool,
        cur_ch: &str,
        msg_timestamps: &Rc<RefCell<Vec<u64>>>,
        msg_rows: &Rc<RefCell<HashMap<Vec<u8>, gtk4::Box>>>,
        avatar_map: &HashMap<Vec<u8>, String>,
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
                win,
                msg_list,
                m,
                msg_rows,
                avatar_map,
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

    fn avatar_palette_class(seed: &str) -> &'static str {
        let rgb = avatar_bg_rgb(seed);
        let idx = AVATAR_PALETTE
            .iter()
            .position(|&c| c == rgb)
            .unwrap_or(0);
        const CLASSES: [&str; 12] = [
            "wl-av-0", "wl-av-1", "wl-av-2", "wl-av-3", "wl-av-4", "wl-av-5",
            "wl-av-6", "wl-av-7", "wl-av-8", "wl-av-9", "wl-av-10", "wl-av-11",
        ];
        CLASSES[idx % CLASSES.len()]
    }

    fn build_avatar_widget(seed: &str, name: &str, avatar_path: &str, dim: i32) -> gtk4::Widget {
        if !avatar_path.is_empty() && std::path::Path::new(avatar_path).is_file() {
            let wrap = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            wrap.add_css_class("wl-avatar-img-wrap");
            wrap.set_overflow(gtk4::Overflow::Hidden);
            wrap.set_size_request(dim, dim);
            wrap.set_halign(gtk4::Align::Center);
            wrap.set_valign(gtk4::Align::Center);
            let pic = gtk4::Picture::for_filename(avatar_path);
            pic.set_content_fit(gtk4::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_size_request(dim, dim);
            wrap.append(&pic);
            return wrap.upcast();
        }
        let init_str: String = name
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string());
        let lbl = gtk4::Label::new(Some(&init_str));
        lbl.set_halign(gtk4::Align::Center);
        lbl.set_valign(gtk4::Align::Center);
        lbl.add_css_class(if dim >= 40 { "wl-avatar-lg" } else { "wl-avatar" });
        lbl.add_css_class(avatar_palette_class(if seed.is_empty() { name } else { seed }));
        lbl.upcast()
    }

    #[allow(clippy::too_many_arguments)]
    fn append_msg_row(
        win: &adw::ApplicationWindow,
        msg_list: &gtk4::ListBox,
        m: &ipc::ChatMessage,
        msg_rows: &Rc<RefCell<HashMap<Vec<u8>, gtk4::Box>>>,
        avatar_map: &HashMap<Vec<u8>, String>,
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
        let seed_hex = if m.sender_node_id.is_empty() {
            m.sender_name.clone()
        } else {
            encode_hex(&m.sender_node_id)
        };
        let custom_av = avatar_map
            .get(&m.sender_node_id)
            .map(|s| s.as_str())
            .unwrap_or("");
        let avatar_w = build_avatar_widget(&seed_hex, &m.sender_name, custom_av, 24);
        top.append(&avatar_w);

        let sender_lbl = gtk4::Label::new(None);
        let sender_col = if m.is_self { "#7dd3fc" } else { "#60a5fa" };
        sender_lbl.set_markup(&format!(
            "<b><span foreground=\"{sender_col}\">{}</span></b>",
            glib::markup_escape_text(&m.sender_name)
        ));
        sender_lbl.set_halign(gtk4::Align::Start);
        top.append(&sender_lbl);

        let short_ts = format_short_time(m.hlc_physical_ms);
        let full_ts = format_full_time(m.hlc_physical_ms);
        let ts_btn = gtk4::Button::with_label(&short_ts);
        ts_btn.add_css_class("flat");
        ts_btn.add_css_class("wl-ts-btn");
        let expanded = Rc::new(Cell::new(false));
        let toggle_ts_fn = {
            let exp = expanded.clone();
            let btn_w = ts_btn.downgrade();
            let s_ts = short_ts.clone();
            let f_ts = full_ts.clone();
            Rc::new(move || {
                let next = !exp.get();
                exp.set(next);
                if let Some(btn) = btn_w.upgrade() {
                    btn.set_label(if next { &f_ts } else { &s_ts });
                }
            })
        };
        {
            let f = toggle_ts_fn.clone();
            ts_btn.connect_clicked(move |_| f());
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

        // Shared reply / edit / confirmed delete closures (used by both inline buttons & right-click menu!)
        let start_reply_fn = {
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
            Rc::new(move || {
                *et.borrow_mut() = None;
                eb.set_visible(false);
                rl.set_text(&format!("↩ {replying_prefix} {sender}: {preview}"));
                rb.set_visible(true);
                *rt.borrow_mut() = Some((eid.clone(), sender.clone(), preview.clone()));
            })
        };

        let start_edit_fn = {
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
            Rc::new(move || {
                *et.borrow_mut() = Some((eid.clone(), short.clone()));
                el.set_text(&format!("{editing_prefix} {short}"));
                eb.set_visible(true);
                sb.set_label(save_lbl);
                cv.buffer().set_text(&body_clone);
            })
        };

        let confirm_delete_fn = {
            let win_c = win.clone();
            let tx = cmd_tx.clone();
            let del_id = m.event_id.clone();
            let del_lbl = s.delete;
            let body_txt = s.confirm_delete_message;
            let ok_lbl = s.confirm_action;
            let cancel_lbl = s.cancel;
            Rc::new(move || {
                let tx2 = tx.clone();
                let id2 = del_id.clone();
                dialogs::confirm_danger(
                    &win_c,
                    del_lbl,
                    body_txt,
                    ok_lbl,
                    cancel_lbl,
                    move || {
                        let _ = tx2.send(DaemonCmd::DeleteMessage {
                            event_id: id2.clone(),
                        });
                    },
                );
            })
        };

        if !m.is_deleted {
            let reply_btn = gtk4::Button::with_label(s.reply);
            reply_btn.add_css_class("flat");
            reply_btn.add_css_class("wl-msg-action");
            let rf = start_reply_fn.clone();
            reply_btn.connect_clicked(move |_| rf());
            top.append(&reply_btn);
        }

        if m.is_self && !m.is_deleted {
            let edit_btn = gtk4::Button::with_label(s.edit);
            edit_btn.add_css_class("flat");
            edit_btn.add_css_class("wl-msg-action");
            let ef = start_edit_fn.clone();
            edit_btn.connect_clicked(move |_| ef());
            top.append(&edit_btn);
        }
        box_row.append(&top);

        // Extract first code block for right-click "Copy Code Block"
        let parsed_blocks = parse_markdown(&m.body_text);
        let first_code: Option<String> = parsed_blocks.iter().find_map(|b| match b {
            MdBlock::CodeBlock { code, .. } => Some(code.clone()),
            _ => None,
        });

        // Attach Right-Click Context Menu (`ctx.message`) to the entire message card!
        {
            let rclick = gtk4::GestureClick::new();
            rclick.set_button(3);
            let m_clone = m.clone();
            let bl_c = banner_lbl.clone();
            let tx_c = cmd_tx.clone();
            let code_opt = first_code.clone();
            let rf = start_reply_fn.clone();
            let ef = start_edit_fn.clone();
            let df = confirm_delete_fn.clone();
            let tsf = toggle_ts_fn.clone();
            rclick.connect_pressed(move |gesture, _, x, y| {
                let Some(parent_w) = gesture.widget() else {
                    return;
                };
                let pop = gtk4::Popover::new();
                pop.set_parent(&parent_w);
                pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                let pbox = gtk4::Box::new(gtk4::Orientation::Vertical, 4);

                if !m_clone.is_deleted && !m_clone.body_text.trim().is_empty() {
                    let b_copy = gtk4::Button::with_label(s.menu_copy_message);
                    b_copy.add_css_class("flat");
                    let pop_w = pop.downgrade();
                    let body = m_clone.body_text.clone();
                    let bl = bl_c.clone();
                    b_copy.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        if let Some(d) = gdk::Display::default() {
                            d.clipboard().set_text(&body);
                            bl.set_text(s.text_copied);
                        }
                    });
                    pbox.append(&b_copy);
                }
                if let Some(code) = &code_opt {
                    let b_code = gtk4::Button::with_label(s.menu_copy_code);
                    b_code.add_css_class("flat");
                    let pop_w = pop.downgrade();
                    let c_str = code.clone();
                    let bl = bl_c.clone();
                    b_code.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        if let Some(d) = gdk::Display::default() {
                            d.clipboard().set_text(&c_str);
                            bl.set_text(s.code_copied);
                        }
                    });
                    pbox.append(&b_code);
                }
                if !m_clone.attachment_file_id.is_empty() || !m_clone.attachment_local_path.is_empty()
                {
                    let b_img = gtk4::Button::with_label(s.open_image);
                    b_img.add_css_class("flat");
                    let pop_w = pop.downgrade();
                    let ready = m_clone.attachment_ready;
                    let local_p = m_clone.attachment_local_path.clone();
                    let fid = m_clone.attachment_file_id.clone();
                    let fname = m_clone.attachment_filename.clone();
                    let txc = tx_c.clone();
                    b_img.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        if ready && !local_p.is_empty() {
                            open_file_native(&local_p);
                        } else if !fid.is_empty() {
                            let _ = txc.send(DaemonCmd::FetchFile {
                                file_id: fid.clone(),
                                filename: fname.clone(),
                            });
                        }
                    });
                    pbox.append(&b_img);
                }

                pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

                if !m_clone.is_deleted {
                    let b_rep = gtk4::Button::with_label(s.reply);
                    b_rep.add_css_class("flat");
                    let pop_w = pop.downgrade();
                    let rf_c = rf.clone();
                    b_rep.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        rf_c();
                    });
                    pbox.append(&b_rep);
                }
                let b_ts = gtk4::Button::with_label(s.menu_toggle_timestamp);
                b_ts.add_css_class("flat");
                {
                    let pop_w = pop.downgrade();
                    let tsf_c = tsf.clone();
                    b_ts.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        tsf_c();
                    });
                }
                pbox.append(&b_ts);

                if m_clone.is_self && !m_clone.is_deleted {
                    let b_edit = gtk4::Button::with_label(s.edit);
                    b_edit.add_css_class("flat");
                    let pop_w = pop.downgrade();
                    let ef_c = ef.clone();
                    b_edit.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        ef_c();
                    });
                    pbox.append(&b_edit);

                    pbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

                    let b_del = gtk4::Button::with_label(s.delete);
                    b_del.add_css_class("flat");
                    b_del.add_css_class("wl-danger-btn");
                    let pop_w = pop.downgrade();
                    let df_c = df.clone();
                    b_del.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        df_c();
                    });
                    pbox.append(&b_del);
                }

                pop.set_child(Some(&pbox));
                pop.connect_closed(|p| p.unparent());
                pop.popup();
            });
            box_row.add_controller(rclick);
        }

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
            // Collect attachments (multi-attachment array with full legacy single-attachment compat)
            let msg_atts: Vec<ipc::MessageAttachment> = if !m.attachments.is_empty() {
                m.attachments.clone()
            } else if !m.attachment_file_id.is_empty()
                || !m.attachment_local_path.is_empty()
                || !m.attachment_filename.is_empty()
            {
                let mime_l = m.attachment_mime.to_ascii_lowercase();
                let is_img = (mime_l.starts_with("image/") && mime_l != "image/svg+xml")
                    || is_likely_image_path(&m.attachment_filename);
                vec![ipc::MessageAttachment {
                    file_id: m.attachment_file_id.clone(),
                    filename: m.attachment_filename.clone(),
                    mime: m.attachment_mime.clone(),
                    bytes: m.attachment_bytes,
                    local_path: m.attachment_local_path.clone(),
                    ready: m.attachment_ready,
                    is_image: is_img,
                    thumb_path: m.attachment_local_path.clone(),
                    image_width: 0,
                    image_height: 0,
                    image_too_large: false,
                    preview_path: m.attachment_local_path.clone(),
                }]
            } else {
                Vec::new()
            };

            if !msg_atts.is_empty() {
                let mut ready_images: Vec<ipc::MessageAttachment> = Vec::new();
                let mut file_cards: Vec<(ipc::MessageAttachment, bool)> = Vec::new();
                for att in msg_atts {
                    let mime_l = att.mime.to_ascii_lowercase();
                    let is_img = att.is_image
                        || (mime_l.starts_with("image/") && mime_l != "image/svg+xml")
                        || is_likely_image_path(&att.filename);
                    // Chat bubble strictly uses Core's <=1024px thumb_path (never full-res raw image!)
                    let has_preview = is_img
                        && att.ready
                        && !att.image_too_large
                        && !att.thumb_path.is_empty()
                        && std::path::Path::new(&att.thumb_path).is_file();
                    if has_preview {
                        ready_images.push(att);
                    } else {
                        file_cards.push((att, is_img));
                    }
                }

                // 1) Adaptive Telegram/Discord Media Album Grid (1..9+ tiles, borderless Cover crop, +N badge)
                if !ready_images.is_empty() {
                    let lightbox_items: Vec<dialogs::LightboxItem> = ready_images
                        .iter()
                        .map(|a| dialogs::LightboxItem {
                            local_path: if a.local_path.is_empty() {
                                a.thumb_path.clone()
                            } else {
                                a.local_path.clone()
                            },
                            preview_path: if !a.preview_path.is_empty()
                                && std::path::Path::new(&a.preview_path).is_file()
                            {
                                a.preview_path.clone()
                            } else {
                                a.thumb_path.clone()
                            },
                            filename: if a.filename.is_empty() {
                                "image".to_string()
                            } else {
                                a.filename.clone()
                            },
                            size_label: format_bytes(a.bytes),
                        })
                        .collect();

                    let total_imgs = ready_images.len();
                    let visible_count = total_imgs.min(ALBUM_MAX_VISIBLE_TILES);
                    let (rows, overflow_extra) = compute_album_rows(total_imgs);

                    let album_box = gtk4::Box::new(gtk4::Orientation::Vertical, ALBUM_GAP_PX as i32);
                    album_box.add_css_class("wl-album-box");
                    album_box.set_overflow(gtk4::Overflow::Hidden);
                    album_box.set_halign(gtk4::Align::Start);

                    for row_spec in &rows {
                        let cols = row_spec.cols;
                        let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, ALBUM_GAP_PX as i32);
                        row_box.set_homogeneous(cols > 1);
                        let cell_w = ((ALBUM_MAX_WIDTH_PX - ALBUM_GAP_PX * (cols.saturating_sub(1) as f32))
                            / (cols as f32)) as i32;
                        let cell_h = row_spec.row_height_px as i32;
                        let fit_mode = if visible_count == 1 {
                            gtk4::ContentFit::Contain
                        } else {
                            gtk4::ContentFit::Cover
                        };

                        for col_i in 0..cols {
                            let img_idx = row_spec.start_idx + col_i;
                            let att = &ready_images[img_idx];
                            let scale_w = (cell_w * 2).min(640);
                            let scale_h = (cell_h * 2).min(480);
                            let pic = match gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(
                                &att.thumb_path,
                                scale_w,
                                scale_h,
                                true,
                            ) {
                                Ok(pb) => {
                                    let fmt = if pb.has_alpha() {
                                        gdk::MemoryFormat::R8g8b8a8
                                    } else {
                                        gdk::MemoryFormat::R8g8b8
                                    };
                                    let tex = gdk::MemoryTexture::new(
                                        pb.width(),
                                        pb.height(),
                                        fmt,
                                        &pb.read_pixel_bytes(),
                                        pb.rowstride() as usize,
                                    );
                                    gtk4::Picture::for_paintable(&tex)
                                }
                                Err(_) => gtk4::Picture::for_filename(&att.thumb_path),
                            };
                            pic.set_can_shrink(true);
                            pic.set_content_fit(fit_mode);
                            pic.set_size_request(cell_w, cell_h);
                            pic.set_cursor_from_name(Some("pointer"));

                            let tile_widget: gtk4::Widget = if img_idx == ALBUM_MAX_VISIBLE_TILES - 1
                                && overflow_extra > 0
                            {
                                let ov = gtk4::Overlay::new();
                                ov.set_child(Some(&pic));
                                let badge = gtk4::Label::new(Some(&format!("+{overflow_extra}")));
                                badge.add_css_class("wl-album-overflow");
                                badge.set_halign(gtk4::Align::Fill);
                                badge.set_valign(gtk4::Align::Fill);
                                ov.add_overlay(&badge);
                                ov.upcast()
                            } else {
                                pic.upcast()
                            };

                            let click = gtk4::GestureClick::new();
                            let win_lb = win.clone();
                            let lb_items = lightbox_items.clone();
                            let bl_lb = banner_lbl.clone();
                            let save_l = s.lightbox_save_original;
                            let open_l = s.lightbox_open_external;
                            let close_l = s.lightbox_close;
                            let saved_l = s.lightbox_saved_prefix;
                            click.connect_released(move |_, _, _, _| {
                                dialogs::show_image_lightbox(
                                    &win_lb,
                                    lb_items.clone(),
                                    img_idx,
                                    save_l,
                                    open_l,
                                    close_l,
                                    saved_l,
                                    bl_lb.clone(),
                                );
                            });
                            tile_widget.add_controller(click);
                            row_box.append(&tile_widget);
                        }
                        album_box.append(&row_box);
                    }
                    box_row.append(&album_box);
                }

                // 2) Non-image, decoding skeleton, or oversize-guard attachments rendered cleanly below the album
                for (att, is_img) in file_cards {
                    let fname = if att.filename.is_empty() {
                        "attachment".to_string()
                    } else {
                        att.filename.clone()
                    };
                    if is_img && !att.image_too_large && att.ready && att.thumb_path.is_empty() {
                        let sk = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                        sk.add_css_class("wl-file-card");
                        let (sk_w, sk_h) = if att.image_width > 0 && att.image_height > 0 {
                            let w = (att.image_width as f32).min(ALBUM_MAX_WIDTH_PX);
                            let h = (w * (att.image_height as f32 / att.image_width as f32))
                                .clamp(96.0, 260.0);
                            (w.max(140.0) as i32, h as i32)
                        } else {
                            (240, 140)
                        };
                        sk.set_size_request(sk_w, sk_h);
                        sk.set_halign(gtk4::Align::Start);
                        let lbl = gtk4::Label::new(Some(&format!("⏳ {fname}")));
                        lbl.add_css_class("dim-label");
                        lbl.set_valign(gtk4::Align::Center);
                        lbl.set_vexpand(true);
                        sk.append(&lbl);
                        box_row.append(&sk);
                        continue;
                    }
                    let card = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                    card.add_css_class("wl-file-card");
                    card.set_halign(gtk4::Align::Start);
                    let info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                    let name_lbl = gtk4::Label::new(Some(&format!("📎 {fname}")));
                    name_lbl.set_halign(gtk4::Align::Start);
                    let mime_tag = if att.mime.is_empty() {
                        "file"
                    } else {
                        att.mime.as_str()
                    };
                    let extra = if att.image_too_large {
                        format!(
                            " · {}×{} · {}",
                            att.image_width, att.image_height, s.image_too_large_note
                        )
                    } else if is_img && !att.ready {
                        format!(" · {}", s.attachment_downloading)
                    } else {
                        String::new()
                    };
                    let sub_lbl = gtk4::Label::new(Some(&format!(
                        "{} · {mime_tag}{extra}",
                        format_bytes(att.bytes)
                    )));
                    sub_lbl.set_halign(gtk4::Align::Start);
                    sub_lbl.add_css_class("dim-label");
                    info.append(&name_lbl);
                    info.append(&sub_lbl);
                    card.append(&info);
                    if att.image_too_large && !att.local_path.is_empty() {
                        let obtn = gtk4::Button::with_label(s.open_file);
                        let op = att.local_path.clone();
                        obtn.connect_clicked(move |_| {
                            wireloom_ui_common::open_file_native(&op);
                        });
                        card.append(&obtn);
                    }
                    if !att.file_id.is_empty() {
                        let fbtn = gtk4::Button::with_label(s.save_file);
                        let tx = cmd_tx.clone();
                        let fid = att.file_id.clone();
                        let fname_c = fname.clone();
                        fbtn.connect_clicked(move |_| {
                            let _ = tx.send(DaemonCmd::FetchFile {
                                file_id: fid.clone(),
                                filename: fname_c.clone(),
                            });
                        });
                        card.append(&fbtn);
                    }
                    box_row.append(&card);
                }
            }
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

            for blk in parsed_blocks {
                match blk {
                    MdBlock::Heading { level, spans } => {
                        let scale = match level {
                            1 => "large",
                            2 => "medium",
                            _ => "medium",
                        };
                        merged_pango.push(format!(
                            "<b><span size=\"{scale}\" foreground=\"#FFFFFF\">{}</span></b>",
                            spans_to_pango(&spans)
                        ));
                    }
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

                        let code_lbl = gtk4::Label::new(None);
                        code_lbl.set_markup(&format!(
                            "<span font_family=\"monospace\">{}</span>",
                            code_to_pango(&lang, &code)
                        ));
                        code_lbl.set_halign(gtk4::Align::Fill);
                        code_lbl.set_hexpand(true);
                        code_lbl.set_xalign(0.0);
                        code_lbl.set_wrap(true);
                        code_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                        code_lbl.set_selectable(true);
                        code_lbl.add_css_class("wl-code-view");
                        code_box.append(&code_lbl);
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
                            "<span foreground=\"#A1A6B3\">{}</span> {}",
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

        msg_rows
            .borrow_mut()
            .insert(m.event_id.clone(), box_row.clone());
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
        let mut last_watching = false;
        loop {
            let mut client = match IpcClient::connect(
                &socket_path,
                "gtk4",
                UI_BUILD_VERSION,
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
            // Startup status sync: Voice, ScreenShare, Forza!
            if let Ok(r) = client
                .request(Request {
                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                        action: "status".into(),
                        room_id: current_channel.clone(),
                        ..Default::default()
                    })),
                })
                .await
                && r.ok
                && let Some(response::Payload::VoiceAction(v)) = r.payload
            {
                let _ = upd_tx.send(DaemonUpdate::VoiceState {
                    active: v.active,
                    muted: v.muted,
                    deafened: v.deafened,
                    ptt_mode: v.ptt_mode,
                    master_volume: v.master_volume,
                    vad_threshold_db: v.vad_threshold_db,
                    quality_preset: v.quality_preset,
                });
            }
            if let Ok(r) = client
                .request(Request {
                    payload: Some(request::Payload::ScreenShareAction(
                        ScreenShareActionRequest {
                            action: "status".into(),
                            ..Default::default()
                        },
                    )),
                })
                .await
                && r.ok
                && let Some(response::Payload::ScreenShareAction(s)) = r.payload
            {
                last_watching = s.watching;
                let _ = upd_tx.send(DaemonUpdate::ScreenState {
                    sharing: s.sharing,
                    watching: s.watching,
                    codec: s.codec,
                    mtu: s.negotiated_mtu,
                    zero_copy: s.zero_copy_active,
                });
            }
            if let Ok(r) = client
                .request(Request {
                    payload: Some(request::Payload::ForzaAction(ipc::ForzaActionRequest {
                        action: "get_state".into(),
                        ..Default::default()
                    })),
                })
                .await
                && r.ok
                && let Some(response::Payload::ForzaAction(fz)) = r.payload
            {
                let _ = upd_tx.send(DaemonUpdate::ForzaState {
                    active: fz.active,
                    udp_listening: fz.udp_listening,
                    demo_active: fz.demo_active,
                    demo_dual: fz.demo_dual,
                    demo_hz: fz.demo_hz,
                    use_imperial: fz.use_imperial,
                    recording: fz.recording,
                    auto_reset: fz.auto_reset,
                    game_profile: fz.game_profile,
                    shm_path: fz.shm_path,
                    udp_ports: fz.udp_ports,
                    driver_count: fz.driver_count,
                    udp_packets_total: fz.udp_packets_total,
                });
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
                                        let _ = upd_tx.send(DaemonUpdate::Banner(String::new()));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::RenameChannel { channel_id, name } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::RenameChannel(RenameChannelRequest {
                                        channel_id: channel_id.clone(),
                                        name,
                                    })),
                                }).await {
                                    if r.ok {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(String::new()));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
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
                                    if r.ok && let Some(response::Payload::DeleteChannel(_dc)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(String::new()));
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
                                local_attachment_paths,
                            } => {
                                let first_path = local_attachment_paths
                                    .first()
                                    .cloned()
                                    .unwrap_or_default();
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                        channel_id,
                                        body_text: body,
                                        attachment_file_id: vec![],
                                        reply_to_event_id,
                                        local_image_path: first_path,
                                        local_attachment_paths,
                                        attachment_file_ids: vec![],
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
                                        limit: 40,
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
                            DaemonCmd::SetAvatar { local_image_path } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SetAvatar(ipc::SetAvatarRequest {
                                        local_image_path,
                                    })),
                                }).await {
                                    if r.ok {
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
                            DaemonCmd::GetFileStatus { file_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::GetFileStatus(GetFileStatusRequest { file_id })),
                                }).await {
                                    if r.ok && let Some(response::Payload::GetFileStatus(gs)) = r.payload
                                        && let Some(m) = gs.manifest
                                    {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!(
                                            "{}: {}/{} chunks | RF={} | {} holders",
                                            m.filename,
                                            m.chunks_present_locally,
                                            m.total_chunks,
                                            m.complete_cluster_replicas,
                                            m.holder_node_ids.len()
                                        )));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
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
                            DaemonCmd::AddPeer { node_id, display_name, endpoints } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::AddPeer(AddPeerRequest {
                                        node_id,
                                        display_name,
                                        endpoints,
                                        role: NodeRole::Full as i32,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::AddPeer(ap)) = r.payload
                                        && let Some(p) = ap.peer
                                    {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("+ {}", p.display_name)));
                                    } else if let Some(err) = r.error {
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
                            DaemonCmd::UpdateLocalEndpoints { endpoints } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::UpdateLocalEndpoints(UpdateLocalEndpointsRequest { endpoints })),
                                }).await {
                                    if r.ok && let Some(response::Payload::UpdateLocalEndpoints(ue)) = r.payload {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("seq={} ({})", ue.new_endpoint_seq, ue.endpoints.join(", "))));
                                    } else if let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap);
                                    }
                                }
                            }
                            DaemonCmd::SetAdapterOverride { adapter_id_or_name, kind } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SetAdapterOverride(SetAdapterOverrideRequest {
                                        adapter_id_or_name,
                                        kind,
                                    })),
                                }).await {
                                    if !r.ok && let Some(err) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(err.message));
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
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
                            DaemonCmd::VoiceAction { action, room_id, flag, volume, vad_threshold_db, quality_preset, target_node_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                                        action,
                                        room_id,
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
                            DaemonCmd::ForzaAction {
                                action,
                                demo_hz,
                                game_profile,
                                use_imperial,
                                recording,
                                auto_reset,
                                primary_driver_id,
                                secondary_driver_id,
                                car_ordinal,
                                custom_name,
                                channel_id,
                                udp_ports,
                            } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ForzaAction(ipc::ForzaActionRequest {
                                        action,
                                        demo_hz,
                                        game_profile,
                                        use_imperial,
                                        recording,
                                        auto_reset,
                                        primary_driver_id,
                                        secondary_driver_id,
                                        car_ordinal,
                                        custom_name,
                                        channel_id,
                                        udp_ports,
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
                                            auto_reset: fz.auto_reset,
                                            game_profile: fz.game_profile,
                                            shm_path: fz.shm_path,
                                            udp_ports: fz.udp_ports,
                                            driver_count: fz.driver_count,
                                            udp_packets_total: fz.udp_packets_total,
                                        });
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message)));
                                    }
                                }
                            }
                            DaemonCmd::GameAction(req) => {
                                if let Ok(r) = client
                                    .request(Request {
                                        payload: Some(request::Payload::GameAction(req)),
                                    })
                                    .await
                                {
                                    if r.ok
                                        && let Some(response::Payload::GameAction(ga)) = r.payload
                                    {
                                        if let Some(st) = ga.state {
                                            let _ = upd_tx.send(DaemonUpdate::GameState(Box::new(st)));
                                        }
                                        if !ga.message.is_empty() {
                                            let _ = upd_tx.send(DaemonUpdate::Banner(ga.message));
                                        }
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message)));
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
                                    } else if let Some(e) = r.error {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message)));
                                    }
                                }
                            }
                            DaemonCmd::ScreenShareAction { action, target_node_id, bitrate_mbps, fps } => {
                                let target_hex = (!target_node_id.is_empty()).then(|| encode_hex(&target_node_id));
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ScreenShareAction(ScreenShareActionRequest {
                                        action: action.clone(),
                                        target_node_id,
                                        target_bitrate_mbps: bitrate_mbps,
                                        target_fps: fps,
                                        mtu_override: 0,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::ScreenShareAction(s)) = r.payload {
                                        if s.watching && !last_watching && matches!(action.as_str(), "watch" | "toggle_watch") {
                                            let sock_c = socket_path.clone();
                                            spawn_screen_viewer_process_with_exit(&socket_path, target_hex.as_deref(), move || {
                                                // Fallback stop_watch in case viewer exited before IPC handshake
                                                if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                                                    rt.block_on(async move {
                                                        if let Ok(c) = IpcClient::connect(&sock_c, "gtk4-cleanup", env!("CARGO_PKG_VERSION"), vec![]).await {
                                                            let _ = c.request(Request {
                                                                payload: Some(request::Payload::ScreenShareAction(ScreenShareActionRequest {
                                                                    action: "stop_watch".into(),
                                                                    target_node_id: vec![],
                                                                    target_bitrate_mbps: 0,
                                                                    target_fps: 0,
                                                                    mtu_override: 0,
                                                                })),
                                                            }).await;
                                                        }
                                                    });
                                                }
                                            });
                                        }
                                        last_watching = s.watching;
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
                                if let Some(rx) = &mut events_rx {
                                    while let Ok(next_ev) = rx.try_recv() {
                                        match next_ev.payload {
                                            Some(ipc_event::Payload::PeerPresenceChanged(_))
                                            | Some(ipc_event::Payload::PeerBookUpdated(_))
                                            | Some(ipc_event::Payload::ClusterStateChanged(_))
                                            | Some(ipc_event::Payload::AdaptersChanged(_)) => {}
                                            Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                                if let Some(m) = c.message {
                                                    let _ = upd_tx.send(DaemonUpdate::ChatReceived(m));
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                }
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
                                last_watching = t.screen_watching;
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
                                    voice_deafened: t.deafened,
                                    screen_sharing: t.screen_sharing,
                                    screen_watching: t.screen_watching,
                                });
                            }
                            Some(ipc_event::Payload::GameStateChanged(gs)) => {
                                if let Some(st) = gs.state {
                                    let _ = upd_tx.send(DaemonUpdate::GameState(Box::new(st)));
                                }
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
                                    auto_reset: fz.auto_reset,
                                    game_profile: fz.game_profile,
                                    shm_path: fz.shm_path,
                                    udp_ports: fz.udp_ports,
                                    driver_count: fz.driver_count,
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
            "{} ({}) · {} · MTU {} · {}/{} · IPC: {}",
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
                    limit: 40,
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
            cluster_initialized: status.cluster_initialized,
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

    fn decode_hex(s: &str) -> Option<Vec<u8>> {
        let trimmed = s.trim();
        if trimmed.len() % 2 != 0 || trimmed.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(trimmed.len() / 2);
        let bytes = trimmed.as_bytes();
        for i in (0..bytes.len()).step_by(2) {
            let hi = (bytes[i] as char).to_digit(16)? as u8;
            let lo = (bytes[i + 1] as char).to_digit(16)? as u8;
            out.push((hi << 4) | lo);
        }
        Some(out)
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
}

#[cfg(target_os = "linux")]
fn main() -> gtk4::glib::ExitCode {
    wayland_app::run()
}

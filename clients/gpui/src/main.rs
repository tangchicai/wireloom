#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod forza_view;
mod games_view;
mod ime_input;
mod scrollbar;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::Parser;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Decorations, Entity, ExternalPaths, Image,
    ImageFormat, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    PathBuilder, Pixels, Point, Render, ResizeEdge, ScrollHandle, SharedString, TitlebarOptions,
    Window, WindowBounds, WindowControlArea, WindowOptions, actions, canvas, div, fill, img,
    prelude::*, px, rgb, rgba, size,
};
use gpui_platform::application;
use ime_input::{
    Backspace, Copy, Cut, Delete, Down, End, Home, ImeInput, ImeInputEvent, Left, Newline, Paste,
    Redo, Right, SelectAll, SelectEnd, SelectHome, SelectLeft, SelectRight, Submit, Undo, Up,
};
use scrollbar::{Scrollbar, ScrollbarState};
use tokio::sync::mpsc;
use wireloom_daemon::{IpcClient, default_socket_path};
use wireloom_proto::ipc::v1::{
    self as ipc, AddPeerRequest, CreateChannelRequest, CreateInviteRequest, DeleteChannelRequest,
    DeleteFileRequest, DeleteMessageRequest, EditMessageRequest, FetchFileRequest,
    GetFileStatusRequest, GetStatusRequest, InitClusterRequest, JoinClusterRequest,
    ListAdaptersRequest, ListChannelsRequest, ListFilesRequest, ListMessagesRequest,
    ListPeersRequest, NodeRole, PutFileRequest, ReconnectPeersRequest, RemovePeerRequest,
    RenameChannelRequest, Request, ScreenShareActionRequest, SelectBindAdapterRequest,
    SendMessageRequest, SetAdapterOverrideRequest, UpdateLocalEndpointsRequest, VoiceActionRequest,
    event as ipc_event, request, response,
};
use wireloom_ui_common::{
    ACCENT_PRESETS, ALBUM_GAP_PX, ALBUM_MAX_VISIBLE_TILES, ALBUM_MAX_WIDTH_PX, ALBUM_RADIUS_PX,
    APP_ICON_PNG_64, ChannelScrollState, DEFAULT_FORZA_SPLIT_RATIO, DEFAULT_LEFT_CHANNELS_HEIGHT,
    DEFAULT_LEFT_PANE_WIDTH, DEFAULT_RIGHT_PANE_WIDTH, ForzaHudLaunchOptions, LanguagePref,
    MAX_FORZA_SPLIT_RATIO, MAX_LEFT_CHANNELS_HEIGHT, MAX_LEFT_PANE_WIDTH, MAX_PENDING_ATTACHMENTS,
    MAX_RIGHT_PANE_WIDTH, MD_CODE_BG, MD_CODE_BORDER, MD_LINK_FG, MD_QUOTE_BAR, MD_QUOTE_BG,
    MIN_FORZA_SPLIT_RATIO, MIN_LEFT_CHANNELS_HEIGHT, MIN_LEFT_PANE_WIDTH, MIN_RIGHT_PANE_WIDTH,
    MdBlock, MdSpan, OsNotifier, SEMANTIC_CONNECTED, SEMANTIC_DANGER, SEMANTIC_DANGER_HOVER,
    SEMANTIC_DISCONNECTED, SEMANTIC_WARNING, Strings, ThemeTokens, UI_BUILD_VERSION, UI_GIT_SHA,
    UiState, WindowState, avatar_bg_rgb, avatar_fg_rgb, compute_album_rows, format_date_pill,
    format_full_time, format_short_time, is_likely_image_path, normalize_accent_hex,
    open_file_native, open_url_native, parse_markdown, pick_any_file, pick_any_files,
    pick_image_file, save_file_as_native, spawn_forza_hud_process_with_options,
    spawn_screen_viewer_process_with_exit, spans_to_plain,
};

use forza_view::{ForzaPanelMode, ForzaStageEntity};

actions!(
    wl_app,
    [
        DismissOverlay,
        LightboxPrev,
        LightboxNext,
        NavChat,
        NavForza,
        NavGames,
        NavFiles,
        NavSettings,
        ToggleLeftPane,
        ToggleRightPane,
        RefreshSnapshot,
    ]
);

#[derive(Debug, Parser)]
#[command(
    name = "wireloom-ui-gpui",
    version,
    about = "WireLoom GPUI 0.3 thin GUI head"
)]
struct Args {
    #[arg(long, env = "WIRELOOM_SOCKET")]
    socket: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveWorkspace {
    Chat,
    Forza,
    Games,
    Files,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GamesPanelTab {
    Assist,
    Moves,
    Review,
    Saves,
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenMenu {
    Voice,
    Screen,
    Cluster,
    Forza,
    More,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SplitterKind {
    DailyLeft,
    DailyRight,
    LeftChannels,
    ForzaSplit,
}

#[derive(Clone, Copy, Debug)]
struct ActiveSplitter {
    kind: SplitterKind,
    start_coord: f32,
    initial_val: f32,
    container_extent: f32,
}

#[derive(Clone, Debug)]
enum ContextMenuKind {
    TextInput {
        entity: Entity<ImeInput>,
        read_only: bool,
    },
    Channel {
        channel_id: String,
        name: String,
    },
    Message {
        event_id: Vec<u8>,
    },
    Peer {
        node_id: Vec<u8>,
    },
    File {
        file_id: Vec<u8>,
    },
    Adapter {
        adapter_name: String,
    },
}

#[derive(Clone, Debug)]
struct FloatingContextMenu {
    pos: Point<Pixels>,
    kind: ContextMenuKind,
}

#[derive(Clone, Debug)]
enum ConfirmKind {
    DeleteChannel { channel_id: String, name: String },
    DeleteMessage { event_id: Vec<u8> },
    DeleteFile { file_id: Vec<u8>, filename: String },
    RemovePeer { node_id: Vec<u8>, name: String },
    InitCluster,
    ResetForzaStats,
}

#[derive(Clone, Debug)]
enum PromptKind {
    NewChannel,
    RenameChannel { channel_id: String },
    AddPeer,
    JoinCluster,
    EditDisplayName,
    UpdateEndpoints,
    ForzaSelectDrivers,
    ForzaDriverAlias { driver_id: String },
    ForzaCarName { car_ordinal: i32 },
    ForzaUdpPorts,
    ForzaHudConfig,
}

#[derive(Clone, Debug)]
struct LightboxItem {
    local_path: String,
    preview_path: String,
    filename: String,
    bytes: u64,
}

#[derive(Clone, Debug)]
struct LightboxState {
    items: Vec<LightboxItem>,
    index: usize,
}

#[derive(Clone, Debug)]
struct MessageAttachmentView {
    file_id: Vec<u8>,
    filename: String,
    mime: String,
    bytes: u64,
    local_path: String,
    thumb_path: String,
    preview_path: String,
    image_width: u32,
    image_height: u32,
    image_too_large: bool,
    ready: bool,
    is_image: bool,
}

#[derive(Clone, Debug)]
struct PromptDialog {
    title: String,
    hint: String,
    kind: PromptKind,
}

#[derive(Clone, Debug)]
struct ChannelView {
    id: String,
    name: String,
}

#[derive(Clone, Debug)]
struct PeerView {
    node_id: Vec<u8>,
    fingerprint: String,
    display_name: String,
    is_self: bool,
    is_light: bool,
    state_enum: i32,
    online: bool,
    link_kind: i32,
    rtt_ms: u32,
    effective_mtu: u32,
    endpoints: String,
    avatar_local_path: String,
}

enum GpuiMdBlock {
    Text {
        entity: Entity<ImeInput>,
        is_quote: bool,
        bullet: Option<String>,
    },
    Code {
        lang: String,
        raw_code: String,
        entity: Entity<ImeInput>,
    },
}

struct MessageView {
    event_id: Vec<u8>,
    short_id: String,
    #[allow(dead_code)]
    channel_id: String,
    sender_node_id: Vec<u8>,
    sender: String,
    hlc_physical_ms: u64,
    hlc_logical: u32,
    body: String,
    is_edited: bool,
    is_deleted: bool,
    is_self: bool,
    reply_to_event_id: Vec<u8>,
    reply_to_sender: String,
    reply_to_preview: String,
    attachments: Vec<MessageAttachmentView>,
    blocks: Vec<GpuiMdBlock>,
    links: Vec<(String, String)>,
}

impl MessageView {
    fn matches_proto(&self, m: &ipc::ChatMessage) -> bool {
        let next_body = if m.is_deleted { "" } else { m.body_text.as_str() };
        let att_match = if !m.attachments.is_empty() {
            self.attachments.len() == m.attachments.len()
                && self.attachments.iter().zip(m.attachments.iter()).all(|(a, b)| {
                    a.file_id == b.file_id
                        && a.ready == b.ready
                        && a.local_path == b.local_path
                        && a.thumb_path == b.thumb_path
                        && a.image_too_large == b.image_too_large
                })
        } else if !m.attachment_file_id.is_empty() || !m.attachment_filename.is_empty() {
            self.attachments.len() == 1
                && self.attachments[0].file_id == m.attachment_file_id
                && self.attachments[0].ready == m.attachment_ready
                && self.attachments[0].thumb_path == m.attachment_local_path
        } else {
            self.attachments.is_empty()
        };
        self.event_id == m.event_id
            && self.sender == m.sender_name
            && self.body == next_body
            && self.is_edited == m.is_edited
            && self.is_deleted == m.is_deleted
            && self.is_self == m.is_self
            && self.reply_to_preview == m.reply_to_preview
            && att_match
    }

    fn from_proto(m: &ipc::ChatMessage, cx: &mut Context<WireLoomGpuiView>) -> Self {
        let hex = encode_hex(&m.event_id);
        let short_id: String = hex.chars().take(12).collect();
        let body = if m.is_deleted {
            String::new()
        } else {
            m.body_text.clone()
        };
        let mut blocks = Vec::new();
        let mut links = Vec::new();
        let mut collect_links = |spans: &[MdSpan]| {
            for sp in spans {
                if let MdSpan::Link { label, url } = sp
                    && (url.starts_with("https://") || url.starts_with("http://"))
                    && !links.iter().any(|(_, u): &(String, String)| u == url)
                {
                    links.push((label.clone(), url.clone()));
                }
            }
        };
        if !body.is_empty() {
            let mut merged_lines: Vec<String> = Vec::new();
            let flush_merged = |merged: &mut Vec<String>,
                                blocks: &mut Vec<GpuiMdBlock>,
                                cx: &mut Context<WireLoomGpuiView>| {
                if !merged.is_empty() {
                    let combined = merged.join("\n");
                    merged.clear();
                    let ent = cx.new(|cx| ImeInput::new_readonly(combined, false, cx));
                    blocks.push(GpuiMdBlock::Text {
                        entity: ent,
                        is_quote: false,
                        bullet: None,
                    });
                }
            };
            for blk in parse_markdown(&body) {
                match blk {
                    MdBlock::Heading { spans, .. } => {
                        collect_links(&spans);
                        let txt = spans_to_plain(&spans);
                        merged_lines.push(txt);
                    }
                    MdBlock::CodeBlock { lang, code } => {
                        flush_merged(&mut merged_lines, &mut blocks, cx);
                        let c = code.clone();
                        let lang_c = lang.clone();
                        let ent = cx.new(|cx| ImeInput::new_readonly_code(c, lang_c, cx));
                        blocks.push(GpuiMdBlock::Code {
                            lang,
                            raw_code: code,
                            entity: ent,
                        });
                    }
                    MdBlock::Quote(spans) => {
                        flush_merged(&mut merged_lines, &mut blocks, cx);
                        collect_links(&spans);
                        let txt = spans_to_plain(&spans);
                        let ent = cx.new(|cx| ImeInput::new_readonly(txt, false, cx));
                        blocks.push(GpuiMdBlock::Text {
                            entity: ent,
                            is_quote: true,
                            bullet: None,
                        });
                    }
                    MdBlock::ListItem { bullet, spans } => {
                        collect_links(&spans);
                        let txt = spans_to_plain(&spans);
                        merged_lines.push(format!("{bullet} {txt}"));
                    }
                    MdBlock::Paragraph(spans) => {
                        collect_links(&spans);
                        let txt = spans_to_plain(&spans);
                        merged_lines.push(txt);
                    }
                }
            }
            flush_merged(&mut merged_lines, &mut blocks, cx);
        }

        let mut attachments: Vec<MessageAttachmentView> = Vec::new();
        if !m.attachments.is_empty() {
            for att in &m.attachments {
                let thumb = if !att.thumb_path.is_empty() {
                    att.thumb_path.clone()
                } else {
                    String::new()
                };
                let preview = if !att.preview_path.is_empty() {
                    att.preview_path.clone()
                } else if !thumb.is_empty() {
                    thumb.clone()
                } else {
                    att.local_path.clone()
                };
                attachments.push(MessageAttachmentView {
                    file_id: att.file_id.clone(),
                    filename: att.filename.clone(),
                    mime: att.mime.clone(),
                    bytes: att.bytes,
                    local_path: att.local_path.clone(),
                    thumb_path: thumb,
                    preview_path: preview,
                    image_width: att.image_width,
                    image_height: att.image_height,
                    image_too_large: att.image_too_large,
                    ready: att.ready,
                    is_image: att.is_image && !att.image_too_large,
                });
            }
        } else if !m.attachment_file_id.is_empty() || !m.attachment_filename.is_empty() {
            let is_img = is_likely_image_path(&m.attachment_filename)
                || m.attachment_mime.to_ascii_lowercase().starts_with("image/");
            attachments.push(MessageAttachmentView {
                file_id: m.attachment_file_id.clone(),
                filename: m.attachment_filename.clone(),
                mime: m.attachment_mime.clone(),
                bytes: m.attachment_bytes,
                local_path: m.attachment_local_path.clone(),
                thumb_path: m.attachment_local_path.clone(),
                preview_path: m.attachment_local_path.clone(),
                image_width: 0,
                image_height: 0,
                image_too_large: false,
                ready: m.attachment_ready,
                is_image: is_img && !m.attachment_local_path.is_empty(),
            });
        }

        Self {
            event_id: m.event_id.clone(),
            short_id,
            channel_id: m.channel_id.clone(),
            sender_node_id: m.sender_node_id.clone(),
            sender: m.sender_name.clone(),
            hlc_physical_ms: m.hlc_physical_ms,
            hlc_logical: m.hlc_logical,
            body,
            is_edited: m.is_edited,
            is_deleted: m.is_deleted,
            is_self: m.is_self,
            reply_to_event_id: m.reply_to_event_id.clone(),
            reply_to_sender: m.reply_to_sender.clone(),
            reply_to_preview: m.reply_to_preview.clone(),
            attachments,
            blocks,
            links,
        }
    }

    fn selected_text(&self, cx: &App) -> Option<String> {
        for b in &self.blocks {
            let ent = match b {
                GpuiMdBlock::Text { entity, .. } => entity,
                GpuiMdBlock::Code { entity, .. } => entity,
            };
            if let Some(sel) = ent.read(cx).selected_text() {
                return Some(sel);
            }
        }
        None
    }

    fn first_code_block(&self) -> Option<&str> {
        self.blocks.iter().find_map(|b| match b {
            GpuiMdBlock::Code { raw_code, .. } => Some(raw_code.as_str()),
            _ => None,
        })
    }
}

#[derive(Clone, Debug)]
struct FileView {
    file_id: Vec<u8>,
    short_id: String,
    filename: String,
    size_label: String,
    chunks_present: u32,
    total_chunks: u32,
    replicas: u32,
}

#[derive(Clone, Debug)]
struct AdapterView {
    ipv4: String,
    name: String,
    kind_enum: i32,
    prefix_len: u32,
    mtu: u32,
    is_selected: bool,
    is_proxy: bool,
    is_up: bool,
}

enum DaemonCmd {
    Reconnect,
    Refresh {
        channel_id: String,
        search_query: String,
        refresh_adapters: bool,
    },
    RefreshAdapters,
    RefreshFiles,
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
        channels: Vec<ChannelView>,
        peers: Vec<PeerView>,
        messages: Vec<ipc::ChatMessage>,
        has_more_messages: bool,
        files: Vec<FileView>,
        adapters: Vec<AdapterView>,
    },
    OlderMessages {
        channel_id: String,
        messages: Vec<ipc::ChatMessage>,
        has_more: bool,
    },
    AdaptersOnly(Vec<AdapterView>),
    FilesOnly(Vec<FileView>),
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
        udp_packets_total: u64,
    },
    RouteDiag {
        summary: String,
        sing_box_json: String,
        has_hijack: bool,
    },
    GameState(Box<ipc::GameStateSnapshot>),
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

struct WireLoomGpuiView {
    cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
    ui_state: UiState,
    shared_state_for_close: Arc<Mutex<UiState>>,
    notifier: OsNotifier,
    connected_version: Option<String>,
    offline_reason: Option<String>,
    node_summary: SharedString,
    telemetry_summary: Option<SharedString>,
    action_banner: SharedString,
    chunk_progress: SharedString,
    last_invite: SharedString,
    workspace: ActiveWorkspace,
    open_menu: Option<OpenMenu>,
    context_menu: Option<FloatingContextMenu>,
    confirm_dialog: Option<ConfirmKind>,
    delete_channel_merge_checked: bool,
    channel_manage_expanded: bool,
    lightbox: Option<LightboxState>,
    prompt_dialog: Option<PromptDialog>,
    active_splitter: Option<ActiveSplitter>,
    active_channel: String,
    channels: Vec<ChannelView>,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    has_older_messages: bool,
    loading_older: bool,
    expanded_timestamps: HashSet<Vec<u8>>,
    chat_scroll_handle: ScrollHandle,
    files_scroll_handle: ScrollHandle,
    settings_scroll_handle: ScrollHandle,
    inspector_scroll_handle: ScrollHandle,
    channels_scroll_handle: ScrollHandle,
    peers_scroll_handle: ScrollHandle,
    games_side_scroll_handle: ScrollHandle,
    chat_scrollbar_state: ScrollbarState,
    files_scrollbar_state: ScrollbarState,
    settings_scrollbar_state: ScrollbarState,
    inspector_scrollbar_state: ScrollbarState,
    channels_scrollbar_state: ScrollbarState,
    peers_scrollbar_state: ScrollbarState,
    games_side_scrollbar_state: ScrollbarState,
    game_state: ipc::GameStateSnapshot,
    game_selected_sq: Option<i32>,
    game_panel_tab: GamesPanelTab,
    game_panel_open: bool,
    game_chat_open: bool,
    game_target_peer: Option<(Vec<u8>, String)>,
    game_board_bounds: Arc<Mutex<Bounds<Pixels>>>,
    chat_at_bottom: bool,
    saved_chat_at_bottom: bool,
    saved_chat_offset_y: f32,
    pending_chat_scroll_restore: bool,
    composer_expanded: bool,
    chat_needs_initial_scroll: bool,
    unread_below: u32,
    highlighted_event_id: Option<(Vec<u8>, Instant)>,
    pending_jump_event_id: Option<Vec<u8>>,
    last_win_size: (f32, f32),
    last_chat_vp_h: f32,
    was_window_active: bool,
    programmatic_bottom_until: Option<Instant>,
    normal_window_state: WindowState,
    win_save_task: Option<gpui::Task<()>>,
    files: Vec<FileView>,
    adapters: Vec<AdapterView>,
    editing_target: Option<(Vec<u8>, String)>,
    reply_target: Option<(Vec<u8>, String, String)>,
    pending_attachments: Vec<String>,
    local_display_name: String,
    self_node_id: Vec<u8>,
    avatar_paths: HashMap<Vec<u8>, String>,
    forza_udp_ports: Vec<u32>,
    forza_packets_total: u64,
    voice_active: bool,
    voice_muted: bool,
    voice_deafened: bool,
    voice_ptt_mode: bool,
    voice_ptt_pressed: bool,
    voice_master_vol: f32,
    voice_vad_db: f32,
    voice_quality: String,
    peer_mix: HashMap<Vec<u8>, (f32, bool)>,
    forza_game_profile: String,
    forza: forza_view::ForzaGpuiState,
    forza_stage: Entity<ForzaStageEntity>,
    route_diag_summary: String,
    route_diag_json: String,
    route_has_hijack: bool,
    screen_sharing: bool,
    screen_watching: bool,
    screen_codec: String,
    screen_mtu: u32,
    screen_zero_copy: bool,
    share_bitrate_mbps: u32,
    share_fps: u32,
    share_target_peer: Option<(Vec<u8>, String)>,
    // Native EntityInputHandler inputs
    search_input: Entity<ImeInput>,
    composer_input: Entity<ImeInput>,
    sidebar_filter_input: Entity<ImeInput>,
    app_icon: Arc<Image>,
    upload_path_input: Entity<ImeInput>,
    display_name_input: Entity<ImeInput>,
    accent_input: Entity<ImeInput>,
    modal_input: Entity<ImeInput>,
}

impl WireLoomGpuiView {
    fn strings(&self) -> &'static Strings {
        Strings::for_pref(self.ui_state.language)
    }

    fn is_chat_visible(&self) -> bool {
        matches!(
            self.workspace,
            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
        )
    }

    fn record_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let is_max = window.is_maximized();
        if !is_max {
            let b = window.window_bounds().get_bounds();
            let w: f32 = b.size.width.into();
            let h: f32 = b.size.height.into();
            if w >= 640.0 && h >= 480.0 {
                self.normal_window_state.width = w;
                self.normal_window_state.height = h;
                #[cfg(any(target_os = "windows", target_os = "macos"))]
                {
                    let x: f32 = b.origin.x.into();
                    let y: f32 = b.origin.y.into();
                    self.normal_window_state.x = Some(x);
                    self.normal_window_state.y = Some(y);
                }
                #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
                {
                    self.normal_window_state.x = None;
                    self.normal_window_state.y = None;
                }
            }
        }
        self.normal_window_state.maximized = is_max;
        let next = self.normal_window_state.clone();
        if !self.ui_state.set_window_state("gpui", next) {
            return;
        }
        if let Ok(mut guard) = self.shared_state_for_close.lock() {
            *guard = self.ui_state.clone();
        }
        // 400ms debounced one-shot save (dropping previous Task cancels prior timer -> 0 idle wakeups).
        self.win_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |v, _| {
                v.ui_state.save();
            });
        }));
    }

    fn active_channel_display_name(&self) -> String {
        self.channels
            .iter()
            .find(|c| c.id == self.active_channel)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| self.active_channel.clone())
    }

    fn default_channel_display_name(&self) -> String {
        self.channels
            .iter()
            .find(|c| c.id == "general")
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "general".to_string())
    }

    fn add_pending_attachments(&mut self, paths: Vec<String>) {
        let s = self.strings();
        for raw in paths {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() || !Path::new(&trimmed).is_file() {
                continue;
            }
            if self.pending_attachments.len() >= MAX_PENDING_ATTACHMENTS {
                self.action_banner = s.max_attachments_reached.into();
                break;
            }
            if !self.pending_attachments.contains(&trimmed) {
                self.pending_attachments.push(trimmed);
            }
        }
    }

    fn sync_shared_state(&self) {
        if let Ok(mut guard) = self.shared_state_for_close.lock() {
            *guard = self.ui_state.clone();
        }
    }

    fn persist_ui_state(&mut self) {
        self.ui_state.clamp_layout();
        self.sync_shared_state();
        self.ui_state.save();
    }

    fn new(
        cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
        upd_rx: async_channel::Receiver<DaemonUpdate>,
        shared_state_for_close: Arc<Mutex<UiState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ui_state = UiState::load();
        if let Ok(mut g) = shared_state_for_close.lock() {
            *g = ui_state.clone();
        }
        let s = Strings::for_pref(ui_state.language);
        let init_vol = ui_state.voice_master_volume;
        let init_vad = ui_state.voice_vad_threshold_db;
        let init_qual = ui_state.voice_quality_preset.clone();

        let search_input = cx.new(|cx| ImeInput::new(s.search_placeholder, cx));
        let composer_input = cx.new(|cx| ImeInput::new_multiline(s.composer_placeholder, cx));
        let sidebar_filter_input =
            cx.new(|cx| ImeInput::new(s.sidebar_filter_placeholder, cx));
        let upload_path_input = cx.new(|cx| ImeInput::new(s.upload_placeholder, cx));
        let display_name_input = cx.new(|cx| ImeInput::new(s.display_name_placeholder, cx));
        let modal_input = cx.new(|cx| ImeInput::new("", cx));
        let app_icon = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            APP_ICON_PNG_64.to_vec(),
        ));

        cx.subscribe_in(
            &display_name_input,
            window,
            |this, input, ev: &ImeInputEvent, _, cx| match ev {
                ImeInputEvent::Submit(name) => {
                    let trimmed = name.trim().to_string();
                    if !trimmed.is_empty() {
                        let _ = this.cmd_tx.send(DaemonCmd::SetDisplayName {
                            display_name: trimmed,
                        });
                        cx.notify();
                    }
                }
                ImeInputEvent::ContextMenu(pos) => {
                    this.open_menu = None;
                    this.context_menu = Some(FloatingContextMenu {
                        pos: *pos,
                        kind: ContextMenuKind::TextInput {
                            entity: input.clone(),
                            read_only: false,
                        },
                    });
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe_in(
            &composer_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| match ev {
                ImeInputEvent::Submit(text) => {
                    this.context_menu = None;
                    this.open_menu = None;
                    let trimmed = text.trim().to_string();
                    let atts = std::mem::take(&mut this.pending_attachments);
                    if !trimmed.is_empty() || !atts.is_empty() {
                        if let Some((eid, _)) = this.editing_target.take() {
                            let _ = this.cmd_tx.send(DaemonCmd::EditMessage {
                                event_id: eid,
                                new_body: trimmed,
                            });
                        } else {
                            let reply_id = this
                                .reply_target
                                .take()
                                .map(|(eid, _, _)| eid)
                                .unwrap_or_default();
                            let _ = this.cmd_tx.send(DaemonCmd::SendMessage {
                                channel_id: this.active_channel.clone(),
                                body: trimmed,
                                reply_to_event_id: reply_id,
                                local_attachment_paths: atts,
                            });
                        }
                        this.composer_expanded = false;
                        input.update(cx, |i, cx| i.clear(window, cx));
                    }
                    cx.notify();
                }
                ImeInputEvent::VisualLinesChanged(_) => {
                    cx.notify();
                }
                ImeInputEvent::ContextMenu(pos) => {
                    this.open_menu = None;
                    this.context_menu = Some(FloatingContextMenu {
                        pos: *pos,
                        kind: ContextMenuKind::TextInput {
                            entity: input.clone(),
                            read_only: false,
                        },
                    });
                    cx.notify();
                }
                ImeInputEvent::PastedImage(path) => {
                    this.add_pending_attachments(vec![path.clone()]);
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe(&search_input, |this, input, ev: &ImeInputEvent, cx| match ev {
            ImeInputEvent::Submit(q) => {
                let _ = this.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: this.active_channel.clone(),
                    search_query: q.clone(),
                    refresh_adapters: false,
                });
                cx.notify();
            }
            ImeInputEvent::ContextMenu(pos) => {
                this.open_menu = None;
                this.context_menu = Some(FloatingContextMenu {
                    pos: *pos,
                    kind: ContextMenuKind::TextInput {
                        entity: input.clone(),
                        read_only: false,
                    },
                });
                cx.notify();
            }
            _ => {}
        })
        .detach();

        cx.observe(&sidebar_filter_input, |_, _, cx| {
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &sidebar_filter_input,
            window,
            |this, input, ev: &ImeInputEvent, _, cx| {
                if let ImeInputEvent::ContextMenu(pos) = ev {
                    this.open_menu = None;
                    this.context_menu = Some(FloatingContextMenu {
                        pos: *pos,
                        kind: ContextMenuKind::TextInput {
                            entity: input.clone(),
                            read_only: false,
                        },
                    });
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &upload_path_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| match ev {
                ImeInputEvent::Submit(path) => {
                    let trimmed = path.trim().trim_matches('"').to_string();
                    if !trimmed.is_empty() {
                        let _ = this.cmd_tx.send(DaemonCmd::PutFile {
                            channel_id: this.active_channel.clone(),
                            local_path: trimmed,
                        });
                        input.update(cx, |i, cx| i.clear(window, cx));
                        cx.notify();
                    }
                }
                ImeInputEvent::ContextMenu(pos) => {
                    this.open_menu = None;
                    this.context_menu = Some(FloatingContextMenu {
                        pos: *pos,
                        kind: ContextMenuKind::TextInput {
                            entity: input.clone(),
                            read_only: false,
                        },
                    });
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe_in(
            &modal_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| match ev {
                ImeInputEvent::Submit(_) => {
                    this.submit_prompt_dialog(window, cx);
                }
                ImeInputEvent::ContextMenu(pos) => {
                    this.context_menu = Some(FloatingContextMenu {
                        pos: *pos,
                        kind: ContextMenuKind::TextInput {
                            entity: input.clone(),
                            read_only: false,
                        },
                    });
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        // ZERO-IDLE EVENT-DRIVEN ASYNC RECEIVER (0 wakeups/sec when idle!)
        cx.spawn(async move |this, cx| {
            while let Ok(first) = upd_rx.recv().await {
                let mut batch = vec![first];
                while let Ok(more) = upd_rx.try_recv() {
                    batch.push(more);
                }
                let ok = this.update(cx, |view, cx| {
                    for upd in batch {
                        view.apply_daemon_update(upd, cx);
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        let init_strings = Strings::for_pref(ui_state.language);
        let forza_stage = cx.new(|_| ForzaStageEntity::new(init_strings));
        let accent_input = {
            let acc_init = ui_state.accent_color.clone();
            let acc_ph = init_strings.accent_custom_placeholder;
            cx.new(|cx| {
                let mut i = ImeInput::new(acc_ph, cx);
                i.set_text(acc_init, window, cx);
                i
            })
        };

        let init_win_state = ui_state
            .get_window_state("gpui")
            .cloned()
            .unwrap_or(WindowState {
                width: 1360.0,
                height: 880.0,
                x: None,
                y: None,
                maximized: false,
            });

        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.was_window_active = active;
            if active && this.chat_at_bottom && this.is_chat_visible() {
                this.notifier.dismiss_channel(&this.active_channel);
            }
            cx.notify();
        })
        .detach();

        cx.observe_window_bounds(window, |this, window, cx| {
            this.record_window_bounds(window, cx);
        })
        .detach();

        let mut init_forza = forza_view::ForzaGpuiState::default();
        init_forza.auto_reset_enabled = ui_state.forza_auto_reset;

        Self {
            cmd_tx,
            ui_state,
            shared_state_for_close,
            notifier: OsNotifier::new("org.wireloom.ui.gpui"),
            connected_version: None,
            offline_reason: None,
            node_summary: "".into(),
            telemetry_summary: None,
            action_banner: "".into(),
            chunk_progress: "".into(),
            last_invite: "".into(),
            workspace: ActiveWorkspace::Chat,
            open_menu: None,
            context_menu: None,
            confirm_dialog: None,
            delete_channel_merge_checked: true,
            channel_manage_expanded: false,
            lightbox: None,
            prompt_dialog: None,
            active_splitter: None,
            active_channel: "general".into(),
            channels: vec![ChannelView {
                id: "general".into(),
                name: "general".into(),
            }],
            peers: Vec::new(),
            messages: Vec::new(),
            has_older_messages: false,
            loading_older: false,
            expanded_timestamps: HashSet::new(),
            chat_scroll_handle: ScrollHandle::new(),
            files_scroll_handle: ScrollHandle::new(),
            settings_scroll_handle: ScrollHandle::new(),
            inspector_scroll_handle: ScrollHandle::new(),
            channels_scroll_handle: ScrollHandle::new(),
            peers_scroll_handle: ScrollHandle::new(),
            games_side_scroll_handle: ScrollHandle::new(),
            chat_scrollbar_state: ScrollbarState::new(),
            files_scrollbar_state: ScrollbarState::new(),
            settings_scrollbar_state: ScrollbarState::new(),
            inspector_scrollbar_state: ScrollbarState::new(),
            channels_scrollbar_state: ScrollbarState::new(),
            peers_scrollbar_state: ScrollbarState::new(),
            games_side_scrollbar_state: ScrollbarState::new(),
            game_state: ipc::GameStateSnapshot {
                active_game: "xiangqi".into(),
                ai_level: 5,
                assist_level: 6,
                human_side: 1,
                side_to_move: 1,
                first_win_rate: 0.5,
                assist_allowed: true,
                review_cursor: -1,
                ..Default::default()
            },
            game_selected_sq: None,
            game_panel_tab: GamesPanelTab::Assist,
            game_panel_open: true,
            game_chat_open: true,
            game_target_peer: None,
            game_board_bounds: Arc::new(Mutex::new(Bounds::default())),
            chat_at_bottom: true,
            saved_chat_at_bottom: true,
            saved_chat_offset_y: 0.0,
            pending_chat_scroll_restore: false,
            composer_expanded: false,
            chat_needs_initial_scroll: true,
            unread_below: 0,
            highlighted_event_id: None,
            pending_jump_event_id: None,
            last_win_size: (0.0, 0.0),
            last_chat_vp_h: 0.0,
            was_window_active: true,
            programmatic_bottom_until: None,
            normal_window_state: init_win_state,
            win_save_task: None,
            files: Vec::new(),
            adapters: Vec::new(),
            editing_target: None,
            reply_target: None,
            pending_attachments: Vec::new(),
            local_display_name: String::new(),
            self_node_id: Vec::new(),
            avatar_paths: HashMap::new(),
            forza_udp_ports: vec![5300, 5555],
            forza_packets_total: 0,
            voice_active: false,
            voice_muted: false,
            voice_deafened: false,
            voice_ptt_mode: false,
            voice_ptt_pressed: false,
            voice_master_vol: init_vol,
            voice_vad_db: init_vad,
            voice_quality: init_qual,
            peer_mix: HashMap::new(),
            forza_game_profile: "auto".into(),
            forza: init_forza,
            forza_stage,
            route_diag_summary: String::new(),
            route_diag_json: String::new(),
            route_has_hijack: false,
            screen_sharing: false,
            screen_watching: false,
            screen_codec: String::new(),
            screen_mtu: 1408,
            screen_zero_copy: false,
            share_bitrate_mbps: 50,
            share_fps: 60,
            share_target_peer: None,
            search_input,
            composer_input,
            sidebar_filter_input,
            app_icon,
            upload_path_input,
            display_name_input,
            accent_input,
            modal_input,
        }
    }

    fn open_prompt(
        &mut self,
        title: impl Into<String>,
        hint: impl Into<String>,
        initial: impl Into<String>,
        kind: PromptKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        self.context_menu = None;
        self.confirm_dialog = None;
        let hint_s = hint.into();
        let init_s = initial.into();
        self.modal_input.update(cx, |i, cx| {
            i.set_placeholder(hint_s.clone(), cx);
            i.set_text(init_s, window, cx);
        });
        self.prompt_dialog = Some(PromptDialog {
            title: title.into(),
            hint: hint_s,
            kind,
        });
        cx.notify();
    }

    fn submit_prompt_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dlg) = self.prompt_dialog.take() else {
            return;
        };
        let raw = self.modal_input.read(cx).text().trim().to_string();
        self.modal_input.update(cx, |i, cx| i.clear(window, cx));
        if raw.is_empty() {
            cx.notify();
            return;
        }
        match dlg.kind {
            PromptKind::NewChannel => {
                let id = raw
                    .trim_start_matches('#')
                    .to_ascii_lowercase()
                    .replace(' ', "-");
                if !id.is_empty() {
                    self.save_scroll_state();
                    self.active_channel = id.clone();
                    self.chat_needs_initial_scroll = true;
                    let _ = self.cmd_tx.send(DaemonCmd::CreateChannel { channel_id: id });
                }
            }
            PromptKind::RenameChannel { channel_id } => {
                let cleaned = raw.trim().trim_start_matches('#').trim().to_string();
                if !cleaned.is_empty() {
                    let _ = self.cmd_tx.send(DaemonCmd::RenameChannel {
                        channel_id,
                        name: cleaned,
                    });
                }
            }
            PromptKind::AddPeer => {
                let parts: Vec<&str> = raw.split('|').map(|p| p.trim()).collect();
                if let Some(hex) = parts.first()
                    && let Some(nid) = decode_hex(hex)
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
                    let _ = self.cmd_tx.send(DaemonCmd::AddPeer {
                        node_id: nid,
                        display_name: dname,
                        endpoints: eps,
                    });
                }
            }
            PromptKind::JoinCluster => {
                let _ = self.cmd_tx.send(DaemonCmd::JoinCluster { invite: raw });
            }
            PromptKind::EditDisplayName => {
                let _ = self
                    .cmd_tx
                    .send(DaemonCmd::SetDisplayName { display_name: raw });
            }
            PromptKind::UpdateEndpoints => {
                let eps: Vec<String> = raw
                    .split(',')
                    .map(|e| e.trim().to_string())
                    .filter(|e| !e.is_empty())
                    .collect();
                if !eps.is_empty() {
                    let _ = self
                        .cmd_tx
                        .send(DaemonCmd::UpdateLocalEndpoints { endpoints: eps });
                }
            }
            PromptKind::ForzaSelectDrivers => {
                let mut parts = raw.split(',').map(|x| x.trim().to_string());
                let p = parts.next().unwrap_or_default();
                let sec = parts.next().unwrap_or_default();
                let _ = self.cmd_tx.send(DaemonCmd::ForzaAction {
                    action: "select_drivers".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: None,
                    primary_driver_id: p,
                    secondary_driver_id: sec,
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: self.active_channel.clone(),
                    udp_ports: vec![],
                });
            }
            PromptKind::ForzaDriverAlias { driver_id } => {
                let _ = self.cmd_tx.send(DaemonCmd::ForzaAction {
                    action: "set_driver_alias".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: None,
                    primary_driver_id: driver_id,
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: raw,
                    channel_id: self.active_channel.clone(),
                    udp_ports: vec![],
                });
            }
            PromptKind::ForzaCarName { car_ordinal } => {
                let _ = self.cmd_tx.send(DaemonCmd::ForzaAction {
                    action: "set_car_name".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: None,
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal,
                    custom_name: raw,
                    channel_id: self.active_channel.clone(),
                    udp_ports: vec![],
                });
            }
            PromptKind::ForzaUdpPorts => {
                let ports: Vec<u32> = raw
                    .split(',')
                    .filter_map(|p| p.trim().parse::<u32>().ok())
                    .filter(|&p| (1024..=65535).contains(&p))
                    .collect();
                if !ports.is_empty() {
                    let _ = self.cmd_tx.send(DaemonCmd::ForzaAction {
                        action: "set_udp_ports".into(),
                        demo_hz: self.forza.demo_hz,
                        game_profile: String::new(),
                        use_imperial: None,
                        recording: None,
                        auto_reset: None,
                        primary_driver_id: String::new(),
                        secondary_driver_id: String::new(),
                        car_ordinal: 0,
                        custom_name: String::new(),
                        channel_id: self.active_channel.clone(),
                        udp_ports: ports,
                    });
                }
            }
            PromptKind::ForzaHudConfig => {
                let parts: Vec<&str> = raw.split(',').map(|x| x.trim()).collect();
                if let Some(l) = parts.first() {
                    self.ui_state.forza_hud_layout = l.to_ascii_lowercase();
                }
                if let Some(op) = parts.get(1).and_then(|v| v.parse::<f32>().ok()) {
                    self.ui_state.forza_hud_opacity = op;
                }
                if let Some(lk) = parts.get(2) {
                    self.ui_state.forza_hud_locked =
                        lk.eq_ignore_ascii_case("locked") || *lk == "true";
                }
                if let Some(mm) = parts.get(3) {
                    self.ui_state.forza_hud_show_minimap =
                        !(mm.eq_ignore_ascii_case("nomap") || mm.eq_ignore_ascii_case("false") || *mm == "0");
                }
                let reset_pos = parts
                    .get(4)
                    .map(|r| r.eq_ignore_ascii_case("reset"))
                    .unwrap_or(false);
                self.persist_ui_state();
                spawn_forza_hud_process_with_options(&ForzaHudLaunchOptions {
                    shm_path: self.forza.shm_path.as_deref(),
                    layout: &self.ui_state.forza_hud_layout,
                    opacity: self.ui_state.forza_hud_opacity,
                    locked: self.ui_state.forza_hud_locked,
                    show_minimap: self.ui_state.forza_hud_show_minimap,
                    reset_position: reset_pos,
                });
            }
        }
        cx.notify();
    }

    fn set_workspace(&mut self, ws: ActiveWorkspace, cx: &mut Context<Self>) {
        let prev = self.workspace;
        // Strict no-op when re-clicking the already-active workspace: never rebuild or reset scroll!
        if prev == ws {
            if self.open_menu.is_some() || self.context_menu.is_some() {
                self.open_menu = None;
                self.context_menu = None;
                cx.notify();
            }
            return;
        }
        let prev_had_chat = matches!(
            prev,
            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
        );
        if prev_had_chat {
            self.saved_chat_at_bottom = self.chat_at_bottom;
            self.saved_chat_offset_y = self.chat_scroll_handle.offset().y.into();
        }
        self.workspace = ws;
        self.open_menu = None;
        self.context_menu = None;
        self.action_banner = "".into();
        if ws == ActiveWorkspace::Forza && prev != ActiveWorkspace::Forza {
            let _ = self.cmd_tx.send(DaemonCmd::ForzaAction {
                action: "get_state".into(),
                demo_hz: self.forza.demo_hz,
                game_profile: String::new(),
                use_imperial: None,
                recording: None,
                auto_reset: None,
                primary_driver_id: String::new(),
                secondary_driver_id: String::new(),
                car_ordinal: 0,
                custom_name: String::new(),
                channel_id: self.active_channel.clone(),
                udp_ports: vec![],
            });
        } else if ws != ActiveWorkspace::Forza && prev == ActiveWorkspace::Forza {
            self.forza.rate.reset();
        }
        if ws == ActiveWorkspace::Settings {
            let _ = self.cmd_tx.send(DaemonCmd::RefreshAdapters);
        } else if ws == ActiveWorkspace::Files {
            let _ = self.cmd_tx.send(DaemonCmd::RefreshFiles);
        } else if ws == ActiveWorkspace::Games {
            self.send_game_action(ipc::GameActionRequest {
                action: "get_state".into(),
                ..Default::default()
            });
        }
        let next_has_chat = matches!(
            ws,
            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
        );
        if next_has_chat {
            self.chat_at_bottom = self.saved_chat_at_bottom;
            self.pending_chat_scroll_restore = true;
            if self.saved_chat_at_bottom {
                self.chat_scroll_handle.scroll_to_bottom();
                if self.was_window_active {
                    self.notifier.dismiss_channel(&self.active_channel);
                }
            } else {
                self.chat_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(self.saved_chat_offset_y)));
            }
        }
        cx.notify();
    }

    fn send_game_action(&self, mut req: ipc::GameActionRequest) {
        if req.channel_id.is_empty() {
            req.channel_id = self.active_channel.clone();
        }
        if req.game_id.is_empty() {
            req.game_id = self.game_state.active_game.clone();
        }
        let _ = self.cmd_tx.send(DaemonCmd::GameAction(req));
    }

    fn sync_chat_scroll_position(&mut self) {
        if let Some(until) = self.programmatic_bottom_until
            && Instant::now() < until
        {
            self.chat_scroll_handle.scroll_to_bottom();
            self.chat_at_bottom = true;
            self.saved_chat_at_bottom = true;
            self.unread_below = 0;
            return;
        }
        let max_y: f32 = self.chat_scroll_handle.max_offset().y.into();
        let off_y: f32 = self.chat_scroll_handle.offset().y.into();
        let at_bottom = max_y <= 2.0 || (max_y + off_y) <= 24.0;
        self.chat_at_bottom = at_bottom;
        self.saved_chat_at_bottom = at_bottom;
        self.saved_chat_offset_y = off_y;
        if at_bottom {
            self.unread_below = 0;
            if self.was_window_active && self.is_chat_visible() {
                self.notifier.dismiss_channel(&self.active_channel);
            }
        }
        if self.has_older_messages
            && !self.loading_older
            && max_y > 80.0
            && (-off_y) <= 36.0
            && let Some(oldest) = self.messages.first()
        {
            self.loading_older = true;
            let _ = self.cmd_tx.send(DaemonCmd::LoadOlderMessages {
                channel_id: self.active_channel.clone(),
                before_hlc_physical_ms: oldest.hlc_physical_ms,
                before_hlc_logical: oldest.hlc_logical,
                before_event_id: oldest.event_id.clone(),
            });
        }
    }

    fn compute_scroll_metrics(&self) -> (bool, f32) {
        let max_y: f32 = self.chat_scroll_handle.max_offset().y.into();
        let off_y: f32 = self.chat_scroll_handle.offset().y.into();
        if max_y <= 2.0 {
            return (true, 1.0);
        }
        let scrolled = (-off_y).clamp(0.0, max_y);
        let at_bottom = scrolled >= max_y - 24.0;
        (at_bottom, (scrolled / max_y).clamp(0.0, 1.0))
    }

    fn save_scroll_state(&mut self) {
        let (at_bottom, fraction) = self.compute_scroll_metrics();
        if self.ui_state.set_scroll(
            &self.active_channel,
            ChannelScrollState {
                at_bottom,
                fraction,
                anchor_event_id: String::new(),
            },
        ) {
            self.persist_ui_state();
        }
    }

    fn restore_scroll_position(&mut self) {
        if let Some(saved) = self.ui_state.get_scroll(&self.active_channel).cloned()
            && !saved.at_bottom
            && !self.messages.is_empty()
        {
            self.chat_at_bottom = false;
            let max_idx = self.messages.len().saturating_sub(1);
            let idx = ((saved.fraction.clamp(0.0, 1.0) * max_idx as f32).floor() as usize)
                .min(max_idx);
            let item_offset = usize::from(self.has_older_messages);
            self.chat_scroll_handle.scroll_to_item(idx + item_offset);
            return;
        }
        self.chat_at_bottom = true;
        self.unread_below = 0;
        self.notifier.dismiss_channel(&self.active_channel);
        self.chat_scroll_handle.scroll_to_bottom();
    }

    fn jump_to_message(&mut self, target_id: &[u8], cx: &mut Context<Self>) {
        if target_id.is_empty() {
            return;
        }
        if let Some(idx) = self.messages.iter().position(|m| m.event_id == target_id) {
            let item_offset = usize::from(self.has_older_messages);
            self.chat_at_bottom = false;
            self.chat_scroll_handle.scroll_to_item(idx + item_offset);
            self.highlighted_event_id = Some((target_id.to_vec(), Instant::now()));
            self.pending_jump_event_id = None;
            cx.notify();
            return;
        }
        if self.has_older_messages
            && let Some(oldest) = self.messages.first()
        {
            self.pending_jump_event_id = Some(target_id.to_vec());
            let _ = self.cmd_tx.send(DaemonCmd::LoadOlderMessages {
                channel_id: self.active_channel.clone(),
                before_hlc_physical_ms: oldest.hlc_physical_ms,
                before_hlc_logical: oldest.hlc_logical,
                before_event_id: oldest.event_id.clone(),
            });
            cx.notify();
        }
    }

    fn set_language(&mut self, pref: LanguagePref, cx: &mut Context<Self>) {
        self.ui_state.language = pref;
        self.persist_ui_state();
        let s = Strings::for_pref(pref);
        self.search_input
            .update(cx, |i, cx| i.set_placeholder(s.search_placeholder, cx));
        self.composer_input
            .update(cx, |i, cx| i.set_placeholder(s.composer_placeholder, cx));
        self.sidebar_filter_input
            .update(cx, |i, cx| i.set_placeholder(s.sidebar_filter_placeholder, cx));
        self.upload_path_input
            .update(cx, |i, cx| i.set_placeholder(s.upload_placeholder, cx));
        self.display_name_input
            .update(cx, |i, cx| i.set_placeholder(s.display_name_placeholder, cx));
        self.action_banner = s.settings_saved.into();
        cx.notify();
    }

    fn send_voice(&self, action: &str, flag: bool, volume: f32, vad_db: f32, quality: String, target: Vec<u8>) {
        let _ = self.cmd_tx.send(DaemonCmd::VoiceAction {
            action: action.to_string(),
            room_id: self.active_channel.clone(),
            flag,
            volume,
            vad_threshold_db: vad_db,
            quality_preset: quality,
            target_node_id: target,
        });
    }

    fn send_screen(&self, action: &str, override_target: Option<Vec<u8>>) {
        let target_node_id = override_target.unwrap_or_else(|| {
            self.share_target_peer
                .as_ref()
                .map(|(id, _)| id.clone())
                .unwrap_or_default()
        });
        let _ = self.cmd_tx.send(DaemonCmd::ScreenShareAction {
            action: action.to_string(),
            target_node_id,
            bitrate_mbps: self.share_bitrate_mbps,
            fps: self.share_fps,
        });
    }

    fn cycle_screen_target(&mut self) {
        let remotes: Vec<(Vec<u8>, String)> = self
            .peers
            .iter()
            .filter(|p| !p.is_self)
            .map(|p| (p.node_id.clone(), p.display_name.clone()))
            .collect();
        if remotes.is_empty() {
            self.share_target_peer = None;
            return;
        }
        let next = match &self.share_target_peer {
            None => Some(remotes[0].clone()),
            Some((cid, _)) => {
                let idx = remotes.iter().position(|(id, _)| id == cid);
                match idx {
                    Some(i) if i + 1 < remotes.len() => Some(remotes[i + 1].clone()),
                    _ => None,
                }
            }
        };
        self.share_target_peer = next;
    }

    fn apply_daemon_update(&mut self, upd: DaemonUpdate, cx: &mut Context<Self>) {
        match upd {
            DaemonUpdate::Connected(ver) => {
                self.connected_version = Some(ver);
                self.offline_reason = None;
                let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: self.active_channel.clone(),
                    search_query: self.search_input.read(cx).text().to_string(),
                    refresh_adapters: true,
                });
                let _ = self.cmd_tx.send(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: Some(self.ui_state.forza_auto_reset),
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    channel_id: self.active_channel.clone(),
                    udp_ports: vec![],
                });
            }
            DaemonUpdate::Disconnected(reason) => {
                self.connected_version = None;
                self.offline_reason = Some(reason);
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
                self.node_summary = node_summary.into();
                if !local_display_name.is_empty() && self.local_display_name != local_display_name {
                    self.local_display_name = local_display_name;
                }
                if !channels.is_empty() {
                    self.channels = channels;
                }
                self.avatar_paths.clear();
                for p in &peers {
                    if p.is_self {
                        self.self_node_id = p.node_id.clone();
                    }
                    if !p.avatar_local_path.is_empty() && Path::new(&p.avatar_local_path).is_file() {
                        self.avatar_paths
                            .insert(p.node_id.clone(), p.avatar_local_path.clone());
                    }
                }
                self.peers = peers;
                let mut existing_map: HashMap<Vec<u8>, MessageView> = self
                    .messages
                    .drain(..)
                    .map(|mv| (mv.event_id.clone(), mv))
                    .collect();
                let mut next_msgs = Vec::with_capacity(messages.len());
                for m in &messages {
                    if let Some(prev) = existing_map.remove(&m.event_id)
                        && prev.matches_proto(m)
                    {
                        next_msgs.push(prev);
                    } else {
                        next_msgs.push(MessageView::from_proto(m, cx));
                    }
                }
                self.messages = next_msgs;
                self.has_older_messages = has_more_messages;
                self.loading_older = false;
                self.files = files;
                self.adapters = adapters;
                if self.chat_needs_initial_scroll {
                    self.chat_needs_initial_scroll = false;
                    self.restore_scroll_position();
                } else if self.chat_at_bottom {
                    self.chat_scroll_handle.scroll_to_bottom();
                }
            }
            DaemonUpdate::AdaptersOnly(adapters) => {
                self.adapters = adapters;
            }
            DaemonUpdate::FilesOnly(files) => {
                self.files = files;
            }
            DaemonUpdate::OlderMessages {
                channel_id,
                messages,
                has_more,
            } => {
                self.loading_older = false;
                if channel_id == self.active_channel {
                    let mut existing_ids: HashSet<Vec<u8>> =
                        self.messages.iter().map(|m| m.event_id.clone()).collect();
                    let mut older_views: Vec<MessageView> = Vec::with_capacity(messages.len());
                    for m in &messages {
                        if existing_ids.insert(m.event_id.clone()) {
                            older_views.push(MessageView::from_proto(m, cx));
                        }
                    }
                    older_views.append(&mut self.messages);
                    self.messages = older_views;
                    self.has_older_messages = has_more;
                    if let Some(pending) = self.pending_jump_event_id.clone() {
                        if let Some(idx) = self.messages.iter().position(|m| m.event_id == pending)
                        {
                            let item_offset = usize::from(self.has_older_messages);
                            self.chat_at_bottom = false;
                            self.chat_scroll_handle.scroll_to_item(idx + item_offset);
                            self.highlighted_event_id = Some((pending, Instant::now()));
                            self.pending_jump_event_id = None;
                        } else if !has_more {
                            self.pending_jump_event_id = None;
                        }
                    }
                }
            }
            DaemonUpdate::ChatReceived(raw_msg) => {
                let already_seen = self.messages.iter().any(|x| x.event_id == raw_msg.event_id);
                let actively_reading_channel = self.was_window_active
                    && self.is_chat_visible()
                    && raw_msg.channel_id == self.active_channel
                    && self.chat_at_bottom;
                if !raw_msg.is_self
                    && !raw_msg.is_deleted
                    && !raw_msg.is_edited
                    && !already_seen
                    && !actively_reading_channel
                {
                    let notify_body = if raw_msg.body_text.trim().is_empty()
                        && !raw_msg.attachment_filename.is_empty()
                    {
                        format!("[Image] {}", raw_msg.attachment_filename)
                    } else {
                        raw_msg.body_text.clone()
                    };
                    self.notifier.notify_message(
                        &raw_msg.sender_name,
                        &raw_msg.channel_id,
                        &notify_body,
                    );
                }
                if raw_msg.channel_id == self.active_channel
                    && self.search_input.read(cx).text().trim().is_empty()
                {
                    let view = MessageView::from_proto(&raw_msg, cx);
                    if let Some(ex) = self
                        .messages
                        .iter_mut()
                        .find(|x| x.event_id == view.event_id)
                    {
                        *ex = view;
                    } else {
                        let is_self = view.is_self;
                        let (at_bot, _) = self.compute_scroll_metrics();
                        self.chat_at_bottom = at_bot;
                        self.messages.push(view);
                        if at_bot || is_self {
                            self.chat_at_bottom = true;
                            self.unread_below = 0;
                            self.chat_scroll_handle.scroll_to_bottom();
                        } else {
                            self.unread_below = self.unread_below.saturating_add(1);
                        }
                    }
                } else if raw_msg.channel_id == self.active_channel {
                    let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                        channel_id: self.active_channel.clone(),
                        search_query: self.search_input.read(cx).text().to_string(),
                        refresh_adapters: false,
                    });
                }
            }
            DaemonUpdate::ChunkProgress(p) => self.chunk_progress = p.into(),
            DaemonUpdate::VoiceState {
                active,
                muted,
                deafened,
                ptt_mode,
                master_volume,
                vad_threshold_db,
                quality_preset,
            } => {
                self.voice_active = active;
                self.voice_muted = muted;
                self.voice_deafened = deafened;
                self.voice_ptt_mode = ptt_mode;
                if master_volume > 0.001 || self.voice_master_vol != 0.0 {
                    self.voice_master_vol = master_volume.clamp(0.0, 2.0);
                }
                if vad_threshold_db < -1.0 {
                    self.voice_vad_db = vad_threshold_db.clamp(-80.0, -10.0);
                }
                if !quality_preset.is_empty() {
                    self.voice_quality = quality_preset;
                }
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
                udp_packets_total,
            } => {
                self.forza.streaming = active;
                self.forza.udp_listening = udp_listening;
                self.forza.demo_active = demo_active;
                self.forza.demo_dual = demo_dual;
                if demo_hz > 0 {
                    self.forza.demo_hz = demo_hz;
                }
                self.forza.use_imperial = use_imperial;
                self.forza.recording = recording;
                self.forza.auto_reset_enabled = auto_reset;
                self.forza.driver_count = driver_count;
                if !game_profile.is_empty() {
                    self.forza_game_profile = game_profile;
                }
                if !udp_ports.is_empty() {
                    self.forza_udp_ports = udp_ports;
                }
                self.forza_packets_total = udp_packets_total;
                if !shm_path.is_empty() {
                    self.forza.shm_path = Some(shm_path);
                }
                self.forza.last_gen = 0;
                let _ = self.forza.on_vsync_frame();
                if !active {
                    self.forza.rate.reset();
                }
            }
            DaemonUpdate::RouteDiag {
                summary,
                sing_box_json,
                has_hijack,
            } => {
                self.route_diag_summary = summary;
                self.route_diag_json = sing_box_json;
                self.route_has_hijack = has_hijack;
            }
            DaemonUpdate::GameState(st) => {
                self.game_state = *st;
                self.game_selected_sq = None;
            }
            DaemonUpdate::ScreenState {
                sharing,
                watching,
                codec,
                mtu,
                zero_copy,
            } => {
                self.screen_sharing = sharing;
                self.screen_watching = watching;
                self.screen_codec = codec;
                self.screen_mtu = mtu;
                self.screen_zero_copy = zero_copy;
            }
            DaemonUpdate::Telemetry {
                text,
                voice_active,
                voice_deafened,
                screen_sharing,
                screen_watching,
            } => {
                self.telemetry_summary = text.map(Into::into);
                self.voice_active = voice_active;
                self.voice_deafened = voice_deafened;
                self.screen_sharing = screen_sharing;
                self.screen_watching = screen_watching;
            }
            DaemonUpdate::Banner(b) => self.action_banner = b.into(),
            DaemonUpdate::InviteGenerated(inv) => {
                self.last_invite = inv.clone().into();
                cx.write_to_clipboard(ClipboardItem::new_string(inv));
                self.action_banner = self.strings().invite_copied.into();
                let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: self.active_channel.clone(),
                    search_query: self.search_input.read(cx).text().to_string(),
                    refresh_adapters: false,
                });
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum GpuiGlyph {
    Minimize,
    Maximize,
    Restore,
    Close,
    ChevronDown,
    MoreDots,
    PaneLeft,
    PaneRight,
}

fn gpui_vec_icon(glyph: GpuiGlyph, sz: f32, color_hex: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let cx: f32 = bounds.origin.x.into();
            let cy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let mx = cx + w * 0.5;
            let my = cy + h * 0.5;
            let col = rgb(color_hex);
            let stroke_path = |pts: &[(f32, f32)], width: f32, window: &mut Window| {
                if pts.len() < 2 {
                    return;
                }
                let mut b = PathBuilder::stroke(px(width));
                b.move_to(Point::new(px(pts[0].0), px(pts[0].1)));
                for &(x, y) in &pts[1..] {
                    b.line_to(Point::new(px(x), px(y)));
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, col);
                }
            };
            match glyph {
                GpuiGlyph::Minimize => {
                    stroke_path(&[(mx - 4.5, my), (mx + 4.5, my)], 1.35, window);
                }
                GpuiGlyph::Maximize => {
                    stroke_path(
                        &[
                            (mx - 4.2, my - 4.2),
                            (mx + 4.2, my - 4.2),
                            (mx + 4.2, my + 4.2),
                            (mx - 4.2, my + 4.2),
                            (mx - 4.2, my - 4.2),
                        ],
                        1.3,
                        window,
                    );
                }
                GpuiGlyph::Restore => {
                    stroke_path(
                        &[
                            (mx - 4.5, my - 2.2),
                            (mx + 2.2, my - 2.2),
                            (mx + 2.2, my + 4.5),
                            (mx - 4.5, my + 4.5),
                            (mx - 4.5, my - 2.2),
                        ],
                        1.25,
                        window,
                    );
                    stroke_path(
                        &[
                            (mx - 2.2, my - 2.2),
                            (mx - 2.2, my - 4.5),
                            (mx + 4.5, my - 4.5),
                            (mx + 4.5, my + 2.2),
                            (mx + 2.2, my + 2.2),
                        ],
                        1.25,
                        window,
                    );
                }
                GpuiGlyph::Close => {
                    stroke_path(&[(mx - 4.0, my - 4.0), (mx + 4.0, my + 4.0)], 1.4, window);
                    stroke_path(&[(mx + 4.0, my - 4.0), (mx - 4.0, my + 4.0)], 1.4, window);
                }
                GpuiGlyph::ChevronDown => {
                    stroke_path(
                        &[
                            (mx - 3.0, my - 1.4),
                            (mx, my + 1.8),
                            (mx + 3.0, my - 1.4),
                        ],
                        1.35,
                        window,
                    );
                }
                GpuiGlyph::MoreDots => {
                    for dx in [-4.0_f32, 0.0, 4.0] {
                        window.paint_quad(fill(
                            Bounds::new(
                                Point::new(px(mx + dx - 1.2), px(my - 1.2)),
                                size(px(2.4), px(2.4)),
                            ),
                            col,
                        ));
                    }
                }
                GpuiGlyph::PaneLeft => {
                    stroke_path(
                        &[
                            (mx - 5.5, my - 4.5),
                            (mx + 5.5, my - 4.5),
                            (mx + 5.5, my + 4.5),
                            (mx - 5.5, my + 4.5),
                            (mx - 5.5, my - 4.5),
                        ],
                        1.25,
                        window,
                    );
                    stroke_path(&[(mx - 1.8, my - 4.3), (mx - 1.8, my + 4.3)], 1.25, window);
                }
                GpuiGlyph::PaneRight => {
                    stroke_path(
                        &[
                            (mx - 5.5, my - 4.5),
                            (mx + 5.5, my - 4.5),
                            (mx + 5.5, my + 4.5),
                            (mx - 5.5, my + 4.5),
                            (mx - 5.5, my - 4.5),
                        ],
                        1.25,
                        window,
                    );
                    stroke_path(&[(mx + 1.8, my - 4.3), (mx + 1.8, my + 4.3)], 1.25, window);
                }
            }
        },
    )
    .w(px(sz))
    .h(px(sz))
}

fn btn(label: impl Into<SharedString>, id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(28.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .bg(rgb(0x1E1E24))
        .border_1()
        .border_color(rgba(0xffffff12))
        .text_size(px(12.0))
        .text_color(rgb(0xC8CBD3))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x25252D)).border_color(rgba(0xffffff24)).text_color(rgb(0xECEEF2)))
        .child(label.into())
}

fn menu_item(
    label: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    danger: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .text_color(if danger { rgb(SEMANTIC_DISCONNECTED) } else { rgb(0xECEEF2) })
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| {
            if danger {
                s.bg(rgba(0xDC26262E)).text_color(rgb(0xfecaca))
            } else {
                s.bg(rgb(0x25252D)).text_color(rgb(0xffffff))
            }
        })
        .child(label.into())
}

fn btn_ghost(
    label: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    danger: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .text_size(px(10.5))
        .text_color(rgb(0x8E929B))
        .cursor_pointer()
        .hover(move |s| {
            if danger {
                s.bg(rgba(0xDC26262E)).text_color(rgb(SEMANTIC_DISCONNECTED))
            } else {
                s.bg(rgb(0x25252D)).text_color(rgb(0xECEEF2))
            }
        })
        .child(label.into())
}

fn btn_stateful(
    label: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    bg_hex: u32,
    border_hex: u32,
    text_hex: u32,
    hover_hex: u32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(28.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .bg(rgb(bg_hex))
        .border_1()
        .border_color(rgb(border_hex))
        .text_size(px(12.0))
        .text_color(rgb(text_hex))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover_hex)))
        .child(label.into())
}

fn nav_rail_btn(
    glyph: &'static str,
    label: &'static str,
    icon_size: f32,
    id: &'static str,
    active: bool,
    theme: ThemeTokens,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .w(px(44.0))
        .h(px(46.0))
        .rounded(px(8.0))
        .bg(if active { rgb(theme.accent_rgb) } else { rgba(0x00000000) })
        .border_0()
        .text_color(if active { rgb(theme.accent_fg_rgb) } else { rgb(theme.text_secondary_rgb) })
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s.bg(rgb(theme.accent_hover_rgb)).text_color(rgb(theme.accent_fg_rgb))
            } else {
                s.bg(rgb(theme.bg_l3_hover_rgb)).text_color(rgb(theme.text_primary_rgb))
            }
        })
        .child(
            div()
                .text_size(px(icon_size))
                .line_height(px(icon_size + 2.0))
                .child(glyph),
        )
        .child(
            div()
                .text_size(px(9.5))
                .line_height(px(11.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(label),
        )
}

fn sender_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn csd_btn(glyph: GpuiGlyph, id: &'static str, is_close: bool, theme: ThemeTokens) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(32.0))
        .h(px(28.0))
        .rounded(px(6.0))
        .bg(rgba(0x00000000))
        .cursor_pointer()
        .hover(move |s| {
            if is_close {
                s.bg(rgb(SEMANTIC_DANGER_HOVER))
            } else {
                s.bg(rgb(theme.bg_l3_hover_rgb))
            }
        })
        .child(gpui_vec_icon(glyph, 14.0, theme.badge_text_rgb))
}

fn resize_handle(
    id: &'static str,
    edge: ResizeEdge,
    cursor: CursorStyle,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
}

impl Render for WireLoomGpuiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.strings();
        let theme = ThemeTokens::from_hex(&self.ui_state.accent_color);
        for inp in [
            &self.search_input,
            &self.composer_input,
            &self.sidebar_filter_input,
            &self.upload_path_input,
            &self.display_name_input,
            &self.accent_input,
            &self.modal_input,
        ] {
            inp.update(cx, |i, _| {
                i.set_theme_colors(
                    theme.bg_l3_rgb,
                    theme.border_rgb,
                    theme.focus_border_rgb,
                    theme.bg_l0_rgb,
                );
            });
        }
        let locale = self.ui_state.language.resolve();
        // Sync isolated ForzaStageEntity (it drives its own adaptive VSync without re-rendering chat!)
        let forza_visible = self.workspace == ActiveWorkspace::Forza;
        self.forza_stage.update(cx, |fz, cx| {
            fz.sync_from(
                self.forza.shm_path.as_deref(),
                self.forza.streaming,
                self.forza.udp_listening,
                self.forza.dual_pk_mode,
                self.forza.panel_mode,
                self.forza.use_imperial,
                s,
                &self.forza_udp_ports,
                forza_visible,
                theme,
                cx,
            );
        });
        let vp = window.viewport_size();
        let log_w: f32 = vp.width.into();
        let log_h: f32 = vp.height.into();

        let decorations = window.window_decorations();
        let is_csd = matches!(decorations, Decorations::Client { .. });
        let is_maximized = window.is_maximized();
        let show_csd_controls = cfg!(target_os = "windows") || is_csd;
        let show_resize_handles = !cfg!(target_os = "windows") && is_csd && !is_maximized;

        let chat_visible_now = self.is_chat_visible();
        let is_active = window.is_window_active();
        if is_active && !self.was_window_active && self.chat_at_bottom && chat_visible_now {
            self.notifier.dismiss_channel(&self.active_channel);
        }
        self.was_window_active = is_active;
        let chat_vp_h: f32 = self.chat_scroll_handle.bounds().size.height.into();
        let size_changed = (log_w - self.last_win_size.0).abs() > 1.5
            || (log_h - self.last_win_size.1).abs() > 1.5
            || (chat_visible_now && (chat_vp_h - self.last_chat_vp_h).abs() > 1.5);
        if size_changed {
            self.last_win_size = (log_w, log_h);
            if chat_visible_now {
                self.last_chat_vp_h = chat_vp_h;
                if self.chat_at_bottom {
                    self.chat_scroll_handle.scroll_to_bottom();
                }
            }
        }

        let at_bottom_now = if !chat_visible_now {
            // Never inspect unmounted scroll handle when on Files/Settings!
            self.chat_at_bottom
        } else if let Some(until) = self.programmatic_bottom_until {
            if Instant::now() < until {
                self.chat_scroll_handle.scroll_to_bottom();
                let (ab, _) = self.compute_scroll_metrics();
                if ab {
                    self.programmatic_bottom_until = None;
                }
                self.saved_chat_at_bottom = true;
                true
            } else {
                self.programmatic_bottom_until = None;
                let (ab, _) = self.compute_scroll_metrics();
                self.saved_chat_at_bottom = ab;
                self.saved_chat_offset_y = self.chat_scroll_handle.offset().y.into();
                ab
            }
        } else if self.pending_chat_scroll_restore {
            if self.saved_chat_at_bottom {
                self.chat_scroll_handle.scroll_to_bottom();
            } else {
                self.chat_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(self.saved_chat_offset_y)));
            }
            let max_y: f32 = self.chat_scroll_handle.max_offset().y.into();
            if chat_vp_h > 1.0 && (max_y > 0.5 || self.messages.is_empty()) {
                self.pending_chat_scroll_restore = false;
            } else {
                // Re-apply immediately after layout computes real bounds (zero visible jump!)
                let saved_bot = self.saved_chat_at_bottom;
                let saved_off = self.saved_chat_offset_y;
                window.on_next_frame(move |_win, _cx| {
                    let _ = (saved_bot, saved_off);
                });
                cx.notify();
            }
            self.saved_chat_at_bottom
        } else if size_changed && self.chat_at_bottom {
            true
        } else {
            let (ab, _) = self.compute_scroll_metrics();
            self.saved_chat_at_bottom = ab;
            self.saved_chat_offset_y = self.chat_scroll_handle.offset().y.into();
            ab
        };
        let became_at_bottom = at_bottom_now && !self.chat_at_bottom;
        self.chat_at_bottom = at_bottom_now;
        if at_bottom_now {
            self.unread_below = 0;
            if became_at_bottom && is_active && chat_visible_now {
                self.notifier.dismiss_channel(&self.active_channel);
            }
        }
        if let Some((_, ts)) = &self.highlighted_event_id
            && ts.elapsed() > Duration::from_secs(3)
        {
            self.highlighted_event_id = None;
        }
        // Fix sticky_date offset: subtract has_older_messages top-button item!
        let sticky_date = if !at_bottom_now && !self.messages.is_empty() {
            let raw_top = self.chat_scroll_handle.top_item();
            let offset = usize::from(self.has_older_messages);
            let msg_ix = raw_top
                .saturating_sub(offset)
                .min(self.messages.len().saturating_sub(1));
            format_date_pill(self.messages[msg_ix].hlc_physical_ms, locale)
        } else {
            String::new()
        };

        let cur_ch = self.active_channel_display_name();
        let cur_br = self.share_bitrate_mbps;
        let cur_fps = self.share_fps;
        let is_forza = self.workspace == ActiveWorkspace::Forza;
        let is_games = self.workspace == ActiveWorkspace::Games;
        let is_full_pane = matches!(
            self.workspace,
            ActiveWorkspace::Settings | ActiveWorkspace::Files
        );
        let chat_visible = matches!(
            self.workspace,
            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
        );

        let conn_status_text: SharedString = if let Some(ver) = &self.connected_version {
            format!("{} (v{ver})", s.connected).into()
        } else if let Some(reason) = &self.offline_reason {
            format!("{}: {reason}", s.offline).into()
        } else {
            s.connecting_daemon.into()
        };
        let node_text: SharedString = if self.node_summary.is_empty() {
            s.not_connected.into()
        } else {
            self.node_summary.clone()
        };
        let telemetry_text: SharedString = self
            .telemetry_summary
            .clone()
            .unwrap_or_else(|| s.telemetry_idle.into());

        // Root with global shortcuts + zero-disk-write splitter drag handling!
        let mut root = div()
            .key_context("WlApp")
            .on_action(cx.listener(|v, _: &DismissOverlay, _, cx| {
                if v.lightbox.is_some() {
                    v.lightbox = None;
                } else {
                    v.open_menu = None;
                    v.context_menu = None;
                    v.channel_manage_expanded = false;
                    v.confirm_dialog = None;
                    v.prompt_dialog = None;
                    if v.composer_expanded && !v.composer_input.read(cx).is_composing() {
                        v.composer_expanded = false;
                    }
                }
                cx.notify();
            }))
            .on_action(cx.listener(|v, _: &LightboxPrev, _, cx| {
                if let Some(lb) = &mut v.lightbox
                    && !lb.items.is_empty()
                {
                    lb.index = (lb.index + lb.items.len() - 1) % lb.items.len();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|v, _: &LightboxNext, _, cx| {
                if let Some(lb) = &mut v.lightbox
                    && !lb.items.is_empty()
                {
                    lb.index = (lb.index + 1) % lb.items.len();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|v, _: &NavChat, _, cx| v.set_workspace(ActiveWorkspace::Chat, cx)))
            .on_action(cx.listener(|v, _: &NavForza, _, cx| v.set_workspace(ActiveWorkspace::Forza, cx)))
            .on_action(cx.listener(|v, _: &NavGames, _, cx| v.set_workspace(ActiveWorkspace::Games, cx)))
            .on_action(cx.listener(|v, _: &NavFiles, _, cx| v.set_workspace(ActiveWorkspace::Files, cx)))
            .on_action(cx.listener(|v, _: &NavSettings, _, cx| v.set_workspace(ActiveWorkspace::Settings, cx)))
            .on_action(cx.listener(|v, _: &ToggleLeftPane, _, cx| {
                if v.workspace != ActiveWorkspace::Forza {
                    v.ui_state.left_pane_collapsed = !v.ui_state.left_pane_collapsed;
                    v.persist_ui_state();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|v, _: &ToggleRightPane, _, cx| {
                if v.workspace != ActiveWorkspace::Forza {
                    v.ui_state.right_pane_collapsed = !v.ui_state.right_pane_collapsed;
                    v.persist_ui_state();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|v, _: &RefreshSnapshot, _, cx| {
                let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: v.active_channel.clone(),
                    search_query: v.search_input.read(cx).text().to_string(),
                    refresh_adapters: false,
                });
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                let Some(sp) = v.active_splitter else {
                    return;
                };
                let cur_x: f32 = ev.position.x.into();
                let cur_y: f32 = ev.position.y.into();
                // Memory-only update during drag (ZERO disk writes while dragging!)
                match sp.kind {
                    SplitterKind::DailyLeft => {
                        let dx = cur_x - sp.start_coord;
                        v.ui_state.left_pane_width =
                            (sp.initial_val + dx).clamp(MIN_LEFT_PANE_WIDTH, MAX_LEFT_PANE_WIDTH);
                    }
                    SplitterKind::DailyRight => {
                        let dx = cur_x - sp.start_coord;
                        v.ui_state.right_pane_width =
                            (sp.initial_val - dx).clamp(MIN_RIGHT_PANE_WIDTH, MAX_RIGHT_PANE_WIDTH);
                    }
                    SplitterKind::LeftChannels => {
                        let dy = cur_y - sp.start_coord;
                        v.ui_state.left_channels_height = (sp.initial_val + dy)
                            .clamp(MIN_LEFT_CHANNELS_HEIGHT, MAX_LEFT_CHANNELS_HEIGHT);
                    }
                    SplitterKind::ForzaSplit => {
                        let dx = cur_x - sp.start_coord;
                        let delta_ratio = dx / sp.container_extent.max(600.0);
                        let next = if v.ui_state.forza_chat_mirrored {
                            sp.initial_val - delta_ratio
                        } else {
                            sp.initial_val + delta_ratio
                        };
                        v.ui_state.forza_split_ratio =
                            next.clamp(MIN_FORZA_SPLIT_RATIO, MAX_FORZA_SPLIT_RATIO);
                    }
                }
                v.sync_shared_state();
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _: &MouseUpEvent, _, cx| {
                    if v.active_splitter.take().is_some() {
                        v.persist_ui_state();
                        cx.notify();
                    }
                    if v.voice_ptt_pressed {
                        v.voice_ptt_pressed = false;
                        v.send_voice(
                            "set_ptt_pressed",
                            false,
                            v.voice_master_vol,
                            v.voice_vad_db,
                            String::new(),
                            Vec::new(),
                        );
                        cx.notify();
                    }
                }),
            )
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.bg_l0_rgb))
            .text_color(rgb(theme.text_primary_rgb))
            .overflow_hidden();

        if show_resize_handles {
            root = root.border_1().border_color(rgba(0xffffff18));
        }

        // =========================================================================
        // FULL CHAT COMPONENT (`center_chat`, lazily built ONLY when Chat/Forza is visible!)
        // =========================================================================
        let center_chat: Option<gpui::Div> = if chat_visible {
        let chat_scroll_list = div()
            .id("chat-scroll")
            .track_scroll(&self.chat_scroll_handle)
            .on_scroll(cx.listener(|v, _, _, cx| {
                v.sync_chat_scroll_position();
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .gap(px(8.0))
            .pl(px(10.0))
            .pr(px(14.0))
            .when(self.has_older_messages, |el| {
                el.child(
                    div().flex().justify_center().child(
                        btn(format!("↑ {}", s.load_older_messages), "btn-load-older").on_click(
                            cx.listener(|v, _, _, cx| {
                                if !v.loading_older
                                    && let Some(oldest) = v.messages.first()
                                {
                                    v.loading_older = true;
                                    let _ = v.cmd_tx.send(DaemonCmd::LoadOlderMessages {
                                        channel_id: v.active_channel.clone(),
                                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                                        before_hlc_logical: oldest.hlc_logical,
                                        before_event_id: oldest.event_id.clone(),
                                    });
                                    cx.notify();
                                }
                            }),
                        ),
                    ),
                )
            })
            .children(self.messages.iter().enumerate().map(|(idx, m)| {
                let expanded = self.expanded_timestamps.contains(&m.event_id);
                let ts_str = if expanded {
                    format_full_time(m.hlc_physical_ms)
                } else {
                    format_short_time(m.hlc_physical_ms)
                };
                let tag_str = if m.is_deleted {
                    s.tag_deleted
                } else if m.is_edited {
                    s.tag_edited
                } else {
                    ""
                };
                let eid_ts = m.event_id.clone();
                let eid_ctx = m.event_id.clone();
                let initial = sender_initial(&m.sender);
                let av_seed = if m.sender_node_id.is_empty() {
                    m.sender.clone()
                } else {
                    encode_hex(&m.sender_node_id)
                };
                let av_bg = avatar_bg_rgb(&av_seed);
                let av_fg = avatar_fg_rgb(&av_seed);
                let custom_av_path = self.avatar_paths.get(&m.sender_node_id).cloned();

                let avatar_el = if let Some(avp) = custom_av_path {
                    div()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(12.0))
                        .overflow_hidden()
                        .flex_shrink_0()
                        .child(img(PathBuf::from(avp)).size_full().object_fit(ObjectFit::Cover))
                } else {
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(12.0))
                        .flex_shrink_0()
                        .bg(rgb(av_bg))
                        .text_size(px(11.0))
                        .text_color(rgb(av_fg))
                        .child(initial)
                };

                let mut hdr = div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(avatar_el)
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(if m.is_self {
                                        rgb(theme.accent_text_rgb)
                                    } else {
                                        rgb(theme.text_primary_rgb)
                                    })
                                    .child(m.sender.clone()),
                            )
                            .child(
                                div()
                                    .id(("msg-ts", idx))
                                    .cursor_pointer()
                                    .text_size(px(10.5))
                                    .text_color(rgb(theme.text_secondary_rgb))
                                    .hover(move |st| st.text_color(rgb(theme.text_primary_rgb)))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        if !v.expanded_timestamps.remove(&eid_ts) {
                                            v.expanded_timestamps.insert(eid_ts.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(ts_str),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme.text_muted_rgb))
                                    .child(tag_str),
                            ),
                    );
                if !m.is_deleted {
                    let mut right_btns = div().flex().flex_row().items_center().gap(px(2.0));
                    let r_eid = m.event_id.clone();
                    let r_sender = m.sender.clone();
                    let r_prev: String = if !m.body.trim().is_empty() {
                        m.body.replace('\n', " ").chars().take(60).collect()
                    } else if let Some(first) = m.attachments.first() {
                        format!("[Attachment] {}", first.filename)
                    } else {
                        String::new()
                    };
                    right_btns = right_btns.child(
                        btn_ghost(s.reply, ("msg-rp", idx), false).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.editing_target = None;
                                v.reply_target =
                                    Some((r_eid.clone(), r_sender.clone(), r_prev.clone()));
                                cx.notify();
                            },
                        )),
                    );
                    if m.is_self {
                        let eid = m.event_id.clone();
                        let short = m.short_id.clone();
                        let body_str = m.body.clone();
                        right_btns = right_btns.child(
                            btn_ghost(s.edit, ("msg-ed", idx), false).on_click(cx.listener(
                                move |v, _, win, cx| {
                                    v.reply_target = None;
                                    v.editing_target = Some((eid.clone(), short.clone()));
                                    v.composer_input.update(cx, |i, cx| {
                                        i.set_text(body_str.clone(), win, cx);
                                    });
                                    cx.notify();
                                },
                            )),
                        );
                    }
                    hdr = hdr.child(right_btns);
                }

                let mut body_col = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(5.0))
                    .pl(px(28.0));
                if !m.is_deleted && !m.reply_to_preview.is_empty() {
                    let target_eid = m.reply_to_event_id.clone();
                    let can_jump = !target_eid.is_empty();
                    body_col = body_col.child(
                        div()
                            .id(("msg-reply-q", idx))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .bg(rgb(0x132035))
                            .border_l_2()
                            .border_color(rgb(0x38bdf8))
                            .text_size(px(11.0))
                            .text_color(rgb(0x93c5fd))
                            .when(can_jump, |el| {
                                el.cursor_pointer()
                                    .hover(|st| st.bg(rgb(0x1b3050)))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.jump_to_message(&target_eid, cx);
                                    }))
                            })
                            .child(format!("↩ {}: {}", m.reply_to_sender, m.reply_to_preview)),
                    );
                }
                if !m.is_deleted && !m.attachments.is_empty() {
                    let img_atts: Vec<&MessageAttachmentView> = m
                        .attachments
                        .iter()
                        .filter(|a| {
                            a.is_image
                                && a.ready
                                && !a.image_too_large
                                && !a.thumb_path.is_empty()
                                && Path::new(&a.thumb_path).is_file()
                        })
                        .collect();
                    let file_atts: Vec<&MessageAttachmentView> = m
                        .attachments
                        .iter()
                        .filter(|a| {
                            !(a.is_image
                                && a.ready
                                && !a.image_too_large
                                && !a.thumb_path.is_empty()
                                && Path::new(&a.thumb_path).is_file())
                        })
                        .collect();

                    if !img_atts.is_empty() {
                        let lb_items: Vec<LightboxItem> = img_atts
                            .iter()
                            .map(|a| LightboxItem {
                                local_path: if a.local_path.is_empty() {
                                    a.thumb_path.clone()
                                } else {
                                    a.local_path.clone()
                                },
                                preview_path: if !a.preview_path.is_empty()
                                    && Path::new(&a.preview_path).is_file()
                                {
                                    a.preview_path.clone()
                                } else {
                                    a.thumb_path.clone()
                                },
                                filename: a.filename.clone(),
                                bytes: a.bytes,
                            })
                            .collect();

                        if img_atts.len() == 1 {
                            let a = img_atts[0];
                            let items_c = lb_items.clone();
                            body_col = body_col.child(
                                div()
                                    .id(("msg-img", idx))
                                    .cursor_pointer()
                                    .rounded(px(ALBUM_RADIUS_PX))
                                    .overflow_hidden()
                                    .max_w(px(ALBUM_MAX_WIDTH_PX))
                                    .max_h(px(300.0))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.lightbox = Some(LightboxState {
                                            items: items_c.clone(),
                                            index: 0,
                                        });
                                        cx.notify();
                                    }))
                                    .child(
                                        img(PathBuf::from(&a.thumb_path))
                                            .max_w(px(ALBUM_MAX_WIDTH_PX))
                                            .max_h(px(300.0))
                                            .object_fit(ObjectFit::Contain),
                                    ),
                            );
                        } else {
                            let (rows_spec, overflow) = compute_album_rows(img_atts.len());
                            let mut album = div()
                                .flex()
                                .flex_col()
                                .w(px(ALBUM_MAX_WIDTH_PX))
                                .max_w_full()
                                .rounded(px(ALBUM_RADIUS_PX))
                                .overflow_hidden()
                                .gap(px(ALBUM_GAP_PX));
                            for rspec in rows_spec {
                                let mut row_el = div()
                                    .flex()
                                    .flex_row()
                                    .w_full()
                                    .h(px(rspec.row_height_px))
                                    .gap(px(ALBUM_GAP_PX));
                                for col_i in 0..rspec.cols {
                                    let tile_idx = rspec.start_idx + col_i;
                                    let Some(a) = img_atts.get(tile_idx) else {
                                        continue;
                                    };
                                    let items_c = lb_items.clone();
                                    let mut tile = div()
                                        .id(SharedString::from(format!("alb-{idx}-{tile_idx}")))
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .overflow_hidden()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            v.lightbox = Some(LightboxState {
                                                items: items_c.clone(),
                                                index: tile_idx,
                                            });
                                            cx.notify();
                                        }))
                                        .child(
                                            img(PathBuf::from(&a.thumb_path))
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        );
                                    if overflow > 0 && tile_idx == ALBUM_MAX_VISIBLE_TILES - 1 {
                                        tile = tile.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(rgba(0x00000090))
                                                .text_size(px(22.0))
                                                .text_color(rgb(0xffffff))
                                                .child(format!("+{overflow}")),
                                        );
                                    }
                                    row_el = row_el.child(tile);
                                }
                                album = album.child(row_el);
                            }
                            body_col = body_col.child(album);
                        }
                    }

                    for (fi, a) in file_atts.iter().enumerate() {
                        let tx_f = self.cmd_tx.clone();
                        let fid = a.file_id.clone();
                        let fname = if a.filename.is_empty() {
                            "attachment".to_string()
                        } else {
                            a.filename.clone()
                        };
                        let mime_tag = if a.mime.is_empty() {
                            "file".to_string()
                        } else {
                            a.mime.clone()
                        };
                        let size_str = format_bytes(a.bytes);
                        let is_img_file = is_likely_image_path(&fname)
                            || a.mime.to_ascii_lowercase().starts_with("image/");
                        // Aspect-ratio skeleton placeholder while Core bounded worker generates <=1024px thumbnail!
                        if is_img_file && !a.image_too_large && a.ready && a.thumb_path.is_empty() {
                            let (sk_w, sk_h) = if a.image_width > 0 && a.image_height > 0 {
                                let w = (a.image_width as f32).min(ALBUM_MAX_WIDTH_PX);
                                let h = (w * (a.image_height as f32 / a.image_width as f32))
                                    .clamp(96.0, 260.0);
                                (w.max(140.0), h)
                            } else {
                                (240.0, 140.0)
                            };
                            body_col = body_col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(sk_w))
                                    .h(px(sk_h))
                                    .rounded(px(ALBUM_RADIUS_PX))
                                    .bg(rgb(theme.bg_l2_rgb))
                                    .border_1()
                                    .border_color(rgba(0xffffff12))
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme.text_muted_rgb))
                                    .child(format!("⏳ {fname}")),
                            );
                            continue;
                        }
                        let status_suffix = if a.image_too_large {
                            format!(
                                " · {}×{} · {}",
                                a.image_width, a.image_height, s.image_too_large_note
                            )
                        } else if is_img_file && !a.ready {
                            format!(" · {}", s.attachment_downloading)
                        } else {
                            String::new()
                        };
                        let open_ext_path = a.local_path.clone();
                        let show_open_ext = a.image_too_large && !open_ext_path.is_empty();
                        body_col = body_col.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .max_w(px(420.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(rgb(theme.bg_l2_rgb))
                                .border_1()
                                .border_color(rgba(0xffffff14))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(rgb(theme.text_primary_rgb))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(format!("📎 {fname}")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgb(theme.text_secondary_rgb))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(format!("{size_str} · {mime_tag}{status_suffix}")),
                                        ),
                                )
                                .when(show_open_ext, |el| {
                                    let op = open_ext_path.clone();
                                    el.child(
                                        btn(
                                            s.open_file,
                                            SharedString::from(format!("msg-file-open-{idx}-{fi}")),
                                        )
                                        .on_click(move |_, _, _| {
                                            open_file_native(&op);
                                        }),
                                    )
                                })
                                .when(!fid.is_empty(), |el| {
                                    el.child(
                                        btn(
                                            s.save_file,
                                            SharedString::from(format!("msg-file-save-{idx}-{fi}")),
                                        )
                                        .on_click(move |_, _, _| {
                                            let _ = tx_f.send(DaemonCmd::FetchFile {
                                                file_id: fid.clone(),
                                                filename: fname.clone(),
                                            });
                                        }),
                                    )
                                }),
                        );
                    }
                }
                if m.is_deleted {
                    body_col = body_col.child(
                        div()
                            .text_size(px(13.0))
                            .text_color(rgb(0x64748b))
                            .child(s.msg_deleted),
                    );
                } else {
                    for (bidx, blk) in m.blocks.iter().enumerate() {
                        match blk {
                            GpuiMdBlock::Code {
                                lang,
                                raw_code,
                                entity,
                            } => {
                                let code_c = raw_code.clone();
                                let copied_txt = s.code_copied;
                                body_col = body_col.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .p(px(6.0))
                                        .rounded(px(7.0))
                                        .bg(rgb(MD_CODE_BG))
                                        .border_1()
                                        .border_color(rgb(MD_CODE_BORDER))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .justify_between()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x8B949E))
                                                        .child(if lang.is_empty() {
                                                            "code".to_string()
                                                        } else {
                                                            lang.clone()
                                                        }),
                                                )
                                                .child(
                                                    btn(
                                                        s.menu_copy_code,
                                                        SharedString::from(format!(
                                                            "cp-code-{idx}-{bidx}"
                                                        )),
                                                    )
                                                    .on_click(cx.listener(move |v, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                code_c.clone(),
                                                            ),
                                                        );
                                                        v.action_banner = copied_txt.into();
                                                        cx.notify();
                                                    })),
                                                ),
                                        )
                                        .child(entity.clone()),
                                );
                            }
                            GpuiMdBlock::Text {
                                entity,
                                is_quote,
                                bullet,
                            } => {
                                if *is_quote {
                                    body_col = body_col.child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .px(px(10.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(MD_QUOTE_BG))
                                            .border_l_2()
                                            .border_color(rgb(MD_QUOTE_BAR))
                                            .child(div().flex_1().min_w_0().child(entity.clone())),
                                    );
                                } else if let Some(b) = bullet {
                                    body_col = body_col.child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(rgb(0xA1A6B3))
                                                    .child(b.clone()),
                                            )
                                            .child(div().flex_1().min_w_0().child(entity.clone())),
                                    );
                                } else {
                                    body_col = body_col
                                        .child(div().w_full().min_w_0().child(entity.clone()));
                                }
                            }
                        }
                    }
                    if !m.links.is_empty() {
                        let mut links_row =
                            div().flex().flex_row().flex_wrap().gap(px(6.0)).pt(px(2.0));
                        for (lidx, (lbl, url)) in m.links.iter().enumerate() {
                            let url_open = url.clone();
                            links_row = links_row.child(
                                div()
                                    .id(("msg-link", idx * 100 + lidx))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(0x141A24))
                                    .border_1()
                                    .border_color(rgb(MD_CODE_BORDER))
                                    .text_size(px(11.0))
                                    .text_color(rgb(MD_LINK_FG))
                                    .cursor_pointer()
                                    .hover(|st| st.bg(rgb(0x1D283A)))
                                    .on_click(move |_, _, _| open_url_native(&url_open))
                                    .child(format!("↗ {lbl}")),
                            );
                        }
                        body_col = body_col.child(links_row);
                    }
                }

                let is_highlighted = self
                    .highlighted_event_id
                    .as_ref()
                    .is_some_and(|(eid, _)| *eid == m.event_id);
                div()
                    .id(("msg-row", idx))
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(9.0))
                    .bg(if is_highlighted {
                        rgb(theme.accent_soft_bg_rgb)
                    } else if m.is_self {
                        rgb(theme.bg_l3_hover_rgb)
                    } else {
                        rgb(theme.bg_l3_rgb)
                    })
                    .border_1()
                    .border_color(if is_highlighted {
                        rgb(theme.accent_border_rgb)
                    } else {
                        rgba(0xffffff12)
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            v.open_menu = None;
                            v.context_menu = Some(FloatingContextMenu {
                                pos: ev.position,
                                kind: ContextMenuKind::Message {
                                    event_id: eid_ctx.clone(),
                                },
                            });
                            cx.notify();
                        }),
                    )
                    .child(hdr)
                    .child(body_col)
            }));

        let weak_chat_change = cx.entity().downgrade();
        let weak_chat_end = cx.entity().downgrade();
        let chat_scrollbar = Scrollbar::vertical(
            "chat-scrollbar",
            &self.chat_scrollbar_state,
            &self.chat_scroll_handle,
            theme,
        )
        .on_scroll_change(move |_, _, _, cx| {
            let _ = weak_chat_change.update(cx, |v, cx| {
                v.sync_chat_scroll_position();
                cx.notify();
            });
        })
        .on_drag_end(move |_, cx| {
            let _ = weak_chat_end.update(cx, |v, _| {
                v.save_scroll_state();
            });
        });

        let mut chat_viewport = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(chat_scroll_list)
            .child(chat_scrollbar);

        if !sticky_date.is_empty() {
            chat_viewport = chat_viewport.child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .occlude()
                            .px(px(12.0))
                            .py(px(4.0))
                            .rounded(px(14.0))
                            .bg(rgb(theme.bg_l3_rgb))
                            .border_1()
                            .border_color(rgba(0xffffff24))
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_primary_rgb))
                            .child(sticky_date),
                    ),
            );
        }

        if !at_bottom_now {
            let unread = self.unread_below;
            let fab_label = if unread > 0 {
                format!("↓ {unread}")
            } else {
                "↓".to_string()
            };
            chat_viewport = chat_viewport.child(
                div()
                    .id("chat-jump-fab")
                    .occlude()
                    .absolute()
                    .right(px(16.0))
                    .bottom(px(14.0))
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(18.0))
                    .bg(if unread > 0 {
                        rgb(theme.accent_rgb)
                    } else {
                        rgb(theme.badge_bg_rgb)
                    })
                    .border_1()
                    .border_color(if unread > 0 {
                        rgb(theme.accent_border_rgb)
                    } else {
                        rgba(0xffffff24)
                    })
                    .text_size(px(12.5))
                    .text_color(rgb(0xffffff))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|v, _, window, cx| {
                        cx.stop_propagation();
                        v.chat_at_bottom = true;
                        v.saved_chat_at_bottom = true;
                        v.unread_below = 0;
                        v.programmatic_bottom_until =
                            Some(Instant::now() + Duration::from_millis(280));
                        if window.is_window_active() && v.is_chat_visible() {
                            v.notifier.dismiss_channel(&v.active_channel);
                        }
                        v.chat_scroll_handle.scroll_to_bottom();
                        cx.notify();
                    }))
                    .child(fab_label),
            );
        }

        let mut center_chat = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb(theme.bg_l2_rgb))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .px(px(10.0))
                    .pt(px(8.0))
                    .pb(px(6.0))
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(14.0))
                            .text_color(rgb(0xf1f5f9))
                            .child(format!("#{cur_ch}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().w(px(165.0)).child(self.search_input.clone()))
                            .child(btn(s.search, "btn-search-go").on_click(cx.listener(
                                |v, _, _, cx| {
                                    let q = v.search_input.read(cx).text().to_string();
                                    let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                        channel_id: v.active_channel.clone(),
                                        search_query: q,
                                        refresh_adapters: false,
                                    });
                                    cx.notify();
                                },
                            ))),
                    ),
            )
            .child(chat_viewport);

        if let Some((_, short_id)) = &self.editing_target {
            center_chat = center_chat.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(0xfbbf24))
                            .child(format!("{} {short_id}", s.editing_prefix)),
                    )
                    .child(btn(s.cancel_edit, "btn-cancel-edit").on_click(cx.listener(
                        |v, _, win, cx| {
                            v.editing_target = None;
                            v.composer_input.update(cx, |i, cx| i.clear(win, cx));
                            cx.notify();
                        },
                    ))),
            );
        }
        if let Some((_, ref r_sender, ref r_prev)) = self.reply_target {
            center_chat = center_chat.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(11.5))
                            .text_color(rgb(0x38bdf8))
                            .child(format!("↩ {} {r_sender}: {r_prev}", s.replying_to)),
                    )
                    .child(btn(s.cancel_reply, "btn-cancel-reply").on_click(cx.listener(
                        |v, _, _, cx| {
                            v.reply_target = None;
                            cx.notify();
                        },
                    ))),
            );
        }
        if !self.pending_attachments.is_empty() {
            let mut strip = div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w_0()
                .gap(px(6.0))
                .overflow_hidden();
            for (pi, p) in self.pending_attachments.iter().enumerate() {
                let fname = Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                let is_img_preview = is_likely_image_path(p)
                    && Path::new(p)
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            matches!(
                                e.to_ascii_lowercase().as_str(),
                                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
                            )
                        });
                if is_img_preview {
                    strip = strip.child(
                        div()
                            .relative()
                            .w(px(52.0))
                            .h(px(52.0))
                            .flex_shrink_0()
                            .rounded(px(7.0))
                            .overflow_hidden()
                            .child(img(PathBuf::from(p)).size_full().object_fit(ObjectFit::Cover))
                            .child(
                                div()
                                    .id(("rm-pend", pi))
                                    .absolute()
                                    .top(px(2.0))
                                    .right(px(2.0))
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded(px(9.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x000000b8))
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .hover(|st| st.bg(rgb(SEMANTIC_DANGER_HOVER)))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        if pi < v.pending_attachments.len() {
                                            v.pending_attachments.remove(pi);
                                            cx.notify();
                                        }
                                    }))
                                    .child("×"),
                            ),
                    );
                } else {
                    strip = strip.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .gap(px(5.0))
                            .h(px(30.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .bg(rgb(theme.bg_l3_rgb))
                            .border_1()
                            .border_color(rgba(0xffffff18))
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_primary_rgb))
                            .child(format!("📎 {fname}"))
                            .child(
                                div()
                                    .id(("rm-pend-f", pi))
                                    .cursor_pointer()
                                    .text_color(rgb(SEMANTIC_DISCONNECTED))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        if pi < v.pending_attachments.len() {
                                            v.pending_attachments.remove(pi);
                                            cx.notify();
                                        }
                                    }))
                                    .child("×"),
                            ),
                    );
                }
            }
            center_chat = center_chat.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(strip)
                    .child(btn(s.cancel, "btn-clear-img").on_click(cx.listener(|v, _, _, cx| {
                        v.pending_attachments.clear();
                        cx.notify();
                    }))),
            );
        }

        let win_h: f32 = window.viewport_size().height.into();
        let chat_pane_h = (win_h - 44.0 - 42.0 - 52.0).max(200.0);
        let composer_auto_max_h = (chat_pane_h * 0.25).min(150.0).max(36.0);
        let composer_expanded_h = (chat_pane_h * 0.50).max(160.0);
        let composer_is_multiline = self.composer_input.read(cx).visual_line_count() > 1;
        let show_expand_btn = composer_is_multiline || self.composer_expanded;
        let composer_expanded = self.composer_expanded;
        self.composer_input.update(cx, |inp, _| {
            inp.set_composer_bounds(
                composer_auto_max_h,
                composer_expanded.then_some(composer_expanded_h),
                show_expand_btn,
            );
        });

        let mut composer_input_wrap = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(self.composer_input.clone());
        if show_expand_btn {
            let icon = if composer_expanded { "⤡" } else { "⤢" };
            composer_input_wrap = composer_input_wrap.child(
                div()
                    .id("btn-composer-expand")
                    .absolute()
                    .top(px(5.0))
                    .right(px(5.0))
                    .w(px(22.0))
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .bg(rgba(0x162235cc))
                    .border_1()
                    .border_color(rgb(0x2d4261))
                    .text_size(px(11.5))
                    .text_color(rgb(0xcbd5e1))
                    .cursor_pointer()
                    .hover(move |st| {
                        st.bg(rgb(theme.accent_soft_bg_rgb))
                            .border_color(rgb(theme.accent_border_rgb))
                            .text_color(rgb(0xffffff))
                    })
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.composer_expanded = !v.composer_expanded;
                        cx.notify();
                    }))
                    .child(icon),
            );
        }

        let has_draft = !self.composer_input.read(cx).text().trim().is_empty()
            || !self.pending_attachments.is_empty();
        center_chat = center_chat.child(
            div()
                .mx(px(10.0))
                .mb(px(8.0))
                .mt(px(4.0))
                .flex()
                .flex_row()
                .items_end()
                .gap(px(6.0))
                .p(px(6.0))
                .rounded(px(10.0))
                .bg(rgb(theme.bg_l3_rgb))
                .border_1()
                .border_color(rgba(0xffffff14))
                .child(
                    div()
                        .id("btn-pick-img")
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x00000000))
                        .border_0()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_secondary_rgb))
                        .cursor_pointer()
                        .hover(move |st| {
                            st.bg(rgb(theme.bg_l3_hover_rgb))
                                .text_color(rgb(theme.text_primary_rgb))
                        })
                        .on_click(cx.listener(|_v, _, _, cx| {
                            cx.spawn(async move |this, cx| {
                                let picked = cx
                                    .background_executor()
                                    .spawn(async move { pick_any_files() })
                                    .await;
                                if !picked.is_empty() {
                                    let _ = this.update(cx, |view, cx| {
                                        view.add_pending_attachments(picked);
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        }))
                        .child(format!("+ {}", s.attach_file)),
                )
                .child(composer_input_wrap)
                .child(
                    div()
                        .id("btn-send-chat")
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .h(px(36.0))
                        .min_w(px(72.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .bg(rgba(0x00000000))
                        .border_0()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if has_draft {
                            rgb(theme.accent_text_rgb)
                        } else {
                            rgb(theme.text_secondary_rgb)
                        })
                        .cursor_pointer()
                        .hover(move |st| {
                            st.bg(rgb(theme.bg_l3_hover_rgb))
                                .text_color(rgb(theme.text_primary_rgb))
                        })
                        .on_click(cx.listener(|v, _, win, cx| {
                            let trimmed = v.composer_input.read(cx).text().trim().to_string();
                            let atts = std::mem::take(&mut v.pending_attachments);
                            if !trimmed.is_empty() || !atts.is_empty() {
                                if let Some((eid, _)) = v.editing_target.take() {
                                    let _ = v.cmd_tx.send(DaemonCmd::EditMessage {
                                        event_id: eid,
                                        new_body: trimmed,
                                    });
                                } else {
                                    let reply_id = v
                                        .reply_target
                                        .take()
                                        .map(|(eid, _, _)| eid)
                                        .unwrap_or_default();
                                    let _ = v.cmd_tx.send(DaemonCmd::SendMessage {
                                        channel_id: v.active_channel.clone(),
                                        body: trimmed,
                                        reply_to_event_id: reply_id,
                                        local_attachment_paths: atts,
                                    });
                                }
                                v.notifier.dismiss_channel(&v.active_channel);
                                v.composer_expanded = false;
                                v.composer_input.update(cx, |i, cx| i.clear(win, cx));
                                cx.notify();
                            }
                        }))
                        .child(if self.editing_target.is_some() {
                            s.save
                        } else {
                            s.send
                        }),
                ),
        );
        Some(center_chat.on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| {
            let list: Vec<String> = paths
                .paths()
                .iter()
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            if !list.is_empty() {
                v.add_pending_attachments(list);
                cx.notify();
            }
        })))
        } else {
            None
        };

        // =========================================================================
        // 1. UNIFIED SINGLE-ROW 40px CUSTOM CSD TITLE & HEADER BAR (Linux + Windows!)
        // =========================================================================
        let conn_status_color = if self.connected_version.is_some() {
            rgb(SEMANTIC_CONNECTED)
        } else if self.offline_reason.is_some() {
            rgb(SEMANTIC_DISCONNECTED)
        } else {
            rgb(SEMANTIC_WARNING)
        };

        #[allow(unused_mut)]
        let mut drag_region = div()
            .id("csd-drag-region")
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .gap(px(10.0))
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        img(self.app_icon.clone())
                            .w(px(18.0))
                            .h(px(18.0))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text_primary_rgb))
                            .whitespace_nowrap()
                            .child("WireLoom — GPUI 0.3"),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(3.5))
                            .bg(conn_status_color),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(conn_status_color)
                            .whitespace_nowrap()
                            .child(conn_status_text),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_secondary_rgb))
                    .child(node_text),
            );

        #[cfg(not(target_os = "windows"))]
        {
            drag_region = drag_region
                .on_mouse_down(MouseButton::Left, |ev, window, _| {
                    if ev.click_count >= 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                })
                .on_mouse_down(MouseButton::Right, |ev, window, _| {
                    window.show_window_menu(ev.position);
                });
        }

        // Top bar right controls: uniform 28px height, 6px radius, 28x28 square icon buttons,
        // vector chevrons/dots/window-controls. Channel dropdown removed (moved to channel right-click menu).
        let mut right_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .gap(px(5.0))
            .child(
                div()
                    .id("trig-cl-menu")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .h(px(28.0))
                    .px(px(9.0))
                    .rounded(px(6.0))
                    .bg(if self.open_menu == Some(OpenMenu::Cluster) {
                        rgb(theme.badge_bg_rgb)
                    } else {
                        rgb(theme.bg_l3_rgb)
                    })
                    .border_1()
                    .border_color(rgba(0xffffff14))
                    .text_size(px(12.0))
                    .text_color(rgb(theme.badge_text_rgb))
                    .cursor_pointer()
                    .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)).text_color(rgb(theme.text_primary_rgb)))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.context_menu = None;
                        v.open_menu = if v.open_menu == Some(OpenMenu::Cluster) {
                            None
                        } else {
                            Some(OpenMenu::Cluster)
                        };
                        cx.notify();
                    }))
                    .child(s.menu_cluster)
                    .child(gpui_vec_icon(GpuiGlyph::ChevronDown, 10.0, theme.badge_text_rgb)),
            )
            .when(!is_forza && !is_games && !is_full_pane, |el| {
                let left_open = !self.ui_state.left_pane_collapsed;
                let right_open = !self.ui_state.right_pane_collapsed;
                el.child(
                    div()
                        .id("btn-tog-left")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(if left_open {
                            rgb(theme.badge_bg_rgb)
                        } else {
                            rgb(theme.bg_l3_rgb)
                        })
                        .border_1()
                        .border_color(if left_open { rgba(0xffffff24) } else { rgba(0xffffff12) })
                        .cursor_pointer()
                        .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.ui_state.left_pane_collapsed = !v.ui_state.left_pane_collapsed;
                            v.persist_ui_state();
                            cx.notify();
                        }))
                        .child(gpui_vec_icon(
                            GpuiGlyph::PaneLeft,
                            15.0,
                            if left_open { theme.text_primary_rgb } else { theme.text_secondary_rgb },
                        )),
                )
                .child(
                    div()
                        .id("btn-tog-right")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(if right_open {
                            rgb(theme.badge_bg_rgb)
                        } else {
                            rgb(theme.bg_l3_rgb)
                        })
                        .border_1()
                        .border_color(if right_open { rgba(0xffffff24) } else { rgba(0xffffff12) })
                        .cursor_pointer()
                        .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.ui_state.right_pane_collapsed = !v.ui_state.right_pane_collapsed;
                            v.persist_ui_state();
                            cx.notify();
                        }))
                        .child(gpui_vec_icon(
                            GpuiGlyph::PaneRight,
                            15.0,
                            if right_open { theme.text_primary_rgb } else { theme.text_secondary_rgb },
                        )),
                )
            })
            .child(
                div()
                    .id("trig-more-menu")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .bg(if self.open_menu == Some(OpenMenu::More) {
                        rgb(theme.badge_bg_rgb)
                    } else {
                        rgb(theme.bg_l3_rgb)
                    })
                    .border_1()
                    .border_color(rgba(0xffffff12))
                    .cursor_pointer()
                    .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.context_menu = None;
                        v.open_menu = if v.open_menu == Some(OpenMenu::More) {
                            None
                        } else {
                            Some(OpenMenu::More)
                        };
                        cx.notify();
                    }))
                    .child(gpui_vec_icon(GpuiGlyph::MoreDots, 15.0, theme.badge_text_rgb)),
            );

        if show_csd_controls {
            let max_glyph = if is_maximized {
                GpuiGlyph::Restore
            } else {
                GpuiGlyph::Maximize
            };
            right_bar = right_bar
                .child(div().w(px(1.0)).h(px(18.0)).mx(px(3.0)).bg(rgba(0xffffff16)))
                .child(
                    csd_btn(GpuiGlyph::Minimize, "csd-min", false, theme)
                        .on_click(|_, window, _| window.minimize_window()),
                )
                .child(
                    csd_btn(max_glyph, "csd-max", false, theme)
                        .on_click(|_, window, _| window.zoom_window()),
                )
                .child(
                    csd_btn(GpuiGlyph::Close, "csd-close", true, theme).on_click(cx.listener(
                        |v, _, window, _| {
                            v.save_scroll_state();
                            v.persist_ui_state();
                            window.remove_window();
                        },
                    )),
                );
        }

        let top_bar = div()
            .flex()
            .flex_row()
            .justify_between()
            .items_center()
            .h(px(40.0))
            .pl(px(10.0))
            .pr(px(6.0))
            .gap(px(8.0))
            .bg(rgb(theme.bg_l0_rgb))
            .border_b_1()
            .border_color(rgba(0xffffff12))
            .child(drag_region)
            .child(right_bar);

        // =========================================================================
        // 2. FIXED 54px LEFT NAV RAIL (Icon + Label, Obsidian L0 surface)
        // =========================================================================
        let nav_rail = div()
            .flex()
            .flex_col()
            .items_center()
            .w(px(54.0))
            .flex_shrink_0()
            .h_full()
            .py(px(10.0))
            .px(px(5.0))
            .gap(px(8.0))
            .bg(rgb(theme.bg_l0_rgb))
            .border_r_1()
            .border_color(rgba(0xffffff12))
            .child(
                nav_rail_btn(
                    "💬",
                    s.nav_chat,
                    16.0,
                    "nav-chat",
                    self.workspace == ActiveWorkspace::Chat,
                    theme,
                )
                .on_click(cx.listener(|v, _, _, cx| v.set_workspace(ActiveWorkspace::Chat, cx))),
            )
            .child(
                nav_rail_btn(
                    "🏎",
                    s.nav_forza,
                    18.5,
                    "nav-forza",
                    self.workspace == ActiveWorkspace::Forza,
                    theme,
                )
                .on_click(cx.listener(|v, _, _, cx| v.set_workspace(ActiveWorkspace::Forza, cx))),
            )
            .child(
                div()
                    .relative()
                    .child(
                        nav_rail_btn(
                            "♟",
                            s.nav_games,
                            16.5,
                            "nav-games",
                            self.workspace == ActiveWorkspace::Games,
                            theme,
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.set_workspace(ActiveWorkspace::Games, cx))),
                    )
                    .when(self.game_state.your_turn_alert, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(5.0))
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded(px(3.5))
                                .bg(rgb(SEMANTIC_WARNING)),
                        )
                    }),
            )
            .child(
                nav_rail_btn(
                    "📁",
                    s.nav_files,
                    16.0,
                    "nav-files",
                    self.workspace == ActiveWorkspace::Files,
                    theme,
                )
                .on_click(cx.listener(|v, _, _, cx| v.set_workspace(ActiveWorkspace::Files, cx))),
            )
            .child(div().flex_1())
            .child(div().w(px(32.0)).h(px(1.0)).bg(rgb(0x283140)))
            .child(
                nav_rail_btn(
                    "⚙",
                    s.nav_settings,
                    16.0,
                    "nav-settings",
                    self.workspace == ActiveWorkspace::Settings,
                    theme,
                )
                .on_click(
                    cx.listener(|v, _, _, cx| v.set_workspace(ActiveWorkspace::Settings, cx)),
                ),
            );

        // =========================================================================
        // 3. WORKSPACE BODY: Daily 3-Pane Resizable OR Forza 2-Pane OR Full-Width Settings/Files!
        // =========================================================================
        let workspace_body = if is_games {
            let mut center_chat = center_chat;
            let st = self.game_state.clone();
            let is_gomoku = st.active_game == "gomoku";
            let narrow = log_w < 1120.0;
            let show_right_chat = !narrow && self.game_chat_open;
            let accent_fg = theme.accent_fg_rgb;

            let gpill = |label: String, id: &'static str, active: bool| {
                div()
                    .id(id)
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(if active { rgb(theme.accent_rgb) } else { rgb(theme.bg_l3_rgb) })
                    .text_size(px(11.0))
                    .text_color(if active { rgb(accent_fg) } else { rgb(theme.badge_text_rgb) })
                    .cursor_pointer()
                    .hover(move |s| {
                        if active { s } else { s.bg(rgb(theme.bg_l3_hover_rgb)) }
                    })
                    .child(label)
            };

            let side_lbl = if is_gomoku {
                if st.human_side >= 0 { s.game_side_black } else { s.game_side_white }
            } else if st.human_side >= 0 {
                s.game_side_red
            } else {
                s.game_side_black
            };
            let turn_txt = if st.is_over {
                format!("⚑ {}", st.reason)
            } else if st.thinking {
                format!("⏳ {}", s.game_thinking)
            } else if st.self_exposed {
                format!("⚠ {}", s.game_self_exposed_alert)
            } else if st.in_check {
                format!("⚡ {}", s.game_check_alert)
            } else if is_gomoku {
                if st.side_to_move > 0 { "● 黑方落子".into() } else { "○ 白方落子".into() }
            } else if st.side_to_move > 0 {
                "红方走棋".into()
            } else {
                "黑方走棋".into()
            };

            let mut top_ctrl = div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(5.0))
                .px(px(10.0))
                .py(px(6.0))
                .bg(rgb(theme.bg_l1_rgb))
                .child(gpill(s.game_xiangqi.into(), "gm-sel-xq", !is_gomoku).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "select_game".into(),
                            game_id: "xiangqi".into(),
                            ..Default::default()
                        });
                        cx.notify();
                    }),
                ))
                .child(gpill(s.game_gomoku.into(), "gm-sel-gm", is_gomoku).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "select_game".into(),
                            game_id: "gomoku".into(),
                            ..Default::default()
                        });
                        cx.notify();
                    }),
                ))
                .child(gpill(s.game_mode_ai.into(), "gm-m-ai", st.play_mode == 0).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "set_mode".into(),
                            int_arg: 0,
                            ..Default::default()
                        });
                        cx.notify();
                    }),
                ))
                .child(gpill(s.game_mode_local.into(), "gm-m-2p", st.play_mode == 1).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "set_mode".into(),
                            int_arg: 1,
                            ..Default::default()
                        });
                        cx.notify();
                    }),
                ))
                .child(gpill(s.game_mode_online.into(), "gm-m-ol", st.play_mode == 2).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "set_mode".into(),
                            int_arg: 2,
                            ..Default::default()
                        });
                        cx.notify();
                    }),
                ));

            if is_gomoku {
                top_ctrl = top_ctrl
                    .child(gpill(s.gm_variant_freestyle.into(), "gm-v-0", st.variant == 0).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "set_variant".into(),
                                int_arg: 0,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ))
                    .child(gpill(s.gm_variant_renju.into(), "gm-v-1", st.variant == 1).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "set_variant".into(),
                                int_arg: 1,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ));
            } else {
                top_ctrl = top_ctrl
                    .child(gpill(s.xq_variant_normal.into(), "xq-v-0", st.variant == 0).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "set_variant".into(),
                                int_arg: 0,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ))
                    .child(gpill(s.xq_variant_semiblind.into(), "xq-v-1", st.variant == 1).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "set_variant".into(),
                                int_arg: 1,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ))
                    .child(gpill(s.xq_variant_fullblind.into(), "xq-v-2", st.variant == 2).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "set_variant".into(),
                                int_arg: 2,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ));
            }

            let cur_side = st.human_side;
            let cur_lv = st.ai_level;
            let cur_auto = st.auto_assist;
            top_ctrl = top_ctrl
                .child(gpill(side_lbl.into(), "gm-side", false).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "set_human_side".into(),
                            int_arg: if cur_side >= 0 { -1 } else { 1 },
                            ..Default::default()
                        });
                        cx.notify();
                    },
                )))
                .child(gpill("-".into(), "gm-lv-m", false).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "set_ai_level".into(),
                            int_arg: (cur_lv - 1).max(1),
                            ..Default::default()
                        });
                        cx.notify();
                    },
                )))
                .child(div().text_size(px(11.0)).text_color(rgb(theme.text_primary_rgb)).child(format!("Lv.{cur_lv}")))
                .child(gpill("+".into(), "gm-lv-p", false).on_click(cx.listener(
                    move |v, _, _, cx| {
                        v.send_game_action(ipc::GameActionRequest {
                            action: "set_ai_level".into(),
                            int_arg: (cur_lv + 1).min(10),
                            ..Default::default()
                        });
                        cx.notify();
                    },
                )))
                .child(
                    gpill(s.game_auto_assist.into(), "gm-auto", cur_auto && st.assist_allowed)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "set_auto_assist".into(),
                                bool_arg: !cur_auto,
                                ..Default::default()
                            });
                            cx.notify();
                        })),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(999.0))
                        .bg(rgb(theme.bg_l3_rgb))
                        .text_size(px(11.0))
                        .text_color(if st.is_over || st.in_check || st.self_exposed {
                            rgb(SEMANTIC_WARNING)
                        } else {
                            rgb(theme.accent_text_rgb)
                        })
                        .child(turn_txt),
                )
                .child(gpill(s.game_toggle_panel.into(), "gm-tog-panel", self.game_panel_open).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.game_panel_open = !v.game_panel_open;
                        cx.notify();
                    }),
                ))
                .child(gpill(s.game_toggle_chat.into(), "gm-tog-chat", self.game_chat_open).on_click(
                    cx.listener(|v, _, _, cx| {
                        v.game_chat_open = !v.game_chat_open;
                        cx.notify();
                    }),
                ));

            let mut left_stage = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(rgb(theme.bg_l2_rgb))
                .child(top_ctrl);

            if st.play_mode == 2 || !st.channel_rooms.is_empty() {
                let tgt_lbl = self
                    .game_target_peer
                    .as_ref()
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(s.game_online_all_channel);
                let mut ol_bar = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap(px(5.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .bg(rgb(theme.bg_l1_rgb))
                    .child(gpill(format!("🎯 {tgt_lbl}"), "gm-ol-tgt", false).on_click(
                        cx.listener(|v, _, _, cx| {
                            let remote: Vec<(Vec<u8>, String)> = v
                                .peers
                                .iter()
                                .filter(|p| !p.is_self && p.online)
                                .map(|p| (p.node_id.clone(), p.display_name.clone()))
                                .collect();
                            if remote.is_empty() {
                                v.game_target_peer = None;
                            } else if let Some((ref cur_id, _)) = v.game_target_peer {
                                let pos = remote.iter().position(|(id, _)| id == cur_id);
                                v.game_target_peer = match pos {
                                    Some(i) if i + 1 < remote.len() => Some(remote[i + 1].clone()),
                                    _ => None,
                                };
                            } else {
                                v.game_target_peer = Some(remote[0].clone());
                            }
                            cx.notify();
                        }),
                    ))
                    .child(gpill(s.game_online_invite.into(), "gm-ol-create", true).on_click(
                        cx.listener(|v, _, _, cx| {
                            let tid = v
                                .game_target_peer
                                .as_ref()
                                .map(|(id, _)| id.clone())
                                .unwrap_or_default();
                            v.send_game_action(ipc::GameActionRequest {
                                action: "create_online_room".into(),
                                int_arg: v.game_state.human_side,
                                target_node_id: tid,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ))
                    .child(gpill(s.game_send_to_chat.into(), "gm-ol-post", false).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "send_summary_to_chat".into(),
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ));
                if !st.active_room_id.is_empty() {
                    let rid = st.active_room_id.clone();
                    ol_bar = ol_bar.child(gpill(s.game_online_leave.into(), "gm-ol-leave", false).on_click(
                        cx.listener(move |v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest {
                                action: "leave_online_room".into(),
                                text_arg: rid.clone(),
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ));
                }
                for (ridx, rm) in st.channel_rooms.iter().take(4).enumerate() {
                    let rid1 = rm.room_id.clone();
                    let rid2 = rm.room_id.clone();
                    let tag = format!(
                        "{} {} vs {} ({})",
                        if rm.game_id == "gomoku" { "五子棋" } else { "象棋" },
                        if rm.first_player_name.is_empty() { "?" } else { &rm.first_player_name },
                        if rm.second_player_name.is_empty() { "?" } else { &rm.second_player_name },
                        rm.status_text
                    );
                    ol_bar = ol_bar.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(rgb(theme.bg_l3_rgb))
                            .text_size(px(10.5))
                            .child(tag)
                            .child(
                                div()
                                    .id(("gm-rm-join", ridx))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(theme.accent_rgb))
                                    .text_color(rgb(accent_fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.send_game_action(ipc::GameActionRequest {
                                            action: "join_online_room".into(),
                                            text_arg: rid1.clone(),
                                            int_arg: 1,
                                            ..Default::default()
                                        });
                                        cx.notify();
                                    }))
                                    .child(s.game_online_join),
                            )
                            .child(
                                div()
                                    .id(("gm-rm-watch", ridx))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(theme.bg_l2_rgb))
                                    .text_color(rgb(theme.badge_text_rgb))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.send_game_action(ipc::GameActionRequest {
                                            action: "join_online_room".into(),
                                            text_arg: rid2.clone(),
                                            int_arg: 0,
                                            ..Default::default()
                                        });
                                        cx.notify();
                                    }))
                                    .child(s.game_online_spectate),
                            ),
                    );
                }
                left_stage = left_stage.child(ol_bar);
            }

            let (top_info, bot_info) = if is_gomoku {
                let b = format!("● {} ({})", st.first_player_name, st.gomoku_black_count);
                let w = format!("○ {} ({})", st.second_player_name, st.gomoku_white_count);
                if st.flipped { (b, w) } else { (w, b) }
            } else {
                let r = format!(
                    "红方 {} · 明 {} / 暗 {}",
                    st.first_player_name, st.xiangqi_red_revealed, st.xiangqi_red_hidden
                );
                let b = format!(
                    "黑方 {} · 明 {} / 暗 {}",
                    st.second_player_name, st.xiangqi_black_revealed, st.xiangqi_black_hidden
                );
                if st.flipped { (r, b) } else { (b, r) }
            };

            let board_widget = div()
                .id("gm-board-hit")
                .flex_1()
                .min_h_0()
                .w_full()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, ev: &MouseDownEvent, _, cx| {
                        if v.game_state.is_over || v.game_state.thinking {
                            return;
                        }
                        let bounds = v.game_board_bounds.lock().map(|b| *b).unwrap_or_default();
                        let Some(hit) = games_view::hit_test_board(&v.game_state, bounds, ev.position) else {
                            return;
                        };
                        if v.game_state.active_game == "gomoku" {
                            if v.game_state.gomoku_board.get(hit as usize).copied().unwrap_or(1) == 0 {
                                v.send_game_action(ipc::GameActionRequest {
                                    action: "make_move".into(),
                                    from_sq: hit,
                                    to_sq: hit,
                                    ..Default::default()
                                });
                                cx.notify();
                            }
                        } else {
                            let pc = v.game_state.xiangqi_board.get(hit as usize).copied().unwrap_or(0);
                            let turn = v.game_state.side_to_move;
                            if let Some(from) = v.game_selected_sq {
                                if from == hit {
                                    v.game_selected_sq = None;
                                } else if pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0)) {
                                    v.game_selected_sq = Some(hit);
                                } else {
                                    v.game_selected_sq = None;
                                    v.send_game_action(ipc::GameActionRequest {
                                        action: "make_move".into(),
                                        from_sq: from,
                                        to_sq: hit,
                                        ..Default::default()
                                    });
                                }
                            } else if pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0)) {
                                v.game_selected_sq = Some(hit);
                            }
                            cx.notify();
                        }
                    }),
                )
                .child(games_view::render_board_view(
                    st.clone(),
                    self.game_selected_sq,
                    theme.accent_rgb,
                    self.game_board_bounds.clone(),
                ));

            let board_col = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(10.0))
                .py(px(6.0))
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(div().text_size(px(11.5)).text_color(rgb(theme.text_secondary_rgb)).child(top_info))
                        .child(div().text_size(px(11.0)).text_color(rgb(SEMANTIC_WARNING)).child(st.notice.clone())),
                )
                .child(board_widget)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(div().text_size(px(11.5)).text_color(rgb(theme.text_primary_rgb)).child(bot_info))
                        .child(div().flex_1())
                        .child(gpill(s.game_new.into(), "gm-act-new", false).on_click(cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest { action: "new_game".into(), ..Default::default() });
                            cx.notify();
                        })))
                        .child(gpill(s.game_flip.into(), "gm-act-flip", false).on_click(cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest { action: "flip_board".into(), ..Default::default() });
                            cx.notify();
                        })))
                        .child(gpill(s.game_undo.into(), "gm-act-undo", false).on_click(cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest { action: "undo".into(), ..Default::default() });
                            cx.notify();
                        })))
                        .child(gpill(s.game_hint.into(), "gm-act-hint", st.assist_allowed).on_click(cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest { action: "request_hint".into(), ..Default::default() });
                            cx.notify();
                        })))
                        .child(gpill(s.game_save.into(), "gm-act-save", false).on_click(cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest { action: "save_game".into(), ..Default::default() });
                            cx.notify();
                        })))
                        .child(gpill(s.game_draw.into(), "gm-act-draw", false).on_click(cx.listener(|v, _, _, cx| {
                            v.send_game_action(ipc::GameActionRequest { action: "offer_draw".into(), ..Default::default() });
                            cx.notify();
                        })))
                        .child(
                            div()
                                .id("gm-act-resign")
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(rgb(0x451A1A))
                                .text_size(px(11.0))
                                .text_color(rgb(0xFCA5A5))
                                .cursor_pointer()
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.send_game_action(ipc::GameActionRequest { action: "resign".into(), ..Default::default() });
                                    cx.notify();
                                }))
                                .child(s.game_resign),
                        ),
                );

            let mut play_row = div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(board_col);

            if self.game_panel_open {
                let mut tab_bar = div()
                    .flex()
                    .flex_row()
                    .gap(px(3.0))
                    .p(px(6.0))
                    .child(gpill(s.game_tab_assist.into(), "gm-t-as", self.game_panel_tab == GamesPanelTab::Assist).on_click(cx.listener(|v, _, _, cx| { v.game_panel_tab = GamesPanelTab::Assist; cx.notify(); })))
                    .child(gpill(s.game_tab_moves.into(), "gm-t-mv", self.game_panel_tab == GamesPanelTab::Moves).on_click(cx.listener(|v, _, _, cx| { v.game_panel_tab = GamesPanelTab::Moves; cx.notify(); })))
                    .child(gpill(s.game_tab_review.into(), "gm-t-rv", self.game_panel_tab == GamesPanelTab::Review).on_click(cx.listener(|v, _, _, cx| { v.game_panel_tab = GamesPanelTab::Review; cx.notify(); })))
                    .child(gpill(s.game_tab_saves.into(), "gm-t-sv", self.game_panel_tab == GamesPanelTab::Saves).on_click(cx.listener(|v, _, _, cx| { v.game_panel_tab = GamesPanelTab::Saves; cx.notify(); })));
                if narrow {
                    tab_bar = tab_bar.child(gpill(s.game_tab_chat.into(), "gm-t-ch", self.game_panel_tab == GamesPanelTab::Chat).on_click(cx.listener(|v, _, _, cx| { v.game_panel_tab = GamesPanelTab::Chat; cx.notify(); })));
                }

                let panel_body: gpui::Div = if narrow && self.game_panel_tab == GamesPanelTab::Chat {
                    div().flex().flex_col().flex_1().min_h_0().w_full().child(center_chat.take().unwrap_or_else(div))
                } else {
                    let mut list = div()
                        .id("games-side-scroll")
                        .track_scroll(&self.games_side_scroll_handle)
                        .flex()
                        .flex_col()
                        .size_full()
                        .overflow_y_scroll()
                        .pl(px(8.0))
                        .pr(px(14.0))
                        .pb(px(10.0))
                        .gap(px(6.0));

                    match self.game_panel_tab {
                        GamesPanelTab::Assist => {
                            if !st.assist_allowed {
                                list = list.child(div().text_size(px(11.5)).text_color(rgb(SEMANTIC_WARNING)).child(s.game_anti_cheat_locked));
                            } else {
                                let wr_pct = (st.first_win_rate.clamp(0.0, 1.0) * 100.0).round() as i32;
                                let s1 = if is_gomoku { "黑方胜率" } else { "红方胜率" };
                                list = list
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .justify_between()
                                            .text_size(px(12.0))
                                            .child(format!("{s1} {wr_pct}%"))
                                            .child(div().text_color(rgb(theme.accent_text_rgb)).child(st.advantage_text.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .w_full()
                                            .h(px(8.0))
                                            .rounded(px(4.0))
                                            .overflow_hidden()
                                            .bg(rgb(0xA3A3A3))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(gpui::relative(st.first_win_rate.clamp(0.05, 0.95) as f32))
                                                    .bg(if is_gomoku { rgb(0x27272A) } else { rgb(0xB91C1C) }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(theme.text_secondary_rgb))
                                            .child(format!(
                                                "辅助 Lv.{} · 深度 {:.1} · 世界 {} · {}ms",
                                                st.assist_level, st.eval_depth, st.eval_samples, st.eval_elapsed_ms
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(5.0))
                                            .child(gpill(s.game_hint.into(), "gm-p-hint", true).on_click(cx.listener(|v, _, _, cx| {
                                                v.send_game_action(ipc::GameActionRequest { action: "request_hint".into(), ..Default::default() });
                                                cx.notify();
                                            })))
                                            .child(gpill(s.game_play_best.into(), "gm-p-best", false).on_click(cx.listener(|v, _, _, cx| {
                                                v.send_game_action(ipc::GameActionRequest { action: "play_best_move".into(), ..Default::default() });
                                                cx.notify();
                                            }))),
                                    );
                                for (idx, c) in st.candidates.iter().take(5).enumerate() {
                                    let fsq = c.from_sq;
                                    let tsq = c.to_sq;
                                    list = list.child(
                                        div()
                                            .id(("gm-cand", idx))
                                            .flex()
                                            .flex_row()
                                            .justify_between()
                                            .px(px(8.0))
                                            .py(px(5.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(theme.bg_l3_rgb))
                                            .text_size(px(11.5))
                                            .cursor_pointer()
                                            .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)))
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                v.send_game_action(ipc::GameActionRequest {
                                                    action: "make_move".into(),
                                                    from_sq: fsq,
                                                    to_sq: tsq,
                                                    ..Default::default()
                                                });
                                                cx.notify();
                                            }))
                                            .child(format!("#{} {}", idx + 1, c.label))
                                            .child(div().text_color(rgb(theme.accent_text_rgb)).child(format!("{:.0}%", c.win_rate * 100.0))),
                                    );
                                }
                                if !st.principal_variation.is_empty() {
                                    let pv_txt: String = st
                                        .principal_variation
                                        .iter()
                                        .map(|p| if p.is_check { format!("{}⚡", p.label) } else { p.label.clone() })
                                        .collect::<Vec<_>>()
                                        .join(" → ");
                                    list = list.child(
                                        div()
                                            .p(px(7.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(theme.bg_l3_rgb))
                                            .text_size(px(11.0))
                                            .child(format!("后续推演（盲棋防剧透）：\n{pv_txt}")),
                                    );
                                }
                            }
                        }
                        GamesPanelTab::Moves => {
                            if st.review_cursor >= 0 {
                                list = list.child(gpill(s.game_live_board.into(), "gm-live", true).on_click(cx.listener(|v, _, _, cx| {
                                    v.send_game_action(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: -1, ..Default::default() });
                                    cx.notify();
                                })));
                            }
                            if is_gomoku {
                                for (i, m) in st.gomoku_moves.iter().enumerate() {
                                    let ply = (i + 1) as i32;
                                    list = list.child(
                                        div()
                                            .id(("gm-mv", i))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .bg(if st.review_cursor == ply { rgb(theme.accent_soft_bg_rgb) } else { rgb(theme.bg_l3_rgb) })
                                            .text_size(px(11.5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                v.send_game_action(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: ply, ..Default::default() });
                                                cx.notify();
                                            }))
                                            .child(format!("{}. {} {}", ply, if m.side > 0 { "●" } else { "○" }, m.coord)),
                                    );
                                }
                            } else {
                                for (i, m) in st.xiangqi_moves.iter().enumerate() {
                                    let ply = (i + 1) as i32;
                                    list = list.child(
                                        div()
                                            .id(("xq-mv", i))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .bg(if st.review_cursor == ply { rgb(theme.accent_soft_bg_rgb) } else { rgb(theme.bg_l3_rgb) })
                                            .text_size(px(11.5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                v.send_game_action(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: ply, ..Default::default() });
                                                cx.notify();
                                            }))
                                            .child(format!("{}. {} {}", ply, if m.side > 0 { "红" } else { "黑" }, m.chinese_notation)),
                                    );
                                }
                            }
                        }
                        GamesPanelTab::Review => {
                            let running = st.review_running;
                            list = list.child(
                                gpill(
                                    if running { s.game_cancel_review } else { s.game_start_review }.into(),
                                    "gm-rev-btn",
                                    true,
                                )
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.send_game_action(ipc::GameActionRequest {
                                        action: if running { "cancel_review" } else { "start_review" }.into(),
                                        ..Default::default()
                                    });
                                    cx.notify();
                                })),
                            );
                            let curve = st
                                .review_summary
                                .as_ref()
                                .map(|r| r.first_win_rate_curve.clone())
                                .unwrap_or_else(|| st.win_rate_history.clone());
                            list = list.child(games_view::render_winrate_spark(curve, theme.accent_rgb));
                            if let Some(ref rev) = st.review_summary {
                                list = list.child(
                                    div()
                                        .text_size(px(11.0))
                                        .child(format!(
                                            "准确度 {}% · 好手 {} / 稳健 {} / 缓手 {} / 失误 {}",
                                            rev.accuracy_percent, rev.good_count, rev.ok_count, rev.inaccuracy_count, rev.blunder_count
                                        )),
                                );
                                for (idx, p) in rev.plies.iter().enumerate() {
                                    let (badge, bcol) = wireloom_ui_common::games_ui::move_grade_badge(p.grade);
                                    let ply = p.ply_index;
                                    list = list.child(
                                        div()
                                            .id(("gm-rv-p", idx))
                                            .flex()
                                            .flex_row()
                                            .justify_between()
                                            .px(px(7.0))
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .bg(rgb(theme.bg_l3_rgb))
                                            .text_size(px(11.0))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                v.send_game_action(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: ply, ..Default::default() });
                                                cx.notify();
                                            }))
                                            .child(format!("{}. {}", ply, p.move_label))
                                            .child(div().text_color(rgb(bcol)).child(badge)),
                                    );
                                }
                            }
                        }
                        GamesPanelTab::Saves | GamesPanelTab::Chat => {
                            list = list.child(gpill(s.game_save.into(), "gm-sv-now", true).on_click(cx.listener(|v, _, _, cx| {
                                v.send_game_action(ipc::GameActionRequest { action: "save_game".into(), ..Default::default() });
                                cx.notify();
                            })));
                            for (idx, sv) in st.saves.iter().enumerate() {
                                let id1 = sv.id.clone();
                                let id2 = sv.id.clone();
                                list = list.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.0))
                                        .p(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(theme.bg_l3_rgb))
                                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(11.0)).child(sv.title.clone()))
                                        .child(
                                            div()
                                                .id(("gm-sv-l", idx))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(rgb(theme.bg_l2_rgb))
                                                .text_size(px(10.5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.send_game_action(ipc::GameActionRequest { action: "load_save".into(), text_arg: id1.clone(), ..Default::default() });
                                                    cx.notify();
                                                }))
                                                .child(s.game_load),
                                        )
                                        .child(
                                            div()
                                                .id(("gm-sv-d", idx))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(rgb(0x451A1A))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0xFCA5A5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.send_game_action(ipc::GameActionRequest { action: "delete_save".into(), text_arg: id2.clone(), ..Default::default() });
                                                    cx.notify();
                                                }))
                                                .child(s.delete),
                                        ),
                                );
                            }
                        }
                    }

                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(list)
                        .child(Scrollbar::vertical(
                            "games-side-sb",
                            &self.games_side_scrollbar_state,
                            &self.games_side_scroll_handle,
                            theme,
                        ))
                };

                play_row = play_row.child(
                    div()
                        .flex()
                        .flex_col()
                        .w(px(285.0))
                        .flex_shrink_0()
                        .h_full()
                        .bg(rgb(theme.bg_l1_rgb))
                        .child(tab_bar)
                        .child(panel_body),
                );
            }

            left_stage = left_stage.child(play_row);

            let mut games_root = div()
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .child(left_stage);
            if show_right_chat {
                games_root = games_root.child(
                    div()
                        .flex()
                        .w(px(330.0))
                        .flex_shrink_0()
                        .h_full()
                        .child(center_chat.take().unwrap_or_else(div)),
                );
            }
            games_root
        } else if is_forza {
            let avail_forza_w = (log_w - 52.0 - 22.0).max(880.0);
            let ratio = self
                .ui_state
                .forza_split_ratio
                .clamp(MIN_FORZA_SPLIT_RATIO, MAX_FORZA_SPLIT_RATIO);
            let forza_px = (avail_forza_w * ratio).clamp(560.0, (avail_forza_w - 320.0).max(560.0));

            let forza_stage = div()
                .flex()
                .flex_col()
                .w(px(forza_px))
                .min_w(px(560.0))
                .h_full()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(px(4.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme.bg_l2_rgb))
                        .border_1()
                        .border_color(rgb(theme.border_rgb))
                        .child(
                            btn(
                                if self.forza.udp_listening {
                                    s.forza_udp_stop
                                } else {
                                    s.forza_udp_start
                                },
                                "fz-top-udp",
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                let act = if v.forza.udp_listening {
                                    "stop_udp"
                                } else {
                                    "start_udp"
                                };
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: act.into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            })),
                        )
                        .child(
                            btn(
                                if self.forza.auto_reset_enabled {
                                    format!("● {}", s.forza_auto_reset)
                                } else {
                                    s.forza_auto_reset.to_string()
                                },
                                "fz-top-auto-reset",
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                let next = !v.forza.auto_reset_enabled;
                                v.forza.auto_reset_enabled = next;
                                v.ui_state.forza_auto_reset = next;
                                v.persist_ui_state();
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "set_options".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: Some(next),
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            })),
                        )
                        .child(
                            btn(
                                if self.forza.dual_pk_mode {
                                    s.forza_single_view
                                } else {
                                    s.forza_dual_pk_view
                                },
                                "fz-pk",
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.forza.dual_pk_mode = !v.forza.dual_pk_mode;
                                v.forza.rebuild_cached_frame();
                                cx.notify();
                            })),
                        )
                        .child(btn(s.forza_send_report, "fz-report").on_click(cx.listener(
                            |v, _, _, cx| {
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "send_report".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            },
                        )))
                        .child(btn(s.forza_hud, "fz-hud").on_click(cx.listener(|v, _, _, _| {
                            spawn_forza_hud_process_with_options(&ForzaHudLaunchOptions {
                                shm_path: v.forza.shm_path.as_deref(),
                                layout: &v.ui_state.forza_hud_layout,
                                opacity: v.ui_state.forza_hud_opacity,
                                locked: v.ui_state.forza_hud_locked,
                                show_minimap: v.ui_state.forza_hud_show_minimap,
                                reset_position: false,
                            });
                        })))
                        .child(
                            btn(format!("⇄ {}", s.forza_mirror_chat), "fz-mirror").on_click(
                                cx.listener(|v, _, _, cx| {
                                    v.ui_state.forza_chat_mirrored =
                                        !v.ui_state.forza_chat_mirrored;
                                    v.persist_ui_state();
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            btn(format!("{} ▾", s.menu_forza), "trig-fz-menu").on_click(
                                cx.listener(|v, _, _, cx| {
                                    v.context_menu = None;
                                    v.open_menu = if v.open_menu == Some(OpenMenu::Forza) {
                                        None
                                    } else {
                                        Some(OpenMenu::Forza)
                                    };
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .child(self.forza_stage.clone()),
                );

            let forza_sp_active = matches!(
                self.active_splitter,
                Some(ActiveSplitter {
                    kind: SplitterKind::ForzaSplit,
                    ..
                })
            );
            let forza_splitter = div()
                .id("split-forza")
                .w(px(6.0))
                .h_full()
                .flex_shrink_0()
                .rounded(px(3.0))
                .bg(if forza_sp_active {
                    rgb(theme.accent_rgb)
                } else {
                    rgb(theme.border_rgb)
                })
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(move |st| st.bg(rgb(theme.accent_rgb)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            v.ui_state.forza_split_ratio = DEFAULT_FORZA_SPLIT_RATIO;
                            v.persist_ui_state();
                            cx.notify();
                            return;
                        }
                        v.active_splitter = Some(ActiveSplitter {
                            kind: SplitterKind::ForzaSplit,
                            start_coord: ev.position.x.into(),
                            initial_val: v.ui_state.forza_split_ratio,
                            container_extent: avail_forza_w,
                        });
                    }),
                );

            let forza_chat_wrap = div()
                .flex()
                .flex_1()
                .min_w(px(320.0))
                .h_full()
                .child(center_chat.unwrap_or_else(div));

            let row = div()
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full();
            if self.ui_state.forza_chat_mirrored {
                row.child(forza_chat_wrap)
                    .child(forza_splitter)
                    .child(forza_stage)
            } else {
                row.child(forza_stage)
                    .child(forza_splitter)
                    .child(forza_chat_wrap)
            }
        } else {
            // DAILY 3-PANE RESIZABLE WORKSPACE (flush to right edge for Fitts's Law!)
            let mut daily_row = div()
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full();

            // 1. Left Pane (Auto-sizing Channels capped at 40% + Peers guaranteed >= 60%; hidden in Settings/Files)
            if !self.ui_state.left_pane_collapsed && !is_full_pane {
                let lw = self
                    .ui_state
                    .left_pane_width
                    .clamp(MIN_LEFT_PANE_WIDTH, MAX_LEFT_PANE_WIDTH);
                let needle = self
                    .sidebar_filter_input
                    .read(cx)
                    .text()
                    .trim()
                    .to_ascii_lowercase();
                let filtered_channels: Vec<_> = self
                    .channels
                    .iter()
                    .filter(|c| {
                        needle.is_empty()
                            || c.name.to_ascii_lowercase().contains(&needle)
                            || c.id.to_ascii_lowercase().contains(&needle)
                    })
                    .cloned()
                    .collect();
                let filtered_peers: Vec<_> = self
                    .peers
                    .iter()
                    .filter(|p| {
                        needle.is_empty()
                            || p.display_name.to_ascii_lowercase().contains(&needle)
                            || p.fingerprint.to_ascii_lowercase().contains(&needle)
                            || p.endpoints.to_ascii_lowercase().contains(&needle)
                    })
                    .cloned()
                    .collect();

                // Fixed 34px channel rows, 4px vertical gap (38px per channel), capped at 40% of sidebar height
                let avail_sidebar_h = (log_h - 40.0 - 42.0 - 28.0).max(240.0);
                let max_ch_section_h = (avail_sidebar_h * 0.40).max(110.0);
                let natural_ch_list_h = if filtered_channels.is_empty() {
                    34.0
                } else {
                    (filtered_channels.len() as f32) * 38.0 - 4.0
                };
                let ch_list_h = natural_ch_list_h.min((max_ch_section_h - 60.0).max(34.0));

                let left_pane = div()
                    .flex()
                    .flex_col()
                    .w(px(lw))
                    .min_w(px(MIN_LEFT_PANE_WIDTH))
                    .flex_shrink_0()
                    .h_full()
                    .overflow_hidden()
                    .pl(px(8.0))
                    .py(px(8.0))
                    .gap(px(6.0))
                    .bg(rgb(theme.bg_l1_rgb))
                    // Top bar: sidebar filter + `+` modal button
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .pr(px(8.0))
                            .gap(px(5.0))
                            .child(div().flex_1().min_w_0().child(self.sidebar_filter_input.clone()))
                            .child(
                                div()
                                    .id("btn-ch-add-modal")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .w(px(30.0))
                                    .h(px(30.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(theme.bg_l3_rgb))
                                    .border_1()
                                    .border_color(rgba(0xffffff14))
                                    .text_size(px(15.0))
                                    .text_color(rgb(theme.badge_text_rgb))
                                    .cursor_pointer()
                                    .hover(move |st| {
                                        st.bg(rgb(theme.bg_l3_hover_rgb))
                                            .border_color(rgba(0xffffff24))
                                            .text_color(rgb(theme.text_primary_rgb))
                                    })
                                    .on_click(cx.listener(|v, _, win, cx| {
                                        let st = v.strings();
                                        v.open_prompt(
                                            st.create_channel_title,
                                            st.new_channel_placeholder,
                                            "",
                                            PromptKind::NewChannel,
                                            win,
                                            cx,
                                        );
                                    }))
                                    .child("+"),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_secondary_rgb))
                            .child(s.channels),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .h(px(ch_list_h))
                            .w_full()
                            .child(
                                div()
                                    .id("ch-scroll")
                                    .track_scroll(&self.channels_scroll_handle)
                                    .flex()
                                    .flex_col()
                                    .size_full()
                                    .overflow_y_scroll()
                                    .pr(px(12.0))
                                    .gap(px(4.0))
                                    .children(filtered_channels.into_iter().enumerate().map(|(idx, c)| {
                                let is_active = c.id == self.active_channel;
                                let cid = c.id.clone();
                                let cid_r = c.id.clone();
                                let cname_r = c.name.clone();
                                div()
                                    .id(("ch-btn", idx))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .flex_shrink_0()
                                    .h(px(34.0))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .px(px(10.0))
                                    .rounded(px(6.0))
                                    .bg(if is_active {
                                        rgb(theme.accent_soft_bg_rgb)
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .border_1()
                                    .border_color(if is_active {
                                        rgb(theme.accent_border_rgb)
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_size(px(12.5))
                                    .text_color(if is_active {
                                        rgb(theme.text_primary_rgb)
                                    } else {
                                        rgb(theme.text_secondary_rgb)
                                    })
                                    .cursor_pointer()
                                    .hover(move |st| {
                                        if is_active {
                                            st
                                        } else {
                                            st.bg(rgb(theme.bg_l3_hover_rgb))
                                                .text_color(rgb(theme.text_primary_rgb))
                                        }
                                    })
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            v.open_menu = None;
                                            v.channel_manage_expanded = false;
                                            v.context_menu = Some(FloatingContextMenu {
                                                pos: ev.position,
                                                kind: ContextMenuKind::Channel {
                                                    channel_id: cid_r.clone(),
                                                    name: cname_r.clone(),
                                                },
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.action_banner = "".into();
                                        if cid != v.active_channel {
                                            v.save_scroll_state();
                                            v.active_channel = cid.clone();
                                            v.editing_target = None;
                                            v.context_menu = None;
                                            v.unread_below = 0;
                                            v.chat_needs_initial_scroll = true;
                                            v.workspace = ActiveWorkspace::Chat;
                                            let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                                channel_id: cid.clone(),
                                                search_query: v
                                                    .search_input
                                                    .read(cx)
                                                    .text()
                                                    .to_string(),
                                                refresh_adapters: false,
                                            });
                                            cx.notify();
                                        } else {
                                            v.workspace = ActiveWorkspace::Chat;
                                            cx.notify();
                                        }
                                    }))
                                    .child(format!("# {}", c.name))
                            })),
                            )
                            .child(Scrollbar::vertical(
                                "ch-scrollbar",
                                &self.channels_scrollbar_state,
                                &self.channels_scroll_handle,
                                theme,
                            )),
                    )
                    .child(div().flex_shrink_0().h(px(1.0)).mr(px(8.0)).bg(rgba(0xffffff12)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .pr(px(8.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(theme.text_secondary_rgb))
                                    .child(s.peers_header),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme.text_muted_rgb))
                                    .child(format!("{}", filtered_peers.len())),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(
                                div()
                                    .id("peers-scroll")
                                    .track_scroll(&self.peers_scroll_handle)
                                    .flex()
                                    .flex_col()
                                    .size_full()
                                    .overflow_y_scroll()
                                    .pr(px(12.0))
                                    .gap(px(5.0))
                                    .children(filtered_peers.into_iter().enumerate().map(|(pidx, p)| {
                                let display = if p.is_self {
                                    format!("{} {}", p.display_name, s.self_suffix)
                                } else {
                                    p.display_name.clone()
                                };
                                let role = if p.is_light { s.role_light } else { s.role_full };
                                let nid_l = p.node_id.clone();
                                let nid_r = p.node_id.clone();
                                div()
                                    .id(("peer-row", pidx))
                                    .flex()
                                    .flex_col()
                                    .flex_shrink_0()
                                    .gap(px(3.0))
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(7.0))
                                    .bg(rgb(theme.bg_l3_rgb))
                                    .border_1()
                                    .border_color(rgba(0xffffff12))
                                    .cursor_pointer()
                                    .hover(move |st| {
                                        st.bg(rgb(theme.bg_l3_hover_rgb))
                                            .border_color(rgba(0xffffff24))
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            v.open_menu = None;
                                            v.context_menu = Some(FloatingContextMenu {
                                                pos: ev.position,
                                                kind: ContextMenuKind::Peer {
                                                    node_id: nid_l.clone(),
                                                },
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            v.open_menu = None;
                                            v.context_menu = Some(FloatingContextMenu {
                                                pos: ev.position,
                                                kind: ContextMenuKind::Peer {
                                                    node_id: nid_r.clone(),
                                                },
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .w(px(7.0))
                                                    .h(px(7.0))
                                                    .rounded(px(3.5))
                                                    .bg(if p.online {
                                                        rgb(SEMANTIC_CONNECTED)
                                                    } else {
                                                        rgb(theme.text_muted_rgb)
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(theme.text_primary_rgb))
                                                    .child(display),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .bg(rgb(theme.badge_bg_rgb))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(theme.badge_text_rgb))
                                                    .child(role),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(theme.text_secondary_rgb))
                                            .child(format!(
                                                "{}ms · MTU {}",
                                                p.rtt_ms, p.effective_mtu
                                            )),
                                    )
                            })),
                            )
                            .child(Scrollbar::vertical(
                                "peers-scrollbar",
                                &self.peers_scrollbar_state,
                                &self.peers_scroll_handle,
                                theme,
                            )),
                    );

                let left_sp_active = matches!(
                    self.active_splitter,
                    Some(ActiveSplitter {
                        kind: SplitterKind::DailyLeft,
                        ..
                    })
                );
                let left_splitter = div()
                    .id("split-left")
                    .w(px(6.0))
                    .h_full()
                    .flex_shrink_0()
                    .rounded(px(3.0))
                    .bg(if left_sp_active {
                        rgb(theme.accent_rgb)
                    } else {
                        rgb(theme.border_rgb)
                    })
                    .cursor(CursorStyle::ResizeLeftRight)
                    .hover(move |st| st.bg(rgb(theme.accent_rgb)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                v.ui_state.left_pane_width = DEFAULT_LEFT_PANE_WIDTH;
                                v.persist_ui_state();
                                cx.notify();
                                return;
                            }
                            v.active_splitter = Some(ActiveSplitter {
                                kind: SplitterKind::DailyLeft,
                                start_coord: ev.position.x.into(),
                                initial_val: v.ui_state.left_pane_width,
                                container_extent: 0.0,
                            });
                        }),
                    );

                daily_row = daily_row.child(left_pane).child(left_splitter);
            }

            // 2. Main Stage (Chat / Files / Settings; flex_1 min_w >= 380)
            let center_stage = match self.workspace {
                ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games => {
                    center_chat.unwrap_or_else(div)
                }
                ActiveWorkspace::Files => {
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(380.0))
                        .h_full()
                        .bg(rgb(theme.bg_l2_rgb))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .px(px(12.0))
                                .pt(px(10.0))
                                .pb(px(8.0))
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .justify_between()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(div().text_size(px(13.0)).child(s.files_header))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap(px(6.0))
                                                .child(btn(s.pick_file, "btn-files-pick").on_click(
                                                    cx.listener(|_v, _, _, cx| {
                                                        cx.spawn(async move |this, cx| {
                                                            let picked = cx
                                                                .background_executor()
                                                                .spawn(async move { pick_any_file() })
                                                                .await;
                                                            if let Some(p) = picked {
                                                                let _ = this.update(cx, |view, cx| {
                                                                    let _ = view.cmd_tx.send(DaemonCmd::PutFile {
                                                                        channel_id: view.active_channel.clone(),
                                                                        local_path: p,
                                                                    });
                                                                    cx.notify();
                                                                });
                                                            }
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                                .child(btn(s.refresh, "btn-files-ref").on_click(cx.listener(
                                                    |v, _, _, cx| {
                                                        let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                                            channel_id: v.active_channel.clone(),
                                                            search_query: v.search_input.read(cx).text().to_string(),
                                                            refresh_adapters: false,
                                                        });
                                                        cx.notify();
                                                    },
                                                ))),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(div().flex_1().child(self.upload_path_input.clone()))
                                        .child(btn(s.upload, "btn-files-up").on_click(cx.listener(
                                            |v, _, win, cx| {
                                                let p = v
                                                    .upload_path_input
                                                    .read(cx)
                                                    .text()
                                                    .trim()
                                                    .trim_matches('"')
                                                    .to_string();
                                                if !p.is_empty() {
                                                    let _ = v.cmd_tx.send(DaemonCmd::PutFile {
                                                        channel_id: v.active_channel.clone(),
                                                        local_path: p,
                                                    });
                                                    v.upload_path_input.update(cx, |i, cx| i.clear(win, cx));
                                                    cx.notify();
                                                }
                                            },
                                        ))),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(0x86efac))
                                        .child(self.chunk_progress.clone()),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .child(
                                    div()
                                        .id("files-scroll")
                                        .track_scroll(&self.files_scroll_handle)
                                        .flex()
                                        .flex_col()
                                        .size_full()
                                        .overflow_y_scroll()
                                        .pl(px(12.0))
                                        .pr(px(14.0))
                                        .pb(px(12.0))
                                        .gap(px(6.0))
                                        .when(self.files.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(theme.text_muted_rgb))
                                                    .child(s.files_empty),
                                            )
                                        })
                                        .children(self.files.iter().enumerate().map(|(idx, f)| {
                                            let fid = f.file_id.clone();
                                            let fid_ctx = f.file_id.clone();
                                            let fname = f.filename.clone();
                                            let tx = self.cmd_tx.clone();
                                            div()
                                                .id(("file-row", idx))
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .p(px(8.0))
                                                .rounded(px(6.0))
                                                .bg(rgb(theme.bg_l3_rgb))
                                                .border_1()
                                                .border_color(rgba(0xffffff12))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            v.open_menu = None;
                                            v.context_menu = Some(FloatingContextMenu {
                                                pos: ev.position,
                                                kind: ContextMenuKind::File {
                                                    file_id: fid_ctx.clone(),
                                                },
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .justify_between()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_size(px(12.0))
                                                    .child(f.filename.clone()),
                                            )
                                            .child(
                                                btn(s.fetch, ("btn-fetch", idx)).on_click(
                                                    move |_, _, _| {
                                                        let _ = tx.send(DaemonCmd::FetchFile {
                                                            file_id: fid.clone(),
                                                            filename: fname.clone(),
                                                        });
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x94a3b8))
                                            .child(format!(
                                                "{} | {} | {}/{} | RF={}",
                                                f.short_id,
                                                f.size_label,
                                                f.chunks_present,
                                                f.total_chunks,
                                                f.replicas
                                            )),
                                    )
                            })),
                                )
                                .child(Scrollbar::vertical(
                                    "files-scrollbar",
                                    &self.files_scrollbar_state,
                                    &self.files_scroll_handle,
                                    theme,
                                )),
                        )
                }
                ActiveWorkspace::Settings => {
                    let cur_lang = self.ui_state.language;
                    let lang_lbl = |pref: LanguagePref, txt: &str| -> String {
                        if cur_lang == pref {
                            format!("● {txt}")
                        } else {
                            txt.to_string()
                        }
                    };
                    let self_av_seed = if self.self_node_id.is_empty() {
                        self.local_display_name.clone()
                    } else {
                        encode_hex(&self.self_node_id)
                    };
                    let self_av_bg = avatar_bg_rgb(&self_av_seed);
                    let self_av_fg = avatar_fg_rgb(&self_av_seed);
                    let self_av_preview = if let Some(avp) = self.avatar_paths.get(&self.self_node_id).cloned() {
                        div()
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded(px(22.0))
                            .overflow_hidden()
                            .flex_shrink_0()
                            .child(img(PathBuf::from(avp)).size_full().object_fit(ObjectFit::Cover))
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(44.0))
                            .h(px(44.0))
                            .rounded(px(22.0))
                            .flex_shrink_0()
                            .bg(rgb(self_av_bg))
                            .text_size(px(18.0))
                            .text_color(rgb(self_av_fg))
                            .child(sender_initial(&self.local_display_name))
                    };

                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(380.0))
                        .h_full()
                        .bg(rgb(theme.bg_l2_rgb))
                        .child(
                            div()
                                .id("settings-scroll")
                                .track_scroll(&self.settings_scroll_handle)
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .pl(px(14.0))
                                .pr(px(16.0))
                                .py(px(12.0))
                                .gap(px(10.0))
                        .child(div().text_size(px(14.0)).child(s.settings_header))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .child(format!("{}: {}", s.display_name_label, self.local_display_name)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .items_center()
                                .child(div().flex_1().child(self.display_name_input.clone()))
                                .child(btn(s.save_display_name, "btn-save-name").on_click(
                                    cx.listener(|v, _, _, cx| {
                                        let name =
                                            v.display_name_input.read(cx).text().trim().to_string();
                                        if !name.is_empty() {
                                            let _ = v.cmd_tx.send(DaemonCmd::SetDisplayName {
                                                display_name: name,
                                            });
                                            cx.notify();
                                        }
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .child(self_av_preview)
                                .child(btn(s.upload_avatar, "btn-upload-avatar").on_click(
                                    cx.listener(|_v, _, _, cx| {
                                        cx.spawn(async move |this, cx| {
                                            let picked = cx
                                                .background_executor()
                                                .spawn(async move { pick_image_file() })
                                                .await;
                                            if let Some(p) = picked {
                                                let _ = this.update(cx, |view, _| {
                                                    let _ = view.cmd_tx.send(DaemonCmd::SetAvatar {
                                                        local_image_path: p,
                                                    });
                                                });
                                            }
                                        })
                                        .detach();
                                    }),
                                ))
                                .child(btn(s.reset_avatar, "btn-reset-avatar").on_click(
                                    cx.listener(|v, _, _, _| {
                                        let _ = v.cmd_tx.send(DaemonCmd::SetAvatar {
                                            local_image_path: String::new(),
                                        });
                                    }),
                                )),
                        )
                        .child(div().h(px(1.0)).w_full().bg(rgb(theme.border_rgb)))
                        .child(div().text_size(px(12.0)).child(s.accent_color_header))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .children(ACCENT_PRESETS.iter().enumerate().map(|(pi, pr)| {
                                    let is_cur = self
                                        .ui_state
                                        .accent_color
                                        .eq_ignore_ascii_case(pr.hex);
                                    let pr_tok = ThemeTokens::from_hex(pr.hex);
                                    let pr_hex = pr.hex;
                                    let pr_name = if locale == wireloom_ui_common::Locale::ZhHans {
                                        pr.name_zh
                                    } else {
                                        pr.name_en
                                    };
                                    div()
                                        .id(("accent-preset", pi))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(5.0))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .bg(if is_cur {
                                            rgb(pr_tok.accent_rgb)
                                        } else {
                                            rgb(theme.bg_l3_rgb)
                                        })
                                        .border_1()
                                        .border_color(if is_cur {
                                            rgb(pr_tok.accent_border_rgb)
                                        } else {
                                            rgba(0xffffff14)
                                        })
                                        .cursor_pointer()
                                        .text_size(px(11.5))
                                        .text_color(if is_cur {
                                            rgb(pr_tok.accent_fg_rgb)
                                        } else {
                                            rgb(theme.text_primary_rgb)
                                        })
                                        .on_click(cx.listener(move |v, _, window, cx| {
                                            v.ui_state.accent_color = pr_hex.to_string();
                                            v.accent_input.update(cx, |i, cx| {
                                                i.set_text(pr_hex.to_string(), window, cx);
                                            });
                                            v.persist_ui_state();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .rounded(px(6.0))
                                                .bg(rgb(pr_tok.accent_rgb)),
                                        )
                                        .child(pr_name)
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(div().w(px(160.0)).child(self.accent_input.clone()))
                                .child(btn(s.accent_apply, "btn-apply-accent").on_click(
                                    cx.listener(|v, _, window, cx| {
                                        let raw = v.accent_input.read(cx).text().to_string();
                                        let norm = normalize_accent_hex(&raw);
                                        v.ui_state.accent_color = norm.clone();
                                        v.accent_input
                                            .update(cx, |i, cx| i.set_text(norm, window, cx));
                                        v.persist_ui_state();
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                        .child(div().text_size(px(12.0)).child(s.language_label))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    btn(lang_lbl(LanguagePref::Auto, s.lang_auto), "lang-auto")
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.set_language(LanguagePref::Auto, cx)
                                        })),
                                )
                                .child(
                                    btn(lang_lbl(LanguagePref::EnUs, s.lang_en_us), "lang-en")
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.set_language(LanguagePref::EnUs, cx)
                                        })),
                                )
                                .child(
                                    btn(lang_lbl(LanguagePref::ZhHans, s.lang_zh_hans), "lang-zh")
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.set_language(LanguagePref::ZhHans, cx)
                                        })),
                                ),
                        )
                        .when(!self.last_invite.is_empty(), |el| {
                            let inv_c = self.last_invite.to_string();
                            el.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(11.0))
                                            .text_color(rgb(0x94a3b8))
                                            .child(self.last_invite.clone()),
                                    )
                                    .child(btn(s.copy_invite, "btn-copy-inv-set").on_click(
                                        cx.listener(move |v, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                inv_c.clone(),
                                            ));
                                            v.action_banner = v.strings().invite_copied.into();
                                            cx.notify();
                                        }),
                                    )),
                            )
                        })
                        .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                        .child(div().text_size(px(13.0)).child(s.network_header))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(btn(s.refresh, "btn-ref-ad").on_click(cx.listener(
                                    |v, _, _, cx| {
                                        let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                            channel_id: v.active_channel.clone(),
                                            search_query: v.search_input.read(cx).text().to_string(),
                                            refresh_adapters: true,
                                        });
                                        cx.notify();
                                    },
                                )))
                                .child(btn(s.auto_bind, "btn-auto-bind").on_click(cx.listener(
                                    |v, _, _, _| {
                                        let _ = v
                                            .cmd_tx
                                            .send(DaemonCmd::SelectBindAdapter(String::new()));
                                    },
                                )))
                                .child(btn(s.update_endpoints, "btn-upd-ep").on_click(
                                    cx.listener(|v, _, win, cx| {
                                        let st = v.strings();
                                        v.open_prompt(
                                            st.update_endpoints,
                                            st.update_endpoints_hint,
                                            "",
                                            PromptKind::UpdateEndpoints,
                                            win,
                                            cx,
                                        );
                                    }),
                                ))
                                .child(btn(s.diagnose_routes, "btn-diag-routes").on_click(
                                    cx.listener(|v, _, _, cx| {
                                        let _ = v.cmd_tx.send(DaemonCmd::DiagnoseRoutes);
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .children(self.adapters.iter().enumerate().map(|(idx, a)| {
                                    let badge_col = if a.is_selected {
                                        rgb(0x22c55e)
                                    } else if a.is_proxy {
                                        rgb(0xf87171)
                                    } else {
                                        rgb(0x94a3b8)
                                    };
                                    let kind_txt = if a.is_proxy {
                                        s.adapter_proxy_excluded
                                    } else {
                                        s.adapter_kind_label(a.kind_enum)
                                    };
                                    let ip = a.ipv4.clone();
                                    let aname = a.name.clone();
                                    let can_bind = a.is_up && !a.is_proxy && !a.is_selected;
                                    div()
                                        .id(("ad-row", idx))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .p(px(6.0))
                                        .rounded(px(5.0))
                                        .bg(rgb(0x111a29))
                                        .border_1()
                                        .border_color(rgb(0x1e2c40))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                v.open_menu = None;
                                                v.context_menu = Some(FloatingContextMenu {
                                                    pos: ev.position,
                                                    kind: ContextMenuKind::Adapter {
                                                        adapter_name: aname.clone(),
                                                    },
                                                });
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .child(format!(
                                                            "{}{}",
                                                            if a.is_selected { "★ " } else { "" },
                                                            a.name
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(badge_col)
                                                        .child(kind_txt),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x94a3b8))
                                                        .child(format!(
                                                            "{}/{} | MTU {} | {}",
                                                            a.ipv4,
                                                            a.prefix_len,
                                                            a.mtu,
                                                            if a.is_up {
                                                                s.adapter_up
                                                            } else {
                                                                s.adapter_down
                                                            }
                                                        )),
                                                )
                                                .when(can_bind, |el| {
                                                    el.child(
                                                        btn(
                                                            s.bind,
                                                            SharedString::from(format!(
                                                                "btn-bind-{idx}"
                                                            )),
                                                        )
                                                        .on_click(cx.listener(move |v, _, _, _| {
                                                            let _ = v.cmd_tx.send(
                                                                DaemonCmd::SelectBindAdapter(
                                                                    ip.clone(),
                                                                ),
                                                            );
                                                        })),
                                                    )
                                                }),
                                        )
                                })),
                        )
                        .when(!self.route_diag_summary.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(if self.route_has_hijack {
                                        rgb(0xf87171)
                                    } else {
                                        rgb(0x86efac)
                                    })
                                    .child(self.route_diag_summary.clone()),
                            )
                        })
                        .when(!self.route_diag_json.is_empty(), |el| {
                            let snippet = self.route_diag_json.clone();
                            el.child(btn(s.copy_snippet, "btn-copy-sb").on_click(cx.listener(
                                move |v, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        snippet.clone(),
                                    ));
                                    v.action_banner = v.strings().text_copied.into();
                                    cx.notify();
                                },
                            )))
                        })
                        .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(0x38bdf8))
                                .child(s.version_header),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .child(format!(
                                    "{}: GPUI 0.3 · v{} ({})",
                                    s.gui_version_label, UI_BUILD_VERSION, UI_GIT_SHA
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(0x86efac))
                                .child(format!(
                                    "{}: {}",
                                    s.core_version_label,
                                    self.connected_version
                                        .as_deref()
                                        .map(|v| format!("wireloomd v{v}"))
                                        .unwrap_or_else(|| s.not_connected.to_string())
                                )),
                        )
                        .child(btn(s.about_copy_version, "btn-copy-ver").on_click(cx.listener(
                            |v, _, _, cx| {
                                let st = v.strings();
                                let core_v = v
                                    .connected_version
                                    .as_deref()
                                    .unwrap_or(st.not_connected);
                                cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                    "WireLoom GPUI 0.3 v{} ({}) | wireloomd {}",
                                    UI_BUILD_VERSION, UI_GIT_SHA, core_v
                                )));
                                v.action_banner = st.version_copied.into();
                                cx.notify();
                            },
                        )))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(0x94a3b8))
                                .child(s.settings_notifications_note),
                        )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(theme.text_muted_rgb))
                                        .child(s.settings_shortcuts_note),
                                ),
                        )
                        .child(Scrollbar::vertical(
                            "settings-scrollbar",
                            &self.settings_scrollbar_state,
                            &self.settings_scroll_handle,
                            theme,
                        ))
                }
            };

            daily_row = daily_row.child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(380.0))
                    .h_full()
                    .child(center_stage),
            );

            // 3. Right Inspector Drawer (Scrollable! Hidden in full-width Settings/Files mode!)
            if !self.ui_state.right_pane_collapsed && !is_full_pane {
                let rw = self
                    .ui_state
                    .right_pane_width
                    .clamp(MIN_RIGHT_PANE_WIDTH, MAX_RIGHT_PANE_WIDTH);
                let screen_mode = if self.screen_sharing {
                    s.screen_sharing
                } else if self.screen_watching {
                    s.screen_watching
                } else {
                    s.screen_idle
                };
                let screen_info_str = if self.screen_codec.is_empty() {
                    screen_mode.to_string()
                } else {
                    format!(
                        "{screen_mode} | {} | MTU {} | ZC:{}",
                        self.screen_codec,
                        self.screen_mtu,
                        if self.screen_zero_copy { "ON" } else { "OFF" }
                    )
                };
                let tgt_name = self
                    .share_target_peer
                    .as_ref()
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(s.target_all_peers)
                    .to_string();

                let right_sp_active = matches!(
                    self.active_splitter,
                    Some(ActiveSplitter {
                        kind: SplitterKind::DailyRight,
                        ..
                    })
                );
                let right_splitter = div()
                    .id("split-right")
                    .w(px(6.0))
                    .h_full()
                    .flex_shrink_0()
                    .rounded(px(3.0))
                    .bg(if right_sp_active {
                        rgb(theme.accent_rgb)
                    } else {
                        rgb(theme.border_rgb)
                    })
                    .cursor(CursorStyle::ResizeLeftRight)
                    .hover(move |st| st.bg(rgb(theme.accent_rgb)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                v.ui_state.right_pane_width = DEFAULT_RIGHT_PANE_WIDTH;
                                v.persist_ui_state();
                                cx.notify();
                                return;
                            }
                            v.active_splitter = Some(ActiveSplitter {
                                kind: SplitterKind::DailyRight,
                                start_coord: ev.position.x.into(),
                                initial_val: v.ui_state.right_pane_width,
                                container_extent: 0.0,
                            });
                        }),
                    );

                let right_inspector = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .w(px(rw))
                    .flex_shrink_0()
                    .h_full()
                    .bg(rgb(theme.bg_l1_rgb))
                    .child(
                        div()
                            .id("inspector-scroll")
                            .track_scroll(&self.inspector_scroll_handle)
                            .flex()
                            .flex_col()
                            .size_full()
                            .overflow_y_scroll()
                            .pl(px(10.0))
                            .pr(px(14.0))
                            .py(px(10.0))
                            .gap(px(8.0))
                    .child(div().text_size(px(12.5)).child(s.voice_header))
                    .child(div().text_size(px(11.0)).text_color(rgb(0x86efac)).child(
                        format!(
                            "{}: {} | {}: {}",
                            s.voice_state_prefix,
                            if self.voice_active { s.voice_in_room } else { s.voice_off },
                            s.mic_prefix,
                            if self.voice_muted { s.mic_muted } else { s.mic_live }
                        ),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .child(format!("{}: {:.0}%", s.master_volume, self.voice_master_vol * 100.0)),
                            )
                            .child(btn("-", "pm-vol-m").on_click(cx.listener(|v, _, _, cx| {
                                let next = ((v.voice_master_vol - 0.05).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                v.voice_master_vol = next;
                                v.ui_state.voice_master_volume = next;
                                v.persist_ui_state();
                                v.send_voice("set_master_volume", false, next, v.voice_vad_db, String::new(), Vec::new());
                                cx.notify();
                            })))
                            .child(btn("+", "pm-vol-p").on_click(cx.listener(|v, _, _, cx| {
                                let next = ((v.voice_master_vol + 0.05).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                v.voice_master_vol = next;
                                v.ui_state.voice_master_volume = next;
                                v.persist_ui_state();
                                v.send_voice("set_master_volume", false, next, v.voice_vad_db, String::new(), Vec::new());
                                cx.notify();
                            })))
                            .child(
                                btn(
                                    if self.voice_ptt_mode {
                                        format!("● {}", s.ptt_mode)
                                    } else {
                                        s.ptt_mode.to_string()
                                    },
                                    "pm-ptt",
                                )
                                .on_click(cx.listener(|v, _, _, cx| {
                                    let next = !v.voice_ptt_mode;
                                    v.voice_ptt_mode = next;
                                    v.send_voice("set_ptt_mode", next, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .child(format!("{}: {:.0} dB", s.vad_threshold, self.voice_vad_db)),
                            )
                            .child(btn("-", "pm-vad-m").on_click(cx.listener(|v, _, _, cx| {
                                let next = (v.voice_vad_db - 5.0).clamp(-80.0, -10.0);
                                v.voice_vad_db = next;
                                v.ui_state.voice_vad_threshold_db = next;
                                v.persist_ui_state();
                                v.send_voice("set_vad_threshold", false, v.voice_master_vol, next, String::new(), Vec::new());
                                cx.notify();
                            })))
                            .child(btn("+", "pm-vad-p").on_click(cx.listener(|v, _, _, cx| {
                                let next = (v.voice_vad_db + 5.0).clamp(-80.0, -10.0);
                                v.voice_vad_db = next;
                                v.ui_state.voice_vad_threshold_db = next;
                                v.persist_ui_state();
                                v.send_voice("set_vad_threshold", false, v.voice_master_vol, next, String::new(), Vec::new());
                                cx.notify();
                            })))
                            // TRUE press-down / release / mouse-up-out PTT Hold!
                            .when(self.voice_ptt_mode, |el| {
                                el.child(
                                    btn(
                                        if self.voice_ptt_pressed {
                                            format!("● {}", s.ptt_hold)
                                        } else {
                                            s.ptt_hold.to_string()
                                        },
                                        "pm-ptt-hold",
                                    )
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| {
                                            v.voice_ptt_pressed = true;
                                            v.send_voice("set_ptt_pressed", true, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| {
                                            if v.voice_ptt_pressed {
                                                v.voice_ptt_pressed = false;
                                                v.send_voice("set_ptt_pressed", false, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        cx.listener(|v, _, _, cx| {
                                            if v.voice_ptt_pressed {
                                                v.voice_ptt_pressed = false;
                                                v.send_voice("set_ptt_pressed", false, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                                                cx.notify();
                                            }
                                        }),
                                    ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(3.0))
                            .children(
                                [
                                    ("voip_32k", "32k"),
                                    ("voip_64k", "64k"),
                                    ("music_128k", "128k"),
                                    ("music_256k", "256k"),
                                    ("studio_510k", "510k"),
                                    ("pcm_16", "PCM16"),
                                    ("pcm_24", "PCM24"),
                                ]
                                .into_iter()
                                .map(|(code, lbl)| {
                                    let txt = if self.voice_quality == code {
                                        format!("[{lbl}]")
                                    } else {
                                        lbl.to_string()
                                    };
                                    let id = SharedString::from(format!("pm-q-{code}"));
                                    let preset = code.to_string();
                                    btn(txt, id).on_click(cx.listener(move |v, _, _, cx| {
                                        v.voice_quality = preset.clone();
                                        v.ui_state.voice_quality_preset = preset.clone();
                                        v.persist_ui_state();
                                        v.send_voice("set_quality", false, v.voice_master_vol, v.voice_vad_db, preset.clone(), Vec::new());
                                        cx.notify();
                                    }))
                                }),
                            ),
                    )
                    .child(div().text_size(px(11.0)).text_color(rgb(0x94a3b8)).child(s.peer_mix_header))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .when(self.peers.iter().all(|p| p.is_self), |el| {
                                el.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(0x64748b))
                                        .child(s.peer_mix_empty),
                                )
                            })
                            .children(
                                self.peers
                                    .iter()
                                    .filter(|p| !p.is_self)
                                    .cloned()
                                    .enumerate()
                                    .map(|(idx, p)| {
                                        let (vol, muted) =
                                            self.peer_mix.get(&p.node_id).copied().unwrap_or((1.0, false));
                                        let n1 = p.node_id.clone();
                                        let n2 = p.node_id.clone();
                                        let n3 = p.node_id.clone();
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_size(px(11.0))
                                                    .child(p.display_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(3.0))
                                                    .child(btn("-", SharedString::from(format!("pmix-d-{idx}"))).on_click(cx.listener(move |v, _, _, cx| {
                                                        let cur = v.peer_mix.get(&n1).copied().unwrap_or((1.0, false));
                                                        let nv = ((cur.0 - 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                                        v.peer_mix.insert(n1.clone(), (nv, cur.1));
                                                        v.send_voice("set_peer_mix", cur.1, nv, v.voice_vad_db, String::new(), n1.clone());
                                                        cx.notify();
                                                    })))
                                                    .child(div().text_size(px(10.5)).child(format!("{:.0}%", vol * 100.0)))
                                                    .child(btn("+", SharedString::from(format!("pmix-u-{idx}"))).on_click(cx.listener(move |v, _, _, cx| {
                                                        let cur = v.peer_mix.get(&n2).copied().unwrap_or((1.0, false));
                                                        let nv = ((cur.0 + 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                                        v.peer_mix.insert(n2.clone(), (nv, cur.1));
                                                        v.send_voice("set_peer_mix", cur.1, nv, v.voice_vad_db, String::new(), n2.clone());
                                                        cx.notify();
                                                    })))
                                                    .child(btn(if muted { "🔇" } else { "🔊" }, SharedString::from(format!("pmix-m-{idx}"))).on_click(cx.listener(move |v, _, _, cx| {
                                                        let cur = v.peer_mix.get(&n3).copied().unwrap_or((1.0, false));
                                                        let nm = !cur.1;
                                                        v.peer_mix.insert(n3.clone(), (cur.0, nm));
                                                        v.send_voice("set_peer_mix", nm, cur.0, v.voice_vad_db, String::new(), n3.clone());
                                                        cx.notify();
                                                    }))),
                                            )
                                    }),
                            ),
                    )
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(div().text_size(px(12.5)).child(s.screen_header))
                    .child(div().text_size(px(11.0)).text_color(rgb(0xa5f3fc)).child(screen_info_str))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(10.5))
                                    .text_color(rgb(0x94a3b8))
                                    .child(format!("{}: {tgt_name}", s.target_prefix)),
                            )
                            .child(btn(s.switch_target, "pm-tgt").on_click(cx.listener(
                                |v, _, _, cx| {
                                    v.cycle_screen_target();
                                    cx.notify();
                                },
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children([10u32, 25, 50, 80].into_iter().map(|val| {
                                btn(
                                    if cur_br == val {
                                        format!("[{val}M]")
                                    } else {
                                        format!("{val}M")
                                    },
                                    SharedString::from(format!("br-{val}")),
                                )
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.share_bitrate_mbps = val;
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .children([60u32, 120].into_iter().map(|val| {
                                btn(
                                    if cur_fps == val {
                                        format!("[{val}fps]")
                                    } else {
                                        format!("{val}fps")
                                    },
                                    SharedString::from(format!("fps-{val}")),
                                )
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.share_fps = val;
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .child(btn(s.share_portal, "pm-portal").on_click(cx.listener(
                                |v, _, _, _| v.send_screen("start_share_portal", None),
                            )))
                            .child(btn(s.share_test, "pm-test").on_click(cx.listener(
                                |v, _, _, _| v.send_screen("start_share_test", None),
                            )))
                            .child(btn(s.request_pli, "pm-pli").on_click(cx.listener(
                                |v, _, _, _| v.send_screen("pli", None),
                            ))),
                    )
                    )
                    .child(Scrollbar::vertical(
                        "inspector-scrollbar",
                        &self.inspector_scrollbar_state,
                        &self.inspector_scroll_handle,
                        theme,
                    ));

                daily_row = daily_row.child(right_splitter).child(right_inspector);
            }

            daily_row
        };

        // =========================================================================
        // 4. FIXED 42px BOTTOM MEDIA BAR (Unique P0 Media Controls!)
        // =========================================================================
        let bottom_bar = div()
            .flex()
            .flex_row()
            .justify_between()
            .items_center()
            .h(px(42.0))
            .px(px(10.0))
            .gap(px(8.0))
            .bg(rgb(theme.bg_l0_rgb))
            .border_t_1()
            .border_color(rgba(0xffffff12))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_shrink_0()
                    .gap(px(5.0))
                    .child(
                        btn_stateful(
                            if self.voice_active {
                                format!("● {}", s.leave_voice)
                            } else {
                                s.join_voice.to_string()
                            },
                            "btn-vj",
                            if self.voice_active { theme.accent_rgb } else { theme.bg_l3_rgb },
                            if self.voice_active { theme.accent_border_rgb } else { theme.border_rgb },
                            if self.voice_active { theme.accent_fg_rgb } else { theme.badge_text_rgb },
                            if self.voice_active { theme.accent_hover_rgb } else { theme.bg_l3_hover_rgb },
                        )
                        .on_click(cx.listener(|v, _, _, _| {
                            v.send_voice("toggle_join", false, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                        })),
                    )
                    .child(
                        btn_stateful(
                            if self.voice_muted {
                                format!("🔇 {}", s.unmute)
                            } else {
                                s.mute.to_string()
                            },
                            "btn-vm",
                            if self.voice_muted { theme.accent_rgb } else { theme.bg_l3_rgb },
                            if self.voice_muted { theme.accent_border_rgb } else { theme.border_rgb },
                            if self.voice_muted { theme.accent_fg_rgb } else { theme.badge_text_rgb },
                            if self.voice_muted { theme.accent_hover_rgb } else { theme.bg_l3_hover_rgb },
                        )
                        .on_click(cx.listener(|v, _, _, _| {
                            v.send_voice("toggle_mute", false, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                        })),
                    )
                    .child(
                        btn_stateful(
                            if self.voice_deafened {
                                format!("🔇 {}", s.undeafen)
                            } else {
                                s.deafen.to_string()
                            },
                            "btn-vd",
                            if self.voice_deafened { theme.accent_rgb } else { theme.bg_l3_rgb },
                            if self.voice_deafened { theme.accent_border_rgb } else { theme.border_rgb },
                            if self.voice_deafened { theme.accent_fg_rgb } else { theme.badge_text_rgb },
                            if self.voice_deafened { theme.accent_hover_rgb } else { theme.bg_l3_hover_rgb },
                        )
                        .on_click(cx.listener(|v, _, _, _| {
                            v.send_voice("toggle_deafen", false, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                        })),
                    )
                    .child(
                        btn_stateful(
                            if self.screen_sharing {
                                format!("■ {}", s.stop_share_short)
                            } else {
                                s.start_share_short.to_string()
                            },
                            "btn-ss",
                            if self.screen_sharing { theme.accent_rgb } else { theme.bg_l3_rgb },
                            if self.screen_sharing { theme.accent_border_rgb } else { theme.border_rgb },
                            if self.screen_sharing { theme.accent_fg_rgb } else { theme.badge_text_rgb },
                            if self.screen_sharing { theme.accent_hover_rgb } else { theme.bg_l3_hover_rgb },
                        )
                        .on_click(cx.listener(|v, _, _, _| v.send_screen("toggle_share", None))),
                    )
                    .child(
                        btn_stateful(
                            if self.screen_watching {
                                format!("■ {}", s.stop_watching)
                            } else {
                                s.watch_viewer.to_string()
                            },
                            "btn-sw",
                            if self.screen_watching { theme.accent_rgb } else { theme.bg_l3_rgb },
                            if self.screen_watching { theme.accent_border_rgb } else { theme.border_rgb },
                            if self.screen_watching { theme.accent_fg_rgb } else { theme.badge_text_rgb },
                            if self.screen_watching { theme.accent_hover_rgb } else { theme.bg_l3_hover_rgb },
                        )
                        .on_click(cx.listener(|v, _, _, _| v.send_screen("toggle_watch", None))),
                    )
                    .child(div().w(px(1.0)).h(px(20.0)).bg(rgb(theme.border_rgb)))
                    .child(
                        btn_stateful(
                            format!("{} ▾", s.menu_voice),
                            "trig-voice-menu",
                            if self.open_menu == Some(OpenMenu::Voice) { theme.badge_bg_rgb } else { theme.bg_l3_rgb },
                            theme.border_rgb,
                            theme.badge_text_rgb,
                            theme.bg_l3_hover_rgb,
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.context_menu = None;
                            v.open_menu = if v.open_menu == Some(OpenMenu::Voice) {
                                None
                            } else {
                                Some(OpenMenu::Voice)
                            };
                            cx.notify();
                        })),
                    )
                    .child(
                        btn_stateful(
                            format!("{} ▾", s.menu_screen),
                            "trig-screen-menu",
                            if self.open_menu == Some(OpenMenu::Screen) { theme.badge_bg_rgb } else { theme.bg_l3_rgb },
                            theme.border_rgb,
                            theme.badge_text_rgb,
                            theme.bg_l3_hover_rgb,
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.context_menu = None;
                            v.open_menu = if v.open_menu == Some(OpenMenu::Screen) {
                                None
                            } else {
                                Some(OpenMenu::Screen)
                            };
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(if !self.action_banner.is_empty() {
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(rgb(0xfde047))
                            .child(self.action_banner.clone())
                    } else {
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(rgb(0x86efac))
                            .child(telemetry_text)
                    }),
            );

        root = root
            .child(top_bar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(nav_rail)
                    .child(workspace_body),
            )
            .child(bottom_bar);

        // =========================================================================
        // 5. FLOATING OVERLAYS: 6 Secondary/Overflow Menus, 5 Context Menus, Modals!
        // =========================================================================
        if let Some(menu) = self.open_menu {
            let mut panel = div()
                .id("open-menu-panel")
                .occlude()
                .flex()
                .flex_col()
                .w(px(240.0))
                .max_h(px((log_h - 120.0).max(220.0)))
                .overflow_y_scroll()
                .p(px(6.0))
                .gap(px(3.0))
                .rounded(px(8.0))
                .bg(rgb(theme.bg_l3_rgb))
                .border_1()
                .border_color(rgba(0xffffff22))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            let div_sep = || div().h(px(1.0)).w_full().my(px(2.0)).bg(rgba(0xffffff14));

            match menu {
                OpenMenu::Cluster => {
                    panel = panel
                        .child(menu_item(s.dial, "m-cl-dial", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::ReconnectPeers);
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.add_peer, "m-cl-add", false).on_click(cx.listener(
                            |v, _, win, cx| {
                                let st = v.strings();
                                v.open_prompt(
                                    st.add_peer,
                                    st.add_peer_hint,
                                    "",
                                    PromptKind::AddPeer,
                                    win,
                                    cx,
                                );
                            },
                        )))
                        .child(menu_item(s.refresh, "m-cl-ref", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                    channel_id: v.active_channel.clone(),
                                    search_query: v.search_input.read(cx).text().to_string(),
                                    refresh_adapters: false,
                                });
                                cx.notify();
                            },
                        )))
                        .child(div_sep())
                        .child(menu_item(s.new_invite, "m-cl-inv", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::CreateInvite);
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.copy_invite, "m-cl-cp", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                if !v.last_invite.is_empty() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        v.last_invite.to_string(),
                                    ));
                                    v.action_banner = v.strings().invite_copied.into();
                                }
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.join, "m-cl-join", false).on_click(cx.listener(
                            |v, _, win, cx| {
                                let st = v.strings();
                                v.open_prompt(
                                    st.join,
                                    st.invite_paste_placeholder,
                                    "",
                                    PromptKind::JoinCluster,
                                    win,
                                    cx,
                                );
                            },
                        )))
                        .child(div_sep())
                        .child(menu_item(s.init_cluster, "m-cl-init", true).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.confirm_dialog = Some(ConfirmKind::InitCluster);
                                cx.notify();
                            }),
                        ));
                }
                OpenMenu::Voice => {
                    panel = panel
                        .child(
                            menu_item(
                                if self.voice_ptt_mode {
                                    format!("● {}", s.ptt_mode)
                                } else {
                                    s.ptt_mode.to_string()
                                },
                                "m-v-ptt",
                                false,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                let next = !v.voice_ptt_mode;
                                v.voice_ptt_mode = next;
                                v.send_voice("set_ptt_mode", next, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                                cx.notify();
                            })),
                        )
                        .child(menu_item(s.toggle_right_pane, "m-v-insp", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.ui_state.right_pane_collapsed = false;
                                v.persist_ui_state();
                                if v.workspace == ActiveWorkspace::Forza {
                                    v.set_workspace(ActiveWorkspace::Chat, cx);
                                } else {
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(div_sep())
                        .child(menu_item(s.sync_voice_state, "m-v-sync", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.send_voice("status", false, v.voice_master_vol, v.voice_vad_db, String::new(), Vec::new());
                                cx.notify();
                            }),
                        ));
                }
                OpenMenu::Screen => {
                    panel = panel
                        .child(menu_item(s.switch_target, "m-s-tgt", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.cycle_screen_target();
                                cx.notify();
                            }),
                        ))
                        .child(div_sep())
                        .child(menu_item(s.share_portal, "m-s-portal", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.send_screen("start_share_portal", None);
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(s.share_test, "m-s-test", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                v.send_screen("start_share_test", None);
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.request_pli, "m-s-pli", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                v.send_screen("pli", None);
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.sync_screen_state, "m-s-sync", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.send_screen("status", None);
                                cx.notify();
                            }),
                        ));
                }
                OpenMenu::Forza => {
                    let hz_cur = self.forza.demo_hz;
                    panel = panel
                        .child(menu_item(s.forza_demo_single, "m-fz-d1", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "start_demo".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(s.forza_demo_dual, "m-fz-d2", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.forza.dual_pk_mode = true;
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "start_demo_dual".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(s.forza_demo_stop, "m-fz-stop", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "stop_demo".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(3.0))
                                .px(px(4.0))
                                .children([60u32, 120, 144, 240].into_iter().map(|hz| {
                                    btn(
                                        if hz_cur == hz {
                                            format!("[{hz}]")
                                        } else {
                                            format!("{hz}")
                                        },
                                        SharedString::from(format!("m-fz-hz-{hz}")),
                                    )
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.forza.demo_hz = hz;
                                        let act = if v.forza.demo_active && v.forza.demo_dual {
                                            "start_demo_dual"
                                        } else {
                                            "start_demo"
                                        };
                                        let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                            action: act.into(),
                                            demo_hz: hz,
                                            game_profile: String::new(),
                                            use_imperial: None,
                                            recording: None,
                                            auto_reset: None,
                                            primary_driver_id: String::new(),
                                            secondary_driver_id: String::new(),
                                            car_ordinal: 0,
                                            custom_name: String::new(),
                                            channel_id: v.active_channel.clone(),
                                            udp_ports: vec![],
                                        });
                                        cx.notify();
                                    }))
                                })),
                        )
                        .child(div_sep())
                        .child(menu_item(s.forza_drivers_select, "m-fz-drv", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let list = v
                                    .forza
                                    .active_drivers()
                                    .iter()
                                    .map(|d| format!("{} ({})", d.driver_id, d.display_name))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let init = {
                                    let p = v.forza.primary_driver_id();
                                    let sec = v.forza.secondary_driver_id();
                                    if sec.is_empty() { p } else { format!("{p}, {sec}") }
                                };
                                let st = v.strings();
                                v.open_prompt(
                                    st.forza_drivers_select,
                                    if list.is_empty() {
                                        "primary_id, secondary_id".to_string()
                                    } else {
                                        list
                                    },
                                    init,
                                    PromptKind::ForzaSelectDrivers,
                                    win,
                                    cx,
                                );
                            }),
                        ))
                        .child(
                            menu_item(
                                if self.forza.auto_follow {
                                    format!("● {}", s.forza_auto_follow)
                                } else {
                                    s.forza_auto_follow.to_string()
                                },
                                "m-fz-af",
                                false,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.forza.auto_follow = !v.forza.auto_follow;
                                cx.notify();
                            })),
                        )
                        .child(menu_item(s.forza_swap_pk, "m-fz-swap", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let p = v.forza.primary_driver_id();
                                let sec = v.forza.secondary_driver_id();
                                if !p.is_empty() && !sec.is_empty() {
                                    let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                        action: "select_drivers".into(),
                                        demo_hz: v.forza.demo_hz,
                                        game_profile: String::new(),
                                        use_imperial: None,
                                        recording: None,
                                        auto_reset: None,
                                        primary_driver_id: sec,
                                        secondary_driver_id: p,
                                        car_ordinal: 0,
                                        custom_name: String::new(),
                                        channel_id: v.active_channel.clone(),
                                        udp_ports: vec![],
                                    });
                                }
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(s.forza_edit_driver, "m-fz-alias", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let pid = v.forza.primary_driver_id();
                                if !pid.is_empty() {
                                    let cur = v.forza.primary.name_str().to_string();
                                    let st = v.strings();
                                    v.open_prompt(
                                        st.forza_edit_driver,
                                        pid.clone(),
                                        cur,
                                        PromptKind::ForzaDriverAlias { driver_id: pid },
                                        win,
                                        cx,
                                    );
                                }
                            }),
                        ))
                        .child(div_sep())
                        .child(
                            menu_item(
                                format!(
                                    "{}: {}",
                                    s.forza_profile_label,
                                    self.forza_game_profile.to_ascii_uppercase()
                                ),
                                "m-fz-prof",
                                false,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                let order = ["auto", "fh6", "fh5", "fh4", "fm"];
                                let idx = order
                                    .iter()
                                    .position(|&p| p.eq_ignore_ascii_case(&v.forza_game_profile))
                                    .unwrap_or(0);
                                let next = order[(idx + 1) % order.len()].to_string();
                                v.forza_game_profile = next.clone();
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "set_options".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: next,
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            })),
                        )
                        .child(
                            menu_item(
                                if self.forza.use_imperial {
                                    s.forza_units_imperial
                                } else {
                                    s.forza_units_metric
                                },
                                "m-fz-unit",
                                false,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "set_options".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: Some(!v.forza.use_imperial),
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            })),
                        )
                        .child(
                            menu_item(
                                if self.forza.recording {
                                    s.forza_csv_stop
                                } else {
                                    s.forza_csv_record
                                },
                                "m-fz-rec",
                                false,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "set_options".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: Some(!v.forza.recording),
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            })),
                        )
                        .child(
                            div().flex().flex_row().gap(px(3.0)).px(px(4.0)).children(
                                [
                                    (ForzaPanelMode::Split, s.forza_panel_split),
                                    (ForzaPanelMode::Map, s.forza_panel_map),
                                    (ForzaPanelMode::Chart, s.forza_panel_chart),
                                    (ForzaPanelMode::Pro, s.forza_panel_pro),
                                ]
                                .into_iter()
                                .map(|(mode, lbl)| {
                                    btn(
                                        if self.forza.panel_mode == mode {
                                            format!("[{lbl}]")
                                        } else {
                                            lbl.to_string()
                                        },
                                        SharedString::from(format!("m-fz-pm-{}", mode as u8)),
                                    )
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.forza.panel_mode = mode;
                                        v.forza.rebuild_cached_frame();
                                        cx.notify();
                                    }))
                                }),
                            ),
                        )
                        .child(menu_item(s.forza_hud_config, "m-fz-hudcfg", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let cur = format!(
                                    "{}, {:.2}, {}, {}",
                                    v.ui_state.forza_hud_layout,
                                    v.ui_state.forza_hud_opacity,
                                    if v.ui_state.forza_hud_locked {
                                        "locked"
                                    } else {
                                        "unlocked"
                                    },
                                    if v.ui_state.forza_hud_show_minimap {
                                        "map"
                                    } else {
                                        "nomap"
                                    }
                                );
                                let st = v.strings();
                                v.open_prompt(
                                    st.forza_hud_config,
                                    "standard|compact|dual, 0.25..1.0, locked|unlocked, map|nomap [, reset]",
                                    cur,
                                    PromptKind::ForzaHudConfig,
                                    win,
                                    cx,
                                );
                            }),
                        ))
                        .child(menu_item(s.forza_hud_reset_pos, "m-fz-hudreset", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                spawn_forza_hud_process_with_options(&ForzaHudLaunchOptions {
                                    shm_path: v.forza.shm_path.as_deref(),
                                    layout: &v.ui_state.forza_hud_layout,
                                    opacity: v.ui_state.forza_hud_opacity,
                                    locked: v.ui_state.forza_hud_locked,
                                    show_minimap: v.ui_state.forza_hud_show_minimap,
                                    reset_position: true,
                                });
                                cx.notify();
                            }),
                        ))
                        .child(div_sep())
                        .child(menu_item(s.forza_udp_ports_label, "m-fz-ports", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let cur = v
                                    .forza_udp_ports
                                    .iter()
                                    .map(|p| p.to_string())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                let st = v.strings();
                                v.open_prompt(
                                    st.forza_udp_ports_label,
                                    "5300, 5555",
                                    cur,
                                    PromptKind::ForzaUdpPorts,
                                    win,
                                    cx,
                                );
                            }),
                        ))
                        .child(menu_item(s.forza_edit_car, "m-fz-car", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let ord = v.forza.primary_car_ordinal();
                                if ord != 0 {
                                    let cur = v.forza.primary.car_name_str().to_string();
                                    let st = v.strings();
                                    v.open_prompt(
                                        st.forza_edit_car,
                                        format!("Car Ordinal #{ord}"),
                                        cur,
                                        PromptKind::ForzaCarName { car_ordinal: ord },
                                        win,
                                        cx,
                                    );
                                }
                            }),
                        ))
                        .child(menu_item(s.forza_sync_state, "m-fz-sync", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                    action: "get_state".into(),
                                    demo_hz: v.forza.demo_hz,
                                    game_profile: String::new(),
                                    use_imperial: None,
                                    recording: None,
                                    auto_reset: None,
                                    primary_driver_id: String::new(),
                                    secondary_driver_id: String::new(),
                                    car_ordinal: 0,
                                    custom_name: String::new(),
                                    channel_id: v.active_channel.clone(),
                                    udp_ports: vec![],
                                });
                                cx.notify();
                            }),
                        ))
                        .child(div_sep())
                        .child(menu_item(s.forza_reset_stats, "m-fz-rst", true).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.confirm_dialog = Some(ConfirmKind::ResetForzaStats);
                                cx.notify();
                            }),
                        ));
                }
                OpenMenu::More => {
                    panel = panel
                        .child(menu_item(s.display_name_label, "mo-name", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let cur = v.local_display_name.clone();
                                let st = v.strings();
                                v.open_prompt(
                                    st.display_name_label,
                                    st.display_name_placeholder,
                                    cur,
                                    PromptKind::EditDisplayName,
                                    win,
                                    cx,
                                );
                            }),
                        ))
                        .child(menu_item(s.language_label, "mo-lang", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let next = match v.ui_state.language {
                                    LanguagePref::Auto => LanguagePref::EnUs,
                                    LanguagePref::EnUs => LanguagePref::ZhHans,
                                    LanguagePref::ZhHans => LanguagePref::Auto,
                                };
                                v.set_language(next, cx);
                            }),
                        ))
                        .child(menu_item(s.reset_layout, "mo-rst-lay", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                v.ui_state.reset_layout();
                                v.persist_ui_state();
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(s.settings_header, "mo-set", false).on_click(
                            cx.listener(|v, _, _, cx| v.set_workspace(ActiveWorkspace::Settings, cx)),
                        ))
                        .child(menu_item(s.about_copy_version, "mo-ver", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let st = v.strings();
                                let core_v = v
                                    .connected_version
                                    .as_deref()
                                    .unwrap_or(st.not_connected);
                                cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                    "WireLoom GPUI 0.3 v{} ({}) | wireloomd {}",
                                    UI_BUILD_VERSION, UI_GIT_SHA, core_v
                                )));
                                v.action_banner = st.version_copied.into();
                                cx.notify();
                            }),
                        ))
                        .child(div_sep())
                        .child(menu_item(s.network_header, "mo-ad", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                    channel_id: v.active_channel.clone(),
                                    search_query: v.search_input.read(cx).text().to_string(),
                                    refresh_adapters: true,
                                });
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.auto_bind, "mo-ab", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v
                                    .cmd_tx
                                    .send(DaemonCmd::SelectBindAdapter(String::new()));
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.update_endpoints, "mo-ep", false).on_click(
                            cx.listener(|v, _, win, cx| {
                                let st = v.strings();
                                v.open_prompt(
                                    st.update_endpoints,
                                    st.update_endpoints_hint,
                                    "",
                                    PromptKind::UpdateEndpoints,
                                    win,
                                    cx,
                                );
                            }),
                        ))
                        .child(menu_item(s.diagnose_routes, "mo-diag", false).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::DiagnoseRoutes);
                                cx.notify();
                            }),
                        ))
                        .when(!self.route_diag_json.is_empty(), |el| {
                            let snip = self.route_diag_json.clone();
                            el.child(menu_item(s.copy_snippet, "mo-sb", false).on_click(
                                cx.listener(move |v, _, _, cx| {
                                    v.open_menu = None;
                                    cx.write_to_clipboard(ClipboardItem::new_string(snip.clone()));
                                    v.action_banner = v.strings().text_copied.into();
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(
                            menu_item(format!("{} (F5)", s.refresh), "mo-ref", false).on_click(
                                cx.listener(|v, _, _, cx| {
                                    v.open_menu = None;
                                    let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                        channel_id: v.active_channel.clone(),
                                        search_query: v.search_input.read(cx).text().to_string(),
                                        refresh_adapters: false,
                                    });
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(div_sep())
                        .child(menu_item(s.reconnect, "mo-reconn", false).on_click(cx.listener(
                            |v, _, _, cx| {
                                v.open_menu = None;
                                let _ = v.cmd_tx.send(DaemonCmd::Reconnect);
                                cx.notify();
                            },
                        )));
                }
            }

            let positioned = match menu {
                OpenMenu::Voice => panel.absolute().left(px(340.0)).bottom(px(48.0)),
                OpenMenu::Screen => panel.absolute().left(px(410.0)).bottom(px(48.0)),
                OpenMenu::Forza => panel.absolute().left(px(420.0)).top(px(100.0)),
                OpenMenu::Cluster => panel.absolute().right(px(190.0)).top(px(44.0)),
                OpenMenu::More => panel.absolute().right(px(120.0)).top(px(46.0)),
            };

            root = root.child(
                div()
                    .id("menu-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            v.open_menu = None;
                            cx.notify();
                        }),
                    )
                    .child(positioned),
            );
        }

        // Coordinate-Anchored Floating Context Menu (Works in BOTH Daily & Forza modes!)
        if let Some(ctx) = self.context_menu.clone() {
            let mx: f32 = ctx.pos.x.into();
            let my: f32 = ctx.pos.y.into();
            let left_px = mx.clamp(8.0, (log_w - 230.0).max(8.0));
            let top_px = my.clamp(8.0, (log_h - 260.0).max(8.0));
            let div_sep = || div().h(px(1.0)).w_full().my(px(2.0)).bg(rgb(0x283548));

            let mut menu_box = div()
                .occlude()
                .absolute()
                .left(px(left_px))
                .top(px(top_px))
                .w(px(244.0))
                .flex()
                .flex_col()
                .p(px(6.0))
                .gap(px(2.0))
                .rounded(px(8.0))
                .bg(rgb(theme.bg_l3_rgb))
                .border_1()
                .border_color(rgba(0xffffff22))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            match ctx.kind {
                ContextMenuKind::Channel { channel_id, name } => {
                    let is_default = channel_id == "general";
                    let cid_old = channel_id.clone();
                    let cid_ref = channel_id.clone();
                    let cid_ren = channel_id.clone();
                    let cname_ren = name.clone();
                    let cid_del = channel_id.clone();
                    let cname_del = name.clone();
                    menu_box = menu_box
                        .child(menu_item(s.load_older_messages, "ctx-ch-old", false).on_click(
                            cx.listener(move |v, _, _, cx| {
                                v.context_menu = None;
                                v.channel_manage_expanded = false;
                                if cid_old != v.active_channel {
                                    v.save_scroll_state();
                                    v.active_channel = cid_old.clone();
                                    v.chat_needs_initial_scroll = true;
                                    let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                        channel_id: cid_old.clone(),
                                        search_query: String::new(),
                                        refresh_adapters: false,
                                    });
                                } else if !v.loading_older
                                    && let Some(oldest) = v.messages.first()
                                {
                                    v.loading_older = true;
                                    let _ = v.cmd_tx.send(DaemonCmd::LoadOlderMessages {
                                        channel_id: v.active_channel.clone(),
                                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                                        before_hlc_logical: oldest.hlc_logical,
                                        before_event_id: oldest.event_id.clone(),
                                    });
                                }
                                cx.notify();
                            }),
                        ))
                        .child(menu_item(s.refresh, "ctx-ch-ref", false).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.context_menu = None;
                                v.channel_manage_expanded = false;
                                if cid_ref != v.active_channel {
                                    v.save_scroll_state();
                                    v.active_channel = cid_ref.clone();
                                    v.chat_needs_initial_scroll = true;
                                }
                                let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                    channel_id: cid_ref.clone(),
                                    search_query: v.search_input.read(cx).text().to_string(),
                                    refresh_adapters: false,
                                });
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.rename_channel, "ctx-ch-ren", false).on_click(
                            cx.listener(move |v, _, win, cx| {
                                v.context_menu = None;
                                v.channel_manage_expanded = false;
                                let st = v.strings();
                                v.open_prompt(
                                    st.rename_channel_title,
                                    st.rename_channel_placeholder,
                                    &cname_ren,
                                    PromptKind::RenameChannel {
                                        channel_id: cid_ren.clone(),
                                    },
                                    win,
                                    cx,
                                );
                            }),
                        ))
                        .child(div_sep())
                        .child(
                            menu_item(
                                format!(
                                    "{}  {}",
                                    s.channel_manage_submenu,
                                    if self.channel_manage_expanded { "▾" } else { "▸" }
                                ),
                                "ctx-ch-manage",
                                false,
                            )
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.channel_manage_expanded = !v.channel_manage_expanded;
                                cx.notify();
                            })),
                        );
                    if self.channel_manage_expanded {
                        if is_default {
                            menu_box = menu_box.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .px(px(14.0))
                                    .py(px(5.0))
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(theme.text_muted_rgb))
                                            .child(s.delete_channel_btn),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(theme.text_muted_rgb))
                                            .child(s.default_channel_no_delete_tip),
                                    ),
                            );
                        } else {
                            menu_box = menu_box.child(
                                menu_item(
                                    format!("   {} #{cname_del}", s.delete_channel_btn),
                                    "ctx-ch-del",
                                    true,
                                )
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.context_menu = None;
                                    v.channel_manage_expanded = false;
                                    v.delete_channel_merge_checked = true;
                                    v.confirm_dialog = Some(ConfirmKind::DeleteChannel {
                                        channel_id: cid_del.clone(),
                                        name: cname_del.clone(),
                                    });
                                    cx.notify();
                                })),
                            );
                        }
                    }
                }
                ContextMenuKind::TextInput { entity, read_only } => {
                    if !read_only {
                        let e1 = entity.clone();
                        let e2 = entity.clone();
                        let e3 = entity.clone();
                        let e4 = entity.clone();
                        menu_box = menu_box
                            .child(menu_item(s.menu_undo, "ctx-undo", false).on_click(
                                cx.listener(move |v, _, win, cx| {
                                    e1.update(cx, |i, cx| i.undo_edit(win, cx));
                                    v.context_menu = None;
                                    cx.notify();
                                }),
                            ))
                            .child(menu_item(s.menu_redo, "ctx-redo", false).on_click(
                                cx.listener(move |v, _, win, cx| {
                                    e2.update(cx, |i, cx| i.redo_edit(win, cx));
                                    v.context_menu = None;
                                    cx.notify();
                                }),
                            ))
                            .child(div_sep())
                            .child(menu_item(s.menu_cut, "ctx-cut", false).on_click(cx.listener(
                                move |v, _, win, cx| {
                                    e3.update(cx, |i, cx| i.cut_selected(win, cx));
                                    v.context_menu = None;
                                    cx.notify();
                                },
                            )))
                            .child(menu_item(s.menu_paste, "ctx-paste", false).on_click(
                                cx.listener(move |v, _, win, cx| {
                                    e4.update(cx, |i, cx| i.paste_clipboard(win, cx));
                                    v.context_menu = None;
                                    cx.notify();
                                }),
                            ));
                    }
                    let e_cp = entity.clone();
                    let e_sa = entity.clone();
                    menu_box = menu_box
                        .child(menu_item(s.menu_copy, "ctx-copy", false).on_click(cx.listener(
                            move |v, _, _, cx| {
                                e_cp.update(cx, |i, cx| i.copy_selected_or_all(cx));
                                v.context_menu = None;
                                cx.notify();
                            },
                        )))
                        .child(menu_item(s.menu_select_all, "ctx-selall", false).on_click(
                            cx.listener(move |v, _, win, cx| {
                                e_sa.update(cx, |i, cx| i.select_all_text(win, cx));
                                v.context_menu = None;
                                cx.notify();
                            }),
                        ));
                }
                ContextMenuKind::Message { event_id } => {
                    if let Some(m) = self.messages.iter().find(|m| m.event_id == event_id) {
                        if let Some(sel) = m.selected_text(cx) {
                            let cp_txt = s.text_copied;
                            menu_box = menu_box.child(
                                menu_item(s.menu_copy, "ctx-m-sel", false).on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(sel.clone()));
                                        v.action_banner = cp_txt.into();
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        if !m.is_deleted && !m.body.is_empty() {
                            let body_c = m.body.clone();
                            let cp_txt = s.text_copied;
                            menu_box = menu_box.child(
                                menu_item(s.menu_copy_message, "ctx-m-body", false).on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            body_c.clone(),
                                        ));
                                        v.action_banner = cp_txt.into();
                                        v.context_menu = None;
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                        if let Some(code) = m.first_code_block() {
                            let code_c = code.to_string();
                            let cp_txt = s.code_copied;
                            menu_box = menu_box.child(
                                menu_item(s.menu_copy_code, "ctx-m-code", false).on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code_c.clone(),
                                        ));
                                        v.action_banner = cp_txt.into();
                                        v.context_menu = None;
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                        if let Some(first_att) = m.attachments.first() {
                            let ready = first_att.ready;
                            let lp = first_att.local_path.clone();
                            let fid = first_att.file_id.clone();
                            let fname = first_att.filename.clone();
                            menu_box = menu_box.child(
                                menu_item(s.open_image, "ctx-m-att", false).on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        v.context_menu = None;
                                        if ready && !lp.is_empty() {
                                            open_file_native(&lp);
                                        } else if !fid.is_empty() {
                                            let _ = v.cmd_tx.send(DaemonCmd::FetchFile {
                                                file_id: fid.clone(),
                                                filename: fname.clone(),
                                            });
                                        }
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        menu_box = menu_box.child(div_sep());
                        if !m.is_deleted {
                            let eid_r = m.event_id.clone();
                            let sender_r = m.sender.clone();
                            let prev_r: String = m.body.replace('\n', " ").chars().take(60).collect();
                            menu_box = menu_box.child(
                                menu_item(s.reply, "ctx-m-rep", false).on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        v.editing_target = None;
                                        v.reply_target = Some((
                                            eid_r.clone(),
                                            sender_r.clone(),
                                            prev_r.clone(),
                                        ));
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        let eid_ts = m.event_id.clone();
                        menu_box = menu_box.child(
                            menu_item(s.menu_toggle_timestamp, "ctx-m-ts", false).on_click(
                                cx.listener(move |v, _, _, cx| {
                                    if !v.expanded_timestamps.remove(&eid_ts) {
                                        v.expanded_timestamps.insert(eid_ts.clone());
                                    }
                                    v.context_menu = None;
                                    cx.notify();
                                }),
                            ),
                        );
                        if m.is_self && !m.is_deleted {
                            let eid_ed = m.event_id.clone();
                            let short = m.short_id.clone();
                            let body_s = m.body.clone();
                            let eid_del = m.event_id.clone();
                            menu_box = menu_box
                                .child(menu_item(s.edit, "ctx-m-ed", false).on_click(cx.listener(
                                    move |v, _, win, cx| {
                                        v.editing_target = Some((eid_ed.clone(), short.clone()));
                                        v.composer_input.update(cx, |i, cx| {
                                            i.set_text(body_s.clone(), win, cx);
                                        });
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )))
                                .child(div_sep())
                                .child(menu_item(s.delete, "ctx-m-del", true).on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.context_menu = None;
                                        v.confirm_dialog = Some(ConfirmKind::DeleteMessage {
                                            event_id: eid_del.clone(),
                                        });
                                        cx.notify();
                                    }),
                                ));
                        }
                    }
                }
                ContextMenuKind::Peer { node_id } => {
                    if let Some(p) = self.peers.iter().find(|p| p.node_id == node_id).cloned() {
                        let link_lbl = s.adapter_kind_label(p.link_kind);
                        let state_lbl = s.peer_state_label(p.state_enum);
                        let ep_display = if p.endpoints.is_empty() {
                            "-".to_string()
                        } else {
                            p.endpoints.clone()
                        };
                        menu_box = menu_box
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(0x0b1019))
                                    .border_1()
                                    .border_color(rgb(0x1e293b))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(if p.online {
                                                                rgb(0x22c55e)
                                                            } else {
                                                                rgb(0x64748b)
                                                            })
                                                            .child(if p.online { "●" } else { "○" }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(0xf1f5f9))
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .child(p.display_name.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x94a3b8))
                                                    .child(state_lbl),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x94a3b8))
                                            .child(format!(
                                                "{}: {} ({}ms · MTU {})",
                                                s.peer_detail_link, link_lbl, p.rtt_ms, p.effective_mtu
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x94a3b8))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "{}: {}",
                                                s.peer_detail_endpoint, ep_display
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x64748b))
                                            .child(format!(
                                                "{}: {}",
                                                s.peer_detail_fingerprint, p.fingerprint
                                            )),
                                    ),
                            )
                            .child(div_sep());

                        if !p.endpoints.is_empty() {
                            let eps_copy = p.endpoints.clone();
                            menu_box = menu_box.child(
                                menu_item(s.copy_peer_address, "ctx-p-copy-ep", false).on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            eps_copy.clone(),
                                        ));
                                        v.action_banner = v.strings().text_copied.into();
                                        v.context_menu = None;
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                        let info = format!("{} ({}) {}", p.display_name, p.fingerprint, p.endpoints);
                        menu_box = menu_box.child(
                            menu_item(s.copy_peer_info, "ctx-p-copy", false).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(info.clone()));
                                    v.action_banner = v.strings().text_copied.into();
                                    v.context_menu = None;
                                    cx.notify();
                                },
                            )),
                        );
                        if !p.is_self {
                            let (vol, muted) =
                                self.peer_mix.get(&p.node_id).copied().unwrap_or((1.0, false));
                            let n1 = p.node_id.clone();
                            let n2 = p.node_id.clone();
                            let n3 = p.node_id.clone();
                            menu_box = menu_box.child(div_sep()).child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .child(div().text_size(px(11.0)).child(format!("{:.0}%", vol * 100.0)))
                                    .child(btn("-", "ctx-p-vm").on_click(cx.listener(move |v, _, _, cx| {
                                        let cur = v.peer_mix.get(&n1).copied().unwrap_or((1.0, false));
                                        let nv = ((cur.0 - 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                        v.peer_mix.insert(n1.clone(), (nv, cur.1));
                                        v.send_voice("set_peer_mix", cur.1, nv, v.voice_vad_db, String::new(), n1.clone());
                                        cx.notify();
                                    })))
                                    .child(btn("+", "ctx-p-vp").on_click(cx.listener(move |v, _, _, cx| {
                                        let cur = v.peer_mix.get(&n2).copied().unwrap_or((1.0, false));
                                        let nv = ((cur.0 + 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                        v.peer_mix.insert(n2.clone(), (nv, cur.1));
                                        v.send_voice("set_peer_mix", cur.1, nv, v.voice_vad_db, String::new(), n2.clone());
                                        cx.notify();
                                    })))
                                    .child(btn(if muted { "🔇" } else { "🔊" }, "ctx-p-mut").on_click(cx.listener(move |v, _, _, cx| {
                                        let cur = v.peer_mix.get(&n3).copied().unwrap_or((1.0, false));
                                        let nm = !cur.1;
                                        v.peer_mix.insert(n3.clone(), (cur.0, nm));
                                        v.send_voice("set_peer_mix", nm, cur.0, v.voice_vad_db, String::new(), n3.clone());
                                        cx.notify();
                                    }))),
                            );
                            let nw = p.node_id.clone();
                            menu_box = menu_box.child(
                                menu_item(s.watch_peer_screen, "ctx-p-watch", false).on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.context_menu = None;
                                        v.send_screen("watch", Some(nw.clone()));
                                        cx.notify();
                                    }),
                                ),
                            );
                            let nrm = p.node_id.clone();
                            let pname = p.display_name.clone();
                            menu_box = menu_box.child(div_sep()).child(
                                menu_item(s.remove_peer, "ctx-p-rm", true).on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        v.context_menu = None;
                                        v.confirm_dialog = Some(ConfirmKind::RemovePeer {
                                            node_id: nrm.clone(),
                                            name: pname.clone(),
                                        });
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                    }
                }
                ContextMenuKind::File { file_id } => {
                    if let Some(f) = self.files.iter().find(|f| f.file_id == file_id).cloned() {
                        let f1 = f.file_id.clone();
                        let fn1 = f.filename.clone();
                        let f2 = f.file_id.clone();
                        let f3 = f.file_id.clone();
                        let fn3 = f.filename.clone();
                        menu_box = menu_box
                            .child(menu_item(s.fetch, "ctx-f-fetch", false).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.context_menu = None;
                                    let _ = v.cmd_tx.send(DaemonCmd::FetchFile {
                                        file_id: f1.clone(),
                                        filename: fn1.clone(),
                                    });
                                    cx.notify();
                                },
                            )))
                            .child(menu_item(s.inspect_file_status, "ctx-f-stat", false).on_click(
                                cx.listener(move |v, _, _, cx| {
                                    v.context_menu = None;
                                    let _ = v.cmd_tx.send(DaemonCmd::GetFileStatus {
                                        file_id: f2.clone(),
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(div_sep())
                            .child(menu_item(s.delete_file, "ctx-f-del", true).on_click(
                                cx.listener(move |v, _, _, cx| {
                                    v.context_menu = None;
                                    v.confirm_dialog = Some(ConfirmKind::DeleteFile {
                                        file_id: f3.clone(),
                                        filename: fn3.clone(),
                                    });
                                    cx.notify();
                                }),
                            ));
                    }
                }
                ContextMenuKind::Adapter { adapter_name } => {
                    if let Some(a) = self
                        .adapters
                        .iter()
                        .find(|a| a.name == adapter_name)
                        .cloned()
                    {
                        if a.is_up && !a.is_proxy && !a.is_selected {
                            let ip = a.ipv4.clone();
                            menu_box = menu_box
                                .child(menu_item(s.bind, "ctx-a-bind", false).on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        v.context_menu = None;
                                        let _ = v
                                            .cmd_tx
                                            .send(DaemonCmd::SelectBindAdapter(ip.clone()));
                                        cx.notify();
                                    },
                                )))
                                .child(div_sep());
                        }
                        for (idx, (lbl, kv)) in [
                            (s.adapter_kind_wireguard, ipc::AdapterKind::WireguardTun as i32),
                            (s.adapter_kind_lan, ipc::AdapterKind::PhysicalLan as i32),
                            (s.adapter_kind_proxy, ipc::AdapterKind::ProxyTun as i32),
                            (s.adapter_kind_bridge, ipc::AdapterKind::VirtualBridge as i32),
                            (s.clear_override, ipc::AdapterKind::Unspecified as i32),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let an = a.name.clone();
                            menu_box = menu_box.child(
                                menu_item(lbl, SharedString::from(format!("ctx-a-ov-{idx}")), false)
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.context_menu = None;
                                        let _ = v.cmd_tx.send(DaemonCmd::SetAdapterOverride {
                                            adapter_id_or_name: an.clone(),
                                            kind: kv,
                                        });
                                        cx.notify();
                                    })),
                            );
                        }
                    }
                }
            }

            root = root.child(
                div()
                    .id("ctx-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            v.context_menu = None;
                            cx.notify();
                        }),
                    )
                    .child(menu_box),
            );
        }

        // Destructive Confirmation Modal (Delete Channel with merge checkbox!)
        if let Some(conf) = self.confirm_dialog.clone() {
            let (title, body) = match &conf {
                ConfirmKind::DeleteChannel { name, .. } => (
                    s.delete_channel_btn.to_string(),
                    format!("{} #{name}?", s.delete_channel_prompt_prefix),
                ),
                ConfirmKind::DeleteMessage { .. } => {
                    (s.delete.to_string(), s.confirm_delete_message.to_string())
                }
                ConfirmKind::DeleteFile { filename, .. } => (
                    s.delete_file.to_string(),
                    format!("{} ({filename})", s.confirm_delete_file),
                ),
                ConfirmKind::RemovePeer { name, .. } => (
                    s.remove_peer.to_string(),
                    format!("{} ({name})", s.confirm_remove_peer),
                ),
                ConfirmKind::InitCluster => (
                    s.init_cluster.to_string(),
                    s.confirm_init_cluster.to_string(),
                ),
                ConfirmKind::ResetForzaStats => (
                    s.forza_reset_stats.to_string(),
                    s.confirm_reset_forza.to_string(),
                ),
            };
            let mut btns = div().flex().flex_row().justify_end().gap(px(8.0));
            btns = btns.child(btn(s.cancel, "conf-cancel").on_click(cx.listener(|v, _, _, cx| {
                v.confirm_dialog = None;
                cx.notify();
            })));
            let is_del_ch = matches!(conf, ConfirmKind::DeleteChannel { .. });
            match conf {
                ConfirmKind::DeleteChannel { channel_id, .. } => {
                    let cid_del = channel_id;
                    btns = btns.child(
                        btn_stateful(
                            s.confirm_delete_channel_btn,
                            "conf-del-ch",
                            SEMANTIC_DANGER,
                            SEMANTIC_DANGER_HOVER,
                            0xffffff,
                            SEMANTIC_DANGER_HOVER,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let merge = v.delete_channel_merge_checked;
                            if v.active_channel == cid_del {
                                v.save_scroll_state();
                                v.active_channel = "general".into();
                                v.chat_needs_initial_scroll = true;
                            }
                            v.confirm_dialog = None;
                            let _ = v.cmd_tx.send(DaemonCmd::DeleteChannel {
                                channel_id: cid_del.clone(),
                                move_messages_to_general: merge,
                            });
                            cx.notify();
                        })),
                    );
                }
                other => {
                    btns = btns.child(
                        btn_stateful(
                            s.confirm_action,
                            "conf-ok",
                            SEMANTIC_DANGER,
                            SEMANTIC_DANGER_HOVER,
                            0xffffff,
                            SEMANTIC_DANGER_HOVER,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.confirm_dialog = None;
                            match &other {
                                ConfirmKind::DeleteMessage { event_id } => {
                                    let _ = v.cmd_tx.send(DaemonCmd::DeleteMessage {
                                        event_id: event_id.clone(),
                                    });
                                }
                                ConfirmKind::DeleteFile { file_id, .. } => {
                                    let _ = v.cmd_tx.send(DaemonCmd::DeleteFile {
                                        file_id: file_id.clone(),
                                    });
                                }
                                ConfirmKind::RemovePeer { node_id, .. } => {
                                    let _ = v.cmd_tx.send(DaemonCmd::RemovePeer {
                                        node_id: node_id.clone(),
                                    });
                                }
                                ConfirmKind::InitCluster => {
                                    let _ = v.cmd_tx.send(DaemonCmd::InitCluster);
                                }
                                ConfirmKind::ResetForzaStats => {
                                    let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                        action: "reset_stats".into(),
                                        demo_hz: v.forza.demo_hz,
                                        game_profile: String::new(),
                                        use_imperial: None,
                                        recording: None,
                                        auto_reset: None,
                                        primary_driver_id: String::new(),
                                        secondary_driver_id: String::new(),
                                        car_ordinal: 0,
                                        custom_name: String::new(),
                                        channel_id: v.active_channel.clone(),
                                        udp_ports: vec![],
                                    });
                                }
                                ConfirmKind::DeleteChannel { .. } => {}
                            }
                            cx.notify();
                        })),
                    );
                }
            }

            let def_ch_name = self.default_channel_display_name();
            let merge_checked = self.delete_channel_merge_checked;
            let mut modal_card = div()
                .occlude()
                .flex()
                .flex_col()
                .w(px(450.0))
                .p(px(18.0))
                .gap(px(12.0))
                .rounded(px(10.0))
                .bg(rgb(theme.bg_l3_rgb))
                .border_1()
                .border_color(rgba(0xEF444470))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text_primary_rgb))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme.text_secondary_rgb))
                        .child(body),
                );
            if is_del_ch {
                modal_card = modal_card.child(
                    div()
                        .id("conf-merge-chk")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.delete_channel_merge_checked = !v.delete_channel_merge_checked;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(16.0))
                                .h(px(16.0))
                                .rounded(px(4.0))
                                .bg(if merge_checked {
                                    rgb(theme.accent_rgb)
                                } else {
                                    rgb(theme.bg_l2_rgb)
                                })
                                .border_1()
                                .border_color(if merge_checked {
                                    rgb(theme.accent_rgb)
                                } else {
                                    rgba(0xffffff28)
                                })
                                .text_size(px(11.0))
                                .text_color(rgb(0xffffff))
                                .child(if merge_checked { "✓" } else { "" }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_primary_rgb))
                                .child(format!(
                                    "{} (#{def_ch_name})",
                                    s.delete_channel_merge_prefix
                                )),
                        ),
                );
            }
            modal_card = modal_card.child(btns);

            root = root.child(
                div()
                    .id("confirm-backdrop")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x000000a6))
                    .child(modal_card),
            );
        }

        // Input Prompt Modal (NewChannel, RenameChannel, AddPeer, JoinCluster, etc.)
        if let Some(dlg) = &self.prompt_dialog {
            let ok_lbl = match dlg.kind {
                PromptKind::NewChannel => s.create_btn,
                PromptKind::RenameChannel { .. } => s.save,
                _ => s.confirm_action,
            };
            root = root.child(
                div()
                    .id("prompt-backdrop")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x0000009e))
                    .child(
                        div()
                            .occlude()
                            .flex()
                            .flex_col()
                            .w(px(440.0))
                            .p(px(16.0))
                            .gap(px(10.0))
                            .rounded(px(10.0))
                            .bg(rgb(theme.bg_l3_rgb))
                            .border_1()
                            .border_color(rgba(0xffffff22))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(rgb(theme.text_primary_rgb))
                                    .child(dlg.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(theme.text_secondary_rgb))
                                    .child(dlg.hint.clone()),
                            )
                            .child(self.modal_input.clone())
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap(px(8.0))
                                    .child(btn(s.cancel, "prm-cancel").on_click(cx.listener(
                                        |v, _, win, cx| {
                                            v.prompt_dialog = None;
                                            v.modal_input.update(cx, |i, cx| i.clear(win, cx));
                                            cx.notify();
                                        },
                                    )))
                                    .child(
                                        btn_stateful(
                                            ok_lbl,
                                            "prm-ok",
                                            theme.accent_rgb,
                                            theme.accent_border_rgb,
                                            0xffffff,
                                            theme.accent_hover_rgb,
                                        )
                                        .on_click(cx.listener(|v, _, win, cx| {
                                            v.submit_prompt_dialog(win, cx);
                                        })),
                                    ),
                            ),
                    ),
            );
        }

        // In-App Album Gallery Lightbox Overlay (1..N images, ←/→, Esc, Save Original, Open External)
        if let Some(lb) = self.lightbox.clone()
            && !lb.items.is_empty()
        {
            let total = lb.items.len();
            let idx = lb.index.min(total - 1);
            let item = lb.items[idx].clone();
            let save_src = item.local_path.clone();
            let save_name = item.filename.clone();
            let open_src = item.local_path.clone();
            let saved_prefix = s.lightbox_saved_prefix;

            let lb_top = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(format!("{} / {}", idx + 1, total)),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_secondary_rgb))
                                .child(format!("{} ({})", item.filename, format_bytes(item.bytes))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(btn(s.lightbox_save_original, "lb-save").on_click(cx.listener(
                            move |_v, _, _, cx| {
                                let src = save_src.clone();
                                let name = save_name.clone();
                                cx.spawn(async move |this, cx| {
                                    let res = cx
                                        .background_executor()
                                        .spawn(async move { save_file_as_native(&src, &name) })
                                        .await;
                                    if let Some(dest) = res {
                                        let _ = this.update(cx, |v, cx| {
                                            v.action_banner =
                                                format!("{saved_prefix} {dest}").into();
                                            cx.notify();
                                        });
                                    }
                                })
                                .detach();
                            },
                        )))
                        .child(btn(s.lightbox_open_external, "lb-open").on_click(move |_, _, _| {
                            open_file_native(&open_src);
                        }))
                        .child(
                            csd_btn(GpuiGlyph::Close, "lb-close", true, theme).on_click(
                                cx.listener(|v, _, _, cx| {
                                    v.lightbox = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                );

            let mut lb_center = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(px(12.0));
            if total > 1 {
                lb_center = lb_center.child(
                    div()
                        .id("lb-prev")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(40.0))
                        .h(px(56.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.bg_l3_rgb))
                        .border_1()
                        .border_color(rgba(0xffffff20))
                        .text_size(px(22.0))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(st) = &mut v.lightbox {
                                st.index = (st.index + st.items.len() - 1) % st.items.len();
                            }
                            cx.notify();
                        }))
                        .child("‹"),
                );
            }
            lb_center = lb_center.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        img(PathBuf::from(if !item.preview_path.is_empty() {
                            &item.preview_path
                        } else {
                            &item.local_path
                        }))
                        .max_w_full()
                        .max_h_full()
                        .object_fit(ObjectFit::Contain),
                    ),
            );
            if total > 1 {
                lb_center = lb_center.child(
                    div()
                        .id("lb-next")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(40.0))
                        .h(px(56.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.bg_l3_rgb))
                        .border_1()
                        .border_color(rgba(0xffffff20))
                        .text_size(px(22.0))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .hover(move |st| st.bg(rgb(theme.bg_l3_hover_rgb)))
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(st) = &mut v.lightbox {
                                st.index = (st.index + 1) % st.items.len();
                            }
                            cx.notify();
                        }))
                        .child("›"),
                );
            }

            root = root.child(
                div()
                    .id("lightbox-backdrop")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .p(px(16.0))
                    .gap(px(12.0))
                    .bg(rgba(0x070709e8))
                    .child(lb_top)
                    .child(lb_center),
            );
        }

        // CSD edge resize handles
        if show_resize_handles {
            root = root
                .child(
                    resize_handle("rz-top", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                        .top_0()
                        .left(px(10.0))
                        .right(px(10.0))
                        .h(px(4.0)),
                )
                .child(
                    resize_handle("rz-bottom", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                        .bottom_0()
                        .left(px(10.0))
                        .right(px(10.0))
                        .h(px(5.0)),
                )
                .child(
                    resize_handle("rz-left", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                        .left_0()
                        .top(px(10.0))
                        .bottom(px(10.0))
                        .w(px(5.0)),
                )
                .child(
                    resize_handle("rz-right", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                        .right_0()
                        .top(px(10.0))
                        .bottom(px(10.0))
                        .w(px(5.0)),
                )
                .child(
                    resize_handle("rz-tl", ResizeEdge::TopLeft, CursorStyle::ResizeUpLeftDownRight)
                        .top_0()
                        .left_0()
                        .w(px(10.0))
                        .h(px(10.0)),
                )
                .child(
                    resize_handle("rz-tr", ResizeEdge::TopRight, CursorStyle::ResizeUpRightDownLeft)
                        .top_0()
                        .right_0()
                        .w(px(8.0))
                        .h(px(8.0)),
                )
                .child(
                    resize_handle(
                        "rz-bl",
                        ResizeEdge::BottomLeft,
                        CursorStyle::ResizeUpRightDownLeft,
                    )
                    .bottom_0()
                    .left_0()
                    .w(px(10.0))
                    .h(px(10.0)),
                )
                .child(
                    resize_handle(
                        "rz-br",
                        ResizeEdge::BottomRight,
                        CursorStyle::ResizeUpLeftDownRight,
                    )
                    .bottom_0()
                    .right_0()
                    .w(px(10.0))
                    .h(px(10.0)),
                );
        }

        root
    }
}

fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let args = Args::parse();
    let socket_path = args.socket.unwrap_or_else(default_socket_path);
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<DaemonCmd>();
    let (upd_tx, upd_rx) = async_channel::unbounded::<DaemonUpdate>();
    let shared_state = Arc::new(Mutex::new(UiState::load()));

    std::thread::Builder::new()
        .name("wireloom-gpui-ipc".into())
        .spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(ipc_worker_loop(socket_path, cmd_rx, upd_tx));
        })
        .expect("spawn ipc thread");

    let state_on_close = Arc::clone(&shared_state);
    application().run(move |cx: &mut App| {
        let close_ref = Arc::clone(&state_on_close);
        cx.on_window_closed(move |cx, _| {
            if let Ok(st) = close_ref.lock() {
                st.save();
            }
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.bind_keys([
            KeyBinding::new("backspace", Backspace, Some("WlInput")),
            KeyBinding::new("delete", Delete, Some("WlInput")),
            KeyBinding::new("left", Left, Some("WlInput")),
            KeyBinding::new("right", Right, Some("WlInput")),
            KeyBinding::new("up", Up, Some("WlInput")),
            KeyBinding::new("down", Down, Some("WlInput")),
            KeyBinding::new("shift-left", SelectLeft, Some("WlInput")),
            KeyBinding::new("shift-right", SelectRight, Some("WlInput")),
            KeyBinding::new("ctrl-a", SelectAll, Some("WlInput")),
            KeyBinding::new("ctrl-v", Paste, Some("WlInput")),
            KeyBinding::new("ctrl-c", Copy, Some("WlInput")),
            KeyBinding::new("ctrl-x", Cut, Some("WlInput")),
            KeyBinding::new("ctrl-z", Undo, Some("WlInput")),
            KeyBinding::new("ctrl-shift-z", Redo, Some("WlInput")),
            KeyBinding::new("ctrl-y", Redo, Some("WlInput")),
            KeyBinding::new("cmd-z", Undo, Some("WlInput")),
            KeyBinding::new("cmd-shift-z", Redo, Some("WlInput")),
            KeyBinding::new("home", Home, Some("WlInput")),
            KeyBinding::new("end", End, Some("WlInput")),
            KeyBinding::new("shift-home", SelectHome, Some("WlInput")),
            KeyBinding::new("shift-end", SelectEnd, Some("WlInput")),
            KeyBinding::new("shift-enter", Newline, Some("WlInput")),
            KeyBinding::new("enter", Submit, Some("WlInput")),
            KeyBinding::new("escape", DismissOverlay, Some("WlApp")),
            KeyBinding::new("left", LightboxPrev, Some("WlApp")),
            KeyBinding::new("right", LightboxNext, Some("WlApp")),
            KeyBinding::new("ctrl-1", NavChat, Some("WlApp")),
            KeyBinding::new("ctrl-2", NavForza, Some("WlApp")),
            KeyBinding::new("ctrl-3", NavGames, Some("WlApp")),
            KeyBinding::new("ctrl-4", NavFiles, Some("WlApp")),
            KeyBinding::new("ctrl-,", NavSettings, Some("WlApp")),
            KeyBinding::new("ctrl-b", ToggleLeftPane, Some("WlApp")),
            KeyBinding::new("ctrl-shift-b", ToggleRightPane, Some("WlApp")),
            KeyBinding::new("f5", RefreshSnapshot, Some("WlApp")),
        ]);

        let saved_win = shared_state
            .lock()
            .ok()
            .and_then(|st| st.get_window_state("gpui").cloned());
        let win_bounds = if let Some(saved) = saved_win {
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            let resolved = {
                let mut areas: Vec<(f32, f32, f32, f32)> = Vec::new();
                if let Some(prim) = cx.primary_display() {
                    let b = prim.bounds();
                    areas.push((
                        b.origin.x.into(),
                        b.origin.y.into(),
                        b.size.width.into(),
                        b.size.height.into(),
                    ));
                }
                for d in cx.displays() {
                    let b = d.bounds();
                    let tup = (
                        b.origin.x.into(),
                        b.origin.y.into(),
                        b.size.width.into(),
                        b.size.height.into(),
                    );
                    if !areas.contains(&tup) {
                        areas.push(tup);
                    }
                }
                let (pos_opt, w, h) = wireloom_ui_common::resolve_window_bounds(&saved, &areas);
                let rect = if let Some((x, y)) = pos_opt {
                    Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h)))
                } else {
                    Bounds::centered(None, size(px(w), px(h)), cx)
                };
                if saved.maximized {
                    WindowBounds::Maximized(rect)
                } else {
                    WindowBounds::Windowed(rect)
                }
            };
            #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
            let resolved = {
                let mut s = saved.clone();
                s.sanitize();
                let rect = Bounds::centered(None, size(px(s.width), px(s.height)), cx);
                if s.maximized {
                    WindowBounds::Maximized(rect)
                } else {
                    WindowBounds::Windowed(rect)
                }
            };
            resolved
        } else {
            WindowBounds::Windowed(Bounds::centered(None, size(px(1360.0), px(880.0)), cx))
        };
        let st_view = Arc::clone(&shared_state);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(win_bounds),
                window_min_size: Some(size(px(980.0), px(640.0))),
                app_id: Some("org.wireloom.gpui".into()),
                window_decorations: Some(gpui::WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    title: Some("WireLoom — GPUI 0.3".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    WireLoomGpuiView::new(
                        cmd_tx.clone(),
                        upd_rx.clone(),
                        Arc::clone(&st_view),
                        window,
                        cx,
                    )
                })
            },
        );
        cx.activate(true);
        cx.spawn(async move |cx| {
            if let Err(err) = opening.await {
                eprintln!("[wireloom-ui-gpui] failed to open window: {err:#}");
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

async fn ipc_worker_loop(
    socket_path: PathBuf,
    mut cmd_rx: mpsc::UnboundedReceiver<DaemonCmd>,
    upd_tx: async_channel::Sender<DaemonUpdate>,
) {
    let mut current_channel = "general".to_string();
    let mut last_watching = false;
    loop {
        let mut client = match IpcClient::connect(
            &socket_path,
            "gpui",
            UI_BUILD_VERSION,
            vec!["all".into()],
        )
        .await
        {
            Ok(c) => c,
            Err(e) => {
                let _ = upd_tx.send_blocking(DaemonUpdate::Disconnected(e.to_string()));
                tokio::select! {
                    maybe_cmd = cmd_rx.recv() => {
                        if maybe_cmd.is_none() { return; }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                }
                continue;
            }
        };

        let _ = upd_tx
            .send(DaemonUpdate::Connected(
                client.hello_ack().daemon_version.clone(),
            ))
            .await;
        let mut events_rx = client.take_event_receiver();

        // Startup sync: Voice, ScreenShare, Forza status!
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
            let _ = upd_tx
                .send(DaemonUpdate::VoiceState {
                    active: v.active,
                    muted: v.muted,
                    deafened: v.deafened,
                    ptt_mode: v.ptt_mode,
                    master_volume: v.master_volume,
                    vad_threshold_db: v.vad_threshold_db,
                    quality_preset: v.quality_preset,
                })
                .await;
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
            let _ = upd_tx
                .send(DaemonUpdate::ScreenState {
                    sharing: s.sharing,
                    watching: s.watching,
                    codec: s.codec,
                    mtu: s.negotiated_mtu,
                    zero_copy: s.zero_copy_active,
                })
                .await;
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
            let _ = upd_tx
                .send(DaemonUpdate::ForzaState {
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
                })
                .await;
        }

        loop {
            tokio::select! {
                cmd_opt = cmd_rx.recv() => {
                    let Some(cmd) = cmd_opt else { return; };
                    match cmd {
                        DaemonCmd::Reconnect => break,
                        DaemonCmd::Refresh { channel_id, search_query, refresh_adapters } => {
                            current_channel = channel_id.clone();
                            if let Some(snap) = fetch_snapshot(&client, &channel_id, &search_query, refresh_adapters).await {
                                let _ = upd_tx.send(snap).await;
                            }
                        }
                        DaemonCmd::RefreshAdapters => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::ListAdapters(ListAdaptersRequest {
                                    refresh: true,
                                })),
                            }).await
                                && r.ok
                                && let Some(response::Payload::ListAdapters(la)) = r.payload
                            {
                                let adapters = la
                                    .adapters
                                    .into_iter()
                                    .map(|a| AdapterView {
                                        ipv4: a.ipv4_address,
                                        name: a.name,
                                        kind_enum: a.kind,
                                        prefix_len: a.prefix_len,
                                        mtu: a.mtu,
                                        is_selected: a.is_selected_bind,
                                        is_proxy: a.kind == ipc::AdapterKind::ProxyTun as i32,
                                        is_up: a.is_up,
                                    })
                                    .collect();
                                let _ = upd_tx.send(DaemonUpdate::AdaptersOnly(adapters)).await;
                            }
                        }
                        DaemonCmd::RefreshFiles => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::ListFiles(ListFilesRequest {
                                    channel_id: String::new(),
                                })),
                            }).await
                                && r.ok
                                && let Some(response::Payload::ListFiles(lf)) = r.payload
                            {
                                let files = lf
                                    .files
                                    .into_iter()
                                    .map(|f| {
                                        let hex = encode_hex(&f.file_id);
                                        let short_id = hex[..hex.len().min(8)].to_string();
                                        FileView {
                                            file_id: f.file_id,
                                            short_id,
                                            filename: f.filename,
                                            size_label: format_bytes(f.total_bytes),
                                            chunks_present: f.chunks_present_locally,
                                            total_chunks: f.total_chunks,
                                            replicas: f.complete_cluster_replicas,
                                        }
                                    })
                                    .collect();
                                let _ = upd_tx.send(DaemonUpdate::FilesOnly(files)).await;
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
                                if !r.ok
                                    && let Some(err) = r.error
                                {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::RenameChannel { channel_id, name } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::RenameChannel(RenameChannelRequest {
                                    channel_id,
                                    name,
                                })),
                            }).await {
                                if !r.ok
                                    && let Some(err) = r.error
                                {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::DeleteChannel { channel_id, move_messages_to_general } => {
                            if current_channel == channel_id {
                                current_channel = "general".into();
                            }
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::DeleteChannel(DeleteChannelRequest {
                                    channel_id: channel_id.clone(),
                                    move_messages_to_general,
                                })),
                            }).await {
                                if r.ok && let Some(response::Payload::DeleteChannel(_dc)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(String::new())).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::SendMessage {
                            channel_id,
                            body,
                            reply_to_event_id,
                            local_attachment_paths,
                        } => {
                            let first_legacy = local_attachment_paths.first().cloned().unwrap_or_default();
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                    channel_id,
                                    body_text: body,
                                    attachment_file_id: vec![],
                                    reply_to_event_id,
                                    local_image_path: first_legacy,
                                    local_attachment_paths,
                                    attachment_file_ids: vec![],
                                })),
                            }).await && !r.ok {
                                let msg = r.error.map(|e| e.message).unwrap_or_default();
                                let _ = upd_tx.send(DaemonUpdate::Banner(msg)).await;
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
                                }).await;
                            }
                        }
                        DaemonCmd::SetDisplayName { display_name } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::SetDisplayName(ipc::SetDisplayNameRequest {
                                    display_name,
                                })),
                            }).await {
                                if r.ok && let Some(response::Payload::SetDisplayName(sd)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("✓ {}", sd.display_name))).await;
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap).await;
                                    }
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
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
                                        let _ = upd_tx.send(snap).await;
                                    }
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(msg)).await;
                                } else if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(msg)).await;
                                } else if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("+ {fname}"))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                        "{}: {}/{} | RF={} | {} holders",
                                        m.filename, m.chunks_present_locally, m.total_chunks, m.complete_cluster_replicas, m.holder_node_ids.len()
                                    ))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("{} -> {out}", ff.chunks_fetched))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::DeleteFile { file_id } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::DeleteFile(DeleteFileRequest { file_id })),
                            }).await {
                                if !r.ok && let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("+ {}", p.display_name))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::RemovePeer { node_id } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::RemovePeer(RemovePeerRequest { node_id })),
                            }).await {
                                if !r.ok && let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::UpdateLocalEndpoints { endpoints } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::UpdateLocalEndpoints(UpdateLocalEndpointsRequest { endpoints })),
                            }).await {
                                if r.ok && let Some(response::Payload::UpdateLocalEndpoints(ue)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("seq={} ({})", ue.new_endpoint_seq, ue.endpoints.join(", ")))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                                    let _ = upd_tx.send(snap).await;
                                }
                            }
                        }
                        DaemonCmd::InitCluster => {
                            let host = std::env::var("COMPUTERNAME")
                                .or_else(|_| std::env::var("HOSTNAME"))
                                .unwrap_or_else(|_| "gpui-node".into());
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::InitCluster(InitClusterRequest {
                                    display_name: host,
                                    role: NodeRole::Full as i32,
                                    advertise_endpoints: vec![],
                                })),
                            }).await {
                                if r.ok && let Some(response::Payload::InitCluster(ic)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ic.invite_code)).await;
                                    let _ = upd_tx.send(DaemonUpdate::Banner(ic.cluster_id_hex)).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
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
                                    let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ci.invite_code)).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                            }
                        }
                        DaemonCmd::JoinCluster { invite } => {
                            let host = std::env::var("COMPUTERNAME")
                                .or_else(|_| std::env::var("HOSTNAME"))
                                .unwrap_or_else(|_| "gpui-node".into());
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::JoinCluster(JoinClusterRequest {
                                    invite_code: invite,
                                    display_name: host,
                                    role: NodeRole::Full as i32,
                                    advertise_endpoints: vec![],
                                })),
                            }).await {
                                if r.ok && let Some(response::Payload::JoinCluster(jc)) = r.payload {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(jc.cluster_id_hex)).await;
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = upd_tx.send(snap).await;
                                    }
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                            }
                        }
                        DaemonCmd::ReconnectPeers => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::ReconnectPeers(ReconnectPeersRequest {})),
                            }).await && r.ok && let Some(response::Payload::ReconnectPeers(rp)) = r.payload {
                                let _ = upd_tx.send(DaemonUpdate::Banner(format!("Dial: {}", rp.triggered_peers))).await;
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
                                    ))).await;
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                                        let _ = upd_tx.send(snap).await;
                                    }
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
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
                                    }).await;
                                } else if let Some(e) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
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
                                    }).await;
                                } else if let Some(e) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
                                }
                            }
                        }
                        DaemonCmd::GameAction(req) => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::GameAction(req)),
                            }).await {
                                if r.ok && let Some(response::Payload::GameAction(ga)) = r.payload {
                                    if let Some(st) = ga.state {
                                        let _ = upd_tx.send(DaemonUpdate::GameState(Box::new(st))).await;
                                    }
                                    if !ga.message.is_empty() {
                                        let _ = upd_tx.send(DaemonUpdate::Banner(ga.message)).await;
                                    }
                                } else if let Some(e) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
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
                                    }).await;
                                } else if let Some(e) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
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
                                            if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                                                rt.block_on(async move {
                                                    if let Ok(c) = IpcClient::connect(&sock_c, "gpui-cleanup", env!("CARGO_PKG_VERSION"), vec![]).await {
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
                                    }).await;
                                } else if let Some(e) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
                                }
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
                    let Some(ev) = ev_opt else {
                        let _ = upd_tx.send(DaemonUpdate::Disconnected("IPC closed".into())).await;
                        break;
                    };
                    match ev.payload {
                        Some(ipc_event::Payload::PeerPresenceChanged(_))
                        | Some(ipc_event::Payload::PeerBookUpdated(_))
                        | Some(ipc_event::Payload::ClusterStateChanged(_))
                        | Some(ipc_event::Payload::AdaptersChanged(_)) => {
                            // Drain any additional queued refresh-triggering events to coalesce storms.
                            if let Some(rx) = &mut events_rx {
                                while let Ok(next_ev) = rx.try_recv() {
                                    match next_ev.payload {
                                        Some(ipc_event::Payload::PeerPresenceChanged(_))
                                        | Some(ipc_event::Payload::PeerBookUpdated(_))
                                        | Some(ipc_event::Payload::ClusterStateChanged(_))
                                        | Some(ipc_event::Payload::AdaptersChanged(_)) => {}
                                        Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                            if let Some(m) = c.message {
                                                let _ = upd_tx.send(DaemonUpdate::ChatReceived(m)).await;
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                let _ = upd_tx.send(snap).await;
                            }
                        }
                        Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                            if let Some(m) = c.message {
                                let _ = upd_tx.send(DaemonUpdate::ChatReceived(m)).await;
                            }
                        }
                        Some(ipc_event::Payload::ChunkTransferProgress(p)) => {
                            let fid = encode_hex(&p.file_id);
                            let short = &fid[..fid.len().min(8)];
                            let _ = upd_tx.send(DaemonUpdate::ChunkProgress(format!(
                                "{short}: {}/{} ({} KB/s, {} src)",
                                p.completed_chunks, p.total_chunks, p.bytes_per_sec / 1024, p.active_sources
                            ))).await;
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
                            }).await;
                        }
                        Some(ipc_event::Payload::GameStateChanged(gs)) => {
                            if let Some(st) = gs.state {
                                let _ = upd_tx.send(DaemonUpdate::GameState(Box::new(st))).await;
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
                            }).await;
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
        "{} ({}) · {} · MTU {} · {}/{} · IPC {}",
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
        .unwrap_or_default()
        .into_iter()
        .map(|c| ChannelView {
            id: c.channel_id,
            name: c.name,
        })
        .collect();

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
        .unwrap_or_default()
        .into_iter()
        .map(|p| PeerView {
            node_id: p.node_id,
            fingerprint: p.fingerprint,
            display_name: p.display_name,
            is_self: p.is_self,
            is_light: p.role == NodeRole::Light as i32,
            state_enum: p.state,
            online: p.state == ipc::PeerConnectionState::Online as i32,
            link_kind: p.link_kind,
            rtt_ms: p.rtt_ms,
            effective_mtu: p.effective_mtu,
            endpoints: p.endpoints.join(", "),
            avatar_local_path: p.avatar_local_path,
        })
        .collect();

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
        .unwrap_or_default()
        .into_iter()
        .map(|f| {
            let hex = encode_hex(&f.file_id);
            let short_id = hex[..hex.len().min(8)].to_string();
            FileView {
                file_id: f.file_id,
                short_id,
                filename: f.filename,
                size_label: format_bytes(f.total_bytes),
                chunks_present: f.chunks_present_locally,
                total_chunks: f.total_chunks,
                replicas: f.complete_cluster_replicas,
            }
        })
        .collect();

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
        .unwrap_or_default()
        .into_iter()
        .map(|a| AdapterView {
            ipv4: a.ipv4_address,
            name: a.name,
            kind_enum: a.kind,
            prefix_len: a.prefix_len,
            mtu: a.mtu,
            is_selected: a.is_selected_bind,
            is_proxy: a.kind == ipc::AdapterKind::ProxyTun as i32,
            is_up: a.is_up,
        })
        .collect();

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
    } else if let Ok(prof) = std::env::var("USERPROFILE") {
        PathBuf::from(prof).join("Downloads").join("WireLoom")
    } else {
        std::env::temp_dir().join("wireloom-exports")
    }
}

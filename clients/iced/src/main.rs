mod forza_view;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::Parser;
use iced::advanced::text::highlighter::{Format, Highlighter};
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    button, canvas, column, container, image as iced_image, mouse_area, operation, row, rule,
    scrollable, stack, text, text_editor, text_input,
};
use iced::{
    Alignment, Background, Border, Color, Element, Event as IcedEvent, Fill, Font, Length, Size,
    Subscription, Task, Theme, font, window,
};
use tokio::sync::mpsc;
use wireloom_daemon::{IpcClient, default_socket_path};
use wireloom_proto::ipc::v1::{
    self as ipc, CreateChannelRequest, CreateInviteRequest, DeleteChannelRequest,
    DeleteFileRequest, DeleteMessageRequest, EditMessageRequest, FetchFileRequest,
    GetStatusRequest, InitClusterRequest, JoinClusterRequest, ListAdaptersRequest,
    ListChannelsRequest, ListFilesRequest, ListMessagesRequest, ListPeersRequest, NodeRole,
    PutFileRequest, ReconnectPeersRequest, RemovePeerRequest, Request, ScreenShareActionRequest,
    SelectBindAdapterRequest, SendMessageRequest, VoiceActionRequest, event as ipc_event, request,
    response,
};
use wireloom_ui_common::{
    ChannelScrollState, LanguagePref, MdBlock, MdSpan, OsNotifier, Strings, UI_BUILD_VERSION,
    UI_GIT_SHA, UiState, extract_image_path_from_text, format_date_pill, format_full_time,
    format_short_time, open_file_native, open_url_native, parse_markdown, pick_image_file,
    read_clipboard_image_to_file, spawn_forza_hud_process, spans_to_plain,
};

#[derive(Debug, Parser)]
#[command(
    name = "wireloom-ui-iced",
    version,
    about = "WireLoom cross-platform pure-Rust thin GUI head (iced 0.14)"
)]
struct Args {
    #[arg(long, env = "WIRELOOM_SOCKET")]
    socket: Option<PathBuf>,
}

fn main() -> iced::Result {
    let args = Args::parse();
    let socket_path = args.socket.unwrap_or_else(default_socket_path);

    #[allow(unused_mut)]
    let mut win_settings = window::Settings {
        size: Size::new(1340.0, 860.0),
        ..window::Settings::default()
    };
    #[cfg(target_os = "linux")]
    {
        win_settings.platform_specific.application_id = "org.wireloom.ui.iced".into();
    }

    iced::application(
        move || App::boot(socket_path.clone()),
        App::update,
        App::view,
    )
    .title("WireLoom — iced 0.14")
    .theme(Theme::Dark)
    .subscription(App::subscription)
    .window(win_settings)
    .run()
}

// --- Lightweight Markdown Inline Highlighter for Read-Only Selectable `text_editor` ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MdToken {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
}

struct InlineMdHighlighter {
    current_line: usize,
    spans: Vec<(Range<usize>, MdToken)>,
}

impl Highlighter for InlineMdHighlighter {
    type Settings = ();
    type Highlight = MdToken;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, MdToken)>;

    fn new(_settings: &Self::Settings) -> Self {
        Self {
            current_line: 0,
            spans: Vec::new(),
        }
    }

    fn update(&mut self, _new_settings: &Self::Settings) {}

    fn change_line(&mut self, line: usize) {
        self.current_line = line;
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        self.current_line = self.current_line.saturating_add(1);
        self.spans.clear();
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'`'
                && let Some(rel) = line[i + 1..].find('`')
                && rel > 0
            {
                let end = i + 1 + rel + 1;
                self.spans.push((i..end, MdToken::Code));
                i = end;
                continue;
            }
            if line[i..].starts_with("**")
                && let Some(rel) = line[i + 2..].find("**")
                && rel > 0
            {
                let end = i + 2 + rel + 2;
                self.spans.push((i..end, MdToken::Bold));
                i = end;
                continue;
            }
            if line[i..].starts_with("~~")
                && let Some(rel) = line[i + 2..].find("~~")
                && rel > 0
            {
                let end = i + 2 + rel + 2;
                self.spans.push((i..end, MdToken::Strike));
                i = end;
                continue;
            }
            if bytes[i] == b'*'
                && !line[i..].starts_with("**")
                && let Some(rel) = line[i + 1..].find('*')
                && rel > 0
            {
                let end = i + 1 + rel + 1;
                self.spans.push((i..end, MdToken::Italic));
                i = end;
                continue;
            }
            if line[i..].starts_with("http://") || line[i..].starts_with("https://") {
                let end = line[i..]
                    .find(char::is_whitespace)
                    .map(|p| i + p)
                    .unwrap_or(line.len());
                self.spans.push((i..end, MdToken::Link));
                i = end;
                continue;
            }
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        self.spans.clone().into_iter()
    }

    fn current_line(&self) -> usize {
        self.current_line
    }
}

fn format_md_token(tok: &MdToken, _theme: &Theme) -> Format<Font> {
    match tok {
        MdToken::Bold => Format {
            color: Some(Color::from_rgb(0.97, 0.98, 1.0)),
            font: Some(Font {
                weight: font::Weight::Bold,
                ..Font::DEFAULT
            }),
        },
        MdToken::Italic => Format {
            color: Some(Color::from_rgb(0.86, 0.91, 0.98)),
            font: Some(Font {
                style: font::Style::Italic,
                ..Font::DEFAULT
            }),
        },
        MdToken::Strike => Format {
            color: Some(Color::from_rgb(0.55, 0.60, 0.68)),
            font: None,
        },
        MdToken::Code => Format {
            color: Some(Color::from_rgb(0.49, 0.83, 0.99)),
            font: Some(Font::MONOSPACE),
        },
        MdToken::Link => Format {
            color: Some(Color::from_rgb(0.38, 0.65, 0.98)),
            font: None,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RightTab {
    Files,
    Media,
    Network,
    Settings,
}

#[derive(Clone, Debug)]
enum ContextMenuTarget {
    Composer,
    Search,
    Invite,
    Upload,
    Message { msg_idx: usize },
}

#[derive(Clone, Debug)]
struct ChannelView {
    id: String,
    name: String,
}

#[derive(Clone, Debug)]
struct PeerView {
    node_id: Vec<u8>,
    is_self: bool,
    display_name: String,
    is_light: bool,
    online: bool,
    link: String,
    rtt_ms: u32,
    effective_mtu: u32,
    endpoints: String,
}

enum RenderedBlock {
    Text {
        content: text_editor::Content,
        is_quote: bool,
        bullet: Option<String>,
        has_inline_md: bool,
    },
    Code {
        lang: String,
        raw_code: String,
        content: text_editor::Content,
    },
}

struct MessageView {
    event_id: Vec<u8>,
    short_id: String,
    channel_id: String,
    sender: String,
    hlc_physical_ms: u64,
    hlc_logical: u32,
    body: String,
    is_edited: bool,
    is_deleted: bool,
    is_self: bool,
    attachment_file_id: Vec<u8>,
    attachment_short: String,
    attachment_filename: String,
    attachment_mime: String,
    attachment_local_path: String,
    attachment_ready: bool,
    reply_to_event_id: Vec<u8>,
    reply_to_sender: String,
    reply_to_preview: String,
    blocks: Vec<RenderedBlock>,
    links: Vec<(String, String)>,
}

impl MessageView {
    fn matches_proto(&self, m: &ipc::ChatMessage) -> bool {
        let next_body = if m.is_deleted { "" } else { m.body_text.as_str() };
        self.event_id == m.event_id
            && self.sender == m.sender_name
            && self.body == next_body
            && self.is_edited == m.is_edited
            && self.is_deleted == m.is_deleted
            && self.attachment_ready == m.attachment_ready
            && self.attachment_local_path == m.attachment_local_path
    }

    fn from_proto(m: &ipc::ChatMessage) -> Self {
        let hex = encode_hex(&m.event_id);
        let short_id: String = hex.chars().take(12).collect();
        let attachment_short = if m.attachment_file_id.len() == 32 {
            encode_hex(&m.attachment_file_id).chars().take(8).collect()
        } else {
            String::new()
        };
        let body = if m.is_deleted {
            String::new()
        } else {
            m.body_text.clone()
        };
        let (blocks, links) = build_rendered_blocks(&body);
        Self {
            event_id: m.event_id.clone(),
            short_id,
            channel_id: m.channel_id.clone(),
            sender: m.sender_name.clone(),
            hlc_physical_ms: m.hlc_physical_ms,
            hlc_logical: m.hlc_logical,
            body,
            is_edited: m.is_edited,
            is_deleted: m.is_deleted,
            is_self: m.is_self,
            attachment_file_id: m.attachment_file_id.clone(),
            attachment_short,
            attachment_filename: m.attachment_filename.clone(),
            attachment_mime: m.attachment_mime.clone(),
            attachment_local_path: m.attachment_local_path.clone(),
            attachment_ready: m.attachment_ready,
            reply_to_event_id: m.reply_to_event_id.clone(),
            reply_to_sender: m.reply_to_sender.clone(),
            reply_to_preview: m.reply_to_preview.clone(),
            blocks,
            links,
        }
    }

    fn is_image(&self) -> bool {
        let m = self.attachment_mime.to_ascii_lowercase();
        if m.starts_with("image/") {
            return true;
        }
        let n = self.attachment_filename.to_ascii_lowercase();
        n.ends_with(".png")
            || n.ends_with(".jpg")
            || n.ends_with(".jpeg")
            || n.ends_with(".webp")
            || n.ends_with(".gif")
            || n.ends_with(".bmp")
    }

    fn selected_text(&self) -> Option<String> {
        for b in &self.blocks {
            let sel = match b {
                RenderedBlock::Text { content, .. } => content.selection(),
                RenderedBlock::Code { content, .. } => content.selection(),
            };
            if let Some(s) = sel
                && !s.is_empty()
            {
                return Some(s);
            }
        }
        None
    }

    fn first_code_block(&self) -> Option<&str> {
        self.blocks.iter().find_map(|b| match b {
            RenderedBlock::Code { raw_code, .. } => Some(raw_code.as_str()),
            _ => None,
        })
    }
}

fn text_has_inline_md(s: &str) -> bool {
    s.contains('`')
        || s.contains('*')
        || s.contains("~~")
        || s.contains("http://")
        || s.contains("https://")
}

fn build_rendered_blocks(body: &str) -> (Vec<RenderedBlock>, Vec<(String, String)>) {
    if body.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let parsed = parse_markdown(body);
    let mut out = Vec::with_capacity(parsed.len());
    let mut links: Vec<(String, String)> = Vec::new();
    let mut collect_links = |spans: &[MdSpan]| {
        for sp in spans {
            if let MdSpan::Link { label, url } = sp
                && (url.starts_with("https://") || url.starts_with("http://"))
                && !links.iter().any(|(_, u)| u == url)
            {
                links.push((label.clone(), url.clone()));
            }
        }
    };
    // Merge consecutive Paragraph + ListItem blocks into ONE selectable text_editor block:
    // 1) allows drag-selecting across entire formatted lists cleanly,
    // 2) drastically cuts cosmic-text text_editor count (fixes Surface Go CPU freeze!).
    let mut merged_lines: Vec<String> = Vec::new();
    let flush_merged = |lines: &mut Vec<String>, out: &mut Vec<RenderedBlock>| {
        if lines.is_empty() {
            return;
        }
        let combined = lines.join("\n");
        lines.clear();
        let has_inline_md = text_has_inline_md(&combined);
        out.push(RenderedBlock::Text {
            content: text_editor::Content::with_text(&combined),
            is_quote: false,
            bullet: None,
            has_inline_md,
        });
    };
    for blk in parsed {
        match blk {
            MdBlock::CodeBlock { lang, code } => {
                flush_merged(&mut merged_lines, &mut out);
                let content = text_editor::Content::with_text(&code);
                out.push(RenderedBlock::Code {
                    lang,
                    raw_code: code,
                    content,
                });
            }
            MdBlock::Quote(spans) => {
                flush_merged(&mut merged_lines, &mut out);
                collect_links(&spans);
                let plain = spans_to_plain(&spans);
                let has_inline_md = text_has_inline_md(&plain);
                out.push(RenderedBlock::Text {
                    content: text_editor::Content::with_text(&plain),
                    is_quote: true,
                    bullet: None,
                    has_inline_md,
                });
            }
            MdBlock::ListItem { bullet, spans } => {
                collect_links(&spans);
                let plain = spans_to_plain(&spans);
                merged_lines.push(format!("{bullet} {plain}"));
            }
            MdBlock::Paragraph(spans) => {
                collect_links(&spans);
                let plain = spans_to_plain(&spans);
                merged_lines.push(plain);
            }
        }
    }
    flush_merged(&mut merged_lines, &mut out);
    if out.is_empty() {
        out.push(RenderedBlock::Text {
            content: text_editor::Content::with_text(body),
            is_quote: false,
            bullet: None,
            has_inline_md: text_has_inline_md(body),
        });
    }
    (out, links)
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

#[derive(Clone, Debug)]
enum DaemonUpdate {
    Connected {
        daemon_version: String,
        cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
    },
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
    ChatReceived(ipc::ChatMessage),
    ChunkProgress(String),
    VoiceState {
        active: bool,
        muted: bool,
        deafened: bool,
        ptt_mode: bool,
        master_volume: f32,
        #[allow(dead_code)]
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
        udp_packets_total: u64,
    },
    RouteDiag {
        lines: Vec<String>,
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

enum DaemonCmd {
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
        target_node_id: Vec<u8>,
        bitrate_mbps: u32,
        fps: u32,
    },
}

#[derive(Debug, Clone)]
enum Message {
    Daemon(DaemonUpdate),
    ReconnectIpc,
    Refresh,
    SelectChannel(String),
    NewChannelChanged(String),
    CreateChannel,
    PromptDeleteChannel,
    CancelDeleteChannel,
    ConfirmDeleteChannel {
        move_messages_to_general: bool,
    },
    SearchChanged(String),
    SearchSubmit,
    ComposerAction(text_editor::Action),
    ComposerUndo,
    ComposerRedo,
    MessageBlockAction {
        msg_idx: usize,
        block_idx: usize,
        action: text_editor::Action,
    },
    SubmitChat,
    StartEdit {
        event_id: Vec<u8>,
        short_id: String,
        body: String,
    },
    CancelEdit,
    StartReply {
        event_id: Vec<u8>,
        sender: String,
        preview: String,
    },
    CancelReply,
    PickImage,
    ImagePicked(Option<String>),
    ClearPendingImage,
    OpenImage(String),
    LoadOlderMessages,
    DisplayNameInputChanged(String),
    SaveDisplayName,
    DeleteChat(Vec<u8>),
    ToggleTimestamp(Vec<u8>),
    ChatScrolled(scrollable::Viewport),
    JumpToBottom,
    JumpToMessage(Vec<u8>),
    OpenContextMenu(ContextMenuTarget),
    CloseContextMenu,
    CopyText(String, bool),
    ContextComposerCut,
    ContextComposerCopy,
    ContextComposerPaste,
    ContextComposerSelectAll,
    ContextInputPaste(ContextMenuTarget),
    ClipboardPasted {
        target: ContextMenuTarget,
        text: Option<String>,
    },
    ContextInputClear(ContextMenuTarget),
    InitCluster,
    CreateInvite,
    InviteInputChanged(String),
    JoinCluster,
    ReconnectPeers,
    SelectBindAdapter(String),
    SelectTab(RightTab),
    SetLanguage(LanguagePref),
    UploadPathChanged(String),
    UploadFile,
    FetchFile {
        file_id: Vec<u8>,
        filename: String,
    },
    DeleteFile(Vec<u8>),
    RemovePeer(Vec<u8>),
    OpenUrl(String),
    ClipboardImageChecked(Option<String>),
    SetBitrate(u32),
    SetFps(u32),
    CycleMediaTarget,
    VoiceAction(String),
    SetVoiceQuality(String),
    SetVoiceMasterVol(f32),
    SetVoiceVad(f32),
    ToggleVoicePttPressed,
    SetPeerMix {
        node_id: Vec<u8>,
        volume: f32,
        muted: bool,
    },
    ForzaCycleProfile,
    ToggleForzaMode,
    ToggleForzaMirror,
    ToggleForzaDualPk,
    ToggleForzaControls,
    ForzaVsync,
    ForzaCmd(String, u32),
    ForzaToggleUnit,
    ForzaToggleRecord,
    ForzaSendReport,
    ForzaLaunchHud,
    DiagnoseRoutes,
    ScreenShareAction(String),
    RefreshAdapters,
    RuntimeEvent(IcedEvent),
}

struct App {
    socket_path: PathBuf,
    conn_epoch: u64,
    cmd_tx: Option<mpsc::UnboundedSender<DaemonCmd>>,
    ui_state: UiState,
    notifier: OsNotifier,
    connected_version: Option<String>,
    offline_reason: Option<String>,
    node_summary: String,
    scale_factor: f32,
    logical_size: Size,
    active_channel: String,
    channels: Vec<ChannelView>,
    new_channel_input: String,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    has_older_messages: bool,
    expanded_timestamps: HashSet<Vec<u8>>,
    chat_scroll_id: iced::widget::Id,
    chat_at_bottom: bool,
    chat_scroll_fraction: f32,
    chat_needs_initial_scroll: bool,
    last_chat_vp_h: f32,
    window_focused: bool,
    highlighted_event_id: Option<(Vec<u8>, Instant)>,
    pending_jump_event_id: Option<Vec<u8>>,
    unread_below: u32,
    sticky_date_label: String,
    context_menu: Option<ContextMenuTarget>,
    files: Vec<FileView>,
    adapters: Vec<AdapterView>,
    right_tab: RightTab,
    search_query: String,
    composer_content: text_editor::Content,
    composer_undo_stack: Vec<String>,
    composer_redo_stack: Vec<String>,
    composer_last_edit_at: Option<std::time::Instant>,
    composer_last_was_delete: bool,
    editing_target: Option<(Vec<u8>, String)>,
    reply_target: Option<(Vec<u8>, String, String)>,
    pending_image_path: Option<String>,
    display_name_input: String,
    local_display_name: String,
    forza_udp_ports: Vec<u32>,
    forza_packets_total: u64,
    confirm_delete_channel: bool,
    upload_path_input: String,
    chunk_progress: String,
    invite_input: String,
    last_invite: String,
    voice_active: bool,
    voice_muted: bool,
    voice_deafened: bool,
    voice_ptt_mode: bool,
    voice_ptt_pressed: bool,
    voice_master_vol: f32,
    voice_vad_db: f32,
    voice_quality: String,
    peer_mix: HashMap<Vec<u8>, (f32, bool)>,
    forza_mode: bool,
    forza: forza_view::ForzaDashboardState,
    route_diag_lines: Vec<String>,
    route_diag_json: String,
    route_has_hijack: bool,
    screen_sharing: bool,
    screen_watching: bool,
    screen_codec: String,
    screen_mtu: u32,
    screen_zero_copy: bool,
    share_bitrate_mbps: u32,
    share_fps: u32,
    media_target_node_id: Vec<u8>,
    media_target_label: Option<String>,
    telemetry_summary: Option<String>,
    action_banner: String,
    ime_preedit_active: bool,
}

fn iced_ghost_btn(danger: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if hovered {
                Some(Background::Color(if danger {
                    Color::from_rgb(0.24, 0.08, 0.12)
                } else {
                    Color::from_rgb(0.12, 0.18, 0.27)
                }))
            } else {
                None
            },
            text_color: if hovered {
                if danger {
                    Color::from_rgb(0.99, 0.65, 0.65)
                } else {
                    Color::from_rgb(0.95, 0.97, 1.0)
                }
            } else {
                Color::from_rgb(0.55, 0.62, 0.72)
            },
            border: Border {
                radius: 5.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

impl App {
    fn strings(&self) -> &'static Strings {
        Strings::for_pref(self.ui_state.language)
    }

    fn record_composer_undo(&mut self, prev: String, is_delete: bool, force_boundary: bool) {
        let now = std::time::Instant::now();
        let coalesce = !force_boundary
            && is_delete == self.composer_last_was_delete
            && self
                .composer_last_edit_at
                .is_some_and(|t| now.saturating_duration_since(t) <= std::time::Duration::from_millis(700))
            && !self.composer_undo_stack.is_empty();
        if !coalesce && self.composer_undo_stack.last().map(String::as_str) != Some(prev.as_str()) {
            self.composer_undo_stack.push(prev);
            if self.composer_undo_stack.len() > 128 {
                self.composer_undo_stack.remove(0);
            }
        }
        self.composer_redo_stack.clear();
        self.composer_last_edit_at = Some(now);
        self.composer_last_was_delete = is_delete;
    }

    fn boot(socket_path: PathBuf) -> (Self, Task<Message>) {
        let ui_state = UiState::load();
        let ui_state_vol_init = ui_state.voice_master_volume;
        let ui_state_preset_init = ui_state.voice_quality_preset.clone();
        let app = Self {
            socket_path,
            conn_epoch: 1,
            cmd_tx: None,
            ui_state,
            notifier: OsNotifier::new("org.wireloom.ui.iced"),
            connected_version: None,
            offline_reason: None,
            node_summary: String::new(),
            scale_factor: 1.0,
            logical_size: Size::new(1340.0, 860.0),
            active_channel: "general".into(),
            channels: vec![ChannelView {
                id: "general".into(),
                name: "general".into(),
            }],
            new_channel_input: String::new(),
            peers: Vec::new(),
            messages: Vec::new(),
            has_older_messages: false,
            expanded_timestamps: HashSet::new(),
            chat_scroll_id: iced::widget::Id::unique(),
            chat_at_bottom: true,
            chat_scroll_fraction: 1.0,
            chat_needs_initial_scroll: true,
            last_chat_vp_h: 0.0,
            window_focused: true,
            highlighted_event_id: None,
            pending_jump_event_id: None,
            unread_below: 0,
            sticky_date_label: String::new(),
            context_menu: None,
            files: Vec::new(),
            adapters: Vec::new(),
            right_tab: RightTab::Files,
            search_query: String::new(),
            composer_content: text_editor::Content::new(),
            composer_undo_stack: Vec::new(),
            composer_redo_stack: Vec::new(),
            composer_last_edit_at: None,
            composer_last_was_delete: false,
            editing_target: None,
            reply_target: None,
            pending_image_path: None,
            display_name_input: String::new(),
            local_display_name: String::new(),
            forza_udp_ports: vec![5300, 5555],
            forza_packets_total: 0,
            confirm_delete_channel: false,
            upload_path_input: String::new(),
            chunk_progress: String::new(),
            invite_input: String::new(),
            last_invite: String::new(),
            voice_active: false,
            voice_muted: false,
            voice_deafened: false,
            voice_ptt_mode: false,
            voice_ptt_pressed: false,
            voice_master_vol: ui_state_vol_init,
            voice_vad_db: -45.0,
            voice_quality: ui_state_preset_init,
            peer_mix: HashMap::new(),
            forza_mode: false,
            forza: forza_view::ForzaDashboardState::default(),
            route_diag_lines: Vec::new(),
            route_diag_json: String::new(),
            route_has_hijack: false,
            screen_sharing: false,
            screen_watching: false,
            screen_codec: String::new(),
            screen_mtu: 1408,
            screen_zero_copy: false,
            share_bitrate_mbps: 50,
            share_fps: 60,
            media_target_node_id: Vec::new(),
            media_target_label: None,
            telemetry_summary: None,
            action_banner: String::new(),
            ime_preedit_active: false,
        };
        (app, Task::none())
    }

    fn send_cmd(&self, cmd: DaemonCmd) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(cmd);
        }
    }

    fn refresh_now(&self, refresh_adapters: bool) {
        self.send_cmd(DaemonCmd::Refresh {
            channel_id: self.active_channel.clone(),
            search_query: self.search_query.clone(),
            refresh_adapters,
        });
    }

    fn save_current_channel_scroll(&mut self) {
        let state = ChannelScrollState {
            at_bottom: self.chat_at_bottom,
            fraction: self.chat_scroll_fraction,
            anchor_event_id: String::new(),
        };
        if self.ui_state.set_scroll(&self.active_channel, state) {
            self.ui_state.save();
        }
    }

    fn restore_scroll_task(&mut self) -> Task<Message> {
        if let Some(saved) = self.ui_state.get_scroll(&self.active_channel).cloned()
            && !saved.at_bottom
            && !self.messages.is_empty()
        {
            self.chat_at_bottom = false;
            self.chat_scroll_fraction = saved.fraction.clamp(0.0, 1.0);
            self.recompute_sticky_date();
            return operation::snap_to(
                self.chat_scroll_id.clone(),
                scrollable::RelativeOffset {
                    x: 0.0,
                    y: self.chat_scroll_fraction,
                },
            );
        }
        self.chat_at_bottom = true;
        self.chat_scroll_fraction = 1.0;
        self.unread_below = 0;
        self.sticky_date_label.clear();
        self.notifier.dismiss_channel(&self.active_channel);
        operation::snap_to_end(self.chat_scroll_id.clone())
    }

    fn jump_to_message_task(&mut self, target_eid: &[u8]) -> Task<Message> {
        if target_eid.is_empty() {
            return Task::none();
        }
        if let Some(idx) = self.messages.iter().position(|m| m.event_id == target_eid) {
            let max_idx = self.messages.len().saturating_sub(1).max(1);
            let frac = ((idx as f32) / (max_idx as f32)).clamp(0.0, 1.0);
            self.chat_at_bottom = frac >= 0.985;
            self.chat_scroll_fraction = frac;
            self.highlighted_event_id = Some((target_eid.to_vec(), Instant::now()));
            self.pending_jump_event_id = None;
            self.recompute_sticky_date();
            return operation::snap_to(
                self.chat_scroll_id.clone(),
                scrollable::RelativeOffset { x: 0.0, y: frac },
            );
        }
        if self.has_older_messages
            && let Some(oldest) = self.messages.first()
        {
            self.pending_jump_event_id = Some(target_eid.to_vec());
            self.send_cmd(DaemonCmd::LoadOlderMessages {
                channel_id: self.active_channel.clone(),
                before_hlc_physical_ms: oldest.hlc_physical_ms,
                before_hlc_logical: oldest.hlc_logical,
                before_event_id: oldest.event_id.clone(),
            });
        }
        Task::none()
    }

    fn recompute_sticky_date(&mut self) {
        if self.chat_at_bottom || self.messages.is_empty() {
            self.sticky_date_label.clear();
            return;
        }
        let max_idx = self.messages.len().saturating_sub(1);
        let top_idx = ((self.chat_scroll_fraction.clamp(0.0, 1.0) * max_idx as f32).floor()
            as usize)
            .min(max_idx);
        let ms = self.messages[top_idx].hlc_physical_ms;
        self.sticky_date_label = format_date_pill(ms, self.ui_state.language.resolve());
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Daemon(upd) => match upd {
                DaemonUpdate::Connected {
                    daemon_version,
                    cmd_tx,
                } => {
                    self.connected_version = Some(daemon_version);
                    self.offline_reason = None;
                    self.cmd_tx = Some(cmd_tx);
                    self.refresh_now(true);
                }
                DaemonUpdate::Disconnected(reason) => {
                    self.connected_version = None;
                    self.offline_reason = Some(reason);
                    self.cmd_tx = None;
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
                    self.node_summary = node_summary;
                    if !local_display_name.is_empty() && self.local_display_name != local_display_name {
                        self.local_display_name = local_display_name.clone();
                        if self.display_name_input.trim().is_empty() {
                            self.display_name_input = local_display_name;
                        }
                    }
                    if !channels.is_empty() {
                        self.channels = channels;
                    }
                    self.peers = peers;
                    // Reuse unchanged MessageViews so peer/presence refreshes never destroy & rebuild
                    // 200+ cosmic-text text_editor widgets (fixes Surface Go CPU freeze!).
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
                            next_msgs.push(MessageView::from_proto(m));
                        }
                    }
                    self.messages = next_msgs;
                    self.has_older_messages = has_more_messages;
                    self.files = files;
                    self.adapters = adapters;
                    if self.chat_needs_initial_scroll {
                        self.chat_needs_initial_scroll = false;
                        return self.restore_scroll_task();
                    } else if self.chat_at_bottom {
                        return operation::snap_to_end(self.chat_scroll_id.clone());
                    } else {
                        self.recompute_sticky_date();
                    }
                }
                DaemonUpdate::OlderMessages {
                    channel_id,
                    messages,
                    has_more,
                } => {
                    if channel_id == self.active_channel {
                        let mut existing_ids: HashSet<Vec<u8>> =
                            self.messages.iter().map(|m| m.event_id.clone()).collect();
                        let mut older_views: Vec<MessageView> = Vec::with_capacity(messages.len());
                        for m in &messages {
                            if existing_ids.insert(m.event_id.clone()) {
                                older_views.push(MessageView::from_proto(m));
                            }
                        }
                        older_views.append(&mut self.messages);
                        self.messages = older_views;
                        self.has_older_messages = has_more;
                        if let Some(pending) = self.pending_jump_event_id.clone() {
                            if self.messages.iter().any(|m| m.event_id == pending) {
                                return self.jump_to_message_task(&pending);
                            } else if !has_more {
                                self.pending_jump_event_id = None;
                            }
                        }
                    }
                }
                DaemonUpdate::ChatReceived(raw_msg) => {
                    let is_remote_new = !raw_msg.is_self && !raw_msg.is_deleted && !raw_msg.is_edited;
                    let already_seen = self.messages.iter().any(|x| x.event_id == raw_msg.event_id);
                    let actively_reading = self.window_focused
                        && self.chat_at_bottom
                        && raw_msg.channel_id == self.active_channel;
                    if is_remote_new && !already_seen && !actively_reading {
                        let notify_body = if raw_msg.body_text.trim().is_empty() && !raw_msg.attachment_filename.is_empty() {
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
                    let view = MessageView::from_proto(&raw_msg);
                    if view.channel_id == self.active_channel
                        && self.search_query.trim().is_empty()
                    {
                        if let Some(existing) = self
                            .messages
                            .iter_mut()
                            .find(|x| x.event_id == view.event_id)
                        {
                            *existing = view;
                        } else {
                            let is_self = view.is_self;
                            self.messages.push(view);
                            if self.chat_at_bottom || is_self {
                                self.chat_at_bottom = true;
                                self.chat_scroll_fraction = 1.0;
                                self.unread_below = 0;
                                self.sticky_date_label.clear();
                                return operation::snap_to_end(self.chat_scroll_id.clone());
                            } else {
                                self.unread_below = self.unread_below.saturating_add(1);
                            }
                        }
                    } else if view.channel_id == self.active_channel {
                        self.refresh_now(false);
                    }
                }
                DaemonUpdate::ChunkProgress(p) => self.chunk_progress = p,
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
                    self.voice_master_vol = master_volume;
                    if vad_threshold_db < -1.0 {
                        self.voice_vad_db = vad_threshold_db.clamp(-80.0, -10.0);
                    }
                    self.voice_quality = quality_preset;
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
                    udp_packets_total,
                } => {
                    self.forza.streaming = active;
                    self.forza.udp_listening = udp_listening;
                    self.forza.demo_active = demo_active;
                    self.forza.demo_dual = demo_dual;
                    self.forza.demo_hz = demo_hz;
                    self.forza.use_imperial = use_imperial;
                    self.forza.recording = recording;
                    self.forza.game_profile = game_profile;
                    if !udp_ports.is_empty() {
                        self.forza_udp_ports = udp_ports;
                    }
                    self.forza_packets_total = udp_packets_total;
                    if !shm_path.is_empty() {
                        self.forza.shm_path = Some(shm_path);
                    }
                    self.forza.force_refresh();
                    if !active {
                        self.forza.rate.reset();
                    }
                }
                DaemonUpdate::RouteDiag {
                    lines,
                    sing_box_json,
                    has_hijack,
                } => {
                    self.route_diag_lines = lines;
                    self.route_diag_json = sing_box_json;
                    self.route_has_hijack = has_hijack;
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
                    screen_sharing,
                    screen_watching,
                } => {
                    self.telemetry_summary = text;
                    self.voice_active = voice_active;
                    self.screen_sharing = screen_sharing;
                    self.screen_watching = screen_watching;
                }
                DaemonUpdate::Banner(b) => self.action_banner = b,
                DaemonUpdate::InviteGenerated(inv) => {
                    self.last_invite = inv;
                    self.refresh_now(false);
                }
            },
            Message::ReconnectIpc => {
                self.conn_epoch = self.conn_epoch.wrapping_add(1);
                self.connected_version = None;
                self.offline_reason = None;
                self.cmd_tx = None;
            }
            Message::Refresh | Message::SearchSubmit => self.refresh_now(false),
            Message::RefreshAdapters => self.refresh_now(true),
            Message::SelectChannel(ch) => {
                if ch != self.active_channel {
                    self.save_current_channel_scroll();
                    self.active_channel = ch;
                    self.editing_target = None;
                    self.reply_target = None;
                    self.confirm_delete_channel = false;
                    self.context_menu = None;
                    self.unread_below = 0;
                    self.chat_needs_initial_scroll = true;
                    self.notifier.dismiss_channel(&self.active_channel);
                    self.refresh_now(false);
                }
            }
            Message::NewChannelChanged(s) => self.new_channel_input = s,
            Message::CreateChannel => {
                let id = self
                    .new_channel_input
                    .trim()
                    .trim_start_matches('#')
                    .to_ascii_lowercase()
                    .replace(' ', "-");
                if !id.is_empty() {
                    self.save_current_channel_scroll();
                    self.active_channel = id.clone();
                    self.confirm_delete_channel = false;
                    self.new_channel_input.clear();
                    self.chat_needs_initial_scroll = true;
                    self.send_cmd(DaemonCmd::CreateChannel { channel_id: id });
                }
            }
            Message::PromptDeleteChannel => {
                if self.active_channel != "general" {
                    self.confirm_delete_channel = true;
                }
            }
            Message::CancelDeleteChannel => self.confirm_delete_channel = false,
            Message::ConfirmDeleteChannel {
                move_messages_to_general,
            } => {
                let ch = self.active_channel.clone();
                self.confirm_delete_channel = false;
                if ch != "general" {
                    self.active_channel = "general".into();
                    self.editing_target = None;
                    self.chat_needs_initial_scroll = true;
                    self.send_cmd(DaemonCmd::DeleteChannel {
                        channel_id: ch,
                        move_messages_to_general,
                    });
                }
            }
            Message::SearchChanged(q) => self.search_query = q,
            Message::ComposerAction(action) => {
                self.context_menu = None;
                let is_edit = action.is_edit();
                let (prev_text, is_del, force_boundary) = if is_edit {
                    let is_d = matches!(
                        action,
                        text_editor::Action::Edit(
                            text_editor::Edit::Backspace | text_editor::Edit::Delete
                        )
                    );
                    let force = matches!(
                        action,
                        text_editor::Action::Edit(
                            text_editor::Edit::Enter | text_editor::Edit::Paste(_)
                        )
                    ) || matches!(
                        action,
                        text_editor::Action::Edit(text_editor::Edit::Insert(c))
                            if c.is_whitespace()
                    ) || self.composer_content.selection().is_some_and(|s| !s.is_empty());
                    (Some(self.composer_content.text()), is_d, force)
                } else {
                    (None, false, false)
                };
                self.composer_content.perform(action);
                if let Some(prev) = prev_text
                    && self.composer_content.text() != prev
                {
                    self.record_composer_undo(prev, is_del, force_boundary);
                }
            }
            Message::ComposerUndo => {
                self.context_menu = None;
                if let Some(prev) = self.composer_undo_stack.pop() {
                    let cur = self.composer_content.text();
                    if self.composer_redo_stack.last().map(String::as_str) != Some(cur.as_str()) {
                        self.composer_redo_stack.push(cur);
                        if self.composer_redo_stack.len() > 128 {
                            self.composer_redo_stack.remove(0);
                        }
                    }
                    self.composer_content = text_editor::Content::with_text(&prev);
                    self.composer_content
                        .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                    self.composer_last_edit_at = None;
                }
            }
            Message::ComposerRedo => {
                self.context_menu = None;
                if let Some(next) = self.composer_redo_stack.pop() {
                    let cur = self.composer_content.text();
                    if self.composer_undo_stack.last().map(String::as_str) != Some(cur.as_str()) {
                        self.composer_undo_stack.push(cur);
                        if self.composer_undo_stack.len() > 128 {
                            self.composer_undo_stack.remove(0);
                        }
                    }
                    self.composer_content = text_editor::Content::with_text(&next);
                    self.composer_content
                        .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                    self.composer_last_edit_at = None;
                }
            }
            Message::MessageBlockAction {
                msg_idx,
                block_idx,
                action,
            } => {
                self.context_menu = None;
                // Strictly read-only: allow cursor movement, selection, click, drag, copy;
                // block edits so message history cannot be mutated locally.
                if !action.is_edit()
                    && let Some(msg) = self.messages.get_mut(msg_idx)
                    && let Some(blk) = msg.blocks.get_mut(block_idx)
                {
                    match blk {
                        RenderedBlock::Text { content, .. } => content.perform(action),
                        RenderedBlock::Code { content, .. } => content.perform(action),
                    }
                }
            }
            Message::SubmitChat => {
                if self.ime_preedit_active {
                    return Task::none();
                }
                let raw = self.composer_content.text();
                let trimmed = raw.trim().to_string();
                let img = self.pending_image_path.take().unwrap_or_default();
                if trimmed.is_empty() && img.is_empty() {
                    return Task::none();
                }
                if let Some((target_id, _)) = self.editing_target.take() {
                    self.send_cmd(DaemonCmd::EditMessage {
                        event_id: target_id,
                        new_body: trimmed,
                    });
                } else {
                    let reply_id = self
                        .reply_target
                        .take()
                        .map(|(eid, _, _)| eid)
                        .unwrap_or_default();
                    self.notifier.dismiss_channel(&self.active_channel);
                    self.send_cmd(DaemonCmd::SendMessage {
                        channel_id: self.active_channel.clone(),
                        body: trimmed,
                        reply_to_event_id: reply_id,
                        local_image_path: img,
                    });
                }
                self.composer_content = text_editor::Content::new();
                self.composer_undo_stack.clear();
                self.composer_redo_stack.clear();
                self.composer_last_edit_at = None;
            }
            Message::StartEdit {
                event_id,
                short_id,
                body,
            } => {
                self.context_menu = None;
                self.reply_target = None;
                self.editing_target = Some((event_id, short_id));
                self.composer_content = text_editor::Content::with_text(&body);
                self.composer_undo_stack.clear();
                self.composer_redo_stack.clear();
                self.composer_last_edit_at = None;
            }
            Message::CancelEdit => {
                self.editing_target = None;
                self.composer_content = text_editor::Content::new();
                self.composer_undo_stack.clear();
                self.composer_redo_stack.clear();
                self.composer_last_edit_at = None;
            }
            Message::StartReply {
                event_id,
                sender,
                preview,
            } => {
                self.context_menu = None;
                self.editing_target = None;
                self.reply_target = Some((event_id, sender, preview));
            }
            Message::CancelReply => {
                self.reply_target = None;
            }
            Message::PickImage => {
                self.context_menu = None;
                return Task::perform(
                    tokio::task::spawn_blocking(pick_image_file),
                    |res| Message::ImagePicked(res.ok().flatten()),
                );
            }
            Message::ImagePicked(path_opt) => {
                if let Some(p) = path_opt
                    && !p.trim().is_empty()
                {
                    self.pending_image_path = Some(p);
                }
            }
            Message::ClearPendingImage => {
                self.pending_image_path = None;
            }
            Message::OpenImage(path) => {
                open_file_native(&path);
            }
            Message::LoadOlderMessages => {
                if let Some(oldest) = self.messages.first() {
                    self.send_cmd(DaemonCmd::LoadOlderMessages {
                        channel_id: self.active_channel.clone(),
                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                        before_hlc_logical: oldest.hlc_logical,
                        before_event_id: oldest.event_id.clone(),
                    });
                }
            }
            Message::DisplayNameInputChanged(s) => {
                self.display_name_input = s;
            }
            Message::SaveDisplayName => {
                let name = self.display_name_input.trim().to_string();
                if !name.is_empty() {
                    self.send_cmd(DaemonCmd::SetDisplayName { display_name: name });
                }
            }
            Message::DeleteChat(event_id) => {
                self.context_menu = None;
                self.send_cmd(DaemonCmd::DeleteMessage { event_id });
            }
            Message::ToggleTimestamp(event_id) => {
                self.context_menu = None;
                if !self.expanded_timestamps.remove(&event_id) {
                    self.expanded_timestamps.insert(event_id);
                }
            }
            Message::ChatScrolled(vp) => {
                let vp_h = vp.bounds().height;
                let vp_changed = (vp_h - self.last_chat_vp_h).abs() > 1.5;
                self.last_chat_vp_h = vp_h;
                if vp_changed && self.chat_at_bottom {
                    self.chat_scroll_fraction = 1.0;
                    self.unread_below = 0;
                    self.sticky_date_label.clear();
                    return operation::snap_to_end(self.chat_scroll_id.clone());
                }
                let rel_y = vp.relative_offset().y.clamp(0.0, 1.0);
                let fits = vp.content_bounds().height <= vp_h + 2.0;
                self.chat_scroll_fraction = if fits { 1.0 } else { rel_y };
                let was_at_bottom = self.chat_at_bottom;
                self.chat_at_bottom = fits || rel_y >= 0.985;
                if self.chat_at_bottom {
                    self.unread_below = 0;
                    self.sticky_date_label.clear();
                    if !was_at_bottom && self.window_focused {
                        self.notifier.dismiss_channel(&self.active_channel);
                    }
                } else {
                    self.recompute_sticky_date();
                }
            }
            Message::JumpToBottom => {
                self.chat_at_bottom = true;
                self.chat_scroll_fraction = 1.0;
                self.unread_below = 0;
                self.sticky_date_label.clear();
                self.notifier.dismiss_channel(&self.active_channel);
                return operation::snap_to_end(self.chat_scroll_id.clone());
            }
            Message::JumpToMessage(target_eid) => {
                return self.jump_to_message_task(&target_eid);
            }
            Message::OpenContextMenu(target) => {
                self.context_menu = Some(target);
            }
            Message::CloseContextMenu => {
                self.context_menu = None;
            }
            Message::CopyText(text_val, is_code) => {
                self.context_menu = None;
                let s = self.strings();
                self.action_banner = if is_code {
                    s.code_copied.to_string()
                } else {
                    s.text_copied.to_string()
                };
                return iced::clipboard::write(text_val);
            }
            Message::ContextComposerCopy => {
                self.context_menu = None;
                let txt = self
                    .composer_content
                    .selection()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| self.composer_content.text());
                if !txt.is_empty() {
                    self.action_banner = self.strings().text_copied.to_string();
                    return iced::clipboard::write(txt);
                }
            }
            Message::ContextComposerCut => {
                self.context_menu = None;
                if let Some(sel) = self.composer_content.selection().filter(|s| !s.is_empty()) {
                    let prev = self.composer_content.text();
                    self.composer_content
                        .perform(text_editor::Action::Edit(text_editor::Edit::Delete));
                    self.record_composer_undo(prev, true, true);
                    self.action_banner = self.strings().text_copied.to_string();
                    return iced::clipboard::write(sel);
                }
            }
            Message::ContextComposerPaste => {
                self.context_menu = None;
                return Task::perform(
                    tokio::task::spawn_blocking(read_clipboard_image_to_file),
                    |res| Message::ClipboardImageChecked(res.ok().flatten()),
                );
            }
            Message::ClipboardImageChecked(Some(path)) => {
                self.pending_image_path = Some(path);
            }
            Message::ClipboardImageChecked(None) => {
                return iced::clipboard::read().map(|text| Message::ClipboardPasted {
                    target: ContextMenuTarget::Composer,
                    text,
                });
            }
            Message::ContextComposerSelectAll => {
                self.context_menu = None;
                self.composer_content
                    .perform(text_editor::Action::SelectAll);
            }
            Message::ContextInputPaste(target) => {
                self.context_menu = None;
                return iced::clipboard::read()
                    .map(move |text| Message::ClipboardPasted { target: target.clone(), text });
            }
            Message::ClipboardPasted { target, text } => {
                if let Some(clip) = text
                    && !clip.is_empty()
                {
                    match target {
                        ContextMenuTarget::Composer => {
                            if let Some(img_path) = extract_image_path_from_text(&clip) {
                                self.pending_image_path = Some(img_path);
                            } else {
                                let prev = self.composer_content.text();
                                self.composer_content.perform(text_editor::Action::Edit(
                                    text_editor::Edit::Paste(Arc::new(clip)),
                                ));
                                self.record_composer_undo(prev, false, true);
                            }
                        }
                        ContextMenuTarget::Search => self.search_query.push_str(clip.trim()),
                        ContextMenuTarget::Invite => self.invite_input.push_str(clip.trim()),
                        ContextMenuTarget::Upload => self.upload_path_input.push_str(clip.trim()),
                        ContextMenuTarget::Message { .. } => {}
                    }
                }
            }
            Message::OpenUrl(url) => {
                open_url_native(&url);
            }
            Message::ContextInputClear(target) => {
                self.context_menu = None;
                match target {
                    ContextMenuTarget::Search => self.search_query.clear(),
                    ContextMenuTarget::Invite => self.invite_input.clear(),
                    ContextMenuTarget::Upload => self.upload_path_input.clear(),
                    _ => {}
                }
            }
            Message::InitCluster => self.send_cmd(DaemonCmd::InitCluster),
            Message::CreateInvite => self.send_cmd(DaemonCmd::CreateInvite),
            Message::InviteInputChanged(v) => self.invite_input = v,
            Message::JoinCluster => {
                let code = self.invite_input.trim().to_string();
                if !code.is_empty() {
                    self.send_cmd(DaemonCmd::JoinCluster { invite: code });
                    self.invite_input.clear();
                }
            }
            Message::ReconnectPeers => self.send_cmd(DaemonCmd::ReconnectPeers),
            Message::SelectTab(tab) => {
                self.right_tab = tab;
                self.context_menu = None;
                if tab == RightTab::Network {
                    self.refresh_now(true);
                } else if tab != RightTab::Settings {
                    self.refresh_now(false);
                }
            }
            Message::SetLanguage(pref) => {
                self.ui_state.language = pref;
                self.ui_state.save();
                self.recompute_sticky_date();
                self.action_banner = self.strings().settings_saved.to_string();
            }
            Message::UploadPathChanged(p) => self.upload_path_input = p,
            Message::UploadFile => {
                let path = self.upload_path_input.trim().trim_matches('"').to_string();
                if !path.is_empty() {
                    self.send_cmd(DaemonCmd::PutFile {
                        channel_id: self.active_channel.clone(),
                        local_path: path,
                    });
                    self.upload_path_input.clear();
                }
            }
            Message::FetchFile { file_id, filename } => {
                self.send_cmd(DaemonCmd::FetchFile { file_id, filename });
            }
            Message::DeleteFile(file_id) => {
                self.send_cmd(DaemonCmd::DeleteFile { file_id });
            }
            Message::RemovePeer(node_id) => {
                self.send_cmd(DaemonCmd::RemovePeer { node_id });
            }
            Message::SetBitrate(mbps) => self.share_bitrate_mbps = mbps,
            Message::SetFps(fps) => self.share_fps = fps,
            Message::CycleMediaTarget => {
                let remote_peers: Vec<&PeerView> =
                    self.peers.iter().filter(|p| !p.is_self).collect();
                if remote_peers.is_empty() {
                    self.media_target_node_id.clear();
                    self.media_target_label = None;
                } else if self.media_target_node_id.is_empty() {
                    let first = remote_peers[0];
                    self.media_target_node_id = first.node_id.clone();
                    self.media_target_label = Some(first.display_name.clone());
                } else if let Some(pos) = remote_peers
                    .iter()
                    .position(|p| p.node_id == self.media_target_node_id)
                {
                    if pos + 1 < remote_peers.len() {
                        let next = remote_peers[pos + 1];
                        self.media_target_node_id = next.node_id.clone();
                        self.media_target_label = Some(next.display_name.clone());
                    } else {
                        self.media_target_node_id.clear();
                        self.media_target_label = None;
                    }
                } else {
                    self.media_target_node_id.clear();
                    self.media_target_label = None;
                }
            }
            Message::VoiceAction(action) => self.send_cmd(DaemonCmd::VoiceAction {
                action,
                room_id: "general".into(),
                flag: self.voice_ptt_mode,
                volume: self.voice_master_vol,
                vad_threshold_db: self.voice_vad_db,
                quality_preset: self.voice_quality.clone(),
                target_node_id: Vec::new(),
            }),
            Message::SetVoiceQuality(preset) => {
                self.voice_quality = preset.clone();
                self.ui_state.voice_quality_preset = preset.clone();
                self.ui_state.save();
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_quality".into(),
                    room_id: "general".into(),
                    flag: false,
                    volume: self.voice_master_vol,
                    vad_threshold_db: self.voice_vad_db,
                    quality_preset: preset,
                    target_node_id: Vec::new(),
                });
            }
            Message::SetVoiceMasterVol(vol) => {
                let v = (vol.clamp(0.0, 2.0) * 20.0).round() / 20.0;
                self.voice_master_vol = v;
                self.ui_state.voice_master_volume = v;
                self.ui_state.save();
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_master_volume".into(),
                    room_id: "general".into(),
                    flag: false,
                    volume: v,
                    vad_threshold_db: self.voice_vad_db,
                    quality_preset: self.voice_quality.clone(),
                    target_node_id: Vec::new(),
                });
            }
            Message::SetVoiceVad(db) => {
                let next = db.clamp(-80.0, -10.0);
                self.voice_vad_db = next;
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_vad_threshold".into(),
                    room_id: "general".into(),
                    flag: false,
                    volume: self.voice_master_vol,
                    vad_threshold_db: next,
                    quality_preset: self.voice_quality.clone(),
                    target_node_id: Vec::new(),
                });
            }
            Message::ToggleVoicePttPressed => {
                self.voice_ptt_pressed = !self.voice_ptt_pressed;
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_ptt_pressed".into(),
                    room_id: "general".into(),
                    flag: self.voice_ptt_pressed,
                    volume: self.voice_master_vol,
                    vad_threshold_db: self.voice_vad_db,
                    quality_preset: self.voice_quality.clone(),
                    target_node_id: Vec::new(),
                });
            }
            Message::SetPeerMix { node_id, volume, muted } => {
                let v = (volume.clamp(0.0, 2.0) * 20.0).round() / 20.0;
                self.peer_mix.insert(node_id.clone(), (v, muted));
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_peer_mix".into(),
                    room_id: "general".into(),
                    flag: muted,
                    volume: v,
                    vad_threshold_db: self.voice_vad_db,
                    quality_preset: self.voice_quality.clone(),
                    target_node_id: node_id,
                });
            }
            Message::ForzaCycleProfile => {
                let order = ["auto", "fh6", "fh5", "fh4", "fm"];
                let idx = order
                    .iter()
                    .position(|&p| p.eq_ignore_ascii_case(&self.forza.game_profile))
                    .unwrap_or(0);
                let next = order[(idx + 1) % order.len()].to_string();
                self.forza.game_profile = next.clone();
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: next,
                    use_imperial: None,
                    recording: None,
                    channel_id: self.active_channel.clone(),
                });
            }
            Message::ToggleForzaMode => {
                self.forza_mode = !self.forza_mode;
                if self.forza_mode {
                    self.send_cmd(DaemonCmd::ForzaAction {
                        action: "get_state".into(),
                        demo_hz: self.forza.demo_hz,
                        game_profile: self.forza.game_profile.clone(),
                        use_imperial: None,
                        recording: None,
                        channel_id: self.active_channel.clone(),
                    });
                    self.forza.force_refresh();
                } else {
                    self.forza.rate.reset();
                }
            }
            Message::ToggleForzaMirror => {
                self.ui_state.forza_chat_mirrored = !self.ui_state.forza_chat_mirrored;
                self.ui_state.save();
            }
            Message::ToggleForzaDualPk => {
                self.forza.dual_pk_mode = !self.forza.dual_pk_mode;
                self.forza.cache.clear();
            }
            Message::ToggleForzaControls => {
                self.forza.show_controls_drawer = !self.forza.show_controls_drawer;
            }
            Message::ForzaVsync => {
                let _ = self.forza.on_vsync_frame();
            }
            Message::ForzaCmd(action, hz) => {
                self.send_cmd(DaemonCmd::ForzaAction {
                    action,
                    demo_hz: hz,
                    game_profile: self.forza.game_profile.clone(),
                    use_imperial: None,
                    recording: None,
                    channel_id: self.active_channel.clone(),
                });
            }
            Message::ForzaToggleUnit => {
                let next = !self.forza.use_imperial;
                self.forza.use_imperial = next;
                self.forza.cache.clear();
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: self.forza.game_profile.clone(),
                    use_imperial: Some(next),
                    recording: None,
                    channel_id: self.active_channel.clone(),
                });
            }
            Message::ForzaToggleRecord => {
                let next = !self.forza.recording;
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: self.forza.game_profile.clone(),
                    use_imperial: None,
                    recording: Some(next),
                    channel_id: self.active_channel.clone(),
                });
            }
            Message::ForzaSendReport => {
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "send_report".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: self.forza.game_profile.clone(),
                    use_imperial: None,
                    recording: None,
                    channel_id: self.active_channel.clone(),
                });
                self.action_banner = self.strings().forza_send_report.to_string();
            }
            Message::ForzaLaunchHud => {
                spawn_forza_hud_process(self.forza.shm_path.as_deref());
            }
            Message::DiagnoseRoutes => {
                self.send_cmd(DaemonCmd::DiagnoseRoutes);
            }
            Message::ScreenShareAction(action) => self.send_cmd(DaemonCmd::ScreenShareAction {
                action,
                target_node_id: self.media_target_node_id.clone(),
                bitrate_mbps: self.share_bitrate_mbps,
                fps: self.share_fps,
            }),
            Message::SelectBindAdapter(target) => {
                self.send_cmd(DaemonCmd::SelectBindAdapter(target));
            }
            Message::RuntimeEvent(ev) => match ev {
                IcedEvent::Window(window::Event::Resized(sz)) => {
                    self.logical_size = sz;
                    if self.chat_at_bottom {
                        return operation::snap_to_end(self.chat_scroll_id.clone());
                    }
                }
                IcedEvent::Window(window::Event::Rescaled(scale)) => self.scale_factor = scale,
                IcedEvent::Window(window::Event::Focused) => {
                    self.window_focused = true;
                    if self.chat_at_bottom {
                        self.notifier.dismiss_channel(&self.active_channel);
                    }
                }
                IcedEvent::Window(window::Event::Unfocused) => {
                    self.window_focused = false;
                }
                IcedEvent::Window(window::Event::CloseRequested) => {
                    self.save_current_channel_scroll();
                }
                IcedEvent::InputMethod(ime) => {
                    let dbg = format!("{ime:?}");
                    if dbg.starts_with("Preedit(") {
                        self.ime_preedit_active = !dbg.contains("Preedit(\"\"");
                    } else if dbg.starts_with("Commit(") {
                        self.ime_preedit_active = false;
                    }
                }
                _ => {}
            },
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let daemon_sub = Subscription::run_with(
            (self.socket_path.clone(), self.conn_epoch),
            daemon_worker_stream,
        )
        .map(Message::Daemon);
        // Strictly filter to Window lifecycle & IME events so mouse moves/hovers/redraws NEVER
        // trigger full view() rebuilds of 200+ text_editor widgets (eliminates Surface Go CPU freeze!).
        let runtime_sub = iced::event::listen_with(|ev, _status, _id| match ev {
            IcedEvent::Window(
                window::Event::Resized(_)
                | window::Event::Rescaled(_)
                | window::Event::Focused
                | window::Event::Unfocused
                | window::Event::CloseRequested,
            )
            | IcedEvent::InputMethod(_) => Some(Message::RuntimeEvent(ev)),
            _ => None,
        });
        // Zero-idle VSync: subscribe to native Wayland/DWM display frames ONLY while Forza is actively streaming.
        if self.forza_mode && self.forza.streaming {
            Subscription::batch([
                daemon_sub,
                runtime_sub,
                window::frames().map(|_| Message::ForzaVsync),
            ])
        } else {
            Subscription::batch([daemon_sub, runtime_sub])
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let s = self.strings();
        let phys_w = (self.logical_size.width * self.scale_factor).round() as u32;
        let phys_h = (self.logical_size.height * self.scale_factor).round() as u32;

        let conn_status_text = if let Some(ver) = &self.connected_version {
            format!("{} (v{ver})", s.connected)
        } else if let Some(reason) = &self.offline_reason {
            format!("{}: {reason}", s.offline)
        } else {
            s.connecting_daemon.to_string()
        };
        let node_text = if self.node_summary.is_empty() {
            s.not_connected.to_string()
        } else {
            self.node_summary.clone()
        };

        let top_bar = container(
            column![
                row![
                    text(conn_status_text)
                        .size(14)
                        .color(Color::from_rgb(0.22, 0.74, 0.97)),
                    text(node_text).size(13),
                    iced::widget::space::horizontal(),
                    text(format!(
                        "iced 0.14 | {:.2}x ({}x{})",
                        self.scale_factor, phys_w, phys_h
                    ))
                    .size(11)
                    .color(Color::from_rgb(0.60, 0.72, 0.85)),
                    button(text(if self.forza_mode {
                        format!("● {}", s.nav_forza)
                    } else {
                        format!("🏎 {}", s.nav_forza)
                    }).size(12))
                    .on_press(Message::ToggleForzaMode),
                    button(text(s.reconnect).size(12)).on_press(Message::ReconnectIpc),
                    button(text(s.refresh).size(12)).on_press(Message::Refresh),
                ]
                .spacing(10),
                rule::horizontal(1),
            ]
            .spacing(4),
        )
        .padding(8);

        // Left Pane: Channels + Online Peers + Cluster Invites
        let mut ch_list = column![].spacing(4);
        for ch in &self.channels {
            let active = ch.id == self.active_channel;
            ch_list = ch_list.push(
                button(text(format!("# {}", ch.name)).size(13))
                    .width(Fill)
                    .padding([6, 10])
                    .style(move |_, status| {
                        let hovered = matches!(status, button::Status::Hovered);
                        button::Style {
                            background: Some(Background::Color(if active {
                                Color::from_rgb(0.08, 0.16, 0.27)
                            } else if hovered {
                                Color::from_rgb(0.10, 0.14, 0.21)
                            } else {
                                Color::from_rgb(0.07, 0.09, 0.14)
                            })),
                            text_color: if active {
                                Color::from_rgb(0.88, 0.95, 1.0)
                            } else {
                                Color::from_rgb(0.75, 0.80, 0.88)
                            },
                            border: Border {
                                color: if active {
                                    Color::from_rgb(0.22, 0.74, 0.97)
                                } else {
                                    Color::from_rgb(0.11, 0.15, 0.22)
                                },
                                width: 1.0,
                                radius: 7.0.into(),
                            },
                            ..Default::default()
                        }
                    })
                    .on_press(Message::SelectChannel(ch.id.clone())),
            );
        }

        let mut peer_list = column![].spacing(6);
        for p in &self.peers {
            let dot = if p.online { "●" } else { "○" };
            let dot_col = if p.online {
                Color::from_rgb(0.13, 0.77, 0.37)
            } else {
                Color::from_rgb(0.45, 0.51, 0.60)
            };
            let display = if p.is_self {
                format!("{} {}", p.display_name, s.self_suffix)
            } else {
                p.display_name.clone()
            };
            let role_txt = if p.is_light { s.role_light } else { s.role_full };
            let mut peer_hdr = row![
                text(dot).color(dot_col),
                text(display).size(12.5),
                container(
                    text(role_txt)
                        .size(10)
                        .color(Color::from_rgb(0.58, 0.77, 0.99)),
                )
                .padding([1, 5])
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb(0.09, 0.15, 0.23))),
                    border: Border {
                        radius: 4.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                iced::widget::space::horizontal(),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            if !p.is_self {
                peer_hdr = peer_hdr.push(
                    button(text("✕").size(10))
                        .padding([1, 5])
                        .style(iced_ghost_btn(true))
                        .on_press(Message::RemovePeer(p.node_id.clone())),
                );
            }
            let online_border = p.online;
            peer_list = peer_list.push(
                container(
                    column![
                        peer_hdr,
                        text(format!("{} | {}ms | MTU {}", p.link, p.rtt_ms, p.effective_mtu))
                            .size(11)
                            .color(Color::from_rgb(0.62, 0.68, 0.77)),
                        text(&p.endpoints)
                            .size(10)
                            .color(Color::from_rgb(0.45, 0.51, 0.60)),
                    ]
                    .spacing(2),
                )
                .width(Fill)
                .padding([6, 8])
                .style(move |_| container::Style {
                    background: Some(Background::Color(Color::from_rgb(0.07, 0.10, 0.16))),
                    border: Border {
                        color: if online_border {
                            Color::from_rgb(0.12, 0.21, 0.29)
                        } else {
                            Color::from_rgb(0.11, 0.15, 0.21)
                        },
                        width: 1.0,
                        radius: 7.0.into(),
                    },
                    ..Default::default()
                }),
            );
        }

        let invite_input_widget = mouse_area(
            text_input(s.invite_paste_placeholder, &self.invite_input)
                .on_input(Message::InviteInputChanged)
                .on_submit(Message::JoinCluster)
                .size(11),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Invite));

        let left_pane = container(
            column![
                text(s.channels).size(14),
                scrollable(ch_list).height(Length::Fixed(130.0)),
                row![
                    text_input(s.new_channel_placeholder, &self.new_channel_input)
                        .on_input(Message::NewChannelChanged)
                        .on_submit(Message::CreateChannel)
                        .size(12),
                    button("+").on_press(Message::CreateChannel),
                ]
                .spacing(4),
                rule::horizontal(1),
                row![
                    text(s.peers_header).size(14),
                    iced::widget::space::horizontal(),
                    button(text(s.dial).size(11)).on_press(Message::ReconnectPeers),
                ]
                .spacing(4),
                scrollable(peer_list).height(Fill),
                rule::horizontal(1),
                row![
                    button(text(s.init_cluster).size(12))
                        .width(Fill)
                        .on_press(Message::InitCluster),
                    button(text(s.new_invite).size(12))
                        .width(Fill)
                        .on_press(Message::CreateInvite),
                ]
                .spacing(6),
                text_input(s.invite_output_placeholder, &self.last_invite).size(11),
                row![invite_input_widget, button(text(s.join).size(12)).on_press(Message::JoinCluster)]
                    .spacing(6),
            ]
            .spacing(6),
        )
        .width(Length::Fixed(280.0))
        .padding(8);

        // Center Pane: OpLog Chat + Timestamps + Sticky Date + Markdown + Selectable Text + Scroll FAB
        let mut msg_list = column![].spacing(10).padding([8, 10]);
        if self.has_older_messages {
            msg_list = msg_list.push(
                container(
                    button(text(format!("↑ {}", s.load_older_messages)).size(11))
                        .padding([4, 14])
                        .on_press(Message::LoadOlderMessages),
                )
                .width(Fill)
                .align_x(Alignment::Center),
            );
        }
        for (msg_idx, m) in self.messages.iter().enumerate() {
            let expanded = self.expanded_timestamps.contains(&m.event_id);
            let ts_str = if expanded {
                format_full_time(m.hlc_physical_ms)
            } else {
                format_short_time(m.hlc_physical_ms)
            };
            let mut tag_parts = Vec::new();
            if m.is_deleted {
                tag_parts.push(s.tag_deleted.to_string());
            } else if m.is_edited {
                tag_parts.push(s.tag_edited.to_string());
            }
            if !m.attachment_short.is_empty() {
                tag_parts.push(format!("[file:{}]", m.attachment_short));
            }
            let tag_str = tag_parts.join(" ");

            let ts_btn = button(
                text(ts_str)
                    .size(11)
                    .color(Color::from_rgb(0.52, 0.60, 0.72)),
            )
            .padding([1, 4])
            .style(|_, _| button::Style {
                background: None,
                text_color: Color::from_rgb(0.52, 0.60, 0.72),
                border: Border::default(),
                ..Default::default()
            })
            .on_press(Message::ToggleTimestamp(m.event_id.clone()));

            let sender_init: String = m
                .sender
                .trim()
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_string());
            let is_self_msg = m.is_self;
            let avatar = container(text(sender_init).size(11).color(Color::from_rgb(0.94, 0.98, 1.0)))
                .width(Length::Fixed(22.0))
                .height(Length::Fixed(22.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| container::Style {
                    background: Some(Background::Color(if is_self_msg {
                        Color::from_rgb(0.01, 0.41, 0.63)
                    } else {
                        Color::from_rgb(0.14, 0.20, 0.28)
                    })),
                    border: Border {
                        radius: 11.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });

            let mut header = row![
                avatar,
                text(&m.sender).size(13).color(if m.is_self {
                    Color::from_rgb(0.49, 0.83, 0.99)
                } else {
                    Color::from_rgb(0.38, 0.65, 0.98)
                }),
                ts_btn,
                text(tag_str)
                    .size(10.5)
                    .color(Color::from_rgb(0.98, 0.75, 0.14)),
                iced::widget::space::horizontal(),
            ]
            .align_y(Alignment::Center)
            .spacing(6);

            if !m.is_deleted {
                let preview: String = if !m.body.trim().is_empty() {
                    m.body.replace('\n', " ").chars().take(60).collect()
                } else if !m.attachment_filename.is_empty() {
                    format!("[Image] {}", m.attachment_filename)
                } else {
                    String::new()
                };
                header = header.push(
                    button(text(s.reply).size(10.5))
                        .padding([2, 6])
                        .style(iced_ghost_btn(false))
                        .on_press(Message::StartReply {
                            event_id: m.event_id.clone(),
                            sender: m.sender.clone(),
                            preview,
                        }),
                );
            }
            if m.is_self && !m.is_deleted {
                header = header
                    .push(
                        button(text(s.edit).size(10.5))
                            .padding([2, 6])
                            .style(iced_ghost_btn(false))
                            .on_press(Message::StartEdit {
                                event_id: m.event_id.clone(),
                                short_id: m.short_id.clone(),
                                body: m.body.clone(),
                            }),
                    )
                    .push(
                        button(text(s.delete).size(10.5))
                            .padding([2, 6])
                            .style(iced_ghost_btn(true))
                            .on_press(Message::DeleteChat(m.event_id.clone())),
                    );
            }

            let mut msg_col = column![header].spacing(4);
            if !m.is_deleted && !m.reply_to_preview.is_empty() {
                let target_eid = m.reply_to_event_id.clone();
                let reply_text = text(format!("↩ {}: {}", m.reply_to_sender, m.reply_to_preview))
                    .size(11)
                    .color(Color::from_rgb(0.66, 0.78, 0.92));
                if !target_eid.is_empty() {
                    let reply_btn = button(reply_text)
                        .width(Fill)
                        .padding([3, 8])
                        .style(|_, status| {
                            let hov = matches!(status, button::Status::Hovered | button::Status::Pressed);
                            button::Style {
                                background: Some(Background::Color(if hov {
                                    Color::from_rgb(0.11, 0.19, 0.31)
                                } else {
                                    Color::from_rgb(0.08, 0.12, 0.18)
                                })),
                                text_color: Color::from_rgb(0.66, 0.78, 0.92),
                                border: Border {
                                    color: Color::from_rgb(0.22, 0.54, 0.88),
                                    width: 1.0,
                                    radius: 4.0.into(),
                                },
                                ..Default::default()
                            }
                        })
                        .on_press(Message::JumpToMessage(target_eid));
                    msg_col = msg_col.push(reply_btn);
                } else {
                    let reply_banner = container(reply_text)
                        .padding([3, 8])
                        .style(|_| container::Style {
                            background: Some(Background::Color(Color::from_rgb(0.08, 0.12, 0.18))),
                            border: Border {
                                color: Color::from_rgb(0.22, 0.54, 0.88),
                                width: 1.0,
                                radius: 4.0.into(),
                            },
                            ..Default::default()
                        });
                    msg_col = msg_col.push(reply_banner);
                }
            }
            if !m.is_deleted && m.is_image() {
                if m.attachment_ready && !m.attachment_local_path.is_empty() {
                    let img_handle = iced_image::Handle::from_path(&m.attachment_local_path);
                    let open_path = m.attachment_local_path.clone();
                    let thumb = mouse_area(
                        container(
                            iced_image(img_handle)
                                .width(Length::Fixed(320.0))
                                .content_fit(iced::ContentFit::Contain),
                        )
                        .max_height(240.0)
                        .padding(3)
                        .style(|_| container::Style {
                            background: Some(Background::Color(Color::from_rgb(0.05, 0.07, 0.11))),
                            border: Border {
                                color: Color::from_rgb(0.20, 0.28, 0.40),
                                width: 1.0,
                                radius: 6.0.into(),
                            },
                            ..Default::default()
                        }),
                    )
                    .on_press(Message::OpenImage(open_path));
                    msg_col = msg_col.push(thumb);
                } else if !m.attachment_file_id.is_empty() {
                    msg_col = msg_col.push(
                        row![
                            text(format!("🖼 {} ({})", m.attachment_filename, s.image_loading))
                                .size(11)
                                .color(Color::from_rgb(0.65, 0.78, 0.92)),
                            button(text(s.fetch).size(10))
                                .padding([2, 8])
                                .on_press(Message::FetchFile {
                                    file_id: m.attachment_file_id.clone(),
                                    filename: m.attachment_filename.clone(),
                                }),
                        ]
                        .spacing(6),
                    );
                }
            }
            if m.is_deleted {
                msg_col = msg_col.push(
                    text(s.msg_deleted)
                        .size(13)
                        .color(Color::from_rgb(0.52, 0.56, 0.64)),
                );
            } else {
                for (block_idx, blk) in m.blocks.iter().enumerate() {
                    match blk {
                        RenderedBlock::Code {
                            lang,
                            raw_code,
                            content,
                        } => {
                            let code_hdr = row![
                                text(if lang.is_empty() { "code" } else { lang.as_str() })
                                    .size(11)
                                    .color(Color::from_rgb(0.58, 0.70, 0.85)),
                                iced::widget::space::horizontal(),
                                button(text(s.menu_copy_code).size(10))
                                    .padding([2, 8])
                                    .on_press(Message::CopyText(raw_code.clone(), true)),
                            ]
                            .align_y(Alignment::Center);

                            let code_editor = text_editor(content)
                                .font(Font::MONOSPACE)
                                .size(13)
                                .height(Length::Shrink)
                                .padding(6)
                                .on_action(move |action| Message::MessageBlockAction {
                                    msg_idx,
                                    block_idx,
                                    action,
                                })
                                .style(|theme, status| {
                                    let mut st = text_editor::default(theme, status);
                                    st.background =
                                        Background::Color(Color::from_rgb(0.05, 0.07, 0.11));
                                    st.border = Border {
                                        color: Color::from_rgb(0.18, 0.24, 0.34),
                                        width: 1.0,
                                        radius: 4.0.into(),
                                    };
                                    st.value = Color::from_rgb(0.86, 0.93, 0.99);
                                    st
                                });

                            let code_card = container(column![code_hdr, code_editor].spacing(4))
                                .padding(6)
                                .style(|_| container::Style {
                                    background: Some(Background::Color(Color::from_rgb(
                                        0.07, 0.10, 0.15,
                                    ))),
                                    border: Border {
                                        color: Color::from_rgb(0.20, 0.28, 0.40),
                                        width: 1.0,
                                        radius: 6.0.into(),
                                    },
                                    ..Default::default()
                                });
                            msg_col = msg_col.push(code_card);
                        }
                        RenderedBlock::Text {
                            content,
                            is_quote,
                            bullet,
                            has_inline_md,
                        } => {
                            let ed_base = text_editor(content)
                                .size(14)
                                .height(Length::Shrink)
                                .padding(0)
                                .on_action(move |action| Message::MessageBlockAction {
                                    msg_idx,
                                    block_idx,
                                    action,
                                })
                                .style(|theme, status| {
                                    let mut st = text_editor::default(theme, status);
                                    st.background = Background::Color(Color::TRANSPARENT);
                                    st.border = Border::default();
                                    st.value = Color::from_rgb(0.90, 0.93, 0.97);
                                    st
                                });
                            let ed: Element<'_, Message> = if *has_inline_md {
                                ed_base
                                    .highlight_with::<InlineMdHighlighter>((), format_md_token)
                                    .into()
                            } else {
                                ed_base.into()
                            };

                            if *is_quote {
                                let qbox = container(
                                    row![
                                        container(text(""))
                                            .width(Length::Fixed(3.0))
                                            .height(Fill)
                                            .style(|_| container::Style {
                                                background: Some(Background::Color(
                                                    Color::from_rgb(0.22, 0.74, 0.97),
                                                )),
                                                ..Default::default()
                                            }),
                                        ed,
                                    ]
                                    .spacing(8),
                                )
                                .padding([3, 6])
                                .style(|_| container::Style {
                                    background: Some(Background::Color(Color::from_rgb(
                                        0.09, 0.13, 0.19,
                                    ))),
                                    border: Border {
                                        radius: 4.0.into(),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                });
                                msg_col = msg_col.push(qbox);
                            } else if let Some(b) = bullet {
                                msg_col = msg_col.push(
                                    row![
                                        text(b)
                                            .size(14)
                                            .color(Color::from_rgb(0.38, 0.65, 0.98)),
                                        ed,
                                    ]
                                    .spacing(6),
                                );
                            } else {
                                msg_col = msg_col.push(ed);
                            }
                        }
                    }
                }
                if !m.links.is_empty() {
                    let mut links_row = row![].spacing(6);
                    for (lbl, url) in &m.links {
                        links_row = links_row.push(
                            button(
                                text(format!("↗ {lbl}"))
                                    .size(11)
                                    .color(Color::from_rgb(0.22, 0.74, 0.97)),
                            )
                            .padding([2, 8])
                            .on_press(Message::OpenUrl(url.clone())),
                        );
                    }
                    msg_col = msg_col.push(links_row);
                }
            }

            let is_highlighted = self
                .highlighted_event_id
                .as_ref()
                .is_some_and(|(eid, ts)| *eid == m.event_id && ts.elapsed() < Duration::from_secs(3));
            let msg_card = container(msg_col)
                .width(Fill)
                .padding([9, 12])
                .style(move |_| container::Style {
                    background: Some(Background::Color(if is_highlighted {
                        Color::from_rgb(0.09, 0.20, 0.35)
                    } else if is_self_msg {
                        Color::from_rgb(0.06, 0.13, 0.23)
                    } else {
                        Color::from_rgb(0.07, 0.10, 0.16)
                    })),
                    border: Border {
                        color: if is_highlighted {
                            Color::from_rgb(0.22, 0.74, 0.97)
                        } else if is_self_msg {
                            Color::from_rgb(0.12, 0.24, 0.40)
                        } else {
                            Color::from_rgb(0.12, 0.17, 0.25)
                        },
                        width: if is_highlighted { 2.0 } else { 1.0 },
                        radius: 10.0.into(),
                    },
                    ..Default::default()
                });
            let wrapped_msg = mouse_area(msg_card)
                .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Message {
                    msg_idx,
                }));
            msg_list = msg_list.push(wrapped_msg);
        }

        let search_input = mouse_area(
            text_input(s.search_placeholder, &self.search_query)
                .on_input(Message::SearchChanged)
                .on_submit(Message::SearchSubmit)
                .width(Length::Fixed(200.0)),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Search));

        let mut ch_hdr = row![
            text(format!("#{} — {}", self.active_channel, s.chat_header_suffix)).size(14),
            iced::widget::space::horizontal(),
        ]
        .align_y(Alignment::Center)
        .spacing(6);
        if self.active_channel != "general" {
            ch_hdr = ch_hdr.push(
                button(text(s.delete_channel_btn).size(11)).on_press(Message::PromptDeleteChannel),
            );
        }
        ch_hdr = ch_hdr
            .push(search_input)
            .push(button(text(s.search).size(12)).on_press(Message::SearchSubmit));

        let mut center_col = column![ch_hdr].spacing(8);
        if self.confirm_delete_channel && self.active_channel != "general" {
            center_col = center_col.push(
                row![
                    text(format!(
                        "{} #{}?",
                        s.delete_channel_prompt_prefix, self.active_channel
                    ))
                    .size(12)
                    .color(Color::from_rgb(0.98, 0.75, 0.14)),
                    iced::widget::space::horizontal(),
                    button(text(s.keep_messages_general).size(11)).on_press(
                        Message::ConfirmDeleteChannel {
                            move_messages_to_general: true,
                        },
                    ),
                    button(text(s.delete_messages).size(11)).on_press(
                        Message::ConfirmDeleteChannel {
                            move_messages_to_general: false,
                        },
                    ),
                    button(text(s.cancel).size(11)).on_press(Message::CancelDeleteChannel),
                ]
                .spacing(6),
            );
        }

        let chat_scroll = scrollable(msg_list)
            .id(self.chat_scroll_id.clone())
            .height(Fill)
            .width(Fill)
            .on_scroll(Message::ChatScrolled);

        // Chat viewport stack: base scrollable + top-center sticky date pill + bottom-right jump FAB
        let mut chat_layers = stack![chat_scroll];
        if !self.sticky_date_label.is_empty() {
            let pill = container(
                text(&self.sticky_date_label)
                    .size(12)
                    .color(Color::from_rgb(0.92, 0.96, 1.0)),
            )
            .padding([4, 12])
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgba(0.08, 0.12, 0.19, 0.92))),
                border: Border {
                    color: Color::from_rgb(0.24, 0.34, 0.48),
                    width: 1.0,
                    radius: 14.0.into(),
                },
                ..Default::default()
            });
            chat_layers = chat_layers.push(
                container(pill)
                    .width(Fill)
                    .align_x(Alignment::Center)
                    .padding([8, 0]),
            );
        }

        if !self.chat_at_bottom {
            let fab_label = if self.unread_below > 0 {
                format!("↓ {}", self.unread_below)
            } else {
                "↓".to_string()
            };
            let has_unread = self.unread_below > 0;
            let fab = button(text(fab_label).size(13).color(Color::WHITE))
                .padding([6, 12])
                .style(move |_, _| button::Style {
                    background: Some(Background::Color(if has_unread {
                        Color::from_rgb(0.14, 0.56, 0.92)
                    } else {
                        Color::from_rgb(0.18, 0.24, 0.34)
                    })),
                    text_color: Color::WHITE,
                    border: Border {
                        color: Color::from_rgb(0.35, 0.52, 0.72),
                        width: 1.0,
                        radius: 18.0.into(),
                    },
                    ..Default::default()
                })
                .on_press(Message::JumpToBottom);
            chat_layers = chat_layers.push(
                container(fab)
                    .width(Fill)
                    .height(Fill)
                    .align_x(Alignment::End)
                    .align_y(Alignment::End)
                    .padding(14),
            );
        }

        center_col = center_col.push(container(chat_layers).height(Fill).width(Fill));

        if let Some((_, short_id)) = &self.editing_target {
            center_col = center_col.push(
                row![
                    text(format!("{} {short_id}", s.editing_prefix))
                        .size(12)
                        .color(Color::from_rgb(0.98, 0.75, 0.14)),
                    iced::widget::space::horizontal(),
                    button(text(s.cancel_edit).size(11)).on_press(Message::CancelEdit),
                ]
                .spacing(6),
            );
        }
        if let Some((_, ref sender, ref preview)) = self.reply_target {
            center_col = center_col.push(
                row![
                    text(format!("↩ {} {sender}: {preview}", s.replying_to))
                        .size(12)
                        .color(Color::from_rgb(0.38, 0.74, 0.98)),
                    iced::widget::space::horizontal(),
                    button(text(s.cancel_reply).size(11)).on_press(Message::CancelReply),
                ]
                .spacing(6),
            );
        }
        if let Some(ref img_path) = self.pending_image_path {
            let fname = std::path::Path::new(img_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(img_path);
            center_col = center_col.push(
                row![
                    text(format!("🖼 {}: {fname}", s.image_attached_prefix))
                        .size(12)
                        .color(Color::from_rgb(0.53, 0.94, 0.67)),
                    iced::widget::space::horizontal(),
                    button(text("✕").size(11)).on_press(Message::ClearPendingImage),
                ]
                .spacing(6),
            );
        }

        // Context Menu Bar (shown cleanly right above composer when right-clicking chat/inputs)
        if let Some(target) = &self.context_menu {
            let mut menu_row = row![].spacing(6).align_y(Alignment::Center);
            match target {
                ContextMenuTarget::Composer => {
                    menu_row = menu_row
                        .push(button(text(s.menu_undo).size(11)).on_press(Message::ComposerUndo))
                        .push(button(text(s.menu_redo).size(11)).on_press(Message::ComposerRedo))
                        .push(button(text(s.menu_cut).size(11)).on_press(Message::ContextComposerCut))
                        .push(button(text(s.menu_copy).size(11)).on_press(Message::ContextComposerCopy))
                        .push(button(text(s.menu_paste).size(11)).on_press(Message::ContextComposerPaste))
                        .push(
                            button(text(s.menu_select_all).size(11))
                                .on_press(Message::ContextComposerSelectAll),
                        );
                }
                ContextMenuTarget::Search | ContextMenuTarget::Invite | ContextMenuTarget::Upload => {
                    let current_txt = match target {
                        ContextMenuTarget::Search => self.search_query.clone(),
                        ContextMenuTarget::Invite => self.invite_input.clone(),
                        ContextMenuTarget::Upload => self.upload_path_input.clone(),
                        _ => String::new(),
                    };
                    if !current_txt.is_empty() {
                        menu_row = menu_row.push(
                            button(text(s.menu_copy).size(11))
                                .on_press(Message::CopyText(current_txt, false)),
                        );
                    }
                    menu_row = menu_row
                        .push(
                            button(text(s.menu_paste).size(11))
                                .on_press(Message::ContextInputPaste(target.clone())),
                        )
                        .push(
                            button(text(s.delete).size(11))
                                .on_press(Message::ContextInputClear(target.clone())),
                        );
                }
                ContextMenuTarget::Message { msg_idx } => {
                    if let Some(m) = self.messages.get(*msg_idx) {
                        if let Some(sel) = m.selected_text() {
                            menu_row = menu_row.push(
                                button(text(s.menu_copy).size(11))
                                    .on_press(Message::CopyText(sel, false)),
                            );
                        }
                        if !m.body.is_empty() {
                            menu_row = menu_row.push(
                                button(text(s.menu_copy_message).size(11))
                                    .on_press(Message::CopyText(m.body.clone(), false)),
                            );
                        }
                        if let Some(code) = m.first_code_block() {
                            menu_row = menu_row.push(
                                button(text(s.menu_copy_code).size(11))
                                    .on_press(Message::CopyText(code.to_string(), true)),
                            );
                        }
                        menu_row = menu_row.push(
                            button(text(s.menu_toggle_timestamp).size(11))
                                .on_press(Message::ToggleTimestamp(m.event_id.clone())),
                        );
                        if !m.is_deleted {
                            let preview: String = if !m.body.trim().is_empty() {
                                m.body.replace('\n', " ").chars().take(60).collect()
                            } else if !m.attachment_filename.is_empty() {
                                format!("[Image] {}", m.attachment_filename)
                            } else {
                                String::new()
                            };
                            menu_row = menu_row.push(
                                button(text(s.reply).size(11)).on_press(Message::StartReply {
                                    event_id: m.event_id.clone(),
                                    sender: m.sender.clone(),
                                    preview,
                                }),
                            );
                        }
                        if m.is_self && !m.is_deleted {
                            menu_row = menu_row
                                .push(button(text(s.edit).size(11)).on_press(Message::StartEdit {
                                    event_id: m.event_id.clone(),
                                    short_id: m.short_id.clone(),
                                    body: m.body.clone(),
                                }))
                                .push(
                                    button(text(s.delete).size(11))
                                        .on_press(Message::DeleteChat(m.event_id.clone())),
                                );
                        }
                    }
                }
            }
            menu_row = menu_row
                .push(iced::widget::space::horizontal())
                .push(button(text("✕").size(11)).on_press(Message::CloseContextMenu));
            center_col = center_col.push(
                container(menu_row)
                    .padding([4, 8])
                    .style(|_| container::Style {
                        background: Some(Background::Color(Color::from_rgb(0.11, 0.15, 0.22))),
                        border: Border {
                            color: Color::from_rgb(0.24, 0.36, 0.52),
                            width: 1.0,
                            radius: 6.0.into(),
                        },
                        ..Default::default()
                    }),
            );
        }

        // Multiline Composer (`text_editor`: Enter sends when !Shift & !IME preedit, Shift+Enter newline, Ctrl+Z undo)
        let ime_active = self.ime_preedit_active;
        let composer = mouse_area(
            text_editor(&self.composer_content)
                .placeholder(s.composer_placeholder)
                .size(13)
                .min_height(48.0)
                .max_height(130.0)
                .on_action(Message::ComposerAction)
                .key_binding(move |key_press| {
                    if matches!(key_press.key.as_ref(), Key::Named(Named::Enter))
                        && !key_press.modifiers.shift()
                        && !key_press.modifiers.command()
                        && !ime_active
                    {
                        return Some(text_editor::Binding::Custom(Message::SubmitChat));
                    }
                    if key_press.modifiers.command()
                        && matches!(key_press.key.as_ref(), Key::Character("v" | "V"))
                    {
                        return Some(text_editor::Binding::Custom(Message::ContextComposerPaste));
                    }
                    if key_press.modifiers.command()
                        && !key_press.modifiers.shift()
                        && matches!(key_press.key.as_ref(), Key::Character("z" | "Z"))
                    {
                        return Some(text_editor::Binding::Custom(Message::ComposerUndo));
                    }
                    if (key_press.modifiers.command()
                        && key_press.modifiers.shift()
                        && matches!(key_press.key.as_ref(), Key::Character("z" | "Z")))
                        || (key_press.modifiers.command()
                            && matches!(key_press.key.as_ref(), Key::Character("y" | "Y")))
                    {
                        return Some(text_editor::Binding::Custom(Message::ComposerRedo));
                    }
                    text_editor::Binding::from_key_press(key_press)
                }),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Composer));

        let submit_label = if self.editing_target.is_some() {
            s.save
        } else {
            s.send
        };
        let composer_dock = container(
            row![
                button(text(format!("+ {}", s.send_image)).size(12))
                    .height(Length::Fixed(48.0))
                    .padding([0, 12])
                    .style(|_, status| {
                        let hovered = matches!(status, button::Status::Hovered);
                        button::Style {
                            background: Some(Background::Color(if hovered {
                                Color::from_rgb(0.12, 0.23, 0.37)
                            } else {
                                Color::from_rgb(0.09, 0.14, 0.22)
                            })),
                            text_color: Color::from_rgb(0.22, 0.74, 0.97),
                            border: Border {
                                color: if hovered {
                                    Color::from_rgb(0.22, 0.74, 0.97)
                                } else {
                                    Color::from_rgb(0.16, 0.25, 0.36)
                                },
                                width: 1.0,
                                radius: 8.0.into(),
                            },
                            ..Default::default()
                        }
                    })
                    .on_press(Message::PickImage),
                composer,
                button(text(submit_label).size(13))
                    .height(Length::Fixed(48.0))
                    .padding([0, 16])
                    .style(|_, status| {
                        let hovered = matches!(status, button::Status::Hovered);
                        button::Style {
                            background: Some(Background::Color(if hovered {
                                Color::from_rgb(0.11, 0.31, 0.85)
                            } else {
                                Color::from_rgb(0.15, 0.39, 0.92)
                            })),
                            text_color: Color::WHITE,
                            border: Border {
                                color: Color::from_rgb(0.23, 0.51, 0.96),
                                width: 1.0,
                                radius: 8.0.into(),
                            },
                            ..Default::default()
                        }
                    })
                    .on_press(Message::SubmitChat),
            ]
            .spacing(8),
        )
        .padding(6)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb(0.05, 0.08, 0.13))),
            border: Border {
                color: Color::from_rgb(0.14, 0.20, 0.29),
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        });
        center_col = center_col.push(composer_dock);

        let center_pane = container(center_col).width(Fill).padding(8);

        // Right Pane: 4-Tab Utility Panel (Files / Media / Network / Settings)
        let tab_btn = |active: bool, label: &'static str, tab: RightTab| {
            button(text(label).size(11.5))
                .width(Fill)
                .padding([5, 6])
                .style(move |_, status| {
                    let hovered = matches!(status, button::Status::Hovered);
                    button::Style {
                        background: Some(Background::Color(if active {
                            Color::from_rgb(0.09, 0.18, 0.30)
                        } else if hovered {
                            Color::from_rgb(0.10, 0.14, 0.21)
                        } else {
                            Color::from_rgb(0.07, 0.09, 0.15)
                        })),
                        text_color: if active {
                            Color::from_rgb(0.88, 0.95, 1.0)
                        } else {
                            Color::from_rgb(0.58, 0.64, 0.72)
                        },
                        border: Border {
                            color: if active {
                                Color::from_rgb(0.22, 0.74, 0.97)
                            } else {
                                Color::from_rgb(0.12, 0.17, 0.24)
                            },
                            width: 1.0,
                            radius: 6.0.into(),
                        },
                        ..Default::default()
                    }
                })
                .on_press(Message::SelectTab(tab))
        };
        let tab_bar = row![
            tab_btn(self.right_tab == RightTab::Files, s.tab_files, RightTab::Files),
            tab_btn(self.right_tab == RightTab::Media, s.tab_media, RightTab::Media),
            tab_btn(self.right_tab == RightTab::Network, s.tab_network, RightTab::Network),
            tab_btn(self.right_tab == RightTab::Settings, s.tab_settings, RightTab::Settings),
        ]
        .spacing(4);

        let telemetry_text = self
            .telemetry_summary
            .as_deref()
            .unwrap_or(s.telemetry_idle);

        let right_body: Element<'_, Message> = match self.right_tab {
            RightTab::Files => {
                let mut file_col = column![].spacing(6);
                for f in &self.files {
                    file_col = file_col.push(
                        column![
                            row![
                                text(&f.filename).size(13),
                                iced::widget::space::horizontal(),
                                button(text(s.fetch).size(11)).on_press(Message::FetchFile {
                                    file_id: f.file_id.clone(),
                                    filename: f.filename.clone(),
                                }),
                                button(text(s.delete_file).size(11))
                                    .on_press(Message::DeleteFile(f.file_id.clone())),
                            ]
                            .spacing(4),
                            text(format!(
                                "{} | {} | {}/{} | RF={}",
                                f.short_id, f.size_label, f.chunks_present, f.total_chunks, f.replicas
                            ))
                            .size(11)
                            .color(Color::from_rgb(0.65, 0.72, 0.80)),
                        ]
                        .spacing(2),
                    );
                }
                if self.files.is_empty() {
                    file_col = file_col.push(
                        text(s.files_empty)
                            .size(12)
                            .color(Color::from_rgb(0.55, 0.62, 0.72)),
                    );
                }
                let upload_input = mouse_area(
                    text_input(s.upload_placeholder, &self.upload_path_input)
                        .on_input(Message::UploadPathChanged)
                        .on_submit(Message::UploadFile)
                        .size(12),
                )
                .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Upload));
                    column![
                        text(s.share_center_header).size(13).color(Color::from_rgb(0.38, 0.65, 0.98)),
                        text(format!("• {} — {}", s.share_clipboard_reserved, s.reserved_phase2)).size(11).color(Color::from_rgb(0.55, 0.62, 0.72)),
                        text(format!("• {} — {}", s.share_video_lib_reserved, s.reserved_phase2)).size(11).color(Color::from_rgb(0.55, 0.62, 0.72)),
                        text(format!("• {} — {}", s.share_xiangqi_reserved, s.reserved_phase2)).size(11).color(Color::from_rgb(0.55, 0.62, 0.72)),
                        rule::horizontal(1),
                        text(s.files_header).size(14),
                        row![upload_input, button(text(s.upload).size(12)).on_press(Message::UploadFile)]
                            .spacing(4),
                        text(&self.chunk_progress)
                            .size(11)
                            .color(Color::from_rgb(0.53, 0.94, 0.67)),
                        scrollable(file_col).height(Fill),
                    ]
                .spacing(6)
                .into()
            }
            RightTab::Media => {
                let br_row = row![
                    text(s.bitrate_label).size(12),
                    button(text(if self.share_bitrate_mbps == 10 { "[10M]" } else { "10M" }).size(11))
                        .on_press(Message::SetBitrate(10)),
                    button(text(if self.share_bitrate_mbps == 25 { "[25M]" } else { "25M" }).size(11))
                        .on_press(Message::SetBitrate(25)),
                    button(text(if self.share_bitrate_mbps == 50 { "[50M]" } else { "50M" }).size(11))
                        .on_press(Message::SetBitrate(50)),
                    button(text(if self.share_bitrate_mbps == 80 { "[80M]" } else { "80M" }).size(11))
                        .on_press(Message::SetBitrate(80)),
                ]
                .spacing(4);

                let fps_row = row![
                    text(s.fps_label).size(12),
                    button(text(if self.share_fps == 60 { "[60fps]" } else { "60fps" }).size(11))
                        .on_press(Message::SetFps(60)),
                    button(text(if self.share_fps == 120 { "[120fps]" } else { "120fps" }).size(11))
                        .on_press(Message::SetFps(120)),
                ]
                .spacing(6);

                let screen_mode = if self.screen_sharing {
                    s.screen_sharing
                } else if self.screen_watching {
                    s.screen_watching
                } else {
                    s.screen_idle
                };
                let screen_info = if self.screen_codec.is_empty() {
                    screen_mode.to_string()
                } else {
                    format!(
                        "{screen_mode} | {} | MTU {} | ZC:{}",
                        self.screen_codec,
                        self.screen_mtu,
                        if self.screen_zero_copy { "ON" } else { "OFF" }
                    )
                };
                let target_lbl = self
                    .media_target_label
                    .as_deref()
                    .unwrap_or(s.target_all_peers);

                column![
                    text(s.voice_header).size(14),
                    text(format!(
                        "{}: {} | {}: {}",
                        s.voice_state_prefix,
                        if self.voice_active { s.voice_in_room } else { s.voice_off },
                        s.mic_prefix,
                        if self.voice_muted { s.mic_muted } else { s.mic_live }
                    ))
                    .size(12)
                    .color(Color::from_rgb(0.53, 0.94, 0.67)),
                    row![
                        button(text(if self.voice_active { s.leave_voice } else { s.join_voice }).size(12))
                            .width(Fill)
                            .on_press(Message::VoiceAction("toggle_join".into())),
                        button(text(if self.voice_muted { s.unmute } else { s.mute }).size(12))
                            .width(Fill)
                            .on_press(Message::VoiceAction("toggle_mute".into())),
                        button(text(if self.voice_deafened { s.undeafen } else { s.deafen }).size(12))
                            .width(Fill)
                            .on_press(Message::VoiceAction("toggle_deafen".into())),
                    ]
                    .spacing(4),
                    row![
                        text(format!("{}: {:.0}%", s.master_volume, self.voice_master_vol * 100.0)).size(11),
                        button(text("-").size(10)).padding([1, 6]).on_press(Message::SetVoiceMasterVol(self.voice_master_vol - 0.1)),
                        button(text("+").size(10)).padding([1, 6]).on_press(Message::SetVoiceMasterVol(self.voice_master_vol + 0.1)),
                        button(text(if self.voice_ptt_mode { format!("● {}", s.ptt_mode) } else { s.ptt_mode.to_string() }).size(10))
                            .padding([1, 6])
                            .on_press(Message::VoiceAction("set_ptt_mode".into())),
                    ]
                    .spacing(4),
                    row![
                        text(format!("{}: {:.0} dB", s.vad_threshold, self.voice_vad_db)).size(11),
                        button(text("-").size(10)).padding([1, 6]).on_press(Message::SetVoiceVad(self.voice_vad_db - 5.0)),
                        button(text("+").size(10)).padding([1, 6]).on_press(Message::SetVoiceVad(self.voice_vad_db + 5.0)),
                        button(text(if self.voice_ptt_pressed { format!("● {}", s.ptt_hold) } else { s.ptt_hold.to_string() }).size(10))
                            .padding([1, 6])
                            .on_press(Message::ToggleVoicePttPressed),
                    ]
                    .spacing(4),
                    row![
                        text(format!("{}:", s.voice_quality)).size(11),
                        button(text(if self.voice_quality == "voip_32k" { "[32k]" } else { "32k" }).size(10)).padding([2, 4]).on_press(Message::SetVoiceQuality("voip_32k".into())),
                        button(text(if self.voice_quality == "voip_64k" { "[64k]" } else { "64k" }).size(10)).padding([2, 4]).on_press(Message::SetVoiceQuality("voip_64k".into())),
                        button(text(if self.voice_quality == "music_128k" { "[128k]" } else { "128k" }).size(10)).padding([2, 4]).on_press(Message::SetVoiceQuality("music_128k".into())),
                        button(text(if self.voice_quality == "music_256k" { "[256k]" } else { "256k" }).size(10)).padding([2, 4]).on_press(Message::SetVoiceQuality("music_256k".into())),
                    ]
                    .spacing(3),
                    row![
                        button(text(if self.voice_quality == "studio_510k" { "[510k]" } else { "510k" }).size(10)).padding([2, 5]).on_press(Message::SetVoiceQuality("studio_510k".into())),
                        button(text(if self.voice_quality == "pcm_16" { "[PCM16]" } else { "PCM16" }).size(10)).padding([2, 5]).on_press(Message::SetVoiceQuality("pcm_16".into())),
                        button(text(if self.voice_quality == "pcm_24" { "[PCM24]" } else { "PCM24" }).size(10)).padding([2, 5]).on_press(Message::SetVoiceQuality("pcm_24".into())),
                    ]
                    .spacing(3),
                    text(s.peer_mix_header).size(11).color(Color::from_rgb(0.65, 0.72, 0.80)),
                    {
                        let mut mix_col = column![].spacing(3);
                        let remote_peers: Vec<_> = self.peers.iter().filter(|p| !p.is_self).collect();
                        if remote_peers.is_empty() {
                            mix_col = mix_col.push(text(s.peer_mix_empty).size(10.5).color(Color::from_rgb(0.45, 0.52, 0.62)));
                        } else {
                            for p in remote_peers {
                                let (vol, muted) = self.peer_mix.get(&p.node_id).copied().unwrap_or((1.0, false));
                                let nid1 = p.node_id.clone();
                                let nid2 = p.node_id.clone();
                                let nid3 = p.node_id.clone();
                                mix_col = mix_col.push(
                                    row![
                                        text(&p.display_name).size(11),
                                        iced::widget::space::horizontal(),
                                        button(text("-").size(10)).padding([1, 5]).on_press(Message::SetPeerMix { node_id: nid1, volume: vol - 0.1, muted }),
                                        text(format!("{:.0}%", vol * 100.0)).size(10.5),
                                        button(text("+").size(10)).padding([1, 5]).on_press(Message::SetPeerMix { node_id: nid2, volume: vol + 0.1, muted }),
                                        button(text(if muted { "🔇" } else { "🔊" }).size(10)).padding([1, 5]).on_press(Message::SetPeerMix { node_id: nid3, volume: vol, muted: !muted }),
                                    ]
                                    .spacing(3)
                                    .align_y(Alignment::Center),
                                );
                            }
                        }
                        scrollable(mix_col).height(Length::Fixed(92.0))
                    },
                    rule::horizontal(1),
                    text(s.screen_header).size(14),
                    text(screen_info)
                        .size(12)
                        .color(Color::from_rgb(0.65, 0.95, 0.99)),
                    row![
                        text(format!("{}: {target_lbl}", s.target_prefix))
                            .size(11)
                            .color(Color::from_rgb(0.99, 0.88, 0.28)),
                        iced::widget::space::horizontal(),
                        button(text(s.switch_target).size(11))
                            .padding([2, 8])
                            .on_press(Message::CycleMediaTarget),
                    ]
                    .spacing(6),
                    br_row,
                    fps_row,
                    button(text(if self.screen_sharing {
                        s.stop_screen_share
                    } else {
                        s.start_screen_share
                    }).size(12))
                    .width(Fill)
                    .on_press(Message::ScreenShareAction("toggle_share".into())),
                    row![
                        button(text(s.watch_viewer).size(12))
                            .width(Fill)
                            .on_press(Message::ScreenShareAction("watch".into())),
                        button(text(s.request_pli).size(12))
                            .width(Fill)
                            .on_press(Message::ScreenShareAction("pli".into())),
                    ]
                    .spacing(6),
                    rule::horizontal(1),
                    text(telemetry_text)
                        .size(12)
                        .color(Color::from_rgb(0.53, 0.94, 0.67)),
                ]
                .spacing(8)
                .into()
            }
            RightTab::Network => {
                let mut ad_col = column![].spacing(6);
                for a in &self.adapters {
                    let badge_col = if a.is_selected {
                        Color::from_rgb(0.13, 0.77, 0.37)
                    } else if a.is_proxy {
                        Color::from_rgb(0.97, 0.44, 0.44)
                    } else {
                        Color::from_rgb(0.65, 0.72, 0.80)
                    };
                    let kind_txt = match ipc::AdapterKind::try_from(a.kind_enum)
                        .unwrap_or(ipc::AdapterKind::Other)
                    {
                        ipc::AdapterKind::WireguardTun => "WireGuardTun",
                        ipc::AdapterKind::PhysicalLan => "PhysicalLan",
                        ipc::AdapterKind::ProxyTun => s.adapter_proxy_excluded,
                        ipc::AdapterKind::VirtualBridge => "VirtualBridge",
                        ipc::AdapterKind::Loopback => "Loopback",
                        _ => "Other",
                    };
                    let ip_mtu = format!(
                        "{}/{} | MTU {} | {}",
                        a.ipv4,
                        a.prefix_len,
                        a.mtu,
                        if a.is_up { s.adapter_up } else { s.adapter_down }
                    );
                    let mut bottom_row = row![
                        text(ip_mtu)
                            .size(11)
                            .color(Color::from_rgb(0.58, 0.66, 0.76)),
                        iced::widget::space::horizontal(),
                    ]
                    .spacing(4);
                    if a.is_up && !a.is_proxy && !a.is_selected {
                        bottom_row = bottom_row.push(
                            button(text(s.bind).size(11))
                                .padding([2, 8])
                                .on_press(Message::SelectBindAdapter(a.ipv4.clone())),
                        );
                    }
                    ad_col = ad_col.push(
                        column![
                            row![
                                text(&a.name).size(13),
                                iced::widget::space::horizontal(),
                                text(kind_txt).size(11).color(badge_col),
                            ]
                            .spacing(4),
                            bottom_row,
                        ]
                        .spacing(2),
                    );
                }
                column![
                    text(s.network_header).size(14),
                    row![
                        button(text(s.refresh).size(12))
                            .width(Fill)
                            .on_press(Message::RefreshAdapters),
                        button(text(s.auto_bind).size(12))
                            .width(Fill)
                            .on_press(Message::SelectBindAdapter(String::new())),
                        button(text(s.dial).size(12))
                            .width(Fill)
                            .on_press(Message::ReconnectPeers),
                    ]
                    .spacing(6),
                    scrollable(ad_col).height(Fill),
                ]
                .spacing(6)
                .into()
            }
            RightTab::Settings => {
                let lang = self.ui_state.language;
                let lbtn = |pref: LanguagePref, label: &str| {
                    let txt = if lang == pref {
                        format!("● {label}")
                    } else {
                        format!("  {label}")
                    };
                    button(text(txt).size(12))
                        .width(Fill)
                        .on_press(Message::SetLanguage(pref))
                };
                column![
                    text(s.settings_header).size(14),
                    rule::horizontal(1),
                    text(s.display_name_label).size(13),
                    row![
                        text_input(s.display_name_placeholder, &self.display_name_input)
                            .on_input(Message::DisplayNameInputChanged)
                            .on_submit(Message::SaveDisplayName)
                            .size(12),
                        button(text(s.save_display_name).size(12))
                            .on_press(Message::SaveDisplayName),
                    ]
                    .spacing(6),
                    rule::horizontal(1),
                    text(s.language_label).size(13),
                    lbtn(LanguagePref::Auto, s.lang_auto),
                    lbtn(LanguagePref::EnUs, s.lang_en_us),
                    lbtn(LanguagePref::ZhHans, s.lang_zh_hans),
                    rule::horizontal(1),
                    text(s.version_header).size(13).color(Color::from_rgb(0.22, 0.74, 0.97)),
                    text(format!("{}: Iced · v{} ({})", s.gui_version_label, UI_BUILD_VERSION, UI_GIT_SHA))
                        .size(11)
                        .color(Color::from_rgb(0.88, 0.91, 0.94)),
                    text(format!(
                        "{}: {}",
                        s.core_version_label,
                        self.connected_version
                            .as_deref()
                            .map(|v| format!("wireloomd v{v}"))
                            .unwrap_or_else(|| s.not_connected.to_string())
                    ))
                    .size(11)
                    .color(Color::from_rgb(0.53, 0.94, 0.67)),
                    rule::horizontal(1),
                    text(s.route_diag_header).size(13).color(if self.route_has_hijack {
                        Color::from_rgb(0.97, 0.44, 0.44)
                    } else {
                        Color::from_rgb(0.53, 0.94, 0.67)
                    }),
                    button(text(s.diagnose_routes).size(12))
                        .width(Fill)
                        .on_press(Message::DiagnoseRoutes),
                    column(
                        self.route_diag_lines
                            .iter()
                            .map(|l| text(l).size(11).color(Color::from_rgb(0.75, 0.82, 0.90)).into())
                            .collect::<Vec<_>>(),
                    )
                    .spacing(2),
                    if !self.route_diag_json.is_empty() {
                        button(text(s.copy_snippet).size(11))
                            .on_press(Message::CopyText(self.route_diag_json.clone(), false))
                    } else {
                        button(text(s.network_header).size(11))
                            .on_press(Message::SelectTab(RightTab::Network))
                    },
                    rule::horizontal(1),
                    text(s.settings_notifications_note)
                        .size(11)
                        .color(Color::from_rgb(0.65, 0.72, 0.80)),
                    text(s.settings_shortcuts_note)
                        .size(11)
                        .color(Color::from_rgb(0.65, 0.72, 0.80)),
                ]
                .spacing(8)
                .into()
            }
        };

        let right_pane = container(column![tab_bar, rule::horizontal(1), right_body].spacing(8))
            .width(Length::Fixed(355.0))
            .padding(8);

        // Bottom Stateful Media & Telemetry Bar
        let bottom_bar = container(
            row![
                button(text(if self.voice_active {
                    format!("● {}", s.leave_voice)
                } else {
                    s.join_voice.to_string()
                }).size(12))
                .on_press(Message::VoiceAction("toggle_join".into())),
                button(text(if self.voice_muted {
                    format!("🔇 {}", s.unmute)
                } else {
                    s.mute.to_string()
                }).size(12))
                .on_press(Message::VoiceAction("toggle_mute".into())),
                button(text(if self.screen_sharing {
                    format!("■ {}", s.stop_share_short)
                } else {
                    s.start_share_short.to_string()
                }).size(12))
                .on_press(Message::ScreenShareAction("toggle_share".into())),
                button(text(s.watch_viewer).size(12))
                    .on_press(Message::ScreenShareAction("watch".into())),
                iced::widget::space::horizontal(),
                text(telemetry_text)
                    .size(12)
                    .color(Color::from_rgb(0.53, 0.94, 0.67)),
                text(&self.action_banner)
                    .size(12)
                    .color(Color::from_rgb(0.99, 0.88, 0.28)),
            ]
            .align_y(Alignment::Center)
            .spacing(8),
        )
        .padding(8);

        // Dual-mode adaptive layout: Mode A (Daily Chat) vs Mode B (Forza Collaboration).
        let main_area: Element<'_, Message> = if self.forza_mode {
            let narrow_rail = container(
                column![
                    button(text("💬").size(16)).padding([8, 6]).width(Fill).on_press(Message::ToggleForzaMode),
                    button(text("🏎").size(16)).padding([8, 6]).width(Fill).on_press(Message::ToggleForzaMode),
                    button(text("🧰").size(16)).padding([8, 6]).width(Fill).on_press(Message::SelectTab(RightTab::Files)),
                    button(text("⚙").size(16)).padding([8, 6]).width(Fill).on_press(Message::SelectTab(RightTab::Settings)),
                    iced::widget::space::vertical(),
                ]
                .spacing(6),
            )
            .width(Length::Fixed(52.0))
            .padding(4);

            let ports_str = self
                .forza_udp_ports
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let live_badge = if self.forza.streaming {
                format!(
                    "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz ({})",
                    s.forza_live,
                    self.forza.rate.vsync_hz,
                    self.forza.rate.draw_hz,
                    self.forza.hdr.udp_hz(),
                    self.forza.hdr.udp_packets_total.max(self.forza_packets_total)
                )
            } else if self.forza.udp_listening {
                format!("○ {} | UDP {}", s.forza_idle, ports_str)
            } else {
                format!("○ {}", s.forza_idle)
            };
            let forza_topbar = row![
                text(self.forza.current_car_badge()).size(12).color(Color::from_rgb(0.95, 0.98, 1.0)),
                button(text(if self.forza.dual_pk_mode { s.forza_single_view } else { s.forza_dual_pk_view }).size(11))
                    .padding([3, 8])
                    .on_press(Message::ToggleForzaDualPk),
                iced::widget::space::horizontal(),
                text(live_badge).size(11).color(if self.forza.streaming {
                    Color::from_rgb(0.14, 0.90, 0.52)
                } else {
                    Color::from_rgb(0.60, 0.68, 0.78)
                }),
                button(text(format!("📸 {}", s.forza_send_report)).size(11)).padding([3, 8]).on_press(Message::ForzaSendReport),
                button(text(s.forza_hud).size(11)).padding([3, 8]).on_press(Message::ForzaLaunchHud),
                button(text(format!("⇄ {}", s.forza_mirror_chat)).size(11)).padding([3, 8]).on_press(Message::ToggleForzaMirror),
                button(text(format!("⚙ {}", s.forza_controls)).size(11)).padding([3, 8]).on_press(Message::ToggleForzaControls),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let mut forza_stage = column![forza_topbar].spacing(6);
            if self.forza.show_controls_drawer {
                let ctrl_row = row![
                    button(text(if self.forza.udp_listening { s.forza_udp_stop } else { s.forza_udp_start }).size(11))
                        .on_press(Message::ForzaCmd(if self.forza.udp_listening { "stop_udp".into() } else { "start_udp".into() }, self.forza.demo_hz)),
                    button(text(if self.forza.demo_active && !self.forza.demo_dual { s.forza_demo_stop } else { s.forza_demo_single }).size(11))
                        .on_press(Message::ForzaCmd(if self.forza.demo_active && !self.forza.demo_dual { "stop_demo".into() } else { "start_demo".into() }, self.forza.demo_hz)),
                    button(text(if self.forza.demo_active && self.forza.demo_dual { s.forza_demo_stop } else { s.forza_demo_dual }).size(11))
                        .on_press(Message::ForzaCmd(if self.forza.demo_active && self.forza.demo_dual { "stop_demo".into() } else { "start_demo_dual".into() }, self.forza.demo_hz)),
                    button(text("60Hz").size(10)).on_press(Message::ForzaCmd("start_demo".into(), 60)),
                    button(text("120Hz").size(10)).on_press(Message::ForzaCmd("start_demo".into(), 120)),
                    button(text("144Hz").size(10)).on_press(Message::ForzaCmd("start_demo".into(), 144)),
                    button(text("240Hz").size(10)).on_press(Message::ForzaCmd("start_demo".into(), 240)),
                    button(text(if self.forza.use_imperial { s.forza_units_imperial } else { s.forza_units_metric }).size(10))
                        .on_press(Message::ForzaToggleUnit),
                    button(text(format!("{}:{}", s.forza_profile_label, self.forza.game_profile.to_ascii_uppercase())).size(10))
                        .on_press(Message::ForzaCycleProfile),
                    button(text(if self.forza.recording { s.forza_csv_stop } else { s.forza_csv_record }).size(10))
                        .on_press(Message::ForzaToggleRecord),
                    button(text(s.forza_reset_stats).size(10))
                        .on_press(Message::ForzaCmd("reset_stats".into(), self.forza.demo_hz)),
                ]
                .spacing(4)
                .align_y(Alignment::Center);
                forza_stage = forza_stage.push(ctrl_row);
            }
            forza_stage = forza_stage.push(
                canvas(self.forza.view_program(s))
                    .width(Fill)
                    .height(Fill),
            );
            let forza_col = container(forza_stage).width(Length::FillPortion(7)).height(Fill);
            let chat_col = container(center_pane).width(Length::FillPortion(3)).height(Fill);
            if self.ui_state.forza_chat_mirrored {
                row![narrow_rail, chat_col, forza_col].spacing(8).height(Fill).into()
            } else {
                row![narrow_rail, forza_col, chat_col].spacing(8).height(Fill).into()
            }
        } else {
            row![left_pane, center_pane, right_pane]
                .spacing(8)
                .height(Fill)
                .into()
        };

        column![top_bar, main_area, bottom_bar]
            .spacing(6)
            .padding(8)
            .into()
    }
}

fn daemon_worker_stream(
    (socket_path, _epoch): &(PathBuf, u64),
) -> iced::futures::stream::BoxStream<'static, DaemonUpdate> {
    let sock = socket_path.clone();
    Box::pin(iced::stream::channel(
        128,
        move |mut output: iced::futures::channel::mpsc::Sender<DaemonUpdate>| async move {
            use futures_util::SinkExt;

            let mut client = match IpcClient::connect(
                &sock,
                "iced",
                env!("CARGO_PKG_VERSION"),
                vec!["all".into()],
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    let _ = output.send(DaemonUpdate::Disconnected(e.to_string())).await;
                    std::future::pending::<()>().await;
                    return;
                }
            };

            let daemon_version = client.hello_ack().daemon_version.clone();
            let mut events_rx = client.take_event_receiver();
            let client = Arc::new(client);
            let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<DaemonCmd>();
            let mut current_channel = "general".to_string();

            let _ = output
                .send(DaemonUpdate::Connected {
                    daemon_version,
                    cmd_tx,
                })
                .await;

            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => {
                        match cmd {
                            DaemonCmd::Refresh { channel_id, search_query, refresh_adapters } => {
                                current_channel = channel_id.clone();
                                if let Some(snap) = fetch_snapshot(&client, &channel_id, &search_query, refresh_adapters).await {
                                    let _ = output.send(snap).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("#{channel_id}"))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                        let _ = output.send(snap).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!(
                                            "-#{channel_id} ({})", dc.affected_messages
                                        ))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, "general", "", false).await {
                                        let _ = output.send(snap).await;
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
                                    let _ = output.send(DaemonUpdate::Banner(msg)).await;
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
                                    let _ = output.send(DaemonUpdate::OlderMessages {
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("✓ {}", sd.display_name))).await;
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                            let _ = output.send(snap).await;
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(msg)).await;
                                    } else if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(msg)).await;
                                    } else if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("+ {fname}"))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                        let _ = output.send(snap).await;
                                    }
                                }
                            }
                            DaemonCmd::FetchFile { file_id, filename } => {
                                let export_dir = default_export_dir();
                                let _ = std::fs::create_dir_all(&export_dir);
                                let export_path = export_dir.join(&filename).to_string_lossy().to_string();
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::FetchFile(FetchFileRequest {
                                        file_id,
                                        export_path: export_path.clone(),
                                        pin: true,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::FetchFile(ff)) = r.payload {
                                        let out = if ff.exported_path.is_empty() { export_path } else { ff.exported_path };
                                        let _ = output.send(DaemonUpdate::Banner(format!(
                                            "{} -> {out}", ff.chunks_fetched
                                        ))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
                                    }
                                }
                            }
                            DaemonCmd::DeleteFile { file_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DeleteFile(DeleteFileRequest { file_id })),
                                }).await {
                                    if !r.ok && let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
                                    }
                                }
                            }
                            DaemonCmd::RemovePeer { node_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::RemovePeer(RemovePeerRequest { node_id })),
                                }).await {
                                    if !r.ok && let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
                                    }
                                }
                            }
                            DaemonCmd::InitCluster => {
                                let host = std::env::var("COMPUTERNAME")
                                    .or_else(|_| std::env::var("HOSTNAME"))
                                    .unwrap_or_else(|_| "iced-node".into());
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::InitCluster(InitClusterRequest {
                                        display_name: host,
                                        role: NodeRole::Full as i32,
                                        advertise_endpoints: vec![],
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::InitCluster(ic)) = r.payload {
                                        let _ = output.send(DaemonUpdate::InviteGenerated(ic.invite_code)).await;
                                        let _ = output.send(DaemonUpdate::Banner(ic.cluster_id_hex)).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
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
                                        let _ = output.send(DaemonUpdate::InviteGenerated(ci.invite_code)).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                }
                            }
                            DaemonCmd::JoinCluster { invite } => {
                                let host = std::env::var("COMPUTERNAME")
                                    .or_else(|_| std::env::var("HOSTNAME"))
                                    .unwrap_or_else(|_| "iced-node".into());
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::JoinCluster(JoinClusterRequest {
                                        invite_code: invite,
                                        display_name: host,
                                        role: NodeRole::Full as i32,
                                        advertise_endpoints: vec![],
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::JoinCluster(jc)) = r.payload {
                                        let _ = output.send(DaemonUpdate::Banner(jc.cluster_id_hex)).await;
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                            let _ = output.send(snap).await;
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                }
                            }
                            DaemonCmd::ReconnectPeers => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ReconnectPeers(ReconnectPeersRequest {})),
                                }).await
                                    && r.ok
                                    && let Some(response::Payload::ReconnectPeers(rp)) = r.payload
                                {
                                    let _ = output.send(DaemonUpdate::Banner(format!("Dial: {}", rp.triggered_peers))).await;
                                }
                            }
                            DaemonCmd::SelectBindAdapter(target) => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SelectBindAdapter(SelectBindAdapterRequest {
                                        adapter_id_or_ip: target,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::SelectBindAdapter(sb)) = r.payload {
                                        let _ = output.send(DaemonUpdate::Banner(format!(
                                            "{} (MTU {})",
                                            sb.bound_listen_addr, sb.effective_mtu
                                        ))).await;
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                                            let _ = output.send(snap).await;
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                }
                            }
                            DaemonCmd::VoiceAction { action, room_id, flag, volume, vad_threshold_db, quality_preset, target_node_id } => {
                                let eff_flag = if action == "set_ptt_mode" { !flag } else { flag };
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                                        action,
                                        room_id,
                                        flag: eff_flag,
                                        volume,
                                        vad_threshold_db,
                                        quality_preset,
                                        target_node_id,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::VoiceAction(v)) = r.payload {
                                        let _ = output.send(DaemonUpdate::VoiceState {
                                            active: v.active,
                                            muted: v.muted,
                                            deafened: v.deafened,
                                            ptt_mode: v.ptt_mode,
                                            master_volume: v.master_volume,
                                            vad_threshold_db: v.vad_threshold_db,
                                            quality_preset: v.quality_preset,
                                        }).await;
                                    } else if let Some(e) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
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
                                        let _ = output.send(DaemonUpdate::ForzaState {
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
                                        }).await;
                                    } else if let Some(e) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
                                    }
                                }
                            }
                            DaemonCmd::DiagnoseRoutes => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DiagnoseRoutes(ipc::DiagnoseRoutesRequest::default())),
                                }).await {
                                    if r.ok && let Some(response::Payload::DiagnoseRoutes(dr)) = r.payload {
                                        let mut lines = Vec::new();
                                        for e in dr.results {
                                            lines.push(format!("[{}] {} ({}) -> {} : {}", e.status, e.target_label, e.target_ip, e.actual_interface_name, e.message));
                                        }
                                        lines.extend(dr.warnings);
                                        let _ = output.send(DaemonUpdate::RouteDiag {
                                            lines,
                                            sing_box_json: dr.sing_box_exclude_json,
                                            has_hijack: dr.has_hijack,
                                        }).await;
                                    }
                                }
                            }
                            DaemonCmd::ScreenShareAction { action, target_node_id, bitrate_mbps, fps } => {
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
                                        if action == "watch" {
                                            let _ = try_spawn_viewer(&sock);
                                        }
                                        let _ = output.send(DaemonUpdate::ScreenState {
                                            sharing: s.sharing,
                                            watching: s.watching,
                                            codec: s.codec,
                                            mtu: s.negotiated_mtu,
                                            zero_copy: s.zero_copy_active,
                                        }).await;
                                    } else if let Some(e) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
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
                            let _ = output.send(DaemonUpdate::Disconnected("IPC closed".into())).await;
                            break;
                        };
                        match ev.payload {
                            Some(ipc_event::Payload::PeerPresenceChanged(_))
                            | Some(ipc_event::Payload::PeerBookUpdated(_))
                            | Some(ipc_event::Payload::ClusterStateChanged(_))
                            | Some(ipc_event::Payload::AdaptersChanged(_)) => {
                                if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                    let _ = output.send(snap).await;
                                }
                            }
                            Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                if let Some(m) = c.message {
                                    let _ = output.send(DaemonUpdate::ChatReceived(m)).await;
                                }
                            }
                            Some(ipc_event::Payload::ChunkTransferProgress(p)) => {
                                let fid = encode_hex(&p.file_id);
                                let short = &fid[..fid.len().min(8)];
                                let _ = output.send(DaemonUpdate::ChunkProgress(format!(
                                    "{short}: {}/{} ({} KB/s, {} src)",
                                    p.completed_chunks, p.total_chunks, p.bytes_per_sec / 1024, p.active_sources
                                ))).await;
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
                                let _ = output.send(DaemonUpdate::Telemetry {
                                    text,
                                    voice_active: t.voice_active,
                                    screen_sharing: t.screen_sharing,
                                    screen_watching: t.screen_watching,
                                }).await;
                            }
                            Some(ipc_event::Payload::ForzaStateChanged(fz)) => {
                                let _ = output.send(DaemonUpdate::ForzaState {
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
                                }).await;
                            }
                            _ => {}
                        }
                    }
                }
            }
        },
    ))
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
        .map(|p| {
            let link = match ipc::AdapterKind::try_from(p.link_kind) {
                Ok(ipc::AdapterKind::WireguardTun) => "WG",
                Ok(ipc::AdapterKind::PhysicalLan) => "LAN",
                Ok(ipc::AdapterKind::Loopback) => "LOCAL",
                _ => "OTHER",
            };
            PeerView {
                node_id: p.node_id,
                is_self: p.is_self,
                display_name: p.display_name,
                is_light: p.role == NodeRole::Light as i32,
                online: p.state == ipc::PeerConnectionState::Online as i32,
                link: link.into(),
                rtt_ms: p.rtt_ms,
                effective_mtu: p.effective_mtu,
                endpoints: p.endpoints.join(", "),
            }
        })
        .collect();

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
        .unwrap_or_default()
        .into_iter()
        .map(|f| {
            let hex = encode_hex(&f.file_id);
            FileView {
                file_id: f.file_id,
                short_id: hex.chars().take(8).collect(),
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
        .map(|a| {
            let kind_enum = ipc::AdapterKind::try_from(a.kind).unwrap_or(ipc::AdapterKind::Other);
            AdapterView {
                ipv4: a.ipv4_address,
                name: if a.is_selected_bind {
                    format!("★ {} [BIND]", a.name)
                } else {
                    a.name
                },
                kind_enum: a.kind,
                prefix_len: a.prefix_len,
                mtu: a.mtu,
                is_selected: a.is_selected_bind,
                is_proxy: kind_enum == ipc::AdapterKind::ProxyTun,
                is_up: a.is_up,
            }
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
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        PathBuf::from(home).join("Downloads").join("WireLoom")
    } else {
        std::env::temp_dir().join("wireloom-exports")
    }
}

fn try_spawn_viewer(socket_path: &std::path::Path) -> bool {
    let exe_name = if cfg!(windows) {
        "wireloom-viewer.exe"
    } else {
        "wireloom-viewer"
    };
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

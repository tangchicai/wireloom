#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod forza_view;
mod games_view;
mod selectable_text;

use selectable_text::{SelectableContent, SelectableText};

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::Parser;
use iced::advanced::text::highlighter::{Format, Highlighter};
use iced::keyboard::{self, Key, key::Named};
use iced::mouse;
use iced::widget::{
    button, canvas, checkbox, column, container, image as iced_image, mouse_area, operation, row,
    rule, scrollable, stack, text, text_editor, text_input, tooltip,
};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Event as IcedEvent, Fill, Font,
    Length, Padding, Point, Size, Subscription, Task, Theme, font, window,
};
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
    APP_ICON_DIM, APP_ICON_PNG_64, APP_ICON_RGBA_64, ChannelScrollState, CodeTokenKind,
    ForzaHudLaunchOptions, LanguagePref, Locale, MAX_PENDING_ATTACHMENTS, MD_CODE_BG,
    MD_CODE_BORDER, MD_INLINE_CODE_FG, MD_LINK_FG, MD_QUOTE_BAR, MD_QUOTE_BG, MdBlock, MdSpan,
    OsNotifier, SEMANTIC_CONNECTED, SEMANTIC_DANGER, SEMANTIC_DANGER_HOVER, SEMANTIC_DISCONNECTED,
    SEMANTIC_WARNING, Strings, ThemeTokens, UI_BUILD_VERSION, UI_GIT_SHA, UiState, WindowState,
    avatar_bg_rgb, avatar_fg_rgb, compute_album_rows, contrast_fg_rgb,
    extract_file_paths_from_text, format_date_pill, format_full_time, format_short_time,
    is_likely_image_path, normalize_accent_hex, open_file_native, open_url_native, parse_markdown,
    pick_any_file, pick_any_files, pick_image_file, read_clipboard_image_to_file,
    save_file_as_native, spawn_forza_hud_process_with_options,
    spawn_screen_viewer_process_with_exit, spans_to_plain, tokenize_code,
};

use crate::forza_view::ForzaPanelMode;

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

    let saved_win = UiState::load().get_window_state("iced").cloned();
    let (init_pos, init_w, init_h, init_max) = if let Some(saved) = saved_win {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let areas = wireloom_ui_common::enumerate_monitor_work_areas();
            let (pos_opt, w, h) = wireloom_ui_common::resolve_window_bounds(&saved, &areas);
            let pos = pos_opt
                .map(|(x, y)| window::Position::Specific(Point::new(x, y)))
                .unwrap_or(window::Position::Centered);
            (pos, w, h, saved.maximized)
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            let mut s = saved;
            s.sanitize();
            (window::Position::Default, s.width, s.height, s.maximized)
        }
    } else {
        (window::Position::Default, 1360.0, 880.0, false)
    };

    #[allow(unused_mut)]
    let mut win_settings = window::Settings {
        size: Size::new(init_w, init_h),
        position: init_pos,
        maximized: init_max,
        min_size: Some(Size::new(980.0, 640.0)),
        decorations: false,
        icon: window::icon::from_rgba(APP_ICON_RGBA_64.to_vec(), APP_ICON_DIM, APP_ICON_DIM).ok(),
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
    .antialiasing(true)
    .subscription(App::subscription)
    .window(win_settings)
    .run()
}

// --- Lightweight Markdown Inline Highlighter ---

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
            color: Some(Color::WHITE),
            font: Some(Font {
                weight: font::Weight::Bold,
                ..Font::DEFAULT
            }),
        },
        MdToken::Italic => Format {
            color: Some(Color::from_rgb8(0xE6, 0xED, 0xF3)),
            font: Some(Font {
                style: font::Style::Italic,
                ..Font::DEFAULT
            }),
        },
        MdToken::Strike => Format {
            color: Some(Color::from_rgb8(0x8B, 0x94, 0x9E)),
            font: None,
        },
        MdToken::Code => Format {
            color: Some(rgb_col(MD_INLINE_CODE_FG)),
            font: Some(Font::MONOSPACE),
        },
        MdToken::Link => Format {
            color: Some(rgb_col(MD_LINK_FG)),
            font: None,
        },
    }
}

struct CodeBlockHighlighter {
    lang: String,
    current_line: usize,
    spans: Vec<(Range<usize>, CodeTokenKind)>,
}

impl Highlighter for CodeBlockHighlighter {
    type Settings = String;
    type Highlight = CodeTokenKind;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, CodeTokenKind)>;

    fn new(settings: &Self::Settings) -> Self {
        Self {
            lang: settings.clone(),
            current_line: 0,
            spans: Vec::new(),
        }
    }

    fn update(&mut self, new_settings: &Self::Settings) {
        self.lang = new_settings.clone();
    }

    fn change_line(&mut self, line: usize) {
        self.current_line = line;
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        self.current_line = self.current_line.saturating_add(1);
        self.spans.clear();
        let mut offset = 0usize;
        for tok in tokenize_code(&self.lang, line) {
            let len = tok.text.len();
            if len > 0 {
                self.spans.push((offset..offset + len, tok.kind));
                offset += len;
            }
        }
        self.spans.clone().into_iter()
    }

    fn current_line(&self) -> usize {
        self.current_line
    }
}

fn format_code_token(tok: &CodeTokenKind, _theme: &Theme) -> Format<Font> {
    Format {
        color: Some(rgb_col(tok.rgb())),
        font: Some(Font::MONOSPACE),
    }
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
enum SplitterKind {
    DailyLeft,
    DailyRight,
    LeftChannels,
    ForzaSplit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenMenu {
    Cluster,
    Voice,
    Screen,
    Forza,
    More,
}

#[derive(Clone, Debug)]
enum ContextMenuTarget {
    Composer,
    Search,
    Upload,
    SidebarFilter,
    DisplayName,
    Channel { channel_id: String, name: String },
    Message { event_id: Vec<u8> },
    Peer { node_id: Vec<u8> },
    File { file_id: Vec<u8>, filename: String },
    Adapter { name: String, ipv4: String, is_proxy: bool },
}

#[derive(Clone, Debug)]
enum DangerAction {
    DeleteChannel { channel_id: String, name: String },
    DeleteMessage { event_id: Vec<u8> },
    DeleteFile { file_id: Vec<u8>, filename: String },
    RemovePeer { node_id: Vec<u8>, display_name: String },
    InitCluster,
    ResetForza,
}

#[derive(Clone, Debug)]
enum PromptKind {
    CreateChannel,
    RenameChannel { channel_id: String, current_name: String },
    JoinCluster,
    AddPeer,
    UpdateEndpoints,
    ForzaCarName { car_ordinal: i32 },
    ForzaDriverAlias { driver_id: String },
    ForzaUdpPorts,
    ForzaSelectDrivers,
    ForzaHudOptions,
    AdapterOverride { name: String, ipv4: String },
}

#[derive(Clone, Debug)]
struct LightboxItem {
    local_path: String,
    preview_path: String,
    filename: String,
    bytes: u64,
    file_id: Vec<u8>,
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
    preview_handle: Option<iced_image::Handle>,
}

#[derive(Clone, Copy, Debug)]
enum VectorGlyph {
    Minimize,
    Maximize,
    Close,
    ChevronDown,
    MoreDots,
    PaneLeft,
    PaneRight,
    Expand,
    Collapse,
}

struct VectorIcon {
    glyph: VectorGlyph,
    color: Color,
}

impl canvas::Program<Message> for VectorIcon {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let cx = w * 0.5;
        let cy = h * 0.5;
        let stroke = canvas::Stroke::default()
            .with_color(self.color)
            .with_width(1.35)
            .with_line_cap(canvas::LineCap::Round)
            .with_line_join(canvas::LineJoin::Round);
        match self.glyph {
            VectorGlyph::Minimize => {
                let p = canvas::Path::line(Point::new(cx - 4.5, cy), Point::new(cx + 4.5, cy));
                frame.stroke(&p, stroke);
            }
            VectorGlyph::Maximize => {
                let p = canvas::Path::rectangle(
                    Point::new(cx - 4.25, cy - 4.25),
                    Size::new(8.5, 8.5),
                );
                frame.stroke(&p, stroke);
            }
            VectorGlyph::Close => {
                let p1 = canvas::Path::line(
                    Point::new(cx - 4.0, cy - 4.0),
                    Point::new(cx + 4.0, cy + 4.0),
                );
                let p2 = canvas::Path::line(
                    Point::new(cx + 4.0, cy - 4.0),
                    Point::new(cx - 4.0, cy + 4.0),
                );
                frame.stroke(&p1, stroke);
                frame.stroke(&p2, stroke);
            }
            VectorGlyph::ChevronDown => {
                let mut b = canvas::path::Builder::new();
                b.move_to(Point::new(cx - 3.0, cy - 1.5));
                b.line_to(Point::new(cx, cy + 1.7));
                b.line_to(Point::new(cx + 3.0, cy - 1.5));
                frame.stroke(&b.build(), stroke);
            }
            VectorGlyph::MoreDots => {
                for dx in [-4.0_f32, 0.0, 4.0] {
                    let c = canvas::Path::circle(Point::new(cx + dx, cy), 1.25);
                    frame.fill(&c, self.color);
                }
            }
            VectorGlyph::PaneLeft => {
                let rect = canvas::Path::rectangle(
                    Point::new(cx - 5.5, cy - 4.75),
                    Size::new(11.0, 9.5),
                );
                let div = canvas::Path::line(
                    Point::new(cx - 1.8, cy - 4.5),
                    Point::new(cx - 1.8, cy + 4.5),
                );
                frame.stroke(&rect, stroke);
                frame.stroke(&div, stroke);
            }
            VectorGlyph::PaneRight => {
                let rect = canvas::Path::rectangle(
                    Point::new(cx - 5.5, cy - 4.75),
                    Size::new(11.0, 9.5),
                );
                let div = canvas::Path::line(
                    Point::new(cx + 1.8, cy - 4.5),
                    Point::new(cx + 1.8, cy + 4.5),
                );
                frame.stroke(&rect, stroke);
                frame.stroke(&div, stroke);
            }
            VectorGlyph::Expand => {
                let mut b = canvas::path::Builder::new();
                b.move_to(Point::new(cx + 0.5, cy - 4.0));
                b.line_to(Point::new(cx + 4.0, cy - 4.0));
                b.line_to(Point::new(cx + 4.0, cy - 0.5));
                b.move_to(Point::new(cx + 4.0, cy - 4.0));
                b.line_to(Point::new(cx - 4.0, cy + 4.0));
                b.move_to(Point::new(cx - 0.5, cy + 4.0));
                b.line_to(Point::new(cx - 4.0, cy + 4.0));
                b.line_to(Point::new(cx - 4.0, cy + 0.5));
                frame.stroke(&b.build(), stroke);
            }
            VectorGlyph::Collapse => {
                let mut b = canvas::path::Builder::new();
                b.move_to(Point::new(cx + 4.0, cy - 4.0));
                b.line_to(Point::new(cx + 0.8, cy - 0.8));
                b.move_to(Point::new(cx + 0.8, cy - 3.6));
                b.line_to(Point::new(cx + 0.8, cy - 0.8));
                b.line_to(Point::new(cx + 3.6, cy - 0.8));
                b.move_to(Point::new(cx - 4.0, cy + 4.0));
                b.line_to(Point::new(cx - 0.8, cy + 0.8));
                b.move_to(Point::new(cx - 0.8, cy + 3.6));
                b.line_to(Point::new(cx - 0.8, cy + 0.8));
                b.line_to(Point::new(cx - 3.6, cy + 0.8));
                frame.stroke(&b.build(), stroke);
            }
        }
        vec![frame.into_geometry()]
    }
}

fn vec_icon<'a>(glyph: VectorGlyph, size: f32, color: Color) -> Element<'a, Message> {
    canvas(VectorIcon { glyph, color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

fn rgb_col(rgb: u32) -> Color {
    Color::from_rgb8(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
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
    is_self: bool,
    display_name: String,
    is_light: bool,
    state_enum: i32,
    online: bool,
    link_kind: i32,
    rtt_ms: u32,
    effective_mtu: u32,
    endpoints: String,
    avatar_local_path: String,
}

enum RenderedBlock {
    Text {
        content: SelectableContent,
        is_quote: bool,
        has_inline_md: bool,
    },
    Code {
        lang: String,
        raw_code: String,
        content: SelectableContent,
    },
}

struct MessageView {
    event_id: Vec<u8>,
    short_id: String,
    channel_id: String,
    sender_node_id: Vec<u8>,
    sender: String,
    hlc_physical_ms: u64,
    hlc_logical: u32,
    body: String,
    is_edited: bool,
    is_deleted: bool,
    is_self: bool,
    attachments: Vec<MessageAttachmentView>,
    reply_to_event_id: Vec<u8>,
    reply_to_sender: String,
    reply_to_preview: String,
    blocks: Vec<RenderedBlock>,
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
            && att_match
    }

    fn from_proto(m: &ipc::ChatMessage) -> Self {
        let hex = encode_hex(&m.event_id);
        let short_id: String = hex.chars().take(12).collect();
        let body = if m.is_deleted {
            String::new()
        } else {
            m.body_text.clone()
        };
        let (blocks, links) = build_rendered_blocks(&body);
        let mut attachments: Vec<MessageAttachmentView> = Vec::new();
        if !m.attachments.is_empty() {
            for att in &m.attachments {
                let thumb = att.thumb_path.clone();
                let preview = if !att.preview_path.is_empty() {
                    att.preview_path.clone()
                } else if !thumb.is_empty() {
                    thumb.clone()
                } else {
                    att.local_path.clone()
                };
                // Chat bubble strictly loads <=1024px Core thumbnail (never full-res raw image!)
                let handle = if att.ready
                    && att.is_image
                    && !att.image_too_large
                    && !thumb.is_empty()
                    && Path::new(&thumb).is_file()
                {
                    Some(iced_image::Handle::from_path(&thumb))
                } else {
                    None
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
                    preview_handle: handle,
                });
            }
        } else if !m.attachment_file_id.is_empty() || !m.attachment_filename.is_empty() {
            let is_img = is_likely_image_path(&m.attachment_filename)
                || m.attachment_mime.to_ascii_lowercase().starts_with("image/");
            let handle = if m.attachment_ready
                && !m.attachment_local_path.is_empty()
                && Path::new(&m.attachment_local_path).is_file()
            {
                Some(iced_image::Handle::from_path(&m.attachment_local_path))
            } else {
                None
            };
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
                is_image: is_img && handle.is_some(),
                preview_handle: handle,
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
            attachments,
            reply_to_event_id: m.reply_to_event_id.clone(),
            reply_to_sender: m.reply_to_sender.clone(),
            reply_to_preview: m.reply_to_preview.clone(),
            blocks,
            links,
        }
    }

    fn selected_text(&self) -> Option<String> {
        for b in &self.blocks {
            let sel = match b {
                RenderedBlock::Text { content, .. } => content.selected_text(),
                RenderedBlock::Code { content, .. } => content.selected_text(),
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
    let mut merged_lines: Vec<String> = Vec::new();
    let flush_merged = |lines: &mut Vec<String>, out: &mut Vec<RenderedBlock>| {
        if lines.is_empty() {
            return;
        }
        let combined = lines.join("\n");
        lines.clear();
        let has_inline_md = text_has_inline_md(&combined);
        out.push(RenderedBlock::Text {
            content: SelectableContent::with_text(&combined),
            is_quote: false,
            has_inline_md,
        });
    };
    for blk in parsed {
        match blk {
            MdBlock::Heading { spans, .. } => {
                collect_links(&spans);
                let plain = spans_to_plain(&spans);
                merged_lines.push(format!("**{plain}**"));
            }
            MdBlock::CodeBlock { lang, code } => {
                flush_merged(&mut merged_lines, &mut out);
                let content = SelectableContent::with_text(&code);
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
                    content: SelectableContent::with_text(&plain),
                    is_quote: true,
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
            content: SelectableContent::with_text(body),
            is_quote: false,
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
    raw_name: String,
    display_name: String,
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
        udp_packets_total: u64,
    },
    GameState(Box<ipc::GameStateSnapshot>),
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
    AdaptersOnly(Vec<AdapterView>),
    FilesOnly(Vec<FileView>),
}

enum DaemonCmd {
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
    FetchFile {
        file_id: Vec<u8>,
        filename: String,
    },
    GetFileStatus {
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
    InitCluster,
    CreateInvite,
    JoinCluster {
        invite: String,
    },
    ReconnectPeers,
    SelectBindAdapter(String),
    SetAdapterOverride {
        adapter_name_or_ip: String,
        forced_kind: i32,
        clear_override: bool,
    },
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
        channel_id: String,
        primary_driver_id: String,
        secondary_driver_id: String,
        car_ordinal: i32,
        custom_name: String,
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

#[derive(Debug, Clone)]
enum Message {
    Daemon(DaemonUpdate),
    ReconnectIpc,
    Refresh,
    SwitchWorkspace(ActiveWorkspace),
    GameAction(ipc::GameActionRequest),
    GameBoardEvt(games_view::GameBoardEvent),
    GameSelectTab(GamesPanelTab),
    GameTogglePanel,
    GameToggleChat,
    GameCycleTargetPeer,
    ToggleLeftPane,
    ToggleRightPane,
    ResetLayout,
    StartSplitterDrag(SplitterKind),
    DragMoved(Point),
    EndSplitterDrag,
    ToggleMenu(OpenMenu),
    CloseOverlays,
    SelectChannel(String),
    SidebarFilterChanged(String),
    OpenPrompt(PromptKind),
    PromptInputChanged(String),
    PromptSubmit,
    RequestDanger(DangerAction),
    ToggleDeleteMerge(bool),
    ConfirmDanger { move_messages_to_general: bool },
    CancelDanger,
    ToggleChannelManageSubmenu,
    LoadOlderForChannel(String),
    RefreshChannel(String),
    SearchChanged(String),
    SearchSubmit,
    ComposerAction(text_editor::Action),
    ComposerUndo,
    ComposerRedo,
    ToggleComposerExpand,
    CollapseComposerExpand,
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
    FilesPicked(Vec<String>),
    RemovePendingAttachment(usize),
    ClearPendingAttachments,
    OpenLightbox {
        items: Vec<LightboxItem>,
        index: usize,
    },
    LightboxNav(i32),
    LightboxClose,
    LightboxSaveOriginal(String, String),
    LightboxSaved(Option<String>),
    OpenImage(String),
    PickAnyFile,
    AnyFilePicked(Option<String>),
    LoadOlderMessages,
    DisplayNameInputChanged(String),
    SaveDisplayName,
    PickAvatarImage,
    AvatarImagePicked(Option<String>),
    ResetAvatar,
    ToggleTimestamp(Vec<u8>),
    ChatScrolled(scrollable::Viewport),
    JumpToBottom,
    JumpToMessage(Vec<u8>),
    OpenContextMenu(ContextMenuTarget),
    CopyText(String, bool),
    CopyVersionInfo,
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
    CreateInvite,
    ReconnectPeers,
    SelectBindAdapter(String),
    SetAdapterOverride {
        target: String,
        kind: i32,
        clear: bool,
    },
    SetLanguage(LanguagePref),
    SetAccentColor(String),
    AccentInputChanged(String),
    ApplyAccentInput,
    WindowDrag,
    WindowShowSystemMenu,
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    WindowResize(window::Direction),
    WindowMaximizedQueried(bool),
    WindowStateSaveDebounced(u64),
    CursorTracked(Point),
    UploadPathChanged(String),
    UploadFile,
    FetchFile {
        file_id: Vec<u8>,
        filename: String,
    },
    InspectFileStatus {
        file_id: Vec<u8>,
        filename: String,
    },
    OpenUrl(String),
    ClipboardImageChecked(Option<String>),
    SetBitrate(u32),
    SetFps(u32),
    CycleMediaTarget,
    WatchPeerScreen(Vec<u8>, String),
    OpenPeerVoiceMix(Vec<u8>),
    VoiceAction(String),
    SetVoiceQuality(String),
    SetVoiceMasterVol(f32),
    SetVoiceVad(f32),
    SetVoicePttPressed(bool),
    SetPeerMix {
        node_id: Vec<u8>,
        volume: f32,
        muted: bool,
    },
    ForzaCycleProfile,
    ForzaSetPanelMode(ForzaPanelMode),
    ForzaToggleAutoFollow,
    ForzaSwapDrivers,
    ForzaSetDemoHz(u32),
    ForzaSelectDriverPair(String, String),
    ToggleForzaMirror,
    ToggleForzaDualPk,
    ForzaVsync,
    ForzaCmd(String, u32),
    ForzaToggleUnit,
    ForzaToggleRecord,
    ForzaToggleAutoReset,
    ForzaSendReport,
    ForzaLaunchHud,
    ForzaSetHudLayout(String),
    ForzaSetHudOpacity(f32),
    ForzaToggleHudLocked,
    ForzaToggleHudMinimap,
    ForzaResetHudPos,
    DiagnoseRoutes,
    ScreenShareAction(String),
    RefreshAdapters,
    RuntimeEvent(IcedEvent),
}

struct App {
    socket_path: PathBuf,
    app_icon_handle: iced_image::Handle,
    conn_epoch: u64,
    cmd_tx: Option<mpsc::UnboundedSender<DaemonCmd>>,
    ui_state: UiState,
    notifier: OsNotifier,
    connected_version: Option<String>,
    offline_reason: Option<String>,
    node_summary: String,
    scale_factor: f32,
    logical_size: Size,
    workspace: ActiveWorkspace,
    open_menu: Option<OpenMenu>,
    context_menu: Option<ContextMenuTarget>,
    last_cursor: Point,
    menu_anchor: Point,
    last_titlebar_click: Option<Instant>,
    accent_input: String,
    danger_dialog: Option<DangerAction>,
    delete_channel_merge_checked: bool,
    channel_manage_expanded: bool,
    lightbox: Option<LightboxState>,
    prompt_dialog: Option<PromptKind>,
    prompt_input: String,
    dragging_splitter: Option<SplitterKind>,
    drag_origin: Option<(Point, f32)>,
    last_splitter_press: Option<(SplitterKind, Instant)>,
    active_channel: String,
    channels: Vec<ChannelView>,
    sidebar_filter: String,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    has_older_messages: bool,
    loading_older: bool,
    expanded_timestamps: HashSet<Vec<u8>>,
    chat_scroll_id: iced::widget::Id,
    chat_at_bottom: bool,
    chat_scroll_fraction: f32,
    chat_needs_initial_scroll: bool,
    suppress_next_chat_scroll_reset: bool,
    last_chat_vp_h: f32,
    window_focused: bool,
    highlighted_event_id: Option<(Vec<u8>, Instant)>,
    pending_jump_event_id: Option<Vec<u8>>,
    unread_below: u32,
    sticky_date_label: String,
    files: Vec<FileView>,
    adapters: Vec<AdapterView>,
    search_query: String,
    composer_content: text_editor::Content,
    composer_expanded: bool,
    composer_undo_stack: Vec<String>,
    composer_redo_stack: Vec<String>,
    composer_last_edit_at: Option<Instant>,
    composer_last_was_delete: bool,
    editing_target: Option<(Vec<u8>, String)>,
    reply_target: Option<(Vec<u8>, String, String)>,
    pending_attachments: Vec<String>,
    pending_thumb_handles: HashMap<String, iced_image::Handle>,
    display_name_input: String,
    local_display_name: String,
    self_node_id: Vec<u8>,
    avatar_handles: HashMap<Vec<u8>, (String, iced_image::Handle)>,
    forza_udp_ports: Vec<u32>,
    forza_packets_total: u64,
    game_state: ipc::GameStateSnapshot,
    game_selected_sq: Option<i32>,
    game_panel_tab: GamesPanelTab,
    game_panel_open: bool,
    game_chat_open: bool,
    game_target_peer: Option<(Vec<u8>, String)>,
    forza_drivers: Vec<(String, String)>,
    upload_path_input: String,
    chunk_progress: String,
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
    programmatic_bottom_until: Option<Instant>,
    normal_window_state: WindowState,
    window_maximized: bool,
    win_save_seq: u64,
}

fn iced_win_ctrl_btn(is_close: bool, tok: ThemeTokens) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if hovered {
                Some(Background::Color(if is_close {
                    rgb_col(SEMANTIC_DANGER_HOVER)
                } else {
                    rgb_col(tok.bg_l3_hover_rgb)
                }))
            } else {
                None
            },
            text_color: if hovered {
                Color::WHITE
            } else {
                rgb_col(tok.text_secondary_rgb)
            },
            border: Border {
                radius: 6.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

fn iced_ghost_btn(danger: bool, tok: ThemeTokens) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if hovered {
                Some(Background::Color(if danger {
                    Color::from_rgba(0.86, 0.15, 0.15, 0.18)
                } else {
                    rgb_col(tok.bg_l3_hover_rgb)
                }))
            } else {
                None
            },
            text_color: if danger {
                rgb_col(SEMANTIC_DISCONNECTED)
            } else if hovered {
                rgb_col(tok.text_primary_rgb)
            } else {
                rgb_col(tok.badge_text_rgb)
            },
            border: Border {
                radius: 6.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

fn iced_neutral_btn(active: bool, tok: ThemeTokens) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if active {
                if hovered {
                    rgb_col(tok.bg_l3_hover_rgb)
                } else {
                    rgb_col(tok.badge_bg_rgb)
                }
            } else if hovered {
                rgb_col(tok.bg_l3_hover_rgb)
            } else {
                rgb_col(tok.bg_l3_rgb)
            })),
            text_color: if active || hovered {
                rgb_col(tok.text_primary_rgb)
            } else {
                rgb_col(tok.badge_text_rgb)
            },
            border: Border {
                color: if active || hovered {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.14)
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.07)
                },
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn iced_danger_btn() -> impl Fn(&Theme, button::Status) -> button::Style {
    |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                rgb_col(SEMANTIC_DANGER_HOVER)
            } else {
                rgb_col(SEMANTIC_DANGER)
            })),
            text_color: Color::WHITE,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn iced_primary_btn(tok: ThemeTokens) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if hovered {
            tok.accent_hover_rgb
        } else {
            tok.accent_rgb
        };
        button::Style {
            background: Some(Background::Color(rgb_col(bg))),
            text_color: rgb_col(contrast_fg_rgb(bg)),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn iced_composer_btn(
    is_send: bool,
    has_draft: bool,
    tok: ThemeTokens,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = match status {
            button::Status::Pressed => Some(Background::Color(rgb_col(tok.badge_bg_rgb))),
            button::Status::Hovered => Some(Background::Color(rgb_col(tok.bg_l3_hover_rgb))),
            _ => None,
        };
        let fg = if is_send {
            if has_draft {
                rgb_col(tok.accent_text_rgb)
            } else if hovered {
                rgb_col(tok.text_primary_rgb)
            } else {
                rgb_col(tok.text_secondary_rgb)
            }
        } else if hovered {
            rgb_col(tok.text_primary_rgb)
        } else {
            rgb_col(tok.text_secondary_rgb)
        };
        button::Style {
            background: bg,
            text_color: fg,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        }
    }
}

fn iced_input_style(tok: ThemeTokens) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let border_col = match status {
            text_input::Status::Focused { .. } => rgb_col(tok.focus_border_rgb),
            text_input::Status::Hovered => Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            _ => Color::from_rgba(1.0, 1.0, 1.0, 0.07),
        };
        text_input::Style {
            background: Background::Color(rgb_col(tok.bg_l3_rgb)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 6.0.into(),
            },
            icon: rgb_col(tok.text_muted_rgb),
            placeholder: rgb_col(tok.text_muted_rgb),
            value: rgb_col(tok.text_primary_rgb),
            selection: Color::from_rgba8(tok.r, tok.g, tok.b, 0.35),
        }
    }
}

fn iced_editor_style(tok: ThemeTokens) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let border_col = match status {
            text_editor::Status::Focused { .. } => rgb_col(tok.focus_border_rgb),
            text_editor::Status::Hovered => Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            _ => Color::from_rgba(1.0, 1.0, 1.0, 0.07),
        };
        text_editor::Style {
            background: Background::Color(rgb_col(tok.bg_l3_rgb)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 8.0.into(),
            },
            placeholder: rgb_col(tok.text_muted_rgb),
            value: rgb_col(tok.text_primary_rgb),
            selection: Color::from_rgba8(tok.r, tok.g, tok.b, 0.35),
        }
    }
}

fn sender_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn pill_btn(active: bool, accent: Color, tok: ThemeTokens) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let acc_u32 = ((accent.r * 255.0).round() as u32) << 16
            | ((accent.g * 255.0).round() as u32) << 8
            | ((accent.b * 255.0).round() as u32);
        button::Style {
            background: Some(Background::Color(if active {
                accent
            } else if hovered {
                rgb_col(tok.bg_l3_hover_rgb)
            } else {
                rgb_col(tok.bg_l3_rgb)
            })),
            text_color: if active {
                rgb_col(contrast_fg_rgb(acc_u32))
            } else if hovered {
                rgb_col(tok.text_primary_rgb)
            } else {
                rgb_col(tok.badge_text_rgb)
            },
            border: Border {
                color: if active {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.16)
                } else if hovered {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.14)
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.07)
                },
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn channel_row_btn(active: bool, tok: ThemeTokens) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if active {
                rgb_col(tok.accent_soft_bg_rgb)
            } else if hovered {
                rgb_col(tok.bg_l3_hover_rgb)
            } else {
                Color::TRANSPARENT
            })),
            text_color: if active {
                rgb_col(tok.accent_soft_fg_rgb)
            } else if hovered {
                rgb_col(tok.text_primary_rgb)
            } else {
                rgb_col(tok.text_secondary_rgb)
            },
            border: Border {
                color: if active {
                    rgb_col(tok.accent_border_rgb)
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

impl App {
    fn strings(&self) -> &'static Strings {
        Strings::for_pref(self.ui_state.language)
    }

    fn record_composer_undo(&mut self, prev: String, is_delete: bool, force_boundary: bool) {
        let now = Instant::now();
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
        let mut ui_state = UiState::load();
        ui_state.clamp_layout();
        let ui_state_vol_init = ui_state.voice_master_volume;
        let ui_state_vad_init = ui_state.voice_vad_threshold_db;
        let ui_state_preset_init = ui_state.voice_quality_preset.clone();
        let ui_state_accent_init = ui_state.accent_color.clone();
        let ui_state_forza_ar_init = ui_state.forza_auto_reset;
        let init_win_state = ui_state
            .get_window_state("iced")
            .cloned()
            .unwrap_or(WindowState {
                width: 1360.0,
                height: 880.0,
                x: None,
                y: None,
                maximized: false,
            });
        let init_win_max = init_win_state.maximized;
        let init_win_size = Size::new(init_win_state.width, init_win_state.height);
        let mut init_forza = forza_view::ForzaDashboardState::default();
        init_forza.auto_reset_enabled = ui_state_forza_ar_init;
        let app = Self {
            socket_path,
            app_icon_handle: iced_image::Handle::from_bytes(APP_ICON_PNG_64),
            conn_epoch: 1,
            cmd_tx: None,
            ui_state,
            notifier: OsNotifier::new("org.wireloom.ui.iced"),
            connected_version: None,
            offline_reason: None,
            node_summary: String::new(),
            scale_factor: 1.0,
            logical_size: init_win_size,
            workspace: ActiveWorkspace::Chat,
            open_menu: None,
            context_menu: None,
            last_cursor: Point::new(400.0, 48.0),
            menu_anchor: Point::new(400.0, 48.0),
            last_titlebar_click: None,
            accent_input: ui_state_accent_init,
            danger_dialog: None,
            delete_channel_merge_checked: true,
            channel_manage_expanded: false,
            lightbox: None,
            prompt_dialog: None,
            prompt_input: String::new(),
            dragging_splitter: None,
            drag_origin: None,
            last_splitter_press: None,
            active_channel: "general".into(),
            channels: vec![ChannelView {
                id: "general".into(),
                name: "general".into(),
            }],
            sidebar_filter: String::new(),
            peers: Vec::new(),
            messages: Vec::new(),
            has_older_messages: false,
            loading_older: false,
            expanded_timestamps: HashSet::new(),
            chat_scroll_id: iced::widget::Id::unique(),
            chat_at_bottom: true,
            chat_scroll_fraction: 1.0,
            chat_needs_initial_scroll: true,
            suppress_next_chat_scroll_reset: false,
            last_chat_vp_h: 0.0,
            window_focused: true,
            highlighted_event_id: None,
            pending_jump_event_id: None,
            unread_below: 0,
            sticky_date_label: String::new(),
            files: Vec::new(),
            adapters: Vec::new(),
            search_query: String::new(),
            composer_content: text_editor::Content::new(),
            composer_expanded: false,
            composer_undo_stack: Vec::new(),
            composer_redo_stack: Vec::new(),
            composer_last_edit_at: None,
            composer_last_was_delete: false,
            editing_target: None,
            reply_target: None,
            pending_attachments: Vec::new(),
            pending_thumb_handles: HashMap::new(),
            display_name_input: String::new(),
            local_display_name: String::new(),
            self_node_id: Vec::new(),
            avatar_handles: HashMap::new(),
            forza_udp_ports: vec![5300, 5555],
            forza_packets_total: 0,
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
            forza_drivers: Vec::new(),
            upload_path_input: String::new(),
            chunk_progress: String::new(),
            last_invite: String::new(),
            voice_active: false,
            voice_muted: false,
            voice_deafened: false,
            voice_ptt_mode: false,
            voice_ptt_pressed: false,
            voice_master_vol: ui_state_vol_init,
            voice_vad_db: ui_state_vad_init,
            voice_quality: ui_state_preset_init,
            peer_mix: HashMap::new(),
            forza: init_forza,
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
            programmatic_bottom_until: None,
            normal_window_state: init_win_state,
            window_maximized: init_win_max,
            win_save_seq: 0,
        };
        (app, Task::none())
    }

    fn send_cmd(&self, cmd: DaemonCmd) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(cmd);
        }
    }

    fn send_forza_simple(&self, action: &str, demo_hz: u32) {
        self.send_cmd(DaemonCmd::ForzaAction {
            action: action.into(),
            demo_hz,
            game_profile: self.forza.game_profile.clone(),
            use_imperial: None,
            recording: None,
            auto_reset: None,
            channel_id: self.active_channel.clone(),
            primary_driver_id: String::new(),
            secondary_driver_id: String::new(),
            car_ordinal: 0,
            custom_name: String::new(),
            udp_ports: Vec::new(),
        });
    }

    fn is_chat_visible(&self) -> bool {
        matches!(
            self.workspace,
            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
        )
    }

    fn schedule_window_state_save(&mut self) -> Task<Message> {
        let mut st = self.normal_window_state.clone();
        st.maximized = self.window_maximized;
        if !self.ui_state.set_window_state("iced", st) {
            return Task::none();
        }
        self.win_save_seq = self.win_save_seq.wrapping_add(1);
        let seq = self.win_save_seq;
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                seq
            },
            Message::WindowStateSaveDebounced,
        )
    }

    fn flush_window_state_to_ui_state(&mut self) {
        let mut st = self.normal_window_state.clone();
        st.maximized = self.window_maximized;
        let _ = self.ui_state.set_window_state("iced", st);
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

    fn send_game_action(&self, mut req: ipc::GameActionRequest) {
        if req.channel_id.is_empty() {
            req.channel_id = self.active_channel.clone();
        }
        if req.game_id.is_empty() {
            req.game_id = self.game_state.active_game.clone();
        }
        self.send_cmd(DaemonCmd::GameAction(req));
    }

    fn restore_live_chat_scroll_task(&mut self) -> Task<Message> {
        if self.chat_at_bottom || self.messages.is_empty() {
            self.chat_scroll_fraction = 1.0;
            self.unread_below = 0;
            self.sticky_date_label.clear();
            operation::snap_to_end(self.chat_scroll_id.clone())
        } else {
            self.recompute_sticky_date();
            operation::snap_to(
                self.chat_scroll_id.clone(),
                scrollable::RelativeOffset {
                    x: 0.0,
                    y: self.chat_scroll_fraction.clamp(0.0, 1.0),
                },
            )
        }
    }

    fn switch_workspace(&mut self, next: ActiveWorkspace) -> Task<Message> {
        self.open_menu = None;
        self.context_menu = None;
        // Strict no-op when re-clicking the already-active workspace: never rebuild or reset scroll!
        if self.workspace == next {
            return Task::none();
        }
        if self.workspace == ActiveWorkspace::Forza && next != ActiveWorkspace::Forza {
            self.forza.rate.reset();
        }
        self.workspace = next;
        match next {
            ActiveWorkspace::Forza => {
                self.send_forza_simple("get_state", self.forza.demo_hz);
                self.forza.force_refresh();
                self.forza_drivers = self.forza.active_drivers();
            }
            ActiveWorkspace::Games => {
                self.send_game_action(ipc::GameActionRequest {
                    action: "get_state".into(),
                    ..Default::default()
                });
            }
            ActiveWorkspace::Settings => self.send_cmd(DaemonCmd::RefreshAdapters),
            ActiveWorkspace::Files => self.send_cmd(DaemonCmd::RefreshFiles),
            ActiveWorkspace::Chat => {}
        }
        if matches!(
            next,
            ActiveWorkspace::Chat | ActiveWorkspace::Forza | ActiveWorkspace::Games
        ) {
            if self.chat_at_bottom && self.window_focused {
                self.notifier.dismiss_channel(&self.active_channel);
            }
            self.suppress_next_chat_scroll_reset = true;
            return self.restore_live_chat_scroll_task();
        }
        Task::none()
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
                    self.send_cmd(DaemonCmd::ForzaAction {
                        action: "set_options".into(),
                        demo_hz: self.forza.demo_hz,
                        game_profile: String::new(),
                        use_imperial: None,
                        recording: None,
                        auto_reset: Some(self.ui_state.forza_auto_reset),
                        channel_id: self.active_channel.clone(),
                        primary_driver_id: String::new(),
                        secondary_driver_id: String::new(),
                        car_ordinal: 0,
                        custom_name: String::new(),
                        udp_ports: Vec::new(),
                    });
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
                    if !local_display_name.is_empty()
                        && self.local_display_name != local_display_name
                    {
                        self.local_display_name = local_display_name.clone();
                        if self.display_name_input.trim().is_empty() {
                            self.display_name_input = local_display_name;
                        }
                    }
                    if !channels.is_empty() {
                        self.channels = channels;
                    }
                    for p in &peers {
                        if p.is_self {
                            self.self_node_id = p.node_id.clone();
                        }
                        if !p.avatar_local_path.is_empty() && Path::new(&p.avatar_local_path).is_file() {
                            let needs_load = self
                                .avatar_handles
                                .get(&p.node_id)
                                .map(|(prev_p, _)| prev_p != &p.avatar_local_path)
                                .unwrap_or(true);
                            if needs_load {
                                self.avatar_handles.insert(
                                    p.node_id.clone(),
                                    (
                                        p.avatar_local_path.clone(),
                                        iced_image::Handle::from_path(&p.avatar_local_path),
                                    ),
                                );
                            }
                        } else {
                            self.avatar_handles.remove(&p.node_id);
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
                            next_msgs.push(MessageView::from_proto(m));
                        }
                    }
                    self.messages = next_msgs;
                    self.has_older_messages = has_more_messages;
                    self.loading_older = false;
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
                    let is_remote_new =
                        !raw_msg.is_self && !raw_msg.is_deleted && !raw_msg.is_edited;
                    let already_seen = self.messages.iter().any(|x| x.event_id == raw_msg.event_id);
                    let actively_reading = self.window_focused
                        && self.chat_at_bottom
                        && raw_msg.channel_id == self.active_channel
                        && self.is_chat_visible();
                    if is_remote_new && !already_seen && !actively_reading {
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
                    auto_reset,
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
                    self.forza.auto_reset_enabled = auto_reset;
                    self.forza.game_profile = game_profile;
                    if !udp_ports.is_empty() {
                        self.forza_udp_ports = udp_ports;
                    }
                    self.forza_packets_total = udp_packets_total;
                    if !shm_path.is_empty() {
                        self.forza.shm_path = Some(shm_path);
                    }
                    self.forza.force_refresh();
                    self.forza_drivers = self.forza.active_drivers();
                    if !active {
                        self.forza.rate.reset();
                    }
                }
                DaemonUpdate::GameState(st) => {
                    self.game_state = *st;
                    self.game_selected_sq = None;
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
                    let was_watching = self.screen_watching;
                    self.screen_sharing = sharing;
                    self.screen_watching = watching;
                    self.screen_codec = codec;
                    self.screen_mtu = mtu;
                    self.screen_zero_copy = zero_copy;
                    if !was_watching && watching {
                        let target_hex = if self.media_target_node_id.is_empty() {
                            None
                        } else {
                            Some(encode_hex(&self.media_target_node_id))
                        };
                        let cmd_tx_opt = self.cmd_tx.clone();
                        spawn_screen_viewer_process_with_exit(
                            &self.socket_path,
                            target_hex.as_deref(),
                            move || {
                                if let Some(tx) = cmd_tx_opt {
                                    let _ = tx.send(DaemonCmd::ScreenShareAction {
                                        action: "stop_watch".into(),
                                        target_node_id: vec![],
                                        bitrate_mbps: 0,
                                        fps: 0,
                                    });
                                }
                            },
                        );
                    }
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
                self.open_menu = None;
                self.conn_epoch = self.conn_epoch.wrapping_add(1);
                self.connected_version = None;
                self.offline_reason = None;
                self.cmd_tx = None;
            }
            Message::Refresh | Message::SearchSubmit => {
                self.open_menu = None;
                self.action_banner.clear();
                self.refresh_now(false);
            }
            Message::RefreshAdapters => {
                self.action_banner.clear();
                self.refresh_now(true);
            }
            Message::SwitchWorkspace(ws) => {
                if self.workspace == ws {
                    self.open_menu = None;
                    self.context_menu = None;
                    return Task::none();
                }
                self.action_banner.clear();
                return self.switch_workspace(ws);
            }
            Message::GameAction(req) => {
                self.send_game_action(req);
            }
            Message::GameBoardEvt(ev) => match ev {
                games_view::GameBoardEvent::XiangqiClickSquare(sq) => {
                    if self.game_state.is_over || self.game_state.thinking {
                        return Task::none();
                    }
                    let pc = self.game_state.xiangqi_board.get(sq as usize).copied().unwrap_or(0);
                    let turn = self.game_state.side_to_move;
                    if let Some(from) = self.game_selected_sq {
                        if from == sq {
                            self.game_selected_sq = None;
                        } else if pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0)) {
                            self.game_selected_sq = Some(sq);
                        } else {
                            self.game_selected_sq = None;
                            self.send_game_action(ipc::GameActionRequest {
                                action: "make_move".into(),
                                from_sq: from,
                                to_sq: sq,
                                ..Default::default()
                            });
                        }
                    } else if pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0)) {
                        self.game_selected_sq = Some(sq);
                    }
                }
                games_view::GameBoardEvent::GomokuClickCell(cell) => {
                    if self.game_state.is_over || self.game_state.thinking {
                        return Task::none();
                    }
                    if self.game_state.gomoku_board.get(cell as usize).copied().unwrap_or(1) == 0 {
                        self.send_game_action(ipc::GameActionRequest {
                            action: "make_move".into(),
                            from_sq: cell,
                            to_sq: cell,
                            ..Default::default()
                        });
                    }
                }
            },
            Message::GameSelectTab(t) => {
                self.game_panel_tab = t;
                self.game_panel_open = true;
            }
            Message::GameTogglePanel => {
                self.game_panel_open = !self.game_panel_open;
            }
            Message::GameToggleChat => {
                self.game_chat_open = !self.game_chat_open;
            }
            Message::GameCycleTargetPeer => {
                let remote: Vec<(Vec<u8>, String)> = self
                    .peers
                    .iter()
                    .filter(|p| !p.is_self && p.online)
                    .map(|p| (p.node_id.clone(), p.display_name.clone()))
                    .collect();
                if remote.is_empty() {
                    self.game_target_peer = None;
                } else if let Some((ref cur_id, _)) = self.game_target_peer {
                    let pos = remote.iter().position(|(id, _)| id == cur_id);
                    self.game_target_peer = match pos {
                        Some(i) if i + 1 < remote.len() => Some(remote[i + 1].clone()),
                        _ => None,
                    };
                } else {
                    self.game_target_peer = Some(remote[0].clone());
                }
            }
            Message::ToggleLeftPane => {
                self.open_menu = None;
                self.ui_state.left_pane_collapsed = !self.ui_state.left_pane_collapsed;
                self.ui_state.save();
            }
            Message::ToggleRightPane => {
                self.open_menu = None;
                self.ui_state.right_pane_collapsed = !self.ui_state.right_pane_collapsed;
                self.ui_state.save();
            }
            Message::ResetLayout => {
                self.open_menu = None;
                self.ui_state.reset_layout();
                self.ui_state.save();
            }
            Message::StartSplitterDrag(kind) => {
                let now = Instant::now();
                let is_dbl = self
                    .last_splitter_press
                    .is_some_and(|(k, t)| k == kind && now.saturating_duration_since(t).as_millis() <= 320);
                if is_dbl {
                    self.last_splitter_press = None;
                    self.dragging_splitter = None;
                    self.drag_origin = None;
                    match kind {
                        SplitterKind::DailyLeft => self.ui_state.left_pane_width = 250.0,
                        SplitterKind::DailyRight => self.ui_state.right_pane_width = 330.0,
                        SplitterKind::LeftChannels => self.ui_state.left_channels_height = 150.0,
                        SplitterKind::ForzaSplit => self.ui_state.forza_split_ratio = 0.66,
                    }
                    self.ui_state.clamp_layout();
                    self.ui_state.save();
                } else {
                    self.last_splitter_press = Some((kind, now));
                    self.dragging_splitter = Some(kind);
                    self.drag_origin = None;
                }
            }
            Message::DragMoved(pos) => {
                if let Some(kind) = self.dragging_splitter {
                    let (start_pos, start_val) = match self.drag_origin {
                        Some(o) => o,
                        None => {
                            let init = match kind {
                                SplitterKind::DailyLeft => self.ui_state.left_pane_width,
                                SplitterKind::DailyRight => self.ui_state.right_pane_width,
                                SplitterKind::LeftChannels => self.ui_state.left_channels_height,
                                SplitterKind::ForzaSplit => self.ui_state.forza_split_ratio,
                            };
                            self.drag_origin = Some((pos, init));
                            (pos, init)
                        }
                    };
                    let dx = pos.x - start_pos.x;
                    let dy = pos.y - start_pos.y;
                    match kind {
                        SplitterKind::DailyLeft => {
                            let max_left = (self.logical_size.width - 52.0 - 380.0
                                - if self.ui_state.right_pane_collapsed { 0.0 } else { self.ui_state.right_pane_width })
                                .clamp(150.0, 380.0);
                            self.ui_state.left_pane_width = (start_val + dx).clamp(150.0, max_left);
                        }
                        SplitterKind::DailyRight => {
                            let max_right = (self.logical_size.width - 52.0 - 380.0
                                - if self.ui_state.left_pane_collapsed { 0.0 } else { self.ui_state.left_pane_width })
                                .clamp(280.0, 480.0);
                            self.ui_state.right_pane_width = (start_val - dx).clamp(280.0, max_right);
                        }
                        SplitterKind::LeftChannels => {
                            self.ui_state.left_channels_height = (start_val + dy).clamp(90.0, 360.0);
                        }
                        SplitterKind::ForzaSplit => {
                            let avail = (self.logical_size.width - 68.0).max(600.0);
                            let signed_dx = if self.ui_state.forza_chat_mirrored { -dx } else { dx };
                            self.ui_state.forza_split_ratio =
                                (start_val + signed_dx / avail).clamp(0.45, 0.80);
                        }
                    }
                }
            }
            Message::EndSplitterDrag => {
                if self.dragging_splitter.is_some() {
                    self.dragging_splitter = None;
                    self.drag_origin = None;
                    self.ui_state.clamp_layout();
                    self.ui_state.save();
                }
            }
            Message::ToggleMenu(m) => {
                self.context_menu = None;
                self.menu_anchor = self.last_cursor;
                self.open_menu = if self.open_menu == Some(m) { None } else { Some(m) };
            }
            Message::CloseOverlays => {
                self.open_menu = None;
                self.context_menu = None;
                self.channel_manage_expanded = false;
                self.prompt_dialog = None;
                self.danger_dialog = None;
                self.lightbox = None;
                if self.composer_expanded && !self.ime_preedit_active {
                    self.composer_expanded = false;
                }
            }
            Message::SelectChannel(ch) => {
                self.open_menu = None;
                self.action_banner.clear();
                if ch != self.active_channel {
                    self.save_current_channel_scroll();
                    self.active_channel = ch;
                    self.editing_target = None;
                    self.reply_target = None;
                    self.context_menu = None;
                    self.unread_below = 0;
                    self.chat_needs_initial_scroll = true;
                    self.notifier.dismiss_channel(&self.active_channel);
                    self.refresh_now(false);
                }
            }
            Message::SidebarFilterChanged(s) => self.sidebar_filter = s,
            Message::OpenPrompt(kind) => {
                self.open_menu = None;
                self.context_menu = None;
                self.prompt_input = match &kind {
                    PromptKind::RenameChannel { current_name, .. } => current_name.clone(),
                    PromptKind::ForzaUdpPorts => self
                        .forza_udp_ports
                        .iter()
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                    PromptKind::ForzaCarName { .. } => self.forza.primary.car_name_str().to_string(),
                    PromptKind::ForzaDriverAlias { .. } => self.forza.primary.name_str().to_string(),
                    _ => String::new(),
                };
                if matches!(kind, PromptKind::ForzaSelectDrivers) {
                    self.forza_drivers = self.forza.active_drivers();
                }
                self.prompt_dialog = Some(kind);
            }
            Message::PromptInputChanged(v) => self.prompt_input = v,
            Message::PromptSubmit => {
                let Some(kind) = self.prompt_dialog.take() else {
                    return Task::none();
                };
                let raw = self.prompt_input.trim().to_string();
                self.prompt_input.clear();
                match kind {
                    PromptKind::CreateChannel => {
                        let id = raw
                            .trim_start_matches('#')
                            .to_ascii_lowercase()
                            .replace(' ', "-");
                        if !id.is_empty() {
                            self.save_current_channel_scroll();
                            self.active_channel = id.clone();
                            self.chat_needs_initial_scroll = true;
                            self.send_cmd(DaemonCmd::CreateChannel { channel_id: id });
                        }
                    }
                    PromptKind::RenameChannel { channel_id, .. } => {
                        let cleaned = raw.trim().trim_start_matches('#').trim().to_string();
                        if !cleaned.is_empty() {
                            self.send_cmd(DaemonCmd::RenameChannel {
                                channel_id,
                                name: cleaned,
                            });
                        }
                    }
                    PromptKind::JoinCluster => {
                        if !raw.is_empty() {
                            self.send_cmd(DaemonCmd::JoinCluster { invite: raw });
                        }
                    }
                    PromptKind::AddPeer => {
                        let parts: Vec<&str> = raw.split('|').map(str::trim).collect();
                        if !parts.is_empty()
                            && let Some(node_id) = decode_hex(parts[0])
                        {
                            let display_name = parts
                                .get(1)
                                .copied()
                                .filter(|x| !x.is_empty())
                                .unwrap_or("Peer")
                                .to_string();
                            let endpoints: Vec<String> = parts
                                .get(2)
                                .map(|ep| {
                                    ep.split(',')
                                        .map(str::trim)
                                        .filter(|x| !x.is_empty())
                                        .map(str::to_string)
                                        .collect()
                                })
                                .unwrap_or_default();
                            self.send_cmd(DaemonCmd::AddPeer {
                                node_id,
                                display_name,
                                endpoints,
                            });
                        } else {
                            self.action_banner = self.strings().add_peer_hint.to_string();
                        }
                    }
                    PromptKind::UpdateEndpoints => {
                        let endpoints: Vec<String> = raw
                            .split([',', ';', '\n'])
                            .map(str::trim)
                            .filter(|x| !x.is_empty())
                            .map(str::to_string)
                            .collect();
                        self.send_cmd(DaemonCmd::UpdateLocalEndpoints { endpoints });
                    }
                    PromptKind::ForzaCarName { car_ordinal } => {
                        if !raw.is_empty() {
                            self.send_cmd(DaemonCmd::ForzaAction {
                                action: "set_car_name".into(),
                                demo_hz: self.forza.demo_hz,
                                game_profile: self.forza.game_profile.clone(),
                                use_imperial: None,
                                recording: None,
                                auto_reset: None,
                                channel_id: self.active_channel.clone(),
                                primary_driver_id: String::new(),
                                secondary_driver_id: String::new(),
                                car_ordinal,
                                custom_name: raw,
                                udp_ports: Vec::new(),
                            });
                        }
                    }
                    PromptKind::ForzaDriverAlias { driver_id } => {
                        if !raw.is_empty() {
                            self.send_cmd(DaemonCmd::ForzaAction {
                                action: "set_driver_alias".into(),
                                demo_hz: self.forza.demo_hz,
                                game_profile: self.forza.game_profile.clone(),
                                use_imperial: None,
                                recording: None,
                                auto_reset: None,
                                channel_id: self.active_channel.clone(),
                                primary_driver_id: driver_id,
                                secondary_driver_id: String::new(),
                                car_ordinal: 0,
                                custom_name: raw,
                                udp_ports: Vec::new(),
                            });
                        }
                    }
                    PromptKind::ForzaUdpPorts => {
                        let ports: Vec<u32> = raw
                            .split([',', ' ', ';'])
                            .filter_map(|p| p.trim().parse::<u32>().ok())
                            .filter(|&p| (1..=65535).contains(&p))
                            .collect();
                        if !ports.is_empty() {
                            self.send_cmd(DaemonCmd::ForzaAction {
                                action: "set_udp_ports".into(),
                                demo_hz: self.forza.demo_hz,
                                game_profile: self.forza.game_profile.clone(),
                                use_imperial: None,
                                recording: None,
                                auto_reset: None,
                                channel_id: self.active_channel.clone(),
                                primary_driver_id: String::new(),
                                secondary_driver_id: String::new(),
                                car_ordinal: 0,
                                custom_name: String::new(),
                                udp_ports: ports,
                            });
                        }
                    }
                    PromptKind::ForzaSelectDrivers
                    | PromptKind::ForzaHudOptions
                    | PromptKind::AdapterOverride { .. } => {}
                }
            }
            Message::RequestDanger(action) => {
                self.open_menu = None;
                self.context_menu = None;
                self.channel_manage_expanded = false;
                if matches!(action, DangerAction::DeleteChannel { .. }) {
                    self.delete_channel_merge_checked = true;
                }
                self.danger_dialog = Some(action);
            }
            Message::ToggleDeleteMerge(v) => self.delete_channel_merge_checked = v,
            Message::ToggleChannelManageSubmenu => {
                self.channel_manage_expanded = !self.channel_manage_expanded;
            }
            Message::LoadOlderForChannel(ch_id) => {
                self.context_menu = None;
                self.channel_manage_expanded = false;
                if ch_id != self.active_channel {
                    self.save_current_channel_scroll();
                    self.active_channel = ch_id;
                    self.chat_needs_initial_scroll = true;
                    self.refresh_now(false);
                } else if !self.loading_older
                    && let Some(oldest) = self.messages.first()
                {
                    self.loading_older = true;
                    self.send_cmd(DaemonCmd::LoadOlderMessages {
                        channel_id: self.active_channel.clone(),
                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                        before_hlc_logical: oldest.hlc_logical,
                        before_event_id: oldest.event_id.clone(),
                    });
                }
            }
            Message::RefreshChannel(ch_id) => {
                self.context_menu = None;
                self.channel_manage_expanded = false;
                if ch_id != self.active_channel {
                    self.save_current_channel_scroll();
                    self.active_channel = ch_id;
                    self.chat_needs_initial_scroll = true;
                }
                self.refresh_now(false);
            }
            Message::CancelDanger => self.danger_dialog = None,
            Message::ConfirmDanger {
                move_messages_to_general,
            } => {
                let Some(act) = self.danger_dialog.take() else {
                    return Task::none();
                };
                match act {
                    DangerAction::DeleteChannel { channel_id, .. } => {
                        if channel_id != "general" {
                            if self.active_channel == channel_id {
                                self.save_current_channel_scroll();
                                self.active_channel = "general".into();
                                self.editing_target = None;
                                self.reply_target = None;
                                self.chat_needs_initial_scroll = true;
                            }
                            self.send_cmd(DaemonCmd::DeleteChannel {
                                channel_id,
                                move_messages_to_general,
                            });
                        }
                    }
                    DangerAction::DeleteMessage { event_id } => {
                        self.send_cmd(DaemonCmd::DeleteMessage { event_id });
                    }
                    DangerAction::DeleteFile { file_id, .. } => {
                        self.send_cmd(DaemonCmd::DeleteFile { file_id });
                    }
                    DangerAction::RemovePeer { node_id, .. } => {
                        self.send_cmd(DaemonCmd::RemovePeer { node_id });
                    }
                    DangerAction::InitCluster => {
                        self.send_cmd(DaemonCmd::InitCluster);
                    }
                    DangerAction::ResetForza => {
                        self.send_forza_simple("reset_stats", self.forza.demo_hz);
                    }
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
                            text_editor::Edit::Paste(_) | text_editor::Edit::Enter
                        )
                    );
                    (Some(self.composer_content.text()), is_d, force)
                } else {
                    (None, false, false)
                };
                if let text_editor::Action::Edit(text_editor::Edit::Paste(ref clip)) = action {
                    let paths = extract_file_paths_from_text(clip);
                    if !paths.is_empty() {
                        self.add_pending_attachments(paths);
                        return Task::none();
                    }
                }
                self.composer_content.perform(action);
                if let Some(prev) = prev_text
                    && prev != self.composer_content.text()
                {
                    self.record_composer_undo(prev, is_del, force_boundary);
                }
            }
            Message::ComposerUndo => {
                self.context_menu = None;
                if let Some(prev) = self.composer_undo_stack.pop() {
                    let cur = self.composer_content.text();
                    self.composer_redo_stack.push(cur);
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
                    self.composer_undo_stack.push(cur);
                    self.composer_content = text_editor::Content::with_text(&next);
                    self.composer_content
                        .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                    self.composer_last_edit_at = None;
                }
            }
            Message::ToggleComposerExpand => {
                self.composer_expanded = !self.composer_expanded;
            }
            Message::CollapseComposerExpand => {
                if !self.ime_preedit_active {
                    self.composer_expanded = false;
                }
            }
            Message::SubmitChat => {
                if self.ime_preedit_active {
                    return Task::none();
                }
                let raw = self.composer_content.text();
                let trimmed = raw.trim().to_string();
                let atts = std::mem::take(&mut self.pending_attachments);
                self.pending_thumb_handles.clear();
                if trimmed.is_empty() && atts.is_empty() {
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
                        local_attachment_paths: atts,
                    });
                }
                self.composer_content = text_editor::Content::new();
                self.composer_expanded = false;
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
            Message::CancelReply => self.reply_target = None,
            Message::PickImage => {
                self.context_menu = None;
                return Task::perform(tokio::task::spawn_blocking(pick_any_files), |res| {
                    Message::FilesPicked(res.unwrap_or_default())
                });
            }
            Message::FilesPicked(paths) => {
                self.add_pending_attachments(paths);
            }
            Message::RemovePendingAttachment(idx) => {
                if idx < self.pending_attachments.len() {
                    let removed = self.pending_attachments.remove(idx);
                    self.pending_thumb_handles.remove(&removed);
                }
            }
            Message::ClearPendingAttachments => {
                self.pending_attachments.clear();
                self.pending_thumb_handles.clear();
            }
            Message::OpenLightbox { items, index } => {
                if !items.is_empty() {
                    self.open_menu = None;
                    self.context_menu = None;
                    self.lightbox = Some(LightboxState {
                        index: index.min(items.len() - 1),
                        items,
                    });
                }
            }
            Message::LightboxNav(delta) => {
                if let Some(lb) = &mut self.lightbox
                    && !lb.items.is_empty()
                {
                    let len = lb.items.len() as isize;
                    let next = (lb.index as isize + delta as isize).rem_euclid(len) as usize;
                    lb.index = next;
                }
            }
            Message::LightboxClose => self.lightbox = None,
            Message::LightboxSaveOriginal(src, name) => {
                return Task::perform(
                    tokio::task::spawn_blocking(move || save_file_as_native(&src, &name)),
                    |res| Message::LightboxSaved(res.ok().flatten()),
                );
            }
            Message::LightboxSaved(dest_opt) => {
                if let Some(dest) = dest_opt {
                    self.action_banner =
                        format!("{} {}", self.strings().lightbox_saved_prefix, dest);
                }
            }
            Message::OpenImage(path) => open_file_native(&path),
            Message::PickAnyFile => {
                self.context_menu = None;
                return Task::perform(tokio::task::spawn_blocking(pick_any_file), |res| {
                    Message::AnyFilePicked(res.ok().flatten())
                });
            }
            Message::AnyFilePicked(path_opt) => {
                if let Some(p) = path_opt
                    && !p.trim().is_empty()
                {
                    self.upload_path_input = p;
                }
            }
            Message::LoadOlderMessages => {
                if !self.loading_older
                    && let Some(oldest) = self.messages.first()
                {
                    self.loading_older = true;
                    self.send_cmd(DaemonCmd::LoadOlderMessages {
                        channel_id: self.active_channel.clone(),
                        before_hlc_physical_ms: oldest.hlc_physical_ms,
                        before_hlc_logical: oldest.hlc_logical,
                        before_event_id: oldest.event_id.clone(),
                    });
                }
            }
            Message::DisplayNameInputChanged(s) => self.display_name_input = s,
            Message::SaveDisplayName => {
                let name = self.display_name_input.trim().to_string();
                if !name.is_empty() {
                    self.send_cmd(DaemonCmd::SetDisplayName { display_name: name });
                }
            }
            Message::PickAvatarImage => {
                return Task::perform(
                    tokio::task::spawn_blocking(pick_image_file),
                    |res| Message::AvatarImagePicked(res.ok().flatten()),
                );
            }
            Message::AvatarImagePicked(Some(path)) => {
                if !path.is_empty() {
                    self.send_cmd(DaemonCmd::SetAvatar {
                        local_image_path: path,
                    });
                }
            }
            Message::AvatarImagePicked(None) => {}
            Message::ResetAvatar => {
                self.send_cmd(DaemonCmd::SetAvatar {
                    local_image_path: String::new(),
                });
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
                let rel_y = vp.relative_offset().y.clamp(0.0, 1.0);
                let max_y = (vp.content_bounds().height - vp_h).max(0.0);
                let abs_y = vp.absolute_offset().y;
                let fits = max_y <= 2.0;
                let is_at_bottom = fits || (max_y - abs_y) <= 24.0;
                if let Some(until) = self.programmatic_bottom_until {
                    if Instant::now() < until {
                        self.chat_at_bottom = true;
                        self.chat_scroll_fraction = 1.0;
                        self.unread_below = 0;
                        self.sticky_date_label.clear();
                        if is_at_bottom {
                            self.programmatic_bottom_until = None;
                            return Task::none();
                        }
                        return operation::snap_to_end(self.chat_scroll_id.clone());
                    } else {
                        self.programmatic_bottom_until = None;
                    }
                }
                if self.suppress_next_chat_scroll_reset {
                    self.suppress_next_chat_scroll_reset = false;
                    let expected = if self.chat_at_bottom {
                        1.0
                    } else {
                        self.chat_scroll_fraction
                    };
                    if !fits && (rel_y - expected).abs() > 0.04 {
                        return self.restore_live_chat_scroll_task();
                    }
                }
                if vp_changed && self.chat_at_bottom {
                    self.chat_scroll_fraction = 1.0;
                    self.unread_below = 0;
                    self.sticky_date_label.clear();
                    return operation::snap_to_end(self.chat_scroll_id.clone());
                }
                self.chat_scroll_fraction = if fits { 1.0 } else { rel_y };
                let was_at_bottom = self.chat_at_bottom;
                self.chat_at_bottom = is_at_bottom;
                if self.chat_at_bottom {
                    self.unread_below = 0;
                    self.sticky_date_label.clear();
                    if !was_at_bottom && self.window_focused && self.is_chat_visible() {
                        self.notifier.dismiss_channel(&self.active_channel);
                    }
                } else {
                    self.recompute_sticky_date();
                    if !fits
                        && rel_y <= 0.04
                        && self.has_older_messages
                        && !self.loading_older
                        && let Some(oldest) = self.messages.first()
                    {
                        self.loading_older = true;
                        self.send_cmd(DaemonCmd::LoadOlderMessages {
                            channel_id: self.active_channel.clone(),
                            before_hlc_physical_ms: oldest.hlc_physical_ms,
                            before_hlc_logical: oldest.hlc_logical,
                            before_event_id: oldest.event_id.clone(),
                        });
                    }
                }
            }
            Message::JumpToBottom => {
                self.chat_at_bottom = true;
                self.chat_scroll_fraction = 1.0;
                self.unread_below = 0;
                self.sticky_date_label.clear();
                self.programmatic_bottom_until =
                    Some(Instant::now() + Duration::from_millis(280));
                if self.window_focused && self.is_chat_visible() {
                    self.notifier.dismiss_channel(&self.active_channel);
                }
                return operation::snap_to_end(self.chat_scroll_id.clone());
            }
            Message::JumpToMessage(target_eid) => return self.jump_to_message_task(&target_eid),
            Message::OpenContextMenu(target) => {
                self.open_menu = None;
                self.menu_anchor = self.last_cursor;
                self.context_menu = Some(target);
            }
            Message::CopyText(text_val, is_code) => {
                self.context_menu = None;
                self.open_menu = None;
                let s = self.strings();
                self.action_banner = if is_code {
                    s.code_copied.to_string()
                } else {
                    s.text_copied.to_string()
                };
                return iced::clipboard::write(text_val);
            }
            Message::CopyVersionInfo => {
                self.open_menu = None;
                let core_ver = self.connected_version.as_deref().unwrap_or("offline");
                let info = format!(
                    "WireLoom Iced GUI v{UI_BUILD_VERSION} ({UI_GIT_SHA}) | Core v{core_ver}"
                );
                self.action_banner = self.strings().version_copied.to_string();
                return iced::clipboard::write(info);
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
                self.add_pending_attachments(vec![path]);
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
                return iced::clipboard::read().map(move |text| Message::ClipboardPasted {
                    target: target.clone(),
                    text,
                });
            }
            Message::ClipboardPasted { target, text } => {
                if let Some(clip) = text
                    && !clip.is_empty()
                {
                    match target {
                        ContextMenuTarget::Composer => {
                            let paths = extract_file_paths_from_text(&clip);
                            if !paths.is_empty() {
                                self.add_pending_attachments(paths);
                            } else {
                                let prev = self.composer_content.text();
                                self.composer_content.perform(text_editor::Action::Edit(
                                    text_editor::Edit::Paste(Arc::new(clip)),
                                ));
                                self.record_composer_undo(prev, false, true);
                            }
                        }
                        ContextMenuTarget::Search => self.search_query.push_str(clip.trim()),
                        ContextMenuTarget::Upload => self.upload_path_input.push_str(clip.trim()),
                        ContextMenuTarget::SidebarFilter => {
                            self.sidebar_filter.push_str(clip.trim());
                        }
                        ContextMenuTarget::DisplayName => {
                            self.display_name_input.push_str(clip.trim());
                        }
                        _ => {}
                    }
                }
            }
            Message::OpenUrl(url) => open_url_native(&url),
            Message::ContextInputClear(target) => {
                self.context_menu = None;
                match target {
                    ContextMenuTarget::Search => self.search_query.clear(),
                    ContextMenuTarget::Upload => self.upload_path_input.clear(),
                    ContextMenuTarget::SidebarFilter => self.sidebar_filter.clear(),
                    ContextMenuTarget::DisplayName => self.display_name_input.clear(),
                    _ => {}
                }
            }
            Message::CreateInvite => {
                self.open_menu = None;
                self.send_cmd(DaemonCmd::CreateInvite);
            }
            Message::ReconnectPeers => {
                self.open_menu = None;
                self.send_cmd(DaemonCmd::ReconnectPeers);
            }
            Message::SetLanguage(pref) => {
                self.ui_state.language = pref;
                self.ui_state.save();
                self.recompute_sticky_date();
                self.action_banner = self.strings().settings_saved.to_string();
            }
            Message::SetAccentColor(hex) => {
                let norm = normalize_accent_hex(&hex);
                self.ui_state.accent_color = norm.clone();
                self.accent_input = norm;
                self.ui_state.save();
            }
            Message::AccentInputChanged(v) => self.accent_input = v,
            Message::ApplyAccentInput => {
                let norm = normalize_accent_hex(&self.accent_input);
                self.ui_state.accent_color = norm.clone();
                self.accent_input = norm;
                self.ui_state.save();
            }
            Message::WindowDrag => {
                let now = Instant::now();
                let is_dbl = self
                    .last_titlebar_click
                    .map(|t| now.duration_since(t).as_millis() < 350)
                    .unwrap_or(false);
                self.last_titlebar_click = Some(now);
                if is_dbl {
                    return window::latest().and_then(window::toggle_maximize);
                }
                return window::latest().and_then(window::drag);
            }
            Message::WindowShowSystemMenu => {
                #[cfg(not(target_os = "macos"))]
                {
                    return window::latest().and_then(window::show_system_menu);
                }
            }
            Message::WindowMinimize => {
                return window::latest().and_then(|id| window::minimize(id, true));
            }
            Message::WindowToggleMaximize => {
                return window::latest().and_then(window::toggle_maximize);
            }
            Message::WindowClose => {
                self.save_current_channel_scroll();
                self.flush_window_state_to_ui_state();
                self.ui_state.save();
                return window::latest().and_then(window::close);
            }
            Message::WindowResize(dir) => {
                return window::latest().and_then(move |id| window::drag_resize(id, dir));
            }
            Message::WindowMaximizedQueried(is_max) => {
                self.window_maximized = is_max;
                if !is_max && self.logical_size.width >= 640.0 && self.logical_size.height >= 480.0
                {
                    self.normal_window_state.width = self.logical_size.width;
                    self.normal_window_state.height = self.logical_size.height;
                }
                return self.schedule_window_state_save();
            }
            Message::WindowStateSaveDebounced(seq) => {
                if seq == self.win_save_seq {
                    self.ui_state.save();
                }
            }
            Message::CursorTracked(pos) => {
                self.last_cursor = pos;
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
                self.context_menu = None;
                self.send_cmd(DaemonCmd::FetchFile { file_id, filename });
            }
            Message::InspectFileStatus { file_id, filename } => {
                self.context_menu = None;
                self.send_cmd(DaemonCmd::GetFileStatus { file_id, filename });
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
            Message::WatchPeerScreen(node_id, label) => {
                self.context_menu = None;
                self.media_target_node_id = node_id.clone();
                self.media_target_label = Some(label);
                self.send_cmd(DaemonCmd::ScreenShareAction {
                    action: "watch".into(),
                    target_node_id: node_id,
                    bitrate_mbps: self.share_bitrate_mbps,
                    fps: self.share_fps,
                });
            }
            Message::OpenPeerVoiceMix(_node_id) => {
                self.context_menu = None;
                if self.ui_state.right_pane_collapsed {
                    self.ui_state.right_pane_collapsed = false;
                    self.ui_state.save();
                }
                if self.workspace == ActiveWorkspace::Forza {
                    self.workspace = ActiveWorkspace::Chat;
                }
            }
            Message::VoiceAction(action) => {
                self.open_menu = None;
                self.send_cmd(DaemonCmd::VoiceAction {
                    action,
                    room_id: self.active_channel.clone(),
                    flag: self.voice_ptt_mode,
                    volume: self.voice_master_vol,
                    vad_threshold_db: self.voice_vad_db,
                    quality_preset: self.voice_quality.clone(),
                    target_node_id: Vec::new(),
                });
            }
            Message::SetVoiceQuality(preset) => {
                self.voice_quality = preset.clone();
                self.ui_state.voice_quality_preset = preset.clone();
                self.ui_state.save();
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_quality".into(),
                    room_id: self.active_channel.clone(),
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
                    room_id: self.active_channel.clone(),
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
                self.ui_state.voice_vad_threshold_db = next;
                self.ui_state.save();
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_vad_threshold".into(),
                    room_id: self.active_channel.clone(),
                    flag: false,
                    volume: self.voice_master_vol,
                    vad_threshold_db: next,
                    quality_preset: self.voice_quality.clone(),
                    target_node_id: Vec::new(),
                });
            }
            Message::SetVoicePttPressed(pressed) => {
                if self.voice_ptt_pressed != pressed {
                    self.voice_ptt_pressed = pressed;
                    self.send_cmd(DaemonCmd::VoiceAction {
                        action: "set_ptt_pressed".into(),
                        room_id: self.active_channel.clone(),
                        flag: pressed,
                        volume: self.voice_master_vol,
                        vad_threshold_db: self.voice_vad_db,
                        quality_preset: self.voice_quality.clone(),
                        target_node_id: Vec::new(),
                    });
                }
            }
            Message::SetPeerMix {
                node_id,
                volume,
                muted,
            } => {
                let v = (volume.clamp(0.0, 2.0) * 20.0).round() / 20.0;
                self.peer_mix.insert(node_id.clone(), (v, muted));
                self.send_cmd(DaemonCmd::VoiceAction {
                    action: "set_peer_mix".into(),
                    room_id: self.active_channel.clone(),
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
                    auto_reset: None,
                    channel_id: self.active_channel.clone(),
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    udp_ports: Vec::new(),
                });
            }
            Message::ForzaSetPanelMode(mode) => {
                self.forza.panel_mode = mode;
                self.forza.cache.clear();
            }
            Message::ForzaToggleAutoFollow => {
                self.forza.auto_follow = !self.forza.auto_follow;
            }
            Message::ForzaSwapDrivers => {
                let a = self.forza.primary_driver_id();
                let b = self.forza.secondary_driver_id();
                if !a.is_empty() && !b.is_empty() {
                    self.send_cmd(DaemonCmd::ForzaAction {
                        action: "select_drivers".into(),
                        demo_hz: self.forza.demo_hz,
                        game_profile: self.forza.game_profile.clone(),
                        use_imperial: None,
                        recording: None,
                        auto_reset: None,
                        channel_id: self.active_channel.clone(),
                        primary_driver_id: b,
                        secondary_driver_id: a,
                        car_ordinal: 0,
                        custom_name: String::new(),
                        udp_ports: Vec::new(),
                    });
                }
            }
            Message::ForzaSetDemoHz(hz) => {
                let action = if self.forza.demo_dual {
                    "start_demo_dual"
                } else {
                    "start_demo"
                };
                self.send_forza_simple(action, hz);
            }
            Message::ForzaSelectDriverPair(a, b) => {
                self.prompt_dialog = None;
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "select_drivers".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: self.forza.game_profile.clone(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: None,
                    channel_id: self.active_channel.clone(),
                    primary_driver_id: a,
                    secondary_driver_id: b,
                    car_ordinal: 0,
                    custom_name: String::new(),
                    udp_ports: Vec::new(),
                });
            }
            Message::ToggleForzaMirror => {
                self.open_menu = None;
                self.ui_state.forza_chat_mirrored = !self.ui_state.forza_chat_mirrored;
                self.ui_state.save();
            }
            Message::ToggleForzaDualPk => {
                self.forza.dual_pk_mode = !self.forza.dual_pk_mode;
                self.forza.cache.clear();
            }
            Message::ForzaVsync => {
                let _ = self.forza.on_vsync_frame();
            }
            Message::ForzaCmd(action, hz) => {
                self.open_menu = None;
                self.send_forza_simple(&action, hz);
            }
            Message::ForzaToggleUnit => {
                let next = !self.forza.use_imperial;
                self.forza.use_imperial = next;
                self.forza.redecimate_trace();
                self.forza.cache.clear();
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: self.forza.game_profile.clone(),
                    use_imperial: Some(next),
                    recording: None,
                    auto_reset: None,
                    channel_id: self.active_channel.clone(),
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    udp_ports: Vec::new(),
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
                    auto_reset: None,
                    channel_id: self.active_channel.clone(),
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    udp_ports: Vec::new(),
                });
            }
            Message::ForzaToggleAutoReset => {
                let next = !self.forza.auto_reset_enabled;
                self.forza.auto_reset_enabled = next;
                self.ui_state.forza_auto_reset = next;
                self.ui_state.save();
                self.send_cmd(DaemonCmd::ForzaAction {
                    action: "set_options".into(),
                    demo_hz: self.forza.demo_hz,
                    game_profile: String::new(),
                    use_imperial: None,
                    recording: None,
                    auto_reset: Some(next),
                    channel_id: self.active_channel.clone(),
                    primary_driver_id: String::new(),
                    secondary_driver_id: String::new(),
                    car_ordinal: 0,
                    custom_name: String::new(),
                    udp_ports: Vec::new(),
                });
            }
            Message::ForzaSendReport => {
                self.open_menu = None;
                self.send_forza_simple("send_report", self.forza.demo_hz);
                self.action_banner = self.strings().forza_send_report.to_string();
            }
            Message::ForzaLaunchHud => {
                self.open_menu = None;
                let opts = ForzaHudLaunchOptions {
                    shm_path: self.forza.shm_path.as_deref(),
                    layout: &self.ui_state.forza_hud_layout,
                    opacity: self.ui_state.forza_hud_opacity,
                    locked: self.ui_state.forza_hud_locked,
                    show_minimap: self.ui_state.forza_hud_show_minimap,
                    reset_position: false,
                };
                spawn_forza_hud_process_with_options(&opts);
            }
            Message::ForzaSetHudLayout(layout) => {
                self.ui_state.forza_hud_layout = layout;
                self.ui_state.save();
            }
            Message::ForzaSetHudOpacity(op) => {
                self.ui_state.forza_hud_opacity = op.clamp(0.25, 1.0);
                self.ui_state.save();
            }
            Message::ForzaToggleHudLocked => {
                self.ui_state.forza_hud_locked = !self.ui_state.forza_hud_locked;
                self.ui_state.save();
            }
            Message::ForzaToggleHudMinimap => {
                self.ui_state.forza_hud_show_minimap = !self.ui_state.forza_hud_show_minimap;
                self.ui_state.save();
            }
            Message::ForzaResetHudPos => {
                self.open_menu = None;
                self.prompt_dialog = None;
                let opts = ForzaHudLaunchOptions {
                    shm_path: self.forza.shm_path.as_deref(),
                    layout: &self.ui_state.forza_hud_layout,
                    opacity: self.ui_state.forza_hud_opacity,
                    locked: self.ui_state.forza_hud_locked,
                    show_minimap: self.ui_state.forza_hud_show_minimap,
                    reset_position: true,
                };
                spawn_forza_hud_process_with_options(&opts);
            }
            Message::DiagnoseRoutes => {
                self.open_menu = None;
                self.send_cmd(DaemonCmd::DiagnoseRoutes);
            }
            Message::ScreenShareAction(action) => {
                self.open_menu = None;
                self.send_cmd(DaemonCmd::ScreenShareAction {
                    action,
                    target_node_id: self.media_target_node_id.clone(),
                    bitrate_mbps: self.share_bitrate_mbps,
                    fps: self.share_fps,
                });
            }
            Message::SelectBindAdapter(target) => {
                self.context_menu = None;
                self.send_cmd(DaemonCmd::SelectBindAdapter(target));
            }
            Message::SetAdapterOverride {
                target,
                kind,
                clear,
            } => {
                self.prompt_dialog = None;
                self.context_menu = None;
                self.send_cmd(DaemonCmd::SetAdapterOverride {
                    adapter_name_or_ip: target,
                    forced_kind: kind,
                    clear_override: clear,
                });
            }
            Message::RuntimeEvent(ev) => match ev {
                IcedEvent::Window(window::Event::Resized(sz)) => {
                    self.logical_size = sz;
                    let query_max = window::latest()
                        .and_then(window::is_maximized)
                        .map(Message::WindowMaximizedQueried);
                    if self.chat_at_bottom {
                        return Task::batch([
                            operation::snap_to_end(self.chat_scroll_id.clone()),
                            query_max,
                        ]);
                    }
                    return query_max;
                }
                IcedEvent::Window(window::Event::Moved(pt)) => {
                    #[cfg(any(target_os = "windows", target_os = "macos"))]
                    {
                        if !self.window_maximized {
                            self.normal_window_state.x = Some(pt.x);
                            self.normal_window_state.y = Some(pt.y);
                        }
                        return window::latest()
                            .and_then(window::is_maximized)
                            .map(Message::WindowMaximizedQueried);
                    }
                    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
                    {
                        let _ = pt;
                    }
                }
                IcedEvent::Window(window::Event::Rescaled(scale)) => self.scale_factor = scale,
                IcedEvent::Window(window::Event::Focused) => {
                    self.window_focused = true;
                    if self.chat_at_bottom && self.is_chat_visible() {
                        self.notifier.dismiss_channel(&self.active_channel);
                    }
                }
                IcedEvent::Window(window::Event::Unfocused) => {
                    self.window_focused = false;
                }
                IcedEvent::Window(window::Event::FileDropped(path)) => {
                    if path.is_file() {
                        self.add_pending_attachments(vec![path.to_string_lossy().into_owned()]);
                    }
                }
                IcedEvent::Window(window::Event::CloseRequested) => {
                    self.save_current_channel_scroll();
                    self.flush_window_state_to_ui_state();
                    self.ui_state.save();
                }
                IcedEvent::InputMethod(ime) => {
                    let dbg = format!("{ime:?}");
                    if dbg.starts_with("Preedit(") {
                        self.ime_preedit_active = !dbg.contains("Preedit(\"\"");
                    } else if dbg.starts_with("Commit(") {
                        self.ime_preedit_active = false;
                    }
                }
                IcedEvent::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                    if key == Key::Named(Named::Escape) {
                        if self.lightbox.is_some() {
                            self.lightbox = None;
                        } else {
                            self.open_menu = None;
                            self.context_menu = None;
                            self.channel_manage_expanded = false;
                            self.prompt_dialog = None;
                            self.danger_dialog = None;
                        }
                    } else if self.lightbox.is_some() && key == Key::Named(Named::ArrowLeft) {
                        if let Some(lb) = &mut self.lightbox
                            && !lb.items.is_empty()
                        {
                            lb.index = (lb.index + lb.items.len() - 1) % lb.items.len();
                        }
                    } else if self.lightbox.is_some() && key == Key::Named(Named::ArrowRight) {
                        if let Some(lb) = &mut self.lightbox
                            && !lb.items.is_empty()
                        {
                            lb.index = (lb.index + 1) % lb.items.len();
                        }
                    } else if key == Key::Named(Named::F5) {
                        self.refresh_now(false);
                    } else if modifiers.command() {
                        match key.as_ref() {
                            Key::Character("1") => return self.switch_workspace(ActiveWorkspace::Chat),
                            Key::Character("2") => return self.switch_workspace(ActiveWorkspace::Forza),
                            Key::Character("3") => return self.switch_workspace(ActiveWorkspace::Games),
                            Key::Character("4") => return self.switch_workspace(ActiveWorkspace::Files),
                            Key::Character(",") => return self.switch_workspace(ActiveWorkspace::Settings),
                            Key::Character("b") | Key::Character("B") => {
                                if modifiers.shift() {
                                    self.ui_state.right_pane_collapsed =
                                        !self.ui_state.right_pane_collapsed;
                                } else {
                                    self.ui_state.left_pane_collapsed =
                                        !self.ui_state.left_pane_collapsed;
                                }
                                self.ui_state.save();
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = Vec::with_capacity(4);
        subs.push(
            Subscription::run_with(
                (self.socket_path.clone(), self.conn_epoch),
                daemon_worker_stream,
            )
            .map(Message::Daemon),
        );
        // Zero-idle: only listen for window lifecycle, IME, and global shortcut key-presses.
        // Mouse moves are NEVER subscribed while idle!
        subs.push(iced::event::listen_with(|ev, _status, _id| match ev {
            IcedEvent::Mouse(mouse::Event::CursorMoved { position }) => {
                Some(Message::CursorTracked(position))
            }
            IcedEvent::Window(
                window::Event::Resized(_)
                | window::Event::Moved(_)
                | window::Event::Rescaled(_)
                | window::Event::Focused
                | window::Event::Unfocused
                | window::Event::FileDropped(_)
                | window::Event::CloseRequested,
            )
            | IcedEvent::InputMethod(_) => Some(Message::RuntimeEvent(ev)),
            IcedEvent::Keyboard(keyboard::Event::KeyPressed {
                ref key,
                modifiers,
                ..
            }) if *key == Key::Named(Named::Escape)
                || *key == Key::Named(Named::ArrowLeft)
                || *key == Key::Named(Named::ArrowRight)
                || *key == Key::Named(Named::F5)
                || modifiers.command() =>
            {
                Some(Message::RuntimeEvent(ev))
            }
            _ => None,
        }));
        // Conditional drag subscription: mounted ONLY while actively dragging a splitter.
        if self.dragging_splitter.is_some() {
            subs.push(iced::event::listen_with(|ev, _status, _id| match ev {
                IcedEvent::Mouse(mouse::Event::CursorMoved { position }) => {
                    Some(Message::DragMoved(position))
                }
                IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::EndSplitterDrag)
                }
                _ => None,
            }));
        }
        // Native VSync ONLY while in Forza workspace and actively streaming.
        if self.workspace == ActiveWorkspace::Forza && self.forza.streaming {
            subs.push(window::frames().map(|_| Message::ForzaVsync));
        }
        Subscription::batch(subs)
    }

    fn theme_tokens(&self) -> ThemeTokens {
        ThemeTokens::from_hex(&self.ui_state.accent_color)
    }

    fn accent_color(&self) -> Color {
        let tok = self.theme_tokens();
        Color::from_rgb8(tok.r, tok.g, tok.b)
    }

    fn active_channel_display_name(&self) -> &str {
        self.channels
            .iter()
            .find(|c| c.id == self.active_channel)
            .map(|c| c.name.as_str())
            .unwrap_or(self.active_channel.as_str())
    }

    fn default_channel_display_name(&self) -> &str {
        self.channels
            .iter()
            .find(|c| c.id == "general")
            .map(|c| c.name.as_str())
            .unwrap_or("general")
    }

    fn add_pending_attachments(&mut self, paths: Vec<String>) {
        let s = self.strings();
        for raw in paths {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() || !Path::new(&trimmed).is_file() {
                continue;
            }
            if self.pending_attachments.len() >= MAX_PENDING_ATTACHMENTS {
                self.action_banner = s.max_attachments_reached.to_string();
                break;
            }
            if !self.pending_attachments.contains(&trimmed) {
                if is_likely_image_path(&trimmed) {
                    let ext = Path::new(&trimmed)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .unwrap_or_default();
                    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp") {
                        self.pending_thumb_handles
                            .entry(trimmed.clone())
                            .or_insert_with(|| iced_image::Handle::from_path(&trimmed));
                    }
                }
                self.pending_attachments.push(trimmed);
            }
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let s = self.strings();

        // GPUI-aligned 5-zone layout skeleton:
        // [Full-width Custom CSD Top Bar]
        // [52px Nav Rail | Workspace Body]
        // [Full-width Bottom Status & Media Bar]
        let top_bar = self.view_top_bar(s);
        let nav_rail = self.view_nav_rail(s);
        let main_area: Element<'_, Message> = match self.workspace {
            ActiveWorkspace::Forza => self.view_forza_workspace(s),
            ActiveWorkspace::Games => self.view_games_workspace(s),
            _ => self.view_daily_workspace(s),
        };
        let bottom_bar = self.view_bottom_bar(s);

        let middle = row![nav_rail, main_area]
            .spacing(0)
            .width(Fill)
            .height(Fill);

        let base: Element<'_, Message> = column![
            top_bar,
            middle,
            bottom_bar,
        ]
        .spacing(0)
        .width(Fill)
        .height(Fill)
        .into();

        // Subtle outer edge resize handles for frameless CSD window (3px top edge leaves 37px full-bar drag zone)
        let resize_overlay = column![
            row![
                mouse_area(container(iced::widget::space::horizontal()).width(Length::Fixed(6.0)).height(Length::Fixed(3.0)))
                    .interaction(mouse::Interaction::ResizingDiagonallyDown)
                    .on_press(Message::WindowResize(window::Direction::NorthWest)),
                mouse_area(container(iced::widget::space::horizontal()).width(Fill).height(Length::Fixed(3.0)))
                    .interaction(mouse::Interaction::ResizingVertically)
                    .on_press(Message::WindowResize(window::Direction::North)),
                mouse_area(container(iced::widget::space::horizontal()).width(Length::Fixed(6.0)).height(Length::Fixed(3.0)))
                    .interaction(mouse::Interaction::ResizingDiagonallyUp)
                    .on_press(Message::WindowResize(window::Direction::NorthEast)),
            ],
            iced::widget::space::vertical(),
            row![
                mouse_area(container(iced::widget::space::horizontal()).width(Length::Fixed(6.0)).height(Length::Fixed(4.0)))
                    .interaction(mouse::Interaction::ResizingDiagonallyUp)
                    .on_press(Message::WindowResize(window::Direction::SouthWest)),
                mouse_area(container(iced::widget::space::horizontal()).width(Fill).height(Length::Fixed(4.0)))
                    .interaction(mouse::Interaction::ResizingVertically)
                    .on_press(Message::WindowResize(window::Direction::South)),
                mouse_area(container(iced::widget::space::horizontal()).width(Length::Fixed(6.0)).height(Length::Fixed(4.0)))
                    .interaction(mouse::Interaction::ResizingDiagonallyDown)
                    .on_press(Message::WindowResize(window::Direction::SouthEast)),
            ],
        ]
        .width(Fill)
        .height(Fill);

        // Top-level overlays (anchored menus, context menus, prompt modal, danger confirm modal)
        let mut layers: Vec<Element<'_, Message>> = vec![base, resize_overlay.into()];
        if let Some(menu) = self.open_menu {
            layers.push(self.view_menu_overlay(menu, s));
        }
        if let Some(ctx) = &self.context_menu {
            layers.push(self.view_context_menu_overlay(ctx, s));
        }
        if let Some(prompt) = &self.prompt_dialog {
            layers.push(self.view_prompt_overlay(prompt, s));
        }
        if let Some(danger) = &self.danger_dialog {
            layers.push(self.view_danger_overlay(danger, s));
        }
        if let Some(lb) = &self.lightbox {
            layers.push(self.view_lightbox_overlay(lb, s));
        }

        stack(layers).width(Fill).height(Fill).into()
    }

    fn view_nav_rail<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let nav_btn = |icon: &'static str, lbl: &'static str, ws: ActiveWorkspace| {
            let active = self.workspace == ws;
            button(
                container(
                    column![
                        text(icon)
                            .size(16)
                            .width(Fill)
                            .align_x(iced::alignment::Horizontal::Center),
                        text(truncate_chars(lbl, 5))
                            .size(9)
                            .width(Fill)
                            .align_x(iced::alignment::Horizontal::Center),
                    ]
                    .width(Fill)
                    .align_x(Alignment::Center)
                    .spacing(2),
                )
                .width(Fill)
                .height(Fill)
                .center_x(Fill)
                .center_y(Fill),
            )
            .width(Length::Fixed(44.0))
            .height(Length::Fixed(46.0))
            .padding([2, 2])
            .style(if active {
                Box::new(iced_primary_btn(tok)) as Box<dyn Fn(&Theme, button::Status) -> button::Style>
            } else {
                Box::new(iced_ghost_btn(false, tok))
            })
            .on_press(Message::SwitchWorkspace(ws))
        };

        let games_nav = if self.game_state.your_turn_alert {
            stack![
                nav_btn("♟", s.nav_games, ActiveWorkspace::Games),
                container(
                    container(iced::widget::space::horizontal())
                        .width(Length::Fixed(8.0))
                        .height(Length::Fixed(8.0))
                        .style(|_| container::Style {
                            background: Some(Background::Color(rgb_col(SEMANTIC_WARNING))),
                            border: Border {
                                radius: 4.0.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                )
                .width(Fill)
                .height(Fill)
                .align_x(iced::alignment::Horizontal::Right)
                .align_y(iced::alignment::Vertical::Top)
                .padding([3, 4]),
            ]
            .into()
        } else {
            Element::from(nav_btn("♟", s.nav_games, ActiveWorkspace::Games))
        };

        container(
            column![
                nav_btn("💬", s.nav_chat, ActiveWorkspace::Chat),
                nav_btn("🏎", s.nav_forza, ActiveWorkspace::Forza),
                games_nav,
                nav_btn("📁", s.nav_files, ActiveWorkspace::Files),
                iced::widget::space::vertical(),
                nav_btn("⚙", s.nav_settings, ActiveWorkspace::Settings),
            ]
            .spacing(8)
            .width(Fill)
            .align_x(Alignment::Center)
            .height(Fill),
        )
        .width(Length::Fixed(54.0))
        .height(Fill)
        .center_x(Length::Fixed(54.0))
        .padding([10, 5])
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l0_rgb))),
            ..Default::default()
        })
        .into()
    }

    fn view_top_bar<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        // Fixed 3-color semantic connection status (NEVER accent-colored):
        // Connected = #22C55E, Offline = #EF4444, Connecting/Warning = #F59E0B
        let (conn_col, conn_txt) = if let Some(ver) = &self.connected_version {
            (rgb_col(SEMANTIC_CONNECTED), format!("{} (v{ver})", s.connected))
        } else if self.offline_reason.is_some() {
            (rgb_col(SEMANTIC_DISCONNECTED), s.offline.to_string())
        } else {
            (rgb_col(SEMANTIC_WARNING), s.connecting_daemon.to_string())
        };
        let node_txt = if self.node_summary.is_empty() {
            s.not_connected.to_string()
        } else {
            truncate_chars(&self.node_summary, 62)
        };

        let left_toggle_active = !self.ui_state.left_pane_collapsed;
        let right_toggle_active = !self.ui_state.right_pane_collapsed;

        // Optically centered 7px status dot
        let status_dot = container(iced::widget::space::horizontal())
            .width(Length::Fixed(7.0))
            .height(Length::Fixed(7.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(conn_col)),
                border: Border {
                    radius: 3.5.into(),
                    ..Default::default()
                },
                ..Default::default()
            });

        // Full-height, full-width drag hotzone covering icon, title, status, node summary & empty space
        let drag_region = mouse_area(
            container(
                row![
                    iced_image(self.app_icon_handle.clone())
                        .width(Length::Fixed(18.0))
                        .height(Length::Fixed(18.0)),
                    text("WireLoom — iced 0.14")
                        .size(13)
                        .font(Font {
                            weight: font::Weight::Semibold,
                            ..Font::DEFAULT
                        })
                        .color(rgb_col(tok.text_primary_rgb)),
                    row![status_dot, text(conn_txt).size(12).color(conn_col)]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    text(node_txt)
                        .size(12)
                        .color(rgb_col(tok.text_secondary_rgb)),
                    iced::widget::space::horizontal(),
                ]
                .spacing(9)
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .width(Fill)
            .height(Fill)
            .padding(Padding {
                top: 0.0,
                right: 8.0,
                bottom: 0.0,
                left: 10.0,
            })
            .align_y(iced::alignment::Vertical::Center),
        )
        .on_press(Message::WindowDrag)
        .on_right_press(Message::WindowShowSystemMenu);

        let icon_col = rgb_col(tok.badge_text_rgb);
        let win_controls = row![
            button(
                container(vec_icon(VectorGlyph::Minimize, 14.0, icon_col))
                    .width(Fill)
                    .height(Fill)
                    .center_x(Fill)
                    .center_y(Fill),
            )
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(28.0))
            .padding(0)
            .style(iced_win_ctrl_btn(false, tok))
            .on_press(Message::WindowMinimize),
            button(
                container(vec_icon(VectorGlyph::Maximize, 14.0, icon_col))
                    .width(Fill)
                    .height(Fill)
                    .center_x(Fill)
                    .center_y(Fill),
            )
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(28.0))
            .padding(0)
            .style(iced_win_ctrl_btn(false, tok))
            .on_press(Message::WindowToggleMaximize),
            button(
                container(vec_icon(VectorGlyph::Close, 14.0, icon_col))
                    .width(Fill)
                    .height(Fill)
                    .center_x(Fill)
                    .center_y(Fill),
            )
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(28.0))
            .padding(0)
            .style(iced_win_ctrl_btn(true, tok))
            .on_press(Message::WindowClose),
        ]
        .spacing(2)
        .align_y(Alignment::Center);

        let show_pane_toggles = self.workspace == ActiveWorkspace::Chat;
        // Top-right Channel dropdown removed (moved to left-sidebar channel right-click context menu).
        // All controls locked to exact 28px height & 6px radius!
        let mut top_row = row![
            drag_region,
            button(
                row![
                    text(s.menu_cluster)
                        .size(12)
                        .height(Fill)
                        .align_y(iced::alignment::Vertical::Center),
                    vec_icon(VectorGlyph::ChevronDown, 10.0, icon_col),
                ]
                .spacing(4)
                .height(Fill)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(28.0))
            .padding([0, 9])
            .style(iced_neutral_btn(self.open_menu == Some(OpenMenu::Cluster), tok))
            .on_press(Message::ToggleMenu(OpenMenu::Cluster)),
        ]
        .spacing(5)
        .height(Fill)
        .align_y(Alignment::Center);

        if show_pane_toggles {
            top_row = top_row
                .push(
                    button(
                        container(vec_icon(VectorGlyph::PaneLeft, 15.0, icon_col))
                            .width(Fill)
                            .height(Fill)
                            .center_x(Fill)
                            .center_y(Fill),
                    )
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .padding(0)
                    .style(iced_neutral_btn(left_toggle_active, tok))
                    .on_press(Message::ToggleLeftPane),
                )
                .push(
                    button(
                        container(vec_icon(VectorGlyph::PaneRight, 15.0, icon_col))
                            .width(Fill)
                            .height(Fill)
                            .center_x(Fill)
                            .center_y(Fill),
                    )
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .padding(0)
                    .style(iced_neutral_btn(right_toggle_active, tok))
                    .on_press(Message::ToggleRightPane),
                );
        }

        top_row = top_row
            .push(
                button(
                    container(vec_icon(VectorGlyph::MoreDots, 15.0, icon_col))
                        .width(Fill)
                        .height(Fill)
                        .center_x(Fill)
                        .center_y(Fill),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(iced_neutral_btn(self.open_menu == Some(OpenMenu::More), tok))
                .on_press(Message::ToggleMenu(OpenMenu::More)),
            )
            .push(
                container(iced::widget::space::vertical())
                    .width(Length::Fixed(1.0))
                    .height(Length::Fixed(18.0))
                    .style(|_| container::Style {
                        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.09))),
                        ..Default::default()
                    }),
            )
            .push(win_controls);

        container(top_row)
            .height(Length::Fixed(40.0))
            .width(Fill)
            .padding(Padding {
                top: 0.0,
                right: 6.0,
                bottom: 0.0,
                left: 0.0,
            })
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l0_rgb))),
                ..Default::default()
            })
            .into()
    }

    fn view_bottom_bar<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let icon_col = rgb_col(tok.badge_text_rgb);
        let (info, info_col) = if !self.action_banner.is_empty() {
            (
                truncate_chars(&self.action_banner, 52),
                rgb_col(SEMANTIC_WARNING),
            )
        } else if let Some(t) = &self.telemetry_summary {
            (truncate_chars(t, 58), rgb_col(SEMANTIC_CONNECTED))
        } else {
            (
                s.telemetry_idle.to_string(),
                rgb_col(tok.text_secondary_rgb),
            )
        };

        // Unified GPUI grouping order: Immediate controls | divider | Dropdown menus
        let b_lbl = |txt: &'static str| {
            text(txt)
                .size(11.5)
                .height(Fill)
                .align_x(iced::alignment::Horizontal::Center)
                .align_y(iced::alignment::Vertical::Center)
        };
        container(
            row![
                button(b_lbl(if self.voice_active { s.leave_voice } else { s.join_voice }))
                    .height(Length::Fixed(28.0))
                    .padding([0, 9])
                    .style(pill_btn(self.voice_active, rgb_col(tok.accent_rgb), tok))
                    .on_press(Message::VoiceAction("toggle_join".into())),
                button(b_lbl(if self.voice_muted { s.unmute } else { s.mute }))
                    .height(Length::Fixed(28.0))
                    .padding([0, 9])
                    .style(pill_btn(self.voice_muted, rgb_col(tok.accent_rgb), tok))
                    .on_press(Message::VoiceAction("toggle_mute".into())),
                button(b_lbl(if self.voice_deafened { s.undeafen } else { s.deafen }))
                    .height(Length::Fixed(28.0))
                    .padding([0, 9])
                    .style(pill_btn(self.voice_deafened, rgb_col(tok.accent_rgb), tok))
                    .on_press(Message::VoiceAction("toggle_deafen".into())),
                button(b_lbl(if self.screen_sharing {
                    s.stop_share_short
                } else {
                    s.start_share_short
                }))
                .height(Length::Fixed(28.0))
                .padding([0, 9])
                .style(pill_btn(self.screen_sharing, rgb_col(tok.accent_rgb), tok))
                .on_press(Message::ScreenShareAction("toggle_share".into())),
                button(b_lbl(if self.screen_watching {
                    s.stop_watching
                } else {
                    s.watch_viewer
                }))
                .height(Length::Fixed(28.0))
                .padding([0, 9])
                .style(pill_btn(self.screen_watching, rgb_col(tok.accent_rgb), tok))
                .on_press(Message::ScreenShareAction("toggle_watch".into())),
                container(iced::widget::space::vertical())
                    .width(Length::Fixed(1.0))
                    .height(Length::Fixed(18.0))
                    .style(|_| container::Style {
                        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.09))),
                        ..Default::default()
                    }),
                button(
                    row![
                        b_lbl(s.menu_voice),
                        vec_icon(VectorGlyph::ChevronDown, 10.0, icon_col),
                    ]
                    .spacing(4)
                    .height(Fill)
                    .align_y(Alignment::Center),
                )
                .height(Length::Fixed(28.0))
                .padding([0, 8])
                .style(iced_neutral_btn(self.open_menu == Some(OpenMenu::Voice), tok))
                .on_press(Message::ToggleMenu(OpenMenu::Voice)),
                button(
                    row![
                        b_lbl(s.menu_screen),
                        vec_icon(VectorGlyph::ChevronDown, 10.0, icon_col),
                    ]
                    .spacing(4)
                    .height(Fill)
                    .align_y(Alignment::Center),
                )
                .height(Length::Fixed(28.0))
                .padding([0, 8])
                .style(iced_neutral_btn(self.open_menu == Some(OpenMenu::Screen), tok))
                .on_press(Message::ToggleMenu(OpenMenu::Screen)),
                iced::widget::space::horizontal(),
                text(info).size(11.5).color(info_col),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .height(Length::Fixed(40.0))
        .width(Fill)
        .padding([0, 10])
        .align_y(iced::alignment::Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l0_rgb))),
            ..Default::default()
        })
        .into()
    }

    fn view_v_splitter<'a>(&'a self, kind: SplitterKind) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let active = self.dragging_splitter == Some(kind);
        let hairline = container(iced::widget::space::vertical())
            .width(Length::Fixed(1.0))
            .height(Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(if active {
                    rgb_col(tok.accent_rgb)
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.06)
                })),
                ..Default::default()
            });
        mouse_area(
            container(hairline)
                .width(Length::Fixed(4.0))
                .height(Fill)
                .center_x(Length::Fixed(4.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
                    ..Default::default()
                }),
        )
        .interaction(mouse::Interaction::ResizingHorizontally)
        .on_press(Message::StartSplitterDrag(kind))
        .into()
    }

    fn view_h_splitter<'a>(&'a self, kind: SplitterKind) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let active = self.dragging_splitter == Some(kind);
        let hairline = container(iced::widget::space::horizontal())
            .width(Fill)
            .height(Length::Fixed(1.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(if active {
                    rgb_col(tok.accent_rgb)
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.06)
                })),
                ..Default::default()
            });
        mouse_area(
            container(hairline)
                .width(Fill)
                .height(Length::Fixed(4.0))
                .center_y(Length::Fixed(4.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
                    ..Default::default()
                }),
        )
        .interaction(mouse::Interaction::ResizingVertically)
        .on_press(Message::StartSplitterDrag(kind))
        .into()
    }

    fn view_daily_workspace<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        if matches!(
            self.workspace,
            ActiveWorkspace::Settings | ActiveWorkspace::Files
        ) {
            // Full right-pane Settings / Files workspace (occupies entire area right of the 52px nav rail)
            let full_content = if self.workspace == ActiveWorkspace::Settings {
                self.view_settings_workspace(s)
            } else {
                self.view_files_workspace(s)
            };
            return container(full_content)
                .width(Fill)
                .height(Fill)
                .into();
        }
        let mut r = row![].spacing(0).width(Fill).height(Fill);
        if !self.ui_state.left_pane_collapsed {
            r = r.push(self.view_left_sidebar(s));
            r = r.push(self.view_v_splitter(SplitterKind::DailyLeft));
        }
        let center: Element<'a, Message> = match self.workspace {
            ActiveWorkspace::Chat => self.view_chat_pane(s),
            ActiveWorkspace::Files => self.view_files_workspace(s),
            ActiveWorkspace::Settings => self.view_settings_workspace(s),
            ActiveWorkspace::Forza | ActiveWorkspace::Games => self.view_chat_pane(s),
        };
        r = r.push(container(center).width(Fill).height(Fill));
        if !self.ui_state.right_pane_collapsed {
            r = r.push(self.view_v_splitter(SplitterKind::DailyRight));
            r = r.push(self.view_right_inspector(s));
        }
        r.into()
    }

    fn view_left_sidebar<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let needle = self.sidebar_filter.trim().to_ascii_lowercase();

        let filtered_channels: Vec<&ChannelView> = self
            .channels
            .iter()
            .filter(|ch| {
                needle.is_empty()
                    || ch.name.to_ascii_lowercase().contains(&needle)
                    || ch.id.to_ascii_lowercase().contains(&needle)
            })
            .collect();

        // Fixed 34px channel rows, 6px radius, [0, 10] padding, 4px vertical gap (38px per channel).
        // Right-click any channel opens Channel context menu (Load older, Refresh, Rename, Manage -> Delete).
        let mut ch_list = column![].spacing(4);
        for ch in &filtered_channels {
            let active = ch.id == self.active_channel;
            let row_btn = button(
                text(format!("# {}", ch.name))
                    .size(12.5)
                    .height(Fill)
                    .align_y(iced::alignment::Vertical::Center),
            )
            .width(Fill)
            .height(Length::Fixed(34.0))
            .padding([0, 10])
            .style(channel_row_btn(active, tok))
            .on_press(Message::SelectChannel(ch.id.clone()));

            ch_list = ch_list.push(
                mouse_area(row_btn).on_right_press(Message::OpenContextMenu(
                    ContextMenuTarget::Channel {
                        channel_id: ch.id.clone(),
                        name: ch.name.clone(),
                    },
                )),
            );
        }

        let avail_sidebar_h = (self.logical_size.height - 40.0 - 40.0 - 16.0).max(240.0);
        let max_ch_section_h = (avail_sidebar_h * 0.40).max(110.0);
        let ch_header_overhead = 58.0;
        let natural_ch_list_h = if filtered_channels.is_empty() {
            34.0
        } else {
            (filtered_channels.len() as f32) * 38.0 - 4.0
        };
        let capped_ch_list_h = natural_ch_list_h.min((max_ch_section_h - ch_header_overhead).max(34.0));

        let filter_input = mouse_area(
            text_input(s.sidebar_filter_placeholder, &self.sidebar_filter)
                .on_input(Message::SidebarFilterChanged)
                .padding([5, 8])
                .size(11.5)
                .style(iced_input_style(tok)),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::SidebarFilter));

        let channels_section = column![
            row![
                container(filter_input).width(Fill),
                button(
                    text("+")
                        .size(14)
                        .width(Fill)
                        .height(Fill)
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::OpenPrompt(PromptKind::CreateChannel)),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            text(s.channels)
                .size(11.5)
                .color(rgb_col(tok.text_secondary_rgb)),
            scrollable(ch_list).height(Length::Fixed(capped_ch_list_h)),
        ]
        .spacing(5)
        .width(Fill);

        let filtered_peers: Vec<&PeerView> = self
            .peers
            .iter()
            .filter(|p| {
                needle.is_empty()
                    || p.display_name.to_ascii_lowercase().contains(&needle)
                    || p.fingerprint.to_ascii_lowercase().contains(&needle)
                    || p.endpoints.to_ascii_lowercase().contains(&needle)
            })
            .collect();

        let mut peer_list = column![].spacing(5);
        for p in &filtered_peers {
            let dot_col = if p.online {
                rgb_col(SEMANTIC_CONNECTED)
            } else {
                rgb_col(tok.text_muted_rgb)
            };
            let display = if p.is_self {
                format!("{} {}", p.display_name, s.self_suffix)
            } else {
                p.display_name.clone()
            };
            let role_txt = if p.is_light { s.role_light } else { s.role_full };
            let dot = container(iced::widget::space::horizontal())
                .width(Length::Fixed(7.0))
                .height(Length::Fixed(7.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(dot_col)),
                    border: Border {
                        radius: 3.5.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            let card = container(
                column![
                    row![
                        dot,
                        text(truncate_chars(&display, 20))
                            .size(12.5)
                            .color(rgb_col(tok.text_primary_rgb)),
                        iced::widget::space::horizontal(),
                        container(
                            text(role_txt)
                                .size(9.5)
                                .color(rgb_col(tok.badge_text_rgb)),
                        )
                        .padding([2, 6])
                        .style(move |_| container::Style {
                            background: Some(Background::Color(rgb_col(tok.badge_bg_rgb))),
                            border: Border {
                                radius: 4.0.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    text(format!("{}ms · MTU {}", p.rtt_ms, p.effective_mtu))
                        .size(11)
                        .color(rgb_col(tok.text_secondary_rgb)),
                ]
                .spacing(3),
            )
            .width(Fill)
            .padding([7, 9])
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                border: Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.07),
                    width: 1.0,
                    radius: 7.0.into(),
                },
                ..Default::default()
            });

            let nid_l = p.node_id.clone();
            let nid_r = p.node_id.clone();
            peer_list = peer_list.push(
                mouse_area(card)
                    .interaction(mouse::Interaction::Pointer)
                    .on_press(Message::OpenContextMenu(ContextMenuTarget::Peer {
                        node_id: nid_l,
                    }))
                    .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Peer {
                        node_id: nid_r,
                    })),
            );
        }

        let peers_section = column![
            row![
                text(s.peers_header)
                    .size(11.5)
                    .color(rgb_col(tok.text_secondary_rgb)),
                iced::widget::space::horizontal(),
                text(format!("{}", filtered_peers.len()))
                    .size(11)
                    .color(rgb_col(tok.text_muted_rgb)),
            ],
            scrollable(peer_list).height(Fill),
        ]
        .spacing(6)
        .height(Fill);

        container(
            column![
                channels_section,
                container(iced::widget::space::vertical()).height(Length::Fixed(14.0)),
                peers_section,
            ]
            .spacing(0)
            .height(Fill),
        )
        .width(Length::Fixed(self.ui_state.left_pane_width))
        .height(Fill)
        .padding(8)
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
            ..Default::default()
        })
        .into()
    }

    fn view_chat_pane<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let locale = self.ui_state.language.resolve();
        let search_input = mouse_area(
            text_input(s.search_placeholder, &self.search_query)
                .on_input(Message::SearchChanged)
                .on_submit(Message::SearchSubmit)
                .size(12)
                .style(iced_input_style(tok)),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Search));

        let header = row![
            text(format!("#{}", self.active_channel_display_name()))
                .size(15)
                .font(Font {
                    weight: font::Weight::Semibold,
                    ..Font::DEFAULT
                })
                .color(rgb_col(tok.text_primary_rgb)),
            iced::widget::space::horizontal(),
            container(search_input).width(Length::Fixed(210.0)),
            button(text(s.search).size(11.5))
                .height(Length::Fixed(28.0))
                .padding([0, 10])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::SearchSubmit),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mut msg_col = column![].spacing(8).padding([4, 8]);
        if self.has_older_messages {
            msg_col = msg_col.push(
                container(
                    button(text(s.load_older_messages).size(11.5))
                        .padding([4, 12])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::LoadOlderMessages),
                )
                .width(Fill)
                .center_x(Fill),
            );
        }

        let highlight_id = self.highlighted_event_id.as_ref().and_then(|(id, t)| {
            if t.elapsed().as_secs() < 3 {
                Some(id.as_slice())
            } else {
                None
            }
        });

        for msg in &self.messages {
            let expanded = self.expanded_timestamps.contains(&msg.event_id);
            let ts = if expanded {
                format_full_time(msg.hlc_physical_ms)
            } else {
                format_short_time(msg.hlc_physical_ms)
            };
            let is_hl = highlight_id == Some(msg.event_id.as_slice());

            let mut card_col = column![].spacing(5);

            let av_seed = if msg.sender_node_id.is_empty() {
                msg.sender.clone()
            } else {
                encode_hex(&msg.sender_node_id)
            };
            let av_bg = avatar_bg_rgb(&av_seed);
            let av_fg = avatar_fg_rgb(&av_seed);
            let avatar: Element<'_, Message> = if let Some((_, handle)) = self.avatar_handles.get(&msg.sender_node_id) {
                iced_image(handle.clone())
                    .width(Length::Fixed(24.0))
                    .height(Length::Fixed(24.0))
                    .content_fit(ContentFit::Cover)
                    .border_radius(12.0)
                    .into()
            } else {
                container(
                    text(sender_initial(&msg.sender))
                        .size(11)
                        .color(rgb_col(av_fg))
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center),
                )
                .width(Length::Fixed(24.0))
                .height(Length::Fixed(24.0))
                .center_x(Length::Fixed(24.0))
                .center_y(Length::Fixed(24.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(rgb_col(av_bg))),
                    border: Border {
                        radius: 12.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .into()
            };

            let mut hdr_row = row![
                avatar,
                text(&msg.sender)
                    .size(12.5)
                    .font(Font {
                        weight: font::Weight::Semibold,
                        ..Font::DEFAULT
                    })
                    .color(if msg.is_self {
                        rgb_col(tok.accent_text_rgb)
                    } else {
                        rgb_col(tok.text_primary_rgb)
                    }),
                button(
                    text(ts)
                        .size(11)
                        .color(rgb_col(tok.text_secondary_rgb)),
                )
                .padding([0, 4])
                .style(iced_ghost_btn(false, tok))
                .on_press(Message::ToggleTimestamp(msg.event_id.clone())),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            if msg.is_edited {
                hdr_row = hdr_row.push(
                    text(s.tag_edited)
                        .size(10.5)
                        .color(rgb_col(tok.text_muted_rgb)),
                );
            }
            if msg.is_deleted {
                hdr_row = hdr_row.push(
                    text(s.tag_deleted)
                        .size(10.5)
                        .color(rgb_col(SEMANTIC_DISCONNECTED)),
                );
            }
            hdr_row = hdr_row.push(iced::widget::space::horizontal());
            if !msg.is_deleted {
                let preview = truncate_chars(&msg.body, 48);
                hdr_row = hdr_row.push(
                    button(text(s.reply).size(10.5))
                        .padding([2, 6])
                        .style(iced_ghost_btn(false, tok))
                        .on_press(Message::StartReply {
                            event_id: msg.event_id.clone(),
                            sender: msg.sender.clone(),
                            preview,
                        }),
                );
                if msg.is_self {
                    hdr_row = hdr_row.push(
                        button(text(s.edit).size(10.5))
                            .padding([2, 6])
                            .style(iced_ghost_btn(false, tok))
                            .on_press(Message::StartEdit {
                                event_id: msg.event_id.clone(),
                                short_id: msg.short_id.clone(),
                                body: msg.body.clone(),
                            }),
                    );
                }
            }
            card_col = card_col.push(hdr_row);

            if !msg.reply_to_event_id.is_empty() {
                let quote_txt = format!(
                    "↪ {}: {}",
                    msg.reply_to_sender,
                    truncate_chars(&msg.reply_to_preview, 64)
                );
                card_col = card_col.push(
                    button(
                        text(quote_txt)
                            .size(11.5)
                            .color(rgb_col(tok.accent_text_rgb)),
                    )
                    .padding([3, 7])
                    .style(iced_ghost_btn(false, tok))
                    .on_press(Message::JumpToMessage(msg.reply_to_event_id.clone())),
                );
            }

            if msg.is_deleted {
                card_col = card_col.push(
                    text(s.msg_deleted)
                        .size(12)
                        .color(rgb_col(tok.text_muted_rgb)),
                );
            } else {
                for blk in &msg.blocks {
                    match blk {
                        RenderedBlock::Text {
                            content,
                            is_quote,
                            has_inline_md,
                        } => {
                            let ed: Element<'_, Message> = if *has_inline_md {
                                SelectableText::new(content)
                                    .size(13)
                                    .padding(2)
                                    .highlight_with::<InlineMdHighlighter>((), format_md_token)
                                    .into()
                            } else {
                                SelectableText::new(content).size(13).padding(2).into()
                            };
                            let wrapped: Element<'_, Message> = if *is_quote {
                                container(ed)
                                    .padding([4, 8])
                                    .style(move |_| container::Style {
                                        background: Some(Background::Color(rgb_col(MD_QUOTE_BG))),
                                        border: Border {
                                            color: rgb_col(MD_QUOTE_BAR),
                                            width: 1.5,
                                            radius: 5.0.into(),
                                        },
                                        ..Default::default()
                                    })
                                    .into()
                            } else {
                                ed
                            };
                            card_col = card_col.push(wrapped);
                        }
                        RenderedBlock::Code {
                            lang,
                            raw_code,
                            content,
                        } => {
                            let code_ed: Element<'_, Message> = SelectableText::new(content)
                                .font(Font::MONOSPACE)
                                .size(12)
                                .padding(6)
                                .highlight_with::<CodeBlockHighlighter>(
                                    lang.clone(),
                                    format_code_token,
                                )
                                .into();
                            let code_box = container(
                                column![
                                    row![
                                        text(if lang.is_empty() { "code" } else { lang.as_str() })
                                            .size(10.5)
                                            .color(Color::from_rgb8(0x8B, 0x94, 0x9E)),
                                        iced::widget::space::horizontal(),
                                        button(text(s.menu_copy_code).size(10.5))
                                            .padding([2, 6])
                                            .style(iced_ghost_btn(false, tok))
                                            .on_press(Message::CopyText(raw_code.clone(), true)),
                                    ]
                                    .align_y(Alignment::Center),
                                    code_ed,
                                ]
                                .spacing(4),
                            )
                            .width(Fill)
                            .padding([6, 8])
                            .style(|_| container::Style {
                                background: Some(Background::Color(rgb_col(MD_CODE_BG))),
                                border: Border {
                                    color: rgb_col(MD_CODE_BORDER),
                                    width: 1.0,
                                    radius: 7.0.into(),
                                },
                                ..Default::default()
                            });
                            card_col = card_col.push(code_box);
                        }
                    }
                }

                if !msg.links.is_empty() {
                    let mut lr = row![].spacing(6);
                    for (lbl, url) in &msg.links {
                        lr = lr.push(
                            button(
                                text(format!("↗ {}", truncate_chars(lbl, 28)))
                                    .size(11)
                                    .color(rgb_col(tok.accent_text_rgb)),
                            )
                            .padding([2, 6])
                            .style(iced_ghost_btn(false, tok))
                            .on_press(Message::OpenUrl(url.clone())),
                        );
                    }
                    card_col = card_col.push(lr);
                }

                // Media Album Grid (Telegram / Discord style) + Non-Image File Cards below
                let img_atts: Vec<&MessageAttachmentView> = msg
                    .attachments
                    .iter()
                    .filter(|a| a.is_image && a.preview_handle.is_some())
                    .collect();
                let file_atts: Vec<&MessageAttachmentView> = msg
                    .attachments
                    .iter()
                    .filter(|a| !(a.is_image && a.preview_handle.is_some()))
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
                            file_id: a.file_id.clone(),
                        })
                        .collect();

                    if img_atts.len() == 1 {
                        let a = img_atts[0];
                        if let Some(handle) = &a.preview_handle {
                            let img_el = container(
                                iced_image(handle.clone())
                                    .content_fit(ContentFit::Contain)
                                    .width(Length::Shrink)
                                    .height(Length::Fixed(240.0)),
                            )
                            .max_width(ALBUM_MAX_WIDTH_PX)
                            .clip(true)
                            .style(|_| container::Style {
                                border: Border {
                                    radius: ALBUM_RADIUS_PX.into(),
                                    ..Default::default()
                                },
                                ..Default::default()
                            });
                            card_col = card_col.push(
                                mouse_area(img_el)
                                    .interaction(mouse::Interaction::Pointer)
                                    .on_press(Message::OpenLightbox {
                                        items: lb_items.clone(),
                                        index: 0,
                                    }),
                            );
                        }
                    } else {
                        let (rows_spec, overflow) = compute_album_rows(img_atts.len());
                        let mut grid_col = column![].spacing(ALBUM_GAP_PX);
                        for rspec in rows_spec {
                            let mut r = row![].spacing(ALBUM_GAP_PX).width(Fill);
                            for col_i in 0..rspec.cols {
                                let idx = rspec.start_idx + col_i;
                                let Some(a) = img_atts.get(idx) else {
                                    continue;
                                };
                                let Some(handle) = &a.preview_handle else {
                                    continue;
                                };
                                let tile_img = iced_image(handle.clone())
                                    .content_fit(ContentFit::Cover)
                                    .width(Fill)
                                    .height(Length::Fixed(rspec.row_height_px));
                                let tile_content: Element<'_, Message> = if overflow > 0
                                    && idx == ALBUM_MAX_VISIBLE_TILES - 1
                                {
                                    stack![
                                        tile_img,
                                        container(
                                            text(format!("+{overflow}"))
                                                .size(22)
                                                .font(Font {
                                                    weight: font::Weight::Bold,
                                                    ..Font::DEFAULT
                                                })
                                                .color(Color::WHITE),
                                        )
                                        .width(Fill)
                                        .height(Length::Fixed(rspec.row_height_px))
                                        .center_x(Fill)
                                        .center_y(Fill)
                                        .style(|_| container::Style {
                                            background: Some(Background::Color(Color::from_rgba(
                                                0.0, 0.0, 0.0, 0.56,
                                            ))),
                                            ..Default::default()
                                        }),
                                    ]
                                    .width(Fill)
                                    .height(Length::Fixed(rspec.row_height_px))
                                    .into()
                                } else {
                                    tile_img.into()
                                };
                                r = r.push(
                                    mouse_area(
                                        container(tile_content)
                                            .width(Fill)
                                            .height(Length::Fixed(rspec.row_height_px))
                                            .clip(true),
                                    )
                                    .interaction(mouse::Interaction::Pointer)
                                    .on_press(Message::OpenLightbox {
                                        items: lb_items.clone(),
                                        index: idx,
                                    }),
                                );
                            }
                            grid_col = grid_col.push(r);
                        }
                        let album_box = container(grid_col)
                            .width(Length::Fixed(ALBUM_MAX_WIDTH_PX))
                            .clip(true)
                            .style(|_| container::Style {
                                border: Border {
                                    radius: ALBUM_RADIUS_PX.into(),
                                    ..Default::default()
                                },
                                ..Default::default()
                            });
                        card_col = card_col.push(album_box);
                    }
                }

                for a in file_atts {
                    let mime_tag = if a.mime.is_empty() {
                        "file"
                    } else {
                        a.mime.as_str()
                    };
                    let is_img_file = is_likely_image_path(&a.filename)
                        || a.mime.to_ascii_lowercase().starts_with("image/");
                    if is_img_file && !a.image_too_large && a.ready && a.thumb_path.is_empty() {
                        let (sk_w, sk_h) = if a.image_width > 0 && a.image_height > 0 {
                            let w = (a.image_width as f32).min(ALBUM_MAX_WIDTH_PX);
                            let h = (w * (a.image_height as f32 / a.image_width as f32))
                                .clamp(96.0, 260.0);
                            (w.max(140.0), h)
                        } else {
                            (240.0, 140.0)
                        };
                        card_col = card_col.push(
                            container(
                                text(format!("⏳ {}", a.filename))
                                    .size(11)
                                    .color(rgb_col(tok.text_muted_rgb)),
                            )
                            .width(Length::Fixed(sk_w))
                            .height(Length::Fixed(sk_h))
                            .center_x(Fill)
                            .center_y(Fill)
                            .style(move |_| container::Style {
                                background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
                                border: Border {
                                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                                    width: 1.0,
                                    radius: ALBUM_RADIUS_PX.into(),
                                },
                                ..Default::default()
                            }),
                        );
                        continue;
                    }
                    let extra = if a.image_too_large {
                        format!(
                            " · {}×{} · {}",
                            a.image_width, a.image_height, s.image_too_large_note
                        )
                    } else if is_img_file && !a.ready {
                        format!(" · {}", s.attachment_downloading)
                    } else {
                        String::new()
                    };
                    let mut actions_row = row![
                        column![
                            text(format!("📎 {}", a.filename))
                                .size(12)
                                .color(rgb_col(tok.text_primary_rgb)),
                            text(format!(
                                "{} · {mime_tag}{extra}",
                                format_bytes(a.bytes)
                            ))
                            .size(10.5)
                            .color(rgb_col(tok.text_secondary_rgb)),
                        ]
                        .spacing(2),
                        iced::widget::space::horizontal(),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center);
                    if a.image_too_large && !a.local_path.is_empty() {
                        actions_row = actions_row.push(
                            button(text(s.open_file).size(11))
                                .padding([4, 10])
                                .style(iced_neutral_btn(false, tok))
                                .on_press(Message::OpenImage(a.local_path.clone())),
                        );
                    }
                    actions_row = actions_row.push(
                        button(text(s.save_file).size(11))
                            .padding([4, 10])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::FetchFile {
                                file_id: a.file_id.clone(),
                                filename: a.filename.clone(),
                            }),
                    );
                    let file_card = container(actions_row)
                    .max_width(420.0)
                    .padding([7, 10])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
                        border: Border {
                            color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                            width: 1.0,
                            radius: 8.0.into(),
                        },
                        ..Default::default()
                    });
                    card_col = card_col.push(file_card);
                }
            }

            let is_self = msg.is_self;
            let card = container(card_col)
                .width(Fill)
                .padding([8, 11])
                .style(move |_| container::Style {
                    background: Some(Background::Color(if is_hl {
                        rgb_col(tok.accent_soft_bg_rgb)
                    } else if is_self {
                        rgb_col(tok.bg_l3_hover_rgb)
                    } else {
                        rgb_col(tok.bg_l3_rgb)
                    })),
                    border: Border {
                        color: if is_hl {
                            rgb_col(tok.accent_border_rgb)
                        } else {
                            Color::from_rgba(1.0, 1.0, 1.0, 0.07)
                        },
                        width: 1.0,
                        radius: 8.0.into(),
                    },
                    ..Default::default()
                });

            msg_col = msg_col.push(
                mouse_area(card).on_right_press(Message::OpenContextMenu(
                    ContextMenuTarget::Message {
                        event_id: msg.event_id.clone(),
                    },
                )),
            );
        }

        let scroll_list = scrollable(msg_col)
            .id(self.chat_scroll_id.clone())
            .height(Fill)
            .width(Fill)
            .on_scroll(Message::ChatScrolled);

        let mut list_layers: Vec<Element<'_, Message>> = vec![scroll_list.into()];
        if !self.sticky_date_label.is_empty() {
            let pill = container(
                container(text(&self.sticky_date_label).size(11).color(rgb_col(tok.text_primary_rgb)))
                    .padding([3, 10])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                        border: Border {
                            color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                            width: 1.0,
                            radius: 12.0.into(),
                        },
                        ..Default::default()
                    }),
            )
            .width(Fill)
            .padding([6, 0])
            .center_x(Fill);
            list_layers.push(pill.into());
        }
        if !self.chat_at_bottom {
            let lbl = if self.unread_below > 0 {
                format!("↓ {}", self.unread_below)
            } else {
                format!("↓ {}", s.jump_to_bottom)
            };
            let jump = container(
                button(text(lbl).size(11.5))
                    .padding([5, 11])
                    .style(if self.unread_below > 0 {
                        Box::new(iced_primary_btn(tok)) as Box<dyn Fn(&Theme, button::Status) -> button::Style>
                    } else {
                        Box::new(iced_neutral_btn(true, tok))
                    })
                    .on_press(Message::JumpToBottom),
            )
            .width(Fill)
            .height(Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .align_y(iced::alignment::Vertical::Bottom)
            .padding(12);
            list_layers.push(jump.into());
        }

        let mut composer_col = column![].spacing(5);
        if let Some((_, short_id)) = &self.editing_target {
            composer_col = composer_col.push(
                row![
                    text(format!("{} #{short_id}", s.editing_prefix))
                        .size(11.5)
                        .color(rgb_col(SEMANTIC_WARNING)),
                    iced::widget::space::horizontal(),
                    button(text(s.cancel_edit).size(11))
                        .padding([2, 6])
                        .style(iced_ghost_btn(false, tok))
                        .on_press(Message::CancelEdit),
                ]
                .align_y(Alignment::Center),
            );
        }
        if let Some((_, sender, preview)) = &self.reply_target {
            composer_col = composer_col.push(
                row![
                    text(format!("{}: {sender} — {}", s.replying_to, truncate_chars(preview, 40)))
                        .size(11.5)
                        .color(rgb_col(tok.accent_text_rgb)),
                    iced::widget::space::horizontal(),
                    button(text(s.cancel_reply).size(11))
                        .padding([2, 6])
                        .style(iced_ghost_btn(false, tok))
                        .on_press(Message::CancelReply),
                ]
                .align_y(Alignment::Center),
            );
        }
        // Compact Pending Multi-Attachment Preview Strip (thumbnails + removable chips)
        if !self.pending_attachments.is_empty() {
            let mut strip = row![].spacing(6).align_y(Alignment::Center);
            for (idx, p) in self.pending_attachments.iter().enumerate() {
                let fname = Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                let item_el: Element<'_, Message> = if let Some(handle) =
                    self.pending_thumb_handles.get(p)
                {
                    let thumb = container(
                        iced_image(handle.clone())
                            .content_fit(ContentFit::Cover)
                            .width(Length::Fixed(52.0))
                            .height(Length::Fixed(52.0)),
                    )
                    .width(Length::Fixed(52.0))
                    .height(Length::Fixed(52.0))
                    .clip(true)
                    .style(|_| container::Style {
                        border: Border {
                            radius: 7.0.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    let rm_btn = button(
                        text("×")
                            .size(11)
                            .color(Color::WHITE)
                            .align_x(iced::alignment::Horizontal::Center)
                            .align_y(iced::alignment::Vertical::Center),
                    )
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .padding(0)
                    .style(|_, status| {
                        let hov = matches!(status, button::Status::Hovered | button::Status::Pressed);
                        button::Style {
                            background: Some(Background::Color(if hov {
                                rgb_col(SEMANTIC_DANGER_HOVER)
                            } else {
                                Color::from_rgba(0.0, 0.0, 0.0, 0.72)
                            })),
                            text_color: Color::WHITE,
                            border: Border {
                                radius: 9.0.into(),
                                ..Default::default()
                            },
                            ..Default::default()
                        }
                    })
                    .on_press(Message::RemovePendingAttachment(idx));
                    stack![
                        thumb,
                        container(rm_btn)
                            .width(Length::Fixed(52.0))
                            .height(Length::Fixed(52.0))
                            .align_x(iced::alignment::Horizontal::Right)
                            .align_y(iced::alignment::Vertical::Top)
                            .padding(2),
                    ]
                    .width(Length::Fixed(52.0))
                    .height(Length::Fixed(52.0))
                    .into()
                } else {
                    container(
                        row![
                            text(format!("📎 {}", truncate_chars(&fname, 18)))
                                .size(11)
                                .color(rgb_col(tok.text_primary_rgb)),
                            button(text("×").size(11))
                                .padding([0, 4])
                                .style(iced_ghost_btn(true, tok))
                                .on_press(Message::RemovePendingAttachment(idx)),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .height(Length::Fixed(32.0))
                    .padding([0, 8])
                    .align_y(iced::alignment::Vertical::Center)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                        border: Border {
                            color: Color::from_rgba(1.0, 1.0, 1.0, 0.10),
                            width: 1.0,
                            radius: 6.0.into(),
                        },
                        ..Default::default()
                    })
                    .into()
                };
                strip = strip.push(item_el);
            }
            composer_col = composer_col.push(
                row![
                    scrollable(strip)
                        .direction(scrollable::Direction::Horizontal(
                            scrollable::Scrollbar::new().width(4).scroller_width(4),
                        ))
                        .width(Fill),
                    button(text(s.cancel).size(11))
                        .padding([3, 7])
                        .style(iced_ghost_btn(true, tok))
                        .on_press(Message::ClearPendingAttachments),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        let ime_active = self.ime_preedit_active;
        let composer_expanded = self.composer_expanded;
        let chat_pane_h = (self.logical_size.height - 40.0 - 40.0 - 52.0).max(200.0);
        let auto_max_h = (chat_pane_h * 0.25).min(150.0).max(36.0);
        let expanded_h = (chat_pane_h * 0.50).max(160.0);
        let chat_pane_w = if self.workspace == ActiveWorkspace::Forza {
            ((self.logical_size.width - 68.0) * (1.0 - self.ui_state.forza_split_ratio)).max(260.0)
        } else {
            let lw = if self.ui_state.left_pane_collapsed {
                0.0
            } else {
                self.ui_state.left_pane_width + 5.0
            };
            let rw = if self.ui_state.right_pane_collapsed {
                0.0
            } else {
                self.ui_state.right_pane_width + 5.0
            };
            (self.logical_size.width - 54.0 - lw - rw).max(260.0)
        };
        let editor_inner_w = (chat_pane_w - 200.0).max(120.0);
        let est_chars_per_line = (editor_inner_w / 7.4).max(12.0);
        let raw_composer_text = self.composer_content.text();
        let raw_split_lines: usize = raw_composer_text.split('\n').count().max(1);
        let wrapped_visual_lines: usize = raw_composer_text
            .split('\n')
            .map(|l| {
                let units: f32 = l
                    .chars()
                    .map(|c| if c.is_ascii() { 1.0 } else { 1.85 })
                    .sum();
                (units / est_chars_per_line).ceil().max(1.0) as usize
            })
            .sum::<usize>()
            .max(1);
        let est_visual_lines = raw_split_lines.max(wrapped_visual_lines);
        let show_expand_btn = est_visual_lines > 1 || composer_expanded;
        let auto_target_h = ((est_visual_lines as f32) * 19.0 + 17.0).clamp(36.0, auto_max_h);
        let editor_fixed_h = if composer_expanded { expanded_h } else { auto_target_h };

        let mut editor = text_editor(&self.composer_content)
            .placeholder(s.composer_placeholder)
            .size(13)
            .style(iced_editor_style(tok))
            .padding(Padding {
                top: 7.0,
                right: if show_expand_btn { 30.0 } else { 10.0 },
                bottom: 7.0,
                left: 10.0,
            })
            .on_action(Message::ComposerAction)
            .key_binding(move |kp| {
                if kp.key == Key::Named(Named::Escape) && composer_expanded && !ime_active {
                    return Some(text_editor::Binding::Custom(
                        Message::CollapseComposerExpand,
                    ));
                }
                if kp.key == Key::Named(Named::Enter) {
                    if ime_active {
                        return None;
                    }
                    if kp.modifiers.shift() {
                        return Some(text_editor::Binding::Enter);
                    }
                    return Some(text_editor::Binding::Custom(Message::SubmitChat));
                }
                if kp.modifiers.command() {
                    match kp.key.as_ref() {
                        Key::Character("z") | Key::Character("Z") => {
                            if kp.modifiers.shift() {
                                return Some(text_editor::Binding::Custom(Message::ComposerRedo));
                            }
                            return Some(text_editor::Binding::Custom(Message::ComposerUndo));
                        }
                        Key::Character("y") | Key::Character("Y") => {
                            return Some(text_editor::Binding::Custom(Message::ComposerRedo));
                        }
                        Key::Character("v") | Key::Character("V") => {
                            return Some(text_editor::Binding::Custom(
                                Message::ContextComposerPaste,
                            ));
                        }
                        _ => {}
                    }
                }
                text_editor::Binding::from_key_press(kp)
            });

        editor = editor.height(Length::Fixed(editor_fixed_h));

        let editor_area: Element<'_, Message> = if show_expand_btn {
            let glyph = if composer_expanded {
                VectorGlyph::Collapse
            } else {
                VectorGlyph::Expand
            };
            let tip = if composer_expanded {
                s.collapse_composer
            } else {
                s.expand_composer
            };
            let toggle_btn = tooltip(
                button(
                    container(vec_icon(glyph, 12.0, rgb_col(tok.badge_text_rgb)))
                        .width(Fill)
                        .height(Fill)
                        .center_x(Fill)
                        .center_y(Fill),
                )
                .width(Length::Fixed(24.0))
                .height(Length::Fixed(22.0))
                .padding(0)
                .style(iced_ghost_btn(false, tok))
                .on_press(Message::ToggleComposerExpand),
                container(text(tip).size(11).color(rgb_col(tok.text_primary_rgb)))
                    .padding([3, 7])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                        border: Border {
                            color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                            width: 1.0,
                            radius: 5.0.into(),
                        },
                        ..Default::default()
                    }),
                tooltip::Position::Top,
            );
            stack![
                mouse_area(editor)
                    .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Composer)),
                container(toggle_btn)
                    .width(Fill)
                    .height(Length::Fixed(editor_fixed_h))
                    .align_x(iced::alignment::Horizontal::Right)
                    .align_y(iced::alignment::Vertical::Top)
                    .padding([5, 5]),
            ]
            .width(Fill)
            .height(Length::Fixed(editor_fixed_h))
            .into()
        } else {
            mouse_area(editor)
                .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Composer))
                .into()
        };

        let has_draft = !raw_composer_text.trim().is_empty() || !self.pending_attachments.is_empty();
        let composer_row = row![
            button(
                text(format!("+ {}", s.attach_file))
                    .size(12)
                    .height(Fill)
                    .align_x(iced::alignment::Horizontal::Center)
                    .align_y(iced::alignment::Vertical::Center),
            )
            .height(Length::Fixed(36.0))
            .padding([0, 12])
            .style(iced_composer_btn(false, has_draft, tok))
            .on_press(Message::PickImage),
            container(editor_area).width(Fill),
            button(
                text(if self.editing_target.is_some() { s.save } else { s.send })
                    .size(12)
                    .width(Fill)
                    .height(Fill)
                    .align_x(iced::alignment::Horizontal::Center)
                    .align_y(iced::alignment::Vertical::Center),
            )
            .width(Length::Fixed(72.0))
            .height(Length::Fixed(36.0))
            .padding([0, 10])
            .style(iced_composer_btn(true, has_draft, tok))
            .on_press(Message::SubmitChat),
        ]
        .spacing(6)
        .align_y(Alignment::End);

        composer_col = composer_col.push(composer_row);
        let _ = locale;

        container(
            column![
                container(header).padding(Padding { top: 8.0, right: 10.0, bottom: 4.0, left: 10.0 }).width(Fill),
                stack(list_layers).height(Fill).width(Fill),
                container(composer_col).padding(Padding { top: 4.0, right: 10.0, bottom: 8.0, left: 10.0 }).width(Fill),
            ]
            .spacing(4)
            .height(Fill),
        )
        .padding(0)
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
            ..Default::default()
        })
        .into()
    }

    fn view_files_workspace<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let upload_input = mouse_area(
            text_input(s.upload_placeholder, &self.upload_path_input)
                .on_input(Message::UploadPathChanged)
                .on_submit(Message::UploadFile)
                .size(12)
                .style(iced_input_style(tok)),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::Upload));

        let mut list = column![].spacing(6);
        if self.files.is_empty() {
            list = list.push(
                text(s.files_empty)
                    .size(12)
                    .color(rgb_col(tok.text_secondary_rgb)),
            );
        } else {
            for f in &self.files {
                let card = container(
                    row![
                        column![
                            text(format!("{} ({})", f.filename, f.size_label))
                                .size(12.5)
                                .color(rgb_col(tok.text_primary_rgb)),
                            text(format!(
                                "[{}] chunks {}/{} · RF={}",
                                f.short_id, f.chunks_present, f.total_chunks, f.replicas
                            ))
                            .size(10.5)
                            .color(rgb_col(tok.text_secondary_rgb)),
                        ]
                        .spacing(2),
                        iced::widget::space::horizontal(),
                        button(text(s.fetch).size(11))
                            .padding([4, 8])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::FetchFile {
                                file_id: f.file_id.clone(),
                                filename: f.filename.clone(),
                            }),
                        button(text(s.delete_file).size(11))
                            .padding([4, 8])
                            .style(iced_ghost_btn(true, tok))
                            .on_press(Message::RequestDanger(DangerAction::DeleteFile {
                                file_id: f.file_id.clone(),
                                filename: f.filename.clone(),
                            })),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .padding([8, 10])
                .style(move |_| container::Style {
                    background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                    border: Border {
                        color: Color::from_rgba(1.0, 1.0, 1.0, 0.07),
                        width: 1.0,
                        radius: 6.0.into(),
                    },
                    ..Default::default()
                });
                list = list.push(mouse_area(card).on_right_press(Message::OpenContextMenu(
                    ContextMenuTarget::File {
                        file_id: f.file_id.clone(),
                        filename: f.filename.clone(),
                    },
                )));
            }
        }

        container(
            column![
                container(
                    column![
                        text(s.files_header).size(15).color(rgb_col(tok.text_primary_rgb)),
                        row![
                            upload_input,
                            button(text(s.pick_file).size(11.5))
                                .padding([5, 10])
                                .style(iced_neutral_btn(false, tok))
                                .on_press(Message::PickAnyFile),
                            button(text(s.upload).size(11.5))
                                .padding([5, 12])
                                .style(iced_primary_btn(tok))
                                .on_press(Message::UploadFile),
                        ]
                        .spacing(6),
                        if !self.chunk_progress.is_empty() {
                            text(&self.chunk_progress)
                                .size(11)
                                .color(rgb_col(tok.accent_text_rgb))
                        } else {
                            text("").size(1)
                        },
                    ]
                    .spacing(8)
                )
                .padding(Padding { top: 12.0, right: 12.0, bottom: 8.0, left: 12.0 })
                .width(Fill),
                scrollable(container(list).padding(Padding { top: 0.0, right: 14.0, bottom: 12.0, left: 12.0 }).width(Fill)).height(Fill),
            ]
            .spacing(0)
            .height(Fill),
        )
        .padding(0)
        .width(Fill)
        .height(Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
            ..Default::default()
        })
        .into()
    }

    fn view_settings_workspace<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let accent = self.accent_color();
        let name_input = mouse_area(
            text_input(s.display_name_placeholder, &self.display_name_input)
                .on_input(Message::DisplayNameInputChanged)
                .on_submit(Message::SaveDisplayName)
                .size(12)
                .style(iced_input_style(tok)),
        )
        .on_right_press(Message::OpenContextMenu(ContextMenuTarget::DisplayName));

        let lang_row = row![
            button(text(s.lang_auto).size(11))
                .padding([5, 10])
                .style(pill_btn(
                    self.ui_state.language == LanguagePref::Auto,
                    accent,
                    tok,
                ))
                .on_press(Message::SetLanguage(LanguagePref::Auto)),
            button(text(s.lang_en_us).size(11))
                .padding([5, 10])
                .style(pill_btn(
                    self.ui_state.language == LanguagePref::EnUs,
                    accent,
                    tok,
                ))
                .on_press(Message::SetLanguage(LanguagePref::EnUs)),
            button(text(s.lang_zh_hans).size(11))
                .padding([5, 10])
                .style(pill_btn(
                    self.ui_state.language == LanguagePref::ZhHans,
                    accent,
                    tok,
                ))
                .on_press(Message::SetLanguage(LanguagePref::ZhHans)),
        ]
        .spacing(6);

        let mut adapter_list = column![].spacing(6);
        for a in &self.adapters {
            let kind_txt = if a.is_proxy {
                s.adapter_proxy_excluded
            } else {
                s.adapter_kind_label(a.kind_enum)
            };
            let up_txt = if a.is_up { s.adapter_up } else { s.adapter_down };
            let mut r = row![
                column![
                    text(&a.display_name)
                        .size(12)
                        .color(rgb_col(tok.text_primary_rgb)),
                    text(format!(
                        "{}/{} · MTU {} · {} · {}",
                        a.ipv4, a.prefix_len, a.mtu, kind_txt, up_txt
                    ))
                    .size(10.5)
                    .color(if a.is_proxy {
                        rgb_col(SEMANTIC_DISCONNECTED)
                    } else {
                        rgb_col(tok.text_secondary_rgb)
                    }),
                ]
                .spacing(2),
                iced::widget::space::horizontal(),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            if !a.is_proxy {
                r = r.push(
                    button(text(s.bind).size(11))
                        .padding([4, 8])
                        .style(pill_btn(a.is_selected, rgb_col(SEMANTIC_CONNECTED), tok))
                        .on_press(Message::SelectBindAdapter(a.ipv4.clone())),
                );
            }
            let card = container(r).width(Fill).padding([7, 9]).style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                border: Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.07),
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..Default::default()
            });
            adapter_list = adapter_list.push(mouse_area(card).on_right_press(
                Message::OpenContextMenu(ContextMenuTarget::Adapter {
                    name: a.raw_name.clone(),
                    ipv4: a.ipv4.clone(),
                    is_proxy: a.is_proxy,
                }),
            ));
        }

        let mut diag_col = column![].spacing(4);
        for line in &self.route_diag_lines {
            diag_col = diag_col.push(
                text(line)
                    .size(11)
                    .color(if self.route_has_hijack {
                        rgb_col(SEMANTIC_WARNING)
                    } else {
                        rgb_col(tok.text_secondary_rgb)
                    }),
            );
        }

        let locale = self.ui_state.language.resolve();
        let mk_preset_row = |slice: &[wireloom_ui_common::AccentPreset]| {
            let mut r = row![].spacing(6).align_y(Alignment::Center);
            for pr in slice {
                let p_tok = ThemeTokens::from_hex(pr.hex);
                let col = Color::from_rgb8(p_tok.r, p_tok.g, p_tok.b);
                let active = self.ui_state.accent_color.eq_ignore_ascii_case(pr.hex);
                let lbl = if locale == Locale::ZhHans {
                    format!("● {}", pr.name_zh)
                } else {
                    format!("● {}", pr.name_en)
                };
                r = r.push(
                    button(text(lbl).size(11.5))
                        .padding([5, 10])
                        .style(pill_btn(active, col, tok))
                        .on_press(Message::SetAccentColor(pr.hex.to_string())),
                );
            }
            r
        };
        let split_at = ACCENT_PRESETS.len().min(4);
        let accent_presets_col = column![
            mk_preset_row(&ACCENT_PRESETS[..split_at]),
            mk_preset_row(&ACCENT_PRESETS[split_at..]),
        ]
        .spacing(6);

        let accent_custom_row = row![
            text_input(s.accent_custom_placeholder, &self.accent_input)
                .on_input(Message::AccentInputChanged)
                .on_submit(Message::ApplyAccentInput)
                .width(Length::Fixed(150.0))
                .size(12)
                .style(iced_input_style(tok)),
            button(text(s.accent_apply).size(11.5))
                .padding([5, 10])
                .style(iced_primary_btn(tok))
                .on_press(Message::ApplyAccentInput),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let self_av_seed = if self.self_node_id.is_empty() {
            self.local_display_name.clone()
        } else {
            encode_hex(&self.self_node_id)
        };
        let self_av_bg = avatar_bg_rgb(&self_av_seed);
        let self_av_fg = avatar_fg_rgb(&self_av_seed);
        let self_avatar_preview: Element<'_, Message> = if let Some((_, handle)) = self.avatar_handles.get(&self.self_node_id) {
            iced_image(handle.clone())
                .width(Length::Fixed(44.0))
                .height(Length::Fixed(44.0))
                .content_fit(ContentFit::Cover)
                .border_radius(22.0)
                .into()
        } else {
            container(
                text(sender_initial(&self.local_display_name))
                    .size(18)
                    .color(rgb_col(self_av_fg))
                    .align_x(iced::alignment::Horizontal::Center)
                    .align_y(iced::alignment::Vertical::Center),
            )
            .width(Length::Fixed(44.0))
            .height(Length::Fixed(44.0))
            .center_x(Length::Fixed(44.0))
            .center_y(Length::Fixed(44.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(self_av_bg))),
                border: Border {
                    radius: 22.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            })
            .into()
        };
        let avatar_row = row![
            self_avatar_preview,
            button(text(s.upload_avatar).size(11.5))
                .padding([5, 10])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::PickAvatarImage),
            button(text(s.reset_avatar).size(11.5))
                .padding([5, 10])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::ResetAvatar),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let core_ver = self.connected_version.as_deref().unwrap_or(s.offline);
        let content = column![
            text(s.settings_header).size(16).color(rgb_col(tok.text_primary_rgb)),
            rule::horizontal(1),
            text(s.display_name_label).size(12.5).color(rgb_col(tok.text_primary_rgb)),
            row![
                name_input,
                button(text(s.save_display_name).size(11.5))
                    .padding([5, 10])
                    .style(iced_primary_btn(tok))
                    .on_press(Message::SaveDisplayName),
            ]
            .spacing(6),
            avatar_row,
            rule::horizontal(1),
            text(s.accent_color_header).size(12.5).color(rgb_col(tok.text_primary_rgb)),
            accent_presets_col,
            accent_custom_row,
            rule::horizontal(1),
            text(s.language_label).size(12.5).color(rgb_col(tok.text_primary_rgb)),
            lang_row,
            text(s.settings_notifications_note)
                .size(11)
                .color(rgb_col(tok.text_secondary_rgb)),
            text(s.settings_shortcuts_note)
                .size(11)
                .color(rgb_col(tok.text_secondary_rgb)),
            rule::horizontal(1),
            row![
                text(s.network_header).size(13).color(rgb_col(tok.text_primary_rgb)),
                iced::widget::space::horizontal(),
                button(text(s.auto_bind).size(11))
                    .padding([4, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::SelectBindAdapter(String::new())),
                button(text(s.update_endpoints).size(11))
                    .padding([4, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::OpenPrompt(PromptKind::UpdateEndpoints)),
                button(text(s.refresh).size(11))
                    .padding([4, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::RefreshAdapters),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            adapter_list,
            rule::horizontal(1),
            row![
                text(s.route_diag_header).size(13).color(rgb_col(tok.text_primary_rgb)),
                iced::widget::space::horizontal(),
                button(text(s.diagnose_routes).size(11))
                    .padding([4, 10])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::DiagnoseRoutes),
                if !self.route_diag_json.is_empty() {
                    button(text(s.copy_snippet).size(11))
                        .padding([4, 8])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::CopyText(self.route_diag_json.clone(), true))
                } else {
                    button(text("").size(1)).padding(0).style(iced_ghost_btn(false, tok))
                },
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            diag_col,
            rule::horizontal(1),
            row![
                text(s.version_header).size(13).color(rgb_col(tok.text_primary_rgb)),
                iced::widget::space::horizontal(),
                button(text(s.about_copy_version).size(11))
                    .padding([4, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::CopyVersionInfo),
                button(text(s.reset_layout).size(11))
                    .padding([4, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::ResetLayout),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(format!(
                "{}: v{UI_BUILD_VERSION} ({UI_GIT_SHA})  ·  {}: v{core_ver}",
                s.gui_version_label, s.core_version_label
            ))
            .size(11.5)
            .color(rgb_col(tok.text_secondary_rgb)),
        ]
        .spacing(8)
        .padding(12);

        container(scrollable(content).width(Fill).height(Fill))
            .width(Fill)
            .height(Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
                ..Default::default()
            })
            .into()
    }

    fn view_right_inspector<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let accent = self.accent_color();
        // Right Inspector Drawer: Voice fine-tuning, Per-Peer Mix, Screen params.
        // ZERO duplicate P0 buttons (those live exclusively in bottom_bar)!
        let ptt_hold = mouse_area(
            container(
                text(format!("🎙 {}", s.ptt_hold))
                    .size(11.5)
                    .color(Color::WHITE),
            )
            .width(Fill)
            .center_x(Fill)
            .padding([6, 10])
            .style(move |_| container::Style {
                background: Some(Background::Color(if self.voice_ptt_pressed {
                    rgb_col(SEMANTIC_CONNECTED)
                } else {
                    rgb_col(tok.bg_l3_rgb)
                })),
                border: Border {
                    color: if self.voice_ptt_pressed {
                        rgb_col(SEMANTIC_CONNECTED)
                    } else {
                        Color::from_rgba(1.0, 1.0, 1.0, 0.12)
                    },
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..Default::default()
            }),
        )
        .on_press(Message::SetVoicePttPressed(true))
        .on_release(Message::SetVoicePttPressed(false))
        .on_exit(Message::SetVoicePttPressed(false));

        let q_row1 = row![
            self.quality_btn("voip_32k", "32k"),
            self.quality_btn("voip_64k", "64k"),
            self.quality_btn("music_128k", "128k"),
            self.quality_btn("music_256k", "256k"),
        ]
        .spacing(4);
        let q_row2 = row![
            self.quality_btn("studio_510k", "510k"),
            self.quality_btn("pcm_16", "PCM16"),
            self.quality_btn("pcm_24", "PCM24"),
        ]
        .spacing(4);

        let mut mix_col = column![].spacing(5);
        let remote_peers: Vec<&PeerView> = self.peers.iter().filter(|p| !p.is_self).collect();
        if remote_peers.is_empty() {
            mix_col = mix_col.push(
                text(s.peer_mix_empty)
                    .size(11)
                    .color(rgb_col(tok.text_secondary_rgb)),
            );
        } else {
            for p in remote_peers {
                let (vol, muted) = self.peer_mix.get(&p.node_id).copied().unwrap_or((1.0, false));
                let nid = p.node_id.clone();
                mix_col = mix_col.push(
                    row![
                        text(truncate_chars(&p.display_name, 14))
                            .size(11)
                            .color(rgb_col(tok.text_primary_rgb)),
                        iced::widget::space::horizontal(),
                        button(text("-").size(10))
                            .padding([2, 6])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::SetPeerMix {
                                node_id: nid.clone(),
                                volume: (vol - 0.1).max(0.0),
                                muted,
                            }),
                        text(format!("{:.0}%", vol * 100.0))
                            .size(10.5)
                            .color(rgb_col(tok.text_secondary_rgb)),
                        button(text("+").size(10))
                            .padding([2, 6])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::SetPeerMix {
                                node_id: nid.clone(),
                                volume: (vol + 0.1).min(2.0),
                                muted,
                            }),
                        button(text(if muted { s.unmute } else { s.mute }).size(10))
                            .padding([2, 6])
                            .style(pill_btn(muted, rgb_col(SEMANTIC_DISCONNECTED), tok))
                            .on_press(Message::SetPeerMix {
                                node_id: nid,
                                volume: vol,
                                muted: !muted,
                            }),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                );
            }
        }

        let target_label = self
            .media_target_label
            .as_deref()
            .unwrap_or(s.target_all_peers);
        let screen_status = if self.screen_sharing {
            s.screen_sharing
        } else if self.screen_watching {
            s.screen_watching
        } else {
            s.screen_idle
        };

        let body = column![
            text(s.voice_header).size(12.5).color(rgb_col(tok.text_primary_rgb)),
            text(format!(
                "{}: {}  ·  {}: {}",
                s.voice_state_prefix,
                if self.voice_active { s.voice_in_room } else { s.voice_off },
                s.mic_prefix,
                if self.voice_muted { s.mic_muted } else { s.mic_live }
            ))
            .size(11)
            .color(rgb_col(tok.text_secondary_rgb)),
            row![
                button(text(format!("{}: {}", s.ptt_mode, if self.voice_ptt_mode { "ON" } else { "OFF" })).size(11))
                    .padding([4, 8])
                    .style(pill_btn(self.voice_ptt_mode, accent, tok))
                    .on_press(Message::VoiceAction("set_ptt_mode".into())),
            ]
            .spacing(6),
            ptt_hold,
            row![
                text(format!("{}: {:.0}%", s.master_volume, self.voice_master_vol * 100.0))
                    .size(11)
                    .color(rgb_col(tok.text_primary_rgb)),
                iced::widget::space::horizontal(),
                button(text("-10%").size(10))
                    .padding([2, 6])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::SetVoiceMasterVol(self.voice_master_vol - 0.1)),
                button(text("+10%").size(10))
                    .padding([2, 6])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::SetVoiceMasterVol(self.voice_master_vol + 0.1)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            row![
                text(format!("{}: {:.0} dB", s.vad_threshold, self.voice_vad_db))
                    .size(11)
                    .color(rgb_col(tok.text_primary_rgb)),
                iced::widget::space::horizontal(),
                button(text("-5").size(10))
                    .padding([2, 6])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::SetVoiceVad(self.voice_vad_db - 5.0)),
                button(text("+5").size(10))
                    .padding([2, 6])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::SetVoiceVad(self.voice_vad_db + 5.0)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            text(s.voice_quality).size(11).color(rgb_col(tok.text_secondary_rgb)),
            q_row1,
            q_row2,
            rule::horizontal(1),
            text(s.peer_mix_header).size(12).color(rgb_col(tok.text_primary_rgb)),
            mix_col,
            rule::horizontal(1),
            text(s.screen_header).size(12.5).color(rgb_col(tok.text_primary_rgb)),
            text(format!(
                "{screen_status} · {} · MTU {} · ZC {}",
                if self.screen_codec.is_empty() { "-" } else { self.screen_codec.as_str() },
                self.screen_mtu,
                if self.screen_zero_copy { "ON" } else { "OFF" }
            ))
            .size(10.5)
            .color(rgb_col(tok.text_secondary_rgb)),
            row![
                text(format!("{}: {}", s.target_prefix, truncate_chars(target_label, 18)))
                    .size(11)
                    .color(rgb_col(tok.text_primary_rgb)),
                iced::widget::space::horizontal(),
                button(text(s.switch_target).size(10.5))
                    .padding([3, 7])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::CycleMediaTarget),
            ]
            .align_y(Alignment::Center),
            row![
                text(s.bitrate_label).size(11).color(rgb_col(tok.text_secondary_rgb)),
                self.bitrate_btn(20),
                self.bitrate_btn(35),
                self.bitrate_btn(50),
                self.bitrate_btn(80),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            row![
                text(s.fps_label).size(11).color(rgb_col(tok.text_secondary_rgb)),
                self.fps_btn(30),
                self.fps_btn(60),
                self.fps_btn(120),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            button(text(s.request_pli).size(11))
                .width(Fill)
                .padding([5, 8])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::ScreenShareAction("pli".into())),
        ]
        .spacing(7)
        .padding(10);

        container(scrollable(body).height(Fill))
            .width(Length::Fixed(self.ui_state.right_pane_width))
            .height(Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
                ..Default::default()
            })
            .into()
    }

    fn quality_btn<'a>(&'a self, id: &'static str, lbl: &'static str) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        button(text(lbl).size(10))
            .padding([3, 6])
            .style(pill_btn(self.voice_quality == id, self.accent_color(), tok))
            .on_press(Message::SetVoiceQuality(id.into()))
            .into()
    }

    fn bitrate_btn<'a>(&'a self, mbps: u32) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        button(text(format!("{mbps}M")).size(10))
            .padding([3, 6])
            .style(pill_btn(self.share_bitrate_mbps == mbps, self.accent_color(), tok))
            .on_press(Message::SetBitrate(mbps))
            .into()
    }

    fn fps_btn<'a>(&'a self, fps: u32) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        button(text(format!("{fps}")).size(10))
            .padding([3, 6])
            .style(pill_btn(self.share_fps == fps, self.accent_color(), tok))
            .on_press(Message::SetFps(fps))
            .into()
    }

    fn view_games_workspace<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let accent = self.accent_color();
        let st = &self.game_state;
        let is_gomoku = st.active_game == "gomoku";
        let narrow = self.logical_size.width < 1120.0;
        let show_right_chat = !narrow && self.game_chat_open;

        // 1. Compact Top Control Bar (Obsidian L1 surface)
        let game_switch = row![
            button(text(s.game_xiangqi).size(11.5))
                .padding([4, 9])
                .style(pill_btn(!is_gomoku, accent, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "select_game".into(),
                    game_id: "xiangqi".into(),
                    ..Default::default()
                })),
            button(text(s.game_gomoku).size(11.5))
                .padding([4, 9])
                .style(pill_btn(is_gomoku, accent, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "select_game".into(),
                    game_id: "gomoku".into(),
                    ..Default::default()
                })),
        ]
        .spacing(4);

        let mode_btns = row![
            button(text(s.game_mode_ai).size(11))
                .padding([4, 8])
                .style(pill_btn(st.play_mode == 0, accent, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "set_mode".into(),
                    int_arg: 0,
                    ..Default::default()
                })),
            button(text(s.game_mode_local).size(11))
                .padding([4, 8])
                .style(pill_btn(st.play_mode == 1, accent, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "set_mode".into(),
                    int_arg: 1,
                    ..Default::default()
                })),
            button(text(s.game_mode_online).size(11))
                .padding([4, 8])
                .style(pill_btn(st.play_mode == 2, accent, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "set_mode".into(),
                    int_arg: 2,
                    ..Default::default()
                })),
        ]
        .spacing(3);

        let variant_btns: Element<'a, Message> = if is_gomoku {
            row![
                button(text(s.gm_variant_freestyle).size(11))
                    .padding([4, 8])
                    .style(pill_btn(st.variant == 0, accent, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_variant".into(),
                        int_arg: 0,
                        ..Default::default()
                    })),
                button(text(s.gm_variant_renju).size(11))
                    .padding([4, 8])
                    .style(pill_btn(st.variant == 1, accent, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_variant".into(),
                        int_arg: 1,
                        ..Default::default()
                    })),
            ]
            .spacing(3)
            .into()
        } else {
            row![
                button(text(s.xq_variant_normal).size(11))
                    .padding([4, 7])
                    .style(pill_btn(st.variant == 0, accent, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_variant".into(),
                        int_arg: 0,
                        ..Default::default()
                    })),
                button(text(s.xq_variant_semiblind).size(11))
                    .padding([4, 7])
                    .style(pill_btn(st.variant == 1, accent, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_variant".into(),
                        int_arg: 1,
                        ..Default::default()
                    })),
                button(text(s.xq_variant_fullblind).size(11))
                    .padding([4, 7])
                    .style(pill_btn(st.variant == 2, accent, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_variant".into(),
                        int_arg: 2,
                        ..Default::default()
                    })),
            ]
            .spacing(3)
            .into()
        };

        let side_label = if is_gomoku {
            if st.human_side >= 0 { s.game_side_black } else { s.game_side_white }
        } else if st.human_side >= 0 {
            s.game_side_red
        } else {
            s.game_side_black
        };

        let turn_pill_txt = if st.is_over {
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
        let turn_col = if st.is_over || st.in_check || st.self_exposed {
            rgb_col(SEMANTIC_WARNING)
        } else {
            rgb_col(tok.accent_text_rgb)
        };

        let top_controls = container(
            row![
                game_switch,
                mode_btns,
                variant_btns,
                button(text(side_label).size(11))
                    .padding([4, 7])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_human_side".into(),
                        int_arg: if st.human_side >= 0 { -1 } else { 1 },
                        ..Default::default()
                    })),
                row![
                    button(text("-").size(11))
                        .padding([3, 6])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::GameAction(ipc::GameActionRequest {
                            action: "set_ai_level".into(),
                            int_arg: (st.ai_level - 1).max(1),
                            ..Default::default()
                        })),
                    text(format!("Lv.{}", st.ai_level))
                        .size(11)
                        .color(rgb_col(tok.text_primary_rgb)),
                    button(text("+").size(11))
                        .padding([3, 6])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::GameAction(ipc::GameActionRequest {
                            action: "set_ai_level".into(),
                            int_arg: (st.ai_level + 1).min(10),
                            ..Default::default()
                        })),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
                button(text(s.game_auto_assist).size(11))
                    .padding([4, 7])
                    .style(pill_btn(st.auto_assist && st.assist_allowed, accent, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "set_auto_assist".into(),
                        bool_arg: !st.auto_assist,
                        ..Default::default()
                    })),
                iced::widget::space::horizontal(),
                container(text(turn_pill_txt).size(11).color(turn_col))
                    .padding([3, 8])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                        border: Border { radius: 999.0.into(), ..Default::default() },
                        ..Default::default()
                    }),
                button(text(s.game_toggle_panel).size(11))
                    .padding([4, 7])
                    .style(iced_neutral_btn(self.game_panel_open, tok))
                    .on_press(Message::GameTogglePanel),
                button(text(s.game_toggle_chat).size(11))
                    .padding([4, 7])
                    .style(iced_neutral_btn(self.game_chat_open, tok))
                    .on_press(Message::GameToggleChat),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Fill)
        .padding([6, 10])
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
            ..Default::default()
        });

        let mut stage_col = column![top_controls].spacing(6).width(Fill).height(Fill);

        if st.play_mode == 2 || !st.channel_rooms.is_empty() {
            let tgt_lbl = self
                .game_target_peer
                .as_ref()
                .map(|(_, n)| n.as_str())
                .unwrap_or(s.game_online_all_channel);
            let mut online_row = row![
                button(text(format!("🎯 {tgt_lbl}")).size(11))
                    .padding([3, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::GameCycleTargetPeer),
                button(text(s.game_online_invite).size(11))
                    .padding([3, 9])
                    .style(iced_primary_btn(tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "create_online_room".into(),
                        int_arg: st.human_side,
                        target_node_id: self
                            .game_target_peer
                            .as_ref()
                            .map(|(id, _)| id.clone())
                            .unwrap_or_default(),
                        ..Default::default()
                    })),
                button(text(s.game_send_to_chat).size(11))
                    .padding([3, 8])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::GameAction(ipc::GameActionRequest {
                        action: "send_summary_to_chat".into(),
                        ..Default::default()
                    })),
            ]
            .spacing(5)
            .align_y(Alignment::Center);

            if !st.active_room_id.is_empty() {
                online_row = online_row.push(
                    button(text(s.game_online_leave).size(11))
                        .padding([3, 8])
                        .style(iced_ghost_btn(true, tok))
                        .on_press(Message::GameAction(ipc::GameActionRequest {
                            action: "leave_online_room".into(),
                            text_arg: st.active_room_id.clone(),
                            ..Default::default()
                        })),
                );
            }

            for rm in st.channel_rooms.iter().take(4) {
                let is_cur = rm.room_id == st.active_room_id;
                let rid_play = rm.room_id.clone();
                let rid_watch = rm.room_id.clone();
                let tag = format!(
                    "{} ({} vs {} · {})",
                    if rm.game_id == "gomoku" { "五子棋" } else { "象棋" },
                    if rm.first_player_name.is_empty() { "?" } else { &rm.first_player_name },
                    if rm.second_player_name.is_empty() { "?" } else { &rm.second_player_name },
                    rm.status_text
                );
                online_row = online_row.push(
                    container(
                        row![
                            text(tag).size(10.5).color(rgb_col(tok.text_primary_rgb)),
                            button(text(s.game_online_join).size(10))
                                .padding([2, 6])
                                .style(pill_btn(is_cur && rm.your_role > 0, accent, tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "join_online_room".into(),
                                    text_arg: rid_play,
                                    int_arg: 1,
                                    ..Default::default()
                                })),
                            button(text(s.game_online_spectate).size(10))
                                .padding([2, 6])
                                .style(iced_neutral_btn(false, tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "join_online_room".into(),
                                    text_arg: rid_watch,
                                    int_arg: 0,
                                    ..Default::default()
                                })),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .padding([3, 7])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                        border: Border { radius: 6.0.into(), ..Default::default() },
                        ..Default::default()
                    }),
                );
            }

            stage_col = stage_col.push(
                container(online_row)
                    .width(Fill)
                    .padding([4, 10])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
                        ..Default::default()
                    }),
            );
        }

        let my_side = if st.your_role == 1 {
            1
        } else if st.your_role == 2 {
            -1
        } else {
            0
        };
        if my_side != 0 && st.pending_undo_from != 0 && st.pending_undo_from != my_side {
            stage_col = stage_col.push(
                container(
                    row![
                        text("对方请求悔棋").size(11.5).color(rgb_col(SEMANTIC_WARNING)),
                        iced::widget::space::horizontal(),
                        button(text(s.game_accept).size(11))
                            .padding([3, 9])
                            .style(iced_primary_btn(tok))
                            .on_press(Message::GameAction(ipc::GameActionRequest {
                                action: "respond_undo".into(),
                                bool_arg: true,
                                ..Default::default()
                            })),
                        button(text(s.game_decline).size(11))
                            .padding([3, 9])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::GameAction(ipc::GameActionRequest {
                                action: "respond_undo".into(),
                                bool_arg: false,
                                ..Default::default()
                            })),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .padding([5, 10])
                .style(move |_| container::Style {
                    background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                    ..Default::default()
                }),
            );
        }
        if my_side != 0 && st.pending_draw_from != 0 && st.pending_draw_from != my_side {
            stage_col = stage_col.push(
                container(
                    row![
                        text("对方提议和棋").size(11.5).color(rgb_col(SEMANTIC_WARNING)),
                        iced::widget::space::horizontal(),
                        button(text(s.game_accept).size(11))
                            .padding([3, 9])
                            .style(iced_primary_btn(tok))
                            .on_press(Message::GameAction(ipc::GameActionRequest {
                                action: "respond_draw".into(),
                                bool_arg: true,
                                ..Default::default()
                            })),
                        button(text(s.game_decline).size(11))
                            .padding([3, 9])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::GameAction(ipc::GameActionRequest {
                                action: "respond_draw".into(),
                                bool_arg: false,
                                ..Default::default()
                            })),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .padding([5, 10])
                .style(move |_| container::Style {
                    background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                    ..Default::default()
                }),
            );
        }

        let (top_info, bot_info) = if is_gomoku {
            let b_str = format!("● {} ({})", st.first_player_name, st.gomoku_black_count);
            let w_str = format!("○ {} ({})", st.second_player_name, st.gomoku_white_count);
            if st.flipped { (b_str, w_str) } else { (w_str, b_str) }
        } else {
            let r_str = format!(
                "红方 {} · 明 {} / 暗 {}",
                st.first_player_name, st.xiangqi_red_revealed, st.xiangqi_red_hidden
            );
            let b_str = format!(
                "黑方 {} · 明 {} / 暗 {}",
                st.second_player_name, st.xiangqi_black_revealed, st.xiangqi_black_hidden
            );
            if st.flipped { (r_str, b_str) } else { (b_str, r_str) }
        };

        let board_el = games_view::game_board_widget(st, self.game_selected_sq, tok.accent_rgb)
            .map(Message::GameBoardEvt);

        let action_bar = row![
            text(bot_info).size(11.5).color(rgb_col(tok.text_primary_rgb)),
            iced::widget::space::horizontal(),
            button(text(s.game_new).size(11))
                .padding([4, 8])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "new_game".into(),
                    ..Default::default()
                })),
            button(text(s.game_flip).size(11))
                .padding([4, 8])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "flip_board".into(),
                    ..Default::default()
                })),
            button(text(s.game_undo).size(11))
                .padding([4, 8])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "undo".into(),
                    ..Default::default()
                })),
            button(text(s.game_hint).size(11))
                .padding([4, 9])
                .style(if st.assist_allowed {
                    Box::new(iced_primary_btn(tok)) as Box<dyn Fn(&Theme, button::Status) -> button::Style>
                } else {
                    Box::new(iced_neutral_btn(false, tok))
                })
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "request_hint".into(),
                    ..Default::default()
                })),
            button(text(s.game_save).size(11))
                .padding([4, 8])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "save_game".into(),
                    ..Default::default()
                })),
            button(text(s.game_draw).size(11))
                .padding([4, 8])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "offer_draw".into(),
                    ..Default::default()
                })),
            button(text(s.game_resign).size(11))
                .padding([4, 8])
                .style(iced_ghost_btn(true, tok))
                .on_press(Message::GameAction(ipc::GameActionRequest {
                    action: "resign".into(),
                    ..Default::default()
                })),
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        let board_col = container(
            column![
                row![
                    text(top_info).size(11.5).color(rgb_col(tok.text_secondary_rgb)),
                    iced::widget::space::horizontal(),
                    text(&st.notice).size(11).color(rgb_col(SEMANTIC_WARNING)),
                ]
                .align_y(Alignment::Center),
                container(board_el).width(Fill).height(Fill),
                action_bar,
            ]
            .spacing(6)
            .width(Fill)
            .height(Fill),
        )
        .width(Fill)
        .height(Fill)
        .padding([6, 10]);

        let mut play_row = row![board_col].spacing(0).width(Fill).height(Fill);

        if self.game_panel_open {
            let mut tab_bar = row![
                button(text(s.game_tab_assist).size(10.5))
                    .padding([4, 7])
                    .style(pill_btn(self.game_panel_tab == GamesPanelTab::Assist, accent, tok))
                    .on_press(Message::GameSelectTab(GamesPanelTab::Assist)),
                button(text(s.game_tab_moves).size(10.5))
                    .padding([4, 7])
                    .style(pill_btn(self.game_panel_tab == GamesPanelTab::Moves, accent, tok))
                    .on_press(Message::GameSelectTab(GamesPanelTab::Moves)),
                button(text(s.game_tab_review).size(10.5))
                    .padding([4, 7])
                    .style(pill_btn(self.game_panel_tab == GamesPanelTab::Review, accent, tok))
                    .on_press(Message::GameSelectTab(GamesPanelTab::Review)),
                button(text(s.game_tab_saves).size(10.5))
                    .padding([4, 7])
                    .style(pill_btn(self.game_panel_tab == GamesPanelTab::Saves, accent, tok))
                    .on_press(Message::GameSelectTab(GamesPanelTab::Saves)),
            ]
            .spacing(3);
            if narrow {
                tab_bar = tab_bar.push(
                    button(text(s.game_tab_chat).size(10.5))
                        .padding([4, 7])
                        .style(pill_btn(self.game_panel_tab == GamesPanelTab::Chat, accent, tok))
                        .on_press(Message::GameSelectTab(GamesPanelTab::Chat)),
                );
            }

            let tab_body: Element<'a, Message> = match self.game_panel_tab {
                GamesPanelTab::Chat if narrow => self.view_chat_pane(s),
                GamesPanelTab::Assist => {
                    let mut col = column![].spacing(8).width(Fill);
                    if !st.assist_allowed {
                        col = col.push(
                            text(s.game_anti_cheat_locked)
                                .size(11.5)
                                .color(rgb_col(SEMANTIC_WARNING)),
                        );
                    } else {
                        let wr_pct = (st.first_win_rate.clamp(0.0, 1.0) * 100.0).round() as i32;
                        let side1_lbl = if is_gomoku { "黑方胜率" } else { "红方胜率" };
                        col = col.push(
                            row![
                                text(format!("{side1_lbl} {wr_pct}%"))
                                    .size(12)
                                    .color(rgb_col(tok.text_primary_rgb)),
                                iced::widget::space::horizontal(),
                                text(&st.advantage_text)
                                    .size(11.5)
                                    .color(rgb_col(tok.accent_text_rgb)),
                            ]
                            .align_y(Alignment::Center),
                        );
                        let fill_p = (st.first_win_rate.clamp(0.05, 0.95) * 100.0) as u16;
                        col = col.push(
                            container(
                                row![
                                    container(iced::widget::space::horizontal())
                                        .width(Length::FillPortion(fill_p.max(1)))
                                        .height(Length::Fixed(8.0))
                                        .style(move |_| container::Style {
                                            background: Some(Background::Color(if is_gomoku {
                                                Color::from_rgb8(0x27, 0x27, 0x2A)
                                            } else {
                                                Color::from_rgb8(0xB9, 0x1C, 0x1C)
                                            })),
                                            ..Default::default()
                                        }),
                                    container(iced::widget::space::horizontal())
                                        .width(Length::FillPortion((100 - fill_p).max(1)))
                                        .height(Length::Fixed(8.0))
                                        .style(|_| container::Style {
                                            background: Some(Background::Color(Color::from_rgb8(0xA3, 0xA3, 0xA3))),
                                            ..Default::default()
                                        }),
                                ]
                                .spacing(0),
                            )
                            .width(Fill)
                            .style(move |_| container::Style {
                                border: Border { radius: 4.0.into(), ..Default::default() },
                                ..Default::default()
                            }),
                        );
                        col = col.push(
                            text(format!(
                                "辅助 Lv.{} · 深度 {:.1} · 世界 {} · {}ms",
                                st.assist_level, st.eval_depth, st.eval_samples, st.eval_elapsed_ms
                            ))
                            .size(10.5)
                            .color(rgb_col(tok.text_secondary_rgb)),
                        );
                        col = col.push(
                            row![
                                button(text(s.game_hint).size(11))
                                    .padding([4, 9])
                                    .style(iced_primary_btn(tok))
                                    .on_press(Message::GameAction(ipc::GameActionRequest {
                                        action: "request_hint".into(),
                                        ..Default::default()
                                    })),
                                button(text(s.game_play_best).size(11))
                                    .padding([4, 9])
                                    .style(iced_neutral_btn(false, tok))
                                    .on_press(Message::GameAction(ipc::GameActionRequest {
                                        action: "play_best_move".into(),
                                        ..Default::default()
                                    })),
                            ]
                            .spacing(6),
                        );
                        for (idx, c) in st.candidates.iter().take(5).enumerate() {
                            let from_sq = c.from_sq;
                            let to_sq = c.to_sq;
                            col = col.push(
                                button(
                                    row![
                                        text(format!("#{} {}", idx + 1, c.label))
                                            .size(11.5)
                                            .color(rgb_col(tok.text_primary_rgb)),
                                        iced::widget::space::horizontal(),
                                        text(format!("{:.0}%", c.win_rate * 100.0))
                                            .size(11)
                                            .color(rgb_col(tok.accent_text_rgb)),
                                    ]
                                    .align_y(Alignment::Center),
                                )
                                .width(Fill)
                                .padding([5, 8])
                                .style(iced_neutral_btn(idx == 0, tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "make_move".into(),
                                    from_sq,
                                    to_sq,
                                    ..Default::default()
                                })),
                            );
                        }
                        if !st.principal_variation.is_empty() {
                            let pv_line: String = st
                                .principal_variation
                                .iter()
                                .map(|p| {
                                    if p.is_check {
                                        format!("{}⚡", p.label)
                                    } else {
                                        p.label.clone()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(" → ");
                            col = col.push(
                                container(
                                    column![
                                        text("后续推演（盲棋防剧透）")
                                            .size(10.5)
                                            .color(rgb_col(tok.text_secondary_rgb)),
                                        text(pv_line).size(11).color(rgb_col(tok.text_primary_rgb)),
                                    ]
                                    .spacing(3),
                                )
                                .width(Fill)
                                .padding(7)
                                .style(move |_| container::Style {
                                    background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                                    border: Border { radius: 6.0.into(), ..Default::default() },
                                    ..Default::default()
                                }),
                            );
                        }
                    }
                    scrollable(container(col).padding([4, 10]).width(Fill)).height(Fill).into()
                }
                GamesPanelTab::Moves => {
                    let mut col = column![].spacing(4).width(Fill);
                    if st.review_cursor >= 0 {
                        col = col.push(
                            button(text(s.game_live_board).size(11))
                                .padding([4, 8])
                                .style(iced_primary_btn(tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "set_review_cursor".into(),
                                    int_arg: -1,
                                    ..Default::default()
                                })),
                        );
                    }
                    if is_gomoku {
                        if st.gomoku_moves.is_empty() {
                            col = col.push(text(s.game_no_moves).size(11.5).color(rgb_col(tok.text_secondary_rgb)));
                        }
                        for (i, m) in st.gomoku_moves.iter().enumerate() {
                            let ply = (i + 1) as i32;
                            let active = st.review_cursor == ply;
                            col = col.push(
                                button(
                                    text(format!(
                                        "{}. {} {}",
                                        ply,
                                        if m.side > 0 { "●" } else { "○" },
                                        m.coord
                                    ))
                                    .size(11.5),
                                )
                                .width(Fill)
                                .padding([4, 8])
                                .style(iced_neutral_btn(active, tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "set_review_cursor".into(),
                                    int_arg: ply,
                                    ..Default::default()
                                })),
                            );
                        }
                    } else {
                        if st.xiangqi_moves.is_empty() {
                            col = col.push(text(s.game_no_moves).size(11.5).color(rgb_col(tok.text_secondary_rgb)));
                        }
                        for (i, m) in st.xiangqi_moves.iter().enumerate() {
                            let ply = (i + 1) as i32;
                            let active = st.review_cursor == ply;
                            col = col.push(
                                button(
                                    text(format!(
                                        "{}. {} {}",
                                        ply,
                                        if m.side > 0 { "红" } else { "黑" },
                                        m.chinese_notation
                                    ))
                                    .size(11.5),
                                )
                                .width(Fill)
                                .padding([4, 8])
                                .style(iced_neutral_btn(active, tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "set_review_cursor".into(),
                                    int_arg: ply,
                                    ..Default::default()
                                })),
                            );
                        }
                    }
                    scrollable(container(col).padding([4, 10]).width(Fill)).height(Fill).into()
                }
                GamesPanelTab::Review => {
                    let mut col = column![].spacing(7).width(Fill);
                    col = col.push(
                        row![
                            button(
                                text(if st.review_running {
                                    s.game_cancel_review
                                } else {
                                    s.game_start_review
                                })
                                .size(11),
                            )
                            .padding([4, 9])
                            .style(iced_primary_btn(tok))
                            .on_press(Message::GameAction(ipc::GameActionRequest {
                                action: if st.review_running {
                                    "cancel_review"
                                } else {
                                    "start_review"
                                }
                                .into(),
                                ..Default::default()
                            })),
                            if st.review_cursor >= 0 {
                                button(text(s.game_live_board).size(11))
                                    .padding([4, 8])
                                    .style(iced_neutral_btn(false, tok))
                                    .on_press(Message::GameAction(ipc::GameActionRequest {
                                        action: "set_review_cursor".into(),
                                        int_arg: -1,
                                        ..Default::default()
                                    }))
                            } else {
                                button(text("").size(1)).width(Length::Fixed(0.0)).padding(0)
                            },
                        ]
                        .spacing(6),
                    );
                    if st.review_running {
                        col = col.push(
                            text(format!(
                                "分析进度：{}/{}",
                                st.review_done_plies, st.review_total_plies
                            ))
                            .size(11)
                            .color(rgb_col(tok.accent_text_rgb)),
                        );
                    }
                    let curve = st
                        .review_summary
                        .as_ref()
                        .map(|r| r.first_win_rate_curve.as_slice())
                        .unwrap_or(st.win_rate_history.as_slice());
                    col = col.push(
                        games_view::winrate_spark_widget(curve, tok.accent_rgb)
                            .map(|_| Message::CloseOverlays),
                    );
                    if let Some(ref rev) = st.review_summary {
                        col = col.push(
                            text(format!(
                                "准确度 {}% · 好手 {} / 稳健 {} / 缓手 {} / 失误 {}",
                                rev.accuracy_percent,
                                rev.good_count,
                                rev.ok_count,
                                rev.inaccuracy_count,
                                rev.blunder_count
                            ))
                            .size(11)
                            .color(rgb_col(tok.text_primary_rgb)),
                        );
                        for p in &rev.plies {
                            let (badge, bcol) =
                                wireloom_ui_common::games_ui::move_grade_badge(p.grade);
                            let ply = p.ply_index;
                            col = col.push(
                                button(
                                    row![
                                        text(format!("{}. {}", ply, p.move_label))
                                            .size(11)
                                            .color(rgb_col(tok.text_primary_rgb)),
                                        iced::widget::space::horizontal(),
                                        text(badge).size(10.5).color(rgb_col(bcol)),
                                    ]
                                    .align_y(Alignment::Center),
                                )
                                .width(Fill)
                                .padding([4, 7])
                                .style(iced_neutral_btn(st.review_cursor == ply, tok))
                                .on_press(Message::GameAction(ipc::GameActionRequest {
                                    action: "set_review_cursor".into(),
                                    int_arg: ply,
                                    ..Default::default()
                                })),
                            );
                        }
                    }
                    scrollable(container(col).padding([4, 10]).width(Fill)).height(Fill).into()
                }
                GamesPanelTab::Saves => {
                    let mut col = column![].spacing(6).width(Fill);
                    col = col.push(
                        button(text(s.game_save).size(11))
                            .width(Fill)
                            .padding([5, 9])
                            .style(iced_primary_btn(tok))
                            .on_press(Message::GameAction(ipc::GameActionRequest {
                                action: "save_game".into(),
                                ..Default::default()
                            })),
                    );
                    if st.saves.is_empty() {
                        col = col.push(text(s.game_no_saves).size(11.5).color(rgb_col(tok.text_secondary_rgb)));
                    }
                    for sv in &st.saves {
                        let id_load = sv.id.clone();
                        let id_del = sv.id.clone();
                        col = col.push(
                            container(
                                row![
                                    column![
                                        text(&sv.title).size(11.5).color(rgb_col(tok.text_primary_rgb)),
                                        text(format!("Lv.{} · {}步", sv.ai_level, sv.move_count))
                                            .size(10)
                                            .color(rgb_col(tok.text_secondary_rgb)),
                                    ]
                                    .spacing(2),
                                    iced::widget::space::horizontal(),
                                    button(text(s.game_load).size(10.5))
                                        .padding([3, 7])
                                        .style(iced_neutral_btn(false, tok))
                                        .on_press(Message::GameAction(ipc::GameActionRequest {
                                            action: "load_save".into(),
                                            text_arg: id_load,
                                            ..Default::default()
                                        })),
                                    button(text(s.delete).size(10.5))
                                        .padding([3, 7])
                                        .style(iced_ghost_btn(true, tok))
                                        .on_press(Message::GameAction(ipc::GameActionRequest {
                                            action: "delete_save".into(),
                                            text_arg: id_del,
                                            ..Default::default()
                                        })),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .width(Fill)
                            .padding([6, 8])
                            .style(move |_| container::Style {
                                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                                border: Border { radius: 6.0.into(), ..Default::default() },
                                ..Default::default()
                            }),
                        );
                    }
                    scrollable(container(col).padding([4, 10]).width(Fill)).height(Fill).into()
                }
                GamesPanelTab::Chat => self.view_chat_pane(s),
            };

            let side_panel = container(
                column![
                    container(tab_bar).padding([6, 8]).width(Fill),
                    tab_body,
                ]
                .spacing(2)
                .width(Fill)
                .height(Fill),
            )
            .width(Length::Fixed(285.0))
            .height(Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l1_rgb))),
                ..Default::default()
            });

            play_row = play_row.push(side_panel);
        }

        stage_col = stage_col.push(play_row);

        let left_stage = container(stage_col)
            .width(Fill)
            .height(Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
                ..Default::default()
            });

        if show_right_chat {
            row![
                left_stage,
                container(self.view_chat_pane(s))
                    .width(Length::Fixed(330.0))
                    .height(Fill),
            ]
            .spacing(0)
            .width(Fill)
            .height(Fill)
            .into()
        } else {
            left_stage.into()
        }
    }

    fn view_forza_workspace<'a>(&'a self, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let accent = self.accent_color();
        let panel_btn = |lbl: &'static str, mode: ForzaPanelMode| {
            button(text(lbl).size(10.5))
                .padding([3, 7])
                .style(pill_btn(self.forza.panel_mode == mode, accent, tok))
                .on_press(Message::ForzaSetPanelMode(mode))
        };

        let toolbar = container(
            row![
                button(
                    text(if self.forza.udp_listening {
                        s.forza_udp_stop
                    } else {
                        s.forza_udp_start
                    })
                    .size(11),
                )
                .padding([4, 8])
                .style(pill_btn(self.forza.udp_listening, rgb_col(SEMANTIC_CONNECTED), tok))
                .on_press(Message::ForzaCmd(
                    if self.forza.udp_listening {
                        "stop_udp".into()
                    } else {
                        "start_udp".into()
                    },
                    self.forza.demo_hz,
                )),
                button(
                    text(if self.forza.auto_reset_enabled {
                        format!("● {}", s.forza_auto_reset)
                    } else {
                        s.forza_auto_reset.to_string()
                    })
                    .size(11),
                )
                .padding([4, 8])
                .style(pill_btn(
                    self.forza.auto_reset_enabled,
                    rgb_col(SEMANTIC_CONNECTED),
                    tok,
                ))
                .on_press(Message::ForzaToggleAutoReset),
                button(
                    text(if self.forza.demo_active && !self.forza.demo_dual {
                        s.forza_demo_stop
                    } else {
                        s.forza_demo_single
                    })
                    .size(11),
                )
                .padding([4, 8])
                .style(pill_btn(
                    self.forza.demo_active && !self.forza.demo_dual,
                    accent,
                    tok,
                ))
                .on_press(Message::ForzaCmd(
                    if self.forza.demo_active && !self.forza.demo_dual {
                        "stop_demo".into()
                    } else {
                        "start_demo".into()
                    },
                    self.forza.demo_hz,
                )),
                button(
                    text(if self.forza.demo_active && self.forza.demo_dual {
                        s.forza_demo_stop
                    } else {
                        s.forza_demo_dual
                    })
                    .size(11),
                )
                .padding([4, 8])
                .style(pill_btn(
                    self.forza.demo_active && self.forza.demo_dual,
                    rgb_col(SEMANTIC_WARNING),
                    tok,
                ))
                .on_press(Message::ForzaCmd(
                    if self.forza.demo_active && self.forza.demo_dual {
                        "stop_demo".into()
                    } else {
                        "start_demo_dual".into()
                    },
                    self.forza.demo_hz,
                )),
                button(
                    text(if self.forza.dual_pk_mode {
                        s.forza_dual_pk_view
                    } else {
                        s.forza_single_view
                    })
                    .size(11),
                )
                .padding([4, 8])
                .style(pill_btn(self.forza.dual_pk_mode, rgb_col(SEMANTIC_DISCONNECTED), tok))
                .on_press(Message::ToggleForzaDualPk),
                panel_btn(s.forza_panel_split, ForzaPanelMode::Split),
                panel_btn(s.forza_panel_map, ForzaPanelMode::Map),
                panel_btn(s.forza_panel_chart, ForzaPanelMode::Chart),
                panel_btn(s.forza_panel_pro, ForzaPanelMode::Pro),
                iced::widget::space::horizontal(),
                text(if self
                    .forza
                    .auto_reset_hint_until
                    .is_some_and(|u| Instant::now() < u)
                {
                    format!(
                        "{} · {:.0}/{:.0}Hz · {} pkt · {}",
                        self.forza.current_car_badge(),
                        self.forza.rate.draw_hz,
                        self.forza.rate.vsync_hz,
                        self.forza_packets_total,
                        s.forza_auto_reset_triggered
                    )
                } else {
                    format!(
                        "{} · {:.0}/{:.0}Hz · {} pkt",
                        self.forza.current_car_badge(),
                        self.forza.rate.draw_hz,
                        self.forza.rate.vsync_hz,
                        self.forza_packets_total
                    )
                })
                .size(10.5)
                .color(rgb_col(tok.text_secondary_rgb)),
                button(
                    row![
                        text(s.menu_forza).size(11),
                        vec_icon(VectorGlyph::ChevronDown, 10.0, rgb_col(tok.badge_text_rgb)),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .style(iced_neutral_btn(self.open_menu == Some(OpenMenu::Forza), tok))
                .on_press(Message::ToggleMenu(OpenMenu::Forza)),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 8])
        .width(Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l0_rgb))),
            ..Default::default()
        });

        let stage = column![
            toolbar,
            canvas(self.forza.view_program(s, self.theme_tokens())).width(Fill).height(Fill),
        ]
        .width(Fill)
        .height(Fill);

        let ratio = self.ui_state.forza_split_ratio.clamp(0.45, 0.80);
        let f_part = (ratio * 1000.0).round() as u16;
        let c_part = (1000u16).saturating_sub(f_part).max(100);
        let stage_box = container(stage).width(Length::FillPortion(f_part)).height(Fill);
        let chat_box = container(self.view_chat_pane(s))
            .width(Length::FillPortion(c_part))
            .height(Fill);
        let splitter = self.view_v_splitter(SplitterKind::ForzaSplit);

        if self.ui_state.forza_chat_mirrored {
            row![chat_box, splitter, stage_box]
                .spacing(0)
                .width(Fill)
                .height(Fill)
                .into()
        } else {
            row![stage_box, splitter, chat_box]
                .spacing(0)
                .width(Fill)
                .height(Fill)
                .into()
        }
    }

    fn menu_item_btn<'a>(&'a self, label: String, msg: Message, danger: bool) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        button(text(label).size(12))
            .width(Fill)
            .padding([6, 10])
            .style(iced_ghost_btn(danger, tok))
            .on_press(msg)
            .into()
    }

    fn view_menu_overlay<'a>(&'a self, menu: OpenMenu, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let accent = self.accent_color();
        let mut items = column![].spacing(3).width(Length::Fixed(248.0));
        match menu {
            OpenMenu::Cluster => {
                items = items.push(self.menu_item_btn(
                    s.new_invite.to_string(),
                    Message::CreateInvite,
                    false,
                ));
                if !self.last_invite.is_empty() {
                    items = items.push(self.menu_item_btn(
                        s.copy_invite.to_string(),
                        Message::CopyText(self.last_invite.clone(), false),
                        false,
                    ));
                }
                items = items.push(self.menu_item_btn(
                    format!("{}…", s.join),
                    Message::OpenPrompt(PromptKind::JoinCluster),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.add_peer.to_string(),
                    Message::OpenPrompt(PromptKind::AddPeer),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.dial.to_string(),
                    Message::ReconnectPeers,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.update_endpoints.to_string(),
                    Message::OpenPrompt(PromptKind::UpdateEndpoints),
                    false,
                ));
                items = items.push(rule::horizontal(1));
                items = items.push(self.menu_item_btn(
                    s.init_cluster.to_string(),
                    Message::RequestDanger(DangerAction::InitCluster),
                    true,
                ));
            }
            OpenMenu::Voice => {
                items = items.push(self.menu_item_btn(
                    format!(
                        "{}: {}",
                        s.ptt_mode,
                        if self.voice_ptt_mode { "ON" } else { "OFF" }
                    ),
                    Message::VoiceAction("set_ptt_mode".into()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.sync_voice_state.to_string(),
                    Message::VoiceAction("status".into()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.toggle_right_pane.to_string(),
                    Message::ToggleRightPane,
                    false,
                ));
            }
            OpenMenu::Screen => {
                items = items.push(self.menu_item_btn(
                    s.share_portal.to_string(),
                    Message::ScreenShareAction("start_share_portal".into()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.share_test.to_string(),
                    Message::ScreenShareAction("start_share_test".into()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.request_pli.to_string(),
                    Message::ScreenShareAction("pli".into()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.switch_target.to_string(),
                    Message::CycleMediaTarget,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.sync_screen_state.to_string(),
                    Message::ScreenShareAction("status".into()),
                    false,
                ));
            }
            OpenMenu::Forza => {
                items = items.push(
                    row![
                        text("Hz:").size(11).color(rgb_col(tok.text_secondary_rgb)),
                        button(text("60").size(10))
                            .padding([2, 6])
                            .style(pill_btn(self.forza.demo_hz == 60, accent, tok))
                            .on_press(Message::ForzaSetDemoHz(60)),
                        button(text("120").size(10))
                            .padding([2, 6])
                            .style(pill_btn(self.forza.demo_hz == 120, accent, tok))
                            .on_press(Message::ForzaSetDemoHz(120)),
                        button(text("144").size(10))
                            .padding([2, 6])
                            .style(pill_btn(self.forza.demo_hz == 144, accent, tok))
                            .on_press(Message::ForzaSetDemoHz(144)),
                        button(text("240").size(10))
                            .padding([2, 6])
                            .style(pill_btn(self.forza.demo_hz == 240, accent, tok))
                            .on_press(Message::ForzaSetDemoHz(240)),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                );
                items = items.push(self.menu_item_btn(
                    format!("{}: {}", s.forza_profile_label, self.forza.game_profile.to_uppercase()),
                    Message::ForzaCycleProfile,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    if self.forza.use_imperial {
                        s.forza_units_imperial.to_string()
                    } else {
                        s.forza_units_metric.to_string()
                    },
                    Message::ForzaToggleUnit,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    if self.forza.recording {
                        s.forza_csv_stop.to_string()
                    } else {
                        s.forza_csv_record.to_string()
                    },
                    Message::ForzaToggleRecord,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    format!(
                        "{}: {}",
                        s.forza_auto_follow,
                        if self.forza.auto_follow { "ON" } else { "OFF" }
                    ),
                    Message::ForzaToggleAutoFollow,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_swap_pk.to_string(),
                    Message::ForzaSwapDrivers,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_drivers_select.to_string(),
                    Message::OpenPrompt(PromptKind::ForzaSelectDrivers),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_edit_car.to_string(),
                    Message::OpenPrompt(PromptKind::ForzaCarName {
                        car_ordinal: self.forza.primary_car_ordinal(),
                    }),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_edit_driver.to_string(),
                    Message::OpenPrompt(PromptKind::ForzaDriverAlias {
                        driver_id: self.forza.primary_driver_id(),
                    }),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    format!("{}…", s.forza_udp_ports_label),
                    Message::OpenPrompt(PromptKind::ForzaUdpPorts),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_hud.to_string(),
                    Message::ForzaLaunchHud,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_hud_config.to_string(),
                    Message::OpenPrompt(PromptKind::ForzaHudOptions),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_send_report.to_string(),
                    Message::ForzaSendReport,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_mirror_chat.to_string(),
                    Message::ToggleForzaMirror,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.forza_sync_state.to_string(),
                    Message::ForzaCmd("get_state".into(), self.forza.demo_hz),
                    false,
                ));
                items = items.push(rule::horizontal(1));
                items = items.push(self.menu_item_btn(
                    s.forza_reset_stats.to_string(),
                    Message::RequestDanger(DangerAction::ResetForza),
                    true,
                ));
            }
            OpenMenu::More => {
                items = items.push(self.menu_item_btn(
                    s.reconnect.to_string(),
                    Message::ReconnectIpc,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.refresh.to_string(),
                    Message::Refresh,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.diagnose_routes.to_string(),
                    Message::DiagnoseRoutes,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.reset_layout.to_string(),
                    Message::ResetLayout,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.about_copy_version.to_string(),
                    Message::CopyVersionInfo,
                    false,
                ));
            }
        }

        let panel = container(scrollable(items).height(Length::Shrink))
            .padding(6)
            .max_height(520.0)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                border: Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.12),
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            });

        let win_w = self.logical_size.width.max(400.0);
        let menu_w = 264.0_f32;
        let anchor_x = self.menu_anchor.x;
        let anchor_y = self.menu_anchor.y;

        let (align_y, pad_top, pad_bottom, pad_left) = match menu {
            OpenMenu::Voice | OpenMenu::Screen => {
                // Anchor directly above the clicked bottom-bar trigger button
                let left = (anchor_x - 36.0).clamp(10.0, (win_w - menu_w - 10.0).max(10.0));
                (iced::alignment::Vertical::Bottom, 0.0, 46.0, left)
            }
            OpenMenu::Forza => {
                // Anchor directly below the Forza controls trigger button
                let left = (anchor_x - menu_w * 0.65).clamp(10.0, (win_w - menu_w - 10.0).max(10.0));
                let top = (anchor_y + 10.0).clamp(48.0, (self.logical_size.height - 260.0).max(48.0));
                (iced::alignment::Vertical::Top, top, 0.0, left)
            }
            _ => {
                // Anchor directly below the clicked top-bar trigger button (Channel / Cluster / More)
                let left = (anchor_x - menu_w * 0.72).clamp(10.0, (win_w - menu_w - 10.0).max(10.0));
                (iced::alignment::Vertical::Top, 46.0, 0.0, left)
            }
        };

        let backdrop = mouse_area(
            container(panel)
                .width(Fill)
                .height(Fill)
                .align_x(iced::alignment::Horizontal::Left)
                .align_y(align_y)
                .padding(iced::Padding {
                    top: pad_top,
                    right: 0.0,
                    bottom: pad_bottom,
                    left: pad_left,
                }),
        )
        .on_press(Message::CloseOverlays);
        backdrop.into()
    }

    fn view_context_menu_overlay<'a>(
        &'a self,
        ctx: &ContextMenuTarget,
        s: &'static Strings,
    ) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let mut items = column![].spacing(3).width(Length::Fixed(236.0));
        match ctx {
            ContextMenuTarget::Channel { channel_id, name } => {
                let is_default = channel_id == "general";
                items = items.push(self.menu_item_btn(
                    s.load_older_messages.to_string(),
                    Message::LoadOlderForChannel(channel_id.clone()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.refresh.to_string(),
                    Message::RefreshChannel(channel_id.clone()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.rename_channel.to_string(),
                    Message::OpenPrompt(PromptKind::RenameChannel {
                        channel_id: channel_id.clone(),
                        current_name: name.clone(),
                    }),
                    false,
                ));
                items = items.push(rule::horizontal(1));
                let chevron = if self.channel_manage_expanded { "▾" } else { "▸" };
                items = items.push(self.menu_item_btn(
                    format!("{}  {chevron}", s.channel_manage_submenu),
                    Message::ToggleChannelManageSubmenu,
                    false,
                ));
                if self.channel_manage_expanded {
                    if is_default {
                        let disabled_row = container(
                            text(format!("   {}", s.delete_channel_btn))
                                .size(12)
                                .color(rgb_col(tok.text_muted_rgb)),
                        )
                        .width(Fill)
                        .padding([6, 10]);
                        items = items.push(tooltip(
                            disabled_row,
                            container(
                                text(s.default_channel_no_delete_tip)
                                    .size(11)
                                    .color(rgb_col(tok.text_primary_rgb)),
                            )
                            .padding([4, 8])
                            .style(move |_| container::Style {
                                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                                border: Border {
                                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                                    width: 1.0,
                                    radius: 6.0.into(),
                                },
                                ..Default::default()
                            }),
                            tooltip::Position::Right,
                        ));
                    } else {
                        items = items.push(self.menu_item_btn(
                            format!("   {} #{name}", s.delete_channel_btn),
                            Message::RequestDanger(DangerAction::DeleteChannel {
                                channel_id: channel_id.clone(),
                                name: name.clone(),
                            }),
                            true,
                        ));
                    }
                }
            }
            ContextMenuTarget::Composer => {
                items = items.push(self.menu_item_btn(
                    s.menu_cut.to_string(),
                    Message::ContextComposerCut,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.menu_copy.to_string(),
                    Message::ContextComposerCopy,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.menu_paste.to_string(),
                    Message::ContextComposerPaste,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.menu_select_all.to_string(),
                    Message::ContextComposerSelectAll,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.menu_undo.to_string(),
                    Message::ComposerUndo,
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.menu_redo.to_string(),
                    Message::ComposerRedo,
                    false,
                ));
            }
            ContextMenuTarget::Search
            | ContextMenuTarget::Upload
            | ContextMenuTarget::SidebarFilter
            | ContextMenuTarget::DisplayName => {
                let current_val = match ctx {
                    ContextMenuTarget::Search => self.search_query.clone(),
                    ContextMenuTarget::Upload => self.upload_path_input.clone(),
                    ContextMenuTarget::SidebarFilter => self.sidebar_filter.clone(),
                    ContextMenuTarget::DisplayName => self.display_name_input.clone(),
                    _ => String::new(),
                };
                items = items.push(self.menu_item_btn(
                    s.menu_copy.to_string(),
                    Message::CopyText(current_val, false),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.menu_paste.to_string(),
                    Message::ContextInputPaste(ctx.clone()),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.cancel.to_string(),
                    Message::ContextInputClear(ctx.clone()),
                    false,
                ));
            }
            ContextMenuTarget::Message { event_id } => {
                if let Some(msg) = self.messages.iter().find(|m| &m.event_id == event_id) {
                    if let Some(sel) = msg.selected_text() {
                        items = items.push(self.menu_item_btn(
                            s.menu_copy.to_string(),
                            Message::CopyText(sel, false),
                            false,
                        ));
                    }
                    items = items.push(self.menu_item_btn(
                        s.menu_copy_message.to_string(),
                        Message::CopyText(msg.body.clone(), false),
                        false,
                    ));
                    if let Some(code) = msg.first_code_block() {
                        items = items.push(self.menu_item_btn(
                            s.menu_copy_code.to_string(),
                            Message::CopyText(code.to_string(), true),
                            false,
                        ));
                    }
                    items = items.push(self.menu_item_btn(
                        s.menu_toggle_timestamp.to_string(),
                        Message::ToggleTimestamp(msg.event_id.clone()),
                        false,
                    ));
                    if !msg.is_deleted {
                        items = items.push(self.menu_item_btn(
                            s.reply.to_string(),
                            Message::StartReply {
                                event_id: msg.event_id.clone(),
                                sender: msg.sender.clone(),
                                preview: truncate_chars(&msg.body, 48),
                            },
                            false,
                        ));
                        if msg.is_self {
                            items = items.push(self.menu_item_btn(
                                s.edit.to_string(),
                                Message::StartEdit {
                                    event_id: msg.event_id.clone(),
                                    short_id: msg.short_id.clone(),
                                    body: msg.body.clone(),
                                },
                                false,
                            ));
                            items = items.push(rule::horizontal(1));
                            items = items.push(self.menu_item_btn(
                                s.delete.to_string(),
                                Message::RequestDanger(DangerAction::DeleteMessage {
                                    event_id: msg.event_id.clone(),
                                }),
                                true,
                            ));
                        }
                    }
                }
            }
            ContextMenuTarget::Peer { node_id } => {
                if let Some(p) = self.peers.iter().find(|x| &x.node_id == node_id) {
                    let link_lbl = s.adapter_kind_label(p.link_kind);
                    let state_lbl = s.peer_state_label(p.state_enum);
                    let ep_display = if p.endpoints.is_empty() {
                        "-"
                    } else {
                        p.endpoints.as_str()
                    };
                    let detail_block = container(
                        column![
                            row![
                                text(if p.online { "●" } else { "○" })
                                    .size(10)
                                    .color(if p.online {
                                        rgb_col(SEMANTIC_CONNECTED)
                                    } else {
                                        rgb_col(tok.text_muted_rgb)
                                    }),
                                text(truncate_chars(&p.display_name, 18))
                                    .size(12)
                                    .color(rgb_col(tok.text_primary_rgb)),
                                iced::widget::space::horizontal(),
                                text(state_lbl)
                                    .size(10)
                                    .color(rgb_col(tok.text_secondary_rgb)),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                            text(format!(
                                "{}: {} ({}ms · MTU {})",
                                s.peer_detail_link, link_lbl, p.rtt_ms, p.effective_mtu
                            ))
                            .size(10.5)
                            .color(rgb_col(tok.text_secondary_rgb)),
                            text(format!(
                                "{}: {}",
                                s.peer_detail_endpoint,
                                truncate_chars(ep_display, 28)
                            ))
                            .size(10.5)
                            .color(rgb_col(tok.text_secondary_rgb)),
                            text(format!("{}: {}", s.peer_detail_fingerprint, p.fingerprint))
                                .size(10.5)
                                .color(rgb_col(tok.text_muted_rgb)),
                        ]
                        .spacing(3),
                    )
                    .width(Fill)
                    .padding([6, 8])
                    .style(move |_| container::Style {
                        background: Some(Background::Color(rgb_col(tok.bg_l2_rgb))),
                        border: Border {
                            color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                            width: 1.0,
                            radius: 6.0.into(),
                        },
                        ..Default::default()
                    });
                    items = items.push(detail_block);
                    items = items.push(rule::horizontal(1));
                    if !p.endpoints.is_empty() {
                        items = items.push(self.menu_item_btn(
                            s.copy_peer_address.to_string(),
                            Message::CopyText(p.endpoints.clone(), false),
                            false,
                        ));
                    }
                    let info = format!(
                        "{} ({}) {}",
                        p.display_name, p.fingerprint, p.endpoints
                    );
                    items = items.push(self.menu_item_btn(
                        s.copy_peer_info.to_string(),
                        Message::CopyText(info, false),
                        false,
                    ));
                    if !p.is_self {
                        items = items.push(self.menu_item_btn(
                            s.watch_peer_screen.to_string(),
                            Message::WatchPeerScreen(p.node_id.clone(), p.display_name.clone()),
                            false,
                        ));
                        items = items.push(self.menu_item_btn(
                            s.peer_voice_mix.to_string(),
                            Message::OpenPeerVoiceMix(p.node_id.clone()),
                            false,
                        ));
                        items = items.push(rule::horizontal(1));
                        items = items.push(self.menu_item_btn(
                            s.remove_peer.to_string(),
                            Message::RequestDanger(DangerAction::RemovePeer {
                                node_id: p.node_id.clone(),
                                display_name: p.display_name.clone(),
                            }),
                            true,
                        ));
                    }
                }
            }
            ContextMenuTarget::File { file_id, filename } => {
                items = items.push(self.menu_item_btn(
                    s.fetch.to_string(),
                    Message::FetchFile {
                        file_id: file_id.clone(),
                        filename: filename.clone(),
                    },
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.inspect_file_status.to_string(),
                    Message::InspectFileStatus {
                        file_id: file_id.clone(),
                        filename: filename.clone(),
                    },
                    false,
                ));
                items = items.push(rule::horizontal(1));
                items = items.push(self.menu_item_btn(
                    s.delete_file.to_string(),
                    Message::RequestDanger(DangerAction::DeleteFile {
                        file_id: file_id.clone(),
                        filename: filename.clone(),
                    }),
                    true,
                ));
            }
            ContextMenuTarget::Adapter {
                name,
                ipv4,
                is_proxy,
            } => {
                if !*is_proxy {
                    items = items.push(self.menu_item_btn(
                        s.bind.to_string(),
                        Message::SelectBindAdapter(ipv4.clone()),
                        false,
                    ));
                }
                items = items.push(self.menu_item_btn(
                    s.override_adapter.to_string(),
                    Message::OpenPrompt(PromptKind::AdapterOverride {
                        name: name.clone(),
                        ipv4: ipv4.clone(),
                    }),
                    false,
                ));
                items = items.push(self.menu_item_btn(
                    s.clear_override.to_string(),
                    Message::SetAdapterOverride {
                        target: if ipv4.is_empty() { name.clone() } else { ipv4.clone() },
                        kind: 0,
                        clear: true,
                    },
                    false,
                ));
            }
        }

        let panel = container(items).padding(6).style(move |_| container::Style {
            background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.12),
                width: 1.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        });

        let win_w = self.logical_size.width.max(400.0);
        let win_h = self.logical_size.height.max(320.0);
        let ctx_w = 246.0_f32;
        let ctx_h = 260.0_f32;
        let left = self.menu_anchor.x.clamp(8.0, (win_w - ctx_w - 8.0).max(8.0));
        let top = self.menu_anchor.y.clamp(8.0, (win_h - ctx_h - 8.0).max(8.0));

        mouse_area(
            container(panel)
                .width(Fill)
                .height(Fill)
                .align_x(iced::alignment::Horizontal::Left)
                .align_y(iced::alignment::Vertical::Top)
                .padding(iced::Padding {
                    top,
                    right: 0.0,
                    bottom: 0.0,
                    left,
                }),
        )
        .on_press(Message::CloseOverlays)
        .into()
    }

    fn view_prompt_overlay<'a>(&'a self, kind: &PromptKind, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let accent = self.accent_color();
        let content: Element<'a, Message> = match kind {
            PromptKind::ForzaSelectDrivers => {
                let mut col = column![
                    text(s.forza_drivers_select).size(14).color(rgb_col(tok.text_primary_rgb)),
                    rule::horizontal(1),
                ]
                .spacing(6);
                let cur_b = self.forza.secondary_driver_id();
                for (id, name) in &self.forza_drivers {
                    col = col.push(
                        row![
                            text(format!("{name} ({id})")).size(12).color(rgb_col(tok.text_primary_rgb)),
                            iced::widget::space::horizontal(),
                            button(text("A").size(11))
                                .padding([3, 8])
                                .style(iced_neutral_btn(false, tok))
                                .on_press(Message::ForzaSelectDriverPair(id.clone(), cur_b.clone())),
                            button(text("B").size(11))
                                .padding([3, 8])
                                .style(iced_neutral_btn(false, tok))
                                .on_press(Message::ForzaSelectDriverPair(
                                    self.forza.primary_driver_id(),
                                    id.clone(),
                                )),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
                col = col.push(
                    button(text(s.cancel).size(11.5))
                        .padding([5, 12])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::CloseOverlays),
                );
                col.into()
            }
            PromptKind::ForzaHudOptions => {
                let lay = &self.ui_state.forza_hud_layout;
                column![
                    text(s.forza_hud_config).size(14).color(rgb_col(tok.text_primary_rgb)),
                    rule::horizontal(1),
                    row![
                        text(s.forza_hud_layout).size(12).color(rgb_col(tok.text_primary_rgb)),
                        iced::widget::space::horizontal(),
                        button(text("Standard").size(11))
                            .padding([4, 8])
                            .style(pill_btn(lay == "standard", accent, tok))
                            .on_press(Message::ForzaSetHudLayout("standard".into())),
                        button(text("Compact").size(11))
                            .padding([4, 8])
                            .style(pill_btn(lay == "compact", accent, tok))
                            .on_press(Message::ForzaSetHudLayout("compact".into())),
                        button(text("Dual").size(11))
                            .padding([4, 8])
                            .style(pill_btn(lay == "dual", accent, tok))
                            .on_press(Message::ForzaSetHudLayout("dual".into())),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    row![
                        text(format!("{}: {:.0}%", s.forza_hud_opacity, self.ui_state.forza_hud_opacity * 100.0))
                            .size(12)
                            .color(rgb_col(tok.text_primary_rgb)),
                        iced::widget::space::horizontal(),
                        button(text("-10%").size(11))
                            .padding([3, 8])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::ForzaSetHudOpacity(self.ui_state.forza_hud_opacity - 0.1)),
                        button(text("+10%").size(11))
                            .padding([3, 8])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::ForzaSetHudOpacity(self.ui_state.forza_hud_opacity + 0.1)),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    row![
                        button(
                            text(format!(
                                "{}: {}",
                                s.forza_hud_minimap,
                                if self.ui_state.forza_hud_show_minimap { "ON" } else { "OFF" }
                            ))
                            .size(11.5),
                        )
                        .padding([5, 10])
                        .style(pill_btn(
                            self.ui_state.forza_hud_show_minimap,
                            accent,
                            tok,
                        ))
                        .on_press(Message::ForzaToggleHudMinimap),
                        button(
                            text(format!(
                                "{}: {}",
                                s.forza_hud_lock,
                                if self.ui_state.forza_hud_locked { "ON" } else { "OFF" }
                            ))
                            .size(11.5),
                        )
                        .padding([5, 10])
                        .style(pill_btn(
                            self.ui_state.forza_hud_locked,
                            rgb_col(SEMANTIC_WARNING),
                            tok,
                        ))
                        .on_press(Message::ForzaToggleHudLocked),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    row![
                        button(text(s.forza_hud_reset_pos).size(11.5))
                            .padding([5, 10])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::ForzaResetHudPos),
                        iced::widget::space::horizontal(),
                        button(text(s.cancel).size(11.5))
                            .padding([5, 10])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::CloseOverlays),
                        button(text(s.forza_hud).size(11.5))
                            .padding([5, 12])
                            .style(iced_primary_btn(tok))
                            .on_press(Message::ForzaLaunchHud),
                    ]
                    .spacing(6),
                ]
                .spacing(10)
                .into()
            }
            PromptKind::AdapterOverride { name, ipv4 } => {
                let target = if ipv4.is_empty() { name.clone() } else { ipv4.clone() };
                let mk = |lbl: &'static str, k: ipc::AdapterKind| {
                    button(text(lbl).size(11.5))
                        .width(Fill)
                        .padding([5, 10])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::SetAdapterOverride {
                            target: target.clone(),
                            kind: k as i32,
                            clear: false,
                        })
                };
                column![
                    text(format!("{} ({target})", s.override_adapter))
                        .size(13.5)
                        .color(rgb_col(tok.text_primary_rgb)),
                    rule::horizontal(1),
                    mk(s.adapter_kind_wireguard, ipc::AdapterKind::WireguardTun),
                    mk(s.adapter_kind_lan, ipc::AdapterKind::PhysicalLan),
                    mk(s.adapter_kind_proxy, ipc::AdapterKind::ProxyTun),
                    mk(s.adapter_kind_bridge, ipc::AdapterKind::VirtualBridge),
                    button(text(s.clear_override).size(11.5))
                        .width(Fill)
                        .padding([5, 10])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::SetAdapterOverride {
                            target,
                            kind: 0,
                            clear: true,
                        }),
                    button(text(s.cancel).size(11.5))
                        .padding([5, 10])
                        .style(iced_neutral_btn(false, tok))
                        .on_press(Message::CloseOverlays),
                ]
                .spacing(6)
                .into()
            }
            _ => {
                let (title, hint, confirm_lbl) = match kind {
                    PromptKind::CreateChannel => {
                        (s.create_channel_title, s.new_channel_placeholder, s.create_btn)
                    }
                    PromptKind::RenameChannel { .. } => {
                        (s.rename_channel_title, s.rename_channel_placeholder, s.save)
                    }
                    PromptKind::JoinCluster => (s.join, s.invite_paste_placeholder, s.confirm_action),
                    PromptKind::AddPeer => (s.add_peer, s.add_peer_hint, s.confirm_action),
                    PromptKind::UpdateEndpoints => {
                        (s.update_endpoints, s.update_endpoints_hint, s.confirm_action)
                    }
                    PromptKind::ForzaCarName { .. } => {
                        (s.forza_edit_car, s.forza_edit_car, s.confirm_action)
                    }
                    PromptKind::ForzaDriverAlias { .. } => {
                        (s.forza_edit_driver, s.forza_edit_driver, s.confirm_action)
                    }
                    PromptKind::ForzaUdpPorts => {
                        (s.forza_udp_ports_label, "5300, 5555", s.confirm_action)
                    }
                    _ => ("", "", s.confirm_action),
                };
                column![
                    text(title).size(14).color(rgb_col(tok.text_primary_rgb)),
                    text_input(hint, &self.prompt_input)
                        .on_input(Message::PromptInputChanged)
                        .on_submit(Message::PromptSubmit)
                        .size(12.5)
                        .style(iced_input_style(tok)),
                    row![
                        iced::widget::space::horizontal(),
                        button(text(s.cancel).size(11.5))
                            .padding([5, 14])
                            .style(iced_neutral_btn(false, tok))
                            .on_press(Message::CloseOverlays),
                        button(text(confirm_lbl).size(11.5))
                            .padding([5, 14])
                            .style(iced_primary_btn(tok))
                            .on_press(Message::PromptSubmit),
                    ]
                    .spacing(8),
                ]
                .spacing(10)
                .into()
            }
        };

        let box_el = container(content)
            .width(Length::Fixed(420.0))
            .padding(16)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                border: Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..Default::default()
            });

        container(box_el)
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.58))),
                ..Default::default()
            })
            .into()
    }

    fn view_danger_overlay<'a>(&'a self, act: &DangerAction, s: &'static Strings) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let body_txt = match act {
            DangerAction::DeleteChannel { name, .. } => {
                format!("{} #{name}?", s.delete_channel_prompt_prefix)
            }
            DangerAction::DeleteMessage { .. } => s.confirm_delete_message.to_string(),
            DangerAction::DeleteFile { filename, .. } => {
                format!("{} ({filename})", s.confirm_delete_file)
            }
            DangerAction::RemovePeer { display_name, .. } => {
                format!("{} ({display_name})", s.confirm_remove_peer)
            }
            DangerAction::InitCluster => s.confirm_init_cluster.to_string(),
            DangerAction::ResetForza => s.confirm_reset_forza.to_string(),
        };

        let mut col = column![
            text(body_txt)
                .size(14)
                .color(rgb_col(tok.text_primary_rgb)),
        ]
        .spacing(12);

        if matches!(act, DangerAction::DeleteChannel { .. }) {
            let def_name = self.default_channel_display_name();
            let merge_lbl = format!("{} (#{def_name})", s.delete_channel_merge_prefix);
            col = col.push(
                checkbox(self.delete_channel_merge_checked)
                    .label(merge_lbl)
                    .size(16)
                    .text_size(12)
                    .on_toggle(Message::ToggleDeleteMerge),
            );
        }

        let confirm_lbl = if matches!(act, DangerAction::DeleteChannel { .. }) {
            s.confirm_delete_channel_btn
        } else {
            s.confirm_action
        };
        let move_flag = if matches!(act, DangerAction::DeleteChannel { .. }) {
            self.delete_channel_merge_checked
        } else {
            false
        };

        col = col.push(
            row![
                iced::widget::space::horizontal(),
                button(text(s.cancel).size(11.5))
                    .padding([5, 14])
                    .style(iced_neutral_btn(false, tok))
                    .on_press(Message::CancelDanger),
                button(text(confirm_lbl).size(11.5))
                    .padding([5, 14])
                    .style(iced_danger_btn())
                    .on_press(Message::ConfirmDanger {
                        move_messages_to_general: move_flag,
                    }),
            ]
            .spacing(8),
        );

        let card = container(col)
            .width(Length::Fixed(450.0))
            .padding(18)
            .style(move |_| container::Style {
                background: Some(Background::Color(rgb_col(tok.bg_l3_rgb))),
                border: Border {
                    color: Color::from_rgba(0.94, 0.27, 0.27, 0.45),
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..Default::default()
            });

        container(card)
            .width(Fill)
            .height(Fill)
            .center_x(Fill)
            .center_y(Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
                ..Default::default()
            })
            .into()
    }

    fn view_lightbox_overlay<'a>(
        &'a self,
        lb: &LightboxState,
        s: &'static Strings,
    ) -> Element<'a, Message> {
        let tok = self.theme_tokens();
        let total = lb.items.len().max(1);
        let idx = lb.index.min(total - 1);
        let item = &lb.items[idx];
        let handle = iced_image::Handle::from_path(if !item.preview_path.is_empty() {
            &item.preview_path
        } else {
            &item.local_path
        });

        let top_bar = row![
            text(format!("{} / {}", idx + 1, total))
                .size(12.5)
                .font(Font {
                    weight: font::Weight::Semibold,
                    ..Font::DEFAULT
                })
                .color(Color::WHITE),
            text(format!("{} ({})", item.filename, format_bytes(item.bytes)))
                .size(12)
                .color(rgb_col(tok.text_secondary_rgb)),
            iced::widget::space::horizontal(),
            button(text(s.lightbox_save_original).size(11.5))
                .height(Length::Fixed(28.0))
                .padding([0, 10])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::LightboxSaveOriginal(
                    item.local_path.clone(),
                    item.filename.clone(),
                )),
            button(text(s.lightbox_open_external).size(11.5))
                .height(Length::Fixed(28.0))
                .padding([0, 10])
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::OpenImage(item.local_path.clone())),
            button(
                container(vec_icon(VectorGlyph::Close, 14.0, Color::WHITE))
                    .width(Fill)
                    .height(Fill)
                    .center_x(Fill)
                    .center_y(Fill),
            )
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(28.0))
            .padding(0)
            .style(iced_win_ctrl_btn(true, tok))
            .on_press(Message::LightboxClose),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let img_view = container(
            iced_image(handle)
                .content_fit(ContentFit::Contain)
                .width(Fill)
                .height(Fill),
        )
        .width(Fill)
        .height(Fill)
        .center_x(Fill)
        .center_y(Fill)
        .padding([12, 48]);

        let center_area: Element<'_, Message> = if total > 1 {
            row![
                button(
                    text("‹")
                        .size(24)
                        .color(Color::WHITE)
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center),
                )
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(56.0))
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::LightboxNav(-1)),
                img_view,
                button(
                    text("›")
                        .size(24)
                        .color(Color::WHITE)
                        .align_x(iced::alignment::Horizontal::Center)
                        .align_y(iced::alignment::Vertical::Center),
                )
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(56.0))
                .style(iced_neutral_btn(false, tok))
                .on_press(Message::LightboxNav(1)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Fill)
            .height(Fill)
            .into()
        } else {
            img_view.into()
        };

        container(
            column![top_bar, center_area]
                .spacing(8)
                .width(Fill)
                .height(Fill),
        )
        .width(Fill)
        .height(Fill)
        .padding(16)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.03, 0.03, 0.04, 0.90))),
            ..Default::default()
        })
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
                UI_BUILD_VERSION,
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

            // Startup status sync for Voice, ScreenShare, and Forza
            if let Ok(r) = client
                .request(Request {
                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                        action: "status".into(),
                        ..Default::default()
                    })),
                })
                .await
                && r.ok
                && let Some(response::Payload::VoiceAction(v)) = r.payload
            {
                let _ = output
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
                let _ = output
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
                let _ = output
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
                        udp_packets_total: fz.udp_packets_total,
                    })
                    .await;
            }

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
                                        .map(|a| {
                                            let kind_enum = ipc::AdapterKind::try_from(a.kind)
                                                .unwrap_or(ipc::AdapterKind::Other);
                                            let display_name = if a.is_selected_bind {
                                                format!("★ {} [BIND]", a.name)
                                            } else {
                                                a.name.clone()
                                            };
                                            AdapterView {
                                                ipv4: a.ipv4_address,
                                                raw_name: a.name,
                                                display_name,
                                                kind_enum: a.kind,
                                                prefix_len: a.prefix_len,
                                                mtu: a.mtu,
                                                is_selected: a.is_selected_bind,
                                                is_proxy: kind_enum == ipc::AdapterKind::ProxyTun,
                                                is_up: a.is_up,
                                            }
                                        })
                                        .collect();
                                    let _ = output.send(DaemonUpdate::AdaptersOnly(adapters)).await;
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
                                    let _ = output.send(DaemonUpdate::FilesOnly(files)).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                        let _ = output.send(snap).await;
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
                                    if !r.ok
                                        && let Some(err) = r.error
                                    {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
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
                                    if !r.ok
                                        && let Some(err) = r.error
                                    {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                        let _ = output.send(snap).await;
                                    }
                                }
                            }
                            DaemonCmd::SendMessage { channel_id, body, reply_to_event_id, local_attachment_paths } => {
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
                                    let _ = output.send(DaemonUpdate::Banner(msg)).await;
                                }
                            }
                            DaemonCmd::LoadOlderMessages { channel_id, before_hlc_physical_ms, before_hlc_logical, before_event_id } => {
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
                            DaemonCmd::SetAvatar { local_image_path } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SetAvatar(ipc::SetAvatarRequest {
                                        local_image_path,
                                    })),
                                }).await {
                                    if r.ok {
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
                            DaemonCmd::GetFileStatus { file_id, filename } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::GetFileStatus(GetFileStatusRequest {
                                        file_id,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::GetFileStatus(fs)) = r.payload {
                                        let (present, total, rf, sz) = fs
                                            .manifest
                                            .map(|m| (m.chunks_present_locally, m.total_chunks, m.complete_cluster_replicas, m.total_bytes))
                                            .unwrap_or((0, 0, 0, 0));
                                        let _ = output.send(DaemonUpdate::Banner(format!(
                                            "{filename} ({}): {present}/{total} chunks · RF={rf}",
                                            format_bytes(sz)
                                        ))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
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
                            DaemonCmd::AddPeer { node_id, display_name, endpoints } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::AddPeer(AddPeerRequest {
                                        node_id,
                                        display_name,
                                        endpoints,
                                        role: NodeRole::Full as i32,
                                    })),
                                }).await {
                                    if r.ok {
                                        let _ = output.send(DaemonUpdate::Banner("+ Peer".into())).await;
                                    } else if let Some(err) = r.error {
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
                            DaemonCmd::UpdateLocalEndpoints { endpoints } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::UpdateLocalEndpoints(UpdateLocalEndpointsRequest {
                                        endpoints,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::UpdateLocalEndpoints(u)) = r.payload {
                                        let _ = output.send(DaemonUpdate::Banner(format!("Endpoints #{}: {}", u.new_endpoint_seq, u.endpoints.join(", ")))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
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
                                        let _ = output.send(DaemonUpdate::Banner("Invite ready".into())).await;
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
                            DaemonCmd::SetAdapterOverride { adapter_name_or_ip, forced_kind, clear_override } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::SetAdapterOverride(SetAdapterOverrideRequest {
                                        adapter_id_or_name: adapter_name_or_ip,
                                        kind: if clear_override { 0 } else { forced_kind },
                                    })),
                                }).await {
                                    if r.ok {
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
                            DaemonCmd::ForzaAction {
                                action,
                                demo_hz,
                                game_profile,
                                use_imperial,
                                recording,
                                auto_reset,
                                channel_id,
                                primary_driver_id,
                                secondary_driver_id,
                                car_ordinal,
                                custom_name,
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
                                        channel_id,
                                        primary_driver_id,
                                        secondary_driver_id,
                                        car_ordinal,
                                        custom_name,
                                        udp_ports,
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
                                            auto_reset: fz.auto_reset,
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
                                            let _ = output.send(DaemonUpdate::GameState(Box::new(st))).await;
                                        }
                                        if !ga.message.is_empty() {
                                            let _ = output.send(DaemonUpdate::Banner(ga.message)).await;
                                        }
                                    } else if let Some(e) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
                                    }
                                }
                            }
                            DaemonCmd::DiagnoseRoutes => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::DiagnoseRoutes(ipc::DiagnoseRoutesRequest::default())),
                                }).await
                                    && r.ok
                                    && let Some(response::Payload::DiagnoseRoutes(dr)) = r.payload
                                {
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
                            DaemonCmd::ScreenShareAction { action, target_node_id, bitrate_mbps, fps } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::ScreenShareAction(ScreenShareActionRequest {
                                        action,
                                        target_node_id,
                                        target_bitrate_mbps: bitrate_mbps,
                                        target_fps: fps,
                                        mtu_override: 0,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::ScreenShareAction(s)) = r.payload {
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
                                if let Some(rx) = &mut events_rx {
                                    while let Ok(next_ev) = rx.try_recv() {
                                        match next_ev.payload {
                                            Some(ipc_event::Payload::PeerPresenceChanged(_))
                                            | Some(ipc_event::Payload::PeerBookUpdated(_))
                                            | Some(ipc_event::Payload::ClusterStateChanged(_))
                                            | Some(ipc_event::Payload::AdaptersChanged(_)) => {}
                                            Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                                if let Some(m) = c.message {
                                                    let _ = output.send(DaemonUpdate::ChatReceived(m)).await;
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                }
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
                                    auto_reset: fz.auto_reset,
                                    game_profile: fz.game_profile,
                                    shm_path: fz.shm_path,
                                    udp_ports: fz.udp_ports,
                                    udp_packets_total: fz.udp_packets_total,
                                }).await;
                            }
                            Some(ipc_event::Payload::GameStateChanged(gs)) => {
                                if let Some(st) = gs.state {
                                    let _ = output.send(DaemonUpdate::GameState(Box::new(st))).await;
                                }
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
            is_self: p.is_self,
            display_name: p.display_name,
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
            let display_name = if a.is_selected_bind {
                format!("★ {} [BIND]", a.name)
            } else {
                a.name.clone()
            };
            AdapterView {
                ipv4: a.ipv4_address,
                raw_name: a.name,
                display_name,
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

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let clean = s.trim().trim_start_matches("0x");
    if clean.len() < 2 || clean.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for chunk in clean.as_bytes().chunks(2) {
        let hi = (chunk[0] as char).to_digit(16)?;
        let lo = (chunk[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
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
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        PathBuf::from(home).join("Downloads").join("WireLoom")
    } else {
        std::env::temp_dir().join("wireloom-exports")
    }
}

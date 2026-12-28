mod forza_view;
mod ime_input;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::Parser;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Decorations, Entity, KeyBinding, MouseButton,
    ObjectFit, Render, ResizeEdge, ScrollHandle, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowControlArea, WindowOptions, div, img, prelude::*, px, rgb, rgba, size,
};
use gpui_platform::application;
use ime_input::{
    Backspace, Copy, Cut, Delete, Down, End, Home, ImeInput, ImeInputEvent, Left, Newline, Paste,
    Redo, Right, SelectAll, SelectEnd, SelectHome, SelectLeft, SelectRight, Submit, Undo, Up,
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
    UI_GIT_SHA, UiState, format_date_pill, format_full_time, format_short_time, open_file_native,
    open_url_native, parse_markdown, pick_image_file, spawn_forza_hud_process, spans_to_plain,
};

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
    display_name: String,
    is_self: bool,
    is_light: bool,
    online: bool,
    rtt_ms: u32,
    effective_mtu: u32,
    endpoints: String,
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
    attachment_file_id: Vec<u8>,
    attachment_filename: String,
    attachment_mime: String,
    attachment_local_path: String,
    attachment_ready: bool,
    blocks: Vec<GpuiMdBlock>,
    links: Vec<(String, String)>,
}

impl MessageView {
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
            // Merge consecutive Paragraph + ListItem blocks into a single selectable ImeInput
            // so users can drag-select across an entire formatted list seamlessly.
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
                    MdBlock::CodeBlock { lang, code } => {
                        flush_merged(&mut merged_lines, &mut blocks, cx);
                        let c = code.clone();
                        let ent = cx.new(|cx| ImeInput::new_readonly(c, true, cx));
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
            reply_to_event_id: m.reply_to_event_id.clone(),
            reply_to_sender: m.reply_to_sender.clone(),
            reply_to_preview: m.reply_to_preview.clone(),
            attachment_file_id: m.attachment_file_id.clone(),
            attachment_filename: m.attachment_filename.clone(),
            attachment_mime: m.attachment_mime.clone(),
            attachment_local_path: m.attachment_local_path.clone(),
            attachment_ready: m.attachment_ready,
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
        game_profile: String,
        shm_path: String,
        udp_ports: Vec<u32>,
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

struct WireLoomGpuiView {
    cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
    ui_state: UiState,
    notifier: OsNotifier,
    connected_version: Option<String>,
    offline_reason: Option<String>,
    node_summary: SharedString,
    telemetry_summary: Option<SharedString>,
    action_banner: SharedString,
    chunk_progress: SharedString,
    last_invite: SharedString,
    active_channel: String,
    channels: Vec<ChannelView>,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    has_older_messages: bool,
    expanded_timestamps: HashSet<Vec<u8>>,
    chat_scroll_handle: ScrollHandle,
    chat_at_bottom: bool,
    chat_needs_initial_scroll: bool,
    unread_below: u32,
    highlighted_event_id: Option<(Vec<u8>, Instant)>,
    pending_jump_event_id: Option<Vec<u8>>,
    last_win_size: (f32, f32),
    last_chat_vp_h: f32,
    was_window_active: bool,
    context_menu: Option<ContextMenuTarget>,
    files: Vec<FileView>,
    adapters: Vec<AdapterView>,
    right_tab: RightTab,
    editing_target: Option<(Vec<u8>, String)>,
    reply_target: Option<(Vec<u8>, String, String)>,
    pending_image_path: Option<String>,
    local_display_name: String,
    forza_udp_ports: Vec<u32>,
    forza_packets_total: u64,
    confirm_delete_channel: bool,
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
    forza_mode: bool,
    forza: forza_view::ForzaGpuiState,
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
    // Native EntityInputHandler inputs
    search_input: Entity<ImeInput>,
    composer_input: Entity<ImeInput>,
    invite_input: Entity<ImeInput>,
    new_channel_input: Entity<ImeInput>,
    upload_path_input: Entity<ImeInput>,
    display_name_input: Entity<ImeInput>,
}

impl WireLoomGpuiView {
    fn strings(&self) -> &'static Strings {
        Strings::for_pref(self.ui_state.language)
    }

    fn new(
        cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
        upd_rx: async_channel::Receiver<DaemonUpdate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ui_state = UiState::load();
        let s = Strings::for_pref(ui_state.language);

        let search_input = cx.new(|cx| ImeInput::new(s.search_placeholder, cx));
        let composer_input = cx.new(|cx| ImeInput::new_multiline(s.composer_placeholder, cx));
        let invite_input = cx.new(|cx| ImeInput::new(s.invite_paste_placeholder, cx));
        let new_channel_input = cx.new(|cx| ImeInput::new(s.new_channel_placeholder, cx));
        let upload_path_input = cx.new(|cx| ImeInput::new(s.upload_placeholder, cx));
        let display_name_input = cx.new(|cx| ImeInput::new(s.display_name_placeholder, cx));

        cx.subscribe_in(
            &display_name_input,
            window,
            |this, _, ev: &ImeInputEvent, _, cx| {
                if let ImeInputEvent::Submit(name) = ev {
                    let trimmed = name.trim().to_string();
                    if !trimmed.is_empty() {
                        let _ = this.cmd_tx.send(DaemonCmd::SetDisplayName {
                            display_name: trimmed,
                        });
                        cx.notify();
                    }
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &composer_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| match ev {
                ImeInputEvent::Submit(text) => {
                    this.context_menu = None;
                    let trimmed = text.trim().to_string();
                    let img = this.pending_image_path.take().unwrap_or_default();
                    if !trimmed.is_empty() || !img.is_empty() {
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
                                local_image_path: img,
                            });
                        }
                        input.update(cx, |i, cx| i.clear(window, cx));
                    }
                    cx.notify();
                }
                ImeInputEvent::ContextMenu => {
                    this.context_menu = Some(ContextMenuTarget::Composer);
                    cx.notify();
                }
                ImeInputEvent::PastedImage(path) => {
                    this.pending_image_path = Some(path.clone());
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe(&search_input, |this, _, ev: &ImeInputEvent, cx| match ev {
            ImeInputEvent::Submit(q) => {
                let _ = this.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: this.active_channel.clone(),
                    search_query: q.clone(),
                    refresh_adapters: false,
                });
                cx.notify();
            }
            ImeInputEvent::ContextMenu => {
                this.context_menu = Some(ContextMenuTarget::Search);
                cx.notify();
            }
            _ => {}
        })
        .detach();

        cx.subscribe_in(
            &invite_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| match ev {
                ImeInputEvent::Submit(code) => {
                    let trimmed = code.trim().to_string();
                    if !trimmed.is_empty() {
                        let _ = this.cmd_tx.send(DaemonCmd::JoinCluster { invite: trimmed });
                        input.update(cx, |i, cx| i.clear(window, cx));
                        cx.notify();
                    }
                }
                ImeInputEvent::ContextMenu => {
                    this.context_menu = Some(ContextMenuTarget::Invite);
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        cx.subscribe_in(
            &new_channel_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| {
                if let ImeInputEvent::Submit(name) = ev {
                    let raw = name.trim().trim_start_matches('#');
                    if !raw.is_empty() {
                        this.save_scroll_state();
                        let id = raw.to_ascii_lowercase().replace(' ', "-");
                        this.active_channel = id.clone();
                        this.chat_needs_initial_scroll = true;
                        let _ = this.cmd_tx.send(DaemonCmd::CreateChannel { channel_id: id });
                        input.update(cx, |i, cx| i.clear(window, cx));
                        cx.notify();
                    }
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
                ImeInputEvent::ContextMenu => {
                    this.context_menu = Some(ContextMenuTarget::Upload);
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        // ZERO-IDLE EVENT-DRIVEN ASYNC RECEIVER (0 wakeups/sec when idle — NO 25ms timer!)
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

        Self {
            cmd_tx,
            ui_state,
            notifier: OsNotifier::new("org.wireloom.ui.gpui"),
            connected_version: None,
            offline_reason: None,
            node_summary: "".into(),
            telemetry_summary: None,
            action_banner: "".into(),
            chunk_progress: "".into(),
            last_invite: "".into(),
            active_channel: "general".into(),
            channels: vec![ChannelView {
                id: "general".into(),
                name: "general".into(),
            }],
            peers: Vec::new(),
            messages: Vec::new(),
            has_older_messages: false,
            expanded_timestamps: HashSet::new(),
            chat_scroll_handle: ScrollHandle::new(),
            chat_at_bottom: true,
            chat_needs_initial_scroll: true,
            unread_below: 0,
            highlighted_event_id: None,
            pending_jump_event_id: None,
            last_win_size: (0.0, 0.0),
            last_chat_vp_h: 0.0,
            was_window_active: true,
            context_menu: None,
            files: Vec::new(),
            adapters: Vec::new(),
            right_tab: RightTab::Files,
            editing_target: None,
            reply_target: None,
            pending_image_path: None,
            local_display_name: String::new(),
            forza_udp_ports: vec![5300, 5555],
            forza_packets_total: 0,
            confirm_delete_channel: false,
            voice_active: false,
            voice_muted: false,
            voice_deafened: false,
            voice_ptt_mode: false,
            voice_ptt_pressed: false,
            voice_master_vol: 1.0,
            voice_vad_db: -45.0,
            voice_quality: "voip_32k".into(),
            peer_mix: HashMap::new(),
            forza_game_profile: "auto".into(),
            forza_mode: false,
            forza: forza_view::ForzaGpuiState::default(),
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
            search_input,
            composer_input,
            invite_input,
            new_channel_input,
            upload_path_input,
            display_name_input,
        }
    }

    fn compute_scroll_metrics(&self) -> (bool, f32) {
        let max_y: f32 = self.chat_scroll_handle.max_offset().y.into();
        let off_y: f32 = self.chat_scroll_handle.offset().y.into();
        if max_y <= 2.0 {
            return (true, 1.0);
        }
        // In GPUI, scrolling down moves offset.y negatively from 0 down to -max_y.
        let scrolled = (-off_y).clamp(0.0, max_y);
        let at_bottom = scrolled >= max_y - 18.0;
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
            self.ui_state.save();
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
            self.chat_scroll_handle.scroll_to_item(idx);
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
        self.ui_state.save();
        let s = Strings::for_pref(pref);
        self.search_input
            .update(cx, |i, cx| i.set_placeholder(s.search_placeholder, cx));
        self.composer_input
            .update(cx, |i, cx| i.set_placeholder(s.composer_placeholder, cx));
        self.invite_input
            .update(cx, |i, cx| i.set_placeholder(s.invite_paste_placeholder, cx));
        self.new_channel_input
            .update(cx, |i, cx| i.set_placeholder(s.new_channel_placeholder, cx));
        self.upload_path_input
            .update(cx, |i, cx| i.set_placeholder(s.upload_placeholder, cx));
        self.action_banner = s.settings_saved.into();
        cx.notify();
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
                self.peers = peers;
                self.messages = messages
                    .iter()
                    .map(|m| MessageView::from_proto(m, cx))
                    .collect();
                self.has_older_messages = has_more_messages;
                self.files = files;
                self.adapters = adapters;
                if self.chat_needs_initial_scroll {
                    self.chat_needs_initial_scroll = false;
                    self.restore_scroll_position();
                } else if self.chat_at_bottom {
                    self.chat_scroll_handle.scroll_to_bottom();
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
                            older_views.push(MessageView::from_proto(m, cx));
                        }
                    }
                    older_views.append(&mut self.messages);
                    self.messages = older_views;
                    self.has_older_messages = has_more;
                    if let Some(pending) = self.pending_jump_event_id.clone() {
                        if let Some(idx) = self.messages.iter().position(|m| m.event_id == pending) {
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
                self.telemetry_summary = text.map(Into::into);
                self.voice_active = voice_active;
                self.screen_sharing = screen_sharing;
                self.screen_watching = screen_watching;
            }
            DaemonUpdate::Banner(b) => self.action_banner = b.into(),
            DaemonUpdate::InviteGenerated(inv) => {
                self.last_invite = inv.into();
                let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: self.active_channel.clone(),
                    search_query: self.search_input.read(cx).text().to_string(),
                    refresh_adapters: false,
                });
            }
        }
    }
}

fn btn(label: impl Into<SharedString>, id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(9.0))
        .py(px(4.5))
        .rounded(px(6.0))
        .bg(rgb(0x1a2333))
        .border_1()
        .border_color(rgb(0x2a384f))
        .text_size(px(12.0))
        .text_color(rgb(0xe2e8f0))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x25334a)).border_color(rgb(0x3b4f6e)))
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
        .text_color(rgb(0x8b9bb4))
        .cursor_pointer()
        .hover(move |s| {
            if danger {
                s.bg(rgb(0x3b1520)).text_color(rgb(0xfca5a5))
            } else {
                s.bg(rgb(0x1f2d42)).text_color(rgb(0xf1f5f9))
            }
        })
        .child(label.into())
}

fn btn_tab(
    label: impl Into<SharedString>,
    id: impl Into<gpui::ElementId>,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .flex()
        .justify_center()
        .items_center()
        .whitespace_nowrap()
        .px(px(6.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(if active { rgb(0x162d4d) } else { rgb(0x111827) })
        .border_1()
        .border_color(if active { rgb(0x38bdf8) } else { rgb(0x1f2b3e) })
        .text_size(px(11.5))
        .text_color(if active { rgb(0xe0f2fe) } else { rgb(0x94a3b8) })
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s.bg(rgb(0x1b375e))
            } else {
                s.bg(rgb(0x1a2436)).text_color(rgb(0xe2e8f0))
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
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(7.0))
        .bg(rgb(bg_hex))
        .border_1()
        .border_color(rgb(border_hex))
        .text_size(px(12.0))
        .text_color(rgb(text_hex))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover_hex)))
        .child(label.into())
}

fn sender_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn csd_btn(label: &'static str, id: &'static str, is_close: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.0))
        .h(px(26.0))
        .rounded(px(6.0))
        .bg(rgb(0x1b2434))
        .text_size(px(12.0))
        .text_color(rgb(0xe2e8f0))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .hover(move |s| {
            if is_close {
                s.bg(rgb(0xdc2626)).text_color(rgb(0xffffff))
            } else {
                s.bg(rgb(0x334155))
            }
        })
        .child(label)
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
        // Native Wayland/display adaptive VSync: request next frame ONLY when Forza mode is open & streaming.
        // Returns to 0.0% idle CPU immediately when Forza stops or view closes!
        if self.forza_mode && self.forza.streaming {
            let _ = self.forza.on_vsync_frame();
            window.request_animation_frame();
        }

        let s = self.strings();
        let locale = self.ui_state.language.resolve();
        let scale = window.scale_factor();
        let vp = window.viewport_size();
        let log_w: f32 = vp.width.into();
        let log_h: f32 = vp.height.into();
        let phys_w = (log_w * scale).round() as u32;
        let phys_h = (log_h * scale).round() as u32;

        let decorations = window.window_decorations();
        let is_csd = matches!(decorations, Decorations::Client { .. });
        let is_maximized = window.is_maximized();
        let controls = window.window_controls();
        let show_resize_handles = is_csd && !is_maximized;

        let is_active = window.is_window_active();
        if is_active && !self.was_window_active && self.chat_at_bottom {
            self.notifier.dismiss_channel(&self.active_channel);
        }
        self.was_window_active = is_active;

        // Preserve bottom scroll pinning when window is maximized/resized!
        let chat_vp_h: f32 = self.chat_scroll_handle.bounds().size.height.into();
        let size_changed = (log_w - self.last_win_size.0).abs() > 1.5
            || (log_h - self.last_win_size.1).abs() > 1.5
            || (chat_vp_h - self.last_chat_vp_h).abs() > 1.5;
        if size_changed {
            self.last_win_size = (log_w, log_h);
            self.last_chat_vp_h = chat_vp_h;
            if self.chat_at_bottom {
                self.chat_scroll_handle.scroll_to_bottom();
            }
        }

        let (at_bottom_now, _) = if size_changed && self.chat_at_bottom {
            (true, 1.0)
        } else {
            self.compute_scroll_metrics()
        };
        let became_at_bottom = at_bottom_now && !self.chat_at_bottom;
        self.chat_at_bottom = at_bottom_now;
        if at_bottom_now {
            self.unread_below = 0;
            if became_at_bottom && is_active {
                self.notifier.dismiss_channel(&self.active_channel);
            }
        }
        if let Some((_, ts)) = &self.highlighted_event_id
            && ts.elapsed() > Duration::from_secs(3)
        {
            self.highlighted_event_id = None;
        }
        let sticky_date = if !at_bottom_now && !self.messages.is_empty() {
            let top_ix = self
                .chat_scroll_handle
                .top_item()
                .min(self.messages.len().saturating_sub(1));
            format_date_pill(self.messages[top_ix].hlc_physical_ms, locale)
        } else {
            String::new()
        };

        let search_q = self.search_input.read(cx).text().to_string();
        let cur_ch = self.active_channel.clone();
        let cur_br = self.share_bitrate_mbps;
        let cur_fps = self.share_fps;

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

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x0b0f17))
            .text_color(rgb(0xe2e8f0))
            .overflow_hidden();

        if is_csd && !is_maximized {
            root = root.border_1().border_color(rgb(0x334155));
        }

        if is_csd {
            let mut win_buttons = div().flex().flex_row().items_center().gap(px(6.0));
            if controls.minimize {
                win_buttons = win_buttons.child(
                    csd_btn("−", "csd-min", false)
                        .window_control_area(WindowControlArea::Min)
                        .on_click(|_, window, _| window.minimize_window()),
                );
            }
            if controls.maximize {
                let max_glyph = if is_maximized { "❐" } else { "□" };
                win_buttons = win_buttons.child(
                    csd_btn(max_glyph, "csd-max", false)
                        .window_control_area(WindowControlArea::Max)
                        .on_click(|_, window, _| window.zoom_window()),
                );
            }
            win_buttons = win_buttons.child(
                csd_btn("✕", "csd-close", true)
                    .window_control_area(WindowControlArea::Close)
                    .on_click(cx.listener(|v, _, window, _| {
                        v.save_scroll_state();
                        window.remove_window();
                    })),
            );

            root = root.child(
                div()
                    .id("csd-titlebar")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .h(px(36.0))
                    .px(px(12.0))
                    .bg(rgb(0x111723))
                    .border_b_1()
                    .border_color(rgb(0x243044))
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |ev, window, _| {
                        if ev.click_count >= 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .on_mouse_down(MouseButton::Right, |ev, window, _| {
                        window.show_window_menu(ev.position);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(rgb(0x38bdf8)))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xe2e8f0))
                                    .child("WireLoom — GPUI 0.3"),
                            ),
                    )
                    .child(win_buttons),
            );
        }

        // Right tab body (Files / Media / Network / Settings)
        let right_body = match self.right_tab {
            RightTab::Files => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(6.0))
                .child(div().text_size(px(13.0)).child(s.files_header))
                .child(self.upload_path_input.clone())
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(0x86efac))
                        .child(self.chunk_progress.clone()),
                )
                .child(
                    div()
                        .id("files-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap(px(6.0))
                        .children(self.files.iter().enumerate().map(|(idx, f)| {
                            let fid = f.file_id.clone();
                            let fid_del = f.file_id.clone();
                            let fname = f.filename.clone();
                            let tx = self.cmd_tx.clone();
                            let tx_del = self.cmd_tx.clone();
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .justify_between()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_size(px(12.0))
                                                .child(f.filename.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap(px(4.0))
                                                .child(
                                                    btn(s.fetch, ("btn-fetch", idx)).on_click(
                                                        move |_, _, _| {
                                                            let _ = tx.send(DaemonCmd::FetchFile {
                                                                file_id: fid.clone(),
                                                                filename: fname.clone(),
                                                            });
                                                        },
                                                    ),
                                                )
                                                .child(
                                                    btn(s.delete_file, ("btn-delfile", idx))
                                                        .on_click(move |_, _, _| {
                                                            let _ = tx_del.send(
                                                                DaemonCmd::DeleteFile {
                                                                    file_id: fid_del.clone(),
                                                                },
                                                            );
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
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
                ),
            RightTab::Media => {
                let tx_vj = self.cmd_tx.clone();
                let tx_vm = self.cmd_tx.clone();
                let tx_ss = self.cmd_tx.clone();
                let tx_sw = self.cmd_tx.clone();
                let tx_pli = self.cmd_tx.clone();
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
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    .child(div().text_size(px(13.0)).child(s.voice_header))
                    .child(div().text_size(px(12.0)).text_color(rgb(0x86efac)).child(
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
                            .gap(px(5.0))
                            .child(
                                btn(
                                    if self.voice_active {
                                        s.leave_voice
                                    } else {
                                        s.join_voice
                                    },
                                    "pm-vj",
                                )
                                .on_click(move |_, _, _| {
                                    let _ = tx_vj.send(DaemonCmd::VoiceAction {
                                        action: "toggle_join".into(),
                                        room_id: "general".into(),
                                        flag: false,
                                        volume: 1.0,
                                        vad_threshold_db: -45.0,
                                        quality_preset: String::new(),
                                        target_node_id: Vec::new(),
                                    });
                                }),
                            )
                            .child(
                                btn(if self.voice_muted { s.unmute } else { s.mute }, "pm-vm")
                                    .on_click(move |_, _, _| {
                                        let _ = tx_vm.send(DaemonCmd::VoiceAction {
                                            action: "toggle_mute".into(),
                                            room_id: "general".into(),
                                            flag: false,
                                            volume: 1.0,
                                            vad_threshold_db: -45.0,
                                            quality_preset: String::new(),
                                            target_node_id: Vec::new(),
                                        });
                                    }),
                            )
                            .child(
                                btn(if self.voice_deafened { s.undeafen } else { s.deafen }, "pm-vd")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        let _ = v.cmd_tx.send(DaemonCmd::VoiceAction {
                                            action: "toggle_deafen".into(),
                                            room_id: "general".into(),
                                            flag: false,
                                            volume: v.voice_master_vol,
                                            vad_threshold_db: v.voice_vad_db,
                                            quality_preset: v.voice_quality.clone(),
                                            target_node_id: Vec::new(),
                                        });
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_size(px(11.0)).child(format!("{}: {:.0}%", s.master_volume, self.voice_master_vol * 100.0)))
                            .child(btn("-", "pm-vol-m").on_click(cx.listener(|v, _, _, cx| {
                                let next = ((v.voice_master_vol - 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                v.voice_master_vol = next;
                                let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_master_volume".into(), room_id: "general".into(), flag: false, volume: next, vad_threshold_db: v.voice_vad_db, quality_preset: v.voice_quality.clone(), target_node_id: Vec::new() });
                                cx.notify();
                            })))
                            .child(btn("+", "pm-vol-p").on_click(cx.listener(|v, _, _, cx| {
                                let next = ((v.voice_master_vol + 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                v.voice_master_vol = next;
                                let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_master_volume".into(), room_id: "general".into(), flag: false, volume: next, vad_threshold_db: v.voice_vad_db, quality_preset: v.voice_quality.clone(), target_node_id: Vec::new() });
                                cx.notify();
                            })))
                            .child(btn(if self.voice_ptt_mode { format!("● {}", s.ptt_mode) } else { s.ptt_mode.to_string() }, "pm-ptt").on_click(cx.listener(|v, _, _, cx| {
                                let next = !v.voice_ptt_mode;
                                v.voice_ptt_mode = next;
                                let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_ptt_mode".into(), room_id: "general".into(), flag: next, volume: v.voice_master_vol, vad_threshold_db: v.voice_vad_db, quality_preset: v.voice_quality.clone(), target_node_id: Vec::new() });
                                cx.notify();
                            }))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_size(px(11.0)).child(format!("{}: {:.0} dB", s.vad_threshold, self.voice_vad_db)))
                            .child(btn("-", "pm-vad-m").on_click(cx.listener(|v, _, _, cx| {
                                let next = (v.voice_vad_db - 5.0).clamp(-80.0, -10.0);
                                v.voice_vad_db = next;
                                let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_vad_threshold".into(), room_id: "general".into(), flag: false, volume: v.voice_master_vol, vad_threshold_db: next, quality_preset: v.voice_quality.clone(), target_node_id: Vec::new() });
                                cx.notify();
                            })))
                            .child(btn("+", "pm-vad-p").on_click(cx.listener(|v, _, _, cx| {
                                let next = (v.voice_vad_db + 5.0).clamp(-80.0, -10.0);
                                v.voice_vad_db = next;
                                let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_vad_threshold".into(), room_id: "general".into(), flag: false, volume: v.voice_master_vol, vad_threshold_db: next, quality_preset: v.voice_quality.clone(), target_node_id: Vec::new() });
                                cx.notify();
                            })))
                            .child(btn(if self.voice_ptt_pressed { format!("● {}", s.ptt_hold) } else { s.ptt_hold.to_string() }, "pm-ptt-hold").on_click(cx.listener(|v, _, _, cx| {
                                v.voice_ptt_pressed = !v.voice_ptt_pressed;
                                let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_ptt_pressed".into(), room_id: "general".into(), flag: v.voice_ptt_pressed, volume: v.voice_master_vol, vad_threshold_db: v.voice_vad_db, quality_preset: v.voice_quality.clone(), target_node_id: Vec::new() });
                                cx.notify();
                            }))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(3.0))
                            .children([
                                ("voip_32k", "32k"),
                                ("voip_64k", "64k"),
                                ("music_128k", "128k"),
                                ("music_256k", "256k"),
                                ("studio_510k", "510k"),
                                ("pcm_16", "PCM16"),
                                ("pcm_24", "PCM24"),
                            ].into_iter().map(|(code, lbl)| {
                                let txt = if self.voice_quality == code { format!("[{lbl}]") } else { lbl.to_string() };
                                let id = SharedString::from(format!("pm-q-{code}"));
                                let preset = code.to_string();
                                btn(txt, id).on_click(cx.listener(move |v, _, _, cx| {
                                    v.voice_quality = preset.clone();
                                    let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_quality".into(), room_id: "general".into(), flag: false, volume: v.voice_master_vol, vad_threshold_db: v.voice_vad_db, quality_preset: preset.clone(), target_node_id: Vec::new() });
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(div().text_size(px(11.0)).text_color(rgb(0x94a3b8)).child(s.peer_mix_header))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .children({
                                let remotes: Vec<_> = self.peers.iter().filter(|p| !p.is_self).cloned().collect();
                                remotes.into_iter().enumerate().map(|(idx, p)| {
                                    let (vol, muted) = self.peer_mix.get(&p.node_id).copied().unwrap_or((1.0, false));
                                    let n1 = p.node_id.clone();
                                    let n2 = p.node_id.clone();
                                    let n3 = p.node_id.clone();
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(3.0))
                                        .child(div().text_size(px(11.0)).child(p.display_name.clone()))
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
                                                    let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_peer_mix".into(), room_id: "general".into(), flag: cur.1, volume: nv, vad_threshold_db: v.voice_vad_db, quality_preset: String::new(), target_node_id: n1.clone() });
                                                    cx.notify();
                                                })))
                                                .child(div().text_size(px(10.5)).child(format!("{:.0}%", vol * 100.0)))
                                                .child(btn("+", SharedString::from(format!("pmix-u-{idx}"))).on_click(cx.listener(move |v, _, _, cx| {
                                                    let cur = v.peer_mix.get(&n2).copied().unwrap_or((1.0, false));
                                                    let nv = ((cur.0 + 0.1).clamp(0.0, 2.0) * 20.0).round() / 20.0;
                                                    v.peer_mix.insert(n2.clone(), (nv, cur.1));
                                                    let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_peer_mix".into(), room_id: "general".into(), flag: cur.1, volume: nv, vad_threshold_db: v.voice_vad_db, quality_preset: String::new(), target_node_id: n2.clone() });
                                                    cx.notify();
                                                })))
                                                .child(btn(if muted { "🔇" } else { "🔊" }, SharedString::from(format!("pmix-m-{idx}"))).on_click(cx.listener(move |v, _, _, cx| {
                                                    let cur = v.peer_mix.get(&n3).copied().unwrap_or((1.0, false));
                                                    let nm = !cur.1;
                                                    v.peer_mix.insert(n3.clone(), (cur.0, nm));
                                                    let _ = v.cmd_tx.send(DaemonCmd::VoiceAction { action: "set_peer_mix".into(), room_id: "general".into(), flag: nm, volume: cur.0, vad_threshold_db: v.voice_vad_db, quality_preset: String::new(), target_node_id: n3.clone() });
                                                    cx.notify();
                                                }))),
                                        )
                                })
                            }),
                    )
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(div().text_size(px(13.0)).child(s.screen_header))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0xa5f3fc))
                            .child(screen_info_str),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(
                                btn(if cur_br == 10 { "[10M]" } else { "10M" }, "br-10")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.share_bitrate_mbps = 10;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                btn(if cur_br == 25 { "[25M]" } else { "25M" }, "br-25")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.share_bitrate_mbps = 25;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                btn(if cur_br == 50 { "[50M]" } else { "50M" }, "br-50")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.share_bitrate_mbps = 50;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                btn(if cur_br == 80 { "[80M]" } else { "80M" }, "br-80")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.share_bitrate_mbps = 80;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(
                                btn(if cur_fps == 60 { "[60fps]" } else { "60fps" }, "fps-60")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.share_fps = 60;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                btn(if cur_fps == 120 { "[120fps]" } else { "120fps" }, "fps-120")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.share_fps = 120;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        btn(
                            if self.screen_sharing {
                                s.stop_screen_share
                            } else {
                                s.start_screen_share
                            },
                            "pm-ss",
                        )
                        .on_click(move |_, _, _| {
                            let _ = tx_ss.send(DaemonCmd::ScreenShareAction {
                                action: "toggle_share".into(),
                                bitrate_mbps: cur_br,
                                fps: cur_fps,
                            });
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(btn(s.watch_viewer, "pm-sw").on_click(move |_, _, _| {
                                let _ = tx_sw.send(DaemonCmd::ScreenShareAction {
                                    action: "watch".into(),
                                    bitrate_mbps: cur_br,
                                    fps: cur_fps,
                                });
                            }))
                            .child(btn(s.request_pli, "pm-pli").on_click(move |_, _, _| {
                                let _ = tx_pli.send(DaemonCmd::ScreenShareAction {
                                    action: "pli".into(),
                                    bitrate_mbps: cur_br,
                                    fps: cur_fps,
                                });
                            })),
                    )
            }
            RightTab::Network => {
                let tx_ad = self.cmd_tx.clone();
                let tx_auto = self.cmd_tx.clone();
                let tx_dial = self.cmd_tx.clone();
                let tx_bind_base = self.cmd_tx.clone();
                let ch_ad = cur_ch.clone();
                let sq_ad = search_q.clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(6.0))
                    .child(div().text_size(px(13.0)).child(s.network_header))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(btn(s.refresh, "btn-ref-ad").on_click(move |_, _, _| {
                                let _ = tx_ad.send(DaemonCmd::Refresh {
                                    channel_id: ch_ad.clone(),
                                    search_query: sq_ad.clone(),
                                    refresh_adapters: true,
                                });
                            }))
                            .child(btn(s.auto_bind, "btn-auto-bind").on_click(move |_, _, _| {
                                let _ = tx_auto.send(DaemonCmd::SelectBindAdapter(String::new()));
                            }))
                            .child(btn(s.dial, "btn-dial-net").on_click(move |_, _, _| {
                                let _ = tx_dial.send(DaemonCmd::ReconnectPeers);
                            })),
                    )
                    .child(
                        div()
                            .id("adapters-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap(px(6.0))
                            .children(self.adapters.iter().enumerate().map(|(idx, a)| {
                                let badge_col = if a.is_selected {
                                    rgb(0x22c55e)
                                } else if a.is_proxy {
                                    rgb(0xf87171)
                                } else {
                                    rgb(0x94a3b8)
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
                                let ip = a.ipv4.clone();
                                let tx_b = tx_bind_base.clone();
                                let can_bind = a.is_up && !a.is_proxy && !a.is_selected;
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .justify_between()
                                            .child(div().text_size(px(12.0)).child(a.name.clone()))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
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
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0x94a3b8))
                                                    .child(ip_mtu),
                                            )
                                            .when(can_bind, |el| {
                                                el.child(
                                                    btn(
                                                        s.bind,
                                                        SharedString::from(format!("btn-bind-{idx}")),
                                                    )
                                                    .on_click(move |_, _, _| {
                                                        let _ = tx_b.send(
                                                            DaemonCmd::SelectBindAdapter(ip.clone()),
                                                        );
                                                    }),
                                                )
                                            }),
                                    )
                            })),
                    )
            }
            RightTab::Settings => {
                let cur_lang = self.ui_state.language;
                let lang_lbl = |pref: LanguagePref, txt: &str| -> String {
                    if cur_lang == pref {
                        format!("● {txt}")
                    } else {
                        format!("  {txt}")
                    }
                };
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    .child(div().text_size(px(13.0)).child(s.settings_header))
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
                            .child(btn(s.save_display_name, "btn-save-name").on_click(cx.listener(
                                |v, _, _, cx| {
                                    let name = v.display_name_input.read(cx).text().trim().to_string();
                                    if !name.is_empty() {
                                        let _ = v.cmd_tx.send(DaemonCmd::SetDisplayName {
                                            display_name: name,
                                        });
                                        cx.notify();
                                    }
                                },
                            ))),
                    )
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(div().text_size(px(12.0)).child(s.language_label))
                    .child(
                        btn(lang_lbl(LanguagePref::Auto, s.lang_auto), "lang-auto").on_click(
                            cx.listener(|v, _, _, cx| v.set_language(LanguagePref::Auto, cx)),
                        ),
                    )
                    .child(
                        btn(lang_lbl(LanguagePref::EnUs, s.lang_en_us), "lang-en").on_click(
                            cx.listener(|v, _, _, cx| v.set_language(LanguagePref::EnUs, cx)),
                        ),
                    )
                    .child(
                        btn(lang_lbl(LanguagePref::ZhHans, s.lang_zh_hans), "lang-zh").on_click(
                            cx.listener(|v, _, _, cx| v.set_language(LanguagePref::ZhHans, cx)),
                        ),
                    )
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(div().text_size(px(12.0)).text_color(rgb(0x38bdf8)).child(s.version_header))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(0xe2e8f0))
                            .child(format!("{}: GPUI · v{} ({})", s.gui_version_label, UI_BUILD_VERSION, UI_GIT_SHA)),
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
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(if self.route_has_hijack { rgb(0xf87171) } else { rgb(0x86efac) })
                            .child(s.route_diag_header),
                    )
                    .child(btn(s.diagnose_routes, "btn-diag-routes").on_click(cx.listener(|v, _, _, cx| {
                        let _ = v.cmd_tx.send(DaemonCmd::DiagnoseRoutes);
                        cx.notify();
                    })))
                    .when(!self.route_diag_summary.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(0xcbd5e1))
                                .child(self.route_diag_summary.clone()),
                        )
                    })
                    .when(!self.route_diag_json.is_empty(), |el| {
                        let snippet = self.route_diag_json.clone();
                        el.child(btn(s.copy_snippet, "btn-copy-sb").on_click(cx.listener(move |v, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(snippet.clone()));
                            v.action_banner = v.strings().text_copied.into();
                            cx.notify();
                        })))
                    })
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(0x94a3b8))
                            .child(s.settings_notifications_note),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(0x94a3b8))
                            .child(s.settings_shortcuts_note),
                    )
            }
        };

        let cmd_reconn = self.cmd_tx.clone();
        let cmd_ref = self.cmd_tx.clone();
        let cmd_init = self.cmd_tx.clone();
        let cmd_inv = self.cmd_tx.clone();
        let cmd_dial = self.cmd_tx.clone();
        let cmd_vj = self.cmd_tx.clone();
        let cmd_vm = self.cmd_tx.clone();
        let cmd_ss = self.cmd_tx.clone();
        let cmd_sw = self.cmd_tx.clone();
        let ch_ref = cur_ch.clone();
        let sq_ref = search_q.clone();

        // Chat viewport (ScrollHandle + Load Older Button + Sticky Date + Jump FAB)
        let chat_scroll_list = div()
            .id("chat-scroll")
            .track_scroll(&self.chat_scroll_handle)
            .on_scroll(cx.listener(|_, _, _, cx| {
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .gap(px(10.0))
            .pr(px(12.0))
            .when(self.has_older_messages, |el| {
                el.child(
                    div().flex().justify_center().child(
                        btn(format!("↑ {}", s.load_older_messages), "btn-load-older").on_click(
                            cx.listener(|v, _, _, cx| {
                                if let Some(oldest) = v.messages.first() {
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

                let initial = sender_initial(&m.sender);
                let mut hdr = div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(11.0))
                                    .bg(if m.is_self { rgb(0x0369a1) } else { rgb(0x243247) })
                                    .text_size(px(11.0))
                                    .text_color(rgb(0xf0f9ff))
                                    .child(initial),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(if m.is_self { rgb(0x7dd3fc) } else { rgb(0x60a5fa) })
                                    .child(m.sender.clone()),
                            )
                            .child(
                                div()
                                    .id(("msg-ts", idx))
                                    .cursor_pointer()
                                    .text_size(px(11.0))
                                    .text_color(rgb(0x64748b))
                                    .hover(|st| st.text_color(rgb(0x93c5fd)))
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
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xfbbf24))
                                    .child(tag_str),
                            ),
                    );
                if !m.is_deleted {
                    let mut right_btns = div().flex().flex_row().items_center().gap(px(2.0));
                    let r_eid = m.event_id.clone();
                    let r_sender = m.sender.clone();
                    let r_prev: String = if !m.body.trim().is_empty() {
                        m.body.replace('\n', " ").chars().take(60).collect()
                    } else if !m.attachment_filename.is_empty() {
                        format!("[Image] {}", m.attachment_filename)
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
                        let del_id = m.event_id.clone();
                        let tx_del = self.cmd_tx.clone();
                        right_btns = right_btns
                            .child(btn_ghost(s.edit, ("msg-ed", idx), false).on_click(cx.listener(
                                move |v, _, win, cx| {
                                    v.reply_target = None;
                                    v.editing_target = Some((eid.clone(), short.clone()));
                                    v.composer_input.update(cx, |i, cx| {
                                        i.set_text(body_str.clone(), win, cx);
                                    });
                                    cx.notify();
                                },
                            )))
                            .child(btn_ghost(s.delete, ("msg-dl", idx), true).on_click(
                                move |_, _, _| {
                                    let _ = tx_del.send(DaemonCmd::DeleteMessage {
                                        event_id: del_id.clone(),
                                    });
                                },
                            ));
                    }
                    hdr = hdr.child(right_btns);
                }

                let mut body_col = div().flex().flex_col().w_full().min_w_0().gap(px(5.0)).pl(px(30.0));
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
                if !m.is_deleted && m.is_image() {
                    if m.attachment_ready && !m.attachment_local_path.is_empty() {
                        let open_p = m.attachment_local_path.clone();
                        body_col = body_col.child(
                            div()
                                .id(("msg-img", idx))
                                .cursor_pointer()
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .border_1()
                                .border_color(rgb(0x2b3a52))
                                .max_w(px(320.0))
                                .max_h(px(240.0))
                                .on_click(move |_, _, _| {
                                    open_file_native(&open_p);
                                })
                                .child(
                                    img(PathBuf::from(&m.attachment_local_path))
                                        .max_w(px(320.0))
                                        .max_h(px(240.0))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        );
                    } else if !m.attachment_file_id.is_empty() {
                        let tx_f = self.cmd_tx.clone();
                        let fid = m.attachment_file_id.clone();
                        let fname = m.attachment_filename.clone();
                        body_col = body_col.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(0x94a3b8))
                                        .child(format!(
                                            "🖼 {} ({})",
                                            m.attachment_filename, s.image_loading
                                        )),
                                )
                                .child(btn(s.fetch, ("msg-img-f", idx)).on_click(move |_, _, _| {
                                    let _ = tx_f.send(DaemonCmd::FetchFile {
                                        file_id: fid.clone(),
                                        filename: fname.clone(),
                                    });
                                })),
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
                                        .rounded(px(6.0))
                                        .bg(rgb(0x0d1420))
                                        .border_1()
                                        .border_color(rgb(0x2b3a52))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .justify_between()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(0x94a3b8))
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
                                            .bg(rgb(0x162236))
                                            .border_l_2()
                                            .border_color(rgb(0x38bdf8))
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
                                                    .text_color(rgb(0x60a5fa))
                                                    .child(b.clone()),
                                            )
                                            .child(div().flex_1().min_w_0().child(entity.clone())),
                                    );
                                } else {
                                    body_col =
                                        body_col.child(div().w_full().min_w_0().child(entity.clone()));
                                }
                            }
                        }
                    }
                    if !m.links.is_empty() {
                        let mut links_row = div().flex().flex_row().flex_wrap().gap(px(6.0)).pt(px(2.0));
                        for (lidx, (lbl, url)) in m.links.iter().enumerate() {
                            let url_open = url.clone();
                            links_row = links_row.child(
                                div()
                                    .id(("msg-link", idx * 100 + lidx))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(0x0c2438))
                                    .border_1()
                                    .border_color(rgb(0x0284c7))
                                    .text_size(px(11.0))
                                    .text_color(rgb(0x38bdf8))
                                    .cursor_pointer()
                                    .hover(|st| st.bg(rgb(0x164e63)))
                                    .on_click(move |_, _, _| {
                                        open_url_native(&url_open);
                                    })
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
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(10.0))
                    .bg(if is_highlighted {
                        rgb(0x163459)
                    } else if m.is_self {
                        rgb(0x0f213a)
                    } else {
                        rgb(0x121a29)
                    })
                    .border_1()
                    .border_color(if is_highlighted {
                        rgb(0x38bdf8)
                    } else if m.is_self {
                        rgb(0x1e3d66)
                    } else {
                        rgb(0x1e2b3f)
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, _, _, cx| {
                            v.context_menu = Some(ContextMenuTarget::Message { msg_idx: idx });
                            cx.notify();
                        }),
                    )
                    .child(hdr)
                    .child(body_col)
            }));

        let mut chat_viewport = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(chat_scroll_list);

        // Visible vertical scrollbar for chat message list
        {
            let max_y: f32 = self.chat_scroll_handle.max_offset().y.into();
            let vp_h: f32 = self.chat_scroll_handle.bounds().size.height.into();
            let off_y: f32 = self.chat_scroll_handle.offset().y.into();
            if max_y > 2.0 && vp_h > 20.0 {
                let track_h = (vp_h - 8.0).max(20.0);
                let total_h = vp_h + max_y;
                let thumb_h = ((vp_h / total_h) * track_h).clamp(26.0, track_h);
                let frac = ((-off_y).clamp(0.0, max_y) / max_y).clamp(0.0, 1.0);
                let thumb_top = frac * (track_h - thumb_h);
                chat_viewport = chat_viewport.child(
                    div()
                        .absolute()
                        .top(px(4.0))
                        .right(px(2.0))
                        .bottom(px(4.0))
                        .w(px(6.0))
                        .rounded(px(3.0))
                        .bg(rgba(0x1e293b88))
                        .child(
                            div()
                                .absolute()
                                .top(px(thumb_top))
                                .left_0()
                                .right_0()
                                .h(px(thumb_h))
                                .rounded(px(3.0))
                                .bg(rgba(0x64748bcc)),
                        ),
                );
            }
        }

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
                            .bg(rgb(0x131d2f))
                            .border_1()
                            .border_color(rgb(0x334155))
                            .text_size(px(12.0))
                            .text_color(rgb(0xe2e8f0))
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
                        rgb(0x2563eb)
                    } else {
                        rgb(0x334155)
                    })
                    .border_1()
                    .border_color(rgb(0x60a5fa))
                    .text_size(px(13.0))
                    .text_color(rgb(0xffffff))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(|v, _, _, cx| {
                        cx.stop_propagation();
                        v.chat_at_bottom = true;
                        v.unread_below = 0;
                        v.notifier.dismiss_channel(&v.active_channel);
                        v.chat_scroll_handle.scroll_to_bottom();
                        cx.notify();
                    }))
                    .child(fab_label),
            );
        }

        let mut center_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .p(px(8.0))
            .gap(px(8.0))
            .rounded(px(6.0))
            .bg(rgb(0x131720))
            .border_1()
            .border_color(rgb(0x283140))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .child(format!("#{cur_ch} — {}", s.chat_header_suffix)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .when(cur_ch != "general", |el| {
                                el.child(btn(s.delete_channel_btn, "btn-prompt-del-ch").on_click(
                                    cx.listener(|v, _, _, cx| {
                                        v.confirm_delete_channel = true;
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(div().w(px(210.0)).child(self.search_input.clone())),
                    ),
            )
            .when(self.confirm_delete_channel && cur_ch != "general", |el| {
                let del_ch1 = cur_ch.clone();
                let del_ch2 = cur_ch.clone();
                el.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(0xfbbf24))
                                .child(format!("{} #{cur_ch}?", s.delete_channel_prompt_prefix)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(4.0))
                                .child(btn(s.keep_messages_general, "btn-del-ch-keep").on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.confirm_delete_channel = false;
                                        v.active_channel = "general".into();
                                        v.editing_target = None;
                                        v.chat_needs_initial_scroll = true;
                                        let _ = v.cmd_tx.send(DaemonCmd::DeleteChannel {
                                            channel_id: del_ch1.clone(),
                                            move_messages_to_general: true,
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(btn(s.delete_messages, "btn-del-ch-purge").on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.confirm_delete_channel = false;
                                        v.active_channel = "general".into();
                                        v.editing_target = None;
                                        v.chat_needs_initial_scroll = true;
                                        let _ = v.cmd_tx.send(DaemonCmd::DeleteChannel {
                                            channel_id: del_ch2.clone(),
                                            move_messages_to_general: false,
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(btn(s.cancel, "btn-del-ch-cancel").on_click(cx.listener(
                                    |v, _, _, cx| {
                                        v.confirm_delete_channel = false;
                                        cx.notify();
                                    },
                                ))),
                        ),
                )
            })
            .child(chat_viewport);

        if let Some((_, short_id)) = &self.editing_target {
            center_col = center_col.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.0))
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
            center_col = center_col.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.0))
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
        if let Some(ref img_p) = self.pending_image_path {
            let fname = std::path::Path::new(img_p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(img_p)
                .to_string();
            center_col = center_col.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0x86efac))
                            .child(format!("🖼 {}: {fname}", s.image_attached_prefix)),
                    )
                    .child(btn("✕", "btn-clear-img").on_click(cx.listener(|v, _, _, cx| {
                        v.pending_image_path = None;
                        cx.notify();
                    }))),
            );
        }

        // Right-Click Context Menu Bar for Chat Messages & Text Inputs
        if let Some(target) = self.context_menu.clone() {
            let mut mrow = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(rgb(0x1b2435))
                .border_1()
                .border_color(rgb(0x38bdf8));
            let mut actions_row = div().flex().flex_row().gap(px(6.0));
            match target {
                ContextMenuTarget::Composer
                | ContextMenuTarget::Search
                | ContextMenuTarget::Invite
                | ContextMenuTarget::Upload => {
                    let inp_ent = match target {
                        ContextMenuTarget::Composer => self.composer_input.clone(),
                        ContextMenuTarget::Search => self.search_input.clone(),
                        ContextMenuTarget::Invite => self.invite_input.clone(),
                        ContextMenuTarget::Upload => self.upload_path_input.clone(),
                        _ => unreachable!(),
                    };
                    let i_undo = inp_ent.clone();
                    let i_redo = inp_ent.clone();
                    let i_cut = inp_ent.clone();
                    let i_cp = inp_ent.clone();
                    let i_ps = inp_ent.clone();
                    let i_sa = inp_ent.clone();
                    actions_row = actions_row
                        .child(btn(s.menu_undo, "ctx-undo").on_click(cx.listener(
                            move |v, _, win, cx| {
                                i_undo.update(cx, |i, cx| {
                                    i.undo_edit(win, cx);
                                });
                                v.context_menu = None;
                                cx.notify();
                            },
                        )))
                        .child(btn(s.menu_redo, "ctx-redo").on_click(cx.listener(
                            move |v, _, win, cx| {
                                i_redo.update(cx, |i, cx| {
                                    i.redo_edit(win, cx);
                                });
                                v.context_menu = None;
                                cx.notify();
                            },
                        )))
                        .child(btn(s.menu_cut, "ctx-cut").on_click(cx.listener(
                            move |v, _, win, cx| {
                                i_cut.update(cx, |i, cx| {
                                    i.cut_selected(win, cx);
                                });
                                v.context_menu = None;
                                cx.notify();
                            },
                        )))
                        .child(btn(s.menu_copy, "ctx-copy").on_click(cx.listener(
                            move |v, _, _, cx| {
                                i_cp.update(cx, |i, cx| {
                                    i.copy_selected_or_all(cx);
                                });
                                v.context_menu = None;
                                cx.notify();
                            },
                        )))
                        .child(btn(s.menu_paste, "ctx-paste").on_click(cx.listener(
                            move |v, _, win, cx| {
                                i_ps.update(cx, |i, cx| {
                                    i.paste_clipboard(win, cx);
                                });
                                v.context_menu = None;
                                cx.notify();
                            },
                        )))
                        .child(btn(s.menu_select_all, "ctx-selall").on_click(cx.listener(
                            move |v, _, win, cx| {
                                i_sa.update(cx, |i, cx| {
                                    i.select_all_text(win, cx);
                                });
                                v.context_menu = None;
                                cx.notify();
                            },
                        )));
                }
                ContextMenuTarget::Message { msg_idx } => {
                    if let Some(m) = self.messages.get(msg_idx) {
                        if let Some(sel) = m.selected_text(cx) {
                            let cp_txt = s.text_copied;
                            actions_row = actions_row.child(btn(s.menu_copy, "ctx-m-sel").on_click(
                                cx.listener(move |v, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(sel.clone()));
                                    v.action_banner = cp_txt.into();
                                    v.context_menu = None;
                                    cx.notify();
                                }),
                            ));
                        }
                        if !m.body.is_empty() {
                            let body_c = m.body.clone();
                            let cp_txt = s.text_copied;
                            actions_row = actions_row.child(
                                btn(s.menu_copy_message, "ctx-m-all").on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            body_c.clone(),
                                        ));
                                        v.action_banner = cp_txt.into();
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        if let Some(code) = m.first_code_block() {
                            let code_c = code.to_string();
                            let cp_txt = s.code_copied;
                            actions_row = actions_row.child(
                                btn(s.menu_copy_code, "ctx-m-code").on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code_c.clone(),
                                        ));
                                        v.action_banner = cp_txt.into();
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        let eid_ts = m.event_id.clone();
                        actions_row = actions_row.child(
                            btn(s.menu_toggle_timestamp, "ctx-m-ts").on_click(cx.listener(
                                move |v, _, _, cx| {
                                    if !v.expanded_timestamps.remove(&eid_ts) {
                                        v.expanded_timestamps.insert(eid_ts.clone());
                                    }
                                    v.context_menu = None;
                                    cx.notify();
                                },
                            )),
                        );
                        if m.is_self && !m.is_deleted {
                            let eid = m.event_id.clone();
                            let short = m.short_id.clone();
                            let body_s = m.body.clone();
                            let del_id = m.event_id.clone();
                            actions_row = actions_row
                                .child(btn(s.edit, "ctx-m-ed").on_click(cx.listener(
                                    move |v, _, win, cx| {
                                        v.editing_target = Some((eid.clone(), short.clone()));
                                        v.composer_input.update(cx, |i, cx| {
                                            i.set_text(body_s.clone(), win, cx);
                                        });
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )))
                                .child(btn(s.delete, "ctx-m-del").on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        let _ = v.cmd_tx.send(DaemonCmd::DeleteMessage {
                                            event_id: del_id.clone(),
                                        });
                                        v.context_menu = None;
                                        cx.notify();
                                    },
                                )));
                        }
                    }
                }
            }
            mrow = mrow
                .child(actions_row)
                .child(btn("✕", "ctx-close").on_click(cx.listener(|v, _, _, cx| {
                    v.context_menu = None;
                    cx.notify();
                })));
            center_col = center_col.child(mrow);
        }

        center_col = center_col.child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .gap(px(8.0))
                .p(px(6.0))
                .rounded(px(10.0))
                .bg(rgb(0x0d1320))
                .border_1()
                .border_color(rgb(0x23324a))
                .child(
                    div()
                        .id("btn-pick-img")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(11.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(rgb(0x162438))
                        .border_1()
                        .border_color(rgb(0x2a3f5c))
                        .text_size(px(12.0))
                        .text_color(rgb(0x38bdf8))
                        .cursor_pointer()
                        .hover(|st| st.bg(rgb(0x1e3a5f)).border_color(rgb(0x38bdf8)))
                        .on_click(cx.listener(|_v, _, _, cx| {
                            cx.spawn(async move |this, cx| {
                                let picked = cx
                                    .background_executor()
                                    .spawn(async move { pick_image_file() })
                                    .await;
                                if let Some(p) = picked {
                                    let _ = this.update(cx, |view, cx| {
                                        view.pending_image_path = Some(p);
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        }))
                        .child(format!("+ {}", s.send_image)),
                )
                .child(div().flex_1().min_w_0().child(self.composer_input.clone()))
                .child(
                    div()
                        .id("btn-send-chat")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(14.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .bg(rgb(0x2563eb))
                        .border_1()
                        .border_color(rgb(0x3b82f6))
                        .text_size(px(12.5))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .hover(|st| st.bg(rgb(0x1d4ed8)))
                        .on_click(cx.listener(|v, _, win, cx| {
                            let trimmed = v.composer_input.read(cx).text().trim().to_string();
                            let img = v.pending_image_path.take().unwrap_or_default();
                            if !trimmed.is_empty() || !img.is_empty() {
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
                                        local_image_path: img,
                                    });
                                }
                                v.notifier.dismiss_channel(&v.active_channel);
                                v.composer_input.update(cx, |i, cx| i.clear(win, cx));
                                cx.notify();
                            }
                        }))
                        .child(if self.editing_target.is_some() { s.save } else { s.send }),
                ),
        );

        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(8.0))
            .gap(px(8.0))
            // Top bar
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb(0x161b26))
                    .border_1()
                    .border_color(rgb(0x2d3748))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(rgb(0x38bdf8))
                                    .child(conn_status_text),
                            )
                            .child(div().text_size(px(12.0)).child(node_text)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(0x94a3b8))
                                    .child(format!("GPUI 0.3 | {scale:.2}x ({phys_w}x{phys_h})")),
                            )
                            .child(btn(
                                if self.forza_mode {
                                    format!("● {}", s.nav_forza)
                                } else {
                                    format!("🏎 {}", s.nav_forza)
                                },
                                "btn-forza-mode",
                            ).on_click(cx.listener(|v, _, _, cx| {
                                v.forza_mode = !v.forza_mode;
                                if v.forza_mode {
                                    let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                        action: "get_state".into(),
                                        demo_hz: v.forza.demo_hz,
                                        game_profile: String::new(),
                                        use_imperial: None,
                                        recording: None,
                                        channel_id: v.active_channel.clone(),
                                    });
                                } else {
                                    v.forza.rate.reset();
                                }
                                cx.notify();
                            })))
                            .child(btn(s.reconnect, "btn-reconn").on_click(move |_, _, _| {
                                let _ = cmd_reconn.send(DaemonCmd::Reconnect);
                            }))
                            .child(btn(s.refresh, "btn-refresh").on_click(move |_, _, _| {
                                let _ = cmd_ref.send(DaemonCmd::Refresh {
                                    channel_id: ch_ref.clone(),
                                    search_query: sq_ref.clone(),
                                    refresh_adapters: false,
                                });
                            })),
                    ),
            )
            // Main 3-column layout
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    // Left: Channels + Peers + Invites
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(275.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(px(8.0))
                            .gap(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x131720))
                            .border_1()
                            .border_color(rgb(0x283140))
                            .child(div().text_size(px(13.0)).child(s.channels))
                            .child(
                                div()
                                    .id("ch-scroll")
                                    .flex()
                                    .flex_col()
                                    .h(px(110.0))
                                    .overflow_y_scroll()
                                    .gap(px(4.0))
                                    .children(self.channels.iter().enumerate().map(|(idx, c)| {
                                        let is_active = c.id == self.active_channel;
                                        let cid = c.id.clone();
                                        div()
                                            .id(("ch-btn", idx))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(7.0))
                                            .bg(if is_active {
                                                rgb(0x142845)
                                            } else {
                                                rgb(0x111827)
                                            })
                                            .border_1()
                                            .border_color(if is_active {
                                                rgb(0x38bdf8)
                                            } else {
                                                rgb(0x1c2638)
                                            })
                                            .text_size(px(12.5))
                                            .text_color(if is_active {
                                                rgb(0xe0f2fe)
                                            } else {
                                                rgb(0xb8c5d6)
                                            })
                                            .cursor_pointer()
                                            .hover(move |st| {
                                                if is_active {
                                                    st.bg(rgb(0x193257))
                                                } else {
                                                    st.bg(rgb(0x1a2436)).text_color(rgb(0xf1f5f9))
                                                }
                                            })
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                if cid != v.active_channel {
                                                    v.save_scroll_state();
                                                    v.active_channel = cid.clone();
                                                    v.editing_target = None;
                                                    v.confirm_delete_channel = false;
                                                    v.context_menu = None;
                                                    v.unread_below = 0;
                                                    v.chat_needs_initial_scroll = true;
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
                                                }
                                            }))
                                            .child(format!("# {}", c.name))
                                    })),
                            )
                            .child(self.new_channel_input.clone())
                            .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_between()
                                    .items_center()
                                    .child(div().text_size(px(13.0)).child(s.peers_header))
                                    .child(btn(s.dial, "btn-dial-left").on_click(move |_, _, _| {
                                        let _ = cmd_dial.send(DaemonCmd::ReconnectPeers);
                                    })),
                            )
                            .child(
                                div()
                                    .id("peers-scroll")
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .gap(px(6.0))
                                    .children(self.peers.iter().enumerate().map(|(pidx, p)| {
                                        let display = if p.is_self {
                                            format!("{} {}", p.display_name, s.self_suffix)
                                        } else {
                                            p.display_name.clone()
                                        };
                                        let role = if p.is_light { s.role_light } else { s.role_full };
                                        let nid = p.node_id.clone();
                                        let tx_rm = self.cmd_tx.clone();
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(7.0))
                                            .bg(rgb(0x111a29))
                                            .border_1()
                                            .border_color(if p.online {
                                                rgb(0x1f3649)
                                            } else {
                                                rgb(0x1c2536)
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.0))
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
                                                                    .text_color(if p.online {
                                                                        rgb(0x22c55e)
                                                                    } else {
                                                                        rgb(0x64748b)
                                                                    })
                                                                    .child(if p.online {
                                                                        "●"
                                                                    } else {
                                                                        "○"
                                                                    }),
                                                            )
                                                            .child(div().text_size(px(12.5)).child(display))
                                                            .child(
                                                                div()
                                                                    .px(px(4.0))
                                                                    .py(px(1.0))
                                                                    .rounded(px(4.0))
                                                                    .bg(rgb(0x17253b))
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(0x93c5fd))
                                                                    .whitespace_nowrap()
                                                                    .child(role),
                                                            ),
                                                    )
                                                    .when(!p.is_self, |row_el| {
                                                        row_el.child(
                                                            btn_ghost("✕", ("btn-rm-peer", pidx), true)
                                                                .on_click(move |_, _, _| {
                                                                    let _ = tx_rm.send(
                                                                        DaemonCmd::RemovePeer {
                                                                            node_id: nid.clone(),
                                                                        },
                                                                    );
                                                                }),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0x94a3b8))
                                                    .child(format!(
                                                        "{}ms | MTU {}",
                                                        p.rtt_ms, p.effective_mtu
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x64748b))
                                                    .child(p.endpoints.clone()),
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.0))
                                    .child(btn(s.init_cluster, "btn-init").on_click(
                                        move |_, _, _| {
                                            let _ = cmd_init.send(DaemonCmd::InitCluster);
                                        },
                                    ))
                                    .child(btn(s.new_invite, "btn-new-inv").on_click(
                                        move |_, _, _| {
                                            let _ = cmd_inv.send(DaemonCmd::CreateInvite);
                                        },
                                    )),
                            )
                            .child(div().text_size(px(10.0)).text_color(rgb(0x94a3b8)).child(
                                if self.last_invite.is_empty() {
                                    SharedString::from(s.invite_none)
                                } else {
                                    self.last_invite.clone()
                                },
                            ))
                            .child(self.invite_input.clone()),
                    )
                    // Center: Chat + Markdown + Scroll FAB + Context Menu + Multiline Composer
                    .when(!self.forza_mode, |el| el.child(center_col))
                    // Forza dual-mode stage (replaces left/right rails; keeps chat permanently visible on right or mirrored left!)
                    .when(self.forza_mode, |el| {
                        let fz_snap = self.forza.snapshot();
                        let ports_str = self
                            .forza_udp_ports
                            .iter()
                            .map(|p| p.to_string())
                            .collect::<Vec<_>>()
                            .join(",");
                        let live_txt = if self.forza.streaming {
                            format!(
                                "● {} | VSync {:.0} | Draw {:.0} | UDP {:.0} Hz ({})",
                                s.forza_live,
                                self.forza.rate.vsync_hz,
                                self.forza.rate.draw_hz,
                                self.forza.hdr.udp_hz(),
                                self.forza.hdr.udp_packets_total.max(self.forza_packets_total)
                            )
                        } else if self.forza.udp_listening {
                            format!("○ {} | UDP {ports_str}", s.forza_idle)
                        } else {
                            format!("○ {}", s.forza_idle)
                        };
                        let stage = div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(0x131720))
                                    .border_1()
                                    .border_color(rgb(0x283140))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(0xe2e8f0))
                                                    .whitespace_nowrap()
                                                    .overflow_hidden()
                                                    .child(self.forza.car_badge()),
                                            )
                                            .child(btn(
                                                if self.forza.dual_pk_mode { s.forza_single_view } else { s.forza_dual_pk_view },
                                                "fz-pk",
                                            ).on_click(cx.listener(|v, _, _, cx| {
                                                v.forza.dual_pk_mode = !v.forza.dual_pk_mode;
                                                cx.notify();
                                            }))),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .whitespace_nowrap()
                                                    .text_color(if self.forza.streaming { rgb(0x23e685) } else { rgb(0x94a3b8) })
                                                    .child(live_txt),
                                            )
                                            .child(btn(s.forza_send_report, "fz-report").on_click(cx.listener(|v, _, _, cx| {
                                                let _ = v.cmd_tx.send(DaemonCmd::ForzaAction {
                                                    action: "send_report".into(),
                                                    demo_hz: v.forza.demo_hz,
                                                    game_profile: String::new(),
                                                    use_imperial: None,
                                                    recording: None,
                                                    channel_id: v.active_channel.clone(),
                                                });
                                                cx.notify();
                                            })))
                                            .child(btn(s.forza_hud, "fz-hud").on_click(cx.listener(|v, _, _, _| {
                                                spawn_forza_hud_process(v.forza.shm_path.as_deref());
                                            })))
                                            .child(btn(s.forza_controls, "fz-ctrl").on_click(cx.listener(|v, _, _, cx| {
                                                v.forza.show_controls = !v.forza.show_controls;
                                                cx.notify();
                                            }))),
                                    ),
                            )
                            .when(self.forza.show_controls, |st_el| {
                                let udp_act = if self.forza.udp_listening { "stop_udp" } else { "start_udp" };
                                let demo_act = if self.forza.demo_active && !self.forza.demo_dual { "stop_demo" } else { "start_demo" };
                                let dual_act = if self.forza.demo_active && self.forza.demo_dual { "stop_demo" } else { "start_demo_dual" };
                                let hz_cur = self.forza.demo_hz;
                                st_el.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .child(btn(if self.forza.udp_listening { s.forza_udp_stop } else { s.forza_udp_start }, "fz-udp").on_click(cx.listener(move |v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: udp_act.into(), demo_hz: hz_cur, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn(if self.forza.demo_active && !self.forza.demo_dual { s.forza_demo_stop } else { s.forza_demo_single }, "fz-d1").on_click(cx.listener(move |v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: demo_act.into(), demo_hz: hz_cur, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn(if self.forza.demo_active && self.forza.demo_dual { s.forza_demo_stop } else { s.forza_demo_dual }, "fz-d2").on_click(cx.listener(move |v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: dual_act.into(), demo_hz: hz_cur, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn("60Hz", "fz-60").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "start_demo".into(), demo_hz: 60, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn("120Hz", "fz-120").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "start_demo".into(), demo_hz: 120, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn("144Hz", "fz-144").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "start_demo".into(), demo_hz: 144, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn("240Hz", "fz-240").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "start_demo".into(), demo_hz: 240, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn(format!("{}:{}", s.forza_profile_label, self.forza_game_profile.to_ascii_uppercase()), "fz-prof").on_click(cx.listener(|v, _, _, cx| {
                                            let order = ["auto", "fh6", "fh5", "fh4", "fm"];
                                            let idx = order.iter().position(|&p| p.eq_ignore_ascii_case(&v.forza_game_profile)).unwrap_or(0);
                                            let next = order[(idx + 1) % order.len()].to_string();
                                            v.forza_game_profile = next.clone();
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "set_options".into(), demo_hz: v.forza.demo_hz, game_profile: next, use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn(if self.forza.use_imperial { s.forza_units_imperial } else { s.forza_units_metric }, "fz-unit").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "set_options".into(), demo_hz: v.forza.demo_hz, game_profile: String::new(), use_imperial: Some(!v.forza.use_imperial), recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn(if self.forza.recording { s.forza_csv_stop } else { s.forza_csv_record }, "fz-rec").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "set_options".into(), demo_hz: v.forza.demo_hz, game_profile: String::new(), use_imperial: None, recording: Some(!v.forza.recording), channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        })))
                                        .child(btn(s.forza_reset_stats, "fz-rst").on_click(cx.listener(|v, _, _, cx| {
                                            let _ = v.cmd_tx.send(DaemonCmd::ForzaAction { action: "reset_stats".into(), demo_hz: v.forza.demo_hz, game_profile: String::new(), use_imperial: None, recording: None, channel_id: v.active_channel.clone() });
                                            cx.notify();
                                        }))),
                                )
                            })
                            .child(div().flex_1().w_full().min_h_0().rounded(px(6.0)).overflow_hidden().child(forza_view::render_forza_canvas(fz_snap)));
                        el.child(stage)
                    })
                    // Right: 4-Tab Utility Panel
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(355.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(px(8.0))
                            .gap(px(8.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x131720))
                            .border_1()
                            .border_color(rgb(0x283140))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.0))
                                    .child(
                                        btn_tab(
                                            s.tab_files,
                                            "tab-files",
                                            self.right_tab == RightTab::Files,
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.right_tab = RightTab::Files;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        btn_tab(
                                            s.tab_media,
                                            "tab-media",
                                            self.right_tab == RightTab::Media,
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.right_tab = RightTab::Media;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        btn_tab(
                                            s.tab_network,
                                            "tab-net",
                                            self.right_tab == RightTab::Network,
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.right_tab = RightTab::Network;
                                            let _ = v.cmd_tx.send(DaemonCmd::Refresh {
                                                channel_id: v.active_channel.clone(),
                                                search_query: v
                                                    .search_input
                                                    .read(cx)
                                                    .text()
                                                    .to_string(),
                                                refresh_adapters: true,
                                            });
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        btn_tab(
                                            s.tab_settings,
                                            "tab-settings",
                                            self.right_tab == RightTab::Settings,
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.right_tab = RightTab::Settings;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                            .child(right_body),
                    ),
            )
            // Bottom stateful bar
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb(0x161b26))
                    .border_1()
                    .border_color(rgb(0x2d3748))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .child(
                                btn_stateful(
                                    if self.voice_active {
                                        format!("● {}", s.leave_voice)
                                    } else {
                                        s.join_voice.to_string()
                                    },
                                    "btn-vj",
                                    if self.voice_active { 0x0d2b1d } else { 0x1a2333 },
                                    if self.voice_active { 0x22c55e } else { 0x2a384f },
                                    if self.voice_active { 0x86efac } else { 0xe2e8f0 },
                                    if self.voice_active { 0x143d2a } else { 0x25334a },
                                )
                                .on_click(move |_, _, _| {
                                    let _ = cmd_vj.send(DaemonCmd::VoiceAction {
                                        action: "toggle_join".into(),
                                        room_id: "general".into(),
                                        flag: false,
                                        volume: 1.0,
                                        vad_threshold_db: -45.0,
                                        quality_preset: String::new(),
                                        target_node_id: Vec::new(),
                                    });
                                }),
                            )
                            .child(
                                btn_stateful(
                                    if self.voice_muted {
                                        format!("🔇 {}", s.unmute)
                                    } else {
                                        s.mute.to_string()
                                    },
                                    "btn-vm",
                                    if self.voice_muted { 0x33220a } else { 0x1a2333 },
                                    if self.voice_muted { 0xf59e0b } else { 0x2a384f },
                                    if self.voice_muted { 0xfde68a } else { 0xe2e8f0 },
                                    if self.voice_muted { 0x472f0e } else { 0x25334a },
                                )
                                .on_click(move |_, _, _| {
                                    let _ = cmd_vm.send(DaemonCmd::VoiceAction {
                                        action: "toggle_mute".into(),
                                        room_id: "general".into(),
                                        flag: false,
                                        volume: 1.0,
                                        vad_threshold_db: -45.0,
                                        quality_preset: String::new(),
                                        target_node_id: Vec::new(),
                                    });
                                }),
                            )
                            .child(
                                btn_stateful(
                                    if self.screen_sharing {
                                        format!("■ {}", s.stop_share_short)
                                    } else {
                                        s.start_share_short.to_string()
                                    },
                                    "btn-ss",
                                    if self.screen_sharing { 0x3b131d } else { 0x1a2333 },
                                    if self.screen_sharing { 0xef4444 } else { 0x2a384f },
                                    if self.screen_sharing { 0xfca5a5 } else { 0xe2e8f0 },
                                    if self.screen_sharing { 0x521927 } else { 0x25334a },
                                )
                                .on_click(move |_, _, _| {
                                    let _ = cmd_ss.send(DaemonCmd::ScreenShareAction {
                                        action: "toggle_share".into(),
                                        bitrate_mbps: cur_br,
                                        fps: cur_fps,
                                    });
                                }),
                            )
                            .child(btn(s.watch_viewer, "btn-sw").on_click(move |_, _, _| {
                                let _ = cmd_sw.send(DaemonCmd::ScreenShareAction {
                                    action: "watch".into(),
                                    bitrate_mbps: cur_br,
                                    fps: cur_fps,
                                });
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(0x86efac))
                                    .child(telemetry_text),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xfde047))
                                    .child(self.action_banner.clone()),
                            ),
                    ),
            );

        root = root.child(content);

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
                    resize_handle(
                        "rz-tl",
                        ResizeEdge::TopLeft,
                        CursorStyle::ResizeUpLeftDownRight,
                    )
                    .top_0()
                    .left_0()
                    .w(px(10.0))
                    .h(px(10.0)),
                )
                .child(
                    resize_handle(
                        "rz-tr",
                        ResizeEdge::TopRight,
                        CursorStyle::ResizeUpRightDownLeft,
                    )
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

    std::thread::Builder::new()
        .name("wireloom-gpui-ipc".into())
        .spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(ipc_worker_loop(socket_path, cmd_rx, upd_tx));
        })
        .expect("spawn ipc thread");

    application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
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
        ]);

        let bounds = Bounds::centered(None, size(px(1340.0), px(860.0)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("org.wireloom.gpui".into()),
                #[cfg(target_os = "linux")]
                window_decorations: Some(gpui::WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    title: Some("WireLoom — GPUI 0.3".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| WireLoomGpuiView::new(cmd_tx.clone(), upd_rx.clone(), window, cx))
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
    loop {
        let mut client = match IpcClient::connect(
            &socket_path,
            "gpui",
            env!("CARGO_PKG_VERSION"),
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

        let _ = upd_tx.send(DaemonUpdate::Connected(
            client.hello_ack().daemon_version.clone(),
        ))
        .await;
        let mut events_rx = client.take_event_receiver();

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
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("#{channel_id}"))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, &channel_id, "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                    ))).await;
                                } else if let Some(err) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(err.message)).await;
                                }
                                if let Some(snap) = fetch_snapshot(&client, "general", "", false).await {
                                    let _ = upd_tx.send(snap).await;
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
                                    }).await;
                                } else if let Some(e) = r.error {
                                    let _ = upd_tx.send(DaemonUpdate::Banner(format!("[{}] {}", e.code, e.message))).await;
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
                                    }).await;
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
                            }).await;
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
        .map(|p| PeerView {
            node_id: p.node_id,
            display_name: p.display_name,
            is_self: p.is_self,
            is_light: p.role == NodeRole::Light as i32,
            online: p.state == ipc::PeerConnectionState::Online as i32,
            rtt_ms: p.rtt_ms,
            effective_mtu: p.effective_mtu,
            endpoints: p.endpoints.join(", "),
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

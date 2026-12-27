use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use iced::widget::{button, column, container, row, rule, scrollable, text, text_input};
use iced::{
    Color, Element, Event as IcedEvent, Fill, Length, Size, Subscription, Task, Theme, window,
};
use tokio::sync::mpsc;
use wireloom_daemon::{IpcClient, default_socket_path};
use wireloom_proto::ipc::v1::{
    self as ipc, CreateChannelRequest, CreateInviteRequest, DeleteChannelRequest,
    DeleteMessageRequest, EditMessageRequest, FetchFileRequest, GetStatusRequest,
    InitClusterRequest, JoinClusterRequest, ListAdaptersRequest, ListChannelsRequest,
    ListFilesRequest, ListMessagesRequest, ListPeersRequest, NodeRole, PutFileRequest,
    ReconnectPeersRequest, Request, ScreenShareActionRequest, SelectBindAdapterRequest,
    SendMessageRequest, VoiceActionRequest, event as ipc_event, request, response,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RightTab {
    Files,
    Media,
    Network,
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
    name: String,
    role: String,
    online: bool,
    metrics: String,
    endpoints: String,
}

#[derive(Clone, Debug)]
struct MessageView {
    event_id: Vec<u8>,
    short_id: String,
    channel_id: String,
    sender: String,
    timestamp: String,
    body: String,
    tag: String,
    is_deleted: bool,
    is_self: bool,
}

#[derive(Clone, Debug)]
struct FileView {
    file_id: Vec<u8>,
    short_id: String,
    filename: String,
    size_label: String,
    chunks_label: String,
    replicas: u32,
}

#[derive(Clone, Debug)]
struct AdapterView {
    ipv4: String,
    name: String,
    kind: String,
    ip_mtu: String,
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
        channels: Vec<ChannelView>,
        peers: Vec<PeerView>,
        messages: Vec<MessageView>,
        files: Vec<FileView>,
        adapters: Vec<AdapterView>,
    },
    ChatReceived(MessageView),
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
    ComposerChanged(String),
    SubmitChat,
    StartEdit {
        event_id: Vec<u8>,
        short_id: String,
        body: String,
    },
    CancelEdit,
    DeleteChat(Vec<u8>),
    InitCluster,
    CreateInvite,
    InviteInputChanged(String),
    JoinCluster,
    ReconnectPeers,
    SelectBindAdapter(String),
    SelectTab(RightTab),
    UploadPathChanged(String),
    UploadFile,
    FetchFile {
        file_id: Vec<u8>,
        filename: String,
    },
    SetBitrate(u32),
    SetFps(u32),
    CycleMediaTarget,
    VoiceAction(String),
    ScreenShareAction(String),
    RefreshAdapters,
    RuntimeEvent(IcedEvent),
}

struct App {
    socket_path: PathBuf,
    conn_epoch: u64,
    cmd_tx: Option<mpsc::UnboundedSender<DaemonCmd>>,
    connection_status: String,
    node_summary: String,
    scale_factor: f32,
    logical_size: Size,
    active_channel: String,
    channels: Vec<ChannelView>,
    new_channel_input: String,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    files: Vec<FileView>,
    adapters: Vec<AdapterView>,
    right_tab: RightTab,
    search_query: String,
    composer_text: String,
    editing_target: Option<(Vec<u8>, String)>,
    confirm_delete_channel: bool,
    upload_path_input: String,
    chunk_progress: String,
    invite_input: String,
    last_invite: String,
    voice_active: bool,
    voice_muted: bool,
    screen_sharing: bool,
    screen_watching: bool,
    screen_info: String,
    share_bitrate_mbps: u32,
    share_fps: u32,
    media_target_node_id: Vec<u8>,
    media_target_label: String,
    telemetry_summary: String,
    action_banner: String,
    ime_preedit_active: bool,
}

impl App {
    fn boot(socket_path: PathBuf) -> (Self, Task<Message>) {
        let app = Self {
            socket_path,
            conn_epoch: 1,
            cmd_tx: None,
            connection_status: "Connecting to wireloomd...".into(),
            node_summary: "Not connected".into(),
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
            files: Vec::new(),
            adapters: Vec::new(),
            right_tab: RightTab::Files,
            search_query: String::new(),
            composer_text: String::new(),
            editing_target: None,
            confirm_delete_channel: false,
            upload_path_input: String::new(),
            chunk_progress: String::new(),
            invite_input: String::new(),
            last_invite: String::new(),
            voice_active: false,
            voice_muted: false,
            screen_sharing: false,
            screen_watching: false,
            screen_info: "Idle".into(),
            share_bitrate_mbps: 50,
            share_fps: 60,
            media_target_node_id: Vec::new(),
            media_target_label: "All Peers (on-demand Watch)".into(),
            telemetry_summary: "Telemetry: Idle".into(),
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

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Daemon(upd) => match upd {
                DaemonUpdate::Connected {
                    daemon_version,
                    cmd_tx,
                } => {
                    self.connection_status = format!("Connected (v{daemon_version})");
                    self.cmd_tx = Some(cmd_tx);
                    self.refresh_now(true);
                }
                DaemonUpdate::Disconnected(reason) => {
                    self.connection_status = format!("Offline: {reason}");
                    self.cmd_tx = None;
                }
                DaemonUpdate::Snapshot {
                    node_summary,
                    channels,
                    peers,
                    messages,
                    files,
                    adapters,
                } => {
                    self.node_summary = node_summary;
                    if !channels.is_empty() {
                        self.channels = channels;
                    }
                    self.peers = peers;
                    self.messages = messages;
                    self.files = files;
                    self.adapters = adapters;
                }
                DaemonUpdate::ChatReceived(m) => {
                    if m.channel_id == self.active_channel && self.search_query.trim().is_empty() {
                        if let Some(existing) =
                            self.messages.iter_mut().find(|x| x.event_id == m.event_id)
                        {
                            *existing = m;
                        } else {
                            self.messages.push(m);
                        }
                    } else if m.channel_id == self.active_channel {
                        self.refresh_now(false);
                    }
                }
                DaemonUpdate::ChunkProgress(p) => self.chunk_progress = p,
                DaemonUpdate::VoiceState { active, muted } => {
                    self.voice_active = active;
                    self.voice_muted = muted;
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
                    self.screen_info = format!(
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
                    );
                }
                DaemonUpdate::Telemetry(t) => self.telemetry_summary = t,
                DaemonUpdate::Banner(b) => self.action_banner = b,
                DaemonUpdate::InviteGenerated(inv) => {
                    self.last_invite = inv;
                    self.refresh_now(false);
                }
            },
            Message::ReconnectIpc => {
                self.conn_epoch = self.conn_epoch.wrapping_add(1);
                self.connection_status = "Reconnecting...".into();
                self.cmd_tx = None;
            }
            Message::Refresh | Message::SearchSubmit => self.refresh_now(false),
            Message::RefreshAdapters => self.refresh_now(true),
            Message::SelectChannel(ch) => {
                self.active_channel = ch;
                self.editing_target = None;
                self.confirm_delete_channel = false;
                self.refresh_now(false);
            }
            Message::NewChannelChanged(s) => self.new_channel_input = s,
            Message::CreateChannel => {
                let raw = self.new_channel_input.trim().trim_start_matches('#');
                if !raw.is_empty() {
                    let id = raw.to_ascii_lowercase().replace(' ', "-");
                    self.active_channel = id.clone();
                    self.confirm_delete_channel = false;
                    self.new_channel_input.clear();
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
                    self.send_cmd(DaemonCmd::DeleteChannel {
                        channel_id: ch,
                        move_messages_to_general,
                    });
                }
            }
            Message::SearchChanged(q) => self.search_query = q,
            Message::ComposerChanged(s) => self.composer_text = s,
            Message::SubmitChat => {
                if self.ime_preedit_active {
                    return Task::none();
                }
                let trimmed = self.composer_text.trim().to_string();
                if trimmed.is_empty() {
                    return Task::none();
                }
                if let Some((target_id, _)) = self.editing_target.take() {
                    self.send_cmd(DaemonCmd::EditMessage {
                        event_id: target_id,
                        new_body: trimmed,
                    });
                } else {
                    self.send_cmd(DaemonCmd::SendMessage {
                        channel_id: self.active_channel.clone(),
                        body: trimmed,
                    });
                }
                self.composer_text.clear();
            }
            Message::StartEdit {
                event_id,
                short_id,
                body,
            } => {
                self.editing_target = Some((event_id, short_id));
                self.composer_text = body;
            }
            Message::CancelEdit => {
                self.editing_target = None;
                self.composer_text.clear();
            }
            Message::DeleteChat(event_id) => {
                self.send_cmd(DaemonCmd::DeleteMessage { event_id });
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
                if tab == RightTab::Network {
                    self.refresh_now(true);
                } else {
                    self.refresh_now(false);
                }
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
            Message::SetBitrate(mbps) => self.share_bitrate_mbps = mbps,
            Message::SetFps(fps) => self.share_fps = fps,
            Message::CycleMediaTarget => {
                let remote_peers: Vec<&PeerView> =
                    self.peers.iter().filter(|p| !p.is_self).collect();
                if remote_peers.is_empty() {
                    self.media_target_node_id.clear();
                    self.media_target_label = "All Peers (on-demand Watch)".into();
                } else if self.media_target_node_id.is_empty() {
                    let first = remote_peers[0];
                    self.media_target_node_id = first.node_id.clone();
                    self.media_target_label = first.name.clone();
                } else if let Some(pos) = remote_peers
                    .iter()
                    .position(|p| p.node_id == self.media_target_node_id)
                {
                    if pos + 1 < remote_peers.len() {
                        let next = remote_peers[pos + 1];
                        self.media_target_node_id = next.node_id.clone();
                        self.media_target_label = next.name.clone();
                    } else {
                        self.media_target_node_id.clear();
                        self.media_target_label = "All Peers (on-demand Watch)".into();
                    }
                } else {
                    self.media_target_node_id.clear();
                    self.media_target_label = "All Peers (on-demand Watch)".into();
                }
            }
            Message::VoiceAction(action) => self.send_cmd(DaemonCmd::VoiceAction {
                action,
                room_id: "general".into(),
            }),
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
                IcedEvent::Window(window::Event::Resized(sz)) => self.logical_size = sz,
                IcedEvent::Window(window::Event::Rescaled(scale)) => self.scale_factor = scale,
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
        let runtime_sub = iced::event::listen().map(Message::RuntimeEvent);
        Subscription::batch([daemon_sub, runtime_sub])
    }

    fn view(&self) -> Element<'_, Message> {
        let phys_w = (self.logical_size.width * self.scale_factor).round() as u32;
        let phys_h = (self.logical_size.height * self.scale_factor).round() as u32;

        let top_bar = container(
            column![
                row![
                    text(&self.connection_status)
                        .size(14)
                        .color(Color::from_rgb(0.22, 0.74, 0.97)),
                    text(&self.node_summary).size(13),
                    iced::widget::space::horizontal(),
                    text(format!(
                        "iced 0.14 | {:.2}x ({}x{})",
                        self.scale_factor, phys_w, phys_h
                    ))
                    .size(11)
                    .color(Color::from_rgb(0.60, 0.72, 0.85)),
                    button("Reconnect").on_press(Message::ReconnectIpc),
                    button("Refresh").on_press(Message::Refresh),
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
            let label = if ch.id == self.active_channel {
                format!("▸ #{}", ch.name)
            } else {
                format!("  #{}", ch.name)
            };
            ch_list = ch_list.push(
                button(text(label).size(13))
                    .width(Fill)
                    .on_press(Message::SelectChannel(ch.id.clone())),
            );
        }

        let mut peer_list = column![].spacing(6);
        for p in &self.peers {
            let dot = if p.online { "●" } else { "○" };
            let dot_col = if p.online {
                Color::from_rgb(0.13, 0.77, 0.37)
            } else {
                Color::from_rgb(0.58, 0.64, 0.72)
            };
            peer_list = peer_list.push(
                column![
                    row![
                        text(dot).color(dot_col),
                        text(&p.name).size(13),
                        text(&p.role)
                            .size(10)
                            .color(Color::from_rgb(0.58, 0.77, 0.99)),
                    ]
                    .spacing(6),
                    text(&p.metrics)
                        .size(11)
                        .color(Color::from_rgb(0.65, 0.70, 0.78)),
                    text(&p.endpoints)
                        .size(10)
                        .color(Color::from_rgb(0.45, 0.50, 0.58)),
                ]
                .spacing(2),
            );
        }

        let left_pane = container(
            column![
                text("Channels").size(14),
                scrollable(ch_list).height(Length::Fixed(130.0)),
                row![
                    text_input("new-channel", &self.new_channel_input)
                        .on_input(Message::NewChannelChanged)
                        .on_submit(Message::CreateChannel)
                        .size(12),
                    button("+").on_press(Message::CreateChannel),
                ]
                .spacing(4),
                rule::horizontal(1),
                row![
                    text("Peers (WireGuard / PEX)").size(14),
                    iced::widget::space::horizontal(),
                    button(text("Dial").size(11)).on_press(Message::ReconnectPeers),
                ]
                .spacing(4),
                scrollable(peer_list).height(Fill),
                rule::horizontal(1),
                row![
                    button(text("Init Cluster").size(12))
                        .width(Fill)
                        .on_press(Message::InitCluster),
                    button(text("New Invite").size(12))
                        .width(Fill)
                        .on_press(Message::CreateInvite),
                ]
                .spacing(6),
                text_input("wl1:... invite code", &self.last_invite).size(11),
                row![
                    text_input("Paste wl1:... invite", &self.invite_input)
                        .on_input(Message::InviteInputChanged)
                        .on_submit(Message::JoinCluster)
                        .size(11),
                    button("Join").on_press(Message::JoinCluster),
                ]
                .spacing(6),
            ]
            .spacing(6),
        )
        .width(Length::Fixed(280.0))
        .padding(8);

        // Center Pane: OpLog Chat + FTS5 Search + Edit/Delete + Composer
        let mut msg_list = column![].spacing(6);
        for m in &self.messages {
            let mut header = row![
                text(&m.sender)
                    .size(13)
                    .color(Color::from_rgb(0.38, 0.65, 0.98)),
                text(&m.timestamp)
                    .size(11)
                    .color(Color::from_rgb(0.45, 0.52, 0.63)),
                text(&m.tag)
                    .size(11)
                    .color(Color::from_rgb(0.98, 0.75, 0.14)),
                iced::widget::space::horizontal(),
            ]
            .spacing(6);
            if m.is_self && !m.is_deleted {
                header = header
                    .push(button(text("Edit").size(10)).on_press(Message::StartEdit {
                        event_id: m.event_id.clone(),
                        short_id: m.short_id.clone(),
                        body: m.body.clone(),
                    }))
                    .push(
                        button(text("Del").size(10))
                            .on_press(Message::DeleteChat(m.event_id.clone())),
                    );
            }
            msg_list = msg_list.push(column![header, text(&m.body).size(14)].spacing(2));
        }

        let mut ch_hdr = row![
            text(format!("#{} — Local-First OpLog Chat", self.active_channel)).size(14),
            iced::widget::space::horizontal(),
        ]
        .spacing(6);
        if self.active_channel != "general" {
            ch_hdr = ch_hdr.push(
                button(text("Del #ch").size(11)).on_press(Message::PromptDeleteChannel),
            );
        }
        ch_hdr = ch_hdr
            .push(
                text_input("CJK FTS5 搜索...", &self.search_query)
                    .on_input(Message::SearchChanged)
                    .on_submit(Message::SearchSubmit)
                    .width(Length::Fixed(190.0)),
            )
            .push(button("Search").on_press(Message::SearchSubmit));

        let mut center_col = column![ch_hdr].spacing(8);
        if self.confirm_delete_channel && self.active_channel != "general" {
            center_col = center_col.push(
                row![
                    text(format!("Delete #{}?", self.active_channel))
                        .size(12)
                        .color(Color::from_rgb(0.98, 0.75, 0.14)),
                    iced::widget::space::horizontal(),
                    button(text("Keep -> #general").size(11)).on_press(
                        Message::ConfirmDeleteChannel {
                            move_messages_to_general: true,
                        },
                    ),
                    button(text("Delete Messages").size(11)).on_press(
                        Message::ConfirmDeleteChannel {
                            move_messages_to_general: false,
                        },
                    ),
                    button(text("Cancel").size(11)).on_press(Message::CancelDeleteChannel),
                ]
                .spacing(6),
            );
        }
        center_col = center_col.push(scrollable(msg_list).height(Fill));

        if let Some((_, short_id)) = &self.editing_target {
            center_col = center_col.push(
                row![
                    text(format!("Editing message {short_id}"))
                        .size(12)
                        .color(Color::from_rgb(0.98, 0.75, 0.14)),
                    iced::widget::space::horizontal(),
                    button(text("Cancel Edit").size(11)).on_press(Message::CancelEdit),
                ]
                .spacing(6),
            );
        }

        let submit_label = if self.editing_target.is_some() {
            "Save"
        } else {
            "Send"
        };
        center_col = center_col.push(
            row![
                text_input(
                    "输入消息（Enter 发送，拼音组合态自动拦截防误发）...",
                    &self.composer_text
                )
                .on_input(Message::ComposerChanged)
                .on_submit(Message::SubmitChat),
                button(submit_label).on_press(Message::SubmitChat),
            ]
            .spacing(6),
        );

        let center_pane = container(center_col).width(Fill).padding(8);

        // Right Pane: Production 3-Tab Utility Panel (Files / Media / Network)
        let tab_bar = row![
            button(
                text(if self.right_tab == RightTab::Files {
                    "[Files]"
                } else {
                    "Files"
                })
                .size(12)
            )
            .width(Fill)
            .on_press(Message::SelectTab(RightTab::Files)),
            button(
                text(if self.right_tab == RightTab::Media {
                    "[Media]"
                } else {
                    "Media"
                })
                .size(12)
            )
            .width(Fill)
            .on_press(Message::SelectTab(RightTab::Media)),
            button(
                text(if self.right_tab == RightTab::Network {
                    "[Network]"
                } else {
                    "Network"
                })
                .size(12)
            )
            .width(Fill)
            .on_press(Message::SelectTab(RightTab::Network)),
        ]
        .spacing(4);

        let right_body: Element<'_, Message> = match self.right_tab {
            RightTab::Files => {
                let mut file_col = column![].spacing(6);
                for f in &self.files {
                    file_col = file_col.push(
                        column![
                            row![
                                text(&f.filename).size(13),
                                iced::widget::space::horizontal(),
                                button(text("Fetch").size(11)).on_press(Message::FetchFile {
                                    file_id: f.file_id.clone(),
                                    filename: f.filename.clone(),
                                }),
                            ]
                            .spacing(4),
                            text(format!(
                                "{} | {} | {} | RF={} replicas",
                                f.short_id, f.size_label, f.chunks_label, f.replicas
                            ))
                            .size(11)
                            .color(Color::from_rgb(0.65, 0.72, 0.80)),
                        ]
                        .spacing(2),
                    );
                }
                if self.files.is_empty() {
                    file_col = file_col.push(
                        text("No files yet. Paste a local file path above to chunk & share.")
                            .size(12)
                            .color(Color::from_rgb(0.55, 0.62, 0.72)),
                    );
                }
                column![
                    text("Mini ChunkStore (BLAKE3 / RF=2)").size(14),
                    row![
                        text_input("Local file path to upload...", &self.upload_path_input)
                            .on_input(Message::UploadPathChanged)
                            .on_submit(Message::UploadFile)
                            .size(12),
                        button("Upload").on_press(Message::UploadFile),
                    ]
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
                    text("Bitrate:").size(12),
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
                    text("FPS:").size(12),
                    button(text(if self.share_fps == 60 { "[60fps]" } else { "60fps" }).size(11))
                        .on_press(Message::SetFps(60)),
                    button(text(if self.share_fps == 120 { "[120fps]" } else { "120fps" }).size(11))
                        .on_press(Message::SetFps(120)),
                ]
                .spacing(6);

                column![
                    text("Opus Voice (P0 DSCP EF)").size(14),
                    text(format!(
                        "State: {} | Mic: {}",
                        if self.voice_active { "IN ROOM" } else { "OFF" },
                        if self.voice_muted { "MUTED" } else { "LIVE" }
                    ))
                    .size(12)
                    .color(Color::from_rgb(0.53, 0.94, 0.67)),
                    row![
                        button(if self.voice_active {
                            "Leave Voice"
                        } else {
                            "Join Voice"
                        })
                        .width(Fill)
                        .on_press(Message::VoiceAction("toggle_join".into())),
                        button(if self.voice_muted { "Unmute" } else { "Mute" })
                            .width(Fill)
                            .on_press(Message::VoiceAction("toggle_mute".into())),
                    ]
                    .spacing(6),
                    rule::horizontal(1),
                    text("50Mbps Screen Share (1408 MTU + RS-FEC)").size(14),
                    text(&self.screen_info)
                        .size(12)
                        .color(Color::from_rgb(0.65, 0.95, 0.99)),
                    row![
                        text(format!("Target: {}", self.media_target_label))
                            .size(11)
                            .color(Color::from_rgb(0.99, 0.88, 0.28)),
                        iced::widget::space::horizontal(),
                        button(text("Switch Target").size(11))
                            .padding([2, 8])
                            .on_press(Message::CycleMediaTarget),
                    ]
                    .spacing(6),
                    br_row,
                    fps_row,
                    button(if self.screen_sharing {
                        "Stop Screen Share"
                    } else {
                        "Start Screen Share"
                    })
                    .width(Fill)
                    .on_press(Message::ScreenShareAction("toggle_share".into())),
                    row![
                        button("Watch (Viewer)")
                            .width(Fill)
                            .on_press(Message::ScreenShareAction("watch".into())),
                        button("Request PLI")
                            .width(Fill)
                            .on_press(Message::ScreenShareAction("pli".into())),
                    ]
                    .spacing(6),
                    rule::horizontal(1),
                    text(&self.telemetry_summary)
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
                    let mut bottom_row = row![
                        text(&a.ip_mtu)
                            .size(11)
                            .color(Color::from_rgb(0.58, 0.66, 0.76)),
                        iced::widget::space::horizontal(),
                    ]
                    .spacing(4);
                    if a.is_up && !a.is_proxy && !a.is_selected {
                        bottom_row = bottom_row.push(
                            button(text("Bind").size(11))
                                .padding([2, 8])
                                .on_press(Message::SelectBindAdapter(a.ipv4.clone())),
                        );
                    }
                    ad_col = ad_col.push(
                        column![
                            row![
                                text(&a.name).size(13),
                                iced::widget::space::horizontal(),
                                text(&a.kind).size(11).color(badge_col),
                            ]
                            .spacing(4),
                            bottom_row,
                        ]
                        .spacing(2),
                    );
                }
                column![
                    text("WireGuard & Adapter Classifier").size(14),
                    row![
                        button("Refresh")
                            .width(Fill)
                            .on_press(Message::RefreshAdapters),
                        button("Auto")
                            .width(Fill)
                            .on_press(Message::SelectBindAdapter(String::new())),
                        button("Dial")
                            .width(Fill)
                            .on_press(Message::ReconnectPeers),
                    ]
                    .spacing(6),
                    scrollable(ad_col).height(Fill),
                ]
                .spacing(6)
                .into()
            }
        };

        let right_pane = container(column![tab_bar, rule::horizontal(1), right_body].spacing(8))
            .width(Length::Fixed(345.0))
            .padding(8);

        // Bottom Stateful Media & Telemetry Bar
        let bottom_bar = container(
            row![
                button(if self.voice_active {
                    "● Leave Voice"
                } else {
                    "Join Voice"
                })
                .on_press(Message::VoiceAction("toggle_join".into())),
                button(if self.voice_muted { "🔇 Unmute" } else { "Mute" })
                    .on_press(Message::VoiceAction("toggle_mute".into())),
                button(if self.screen_sharing {
                    "■ Stop Share"
                } else {
                    "Start Share"
                })
                .on_press(Message::ScreenShareAction("toggle_share".into())),
                button("Watch (Viewer)").on_press(Message::ScreenShareAction("watch".into())),
                iced::widget::space::horizontal(),
                text(&self.telemetry_summary)
                    .size(12)
                    .color(Color::from_rgb(0.53, 0.94, 0.67)),
                text(&self.action_banner)
                    .size(12)
                    .color(Color::from_rgb(0.99, 0.88, 0.28)),
            ]
            .spacing(8),
        )
        .padding(8);

        column![
            top_bar,
            row![left_pane, center_pane, right_pane]
                .spacing(8)
                .height(Fill),
            bottom_bar,
        ]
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("Channel #{channel_id} ready"))).await;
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
                                        let note = if move_messages_to_general {
                                            format!("Deleted #{channel_id} ({} msgs moved -> #general)", dc.affected_messages)
                                        } else {
                                            format!("Deleted #{channel_id} ({} msgs purged)", dc.affected_messages)
                                        };
                                        let _ = output.send(DaemonUpdate::Banner(note)).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
                                    if let Some(snap) = fetch_snapshot(&client, "general", "", false).await {
                                        let _ = output.send(snap).await;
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
                                    let _ = output.send(DaemonUpdate::Banner(format!("Send failed: {msg}"))).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("Edit failed: {msg}"))).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("Delete failed: {msg}"))).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("Uploaded {fname} to ChunkStore"))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("Upload failed: {}", err.message))).await;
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
                                            "Fetched {} chunks -> {}", ff.chunks_fetched, out
                                        ))).await;
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("Fetch failed: {}", err.message))).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("Cluster initialized: {}", ic.cluster_id_hex))).await;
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
                                        let _ = output.send(DaemonUpdate::Banner("Generated new wl1: invite".into())).await;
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
                                        let _ = output.send(DaemonUpdate::Banner(format!("Joined {}", jc.cluster_id_hex))).await;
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
                                    let _ = output.send(DaemonUpdate::Banner(format!("Dialed {} peers", rp.triggered_peers))).await;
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
                                            "Bound {} (MTU {})",
                                            sb.bound_listen_addr, sb.effective_mtu
                                        ))).await;
                                        if let Some(snap) = fetch_snapshot(&client, &current_channel, "", true).await {
                                            let _ = output.send(snap).await;
                                        }
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("Bind failed: {}", err.message))).await;
                                    }
                                }
                            }
                            DaemonCmd::VoiceAction { action, room_id } => {
                                if let Ok(r) = client.request(Request {
                                    payload: Some(request::Payload::VoiceAction(VoiceActionRequest {
                                        action: action.clone(),
                                        room_id,
                                    })),
                                }).await {
                                    if r.ok && let Some(response::Payload::VoiceAction(v)) = r.payload {
                                        let _ = output.send(DaemonUpdate::VoiceState { active: v.active, muted: v.muted }).await;
                                        let _ = output.send(DaemonUpdate::Banner(format!(
                                            "Voice: {} | {}",
                                            if v.active { "ACTIVE" } else { "OFF" },
                                            if v.muted { "MUTED" } else { "LIVE" }
                                        ))).await;
                                    } else if let Some(e) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("Voice [{}]: {}", e.code, e.message))).await;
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
                                        let mut viewer_note = "";
                                        if action == "watch" && try_spawn_viewer(&sock) {
                                            viewer_note = " (Viewer launched)";
                                        }
                                        let _ = output.send(DaemonUpdate::ScreenState {
                                            sharing: s.sharing,
                                            watching: s.watching,
                                            codec: s.codec.clone(),
                                            mtu: s.negotiated_mtu,
                                            zero_copy: s.zero_copy_active,
                                        }).await;
                                        let _ = output.send(DaemonUpdate::Banner(format!(
                                            "Screen: {}{} | {}Mbps@{}fps | MTU {} | {}",
                                            if s.sharing { "SHARING" } else if s.watching { "WATCHING" } else { "IDLE" },
                                            viewer_note, bitrate_mbps, fps, s.negotiated_mtu, s.codec
                                        ))).await;
                                    } else if let Some(e) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(format!("Screen [{}]: {}", e.code, e.message))).await;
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
                            let _ = output.send(DaemonUpdate::Disconnected("daemon closed IPC".into())).await;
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
                                    let _ = output.send(DaemonUpdate::ChatReceived(to_msg_view(&m))).await;
                                }
                            }
                            Some(ipc_event::Payload::ChunkTransferProgress(p)) => {
                                let fid = encode_hex(&p.file_id);
                                let short = &fid[..fid.len().min(8)];
                                let _ = output.send(DaemonUpdate::ChunkProgress(format!(
                                    "Transfer {short}: {}/{} chunks ({} KB/s, {} src)",
                                    p.completed_chunks, p.total_chunks, p.bytes_per_sec / 1024, p.active_sources
                                ))).await;
                            }
                            Some(ipc_event::Payload::MediaTelemetry(t)) => {
                                let s = format!(
                                    "Voice {:.1} dBFS | RTT {}ms | MTU {} | Loss {:.2}% | Video {:.1} Mbps@{:.0}fps | FEC {:.1}% | ZC {}",
                                    t.voice_level_db,
                                    t.rtt_ms,
                                    t.effective_mtu,
                                    t.packet_loss_percent,
                                    t.video_bitrate_kbps as f32 / 1000.0,
                                    t.video_fps,
                                    t.fec_overhead_percent,
                                    if t.zero_copy_active { "ON" } else { "OFF" }
                                );
                                let _ = output.send(DaemonUpdate::Telemetry(s)).await;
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
                name: if p.is_self {
                    format!("{} (self)", p.display_name)
                } else {
                    p.display_name
                },
                role: if p.role == NodeRole::Light as i32 {
                    "LIGHT".into()
                } else {
                    "FULL".into()
                },
                online: p.state == ipc::PeerConnectionState::Online as i32,
                metrics: format!("{link} | {}ms | MTU {}", p.rtt_ms, p.effective_mtu),
                endpoints: p.endpoints.join(", "),
            }
        })
        .collect();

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
        .unwrap_or_default()
        .iter()
        .map(to_msg_view)
        .collect();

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
                chunks_label: format!("{}/{} chunks", f.chunks_present_locally, f.total_chunks),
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
            let kind_str = match kind_enum {
                ipc::AdapterKind::WireguardTun => "WireGuardTun",
                ipc::AdapterKind::PhysicalLan => "PhysicalLan",
                ipc::AdapterKind::ProxyTun => "ProxyTun (EXCLUDED)",
                ipc::AdapterKind::VirtualBridge => "VirtualBridge",
                ipc::AdapterKind::Loopback => "Loopback",
                _ => "Other",
            };
            AdapterView {
                ipv4: a.ipv4_address.clone(),
                name: if a.is_selected_bind {
                    format!("★ {} [BIND]", a.name)
                } else {
                    a.name
                },
                kind: kind_str.into(),
                ip_mtu: format!(
                    "{}/{} | MTU {} | {}",
                    a.ipv4_address,
                    a.prefix_len,
                    a.mtu,
                    if a.is_up { "UP" } else { "DOWN" }
                ),
                is_selected: a.is_selected_bind,
                is_proxy: kind_enum == ipc::AdapterKind::ProxyTun,
                is_up: a.is_up,
            }
        })
        .collect();

    Some(DaemonUpdate::Snapshot {
        node_summary,
        channels,
        peers,
        messages,
        files,
        adapters,
    })
}

fn to_msg_view(m: &ipc::ChatMessage) -> MessageView {
    let hex = encode_hex(&m.event_id);
    let short_id = hex.chars().take(12).collect();
    let body = if m.is_deleted {
        "<deleted>".to_string()
    } else {
        m.body_text.clone()
    };
    let mut tag = if m.is_deleted {
        "[tombstone]".to_string()
    } else if m.is_edited {
        "(edited)".to_string()
    } else {
        String::new()
    };
    if m.attachment_file_id.len() == 32 {
        let fh = encode_hex(&m.attachment_file_id);
        let ftag = format!("[file:{}]", &fh[..8]);
        if tag.is_empty() {
            tag = ftag;
        } else {
            tag = format!("{tag} {ftag}");
        }
    }
    MessageView {
        event_id: m.event_id.clone(),
        short_id,
        channel_id: m.channel_id.clone(),
        sender: m.sender_name.clone(),
        timestamp: m.display_time.clone(),
        body,
        tag,
        is_deleted: m.is_deleted,
        is_self: m.is_self,
    }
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

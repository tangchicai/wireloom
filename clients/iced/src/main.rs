use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use iced::widget::{
    button, column, container, row, rule, scrollable, text, text_editor, text_input,
};
use iced::{
    Color, Element, Event as IcedEvent, Fill, Length, Size, Subscription, Task, Theme, window,
};
use tokio::sync::mpsc;
use wireloom_crypto::encode_hex;
use wireloom_daemon::{IpcClient, default_socket_path};
use wireloom_proto::ipc::v1::{
    self as ipc, GetStatusRequest, InitClusterRequest, JoinClusterRequest, ListMessagesRequest,
    ListPeersRequest, NodeRole, Request, ScreenShareActionRequest, SendMessageRequest,
    VoiceActionRequest, event as ipc_event, request, response,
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
        size: Size::new(1260.0, 820.0),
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
    .title("WireLoom — iced 0.14 Thin Head")
    .theme(Theme::Dark)
    .subscription(App::subscription)
    .window(win_settings)
    .run()
}

#[derive(Clone, Debug)]
struct PeerView {
    fingerprint: String,
    name: String,
    role: String,
    online: bool,
    metrics: String,
    endpoints: String,
}

#[derive(Clone, Debug)]
struct MessageView {
    short_id: String,
    sender: String,
    body: String,
    tag: String,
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
        peers: Vec<PeerView>,
        messages: Vec<MessageView>,
    },
    ChatReceived(MessageView),
    Telemetry(String),
    Banner(String),
    InviteGenerated(String),
}

enum DaemonCmd {
    Refresh { search_query: String },
    SendMessage { body: String },
    InitCluster,
    JoinCluster { invite: String },
    VoiceAction { action: String },
    ScreenShareAction { action: String },
}

#[derive(Debug, Clone)]
enum Message {
    Daemon(DaemonUpdate),
    Reconnect,
    Refresh,
    SearchChanged(String),
    SearchSubmit,
    ComposerChanged(String),
    SubmitChat,
    InitCluster,
    InviteInputChanged(String),
    JoinCluster,
    VoiceAction(String),
    ScreenShareAction(String),
    // IME stress lab
    ImeSingleChanged(String),
    ImeMultiAction(text_editor::Action),
    ImeCornerChanged(String),
    // Runtime window & IME events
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
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    search_query: String,
    composer_text: String,
    invite_input: String,
    last_invite: String,
    telemetry_summary: String,
    action_banner: String,
    // Simplified Chinese IME lab state
    ime_single: String,
    ime_multi: text_editor::Content,
    ime_corner: String,
    ime_preedit_active: bool,
    ime_preedit_text: String,
    enter_send_count: u32,
    ime_commit_count: u32,
    ime_log: Vec<String>,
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
            logical_size: Size::new(1260.0, 820.0),
            peers: Vec::new(),
            messages: Vec::new(),
            search_query: String::new(),
            composer_text: String::new(),
            invite_input: String::new(),
            last_invite: String::new(),
            telemetry_summary: "Telemetry: Idle (M4/M5 ready)".into(),
            action_banner: String::new(),
            ime_single: String::new(),
            ime_multi: text_editor::Content::new(),
            ime_corner: String::new(),
            ime_preedit_active: false,
            ime_preedit_text: String::new(),
            enter_send_count: 0,
            ime_commit_count: 0,
            ime_log: Vec::new(),
        };
        (app, Task::none())
    }

    fn push_ime_log(&mut self, line: String) {
        self.ime_log.insert(0, line);
        self.ime_log.truncate(30);
    }

    fn send_cmd(&self, cmd: DaemonCmd) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(cmd);
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Daemon(upd) => match upd {
                DaemonUpdate::Connected {
                    daemon_version,
                    cmd_tx,
                    ..
                } => {
                    self.connection_status = format!("Connected (v{daemon_version})");
                    self.cmd_tx = Some(cmd_tx);
                    self.send_cmd(DaemonCmd::Refresh {
                        search_query: self.search_query.clone(),
                    });
                }
                DaemonUpdate::Disconnected(reason) => {
                    self.connection_status = format!("Offline: {reason}");
                    self.cmd_tx = None;
                }
                DaemonUpdate::Snapshot {
                    node_summary,
                    peers,
                    messages,
                } => {
                    self.node_summary = node_summary;
                    self.peers = peers;
                    self.messages = messages;
                }
                DaemonUpdate::ChatReceived(m) => {
                    if self.search_query.trim().is_empty() {
                        if let Some(existing) =
                            self.messages.iter_mut().find(|x| x.short_id == m.short_id)
                        {
                            *existing = m;
                        } else {
                            self.messages.push(m);
                        }
                    } else {
                        self.send_cmd(DaemonCmd::Refresh {
                            search_query: self.search_query.clone(),
                        });
                    }
                }
                DaemonUpdate::Telemetry(t) => self.telemetry_summary = t,
                DaemonUpdate::Banner(b) => self.action_banner = b,
                DaemonUpdate::InviteGenerated(inv) => {
                    self.last_invite = inv;
                    self.send_cmd(DaemonCmd::Refresh {
                        search_query: self.search_query.clone(),
                    });
                }
            },
            Message::Reconnect => {
                self.conn_epoch = self.conn_epoch.wrapping_add(1);
                self.connection_status = "Reconnecting...".into();
                self.cmd_tx = None;
            }
            Message::Refresh | Message::SearchSubmit => {
                self.send_cmd(DaemonCmd::Refresh {
                    search_query: self.search_query.clone(),
                });
            }
            Message::SearchChanged(q) => self.search_query = q,
            Message::ComposerChanged(s) => self.composer_text = s,
            Message::SubmitChat => {
                // Guard against premature Enter submit during active IME preedit composition!
                if self.ime_preedit_active {
                    self.push_ime_log("BLOCKED premature Enter during IME preedit".into());
                    return Task::none();
                }
                let trimmed = self.composer_text.trim().to_string();
                if !trimmed.is_empty() {
                    self.send_cmd(DaemonCmd::SendMessage {
                        body: trimmed.clone(),
                    });
                    self.composer_text.clear();
                    self.enter_send_count += 1;
                    self.push_ime_log(format!("SEND #{}: \"{}\"", self.enter_send_count, trimmed));
                }
            }
            Message::InitCluster => self.send_cmd(DaemonCmd::InitCluster),
            Message::InviteInputChanged(v) => self.invite_input = v,
            Message::JoinCluster => {
                let code = self.invite_input.trim().to_string();
                if !code.is_empty() {
                    self.send_cmd(DaemonCmd::JoinCluster { invite: code });
                    self.invite_input.clear();
                }
            }
            Message::VoiceAction(action) => self.send_cmd(DaemonCmd::VoiceAction { action }),
            Message::ScreenShareAction(action) => {
                self.send_cmd(DaemonCmd::ScreenShareAction { action })
            }
            Message::ImeSingleChanged(s) => self.ime_single = s,
            Message::ImeMultiAction(action) => self.ime_multi.perform(action),
            Message::ImeCornerChanged(s) => self.ime_corner = s,
            Message::RuntimeEvent(ev) => match ev {
                IcedEvent::Window(window::Event::Resized(sz)) => self.logical_size = sz,
                IcedEvent::Window(window::Event::Rescaled(scale)) => self.scale_factor = scale,
                IcedEvent::InputMethod(ime) => {
                    let dbg = format!("{ime:?}");
                    if dbg.starts_with("Preedit(") {
                        let empty = dbg.contains("Preedit(\"\"");
                        self.ime_preedit_active = !empty;
                        self.ime_preedit_text = dbg.clone();
                        self.push_ime_log(format!("IME {dbg}"));
                    } else if dbg.starts_with("Commit(") {
                        self.ime_preedit_active = false;
                        self.ime_preedit_text.clear();
                        self.ime_commit_count += 1;
                        self.push_ime_log(format!("IME {dbg}"));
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
        let platform = if cfg!(target_os = "linux") {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                "Linux Wayland"
            } else {
                "Linux X11"
            }
        } else if cfg!(windows) {
            "Windows Win32"
        } else {
            "Desktop"
        };
        let phys_w = (self.logical_size.width * self.scale_factor).round() as u32;
        let phys_h = (self.logical_size.height * self.scale_factor).round() as u32;
        let scale_diag = format!(
            "iced 0.14 (crisp) | {platform} | Scale {:.2}x | Logical {:.0}x{:.0} -> Physical {}x{} px",
            self.scale_factor, self.logical_size.width, self.logical_size.height, phys_w, phys_h
        );

        let top_bar = container(
            column![
                row![
                    text(&self.connection_status)
                        .size(14)
                        .color(Color::from_rgb(0.22, 0.74, 0.97)),
                    text(&self.node_summary).size(13),
                    iced::widget::space::horizontal(),
                    button("Reconnect").on_press(Message::Reconnect),
                    button("Refresh").on_press(Message::Refresh),
                ]
                .spacing(10),
                row![
                    text(scale_diag)
                        .size(12)
                        .color(Color::from_rgb(0.65, 0.95, 0.99)),
                    iced::widget::space::horizontal(),
                    text("清晰度基准 12px/14px 超高清投屏 1408 MTU — 1px 细线零模糊检测").size(12),
                ],
                rule::horizontal(1),
            ]
            .spacing(4),
        )
        .padding(8);

        // Left: Online Peers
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
                        text(&p.fingerprint)
                            .size(10)
                            .color(Color::from_rgb(0.55, 0.62, 0.72)),
                        text(&p.role)
                            .size(11)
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
                text("Online Peers (WireGuard / PEX)").size(14),
                scrollable(peer_list).height(Fill),
                button("Init Cluster & Generate Invite")
                    .width(Fill)
                    .on_press(Message::InitCluster),
                text_input("Generated wl1:... invite", &self.last_invite).size(11),
                row![
                    text_input("Paste wl1:... invite", &self.invite_input)
                        .on_input(Message::InviteInputChanged)
                        .size(11),
                    button("Join").on_press(Message::JoinCluster),
                ]
                .spacing(6),
            ]
            .spacing(8),
        )
        .width(Length::Fixed(275.0))
        .padding(8);

        // Center: Chat + FTS5 Search + Composer
        let mut msg_list = column![].spacing(6);
        for m in &self.messages {
            msg_list = msg_list.push(
                column![
                    row![
                        text(&m.sender)
                            .size(13)
                            .color(Color::from_rgb(0.38, 0.65, 0.98)),
                        text(&m.tag)
                            .size(11)
                            .color(Color::from_rgb(0.98, 0.75, 0.14)),
                    ]
                    .spacing(8),
                    text(&m.body).size(14),
                ]
                .spacing(2),
            );
        }

        let center_pane = container(
            column![
                row![
                    text("#general — Local-First OpLog Chat").size(14),
                    iced::widget::space::horizontal(),
                    text_input("CJK FTS5 搜索 (如: 投屏)", &self.search_query)
                        .on_input(Message::SearchChanged)
                        .on_submit(Message::SearchSubmit)
                        .width(Length::Fixed(210.0)),
                    button("Search").on_press(Message::SearchSubmit),
                ]
                .spacing(6),
                scrollable(msg_list).height(Fill),
                row![
                    text_input(
                        "输入中文拼音: Enter 发送 (拼音组合态自动拦截防误发)",
                        &self.composer_text
                    )
                    .on_input(Message::ComposerChanged)
                    .on_submit(Message::SubmitChat),
                    button("Send").on_press(Message::SubmitChat),
                ]
                .spacing(6),
            ]
            .spacing(8),
        )
        .width(Fill)
        .padding(8);

        // Right: Simplified Chinese IME Stress Lab
        let mut log_col = column![].spacing(2);
        for line in &self.ime_log {
            log_col = log_col.push(text(line).size(11));
        }

        let preedit_badge = if self.ime_preedit_active {
            format!("Preedit ACTIVE: {}", self.ime_preedit_text)
        } else {
            "Preedit: idle".to_string()
        };

        let right_pane = container(
            column![
                text("简中输入法专项压测 (Fcitx5 / IBus)").size(14),
                text("1. 单行拼音 Preedit & 候选框跟随:").size(12),
                text_input("在此连续输入中文拼音并退格/选词...", &self.ime_single)
                    .on_input(Message::ImeSingleChanged),
                text("2. 多行编辑 & 150% 缩放光标锚点:").size(12),
                text_editor(&self.ime_multi)
                    .on_action(Message::ImeMultiAction)
                    .height(Length::Fixed(95.0)),
                text(format!(
                    "Send: {} | Commit: {} | {}",
                    self.enter_send_count, self.ime_commit_count, preedit_badge
                ))
                .size(11)
                .color(Color::from_rgb(0.65, 0.95, 0.99)),
                scrollable(log_col).height(Fill),
                text("3. 窗口右下边缘候选框防漂移:").size(12),
                text_input("验证候选框贴紧右下角光标...", &self.ime_corner)
                    .on_input(Message::ImeCornerChanged),
            ]
            .spacing(6),
        )
        .width(Length::Fixed(335.0))
        .padding(8);

        // Bottom Voice / 50Mbps Screen Share Bar
        let bottom_bar = container(
            row![
                button("Join / Leave Voice").on_press(Message::VoiceAction("toggle_join".into())),
                button("Mute / Unmute").on_press(Message::VoiceAction("toggle_mute".into())),
                button("Start / Stop 50Mbps Share")
                    .on_press(Message::ScreenShareAction("toggle_share".into())),
                button("Watch Remote (Viewer)")
                    .on_press(Message::ScreenShareAction("watch".into())),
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
                            DaemonCmd::Refresh { search_query } => {
                                if let Some(snap) = fetch_snapshot(&client, &search_query).await {
                                    let _ = output.send(snap).await;
                                }
                            }
                            DaemonCmd::SendMessage { body } => {
                                let res = client.request(Request {
                                    payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                        channel_id: "general".into(),
                                        body_text: body,
                                        attachment_file_id: vec![],
                                    })),
                                }).await;
                                if let Ok(r) = res && !r.ok {
                                    let msg = r.error.map(|e| e.message).unwrap_or_default();
                                    let _ = output.send(DaemonUpdate::Banner(format!("Send failed: {msg}"))).await;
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
                                    } else if let Some(err) = r.error {
                                        let _ = output.send(DaemonUpdate::Banner(err.message)).await;
                                    }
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
                                    let _ = output.send(DaemonUpdate::Banner(msg)).await;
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
                                                if action == "watch" && try_spawn_viewer(&sock) {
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
                                    let _ = output.send(DaemonUpdate::Banner(msg)).await;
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
                            | Some(ipc_event::Payload::ClusterStateChanged(_)) => {
                                if let Some(snap) = fetch_snapshot(&client, "").await {
                                    let _ = output.send(snap).await;
                                }
                            }
                            Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                                if let Some(m) = c.message {
                                    let _ = output.send(DaemonUpdate::ChatReceived(to_msg_view(&m))).await;
                                }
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
                fingerprint: p.fingerprint,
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
        .unwrap_or_default()
        .iter()
        .map(to_msg_view)
        .collect();

    Some(DaemonUpdate::Snapshot {
        node_summary,
        peers,
        messages,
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
        short_id,
        sender: m.sender_name.clone(),
        body,
        tag,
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

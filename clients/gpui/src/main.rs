mod ime_input;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser;
use gpui::{
    App, Bounds, Context, CursorStyle, Decorations, Entity, KeyBinding, MouseButton, Render,
    ResizeEdge, SharedString, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use ime_input::{
    Backspace, Copy, Cut, Delete, End, Home, ImeInput, ImeInputEvent, Left, Paste, Right,
    SelectAll, SelectLeft, SelectRight, Submit,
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
}

#[derive(Clone, Debug)]
struct ChannelView {
    id: String,
    name: String,
}

#[derive(Clone, Debug)]
struct PeerView {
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

struct WireLoomGpuiView {
    cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
    connection_status: SharedString,
    node_summary: SharedString,
    telemetry_summary: SharedString,
    action_banner: SharedString,
    chunk_progress: SharedString,
    last_invite: SharedString,
    active_channel: String,
    channels: Vec<ChannelView>,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    files: Vec<FileView>,
    adapters: Vec<AdapterView>,
    right_tab: RightTab,
    editing_target: Option<(Vec<u8>, String)>,
    confirm_delete_channel: bool,
    voice_active: bool,
    voice_muted: bool,
    screen_sharing: bool,
    screen_info: SharedString,
    share_bitrate_mbps: u32,
    share_fps: u32,
    // Native EntityInputHandler inputs
    search_input: Entity<ImeInput>,
    composer_input: Entity<ImeInput>,
    invite_input: Entity<ImeInput>,
    new_channel_input: Entity<ImeInput>,
    upload_path_input: Entity<ImeInput>,
}

impl WireLoomGpuiView {
    fn new(
        cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
        upd_rx: Arc<Mutex<mpsc::UnboundedReceiver<DaemonUpdate>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| ImeInput::new("CJK FTS5 搜索 (Enter 检索)...", cx));
        let composer_input = cx.new(|cx| {
            ImeInput::new(
                "输入消息（Enter 发送，拼音组合态自动拦截防误发）...",
                cx,
            )
        });
        let invite_input = cx.new(|cx| ImeInput::new("Paste wl1:... invite + Enter", cx));
        let new_channel_input = cx.new(|cx| ImeInput::new("+ new-channel + Enter", cx));
        let upload_path_input =
            cx.new(|cx| ImeInput::new("Local file path + Enter to upload...", cx));

        cx.subscribe_in(
            &composer_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| {
                if let ImeInputEvent::Submit(text) = ev {
                    let trimmed = text.trim().to_string();
                    if !trimmed.is_empty() {
                        if let Some((eid, _)) = this.editing_target.take() {
                            let _ = this.cmd_tx.send(DaemonCmd::EditMessage {
                                event_id: eid,
                                new_body: trimmed,
                            });
                        } else {
                            let _ = this.cmd_tx.send(DaemonCmd::SendMessage {
                                channel_id: this.active_channel.clone(),
                                body: trimmed,
                            });
                        }
                        input.update(cx, |i, cx| i.clear(window, cx));
                    }
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe(&search_input, |this, _, ev: &ImeInputEvent, cx| {
            if let ImeInputEvent::Submit(q) = ev {
                let _ = this.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: this.active_channel.clone(),
                    search_query: q.clone(),
                    refresh_adapters: false,
                });
                cx.notify();
            }
        })
        .detach();

        cx.subscribe_in(
            &invite_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| {
                if let ImeInputEvent::Submit(code) = ev {
                    let trimmed = code.trim().to_string();
                    if !trimmed.is_empty() {
                        let _ = this.cmd_tx.send(DaemonCmd::JoinCluster { invite: trimmed });
                        input.update(cx, |i, cx| i.clear(window, cx));
                        cx.notify();
                    }
                }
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
                        let id = raw.to_ascii_lowercase().replace(' ', "-");
                        this.active_channel = id.clone();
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
            |this, input, ev: &ImeInputEvent, window, cx| {
                if let ImeInputEvent::Submit(path) = ev {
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
            },
        )
        .detach();

        // Poll daemon updates on GPUI's foreground executor
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
                let batch: Vec<DaemonUpdate> = {
                    let mut rx = upd_rx.lock().expect("upd_rx lock");
                    let mut items = Vec::new();
                    while let Ok(u) = rx.try_recv() {
                        items.push(u);
                    }
                    items
                };
                if batch.is_empty() {
                    continue;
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
            connection_status: "Connecting to wireloomd...".into(),
            node_summary: "Not connected".into(),
            telemetry_summary: "Telemetry: Idle".into(),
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
            files: Vec::new(),
            adapters: Vec::new(),
            right_tab: RightTab::Files,
            editing_target: None,
            confirm_delete_channel: false,
            voice_active: false,
            voice_muted: false,
            screen_sharing: false,
            screen_info: "IDLE".into(),
            share_bitrate_mbps: 50,
            share_fps: 60,
            search_input,
            composer_input,
            invite_input,
            new_channel_input,
            upload_path_input,
        }
    }

    fn apply_daemon_update(&mut self, upd: DaemonUpdate, cx: &mut Context<Self>) {
        match upd {
            DaemonUpdate::Connected(ver) => {
                self.connection_status = format!("Connected (v{ver})").into();
                let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                    channel_id: self.active_channel.clone(),
                    search_query: self.search_input.read(cx).text().to_string(),
                    refresh_adapters: true,
                });
            }
            DaemonUpdate::Disconnected(reason) => {
                self.connection_status = format!("Offline: {reason}").into();
            }
            DaemonUpdate::Snapshot {
                node_summary,
                channels,
                peers,
                messages,
                files,
                adapters,
            } => {
                self.node_summary = node_summary.into();
                if !channels.is_empty() {
                    self.channels = channels;
                }
                self.peers = peers;
                self.messages = messages;
                self.files = files;
                self.adapters = adapters;
            }
            DaemonUpdate::ChatReceived(m) => {
                if m.channel_id == self.active_channel
                    && self.search_input.read(cx).text().trim().is_empty()
                {
                    if let Some(ex) = self.messages.iter_mut().find(|x| x.event_id == m.event_id) {
                        *ex = m;
                    } else {
                        self.messages.push(m);
                    }
                } else if m.channel_id == self.active_channel {
                    let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                        channel_id: self.active_channel.clone(),
                        search_query: self.search_input.read(cx).text().to_string(),
                        refresh_adapters: false,
                    });
                }
            }
            DaemonUpdate::ChunkProgress(p) => self.chunk_progress = p.into(),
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
                )
                .into();
            }
            DaemonUpdate::Telemetry(t) => self.telemetry_summary = t.into(),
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
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .bg(rgb(0x1f2937))
        .border_1()
        .border_color(rgb(0x374151))
        .text_size(px(12.0))
        .text_color(rgb(0xf1f5f9))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x334155)))
        .child(label.into())
}

fn csd_btn(
    label: &'static str,
    id: &'static str,
    is_close: bool,
) -> gpui::Stateful<gpui::Div> {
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

        let search_q = self.search_input.read(cx).text().to_string();
        let cur_ch = self.active_channel.clone();
        let cur_br = self.share_bitrate_mbps;
        let cur_fps = self.share_fps;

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
                    .on_click(|_, window, _| window.remove_window()),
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

        // Right tab body
        let right_body = match self.right_tab {
            RightTab::Files => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(6.0))
                .child(div().text_size(px(13.0)).child("Mini ChunkStore (BLAKE3 / RF=2)"))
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
                            let fname = f.filename.clone();
                            let tx = self.cmd_tx.clone();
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
                                        .child(div().text_size(px(12.0)).child(f.filename.clone()))
                                        .child(
                                            btn("Fetch", ("btn-fetch", idx)).on_click(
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
                                        .text_size(px(11.0))
                                        .text_color(rgb(0x94a3b8))
                                        .child(format!(
                                            "{} | {} | {} | RF={}",
                                            f.short_id, f.size_label, f.chunks_label, f.replicas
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
                let room1 = cur_ch.clone();
                let room2 = cur_ch.clone();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    .child(div().text_size(px(13.0)).child("Opus Voice (P0 DSCP EF)"))
                    .child(div().text_size(px(12.0)).text_color(rgb(0x86efac)).child(
                        format!(
                            "State: {} | Mic: {}",
                            if self.voice_active { "IN ROOM" } else { "OFF" },
                            if self.voice_muted { "MUTED" } else { "LIVE" }
                        ),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(
                                btn(
                                    if self.voice_active {
                                        "Leave Voice"
                                    } else {
                                        "Join Voice"
                                    },
                                    "pm-vj",
                                )
                                .on_click(move |_, _, _| {
                                    let _ = tx_vj.send(DaemonCmd::VoiceAction {
                                        action: "toggle_join".into(),
                                        room_id: room1.clone(),
                                    });
                                }),
                            )
                            .child(
                                btn(if self.voice_muted { "Unmute" } else { "Mute" }, "pm-vm")
                                    .on_click(move |_, _, _| {
                                        let _ = tx_vm.send(DaemonCmd::VoiceAction {
                                            action: "toggle_mute".into(),
                                            room_id: room2.clone(),
                                        });
                                    }),
                            ),
                    )
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x2d3748)))
                    .child(div().text_size(px(13.0)).child("50Mbps Screen Share (1408 MTU)"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0xa5f3fc))
                            .child(self.screen_info.clone()),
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
                                "Stop Screen Share"
                            } else {
                                "Start Screen Share"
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
                            .child(btn("Watch (Viewer)", "pm-sw").on_click(move |_, _, _| {
                                let _ = tx_sw.send(DaemonCmd::ScreenShareAction {
                                    action: "watch".into(),
                                    bitrate_mbps: cur_br,
                                    fps: cur_fps,
                                });
                            }))
                            .child(btn("Request PLI", "pm-pli").on_click(move |_, _, _| {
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
                    .child(div().text_size(px(13.0)).child("WireGuard & Adapter Classifier"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(btn("Refresh", "btn-ref-ad").on_click(
                                move |_, _, _| {
                                    let _ = tx_ad.send(DaemonCmd::Refresh {
                                        channel_id: ch_ad.clone(),
                                        search_query: sq_ad.clone(),
                                        refresh_adapters: true,
                                    });
                                },
                            ))
                            .child(btn("Auto", "btn-auto-bind").on_click(
                                move |_, _, _| {
                                    let _ = tx_auto.send(DaemonCmd::SelectBindAdapter(String::new()));
                                },
                            ))
                            .child(btn("Dial", "btn-dial-net").on_click(
                                move |_, _, _| {
                                    let _ = tx_dial.send(DaemonCmd::ReconnectPeers);
                                },
                            )),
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
                                                    .child(a.kind.clone()),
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
                                                    .child(a.ip_mtu.clone()),
                                            )
                                            .when(can_bind, |el| {
                                                el.child(
                                                    btn("Bind", SharedString::from(format!("btn-bind-{idx}")))
                                                        .on_click(move |_, _, _| {
                                                            let _ = tx_b.send(DaemonCmd::SelectBindAdapter(ip.clone()));
                                                        }),
                                                )
                                            }),
                                    )
                            })),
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
        let ch_vj = cur_ch.clone();
        let ch_vm = cur_ch.clone();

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
                            .child(format!("#{cur_ch} — Local-First OpLog Chat")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .when(cur_ch != "general", |el| {
                                el.child(btn("Del #ch", "btn-prompt-del-ch").on_click(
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
                                .child(format!("Delete #{cur_ch}?")),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(4.0))
                                .child(btn("Keep -> #general", "btn-del-ch-keep").on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.confirm_delete_channel = false;
                                        v.active_channel = "general".into();
                                        v.editing_target = None;
                                        let _ = v.cmd_tx.send(DaemonCmd::DeleteChannel {
                                            channel_id: del_ch1.clone(),
                                            move_messages_to_general: true,
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(btn("Delete Messages", "btn-del-ch-purge").on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.confirm_delete_channel = false;
                                        v.active_channel = "general".into();
                                        v.editing_target = None;
                                        let _ = v.cmd_tx.send(DaemonCmd::DeleteChannel {
                                            channel_id: del_ch2.clone(),
                                            move_messages_to_general: false,
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(btn("Cancel", "btn-del-ch-cancel").on_click(cx.listener(
                                    |v, _, _, cx| {
                                        v.confirm_delete_channel = false;
                                        cx.notify();
                                    },
                                ))),
                        ),
                )
            })
            .child(
                div()
                    .id("chat-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(px(6.0))
                    .children(self.messages.iter().enumerate().map(|(idx, m)| {
                        let mut hdr = div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(rgb(0x60a5fa))
                                            .child(m.sender.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(0x64748b))
                                            .child(m.timestamp.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(0xfbbf24))
                                            .child(m.tag.clone()),
                                    ),
                            );
                        if m.is_self && !m.is_deleted {
                            let eid = m.event_id.clone();
                            let short = m.short_id.clone();
                            let body_str = m.body.clone();
                            let del_id = m.event_id.clone();
                            let tx_del = self.cmd_tx.clone();
                            hdr = hdr.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.0))
                                    .child(btn("Edit", ("msg-ed", idx)).on_click(cx.listener(
                                        move |v, _, win, cx| {
                                            v.editing_target = Some((eid.clone(), short.clone()));
                                            v.composer_input.update(cx, |i, cx| {
                                                i.set_text(body_str.clone(), win, cx);
                                            });
                                            cx.notify();
                                        },
                                    )))
                                    .child(btn("Del", ("msg-dl", idx)).on_click(move |_, _, _| {
                                        let _ = tx_del.send(DaemonCmd::DeleteMessage {
                                            event_id: del_id.clone(),
                                        });
                                    })),
                            );
                        }
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(hdr)
                            .child(div().text_size(px(14.0)).child(m.body.clone()))
                    })),
            );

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
                            .child(format!("Editing message {short_id} (Enter to save)")),
                    )
                    .child(btn("Cancel Edit", "btn-cancel-edit").on_click(cx.listener(
                        |v, _, win, cx| {
                            v.editing_target = None;
                            v.composer_input.update(cx, |i, cx| i.clear(win, cx));
                            cx.notify();
                        },
                    ))),
            );
        }
        center_col = center_col.child(self.composer_input.clone());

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
                                    .child(self.connection_status.clone()),
                            )
                            .child(div().text_size(px(12.0)).child(self.node_summary.clone())),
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
                            .child(btn("Reconnect", "btn-reconn").on_click(move |_, _, _| {
                                let _ = cmd_reconn.send(DaemonCmd::Reconnect);
                            }))
                            .child(btn("Refresh", "btn-refresh").on_click(move |_, _, _| {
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
                            .child(div().text_size(px(13.0)).child("Channels"))
                            .child(
                                div()
                                    .id("ch-scroll")
                                    .flex()
                                    .flex_col()
                                    .h(px(110.0))
                                    .overflow_y_scroll()
                                    .gap(px(4.0))
                                    .children(self.channels.iter().enumerate().map(|(idx, c)| {
                                        let label = if c.id == self.active_channel {
                                            format!("▸ #{}", c.name)
                                        } else {
                                            format!("  #{}", c.name)
                                        };
                                        let cid = c.id.clone();
                                        btn(label, ("ch-btn", idx)).on_click(cx.listener(
                                            move |v, _, _, cx| {
                                                v.active_channel = cid.clone();
                                                v.editing_target = None;
                                                v.confirm_delete_channel = false;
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
                                            },
                                        ))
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
                                    .child(div().text_size(px(13.0)).child("Peers (WG / PEX)"))
                                    .child(btn("Dial", "btn-dial-left").on_click(move |_, _, _| {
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
                                    .children(self.peers.iter().map(|p| {
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_color(if p.online {
                                                                rgb(0x22c55e)
                                                            } else {
                                                                rgb(0x94a3b8)
                                                            })
                                                            .child(if p.online {
                                                                "●"
                                                            } else {
                                                                "○"
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(13.0))
                                                            .child(p.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .text_color(rgb(0x93c5fd))
                                                            .child(p.role.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0x94a3b8))
                                                    .child(p.metrics.clone()),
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
                                    .child(btn("Init Cluster", "btn-init").on_click(
                                        move |_, _, _| {
                                            let _ = cmd_init.send(DaemonCmd::InitCluster);
                                        },
                                    ))
                                    .child(btn("New Invite", "btn-new-inv").on_click(
                                        move |_, _, _| {
                                            let _ = cmd_inv.send(DaemonCmd::CreateInvite);
                                        },
                                    )),
                            )
                            .child(div().text_size(px(10.0)).text_color(rgb(0x94a3b8)).child(
                                if self.last_invite.is_empty() {
                                    SharedString::from("Invite: (none)")
                                } else {
                                    self.last_invite.clone()
                                },
                            ))
                            .child(self.invite_input.clone()),
                    )
                    // Center: Chat + Edit/Delete + Composer
                    .child(center_col)
                    // Right: 3-Tab Utility Panel
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(345.0))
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
                                        btn(
                                            if self.right_tab == RightTab::Files {
                                                "[Files]"
                                            } else {
                                                "Files"
                                            },
                                            "tab-files",
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.right_tab = RightTab::Files;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        btn(
                                            if self.right_tab == RightTab::Media {
                                                "[Media]"
                                            } else {
                                                "Media"
                                            },
                                            "tab-media",
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.right_tab = RightTab::Media;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        btn(
                                            if self.right_tab == RightTab::Network {
                                                "[Network]"
                                            } else {
                                                "Network"
                                            },
                                            "tab-net",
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
                                btn(
                                    if self.voice_active {
                                        "● Leave Voice"
                                    } else {
                                        "Join Voice"
                                    },
                                    "btn-vj",
                                )
                                .on_click(move |_, _, _| {
                                    let _ = cmd_vj.send(DaemonCmd::VoiceAction {
                                        action: "toggle_join".into(),
                                        room_id: ch_vj.clone(),
                                    });
                                }),
                            )
                            .child(
                                btn(if self.voice_muted { "🔇 Unmute" } else { "Mute" }, "btn-vm")
                                    .on_click(move |_, _, _| {
                                        let _ = cmd_vm.send(DaemonCmd::VoiceAction {
                                            action: "toggle_mute".into(),
                                            room_id: ch_vm.clone(),
                                        });
                                    }),
                            )
                            .child(
                                btn(
                                    if self.screen_sharing {
                                        "■ Stop Share"
                                    } else {
                                        "Start Share"
                                    },
                                    "btn-ss",
                                )
                                .on_click(move |_, _, _| {
                                    let _ = cmd_ss.send(DaemonCmd::ScreenShareAction {
                                        action: "toggle_share".into(),
                                        bitrate_mbps: cur_br,
                                        fps: cur_fps,
                                    });
                                }),
                            )
                            .child(btn("Watch (Viewer)", "btn-sw").on_click(move |_, _, _| {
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
                                    .child(self.telemetry_summary.clone()),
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
    let (upd_tx, upd_rx) = mpsc::unbounded_channel::<DaemonUpdate>();

    std::thread::Builder::new()
        .name("wireloom-gpui-ipc".into())
        .spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(ipc_worker_loop(socket_path, cmd_rx, upd_tx));
        })
        .expect("spawn ipc thread");

    let upd_rx = Arc::new(Mutex::new(upd_rx));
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
            KeyBinding::new("shift-left", SelectLeft, Some("WlInput")),
            KeyBinding::new("shift-right", SelectRight, Some("WlInput")),
            KeyBinding::new("ctrl-a", SelectAll, Some("WlInput")),
            KeyBinding::new("ctrl-v", Paste, Some("WlInput")),
            KeyBinding::new("ctrl-c", Copy, Some("WlInput")),
            KeyBinding::new("ctrl-x", Cut, Some("WlInput")),
            KeyBinding::new("home", Home, Some("WlInput")),
            KeyBinding::new("end", End, Some("WlInput")),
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
    upd_tx: mpsc::UnboundedSender<DaemonUpdate>,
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
                let _ = upd_tx.send(DaemonUpdate::Disconnected(e.to_string()));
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
        ));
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
                            let _ = client.request(Request {
                                payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                    channel_id,
                                    body_text: body,
                                    attachment_file_id: vec![],
                                })),
                            }).await;
                        }
                        DaemonCmd::EditMessage { event_id, new_body } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::EditMessage(EditMessageRequest {
                                    target_event_id: event_id,
                                    new_body_text: new_body,
                                })),
                            }).await && r.ok
                                && let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await
                            {
                                let _ = upd_tx.send(snap);
                            }
                        }
                        DaemonCmd::DeleteMessage { event_id } => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::DeleteMessage(DeleteMessageRequest {
                                    target_event_id: event_id,
                                })),
                            }).await && r.ok
                                && let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await
                            {
                                let _ = upd_tx.send(snap);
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
                            let host = std::env::var("COMPUTERNAME")
                                .or_else(|_| std::env::var("HOSTNAME"))
                                .unwrap_or_else(|_| "gpui-node".into());
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::InitCluster(InitClusterRequest {
                                    display_name: host,
                                    role: NodeRole::Full as i32,
                                    advertise_endpoints: vec![],
                                })),
                            }).await
                                && r.ok
                                && let Some(response::Payload::InitCluster(ic)) = r.payload
                            {
                                let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ic.invite_code));
                                let _ = upd_tx.send(DaemonUpdate::Banner(format!("Cluster {}", ic.cluster_id_hex)));
                            }
                        }
                        DaemonCmd::CreateInvite => {
                            if let Ok(r) = client.request(Request {
                                payload: Some(request::Payload::CreateInvite(CreateInviteRequest {
                                    ttl_seconds: 0,
                                    override_endpoints: vec![],
                                })),
                            }).await
                                && r.ok
                                && let Some(response::Payload::CreateInvite(ci)) = r.payload
                            {
                                let _ = upd_tx.send(DaemonUpdate::InviteGenerated(ci.invite_code));
                                let _ = upd_tx.send(DaemonUpdate::Banner("Generated new wl1: invite".into()));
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
                                let msg = if r.ok {
                                    "Joined cluster".to_string()
                                } else {
                                    r.error.map(|e| e.message).unwrap_or_else(|| "join failed".into())
                                };
                                let _ = upd_tx.send(DaemonUpdate::Banner(msg));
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
                        | Some(ipc_event::Payload::ClusterStateChanged(_))
                        | Some(ipc_event::Payload::AdaptersChanged(_)) => {
                            if let Some(snap) = fetch_snapshot(&client, &current_channel, "", false).await {
                                let _ = upd_tx.send(snap);
                            }
                        }
                        Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                            if let Some(m) = c.message {
                                let _ = upd_tx.send(DaemonUpdate::ChatReceived(to_msg_view(&m)));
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
                            let _ = upd_tx.send(DaemonUpdate::Telemetry(s));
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
            metrics: format!("{}ms | MTU {}", p.rtt_ms, p.effective_mtu),
            endpoints: p.endpoints.join(", "),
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
    let tag = if m.is_deleted {
        "[tombstone]".to_string()
    } else if m.is_edited {
        "(edited)".to_string()
    } else {
        String::new()
    };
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

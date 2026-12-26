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
use wireloom_crypto::encode_hex;
use wireloom_daemon::{IpcClient, default_socket_path};
use wireloom_proto::ipc::v1::{
    self as ipc, GetStatusRequest, InitClusterRequest, JoinClusterRequest, ListMessagesRequest,
    ListPeersRequest, NodeRole, Request, ScreenShareActionRequest, SendMessageRequest,
    VoiceActionRequest, event as ipc_event, request, response,
};

#[derive(Debug, Parser)]
#[command(
    name = "wireloom-ui-gpui",
    version,
    about = "WireLoom GPUI 0.3 thin GUI head (M3 shootout)"
)]
struct Args {
    #[arg(long, env = "WIRELOOM_SOCKET")]
    socket: Option<PathBuf>,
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
    short_id: String,
    sender: String,
    body: String,
    tag: String,
}

enum DaemonCmd {
    Reconnect,
    Refresh { search_query: String },
    SendMessage { body: String },
    InitCluster,
    JoinCluster { invite: String },
    VoiceAction { action: String },
    ScreenShareAction { action: String },
}

enum DaemonUpdate {
    Connected(String),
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

struct WireLoomGpuiView {
    cmd_tx: mpsc::UnboundedSender<DaemonCmd>,
    connection_status: SharedString,
    node_summary: SharedString,
    telemetry_summary: SharedString,
    action_banner: SharedString,
    last_invite: SharedString,
    peers: Vec<PeerView>,
    messages: Vec<MessageView>,
    // Native EntityInputHandler inputs
    search_input: Entity<ImeInput>,
    composer_input: Entity<ImeInput>,
    invite_input: Entity<ImeInput>,
    ime_single_input: Entity<ImeInput>,
    ime_corner_input: Entity<ImeInput>,
    enter_send_count: u32,
    ime_commit_count: u32,
    ime_log: Vec<String>,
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
                "输入中文拼音: Enter 发送 (EntityInputHandler 组合态自动拦截防误发)",
                cx,
            )
        });
        let invite_input = cx.new(|cx| ImeInput::new("Paste wl1:... invite + Enter", cx));
        let ime_single_input =
            cx.new(|cx| ImeInput::new("单行拼音 Preedit & 候选框跟随压测...", cx));
        let ime_corner_input = cx.new(|cx| ImeInput::new("窗口右下角候选框防漂移压测...", cx));

        cx.subscribe_in(
            &composer_input,
            window,
            |this, input, ev: &ImeInputEvent, window, cx| {
                match ev {
                    ImeInputEvent::Submit(text) => {
                        let trimmed = text.trim().to_string();
                        if !trimmed.is_empty() {
                            let _ = this.cmd_tx.send(DaemonCmd::SendMessage {
                                body: trimmed.clone(),
                            });
                            input.update(cx, |i, cx| i.clear(window, cx));
                            this.enter_send_count += 1;
                            this.push_ime_log(format!(
                                "SEND #{}: \"{}\"",
                                this.enter_send_count, trimmed
                            ));
                        }
                    }
                    ImeInputEvent::BlockedSubmitDuringPreedit => {
                        this.push_ime_log("BLOCKED Enter during GPUI marked_range preedit".into());
                    }
                    ImeInputEvent::Preedit(p) => this.push_ime_log(format!("PREEDIT: \"{p}\"")),
                    ImeInputEvent::Commit(c) => {
                        this.ime_commit_count += 1;
                        this.push_ime_log(format!("COMMIT: \"{c}\""));
                    }
                }
                cx.notify();
            },
        )
        .detach();

        cx.subscribe(&search_input, |this, _, ev: &ImeInputEvent, cx| {
            if let ImeInputEvent::Submit(q) = ev {
                let _ = this.cmd_tx.send(DaemonCmd::Refresh {
                    search_query: q.clone(),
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

        cx.subscribe(&ime_single_input, |this, _, ev: &ImeInputEvent, cx| {
            match ev {
                ImeInputEvent::Preedit(p) => this.push_ime_log(format!("LAB PREEDIT: \"{p}\"")),
                ImeInputEvent::Commit(c) => {
                    this.ime_commit_count += 1;
                    this.push_ime_log(format!("LAB COMMIT: \"{c}\""));
                }
                ImeInputEvent::BlockedSubmitDuringPreedit => {
                    this.push_ime_log("LAB BLOCKED Enter during preedit".into());
                }
                ImeInputEvent::Submit(s) => this.push_ime_log(format!("LAB ENTER: \"{s}\"")),
            }
            cx.notify();
        })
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
            telemetry_summary: "Telemetry: Idle (M4/M5 ready)".into(),
            action_banner: "".into(),
            last_invite: "".into(),
            peers: Vec::new(),
            messages: Vec::new(),
            search_input,
            composer_input,
            invite_input,
            ime_single_input,
            ime_corner_input,
            enter_send_count: 0,
            ime_commit_count: 0,
            ime_log: Vec::new(),
        }
    }

    fn push_ime_log(&mut self, line: String) {
        self.ime_log.insert(0, line);
        self.ime_log.truncate(24);
    }

    fn apply_daemon_update(&mut self, upd: DaemonUpdate, cx: &mut Context<Self>) {
        match upd {
            DaemonUpdate::Connected(ver) => {
                self.connection_status = format!("Connected (v{ver})").into();
                let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                    search_query: self.search_input.read(cx).text().to_string(),
                });
            }
            DaemonUpdate::Disconnected(reason) => {
                self.connection_status = format!("Offline: {reason}").into();
            }
            DaemonUpdate::Snapshot {
                node_summary,
                peers,
                messages,
            } => {
                self.node_summary = node_summary.into();
                self.peers = peers;
                self.messages = messages;
            }
            DaemonUpdate::ChatReceived(m) => {
                if self.search_input.read(cx).text().trim().is_empty() {
                    if let Some(ex) = self.messages.iter_mut().find(|x| x.short_id == m.short_id) {
                        *ex = m;
                    } else {
                        self.messages.push(m);
                    }
                } else {
                    let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                        search_query: self.search_input.read(cx).text().to_string(),
                    });
                }
            }
            DaemonUpdate::Telemetry(t) => self.telemetry_summary = t.into(),
            DaemonUpdate::Banner(b) => self.action_banner = b.into(),
            DaemonUpdate::InviteGenerated(inv) => {
                self.last_invite = inv.into();
                let _ = self.cmd_tx.send(DaemonCmd::Refresh {
                    search_query: self.search_input.read(cx).text().to_string(),
                });
            }
        }
    }
}

fn btn(label: &'static str, id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .bg(rgb(0x1f2937))
        .border_1()
        .border_color(rgb(0x374151))
        .text_size(px(12.0))
        .text_color(rgb(0xf1f5f9))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x334155)))
        .child(label)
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
            // Prevent titlebar drag handler from stealing button clicks.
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
        let scale_diag = format!(
            "GPUI 0.3 | {platform} | Scale {scale:.2}x | Logical {log_w:.0}x{log_h:.0} -> Physical {phys_w}x{phys_h} px"
        );

        let decorations = window.window_decorations();
        let is_csd = matches!(decorations, Decorations::Client { .. });
        let is_maximized = window.is_maximized();
        let controls = window.window_controls();
        let show_resize_handles = is_csd && !is_maximized;

        let cmd_reconn = self.cmd_tx.clone();
        let cmd_ref = self.cmd_tx.clone();
        let search_q = self.search_input.read(cx).text().to_string();
        let cmd_init = self.cmd_tx.clone();
        let cmd_voice_j = self.cmd_tx.clone();
        let cmd_voice_m = self.cmd_tx.clone();
        let cmd_share = self.cmd_tx.clone();
        let cmd_watch = self.cmd_tx.clone();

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
                        .on_click(|_, window, _| {
                            window.minimize_window();
                        }),
                );
            }
            if controls.maximize {
                let max_glyph = if is_maximized { "❐" } else { "□" };
                win_buttons = win_buttons.child(
                    csd_btn(max_glyph, "csd-max", false)
                        .window_control_area(WindowControlArea::Max)
                        .on_click(|_, window, _| {
                            window.zoom_window();
                        }),
                );
            }
            win_buttons = win_buttons.child(
                csd_btn("✕", "csd-close", true)
                    .window_control_area(WindowControlArea::Close)
                    .on_click(|_, window, _| {
                        window.remove_window();
                    }),
            );

            root = root.child(
                div()
                    .id("csd-titlebar")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .h(px(38.0))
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
                                    .child("WireLoom — GPUI 0.3 Thin Head (Wayland CSD)"),
                            ),
                    )
                    .child(win_buttons),
            );
        }

        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(10.0))
            .gap(px(8.0))
            // Top bar
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb(0x161b26))
                    .border_1()
                    .border_color(rgb(0x2d3748))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .items_center()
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
                                    .child(
                                        div().text_size(px(12.0)).child(self.node_summary.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.0))
                                    .child(btn("Reconnect", "btn-reconn").on_click(
                                        move |_, _, _| {
                                            let _ = cmd_reconn.send(DaemonCmd::Reconnect);
                                        },
                                    ))
                                    .child(btn("Refresh", "btn-refresh").on_click(
                                        move |_, _, _| {
                                            let _ = cmd_ref.send(DaemonCmd::Refresh {
                                                search_query: search_q.clone(),
                                            });
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xa5f3fc))
                                    .child(scale_diag),
                            )
                            .child(div().text_size(px(12.0)).text_color(rgb(0xcbd5e1)).child(
                                "清晰度基准 12px/14px 超高清投屏 1408 MTU — 1px 细线零模糊检测",
                            )),
                    )
                    .child(div().h(px(1.0)).w_full().bg(rgb(0x64748b))),
            )
            // Main 3-column layout
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    // Left: Peers
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(270.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(px(8.0))
                            .gap(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x131720))
                            .border_1()
                            .border_color(rgb(0x283140))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .child("Online Peers (WireGuard / PEX)"),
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
                            .child(btn("Init Cluster & Generate Invite", "btn-init").on_click(
                                move |_, _, _| {
                                    let _ = cmd_init.send(DaemonCmd::InitCluster);
                                },
                            ))
                            .child(div().text_size(px(10.0)).text_color(rgb(0x94a3b8)).child(
                                if self.last_invite.is_empty() {
                                    SharedString::from("Invite: (none)")
                                } else {
                                    self.last_invite.clone()
                                },
                            ))
                            .child(self.invite_input.clone()),
                    )
                    // Center: Chat + FTS5 + Composer
                    .child(
                        div()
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
                                            .child("#general — Local-First OpLog Chat"),
                                    )
                                    .child(div().w(px(240.0)).child(self.search_input.clone())),
                            )
                            .child(
                                div()
                                    .id("chat-scroll")
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .gap(px(6.0))
                                    .children(self.messages.iter().map(|m| {
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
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
                                                            .text_color(rgb(0xfbbf24))
                                                            .child(m.tag.clone()),
                                                    ),
                                            )
                                            .child(div().text_size(px(14.0)).child(m.body.clone()))
                                    })),
                            )
                            .child(self.composer_input.clone()),
                    )
                    // Right: IME Stress Lab
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(330.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p(px(8.0))
                            .gap(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x131720))
                            .border_1()
                            .border_color(rgb(0x283140))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .child("简中输入法专项压测 (EntityInputHandler)"),
                            )
                            .child(self.ime_single_input.clone())
                            .child(div().text_size(px(11.0)).text_color(rgb(0xa5f3fc)).child(
                                format!(
                                    "Send: {} | Commit: {}",
                                    self.enter_send_count, self.ime_commit_count
                                ),
                            ))
                            .child(
                                div()
                                    .id("ime-log-scroll")
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .gap(px(2.0))
                                    .children(self.ime_log.iter().map(|line| {
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(0x94a3b8))
                                            .child(line.clone())
                                    })),
                            )
                            .child(div().text_size(px(11.0)).child("右下角候选框防漂移压测:"))
                            .child(self.ime_corner_input.clone()),
                    ),
            )
            // Bottom telemetry bar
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
                            .child(btn("Join / Leave Voice", "btn-vj").on_click(move |_, _, _| {
                                let _ = cmd_voice_j.send(DaemonCmd::VoiceAction {
                                    action: "toggle_join".into(),
                                });
                            }))
                            .child(btn("Mute / Unmute", "btn-vm").on_click(move |_, _, _| {
                                let _ = cmd_voice_m.send(DaemonCmd::VoiceAction {
                                    action: "toggle_mute".into(),
                                });
                            }))
                            .child(
                                btn("Start / Stop 50Mbps Share", "btn-ss").on_click(move |_, _, _| {
                                    let _ = cmd_share.send(DaemonCmd::ScreenShareAction {
                                        action: "toggle_share".into(),
                                    });
                                }),
                            )
                            .child(btn("Watch Remote (Viewer)", "btn-sw").on_click(
                                move |_, _, _| {
                                    let _ = cmd_watch.send(DaemonCmd::ScreenShareAction {
                                        action: "watch".into(),
                                    });
                                },
                            )),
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
                // 4 edges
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
                // 4 corners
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
    eprintln!("[wireloom-ui-gpui] starting (socket={})", socket_path.display());
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<DaemonCmd>();
    let (upd_tx, upd_rx) = mpsc::unbounded_channel::<DaemonUpdate>();

    // Dedicated background Tokio runtime driving AF_UNIX Protobuf IPC
    std::thread::Builder::new()
        .name("wireloom-gpui-ipc".into())
        .spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            rt.block_on(ipc_worker_loop(socket_path, cmd_rx, upd_tx));
        })
        .expect("spawn ipc thread");

    let upd_rx = Arc::new(Mutex::new(upd_rx));
    application().run(move |cx: &mut App| {
        eprintln!("[wireloom-ui-gpui] gpui app ready, displays={}", cx.displays().len());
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

        let bounds = Bounds::centered(None, size(px(1260.0), px(820.0)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("org.wireloom.gpui".into()),
                #[cfg(target_os = "linux")]
                window_decorations: Some(gpui::WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    title: Some("WireLoom — GPUI 0.3 Thin Head (M3 Shootout)".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                eprintln!("[wireloom-ui-gpui] building root view (scale={:.2}x)", window.scale_factor());
                cx.new(|cx| WireLoomGpuiView::new(cmd_tx.clone(), upd_rx.clone(), window, cx))
            },
        );
        cx.activate(true);
        cx.spawn(async move |cx| {
            match opening.await {
                Ok(_) => eprintln!("[wireloom-ui-gpui] window opened successfully"),
                Err(err) => {
                    eprintln!("[wireloom-ui-gpui] failed to open window: {err:#}");
                    let _ = cx.update(|cx| cx.quit());
                }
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
                // Wait for explicit Reconnect or retry after 3s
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
                        DaemonCmd::Refresh { search_query } => {
                            if let Some(snap) = fetch_snapshot(&client, &search_query).await {
                                let _ = upd_tx.send(snap);
                            }
                        }
                        DaemonCmd::SendMessage { body } => {
                            let _ = client.request(Request {
                                payload: Some(request::Payload::SendMessage(SendMessageRequest {
                                    channel_id: "general".into(),
                                    body_text: body,
                                    attachment_file_id: vec![],
                                })),
                            }).await;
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
                                let _ = upd_tx.send(DaemonUpdate::Banner(msg));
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
                                            if action == "watch" && try_spawn_viewer(&socket_path) {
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
                                let _ = upd_tx.send(DaemonUpdate::Banner(msg));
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
                        | Some(ipc_event::Payload::ClusterStateChanged(_)) => {
                            if let Some(snap) = fetch_snapshot(&client, "").await {
                                let _ = upd_tx.send(snap);
                            }
                        }
                        Some(ipc_event::Payload::ChatMessageReceived(c)) => {
                            if let Some(m) = c.message {
                                let _ = upd_tx.send(DaemonUpdate::ChatReceived(to_msg_view(&m)));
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
                            let _ = upd_tx.send(DaemonUpdate::Telemetry(s));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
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
    let tag = if m.is_deleted {
        "[tombstone]".to_string()
    } else if m.is_edited {
        "(edited)".to_string()
    } else {
        String::new()
    };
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

# WireLoom × Homealo 融合实施总规划（Forza 动态刷新率全五端 + 底座增强）

> **用途**：本规划文档可直接交由新对话窗口直接按阶段执行。
> **当前仓库基线**：`origin/main` = `833a085`（本地工作区已有已修复但**尚未编译**的 `wireloom-viewer` SHM 残留帧改动：`core-video/src/frame_shm.rs`、`core-video/src/engine.rs`、`clients/viewer/src/main.rs`，将在 Phase 1 一并编译验证）。
> **参考源项目**：`https://github.com/tangchicai/homealo`（可通过 `gh` / GitHub API 读取）。

---

## 0. 绝对不可违背的既有铁律（全部继承并强制门禁）

所有新增代码与重构**必须 100% 遵守** [AGENTS.md](../AGENTS.md) 与 [docs/PERFORMANCE.md](PERFORMANCE.md)：

1. **技术栈铁律**：除 `clients/avalonia` GUI 壳使用 .NET 11 + Avalonia 12 外，**核心引擎与主要框架全部使用 Rust 编写**（`core/crates/*` + `clients/{iced,gtk4-wayland,gpui,viewer}`，`clients/qt6` 为薄 C++/QML 壳），全部 UI 壳严格极薄，仅通过跨平台本机 `AF_UNIX` 长度前缀 Protobuf（`[u32 LE][IpcEnvelope]`，上限 4 MiB）+ 只读共享内存环（SHM）与 `wireloomd` 通信。
2. **动态刷新率铁律（严禁写死 60fps！）**：
   - 任何 GUI 壳的 Forza 仪表盘渲染**严禁**出现固定 `16ms` / `60fps` 定时器（禁止 `sleep(16ms)`、`timeout_add(16)`、`QTimer(16)`、`timer(16ms)`）。
   - 必须使用各框架**原生显示合成器 VSync / VRR 帧回调**，在 60 / 90 / 120 / 144 / 165 / 240 / 360 Hz 显示器上自然跑满屏幕真实刷新率，并实时显示 `VSync Hz / Draw Hz / UDP Hz`。
3. **零空闲 CPU（~0.0%）与零空闲写盘（0 B/s）**：
   - Forza 开关关闭或游戏未发包（空闲 > 2s）时：**0 监听端口、0 后台采集线程、0 定时 VSync 回调、0 IPC 广播、0 字节写盘**（`forza-telemetry.shm` 惰性创建，空闲绝不写入）。
   - `cargo test --workspace` 中的 `idle_zero_disk_writes_regression` 必须持续通过。
4. **热路径零临时堆分配**：Forza 60..240 Hz UDP 解析、多车状态写入 SHM、SHM 读取、音频回调、视频编解码与网络封包热路径禁止每帧动态 `Vec::new()` / `to_vec()` / JSON 序列化。
5. **零噪声 WireGuard 直连 & 现代协议栈**：排除 `sing-box`/`Clash` `ProxyTun` 与 FakeIP（`198.18.0.0/15`），遵循 MTU `1408` (`DF=1`)；Linux `cpal` 仅 `pipewire`；`rustls` 默认特性（`aws-lc-rs` + 后量子 `X25519MLKEM768`，仅 TLS 1.3）。
6. **Linux 纯 Wayland 零 X11**：所有 Linux 壳与 `wireloom-viewer` / `wireloom-hud` 禁用 X11 特性，`ldd` 零 `libX11` / `libxcb`。
7. **双微架构卫生 (`x86-64-v3` & `x86-64-v2`)**：严禁 `-march=native` / `-C target-cpu=native`，`v2` 必须通过 `qemu-x86_64 -cpu Nehalem` 防 `SIGILL` 门禁。
8. **既有聊天与本地化标准全保留**：`en-US` 原生 + 完整 `zh-Hans` 本地化（含所有新增 Forza/设置/语音文案）、纯系统原生通知（严禁自绘弹窗与手动播音）、点击切换简短/完整时间戳 + 顶部中央悬浮日期、可选中文本 + 右键菜单、多行 + Markdown/代码块、Telegram Desktop 滚动位置记忆与右下角未读 `↓ N` 回底按钮。

---

## 1. 本轮范围与优先级锁定

- **本轮主线（立即落地）**：
  1. **Rust 核心 `core-forza`** + **无锁共享内存 `forza-telemetry.shm`** + **WireGuard 集群内零配置多车手遥测分发**；
  2. **全部 5 个 GUI 壳（`iced`、`gtk4-wayland`、`gpui`、`qt6`、`avalonia`）完整支持 Forza 动态刷新率仪表盘**（单车完整仪表 + 双车同屏 PK + 赛道轨迹 + 速度/RPM 曲线 + G 力雷达 + 姿态仪 + 独立透明 HUD）；
  3. **人机交互最优布局重构**：常驻聊天永不退场 + 原右侧 `Network` 面板迁入 `Settings` 设置页 + 预留「共享中心（剪贴板 / 文件与视频库 / 象棋）」统一扩展入口；
  4. **底座同步补强**：`core-net` 吸收 Homealo 网卡锁定 (`SO_BINDTODEVICE`/`IP_UNICAST_IF`)、免提权路由健康诊断与 `sing-box` 旁路规则；`core-audio` 吸收 Homealo 语音精华（多档位立体声/无损 PCM、每人 0–200% 音量 + Tanh 软限幅、Deafen、VAD 250ms 尾音 + PTT、设备热切换、独立 DSP 开关）。
  5. **连带验证**：编译验证本机已修改的 `wireloom-viewer` SHM 残留帧修复。
- **延后阶段（本轮不急着用 Rust 重构，仅保留 UI 入口/扩展位）**：
  - 跨设备剪贴板（含抖音直播流过期解析 + MPV）、仿 Jellyfin 本地视频库、中国象棋/揭棋（保留在共享中心占位/后续 Phase 2 推进）。

---

## 2. 最优人机交互（HCI）深度设计与空间布局

### 2.1 核心场景分析与交互原则

玩家使用 WireLoom 时的 4 个真实高频场景：
1. **边跑 FH5/FH6 或围观朋友跑车，边实时聊天语音**（副屏 / 宽屏分屏）；
2. **全屏玩游戏时需要零遮挡实时遥测**（游戏内顶层透明穿透 HUD）；
3. **日常纯聊天与语音开黑**（未开 Forza，界面应极致干净轻盈）；
4. **临时排查 WireGuard / `sing-box` 路由或切音频设备**（低频维护动作，不该常年占主屏空间）。

### 2.2 为什么采用「双态自适应布局 + 左仪表右聊天」是最优 HCI？

```mermaid
flowchart LR
    subgraph ChatMode["态 A：日常聊天态（未开 Forza / 轻任务）"]
        A1["左栏 236px<br/>频道列表 · 在线节点 · 邀请码"]
        A2["主聊天视口（宽幅）<br/>Markdown · FTS5 · 置顶日期 · 未读回底"]
        A3["右抽屉 340px（可一键收起）<br/>🧰 共享中心（文件 / 预留剪贴板·象棋）<br/>🎙️ 语音&投屏细调"]
        A1 --- A2 --- A3
    end

    subgraph RaceMode["态 B：Forza 监测协作态（打开 FH5/FH6 时自动切换）"]
        B1["极窄导航条 52px<br/>💬 频道浮层<br/>🏎️ Forza（高亮）<br/>🧰 共享中心<br/>⚙️ 设置&网络"]
        B2["左侧 Forza 监测大舞台（65%–70%，可拖拽分栏）<br/>单行精简顶栏（车型/PI · 单车/PK · 好友胶囊 · VSync/Draw/UDP Hz · 📸战报 · HUD）<br/>＋ 动态刷新率高对比赛车仪表（占 ≥85% 面积）"]
        B3["右侧常驻聊天栏（30%–35%，≥340px，永不退场）<br/>频道切换 · 多行回复 · 实时收发车况战报卡片 · 未读回底"]
        B1 --- B2 --- B3
    end
```

**5 项关键 HCI 工学决策**：
1. **常驻聊天置右（可一键左右镜像）**：
   - 宽屏（16:9 / 4K 1.50x）纵向高度稀缺，聊天放底部会压扁仪表且只能看 3 行消息；放右侧符合左主视觉（仪表/赛道）+ 右流式对话（直播弹幕/Discord 舞台）的肌肉记忆。
   - 提供 **⇄ 镜像按钮**（若副屏在游戏主屏左侧，用户可将聊天放最右侧紧贴游戏主屏边缘，余光即可一眼扫到聊天新消息！）。
2. **极窄 52px 导航条释放 184px 横向净空**：进入 Forza 协作态时，左侧 236px 频道/节点栏自动折叠为 52px 图标条（悬停或点击弹出频道切换浮层，未读消息用徽章提醒），最大化给转速表/双车 PK/赛道图腾出空间。
3. **渐进式披露（Progressive Disclosure）消灭按钮墙**：
   - Homealo 原 Forza 页顶部有 3 排 20+ 按钮，视觉干扰偏强；
   - WireLoom 改为 **单行 40px 极简状态/切换顶栏**（车型级别/PI/车名 · 单车/双车PK · 自动发现的好友车手胶囊 · `Live / VSync / Draw / UDP Hz` 实时徽章 · `📸发车况到聊天` · `HUD` · `⚙控制`），低频项（Demo 模式、Demo Hz 60/120/144/240、公英制、Profile、UDP 录制、CSV、自定义车名/昵称）收进可展开抽屉，**让 ≥85% 的舞台面积纯属赛车仪表**。
4. **遥测与聊天的零摩擦联动**：
   - **一键 `📸 发战报`**：把当前车手（或双车 PK 速度差/间距/极速/最佳圈速）格式化为一条精炼 Markdown 战报直接发进当前聊天频道。
   - **零配置好友多车汇聚**：彻底消灭手工填 `http://10.240.0.2:7080`！同集群内只要有好友开启 Forza UDP，顶栏自动弹出其车手胶囊（绿点 + 昵称 + 车型 + 车速），点选即跟车，点「双车 PK」即同屏红蓝对抗。
5. **低频维护沉底，高频控制常驻**：
   - 原右侧 `Network` 面板彻底迁入 **⚙️ 设置 → 网络与旁路路由**；
   - 底部 42px 全局状态条只保留最高频交互：`语音进出 / 静音 / 耳聋 / PTT 指示` · `投屏 / Watch` · `WG 链路与路由健康灯`（绿色正常；一旦被 `sing-box` 劫持立即变红橙，点击直达设置页修复）。

---

## 3. 核心架构：零拷贝动态刷新率引擎（Rust `core-forza` + SHM + 边缘唤醒）

### 3.1 为什么用 `forza-telemetry.shm` + 边缘 IPC 事件？

如果通过 `AF_UNIX` Protobuf 每秒向 GUI 推送 120–240 次完整遥测结构体，既浪费 CPU/堆分配，又无法匹配不同显示器的真实 VSync 节拍。采用与 `video-frames.shm` 同源的 **无锁共享内存 + 边缘唤醒** 设计：

```mermaid
sequenceDiagram
    participant Game as Forza FH5/FH6 (UDP 5300/5555)
    participant Core as wireloomd (core-forza)
    participant Mesh as WG Encrypted UDP (P2 QoS)
    participant Shm as forza-telemetry.shm (~256 KiB)
    participant Gui as 5 Thin GUI Heads (Adaptive VSync)

    Note over Core,Gui: 空闲态：0 UDP 端口 · 0 VSync 回调 · 0 IPC · 0 B/s 写盘
    Game->>Core: 收到首包 (232/311/323/331B)
    Core->>Shm: 零分配写入槽位 + generation.fetch_add(1, Release)
    Core-->>Mesh: 按需 20/30/60Hz P2 广播给订阅的好友（绝不抢占 P0 语音）
    Core-->>Gui: 仅发送 1 次边缘 IPC 事件 ForzaStateChanged(active=true, shm_path)
    loop 活跃态：挂钩显示器真实 VSync (60/120/144/165/240/360Hz/VRR)
        Gui->>Shm: 无锁读取 atomic generation（未变化则跳过重绘；变化或插值中则零分配重绘）
    end
    Note over Core,Gui: 游戏暂停/停包 > 2s
    Core-->>Gui: 发送 1 次边缘 IPC 事件 ForzaStateChanged(active=false)
    Gui->>Gui: 渲染最终静止帧并注销 VSync 回调 -> 立刻回到 0.0% CPU
```

### 3.2 新增 Rust Crate：`core/crates/core-forza`

全部纯 Rust 零分配实现，100% 兼容 `x86-64-v2`（无 AVX 泄漏）：
- **`parser.rs`**：完整移植 `ForzaParser`（SLED 232B / FM7 311B / FH4·FH5·FH6 323B 含 FH6 12B `CarGroup`/`Smashable` 与 R/X 级推断 / FM23 331B 含胎耗与赛道号），计算 G-Force、漂移角、转向平衡、ABS 抱死、打滑、腾空、路肩、积水深度，全程零堆分配（直接写入固定结构体）。
- **`cars.rs`**：内置编译期打包或数据目录加载 `data/cars.json`（从 Homealo 迁入），支持自定义车型名与车手昵称，通过 WireLoom OpLog 自动同步给集群好友。
- **`analytics.rs` & `shm.rs`**：
  - `#[repr(C)]` 固定布局无锁共享内存 `ForzaShmRing`（约 256 KiB，页对齐，与 `FrameRingWriter` 一样仅在活跃时创建并在停用时 `clear()`）：
    - 全局头：`magic ("WLFZ")`, `version`, `generation: AtomicU64`, `active_flags`, `driver_count`, `primary_driver_idx`, `udp_hz`, `demo_active`, `demo_dual`, `game_profile`
    - 车手数组（最多 16 位车手，每槽双缓冲 `prev` + `curr` + `sample_mono_ns` 以支持高刷显示器 120–360Hz 平滑插值，以及最高速、峰值 G、圈速、实时 Hz）
    - 轨迹环形缓冲（主车/PK 红蓝双车各 2,048 个 `(x, z, speed_kph)` 点）
    - 曲线环形缓冲（速度/RPM/油门/刹车历史 600 点，支持 1m / 5m / 10m 窗口）
    - G-Force 尾迹（最近 64 点）
  - 提供纯 Rust `ForzaShmReader`（供 `iced`/`gtk4`/`gpui`/`viewer-hud` 直接使用）与 C++/C# 对齐布局读取器（供 `qt6` 与 `avalonia` 直接只读 `mmap` / `MemoryMappedFile` 读取，零序列化开销！）。
- **`udp_hub.rs` & `simulator.rs`**：
  - 按需绑定选定网卡（避开 `ProxyTun`）监听 Forza UDP（默认 `5300`/`5555`）；关闭时立即释放 socket 与线程。
  - 内置高精度单车/双车模拟 Demo（支持 60/120/144/240 Hz，Linux 用 `timerfd` / 精确 deadline，Windows 用 `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`，避免忙等 CPU）。
  - 原始 `.wlcap` UDP 录制与 CSV 导出（仅在显式点击录制时写盘）。
  - 集群多车分发：在 `core-net` 的 UDP 媒体通道增加 `ForzaTelemetry` 载荷类型（归 `P2` 优先级、带 `aws-lc-rs` 加密、仅发给已开启 Forza 订阅的在线好友），零配置实现多车同屏 PK。

### 3.3 5 个 GUI 壳的动态刷新率（Adaptive VSync）渲染实现方案

**严格杜绝 60fps 硬编码！** 所有 5 个壳统一渲染一套完整的赛车仪表规范（24-LED 换挡灯带、超大速度/档位环、四轮热力/悬架/滑移/磨损图、实时动态条、涡轮/功率/扭矩/油量卡片、转向+4踏板、G 力雷达、双车 PK 拔河横幅 + 红蓝双卡、赛道红蓝双轨迹图、速度/RPM 折线图、姿态地平仪）：

| GUI 壳 | 渲染画布技术 | 原生动态 VSync 驱动机制（自适应 60–360Hz / VRR） | 空闲 0% CPU 停帧机制 |
| --- | --- | --- | --- |
| **`clients/iced`** | `iced::widget::canvas` (`wgpu` GPU 加速矢量路径) + `Cache` 静态底图缓存 | `window::frames()` 订阅（直接挂钩 `winit` Wayland `wl_surface::frame` / Win32 DWM VSync），帧内读取 `ForzaShmReader` 并按 `dt` 插值 | `forza_streaming == false` 且插值收敛后返回 `Subscription::none()`，立刻 0 唤醒 |
| **`clients/gtk4-wayland`** | `gtk4::DrawingArea` / `GLArea` + Cairo/GSK 矢量绘制（静态网格/刻度缓存） | `widget.add_tick_callback(\|w, clock\| ...)` 直接绑定 Wayland `GdkFrameClock`（原生跟屏 120/144/240Hz + VRR），仅当 `generation` 变化或插值未收敛时 `queue_draw()` | 停流或窗口隐藏时返回 `ControlFlow::Break` 自动移除回调，0 唤醒 |
| **`clients/gpui`** | GPUI `canvas` / `PathBuilder` + 硬件着色矢量图元 | 渲染末尾条件调用 `window.request_animation_frame()`（直连 Wayland `wl_surface::frame`），读取 `ForzaShmReader` 对比 `generation` | 停流/收敛/切换离开 Forza 视图后不再请求下一帧，0 唤醒 |
| **`clients/qt6`** | `QQuickPaintedItem` / 自定义 `QQuickItem` (`QSGNode` 场景图 GPU 批量绘制) + `ForzaShmReader` (C++ `mmap`) | QML `FrameAnimation`（由 Qt Scene Graph `wl_surface::frame` / DWM VSync 原生驱动，无 `QTimer` 60fps 限制），`running: wireloom.forzaStreaming && root.forzaVisible` | `running` 置 `false` 时 Qt 渲染线程完全休眠，0 唤醒 |
| **`clients/avalonia`** | 直接复用并重构 Homealo 已打磨好的 **SkiaSharp 原生仪表控件**（`MainDashboardSkiaView`、`DualPkSkiaView`、`GMeterSkiaView`、`TrackMapSkiaView`、`SpeedRpmChartSkiaView`、`AttitudeHorizonSkiaView`），数据源无缝对接只读 `forza-telemetry.shm` | `TopLevel.RequestAnimationFrame(Action<TimeSpan>)`（Homealo 已验证可跑满 120–360Hz），内置 `vsyncFps` 与 `drawFps` 实测统计 | 停流、切离视图或窗口最小化时立即停止续订 `RequestAnimationFrame`，0 唤醒 |

> [!TIP]
> **独立游戏内透明点击穿透 HUD**：复用 `clients/viewer` 同一套纯 Rust `winit + wgpu` 零 X11 架构，新增 `--mode hud`（或 `wireloom-hud` 二进制），直接只读 `forza-telemetry.shm`，全 5 个 GUI 壳的「HUD」按钮一键拉起！Windows 支持 `WS_EX_TRANSPARENT` 鼠标穿透 + `Ctrl+Alt+L` 锁定，Linux 纯 Wayland 支持无边框透明置顶小窗，且同样严格按显示 VSync 动态刷新、无数据停帧。

---

## 4. 网络增强与语音升级明细（并行融入本轮）

### 4.1 `core-net` 网络增强（原 Network 面板迁入 Settings → Network）
- 移植 `SocketInterfaceBinding`（Windows `IP_UNICAST_IF` / Linux `SO_BINDTODEVICE`）防止回包漂移到 `ProxyTun`。
- 新增 `route_diag.rs`：免提权查询内核最佳路由（Windows `GetBestRoute2` / Linux `ip route get` 或 Netlink），判定每个 WG 好友外层 Endpoint 及内网段是否被 `ProxyTun` 劫持。
- 新增 `route_bypass.rs`：解析 WG `.conf` `[Peer]`、规划旁路主机路由、一键生成 `sing-box` `route_exclude_address` JSON 片段、支持按需提权应用/清理（绝不后台轮询）。

### 4.2 `core-audio` 语音升级（对标 Homealo Voice 长处）
- **多档位音质**：`32/64k` 单声道 Opus VOIP、`128/256/510k` 48kHz 立体声全频带 Opus Audio、`16-bit (1536k)` / `24-bit (2304k)` 立体声无损 PCM（沿用 MTU-safe 960B 分片，完全兼容 WG 1408 MTU）。
- **混音与防爆音**：每节点独立 `0%–200%` 音量滑块（持久化到本地）+ 独立本地静音 + 全局 Deafen + 总输出 `0%–200%` + `0.85` 拐点 Tanh 软限幅。
- **门控与设备**：可调 dBFS VAD 门限 + `250ms` 尾音保持（Hangover）+ UI/全局 PTT（Windows 全局钩子 / Linux 纯 Wayland `xdg-desktop-portal` `GlobalShortcuts`）；PipeWire/WASAPI 输入输出设备列表枚举与热切换；AEC3 / NS（4 档）/ AGC2 / 后置稳态降噪独立开关（支持一键「戴耳机 24-bit 纯净直通」）。
- **每节点遥测 & 自动中继**：上报每节点 RMS 说话状态、RTT、RFC 3550 Jitter、2s 丢包率、自适应抖动缓冲深度（20–120ms）、收发编码与实时码率；端到端直连超时 1.5s 自动经群内共同直连的 Full 节点中继兜底。

---

## 5. 分阶段执行清单（供新窗口按序推进）

### Phase 1：基础验证 + Core 底座（`core-forza` + `core-net` 路由 + `core-audio` 语音升级 + Protobuf IPC）
1. 先编译并跑通 `cargo test --workspace` 验证已修改的 `wireloom-viewer` SHM 残留帧修复（`clear()` / `skip_existing()` / `reset_cursor()`）。
2. 新增 `core/crates/core-forza`（`parser` / `cars` / `analytics` / `shm` / `udp_hub` / `simulator`），复制 `data/cars.json`，补齐单元测试（含 FH6/FH5/FH4/FM23/SLED 解析、SHM 读写、零空闲写盘回归）。
3. `core-net` 接入 `ForzaTelemetry` P2 集群广播、出站网卡绑定、路由健康诊断与 `sing-box` 旁路规划；`core-audio` 接入立体声/无损档位、独立混音+Tanh 软限幅、VAD 250ms 尾音、PTT、设备热切换与独立 DSP 开关。
4. 扩展 `proto/ipc/v1/`（`forza.proto`、`network.proto`、`media.proto`）与 `core-lib` IPC 处理，保持 `idle_zero_disk_writes_regression` 全绿。

### Phase 2：五端 UI 新架构重构 + Forza 动态刷新率仪表盘全落地
1. 升级 `clients/common`（新增 `forza_shm` 只读封装 + 全部新 UI `en-US`/`zh-Hans` 本地化词条 + 自适应分栏/镜像状态持久化）。
2. 逐端完成 **新双态布局（常驻聊天永不退场 + Network 移入 Settings + 共享中心预留入口 + 升级版语音控制）+ 动态刷新率 Forza 仪表盘（绝不写死 60fps，实测 VSync/Draw/UDP Hz）**：
   - `clients/iced`（`wgpu` Canvas + `window::frames()` 按需 VSync）
   - `clients/avalonia`（复用 Homealo Skia 仪表控件对接 `forza-telemetry.shm` + `RequestAnimationFrame`）
   - `clients/gtk4-wayland`（Cairo/GSK 仪表 + `add_tick_callback` 按需 `GdkFrameClock`）
   - `clients/gpui`（GPUI 矢量 Canvas + 按需 `request_animation_frame`）
   - `clients/qt6`（QML/C++ `QQuickItem` 仪表 + `FrameAnimation` 按需同步）
3. `clients/viewer` 新增 `--mode hud` 独立透明点击穿透 Forza HUD（Windows `WS_EX_TRANSPARENT` + Linux 纯 Wayland 无边框透明置顶），5 端一键拉起。

### Phase 3：全量回归验证、双微架构打包与实机验收
1. `cargo test --workspace`（含 `idle_zero_disk_writes_regression`）、`clients/common` 测试、`Avalonia` TUnit 测试全部通过。
2. 在 `win7800-25G` 编译发布 Arch Linux `x86-64-v3` + `x86-64-v2`（通过 QEMU `-cpu Nehalem` 防 `SIGILL` 门禁 + 纯 Wayland 零 X11 审计）至内部 Caddy 源，升级本机 `kbl-r` 实测：
   - 空闲 `wireloomd` 写盘 **0 B / 10s**、空闲 CPU **~0.0%**；
   - Forza Demo 120/240Hz 下 5 端仪表盘**实测跑满屏幕真实刷新率**，停止后立刻回落 0% CPU；
   - Forza 监测与聊天同屏协作流畅、一键盘发战报、设置页网络诊断生效。
3. 推送 `origin/main`，同步给出 Windows 编译成品命令。

### Phase 4（后续按需开启，本轮不动）：共享中心三合一 Rust 化
- `core-clipboard`（OpLog 剪贴板 + 抖音直播流过期解析 + MPV）、`core-media-lib`（仿 Jellyfin 片库 + WG HTTP Range + MPV IPC 续播）、`core-games`（象棋/揭棋 10 级并行 PIMC AI + 房主权威防作弊联机）。

---

## 6. 本机与远程编译/发布环境速查（新窗口可直接复用）

- **本地开发机（Arch Linux `kbl-r`，4K 1.50x 纯 Wayland + Fcitx5）**：
  - 工作区：`/home/music/wireloom`（`origin/main` 基线 `833a085`；本地工作区包含已改好但**尚未编译**的 `wireloom-viewer` SHM 残留帧修复：`core/crates/core-video/src/frame_shm.rs`、`core/crates/core-video/src/engine.rs`、`clients/viewer/src/main.rs`）。
  - 本机已安装 `.NET 11`（`/usr/bin/dotnet`，TUnit 测试需用 `dotnet build` 后直接运行测试可执行文件，如 `./tests/WireLoom.Avalonia.Tests/bin/Release/net11.0/WireLoom.Avalonia.Tests`）。
  - 本机**未安装 `rsync`**，同步代码至远程构建机统一使用 `tar -cf - ... | ssh win7800-25G 'tar -xf - -C /root/wireloom'`。
  - 本机已配置 `[wireloom-v3]` Pacman 源，发布后可直接 `sudo pacman -Sy --noconfirm wireloom-core wireloom-viewer wireloom-ui-iced wireloom-ui-gtk4 wireloom-ui-gpui wireloom-ui-qt6 && systemctl --user restart wireloomd.service` 升级实测。
- **远程高性能构建机（7800X3D WSL2 Arch，25G 直连）**：
  - SSH 别名：`ssh win7800-25G`（源码目录 `/root/wireloom`，无 `dotnet`）。
  - 离线 Cargo 缓存：`export CARGO_HOME=/root/.cargo WIRELOOM_CARGO_HOME=/root/.cargo`（`cargo test/check --offline` 可直接复用）。
  - Arch 签名仓库发布（Caddy 服务 `/srv/wireloom-repo` 监听 `10.240.0.2:8088`）：
    ```bash
    export CARGO_HOME=/root/.cargo WIRELOOM_CARGO_HOME=/root/.cargo GNUPGHOME=/var/lib/wireloom-repo/gnupg
    ./packaging/arch/build-signed-repo.sh \
      --tiers v3,v2 --offline \
      --out /srv/wireloom-repo \
      --gpg-key 6624F2646D54DA175E27CB7DD30A3125387A6C7B \
      --wg-host 10.240.0.2:8088
    ```
  - 升级 Arch 包版本前记得把 `packaging/arch/v3/PKGBUILD` 与 `packaging/arch/v2/PKGBUILD` 的 `pkgrel` 递增（当前为 `6`，下一版升为 `7`），并同步更新的 `clients/*/Cargo.lock` 后再构建。
- **GitHub 与参考源码**：
  - 推送 `origin/main` 使用本地代理：`GIT_TERMINAL_PROMPT=0 http_proxy=http://127.0.0.1:8080 https_proxy=http://127.0.0.1:8080 timeout 30 git push origin main`。
  - 参考项目 `https://github.com/tangchicai/homealo`（读取源码请通过 GitHub 插件 `gh api`，无需设 `http_proxy`，也可参考本机已下载副本 `/home/music/.gemini/antigravity/brain/57022bd5-767e-4c77-9c91-75f727481840/scratch/homealo`）。


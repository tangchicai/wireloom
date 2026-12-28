# WireLoom 五端统一菜单 IA 与可拖拽平衡布局实施计划（Plan）

> **基线提交**：`9bd3061`（`0.1.0-16`）  
> **唯一规范真相源**：[`ui-spec/menu_schema.json`](../ui-spec/menu_schema.json) · [`ui-spec/MENU_IA.md`](../ui-spec/MENU_IA.md)  
> **配套执行提示词**：[`docs/PROMPT_UI_IA_UNIFICATION.md`](./PROMPT_UI_IA_UNIFICATION.md)

---

## 0. 绝对不可违背的工程铁律（继承 `AGENTS.md`）

1. **单 Rust Core + 5 个极薄 GUI 壳子**：所有业务逻辑与网络/音视频/Forza 计算留在 `core/crates/*`，5 端严格走 `AF_UNIX` 长度前缀 Protobuf IPC + 只读 SHM，禁止在壳子中写死业务逻辑或轮询线程。
2. **零空闲 CPU（~0.0%）与零空闲写盘（0 B/s）**：
   - 拖拽分栏宽度、切换菜单状态**严禁**使用定时轮询（如 `timeout_add`/`QTimer`/`timer(25ms)`）；
   - `ui-state.json` **严禁**在拖拽过程（`DragDelta`/`position_notify`/`CursorMoved`）中写盘，仅允许在 **拖拽结束（DragCompleted / mouse_up）或窗口关闭时** 原子写入一次；
   - `cargo test --workspace` 中的 `idle_zero_disk_writes_regression` 必须持续通过。
3. **热路径零临时堆分配 & 动态刷新率 VSync**：Forza 仪表盘渲染必须跟屏原生 VSync、空闲立即停帧；修复 Avalonia `ForzaDashboardView.Render()` 每帧分配画笔与 GPUI `forza_view.rs` 每帧 clone `Vec` 的问题。
4. **Linux 纯 Wayland 零 X11 & 双微架构卫生（`v3`/`v2`）**：禁止引入 X11 依赖，禁止 `-march=native` / `-C target-cpu=native`。
5. **完整 `en-US` + `zh-Hans` 本地化 & 原生通知 & 聊天标准**：禁止中英混排、禁止自绘弹窗通知、保留点击切换完整时间戳 + 顶部悬浮日期 + 可选复制 + 全输入框与消息右键菜单 + Markdown/代码块 + Telegram 风格滚动记忆与 `↓ N` 回底。

---

## 1. 目标统一布局与五端平衡蓝图

### 1.1 空间结构（日常态 vs Forza 协作态）

- **固定外部框架（5 端像素级对齐）**：
  - 窗口默认 `1360 × 880`，最小 `980 × 640`；
  - 顶部单行栏 `44px`（左侧：连接状态灯 + 节点摘要省略号截断；右侧：`频道 ▾` / `集群 ▾` / `◧ 折叠抽屉` / `更多 ⋯`）；
  - 左侧固定 `52px` 导航条（`nav`）：`Chat (Ctrl+1)`、`Forza (Ctrl+2)`、`Files (Ctrl+3)` + 分割线 + `Settings (Ctrl+,)`，全模式常驻；
  - 底部状态与媒体栏 `42px`（左侧：5 个 P0 音视频开关 `语音进出 / 静音 / 听筒 / 投屏 / 观看或停止观看` + `语音 ▾` / `投屏 ▾` 触发器；右侧：遥测摘要 + 状态横幅，单行省略号截断）。
- **日常态（`Chat` / `Files` / `Settings`）可拖拽三栏**：
  - **左栏（频道 + 节点）**：默认 `250px`（`200..380px`，可拖拽，支持 `Ctrl+B` 折叠，双击分隔条复原）；内部频道与节点区支持纵向拖拽（频道默认 `150px`，`90..360px`）；原底部占高 `135px` 的集群初始化/邀请区迁入 `节点与集群 ▾` 与 `Settings`。
  - **主工作区**：`flex_1`（`≥ 380px`），随窗口缩放弹性伸缩。
  - **右抽屉（Inspector）**：默认 `330px`（`280..480px`，可拖拽，支持 `Ctrl+Shift+B` 折叠，双击分隔条复原）；承载成员独立混音/语音细调、投屏参数等辅助内容，**必须全量支持垂直滚动 + 按钮自动换行**，不再重复底栏的 4 个音视频按钮。
- **Forza 协作态（`Forza`）可拖拽双栏**：
  - 左侧 `52px` 导航条常驻 + `[Forza 舞台 (默认 66%, ≥560px)] [6px 拖拽条] [完整主聊天栏 (默认 34%, ≥320px)]`；
  - 支持 `⇄` 一键左右镜像，双击分隔条复原 `0.66`；
  - **5 端 Forza 侧边聊天必须直接复用完整主聊天组件**（保留 Markdown、右键菜单、IME 保护、图片预览与 `Ctrl+V` 贴图）。

### 1.2 菜单 IA 统一收口（严格执行 `ui-spec/menu_schema.json` v1.1.0）

- 清理全部重复入口（底栏 vs Media 重复、Peers vs Network `Dial` 重复、双 `Refresh` 重名、Iced 坏掉的窄栏按钮、GTK4/Iced Share Center 死占位文本）。
- 补齐全部 Core 漏出接口（`AddPeer`、`UpdateLocalEndpoints`、`SetAdapterOverride`、`GetFileStatus`、`ScreenShareAction(toggle_watch/stop_watch/start_share_portal/start_share_test/status)`、`VoiceAction(status)`、`ForzaAction(select_drivers/set_car_name/set_driver_alias/set_udp_ports)`），并修复全部 5 端 `Watch` 无法停止观看、PTT Hold 误做点击切换、Forza Hz 按钮打断双车 PK 的共性缺陷。
- 全部 6 项 `danger: true` 操作（删频道、删消息、删文件、移除节点、初始化新集群、重置 Forza 统计）固定置于所属菜单末尾、上方加分割线，并强制弹出/展开二次确认。

---

## 2. 分阶段实施路线图

### Phase 0：共享底座升级（`clients/common` + 协议校验测试）
1. **扩展 `clients/common/src/state.rs`（`UiState`）**：
   - 新增带 `#[serde(default)]` 的持久化字段：`left_pane_width` (`250.0`)、`left_channels_height` (`150.0`)、`right_pane_width` (`330.0`)、`left_pane_collapsed` (`false`)、`right_pane_collapsed` (`false`)；
   - 提供统一的边界钳制方法 `clamp_layout()`（防止多屏/改分辨率后侧边栏越界）；
   - 新增 `voice_vad_threshold_db`（默认 `-45.0`）持久化。
2. **新增 `clients/common/src/menu_spec.rs`**：
   - 通过 `include_str!("../../../ui-spec/menu_schema.json")` 静态嵌入规范并提供强类型 `MenuSchema`、`MenuItemSpec`、`LayoutSpec`；
   - 新增自动化单元测试校验：JSON 解析成功、100% `action_id` 唯一、深度 `≤ 2`、单分组 `≤ 7`、所有 `danger` 项均位于末组且 `divider_before == true && confirm_required == true`。
3. **补齐 `clients/common/src/i18n.rs` 双语词条**：
   - 补全 `en-US` 与 `zh-Hans` 缺失词条（`stop_watching`、`copy_invite`、`reset_layout`、`toggle_left_pane`、`toggle_right_pane`、`add_peer`、`update_endpoints`、`override_adapter`、`inspect_file`、`share_portal`、`share_test`、`confirm_*`、完整 Forza 仪表中文标签与网卡本地化标签），消除所有壳子里的硬编码英文。
4. **验收门禁**：`cargo test -p wireloom-ui-common` 全绿。

---

### Phase 1：GTK4 Wayland 壳子重构（`clients/gtk4-wayland`）
1. **布局重构与可拖拽分栏（修复 Forza 退出乱序 Bug）**：
   - 合并 `adw::HeaderBar` 与 `top_row` 为单行 `44px` 顶栏；新增左侧常驻 `52px` 导航条（`nav`）；
   - 使用 `gtk4::Stack` 分离「日常三栏」与「Forza 双栏」：
     - 日常态：嵌套 `outer_paned`（`left_box` + `inner_paned`）与 `inner_paned`（`center_box` + `right_box`），`left_box` 内用 `left_vpaned` 分割频道与节点；
     - Forza 态：独立 `forza_paned` 承载 `forza_panel` 与重挂载的 `center_box`，支持 `⇄` 镜像与 `forza_split_ratio` 持久化，彻底根除 `reorder_child_after` 错位 Bug；
   - 仅在 `window.connect_close_request` 与折叠/镜像切换时保存 `UiState`（0 拖拽期写盘）。
2. **菜单与右键补齐**：
   - 按 `menu_schema.json` 用 `gtk4::PopoverMenu` / `gtk4::Popover` 实现 6 个一级触发器下拉菜单 + 5 类对象右键菜单（补齐缺失的消息右键菜单、节点混音/观看/移除、文件检查/删除、网卡覆盖、邀请码一键复制、Files 原生 `gtk4::FileDialog`）；
   - 修复 `apply_language_labels` 遗漏 25+ 控件的问题；修复 `ptt_hold_btn` 为真实 `GestureClick` 按下/松开；启动连接时同步 `VoiceAction("status")` / `ScreenShareAction("status")` / `ForzaAction("get_state")`；修复 `Watch` 为 `toggle_watch`；补齐 `60Hz` 与不打断 PK 的 Hz 切换。
3. **Forza FH6 仪表与控件对齐**：将 `forza_view.rs` 补齐至 Homealo 级 FH6 指标、车手切换/自动跟随/互换 A-B、改车型名/车手别名、UDP 端口配置与透明 HUD 启动。
4. **验收门禁**：`cargo build -p wireloom-ui-gtk4`、`ldd` 零 `libX11`/`libxcb`、中英文实时切换无遗漏、拖拽分栏重开记忆正常。

---

### Phase 2：GPUI 壳子重构（`clients/gpui`）
1. **布局重构与可拖拽分栏（修复 Forza 隐藏聊天 Bug）**：
   - 接入常驻 `52px` 导航条 + 单行 `44px` 顶栏 + 统一 `42px` 底栏；
   - 实现 `6px` 拖拽分隔条（使用 `gpui 0.3` 原生 `on_drag` + `on_drag_move<SplitterKind>` + `CursorStyle::ResizeLeftRight`），支持日常左右双栏、频道/节点纵向分栏与 Forza 双栏（`forza_split_ratio` + `forza_chat_mirrored`），拖拽结束时一次性写入 `UiState`；
   - **修复 Forza 模式隐藏聊天 Bug**：进入 Forza 时隐藏左右侧栏，渲染 `[Forza 舞台] [6px 分隔条] [完整 center_col 聊天]`；
   - **修复右侧 Media & Settings 裁切 Bug**：统一外包 `overflow_y_scroll()` 容器。
2. **菜单与浮层升级**：
   - 将底部内联上下文条升级为 **坐标锚定浮层菜单**（支持 `Esc` 关闭、点击空白关闭、Forza 模式下正常显示，绑定稳定 `event_id` 而非易失效的 `msg_idx`）；
   - 补齐 `display_name_input` / `new_channel_input` 右键菜单、邀请码一键复制、Search/Join/Upload 按钮与原生文件选择器、`toggle_watch`、真实按住释放 PTT、启动状态同步、sticky date 偏移修正（减去 `has_older_messages`）。
3. **Forza FH6 仪表与零分配修复**：消除 `forza_view.rs` 每帧 clone 4 个 `Vec` 的临时分配，补齐全量中文 i18n 与 Homealo 级 FH6 车手/端口/改名/HUD 控件。
4. **验收门禁**：`cargo build -p wireloom-ui-gpui`，验证 1360×880 与 980×640 下零裁切、拖拽流畅、空闲 0% CPU。

---

### Phase 3：Iced 壳子重构（`clients/iced`）
1. **布局重构与可拖拽分栏（修复 Forza 窄栏 3/4 失效按钮）**：
   - 用常驻 `52px` 导航条统一日常态与 Forza 态（4 个按钮直接切 `ActiveWorkspace::{Chat, Forza, Files, Settings}`，彻底消灭旧窄栏死链 Bug）；
   - 实现 **自定义 `6px` 拖拽条 `mouse_area` + 条件订阅**（仅 `dragging_pane.is_some()` 时启用 `event::listen_with`，未拖拽 0 事件唤醒，保住 0.0% 空闲 CPU），支持日常左右栏像素宽 + Forza `forza_split_ratio` + 双击复原，仅在 `ButtonReleased` 写盘；
   - 为 Media & Settings 抽屉补齐外层 `scrollable`，将 Forza 控制区升级为分组折叠菜单（消灭 11 按钮横向溢出）。
2. **菜单与浮层升级**：
   - 按 `menu_schema.json` 实现 6 个二级下拉浮层与 5 类右键浮层菜单（用 `stack!` 坐标锚定覆盖层取代底部推挤条，用 `event_id` 替代 `msg_idx`）；
   - 修复 `last_invite` 禁选问题、补齐 `toggle_watch`、真实按下/松开 PTT、启动同步 `voice/screen/forza status`、补齐 `new_channel`/`display_name` 右键菜单与全部危险操作确认弹窗。
3. **Forza FH6 仪表与控件对齐**：将 `forza_view.rs` 升级对齐 FH6 指标、移除硬编码像素文本偏移，补齐车手/端口/改名/HUD 控件。
4. **验收门禁**：`cargo build -p wireloom-ui-iced`，验证空闲 CPU ~0.0%、Surface 窄屏不溢出。

---

### Phase 4：Qt6 QML 壳子重构（`clients/qt6`）
1. **布局重构与 `SplitView` 可拖拽分栏**：
   - 设置 `ApplicationWindow` `minimumWidth: 980; minimumHeight: 640`；加入左侧常驻 `52px` 导航条；
   - 使用 `StackLayout` 隔离「日常三栏 `SplitView`」与「Forza 双栏 `SplitView`」（规避 Qt6 动态切换 `visible` 导致宽度塌陷），定制 `6px` `handle`，在释放或 `onClosing` 时写入 `ui-state.json`；
   - 为 Settings 与 Media 统一套 `ScrollView` + `ScrollBar.vertical`，将 Forza 控制行改为 `Flow` / 二级 `Menu` 消除横向挤压。
2. **菜单、Bridge 与 Bug 修复**：
   - 按 `menu_schema.json` 实现 6 个 `Menu` 触发器 + 5 类对象右键 `Menu`（补齐 `newChannelField`/`lastInvite`/`displayNameField`、`Reply`、纯图消息右键、Files `FileDialog`、`numpad Enter`）；
   - 暴露 `screenWatching` `Q_PROPERTY` 并改为 `toggle_watch`；修复 `launchForzaHud()` 二进制探测路径与 Windows `.exe` 兼容；启动 `HelloAck` 时同步 `screenShareAction("status")` 与 `forzaAction("get_state")`；停止流时调用 `forzaDash.resetRates()`；用 `WIRELOOM_BUILD_VERSION` 替换硬编码 `"0.1.0"`；消灭 QML/C++ 全部硬编码英文（Forza / 路由诊断 / 网卡类型）。
3. **Forza FH6 仪表对齐**：升级 `forza_item.cpp` 与 `wireloom_bridge.cpp` 补齐 `select_drivers`、`set_car_name`、`set_driver_alias`、`set_udp_ports` 及 FH6 完整遥测视图。
4. **验收门禁**：CMake + Ninja 编译通过、QML 零运行时警告、纯 Wayland 无 X11 链接。

---

### Phase 5：Avalonia 12 壳子重构（`clients/avalonia`）
1. **布局重构与 `GridSplitter` 可拖拽分栏**：
   - 加入左侧常驻 `52px` 导航条 + 统一单行 `44px` 顶栏 + 统一 `42px` 底栏；
   - 日常态改为 5 列 `Grid`（`250 | 6px GridSplitter | * | 6px GridSplitter | 330`），Forza 态改为 3 列 `Grid`（`2.0* (min 560) | 6px GridSplitter | 1.0* (min 320)`），支持 `⇄` 镜像；
   - 升级 `UiStateStore.cs`：新增 `[JsonExtensionData]` 保留 Rust 端未知字段，新增分栏宽度/折叠状态字段，**仅在 `GridSplitter.DragCompleted` 与 `Window.Closing` 落盘**。
2. **Forza 侧边聊天组件复用与 0.1.0-16 遗留 Bug 清零**：
   - 将主聊天视图抽离为可复用 `UserControl`（`ChatWorkspaceView.axaml`），Forza 侧边聊天直接复用，100% 恢复 Markdown、消息右键菜单、图片、时间戳切换、编辑条与独立滚动记忆；
   - 按 `menu_schema.json` 实现 6 个二级 `MenuFlyout` 与 5 类右键 `ContextMenu`，补齐 7 个新增 `TextBox` 的本地化右键菜单、修复 `OnComposerKeyDown` IME 保护、升级 `Watch` 为 `toggle_watch`、修复全部危险操作二次确认与硬编码英文（Route Diagnostics / Forza 标签）。
3. **性能与热路径加固**：
   - 将 `ForzaDrivers` 4 Hz 的 `Clear()`+重加改为按 `DriverId` 原地差量更新（防止胶囊点击丢失与滚动回弹）；
   - 在 `ForzaDashboardView.cs` 中预缓存静态画笔/色带 LUT（消除 240–360 Hz `Render()` 热路径逐帧堆分配）；
   - 将 `WireLoom.Avalonia.csproj` 与 `ConnectAsync` 版本号与构建参数同步。
4. **验收门禁**：`dotnet build -c Release` + 运行 `WireLoom.Avalonia.Tests`（含新增 `UiStateStore` 未知字段保留测试与菜单 schema 校验测试）全绿。

---

### Phase 6：全五端一致性回归与性能/打包门禁
1. **Core & 公共测试**：`cargo test --workspace` 全绿（强制验证 `idle_zero_disk_writes_regression` 通过）。
2. **Schema 一致性审计**：核对 5 个壳子的 `action_id` 注册表与 `ui-spec/menu_schema.json` 100% 一致（无私自增删、无重复、高危项全部置底有确认）。
3. **视觉与交互平衡实机抽检（1360×880、1920×1080 1.5x、980×640 三档视口）**：
   - 5 端顶栏/底栏/52px 导航条高度与位置视觉统一；
   - 5 端左右侧栏、频道/节点纵向分隔条、Forza/Chat 分隔条拖拽丝滑、双击复原、重启记忆；
   - 5 端 `en-US` ↔ `zh-Hans` 一键切换无残留英文；
   - 空闲态 CPU `~0.0%`、磁盘写入 `0 B/10s`；纯 Wayland 零 `libX11`/`libxcb` 链接；`x86-64-v2` 通过 `qemu-x86_64 -cpu Nehalem`。

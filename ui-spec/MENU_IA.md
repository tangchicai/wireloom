# WireLoom 跨五端菜单信息架构（IA）与自适应可调分栏规范（v1.1.0）

> **基线版本**：`HEAD = 9bd3061`（`0.1.0-16`，已合入 `5386443` / `543c00f` / `9bd3061`）  
> **唯一规范文件**：[`ui-spec/menu_schema.json`](./menu_schema.json)  
> **配套实施计划**：[`docs/PLAN_UI_IA_UNIFICATION.md`](../docs/PLAN_UI_IA_UNIFICATION.md) · [`docs/PROMPT_UI_IA_UNIFICATION.md`](../docs/PROMPT_UI_IA_UNIFICATION.md)

---

## 1. `0.1.0-14` ~ `0.1.0-16` 增量现状重审计（5 套 GUI 最新差异）

在 `0.1.0-14`（`5386443`）、`0.1.0-15`（`543c00f`）与 `0.1.0-16`（`9bd3061`）合入后，5 套 GUI 壳子补齐了 **全套语音控制（Deafen / 总音量 / VAD / PTT / 7 档音质 / 成员独立混音）**、**版本卡片（GUI/Core）**、**Forza 游戏档位与 CSV 录制** 以及 `MediaTelemetryEvent` 状态同步，但新的不平衡与结构债随之放大：

### 1.1 五端最新横向对比矩阵（`0.1.0-16`）

| 能力 / 布局维度 | GTK4 (`gtk4-wayland`) | GPUI (`gpui`) | Iced (`iced`) | Qt6 (`qt6`) | Avalonia (`avalonia`) |
| --- | --- | --- | --- | --- | --- |
| **左右分栏可拖拽调整** | **无**（硬编码 `210 / * / 275`） | **无**（硬编码 `275 / * / 355`） | **无**（硬编码 `280 / * / 355`） | **无**（硬编码 `280 / * / 355`） | **无**（硬编码 `280 / * / 355`） |
| **右侧栏溢出/滚动** | Media/Settings 已套 `ScrolledWindow`，但 `275px` 横向过窄 | **Media 与 Settings 均无滚动**，0.1.0-15 语音+混音直接把投屏裁切出屏外 | **Media 与 Settings 均无滚动**，860px 高窗口底部裁切 | Media 有 `Flickable`（缺滚动条），**Settings 无滚动**裁切 | Media/Settings 均有 `ScrollViewer`，Bitrate 行不换行 |
| **Forza 模式与聊天共存** | 分屏但 **退出 Forza 会打乱主三栏顺序**（`reorder_child_after` Bug） | **仍隐藏聊天**，且 Forza 被左右栏挤到仅 `~678px` 裁切底栏 | 分屏（7:3 固定），但 **52px 窄栏 3/4 按钮仍失效/错乱** | 分屏但 `fillWidth` 无权重控制，11 按钮单行溢出 | 分屏（2.2:1），但 **侧边聊天仍为纯文本**（无 Markdown/右键/图片/编辑条） |
| **Homealo 级 FH6 仪表与车手控件** | 旧版 0.1.0-12 画布（缺车手选择/改名/改端口/HUD 设置） | 旧版画布（每帧 clone 4 Vec，硬编码英文） | 旧版画布（硬编码文本偏移） | 旧版 `forza_item.cpp`（缺 `resetRates` 清理） | **已升级 FH6 三栏画布 + 车手胶囊/改名/端口/HUD 参数**（但 4Hz 重建胶囊 & 每帧分配画笔） |
| **停止观看 (`stop_watch`/`toggle_watch`)** | **缺失**（仅发 `"watch"`） | **缺失**（仅发 `"watch"`） | **缺失**（仅发 `"watch"`） | **缺失**（仅发 `"watch"`） | **缺失**（仅发 `"watch"`） |
| **PTT 按住说话交互** | 误做成点击切换 | 误做成点击切换 | 误做成点击切换 | 按下/松开正常 | 隧道指针按下/松开正常 |
| **重复按钮** | 音视频 4 键重复（底栏 vs Media）、Dial 重复、Refresh 重名 | 同左 | 同左 + Forza 顶栏/窄栏重复 | 同左 | 同左 |
| **右键菜单完整度** | **缺自定义消息右键菜单** | 底部内联条（Forza 下不可见、漏 2 输入框、缺 Reply） | 底部内联条（远离点击处、漏 3 输入框、`msg_idx` 易错位） | 漏 3 输入框、缺 Reply、纯图不可右键 | **漏 7 个新 TextBox 右键**、Forza 聊天无右键 |
| **高危操作二次确认** | 仅删频道有；删消息/删文件/移节点/初始化集群/Forza 重置均无 | 同左 | 同左 | 同左 | 同左 |
| **跨端状态文件兼容性** | 共用 `clients/common` `UiState`（但未存分栏宽度） | 同左（忽略 `forza_split_ratio`） | 同左（忽略 `forza_split_ratio`） | 独立 JSON 读写 | **覆盖写会抹掉 Rust 端字段**（缺 `[JsonExtensionData]`） |

---

## 2. 清晰菜单结构与 5-Zone 信息架构（v1.1.0）

所有 5 套 GUI 严格共享同一套 5-Zone 树状结构（**嵌套深度严格 ≤ 2、单分组严格 ≤ 7、全局唯一 `action_id`、全部危险项置底 + 分割线 + 二次确认**）：

```mermaid
flowchart LR
    subgraph RAIL["固定左侧 52px 导航条 (zone: nav)"]
        N1["💬 Chat (Ctrl+1)"]
        N2["🏎 Forza (Ctrl+2)"]
        N3["📁 Files (Ctrl+3)"]
        N4["── ⚙ Settings (Ctrl+,)"]
    end

    subgraph DAILY["日常态（可拖拽双分栏 + 可折叠）"]
        L["左栏 250px (200..380)<br/>──────────<br/>频道列表 (可调高 150px)<br/>═ 纵向拖拽条 ═<br/>在线节点列表 (右键混音/观看/移除)"]
        S1["6px 拖拽条"]
        C["主工作区 (flex_1, ≥380px)<br/>Chat / Files / Settings<br/>顶部精简工具栏 + 频道▾ / 集群▾ / 更多⋯"]
        S2["6px 拖拽条"]
        R["右抽屉 330px (280..480, 可一键 ◧ 折叠)<br/>统一可滚动 Inspector<br/>语音细调 + 成员混音 / 投屏参数"]
        L --- S1 --- C --- S2 --- R
    end

    subgraph FORZA["Forza 协作态（可拖拽左右分栏 + 一键镜像）"]
        F1["Forza 监测大舞台 (默认 66%, ≥560px)<br/>单行 P0 顶栏 + Forza 控制▾ + FH6 仪表"]
        SF["6px 拖拽条<br/>(双击复原 66%)"]
        F2["常驻完整聊天栏 (默认 34%, ≥320px)<br/>直接复用主聊天组件 (Markdown+右键+IME)"]
        F1 --- SF --- F2
    end

    RAIL --> DAILY
    RAIL --> FORZA
```

### 2.1 五区职责与去重逻辑

1. **`nav`（固定 52px 左侧导航条，4 项）**：`Chat`、`Forza`、`Files` + 分割线 + `Settings`。在所有模式（含 Forza）下常驻可见，彻底取代 Iced 坏掉的临时窄栏与其余四端混在顶栏里的 `Forza` 按钮。
2. **`primary_bar`（高频 P0 一键区 + 二级触发器，共 6 组，每组 2–6 项）**：
   - `media_quick`（5 项，位于 42px 底部栏左侧）：`语音进出`、`静音`、`听筒(Deafen)`、`投屏`、`观看/停止观看(toggle_watch)` —— **全应用唯一 P0 音视频开关，彻底删除 Media 标签中的重复按钮**。
   - `chat_quick`（5 项）：`搜索`、`发图`、`发送/保存`、`回底`、`加载更早`。
   - `forza_quick`（5 项，Forza 顶栏）：`监听/停止 UDP`、`单车/双车 PK`、`发送战报`、`打开 HUD`、`镜像聊天`。
   - `files_quick`（2 项，Files 顶栏）：`上传文件(原生选择器)`、`刷新文件列表`。
   - `layout_quick`（2 项，顶栏右侧）：`折叠/展开左侧栏 (Ctrl+B)`、`折叠/展开右侧抽屉 (Ctrl+Shift+B)`。
   - `menu_triggers`（6 项）：`语音选项 ▾`、`投屏选项 ▾`、`频道操作 ▾`、`节点与集群 ▾`、`Forza 控制 ▾`、`更多 ⋯`。
3. **`secondary_menu`（P1 任务归类下拉/折叠菜单，全部深度 = 2）**：
   - **语音选项 (`trigger.voice_menu`)**：`voice_controls`（PTT 模式、按住说话、总音量、VAD 门限）+ `voice_audio`（7 档音质、同步状态）。
   - **投屏选项 (`trigger.screen_menu`)**：`screen_params`（目标节点、码率、帧率）+ `screen_modes`（系统桌面共享、测试画面、请求 PLI、同步状态）。
   - **频道操作 (`trigger.channel_menu`)**：`channel_manage`（新建频道、刷新）+ 分割线 + `danger`（删除当前频道）。
   - **节点与集群 (`trigger.cluster_menu`)**：`peers_ops`（拨号重连、手动添加节点、刷新节点）+ `cluster_invite`（生成邀请码、一键复制邀请码、加入集群）+ 分割线 + `danger`（初始化新集群）。
   - **Forza 控制 (`trigger.forza_menu`)**：`forza_demo`（单车/双车/停止/Hz 切换不打断 PK）+ `forza_drivers`（选车手、自动跟随、互换 A/B、车手别名）+ `forza_telemetry`（游戏档位、公英制、CSV 录制、副面板视图、HUD 参数）+ `forza_setup`（UDP 端口、自定义车型名、同步状态）+ 分割线 + `danger`（重置本场统计）。
4. **`overflow`（P2 次级收纳区「更多 ⋯」，`parent_id: trigger.more_menu`）**：
   - `identity_prefs`（5 项）：修改昵称、界面语言、**重置侧边栏与分栏比例**、打开完整设置面板、**关于与复制版本信息**。
   - `network_diag`（6 项）：刷新网卡、自动绑定、更新本机对外端点、诊断路由健康、复制 `sing-box` 片段、刷新后台状态 (`F5`)。
   - `daemon_recovery`（1 项，分割线下）：重连 `wireloomd` IPC。
5. **`context_menu`（5 类对象右键菜单，全五端对齐）**：
   - `ctx.message`（剪贴板 4 项 + 回复/时间戳/编辑 3 项 + 分割线 + 删除消息）
   - `ctx.text_input`（撤销/重做 + 剪切/复制/粘贴/全选，覆盖全应用每一个可编辑与只读输入框）
   - `ctx.peer`（独立音量混音/静音、观看此节点屏幕、复制指纹与端点 + 分割线 + 移除节点）
   - `ctx.file`（拉取导出、查看分块与副本状态 + 分割线 + 删除文件）
   - `ctx.adapter`（绑定此网卡、手动覆盖网卡分类）

---

## 3. 五端视觉平衡与可拖拽分栏规范（Resizable Layout Contract）

### 3.1 统一空间尺寸与约束（消除 5 端“宽窄不一 / 裁切 / 拥挤”）

| 区域 | 统一默认尺寸 | 允许拖拽范围 | 交互与平衡规则 |
| --- | --- | --- | --- |
| **窗口最小/默认** | `1360 × 880` | `≥ 980 × 640` | 防止 1080p 1.50x 缩放或分屏时布局崩溃 |
| **顶栏 Top Bar** | 高 `44px` | 固定高度 | 统一为 **单行顶栏**（GTK4 合并冗余 `HeaderBar + top_row`）；左侧节点摘要强制省略号截断 |
| **底部媒体栏 Bottom Bar** | 高 `42px` | 固定高度 | 左侧 5 个 P0 音视频开关 + 2 个触发器；右侧遥测与横幅强制单行省略号截断，不挤压按钮 |
| **左侧导航条 (`nav`)** | 宽 `52px` | 固定宽度 | 全模式常驻，图标 + Tooltip，当前项高亮指示条 |
| **日常左栏（频道+节点）** | 宽 `250px` | `200px – 380px` | 可拖拽、可一键折叠 (`Ctrl+B`)、双击分隔条复原 `250px`；内部频道/节点支持纵向拖拽（频道默认 `150px`，`90..360px`）；移除常驻底部 `135px` 集群面板（已收归 `节点与集群 ▾` 与 Settings） |
| **日常主工作区** | 自适应 `flex_1` | `≥ 380px` | 吸收窗口缩放变化，保证聊天/文件/设置主体阅读舒适 |
| **日常右抽屉（Inspector）** | 宽 `330px` | `280px – 480px` | 可拖拽、可一键折叠 (`Ctrl+Shift+B`)、双击分隔条复原 `330px`；**内部强制带垂直滚动条**，所有预设按钮行使用自动换行 (`Wrap`/`Flow`) |
| **Forza 双态分栏** | `66% : 34%` | `0.40 – 0.78`（Forza `≥ 560px`，Chat `≥ 320px`） | 中间 `6px` 可拖拽分隔条，支持 `⇄` 一键镜像，双击分隔条复原 `66%`；**右侧聊天必须复用完整主聊天控件** |

### 3.2 五大框架原生可拖拽控件选型与零写盘持久化

| GUI 壳子 | 原生分栏拖拽实现方案 | 零空闲 CPU / 零空闲写盘合规要点 |
| --- | --- | --- |
| **GTK4 Wayland** | 嵌套 `gtk4::Paned`（`outer_paned` + `inner_paned` + `left_vpaned`，Forza 使用独立 `forza_paned` + `gtk4::Stack` 切换，彻底修复退出 Forza 乱序 Bug） | 拖拽仅更新内存 `Cell`，**禁止**在 `position_notify` 写盘；仅在 `close_request` / 切换折叠 / 镜像时 `ui_state.save()` |
| **GPUI 0.3** | `6px` 分隔条 `div` 绑定 `InteractiveElement::on_drag` + `on_drag_move<SplitterKind>` + `CursorStyle::ResizeLeftRight` | 无后台定时器，拖拽结束 (`on_mouse_up` / `on_mouse_up_out`) 写盘一次 |
| **Iced 0.14** | `6px` `mouse_area`（`Interaction::ResizingHorizontally`）+ **条件订阅**（仅 `dragging_pane.is_some()` 时挂接 `event::listen_with`） | 未拖拽时 0 鼠标事件唤醒（保住 0.0% 空闲 CPU），`ButtonReleased` / 双击复原时写盘一次 |
| **Qt6 QML** | `StackLayout` 内置两套 `QtQuick.Controls.SplitView`（日常三栏 & Forza 双栏，避免动态隐藏子项导致 Qt6 宽度塌陷），定制 `6px` `handle` | `handle` 释放或 `Window.onClosing` 调 `wireloom.saveUiState()` 写盘一次 |
| **Avalonia 12** | 5 列 `Grid` + 2 个原生 `GridSplitter`（日常）与 3 列 `Grid` + 1 个 `GridSplitter`（Forza），去掉 `ColumnSpacing` 由 `6px` 分隔条充当间距 | `GridSplitter.DragCompleted`（位移 ≥1px）或 `Window.Closing` 写盘；`UiStateModel` 必加 `[JsonExtensionData]` 防覆盖 Rust 端字段 |

### 3.3 统一 `ui-state.json` 持久化字段（向下兼容）

在 `clients/common/src/state.rs`、Qt6 `WireLoomBridge`、Avalonia `UiStateStore` 中统一以下字段（均带默认值，不破坏旧配置）：
- `left_pane_width`: `f32`（默认 `250.0`）
- `left_channels_height`: `f32`（默认 `150.0`）
- `right_pane_width`: `f32`（默认 `330.0`）
- `left_pane_collapsed`: `bool`（默认 `false`）
- `right_pane_collapsed`: `bool`（默认 `false`）
- `forza_split_ratio`: `f32`（已有，默认 `0.66`）
- `forza_chat_mirrored`: `bool`（已有，默认 `false`）

---

## 4. Schema v1.1.0 自动化校验红线

- **总条目数**：109 条（1 级 34 条，2 级 75 条），**109/109 `action_id` 全局唯一**。
- **Core RPC 覆盖**：**29 / 29 RPC（100%）**，映射 **60 个 1:1 Core 业务端点**。
- **最大嵌套深度**：**2 级**（严格 ≤ 2）。
- **单分组最大条目数**：**6 项**（严格 ≤ 7）。
- **高危项安全隔离**：**6 / 6 项** `danger: true` 均位于所属菜单最末组，带 `divider_before: true` 与 `confirm_required: true`。

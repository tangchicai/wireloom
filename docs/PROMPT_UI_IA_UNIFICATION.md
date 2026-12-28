# WireLoom 五端 UI 菜单重构与可拖拽平衡布局 — 执行提示词（可直接粘贴至新对话 / `/plan` / `/goal`）

> 将下方代码块完整复制发送给 Agent，即可按 [`docs/PLAN_UI_IA_UNIFICATION.md`](./PLAN_UI_IA_UNIFICATION.md) 与 [`ui-spec/menu_schema.json`](../ui-spec/menu_schema.json) 逐阶段稳妥落地。

```markdown
# Task
请严格按照项目内已保存的规范与实施计划，分阶段执行 WireLoom 5 套 GUI（GTK4 Wayland、GPUI、Iced、Qt6、Avalonia）的**统一菜单 IA 重构、左右可拖拽平衡布局与功能对齐**：
- 唯一菜单与布局规范：`ui-spec/menu_schema.json`（v1.1.0）
- 架构与审计说明：`ui-spec/MENU_IA.md`
- 分阶段实施计划：`docs/PLAN_UI_IA_UNIFICATION.md`
- 工程铁律：`AGENTS.md` 与 `docs/PERFORMANCE.md`

# Non-Negotiable Constraints
1. **严格遵守 `ui-spec/menu_schema.json` v1.1.0**：
   - 5-Zone 结构（`nav` / `primary_bar` / `secondary_menu` / `context_menu` / `overflow`）；
   - 菜单嵌套深度 ≤ 2、单分组条目 ≤ 7、全局 `action_id` 唯一且与 Core 29 个 RPC（60 个端点）1:1 映射；
   - 所有 6 项 `danger: true` 操作必须置于分组末尾、上方加分割线，并强制二次确认；
   - 清理重复按钮（底栏 vs Media、Peers vs Network Dial、重名 Refresh）与无 Core 实现的 Share Center 死占位文本。
2. **统一平衡布局与可拖拽分栏（五端视觉对齐）**：
   - 固定 `52px` 左侧导航条（`Chat / Forza / Files | Settings`）+ `44px` 单行顶栏 + `42px` 底部媒体栏；
   - 日常态可拖拽三栏：`左栏 250px (200..380，可 Ctrl+B 折叠，内含频道/节点纵向拖拽)` | `主区 flex_1 (≥380)` | `右抽屉 330px (280..480，可 Ctrl+Shift+B 折叠，必带滚动条)`；
   - Forza 态可拖拽双栏：`Forza 舞台 (默认 66%, ≥560)` | `6px 拖拽条` | `完整主聊天组件 (默认 34%, ≥320，支持 ⇄ 镜像)`，严禁隐藏或降级为纯文本聊天；
   - 持久化宽度/比例至共享 `ui-state.json`（Avalonia 必加 `[JsonExtensionData]` 防覆盖 Rust 字段），**严禁在拖拽过程中或定时器中写盘**，仅在拖拽结束/双击复原/窗口关闭时写入一次。
3. **绝对性能与平台红线**：
   - 空闲 CPU ~0.0%（禁止任何 GUI 轮询定时器；Iced 拖拽仅在拖拽期间条件订阅鼠标事件）；
   - 空闲写盘 0 B/s（`cargo test --workspace` 含 `idle_zero_disk_writes_regression` 必须全绿）；
   - Forza 仪表盘严格走原生动态 VSync、热路径零逐帧堆分配；
   - Linux 纯 Wayland 零 X11（`ldd` 零 `libX11`/`libxcb`），无 `-march=native`；
   - 完整 `en-US` + `zh-Hans` 双语实时切换，零硬编码英文残留。

# Execution Order
请严格按 `docs/PLAN_UI_IA_UNIFICATION.md` 的 Phase 0 -> Phase 1 (GTK4) -> Phase 2 (GPUI) -> Phase 3 (Iced) -> Phase 4 (Qt6) -> Phase 5 (Avalonia) -> Phase 6 (全量验证) 顺序推进。
每完成一个 Phase：
1. 运行对应目标的编译与自动化测试（`cargo test` / `cmake --build` / `dotnet build` & TUnit）；
2. 汇报该 Phase 已完成项、关键 Diff、验证结果与遗留风险，再进入下一 Phase。
```

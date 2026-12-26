# M3 桌面五端极薄 GUI 同屏赛马验收指南

所有 5 个桌面 GUI 壳均严格遵守 **Single Core + Thin UI Heads** 边界：零网络、零 SQLite、零密码学，全部通过同一本机 `AF_UNIX` 长度前缀 Protobuf IPC 并发接入同一个 `wireloomd` 守护进程。

## 一、五端编译与同屏启动方式

### 0. 先启动唯一本机 Core 守护进程（所有壳共用）
```bash
# Arch Linux / Windows 均可
cargo run --bin wireloomd -- --name desktop-shootout
```

### 1. Avalonia (.NET 11 + Avalonia 12.2.2) — Windows + Linux
```bash
cd clients/avalonia
dotnet run --project src/WireLoom.Avalonia/WireLoom.Avalonia.csproj
# C# <-> Rust AF_UNIX 跨语言自动回归测试：
dotnet run --project tests/WireLoom.Avalonia.Tests/WireLoom.Avalonia.Tests.csproj
```

### 2. Qt 6 (C++20 + QML + 原生 AF_UNIX + Protobuf) — Windows + Linux Wayland
```bash
# Arch Linux 依赖: sudo pacman -S qt6-base qt6-declarative qt6-wayland protobuf cmake ninja
cd clients/qt6
cmake -B build -G Ninja
cmake --build build
./build/wireloom-ui-qt6
```

### 3. GTK 4 + libadwaita (`gtk4-rs`) — 仅限 Linux Wayland
```bash
# Arch Linux 依赖: sudo pacman -S gtk4 libadwaita pkgconf
cd clients/gtk4-wayland
cargo run --release
```

### 4. iced (`iced 0.14.0`, `crisp` + `wayland` + `wgpu`) — Windows + Linux Wayland
```bash
cd clients/iced
cargo run --release
```

### 5. GPUI (`gpui 0.3.0`, 原生 `EntityInputHandler` IME) — Windows + Linux Wayland
```bash
# Windows 构建注意：gpui_renderer_d3d11 需本机已安装 Windows SDK（提供 fxc.exe 编译 HLSL），
# 或通过环境变量 GPUI_FXC_PATH 指定 fxc.exe；Arch Linux Wayland 走 Vulkan/naga 无需 Windows SDK。
cd clients/gpui
cargo run --release
```

---

## 一点五、实测构建基线观察（Windows 无 VS/SDK 环境）

| 端 | 依赖体量 / 外部 SDK 门槛 | 本机实测状态 |
| :--- | :--- | :--- |
| **Avalonia (.NET 11 + Avalonia 12.2.2)** | 仅需 `.NET 11 SDK`（NuGet 内含 `Grpc.Tools` protoc） | `dotnet build -warnaserror` **0 警告 0 错误**；C#↔Rust 跨语言真实 `AF_UNIX` TUnit 测试 **通过（451ms）** |
| **iced 0.14.0 (Rust)** | 520 crates（纯 Rust `wgpu` + `naga` + `tiny-skia`，零 Windows SDK） | `cargo clippy -- -D warnings` **0 警告**；`wireloom-ui-iced.exe` 完整编译链接通过 |
| **GPUI 0.3.0 (Rust)** | 689 crates；Windows 侧 `gpui_renderer_d3d11` 需 **Windows SDK (`fxc.exe`)**；Arch Linux 走 Vulkan | 装好 Windows SDK `10.0.26100.0` 后 `cargo clippy -- -D warnings` **0 警告**，`wireloom-ui-gpui.exe` 完整编译链接并运行通过 |
| **Qt 6 QML (C++20)** | 需系统安装 `Qt6`（`Core/Gui/Quick/QuickControls2`）+ `Protobuf` + `CMake` | 源码、原生 `AF_UNIX` 通道与 QML `zwp-text-input-v3` 压测面已就绪，待 Arch/Qt 环境构建 |
| **GTK 4 + libadwaita (`gtk4-rs`)** | 严格 **Linux Wayland Only**（`GDK_BACKEND=wayland`），需 Arch `gtk4` + `libadwaita` | 源码与 GTK4 原生 `IMContext`/分数缩放诊断已就绪，待 Arch Wayland 构建 |

---

## 二、双 Wayland 桌面基线与实机评分矩阵

请在以下两套 Arch Linux Wayland 基线上同屏打开 5 个壳（全部自动连向同一 `wireloomd`），按权重逐项打 1~5 分：
- **基线 A**：KDE Plasma 6 (Wayland) + **Fcitx5**（分别测 `125%`、`150%`、`175%` 分数缩放与混 DPI 双屏）
- **基线 B**：GNOME (Wayland，启用 `gsettings set org.gnome.mutter experimental-features "['scale-monitor-framebuffer']"` ) + **IBus**

| 评测维度 | 权重 | 关键验收项（必须实机核验） | Avalonia | Qt 6 QML | GTK 4 Wayland | iced 0.14 | GPUI 0.3 |
| :--- | :---: | :--- | :---: | :---: | :---: | :---: | :---: |
| **Wayland 分数缩放锐度** | 25% | 非 XWayland；125%/150%/175% 下 1px 基准线与 12px/14px 中文锐利无发虚；跨屏缩放实时清晰 | /5 | /5 | /5 | /5 | /5 |
| **简中 IME（Fcitx5 + IBus）** | 25% | Preedit 下划线清晰不吞字；150% 缩放下光标及窗口右下角候选框零漂移；拼音未上屏按 `Enter` 不误发消息；退格/粘贴不乱序 | /5 | /5 | /5 | /5 | /5 |
| **跨平台覆盖与维护成本** | 20% | Windows + Linux Wayland 一致性（若 GTK 4 仅 Linux 断层领先，可评估“Linux GTK 4 + Windows Avalonia/Qt6”双薄壳组合） | /5 | /5 | /5 | /5 | /5 |
| **流畅度与资源开销** | 15% | 冷启动耗时、空闲 RAM/CPU、滚动帧率与 GNOME Mutter CSD 拖拽缩放体验 | /5 | /5 | /5 | /5 | /5 |
| **构建与双架构打包友好度** | 15% | Arch `PKGBUILD` 拆包依赖体积、`x86-64-v2` 老 Surface 兼容性、Windows 便携 ZIP 体积 | /5 | /5 | /5 | /5 | /5 |
| **加权总分** | **100%** | | | | | | |

# WireLoom

Private WireGuard-mesh instant messaging, low-latency Opus voice, 50 Mbps / 60–120 fps zero-copy screen sharing, and local-first distributed chunk storage platform built on a **Single Rust Core + Thin UI Heads** architecture.

## Core Invariants

1. **Single Rust Core + Thin UI Heads**: All networking, cryptography, SQLite OpLog, Mini ChunkStore, audio DSP, and 50 Mbps video engine live in `core/crates/*`. Every GUI shell and `wireloom-viewer` stays strictly thin over cross-platform `AF_UNIX` length-prefixed Protobuf IPC (`[u32 LE][IpcEnvelope]`).
2. **Zero-Noise WireGuard Direct Connect**: Zero subnet scanning, port probing, DHT, or central servers. Prefers `WireGuardTun` / `PhysicalLan`, strictly excludes `sing-box`/`Clash` `ProxyTun` and FakeIP (`198.18.0.0/15`), and honors real interface MTU (`1408`, `DF=1`).
3. **Local-First Purity**: Never syncs `.db`/`.db-wal` files; merges deterministically via Vector Clock + signed Append-Only OpLog + HLC + Tombstone-Wins.
4. **Linux Pure Wayland (Zero X11)**: X11 features are strictly disabled across Linux UI heads and `wireloom-viewer`.
5. **Dual-Microarchitecture Hygiene (`x86-64-v3` vs `x86-64-v2`)**: Never uses `-march=native` or `-C target-cpu=native`. Every `x86-64-v2` release (including bundled SQLite C, Opus, WebRTC AEC3/NS/AGC2, and Leopard RS-FEC) passes an automated `qemu-x86_64 -cpu Nehalem` anti-`SIGILL` gate.
6. **Zero-Idle CPU, Zero-Idle Disk Writes & Zero-Allocation Hot Paths**: Strictly event-driven idle blocking (~0.0% idle CPU, 0 B/s idle disk writes to protect SSD endurance) and pre-allocated scratch buffers on all audio/video/IPC hot paths. See [AGENTS.md](AGENTS.md) and [docs/PERFORMANCE.md](docs/PERFORMANCE.md) for mandatory engineering standards and regression gates.
7. **Unified i18n (`en-US` + `zh-Hans`), Native OS Notifications & Rich Chat UX**: `en-US` native strings with full `zh-Hans` localization (OS auto-detect + Settings switcher), strictly native OS notifications (zero custom popups or self-played sounds), selectable chat text & right-click context menus, multiline + Markdown/code blocks, short/full timestamps + sticky top-center date header, and Telegram Desktop-style scroll persistence & unread jump-to-bottom button across all 5 GUI heads.

## Milestone Status

- **M1 (Done)**: `core-proto`, `core-crypto` (Ed25519 + BLAKE3 + `wl1:` single-line invites), `core-net` (adapter classifier + FakeIP-safe DNS + real MTU + QUIC `quinn` + `rustls` default features / `aws-lc-rs` Post-Quantum `X25519MLKEM768` TLS 1.3-only + Presence/PEX/signed `EndpointUpdate`), `wireloomd` (`AF_UNIX` IPC), `wireloom-cli`.
- **M2 (Done)**: `core-store` (SQLite WAL + HLC + OpLog + CJK FTS5) + `core-chunks` (BLAKE3 2–4 MiB chunks, `RF=2`, multi-source parallel pull + resume).
- **M3 (Done)**: Five-head thin GUI shootout (`iced 0.14`, `GTK 4 + libadwaita`, `GPUI 0.3`, `Qt 6 QML`, `Avalonia 12`) verified on Arch Linux pure Wayland 4K 1.50x HiDPI.
- **M4 (Done)**: `core-audio` — native PipeWire (`cpal` `pipewire`) / WASAPI, 48 kHz Opus (DTX + In-Band FEC), WebRTC AEC3/NS/AGC2 (`sonora`), `AdaptiveJitterBuffer` + PLC, encrypted UDP `MediaTransport` (`aws-lc-rs` ChaCha20-Poly1305) + strict OS-thread `MediaPacer` (`P0 Voice DSCP EF` > `P1 Control DSCP CS4` > `P2 Video DSCP AF41`).
- **M5 (Done)**: `core-video` — 50 Mbps / 60–120 fps zero-copy Wayland Portal/PipeWire & Windows DXGI capture, exact 1408 MTU (`DF=1`, 1304 B shard) + Leopard RS-FEC (`0%..25%`) + NACK/PLI + lock-free triple-buffer SHM + standalone pure-Wayland `wgpu` viewer (`wireloom-viewer`).
- **M6 (Done)**: Desktop Wayland `.desktop` entries & systemd user/system units, Arch Linux `x86_64_v3` & `x86_64_v2` Split `PKGBUILD` + GPG-signed private WireGuard Pacman repo (`packaging/arch/`), automated `qemu-x86_64 -cpu Nehalem` anti-`SIGILL` gate (`scripts/verify-x86-64-v2-sigill-gate.sh`), pure static `x86_64-unknown-linux-musl` headless build (`packaging/linux/build-musl-headless.sh`), headless `RF=2` Docker image (`packaging/docker/`), Windows dual-tier bundler (`packaging/windows/`), and GitHub Actions CI/Release workflow (`.github/workflows/ci-release.yml`).
- **M7 (Next)**: Android `UniFFI` + Jetpack Compose light client APK.

# WireLoom Engineering Standards & Non-Negotiable Invariants

Every change, bugfix, and new feature in WireLoom **MUST** comply with all rules below. See also [docs/PERFORMANCE.md](docs/PERFORMANCE.md) for detailed profiling procedures and zero-allocation patterns.

## 1. Core Architecture Invariants

1. **Single Rust Core + Thin UI Heads**: All networking, cryptography, SQLite OpLog, Mini ChunkStore, audio DSP, and 50 Mbps video pipelines live exclusively in `core/crates/*`. Every GUI shell (`clients/iced`, `clients/gtk4-wayland`, `clients/gpui`, `clients/qt6`, `clients/avalonia`) and `clients/viewer` remains thin over cross-platform `AF_UNIX` length-prefixed Protobuf (`[u32 LE][wireloom.ipc.v1.IpcEnvelope]`, max 4 MiB).
2. **Zero-Noise WireGuard Direct Connect**: Zero subnet scanning, port probing, DHT, or central directory servers. Prefer `WireGuardTun` / `PhysicalLan`, strictly exclude `sing-box`/`Clash` `ProxyTun` and FakeIP (`198.18.0.0/15`), and honor real interface MTU (`1408`, `DF=1`).
3. **Local-First Purity**: Never sync `.db`/`.db-wal` files; converge deterministically via Vector Clock + signed Append-Only OpLog + HLC + Tombstone-Wins.
4. **Linux Pure Wayland (Zero X11)**: Disable all X11 features across Linux GUI heads and `wireloom-viewer`. Zero `libX11` / `libxcb` linkage on Linux targets.
5. **Dual-Microarchitecture Hygiene (`x86-64-v3` vs `x86-64-v2`)**: Never set `-march=native` or `-C target-cpu=native` anywhere. All `x86-64-v2` builds must have zero AVX/AVX2/FMA/BMI leakage and pass `qemu-x86_64 -cpu Nehalem`.
6. **Modern Transport & Audio Stack**: Linux `cpal` uses native `pipewire` only (no `pulseaudio`). `rustls` uses default features (`aws-lc-rs` + Post-Quantum `X25519MLKEM768`, TLS 1.3 only — never `ring` or TLS 1.2).

## 2. Extreme Performance & Zero-Idle CPU Standard

- **Zero-Idle CPU Budget**: When no voice room, screen share, file transfer, or user interaction is active, `wireloomd` and every GUI head MUST sit at **~0.0% CPU** with near-zero wakeups/sec.
- **Strictly Event-Driven Blocking — No Idle Polling**:
  - Background worker OS threads (`wl-voice-pump`, `wl-video-tx`, `wl-media-pacer`, etc.) MUST block indefinitely on a `Condvar::wait` (never `sleep(15ms)` or `wait_timeout(50ms)`) when inactive or when queues are empty.
  - Async tasks (`reconnect_loop`, `replication_loop`, `inbound_video_rx_loop`, IPC loops) MUST park on `tokio::sync::Notify` / channel `.recv().await` or sleep strictly until the exact next due deadline — never tick at 10ms / 350ms / 2s intervals when there is no active work.
  - GUI heads MUST consume IPC updates via event-driven async channels / OS fd watchers — **never** poll channels with periodic GUI timers (`glib::timeout_add_local`, `cx.background_executor().timer(25ms)`, `QTimer`, etc.).
  - `wireloomd` MUST NOT broadcast periodic `MediaTelemetryEvent` or unchanged `PeerPresenceChanged` events over IPC while media is idle. Emit a single idle/reset telemetry event on active -> idle transitions only.
- **Zero-Allocation Hot Paths**:
  - **Real-time audio callbacks** (`cpal` input/output closures) MUST perform **zero heap allocations** (no `Vec::new`, `.to_vec()`, `.collect()`, `vec![]`). Pre-allocate scratch buffers in callback state and write via `*_into(&mut buf)`.
  - **Voice pump & video TX/RX loops** (50–120 Hz frames, 10k–20k UDP packets/sec at 50–80 Mbps) MUST reuse scratch buffers across iterations (`encode_slice`, `seal_into`, `encode_video_shard_payload_into`, reusable `starts_scratch` in `AnnexBFrameSplitter`, reusable `targets`/`dest_peers`, single-buffer AEAD seal instead of double-allocating).
  - **IPC & QUIC framing loops** MUST reuse read/write byte buffers across frames (shrinking back to a sensible cap after unusually large messages).
  - **Do not hit SQLite on hot/heartbeat paths**: cache static/semi-static node metadata (`capabilities_bits`, `local_node_id`, `cluster_secret` flag) in memory instead of calling `load_local_state()` on every ping/pong or reconnect check.

## 3. Zero-Idle Disk Write Standard (SSD Endurance Protection)

- **Hard Budget**: **0 bytes written** to disk (`.db`, `.db-wal`, `.db-shm`, `video-frames.shm`, UI state files) while the application is idle.
- **No Volatile Telemetry in SQLite**: Heartbeats (`PresencePing`/`PresencePong`), RTT updates, and `last_seen_ms` MUST stay in memory during an active session. Only persist peer state to SQLite on genuine durable mutations (new/updated signed peer card, OpLog event, explicit settings change, or session disconnect if needed).
- **Lazy / Active-Only SHM Writes**: `video-frames.shm` MUST NOT be written when `!sharing && !watching`.
- **UI State Persistence**: Save UI preferences (language, per-channel scroll position) only when changed (debounced / on channel switch / on clean exit), never on periodic timers.
- **Mandatory Regression Gate**: The automated test `idle_zero_disk_writes_regression` in `core-lib` MUST pass in `cargo test --workspace` to prevent future regressions.

## 4. Localization (`i18n`), Native Notifications & Chat UX Standards

All 5 GUI heads (`iced`, `gtk4-wayland`, `gpui`, `qt6`, `avalonia`) MUST uphold parity on the following UX standards:

1. **Unified Language (`en-US` Native + Full `zh-Hans`)**:
   - All source strings in code MUST be `en-US` (never mix English and Chinese in the same UI view).
   - Provide complete `zh-Hans` localization across every label, placeholder, button, tab, banner, and menu item.
   - Startup default: automatically select `zh-Hans` if the OS locale is Simplified Chinese (`zh-CN`, `zh-Hans`, `zh-SG`); otherwise default to `en-US`.
   - Provide a **Settings** panel/tab allowing manual language switching (`Auto`, `English (en-US)`, `简体中文 (zh-Hans)`), persisted locally.
2. **Native OS Notifications Only**:
   - Incoming remote chat messages trigger notifications strictly through native OS APIs (`org.freedesktop.Notifications` D-Bus / `gio::Notification` on Linux Wayland; native Windows Toast Notifications on Windows).
   - **STRICTLY FORBIDDEN**: custom popup toast windows or manually playing notification sounds outside the OS notification API.
3. **Message Timestamps & Top-Center Sticky Date**:
   - Default message timestamp shows a short time (`HH:mm`). Clicking a message's timestamp toggles displaying the full timestamp (`YYYY-MM-DD HH:mm:ss`).
   - While scrolling upward / viewing history, display a floating date pill centered at the top of the chat viewport showing the date of the topmost visible message.
4. **Selectable Chat Text & Right-Click Context Menus**:
   - Every GUI head MUST allow selecting and copying chat message text.
   - Every GUI head MUST support right-click context menus on text inputs (Cut, Copy, Paste, Select All) and chat messages (Copy, Copy Code Block, Edit/Delete for own messages).
5. **Multiline Messages & Markdown**:
   - Composer supports multiline input (`Enter` sends respecting IME Preedit guard; `Shift+Enter` inserts newline).
   - Chat messages preserve line breaks and render common Markdown: fenced code blocks (` ```lang ... ``` `) with monospace block styling and copy action, inline `` `code` ``, **bold**, *italic*, ~~strikethrough~~, quotes, and lists.
6. **Telegram Desktop-Style Scroll Interaction**:
   - Restore the last scroll position per channel when opening/switching channels; if no saved position exists, scroll to the bottom.
   - When a new message arrives:
     - If currently at the bottom, stay pinned to the bottom so the new message is immediately visible (never obscured below the fold).
     - If scrolled elsewhere, preserve reading position and show a floating bottom-right jump-to-bottom arrow button with an unread message count badge (`↓ N`); clicking jumps to the bottom and resets the counter.

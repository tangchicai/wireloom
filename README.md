# WireLoom

Private WireGuard-mesh instant messaging, voice, 50Mbps zero-copy screen sharing, and local-first distributed chunk storage platform built on a **Single Rust Core + Thin UI Heads** architecture.

## Milestone Status

- **M1 (In Progress)**: Rust Core (`core-proto`, `core-crypto`, `core-store` base, `core-net` WG/ProxyTun classifier + MTU detection + QUIC ClusterAuth + Presence + PEX + signed `EndpointUpdate`, `core-lib`, `wireloomd` cross-platform `AF_UNIX` length-prefixed Protobuf IPC, `wireloom-cli`).
- **M2**: Local-First SQLite OpLog bidirectional sync + Mini ChunkStore (BLAKE3 2–4MiB chunks, RF=2, multi-source pull).
- **M3**: Five-head thin GUI shootout (`Avalonia`, `Qt 6 QML`, `GTK 4 + libadwaita`, `iced`, `GPUI`) on KDE Plasma 6 + Fcitx5 & GNOME + IBus.
- **M4**: Low-latency Opus voice with AEC/NS and strict P0 QoS.
- **M5**: 50Mbps / 60–120fps GPU zero-copy screen sharing (1408 adaptive MTU, DF=1, RS-FEC, NACK, Pacing) + standalone native viewer (`wireloom-viewer`).
- **M6**: Winning desktop head completion + Arch dual microarchitecture (`x86_64_v3` / `x86_64_v2`) WireGuard-private Pacman repo + Windows/musl/Docker pipeline.
- **M7**: Android `UniFFI` + Jetpack Compose light client.

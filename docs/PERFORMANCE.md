# WireLoom Performance & Zero-Idle Engineering Guide

WireLoom targets **~0.0% idle CPU**, **0 B/s idle disk writes**, sub-millisecond `P0` Opus voice scheduling, and sustained **50–80 Mbps / 60–120 fps** screen sharing on modest CPUs (including `x86-64-v2` hardware).

This guide defines the concrete patterns required for all Rust core crates and thin UI heads.

---

## 1. Zero-Idle CPU Checklist

| Subsystem | Forbidden Anti-Pattern | Required Pattern |
|---|---|---|
| OS Worker Threads (`core-audio`, `core-video`, `core-net`) | `thread::sleep(15ms)` or `Condvar::wait_timeout(50ms)` while inactive/empty | `Condvar::wait` indefinitely until state flips to active or `shutdown == true` |
| Tokio Background Tasks (`mesh.rs`, `video/engine.rs`) | Unconditional `interval(10ms)`, `sleep(350ms)`, `sleep(2s)` | Park on `tokio::sync::Notify` / `.recv().await`, or sleep until the exact earliest peer backoff deadline |
| `MediaTelemetryEvent` IPC Bridge (`core-lib`) | Emitting telemetry at 4 Hz while idle | Emit only while voice or video is active, plus a single reset event on active → idle transition |
| Peer Presence (`mesh.rs`) | Emitting `PeerPresenceChanged` on every ping/pong regardless of change | Emit only when connection state, endpoint, MTU, capabilities, or smoothed RTT (≥ 2 ms delta) actually changes |
| GTK 4 / GPUI / Qt 6 / Avalonia / iced Heads | Polling IPC channels with 16–50 ms UI timers | Pure event-driven wakeup (`glib::MainContext::spawn_local` + `async_channel`, GPUI async channel stream, Qt `QSocketNotifier`/signals, .NET async `Task` + `Dispatcher.Post`, iced `Subscription::run_with`) |
| `wireloom-viewer` | Calling `request_redraw()` at 120 Hz when SHM frame sequence hasn't changed | Check atomic SHM `current_seq()` before uploading/rendering; sleep cleanly when idle |

---

## 2. Zero-Idle Disk Write Checklist (SSD Endurance)

1. **SQLite WAL Discipline (`core-store` / `core-net`)**:
   - **Never** write `last_seen_ms` to SQLite on every `PresencePing` / `PresencePong`! (A single `UPDATE peers` every 2.5 seconds flushes 8–16 KiB of WAL pages per heartbeat = ~550 MB/day of unnecessary SSD wear.)
   - Keep `last_seen_ms` in memory inside `ActiveSession.snapshot` (and in-memory cache); only touch SQLite on durable state transitions (new/updated signed peer card, OpLog writes, explicit user settings, or session disconnect).
   - Never call `load_local_state()` inside heartbeat/ping/pong/reconnect loops; cache immutable/rarely-changing local node metadata in memory.
2. **Shared-Memory Ring (`core-video/src/frame_shm.rs`)**:
   - Never call `ring.write_telemetry(...)` while `!sharing && !watching`.
   - Create/map `video-frames.shm` lazily when video share/watch begins (or leave untouched when idle).
3. **Client UI State (`ui-state.json`)**:
   - Persist language preference and per-channel scroll positions only when modified (and debounced / on channel switch / on exit), never on a timer.

---

## 3. Zero-Allocation Hot-Path Patterns

### Audio Callbacks (`core-audio/src/device.rs`)
Real-time PipeWire / WASAPI audio callbacks run on high-priority OS audio threads. Heap allocations inside callbacks cause audio glitches and wasted CPU:
- Pre-allocate `mono_scratch: Vec<f32>` and `resampled_scratch: Vec<f32>` inside the input closure and pass them to `downmix_*_into(..., &mut mono_scratch)` and `resampler.process_into(&mono_scratch, &mut resampled_scratch)`.
- Pre-allocate `out_scratch: Vec<f32>` inside `PlaybackResampler` and expose `pull_frames(&mut self, ring, frames) -> &[f32]`.

### Voice Pump (`core-audio/src/engine.rs` & `codec.rs`)
- Use `OpusVoiceEncoder::encode_slice(&mut self, pcm) -> Result<(&[u8], bool), CodecError>` instead of cloning `self.scratch[..n].to_vec()` every 20 ms.
- Accumulate decoded peer PCM directly into the pre-allocated `mixed_render` buffer instead of cloning every peer's `Vec<f32>` into `Vec<Vec<f32>>` every 20 ms.
- Reuse `dest_peers: Vec<_>` outside the loop with `.clear()`.

### UDP Media & Video Pipeline (`core-net/src/media_transport.rs`, `core-video`)
- **Single-buffer AEAD Seal**: Allocate one `Vec<u8>` sized to `MEDIA_HEADER_LEN + plaintext.len() + MEDIA_AEAD_TAG_LEN`, write header + plaintext, call `seal_in_place_separate_tag`, and append the 16-byte tag — never allocate an intermediate `in_out` `Vec` and copy twice.
- **Video Shard Encoding**: Reuse a single `shard_payload_buf: Vec<u8>` via `encode_video_shard_payload_into(&sh, shard, &mut buf)` across all shards of every frame (avoiding 6,000–18,000 `Vec` allocations/sec at 50–80 Mbps).
- **Annex-B Splitter**: Keep `starts_scratch: Vec<(usize, usize)>` inside `AnnexBFrameSplitter` and invoke a callback per Access Unit instead of allocating two temporary `Vec`s per pipe read.
- **IPC & QUIC Framing (`core-daemon/src/transport.rs`, `core-net/src/framing.rs`)**: Reuse `tx_buf: Vec<u8>` and `rx_buf: Vec<u8>` across frames on each connection; shrink back to 64 KiB if a rare multi-megabyte frame temporarily grew the buffer.

---

## 4. Verification & Regression Gates

### Automated Regression Test
```bash
cargo test -p wireloom-core idle_zero_disk_writes_regression -- --nocapture
```
Asserts that an idle file-backed `WireLoomCore` with connected peers writes **0 bytes** to `wireloom.db`, `wireloom.db-wal`, `wireloom.db-shm`, and `video-frames.shm` over a multi-second idle window.

### Live Linux Profiling Verification
Measure live `wireloomd` idle I/O and per-thread CPU ticks over 10 seconds:
```bash
PID=$(pidof wireloomd | awk '{print $1}')
cat /proc/$PID/io
for t in /proc/$PID/task/*; do echo "$(basename $t) $(cat $t/comm) $(awk '{print $14,$15}' $t/stat)"; done
sleep 10
cat /proc/$PID/io
for t in /proc/$PID/task/*; do echo "$(basename $t) $(cat $t/comm) $(awk '{print $14,$15}' $t/stat)"; done
```
**Pass criteria**:
- `write_bytes` delta over 10 s idle = **0 bytes**.
- Total thread CPU jiffies delta over 10 s idle = **0–1 jiffies (< 0.1% CPU)**.
- Every idle GUI head (`wireloom-ui-*`) = **< 0.1% CPU** in `ps` / `top`.

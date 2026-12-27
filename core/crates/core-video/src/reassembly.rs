use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::fec::FrameFecDecoder;
use crate::packet::{NackPayload, PliPayload, VideoCodec, VideoShardHeader};

/// Sender-side bounded cache of recently transmitted data shards for immediate P1 NACK replay.
pub struct RetransmitCache {
    max_frames: usize,
    max_age: Duration,
    order: VecDeque<(u32, Instant)>,
    frames: HashMap<u32, CachedFrame>,
}

struct CachedFrame {
    header_template: VideoShardHeader,
    data_shards: Vec<Vec<u8>>,
}

impl RetransmitCache {
    pub fn new(max_frames: usize, max_age: Duration) -> Self {
        Self {
            max_frames: max_frames.max(4),
            max_age,
            order: VecDeque::new(),
            frames: HashMap::new(),
        }
    }

    pub fn insert(&mut self, header_template: VideoShardHeader, data_shards: Vec<Vec<u8>>) {
        let now = Instant::now();
        let frame_id = header_template.frame_id;
        self.frames.insert(
            frame_id,
            CachedFrame {
                header_template,
                data_shards,
            },
        );
        self.order.push_back((frame_id, now));
        self.prune(now);
    }

    pub fn fetch_shards(
        &self,
        frame_id: u32,
        indices: &[u16],
    ) -> Vec<(VideoShardHeader, Vec<u8>)> {
        let Some(entry) = self.frames.get(&frame_id) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(indices.len());
        for &idx in indices {
            if let Some(buf) = entry.data_shards.get(idx as usize) {
                let mut hdr = entry.header_template;
                hdr.shard_idx = idx;
                out.push((hdr, buf.clone()));
            }
        }
        out
    }

    fn prune(&mut self, now: Instant) {
        while self.order.len() > self.max_frames
            || self
                .order
                .front()
                .is_some_and(|(_, ts)| now.saturating_duration_since(*ts) > self.max_age)
        {
            if let Some((fid, _)) = self.order.pop_front() {
                self.frames.remove(&fid);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct AssembledVideoFrame {
    pub frame_id: u32,
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub is_keyframe: bool,
    pub zero_copy_src: bool,
    pub fps_x10: u16,
    pub pts_us: u64,
    pub used_fec_recovery: bool,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ReassemblerStats {
    pub frames_completed: u64,
    pub frames_fec_recovered: u64,
    pub frames_dropped: u64,
    pub packets_received: u64,
    pub packets_lost: u64,
    pub nacks_sent: u64,
    pub plis_sent: u64,
    pub observed_loss_percent: f32,
    pub fec_overhead_percent: f32,
    pub rx_bitrate_kbps: u32,
    pub rx_fps: f32,
}

#[derive(Default)]
pub struct ReassemblyEvents {
    pub completed_frames: Vec<AssembledVideoFrame>,
    pub nacks: Vec<NackPayload>,
    pub plis: Vec<PliPayload>,
}

struct InFlightFrame {
    header: VideoShardHeader,
    pts_us: u64,
    decoder: FrameFecDecoder,
    first_seen: Instant,
    last_seen: Instant,
    highest_data_idx: u16,
    nack_attempts: u8,
    last_nack_at: Option<Instant>,
}

/// Receiver-side jitter-tolerant video frame reassembler with RS-FEC recovery,
/// P1 NACK gap detection, and rate-limited P1 PLI keyframe recovery.
pub struct FrameReassembler {
    in_flight: BTreeMap<u32, InFlightFrame>,
    last_completed_frame_id: u32,
    has_completed_any: bool,
    awaiting_keyframe: bool,
    last_pli_at: Option<Instant>,
    frame_timeout: Duration,
    nack_delay: Duration,
    pli_cooldown: Duration,

    // Metrics
    frames_completed: u64,
    frames_fec_recovered: u64,
    frames_dropped: u64,
    packets_received: u64,
    packets_lost: u64,
    nacks_sent: u64,
    plis_sent: u64,
    last_fec_overhead_percent: f32,

    // Rolling 1-second throughput window
    window_start: Instant,
    window_bytes: u64,
    window_frames: u64,
    window_expected_pkts: u64,
    window_lost_pkts: u64,
    rx_bitrate_kbps: u32,
    rx_fps: f32,
    observed_loss_percent: f32,
}

impl Default for FrameReassembler {
    fn default() -> Self {
        Self::new(
            Duration::from_millis(140),
            Duration::from_millis(8),
            Duration::from_millis(180),
        )
    }
}

impl FrameReassembler {
    pub fn new(frame_timeout: Duration, nack_delay: Duration, pli_cooldown: Duration) -> Self {
        Self {
            in_flight: BTreeMap::new(),
            last_completed_frame_id: 0,
            has_completed_any: false,
            awaiting_keyframe: false,
            last_pli_at: None,
            frame_timeout,
            nack_delay,
            pli_cooldown,
            frames_completed: 0,
            frames_fec_recovered: 0,
            frames_dropped: 0,
            packets_received: 0,
            packets_lost: 0,
            nacks_sent: 0,
            plis_sent: 0,
            last_fec_overhead_percent: 0.0,
            window_start: Instant::now(),
            window_bytes: 0,
            window_frames: 0,
            window_expected_pkts: 0,
            window_lost_pkts: 0,
            rx_bitrate_kbps: 0,
            rx_fps: 0.0,
            observed_loss_percent: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.in_flight.clear();
        self.has_completed_any = false;
        self.last_completed_frame_id = 0;
        self.awaiting_keyframe = false;
        self.last_pli_at = None;
    }

    pub fn last_completed_frame_id(&self) -> u32 {
        self.last_completed_frame_id
    }

    pub fn on_shard(
        &mut self,
        header: VideoShardHeader,
        is_parity: bool,
        shard_bytes: &[u8],
        pts_us: u64,
        now: Instant,
    ) -> ReassemblyEvents {
        let mut events = ReassemblyEvents::default();
        self.packets_received += 1;
        self.window_bytes += shard_bytes.len() as u64;
        if header.data_shards > 0 {
            self.last_fec_overhead_percent =
                (header.parity_shards as f32) * 100.0 / (header.data_shards as f32);
        }

        // Ignore packets belonging to already-completed or superseded frames.
        if self.has_completed_any && header.frame_id <= self.last_completed_frame_id {
            return events;
        }

        let entry = self.in_flight.entry(header.frame_id).or_insert_with(|| {
            InFlightFrame {
                header,
                pts_us,
                decoder: FrameFecDecoder::new(
                    header.frame_total_bytes as usize,
                    header.shard_size as usize,
                    header.data_shards as usize,
                    header.parity_shards as usize,
                ),
                first_seen: now,
                last_seen: now,
                highest_data_idx: 0,
                nack_attempts: 0,
                last_nack_at: None,
            }
        });

        entry.last_seen = now;
        if is_parity {
            entry
                .decoder
                .insert_parity_shard(header.shard_idx as usize, shard_bytes);
        } else {
            entry
                .decoder
                .insert_data_shard(header.shard_idx as usize, shard_bytes);
            if header.shard_idx > entry.highest_data_idx {
                entry.highest_data_idx = header.shard_idx;
            }
        }

        if entry.decoder.can_reconstruct()
            && let Some(mut frame_state) = self.in_flight.remove(&header.frame_id)
            && let Ok((bytes, used_fec)) = frame_state.decoder.reconstruct()
        {
            let lost_data = frame_state
                .decoder
                .data_count()
                .saturating_sub(frame_state.decoder.received_data())
                as u64;
            let total_expected =
                (frame_state.decoder.data_count() + frame_state.decoder.parity_count()) as u64;
            self.packets_lost += lost_data;
            self.window_lost_pkts += lost_data;
            self.window_expected_pkts += total_expected;

            self.frames_completed += 1;
            self.window_frames += 1;
            if used_fec {
                self.frames_fec_recovered += 1;
            }
            if frame_state.header.is_keyframe() {
                self.awaiting_keyframe = false;
            }

            // Detect skipped frame IDs before `header.frame_id` as drops.
            if self.has_completed_any && header.frame_id > self.last_completed_frame_id + 1 {
                let stale_ids: Vec<u32> = self
                    .in_flight
                    .range(..header.frame_id)
                    .map(|(&fid, _)| fid)
                    .collect();
                for fid in stale_ids {
                    if let Some(st) = self.in_flight.remove(&fid) {
                        self.record_dropped_frame(&st, &mut events, now);
                    }
                }
            }

            self.has_completed_any = true;
            self.last_completed_frame_id = header.frame_id;

            // For inter-frame codecs (H.264/HEVC/AV1), after a dropped frame do NOT feed broken
            // delta P-frames into the decoder (which smears mosaic across moving areas). Hold the
            // last clean frame briefly until the next real IDR keyframe clears `awaiting_keyframe`.
            let suppress_corrupt_delta = self.awaiting_keyframe
                && frame_state.header.codec != VideoCodec::WireLoomTest
                && !frame_state.header.is_keyframe();

            if !suppress_corrupt_delta {
                events.completed_frames.push(AssembledVideoFrame {
                    frame_id: header.frame_id,
                    codec: frame_state.header.codec,
                    width: frame_state.header.width,
                    height: frame_state.header.height,
                    is_keyframe: frame_state.header.is_keyframe(),
                    zero_copy_src: frame_state.header.is_zero_copy(),
                    fps_x10: frame_state.header.fps_x10,
                    pts_us: frame_state.pts_us,
                    used_fec_recovery: used_fec,
                    bytes,
                });
            } else {
                let pli_ready = self
                    .last_pli_at
                    .is_none_or(|t| now.saturating_duration_since(t) >= self.pli_cooldown);
                if pli_ready {
                    self.last_pli_at = Some(now);
                    self.plis_sent += 1;
                    events.plis.push(PliPayload {
                        last_good_frame_id: self.last_completed_frame_id,
                        reason: 1,
                    });
                }
            }
        }

        // Keep in-flight window bounded (max 8 concurrent frames) so memory stays minimal.
        while self.in_flight.len() > 8 {
            if let Some((&oldest_id, _)) = self.in_flight.iter().next()
                && let Some(st) = self.in_flight.remove(&oldest_id)
            {
                self.record_dropped_frame(&st, &mut events, now);
            }
        }

        self.tick_maintenance(now, &mut events);
        events
    }

    pub fn poll_maintenance(&mut self, now: Instant) -> ReassemblyEvents {
        let mut events = ReassemblyEvents::default();
        self.tick_maintenance(now, &mut events);
        events
    }

    fn tick_maintenance(&mut self, now: Instant, events: &mut ReassemblyEvents) {
        // 1. Expire frames older than `frame_timeout` -> drop & request PLI keyframe.
        let expired: Vec<u32> = self
            .in_flight
            .iter()
            .filter_map(|(&fid, st)| {
                (now.saturating_duration_since(st.first_seen) >= self.frame_timeout).then_some(fid)
            })
            .collect();
        for fid in expired {
            if let Some(st) = self.in_flight.remove(&fid) {
                self.record_dropped_frame(&st, events, now);
            }
        }

        // 2. Emit NACKs for frames that have missing data shards beyond current parity budget
        //    and have waited at least `nack_delay` (or a newer frame has already started arriving).
        let newest_fid = self.in_flight.keys().next_back().copied().unwrap_or(0);
        for (&fid, st) in &mut self.in_flight {
            if st.nack_attempts >= 2 {
                continue;
            }
            let age = now.saturating_duration_since(st.first_seen);
            let newer_arrived = newest_fid > fid;
            let cooldown_ok = st
                .last_nack_at
                .is_none_or(|t| now.saturating_duration_since(t) >= self.nack_delay);

            if !cooldown_ok || (!newer_arrived && age < self.nack_delay) {
                continue;
            }
            let missing = st.decoder.missing_data_indices();
            // Only request NACK if missing data shards exceed the parity shards that could cover them
            // (or if newer frame arrived and we still couldn't complete via parity).
            let parity_slack = st.decoder.parity_count();
            let exceeds_parity = missing.len() > parity_slack
                || (newer_arrived && !st.decoder.can_reconstruct())
                || (age >= self.nack_delay * 2 && !st.decoder.can_reconstruct());

            if !missing.is_empty() && exceeds_parity {
                st.nack_attempts += 1;
                st.last_nack_at = Some(now);
                self.nacks_sent += 1;
                events.nacks.push(NackPayload {
                    frame_id: fid,
                    missing_shards: missing,
                });
            }
        }

        // 3. Refresh rolling throughput & loss metrics every 250ms.
        let win_dt = now.saturating_duration_since(self.window_start);
        if win_dt >= Duration::from_millis(250) {
            let secs = win_dt.as_secs_f64().max(0.001);
            let instant_kbps = ((self.window_bytes as f64 * 8.0) / secs / 1000.0) as u32;
            let instant_fps = (self.window_frames as f64 / secs) as f32;
            self.rx_bitrate_kbps = if self.rx_bitrate_kbps == 0 {
                instant_kbps
            } else {
                ((self.rx_bitrate_kbps as f32) * 0.5 + (instant_kbps as f32) * 0.5) as u32
            };
            self.rx_fps = if self.rx_fps == 0.0 {
                instant_fps
            } else {
                self.rx_fps * 0.5 + instant_fps * 0.5
            };
            if self.window_expected_pkts > 0 {
                let instant_loss = (self.window_lost_pkts as f32 * 100.0)
                    / (self.window_expected_pkts as f32);
                self.observed_loss_percent =
                    self.observed_loss_percent * 0.6 + instant_loss * 0.4;
            }
            self.window_start = now;
            self.window_bytes = 0;
            self.window_frames = 0;
            self.window_expected_pkts = 0;
            self.window_lost_pkts = 0;
        }
    }

    fn record_dropped_frame(
        &mut self,
        st: &InFlightFrame,
        events: &mut ReassemblyEvents,
        now: Instant,
    ) {
        self.frames_dropped += 1;
        let missing = st
            .decoder
            .data_count()
            .saturating_sub(st.decoder.received_data()) as u64;
        self.packets_lost += missing;
        self.window_lost_pkts += missing;
        self.window_expected_pkts +=
            (st.decoder.data_count() + st.decoder.parity_count()) as u64;
        self.awaiting_keyframe = true;

        let pli_ready = self
            .last_pli_at
            .is_none_or(|t| now.saturating_duration_since(t) >= self.pli_cooldown);
        if pli_ready {
            self.last_pli_at = Some(now);
            self.plis_sent += 1;
            events.plis.push(PliPayload {
                last_good_frame_id: self.last_completed_frame_id,
                reason: 1,
            });
        }
    }

    pub fn stats(&self) -> ReassemblerStats {
        ReassemblerStats {
            frames_completed: self.frames_completed,
            frames_fec_recovered: self.frames_fec_recovered,
            frames_dropped: self.frames_dropped,
            packets_received: self.packets_received,
            packets_lost: self.packets_lost,
            nacks_sent: self.nacks_sent,
            plis_sent: self.plis_sent,
            observed_loss_percent: self.observed_loss_percent,
            fec_overhead_percent: self.last_fec_overhead_percent,
            rx_bitrate_kbps: self.rx_bitrate_kbps,
            rx_fps: self.rx_fps,
        }
    }
}

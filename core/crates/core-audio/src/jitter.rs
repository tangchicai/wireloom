use std::collections::BTreeMap;
use std::time::Instant;

use crate::codec::FrameDuration;

#[derive(Clone, Debug)]
pub struct JitterBufferConfig {
    pub frame_duration: FrameDuration,
    /// Minimum playout depth in frames (1 = 20ms at 20ms framing).
    pub min_delay_frames: usize,
    /// Maximum playout depth in frames (10 = 200ms at 20ms framing).
    pub max_delay_frames: usize,
    /// Consecutive PLC frames allowed before transitioning to clean digital silence.
    pub max_consecutive_plc: usize,
}

impl Default for JitterBufferConfig {
    fn default() -> Self {
        Self {
            frame_duration: FrameDuration::Ms20,
            min_delay_frames: 2,
            max_delay_frames: 10,
            max_consecutive_plc: 5,
        }
    }
}

#[derive(Clone, Debug)]
pub struct JitterPacket {
    pub seq: u32,
    pub timestamp: u32,
    pub sent_at_us: u64,
    pub received_at: Instant,
    pub payload: Vec<u8>,
    pub dtx_silence: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayoutAction {
    /// Decode the received Opus packet normally.
    DecodePacket(Vec<u8>),
    /// Packet `expected_seq` is missing, but `expected_seq + 1` is already buffered:
    /// decode `expected_seq` using Opus In-Band FEC embedded in `next_payload`.
    DecodeFec { next_payload: Vec<u8> },
    /// Neither packet nor next-packet FEC is available: synthesize via Opus PLC.
    Plc,
    /// Inactive / DTX silence or exceeded PLC limit: emit digital silence.
    Silence,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct JitterStats {
    pub packets_received: u64,
    pub packets_late: u64,
    pub packets_duplicate: u64,
    pub packets_lost: u64,
    pub fec_recovered: u64,
    pub plc_frames: u64,
    pub jitter_ms: f32,
    pub target_delay_frames: usize,
    pub current_depth_frames: usize,
    pub loss_percent: f32,
}

/// Adaptive jitter buffer with out-of-order reordering, RFC 3550 jitter estimation,
/// Opus In-Band FEC lookahead, and PLC fallback.
pub struct AdaptiveJitterBuffer {
    cfg: JitterBufferConfig,
    /// Buffered packets ordered by unwrapped 64-bit extended sequence number.
    frames: BTreeMap<u64, JitterPacket>,
    next_play_seq: Option<u64>,
    highest_ext_seq: Option<u64>,
    /// True until initial pre-buffering reaches `target_delay_frames`.
    priming: bool,
    target_delay_frames: usize,
    consecutive_plc: usize,
    clean_frames_streak: u32,
    // RFC 3550 inter-arrival jitter estimator (in ms)
    prev_transit_ms: Option<f64>,
    jitter_ms: f64,
    origin_instant: Instant,
    // Counters
    packets_received: u64,
    packets_late: u64,
    packets_duplicate: u64,
    packets_lost: u64,
    fec_recovered: u64,
    plc_frames: u64,
}

impl AdaptiveJitterBuffer {
    pub fn new(cfg: JitterBufferConfig) -> Self {
        let init_delay = cfg.min_delay_frames.max(1);
        Self {
            target_delay_frames: init_delay,
            cfg,
            frames: BTreeMap::new(),
            next_play_seq: None,
            highest_ext_seq: None,
            priming: true,
            consecutive_plc: 0,
            clean_frames_streak: 0,
            prev_transit_ms: None,
            jitter_ms: 0.0,
            origin_instant: Instant::now(),
            packets_received: 0,
            packets_late: 0,
            packets_duplicate: 0,
            packets_lost: 0,
            fec_recovered: 0,
            plc_frames: 0,
        }
    }

    pub fn push(&mut self, pkt: JitterPacket) {
        self.packets_received += 1;
        let ext_seq = self.unwrap_seq(pkt.seq);

        // Update RFC 3550 jitter estimator: J = J + (|D| - J) / 16
        let arrival_ms = pkt.received_at.saturating_duration_since(self.origin_instant).as_secs_f64() * 1000.0;
        let sent_ms = pkt.sent_at_us as f64 / 1000.0;
        let transit_ms = arrival_ms - sent_ms;
        if let Some(prev) = self.prev_transit_ms {
            let d = (transit_ms - prev).abs();
            // Clamp single-sample clock jump outliers (>500ms) while preserving real network spikes
            let clamped_d = d.min(500.0);
            self.jitter_ms += (clamped_d - self.jitter_ms) / 16.0;
        }
        self.prev_transit_ms = Some(transit_ms);

        // Adapt target buffer depth based on measured jitter (2.5x jitter safety margin)
        let frame_ms = self.cfg.frame_duration.as_ms() as f64;
        let desired = ((self.jitter_ms * 2.5) / frame_ms).ceil() as usize;
        let bounded = desired.clamp(self.cfg.min_delay_frames, self.cfg.max_delay_frames);
        if bounded > self.target_delay_frames {
            self.target_delay_frames = bounded;
            self.clean_frames_streak = 0;
        }

        match self.next_play_seq {
            None => {
                self.next_play_seq = Some(ext_seq);
                self.highest_ext_seq = Some(ext_seq);
                self.frames.insert(ext_seq, pkt);
            }
            Some(play_seq) => {
                if ext_seq < play_seq {
                    self.packets_late += 1;
                    return;
                }
                if self.frames.contains_key(&ext_seq) {
                    self.packets_duplicate += 1;
                    return;
                }
                if self.highest_ext_seq.is_none_or(|h| ext_seq > h) {
                    self.highest_ext_seq = Some(ext_seq);
                }
                self.frames.insert(ext_seq, pkt);

                // Bound buffer depth so stale backlog never causes runaway latency
                let hard_cap = self.cfg.max_delay_frames.saturating_add(4);
                while self.frames.len() > hard_cap {
                    if let Some((&oldest_seq, _)) = self.frames.iter().next() {
                        self.frames.remove(&oldest_seq);
                        if self.next_play_seq.is_some_and(|p| p <= oldest_seq) {
                            self.next_play_seq = Some(oldest_seq + 1);
                        }
                    } else {
                        break;
                    }
                }
            }
        }
    }

    /// Pops the next frame action for the current playout tick (every 20ms or 10ms).
    pub fn pop_next(&mut self) -> PlayoutAction {
        let Some(play_seq) = self.next_play_seq else {
            return PlayoutAction::Silence;
        };

        if self.priming {
            if self.frames.len() < self.target_delay_frames {
                return PlayoutAction::Silence;
            }
            self.priming = false;
        }

        // If buffer grew well above target (e.g. after burst arrival), gently catch up by 1 frame
        if self.frames.len() > self.target_delay_frames + 3
            && let Some((&first_seq, _)) = self.frames.iter().next()
            && first_seq == play_seq
        {
            let _ = self.frames.remove(&play_seq);
            self.next_play_seq = Some(play_seq + 1);
        }

        let current_seq = self.next_play_seq.expect("set above");

        if let Some(pkt) = self.frames.remove(&current_seq) {
            self.next_play_seq = Some(current_seq + 1);
            self.consecutive_plc = 0;
            self.clean_frames_streak += 1;
            self.maybe_shrink_target_delay();
            if pkt.dtx_silence || pkt.payload.is_empty() {
                // Explicit talkspurt-end / DTX comfort-noise marker: enter priming cleanly so
                // subsequent silence ticks never count as false packet loss or skip future seqs.
                self.priming = true;
                return PlayoutAction::Silence;
            }
            return PlayoutAction::DecodePacket(pkt.payload);
        }

        // Frame `current_seq` is missing!
        // If there are no future frames at all and we exceeded PLC budget, enter idle/re-prime.
        if self.frames.is_empty() && self.consecutive_plc >= self.cfg.max_consecutive_plc {
            self.priming = true;
            return PlayoutAction::Silence;
        }

        self.packets_lost += 1;
        self.next_play_seq = Some(current_seq + 1);
        self.clean_frames_streak = 0;

        // Check if `current_seq + 1` is already buffered -> recover via Opus In-Band FEC!
        if let Some(next_pkt) = self.frames.get(&(current_seq + 1))
            && !next_pkt.dtx_silence
            && !next_pkt.payload.is_empty()
        {
            self.fec_recovered += 1;
            self.consecutive_plc = 0;
            return PlayoutAction::DecodeFec {
                next_payload: next_pkt.payload.clone(),
            };
        }

        // Otherwise synthesize via PLC (bounded consecutive count)
        self.consecutive_plc += 1;
        if self.consecutive_plc <= self.cfg.max_consecutive_plc {
            self.plc_frames += 1;
            PlayoutAction::Plc
        } else {
            PlayoutAction::Silence
        }
    }

    pub fn stats(&self) -> JitterStats {
        let total = self.packets_received + self.packets_lost;
        let loss_percent = if total > 0 {
            (self.packets_lost as f32 * 100.0) / total as f32
        } else {
            0.0
        };
        JitterStats {
            packets_received: self.packets_received,
            packets_late: self.packets_late,
            packets_duplicate: self.packets_duplicate,
            packets_lost: self.packets_lost,
            fec_recovered: self.fec_recovered,
            plc_frames: self.plc_frames,
            jitter_ms: self.jitter_ms as f32,
            target_delay_frames: self.target_delay_frames,
            current_depth_frames: self.frames.len(),
            loss_percent,
        }
    }

    fn maybe_shrink_target_delay(&mut self) {
        if self.clean_frames_streak >= 100 && self.target_delay_frames > self.cfg.min_delay_frames {
            let frame_ms = self.cfg.frame_duration.as_ms() as f64;
            let needed = ((self.jitter_ms * 2.5) / frame_ms).ceil() as usize;
            if needed < self.target_delay_frames {
                self.target_delay_frames = (self.target_delay_frames - 1).max(self.cfg.min_delay_frames);
            }
            self.clean_frames_streak = 0;
        }
    }

    fn unwrap_seq(&self, seq: u32) -> u64 {
        match self.highest_ext_seq {
            None => seq as u64,
            Some(highest) => {
                let low = highest as u32;
                let diff = seq.wrapping_sub(low) as i32;
                (highest as i64 + diff as i64).max(0) as u64
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn mk_pkt(seq: u32, base: Instant, arrival_offset_ms: u64) -> JitterPacket {
        JitterPacket {
            seq,
            timestamp: seq * 960,
            sent_at_us: seq as u64 * 20_000,
            received_at: base + Duration::from_millis(arrival_offset_ms),
            payload: vec![seq as u8, 0xAA],
            dtx_silence: false,
        }
    }

    #[test]
    fn jitter_buffer_reorders_out_of_order_and_triggers_inband_fec_and_plc() {
        let mut jb = AdaptiveJitterBuffer::new(JitterBufferConfig {
            min_delay_frames: 2,
            ..Default::default()
        });
        let base = Instant::now();

        // Push 0, 2, 1 (out-of-order)
        jb.push(mk_pkt(0, base, 0));
        jb.push(mk_pkt(2, base, 42));
        jb.push(mk_pkt(1, base, 25));

        assert_eq!(jb.pop_next(), PlayoutAction::DecodePacket(vec![0, 0xAA]));
        assert_eq!(jb.pop_next(), PlayoutAction::DecodePacket(vec![1, 0xAA]));
        assert_eq!(jb.pop_next(), PlayoutAction::DecodePacket(vec![2, 0xAA]));

        // Packet 3 is lost, packet 4 arrives -> should trigger DecodeFec using packet 4!
        jb.push(mk_pkt(4, base, 80));
        assert_eq!(
            jb.pop_next(),
            PlayoutAction::DecodeFec {
                next_payload: vec![4, 0xAA]
            }
        );
        // Then packet 4 itself decodes normally
        assert_eq!(jb.pop_next(), PlayoutAction::DecodePacket(vec![4, 0xAA]));

        // Packet 5 is lost and nothing follows -> PLC
        assert_eq!(jb.pop_next(), PlayoutAction::Plc);

        let st = jb.stats();
        assert_eq!(st.fec_recovered, 1);
        assert_eq!(st.plc_frames, 1);
        assert_eq!(st.packets_lost, 2);
    }
}

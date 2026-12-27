use std::num::NonZeroU32;

use opus1::{Application, Bitrate, Channels, InbandFec, OpusDecoder, OpusEncoder, SampleRate};
use thiserror::Error;

/// Internal WireLoom voice sample rate (48 kHz, native Opus & WebRTC APM rate).
pub const VOICE_SAMPLE_RATE: u32 = 48_000;
/// Recommended RFC 6716 / libopus scratch buffer for a single 20ms frame so bitrate governs mode.
pub const MAX_OPUS_PACKET_BYTES: usize = 1276;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("opus error: {0}")]
    Opus(#[from] opus1::Error),
    #[error("invalid pcm frame length: expected {expected}, got {actual}")]
    InvalidFrameLen { expected: usize, actual: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameDuration {
    /// Standard 20 ms frame (960 samples @ 48 kHz) — best bandwidth & FEC efficiency.
    Ms20,
    /// Ultra-low-latency 10 ms frame (480 samples @ 48 kHz).
    Ms10,
}

impl FrameDuration {
    pub const fn as_ms(self) -> u32 {
        match self {
            Self::Ms20 => 20,
            Self::Ms10 => 10,
        }
    }

    pub const fn samples_48k(self) -> usize {
        match self {
            Self::Ms20 => 960,
            Self::Ms10 => 480,
        }
    }

    pub const fn subframes_10ms(self) -> usize {
        match self {
            Self::Ms20 => 2,
            Self::Ms10 => 1,
        }
    }

    pub fn from_ms(ms: u32) -> Self {
        if ms <= 10 { Self::Ms10 } else { Self::Ms20 }
    }
}

#[derive(Clone, Debug)]
pub struct OpusConfig {
    pub frame_duration: FrameDuration,
    pub bitrate_bps: i32,
    pub complexity: i32,
    pub dtx: bool,
    pub inband_fec: bool,
    pub expected_packet_loss_perc: i32,
}

impl Default for OpusConfig {
    fn default() -> Self {
        Self {
            frame_duration: FrameDuration::Ms20,
            bitrate_bps: 32_000,
            complexity: 5,
            dtx: true,
            inband_fec: true,
            expected_packet_loss_perc: 5,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EncodedVoiceFrame {
    pub payload: Vec<u8>,
    /// True when Opus DTX emitted a 1-2 byte comfort-silence/TOC frame (can be suppressed on wire).
    pub is_dtx_silence: bool,
    pub frame_duration: FrameDuration,
}

/// Pure-Rust Opus 48 kHz mono VoIP encoder (libopus 1.6.1 port via `opus1`) with DTX & In-Band FEC.
pub struct OpusVoiceEncoder {
    encoder: OpusEncoder,
    config: OpusConfig,
    scratch: Vec<u8>,
}

impl OpusVoiceEncoder {
    pub fn new(config: OpusConfig) -> Result<Self, CodecError> {
        let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
        let bps = config.bitrate_bps.clamp(12_000, 128_000) as u32;
        encoder.set_bitrate(Bitrate::BitsPerSecond(
            NonZeroU32::new(bps).expect("clamped bitrate > 0"),
        ));
        encoder.set_complexity(config.complexity.clamp(1, 10) as u8)?;
        encoder.set_vbr(true);
        encoder.set_inband_fec(if config.inband_fec {
            InbandFec::On
        } else {
            InbandFec::Off
        });
        encoder.set_dtx(config.dtx);
        encoder.set_packet_loss_perc(config.expected_packet_loss_perc.clamp(0, 100) as u8)?;
        Ok(Self {
            encoder,
            config,
            scratch: vec![0u8; MAX_OPUS_PACKET_BYTES],
        })
    }

    pub fn config(&self) -> &OpusConfig {
        &self.config
    }

    pub fn frame_samples(&self) -> usize {
        self.config.frame_duration.samples_48k()
    }

    pub fn set_packet_loss_perc(&mut self, loss_perc: i32) -> Result<(), CodecError> {
        let clamped = loss_perc.clamp(0, 100);
        self.config.expected_packet_loss_perc = clamped;
        self.encoder.set_packet_loss_perc(clamped as u8)?;
        Ok(())
    }

    pub fn set_bitrate(&mut self, bitrate_bps: i32) -> Result<(), CodecError> {
        let clamped = bitrate_bps.clamp(12_000, 128_000);
        self.config.bitrate_bps = clamped;
        self.encoder.set_bitrate(Bitrate::BitsPerSecond(
            NonZeroU32::new(clamped as u32).expect("clamped bitrate > 0"),
        ));
        Ok(())
    }

    /// Zero-allocation encode returning `(encoded_slice, is_dtx_silence)` backed by internal scratch.
    pub fn encode_slice(&mut self, pcm_f32: &[f32]) -> Result<(&[u8], bool), CodecError> {
        let expected = self.frame_samples();
        if pcm_f32.len() != expected {
            return Err(CodecError::InvalidFrameLen {
                expected,
                actual: pcm_f32.len(),
            });
        }
        let n = self.encoder.encode(pcm_f32, expected, &mut self.scratch)?;
        let in_dtx = self.encoder.in_dtx() || (self.config.dtx && n <= 2);
        Ok((&self.scratch[..n], in_dtx))
    }

    pub fn encode(&mut self, pcm_f32: &[f32]) -> Result<EncodedVoiceFrame, CodecError> {
        let frame_duration = self.config.frame_duration;
        let (slice, is_dtx_silence) = self.encode_slice(pcm_f32)?;
        Ok(EncodedVoiceFrame {
            payload: slice.to_vec(),
            is_dtx_silence,
            frame_duration,
        })
    }
}

/// Pure-Rust Opus 48 kHz mono decoder supporting normal decode, In-Band FEC recovery, and PLC.
pub struct OpusVoiceDecoder {
    decoder: OpusDecoder,
    frame_duration: FrameDuration,
}

impl OpusVoiceDecoder {
    pub fn new(frame_duration: FrameDuration) -> Result<Self, CodecError> {
        let decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono)?;
        Ok(Self {
            decoder,
            frame_duration,
        })
    }

    pub fn frame_samples(&self) -> usize {
        self.frame_duration.samples_48k()
    }

    /// Decodes a normal received Opus packet into 48 kHz mono `f32` PCM.
    pub fn decode(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<usize, CodecError> {
        let expected = self.frame_samples();
        out.resize(expected, 0.0);
        let decoded = self.decoder.decode(payload, expected, out)?;
        out.truncate(decoded);
        Ok(decoded)
    }

    /// Recovers a lost frame using the In-Band FEC payload embedded inside the *next* packet.
    pub fn decode_fec(
        &mut self,
        next_payload: &[u8],
        out: &mut Vec<f32>,
    ) -> Result<usize, CodecError> {
        let expected = self.frame_samples();
        out.resize(expected, 0.0);
        let decoded = self.decoder.decode_fec(next_payload, expected, out)?;
        out.truncate(decoded);
        Ok(decoded)
    }

    /// Synthesizes a smooth Packet Loss Concealment (PLC) frame when no packet or FEC is available.
    pub fn decode_plc(&mut self, out: &mut Vec<f32>) -> Result<usize, CodecError> {
        let expected = self.frame_samples();
        out.resize(expected, 0.0);
        let decoded = self.decoder.decode(&[], expected, out)?;
        out.truncate(decoded);
        Ok(decoded)
    }

    pub fn reset(&mut self) -> Result<(), CodecError> {
        self.decoder.reset_state();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_sine(freq_hz: f32, start_sample: usize, count: usize, amp: f32) -> Vec<f32> {
        (0..count)
            .map(|i| {
                let t = (start_sample + i) as f32 / VOICE_SAMPLE_RATE as f32;
                (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amp
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len() as f32).sqrt()
    }

    #[test]
    fn opus_20ms_and_10ms_roundtrip_fec_and_plc() {
        for dur in [FrameDuration::Ms20, FrameDuration::Ms10] {
            let mut enc = OpusVoiceEncoder::new(OpusConfig {
                frame_duration: dur,
                dtx: false,
                inband_fec: true,
                expected_packet_loss_perc: 15,
                ..Default::default()
            })
            .unwrap();
            let mut dec = OpusVoiceDecoder::new(dur).unwrap();
            let n = dur.samples_48k();

            let mut packets = Vec::new();
            for frame_idx in 0..10 {
                let pcm = synth_sine(440.0, frame_idx * n, n, 0.35);
                let encoded = enc.encode(&pcm).unwrap();
                assert!(!encoded.payload.is_empty());
                assert!(encoded.payload.len() < 256);
                packets.push(encoded.payload);
            }

            let mut out = Vec::new();
            for (i, pkt) in packets.iter().enumerate() {
                if i == 5 {
                    // Simulate lost packet #5 recovered with In-Band FEC from packet #6
                    let got = dec.decode_fec(&packets[6], &mut out).unwrap();
                    assert_eq!(got, n);
                    assert!(out.iter().all(|s| s.is_finite()));
                } else if i == 8 {
                    // Simulate lost packet #8 recovered with PLC
                    let got = dec.decode_plc(&mut out).unwrap();
                    assert_eq!(got, n);
                    assert!(out.iter().all(|s| s.is_finite()));
                    assert!(rms(&out) > 0.01, "PLC should continue decaying audio smoothly");
                } else {
                    let got = dec.decode(pkt, &mut out).unwrap();
                    assert_eq!(got, n);
                    assert!(out.iter().all(|s| s.is_finite()));
                    if matches!(i, 3 | 4 | 7) {
                        assert!(
                            rms(&out) > 0.15,
                            "decoded sine RMS too low at frame {i}: {}",
                            rms(&out)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn opus_dtx_detects_prolonged_silence() {
        let mut enc = OpusVoiceEncoder::new(OpusConfig {
            frame_duration: FrameDuration::Ms20,
            dtx: true,
            ..Default::default()
        })
        .unwrap();
        let silence = vec![0.0f32; 960];
        let mut dtx_frames = 0usize;
        for _ in 0..40 {
            let enc_frame = enc.encode(&silence).unwrap();
            if enc_frame.is_dtx_silence {
                dtx_frames += 1;
            }
        }
        assert!(
            dtx_frames > 0,
            "Opus DTX should enter silence suppression after sustained digital silence"
        );
    }
}

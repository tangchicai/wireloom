use sonora::config::{
    AdaptiveDigital, EchoCanceller, FixedDigital, GainController2, HighPassFilter,
    MaxProcessingRate, NoiseSuppression, NoiseSuppressionLevel, Pipeline,
};
use sonora::{AudioProcessing, Config as SonoraConfig, StreamConfig};
use thiserror::Error;

use crate::codec::VOICE_SAMPLE_RATE;

/// WebRTC APM (sonora) operates on exact 10 ms sub-frames (480 samples @ 48 kHz mono).
pub const APM_SUBFRAME_SAMPLES: usize = 480;

#[derive(Debug, Error)]
pub enum ApmError {
    #[error("sonora apm error: {0}")]
    Sonora(String),
    #[error("frame length {0} must be a non-zero multiple of {APM_SUBFRAME_SAMPLES}")]
    InvalidFrameLen(usize),
}

#[derive(Clone, Debug)]
pub struct ApmConfig {
    pub high_pass_filter: bool,
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
    pub noise_suppression_level: NoiseSuppressionLevel,
    pub automatic_gain_control: bool,
    /// Estimated acoustic render-to-capture delay in milliseconds.
    pub stream_delay_ms: i32,
}

impl Default for ApmConfig {
    fn default() -> Self {
        Self {
            high_pass_filter: true,
            echo_cancellation: true,
            noise_suppression: true,
            noise_suppression_level: NoiseSuppressionLevel::High,
            automatic_gain_control: true,
            stream_delay_ms: 20,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ApmTelemetry {
    pub capture_level_db: f32,
    pub echo_return_loss_db: Option<f32>,
    pub erle_db: Option<f32>,
    pub residual_echo_likelihood: Option<f32>,
}

/// Pure-Rust WebRTC Audio Processing pipeline (HPF + AEC3 + Noise Suppression + AGC2)
/// backed by `sonora` (zero C/C++, strictly respects `x86-64-v2` target flags).
pub struct VoiceApm {
    apm: AudioProcessing,
    stream_delay_ms: i32,
    scratch_out: [f32; APM_SUBFRAME_SAMPLES],
    last_level_db: f32,
}

impl VoiceApm {
    pub fn new(cfg: ApmConfig) -> Self {
        let sonora_cfg = SonoraConfig {
            pipeline: Pipeline {
                maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz,
                multi_channel_render: false,
                multi_channel_capture: false,
                ..Default::default()
            },
            high_pass_filter: cfg.high_pass_filter.then(HighPassFilter::default),
            echo_canceller: cfg.echo_cancellation.then(EchoCanceller::default),
            noise_suppression: cfg.noise_suppression.then_some(NoiseSuppression {
                level: cfg.noise_suppression_level,
                analyze_linear_aec_output_when_available: true,
            }),
            gain_controller2: cfg.automatic_gain_control.then_some(GainController2 {
                input_volume_controller: false,
                adaptive_digital: Some(AdaptiveDigital {
                    headroom_db: 5.0,
                    max_gain_db: 24.0,
                    initial_gain_db: 6.0,
                    max_gain_change_db_per_second: 6.0,
                    max_output_noise_level_dbfs: -50.0,
                }),
                fixed_digital: FixedDigital { gain_db: 0.0 },
            }),
            ..Default::default()
        };

        let sc = StreamConfig::new(VOICE_SAMPLE_RATE, 1);
        let mut apm = AudioProcessing::builder()
            .config(sonora_cfg)
            .capture_config(sc)
            .render_config(sc)
            .echo_detector(cfg.echo_cancellation)
            .build();
        let _ = apm.set_stream_delay_ms(cfg.stream_delay_ms);

        Self {
            apm,
            stream_delay_ms: cfg.stream_delay_ms,
            scratch_out: [0.0; APM_SUBFRAME_SAMPLES],
            last_level_db: -90.0,
        }
    }

    pub fn set_stream_delay_ms(&mut self, delay_ms: i32) {
        self.stream_delay_ms = delay_ms.clamp(0, 500);
        let _ = self.apm.set_stream_delay_ms(self.stream_delay_ms);
    }

    /// Feeds far-end playback audio (10ms or 20ms at 48 kHz mono) into AEC3 as echo reference.
    pub fn process_render(&mut self, far_end: &[f32]) -> Result<(), ApmError> {
        if far_end.is_empty() || !far_end.len().is_multiple_of(APM_SUBFRAME_SAMPLES) {
            return Err(ApmError::InvalidFrameLen(far_end.len()));
        }
        for chunk in far_end.as_chunks::<APM_SUBFRAME_SAMPLES>().0 {
            let src = [chunk.as_slice()];
            let mut dest = [self.scratch_out.as_mut_slice()];
            self.apm
                .process_render_f32(&src, &mut dest)
                .map_err(|e| ApmError::Sonora(format!("{e:?}")))?;
        }
        Ok(())
    }

    /// Processes near-end microphone audio in-place (HPF + AEC3 + NS + AGC2) and updates dBFS meter.
    pub fn process_capture(&mut self, near_end: &mut [f32]) -> Result<f32, ApmError> {
        if near_end.is_empty() || !near_end.len().is_multiple_of(APM_SUBFRAME_SAMPLES) {
            return Err(ApmError::InvalidFrameLen(near_end.len()));
        }
        let _ = self.apm.set_stream_delay_ms(self.stream_delay_ms);
        for chunk in near_end.as_chunks_mut::<APM_SUBFRAME_SAMPLES>().0 {
            let src = [chunk.as_slice()];
            let mut dest = [self.scratch_out.as_mut_slice()];
            self.apm
                .process_capture_f32(&src, &mut dest)
                .map_err(|e| ApmError::Sonora(format!("{e:?}")))?;
            chunk.copy_from_slice(&self.scratch_out);
        }
        let level_db = compute_level_dbfs(near_end);
        self.last_level_db = level_db;
        Ok(level_db)
    }

    pub fn telemetry(&self) -> ApmTelemetry {
        let st = self.apm.statistics();
        ApmTelemetry {
            capture_level_db: self.last_level_db,
            echo_return_loss_db: st.echo_return_loss.map(|v| v as f32),
            erle_db: st.echo_return_loss_enhancement.map(|v| v as f32),
            residual_echo_likelihood: st.residual_echo_likelihood.map(|v| v as f32),
        }
    }
}

/// Computes frame RMS level in dBFS clamped to `[-90.0, 0.0]`.
pub fn compute_level_dbfs(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -90.0;
    }
    let mean_sq = samples.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>()
        / (samples.len() as f64);
    let rms = mean_sq.sqrt();
    if rms <= 1e-5 {
        -90.0
    } else {
        (20.0 * rms.log10() as f32).clamp(-90.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len().max(1) as f32).sqrt()
    }

    #[test]
    fn aec3_cancels_far_end_echo_in_capture_stream() {
        let mut apm = VoiceApm::new(ApmConfig {
            high_pass_filter: true,
            echo_cancellation: true,
            noise_suppression: false,
            automatic_gain_control: false,
            stream_delay_ms: 50,
            ..Default::default()
        });

        let mut rng = StdRng::seed_from_u64(0xE0C0_2026);
        // Simulate 4 seconds of broadband white-noise excitation with realistic 50ms (2400-sample) acoustic echo path
        let total_frames = 200usize;
        let delay_samples = 2400usize;
        let total_samples = total_frames * 960;
        let far_stream: Vec<f32> = (0..total_samples)
            .map(|_| rng.gen_range(-0.45f32..0.45f32))
            .collect();

        let mut echo_input_rms_sum = 0.0f32;
        let mut residual_rms_sum = 0.0f32;
        let eval_start = 140usize; // evaluate final 1.2s after AEC3 delay estimator & linear filter converge

        for frame_idx in 0..total_frames {
            let start = frame_idx * 960;
            let far_end = &far_stream[start..start + 960];

            // Delayed acoustic echo coupling (0.40x attenuation, 50ms physical delay)
            let mut near_end: Vec<f32> = (0..960)
                .map(|i| {
                    let pos = start + i;
                    if pos >= delay_samples {
                        far_stream[pos - delay_samples] * 0.40
                    } else {
                        0.0
                    }
                })
                .collect();
            let in_rms = rms(&near_end);

            apm.process_render(far_end).unwrap();
            let _ = apm.process_capture(&mut near_end).unwrap();
            let out_rms = rms(&near_end);

            if frame_idx >= eval_start {
                echo_input_rms_sum += in_rms;
                residual_rms_sum += out_rms;
            }
        }

        let eval_frames = (total_frames - eval_start) as f32;
        let avg_in = echo_input_rms_sum / eval_frames;
        let avg_out = residual_rms_sum / eval_frames;
        assert!(
            avg_out < avg_in * 0.25,
            "AEC3 should suppress far-end echo strongly (in_rms={avg_in:.4}, out_rms={avg_out:.4})"
        );
    }

    #[test]
    fn noise_suppression_attenuates_stationary_background_noise() {
        let mut apm = VoiceApm::new(ApmConfig {
            high_pass_filter: true,
            echo_cancellation: false,
            noise_suppression: true,
            noise_suppression_level: NoiseSuppressionLevel::High,
            automatic_gain_control: false,
            stream_delay_ms: 0,
        });

        let mut rng = StdRng::seed_from_u64(0x1234_5678);
        let mut last_in_rms = 0.0f32;
        let mut last_out_rms = 0.0f32;

        for _ in 0..80 {
            let mut frame: Vec<f32> = (0..960).map(|_| rng.gen_range(-0.08..0.08)).collect();
            last_in_rms = rms(&frame);
            let _ = apm.process_capture(&mut frame).unwrap();
            last_out_rms = rms(&frame);
        }

        assert!(
            last_out_rms < last_in_rms * 0.65,
            "NS should suppress stationary white noise (in={last_in_rms:.4}, out={last_out_rms:.4})"
        );
    }
}

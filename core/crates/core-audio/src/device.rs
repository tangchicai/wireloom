use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[cfg(feature = "audio-devices")]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(feature = "audio-devices")]
use cpal::{SampleFormat, Stream, StreamConfig};
#[cfg(feature = "audio-devices")]
use tracing::warn;
use tracing::info;

#[cfg(feature = "audio-devices")]
use crate::codec::VOICE_SAMPLE_RATE;

/// Bounded ring-buffer capacity (~160ms @ 48 kHz mono) so audio callbacks never allocate or bloat latency.
const MAX_RING_SAMPLES: usize = 48_000 / 6;

#[derive(Clone, Debug)]
pub struct AudioDeviceInfo {
    pub backend_name: String,
    pub input_device_name: Option<String>,
    pub output_device_name: Option<String>,
    pub hardware_capture_active: bool,
    pub hardware_playback_active: bool,
}

/// Cross-platform audio I/O bridge (`cpal`: PipeWire-Pulse / ALSA on Linux, WASAPI on Windows)
/// with automatic resampling/channel adaptation to 48 kHz mono `f32` and graceful headless fallback.
pub struct AudioIoSession {
    info: AudioDeviceInfo,
    capture_ring: Arc<Mutex<VecDeque<f32>>>,
    playback_ring: Arc<Mutex<VecDeque<f32>>>,
    #[cfg(feature = "audio-devices")]
    _input_stream: Option<Stream>,
    #[cfg(feature = "audio-devices")]
    _output_stream: Option<Stream>,
}

impl AudioIoSession {
    /// Opens default system capture & playback devices via `cpal`.
    /// If no audio hardware is available (or built in headless/static musl mode without
    /// `audio-devices`), falls back cleanly to virtual silence I/O instead of failing voice join.
    #[cfg(feature = "audio-devices")]
    pub fn open_system() -> Self {
        let capture_ring = Arc::new(Mutex::new(VecDeque::with_capacity(4096)));
        let playback_ring = Arc::new(Mutex::new(VecDeque::with_capacity(4096)));

        let host = cpal::default_host();
        let backend_name = format!("{:?}", host.id());

        let (input_device_name, input_stream) =
            open_input_stream(&host, capture_ring.clone());
        let (output_device_name, output_stream) =
            open_output_stream(&host, playback_ring.clone());

        let hardware_capture_active = input_stream.is_some();
        let hardware_playback_active = output_stream.is_some();

        if hardware_capture_active || hardware_playback_active {
            info!(
                "core-audio opened {} (in={:?}, out={:?})",
                backend_name, input_device_name, output_device_name
            );
        } else {
            warn!(
                "core-audio found no active audio hardware on {}; running in virtual headless mode",
                backend_name
            );
        }

        Self {
            info: AudioDeviceInfo {
                backend_name,
                input_device_name,
                output_device_name,
                hardware_capture_active,
                hardware_playback_active,
            },
            capture_ring,
            playback_ring,
            _input_stream: input_stream,
            _output_stream: output_stream,
        }
    }

    /// Headless/static build fallback when `audio-devices` feature is disabled.
    #[cfg(not(feature = "audio-devices"))]
    pub fn open_system() -> Self {
        info!("core-audio built without audio-devices feature; running in pure headless virtual mode");
        Self::open_virtual()
    }

    /// Creates a pure virtual/headless audio I/O session for automated tests or headless nodes.
    pub fn open_virtual() -> Self {
        Self {
            info: AudioDeviceInfo {
                backend_name: "VirtualLoopback".into(),
                input_device_name: None,
                output_device_name: None,
                hardware_capture_active: false,
                hardware_playback_active: false,
            },
            capture_ring: Arc::new(Mutex::new(VecDeque::with_capacity(4096))),
            playback_ring: Arc::new(Mutex::new(VecDeque::with_capacity(4096))),
            #[cfg(feature = "audio-devices")]
            _input_stream: None,
            #[cfg(feature = "audio-devices")]
            _output_stream: None,
        }
    }

    pub fn info(&self) -> &AudioDeviceInfo {
        &self.info
    }

    /// Injects synthetic 48 kHz mono PCM into the capture queue (for virtual/test mode).
    pub fn push_virtual_capture(&self, samples: &[f32]) {
        push_ring(&self.capture_ring, samples);
    }

    /// Reads the next 48 kHz mono capture frame (`frame_len` samples). Pads with zeros if underrun.
    pub fn pop_capture_frame(&self, frame_len: usize, out: &mut Vec<f32>) -> bool {
        out.clear();
        out.resize(frame_len, 0.0);
        let mut ring = self.capture_ring.lock().expect("capture_ring lock");
        if ring.len() < frame_len {
            let avail = ring.len();
            for item in out.iter_mut().take(avail) {
                if let Some(s) = ring.pop_front() {
                    *item = s;
                }
            }
            return avail > 0;
        }
        for item in out.iter_mut().take(frame_len) {
            *item = ring.pop_front().unwrap_or(0.0);
        }
        true
    }

    /// Enqueues a 48 kHz mono playback frame for the speaker stream (or virtual sink).
    pub fn push_playback_frame(&self, samples: &[f32]) {
        push_ring(&self.playback_ring, samples);
    }

    /// Drains rendered playback samples (for virtual/test mode verification).
    pub fn drain_virtual_playback(&self, max_samples: usize) -> Vec<f32> {
        let mut ring = self.playback_ring.lock().expect("playback_ring lock");
        let n = ring.len().min(max_samples);
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            if let Some(s) = ring.pop_front() {
                out.push(s);
            }
        }
        out
    }
}

fn push_ring(ring_arc: &Arc<Mutex<VecDeque<f32>>>, samples: &[f32]) {
    let mut ring = ring_arc.lock().expect("audio ring lock");
    for &s in samples {
        if ring.len() >= MAX_RING_SAMPLES {
            ring.pop_front();
        }
        ring.push_back(s);
    }
}

#[cfg(feature = "audio-devices")]
fn open_input_stream(
    host: &cpal::Host,
    capture_ring: Arc<Mutex<VecDeque<f32>>>,
) -> (Option<String>, Option<Stream>) {
    let Some(device) = host.default_input_device() else {
        return (None, None);
    };
    let dev_name = device
        .description()
        .map(|d| d.name().to_string())
        .ok();
    let Ok(supported) = device.default_input_config() else {
        return (dev_name, None);
    };
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let src_rate = config.sample_rate;

    let err_fn = |err| warn!("cpal input stream error: {err}");
    let stream_res = match sample_format {
        SampleFormat::F32 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            device.build_input_stream(
                config,
                move |data: &[f32], _| {
                    let mono = downmix_f32(data, channels);
                    let resampled = resampler.process(&mono);
                    push_ring(&ring, &resampled);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    let mono = downmix_i16(data, channels);
                    let resampled = resampler.process(&mono);
                    push_ring(&ring, &resampled);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    let mono = downmix_u16(data, channels);
                    let resampled = resampler.process(&mono);
                    push_ring(&ring, &resampled);
                },
                err_fn,
                None,
            )
        }
        other => {
            warn!("unsupported cpal input sample format: {other:?}");
            return (dev_name, None);
        }
    };

    match stream_res {
        Ok(stream) => {
            if let Err(e) = stream.play() {
                warn!("failed to start cpal input stream: {e}");
                return (dev_name, None);
            }
            (dev_name, Some(stream))
        }
        Err(e) => {
            warn!("failed to build cpal input stream: {e}");
            (dev_name, None)
        }
    }
}

#[cfg(feature = "audio-devices")]
fn open_output_stream(
    host: &cpal::Host,
    playback_ring: Arc<Mutex<VecDeque<f32>>>,
) -> (Option<String>, Option<Stream>) {
    let Some(device) = host.default_output_device() else {
        return (None, None);
    };
    let dev_name = device
        .description()
        .map(|d| d.name().to_string())
        .ok();
    let Ok(supported) = device.default_output_config() else {
        return (dev_name, None);
    };
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let dst_rate = config.sample_rate;

    let err_fn = |err| warn!("cpal output stream error: {err}");
    let stream_res = match sample_format {
        SampleFormat::F32 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        for ch in 0..channels {
                            data[i * channels + ch] = s;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                        for ch in 0..channels {
                            data[i * channels + ch] = sample;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16;
                        for ch in 0..channels {
                            data[i * channels + ch] = sample;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        other => {
            warn!("unsupported cpal output sample format: {other:?}");
            return (dev_name, None);
        }
    };

    match stream_res {
        Ok(stream) => {
            if let Err(e) = stream.play() {
                warn!("failed to start cpal output stream: {e}");
                return (dev_name, None);
            }
            (dev_name, Some(stream))
        }
        Err(e) => {
            warn!("failed to build cpal output stream: {e}");
            (dev_name, None)
        }
    }
}

#[cfg(feature = "audio-devices")]
fn downmix_f32(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels == 1 {
        return interleaved.to_vec();
    }
    let scale = 1.0 / channels as f32;
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() * scale)
        .collect()
}

#[cfg(feature = "audio-devices")]
fn downmix_i16(interleaved: &[i16], channels: usize) -> Vec<f32> {
    let scale = 1.0 / (channels as f32 * 32768.0);
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().map(|&s| s as f32).sum::<f32>() * scale)
        .collect()
}

#[cfg(feature = "audio-devices")]
fn downmix_u16(interleaved: &[u16], channels: usize) -> Vec<f32> {
    let scale = 1.0 / (channels as f32 * 32768.0);
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().map(|&s| s as f32 - 32768.0).sum::<f32>() * scale)
        .collect()
}

#[cfg(feature = "audio-devices")]
struct LinearResampler {
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    prev_sample: f32,
}

#[cfg(feature = "audio-devices")]
impl LinearResampler {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(8000),
            dst_rate: dst_rate.max(8000),
            phase: 0.0,
            prev_sample: 0.0,
        }
    }

    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        if self.src_rate == self.dst_rate {
            self.prev_sample = *input.last().unwrap_or(&0.0);
            return input.to_vec();
        }
        let step = self.src_rate as f64 / self.dst_rate as f64;
        let est_out = ((input.len() as f64) / step).ceil() as usize + 2;
        let mut out = Vec::with_capacity(est_out);
        while self.phase < input.len() as f64 {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - idx as f64) as f32;
            let s0 = if idx <= 0 {
                self.prev_sample
            } else {
                input[(idx - 1) as usize]
            };
            let s1 = input[idx.clamp(0, (input.len() - 1) as isize) as usize];
            out.push(s0 + (s1 - s0) * frac);
            self.phase += step;
        }
        self.phase -= input.len() as f64;
        self.prev_sample = *input.last().unwrap_or(&0.0);
        out
    }
}

#[cfg(feature = "audio-devices")]
struct PlaybackResampler {
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    cur: f32,
    next: f32,
}

#[cfg(feature = "audio-devices")]
impl PlaybackResampler {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(8000),
            dst_rate: dst_rate.max(8000),
            phase: 0.0,
            cur: 0.0,
            next: 0.0,
        }
    }

    fn pull_frames(&mut self, ring_arc: &Arc<Mutex<VecDeque<f32>>>, dst_frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; dst_frames];
        let Ok(mut ring) = ring_arc.try_lock() else {
            return out;
        };
        if self.src_rate == self.dst_rate {
            for sample in out.iter_mut() {
                *sample = ring.pop_front().unwrap_or(0.0);
            }
            return out;
        }
        let step = self.src_rate as f64 / self.dst_rate as f64;
        for sample in out.iter_mut() {
            while self.phase >= 1.0 {
                self.cur = self.next;
                self.next = ring.pop_front().unwrap_or(0.0);
                self.phase -= 1.0;
            }
            *sample = self.cur + (self.next - self.cur) * self.phase as f32;
            self.phase += step;
        }
        out
    }
}

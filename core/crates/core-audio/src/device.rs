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

/// Cross-platform audio I/O bridge (`cpal`: native PipeWire on Linux, WASAPI on Windows)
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
fn pick_preferred_input_config(device: &cpal::Device) -> Option<cpal::SupportedStreamConfig> {
    if let Ok(configs) = device.supported_input_configs() {
        let mut best: Option<cpal::SupportedStreamConfig> = None;
        for range in configs {
            if range.sample_format() == SampleFormat::F32
                && range.min_sample_rate() <= VOICE_SAMPLE_RATE
                && range.max_sample_rate() >= VOICE_SAMPLE_RATE
            {
                let cand = range.with_sample_rate(VOICE_SAMPLE_RATE);
                let replace = match &best {
                    None => true,
                    Some(prev) => cand.channels() < prev.channels(),
                };
                if replace {
                    best = Some(cand);
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    device.default_input_config().ok()
}

#[cfg(feature = "audio-devices")]
fn pick_preferred_output_config(device: &cpal::Device) -> Option<cpal::SupportedStreamConfig> {
    if let Ok(configs) = device.supported_output_configs() {
        let mut best: Option<cpal::SupportedStreamConfig> = None;
        for range in configs {
            if range.sample_format() == SampleFormat::F32
                && range.min_sample_rate() <= VOICE_SAMPLE_RATE
                && range.max_sample_rate() >= VOICE_SAMPLE_RATE
            {
                let cand = range.with_sample_rate(VOICE_SAMPLE_RATE);
                let replace = match &best {
                    None => true,
                    Some(prev) => cand.channels() == 2 && prev.channels() != 2,
                };
                if replace {
                    best = Some(cand);
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    device.default_output_config().ok()
}

#[cfg(feature = "audio-devices")]
fn open_input_stream(
    host: &cpal::Host,
    capture_ring: Arc<Mutex<VecDeque<f32>>>,
) -> (Option<String>, Option<Stream>) {
    let Some(device) = host.default_input_device() else {
        warn!("cpal: no default input device found");
        return (None, None);
    };
    let dev_name = device
        .description()
        .map(|d| d.name().to_string())
        .ok();
    let Some(supported) = pick_preferred_input_config(&device) else {
        warn!("cpal: failed to query input config for {dev_name:?}");
        return (dev_name, None);
    };
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let src_rate = config.sample_rate;
    info!(
        "cpal opening input {:?}: fmt={:?}, rate={}Hz, ch={}",
        dev_name, sample_format, src_rate, channels
    );

    let err_fn = |err| warn!("cpal input stream error: {err}");
    let stream_res = match sample_format {
        SampleFormat::F32 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[f32], _| {
                    let mono: &[f32] = if channels == 1 {
                        data
                    } else {
                        downmix_f32_into(data, channels, &mut mono_buf);
                        &mono_buf
                    };
                    let out = resampler.process_into(mono, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::F64 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[f64], _| {
                    downmix_f64_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I32 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[i32], _| {
                    downmix_i32_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U32 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[u32], _| {
                    downmix_u32_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    downmix_i16_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    downmix_u16_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I8 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[i8], _| {
                    downmix_i8_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U8 => {
            let ring = capture_ring.clone();
            let mut resampler = LinearResampler::new(src_rate, VOICE_SAMPLE_RATE);
            let mut mono_buf = Vec::with_capacity(2048);
            let mut resampled_buf = Vec::with_capacity(2048);
            device.build_input_stream(
                config,
                move |data: &[u8], _| {
                    downmix_u8_into(data, channels, &mut mono_buf);
                    let out = resampler.process_into(&mono_buf, &mut resampled_buf);
                    push_ring(&ring, out);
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
        warn!("cpal: no default output device found");
        return (None, None);
    };
    let dev_name = device
        .description()
        .map(|d| d.name().to_string())
        .ok();
    let Some(supported) = pick_preferred_output_config(&device) else {
        warn!("cpal: failed to query output config for {dev_name:?}");
        return (dev_name, None);
    };
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let dst_rate = config.sample_rate;
    info!(
        "cpal opening output {:?}: fmt={:?}, rate={}Hz, ch={}",
        dev_name, sample_format, dst_rate, channels
    );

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
        SampleFormat::F64 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [f64], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = s.clamp(-1.0, 1.0) as f64;
                        for ch in 0..channels {
                            data[i * channels + ch] = sample;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I32 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [i32], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = (s.clamp(-1.0, 1.0) as f64 * 2_147_483_647.0) as i32;
                        for ch in 0..channels {
                            data[i * channels + ch] = sample;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U32 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [u32], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = ((s.clamp(-1.0, 1.0) as f64 * 0.5 + 0.5) * 4_294_967_295.0) as u32;
                        for ch in 0..channels {
                            data[i * channels + ch] = sample;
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
        SampleFormat::I8 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [i8], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = (s.clamp(-1.0, 1.0) * 127.0) as i8;
                        for ch in 0..channels {
                            data[i * channels + ch] = sample;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U8 => {
            let ring = playback_ring.clone();
            let mut puller = PlaybackResampler::new(VOICE_SAMPLE_RATE, dst_rate);
            device.build_output_stream(
                config,
                move |data: &mut [u8], _| {
                    let frames = data.len() / channels;
                    let mono = puller.pull_frames(&ring, frames);
                    for (i, &s) in mono.iter().enumerate() {
                        let sample = ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0) as u8;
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
fn downmix_f32_into(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    if channels == 1 {
        out.extend_from_slice(interleaved);
        return;
    }
    let scale = 1.0 / channels as f32;
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() * scale),
    );
}

#[cfg(feature = "audio-devices")]
fn downmix_f64_into(interleaved: &[f64], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / channels as f64;
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| (frame.iter().sum::<f64>() * scale) as f32),
    );
}

#[cfg(feature = "audio-devices")]
fn downmix_i32_into(interleaved: &[i32], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / (channels as f64 * 2_147_483_648.0);
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| (frame.iter().map(|&s| s as f64).sum::<f64>() * scale) as f32),
    );
}

#[cfg(feature = "audio-devices")]
fn downmix_u32_into(interleaved: &[u32], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / (channels as f64 * 2_147_483_648.0);
    out.extend(interleaved.chunks_exact(channels).map(|frame| {
        (frame.iter().map(|&s| s as f64 - 2_147_483_648.0).sum::<f64>() * scale) as f32
    }));
}

#[cfg(feature = "audio-devices")]
fn downmix_i16_into(interleaved: &[i16], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / (channels as f32 * 32768.0);
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().map(|&s| s as f32).sum::<f32>() * scale),
    );
}

#[cfg(feature = "audio-devices")]
fn downmix_u16_into(interleaved: &[u16], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / (channels as f32 * 32768.0);
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().map(|&s| s as f32 - 32768.0).sum::<f32>() * scale),
    );
}

#[cfg(feature = "audio-devices")]
fn downmix_i8_into(interleaved: &[i8], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / (channels as f32 * 128.0);
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().map(|&s| s as f32).sum::<f32>() * scale),
    );
}

#[cfg(feature = "audio-devices")]
fn downmix_u8_into(interleaved: &[u8], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    let scale = 1.0 / (channels as f32 * 128.0);
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().map(|&s| s as f32 - 128.0).sum::<f32>() * scale),
    );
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

    fn process_into<'a>(&mut self, input: &'a [f32], out: &'a mut Vec<f32>) -> &'a [f32] {
        if input.is_empty() {
            return &[];
        }
        if self.src_rate == self.dst_rate {
            self.prev_sample = *input.last().unwrap_or(&0.0);
            return input;
        }
        out.clear();
        let step = self.src_rate as f64 / self.dst_rate as f64;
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
        out.as_slice()
    }
}

#[cfg(feature = "audio-devices")]
struct PlaybackResampler {
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    cur: f32,
    next: f32,
    scratch: Vec<f32>,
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
            scratch: Vec::with_capacity(2048),
        }
    }

    fn pull_frames(&mut self, ring_arc: &Arc<Mutex<VecDeque<f32>>>, dst_frames: usize) -> &[f32] {
        self.scratch.clear();
        self.scratch.resize(dst_frames, 0.0);
        let Ok(mut ring) = ring_arc.try_lock() else {
            return &self.scratch;
        };
        if self.src_rate == self.dst_rate {
            for sample in self.scratch.iter_mut() {
                *sample = ring.pop_front().unwrap_or(0.0);
            }
            return &self.scratch;
        }
        let step = self.src_rate as f64 / self.dst_rate as f64;
        for sample in self.scratch.iter_mut() {
            while self.phase >= 1.0 {
                self.cur = self.next;
                self.next = ring.pop_front().unwrap_or(0.0);
                self.phase -= 1.0;
            }
            *sample = self.cur + (self.next - self.cur) * self.phase as f32;
            self.phase += step;
        }
        &self.scratch
    }
}

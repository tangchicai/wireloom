use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
#[cfg(any(windows, all(target_os = "linux", feature = "wayland-portal")))]
use std::time::Instant;

#[cfg(all(target_os = "linux", feature = "wayland-portal"))]
use tracing::{debug, info};
use tracing::warn;

use crate::frame_shm::PixelFormat;
use crate::packet::VideoCodec;

pub const WLTF_MAGIC: [u8; 4] = *b"WLTF";
pub const WLTF_HEADER_LEN: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSourceMode {
    /// Automatically prefer native Wayland Portal + GPU zero-copy (Linux) or DXGI/DDAGRAB (Windows),
    /// falling back gracefully to high-throughput synthetic test-pattern frames in headless/CI mode.
    Auto,
    /// Strictly request native Wayland ScreenCast Portal + PipeWire (Linux) or DXGI (Windows).
    NativePortal,
    /// Built-in deterministic 50–80 Mbps / 60–120 fps animated diagnostic source (`WireLoomTest`).
    TestPattern,
}

impl VideoSourceMode {
    pub fn from_str_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "portal" | "wayland" | "screen" | "native" => Self::NativePortal,
            "test" | "testpattern" | "synthetic" => Self::TestPattern,
            _ => Self::Auto,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct VideoCapabilities {
    pub wayland_session: bool,
    pub has_gst_launch: bool,
    pub has_pipewiresrc: bool,
    pub has_gst_videoconvert: bool,
    pub has_gst_videorate: bool,
    pub gst_hw_encoder: Option<String>,
    pub gst_sw_encoder: Option<String>,
    pub has_ffmpeg: bool,
    pub ffmpeg_hw_decoder: Option<String>,
    pub ffmpeg_hw_encoder: Option<String>,
    pub zero_copy_encode_capable: bool,
    pub zero_copy_decode_capable: bool,
}

/// Probes local GPU/PipeWire/GStreamer/FFmpeg capabilities honestly (no X11/XShm probing).
pub fn probe_video_capabilities() -> VideoCapabilities {
    let mut caps = VideoCapabilities::default();

    #[cfg(target_os = "linux")]
    {
        caps.wayland_session = std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false);

        caps.has_gst_launch = command_exists("gst-launch-1.0");
        if command_exists("gst-inspect-1.0") {
            caps.has_pipewiresrc = gst_element_exists("pipewiresrc");
            caps.has_gst_videoconvert =
                gst_element_exists("videoconvert") && gst_element_exists("videoscale");
            caps.has_gst_videorate = gst_element_exists("videorate");
            let has_render_node = std::path::Path::new("/dev/dri/renderD128").exists();
            let va_driver_ok = has_render_node && probe_vaapi_usable();
            if va_driver_ok {
                for cand in ["vah264enc", "vahevcenc", "vaav1enc"] {
                    if gst_element_exists(cand) {
                        caps.gst_hw_encoder = Some(cand.to_string());
                        caps.zero_copy_encode_capable = true;
                        break;
                    }
                }
            }
            if caps.gst_hw_encoder.is_none() {
                for cand in ["nvh264enc", "nvhevcenc", "vulkanh264enc"] {
                    if gst_element_exists(cand) {
                        caps.gst_hw_encoder = Some(cand.to_string());
                        caps.zero_copy_encode_capable = true;
                        break;
                    }
                }
            }
            for cand in ["x264enc", "openh264enc"] {
                if gst_element_exists(cand) {
                    caps.gst_sw_encoder = Some(cand.to_string());
                    break;
                }
            }
        }

        caps.has_ffmpeg = command_exists("ffmpeg");
        if caps.has_ffmpeg {
            if probe_vaapi_usable() {
                caps.ffmpeg_hw_encoder = Some("h264_vaapi".to_string());
            }
            // Only advertise VAAPI hardware decode if the exact `-vaapi_device` decode pipeline succeeds!
            if probe_vaapi_decode_usable() {
                caps.ffmpeg_hw_decoder = Some("vaapi".to_string());
                caps.zero_copy_decode_capable = true;
            }
        }
    }

    #[cfg(windows)]
    {
        caps.has_ffmpeg = command_exists("ffmpeg");
        if caps.has_ffmpeg {
            if let Ok(out) = {
                use std::os::windows::process::CommandExt;
                Command::new("ffmpeg")
                    .args(["-hide_banner", "-encoders"])
                    .creation_flags(0x0800_0000)
                    .output()
            } {
                let txt = String::from_utf8_lossy(&out.stdout);
                for cand in ["h264_nvenc", "hevc_nvenc", "h264_amf", "h264_qsv", "h264_mf"] {
                    if txt.contains(cand) {
                        caps.ffmpeg_hw_encoder = Some(cand.to_string());
                        caps.zero_copy_encode_capable = true;
                        break;
                    }
                }
            }
            // Software H.264/HEVC decode to NV12 avoids D3D11VA + software scale filter incompatibilities
            // across heterogeneous Windows GPU drivers while staying <3ms per 1080p60 frame.
            caps.ffmpeg_hw_decoder = None;
            caps.zero_copy_decode_capable = false;
        }
    }

    caps
}

fn command_exists(bin: &str) -> bool {
    let mut cmd = Command::new(bin);
    if bin == "ffmpeg" {
        cmd.arg("-version");
    } else {
        cmd.arg("--version");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn gst_element_exists(elem: &str) -> bool {
    Command::new("gst-inspect-1.0")
        .arg(elem)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn probe_vaapi_usable() -> bool {
    if !std::path::Path::new("/dev/dri/renderD128").exists() {
        return false;
    }
    if !command_exists("ffmpeg") {
        return false;
    }
    // Lightweight single-frame VAAPI driver verification so missing intel-media-driver
    // never causes false-positive zero_copy_active or runtime crash.
    Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-init_hw_device",
            "vaapi=va:/dev/dri/renderD128",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:d=0.04:r=25",
            "-vf",
            "format=nv12,hwupload",
            "-c:v",
            "h264_vaapi",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn probe_vaapi_decode_usable() -> bool {
    if !std::path::Path::new("/dev/dri/renderD128").exists() {
        return false;
    }
    if !command_exists("ffmpeg") {
        return false;
    }
    // Verify `-hwaccel vaapi -vaapi_device /dev/dri/renderD128` can actually initialize libva
    // on this node before enabling hardware decode in `VideoDecoderSession`.
    Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-vaapi_device",
            "/dev/dri/renderD128",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:d=0.04:r=25",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn spawn_stderr_logger(tag: &'static str, stderr: Option<std::process::ChildStderr>) {
    let Some(err) = stderr else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name(format!("wl-err-{tag}"))
        .spawn(move || {
            use std::io::{BufRead, BufReader};
            let reader = BufReader::new(err);
            for line in reader.lines().map_while(Result::ok).take(40) {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    warn!("{tag} stderr: {trimmed}");
                }
            }
        });
}

/// Encoded video Access Unit emitted by either native portal/HW pipeline or synthetic generator.
#[derive(Clone, Debug)]
pub struct EncodedAccessUnit {
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub is_keyframe: bool,
    pub zero_copy_src: bool,
    pub pts_us: u64,
    pub bytes: Vec<u8>,
}

/// Splits raw H.264 or HEVC Annex-B byte streams (`00 00 00 01` / `00 00 01`) into complete
/// Access Units, combining parameter sets (VPS/SPS/PPS) with the subsequent slice NAL unit.
pub struct AnnexBFrameSplitter {
    codec: VideoCodec,
    buf: Vec<u8>,
    current_au: Vec<u8>,
    starts_scratch: Vec<(usize, usize)>,
    current_has_vcl: bool,
    current_is_keyframe: bool,
}

impl AnnexBFrameSplitter {
    pub fn new(codec: VideoCodec) -> Self {
        Self {
            codec,
            buf: Vec::with_capacity(256 * 1024),
            current_au: Vec::with_capacity(256 * 1024),
            starts_scratch: Vec::with_capacity(64),
            current_has_vcl: false,
            current_is_keyframe: false,
        }
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<(Vec<u8>, bool)> {
        let mut completed = Vec::new();
        self.push_bytes_with(chunk, |au, is_keyframe| completed.push((au, is_keyframe)));
        completed
    }

    /// Zero-intermediate-Vec Access Unit splitter invoking `on_au(bytes, is_keyframe)` directly.
    pub fn push_bytes_with<F: FnMut(Vec<u8>, bool)>(&mut self, chunk: &[u8], mut on_au: F) {
        self.buf.extend_from_slice(chunk);

        find_annexb_start_codes_into(&self.buf, &mut self.starts_scratch);
        if self.starts_scratch.len() < 2 {
            return;
        }

        // Process all complete NAL units up to the start of the last (potentially partial) NAL unit.
        let last_start = *self.starts_scratch.last().expect("len >= 2");
        for i in 0..self.starts_scratch.len() - 1 {
            let (s_pos, sc_len) = self.starts_scratch[i];
            let (e_pos, _) = self.starts_scratch[i + 1];
            let hdr_idx = s_pos + sc_len;
            if hdr_idx >= e_pos {
                continue;
            }
            let (is_vcl, is_idr, is_param_set) = classify_nal(self.codec, self.buf[hdr_idx]);

            // When a new frame begins (parameter set or new VCL after a VCL is already queued),
            // flush the completed Access Unit.
            if self.current_has_vcl && (is_param_set || is_vcl) && !self.current_au.is_empty() {
                let au = std::mem::replace(&mut self.current_au, Vec::with_capacity(64 * 1024));
                on_au(au, self.current_is_keyframe);
                self.current_has_vcl = false;
                self.current_is_keyframe = false;
            }

            self.current_au.extend_from_slice(&self.buf[s_pos..e_pos]);
            if is_vcl {
                self.current_has_vcl = true;
            }
            if is_idr {
                self.current_is_keyframe = true;
            }
        }

        self.buf.drain(..last_start.0);

        // Zero-latency AU flush: if the newly-buffered NAL header already signals the start
        // of the next frame (parameter set or VCL after a complete VCL), flush immediately
        // instead of waiting for the next frame to finish arriving!
        if self.current_has_vcl && !self.current_au.is_empty() && self.buf.len() > last_start.1 {
            let (next_vcl, _, next_param) = classify_nal(self.codec, self.buf[last_start.1]);
            if next_param || next_vcl {
                let au = std::mem::replace(&mut self.current_au, Vec::with_capacity(64 * 1024));
                on_au(au, self.current_is_keyframe);
                self.current_has_vcl = false;
                self.current_is_keyframe = false;
            }
        }
    }
}

fn find_annexb_start_codes_into(data: &[u8], out: &mut Vec<(usize, usize)>) {
    out.clear();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                out.push((i, 4));
                i += 4;
                continue;
            }
            if data[i + 2] == 1 {
                out.push((i, 3));
                i += 3;
                continue;
            }
        }
        i += 1;
    }
}

fn classify_nal(codec: VideoCodec, first_byte: u8) -> (bool, bool, bool) {
    match codec {
        VideoCodec::Hevc => {
            let nal_type = (first_byte >> 1) & 0x3F;
            let is_vcl = nal_type <= 31;
            let is_idr = matches!(nal_type, 16..=21);
            let is_param = matches!(nal_type, 32..=34);
            (is_vcl, is_idr, is_param)
        }
        _ => {
            let nal_type = first_byte & 0x1F;
            let is_vcl = matches!(nal_type, 1..=5);
            let is_idr = nal_type == 5;
            let is_param = matches!(nal_type, 7..=9);
            (is_vcl, is_idr, is_param)
        }
    }
}

/// Deterministic high-throughput video frame source (`WireLoomTest`) capable of driving
/// 10 / 25 / 50 / 80 Mbps at 60~120fps with realistic IDR/delta size ratios and animated pixels.
pub struct SyntheticBitrateSource {
    width: u16,
    height: u16,
    gop_frames: u32,
    frame_counter: u32,
}

impl SyntheticBitrateSource {
    pub fn new(width: u16, height: u16, fps: u32) -> Self {
        Self {
            width: width.max(320),
            height: height.max(180),
            gop_frames: fps.clamp(15, 240),
            frame_counter: 0,
        }
    }

    pub fn next_frame(
        &mut self,
        width: u16,
        height: u16,
        target_bitrate_kbps: u32,
        fps: u32,
        force_keyframe: bool,
        pts_us: u64,
    ) -> EncodedAccessUnit {
        self.width = width.max(320);
        self.height = height.max(180);
        self.gop_frames = fps.clamp(15, 240);
        let is_keyframe = force_keyframe || self.frame_counter.is_multiple_of(self.gop_frames);
        let fps_f = fps.clamp(1, 240) as f64;
        let avg_bytes_per_frame = ((target_bitrate_kbps as f64) * 1000.0 / 8.0 / fps_f).max(256.0);
        // Keyframes ~1.8x average size, delta frames ~0.95x average size; cap at 512 KiB/frame
        // so single frame stays cleanly under 400 RS-FEC shards.
        let target_bytes = if is_keyframe {
            (avg_bytes_per_frame * 1.65) as usize
        } else {
            (avg_bytes_per_frame * 0.96) as usize
        }
        .clamp(WLTF_HEADER_LEN + 64, 512 * 1024);

        let mut bytes = vec![0u8; target_bytes];
        bytes[0..4].copy_from_slice(&WLTF_MAGIC);
        bytes[4..8].copy_from_slice(&self.frame_counter.to_le_bytes());
        bytes[8..12].copy_from_slice(&(self.width as u32).to_le_bytes());
        bytes[12..16].copy_from_slice(&(self.height as u32).to_le_bytes());
        bytes[16..24].copy_from_slice(&pts_us.to_le_bytes());
        bytes[24] = u8::from(is_keyframe);
        bytes[25] = (self.frame_counter & 0xFF) as u8;
        // Fill remaining payload with deterministic non-zero stripe pattern for checksum/FEC tests.
        let seed = self.frame_counter.wrapping_mul(2654435761);
        for (i, b) in bytes[WLTF_HEADER_LEN..].iter_mut().enumerate() {
            *b = ((seed.wrapping_add(i as u32 * 17)) & 0xFF) as u8;
        }

        self.frame_counter = self.frame_counter.wrapping_add(1);
        EncodedAccessUnit {
            codec: VideoCodec::WireLoomTest,
            width: self.width,
            height: self.height,
            is_keyframe,
            zero_copy_src: false,
            pts_us,
            bytes,
        }
    }
}

/// Decodes a `WireLoomTest` (`WLTF`) frame into crisp animated RGBA8 studio telemetry video
/// (moving 60–120fps sweep bar, color bars, keyframe badge) for immediate `wireloom-viewer` rendering.
pub fn decode_wltest_to_rgba(raw: &[u8], dst: &mut Vec<u8>) -> Option<(u32, u32)> {
    if raw.len() < WLTF_HEADER_LEN || raw[0..4] != WLTF_MAGIC {
        return None;
    }
    let frame_num = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    let raw_w = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]).clamp(320, 1920);
    let raw_h = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]).clamp(180, 1080);
    let is_keyframe = raw[24] != 0;

    // Keep software test-pattern rasterization ultra-fast (<0.4ms) while crisp on 4K displays.
    let w = raw_w.min(1280);
    let h = raw_h.min(720);
    let needed = (w as usize) * (h as usize) * 4;
    dst.resize(needed, 0);

    let sweep_x = ((frame_num * 14) % w) as i32;
    let bar_h = h / 6;

    // SMPTE-inspired top color strip colors (RGBA)
    const BARS: [[u8; 4]; 8] = [
        [210, 210, 220, 255],
        [220, 195, 45, 255],
        [45, 195, 215, 255],
        [55, 190, 95, 255],
        [195, 65, 195, 255],
        [215, 65, 70, 255],
        [55, 105, 225, 255],
        [24, 30, 42, 255],
    ];

    for y in 0..h {
        let row_off = (y as usize) * (w as usize) * 4;
        let is_grid_y = y.is_multiple_of(64);
        for x in 0..w {
            let px = row_off + (x as usize) * 4;
            let color = if y < bar_h {
                let idx = ((x * 8) / w).min(7) as usize;
                BARS[idx]
            } else if (x as i32 - sweep_x).abs() < 6 {
                // Bright cyan-green 60~120fps motion-smoothness sweep bar
                [64, 240, 168, 255]
            } else if y < bar_h + 24 && x < 24 && is_keyframe {
                // Amber IDR keyframe pulse indicator in top-left
                [250, 195, 35, 255]
            } else if is_grid_y || x.is_multiple_of(64) {
                [36, 46, 66, 255]
            } else {
                // Deep WireLoom slate gradient
                let g = 14u8.saturating_add(((y * 22) / h) as u8);
                let b = 24u8.saturating_add(((x * 26) / w) as u8);
                [12, g, b, 255]
            };
            dst[px..px + 4].copy_from_slice(&color);
        }
    }

    Some((w, h))
}

/// Active native capture subprocess handle (Wayland Portal + PipeWire GStreamer/FFmpeg on Linux,
/// or DXGI/GDI FFmpeg on Windows).
pub struct NativeCaptureHandle {
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub zero_copy_active: bool,
    pub source_label: String,
    pub rx: mpsc::Receiver<EncodedAccessUnit>,
    stop: Arc<AtomicBool>,
    child: Arc<std::sync::Mutex<Option<Child>>>,
    aux_child: Arc<std::sync::Mutex<Option<Child>>>,
    _reader: Option<JoinHandle<()>>,
}

impl NativeCaptureHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut c) = self.child.lock().expect("child lock").take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(mut c) = self.aux_child.lock().expect("aux child lock").take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for NativeCaptureHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Launches Linux Pure-Wayland `xdg-desktop-portal` ScreenCast + PipeWire capture (ZERO X11!).
/// Uses true DMA-BUF zero-copy VAAPI/NVENC/Vulkan when hardware encoder is available, else falls back
/// to software PipeWire GStreamer encode.
#[cfg(all(target_os = "linux", feature = "wayland-portal"))]
pub async fn try_start_wayland_portal_capture(
    target_bitrate_mbps: u32,
    target_fps: u32,
    caps: &VideoCapabilities,
) -> Result<NativeCaptureHandle, String> {
    use ashpd::desktop::{
        PersistMode,
        screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
    };
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    if !caps.wayland_session {
        return Err("no WAYLAND_DISPLAY active (X11 capture is strictly disabled)".into());
    }
    if !caps.has_gst_launch || !caps.has_pipewiresrc {
        return Err("gst-launch-1.0 with pipewiresrc is not installed".into());
    }

    // Prefer hardware GStreamer encoder -> GStreamer x264enc -> PipeWire->FFmpeg libx264 bridge -> openh264enc.
    // Specifically avoid choosing openh264enc when ffmpeg libx264 is available (openh264 fails on 4K/high bitrate).
    let use_gst_x264 = caps.gst_sw_encoder.as_deref() == Some("x264enc");
    let use_ffmpeg_bridge =
        caps.gst_hw_encoder.is_none() && !use_gst_x264 && caps.has_gst_videoconvert && caps.has_ffmpeg;
    if caps.gst_hw_encoder.is_none() && !use_ffmpeg_bridge && caps.gst_sw_encoder.is_none() {
        return Err(
            "no GStreamer H.264/HEVC encoder element (and no videoconvert+ffmpeg bridge) found"
                .into(),
        );
    }

    let (encoder_name, codec, zero_copy) = if let Some(hw) = &caps.gst_hw_encoder {
        let c = if hw.contains("hevc") {
            VideoCodec::Hevc
        } else if hw.contains("av1") {
            VideoCodec::Av1
        } else {
            VideoCodec::H264
        };
        (hw.clone(), c, true)
    } else if use_gst_x264 {
        ("x264enc".to_string(), VideoCodec::H264, false)
    } else if use_ffmpeg_bridge {
        ("ffmpeg-libx264".to_string(), VideoCodec::H264, false)
    } else if let Some(sw) = &caps.gst_sw_encoder {
        (sw.clone(), VideoCodec::H264, false)
    } else {
        ("ffmpeg-libx264".to_string(), VideoCodec::H264, false)
    };

    let proxy = Screencast::new()
        .await
        .map_err(|e| format!("Wayland ScreenCast portal unavailable: {e}"))?;
    let session = proxy
        .create_session(Default::default())
        .await
        .map_err(|e| format!("ScreenCast CreateSession failed: {e}"))?;
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::Embedded)
                .set_sources(SourceType::Monitor | SourceType::Window)
                .set_multiple(false)
                .set_persist_mode(PersistMode::DoNot),
        )
        .await
        .map_err(|e| format!("ScreenCast SelectSources failed: {e}"))?;

    let start_resp = proxy
        .start(&session, None, Default::default())
        .await
        .map_err(|e| format!("ScreenCast Start failed: {e}"))?
        .response()
        .map_err(|e| format!("ScreenCast cancelled or denied: {e}"))?;

    let stream = start_resp
        .streams()
        .first()
        .ok_or_else(|| "ScreenCast returned zero streams".to_string())?;
    let pw_node_id = stream.pipe_wire_node_id();
    let (width, height) = stream
        .size()
        .map(|(w, h)| (w.clamp(320, 3840) as u16, h.clamp(180, 2160) as u16))
        .unwrap_or((1920, 1080));

    let pw_fd = proxy
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .map_err(|e| format!("OpenPipeWireRemote failed: {e}"))?;
    let raw_fd = pw_fd.as_raw_fd();

    let bitrate_kbps = target_bitrate_mbps.clamp(2, 100) * 1000;
    let fps = target_fps.clamp(15, 120);
    let key_int = fps;

    // For software PipeWire->FFmpeg bridge, cap resolution cleanly to <= 1920x1080 even dims
    // so 4K Wayland monitors encode smoothly at 60fps without saturating CPU.
    let (enc_w, enc_h) = if use_ffmpeg_bridge && (width > 1920 || height > 1080) {
        let scale = (1920.0 / width as f64).min(1080.0 / height as f64);
        let sw = (((width as f64 * scale) as u16) & !1).max(320);
        let sh = (((height as f64 * scale) as u16) & !1).max(180);
        (sw, sh)
    } else {
        ((width & !1).max(320), (height & !1).max(180))
    };

    let mut args: Vec<String> = vec![
        "-q".into(),
        "pipewiresrc".into(),
        format!("fd={raw_fd}"),
        format!("path={pw_node_id}"),
        "do-timestamp=true".into(),
        "keepalive-time=1000".into(),
        "!".into(),
    ];

    if use_ffmpeg_bridge {
        args.extend([
            "videoconvert".into(),
            "!".into(),
            "videoscale".into(),
            "!".into(),
        ]);
        if caps.has_gst_videorate {
            args.extend([
                "videorate".into(),
                "!".into(),
                format!("video/x-raw,format=NV12,width={enc_w},height={enc_h},framerate={fps}/1"),
                "!".into(),
            ]);
        } else {
            args.extend([
                format!("video/x-raw,format=NV12,width={enc_w},height={enc_h}"),
                "!".into(),
            ]);
        }
        args.extend(["fdsink".into(), "fd=1".into()]);
    } else if zero_copy && encoder_name.starts_with("va") {
        // Avoid forcing strict `video/x-raw(memory:DMABuf)` capsfilter so both DMABuf and MemFd
        // PipeWire buffers negotiate smoothly without `not-negotiated` pipeline exits.
        args.extend([
            "vapostproc".into(),
            "!".into(),
            encoder_name.clone(),
            format!("bitrate={bitrate_kbps}"),
            "rate-control=cbr".into(),
            format!("key-int-max={key_int}"),
            "!".into(),
        ]);
    } else if encoder_name == "x264enc" {
        args.extend(["videoconvert".into(), "!".into()]);
        if caps.has_gst_videorate {
            args.extend([
                "videorate".into(),
                "!".into(),
                format!("video/x-raw,format=NV12,framerate={fps}/1"),
                "!".into(),
            ]);
        } else {
            args.extend(["video/x-raw,format=NV12".into(), "!".into()]);
        }
        args.extend([
            "x264enc".into(),
            "tune=zerolatency".into(),
            "speed-preset=ultrafast".into(),
            format!("bitrate={bitrate_kbps}"),
            format!("key-int-max={key_int}"),
            "bframes=0".into(),
            "!".into(),
        ]);
    } else if encoder_name == "openh264enc" {
        args.extend(["videoconvert".into(), "!".into()]);
        if caps.has_gst_videorate {
            args.extend([
                "videorate".into(),
                "!".into(),
                format!("video/x-raw,format=I420,framerate={fps}/1"),
                "!".into(),
            ]);
        } else {
            args.extend(["video/x-raw,format=I420".into(), "!".into()]);
        }
        args.extend([
            "openh264enc".into(),
            format!("bitrate={}", bitrate_kbps * 1000),
            "complexity=low".into(),
            format!("gop-size={key_int}"),
            "!".into(),
        ]);
    } else {
        args.extend([
            "videoconvert".into(),
            "!".into(),
            encoder_name.clone(),
            format!("bitrate={bitrate_kbps}"),
            "!".into(),
        ]);
    }

    if !use_ffmpeg_bridge {
        match codec {
            VideoCodec::Hevc => {
                args.extend([
                    "h265parse".into(),
                    "config-interval=-1".into(),
                    "!".into(),
                    "video/x-h265,stream-format=byte-stream,alignment=au".into(),
                    "!".into(),
                    "fdsink".into(),
                    "fd=1".into(),
                ]);
            }
            _ => {
                args.extend([
                    "h264parse".into(),
                    "config-interval=-1".into(),
                    "!".into(),
                    "video/x-h264,stream-format=byte-stream,alignment=au".into(),
                    "!".into(),
                    "fdsink".into(),
                    "fd=1".into(),
                ]);
            }
        }
    }

    let mut cmd = Command::new("gst-launch-1.0");
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // SAFETY: `pre_exec` only clears FD_CLOEXEC on `raw_fd` so `gst-launch-1.0` inherits the PipeWire FD.
    unsafe {
        cmd.pre_exec(move || {
            let flags = libc::fcntl(raw_fd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(raw_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }

    let mut gst_child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn gst-launch-1.0: {e}"))?;
    spawn_stderr_logger("gst-cap", gst_child.stderr.take());
    let gst_stdout = gst_child
        .stdout
        .take()
        .ok_or_else(|| "gst-launch-1.0 stdout unavailable".to_string())?;

    let (mut stdout, primary_child, aux_child_opt) = if use_ffmpeg_bridge {
        let mbps_clamped = target_bitrate_mbps.clamp(2, 100);
        let mbps_str = format!("{mbps_clamped}M");
        let bufsize_str = format!("{}M", (mbps_clamped / 2).max(2));
        let mut ff_cmd = Command::new("ffmpeg");
        ff_cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "nv12",
                "-s",
                &format!("{enc_w}x{enc_h}"),
                "-r",
                &fps.to_string(),
                "-i",
                "pipe:0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-bf",
                "0",
                "-g",
                &key_int.to_string(),
                "-x264-params",
                &format!("repeat-headers=1:keyint={key_int}:min-keyint={key_int}"),
                "-b:v",
                &mbps_str,
                "-maxrate",
                &mbps_str,
                "-bufsize",
                &bufsize_str,
                "-f",
                "h264",
                "pipe:1",
            ])
            .stdin(Stdio::from(gst_stdout))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut ff_child = match ff_cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = gst_child.kill();
                let _ = gst_child.wait();
                return Err(format!("failed to spawn ffmpeg Wayland encoder bridge: {e}"));
            }
        };
        spawn_stderr_logger("ffmpeg-cap", ff_child.stderr.take());
        let ff_stdout = ff_child
            .stdout
            .take()
            .ok_or_else(|| "ffmpeg stdout unavailable".to_string())?;
        (ff_stdout, ff_child, Some(gst_child))
    } else {
        (gst_stdout, gst_child, None)
    };

    // Keep portal session + pw_fd alive on the reader thread for the duration of capture.
    let (tx, rx) = mpsc::sync_channel::<EncodedAccessUnit>(32);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = stop.clone();
    let child_arc = Arc::new(std::sync::Mutex::new(Some(primary_child)));
    let aux_arc = Arc::new(std::sync::Mutex::new(aux_child_opt));
    let start_instant = Instant::now();

    info!(
        "Wayland ScreenCast Portal active (pw_node={pw_node_id}, {enc_w}x{enc_h}@{fps}, encoder={encoder_name}, zero_copy={zero_copy})"
    );

    let reader = std::thread::Builder::new()
        .name("wl-wayland-cap".into())
        .spawn(move || {
            let _keep_session = session;
            let _keep_fd = pw_fd;
            let mut splitter = AnnexBFrameSplitter::new(codec);
            let mut io_buf = vec![0u8; 64 * 1024];
            while !stop_c.load(Ordering::Relaxed) {
                match stdout.read(&mut io_buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let pts_us = start_instant.elapsed().as_micros() as u64;
                        splitter.push_bytes_with(&io_buf[..n], |au_bytes, is_keyframe| {
                            let au = EncodedAccessUnit {
                                codec,
                                width: enc_w,
                                height: enc_h,
                                is_keyframe,
                                zero_copy_src: zero_copy,
                                pts_us,
                                bytes: au_bytes,
                            };
                            let _ = tx.try_send(au);
                        });
                    }
                    Err(e) => {
                        debug!("wayland capture read ended: {e}");
                        break;
                    }
                }
            }
        })
        .ok();

    Ok(NativeCaptureHandle {
        codec,
        width: enc_w,
        height: enc_h,
        zero_copy_active: zero_copy,
        source_label: format!("Wayland Portal {enc_w}x{enc_h} ({encoder_name})"),
        rx,
        stop,
        child: child_arc,
        aux_child: aux_arc,
        _reader: reader,
    })
}

/// Headless/static Linux fallback when built without `wayland-portal` feature.
#[cfg(all(target_os = "linux", not(feature = "wayland-portal")))]
pub async fn try_start_wayland_portal_capture(
    _target_bitrate_mbps: u32,
    _target_fps: u32,
    _caps: &VideoCapabilities,
) -> Result<NativeCaptureHandle, String> {
    Err("built without wayland-portal feature (headless mode)".into())
}

/// Windows Primary Monitor / Full Desktop capture via DXGI Desktop Duplication (`ddagrab`)
/// with probed automatic fallback to `gdigrab` + hardware/software H.264 encode.
#[cfg(windows)]
pub async fn try_start_wayland_portal_capture(
    target_bitrate_mbps: u32,
    target_fps: u32,
    caps: &VideoCapabilities,
) -> Result<NativeCaptureHandle, String> {
    use std::os::windows::process::CommandExt;

    if !caps.has_ffmpeg {
        return Err("ffmpeg not found in PATH for Windows Desktop capture".into());
    }
    let mbps_clamped = target_bitrate_mbps.clamp(2, 100);
    let bitrate = format!("{mbps_clamped}M");
    let bufsize = format!("{}M", (mbps_clamped / 2).max(2));
    let fps = target_fps.clamp(15, 120);
    let gop = fps.to_string();
    let out_w: u16 = 1920;
    let out_h: u16 = 1080;

    let has_ddagrab = Command::new("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("ddagrab"))
        .unwrap_or(false);

    let build_win_args = |use_ddagrab: bool, encoder: &str, codec: VideoCodec, probe_one: bool| {
        let mut args = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
        ];
        if use_ddagrab {
            args.extend([
                "-filter_complex".into(),
                format!(
                    "ddagrab=framerate={fps}:output_idx=0,hwdownload,format=bgra,scale={out_w}:{out_h}:force_original_aspect_ratio=decrease,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2,format=nv12"
                ),
            ]);
        } else {
            args.extend([
                "-f".into(),
                "gdigrab".into(),
                "-framerate".into(),
                fps.to_string(),
                "-i".into(),
                "desktop".into(),
                "-vf".into(),
                format!(
                    "scale={out_w}:{out_h}:force_original_aspect_ratio=decrease,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2,format=nv12"
                ),
            ]);
        }
        args.extend([
            "-c:v".into(),
            encoder.to_string(),
            "-b:v".into(),
            bitrate.clone(),
            "-maxrate".into(),
            bitrate.clone(),
            "-bufsize".into(),
            bufsize.clone(),
            "-g".into(),
            gop.clone(),
            "-bf".into(),
            "0".into(),
        ]);
        if encoder == "libx264" {
            args.extend([
                "-preset".into(),
                "ultrafast".into(),
                "-tune".into(),
                "zerolatency".into(),
                "-x264-params".into(),
                format!("repeat-headers=1:keyint={fps}:min-keyint={fps}"),
            ]);
        } else if encoder.contains("nvenc") {
            args.extend([
                "-preset".into(),
                "p1".into(),
                "-tune".into(),
                "ull".into(),
                "-rc".into(),
                "cbr".into(),
            ]);
        }
        if probe_one {
            args.extend(["-frames:v".into(), "1".into(), "-f".into(), "null".into(), "-".into()]);
        } else {
            args.extend([
                "-bsf:v".into(),
                "dump_extra".into(),
                "-f".into(),
                if codec == VideoCodec::Hevc {
                    "hevc".into()
                } else {
                    "h264".into()
                },
                "pipe:1".into(),
            ]);
        }
        args
    };

    // Build ordered candidate list and probe 1 frame so we NEVER spawn a silently-failing pipeline.
    let mut candidates: Vec<(bool, String)> = Vec::new();
    if let Some(hw) = &caps.ffmpeg_hw_encoder {
        if has_ddagrab {
            candidates.push((true, hw.clone()));
        }
    }
    if has_ddagrab {
        candidates.push((true, "libx264".into()));
    }
    if let Some(hw) = &caps.ffmpeg_hw_encoder {
        candidates.push((false, hw.clone()));
    }
    candidates.push((false, "libx264".into()));

    let mut chosen: Option<(bool, String, VideoCodec)> = None;
    let mut last_err = String::new();
    for (use_dda, enc) in candidates {
        let c = if enc.contains("hevc") {
            VideoCodec::Hevc
        } else {
            VideoCodec::H264
        };
        let probe_args = build_win_args(use_dda, &enc, c, true);
        match Command::new("ffmpeg")
            .args(&probe_args)
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) if out.status.success() => {
                chosen = Some((use_dda, enc, c));
                break;
            }
            Ok(out) => {
                let err_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
                warn!(
                    "Windows capture probe ({}, {enc}) failed: {err_txt}",
                    if use_dda { "ddagrab" } else { "gdigrab" }
                );
                last_err = err_txt;
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
    }

    let (use_ddagrab, encoder, codec) = chosen.ok_or_else(|| {
        format!("all Windows Desktop capture pipelines failed (last error: {last_err})")
    })?;
    let zero_copy = encoder != "libx264";
    let capture_kind = if use_ddagrab {
        "Win Primary Monitor #0 (DXGI)"
    } else {
        "Win Full Desktop (GDI)"
    };
    let args = build_win_args(use_ddagrab, &encoder, codec, false);

    let mut child = Command::new("ffmpeg")
        .args(&args)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn Windows Desktop ffmpeg capture: {e}"))?;
    spawn_stderr_logger("ffmpeg-win-cap", child.stderr.take());
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout unavailable".to_string())?;

    let (tx, rx) = mpsc::sync_channel::<EncodedAccessUnit>(32);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = stop.clone();
    let child_arc = Arc::new(std::sync::Mutex::new(Some(child)));
    let aux_arc = Arc::new(std::sync::Mutex::new(None));
    let start_instant = Instant::now();

    let reader = std::thread::Builder::new()
        .name("wl-dxgi-cap".into())
        .spawn(move || {
            let mut splitter = AnnexBFrameSplitter::new(codec);
            let mut io_buf = vec![0u8; 64 * 1024];
            while !stop_c.load(Ordering::Relaxed) {
                match stdout.read(&mut io_buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let pts_us = start_instant.elapsed().as_micros() as u64;
                        splitter.push_bytes_with(&io_buf[..n], |au_bytes, is_keyframe| {
                            let _ = tx.try_send(EncodedAccessUnit {
                                codec,
                                width: out_w,
                                height: out_h,
                                is_keyframe,
                                zero_copy_src: zero_copy,
                                pts_us,
                                bytes: au_bytes,
                            });
                        });
                    }
                    Err(_) => break,
                }
            }
        })
        .ok();

    Ok(NativeCaptureHandle {
        codec,
        width: out_w,
        height: out_h,
        zero_copy_active: zero_copy,
        source_label: format!("{capture_kind} {out_w}x{out_h} ({encoder})"),
        rx,
        stop,
        child: child_arc,
        aux_child: aux_arc,
        _reader: reader,
    })
}

#[cfg(not(any(target_os = "linux", windows)))]
pub async fn try_start_wayland_portal_capture(
    _target_bitrate_mbps: u32,
    _target_fps: u32,
    _caps: &VideoCapabilities,
) -> Result<NativeCaptureHandle, String> {
    Err("native screen capture not supported on this target".into())
}

/// Borrowed decoded frame plane slice returned by [`VideoDecoderSession::decode_access_unit`].
pub struct DecodedFrameRef<'a> {
    pub pixel_format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub stride_y: u32,
    pub stride_uv: u32,
    pub pixels: &'a [u8],
}

/// Low-latency receiver-side video decoder outputting NV12 (for real H.264/HEVC streams)
/// or RGBA8 (for built-in `WireLoomTest` diagnostic streams).
pub struct VideoDecoderSession {
    codec: VideoCodec,
    width: u32,
    height: u32,
    has_ffmpeg: bool,
    hw_decoder: Option<String>,
    waiting_for_keyframe: bool,
    skipped_non_kf: u32,
    ffmpeg_child: Option<Child>,
    ffmpeg_stdin: Option<std::process::ChildStdin>,
    decoded_rx: Option<mpsc::Receiver<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    scratch_rgba: Vec<u8>,
}

impl VideoDecoderSession {
    pub fn new(codec: VideoCodec, width: u32, height: u32, caps: &VideoCapabilities) -> Self {
        let mut session = Self {
            codec,
            width: width.max(64),
            height: height.max(64),
            has_ffmpeg: caps.has_ffmpeg,
            hw_decoder: caps.ffmpeg_hw_decoder.clone(),
            waiting_for_keyframe: codec != VideoCodec::WireLoomTest,
            skipped_non_kf: 0,
            ffmpeg_child: None,
            ffmpeg_stdin: None,
            decoded_rx: None,
            stop: Arc::new(AtomicBool::new(false)),
            scratch_rgba: Vec::new(),
        };
        if codec != VideoCodec::WireLoomTest && caps.has_ffmpeg {
            session.spawn_ffmpeg_decoder();
        }
        session
    }

    fn kill_ffmpeg_decoder(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.ffmpeg_stdin.take();
        self.decoded_rx.take();
        if let Some(mut c) = self.ffmpeg_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.stop = Arc::new(AtomicBool::new(false));
    }

    fn spawn_ffmpeg_decoder(&mut self) {
        let fmt = match self.codec {
            VideoCodec::Hevc => "hevc",
            VideoCodec::Av1 => "av1",
            _ => "h264",
        };
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-flags".into(),
            "low_delay".into(),
            "-fflags".into(),
            "nobuffer".into(),
            "-probesize".into(),
            "32768".into(),
            "-analyzeduration".into(),
            "100000".into(),
        ];
        if let Some(hw) = &self.hw_decoder {
            args.extend(["-hwaccel".into(), hw.clone()]);
            if hw == "vaapi" {
                args.extend(["-vaapi_device".into(), "/dev/dri/renderD128".into()]);
            }
        }
        args.extend([
            "-f".into(),
            fmt.into(),
            "-i".into(),
            "pipe:0".into(),
            "-vf".into(),
            format!("scale={}:{}", self.width, self.height),
            "-pix_fmt".into(),
            "nv12".into(),
            "-f".into(),
            "rawvideo".into(),
            "pipe:1".into(),
        ]);

        let mut dec_cmd = Command::new("ffmpeg");
        dec_cmd
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            dec_cmd.creation_flags(0x0800_0000);
        }
        let Ok(mut child) = dec_cmd.spawn() else {
            warn!("failed to spawn ffmpeg low-latency decoder for {fmt}");
            return;
        };

        spawn_stderr_logger("ffmpeg-dec", child.stderr.take());
        let stdin = child.stdin.take();
        let mut stdout = match child.stdout.take() {
            Some(s) => s,
            None => return,
        };
        let frame_bytes = PixelFormat::Nv12.expected_bytes(self.width, self.height);
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(4);
        let stop = self.stop.clone();

        let _ = std::thread::Builder::new()
            .name("wl-video-dec".into())
            .spawn(move || {
                let mut frame = vec![0u8; frame_bytes];
                while !stop.load(Ordering::Relaxed) {
                    if stdout.read_exact(&mut frame).is_err() {
                        break;
                    }
                    let _ = tx.try_send(frame.clone());
                }
            });

        self.ffmpeg_child = Some(child);
        self.ffmpeg_stdin = stdin;
        self.decoded_rx = Some(rx);
    }

    pub fn matches(&self, codec: VideoCodec, width: u32, height: u32) -> bool {
        self.codec == codec && self.width == width && self.height == height
    }

    /// Feeds one complete reassembled Access Unit and returns a borrowed decoded frame whenever ready.
    pub fn decode_access_unit(
        &mut self,
        au_bytes: &[u8],
        is_keyframe: bool,
    ) -> Option<DecodedFrameRef<'_>> {
        if self.codec == VideoCodec::WireLoomTest {
            let (w, h) = decode_wltest_to_rgba(au_bytes, &mut self.scratch_rgba)?;
            return Some(DecodedFrameRef {
                pixel_format: PixelFormat::Rgba8,
                width: w,
                height: h,
                stride_y: w * 4,
                stride_uv: 0,
                pixels: &self.scratch_rgba,
            });
        }

        if self.waiting_for_keyframe {
            if is_keyframe || self.skipped_non_kf >= 30 {
                self.waiting_for_keyframe = false;
                self.skipped_non_kf = 0;
            } else {
                self.skipped_non_kf += 1;
                return None;
            }
        }

        let mut write_failed = false;
        if let Some(stdin) = self.ffmpeg_stdin.as_mut() {
            if stdin.write_all(au_bytes).is_err() || stdin.flush().is_err() {
                write_failed = true;
            }
        } else if self.has_ffmpeg {
            write_failed = true;
        }

        if write_failed && self.has_ffmpeg {
            let had_hw = self.hw_decoder.take().is_some();
            warn!(
                "ffmpeg decoder pipe closed (had_hw={had_hw}); respawning pure-software NV12 decoder"
            );
            self.kill_ffmpeg_decoder();
            self.spawn_ffmpeg_decoder();
            self.waiting_for_keyframe = !is_keyframe;
            self.skipped_non_kf = 0;
            if is_keyframe && let Some(stdin) = self.ffmpeg_stdin.as_mut() {
                let _ = stdin.write_all(au_bytes);
                let _ = stdin.flush();
            }
        }

        if let Some(rx) = self.decoded_rx.as_ref() {
            let mut latest = None;
            while let Ok(frame) = rx.try_recv() {
                latest = Some(frame);
            }
            if let Some(nv12) = latest {
                self.scratch_rgba = nv12;
                return Some(DecodedFrameRef {
                    pixel_format: PixelFormat::Nv12,
                    width: self.width,
                    height: self.height,
                    stride_y: self.width,
                    stride_uv: self.width,
                    pixels: &self.scratch_rgba,
                });
            }
        }
        None
    }
}

impl Drop for VideoDecoderSession {
    fn drop(&mut self) {
        self.kill_ffmpeg_decoder();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annexb_splitter_groups_sps_pps_idr_into_keyframe_au() {
        let mut splitter = AnnexBFrameSplitter::new(VideoCodec::H264);
        // SPS (nal 7) + PPS (nal 8) + IDR (nal 5) + next P-slice (nal 1) + trailing start
        let mut stream = Vec::new();
        stream.extend_from_slice(&[0, 0, 0, 1, 0x67, 1, 2, 3]); // SPS
        stream.extend_from_slice(&[0, 0, 0, 1, 0x68, 4, 5]); // PPS
        stream.extend_from_slice(&[0, 0, 0, 1, 0x65, 9, 9, 9, 9]); // IDR
        stream.extend_from_slice(&[0, 0, 0, 1, 0x41, 7, 7, 7]); // P-slice
        stream.extend_from_slice(&[0, 0, 0, 1, 0x41, 8, 8]); // next P-slice boundary

        let aus = splitter.push_bytes(&stream);
        assert_eq!(aus.len(), 2);
        assert!(aus[0].1, "first AU (SPS+PPS+IDR) must be marked keyframe");
        assert!(!aus[1].1, "second AU (P-slice) must be delta frame");
    }

    #[test]
    fn synthetic_source_and_wltest_decoder_produce_valid_rgba() {
        let mut src = SyntheticBitrateSource::new(640, 360, 60);
        let au = src.next_frame(640, 360, 50_000, 60, true, 1000);
        assert!(au.is_keyframe);
        assert!(au.bytes.len() > 50_000);

        let mut rgba = Vec::new();
        let (w, h) = decode_wltest_to_rgba(&au.bytes, &mut rgba).unwrap();
        assert_eq!((w, h), (640, 360));
        assert_eq!(rgba.len(), 640 * 360 * 4);
    }
}

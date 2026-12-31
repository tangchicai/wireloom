//! Shared pure-Rust media codec, clipboard JXL lossless encoder, header bomb guard,
//! two-tier thumbnail/preview generator, and bounded LRU cache for WireLoom.
//!
//! All 5 UI heads (GTK4, GPUI, Iced, Qt6, Avalonia 12) consume lightweight metadata
//! and cached thumbnail/preview paths generated exclusively by this Rust Core crate.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, GenericImageView, ImageEncoder, ImageReader, Limits, RgbaImage};
use jxl_encoder::{LosslessConfig, PixelLayout};
use jxl_oxide::{InitializeResult, JxlImage, PixelFormat};

/// Maximum single dimension allowed for automatic inline decoding (16,384 px).
pub const MAX_INLINE_IMAGE_SIDE: u32 = 16_384;
/// Maximum total pixel count allowed for automatic inline decoding (100 MP).
pub const MAX_INLINE_IMAGE_PIXELS: u64 = 100_000_000;
/// Level 1 (chat bubble) maximum longest edge in pixels.
pub const CHAT_THUMB_MAX_SIDE: u32 = 1024;
/// Level 2 (lightbox GPU-texture-safe) maximum longest edge in pixels.
pub const LIGHTBOX_PREVIEW_MAX_SIDE: u32 = 4096;
/// Fast Modular Lossless effort tier for clipboard screenshot encoding (effort 2–3).
pub const CLIPBOARD_JXL_EFFORT: u8 = 3;
/// Default bounded in-memory LRU cache capacity (192 MiB).
pub const DEFAULT_MEDIA_LRU_BYTES: usize = 192 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum MediaError {
    Io(String),
    Decode(String),
    Encode(String),
    DimensionsExceedLimit { width: u32, height: u32 },
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "media io error: {e}"),
            Self::Decode(e) => write!(f, "media decode error: {e}"),
            Self::Encode(e) => write!(f, "media encode error: {e}"),
            Self::DimensionsExceedLimit { width, height } => {
                write!(f, "image dimensions {width}x{height} exceed safe inline decode limit")
            }
        }
    }
}

impl std::error::Error for MediaError {}

/// Lightweight header-only image probe result (zero full-pixel allocation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageHeaderInfo {
    pub width: u32,
    pub height: u32,
    pub too_large: bool,
}

impl ImageHeaderInfo {
    pub fn from_dims(width: u32, height: u32) -> Self {
        let pixels = (width as u64).saturating_mul(height as u64);
        let too_large = width == 0
            || height == 0
            || width > MAX_INLINE_IMAGE_SIDE
            || height > MAX_INLINE_IMAGE_SIDE
            || pixels > MAX_INLINE_IMAGE_PIXELS;
        Self {
            width,
            height,
            too_large,
        }
    }
}

/// Output paths and dimensions produced by Core's two-tier image pipeline.
#[derive(Debug, Clone, Default)]
pub struct PreparedImageAssets {
    pub width: u32,
    pub height: u32,
    pub too_large: bool,
    /// Level 1 chat-bubble thumbnail (`<= 1024px` longest edge). Empty when `too_large` or failed.
    pub thumb_path: String,
    /// Level 2 lightbox GPU-safe preview (`<= 4096px` longest edge). Empty when `too_large` or failed.
    pub preview_path: String,
}

/// Returns true if bytes begin with a JPEG XL bare codestream (`FF 0A`) or ISO-BMFF container (`JXL `).
#[inline]
pub fn is_jxl_magic(head: &[u8]) -> bool {
    (head.len() >= 2 && head[0] == 0xFF && head[1] == 0x0A)
        || (head.len() >= 12
            && head[0..12]
                == [
                    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
                ])
}

/// Header-only JXL dimension probe (reads small chunks until header initializes; never decodes pixels).
fn probe_jxl_header_from_reader<R: Read>(mut reader: R) -> Option<ImageHeaderInfo> {
    let mut uninit = JxlImage::builder().build_uninit();
    let mut buf = [0u8; 4096];
    for _ in 0..32 {
        let n = reader.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        let mut slice = &buf[..n];
        while !slice.is_empty() {
            let consumed = uninit.feed_bytes(slice).ok()?;
            slice = &slice[consumed..];
            match uninit.try_init().ok()? {
                InitializeResult::NeedMoreData(u) => {
                    uninit = u;
                    if consumed == 0 {
                        break;
                    }
                }
                InitializeResult::Initialized(img) => {
                    return Some(ImageHeaderInfo::from_dims(img.width(), img.height()));
                }
            }
        }
    }
    None
}

/// Fast header-only dimension probe from disk (NEVER decodes full pixels).
pub fn probe_image_header(path: &Path) -> Option<ImageHeaderInfo> {
    let mut f = File::open(path).ok()?;
    let mut head = [0u8; 32];
    let n = f.read(&mut head).ok()?;
    if n < 8 {
        return None;
    }
    if is_jxl_magic(&head[..n]) {
        let f2 = File::open(path).ok()?;
        return probe_jxl_header_from_reader(f2);
    }
    if let Ok(dim) = imagesize::size(path) {
        let w = u32::try_from(dim.width).unwrap_or(u32::MAX);
        let h = u32::try_from(dim.height).unwrap_or(u32::MAX);
        return Some(ImageHeaderInfo::from_dims(w, h));
    }
    None
}

/// Fast header-only dimension probe from memory (NEVER decodes full pixels).
pub fn probe_image_header_bytes(bytes: &[u8]) -> Option<ImageHeaderInfo> {
    if bytes.len() < 8 {
        return None;
    }
    if is_jxl_magic(bytes) {
        return probe_jxl_header_from_reader(bytes);
    }
    if let Ok(dim) = imagesize::blob_size(bytes) {
        let w = u32::try_from(dim.width).unwrap_or(u32::MAX);
        let h = u32::try_from(dim.height).unwrap_or(u32::MAX);
        return Some(ImageHeaderInfo::from_dims(w, h));
    }
    None
}

/// Pure-Rust JXL decoder using `jxl-oxide`, with strict pre-render header dimension limits.
pub fn decode_jxl_path(path: &Path) -> Result<DynamicImage, MediaError> {
    if let Some(hdr) = probe_image_header(path)
        && hdr.too_large
    {
        return Err(MediaError::DimensionsExceedLimit {
            width: hdr.width,
            height: hdr.height,
        });
    }
    let img = JxlImage::open_with_defaults(path).map_err(|e| MediaError::Decode(e.to_string()))?;
    let hdr = ImageHeaderInfo::from_dims(img.width(), img.height());
    if hdr.too_large {
        return Err(MediaError::DimensionsExceedLimit {
            width: hdr.width,
            height: hdr.height,
        });
    }
    let render = img
        .render_frame(0)
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let fb = render.image_all_channels();
    let w = fb.width() as u32;
    let h = fb.height() as u32;
    let ch = fb.channels();
    let samples = fb.buf();
    let pixel_count = (w as usize).saturating_mul(h as usize);
    let mut rgba = vec![255u8; pixel_count.saturating_mul(4)];

    #[inline]
    fn f32_to_u8(v: f32) -> u8 {
        (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }

    match img.pixel_format() {
        PixelFormat::Gray => {
            for i in 0..pixel_count {
                let g = f32_to_u8(samples[i * ch]);
                let dst = i * 4;
                rgba[dst] = g;
                rgba[dst + 1] = g;
                rgba[dst + 2] = g;
                rgba[dst + 3] = 255;
            }
        }
        PixelFormat::Graya => {
            for i in 0..pixel_count {
                let g = f32_to_u8(samples[i * ch]);
                let a = if ch >= 2 {
                    f32_to_u8(samples[i * ch + 1])
                } else {
                    255
                };
                let dst = i * 4;
                rgba[dst] = g;
                rgba[dst + 1] = g;
                rgba[dst + 2] = g;
                rgba[dst + 3] = a;
            }
        }
        PixelFormat::Rgb => {
            for i in 0..pixel_count {
                let base = i * ch;
                let dst = i * 4;
                rgba[dst] = f32_to_u8(samples[base]);
                rgba[dst + 1] = f32_to_u8(samples[base + 1]);
                rgba[dst + 2] = f32_to_u8(samples[base + 2]);
                rgba[dst + 3] = 255;
            }
        }
        PixelFormat::Rgba => {
            for i in 0..pixel_count {
                let base = i * ch;
                let dst = i * 4;
                rgba[dst] = f32_to_u8(samples[base]);
                rgba[dst + 1] = f32_to_u8(samples[base + 1]);
                rgba[dst + 2] = f32_to_u8(samples[base + 2]);
                rgba[dst + 3] = if ch >= 4 {
                    f32_to_u8(samples[base + 3])
                } else {
                    255
                };
            }
        }
        _ => {
            // CMYK / CMYKA fallback: convert linearly to RGBA
            for i in 0..pixel_count {
                let base = i * ch;
                let c = samples.get(base).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let m = samples.get(base + 1).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let y = samples.get(base + 2).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let k = samples.get(base + 3).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let dst = i * 4;
                rgba[dst] = f32_to_u8((1.0 - c) * (1.0 - k));
                rgba[dst + 1] = f32_to_u8((1.0 - m) * (1.0 - k));
                rgba[dst + 2] = f32_to_u8((1.0 - y) * (1.0 - k));
                rgba[dst + 3] = if ch >= 5 {
                    f32_to_u8(samples[base + 4])
                } else {
                    255
                };
            }
        }
    }

    RgbaImage::from_raw(w, h, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| MediaError::Decode("failed to assemble decoded JXL RGBA buffer".into()))
}

/// Decodes any supported raster image (PNG/JPEG/WebP/GIF/BMP/JXL) with strict header bomb protection.
pub fn decode_image_bounded(path: &Path) -> Result<DynamicImage, MediaError> {
    if let Some(hdr) = probe_image_header(path)
        && hdr.too_large
    {
        return Err(MediaError::DimensionsExceedLimit {
            width: hdr.width,
            height: hdr.height,
        });
    }
    let mut f = File::open(path).map_err(|e| MediaError::Io(e.to_string()))?;
    let mut head = [0u8; 32];
    let n = f.read(&mut head).map_err(|e| MediaError::Io(e.to_string()))?;
    if is_jxl_magic(&head[..n]) {
        return decode_jxl_path(path);
    }

    let mut reader = ImageReader::open(path)
        .map_err(|e| MediaError::Io(e.to_string()))?
        .with_guessed_format()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_INLINE_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_INLINE_IMAGE_SIDE);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let (w, h) = img.dimensions();
    if ImageHeaderInfo::from_dims(w, h).too_large {
        return Err(MediaError::DimensionsExceedLimit { width: w, height: h });
    }
    Ok(img)
}

/// Encodes raw RGBA8 pixels into fast Modular Lossless JPEG XL (`distance = 0.0`, `effort = 3`).
/// Automatically drops redundant opaque alpha (`alpha == 255` everywhere) to `Rgb8` for speed & smaller size.
pub fn encode_rgba_to_jxl_lossless(
    rgba: &[u8],
    width: u32,
    height: u32,
    effort: u8,
) -> Result<Vec<u8>, MediaError> {
    let hdr = ImageHeaderInfo::from_dims(width, height);
    if hdr.too_large {
        return Err(MediaError::DimensionsExceedLimit { width, height });
    }
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() != expected {
        return Err(MediaError::Encode(format!(
            "RGBA length mismatch: got {}, expected {expected}",
            rgba.len()
        )));
    }
    let has_transparency = rgba.chunks_exact(4).any(|px| px[3] != 255);
    let cfg = LosslessConfig::new().with_effort(effort.clamp(1, 7));
    if has_transparency {
        cfg.encode(rgba, width, height, PixelLayout::Rgba8)
            .map_err(|e| MediaError::Encode(e.to_string()))
    } else {
        let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
        for px in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&px[0..3]);
        }
        cfg.encode(&rgb, width, height, PixelLayout::Rgb8)
            .map_err(|e| MediaError::Encode(e.to_string()))
    }
}

/// Encodes pasted clipboard image bytes (PNG/BMP/DIB/WebP/JPEG/etc.) into Modular Lossless JPEG XL (`effort = 3`).
/// If the input is already a JPEG XL bitstream, passes it through without re-encoding.
pub fn encode_clipboard_bytes_to_jxl_lossless(bytes: &[u8]) -> Result<Vec<u8>, MediaError> {
    if bytes.is_empty() {
        return Err(MediaError::Decode("empty clipboard image buffer".into()));
    }
    if is_jxl_magic(bytes) {
        return Ok(bytes.to_vec());
    }
    if let Some(hdr) = probe_image_header_bytes(bytes)
        && hdr.too_large
    {
        return Err(MediaError::DimensionsExceedLimit {
            width: hdr.width,
            height: hdr.height,
        });
    }
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_INLINE_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_INLINE_IMAGE_SIDE);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let (w, h) = img.dimensions();
    if ImageHeaderInfo::from_dims(w, h).too_large {
        return Err(MediaError::DimensionsExceedLimit { width: w, height: h });
    }
    let rgba = img.to_rgba8();
    encode_rgba_to_jxl_lossless(rgba.as_raw(), w, h, CLIPBOARD_JXL_EFFORT)
}

fn image_has_transparency(img: &DynamicImage) -> bool {
    match img.color() {
        ColorType::La8 | ColorType::Rgba8 | ColorType::La16 | ColorType::Rgba16 | ColorType::Rgba32F => {
            img.to_rgba8().chunks_exact(4).any(|p| p[3] != 255)
        }
        _ => false,
    }
}

fn write_resized_atomic(
    img: &DynamicImage,
    max_side: u32,
    dest: &Path,
    use_png: bool,
) -> Result<(), MediaError> {
    let (w, h) = img.dimensions();
    let resized = if w > max_side || h > max_side {
        img.resize(max_side, max_side, FilterType::Triangle)
    } else {
        img.clone()
    };
    let tmp = dest.with_extension(if use_png { "tmp.png" } else { "tmp.jpg" });
    let _ = std::fs::remove_file(&tmp);
    if use_png {
        let mut out = File::create(&tmp).map_err(|e| MediaError::Io(e.to_string()))?;
        let rgba = resized.to_rgba8();
        let (rw, rh) = rgba.dimensions();
        let enc = image::codecs::png::PngEncoder::new_with_quality(
            &mut out,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Adaptive,
        );
        enc.write_image(rgba.as_raw(), rw, rh, image::ExtendedColorType::Rgba8)
            .map_err(|e| MediaError::Encode(e.to_string()))?;
    } else {
        let mut out = File::create(&tmp).map_err(|e| MediaError::Io(e.to_string()))?;
        let rgb = resized.to_rgb8();
        let (rw, rh) = rgb.dimensions();
        let mut enc = JpegEncoder::new_with_quality(&mut out, 88);
        enc.encode(rgb.as_raw(), rw, rh, image::ExtendedColorType::Rgb8)
            .map_err(|e| MediaError::Encode(e.to_string()))?;
    }
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        MediaError::Io(e.to_string())
    })
}

/// Generates and disk-caches Level 1 (`<= 1024px`) chat thumbnail and Level 2 (`<= 4096px`)
/// GPU-safe lightbox preview from `raw_path`, rejecting >16384px / >100MP bombs before decoding.
///
/// - `native_format`: true for PNG/JPEG/WebP/GIF/BMP (directly loadable by UI toolkits when `<= 4096px`).
/// - Returns `Ok(PreparedImageAssets)` with `too_large = true` and empty paths if header precheck rejects it.
pub fn prepare_two_tier_image_cache(
    raw_path: &Path,
    cache_dir: &Path,
    file_hex: &str,
    native_format: bool,
) -> Result<PreparedImageAssets, MediaError> {
    let thumb_jpg = cache_dir.join(format!("{file_hex}.thumb.jpg"));
    let thumb_png = cache_dir.join(format!("{file_hex}.thumb.png"));
    let prev_jpg = cache_dir.join(format!("{file_hex}.preview.jpg"));
    let prev_png = cache_dir.join(format!("{file_hex}.preview.png"));

    let hdr = probe_image_header(raw_path);
    if let Some(h) = hdr
        && h.too_large
    {
        return Ok(PreparedImageAssets {
            width: h.width,
            height: h.height,
            too_large: true,
            thumb_path: String::new(),
            preview_path: String::new(),
        });
    }

    // Fast path: disk thumbnail already cached!
    let existing_thumb = if thumb_png.is_file() {
        Some(thumb_png.clone())
    } else if thumb_jpg.is_file() {
        Some(thumb_jpg.clone())
    } else {
        None
    };
    let existing_prev = if prev_png.is_file() {
        Some(prev_png.clone())
    } else if prev_jpg.is_file() {
        Some(prev_jpg.clone())
    } else if let Some(h) = hdr
        && native_format
        && h.width <= LIGHTBOX_PREVIEW_MAX_SIDE
        && h.height <= LIGHTBOX_PREVIEW_MAX_SIDE
    {
        Some(raw_path.to_path_buf())
    } else {
        None
    };
    if let (Some(tp), Some(pp)) = (existing_thumb, existing_prev) {
        let (w, h) = hdr.map(|x| (x.width, x.height)).unwrap_or((0, 0));
        return Ok(PreparedImageAssets {
            width: w,
            height: h,
            too_large: false,
            thumb_path: tp.to_string_lossy().into_owned(),
            preview_path: pp.to_string_lossy().into_owned(),
        });
    }

    let _ = std::fs::create_dir_all(cache_dir);
    let img = match decode_image_bounded(raw_path) {
        Ok(i) => i,
        Err(MediaError::DimensionsExceedLimit { width, height }) => {
            return Ok(PreparedImageAssets {
                width,
                height,
                too_large: true,
                thumb_path: String::new(),
                preview_path: String::new(),
            });
        }
        Err(e) => return Err(e),
    };
    let (w, h) = img.dimensions();
    let has_alpha = image_has_transparency(&img);
    let thumb_dest = if has_alpha { &thumb_png } else { &thumb_jpg };
    write_resized_atomic(&img, CHAT_THUMB_MAX_SIDE, thumb_dest, has_alpha)?;

    let preview_path = if native_format
        && w <= LIGHTBOX_PREVIEW_MAX_SIDE
        && h <= LIGHTBOX_PREVIEW_MAX_SIDE
    {
        raw_path.to_string_lossy().into_owned()
    } else {
        let prev_dest = if has_alpha { &prev_png } else { &prev_jpg };
        write_resized_atomic(&img, LIGHTBOX_PREVIEW_MAX_SIDE, prev_dest, has_alpha)?;
        prev_dest.to_string_lossy().into_owned()
    };

    Ok(PreparedImageAssets {
        width: w,
        height: h,
        too_large: false,
        thumb_path: thumb_dest.to_string_lossy().into_owned(),
        preview_path,
    })
}

/// Bounded in-memory LRU cache (default 192 MiB budget) for prepared image asset metadata
/// and optional cached thumbnail bytes so Core memory stays flat under heavy media load.
pub struct BoundedMediaLru {
    max_bytes: usize,
    inner: Mutex<LruInner>,
}

struct LruInner {
    used_bytes: usize,
    order: VecDeque<[u8; 32]>,
    entries: HashMap<[u8; 32], (PreparedImageAssets, usize)>,
}

impl BoundedMediaLru {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1024 * 1024),
            inner: Mutex::new(LruInner {
                used_bytes: 0,
                order: VecDeque::new(),
                entries: HashMap::new(),
            }),
        }
    }

    pub fn get(&self, key: &[u8; 32]) -> Option<PreparedImageAssets> {
        let mut guard = self.inner.lock().ok()?;
        let val = guard.entries.get(key).map(|(a, _)| a.clone())?;
        if let Some(pos) = guard.order.iter().position(|k| k == key) {
            guard.order.remove(pos);
        }
        guard.order.push_back(*key);
        Some(val)
    }

    pub fn insert(&self, key: [u8; 32], assets: PreparedImageAssets, estimated_bytes: usize) {
        let cost = estimated_bytes.max(4096);
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        if let Some((_, old_cost)) = guard.entries.remove(&key) {
            guard.used_bytes = guard.used_bytes.saturating_sub(old_cost);
            if let Some(pos) = guard.order.iter().position(|k| k == &key) {
                guard.order.remove(pos);
            }
        }
        while guard.used_bytes.saturating_add(cost) > self.max_bytes {
            let Some(evict_k) = guard.order.pop_front() else {
                break;
            };
            if let Some((_, c)) = guard.entries.remove(&evict_k) {
                guard.used_bytes = guard.used_bytes.saturating_sub(c);
            }
        }
        guard.used_bytes = guard.used_bytes.saturating_add(cost);
        guard.entries.insert(key, (assets, cost));
        guard.order.push_back(key);
    }

    pub fn used_bytes(&self) -> usize {
        self.inner.lock().map(|g| g.used_bytes).unwrap_or(0)
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map(|g| g.entries.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Estimates decoded RGBA memory footprint of a prepared thumbnail for LRU accounting.
pub fn estimate_thumb_mem_bytes(assets: &PreparedImageAssets) -> usize {
    if assets.width == 0 || assets.height == 0 || assets.too_large {
        return 4096;
    }
    let long = assets.width.max(assets.height).max(1) as f64;
    let scale = (CHAT_THUMB_MAX_SIDE as f64 / long).min(1.0);
    let tw = ((assets.width as f64 * scale).round() as usize).max(1);
    let th = ((assets.height as f64 * scale).round() as usize).max(1);
    tw.saturating_mul(th).saturating_mul(4)
}

/// Helper to build a safe clipboard JXL cache path (`clip-<timestamp>.jxl`).
pub fn clipboard_jxl_cache_path(cache_dir: &Path, ts_ms: u128) -> PathBuf {
    cache_dir.join(format!("clip-{ts_ms}.jxl"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jxl_lossless_clipboard_encode_and_decode_roundtrip() {
        let (w, h) = (128u32, 96u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.push(((x * 2) & 0xFF) as u8);
                rgba.push(((y * 2) & 0xFF) as u8);
                rgba.push(((x ^ y) & 0xFF) as u8);
                rgba.push(255u8);
            }
        }
        // Encode as PNG first (simulating clipboard image/png stream)
        let mut png_bytes = Vec::new();
        {
            let enc = image::codecs::png::PngEncoder::new(&mut png_bytes);
            enc.write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)
                .unwrap();
        }
        let jxl = encode_clipboard_bytes_to_jxl_lossless(&png_bytes).unwrap();
        assert!(is_jxl_magic(&jxl), "output must be valid JXL codestream");

        let hdr = probe_image_header_bytes(&jxl).expect("header probe should parse JXL");
        assert_eq!((hdr.width, hdr.height, hdr.too_large), (w, h, false));

        // Write to temp file and decode back via pure-Rust jxl-oxide
        let dir = std::env::temp_dir().join("wireloom-media-test-jxl");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("roundtrip.jxl");
        std::fs::write(&p, &jxl).unwrap();
        let dec = decode_jxl_path(&p).unwrap().to_rgba8();
        assert_eq!(dec.dimensions(), (w, h));
        assert_eq!(dec.as_raw(), &rgba, "lossless JXL must reconstruct exact pixels");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn header_precheck_rejects_oversize_bomb_without_allocating() {
        // Minimal valid PNG signature + IHDR claiming 20000x10000 (200 MP, > 16384px side & > 100MP)
        let mut fake_png = Vec::new();
        fake_png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        fake_png.extend_from_slice(&13u32.to_be_bytes());
        fake_png.extend_from_slice(b"IHDR");
        fake_png.extend_from_slice(&20_000u32.to_be_bytes());
        fake_png.extend_from_slice(&10_000u32.to_be_bytes());
        fake_png.extend_from_slice(&[8, 6, 0, 0, 0]);
        fake_png.extend_from_slice(&[0, 0, 0, 0]);

        let hdr = probe_image_header_bytes(&fake_png).expect("IHDR should parse");
        assert_eq!((hdr.width, hdr.height), (20_000, 10_000));
        assert!(hdr.too_large, "20000x10000 must be rejected as too_large");

        let dir = std::env::temp_dir().join("wireloom-media-test-bomb");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("bomb.png");
        std::fs::write(&p, &fake_png).unwrap();
        let res = prepare_two_tier_image_cache(&p, &dir, "deadbeef", true).unwrap();
        assert!(res.too_large);
        assert!(res.thumb_path.is_empty());
        assert!(res.preview_path.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_tier_pipeline_scales_large_image_to_1024_and_4096() {
        let dir = std::env::temp_dir().join("wireloom-media-test-twotier");
        let _ = std::fs::create_dir_all(&dir);
        let raw = dir.join("huge.png");
        // Fast synthetic 5000x2500 image (12.5 MP, > 4096px wide so both tiers must scale!)
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            5000,
            2500,
            image::Rgb([40, 120, 200]),
        ));
        img.save(&raw).unwrap();

        let res = prepare_two_tier_image_cache(&raw, &dir, "cafebabe", true).unwrap();
        assert!(!res.too_large);
        assert_eq!((res.width, res.height), (5000, 2500));
        let th = probe_image_header(Path::new(&res.thumb_path)).unwrap();
        let pr = probe_image_header(Path::new(&res.preview_path)).unwrap();
        assert!(th.width <= CHAT_THUMB_MAX_SIDE && th.height <= CHAT_THUMB_MAX_SIDE);
        assert!(pr.width <= LIGHTBOX_PREVIEW_MAX_SIDE && pr.height <= LIGHTBOX_PREVIEW_MAX_SIDE);
        assert!(pr.width >= 3000, "preview should retain high-res <=4096px detail");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bounded_lru_evicts_oldest_when_budget_exceeded() {
        let lru = BoundedMediaLru::new(1024 * 1024); // 1 MiB cap
        for i in 0u8..5 {
            let mut k = [0u8; 32];
            k[0] = i;
            lru.insert(k, PreparedImageAssets::default(), 400 * 1024);
        }
        assert!(lru.used_bytes() <= 1024 * 1024);
        assert!(lru.len() <= 2);
        let mut k0 = [0u8; 32];
        k0[0] = 0;
        assert!(lru.get(&k0).is_none(), "oldest entry must have been evicted");
        let mut k4 = [0u8; 32];
        k4[0] = 4;
        assert!(lru.get(&k4).is_some(), "newest entry must remain cached");
    }
}

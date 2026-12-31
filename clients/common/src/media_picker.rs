use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Opens a native OS image file picker dialog (blocking — run on a background thread).
/// - Linux Wayland: uses `org.freedesktop.portal.FileChooser` D-Bus portal natively (never falls back to
///   XWayland zenity/kdialog if the user cancels the portal dialog).
/// - Windows: uses in-process COM `IFileOpenDialog` under `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`
///   with the active foreground window as owner HWND for razor-sharp HiDPI rendering.
pub fn pick_image_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        #[cfg(feature = "dbus-notify")]
        if let Ok(paths) = pick_files_portal(true, false) {
            return paths.into_iter().next();
        }

        // Fallbacks ONLY when xdg-desktop-portal is unavailable
        if let Ok(out) = Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Select Image",
                "--file-filter=Images | *.png *.jpg *.jpeg *.webp *.gif *.bmp *.PNG *.JPG *.JPEG *.WEBP *.GIF",
            ])
            .output()
            && out.status.success()
        {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
        if let Ok(out) = Command::new("kdialog")
            .args([
                "--getopenfilename",
                ".",
                "*.png *.jpg *.jpeg *.webp *.gif *.bmp | Images",
            ])
            .output()
            && out.status.success()
        {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        win32_open_file_dialog(true, false).into_iter().next()
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Shared Media Album / Grid geometry specification (Telegram / Discord style, unified across all 5 GUIs).
pub const ALBUM_MAX_WIDTH_PX: f32 = 440.0;
pub const ALBUM_GAP_PX: f32 = 3.0;
pub const ALBUM_RADIUS_PX: f32 = 10.0;
pub const ALBUM_MAX_VISIBLE_TILES: usize = 9;
pub const MAX_PENDING_ATTACHMENTS: usize = 20;

/// Describes one horizontal row in an adaptive 1..9+ media album collage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlbumRowSpec {
    pub start_idx: usize,
    pub cols: usize,
    pub row_height_px: f32,
}

/// Computes the deterministic Telegram/Discord collage layout for `total_images` previewable images:
/// - 1: single natural-aspect photo (handled specially, height hint 280px)
/// - 2: [2] (1x2 equal)
/// - 3: [1, 2] (top 1 wide + bottom 2 equal)
/// - 4: [2, 2] (2x2)
/// - 5: [2, 3] (top 2 + bottom 3)
/// - 6: [3, 3] (3x2)
/// - 7: [2, 2, 3] (all rows full width)
/// - 8: [2, 3, 3] (all rows full width)
/// - 9+: [3, 3, 3] (9 visible cells; cell index 8 displays `+overflow` badge)
pub fn compute_album_rows(total_images: usize) -> (Vec<AlbumRowSpec>, usize) {
    let visible = total_images.min(ALBUM_MAX_VISIBLE_TILES);
    let overflow = total_images.saturating_sub(ALBUM_MAX_VISIBLE_TILES);
    let rows = match visible {
        0 => vec![],
        1 => vec![AlbumRowSpec { start_idx: 0, cols: 1, row_height_px: 280.0 }],
        2 => vec![AlbumRowSpec { start_idx: 0, cols: 2, row_height_px: 200.0 }],
        3 => vec![
            AlbumRowSpec { start_idx: 0, cols: 1, row_height_px: 210.0 },
            AlbumRowSpec { start_idx: 1, cols: 2, row_height_px: 150.0 },
        ],
        4 => vec![
            AlbumRowSpec { start_idx: 0, cols: 2, row_height_px: 160.0 },
            AlbumRowSpec { start_idx: 2, cols: 2, row_height_px: 160.0 },
        ],
        5 => vec![
            AlbumRowSpec { start_idx: 0, cols: 2, row_height_px: 160.0 },
            AlbumRowSpec { start_idx: 2, cols: 3, row_height_px: 126.0 },
        ],
        6 => vec![
            AlbumRowSpec { start_idx: 0, cols: 3, row_height_px: 136.0 },
            AlbumRowSpec { start_idx: 3, cols: 3, row_height_px: 136.0 },
        ],
        7 => vec![
            AlbumRowSpec { start_idx: 0, cols: 2, row_height_px: 145.0 },
            AlbumRowSpec { start_idx: 2, cols: 2, row_height_px: 145.0 },
            AlbumRowSpec { start_idx: 4, cols: 3, row_height_px: 120.0 },
        ],
        8 => vec![
            AlbumRowSpec { start_idx: 0, cols: 2, row_height_px: 145.0 },
            AlbumRowSpec { start_idx: 2, cols: 3, row_height_px: 122.0 },
            AlbumRowSpec { start_idx: 5, cols: 3, row_height_px: 122.0 },
        ],
        _ => vec![
            AlbumRowSpec { start_idx: 0, cols: 3, row_height_px: 126.0 },
            AlbumRowSpec { start_idx: 3, cols: 3, row_height_px: 126.0 },
            AlbumRowSpec { start_idx: 6, cols: 3, row_height_px: 126.0 },
        ],
    };
    (rows, overflow)
}

/// Checks if a local file path looks like a previewable image by extension (fast UI hint before Core upload).
pub fn is_likely_image_path(path: &str) -> bool {
    let ext = Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "jxl" | "heic" | "heif" | "avif"
    )
}

/// Opens a native OS multi-select file picker dialog for any files (blocking — run on a background thread).
pub fn pick_any_files() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        #[cfg(feature = "dbus-notify")]
        if let Ok(res) = pick_files_portal(false, true) {
            return res;
        }

        if let Ok(out) = Command::new("zenity")
            .args([
                "--file-selection",
                "--multiple",
                "--separator=\n",
                "--title=Select Files",
            ])
            .output()
            && out.status.success()
        {
            let list: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
        if let Ok(out) = Command::new("kdialog")
            .args([
                "--getopenfilename",
                "--multiple",
                "--separate-output",
                ".",
                "* | All Files",
            ])
            .output()
            && out.status.success()
        {
            let list: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
        Vec::new()
    }

    #[cfg(target_os = "windows")]
    {
        win32_open_file_dialog(false, true)
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Vec::new()
    }
}

/// Opens a native OS "Save As" dialog and copies `src_path` to the chosen destination (blocking).
pub fn save_file_as_native(src_path: &str, suggested_name: &str) -> Option<String> {
    let src = Path::new(src_path.trim());
    if !src.is_file() {
        return None;
    }
    let clean_name = if suggested_name.trim().is_empty() {
        src.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.png")
            .to_string()
    } else {
        suggested_name.trim().to_string()
    };

    #[cfg(target_os = "linux")]
    {
        #[cfg(feature = "dbus-notify")]
        if let Ok(maybe_dest) = save_file_portal(&clean_name) {
            if let Some(target) = maybe_dest
                && std::fs::copy(src, &target).is_ok()
            {
                return Some(target);
            }
            return None;
        }
        let mut dest: Option<String> = None;
        if let Ok(out) = Command::new("zenity")
            .args([
                "--file-selection",
                "--save",
                "--confirm-overwrite",
                &format!("--filename={clean_name}"),
            ])
            .output()
            && out.status.success()
        {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                dest = Some(p);
            }
        }
        if dest.is_none()
            && let Ok(out) = Command::new("kdialog")
                .args(["--getsavefilename", &clean_name])
                .output()
            && out.status.success()
        {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                dest = Some(p);
            }
        }
        if let Some(target) = dest
            && std::fs::copy(src, &target).is_ok()
        {
            return Some(target);
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        let target = win32_save_file_dialog(&clean_name)?;
        if std::fs::copy(src, &target).is_ok() {
            return Some(target);
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = clean_name;
        None
    }
}

/// Opens a native OS single-file picker dialog for any file (blocking — run on a background thread).
pub fn pick_any_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        #[cfg(feature = "dbus-notify")]
        if let Ok(paths) = pick_files_portal(false, false) {
            return paths.into_iter().next();
        }
        pick_any_files().into_iter().next()
    }

    #[cfg(target_os = "windows")]
    {
        win32_open_file_dialog(false, false).into_iter().next()
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
struct ThreadDpiGuard {
    prev: windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
}

#[cfg(target_os = "windows")]
impl ThreadDpiGuard {
    fn enter_per_monitor_v2() -> Self {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
        };
        let prev = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self { prev }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ThreadDpiGuard {
    fn drop(&mut self) {
        use windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;
        if !self.prev.is_invalid() {
            let _ = unsafe { SetThreadDpiAwarenessContext(self.prev) };
        }
    }
}

#[cfg(target_os = "windows")]
fn win32_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn win32_open_file_dialog(images_only: bool, multiple: bool) -> Vec<String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
        FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::PCWSTR;

    let _dpi = ThreadDpiGuard::enter_per_monitor_v2();
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let should_uninit = com_hr.is_ok();

    let result = (|| -> windows::core::Result<Vec<String>> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
        let mut opts = unsafe { dialog.GetOptions()? };
        opts |= FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST;
        if multiple {
            opts |= FOS_ALLOWMULTISELECT;
        }
        unsafe { dialog.SetOptions(opts)? };

        if images_only {
            let img_name = win32_wide_null("Images");
            let img_spec = win32_wide_null("*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp;*.jxl;*.heic;*.heif;*.avif");
            let all_name = win32_wide_null("All Files");
            let all_spec = win32_wide_null("*.*");
            let filters = [
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(img_name.as_ptr()),
                    pszSpec: PCWSTR(img_spec.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(all_name.as_ptr()),
                    pszSpec: PCWSTR(all_spec.as_ptr()),
                },
            ];
            unsafe { dialog.SetFileTypes(&filters)? };
            unsafe { dialog.SetFileTypeIndex(1)? };
        }

        let owner: HWND = unsafe { GetForegroundWindow() };
        unsafe { dialog.Show(Some(owner))? };

        let mut paths = Vec::new();
        if multiple {
            let items = unsafe { dialog.GetResults()? };
            let count = unsafe { items.GetCount()? };
            for i in 0..count {
                let item = unsafe { items.GetItemAt(i)? };
                let pwstr = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
                if let Ok(s) = unsafe { pwstr.to_string() }
                    && !s.is_empty()
                {
                    paths.push(s);
                }
                unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
            }
        } else {
            let item = unsafe { dialog.GetResult()? };
            let pwstr = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
            if let Ok(s) = unsafe { pwstr.to_string() }
                && !s.is_empty()
            {
                paths.push(s);
            }
            unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
        }
        Ok(paths)
    })();

    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result.unwrap_or_default()
}

#[cfg(target_os = "windows")]
fn win32_save_file_dialog(suggested_name: &str) -> Option<String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FileSaveDialog,
        IFileSaveDialog, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::PCWSTR;

    let _dpi = ThreadDpiGuard::enter_per_monitor_v2();
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let should_uninit = com_hr.is_ok();

    let result = (|| -> windows::core::Result<Option<String>> {
        let dialog: IFileSaveDialog =
            unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)? };
        let mut opts = unsafe { dialog.GetOptions()? };
        opts |= FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST;
        unsafe { dialog.SetOptions(opts)? };

        let name_w = win32_wide_null(suggested_name);
        unsafe { dialog.SetFileName(PCWSTR(name_w.as_ptr()))? };

        let owner: HWND = unsafe { GetForegroundWindow() };
        unsafe { dialog.Show(Some(owner))? };

        let item = unsafe { dialog.GetResult()? };
        let pwstr = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
        let chosen = unsafe { pwstr.to_string() }.ok().filter(|s| !s.is_empty());
        unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
        Ok(chosen)
    })();

    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result.ok().flatten()
}

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn pick_files_portal(images_only: bool, multiple: bool) -> Result<Vec<String>, ()> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    let Ok(conn) = Connection::session() else {
        return Err(());
    };
    let Some(unique) = conn.unique_name().map(|u| u.as_str().to_string()) else {
        return Err(());
    };
    let sender_token = unique.trim_start_matches(':').replace('.', "_");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let handle_token = format!("wl_file_{}_{}", std::process::id(), ts & 0xffff_ffff);
    let req_path = format!("/org/freedesktop/portal/desktop/request/{sender_token}/{handle_token}");

    let Ok(req_proxy) = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        req_path.as_str(),
        "org.freedesktop.portal.Request",
    ) else {
        return Err(());
    };
    let Ok(mut responses) = req_proxy.receive_signal("Response") else {
        return Err(());
    };

    let Ok(chooser_proxy) = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.FileChooser",
    ) else {
        return Err(());
    };

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(handle_token.as_str()));
    options.insert("multiple", Value::from(multiple));
    let title = if images_only {
        let filters: Vec<(&str, Vec<(u32, &str)>)> = vec![(
            "Images",
            vec![
                (0u32, "*.png"),
                (0u32, "*.jpg"),
                (0u32, "*.jpeg"),
                (0u32, "*.webp"),
                (0u32, "*.gif"),
                (0u32, "*.bmp"),
                (0u32, "*.jxl"),
                (0u32, "*.heic"),
                (0u32, "*.heif"),
                (0u32, "*.avif"),
                (0u32, "*.PNG"),
                (0u32, "*.JPG"),
                (0u32, "*.JPEG"),
                (0u32, "*.WEBP"),
                (0u32, "*.GIF"),
                (1u32, "image/*"),
            ],
        )];
        options.insert("filters", Value::from(filters));
        "Select Image"
    } else if multiple {
        "Select Files"
    } else {
        "Select File"
    };

    let Ok(_returned_path): Result<OwnedObjectPath, _> =
        chooser_proxy.call("OpenFile", &("", title, options))
    else {
        return Err(());
    };

    let Some(sig) = responses.next() else {
        return Ok(Vec::new());
    };
    let Ok((response_code, results)): Result<(u32, HashMap<String, OwnedValue>), _> =
        sig.body().deserialize()
    else {
        return Ok(Vec::new());
    };
    if response_code != 0 {
        // User explicitly cancelled the native Wayland portal dialog — never fall back to zenity!
        return Ok(Vec::new());
    }
    let Some(uris_val) = results.get("uris") else {
        return Ok(Vec::new());
    };
    let Ok(uris): Result<Vec<String>, _> = uris_val.clone().try_into() else {
        return Ok(Vec::new());
    };
    Ok(uris.iter().filter_map(|u| decode_file_uri(u)).collect())
}

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn save_file_portal(suggested_name: &str) -> Result<Option<String>, ()> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    let conn = Connection::session().map_err(|_| ())?;
    let unique = conn.unique_name().ok_or(())?.as_str().to_string();
    let sender_token = unique.trim_start_matches(':').replace('.', "_");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let handle_token = format!("wl_save_{}_{}", std::process::id(), ts & 0xffff_ffff);
    let req_path = format!("/org/freedesktop/portal/desktop/request/{sender_token}/{handle_token}");

    let req_proxy = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        req_path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .map_err(|_| ())?;
    let mut responses = req_proxy.receive_signal("Response").map_err(|_| ())?;
    let chooser_proxy = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.FileChooser",
    )
    .map_err(|_| ())?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(handle_token.as_str()));
    options.insert("current_name", Value::from(suggested_name));
    let _returned_path: OwnedObjectPath = chooser_proxy
        .call("SaveFile", &("", "Save File", options))
        .map_err(|_| ())?;
    let Some(sig) = responses.next() else {
        return Ok(None);
    };
    let Ok((response_code, results)): Result<(u32, HashMap<String, OwnedValue>), _> =
        sig.body().deserialize()
    else {
        return Ok(None);
    };
    if response_code != 0 {
        return Ok(None);
    }
    let Some(uris_val) = results.get("uris") else {
        return Ok(None);
    };
    let Ok(uris): Result<Vec<String>, _> = uris_val.clone().try_into() else {
        return Ok(None);
    };
    Ok(uris.first().and_then(|u| decode_file_uri(u)))
}

pub fn decode_file_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))?;
    let mut out = Vec::with_capacity(rest.len());
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8(out).ok()?;
    if path.is_empty() { None } else { Some(path) }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Encodes raw pasted clipboard bitmap/image bytes into **JPEG XL Modular Lossless** (`effort = 3`,
/// `clip-<timestamp>.jxl`) inside WireLoom's local clipboard-images cache directory.
///
/// Only falls back to saving the raw extension if the input cannot be encoded (e.g. animated GIF).
/// NOTE: Never call this on existing local files picked/dropped/copied via URI/CF_HDROP — those
/// must pass through in their original format untouched.
pub fn save_clipboard_image_bytes(bytes: &[u8], ext: &str) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let clean_ext = match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        "gif" => "gif",
        "bmp" => "bmp",
        "jxl" => "jxl",
        _ => "png",
    };
    let dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("wireloom")
        .join("clipboard-images");
    std::fs::create_dir_all(&dir).ok()?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    // Keep animated GIF untouched if pasted as image/gif; otherwise encode lossless JXL.
    if clean_ext != "gif" {
        if let Ok(jxl_bytes) = wireloom_media::encode_clipboard_bytes_to_jxl_lossless(bytes) {
            let jxl_path = wireloom_media::clipboard_jxl_cache_path(&dir, ts);
            if std::fs::write(&jxl_path, &jxl_bytes).is_ok() {
                return Some(jxl_path.to_string_lossy().into_owned());
            }
        }
    }

    let path: PathBuf = dir.join(format!("clip-{ts}.{clean_ext}"));
    std::fs::write(&path, bytes).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// If clipboard text is a local image path or `file://` URI pointing to an existing image file, returns that path.
pub fn extract_image_path_from_text(text: &str) -> Option<String> {
    let candidate = extract_file_path_from_text(text)?;
    let p = Path::new(&candidate);
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "jxl" | "heic" | "heif" | "avif"
    ) {
        Some(candidate)
    } else {
        None
    }
}

/// Extracts ALL existing local file paths from newline-separated `file://` URIs or file paths.
pub fn extract_file_paths_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim().trim_matches('"').trim_matches('\'');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidate = if line.starts_with("file://") {
            match decode_file_uri(line) {
                Some(p) => p,
                None => continue,
            }
        } else {
            line.to_string()
        };
        if Path::new(&candidate).is_file() && !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
}

/// If clipboard text is ANY existing local file path or `file://` URI, returns that local path.
pub fn extract_file_path_from_text(text: &str) -> Option<String> {
    extract_file_paths_from_text(text).into_iter().next()
}

/// Checks if the system clipboard currently holds a local file URI (`CF_HDROP` / `text/uri-list`)
/// or raw clipboard image bitmap (Wayland `wl-paste` / Windows Forms).
///
/// - Existing local files copied from a file manager are returned **as-is** (zero re-encoding).
/// - Raw clipboard bitmap/screenshot data is encoded into **JXL Lossless** (`clip-<ts>.jxl`).
pub fn read_clipboard_image_to_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(types_out) = Command::new("wl-paste").arg("--list-types").output()
            && types_out.status.success()
        {
            let types = String::from_utf8_lossy(&types_out.stdout);
            // 1. Existing local files copied from file manager -> pass through untouched!
            if types.lines().any(|l| l.trim() == "text/uri-list")
                && let Ok(uri_out) = Command::new("wl-paste")
                    .args(["--no-newline", "--type", "text/uri-list"])
                    .output()
                && uri_out.status.success()
            {
                let text = String::from_utf8_lossy(&uri_out.stdout);
                if let Some(p) = extract_file_path_from_text(&text) {
                    return Some(p);
                }
            }
            // 2. Raw clipboard bitmap/image stream -> encode as JXL Lossless!
            let picked = if types.lines().any(|l| l.trim() == "image/jxl") {
                Some(("image/jxl", "jxl"))
            } else if types.lines().any(|l| l.trim() == "image/png") {
                Some(("image/png", "png"))
            } else if types.lines().any(|l| l.trim() == "image/bmp") {
                Some(("image/bmp", "bmp"))
            } else if types.lines().any(|l| l.trim() == "image/webp") {
                Some(("image/webp", "webp"))
            } else if types.lines().any(|l| l.trim() == "image/jpeg") {
                Some(("image/jpeg", "jpg"))
            } else if types.lines().any(|l| l.trim() == "image/gif") {
                Some(("image/gif", "gif"))
            } else {
                None
            };
            if let Some((mime, ext)) = picked
                && let Ok(img_out) = Command::new("wl-paste")
                    .args(["--no-newline", "--type", mime])
                    .output()
                && img_out.status.success()
                && !img_out.stdout.is_empty()
            {
                return save_clipboard_image_bytes(&img_out.stdout, ext);
            }
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let dir = dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("wireloom")
            .join("clipboard-images");
        std::fs::create_dir_all(&dir).ok()?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp_png = dir.join(format!("clip-raw-{ts}.png"));
        let dest_str = tmp_png.to_string_lossy().replace('\'', "''");
        // Check CF_HDROP (FileDropList) FIRST so copied local files stay untouched in original format!
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; \
             if ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {{ \
               $f = [System.Windows.Forms.Clipboard]::GetFileDropList(); \
               if ($f.Count -gt 0) {{ Write-Output ('FILE:' + $f[0]) }} \
             }} elseif ([System.Windows.Forms.Clipboard]::ContainsImage()) {{ \
               $img = [System.Windows.Forms.Clipboard]::GetImage(); \
               $img.Save('{dest_str}', [System.Drawing.Imaging.ImageFormat]::Png); \
               Write-Output 'IMG' \
             }}"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some(fp) = s.strip_prefix("FILE:") {
                let fp = fp.trim();
                if Path::new(fp).is_file() {
                    return Some(fp.to_string());
                }
            }
            if s == "IMG" && tmp_png.is_file() {
                let raw = std::fs::read(&tmp_png).ok();
                let _ = std::fs::remove_file(&tmp_png);
                if let Some(bytes) = raw {
                    return save_clipboard_image_bytes(&bytes, "png");
                }
            }
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Opens a local image or file using the native OS default viewer.
pub fn open_file_native(path: &str) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(trimmed).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(trimmed).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .creation_flags(0x0800_0000)
            .spawn();
    }
}

/// Opens an HTTP/HTTPS URL in the user's native default web browser.
pub fn open_url_native(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return;
    }
    open_file_native(trimmed);
}

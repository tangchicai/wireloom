use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Opens a native OS image file picker dialog (blocking — run on a background thread).
/// On Linux Wayland, prefers the desktop-agnostic `org.freedesktop.portal.FileChooser` D-Bus
/// portal (works on GNOME, KDE, Hyprland, Sway without requiring `zenity` or `kdialog`),
/// with `zenity` and `kdialog` as fallbacks.
pub fn pick_image_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        #[cfg(feature = "dbus-notify")]
        if let Some(p) = pick_image_file_portal() {
            return Some(p);
        }

        // Fallbacks when xdg-desktop-portal is unavailable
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
        use std::os::windows::process::CommandExt;
        let script = concat!(
            "Add-Type -AssemblyName System.Windows.Forms;",
            "$d = New-Object System.Windows.Forms.OpenFileDialog;",
            "$d.Filter = 'Images|*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp;*.jxl;*.heic;*.heif;*.avif|All Files|*.*';",
            "if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .creation_flags(0x0800_0000)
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
        {
            let res = pick_files_portal(false, true);
            if !res.is_empty() {
                return res;
            }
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
        use std::os::windows::process::CommandExt;
        let script = concat!(
            "Add-Type -AssemblyName System.Windows.Forms;",
            "$d = New-Object System.Windows.Forms.OpenFileDialog;",
            "$d.Multiselect = $true;",
            "$d.Filter = 'All Files|*.*';",
            "if ($d.ShowDialog() -eq 'OK') { $d.FileNames | ForEach-Object { Write-Output $_ } }"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .creation_flags(0x0800_0000)
            .output()
            && out.status.success()
        {
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
        }
        Vec::new()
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
        let mut dest: Option<String> = save_file_portal(&clean_name);
        #[cfg(not(feature = "dbus-notify"))]
        let mut dest: Option<String> = None;
        if dest.is_none()
            && let Ok(out) = Command::new("zenity")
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
        use std::os::windows::process::CommandExt;
        let esc = clean_name.replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $d = New-Object System.Windows.Forms.SaveFileDialog; \
             $d.FileName = '{esc}'; \
             $d.Filter = 'All Files|*.*'; \
             if ($d.ShowDialog() -eq 'OK') {{ Write-Output $d.FileName }}"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output()
            && out.status.success()
        {
            let target = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !target.is_empty() && std::fs::copy(src, &target).is_ok() {
                return Some(target);
            }
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = clean_name;
        None
    }
}

/// Opens a native OS file picker dialog for any file (blocking — run on a background thread).
pub fn pick_any_file() -> Option<String> {
    pick_any_files().into_iter().next()
}

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn pick_image_file_portal() -> Option<String> {
    pick_files_portal(true, false).into_iter().next()
}

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn pick_files_portal(images_only: bool, multiple: bool) -> Vec<String> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    let Ok(conn) = Connection::session() else {
        return Vec::new();
    };
    let Some(unique) = conn.unique_name().map(|u| u.as_str().to_string()) else {
        return Vec::new();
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
        return Vec::new();
    };
    let Ok(mut responses) = req_proxy.receive_signal("Response") else {
        return Vec::new();
    };

    let Ok(chooser_proxy) = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.FileChooser",
    ) else {
        return Vec::new();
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
        return Vec::new();
    };

    let Some(sig) = responses.next() else {
        return Vec::new();
    };
    let Ok((response_code, results)): Result<(u32, HashMap<String, OwnedValue>), _> =
        sig.body().deserialize()
    else {
        return Vec::new();
    };
    if response_code != 0 {
        return Vec::new();
    }
    let Some(uris_val) = results.get("uris") else {
        return Vec::new();
    };
    let Ok(uris): Result<Vec<String>, _> = uris_val.clone().try_into() else {
        return Vec::new();
    };
    uris.iter().filter_map(|u| decode_file_uri(u)).collect()
}

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn save_file_portal(suggested_name: &str) -> Option<String> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    let conn = Connection::session().ok()?;
    let unique = conn.unique_name()?.as_str().to_string();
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
    .ok()?;
    let mut responses = req_proxy.receive_signal("Response").ok()?;
    let chooser_proxy = Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.FileChooser",
    )
    .ok()?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(handle_token.as_str()));
    options.insert("current_name", Value::from(suggested_name));
    let _returned_path: OwnedObjectPath = chooser_proxy
        .call("SaveFile", &("", "Save File", options))
        .ok()?;
    let sig = responses.next()?;
    let (response_code, results): (u32, HashMap<String, OwnedValue>) =
        sig.body().deserialize().ok()?;
    if response_code != 0 {
        return None;
    }
    let uris_val = results.get("uris")?;
    let uris: Vec<String> = uris_val.clone().try_into().ok()?;
    decode_file_uri(uris.first()?)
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

/// Saves raw pasted image bytes into WireLoom's local clipboard-images cache directory.
pub fn save_clipboard_image_bytes(bytes: &[u8], ext: &str) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let clean_ext = match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        "gif" => "gif",
        "bmp" => "bmp",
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

/// Checks if the system clipboard currently holds an image or file URI (Wayland `wl-paste` / Windows Forms)
/// and returns a local file path ready to attach via Core.
pub fn read_clipboard_image_to_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(types_out) = Command::new("wl-paste").arg("--list-types").output()
            && types_out.status.success()
        {
            let types = String::from_utf8_lossy(&types_out.stdout);
            let picked = if types.lines().any(|l| l.trim() == "image/png") {
                Some(("image/png", "png"))
            } else if types.lines().any(|l| l.trim() == "image/jpeg") {
                Some(("image/jpeg", "jpg"))
            } else if types.lines().any(|l| l.trim() == "image/webp") {
                Some(("image/webp", "webp"))
            } else if types.lines().any(|l| l.trim() == "image/jxl") {
                Some(("image/jxl", "jxl"))
            } else if types.lines().any(|l| l.trim() == "image/heic") {
                Some(("image/heic", "heic"))
            } else if types.lines().any(|l| l.trim() == "image/bmp") {
                Some(("image/bmp", "bmp"))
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
        let dest = dir.join(format!("clip-{ts}.png"));
        let dest_str = dest.to_string_lossy().replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; \
             if ([System.Windows.Forms.Clipboard]::ContainsImage()) {{ \
               $img = [System.Windows.Forms.Clipboard]::GetImage(); \
               $img.Save('{dest_str}', [System.Drawing.Imaging.ImageFormat]::Png); \
               Write-Output 'IMG' \
             }} elseif ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {{ \
               $f = [System.Windows.Forms.Clipboard]::GetFileDropList(); \
               if ($f.Count -gt 0) {{ Write-Output ('FILE:' + $f[0]) }} \
             }}"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s == "IMG" && dest.is_file() {
                return Some(dest.to_string_lossy().into_owned());
            }
            if let Some(fp) = s.strip_prefix("FILE:") {
                let fp = fp.trim();
                if Path::new(fp).is_file() {
                    return Some(fp.to_string());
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

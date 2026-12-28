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

/// Opens a native OS file picker dialog for any file (blocking — run on a background thread).
pub fn pick_any_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        #[cfg(feature = "dbus-notify")]
        if let Some(p) = pick_file_portal(false) {
            return Some(p);
        }

        if let Ok(out) = Command::new("zenity")
            .args(["--file-selection", "--title=Select File"])
            .output()
            && out.status.success()
        {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
        if let Ok(out) = Command::new("kdialog")
            .args(["--getopenfilename", ".", "* | All Files"])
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
            "$d.Filter = 'All Files|*.*';",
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

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn pick_image_file_portal() -> Option<String> {
    pick_file_portal(true)
}

#[cfg(all(target_os = "linux", feature = "dbus-notify"))]
fn pick_file_portal(images_only: bool) -> Option<String> {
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
    let handle_token = format!("wl_file_{}_{}", std::process::id(), ts & 0xffff_ffff);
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
    options.insert("multiple", Value::from(false));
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
    } else {
        "Select File"
    };

    let _returned_path: OwnedObjectPath = chooser_proxy
        .call("OpenFile", &("", title, options))
        .ok()?;

    let sig = responses.next()?;
    let (response_code, results): (u32, HashMap<String, OwnedValue>) =
        sig.body().deserialize().ok()?;
    if response_code != 0 {
        return None;
    }
    let uris_val = results.get("uris")?;
    let uris: Vec<String> = uris_val.clone().try_into().ok()?;
    let first = uris.first()?;
    decode_file_uri(first)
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

/// If clipboard text is ANY existing local file path or `file://` URI, returns that local path.
pub fn extract_file_path_from_text(text: &str) -> Option<String> {
    let first_line = text.lines().next()?.trim().trim_matches('"').trim_matches('\'');
    if first_line.is_empty() {
        return None;
    }
    let candidate = if first_line.starts_with("file://") {
        decode_file_uri(first_line)?
    } else {
        first_line.to_string()
    };
    let p = Path::new(&candidate);
    if p.is_file() { Some(candidate) } else { None }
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

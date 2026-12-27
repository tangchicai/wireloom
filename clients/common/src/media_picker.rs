use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Opens a native OS image file picker dialog (blocking — run on a background thread).
/// Uses zero extra crate dependencies so offline builds stay lean.
pub fn pick_image_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        // Try zenity (GNOME / GTK) first, then kdialog (KDE / Qt).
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
        let script = concat!(
            "Add-Type -AssemblyName System.Windows.Forms;",
            "$d = New-Object System.Windows.Forms.OpenFileDialog;",
            "$d.Filter = 'Images|*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp';",
            "if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }"
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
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

/// Checks if the system clipboard currently holds an image (Wayland `wl-paste` / Windows clipboard)
/// and writes it to a temporary PNG file in WireLoom's cache directory.
pub fn read_clipboard_image_to_file() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let types_out = Command::new("wl-paste").arg("--list-types").output().ok()?;
        if !types_out.status.success() {
            return None;
        }
        let types = String::from_utf8_lossy(&types_out.stdout);
        let (mime, ext) = if types.lines().any(|l| l.trim() == "image/png") {
            ("image/png", "png")
        } else if types.lines().any(|l| l.trim() == "image/jpeg") {
            ("image/jpeg", "jpg")
        } else if types.lines().any(|l| l.trim() == "image/webp") {
            ("image/webp", "webp")
        } else {
            return None;
        };
        let img_out = Command::new("wl-paste")
            .args(["--no-newline", "--type", mime])
            .output()
            .ok()?;
        if !img_out.status.success() || img_out.stdout.is_empty() {
            return None;
        }
        let dir = dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("wireloom")
            .join("clipboard-images");
        std::fs::create_dir_all(&dir).ok()?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path: PathBuf = dir.join(format!("clip-{ts}.{ext}"));
        std::fs::write(&path, &img_out.stdout).ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    #[cfg(not(target_os = "linux"))]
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
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .spawn();
    }
}

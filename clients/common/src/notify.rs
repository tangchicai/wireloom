use std::sync::mpsc;

/// Native-only OS notification dispatcher.
/// - Linux Wayland (`dbus-notify` feature): calls `org.freedesktop.Notifications.Notify` directly
///   over a persistent Session D-Bus connection via `zbus`, with native `notify-send` / `gdbus`
///   fallback to the same Freedesktop daemon if D-Bus initialization ever fails.
/// - Windows: registers the app's AUMID in HKCU and dispatches native WinRT `ToastNotificationManager` toasts.
/// - Strictly NEVER spawns custom popup windows or plays audio manually outside the OS API.
/// - Uses a single lazy blocking worker thread (0 wakeups/sec when idle).
#[derive(Clone)]
pub struct OsNotifier {
    tx: mpsc::Sender<NotifyItem>,
    desktop_entry: String,
}

struct NotifyItem {
    app_name: String,
    desktop_entry: String,
    title: String,
    body: String,
}

impl OsNotifier {
    pub fn new(desktop_entry: impl Into<String>) -> Self {
        let desktop = desktop_entry.into();
        let (tx, rx) = mpsc::channel::<NotifyItem>();
        let _ = std::thread::Builder::new()
            .name("wl-os-notify".into())
            .spawn(move || {
                #[cfg(windows)]
                {
                    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                }
                #[cfg(all(unix, feature = "dbus-notify"))]
                let mut dbus_conn: Option<zbus::blocking::Connection> = None;

                // Blocks on OS futex/condvar with 0 wakeups/sec while idle.
                while let Ok(item) = rx.recv() {
                    #[cfg(all(unix, feature = "dbus-notify"))]
                    {
                        dispatch_native_notification_dbus(
                            &mut dbus_conn,
                            &item.app_name,
                            &item.desktop_entry,
                            &item.title,
                            &item.body,
                        );
                    }
                    #[cfg(all(unix, not(feature = "dbus-notify")))]
                    {
                        dispatch_native_notification_cli(
                            &item.app_name,
                            &item.desktop_entry,
                            &item.title,
                            &item.body,
                        );
                    }
                    #[cfg(windows)]
                    {
                        dispatch_native_notification_windows(
                            &item.app_name,
                            &item.desktop_entry,
                            &item.title,
                            &item.body,
                        );
                    }
                }
            });
        Self {
            tx,
            desktop_entry: desktop,
        }
    }

    pub fn notify_message(&self, sender: &str, channel_id: &str, body: &str) {
        let mut preview = truncate_preview(body, 160);
        if preview.is_empty() {
            preview = "[Image]".to_string();
        }
        let title = format!("{sender} · #{channel_id}");
        let _ = self.tx.send(NotifyItem {
            app_name: "WireLoom".to_string(),
            desktop_entry: self.desktop_entry.clone(),
            title,
            body: preview,
        });
    }
}

impl Default for OsNotifier {
    fn default() -> Self {
        Self::new("org.wireloom.desktop")
    }
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let single_line = s.replace('\r', "").replace('\n', " ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(all(unix, feature = "dbus-notify"))]
fn dispatch_native_notification_dbus(
    cached_conn: &mut Option<zbus::blocking::Connection>,
    app_name: &str,
    desktop_entry: &str,
    title: &str,
    body: &str,
) {
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    if cached_conn.is_none() {
        *cached_conn = zbus::blocking::Connection::session().ok();
    }
    if let Some(conn) = cached_conn.as_ref() {
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        hints.insert("category", Value::from("im.received"));
        hints.insert("desktop-entry", Value::from(desktop_entry));
        hints.insert("urgency", Value::from(1u8));
        let actions: Vec<&str> = Vec::new();
        let res = conn.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                app_name,
                0u32,         // replaces_id
                "wireloom",   // app_icon
                title,        // summary
                body,         // body
                actions,      // actions
                hints,        // hints (OS handles sound & Do Not Disturb natively)
                5000i32,      // expire_timeout ms
            ),
        );
        if res.is_ok() {
            return;
        }
        // Connection might have closed; drop cached handle so next attempt reconnects.
        *cached_conn = None;
    }

    // Native Freedesktop fallback via notify-send / gdbus if zbus session connection failed.
    dispatch_native_notification_cli(app_name, desktop_entry, title, body);
}

#[cfg(unix)]
fn dispatch_native_notification_cli(app_name: &str, desktop_entry: &str, title: &str, body: &str) {
    use std::process::{Command, Stdio};

    let status = Command::new("notify-send")
        .args([
            &format!("--app-name={app_name}"),
            "--icon=wireloom",
            "--category=im.received",
            &format!("--hint=string:desktop-entry:{desktop_entry}"),
            "--expire-time=5000",
            "--",
            title,
            body,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if matches!(status, Ok(s) if s.success()) {
        return;
    }

    fn gv_quote(s: &str) -> String {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('\'');
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '\'' => out.push_str("\\'"),
                _ => out.push(ch),
            }
        }
        out.push('\'');
        out
    }

    let hints = format!(
        "@a{{sv}} {{'category': <'im.received'>, 'desktop-entry': <{}>, 'urgency': <byte 1>}}",
        gv_quote(desktop_entry)
    );
    let _ = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            &gv_quote(app_name),
            "uint32 0",
            "'wireloom'",
            &gv_quote(title),
            &gv_quote(body),
            "@as []",
            &hints,
            "int32 5000",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn ensure_windows_aumid_registered(app_id: &str) {
    use std::sync::Once;
    static REG: Once = Once::new();
    REG.call_once(|| {
        let key_path = format!("HKCU\\Software\\Classes\\AppUserModelId\\{app_id}");
        let _ = std::process::Command::new("reg")
            .args(["add", &key_path, "/v", "DisplayName", "/t", "REG_SZ", "/d", "WireLoom", "/f"])
            .status();
    });
}

#[cfg(windows)]
fn dispatch_native_notification_windows(
    _app_name: &str,
    desktop_entry: &str,
    title: &str,
    body: &str,
) {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    ensure_windows_aumid_registered(desktop_entry);

    fn xml_escape(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                _ => out.push(c),
            }
        }
        out
    }

    let xml = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        xml_escape(title),
        xml_escape(body)
    );
    let Ok(doc) = XmlDocument::new() else {
        return;
    };
    if doc.LoadXml(&HSTRING::from(xml)).is_err() {
        return;
    }
    let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
        return;
    };
    let app_id = HSTRING::from(desktop_entry);
    if let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&app_id) {
        let _ = notifier.Show(&toast);
    }
}

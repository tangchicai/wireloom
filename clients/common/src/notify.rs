use std::sync::mpsc;

/// Native-only OS notification dispatcher.
/// - Linux Wayland (`dbus-notify` feature): calls `org.freedesktop.Notifications.Notify` directly
///   over Session D-Bus via `zbus`.
/// - Windows: dispatches native WinRT `ToastNotificationManager` toasts.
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
        let _desktop = desktop_entry.into();
        let (tx, rx) = mpsc::channel::<NotifyItem>();
        let _ = std::thread::Builder::new()
            .name("wl-os-notify".into())
            .spawn(move || {
                #[cfg(windows)]
                {
                    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                }
                // Blocks on OS futex/condvar with 0 wakeups/sec while idle.
                while let Ok(item) = rx.recv() {
                    dispatch_native_notification(
                        &item.app_name,
                        &item.desktop_entry,
                        &item.title,
                        &item.body,
                    );
                }
            });
        Self {
            tx,
            desktop_entry: _desktop,
        }
    }

    pub fn notify_message(&self, sender: &str, channel_id: &str, body: &str) {
        let preview = truncate_preview(body, 160);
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
fn dispatch_native_notification(app_name: &str, desktop_entry: &str, title: &str, body: &str) {
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    let Ok(conn) = zbus::blocking::Connection::session() else {
        return;
    };
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("category", Value::from("im.received"));
    hints.insert("desktop-entry", Value::from(desktop_entry));
    let actions: Vec<&str> = Vec::new();
    let _ = conn.call_method(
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
}

#[cfg(all(unix, not(feature = "dbus-notify")))]
fn dispatch_native_notification(_app_name: &str, _desktop_entry: &str, _title: &str, _body: &str) {
    // GTK4 head uses native `gio::Notification` directly on the Application object.
}

#[cfg(windows)]
fn dispatch_native_notification(_app_name: &str, desktop_entry: &str, title: &str, body: &str) {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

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

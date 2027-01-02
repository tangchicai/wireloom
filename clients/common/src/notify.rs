use std::collections::HashMap;
use std::sync::mpsc;

/// Native-only OS notification dispatcher with per-channel read-dismissal tracking.
/// - Linux Wayland (`dbus-notify` feature): calls `org.freedesktop.Notifications.Notify` directly
///   over a persistent Session D-Bus connection via `zbus`, records returned `u32` notification IDs
///   per channel, and closes them via `CloseNotification(id)` when the user reads messages.
/// - Windows: registers the app's AUMID in HKCU, dispatches native WinRT `ToastNotificationManager`
///   toasts tagged by channel `Group`, and clears them via `History.RemoveGroup(channel)` when read.
/// - Strictly NEVER spawns custom popup windows or plays audio manually outside the OS API.
/// - Uses a single lazy blocking worker thread (0 wakeups/sec when idle).
#[derive(Clone)]
pub struct OsNotifier {
    tx: mpsc::Sender<NotifyCmd>,
    desktop_entry: String,
}

enum NotifyCmd {
    Show {
        app_name: String,
        desktop_entry: String,
        channel_id: String,
        title: String,
        body: String,
    },
    DismissChannel {
        desktop_entry: String,
        channel_id: String,
    },
    DismissAll {
        desktop_entry: String,
    },
}

impl OsNotifier {
    pub fn new(desktop_entry: impl Into<String>) -> Self {
        let desktop = desktop_entry.into();
        let (tx, rx) = mpsc::channel::<NotifyCmd>();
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
                #[cfg(unix)]
                let mut active_ids: HashMap<String, Vec<u32>> = HashMap::new();

                // Blocks on OS futex/condvar with 0 wakeups/sec while idle.
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        NotifyCmd::Show {
                            app_name,
                            desktop_entry,
                            channel_id,
                            title,
                            body,
                        } => {
                            #[cfg(all(unix, feature = "dbus-notify"))]
                            {
                                if let Some(id) = dispatch_native_notification_dbus(
                                    &mut dbus_conn,
                                    &app_name,
                                    &desktop_entry,
                                    &title,
                                    &body,
                                ) && id > 0
                                {
                                    let list = active_ids.entry(channel_id).or_default();
                                    list.push(id);
                                    if list.len() > 32 {
                                        list.drain(0..list.len() - 32);
                                    }
                                }
                            }
                            #[cfg(all(unix, not(feature = "dbus-notify")))]
                            {
                                if let Some(id) = dispatch_native_notification_cli(
                                    &app_name,
                                    &desktop_entry,
                                    &title,
                                    &body,
                                ) && id > 0
                                {
                                    let list = active_ids.entry(channel_id).or_default();
                                    list.push(id);
                                    if list.len() > 32 {
                                        list.drain(0..list.len() - 32);
                                    }
                                }
                            }
                            #[cfg(windows)]
                            {
                                dispatch_native_notification_windows(
                                    &app_name,
                                    &desktop_entry,
                                    &channel_id,
                                    &title,
                                    &body,
                                );
                            }
                        }
                        NotifyCmd::DismissChannel {
                            desktop_entry,
                            channel_id,
                        } => {
                            #[cfg(all(unix, feature = "dbus-notify"))]
                            {
                                let _ = &desktop_entry;
                                if let Some(ids) = active_ids.remove(&channel_id) {
                                    close_notifications_dbus(&mut dbus_conn, &ids);
                                }
                            }
                            #[cfg(all(unix, not(feature = "dbus-notify")))]
                            {
                                let _ = &desktop_entry;
                                if let Some(ids) = active_ids.remove(&channel_id) {
                                    close_notifications_cli(&ids);
                                }
                            }
                            #[cfg(windows)]
                            {
                                dismiss_notifications_windows(&desktop_entry, Some(&channel_id));
                            }
                        }
                        NotifyCmd::DismissAll { desktop_entry } => {
                            #[cfg(all(unix, feature = "dbus-notify"))]
                            {
                                let _ = &desktop_entry;
                                let all: Vec<u32> =
                                    active_ids.drain().flat_map(|(_, v)| v).collect();
                                if !all.is_empty() {
                                    close_notifications_dbus(&mut dbus_conn, &all);
                                }
                            }
                            #[cfg(all(unix, not(feature = "dbus-notify")))]
                            {
                                let _ = &desktop_entry;
                                let all: Vec<u32> =
                                    active_ids.drain().flat_map(|(_, v)| v).collect();
                                if !all.is_empty() {
                                    close_notifications_cli(&all);
                                }
                            }
                            #[cfg(windows)]
                            {
                                dismiss_notifications_windows(&desktop_entry, None);
                            }
                        }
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
        let _ = self.tx.send(NotifyCmd::Show {
            app_name: "WireLoom".to_string(),
            desktop_entry: self.desktop_entry.clone(),
            channel_id: channel_id.to_string(),
            title,
            body: preview,
        });
    }

    /// Withdraws all active OS notifications previously emitted for `channel_id` once the user reads it.
    pub fn dismiss_channel(&self, channel_id: &str) {
        if channel_id.is_empty() {
            return;
        }
        let _ = self.tx.send(NotifyCmd::DismissChannel {
            desktop_entry: self.desktop_entry.clone(),
            channel_id: channel_id.to_string(),
        });
    }

    /// Withdraws all active OS notifications emitted by this WireLoom client.
    pub fn dismiss_all(&self) {
        let _ = self.tx.send(NotifyCmd::DismissAll {
            desktop_entry: self.desktop_entry.clone(),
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
) -> Option<u32> {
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
        if let Ok(reply) = res {
            let id: u32 = reply.body().deserialize().unwrap_or(0);
            return Some(id);
        }
        // Connection might have closed; drop cached handle so next attempt reconnects.
        *cached_conn = None;
    }

    // Native Freedesktop fallback via notify-send / gdbus if zbus session connection failed.
    dispatch_native_notification_cli(app_name, desktop_entry, title, body)
}

#[cfg(all(unix, feature = "dbus-notify"))]
fn close_notifications_dbus(
    cached_conn: &mut Option<zbus::blocking::Connection>,
    ids: &[u32],
) {
    if ids.is_empty() {
        return;
    }
    if cached_conn.is_none() {
        *cached_conn = zbus::blocking::Connection::session().ok();
    }
    if let Some(conn) = cached_conn.as_ref() {
        let mut ok = true;
        for &id in ids {
            if conn
                .call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "CloseNotification",
                    &(id,),
                )
                .is_err()
            {
                ok = false;
            }
        }
        if ok {
            return;
        }
        *cached_conn = None;
    }
    close_notifications_cli(ids);
}

#[cfg(unix)]
fn close_notifications_cli(ids: &[u32]) {
    use std::process::{Command, Stdio};
    for &id in ids {
        let _ = Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.Notifications",
                "--object-path",
                "/org/freedesktop/Notifications",
                "--method",
                "org.freedesktop.Notifications.CloseNotification",
                &format!("uint32 {id}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(unix)]
fn dispatch_native_notification_cli(
    app_name: &str,
    desktop_entry: &str,
    title: &str,
    body: &str,
) -> Option<u32> {
    use std::process::{Command, Stdio};

    if let Ok(out) = Command::new("notify-send")
        .args([
            "--print-id",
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
        .stderr(Stdio::null())
        .output()
        && out.status.success()
    {
        let id = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<u32>()
            .unwrap_or(0);
        return Some(id);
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
    if let Ok(out) = Command::new("gdbus")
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
        .stderr(Stdio::null())
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout);
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        return digits.parse::<u32>().ok();
    }
    None
}

#[cfg(windows)]
fn ensure_windows_aumid_registered(app_id: &str) {
    use std::sync::Once;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use windows::core::HSTRING;

    static REG: Once = Once::new();
    REG.call_once(|| {
        let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(app_id)) };
        let key_path = format!("HKCU\\Software\\Classes\\AppUserModelId\\{app_id}");
        let _ = std::process::Command::new("reg")
            .args([
                "add",
                &key_path,
                "/v",
                "DisplayName",
                "/t",
                "REG_SZ",
                "/d",
                "WireLoom",
                "/f",
            ])
            .status();
    });
}

#[cfg(windows)]
fn sanitize_win_group(channel_id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in channel_id.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Always <= 16 ASCII chars so Windows 10/11 WinRT Toast `Group` never fails validation,
    // and Unicode / long channel IDs never collide.
    format!("wl{:012x}", hash & 0x0000_ffff_ffff_ffff)
}

#[cfg(windows)]
fn next_win_toast_tag() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("m{n:x}")
}

#[cfg(windows)]
fn dispatch_native_notification_windows(
    _app_name: &str,
    desktop_entry: &str,
    channel_id: &str,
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
    let _ = toast.SetGroup(&HSTRING::from(sanitize_win_group(channel_id)));
    let _ = toast.SetTag(&HSTRING::from(next_win_toast_tag()));
    let app_id = HSTRING::from(desktop_entry);
    if let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&app_id) {
        let _ = notifier.Show(&toast);
    }
}

#[cfg(windows)]
fn dismiss_notifications_windows(desktop_entry: &str, channel_id: Option<&str>) {
    use windows::UI::Notifications::ToastNotificationManager;
    use windows::core::HSTRING;

    ensure_windows_aumid_registered(desktop_entry);
    let app_id = HSTRING::from(desktop_entry);
    if let Ok(history) = ToastNotificationManager::History() {
        match channel_id {
            Some(ch) => {
                let grp = HSTRING::from(sanitize_win_group(ch));
                let _ = history.RemoveGroupWithId(&grp, &app_id);
            }
            None => {
                let _ = history.ClearWithId(&app_id);
            }
        }
    }
}

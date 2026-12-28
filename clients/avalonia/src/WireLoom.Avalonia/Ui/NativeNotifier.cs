using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;

namespace WireLoom.Avalonia.Ui;

/// <summary>
/// Strictly native OS notification publisher with per-channel read-dismissal tracking.
/// - Linux Wayland: Freedesktop `org.freedesktop.Notifications.Notify` / `CloseNotification`
///   via D-Bus (`gdbus`, fallback `notify-send --print-id`).
/// - Windows: Native Win32 Shell notification (`Shell_NotifyIconW` with valid application icon
///   and NOTIFYICON_VERSION_4) with balloon clear on read.
/// - macOS: Native Notification Center via `osascript`.
/// Never displays custom popups and never plays custom sounds outside the OS notification API.
/// </summary>
public static partial class NativeNotifier
{
    private static readonly object WinLock = new();
    private static nint _winNotifyHwnd;
    private static bool _winIconCreated;
    private static readonly ConcurrentDictionary<string, ConcurrentQueue<uint>> ActiveLinuxIds = new(StringComparer.Ordinal);

    public static void Notify(string channelId, string title, string body)
    {
        string cleanTitle = TrimSummary(title, 96);
        string cleanBody = TrimSummary(body, 220);
        if (string.IsNullOrEmpty(cleanBody)) cleanBody = "[Image]";
        string ch = string.IsNullOrEmpty(channelId) ? "general" : channelId;

        if (OperatingSystem.IsLinux())
        {
            _ = Task.Run(() => NotifyLinuxFreedesktop(ch, cleanTitle, cleanBody));
        }
        else if (OperatingSystem.IsWindows())
        {
            _ = Task.Run(() => NotifyWindowsShell(cleanTitle, cleanBody));
        }
        else if (OperatingSystem.IsMacOS())
        {
            _ = Task.Run(() => NotifyMacOs(cleanTitle, cleanBody));
        }
    }

    public static void Notify(string title, string body) => Notify("general", title, body);

    /// <summary>
    /// Withdraws previously shown OS notifications for `channelId` once the user reads them.
    /// </summary>
    public static void DismissChannel(string channelId)
    {
        if (string.IsNullOrEmpty(channelId)) return;

        if (OperatingSystem.IsLinux())
        {
            if (ActiveLinuxIds.TryRemove(channelId, out ConcurrentQueue<uint>? q) && !q.IsEmpty)
            {
                uint[] ids = q.ToArray();
                _ = Task.Run(() => CloseLinuxNotifications(ids));
            }
        }
        else if (OperatingSystem.IsWindows())
        {
            _ = Task.Run(ClearWindowsNotification);
        }
    }

    public static void DismissAll()
    {
        if (OperatingSystem.IsLinux())
        {
            List<uint> all = [];
            foreach (string k in ActiveLinuxIds.Keys)
            {
                if (ActiveLinuxIds.TryRemove(k, out ConcurrentQueue<uint>? q))
                {
                    while (q.TryDequeue(out uint id)) all.Add(id);
                }
            }
            if (all.Count > 0)
            {
                uint[] ids = [.. all];
                _ = Task.Run(() => CloseLinuxNotifications(ids));
            }
        }
        else if (OperatingSystem.IsWindows())
        {
            _ = Task.Run(ClearWindowsNotification);
        }
    }

    private static string TrimSummary(string text, int maxChars)
    {
        string single = text.Replace("\r", " ").Replace("\n", " ").Trim();
        return single.Length > maxChars ? single[..maxChars] + "…" : single;
    }

    private static string QuoteGVariantString(string s) =>
        "'" + s.Replace("\\", "\\\\").Replace("'", "\\'") + "'";

    private static void RecordLinuxId(string channelId, uint id)
    {
        if (id == 0) return;
        ConcurrentQueue<uint> q = ActiveLinuxIds.GetOrAdd(channelId, _ => new ConcurrentQueue<uint>());
        q.Enqueue(id);
        while (q.Count > 32 && q.TryDequeue(out _)) { }
    }

    private static void NotifyLinuxFreedesktop(string channelId, string title, string body)
    {
        try
        {
            var psi = new ProcessStartInfo("gdbus")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            };
            psi.ArgumentList.Add("call");
            psi.ArgumentList.Add("--session");
            psi.ArgumentList.Add("--dest");
            psi.ArgumentList.Add("org.freedesktop.Notifications");
            psi.ArgumentList.Add("--object-path");
            psi.ArgumentList.Add("/org/freedesktop/Notifications");
            psi.ArgumentList.Add("--method");
            psi.ArgumentList.Add("org.freedesktop.Notifications.Notify");
            psi.ArgumentList.Add(QuoteGVariantString("WireLoom"));
            psi.ArgumentList.Add("uint32 0");
            psi.ArgumentList.Add("'wireloom'");
            psi.ArgumentList.Add(QuoteGVariantString(title));
            psi.ArgumentList.Add(QuoteGVariantString(body));
            psi.ArgumentList.Add("@as []");
            psi.ArgumentList.Add("@a{sv} {'category': <'im.received'>, 'desktop-entry': <'org.wireloom.ui.avalonia'>, 'urgency': <byte 1>}");
            psi.ArgumentList.Add("int32 5000");

            using Process? p = Process.Start(psi);
            if (p is not null)
            {
                string stdout = p.StandardOutput.ReadToEnd();
                if (p.WaitForExit(2500) && p.ExitCode == 0)
                {
                    Match m = Regex.Match(stdout, @"\d+");
                    if (m.Success && uint.TryParse(m.Value, out uint id))
                    {
                        RecordLinuxId(channelId, id);
                    }
                    return;
                }
            }
        }
        catch
        {
            // Fall through to notify-send (same Freedesktop D-Bus daemon).
        }

        try
        {
            var psi = new ProcessStartInfo("notify-send")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            };
            psi.ArgumentList.Add("--print-id");
            psi.ArgumentList.Add("--app-name=WireLoom");
            psi.ArgumentList.Add("--icon=wireloom");
            psi.ArgumentList.Add("--category=im.received");
            psi.ArgumentList.Add("--hint=string:desktop-entry:org.wireloom.ui.avalonia");
            psi.ArgumentList.Add("--expire-time=5000");
            psi.ArgumentList.Add("--");
            psi.ArgumentList.Add(title);
            psi.ArgumentList.Add(body);
            using Process? p = Process.Start(psi);
            if (p is not null)
            {
                string stdout = p.StandardOutput.ReadToEnd();
                if (p.WaitForExit(2500) && p.ExitCode == 0 && uint.TryParse(stdout.Trim(), out uint id))
                {
                    RecordLinuxId(channelId, id);
                }
            }
        }
        catch
        {
            // Notification daemon unavailable; strictly never draw custom popups.
        }
    }

    private static void CloseLinuxNotifications(uint[] ids)
    {
        foreach (uint id in ids)
        {
            if (id == 0) continue;
            try
            {
                var psi = new ProcessStartInfo("gdbus")
                {
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true
                };
                psi.ArgumentList.Add("call");
                psi.ArgumentList.Add("--session");
                psi.ArgumentList.Add("--dest");
                psi.ArgumentList.Add("org.freedesktop.Notifications");
                psi.ArgumentList.Add("--object-path");
                psi.ArgumentList.Add("/org/freedesktop/Notifications");
                psi.ArgumentList.Add("--method");
                psi.ArgumentList.Add("org.freedesktop.Notifications.CloseNotification");
                psi.ArgumentList.Add($"uint32 {id}");
                using Process? p = Process.Start(psi);
                p?.WaitForExit(1500);
            }
            catch { }
        }
    }

    private static void NotifyMacOs(string title, string body)
    {
        try
        {
            static string Esc(string s) => s.Replace("\\", "\\\\").Replace("\"", "\\\"");
            var psi = new ProcessStartInfo("osascript")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            };
            psi.ArgumentList.Add("-e");
            psi.ArgumentList.Add($"display notification \"{Esc(body)}\" with title \"{Esc(title)}\"");
            using Process? p = Process.Start(psi);
            p?.WaitForExit(2000);
        }
        catch { }
    }

    private static void NotifyWindowsShell(string title, string body)
    {
        if (!OperatingSystem.IsWindows()) return;
        try
        {
            lock (WinLock)
            {
                if (_winNotifyHwnd == 0)
                {
                    _winNotifyHwnd = CreateWindowExW(
                        0, "STATIC", "WireLoomNotify", 0, 0, 0, 0, 0,
                        new nint(-3), // HWND_MESSAGE
                        0, GetModuleHandleW(null), 0);
                }
                if (_winNotifyHwnd == 0) return;

                nint icon = LoadIconW(0, new nint(32512)); // IDI_APPLICATION
                var nid = new NotifyIconDataW
                {
                    cbSize = (uint)Marshal.SizeOf<NotifyIconDataW>(),
                    hWnd = _winNotifyHwnd,
                    uID = 0x574C4E54,
                    hIcon = icon,
                    uFlags = NifIcon | NifInfo | NifTip,
                    dwInfoFlags = NiifInfo,
                    uTimeoutOrVersion = 4, // NOTIFYICON_VERSION_4
                    szTip = "WireLoom",
                    szInfoTitle = title.Length > 63 ? title[..63] : title,
                    szInfo = body.Length > 255 ? body[..255] : body
                };
                if (!_winIconCreated)
                {
                    _winIconCreated = Shell_NotifyIconW(NimAdd, ref nid);
                    if (_winIconCreated)
                    {
                        Shell_NotifyIconW(NimSetVersion, ref nid);
                    }
                }
                else
                {
                    Shell_NotifyIconW(NimModify, ref nid);
                }
            }
        }
        catch
        {
            // Ignore shell notification failures on restricted sessions.
        }
    }

    private static void ClearWindowsNotification()
    {
        if (!OperatingSystem.IsWindows()) return;
        try
        {
            lock (WinLock)
            {
                if (!_winIconCreated || _winNotifyHwnd == 0) return;
                var nid = new NotifyIconDataW
                {
                    cbSize = (uint)Marshal.SizeOf<NotifyIconDataW>(),
                    hWnd = _winNotifyHwnd,
                    uID = 0x574C4E54,
                    uFlags = NifInfo,
                    szInfo = string.Empty,
                    szInfoTitle = string.Empty
                };
                Shell_NotifyIconW(NimModify, ref nid);
            }
        }
        catch { }
    }

    private const uint NimAdd = 0x00000000;
    private const uint NimModify = 0x00000001;
    private const uint NimSetVersion = 0x00000004;
    private const uint NifIcon = 0x00000002;
    private const uint NifTip = 0x00000004;
    private const uint NifInfo = 0x00000010;
    private const uint NiifInfo = 0x00000001;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct NotifyIconDataW
    {
        public uint cbSize;
        public nint hWnd;
        public uint uID;
        public uint uFlags;
        public uint uCallbackMessage;
        public nint hIcon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string szTip;
        public uint dwState;
        public uint dwStateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)]
        public string szInfo;
        public uint uTimeoutOrVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)]
        public string szInfoTitle;
        public uint dwInfoFlags;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool Shell_NotifyIconW(uint dwMessage, ref NotifyIconDataW lpData);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint LoadIconW(nint hInstance, nint lpIconName);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint CreateWindowExW(
        uint dwExStyle, string lpClassName, string lpWindowName, uint dwStyle,
        int x, int y, int nWidth, int nHeight, nint hWndParent, nint hMenu, nint hInstance, nint lpParam);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern nint GetModuleHandleW(string? lpModuleName);
}

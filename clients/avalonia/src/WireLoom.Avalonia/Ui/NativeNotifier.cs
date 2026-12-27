using System.Diagnostics;
using System.Runtime.InteropServices;

namespace WireLoom.Avalonia.Ui;

/// <summary>
/// Strictly native OS notification publisher.
/// - Linux Wayland: Freedesktop `org.freedesktop.Notifications.Notify` via D-Bus (`gdbus`, fallback `notify-send`).
/// - Windows: Native Win32 Shell notification (`Shell_NotifyIconW` / Action Center balloon).
/// Never displays custom popups and never plays custom sounds outside the OS notification API.
/// </summary>
public static partial class NativeNotifier
{
    private static readonly object WinLock = new();
    private static bool _winIconCreated;

    public static void Notify(string title, string body)
    {
        string cleanTitle = TrimSummary(title, 96);
        string cleanBody = TrimSummary(body, 220);

        if (OperatingSystem.IsLinux())
        {
            _ = Task.Run(() => NotifyLinuxFreedesktop(cleanTitle, cleanBody));
        }
        else if (OperatingSystem.IsWindows())
        {
            _ = Task.Run(() => NotifyWindowsShell(cleanTitle, cleanBody));
        }
    }

    private static string TrimSummary(string text, int maxChars)
    {
        string single = text.Replace("\r", " ").Replace("\n", " ").Trim();
        return single.Length > maxChars ? single[..maxChars] + "…" : single;
    }

    private static void NotifyLinuxFreedesktop(string title, string body)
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
            psi.ArgumentList.Add("WireLoom");
            psi.ArgumentList.Add("0");
            psi.ArgumentList.Add("wireloom");
            psi.ArgumentList.Add(title);
            psi.ArgumentList.Add(body);
            psi.ArgumentList.Add("[]");
            psi.ArgumentList.Add("{}");
            psi.ArgumentList.Add("5000");

            using Process? p = Process.Start(psi);
            if (p is not null && p.WaitForExit(1500) && p.ExitCode == 0)
            {
                return;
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
            psi.ArgumentList.Add("--app-name=WireLoom");
            psi.ArgumentList.Add("--icon=wireloom");
            psi.ArgumentList.Add("--");
            psi.ArgumentList.Add(title);
            psi.ArgumentList.Add(body);
            using Process? p = Process.Start(psi);
            p?.WaitForExit(1500);
        }
        catch
        {
            // Notification daemon unavailable; strictly never draw custom popups.
        }
    }

    private static void NotifyWindowsShell(string title, string body)
    {
        if (!OperatingSystem.IsWindows()) return;
        try
        {
            lock (WinLock)
            {
                var nid = new NotifyIconDataW
                {
                    cbSize = (uint)Marshal.SizeOf<NotifyIconDataW>(),
                    hWnd = GetConsoleOrDesktopWindow(),
                    uID = 0x574C4E54,
                    uFlags = NifInfo | NifTip,
                    dwInfoFlags = NiifInfo,
                    szTip = "WireLoom",
                    szInfoTitle = title.Length > 63 ? title[..63] : title,
                    szInfo = body.Length > 255 ? body[..255] : body
                };
                if (!_winIconCreated)
                {
                    _winIconCreated = Shell_NotifyIconW(NimAdd, ref nid);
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

    private const uint NimAdd = 0x00000000;
    private const uint NimModify = 0x00000001;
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

    [DllImport("user32.dll")]
    private static extern nint GetShellWindow();

    private static nint GetConsoleOrDesktopWindow() => GetShellWindow();
}

using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security;
using System.Text;
using System.Text.RegularExpressions;

namespace WireLoom.Avalonia.Ui;

/// <summary>
/// Strictly native OS notification publisher with per-channel read-dismissal tracking.
/// - Linux Wayland: Freedesktop `org.freedesktop.Notifications.Notify` / `CloseNotification`
///   via D-Bus (`gdbus`, fallback `notify-send --print-id`).
/// - Windows: Native WinRT `ToastNotificationManager` toasts grouped by `channel_id` (`Group` + `Tag`)
///   and cleared per channel via `ToastNotificationHistory.RemoveGroupWithId` (zero NuGet deps).
/// - macOS: Native `UNUserNotificationCenter` with `threadIdentifier = channel_id` + unique `identifier`,
///   cleared per channel via `removeDeliveredNotificationsWithIdentifiers:` (safe fallback to `osascript`
///   when launched outside an `.app` bundle).
/// Never displays custom popups and never plays custom sounds outside the OS notification API.
/// </summary>
public static partial class NativeNotifier
{
    private const string WinAppUserModelId = "org.wireloom.ui.avalonia";
    private static readonly object WinInitLock = new();
    private static bool _winAumidRegistered;
    private static long _toastSeq;

    private static readonly ConcurrentDictionary<string, ConcurrentQueue<uint>> ActiveLinuxIds = new(StringComparer.Ordinal);
    private static readonly ConcurrentDictionary<string, ConcurrentQueue<string>> ActiveMacIds = new(StringComparer.Ordinal);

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
            _ = Task.Run(() => NotifyWindowsToast(ch, cleanTitle, cleanBody));
        }
        else if (OperatingSystem.IsMacOS())
        {
            _ = Task.Run(() => NotifyMacOs(ch, cleanTitle, cleanBody));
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
            string ch = channelId;
            _ = Task.Run(() => DismissWindowsToastGroup(ch));
        }
        else if (OperatingSystem.IsMacOS())
        {
            if (ActiveMacIds.TryRemove(channelId, out ConcurrentQueue<string>? q) && !q.IsEmpty)
            {
                string[] ids = q.ToArray();
                _ = Task.Run(() => DismissMacOsNotifications(ids));
            }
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
            _ = Task.Run(ClearAllWindowsToasts);
        }
        else if (OperatingSystem.IsMacOS())
        {
            ActiveMacIds.Clear();
            _ = Task.Run(ClearAllMacOsNotifications);
        }
    }

    private static string TrimSummary(string text, int maxChars)
    {
        string single = text.Replace("\r", " ").Replace("\n", " ").Trim();
        return single.Length > maxChars ? single[..maxChars] + "…" : single;
    }

    private static string QuoteGVariantString(string s) =>
        "'" + s.Replace("\\", "\\\\").Replace("'", "\\'") + "'";

    public static string SanitizeChannelGroupKey(string channelId)
    {
        ulong hash = 0xcbf29ce484222325UL;
        foreach (byte b in Encoding.UTF8.GetBytes(channelId))
        {
            hash ^= b;
            hash *= 0x00000100000001b3UL;
        }
        return $"wl{(hash & 0x0000ffffffffffffUL):x12}";
    }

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

    // =========================================================================
    // macOS Native UNUserNotificationCenter (with safe fallback to osascript)
    // =========================================================================

    private static readonly object MacInitLock = new();
    private static bool _macChecked;
    private static bool _macUserNotifAvailable;
    private static nint _macBlockPtr;

    private static void RecordMacId(string channelId, string id)
    {
        ConcurrentQueue<string> q = ActiveMacIds.GetOrAdd(channelId, _ => new ConcurrentQueue<string>());
        q.Enqueue(id);
        while (q.Count > 32 && q.TryDequeue(out _)) { }
    }

    private static unsafe bool EnsureMacUserNotificationsInitialized()
    {
        if (!OperatingSystem.IsMacOS()) return false;
        lock (MacInitLock)
        {
            if (_macChecked) return _macUserNotifAvailable;
            _macChecked = true;
            try
            {
                if (!NativeLibrary.TryLoad("/System/Library/Frameworks/UserNotifications.framework/UserNotifications", out _))
                    return false;

                // UNUserNotificationCenter throws NSInternalInconsistencyException if process has no CFBundleIdentifier.
                nint nsBundleCls = ObjC.objc_getClass("NSBundle");
                if (nsBundleCls == 0) return false;
                nint mainBundle = ObjC.msgSend(nsBundleCls, ObjC.sel_registerName("mainBundle"));
                if (mainBundle == 0) return false;
                nint bundleId = ObjC.msgSend(mainBundle, ObjC.sel_registerName("bundleIdentifier"));
                if (bundleId == 0) return false;

                nint centerCls = ObjC.objc_getClass("UNUserNotificationCenter");
                if (centerCls == 0) return false;
                nint center = ObjC.msgSend(centerCls, ObjC.sel_registerName("currentNotificationCenter"));
                if (center == 0) return false;

                // Build a minimal valid Clang ABI _NSConcreteGlobalBlock for completionHandler callbacks.
                if (NativeLibrary.TryLoad("/usr/lib/system/libsystem_blocks.dylib", out nint blocksLib)
                    && NativeLibrary.TryGetExport(blocksLib, "_NSConcreteGlobalBlock", out nint globalBlockIsa))
                {
                    nint desc = Marshal.AllocHGlobal(16);
                    *(ulong*)desc = 0;       // reserved
                    *(ulong*)(desc + 8) = 32; // size of block literal
                    nint blk = Marshal.AllocHGlobal(32);
                    *(nint*)blk = globalBlockIsa;
                    *(int*)(blk + 8) = 1 << 28; // BLOCK_IS_GLOBAL
                    *(int*)(blk + 12) = 0;
                    *(nint*)(blk + 16) = (nint)(delegate* unmanaged[Cdecl]<nint, void>)&MacNoOpCompletion;
                    *(nint*)(blk + 24) = desc;
                    _macBlockPtr = blk;
                }

                if (_macBlockPtr != 0)
                {
                    // UNAuthorizationOptionBadge(1) | UNAuthorizationOptionSound(2) | UNAuthorizationOptionAlert(4) = 7
                    ObjC.msgSend_nuint_ptr(
                        center,
                        ObjC.sel_registerName("requestAuthorizationWithOptions:completionHandler:"),
                        7,
                        _macBlockPtr);
                }

                _macUserNotifAvailable = true;
                return true;
            }
            catch
            {
                _macUserNotifAvailable = false;
                return false;
            }
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(System.Runtime.CompilerServices.CallConvCdecl)])]
    private static void MacNoOpCompletion(nint _) { }

    private static nint CreateNSString(string value)
    {
        nint cls = ObjC.objc_getClass("NSString");
        byte[] utf8 = Encoding.UTF8.GetBytes(value + "\0");
        unsafe
        {
            fixed (byte* p = utf8)
            {
                return ObjC.msgSend_ptr(cls, ObjC.sel_registerName("stringWithUTF8String:"), (nint)p);
            }
        }
    }

    private static void NotifyMacOs(string channelId, string title, string body)
    {
        if (!OperatingSystem.IsMacOS()) return;
        if (EnsureMacUserNotificationsInitialized())
        {
            try
            {
                nint centerCls = ObjC.objc_getClass("UNUserNotificationCenter");
                nint center = ObjC.msgSend(centerCls, ObjC.sel_registerName("currentNotificationCenter"));
                nint contentCls = ObjC.objc_getClass("UNMutableNotificationContent");
                nint content = ObjC.msgSend(ObjC.msgSend(contentCls, ObjC.sel_registerName("alloc")), ObjC.sel_registerName("init"));
                if (center != 0 && content != 0)
                {
                    nint nsTitle = CreateNSString(title);
                    nint nsBody = CreateNSString(body);
                    nint nsThread = CreateNSString(channelId);
                    ObjC.msgSend_ptr(content, ObjC.sel_registerName("setTitle:"), nsTitle);
                    ObjC.msgSend_ptr(content, ObjC.sel_registerName("setBody:"), nsBody);
                    ObjC.msgSend_ptr(content, ObjC.sel_registerName("setThreadIdentifier:"), nsThread);

                    nint soundCls = ObjC.objc_getClass("UNNotificationSound");
                    if (soundCls != 0)
                    {
                        nint defSound = ObjC.msgSend(soundCls, ObjC.sel_registerName("defaultSound"));
                        if (defSound != 0)
                            ObjC.msgSend_ptr(content, ObjC.sel_registerName("setSound:"), defSound);
                    }

                    long seq = Interlocked.Increment(ref _toastSeq);
                    string reqId = $"wl-{SanitizeChannelGroupKey(channelId)}-{seq:x}";
                    nint nsId = CreateNSString(reqId);
                    nint reqCls = ObjC.objc_getClass("UNNotificationRequest");
                    nint req = ObjC.msgSend_ptr_ptr_ptr(
                        reqCls,
                        ObjC.sel_registerName("requestWithIdentifier:content:trigger:"),
                        nsId,
                        content,
                        0);
                    if (req != 0)
                    {
                        RecordMacId(channelId, reqId);
                        ObjC.msgSend_ptr_ptr(
                            center,
                            ObjC.sel_registerName("addNotificationRequest:withCompletionHandler:"),
                            req,
                            _macBlockPtr);
                    }
                    ObjC.msgSend(content, ObjC.sel_registerName("release"));
                    return;
                }
            }
            catch
            {
                // Fall through to osascript if UNUserNotificationCenter fails.
            }
        }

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

    private static void DismissMacOsNotifications(string[] identifiers)
    {
        if (!OperatingSystem.IsMacOS() || identifiers.Length == 0) return;
        if (!EnsureMacUserNotificationsInitialized()) return;
        try
        {
            nint centerCls = ObjC.objc_getClass("UNUserNotificationCenter");
            nint center = ObjC.msgSend(centerCls, ObjC.sel_registerName("currentNotificationCenter"));
            nint arrCls = ObjC.objc_getClass("NSMutableArray");
            nint arr = ObjC.msgSend(arrCls, ObjC.sel_registerName("array"));
            if (center == 0 || arr == 0) return;
            nint addSel = ObjC.sel_registerName("addObject:");
            foreach (string id in identifiers)
            {
                nint ns = CreateNSString(id);
                if (ns != 0) ObjC.msgSend_ptr(arr, addSel, ns);
            }
            ObjC.msgSend_ptr(center, ObjC.sel_registerName("removeDeliveredNotificationsWithIdentifiers:"), arr);
            ObjC.msgSend_ptr(center, ObjC.sel_registerName("removePendingNotificationRequestsWithIdentifiers:"), arr);
        }
        catch { }
    }

    private static void ClearAllMacOsNotifications()
    {
        if (!OperatingSystem.IsMacOS() || !EnsureMacUserNotificationsInitialized()) return;
        try
        {
            nint centerCls = ObjC.objc_getClass("UNUserNotificationCenter");
            nint center = ObjC.msgSend(centerCls, ObjC.sel_registerName("currentNotificationCenter"));
            if (center == 0) return;
            ObjC.msgSend(center, ObjC.sel_registerName("removeAllDeliveredNotifications"));
            ObjC.msgSend(center, ObjC.sel_registerName("removeAllPendingNotificationRequests"));
        }
        catch { }
    }

    private static class ObjC
    {
        private const string Lib = "/usr/lib/libobjc.A.dylib";

        [DllImport(Lib, CharSet = CharSet.Ansi)]
        public static extern nint objc_getClass(string name);

        [DllImport(Lib, CharSet = CharSet.Ansi)]
        public static extern nint sel_registerName(string name);

        [DllImport(Lib, EntryPoint = "objc_msgSend")]
        public static extern nint msgSend(nint receiver, nint selector);

        [DllImport(Lib, EntryPoint = "objc_msgSend")]
        public static extern nint msgSend_ptr(nint receiver, nint selector, nint a1);

        [DllImport(Lib, EntryPoint = "objc_msgSend")]
        public static extern nint msgSend_ptr_ptr(nint receiver, nint selector, nint a1, nint a2);

        [DllImport(Lib, EntryPoint = "objc_msgSend")]
        public static extern nint msgSend_nuint_ptr(nint receiver, nint selector, nuint a1, nint a2);

        [DllImport(Lib, EntryPoint = "objc_msgSend")]
        public static extern nint msgSend_ptr_ptr_ptr(nint receiver, nint selector, nint a1, nint a2, nint a3);
    }

    // =========================================================================
    // Windows Native WinRT ToastNotificationManager + History.RemoveGroupWithId
    // (Verified WinRT IIDs & vtable slots; zero external NuGet dependencies)
    // =========================================================================

    private static readonly Guid IidXmlDocumentIo = new("6cd0e74e-ee65-4489-9ebf-ca43e87ba637");
    private static readonly Guid IidToastNotificationFactory = new("04124b20-82c6-4229-b109-fd9ed4662b53");
    private static readonly Guid IidToastNotification2 = new("9dfb9fd1-143a-490e-90bf-b9fba7132de7");
    private static readonly Guid IidToastNotificationManagerStatics = new("50ac103f-d235-4598-bbef-98fe4d1a3ad4");
    private static readonly Guid IidToastNotificationManagerStatics2 = new("7ab93c52-0e48-4750-ba9d-1a4113981847");
    private static readonly Guid IidToastNotificationHistory = new("5caddc63-01d3-4c97-986f-0533483fee14");

    private static void EnsureWindowsAumidRegistered()
    {
        if (!OperatingSystem.IsWindows()) return;
        lock (WinInitLock)
        {
            if (_winAumidRegistered) return;
            _winAumidRegistered = true;
            try { _ = SetCurrentProcessExplicitAppUserModelID(WinAppUserModelId); } catch { }
            try
            {
                var psi = new ProcessStartInfo("reg")
                {
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true
                };
                psi.ArgumentList.Add("add");
                psi.ArgumentList.Add($@"HKCU\Software\Classes\AppUserModelId\{WinAppUserModelId}");
                psi.ArgumentList.Add("/v");
                psi.ArgumentList.Add("DisplayName");
                psi.ArgumentList.Add("/t");
                psi.ArgumentList.Add("REG_SZ");
                psi.ArgumentList.Add("/d");
                psi.ArgumentList.Add("WireLoom");
                psi.ArgumentList.Add("/f");
                using Process? p = Process.Start(psi);
                p?.WaitForExit(1500);
            }
            catch { }
        }
    }

    private static unsafe nint CreateHString(string s)
    {
        fixed (char* ptr = s)
        {
            int hr = WindowsCreateString((nint)ptr, (uint)s.Length, out nint hstr);
            return hr >= 0 ? hstr : 0;
        }
    }

    private static void DeleteHString(ref nint hstr)
    {
        if (hstr != 0)
        {
            _ = WindowsDeleteString(hstr);
            hstr = 0;
        }
    }

    private static unsafe void ReleaseCom(ref nint ptr)
    {
        if (ptr != 0)
        {
            nint* vtbl = *(nint**)ptr;
            var release = (delegate* unmanaged[Stdcall]<nint, uint>)vtbl[2];
            release(ptr);
            ptr = 0;
        }
    }

    private static unsafe int QueryComInterface(nint obj, Guid iid, out nint outPtr)
    {
        outPtr = 0;
        if (obj == 0) return -1;
        nint* vtbl = *(nint**)obj;
        var qi = (delegate* unmanaged[Stdcall]<nint, Guid*, nint*, int>)vtbl[0];
        nint result = 0;
        int hr = qi(obj, &iid, &result);
        outPtr = result;
        return hr;
    }

    private static unsafe void NotifyWindowsToast(string channelId, string title, string body)
    {
        if (!OperatingSystem.IsWindows()) return;
        EnsureWindowsAumidRegistered();
        _ = RoInitialize(1); // RO_INIT_MULTITHREADED (harmless if already initialized)

        nint hXmlClass = 0, hXmlText = 0, hToastClass = 0, hMgrClass = 0, hAppId = 0, hGroup = 0, hTag = 0;
        nint xmlDoc = 0, xmlIo = 0, toastFactory = 0, toast = 0, toast2 = 0, mgrStatics = 0, notifier = 0;
        try
        {
            string xml = $"<toast><visual><binding template=\"ToastGeneric\"><text>{SecurityElement.Escape(title)}</text><text>{SecurityElement.Escape(body)}</text></binding></visual></toast>";
            hXmlClass = CreateHString("Windows.Data.Xml.Dom.XmlDocument");
            if (RoActivateInstance(hXmlClass, out xmlDoc) < 0 || xmlDoc == 0) return;
            if (QueryComInterface(xmlDoc, IidXmlDocumentIo, out xmlIo) < 0 || xmlIo == 0) return;

            hXmlText = CreateHString(xml);
            nint* xmlIoVtbl = *(nint**)xmlIo;
            var loadXml = (delegate* unmanaged[Stdcall]<nint, nint, int>)xmlIoVtbl[6];
            if (loadXml(xmlIo, hXmlText) < 0) return;

            hToastClass = CreateHString("Windows.UI.Notifications.ToastNotification");
            Guid iidFactory = IidToastNotificationFactory;
            if (RoGetActivationFactory(hToastClass, ref iidFactory, out toastFactory) < 0 || toastFactory == 0) return;

            nint* tfVtbl = *(nint**)toastFactory;
            var createToast = (delegate* unmanaged[Stdcall]<nint, nint, nint*, int>)tfVtbl[6];
            if (createToast(toastFactory, xmlDoc, &toast) < 0 || toast == 0) return;

            if (QueryComInterface(toast, IidToastNotification2, out toast2) >= 0 && toast2 != 0)
            {
                nint* t2Vtbl = *(nint**)toast2;
                var setTag = (delegate* unmanaged[Stdcall]<nint, nint, int>)t2Vtbl[6];
                var setGroup = (delegate* unmanaged[Stdcall]<nint, nint, int>)t2Vtbl[8];
                long seq = Interlocked.Increment(ref _toastSeq);
                hTag = CreateHString($"m{seq:x}");
                hGroup = CreateHString(SanitizeChannelGroupKey(channelId));
                _ = setTag(toast2, hTag);
                _ = setGroup(toast2, hGroup);
            }

            hMgrClass = CreateHString("Windows.UI.Notifications.ToastNotificationManager");
            Guid iidMgr = IidToastNotificationManagerStatics;
            if (RoGetActivationFactory(hMgrClass, ref iidMgr, out mgrStatics) < 0 || mgrStatics == 0) return;

            hAppId = CreateHString(WinAppUserModelId);
            nint* mgrVtbl = *(nint**)mgrStatics;
            var createNotifierWithId = (delegate* unmanaged[Stdcall]<nint, nint, nint*, int>)mgrVtbl[7];
            if (createNotifierWithId(mgrStatics, hAppId, &notifier) < 0 || notifier == 0) return;

            nint* notVtbl = *(nint**)notifier;
            var show = (delegate* unmanaged[Stdcall]<nint, nint, int>)notVtbl[6];
            _ = show(notifier, toast);
        }
        catch
        {
            // Ignore shell notification failures on restricted Windows sessions.
        }
        finally
        {
            ReleaseCom(ref notifier);
            ReleaseCom(ref mgrStatics);
            ReleaseCom(ref toast2);
            ReleaseCom(ref toast);
            ReleaseCom(ref toastFactory);
            ReleaseCom(ref xmlIo);
            ReleaseCom(ref xmlDoc);
            DeleteHString(ref hTag);
            DeleteHString(ref hGroup);
            DeleteHString(ref hAppId);
            DeleteHString(ref hMgrClass);
            DeleteHString(ref hToastClass);
            DeleteHString(ref hXmlText);
            DeleteHString(ref hXmlClass);
        }
    }

    private static unsafe void DismissWindowsToastGroup(string channelId)
    {
        if (!OperatingSystem.IsWindows()) return;
        EnsureWindowsAumidRegistered();
        _ = RoInitialize(1);

        nint hMgrClass = 0, hAppId = 0, hGroup = 0;
        nint mgrStatics2 = 0, history = 0;
        try
        {
            hMgrClass = CreateHString("Windows.UI.Notifications.ToastNotificationManager");
            Guid iidMgr2 = IidToastNotificationManagerStatics2;
            if (RoGetActivationFactory(hMgrClass, ref iidMgr2, out mgrStatics2) < 0 || mgrStatics2 == 0) return;

            nint* m2Vtbl = *(nint**)mgrStatics2;
            var getHistory = (delegate* unmanaged[Stdcall]<nint, nint*, int>)m2Vtbl[6];
            if (getHistory(mgrStatics2, &history) < 0 || history == 0) return;

            hGroup = CreateHString(SanitizeChannelGroupKey(channelId));
            hAppId = CreateHString(WinAppUserModelId);
            nint* hVtbl = *(nint**)history;
            var removeGroupWithId = (delegate* unmanaged[Stdcall]<nint, nint, nint, int>)hVtbl[7];
            _ = removeGroupWithId(history, hGroup, hAppId);
        }
        catch { }
        finally
        {
            ReleaseCom(ref history);
            ReleaseCom(ref mgrStatics2);
            DeleteHString(ref hAppId);
            DeleteHString(ref hGroup);
            DeleteHString(ref hMgrClass);
        }
    }

    private static unsafe void ClearAllWindowsToasts()
    {
        if (!OperatingSystem.IsWindows()) return;
        EnsureWindowsAumidRegistered();
        _ = RoInitialize(1);

        nint hMgrClass = 0, hAppId = 0;
        nint mgrStatics2 = 0, history = 0;
        try
        {
            hMgrClass = CreateHString("Windows.UI.Notifications.ToastNotificationManager");
            Guid iidMgr2 = IidToastNotificationManagerStatics2;
            if (RoGetActivationFactory(hMgrClass, ref iidMgr2, out mgrStatics2) < 0 || mgrStatics2 == 0) return;

            nint* m2Vtbl = *(nint**)mgrStatics2;
            var getHistory = (delegate* unmanaged[Stdcall]<nint, nint*, int>)m2Vtbl[6];
            if (getHistory(mgrStatics2, &history) < 0 || history == 0) return;

            hAppId = CreateHString(WinAppUserModelId);
            nint* hVtbl = *(nint**)history;
            var clearWithId = (delegate* unmanaged[Stdcall]<nint, nint, int>)hVtbl[12];
            _ = clearWithId(history, hAppId);
        }
        catch { }
        finally
        {
            ReleaseCom(ref history);
            ReleaseCom(ref mgrStatics2);
            DeleteHString(ref hAppId);
            DeleteHString(ref hMgrClass);
        }
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SetCurrentProcessExplicitAppUserModelID(string appId);

    [DllImport("combase.dll")]
    private static extern int RoInitialize(int initType);

    [DllImport("combase.dll")]
    private static extern int WindowsCreateString(nint sourceString, uint length, out nint hstring);

    [DllImport("combase.dll")]
    private static extern int WindowsDeleteString(nint hstring);

    [DllImport("combase.dll")]
    private static extern int RoActivateInstance(nint activatableClassId, out nint instance);

    [DllImport("combase.dll")]
    private static extern int RoGetActivationFactory(nint activatableClassId, ref Guid iid, out nint factory);
}

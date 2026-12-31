using System.Diagnostics;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using Avalonia;
using Avalonia.Rendering;

namespace WireLoom.Avalonia;

internal static class CrashLogger
{
    private static readonly object Gate = new();

    public static string LogPath
    {
        get
        {
            string root = OperatingSystem.IsWindows()
                ? Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData)
                : (Environment.GetEnvironmentVariable("XDG_STATE_HOME")
                    ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".local", "state"));
            return Path.Combine(root, "wireloom", "crash.log");
        }
    }

    public static void LogException(string context, Exception? ex)
    {
        if (ex is null) return;
        try
        {
            string path = LogPath;
            string? dir = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            string entry = $"[{DateTimeOffset.UtcNow:O}] [{context}] {ex.GetType().FullName}: {ex.Message}\n{ex}\n---\n";
            lock (Gate)
            {
                // Cap crash.log size at ~2 MiB to protect SSD endurance
                if (File.Exists(path) && new FileInfo(path).Length > 2 * 1024 * 1024)
                    File.WriteAllText(path, entry);
                else
                    File.AppendAllText(path, entry);
            }
        }
        catch
        {
            // Never throw from crash logger
        }
    }
}

internal static class Program
{
    [STAThread]
    public static void Main(string[] args)
    {
        AppDomain.CurrentDomain.UnhandledException += (_, e) =>
            CrashLogger.LogException("AppDomain.UnhandledException", e.ExceptionObject as Exception);
        TaskScheduler.UnobservedTaskException += (_, e) =>
        {
            CrashLogger.LogException("TaskScheduler.UnobservedTaskException", e.Exception);
            e.SetObserved();
        };
        try
        {
            BuildAvaloniaApp().StartWithClassicDesktopLifetime(args);
        }
        catch (Exception ex)
        {
            CrashLogger.LogException("Main.Fatal", ex);
            throw;
        }
    }

    public static AppBuilder BuildAvaloniaApp()
        => AppBuilder.Configure<App>()
            .UsePlatformDetect()
            .WithInterFont()
            .AfterPlatformServicesSetup(_ => ConfigureDynamicRefreshRenderTimer())
            .LogToTrace();

    /// <summary>
    /// Uncaps Avalonia's default 60 Hz software render timer on high-refresh displays (120/144/165/240/360 Hz)
    /// while preserving 0.0% idle CPU (SleepLoopRenderTimer only ticks when RequestAnimationFrame / dirty frames exist).
    /// </summary>
    private static void ConfigureDynamicRefreshRenderTimer()
    {
        int hz = DetectMaxDisplayRefreshHz();
        if (hz <= 60) return;

        try
        {
            object? currentLocator = typeof(AvaloniaLocator)
                .GetProperty("Current", BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static)?
                .GetValue(null);
            object? current = currentLocator?.GetType()
                .GetMethod("GetService", [typeof(Type)])?
                .Invoke(currentLocator, [typeof(IRenderTimer)]);
            if (TryUpgradeTimerInPlace(current, hz))
            {
                return;
            }

            // Fallback: replace 60Hz DefaultRenderTimer / UiThreadRenderTimer with SleepLoopRenderTimer(hz)
            Type? sleepTimerType = typeof(IRenderTimer).Assembly.GetType("Avalonia.Rendering.SleepLoopRenderTimer");
            object? mutableLocator = typeof(AvaloniaLocator)
                .GetProperty("CurrentMutable", BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static)?
                .GetValue(null);
            if (sleepTimerType is not null && mutableLocator is not null)
            {
                object? newTimer = Activator.CreateInstance(sleepTimerType, hz);
                MethodInfo? bindMethod = mutableLocator.GetType()
                    .GetMethods(BindingFlags.Public | BindingFlags.Instance)
                    .FirstOrDefault(m => m.Name == "Bind" && m.IsGenericMethodDefinition && m.GetParameters().Length == 0);
                if (newTimer is not null && bindMethod is not null)
                {
                    object? regHelper = bindMethod.MakeGenericMethod(typeof(IRenderTimer)).Invoke(mutableLocator, null);
                    MethodInfo? toConstant = regHelper?.GetType().GetMethod("ToConstant");
                    toConstant?.Invoke(regHelper, [newTimer]);
                }
            }
        }
        catch
        {
            // Keep platform default render timer if unavailable.
        }
    }

    private static bool TryUpgradeTimerInPlace(object? timer, int hz)
    {
        if (timer is null) return false;
        Type t = timer.GetType();
        PropertyInfo? desiredFps = t.GetProperty("DesiredFps", BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance);
        if (desiredFps is not null && desiredFps.CanWrite)
        {
            int cur = desiredFps.GetValue(timer) is int v ? v : 60;
            if (cur < hz) desiredFps.SetValue(timer, hz);
            return true;
        }
        // Unwrap ThreadProxyRenderTimer._inner if wrapped
        FieldInfo? innerField = t.GetField("_inner", BindingFlags.NonPublic | BindingFlags.Instance);
        if (innerField?.GetValue(timer) is { } inner && !ReferenceEquals(inner, timer))
        {
            return TryUpgradeTimerInPlace(inner, hz);
        }
        return false;
    }

    private static int DetectMaxDisplayRefreshHz()
    {
        try
        {
            if (OperatingSystem.IsWindows())
            {
                return DetectWindowsRefreshHz();
            }
            if (OperatingSystem.IsLinux())
            {
                return DetectLinuxRefreshHz();
            }
            if (OperatingSystem.IsMacOS())
            {
                return 120;
            }
        }
        catch { }
        return 60;
    }

    private static int DetectLinuxRefreshHz()
    {
        int best = 0;

        // 1. GNOME Mutter Wayland DisplayConfig D-Bus (exact active monitor refresh rate)
        try
        {
            string? outMutter = RunQuickCommand(
                "gdbus",
                "call", "--session",
                "--dest", "org.gnome.Mutter.DisplayConfig",
                "--object-path", "/org/gnome/Mutter/DisplayConfig",
                "--method", "org.gnome.Mutter.DisplayConfig.GetCurrentState");
            if (!string.IsNullOrEmpty(outMutter))
            {
                foreach (Match m in Regex.Matches(
                    outMutter,
                    @"'[^']*@(\d+(?:\.\d+)?)'[^)]*'is-current':\s*<true>",
                    RegexOptions.CultureInvariant))
                {
                    if (double.TryParse(m.Groups[1].Value, System.Globalization.NumberStyles.Float,
                        System.Globalization.CultureInfo.InvariantCulture, out double r))
                    {
                        best = Math.Max(best, (int)Math.Round(r));
                    }
                }
            }
        }
        catch { }

        // 2. Fallback: xrandr active mode (`*`)
        if (best <= 0)
        {
            try
            {
                string? outXr = RunQuickCommand("xrandr", "--query");
                if (!string.IsNullOrEmpty(outXr))
                {
                    foreach (Match m in Regex.Matches(outXr, @"(\d+(?:\.\d+)?)\*", RegexOptions.CultureInvariant))
                    {
                        if (double.TryParse(m.Groups[1].Value, System.Globalization.NumberStyles.Float,
                            System.Globalization.CultureInfo.InvariantCulture, out double r))
                        {
                            best = Math.Max(best, (int)Math.Round(r));
                        }
                    }
                }
            }
            catch { }
        }

        // 3. Fallback: KDE kscreen-doctor / Hyprland hyprctl
        if (best <= 0)
        {
            try
            {
                string? outHypr = RunQuickCommand("hyprctl", "monitors");
                if (!string.IsNullOrEmpty(outHypr))
                {
                    foreach (Match m in Regex.Matches(outHypr, @"@(\d+(?:\.\d+)?)\s+at", RegexOptions.CultureInvariant))
                    {
                        if (double.TryParse(m.Groups[1].Value, System.Globalization.NumberStyles.Float,
                            System.Globalization.CultureInfo.InvariantCulture, out double r))
                        {
                            best = Math.Max(best, (int)Math.Round(r));
                        }
                    }
                }
            }
            catch { }
        }

        return best > 0 ? Math.Clamp(best, 60, 360) : 120;
    }

    private static string? RunQuickCommand(string file, params string[] args)
    {
        var psi = new ProcessStartInfo(file)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true
        };
        foreach (string a in args) psi.ArgumentList.Add(a);
        using Process? p = Process.Start(psi);
        if (p is null) return null;
        string stdout = p.StandardOutput.ReadToEnd();
        return p.WaitForExit(800) && p.ExitCode == 0 ? stdout : null;
    }

    private static int DetectWindowsRefreshHz()
    {
        int best = 60;
        var dm = new DevModeW { dmSize = (ushort)Marshal.SizeOf<DevModeW>() };
        if (EnumDisplaySettingsW(null, -1 /* ENUM_CURRENT_SETTINGS */, ref dm) && dm.dmDisplayFrequency >= 60)
        {
            best = Math.Max(best, (int)dm.dmDisplayFrequency);
        }
        return Math.Clamp(best, 60, 360);
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct DevModeW
    {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string dmDeviceName;
        public ushort dmSpecVersion;
        public ushort dmDriverVersion;
        public ushort dmSize;
        public ushort dmDriverExtra;
        public uint dmFields;
        public int dmPositionX;
        public int dmPositionY;
        public uint dmDisplayOrientation;
        public uint dmDisplayFixedOutput;
        public short dmColor;
        public short dmDuplex;
        public short dmYResolution;
        public short dmTTOption;
        public short dmCollate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string dmFormName;
        public ushort dmLogPixels;
        public uint dmBitsPerPel;
        public uint dmPelsWidth;
        public uint dmPelsHeight;
        public uint dmDisplayFlags;
        public uint dmDisplayFrequency;
        public uint dmICMMethod;
        public uint dmICMIntent;
        public uint dmMediaType;
        public uint dmDitherType;
        public uint dmReserved1;
        public uint dmReserved2;
        public uint dmPanningWidth;
        public uint dmPanningHeight;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumDisplaySettingsW(string? deviceName, int modeNum, ref DevModeW devMode);
}

using System.Diagnostics;
using System.Text;
using Avalonia.Controls;
using Avalonia.Input.Platform;

namespace WireLoom.Avalonia.Ui;

/// <summary>
/// Lossless UTF-8 Wayland clipboard bridge for Linux Wayland sessions.
/// Bypasses Avalonia's X11/XWayland STRING/UTF-16 clipboard encoding quirks by speaking
/// native Wayland `wl-copy` / `wl-paste` with explicit `text/plain;charset=utf-8` MIME,
/// while preserving Avalonia's native IClipboard on Windows and macOS.
/// </summary>
public static class WaylandClipboardHelper
{
    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);

    public static bool IsWaylandSession =>
        OperatingSystem.IsLinux() && !string.IsNullOrEmpty(Environment.GetEnvironmentVariable("WAYLAND_DISPLAY"));

    public static async Task SetTextAsync(IClipboard? fallback, string text)
    {
        if (IsWaylandSession && TryWriteWaylandUtf8(text))
        {
            return;
        }
        if (fallback is not null)
        {
            try { await fallback.SetTextAsync(text); } catch { }
        }
    }

    public static async Task<string?> TryGetTextAsync(IClipboard? fallback)
    {
        if (IsWaylandSession)
        {
            string? wl = await Task.Run(TryReadWaylandUtf8);
            if (wl is not null)
            {
                return wl;
            }
        }
        if (fallback is not null)
        {
            try { return await fallback.TryGetTextAsync(); } catch { }
        }
        return null;
    }

    public static async Task<string?> TryReadWaylandImageFileAsync()
    {
        if (!IsWaylandSession) return null;
        return await Task.Run(() =>
        {
            string? types = RunCaptureUtf8("wl-paste", ["--list-types"], 500);
            if (string.IsNullOrWhiteSpace(types)) return null;

            (string Mime, string Ext)? chosen = null;
            foreach (string rawLine in types.Split('\n'))
            {
                string mime = rawLine.Trim();
                if (mime == "image/png") { chosen = ("image/png", "png"); break; }
                if (mime == "image/jpeg") { chosen ??= ("image/jpeg", "jpg"); }
                else if (mime == "image/webp") { chosen ??= ("image/webp", "webp"); }
                else if (mime == "image/jxl") { chosen ??= ("image/jxl", "jxl"); }
                else if (mime == "image/heic") { chosen ??= ("image/heic", "heic"); }
                else if (mime == "image/gif") { chosen ??= ("image/gif", "gif"); }
            }
            if (chosen is null) return null;

            byte[]? bytes = RunCaptureBytes("wl-paste", ["--type", chosen.Value.Mime], 1500);
            if (bytes is null || bytes.Length < 16) return null;

            string dir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "wireloom",
                "clipboard-images");
            Directory.CreateDirectory(dir);
            string path = Path.Combine(dir, $"clip-{DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()}.{chosen.Value.Ext}");
            File.WriteAllBytes(path, bytes);
            return path;
        });
    }

    public static void InsertTextIntoTextBox(TextBox box, string pasted)
    {
        string text = box.Text ?? string.Empty;
        if (!box.AcceptsReturn)
        {
            pasted = pasted.Replace("\r\n", " ", StringComparison.Ordinal)
                .Replace('\r', ' ')
                .Replace('\n', ' ');
        }
        else
        {
            pasted = pasted.Replace("\r\n", "\n", StringComparison.Ordinal)
                .Replace('\r', '\n');
        }

        int selStart = Math.Clamp(Math.Min(box.SelectionStart, box.SelectionEnd), 0, text.Length);
        int selEnd = Math.Clamp(Math.Max(box.SelectionStart, box.SelectionEnd), 0, text.Length);
        string updated = string.Concat(text.AsSpan(0, selStart), pasted, text.AsSpan(selEnd));
        box.Text = updated;
        int nextCaret = selStart + pasted.Length;
        box.SelectionStart = nextCaret;
        box.SelectionEnd = nextCaret;
        box.CaretIndex = nextCaret;
    }

    public static string? CutSelectionFromTextBox(TextBox box)
    {
        string text = box.Text ?? string.Empty;
        int selStart = Math.Clamp(Math.Min(box.SelectionStart, box.SelectionEnd), 0, text.Length);
        int selEnd = Math.Clamp(Math.Max(box.SelectionStart, box.SelectionEnd), 0, text.Length);
        if (selEnd <= selStart) return null;

        string cut = text[selStart..selEnd];
        box.Text = string.Concat(text.AsSpan(0, selStart), text.AsSpan(selEnd));
        box.SelectionStart = selStart;
        box.SelectionEnd = selStart;
        box.CaretIndex = selStart;
        return cut;
    }

    private static bool TryWriteWaylandUtf8(string text)
    {
        try
        {
            var psi = new ProcessStartInfo("wl-copy")
            {
                UseShellExecute = false,
                RedirectStandardInput = true,
                RedirectStandardOutput = false,
                RedirectStandardError = true,
                CreateNoWindow = true,
            };
            psi.ArgumentList.Add("--type");
            psi.ArgumentList.Add("text/plain;charset=utf-8");
            using Process? proc = Process.Start(psi);
            if (proc is null) return false;

            byte[] utf8 = Utf8NoBom.GetBytes(text);
            proc.StandardInput.BaseStream.Write(utf8, 0, utf8.Length);
            proc.StandardInput.BaseStream.Flush();
            proc.StandardInput.Close();
            // wl-copy forks a background owner process and exits immediately once stdin closes.
            proc.WaitForExit(400);
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static string? TryReadWaylandUtf8()
    {
        string? utf8 = RunCaptureUtf8("wl-paste", ["--no-newline", "--type", "text/plain;charset=utf-8"], 800);
        if (utf8 is not null) return utf8;
        return RunCaptureUtf8("wl-paste", ["--no-newline"], 800);
    }

    private static string? RunCaptureUtf8(string program, string[] args, int timeoutMs)
    {
        byte[]? bytes = RunCaptureBytes(program, args, timeoutMs);
        if (bytes is null) return null;
        return Utf8NoBom.GetString(bytes);
    }

    private static byte[]? RunCaptureBytes(string program, string[] args, int timeoutMs)
    {
        try
        {
            var psi = new ProcessStartInfo(program)
            {
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true,
            };
            foreach (string a in args) psi.ArgumentList.Add(a);
            using Process? proc = Process.Start(psi);
            if (proc is null) return null;

            using var ms = new MemoryStream();
            Task copyTask = proc.StandardOutput.BaseStream.CopyToAsync(ms);
            if (!proc.WaitForExit(timeoutMs))
            {
                try { proc.Kill(); } catch { }
                return null;
            }
            copyTask.Wait(200);
            if (proc.ExitCode != 0) return null;
            return ms.ToArray();
        }
        catch
        {
            return null;
        }
    }
}

using System.Collections.Concurrent;
using System.Globalization;
using Avalonia;
using Avalonia.Media;
using Avalonia.Media.Imaging;

namespace WireLoom.Avalonia.Ui;

public sealed record AccentPresetItem(string Hex, string Label, string Fg = "#FFFFFF");

public sealed record AlbumRowSpec(int StartIndex, int Columns, double RowHeight);

/// <summary>
/// Pure Neutral Obsidian + linear-RGB tiered accent derivation (exact parity with Rust/Qt6 heads).
/// Default Graphite (#52525B) produces 0% chromatic tint; chromatic accents tint L0/L1/L2/L3 gently.
/// Semantic status & danger colors are strictly locked and never overridden by the user accent.
/// </summary>
public sealed class ThemeTokens
{
    public const string DefaultGraphiteHex = "#52525B";
    public const string SemanticConnected = "#22C55E";
    public const string SemanticDisconnected = "#EF4444";
    public const string SemanticWarning = "#F59E0B";
    public const string SemanticDanger = "#DC2626";
    public const string SemanticDangerHover = "#EF4444";

    public string BgL0 { get; init; } = "#0D0D0F";
    public string BgL1 { get; init; } = "#121215";
    public string BgL2 { get; init; } = "#17171B";
    public string BgL3 { get; init; } = "#1E1E24";
    public string BgL3Hover { get; init; } = "#25252D";
    public string BadgeBg { get; init; } = "#26262E";
    public string BadgeText { get; init; } = "#C8CBD3";
    public string BorderRest { get; init; } = "#12FFFFFF";
    public string BorderHi { get; init; } = "#24FFFFFF";
    public string FocusBorder { get; init; } = "#71717A";
    public string AccentPrimary { get; init; } = "#52525B";
    public string AccentFg { get; init; } = "#FFFFFF";
    public string AccentFgSecondary { get; init; } = "#A1A6B3";
    public string AccentHover { get; init; } = "#63636E";
    public string AccentSoftBg { get; init; } = "#27272F";
    public string AccentSoftFg { get; init; } = "#FFFFFF";
    public string AccentBorder { get; init; } = "#52525B";
    public string AccentLabel { get; init; } = "#D4D7DF";
    public string BubbleSelf { get; init; } = "#23232A";
    public string BubbleSelfBorder { get; init; } = "#1FFFFFFF";
    public string BubblePeer { get; init; } = "#1E1E24";
    public string BubblePeerBorder { get; init; } = "#12FFFFFF";
    public string TextPrimary { get; init; } = "#FFFFFF";
    public string TextSecondary { get; init; } = "#A1A6B3";
    public string TextMuted { get; init; } = "#6B707C";
    public string CodeBg { get; init; } = "#111216";
    public string CodeBorder { get; init; } = "#262830";

    private readonly record struct Rgb8(byte R, byte G, byte B);

    private static readonly Rgb8[] AvatarPalette =
    [
        new(0x3B, 0x82, 0xF6), new(0x10, 0xB9, 0x81), new(0xF5, 0x9E, 0x0B), new(0xEF, 0x44, 0x44),
        new(0x8B, 0x5C, 0xF6), new(0xEC, 0x48, 0x99), new(0x06, 0xB6, 0xD4), new(0xF9, 0x73, 0x16),
        new(0x14, 0xB8, 0xA6), new(0x63, 0x66, 0xF1), new(0x84, 0xCC, 0x16), new(0xEA, 0xB3, 0x08),
    ];

    public static double PerceivedLuma(string hex) => PerceivedLuma(ParseHex(hex));

    private static double PerceivedLuma(Rgb8 c) =>
        0.299 * (c.R / 255.0) + 0.587 * (c.G / 255.0) + 0.114 * (c.B / 255.0);

    public static bool IsLightBg(string hex) => PerceivedLuma(ParseHex(hex)) >= 0.58;
    private static bool IsLightBg(Rgb8 c) => PerceivedLuma(c) >= 0.58;
    public static string ContrastFgForHex(string hex) => IsLightBg(ParseHex(hex)) ? "#000000" : "#FFFFFF";
    private static string ContrastFg(Rgb8 c) => IsLightBg(c) ? "#000000" : "#FFFFFF";
    private static string ContrastSecondaryFg(Rgb8 c) => IsLightBg(c) ? "#2E2E34" : "#A1A6B3";

    public static string AvatarBgForSeed(string? seed) => ToHex(AvatarRgbForSeed(seed));
    public static string AvatarFgForSeed(string? seed) => ContrastFg(AvatarRgbForSeed(seed));

    private static Rgb8 AvatarRgbForSeed(string? seed)
    {
        byte[] bytes = System.Text.Encoding.UTF8.GetBytes(seed ?? string.Empty);
        ulong h = 0xcbf29ce484222325UL;
        foreach (byte b in bytes)
        {
            h ^= b;
            h *= 0x00000100000001B3UL;
        }
        return AvatarPalette[(int)(h % (ulong)AvatarPalette.Length)];
    }

    private static Rgb8 ParseHex(string hex)
    {
        string raw = (hex ?? string.Empty).Trim().TrimStart('#');
        if (raw.Length == 6 && uint.TryParse(raw, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out uint v))
        {
            return new Rgb8((byte)((v >> 16) & 0xFF), (byte)((v >> 8) & 0xFF), (byte)(v & 0xFF));
        }
        return new Rgb8(0x52, 0x52, 0x5B);
    }

    private static double SrgbToLinear(byte c)
    {
        double v = c / 255.0;
        return v <= 0.04045 ? v / 12.92 : Math.Pow((v + 0.055) / 1.055, 2.4);
    }

    private static byte LinearToSrgb(double l)
    {
        double c = Math.Clamp(l, 0.0, 1.0);
        double s = c <= 0.0031308 ? c * 12.92 : 1.055 * Math.Pow(c, 1.0 / 2.4) - 0.055;
        return (byte)Math.Round(Math.Clamp(s, 0.0, 1.0) * 255.0);
    }

    private static Rgb8 MixLinear(Rgb8 a, Rgb8 b, double t)
    {
        double k = Math.Clamp(t, 0.0, 1.0);
        return new Rgb8(
            LinearToSrgb(SrgbToLinear(a.R) * (1.0 - k) + SrgbToLinear(b.R) * k),
            LinearToSrgb(SrgbToLinear(a.G) * (1.0 - k) + SrgbToLinear(b.G) * k),
            LinearToSrgb(SrgbToLinear(a.B) * (1.0 - k) + SrgbToLinear(b.B) * k));
    }

    private static double RelLuminance(Rgb8 c) =>
        0.2126 * SrgbToLinear(c.R) + 0.7152 * SrgbToLinear(c.G) + 0.0722 * SrgbToLinear(c.B);

    private static Rgb8 CalibrateForWhiteText(Rgb8 acc)
    {
        if (RelLuminance(acc) <= 0.183) return acc;
        Rgb8 cur = acc;
        for (int i = 0; i < 16 && RelLuminance(cur) > 0.183; i++)
            cur = MixLinear(cur, new Rgb8(0, 0, 0), 0.12);
        return cur;
    }

    private static bool IsNeutral(Rgb8 c)
    {
        int mx = Math.Max(c.R, Math.Max(c.G, c.B));
        int mn = Math.Min(c.R, Math.Min(c.G, c.B));
        return (mx - mn) <= 18;
    }

    private static string ToHex(Rgb8 c) => $"#{c.R:X2}{c.G:X2}{c.B:X2}";
    private static string ToArgbHex(Rgb8 c, byte alpha) => $"#{alpha:X2}{c.R:X2}{c.G:X2}{c.B:X2}";

    public static ThemeTokens FromHex(string hex)
    {
        Rgb8 l0Base = new(0x0D, 0x0D, 0x0F);
        Rgb8 l1Base = new(0x12, 0x12, 0x15);
        Rgb8 l2Base = new(0x17, 0x17, 0x1B);
        Rgb8 l3Base = new(0x1E, 0x1E, 0x24);
        Rgb8 l3HovBase = new(0x25, 0x25, 0x2D);

        Rgb8 raw = ParseHex(hex);
        bool neutral = IsNeutral(raw);
        // Preserve exact user brightness (including bright/light accents); text/icons flip via Luma >= 0.58.
        Rgb8 primary = (neutral && PerceivedLuma(raw) < 0.20) ? new Rgb8(0x52, 0x52, 0x5B) : raw;
        bool lightAcc = IsLightBg(primary);
        Rgb8 hover = lightAcc
            ? MixLinear(primary, new Rgb8(0, 0, 0), 0.10)
            : MixLinear(primary, new Rgb8(255, 255, 255), 0.12);

        double lightScale = lightAcc ? 0.65 : 1.0;
        Rgb8 bgL0 = MixLinear(l0Base, primary, neutral ? 0.0 : 0.065 * lightScale);
        Rgb8 bgL1 = MixLinear(l1Base, primary, neutral ? 0.0 : 0.075 * lightScale);
        Rgb8 bgL2 = MixLinear(l2Base, primary, neutral ? 0.0 : 0.025 * lightScale);
        Rgb8 bgL3 = MixLinear(l3Base, primary, neutral ? 0.0 : 0.035 * lightScale);
        Rgb8 bgL3Hover = MixLinear(l3HovBase, primary, neutral ? 0.0 : 0.055 * lightScale);
        Rgb8 softBg = neutral ? new Rgb8(0x27, 0x27, 0x2F) : MixLinear(l1Base, primary, 0.16 * lightScale);
        Rgb8 bubbleSelf = neutral ? new Rgb8(0x23, 0x23, 0x2A) : MixLinear(l3Base, primary, 0.08 * lightScale);
        Rgb8 focus = neutral ? (lightAcc ? primary : new Rgb8(0x71, 0x71, 0x7A)) : MixLinear(bgL3, primary, 0.50);
        Rgb8 accentBorder = neutral ? (lightAcc ? new Rgb8(0xA1, 0xA1, 0xAA) : new Rgb8(0x52, 0x52, 0x5B)) : MixLinear(bgL3, primary, 0.42);
        Rgb8 accentLabel = lightAcc ? primary : MixLinear(primary, new Rgb8(255, 255, 255), 0.42);

        return new ThemeTokens
        {
            BgL0 = ToHex(bgL0),
            BgL1 = ToHex(bgL1),
            BgL2 = ToHex(bgL2),
            BgL3 = ToHex(bgL3),
            BgL3Hover = ToHex(bgL3Hover),
            BadgeBg = "#26262E",
            BadgeText = "#C8CBD3",
            BorderRest = "#12FFFFFF",
            BorderHi = "#24FFFFFF",
            FocusBorder = ToHex(focus),
            AccentPrimary = ToHex(primary),
            AccentFg = ContrastFg(primary),
            AccentFgSecondary = ContrastSecondaryFg(primary),
            AccentHover = ToHex(hover),
            AccentSoftBg = ToHex(softBg),
            AccentSoftFg = ContrastFg(softBg),
            AccentBorder = ToHex(accentBorder),
            AccentLabel = ToHex(accentLabel),
            BubbleSelf = ToHex(bubbleSelf),
            BubbleSelfBorder = neutral ? "#1AFFFFFF" : ToArgbHex(primary, 0x48),
            BubblePeer = ToHex(bgL3),
            BubblePeerBorder = "#12FFFFFF",
            TextPrimary = "#FFFFFF",
            TextSecondary = "#A1A6B3",
            TextMuted = "#6B707C",
            CodeBg = "#111216",
            CodeBorder = "#262830",
        };
    }

    public static IReadOnlyList<AccentPresetItem> BuildPresets(UiLocale locale)
    {
        bool zh = locale == UiLocale.ZhHans;
        static AccentPresetItem Make(string hex, string label) => new(hex, label, ContrastFgForHex(hex));
        return
        [
            Make("#52525B", zh ? "极简黑灰" : "Graphite"),
            Make("#4F46E5", zh ? "电光靛" : "Indigo"),
            Make("#DC2626", zh ? "绯红" : "Crimson"),
            Make("#059669", zh ? "翡翠绿" : "Emerald"),
            Make("#7C3AED", zh ? "丁香紫" : "Violet"),
            Make("#FACC15", zh ? "琥珀金" : "Amber"),
            Make("#38BDF8", zh ? "晴空青" : "Cyan"),
            Make("#E11D48", zh ? "玫瑰红" : "Rose"),
            Make("#F4F4F5", zh ? "霜白" : "Frost"),
        ];
    }

    public void ApplyToApplicationResources()
    {
        if (Application.Current is null) return;
        var res = Application.Current.Resources;
        void SetBrush(string key, string hex)
        {
            if (Color.TryParse(hex, out Color col))
                res[key] = new SolidColorBrush(col);
        }

        SetBrush("WlBgL0", BgL0);
        SetBrush("WlBgL1", BgL1);
        SetBrush("WlBgL2", BgL2);
        SetBrush("WlBgL3", BgL3);
        SetBrush("WlBgL3Hover", BgL3Hover);
        SetBrush("WlBadgeBg", BadgeBg);
        SetBrush("WlBadgeText", BadgeText);
        SetBrush("WlBorderRest", BorderRest);
        SetBrush("WlBorderHi", BorderHi);
        SetBrush("WlFocusBorder", FocusBorder);
        SetBrush("WlAccentBrush", AccentPrimary);
        SetBrush("WlAccentFg", AccentFg);
        SetBrush("WlAccentHover", AccentHover);
        SetBrush("WlAccentSoftBg", AccentSoftBg);
        SetBrush("WlAccentSoftFg", AccentSoftFg);
        SetBrush("WlAccentBorder", AccentBorder);
        SetBrush("WlAccentLabel", AccentLabel);
        SetBrush("WlBubbleSelf", BubbleSelf);
        SetBrush("WlBubbleSelfBorder", BubbleSelfBorder);
        SetBrush("WlTextPrimary", TextPrimary);
        SetBrush("WlTextSecondary", TextSecondary);
        SetBrush("WlTextMuted", TextMuted);
        SetBrush("WlCodeBg", CodeBg);
        SetBrush("WlCodeBorder", CodeBorder);

        // Keep Avalonia Fluent TextBox & Flyout system tokens cleanly synced to Obsidian L3
        SetBrush("TextControlBackground", BgL3);
        SetBrush("TextControlBackgroundPointerOver", BgL3Hover);
        SetBrush("TextControlBackgroundFocused", BgL3);
        SetBrush("TextControlBackgroundDisabled", BgL1);
        SetBrush("TextControlForeground", TextPrimary);
        SetBrush("TextControlForegroundPointerOver", TextPrimary);
        SetBrush("TextControlForegroundFocused", TextPrimary);
        SetBrush("TextControlPlaceholderForeground", TextMuted);
        SetBrush("TextControlPlaceholderForegroundPointerOver", TextSecondary);
        SetBrush("TextControlPlaceholderForegroundFocused", TextSecondary);
        SetBrush("TextControlBorderBrush", BorderRest);
        SetBrush("TextControlBorderBrushPointerOver", BorderHi);
        SetBrush("TextControlBorderBrushFocused", FocusBorder);
        SetBrush("TextControlSelectionHighlightColor", AccentPrimary);
    }
}

public static class AlbumLayoutHelper
{
    public const double MaxWidthPx = 440.0;
    public const double GapPx = 3.0;
    public const int MaxVisibleTiles = 9;
    public const int MaxPendingAttachments = 20;

    public static bool IsLikelyImagePath(string? pathOrName, string? mime = null)
    {
        if (!string.IsNullOrWhiteSpace(mime))
        {
            string ml = mime.Trim().ToLowerInvariant();
            if (ml.StartsWith("image/", StringComparison.Ordinal) && ml != "image/svg+xml")
                return true;
        }
        if (string.IsNullOrWhiteSpace(pathOrName)) return false;
        string lower = pathOrName.Trim().ToLowerInvariant();
        return lower.EndsWith(".png", StringComparison.Ordinal)
            || lower.EndsWith(".jpg", StringComparison.Ordinal)
            || lower.EndsWith(".jpeg", StringComparison.Ordinal)
            || lower.EndsWith(".webp", StringComparison.Ordinal)
            || lower.EndsWith(".gif", StringComparison.Ordinal)
            || lower.EndsWith(".bmp", StringComparison.Ordinal)
            || lower.EndsWith(".jxl", StringComparison.Ordinal)
            || lower.EndsWith(".heic", StringComparison.Ordinal)
            || lower.EndsWith(".heif", StringComparison.Ordinal)
            || lower.EndsWith(".avif", StringComparison.Ordinal);
    }

    public static (List<AlbumRowSpec> Rows, int OverflowCount) ComputeRows(int totalImages)
    {
        int vis = Math.Min(totalImages, MaxVisibleTiles);
        int overflow = Math.Max(0, totalImages - MaxVisibleTiles);
        List<AlbumRowSpec> rows = vis switch
        {
            0 => [],
            1 => [new(0, 1, 280)],
            2 => [new(0, 2, 200)],
            3 => [new(0, 1, 210), new(1, 2, 150)],
            4 => [new(0, 2, 160), new(2, 2, 160)],
            5 => [new(0, 2, 160), new(2, 3, 126)],
            6 => [new(0, 3, 134), new(3, 3, 134)],
            7 => [new(0, 2, 148), new(2, 2, 148), new(4, 3, 120)],
            8 => [new(0, 2, 148), new(2, 3, 120), new(5, 3, 120)],
            _ => [new(0, 3, 128), new(3, 3, 128), new(6, 3, 128)],
        };
        return (rows, overflow);
    }
}

/// <summary>
/// Thread-safe, concurrency-limited (max 2 concurrent decodes), memory-budgeted (128 MiB) LRU
/// async bitmap decoder. Prevents CLR20r3 / OutOfMemoryException crashes when receiving multiple
/// large images simultaneously and deduplicates in-flight decodes.
/// </summary>
public static class ImageBitmapCache
{
    private const int MaxEntries = 96;
    private const long MaxMemoryBytes = 128L * 1024 * 1024;
    private const long MaxSingleFileBytes = 64L * 1024 * 1024;
    private static readonly SemaphoreSlim DecodeGate = new(2, 2);
    private static readonly object LruLock = new();
    private static readonly Dictionary<string, (Bitmap Bitmap, long Bytes, LinkedListNode<string> Node)> Entries = new(StringComparer.Ordinal);
    private static readonly LinkedList<string> LruOrder = new();
    private static readonly ConcurrentDictionary<string, Task<Bitmap?>> InFlight = new(StringComparer.Ordinal);
    private static long _usedBytes;

    public static Task<Bitmap?> LoadDecodedAsync(string path, int decodeWidth)
    {
        if (string.IsNullOrWhiteSpace(path))
            return Task.FromResult<Bitmap?>(null);

        int safeWidth = Math.Clamp(decodeWidth, 64, 2048);
        string key = $"{safeWidth}|{path}";

        lock (LruLock)
        {
            if (Entries.TryGetValue(key, out var hit))
            {
                LruOrder.Remove(hit.Node);
                LruOrder.AddLast(hit.Node);
                return Task.FromResult<Bitmap?>(hit.Bitmap);
            }
        }

        return InFlight.GetOrAdd(key, _ => DecodeCoreAsync(key, path, safeWidth));
    }

    private static async Task<Bitmap?> DecodeCoreAsync(string key, string path, int safeWidth)
    {
        try
        {
            if (!File.Exists(path)) return null;
            var fi = new FileInfo(path);
            if (fi.Length <= 0 || fi.Length > MaxSingleFileBytes)
            {
                return null;
            }

            await DecodeGate.WaitAsync().ConfigureAwait(false);
            try
            {
                // Re-check cache after acquiring gate
                lock (LruLock)
                {
                    if (Entries.TryGetValue(key, out var hit))
                    {
                        LruOrder.Remove(hit.Node);
                        LruOrder.AddLast(hit.Node);
                        return hit.Bitmap;
                    }
                }

                using FileStream fs = new(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                Bitmap bmp = Bitmap.DecodeToWidth(fs, safeWidth, BitmapInterpolationMode.MediumQuality);
                long estBytes = Math.Max(4096L, (long)bmp.PixelSize.Width * bmp.PixelSize.Height * 4L);

                List<Bitmap>? toDispose = null;
                lock (LruLock)
                {
                    if (Entries.TryGetValue(key, out var existing))
                    {
                        bmp.Dispose();
                        return existing.Bitmap;
                    }
                    while ((Entries.Count >= MaxEntries || _usedBytes + estBytes > MaxMemoryBytes)
                           && LruOrder.First is { } oldest)
                    {
                        string oldKey = oldest.Value;
                        LruOrder.RemoveFirst();
                        if (Entries.Remove(oldKey, out var evicted))
                        {
                            _usedBytes = Math.Max(0, _usedBytes - evicted.Bytes);
                            // Keep evicted bitmap alive briefly if still bound; GC finalizer or deferred cleanup reclaims safely
                            toDispose ??= [];
                            toDispose.Add(evicted.Bitmap);
                        }
                    }
                    var node = LruOrder.AddLast(key);
                    Entries[key] = (bmp, estBytes, node);
                    _usedBytes += estBytes;
                }
                _ = toDispose; // Avoid disposing while an off-screen Image control may still paint it on UI thread
                return bmp;
            }
            finally
            {
                DecodeGate.Release();
            }
        }
        catch (OutOfMemoryException oom)
        {
            CrashLogger.LogException($"ImageBitmapCache.OOM({path})", oom);
            ClearAll();
            return null;
        }
        catch (OverflowException ovf)
        {
            CrashLogger.LogException($"ImageBitmapCache.Overflow({path})", ovf);
            return null;
        }
        catch (Exception ex)
        {
            CrashLogger.LogException($"ImageBitmapCache.Decode({path})", ex);
            return null;
        }
        finally
        {
            InFlight.TryRemove(key, out _);
        }
    }

    public static void ClearAll()
    {
        lock (LruLock)
        {
            Entries.Clear();
            LruOrder.Clear();
            _usedBytes = 0;
        }
    }
}

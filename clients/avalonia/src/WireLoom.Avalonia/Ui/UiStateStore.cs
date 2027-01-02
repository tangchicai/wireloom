using System.Text.Json;
using System.Text.Json.Serialization;

namespace WireLoom.Avalonia.Ui;

public sealed class ChannelScrollState
{
    [JsonPropertyName("at_bottom")]
    public bool AtBottom { get; set; } = true;

    [JsonPropertyName("fraction")]
    public double Fraction { get; set; } = 1.0;

    [JsonPropertyName("anchor_event_id")]
    public string AnchorEventId { get; set; } = string.Empty;

    [JsonExtensionData]
    public Dictionary<string, JsonElement>? ExtensionData { get; set; }

    public bool ValueEquals(ChannelScrollState other) =>
        AtBottom == other.AtBottom
        && Math.Abs(Fraction - other.Fraction) < 0.0005
        && string.Equals(AnchorEventId, other.AnchorEventId, StringComparison.Ordinal);
}

public sealed class UiStateModel
{
    [JsonPropertyName("language")]
    public string Language { get; set; } = "auto";

    [JsonPropertyName("channel_scroll")]
    public Dictionary<string, ChannelScrollState> ChannelScroll { get; set; } = new(StringComparer.Ordinal);

    [JsonPropertyName("left_pane_width")]
    public double LeftPaneWidth { get; set; } = 250.0;

    [JsonPropertyName("left_channels_height")]
    public double LeftChannelsHeight { get; set; } = 150.0;

    [JsonPropertyName("right_pane_width")]
    public double RightPaneWidth { get; set; } = 330.0;

    [JsonPropertyName("left_pane_collapsed")]
    public bool LeftPaneCollapsed { get; set; }

    [JsonPropertyName("right_pane_collapsed")]
    public bool RightPaneCollapsed { get; set; }

    [JsonPropertyName("forza_split_ratio")]
    public double ForzaSplitRatio { get; set; } = 0.66;

    [JsonPropertyName("forza_chat_mirrored")]
    public bool ForzaChatMirrored { get; set; }

    [JsonPropertyName("voice_master_volume")]
    public float VoiceMasterVolume { get; set; } = 1.0f;

    [JsonPropertyName("voice_vad_threshold_db")]
    public float VoiceVadThresholdDb { get; set; } = -45.0f;

    [JsonPropertyName("voice_quality_preset")]
    public string VoiceQualityPreset { get; set; } = "voip_32k";

    [JsonPropertyName("forza_hud_layout")]
    public string ForzaHudLayout { get; set; } = "standard";

    [JsonPropertyName("forza_hud_opacity")]
    public double ForzaHudOpacity { get; set; } = 0.85;

    [JsonPropertyName("forza_hud_locked")]
    public bool ForzaHudLocked { get; set; }

    [JsonPropertyName("forza_hud_show_minimap")]
    public bool ForzaHudShowMinimap { get; set; } = true;

    [JsonPropertyName("accent_color")]
    public string AccentColor { get; set; } = "#52525B";

    [JsonExtensionData]
    public Dictionary<string, JsonElement>? ExtensionData { get; set; }

    public void ClampLayout()
    {
        LeftPaneWidth = double.IsFinite(LeftPaneWidth) ? Math.Clamp(LeftPaneWidth, 150.0, 380.0) : 250.0;
        LeftChannelsHeight = double.IsFinite(LeftChannelsHeight) ? Math.Clamp(LeftChannelsHeight, 90.0, 360.0) : 150.0;
        RightPaneWidth = double.IsFinite(RightPaneWidth) ? Math.Clamp(RightPaneWidth, 280.0, 480.0) : 330.0;
        ForzaSplitRatio = double.IsFinite(ForzaSplitRatio) ? Math.Clamp(ForzaSplitRatio, 0.45, 0.80) : 0.66;
        VoiceMasterVolume = float.IsFinite(VoiceMasterVolume) ? Math.Clamp(VoiceMasterVolume, 0.0f, 2.0f) : 1.0f;
        VoiceVadThresholdDb = float.IsFinite(VoiceVadThresholdDb) ? Math.Clamp(VoiceVadThresholdDb, -80.0f, -10.0f) : -45.0f;
        ForzaHudOpacity = double.IsFinite(ForzaHudOpacity) ? Math.Clamp(ForzaHudOpacity, 0.25, 1.0) : 0.85;
        if (ForzaHudLayout is not ("standard" or "compact" or "dual"))
            ForzaHudLayout = "standard";
        if (string.IsNullOrWhiteSpace(VoiceQualityPreset))
            VoiceQualityPreset = "voip_32k";
        AccentColor = NormalizeAccentHex(AccentColor);
    }

    public static string NormalizeAccentHex(string? input)
    {
        if (string.IsNullOrWhiteSpace(input)) return "#52525B";
        string raw = input.Trim().TrimStart('#');
        if (raw.Length == 6 && uint.TryParse(raw, System.Globalization.NumberStyles.HexNumber, null, out _))
            return "#" + raw.ToUpperInvariant();
        return "#52525B";
    }

    public void ResetLayout()
    {
        LeftPaneWidth = 250.0;
        LeftChannelsHeight = 150.0;
        RightPaneWidth = 330.0;
        LeftPaneCollapsed = false;
        RightPaneCollapsed = false;
        ForzaSplitRatio = 0.66;
        ForzaChatMirrored = false;
    }
}

/// <summary>
/// Persists UI preferences (language, layout split dimensions, HUD options, per-channel scroll position)
/// to the same JSON file shared by the Rust and Qt6 heads, preserving unknown keys via [JsonExtensionData].
/// Written ONLY on explicit user interaction — never on idle timers or during active drags.
/// </summary>
public static class UiStateStore
{
    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    public static string ConfigPath()
    {
        if (OperatingSystem.IsWindows())
        {
            string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            return Path.Combine(appData, "wireloom", "ui-state.json");
        }

        string? xdgConfig = Environment.GetEnvironmentVariable("XDG_CONFIG_HOME");
        if (!string.IsNullOrWhiteSpace(xdgConfig))
        {
            return Path.Combine(xdgConfig, "wireloom", "ui-state.json");
        }

        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        return Path.Combine(home, ".config", "wireloom", "ui-state.json");
    }

    public static UiStateModel Deserialize(string raw)
    {
        UiStateModel? parsed = JsonSerializer.Deserialize<UiStateModel>(raw, JsonOpts);
        if (parsed is null) return new UiStateModel();
        parsed.ChannelScroll ??= new Dictionary<string, ChannelScrollState>(StringComparer.Ordinal);
        parsed.ClampLayout();
        return parsed;
    }

    public static string Serialize(UiStateModel state)
    {
        state.ClampLayout();
        return JsonSerializer.Serialize(state, JsonOpts);
    }

    public static UiStateModel Load()
    {
        try
        {
            string path = ConfigPath();
            if (File.Exists(path))
            {
                return Deserialize(File.ReadAllText(path));
            }
        }
        catch
        {
            // Fall back cleanly to defaults if config file is absent or malformed.
        }
        return new UiStateModel();
    }

    public static void Save(UiStateModel state)
    {
        try
        {
            string path = ConfigPath();
            string? dir = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(dir))
            {
                Directory.CreateDirectory(dir);
            }
            string json = Serialize(state);
            string tmp = path + ".tmp";
            File.WriteAllText(tmp, json);
            File.Move(tmp, path, overwrite: true);
        }
        catch
        {
            // Best-effort save; never crash UI on read-only filesystem.
        }
    }
}

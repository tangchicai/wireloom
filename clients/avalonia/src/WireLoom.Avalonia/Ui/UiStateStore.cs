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
}

/// <summary>
/// Persists UI preferences (language + per-channel scroll position) to the same JSON file
/// used by the Rust and Qt6 heads. Written ONLY on explicit user interaction — never on idle timers.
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

    public static UiStateModel Load()
    {
        try
        {
            string path = ConfigPath();
            if (File.Exists(path))
            {
                string raw = File.ReadAllText(path);
                UiStateModel? parsed = JsonSerializer.Deserialize<UiStateModel>(raw, JsonOpts);
                if (parsed is not null)
                {
                    parsed.ChannelScroll ??= new Dictionary<string, ChannelScrollState>(StringComparer.Ordinal);
                    return parsed;
                }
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
            string json = JsonSerializer.Serialize(state, JsonOpts);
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
